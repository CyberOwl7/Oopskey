use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::built_in::Before;

/// Whether the app's windows are dark or light.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Look {
    /// As Windows is set.
    #[default]
    System,
    Dark,
    Light,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settings {
    #[serde(default = "yes")]
    pub german: bool,
    #[serde(default = "yes")]
    pub english: bool,
    /// Also show changes that are only likely to be right.
    #[serde(default)]
    pub unsure_suggestions: bool,
    /// Correct certain mistakes while typing, without asking.
    #[serde(default)]
    pub auto_correct: bool,
    /// Turn off the spellcheck of Windows, browsers and other programs.
    #[serde(default)]
    pub turn_off_built_in: bool,
    /// Do nothing in windows that Beckon says are games.
    #[serde(default = "yes")]
    pub pause_in_games: bool,
    /// Program file names that Oopskey leaves alone.
    #[serde(default = "default_excluded")]
    pub excluded_apps: Vec<String>,
    #[serde(default)]
    pub theme: Look,
    /// Which of the `LATER_EXCLUDED` apps were added already. The person may have removed them since.
    #[serde(default)]
    pub excluded_version: usize,
    /// Opens the mistake nearest the caret, as `Shortcut` reads it. Empty for none.
    #[serde(default = "default_shortcut")]
    pub shortcut: String,
}

fn yes() -> bool {
    true
}

fn default_shortcut() -> String {
    "Ctrl+Alt+O".to_owned()
}

fn default_excluded() -> Vec<String> {
    // Terminals hold commands rather than prose, and password managers hold secrets.
    [
        "windowsterminal.exe",
        "conhost.exe",
        "openconsole.exe",
        "cmd.exe",
        "powershell.exe",
        "pwsh.exe",
        "wezterm-gui.exe",
        "alacritty.exe",
        "mintty.exe",
        "putty.exe",
        "keepass.exe",
        "keepassxc.exe",
        "1password.exe",
        "bitwarden.exe",
    ]
    .iter()
    .chain(LATER_EXCLUDED.iter().copied().flatten())
    .map(|app| (*app).to_owned())
    .collect()
}

/// Apps of the same kinds that came to the list later. Each group is added once to the settings of those
/// who have an older list.
const LATER_EXCLUDED: &[&[&str]] = &[&[
    "enpass.exe",
    "nordpass.exe",
    "protonpass.exe",
    "tabby.exe",
    "hyper.exe",
    "kitty.exe",
    // Where Windows itself asks for a password or a PIN.
    "credentialuibroker.exe",
]];

impl Default for Settings {
    fn default() -> Self {
        Self {
            german: true,
            english: true,
            unsure_suggestions: false,
            auto_correct: false,
            turn_off_built_in: false,
            pause_in_games: true,
            excluded_apps: default_excluded(),
            excluded_version: LATER_EXCLUDED.len(),
            theme: Look::default(),
            shortcut: default_shortcut(),
        }
    }
}

impl Settings {
    pub fn is_excluded(&self, app: &str) -> bool {
        self.excluded_apps.iter().any(|a| a.eq_ignore_ascii_case(app))
    }

    pub fn toggle_excluded(&mut self, app: &str) {
        if self.is_excluded(app) {
            self.excluded_apps.retain(|a| !a.eq_ignore_ascii_case(app));
        } else {
            self.excluded_apps.push(app.to_lowercase());
        }
    }

    fn add_later_excluded(&mut self) {
        for app in LATER_EXCLUDED.iter().skip(self.excluded_version).copied().flatten() {
            if !self.is_excluded(app) {
                self.excluded_apps.push((*app).to_owned());
            }
        }
        self.excluded_version = self.excluded_version.max(LATER_EXCLUDED.len());
    }
}

/// The folder with the user's settings, personal dictionary and ignore list.
#[derive(Debug, Clone)]
pub struct Store {
    folder: PathBuf,
}

impl Store {
    pub fn new(folder: impl Into<PathBuf>) -> Self {
        Self { folder: folder.into() }
    }

    pub fn dictionary_path(&self) -> PathBuf {
        self.folder.join("dictionary.txt")
    }

    fn settings_path(&self) -> PathBuf {
        self.folder.join("settings.json")
    }

    fn ignored_path(&self) -> PathBuf {
        self.folder.join("ignored.txt")
    }

    /// Reads the settings, or the usual ones when there are none. A file that can't be read as
    /// settings is kept under another name, so saving never destroys a hand edit.
    pub fn settings(&self) -> Settings {
        let mut settings: Settings = read_json(&self.settings_path()).unwrap_or_default();
        settings.add_later_excluded();
        settings
    }

    pub fn save_settings(&self, settings: &Settings) -> io::Result<()> {
        let json = serde_json::to_string_pretty(settings).map_err(io::Error::other)?;
        write_whole(&self.settings_path(), &json)
    }

    /// The personal dictionary: one word on each line.
    pub fn words(&self) -> Vec<String> {
        lines(&self.dictionary_path()).unwrap_or_default()
    }

