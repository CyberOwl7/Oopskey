//! Small questions to Windows.

use std::path::{Path, PathBuf};
use std::time::Duration;

use oopskey_core::Layout;
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::DwmGetColorizationColor;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::ErrorReporting::*;
use windows::Win32::System::LibraryLoader::*;
use windows::Win32::System::Registry::*;
use windows::Win32::System::SystemInformation::GetTickCount;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Controls::{EM_GETSEL, EM_REPLACESEL, EM_SETSEL};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, GetDpiForWindow, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, HSTRING, PCSTR, PCWSTR, PWSTR, w};

const RUN_KEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const RUN_NAME: PCWSTR = w!("Oopskey");

/// The window in front and its process.
pub fn foreground() -> Option<(isize, u32)> {
    unsafe {
        let window = GetForegroundWindow();
        let mut process = 0;
        GetWindowThreadProcessId(window, Some(&mut process));
        (process != 0).then_some((window.0 as isize, process))
    }
}

/// Whether keys go to this window. Another one can come to the front at any moment.
pub fn is_in_front(window: isize) -> bool {
    foreground().is_some_and(|(front, _)| front == window)
}

/// Whether it is a console of the older kind. Windows names the program that runs in it as its owner,
/// such as "ssh.exe", and not the console itself.
pub fn is_console(window: isize) -> bool {
    let mut name = [0u16; 64];
    let length = unsafe { GetClassNameW(HWND(window as *mut _), &mut name) } as usize;
    String::from_utf16_lossy(&name[..length]) == "ConsoleWindowClass"
}

/// Keeps Windows from making crash reports of Oopskey, or allows them again. They hold parts of the
/// memory, which has what the person wrote, and Windows may send them to Microsoft.
pub fn forbid_crash_reports(forbid: bool) {
    let name = w!("oopskey.exe");
    unsafe {
        let _ = if forbid {
            WerAddExcludedApplication(name, false)
        } else {
            WerRemoveExcludedApplication(name, false)
        };
    }
}

/// Whether a window is a menu or the like, rather than one to work in.
pub fn is_tool_window(window: isize) -> bool {
    let style = unsafe { GetWindowLongPtrW(HWND(window as *mut _), GWL_EXSTYLE) };
    style as u32 & WS_EX_TOOLWINDOW.0 != 0
}

/// The program file name of a process, such as "notepad.exe".
pub fn program_name(process: u32) -> Option<String> {
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, process).ok()?;
        // As long as a path can be.
        let mut path = vec![0u16; 32_768];
        let mut length = path.len() as u32;
        let buffer = PWSTR(path.as_mut_ptr());
        let result = QueryFullProcessImageNameW(handle, PROCESS_NAME_WIN32, buffer, &mut length);
        let _ = CloseHandle(handle);
        result.ok()?;
        let path = String::from_utf16_lossy(&path[..length as usize]);
        Some(Path::new(&path).file_name()?.to_string_lossy().into_owned())
    }
}

