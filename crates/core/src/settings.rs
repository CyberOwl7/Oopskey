use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum English {
    American,
    British,
    Canadian,
    Australian,
    Indian,
}

impl English {
    pub const ALL: [English; 5] = [
        English::American,
        English::British,
        English::Canadian,
        English::Australian,
        English::Indian,
    ];

    /// Picks from a locale name such as "en-GB". Anything unknown is American.
    pub fn from_locale(locale: &str) -> Self {
        match locale.rsplit(['-', '_']).next().unwrap_or("") {
            "GB" | "IE" | "NZ" | "ZA" => English::British,
            "CA" => English::Canadian,
            "AU" => English::Australian,
            "IN" => English::Indian,
            _ => English::American,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settings {
    pub english: English,
    /// Also show suggestions about wordiness and readability, not only mistakes.
    #[serde(default)]
    pub style_suggestions: bool,
    /// Program file names that Oopskey leaves alone.
    #[serde(default = "default_excluded")]
    pub excluded_apps: Vec<String>,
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

impl Settings {
    pub fn for_locale(locale: &str) -> Self {
        Self {
            english: English::from_locale(locale),
            style_suggestions: false,
            excluded_apps: default_excluded(),
        }
    }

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

    /// Reads the settings, or `fallback` when there are none. A file that can't be read as
    /// settings is kept under another name, so saving never destroys a hand edit.
    pub fn settings(&self, fallback: Settings) -> Settings {
        let path = self.settings_path();
        let Ok(text) = fs::read_to_string(&path) else {
            return fallback;
        };
        serde_json::from_str(&text).unwrap_or_else(|_| {
            let _ = fs::rename(&path, self.folder.join("settings.broken.json"));
            fallback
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

    pub fn ignored(&self) -> Vec<String> {
        lines(&self.ignored_path())
    }

    pub fn ignore(&self, key: &str) -> io::Result<()> {
        add_line(&self.ignored_path(), key)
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

/// Writes beside the target and renames, so a crash can't leave half a file.
fn write_whole(path: &Path, text: &str) -> io::Result<()> {
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    let temporary = path.with_extension("tmp");
    fs::write(&temporary, text)?;
    fs::rename(temporary, path)
}
