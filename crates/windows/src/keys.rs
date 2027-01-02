//! Counts how many keys were pressed, to know whether a field already shows all that was typed.
//!
//! Chat apps and browsers tell other programs about a letter a moment after it was typed. Changing
//! the text in that moment would hit the wrong letters. Only the numbers are kept, never which keys
//! it were, apart from how many of them were the space bar. That one ends a word.

use std::sync::atomic::{AtomicIsize, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::SystemInformation::GetTickCount;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Input::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{Result, w};

/// Marks the keys that Oopskey itself presses, which don't count.
pub const OWN: usize = 0x4F6F_7073;

#[derive(Default)]
struct Counts {
    letters: AtomicUsize,
    spaces: AtomicUsize,
    after_space: AtomicUsize,
    in_a_row: AtomicUsize,
    backspaces: AtomicUsize,
    others: AtomicUsize,
    /// When the last one was pressed, as `GetTickCount` has it.
    last: AtomicU32,
    window: AtomicIsize,
    /// Called right after the space bar was pressed.
    at_space: OnceLock<Box<dyn Fn() + Send + Sync>>,
}

/// Asks the window to count all keys that are waiting for it.
const WM_CATCH_UP: u32 = WM_APP;

#[derive(Clone)]
pub struct Keys(Arc<Counts>);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pressed {
    /// Keys that type one character each.
    pub letters: usize,
    /// How many of these were spaces.
    pub spaces: usize,
    /// How many keys of any kind came after the last space.
    pub after_space: usize,
    /// How many letters came one after the other, with no other key since.
    pub in_a_row: usize,
    /// How often Backspace alone was pressed, which takes one character away.
    pub backspaces: usize,
    /// All that may do anything else, such as the arrows.
    pub others: usize,
}

impl Keys {
    /// Starts to count, on a thread of its own, which also calls `at_space` after each space.
    pub fn watch(at_space: impl Fn() + Send + Sync + 'static) -> Option<Self> {
        let keys = Self(Arc::default());
        let _ = keys.0.at_space.set(Box::new(at_space));
        let (sender, receiver) = std::sync::mpsc::channel();
        let counts = keys.clone();
        std::thread::spawn(move || unsafe {
            let Ok(window) = listen() else { return };
            SetWindowLongPtrW(window, GWLP_USERDATA, Arc::into_raw(counts.0) as isize);
            let _ = sender.send(window.0 as isize);
            let mut message = MSG::default();
            while GetMessageW(&mut message, None, 0, 0).as_bool() {
                DispatchMessageW(&message);
            }
        });
        keys.0.window.store(receiver.recv().ok()?, Ordering::SeqCst);
        Some(keys)
    }

    /// Counts no more, and Windows no longer tells this program about keys.
    pub fn stop(self) {
        let window = HWND(self.0.window.load(Ordering::SeqCst) as *mut _);
        unsafe { SendMessageW(window, WM_CLOSE, None, None) };
    }

    /// What was pressed until this moment.
    pub fn pressed(&self) -> Pressed {
        let window = HWND(self.0.window.load(Ordering::SeqCst) as *mut _);
        // Its thread may not have come to the last keys yet.
        unsafe { SendMessageW(window, WM_CATCH_UP, None, None) };
        Pressed {
            letters: self.0.letters.load(Ordering::SeqCst),
            spaces: self.0.spaces.load(Ordering::SeqCst),
            after_space: self.0.after_space.load(Ordering::SeqCst),
            in_a_row: self.0.in_a_row.load(Ordering::SeqCst),
            backspaces: self.0.backspaces.load(Ordering::SeqCst),
            others: self.0.others.load(Ordering::SeqCst),
        }
    }

    pub fn since_last(&self) -> Duration {
        let now = unsafe { GetTickCount() };
        Duration::from_millis(now.wrapping_sub(self.0.last.load(Ordering::SeqCst)) as u64)
    }
}

impl Counts {
    unsafe fn count(&self, input: HRAWINPUT) {
        let mut data = RAWINPUT::default();
        let mut size = size_of::<RAWINPUT>() as u32;
        let header = size_of::<RAWINPUTHEADER>() as u32;
        let target = &mut data as *mut RAWINPUT as *mut _;
        let copied = unsafe { GetRawInputData(input, RID_INPUT, Some(target), &mut size, header) };
        if copied == u32::MAX || data.header.dwType != RIM_TYPEKEYBOARD.0 {
            return;
        }
        let key = unsafe { data.data.keyboard };
        if key.Flags as u32 & RI_KEY_BREAK != 0 || key.ExtraInformation as usize == OWN {
            return;
        }
        let holds = |key: VIRTUAL_KEY| unsafe { GetAsyncKeyState(key.0 as i32) } < 0;
        // AltGr types characters and counts as Ctrl and Alt together.
        let is_shortcut = holds(VK_CONTROL) != holds(VK_MENU) || holds(VK_LWIN) || holds(VK_RWIN);
        let counter = match key.VKey {
            // Shift, Ctrl, Alt, Windows and the locks do nothing alone.
            0x10..=0x12 | 0x14 | 0x5B | 0x5C | 0x90 | 0x91 | 0xA0..=0xA5 | 0xFF => return,
            0x20 | 0x30..=0x5A | 0x60..=0x6F | 0xBA..=0xE2 | 0xE7 if !is_shortcut => &self.letters,
            0x08 if !is_shortcut => &self.backspaces,
            _ => &self.others,
        };
        self.last.store(unsafe { GetTickCount() }, Ordering::SeqCst);
        counter.fetch_add(1, Ordering::SeqCst);
        if std::ptr::eq(counter, &self.letters) {
            self.in_a_row.fetch_add(1, Ordering::SeqCst);
        } else {
            self.in_a_row.store(0, Ordering::SeqCst);
        }
        if key.VKey == VK_SPACE.0 && !is_shortcut {
            self.spaces.fetch_add(1, Ordering::SeqCst);
            self.after_space.store(0, Ordering::SeqCst);
            if let Some(at_space) = self.at_space.get() {
                at_space();
            }
        } else {
            self.after_space.fetch_add(1, Ordering::SeqCst);
        }
    }
}

/// A window that nobody sees and that hears about every key.
unsafe fn listen() -> Result<HWND> {
    unsafe extern "system" fn procedure(window: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        unsafe {
            let counts = GetWindowLongPtrW(window, GWLP_USERDATA) as *const Counts;
            match m {
                WM_INPUT => {
                    if let Some(counts) = counts.as_ref() {
                        counts.count(HRAWINPUT(l.0 as *mut _));
                    }
                }
                WM_DESTROY => {
                    let _ = register(RIDEV_REMOVE, HWND::default());
                    SetWindowLongPtrW(window, GWLP_USERDATA, 0);
                    if !counts.is_null() {
                        drop(Arc::from_raw(counts));
                    }
                    PostQuitMessage(0);
                }
                WM_CATCH_UP => {
                    let mut message = MSG::default();
                    let filter = (WM_INPUT, WM_INPUT, PM_REMOVE);
                    while PeekMessageW(&mut message, None, filter.0, filter.1, filter.2).as_bool() {
                        DispatchMessageW(&message);
                    }
                }
                _ => {}
            }
            DefWindowProcW(window, m, w, l)
        }
    }
    unsafe {
        let name = w!("OopskeyKeys");
        let class =
            WNDCLASSW { lpszClassName: name, lpfnWndProc: Some(procedure), ..Default::default() };
        RegisterClassW(&class);
        let (style, parent) = (WINDOW_STYLE(0), Some(HWND_MESSAGE));
        let window = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            name,
            name,
            style,
            0,
            0,
            0,
            0,
            parent,
            None,
            None,
            None,
        )?;
        register(RIDEV_INPUTSINK, window)?;
        Ok(window)
    }
}

