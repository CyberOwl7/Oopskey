//! Counts how many keys were pressed, to know whether a field already shows all that was typed.
//!
//! Chat apps and browsers tell other programs about a letter a moment after it was typed. Changing
//! the text in that moment would hit the wrong letters. Only the numbers are kept, never which keys
//! it were.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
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
    others: AtomicUsize,
    /// When the last one was pressed, as `GetTickCount` has it.
    last: AtomicU32,
}

#[derive(Clone)]
pub struct Keys(Arc<Counts>);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pressed {
    /// Keys that type one character each.
    pub letters: usize,
    /// All that may do anything else, such as Backspace and the arrows.
    pub others: usize,
}

impl Keys {
    /// Starts to count, on a thread of its own.
    pub fn watch() -> Option<Self> {
        let keys = Self(Arc::default());
        let (sender, receiver) = std::sync::mpsc::channel();
        let counts = keys.clone();
        std::thread::spawn(move || unsafe {
            let window = listen();
            let _ = sender.send(window.is_ok());
            if window.is_err() {
                return;
            }
            let mut message = MSG::default();
            while GetMessageW(&mut message, None, 0, 0).as_bool() {
                if message.message == WM_INPUT {
                    counts.count(HRAWINPUT(message.lParam.0 as *mut _));
                }
                DispatchMessageW(&message);
            }
        });
        receiver.recv().is_ok_and(|works| works).then_some(keys)
    }

    pub fn pressed(&self) -> Pressed {
        Pressed {
            letters: self.0.letters.load(Ordering::SeqCst),
            others: self.0.others.load(Ordering::SeqCst),
        }
    }

    pub fn since_last(&self) -> Duration {
        let now = unsafe { GetTickCount() };
        Duration::from_millis(now.wrapping_sub(self.0.last.load(Ordering::SeqCst)) as u64)
    }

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
            0x20 | 0x30..=0x5A | 0x60..=0x6F | 0xBA..=0xE2 | 0xE7 if !is_shortcut => {
                &self.0.letters
            }
            _ => &self.0.others,
        };
        self.0.last.store(unsafe { GetTickCount() }, Ordering::SeqCst);
        counter.fetch_add(1, Ordering::SeqCst);
    }
}

/// A window that nobody sees and that hears about every key.
unsafe fn listen() -> Result<HWND> {
    unsafe extern "system" fn procedure(window: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        unsafe { DefWindowProcW(window, m, w, l) }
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
        let keyboard = RAWINPUTDEVICE {
            usUsagePage: 1,
            usUsage: 6,
            dwFlags: RIDEV_INPUTSINK,
            hwndTarget: window,
        };
        RegisterRawInputDevices(&[keyboard], size_of::<RAWINPUTDEVICE>() as u32)?;
        Ok(window)
    }
}
