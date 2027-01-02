//! Keeps the spellcheck of Windows, browsers and other programs off while the person wants that,
//! on a thread of its own.

use std::fs::File;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use oopskey_core::Store;
use oopskey_core::built_in::{self, Before, Left, Profile};
use windows::Win32::System::Registry::*;
use windows::core::{HSTRING, PCWSTR, w};

const TABLET: PCWSTR = w!("Software\\Microsoft\\TabletTip\\1.7");
const INPUT: PCWSTR = w!("Software\\Microsoft\\Input\\Settings");
/// What Windows has under Time & language > Typing: "Autocorrect misspelled words", "Highlight
/// misspelled words" and "Show text suggestions when typing on the physical keyboard".
const TYPING: [(PCWSTR, &str); 3] = [
    (TABLET, "EnableAutocorrection"),
    (TABLET, "EnableSpellchecking"),
    (INPUT, "EnableHwkbTextPrediction"),
];

/// How often to see whether a program has closed. Some are opened again right away.
const SOON: Duration = Duration::from_secs(1);
/// How often to look for new programs and profiles.
const LATER: Duration = Duration::from_secs(60);

pub struct BuiltIn {
    wanted: Sender<bool>,
    left: Arc<Mutex<Left>>,
}

impl BuiltIn {
    /// `notify` is called when other programs are left than before.
    pub fn start(store: Store, off: bool, notify: impl Fn() + Send + 'static) -> Self {
        let (wanted, inbox) = channel();
        let left = Arc::new(Mutex::new(Left::default()));
        let shared = left.clone();
        std::thread::spawn(move || run(&store, off, &inbox, &shared, notify));
        Self { wanted, left }
    }

    pub fn turn_off(&self, off: bool) {
        let _ = self.wanted.send(off);
    }

    /// The programs that the change hasn't reached.
    pub fn left(&self) -> Left {
        self.left.lock().unwrap().clone()
    }
}

/// Puts everything back once, for good. These programs have to close first.
pub fn restore(store: &Store) -> Left {
    let mut before = store.before();
    let (roaming, local) = folders();
    let remember = |before: &Before| store.save_before(before).is_ok();
    apply_to_windows(false, &mut before, remember);
    let profiles = built_in::profiles(&roaming, &local);
    built_in::apply(false, &profiles, &mut before, is_running, remember)
}

/// Where programs keep their data.
fn folders() -> (PathBuf, PathBuf) {
    let folder = |name| PathBuf::from(std::env::var_os(name).unwrap_or_default());
    (folder("APPDATA"), folder("LOCALAPPDATA"))
}

fn run(
    store: &Store,
    mut off: bool,
    inbox: &Receiver<bool>,
    shared: &Mutex<Left>,
    notify: impl Fn(),
) {
    let (roaming, local) = folders();
    let mut before = store.before();
    let mut profiles: Vec<Profile> = Vec::new();
    let mut looked: Option<Instant> = None;
    loop {
        if off || !before.is_empty() {
            if looked.is_none_or(|at| at.elapsed() >= LATER) {
                profiles = built_in::profiles(&roaming, &local);
                looked = Some(Instant::now());
            }
            let remember = |before: &Before| store.save_before(before).is_ok();
            apply_to_windows(off, &mut before, remember);
            let left = built_in::apply(off, &profiles, &mut before, is_running, remember);
            let is_new = *shared.lock().unwrap() != left;
            if is_new {
                *shared.lock().unwrap() = left;
                notify();
            }
        }
        let is_waiting = *shared.lock().unwrap() != Left::default();
        let next = match (is_waiting, off || !before.is_empty()) {
            (true, _) => inbox.recv_timeout(SOON),
            (false, true) => inbox.recv_timeout(LATER),
            (false, false) => inbox.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        match next {
            Ok(wanted) => (off, looked) = (wanted, None),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

/// These programs let nobody else write to their lock file while they run. Reading may work.
fn is_running(lock: &Path) -> bool {
    File::options().write(true).open(lock).is_err_and(|error| error.kind() != ErrorKind::NotFound)
}

fn apply_to_windows(off: bool, before: &mut Before, remember: impl Fn(&Before) -> bool) {
    for (key, name) in TYPING {
        let now = typing_value(key, name);
        if off && now != Some(0) {
            if !before.windows.contains_key(name) {
                before.windows.insert(name.to_owned(), now);
                if !remember(before) {
                    before.windows.remove(name);
                    continue;
                }
            }
            set_typing_value(key, name, Some(0));
        } else if !off && let Some(old) = before.windows.remove(name) {
            // Someone may have turned it on again already. Then that stays.
            if now == Some(0) {
                set_typing_value(key, name, old);
            }
            remember(before);
        }
    }
}

fn typing_value(key: PCWSTR, name: &str) -> Option<u32> {
    let (mut value, mut size) = (0u32, size_of::<u32>() as u32);
    let (name, data) = (HSTRING::from(name), Some(&raw mut value as *mut _));
    let kind = RRF_RT_REG_DWORD;
    unsafe { RegGetValueW(HKEY_CURRENT_USER, key, &name, kind, None, data, Some(&mut size)) }
        .is_ok()
        .then_some(value)
}

fn set_typing_value(key: PCWSTR, name: &str, value: Option<u32>) {
    let name = HSTRING::from(name);
    unsafe {
        if let Some(value) = value {
            let data = Some(&raw const value as *const _);
            let size = size_of::<u32>() as u32;
            let kind = REG_DWORD.0;
            let _ = RegSetKeyValueW(HKEY_CURRENT_USER, key, &name, kind, data, size);
        } else {
            let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, key, &name);
        }
    }
}
