use std::cell::Cell;
use std::fs;
use std::path::{Path, PathBuf};

use oopskey_core::built_in::{Before, Left, apply, profiles};

struct Pc(PathBuf);

impl Pc {
    fn new(name: &str) -> Self {
        let folder = std::env::temp_dir().join(format!("oopskey-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        Self(folder)
    }

    fn put(&self, path: &str, text: &str) {
        let path = self.0.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn get(&self, path: &str) -> String {
        fs::read_to_string(self.0.join(path)).unwrap()
    }

    fn apply(&self, off: bool, before: &mut Before, runs: bool) -> Left {
        let found = profiles(&self.0.join("Roaming"), &self.0.join("Local"));
        apply(off, &found, before, |_| runs, |_| true)
    }
}

impl Drop for Pc {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

const CLAUDE: &str = "Roaming/Claude/Preferences";
const EDGE: &str = "Local/Microsoft/Edge/User Data/Default/Preferences";
const FIREFOX: &str = "Roaming/Mozilla/Firefox/Profiles/a.default/prefs.js";

#[test]
fn finds_programs_and_only_those() {
    let pc = Pc::new("find");
    for data in [
        "Roaming/Claude",
        "Roaming/Microsoft/Teams",
        "Local/Microsoft/Edge/User Data",
        "Local/Vivaldi/User Data",
        "Local/Claude-Data/claude_pzs8sxrjxfjjc",
        "Local/Viewer/EBWebView",
        "Local/Packages/Store_1/LocalCache/Roaming/Notes",
    ] {
        pc.put(&format!("{data}/Local State"), "{}");
    }
    pc.put(CLAUDE, "{}");
    pc.put("Roaming/Claude/Partitions/web/Preferences", "{}");
    pc.put("Roaming/Microsoft/Teams/Preferences", "{}");
    pc.put(EDGE, "{}");
    pc.put("Local/Vivaldi/User Data/Profile 1/Preferences", "{}");
    pc.put("Local/Packages/Store_1/LocalCache/Roaming/Notes/Preferences", "{}");
    pc.put("Local/Claude-Data/claude_pzs8sxrjxfjjc/Preferences", "{}");
    pc.put(FIREFOX, "");
    // Edge inside of another program.
    pc.put("Local/Viewer/EBWebView/Default/Preferences", "{}");
    // Not Chromium, just a file with the same name.
    pc.put("Roaming/Other/Preferences", "{}");
    let found = profiles(&pc.0.join("Roaming"), &pc.0.join("Local"));
    let names: Vec<&str> = found.iter().map(|p| p.program.as_str()).collect();
    assert_eq!(
        names,
        ["Claude", "Claude", "Teams", "Firefox", "Notes", "Claude", "Edge", "Vivaldi"]
    );
    assert!(found.iter().all(|p| p.file.is_file()));
    assert_eq!(found[6].lock, pc.0.join("Local/Microsoft/Edge/User Data/lockfile"));
}

#[test]
fn turns_off_and_puts_back() {
    let pc = Pc::new("back");
    let edge = r#"{"big":12345678901234567890123,"browser":{"enable_spellchecking":true,"x":0.10},"z":"ü"}"#;
    let firefox = "// Mozilla\nuser_pref(\"a\", 1);\nuser_pref(\"layout.spellcheckDefault\", 2);\n";
    pc.put("Roaming/Claude/Local State", "{}");
    pc.put(CLAUDE, r#"{"spellcheck":{"dictionaries":["de"]}}"#);
    pc.put("Local/Microsoft/Edge/User Data/Local State", "{}");
    pc.put(EDGE, edge);
    pc.put(FIREFOX, firefox);

    let mut before = Before::default();
    assert_eq!(pc.apply(true, &mut before, false), Left::default());
    assert_eq!(
        pc.get(CLAUDE),
        r#"{"browser":{"enable_spellchecking":false},"spellcheck":{"dictionaries":["de"]}}"#
    );
    assert_eq!(pc.get(EDGE), edge.replace("true", "false"));
    assert_eq!(pc.get(FIREFOX), firefox.replace("2);", "0);"));
    // What was there before has to survive a restart, and a second look changes nothing.
    let saved = serde_json::to_string(&before).unwrap();
    let mut before: Before = serde_json::from_str(&saved).unwrap();
    assert_eq!(pc.apply(true, &mut before, false), Left::default());
    assert_eq!(serde_json::to_string(&before).unwrap(), saved);

    assert_eq!(pc.apply(false, &mut before, false), Left::default());
    assert!(before.is_empty());
    assert_eq!(pc.get(CLAUDE), r#"{"browser":{},"spellcheck":{"dictionaries":["de"]}}"#);
    assert_eq!(pc.get(EDGE), edge);
    assert_eq!(pc.get(FIREFOX), firefox);
}

#[test]
fn waits_for_programs_that_run() {
    let pc = Pc::new("wait");
    pc.put("Roaming/Claude/Local State", "{}");
    pc.put(CLAUDE, "{}");
    let mut before = Before::default();
    assert_eq!(pc.apply(true, &mut before, true).open, ["Claude"]);
    assert_eq!(pc.get(CLAUDE), "{}");
    assert!(before.is_empty());
    pc.apply(true, &mut before, false);
    // Off already, so there is nothing to wait for, until it has to come back.
    assert_eq!(pc.apply(true, &mut before, true), Left::default());
    assert_eq!(pc.apply(false, &mut before, true).open, ["Claude"]);
    assert!(!before.is_empty());
}

#[test]
fn names_programs_that_turn_it_on_again() {
    let pc = Pc::new("again");
    let on = r#"{"browser":{"enable_spellchecking":true}}"#;
    pc.put("Roaming/discord/Local State", "{}");
    pc.put("Roaming/discord/Preferences", on);
    let mut before = Before::default();
    assert_eq!(pc.apply(true, &mut before, true).open, ["Discord"]);
    pc.apply(true, &mut before, false);
    // Discord starts and puts its own choice back.
    pc.put("Roaming/discord/Preferences", on);
    let left = pc.apply(true, &mut before, true);
    assert!(left.open.is_empty());
    assert_eq!(left.stubborn, ["Discord"]);
}

#[test]
fn turns_off_the_choice_that_signal_keeps_itself() {
    let pc = Pc::new("signal");
    let own = r#"{"localeOverride":null,"spell-check":true,"theme-setting":"dark"}"#;
    pc.put("Roaming/Signal/Local State", "{}");
    // Signal turns this on at every start, and doesn't go by it.
    let chromium = r#"{"browser":{"enable_spellchecking":true}}"#;
    pc.put("Roaming/Signal/Preferences", chromium);
    pc.put("Roaming/Signal/ephemeral.json", own);
    let mut before = Before::default();
    pc.apply(true, &mut before, false);
    assert_eq!(
        pc.get("Roaming/Signal/ephemeral.json"),
        own.replace("check\":true", "check\":false")
    );
    assert_eq!(pc.get("Roaming/Signal/Preferences"), chromium);
    assert_eq!(pc.apply(true, &mut before, true), Left::default());
    pc.apply(false, &mut before, false);
    assert_eq!(pc.get("Roaming/Signal/ephemeral.json"), own);
    assert!(before.is_empty());
}

#[test]
fn leaves_alone_what_it_should() {
    let pc = Pc::new("leave");
    pc.put("Roaming/Claude/Local State", "{}");
    let mut before = Before::default();
    // Turned off by the person: not Oopskey's to turn on again.
    let off = r#"{"browser":{"enable_spellchecking":false}}"#;
    pc.put(CLAUDE, off);
    pc.apply(true, &mut before, false);
    pc.apply(false, &mut before, false);
    assert_eq!(pc.get(CLAUDE), off);
    for broken in ["", "{\"browser\":", "[]", "{\"browser\":3}"] {
        pc.put(CLAUDE, broken);
        pc.apply(true, &mut before, false);
        assert_eq!(pc.get(CLAUDE), broken);
        assert!(before.is_empty());
    }
    // Without a note of how it was, nothing may change.
    pc.put(CLAUDE, "{}");
    let found = profiles(&pc.0.join("Roaming"), Path::new("none"));
    let asked = Cell::new(false);
    let refuse = |_: &Before| {
        asked.set(true);
        false
    };
    apply(true, &found, &mut before, |_| false, refuse);
    assert!(asked.get() && before.is_empty());
    assert_eq!(pc.get(CLAUDE), "{}");
}

#[test]
fn keeps_what_a_program_saves_while_it_closes() {
    let pc = Pc::new("closing");
    pc.put("Roaming/Claude/Local State", "{}");
    pc.put(CLAUDE, r#"{"zoom":1}"#);
    let found = profiles(&pc.0.join("Roaming"), &pc.0.join("Local"));
    let closes = |_: &Path| {
        pc.put(CLAUDE, r#"{"zoom":2}"#);
        false
    };
    apply(true, &found, &mut Before::default(), closes, |_| true);
    assert!(pc.get(CLAUDE).contains(r#""zoom":2"#), "{}", pc.get(CLAUDE));
    assert!(pc.get(CLAUDE).contains(r#""enable_spellchecking":false"#), "{}", pc.get(CLAUDE));
}
