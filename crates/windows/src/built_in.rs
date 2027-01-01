//! Keeps the spellcheck of Windows, browsers and other programs off while the person wants that,
//! on a thread of its own.

use std::fs::File;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use oopskey_core::Store;
use oopskey_core::built_in::{self, Before, Profile};
use windows::Win32::System::Registry::*;
use windows::core::{HSTRING, PCWSTR, w};

/// "Autocorrect misspelled words" and "Highlight misspelled words" under Time & language > Typing.
const TYPING_KEY: PCWSTR = w!("Software\\Microsoft\\TabletTip\\1.7");
const TYPING: [&str; 2] = ["EnableAutocorrection", "EnableSpellchecking"];

/// How often to see whether a program has closed. Some are opened again right away.
const SOON: Duration = Duration::from_secs(1);
/// How often to look for new programs and profiles.
const LATER: Duration = Duration::from_secs(60);

pub struct BuiltIn {
    wanted: Sender<bool>,
    waiting: Arc<Mutex<Vec<String>>>,
}

impl BuiltIn {
    /// `notify` is called when other programs are being waited for than before.
    pub fn start(store: Store, off: bool, notify: impl Fn() + Send + 'static) -> Self {
        let (wanted, inbox) = channel();
        let waiting = Arc::new(Mutex::new(Vec::new()));
        let shared = waiting.clone();
        std::thread::spawn(move || run(&store, off, &inbox, &shared, notify));
        Self { wanted, waiting }
    }

    pub fn turn_off(&self, off: bool) {
        let _ = self.wanted.send(off);
    }

    /// The programs that have to close before the change can reach them.
    pub fn waiting(&self) -> Vec<String> {
        self.waiting.lock().unwrap().clone()
    }
}

fn run(
    store: &Store,
    mut off: bool,
    inbox: &Receiver<bool>,
    shared: &Mutex<Vec<String>>,
    notify: impl Fn(),
) {
    let folder = |name| PathBuf::from(std::env::var_os(name).unwrap_or_default());
    let (roaming, local) = (folder("APPDATA"), folder("LOCALAPPDATA"));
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
            let waiting = built_in::apply(off, &profiles, &mut before, is_running, remember);
            let is_new = *shared.lock().unwrap() != waiting;
            if is_new {
                *shared.lock().unwrap() = waiting;
                notify();
            }
        }
        let is_waiting = !shared.lock().unwrap().is_empty();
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
    for name in TYPING {
        let now = typing_value(name);
        if off && now != Some(0) {
            if !before.windows.contains_key(name) {
                before.windows.insert(name.to_owned(), now);
                if !remember(before) {
                    before.windows.remove(name);
                    continue;
                }
            }
            set_typing_value(name, Some(0));
        } else if !off && let Some(old) = before.windows.remove(name) {
            // Someone may have turned it on again already. Then that stays.
            if now == Some(0) {
                set_typing_value(name, old);
            }
            remember(before);
        }
    }
}

fn typing_value(name: &str) -> Option<u32> {
    let (mut value, mut size) = (0u32, size_of::<u32>() as u32);
    let (name, data) = (HSTRING::from(name), Some(&raw mut value as *mut _));
    let kind = RRF_RT_REG_DWORD;
    unsafe { RegGetValueW(HKEY_CURRENT_USER, TYPING_KEY, &name, kind, None, data, Some(&mut size)) }
        .is_ok()
        .then_some(value)
}

fn set_typing_value(name: &str, value: Option<u32>) {
    let name = HSTRING::from(name);
    unsafe {
        if let Some(value) = value {
            let data = Some(&raw const value as *const _);
            let size = size_of::<u32>() as u32;
            let kind = REG_DWORD.0;
            let _ = RegSetKeyValueW(HKEY_CURRENT_USER, TYPING_KEY, &name, kind, data, size);
        } else {
            let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, TYPING_KEY, &name);
        }
    }
}
