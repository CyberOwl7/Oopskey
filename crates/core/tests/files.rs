//! The user's own files survive editors, two writers at once and older versions of Oopskey.

use std::fs;
use std::path::PathBuf;

use oopskey_core::{Settings, Store};

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let folder = std::env::temp_dir().join(format!("oopskey-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        Self(folder)
    }

    fn store(&self) -> Store {
        Store::new(&self.0)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn keeps_the_dictionary_whatever_editor_saved_it() {
    let utf16 = |bytes: fn(u16) -> [u8; 2]| -> Vec<u8> {
        "\u{feff}Käsekuchen\r\nYae\r\n".encode_utf16().flat_map(bytes).collect()
    };
    for (name, file) in [
        ("utf8", "Käsekuchen\nYae".as_bytes().to_vec()),
        ("utf8-mark", "\u{feff}Käsekuchen\r\nYae\r\n".as_bytes().to_vec()),
        ("utf16le", utf16(u16::to_le_bytes)),
        ("utf16be", utf16(u16::to_be_bytes)),
        ("ansi", b"K\xE4sekuchen\r\nYae\r\n".to_vec()),
    ] {
        let folder = Folder::new(name);
        fs::write(folder.0.join("dictionary.txt"), file).unwrap();
        folder.store().add_word("Beckon").unwrap();
        assert_eq!(folder.store().words(), ["Käsekuchen", "Yae", "Beckon"], "{name}");
    }
}

#[test]
fn changes_nothing_when_the_dictionary_cannot_be_read() {
    let folder = Folder::new("unreadable");
    // A folder can't be read as a file, whoever asks.
    fs::create_dir(folder.0.join("dictionary.txt")).unwrap();
    assert!(folder.store().add_word("Beckon").is_err());
    assert!(folder.store().remove_word("Beckon").is_err());
    assert!(folder.0.join("dictionary.txt").is_dir());
    assert!(!folder.0.join("dictionary.tmp").exists());
}

#[test]
fn keeps_all_words_that_are_added_at_the_same_time() {
    let folder = Folder::new("together");
    std::thread::scope(|scope| {
        for writer in 0..4 {
            let store = folder.store();
            scope.spawn(move || {
                for word in 0..10 {
                    store.add_word(&format!("word{writer}x{word}")).unwrap();
                }
            });
        }
    });
    assert_eq!(folder.store().words().len(), 40);
}

#[test]
fn reads_settings_with_a_byte_order_mark() {
    let folder = Folder::new("mark");
    fs::write(folder.0.join("settings.json"), "\u{feff}{\"german\":false}").unwrap();
    assert!(!folder.store().settings().german);
}

#[test]
fn adds_new_private_apps_to_an_older_list_once() {
    let folder = Folder::new("apps");
    fs::write(folder.0.join("settings.json"), r#"{"excluded_apps":["my.exe"]}"#).unwrap();
    let mut settings = folder.store().settings();
    assert!(settings.is_excluded("my.exe") && settings.is_excluded("NordPass.exe"));
    // What the person took off the list before stays off it.
    assert!(!settings.is_excluded("cmd.exe"));
    settings.toggle_excluded("nordpass.exe");
    folder.store().save_settings(&settings).unwrap();
    assert!(!folder.store().settings().is_excluded("nordpass.exe"));
    assert!(Settings::default().is_excluded("nordpass.exe"));
}
