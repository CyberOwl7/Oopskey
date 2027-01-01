//! Small questions to Windows.

use std::path::{Path, PathBuf};
use std::time::Duration;

use oopskey_core::Layout;
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Registry::*;
use windows::Win32::System::SystemInformation::GetTickCount;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Controls::{EM_GETSEL, EM_SETSEL};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetKeyboardLayout, GetLastInputInfo, LASTINPUTINFO, VK_CONTROL, VK_LBUTTON,
    VK_LWIN, VK_MENU, VK_RBUTTON, VK_RWIN, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GUITHREADINFO, GetClassNameW, GetForegroundWindow, GetGUIThreadInfo, GetWindowThreadProcessId,
    SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_USER,
};
use windows::core::{HSTRING, PCWSTR, PWSTR, w};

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

/// The program file name of a process, such as "notepad.exe".
pub fn program_name(process: u32) -> Option<String> {
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, process).ok()?;
        let mut path = [0u16; 1024];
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

/// Whether any key is held right now. It doesn't matter which one.
pub fn holds_key() -> bool {
    (8..255).any(|key| unsafe { GetAsyncKeyState(key) } < 0)
}

/// The rich text box that has the focus, such as the one in Notepad.
fn rich_text_box() -> Option<HWND> {
    unsafe {
        let size = size_of::<GUITHREADINFO>() as u32;
        let mut info = GUITHREADINFO { cbSize: size, ..Default::default() };
        GetGUIThreadInfo(0, &mut info).ok()?;
        let mut name = [0u16; 64];
        let length = GetClassNameW(info.hwndFocus, &mut name) as usize;
        let name = String::from_utf16_lossy(&name[..length]).to_lowercase();
        name.contains("richedit").then_some(info.hwndFocus)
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
    if let Some(window) = rich_text_box() {
        ask(window, EM_STOPGROUPTYPING, 0, 0);
    }
}

/// Selects this many characters before the caret of a rich text box.
pub fn select_before_caret(count: usize) -> bool {
    let Some(window) = rich_text_box() else { return false };
    // The start and the end, or all ones if the text is too long for that.
    let selection =
        || ask(window, EM_GETSEL, 0, 0).map(|both| (both & 0xFFFF, both >> 16 & 0xFFFF));
    let Some((start, end)) = selection() else { return false };
    if start != end || end == 0xFFFF || count > end {
        return false;
    }
    ask(window, EM_SETSEL, end - count, end as isize);
    selection() == Some((end - count, end))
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

/// The part of the screen at a point that the taskbar leaves free.
pub fn work_area(point: POINT) -> RECT {
    let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    unsafe {
        let monitor = MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST);
        let _ = GetMonitorInfoW(monitor, &mut info);
    }
    info.rcWork
}

pub fn uses_dark_theme() -> bool {
    let mut light = 1u32;
    let mut size = size_of::<u32>() as u32;
    let key = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");
    unsafe {
        let _ = RegGetValueW(
            HKEY_CURRENT_USER,
            key,
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut light as *mut u32 as *mut _),
            Some(&mut size),
        );
    }
    light == 0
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