/// Starts or stops hearing about all keyboards.
unsafe fn register(flags: RAWINPUTDEVICE_FLAGS, window: HWND) -> Result<()> {
    let keyboard =
        RAWINPUTDEVICE { usUsagePage: 1, usUsage: 6, dwFlags: flags, hwndTarget: window };
    unsafe { RegisterRawInputDevices(&[keyboard], size_of::<RAWINPUTDEVICE>() as u32) }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A key that no keyboard has and no program uses.
    fn press_f24() {
        let key = |flags| INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT { wVk: VK_F24, dwFlags: flags, ..Default::default() },
            },
        };
        let keys = [key(KEYBD_EVENT_FLAGS(0)), key(KEYEVENTF_KEYUP)];
        unsafe { SendInput(&keys, size_of::<INPUT>() as i32) };
        std::thread::sleep(Duration::from_millis(200));
    }

    #[test]
    fn counts_only_until_it_is_stopped() {
        // The second time shows that it can start again.
        for _ in 0..2 {
            let keys = Keys::watch(|| {}).unwrap();
            let before = keys.pressed().others;
            press_f24();
            assert!(keys.pressed().others > before);
            let counts = keys.0.clone();
            keys.stop();
            let before = counts.others.load(Ordering::SeqCst);
            press_f24();
            assert_eq!(counts.others.load(Ordering::SeqCst), before);
            assert_eq!(Arc::strong_count(&counts), 1);
        }
    }
}