    pub fn add_word(&self, word: &str) -> io::Result<()> {
        add_line(&self.dictionary_path(), word)
    }

    pub fn remove_word(&self, word: &str) -> io::Result<()> {
        remove_line(&self.dictionary_path(), word)
    }

    fn before_path(&self) -> PathBuf {
        self.folder.join("built-in-spellcheck.json")
    }

    /// How the spellcheck of other programs was before Oopskey turned it off.
    pub fn before(&self) -> Before {
        read_json(&self.before_path()).unwrap_or_default()
    }

    pub fn save_before(&self, before: &Before) -> io::Result<()> {
        if before.is_empty() {
            return match fs::remove_file(self.before_path()) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
                _ => Ok(()),
            };
        }
        let json = serde_json::to_string_pretty(before).map_err(io::Error::other)?;
        write_whole(&self.before_path(), &json)
    }

    pub fn folder(&self) -> &Path {
        &self.folder
    }

    pub fn ignored(&self) -> Vec<String> {
        lines(&self.ignored_path()).unwrap_or_default()
    }

    pub fn ignore(&self, key: &str) -> io::Result<()> {
        add_line(&self.ignored_path(), key)
    }

    pub fn stop_ignoring(&self, key: &str) -> io::Result<()> {
        remove_line(&self.ignored_path(), key)
    }
}

/// What a file holds, or None if there is no such file or it makes no sense. In that case it is kept
/// under another name, because the next save replaces it.
fn read_json<T: for<'a> Deserialize<'a>>(path: &Path) -> Option<T> {
    match read(path) {
        Ok(text) if text.is_empty() => None,
        Ok(text) => serde_json::from_str(&text).ok().or_else(|| {
            let _ = fs::rename(path, path.with_extension("broken.json"));
            None
        }),
        Err(_) => {
            // Something may keep it from being read for now. What it holds must not be lost.
            let _ = fs::copy(path, path.with_extension("broken.json"));
            None
        }
    }
}

/// Reads a text file that people may have edited by hand, in whatever way their editor wrote it.
/// A file that isn't there is empty.
fn read(path: &Path) -> io::Result<String> {
    let bytes = match patiently(|| fs::read(path)) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(String::new()),
        bytes => bytes?,
    };
    let utf16 = |unit: fn([u8; 2]) -> u16| {
        let units: Vec<u16> = bytes[2..].as_chunks().0.iter().map(|two| unit(*two)).collect();
        String::from_utf16_lossy(&units)
    };
    Ok(match bytes.as_slice() {
        [0xFF, 0xFE, ..] => utf16(u16::from_le_bytes),
        [0xFE, 0xFF, ..] => utf16(u16::from_be_bytes),
        [0xEF, 0xBB, 0xBF, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        // Older editors write one byte for each letter, which has the same number as in Unicode.
        _ => String::from_utf8(bytes)
            .unwrap_or_else(|error| error.into_bytes().into_iter().map(char::from).collect()),
    })
}

fn lines(path: &Path) -> io::Result<Vec<String>> {
    let text = read(path)?;
    let lines = text.lines().map(str::trim).filter(|line| !line.is_empty());
    Ok(lines.map(str::to_owned).collect())
}

/// Two threads add words. Without this, one of them could write over what the other has just added.
fn alone() -> MutexGuard<'static, ()> {
    static CHANGING: Mutex<()> = Mutex::new(());
    CHANGING.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Fails, and changes nothing, if the lines that are there can't be read.
fn add_line(path: &Path, line: &str) -> io::Result<()> {
    let _alone = alone();
    let line = line.replace(['\r', '\n'], " ");
    let mut all = lines(path)?;
    if all.iter().any(|l| l == line.trim()) {
        return Ok(());
    }
    all.push(line.trim().to_owned());
    write_whole(path, &(all.join("\n") + "\n"))
}

fn remove_line(path: &Path, line: &str) -> io::Result<()> {
    let _alone = alone();
    let text: String =
        lines(path)?.iter().filter(|l| *l != line).map(|l| format!("{l}\n")).collect();
    write_whole(path, &text)
}

/// Writes beside the target and renames, so a crash or a power cut can't leave half a file.
pub(crate) fn write_whole(path: &Path, text: &str) -> io::Result<()> {
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    let temporary = path.with_extension("tmp");
    let write = || {
        let mut file = File::create(&temporary)?;
        file.write_all(text.as_bytes())?;
        // Otherwise the new name may reach the disk before the text does.
        file.sync_all()
    };
    let result = write().and_then(|()| patiently(|| fs::rename(&temporary, path)));
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

/// Virus scanners and backups keep a file for themselves for a moment.
fn patiently<T>(mut attempt: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    for wait in [5, 20, 80] {
        match attempt() {
            Err(error) if error.kind() != io::ErrorKind::NotFound => {
                std::thread::sleep(Duration::from_millis(wait));
            }
            result => return result,
        }
    }
    attempt()
}
