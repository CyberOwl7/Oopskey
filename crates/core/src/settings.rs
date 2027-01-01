use std::fs;
use std::io;
use std::path::{Path, PathBuf};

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
    .map(str::to_owned)
    .to_vec()
}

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
        let path = self.settings_path();
        let Ok(text) = fs::read_to_string(&path) else {
            return Settings::default();
        };
        serde_json::from_str(&text).unwrap_or_else(|_| {
            let _ = fs::rename(&path, self.folder.join("settings.broken.json"));
            Settings::default()
        })
    }

    pub fn save_settings(&self, settings: &Settings) -> io::Result<()> {
        let json = serde_json::to_string_pretty(settings).map_err(io::Error::other)?;
        write_whole(&self.settings_path(), &json)
    }

    /// The personal dictionary: one word on each line.
    pub fn words(&self) -> Vec<String> {
        lines(&self.dictionary_path())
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
        let text = fs::read_to_string(self.before_path()).unwrap_or_default();
        serde_json::from_str(&text).unwrap_or_default()
    }

    pub fn save_before(&self, before: &Before) -> io::Result<()> {
        if before.is_empty() {
            return fs::remove_file(self.before_path());
        }
        let json = serde_json::to_string_pretty(before).map_err(io::Error::other)?;
        write_whole(&self.before_path(), &json)
    }

    pub fn folder(&self) -> &Path {
        &self.folder
    }

    pub fn ignored(&self) -> Vec<String> {
        lines(&self.ignored_path())
    }

    pub fn ignore(&self, key: &str) -> io::Result<()> {
        add_line(&self.ignored_path(), key)
    }

    pub fn stop_ignoring(&self, key: &str) -> io::Result<()> {
        remove_line(&self.ignored_path(), key)
    }
}

fn lines(path: &Path) -> Vec<String> {
    let text = fs::read_to_string(path).unwrap_or_default();
    text.trim_start_matches('\u{feff}')
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_owned)
        .collect()
}

fn add_line(path: &Path, line: &str) -> io::Result<()> {
    let line = line.replace(['\r', '\n'], " ");
    let mut all = lines(path);
    if all.iter().any(|l| l == line.trim()) {
        return Ok(());
    }
    all.push(line.trim().to_owned());
    write_whole(path, &(all.join("\n") + "\n"))
}

fn remove_line(path: &Path, line: &str) -> io::Result<()> {
    let text: String =
        lines(path).iter().filter(|l| *l != line).map(|l| format!("{l}\n")).collect();
    write_whole(path, &text)
}

/// Writes beside the target and renames, so a crash can't leave half a file.
pub(crate) fn write_whole(path: &Path, text: &str) -> io::Result<()> {
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    let temporary = path.with_extension("tmp");
    fs::write(&temporary, text)?;
    fs::rename(temporary, path)
}
