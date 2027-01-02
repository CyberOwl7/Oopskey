//! Turns off the spellcheck that browsers and other programs bring along, so that mistakes aren't
//! marked twice. Chromium, Electron and Firefox keep that choice in a file of the profile. They
//! read it when they start and write over it while they run, so it can only change in between.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;

use crate::settings::write_whole;

/// How things were before Oopskey changed them. None where nothing was set.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Before {
    /// Values in the registry, by name.
    #[serde(default)]
    pub windows: BTreeMap<String, Option<u32>>,
    /// Profiles of programs, by the file that holds the choice.
    #[serde(default)]
    pub files: BTreeMap<PathBuf, Option<i64>>,
}

impl Before {
    pub fn is_empty(&self) -> bool {
        self.windows.is_empty() && self.files.is_empty()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Chromium,
    /// Signal goes by a choice of its own, and turns the one of Chromium on at every start.
    Signal,
    Firefox,
}

/// The programs whose spellcheck is not as wanted.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Left {
    /// They have to close first.
    pub open: Vec<String>,
    /// They turned it on again when they started, as Discord does.
    pub stubborn: Vec<String>,
}

/// One profile of one program.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Profile {
    /// What people call the program, more or less.
    pub program: String,
    /// The file that holds the choice.
    pub file: PathBuf,
    /// The file that the program keeps locked while it runs.
    pub lock: PathBuf,
    kind: Kind,
}

fn folders(path: &Path) -> Vec<PathBuf> {
    let entries = fs::read_dir(path).into_iter().flatten().flatten();
    let mut all: Vec<PathBuf> = entries.map(|e| e.path()).filter(|p| p.is_dir()).collect();
    all.sort();
    all
}

