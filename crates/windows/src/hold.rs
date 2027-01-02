//! Keeps the person's keys back for the moment in which Oopskey presses its own.
//!
//! Windows promises that keys sent together stay together, but not while any program has a keyboard
//! hook, as Beckon and AutoHotkey do. Then a letter typed in that moment lands inside the
//! correction. Here it waits, and is pressed again right behind it. Nothing is kept after that.

use std::cell::RefCell;
use std::sync::mpsc::channel;
use std::thread::JoinHandle;
use std::time::Duration;

use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::keys::OWN;

/// Marks the keys that were kept back. Unlike Oopskey's own ones, they count as typed.
const KEPT: usize = OWN + 1;
/// Whatever happens, the keyboard works again after this many milliseconds.
const LONGEST: u32 = 800;

thread_local! {
    static WAITING: RefCell<Vec<INPUT>> = const { RefCell::new(Vec::new()) };
}

/// Keys wait until this is dropped.
pub struct Hold {
    thread: u32,
    handle: Option<JoinHandle<()>>,
}

impl Hold {
    /// `None` if Windows doesn't allow it. Then corrections work as well as they can without.
    pub fn start() -> Option<Self> {
        let (sender, receiver) = channel();
        // Windows asks this thread about each key, so it must not be one that is busy.
        let handle = std::thread::spawn(move || unsafe {
            let Ok(hook) = SetWindowsHookExW(WH_KEYBOARD_LL, Some(keep), None, 0) else { return };
            SetTimer(None, 0, LONGEST, None);
            let mut message = MSG::default();
            // Creates the queue, so that the end can be announced from here on.
            let _ = PeekMessageW(&mut message, None, WM_APP, WM_APP, PM_NOREMOVE);
            let _ = sender.send(GetCurrentThreadId());
            while GetMessageW(&mut message, None, 0, 0).as_bool() && message.message != WM_TIMER {}
            // More may come while these are pressed. They have to stay behind them.
            loop {
                let keys = WAITING.take();
                if keys.is_empty() {
                    break;
                }
                SendInput(&keys, size_of::<INPUT>() as i32);
            }
            let _ = UnhookWindowsHookEx(hook);
            // One may have come at the very last moment.
            let keys = WAITING.take();
            if !keys.is_empty() {
                SendInput(&keys, size_of::<INPUT>() as i32);
            }
        });
        Some(Self { thread: receiver.recv().ok()?, handle: Some(handle) })
    }

    /// Also waits for keys that are still on their way to the app. This counts as input for Windows, so
    /// it is not for those who ask how long ago the last one was.
    pub fn start_behind_others() -> Option<Self> {
        let hold = Self::start()?;
        let_others_finish();
        Some(hold)
    }
}

/// Another program's hook may still have a key that was pressed before this one was there. Each hook
/// is asked about one key after the other, so once this one is through, all before it are as well.
fn let_others_finish() {
    // It stands for no key, and is only released, never pressed.
    let nothing = INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(0xE8),
                dwFlags: KEYEVENTF_KEYUP,
                dwExtraInfo: OWN,
                ..Default::default()
            },
        },
    };
    unsafe { SendInput(&[nothing], size_of::<INPUT>() as i32) };
    // From the last hook to the app it is only a step.
    std::thread::sleep(Duration::from_millis(1));
}

impl Drop for Hold {
    fn drop(&mut self) {
        // It has already ended if this took too long.
        let _ = unsafe { PostThreadMessageW(self.thread, WM_QUIT, WPARAM(0), LPARAM(0)) };
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

unsafe extern "system" fn keep(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        if code == HC_ACTION as i32 {
            let key = &*(l.0 as *const KBDLLHOOKSTRUCT);
            if key.dwExtraInfo != OWN && key.dwExtraInfo != KEPT {
                WAITING.with_borrow_mut(|waiting| waiting.push(again(key)));
                return LRESULT(1);
            }
        }
        CallNextHookEx(None, code, w, l)
    }
}

/// The same key, to be pressed or released later.
fn again(key: &KBDLLHOOKSTRUCT) -> INPUT {
    let mut flags = KEYBD_EVENT_FLAGS(0);
    if key.flags.contains(LLKHF_EXTENDED) {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    if key.flags.contains(LLKHF_UP) {
        flags |= KEYEVENTF_KEYUP;
    }
    let mut vk = VIRTUAL_KEY(key.vkCode as u16);
    if vk == VK_PACKET {
        // A character without a key, as from a screen keyboard.
        vk = VIRTUAL_KEY(0);
        flags |= KEYEVENTF_UNICODE;
    }
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: key.scanCode as u16,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: KEPT,
            },
        },
    }
}