pub fn since_last_input() -> Duration {
    let mut info = LASTINPUTINFO { cbSize: size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
    unsafe {
        let _ = GetLastInputInfo(&mut info);
        Duration::from_millis(GetTickCount().wrapping_sub(info.dwTime) as u64)
    }
}

/// Whether a key is held that would change what other keys do, or a button of the mouse.
pub fn holds_modifier() -> bool {
    [VK_SHIFT, VK_CONTROL, VK_MENU, VK_LWIN, VK_RWIN, VK_LBUTTON, VK_RBUTTON]
        .iter()
        .any(|key| unsafe { GetAsyncKeyState(key.0 as i32) } < 0)
}

/// Whether the space bar was pressed since this was last asked, and has reached the app. Programs with a
/// keyboard hook hear of a key before that.
pub fn has_space_arrived() -> bool {
    unsafe { GetAsyncKeyState(VK_SPACE.0 as i32) != 0 }
}

/// Whether a control with this name of its class is the rich text box of Windows, as in Notepad.
pub fn is_rich_text_box(class: &str) -> bool {
    class.to_lowercase().contains("richedit")
}

/// Whether it is any text box of Windows, which can be told what to change.
pub fn is_text_box(class: &str) -> bool {
    let name = class.to_lowercase();
    // .NET puts more around the name.
    name == "edit" || name.contains(".edit.") || is_rich_text_box(class)
}

/// The window that has the focus, if its class is one of the wanted ones.
fn focused_box(is_wanted: impl Fn(&str) -> bool) -> Option<HWND> {
    unsafe {
        let size = size_of::<GUITHREADINFO>() as u32;
        let mut info = GUITHREADINFO { cbSize: size, ..Default::default() };
        GetGUIThreadInfo(0, &mut info).ok()?;
        let mut name = [0u16; 64];
        let length = GetClassNameW(info.hwndFocus, &mut name) as usize;
        is_wanted(&String::from_utf16_lossy(&name[..length])).then_some(info.hwndFocus)
    }
}

/// Sends a message without numbers that point somewhere. `None` if the program doesn't answer.
fn ask(window: HWND, message: u32, w: usize, l: isize) -> Option<usize> {
    let (w, l, mut answer) = (WPARAM(w), LPARAM(l), 0);
    let result = unsafe {
        SendMessageTimeoutW(window, message, w, l, SMTO_ABORTIFHUNG, 200, Some(&mut answer))
    };
    (result.0 != 0).then_some(answer)
}

/// Makes "undo" stop here. Rich text boxes would take back everything that was typed before along
/// with the correction. Other fields do this by themselves.
pub fn end_undo_step() {
    const EM_STOPGROUPTYPING: u32 = WM_USER + 88;
    if let Some(window) = focused_box(is_rich_text_box) {
        ask(window, EM_STOPGROUPTYPING, 0, 0);
    }
}

/// Puts `text` in place of this many characters before the caret of a text box. Keys that wait in
/// its queue come after that. `is_quiet` is asked at the last moment.
pub fn replace_before_caret(count: usize, text: &str, is_quiet: impl Fn() -> bool) -> bool {
    let Some(window) = focused_box(is_text_box) else { return false };
    let text = HSTRING::from(text);
    // The start and the end, or all ones if the text is too long for that.
    let Some(both) = ask(window, EM_GETSEL, 0, 0) else { return false };
    let (start, end) = (both & 0xFFFF, both >> 16 & 0xFFFF);
    if start != end || end == 0xFFFF || count > end || !is_quiet() {
        return false;
    }
    ask(window, EM_SETSEL, end - count, end as isize).is_some()
        && ask(window, EM_REPLACESEL, 1, text.as_ptr() as isize).is_some()
}

/// Puts the caret of a text box behind what is selected.
pub fn end_selection() -> bool {
    let Some(window) = focused_box(is_text_box) else { return false };
    let Some(both) = ask(window, EM_GETSEL, 0, 0) else { return false };
    let end = both >> 16 & 0xFFFF;
    end != 0xFFFF && ask(window, EM_SETSEL, end, end as isize).is_some()
}

/// The keyboard of the window in front. Any German one has Y and Z swapped, others mostly don't.
pub fn keyboard_layout() -> Layout {
    const GERMAN: usize = 0x07;
    let layout = unsafe {
        let thread = GetWindowThreadProcessId(GetForegroundWindow(), None);
        GetKeyboardLayout(thread)
    };
    // The low ten bits name the language, whatever the country.
    if layout.0 as usize & 0x3FF == GERMAN { Layout::Qwertz } else { Layout::Qwerty }
}

pub fn data_folder() -> PathBuf {
    PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default()).join("Oopskey")
}

/// Display scale at a point: 1.0 is 96 dots per inch.
pub fn scale_at(point: POINT) -> f32 {
    let (mut x, mut y) = (96, 96);
    unsafe {
        let monitor = MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST);
        let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut x, &mut y);
    }
    x as f32 / 96.0
}

/// Display scale of a window.
pub fn window_scale(window: HWND) -> f32 {
    unsafe { GetDpiForWindow(window) }.max(96) as f32 / 96.0
}

/// Whether a key was held when the current message was sent.
pub fn is_held(key: VIRTUAL_KEY) -> bool {
    unsafe { GetKeyState(key.0 as i32) < 0 }
}

/// The part of the screen at a point that the taskbar leaves free.
pub fn work_area(point: POINT) -> RECT {
    let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    unsafe {
        let monitor = MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST);
        let _ = GetMonitorInfoW(monitor, &mut info);
    }
    info.rcWork
}