fn name(path: &Path) -> String {
    path.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

fn capitalized(name: &str) -> String {
    let mut letters = name.chars();
    letters.next().map(|first| first.to_uppercase().chain(letters).collect()).unwrap_or_default()
}

/// Finds every profile in the two folders where programs keep their data.
pub fn profiles(roaming: &Path, local: &Path) -> Vec<Profile> {
    let mut found = Vec::new();
    // Programs from the Store have a roaming folder of their own.
    let packages = folders(&local.join("Packages"));
    let stores = packages.iter().map(|package| package.join("LocalCache").join("Roaming"));
    for root in std::iter::once(roaming.to_owned()).chain(stores) {
        for folder in folders(&root) {
            if !chromium(&folder, &name(&folder), &mut found) {
                for inner in folders(&folder) {
                    chromium(&inner, &name(&inner), &mut found);
                }
            }
        }
        firefox(&root, &mut found);
    }
    // Browsers: "Google\Chrome\User Data", or without the company.
    for folder in folders(local) {
        chromium(&folder.join("User Data"), &name(&folder), &mut found);
        for inner in folders(&folder) {
            chromium(&inner.join("User Data"), &name(&inner), &mut found);
            // The Claude app: "Claude-Data\claude_pzs8sxrjxfjjc", named after its package.
            if let Some((program, _)) = name(&inner).split_once('_') {
                chromium(&inner, program, &mut found);
            }
        }
    }
    found
}

/// Adds the profiles in the data folder of a Chromium or Electron program. False if it isn't one.
fn chromium(data: &Path, program: &str, found: &mut Vec<Profile>) -> bool {
    if !data.join("Local State").is_file() {
        return false;
    }
    let program = capitalized(program);
    let own = data.join("ephemeral.json");
    if fs::read_to_string(&own).is_ok_and(|text| text.contains(SIGNAL)) {
        found.push(Profile { program, file: own, lock: data.join("lockfile"), kind: Kind::Signal });
        return true;
    }
    let places = std::iter::once(data.to_owned())
        .chain(folders(data))
        .chain(folders(&data.join("Partitions")));
    for file in places.map(|place| place.join("Preferences")).filter(|file| file.is_file()) {
        found.push(Profile {
            program: program.clone(),
            file,
            lock: data.join("lockfile"),
            kind: Kind::Chromium,
        });
    }
    true
}

fn firefox(roaming: &Path, found: &mut Vec<Profile>) {
    for profile in folders(&roaming.join("Mozilla").join("Firefox").join("Profiles")) {
        let file = profile.join("prefs.js");
        if file.is_file() {
            found.push(Profile {
                program: "Firefox".to_owned(),
                file,
                lock: profile.join("parent.lock"),
                kind: Kind::Firefox,
            });
        }
    }
}

const SIGNAL: &str = "\"spell-check\"";
const FIREFOX: &str = "user_pref(\"layout.spellcheckDefault\",";

impl Profile {
    /// What is set, with 0 for off. The outer None means that the file makes no sense.
    fn read(&self, text: &str) -> Option<Option<i64>> {
        match self.kind {
            Kind::Chromium => {
                let all: BTreeMap<String, &RawValue> = serde_json::from_str(text).ok()?;
                let Some(browser) = all.get("browser") else {
                    return Some(None);
                };
                let browser: BTreeMap<String, &RawValue> =
                    serde_json::from_str(browser.get()).ok()?;
                let value = browser.get("enable_spellchecking").map(|v| v.get());
                Some(value.and_then(|v| v.parse::<bool>().ok()).map(i64::from))
            }
            Kind::Signal => {
                let all: BTreeMap<String, &RawValue> = serde_json::from_str(text).ok()?;
                let value = all.get(SIGNAL.trim_matches('"')).map(|v| v.get());
                Some(value.and_then(|v| v.parse::<bool>().ok()).map(i64::from))
            }
            Kind::Firefox => {
                let line = text.lines().find_map(|line| line.trim().strip_prefix(FIREFOX));
                Some(line.and_then(|rest| rest.trim_end_matches([')', ';']).trim().parse().ok()))
            }
        }
    }

    /// The same file with another choice. Everything else stays exactly as it is.
    fn with(&self, text: &str, value: Option<i64>) -> Option<String> {
        match self.kind {
            Kind::Chromium => {
                let mut all: BTreeMap<String, Box<RawValue>> = serde_json::from_str(text).ok()?;
                let mut browser: BTreeMap<String, Box<RawValue>> = match all.get("browser") {
                    Some(browser) => serde_json::from_str(browser.get()).ok()?,
                    None => BTreeMap::new(),
                };
                let key = "enable_spellchecking".to_owned();
                match value {
                    Some(value) => {
                        let value = RawValue::from_string((value != 0).to_string()).ok()?;
                        browser.insert(key, value);
                    }
                    None => {
                        browser.remove(&key);
                    }
                }
                all.insert("browser".to_owned(), serde_json::value::to_raw_value(&browser).ok()?);
                serde_json::to_string(&all).ok()
            }
            Kind::Signal => {
                let mut all: BTreeMap<String, Box<RawValue>> = serde_json::from_str(text).ok()?;
                let key = SIGNAL.trim_matches('"').to_owned();
                match value {
                    Some(value) => {
                        let value = RawValue::from_string((value != 0).to_string()).ok()?;
                        all.insert(key, value);
                    }
                    None => {
                        all.remove(&key);
                    }
                }
                serde_json::to_string(&all).ok()
            }
            Kind::Firefox => {
                let keep = |line: &&str| !line.trim().starts_with(FIREFOX);
                let mut new: String = text.split_inclusive('\n').filter(keep).collect();
                if let Some(value) = value {
                    if !new.is_empty() && !new.ends_with('\n') {
                        new.push('\n');
                    }
                    new.push_str(&format!("{FIREFOX} {value});\n"));
                }
                Some(new)
            }
        }
    }

    fn write(&self, text: &str, value: Option<i64>) -> bool {
        self.with(text, value).is_some_and(|new| write_whole(&self.file, &new).is_ok())
    }
}

/// Turns the spellcheck of these programs off, or back to how it was. `remember` has to save what
/// it gets before anything changes, and says whether it could.
pub fn apply(
    off: bool,
    profiles: &[Profile],
    before: &mut Before,
    is_running: impl Fn(&Path) -> bool,
    mut remember: impl FnMut(&Before) -> bool,
) -> Left {
    let mut left = Left::default();
    for profile in profiles {
        let known = before.files.get(&profile.file).copied();
        if !off && known.is_none() {
            continue;
        }
        let Ok(text) = fs::read_to_string(&profile.file) else {
            continue;
        };
        let Some(now) = profile.read(&text) else {
            continue;
        };
        if off && now == Some(0) {
            continue;
        }
        // A program that runs still has the old choice in memory, whatever the file says.
        if is_running(&profile.lock) {
            let list = if off && known.is_some() { &mut left.stubborn } else { &mut left.open };
            list.push(profile.program.clone());
            continue;
        }
        // It may have closed just now, and saved its preferences once more before that.
        let Ok(text) = fs::read_to_string(&profile.file) else {
            continue;
        };
        let Some(now) = profile.read(&text) else {
            continue;
        };
        if off {
            if known.is_none() {
                before.files.insert(profile.file.clone(), now);
                if !remember(before) {
                    before.files.remove(&profile.file);
                    continue;
                }
            }
            profile.write(&text, Some(0));
        } else if now != Some(0) || profile.write(&text, known.flatten()) {
            // Someone may have turned it on again already. Then that stays.
            before.files.remove(&profile.file);
            remember(before);
        }
    }
    if !off {
        // Nothing is left to restore for a program that is gone.
        let count = before.files.len();
        before.files.retain(|file, _| file.exists());
        if before.files.len() != count {
            remember(before);
        }
    }
    for list in [&mut left.open, &mut left.stubborn] {
        list.sort();
        list.dedup();
    }
    left.stubborn.retain(|program| !left.open.contains(program));
    left
}
