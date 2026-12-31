//! Asks Beckon, the taskbar replacement, whether a window is a game. Both run on the same PC, and
//! the question is a plain window message. Without Beckon nothing counts as a game.

use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, RegisterWindowMessageW, SMTO_ABORTIFHUNG, SendMessageTimeoutW,
};
use windows::core::w;

/// How long Beckon may take to answer, in milliseconds.
const PATIENCE: u32 = 100;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    Game,
    NoGame,
    /// Beckon runs, but is from before it could tell.
    TooOld,
    /// Beckon runs, but is too busy to answer in time.
    Busy,
    NotRunning,
}

pub fn ask(window: isize) -> Answer {
    unsafe {
        let Ok(beckon) = FindWindowW(w!("Beckon.Main"), None) else {
            return Answer::NotRunning;
        };
        let question = RegisterWindowMessageW(w!("Beckon.IsGame"));
        let (window, none) = (WPARAM(window as usize), LPARAM(0));
        let mut answer = 0usize;
        let flags = SMTO_ABORTIFHUNG;
        let place = Some(&raw mut answer);
        if SendMessageTimeoutW(beckon, question, window, none, flags, PATIENCE, place).0 == 0 {
            return Answer::Busy;
        }
        match answer {
            2 => Answer::Game,
            1 => Answer::NoGame,
            _ => Answer::TooOld,
        }
    }
}

/// Whether Beckon can tell games apart at all.
pub fn state() -> Answer {
    ask(0)
}