/// Whether Windows is set to dark, for its own parts or for apps. People can set the two apart, and
/// a white window is worse in a dark place than a dark one in a light place.
pub fn is_dark() -> bool {
    let is_light = |name| {
        let (mut light, mut size) = (1u32, size_of::<u32>() as u32);
        let key = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");
        let data = Some(&raw mut light as *mut _);
        unsafe {
            let kind = RRF_RT_REG_DWORD;
            let _ = RegGetValueW(HKEY_CURRENT_USER, key, name, kind, None, data, Some(&mut size));
        }
        light != 0
    };
    !(is_light(w!("SystemUsesLightTheme")) && is_light(w!("AppsUseLightTheme")))
}

/// The accent color of Windows, as red, green and blue.
pub fn accent_color() -> Option<u32> {
    let (mut color, mut opaque) = (0, BOOL(0));
    unsafe { DwmGetColorizationColor(&mut color, &mut opaque) }.ok()?;
    Some(color & 0xFF_FFFF)
}

/// Makes the menus that Windows itself shows, such as the one of a title bar, dark or light.
pub fn color_windows_menus(dark: bool) {
    unsafe {
        let Ok(library) = LoadLibraryExW(w!("uxtheme.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32)
        else {
            return;
        };
        // SetPreferredAppMode and FlushMenuThemes have only numbers. Explorer uses them too.
        let number = |n: usize| GetProcAddress(library, PCSTR(n as *const u8));
        if let (Some(set_mode), Some(flush)) = (number(135), number(136)) {
            let set_mode: extern "system" fn(i32) -> i32 = std::mem::transmute(set_mode);
            let flush: extern "system" fn() = std::mem::transmute(flush);
            set_mode(if dark { 2 } else { 3 });
            flush();
        }
    }
}

/// Asks for WM_MOUSELEAVE, once.
pub fn tell_when_mouse_leaves(window: HWND) {
    let mut track = TRACKMOUSEEVENT {
        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
        dwFlags: TME_LEAVE,
        hwndTrack: window,
        dwHoverTime: 0,
    };
    unsafe {
        let _ = TrackMouseEvent(&mut track);
    }
}

/// The programs that have a window open, without Oopskey, in alphabetical order.
pub fn running_programs() -> Vec<String> {
    unsafe extern "system" fn collect(window: HWND, list: LPARAM) -> BOOL {
        unsafe {
            let is_tool = is_tool_window(window.0 as isize);
            if IsWindowVisible(window).as_bool() && !is_tool && GetWindowTextLengthW(window) > 0 {
                let mut process = 0;
                GetWindowThreadProcessId(window, Some(&mut process));
                if process != std::process::id() {
                    (*(list.0 as *mut Vec<u32>)).push(process);
                }
            }
            true.into()
        }
    }
    let mut processes: Vec<u32> = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(collect), LPARAM(&raw mut processes as isize));
    }
    processes.sort_unstable();
    processes.dedup();
    let mut names: Vec<String> =
        processes.into_iter().filter_map(program_name).map(|n| n.to_lowercase()).collect();
    names.sort();
    names.dedup();
    names
}

/// What a key with Ctrl and Alt types on this keyboard. On many, those two together are AltGr.
pub fn typed_with_altgr(key: u32) -> Option<String> {
    let mut keys = [0u8; 256];
    for held in [VK_CONTROL, VK_MENU, VK_LCONTROL, VK_RMENU] {
        keys[held.0 as usize] = 0x80;
    }
    let mut typed = [0u16; 8];
    let count = unsafe {
        let layout = GetKeyboardLayout(0);
        let scan = MapVirtualKeyExW(key, MAPVK_VK_TO_VSC, Some(layout));
        // 4: leave the keyboard's own state alone.
        ToUnicodeEx(key, scan, &keys, &mut typed, 4, Some(layout))
    };
    let text = String::from_utf16_lossy(&typed[..count.max(0) as usize]);
    (!text.is_empty() && !text.contains(char::is_control)).then_some(text)
}

pub fn starts_with_windows() -> bool {
    let kind = RRF_RT_REG_SZ;
    unsafe { RegGetValueW(HKEY_CURRENT_USER, RUN_KEY, RUN_NAME, kind, None, None, None) }.is_ok()
}

pub fn set_starts_with_windows(on: bool) {
    unsafe {
        if !on {
            let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN_KEY, RUN_NAME);
        } else if let Ok(program) = std::env::current_exe() {
            let command = HSTRING::from(format!("\"{}\"", program.display()));
            let bytes = (command.len() as u32 + 1) * 2;
            let data = Some(command.as_ptr() as *const _);
            let _ = RegSetKeyValueW(HKEY_CURRENT_USER, RUN_KEY, RUN_NAME, REG_SZ.0, data, bytes);
        }
    }
}
