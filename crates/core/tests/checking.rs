use oopskey_core::{Checker, English, Kind, Settings, Store};

fn checker() -> Checker {
    Checker::new(&Settings::for_locale("en-US"))
}

fn flagged(text: &str) -> Vec<String> {
    checker().check(text).into_iter().map(|i| i.text).collect()
}

/// Applies the first fix of every issue, last to first.
fn fixed(text: &str) -> String {
    let mut chars: Vec<char> = text.chars().collect();
    for issue in checker().check(text).iter().rev() {
        chars.splice(issue.start..issue.end, issue.fixes[0].replacement.chars());
    }
    chars.into_iter().collect()
}

#[test]
fn fixes_spelling_and_grammar() {
    assert_eq!(fixed("I recieved teh package."), "I received the package.");
    assert_eq!(fixed("This is an test."), "This is a test.");
    assert_eq!(fixed("He should of called."), "He should have called.");
    assert_eq!(fixed("We waited for the the bus."), "We waited for the bus.");
}

#[test]
fn tells_spelling_from_grammar() {
    let issues = checker().check("He should of recieved it.");
    let kinds: Vec<_> = issues.iter().map(|i| (i.text.as_str(), i.kind)).collect();
    assert_eq!(kinds, [("should of", Kind::Grammar), ("recieved", Kind::Spelling)]);
}

#[test]
fn issues_never_overlap_and_point_at_their_text() {
    let text = "😀 Teh café was closd.\r\nAlot of peple recieved an test, i think.\rThe end";
    let chars: Vec<char> = text.chars().collect();
    let issues = checker().check(text);
    assert!(issues.len() >= 5, "{issues:?}");
    for issue in &issues {
        assert_eq!(chars[issue.start..issue.end].iter().collect::<String>(), issue.text);
    }
    for pair in issues.windows(2) {
        assert!(pair[0].end <= pair[1].start, "{pair:?}");
    }
}

#[test]
fn catches_a_typo_in_a_very_short_message() {
    assert_eq!(flagged("helo there"), ["helo"]);
}

#[test]
fn leaves_code_links_and_chat_shorthand_alone() {
    for text in [
        "Open C:\\Usrs\\bobb now.",
        "Read https://exmaple.com/asdf first.",
        "Ask @jonh about it.",
        "Mail jonh@exmaple.com today.",
        "Rename foo_brr to camelCaseWrd.",
        "Edit notess.txt again.",
        "Tagged #todoo today.",
        "Sounds good, lol.",
    ] {
        assert_eq!(flagged(text), Vec::<String>::new(), "{text}");
    }
}

#[test]
fn leaves_other_languages_alone() {
    assert!(flagged("Das ist ein Haus und wir gehen nach Hause.").is_empty());
    assert!(flagged("Watashi wa gakusei desu yo.").is_empty());
}

#[test]
fn a_wrapped_line_does_not_need_a_capital() {
    assert!(flagged("This sentence goes on\r\nuntil the next line.").is_empty());
    assert_eq!(flagged("This one is done.\nthis one is new. It works."), ["this"]);
    assert_eq!(flagged("A heading\n\nthis one is new. It works."), ["this"]);
}

#[test]
fn personal_dictionary_covers_case_and_possessive() {
    let mut c = checker();
    assert!(!c.check("I like Oopskey very much.").is_empty());
    c.set_words(["Oopskey".to_owned()]);
    assert_eq!(c.check("I like Oopskey very much. It is oopskey's job."), []);
}

#[test]
fn ignoring_hides_only_that_complaint() {
    let mut c = checker();
    let issues = c.check("This is an test, recieved today.");
    c.set_ignored([issues[0].ignore_key()]);
    let left = c.check("This is an test, recieved today.");
    assert_eq!(left, issues[1..]);
}

#[test]
fn dialect_decides_colour() {
    let british = Settings { english: English::British, ..Settings::for_locale("en-US") };
    assert_eq!(Checker::new(&british).check("What a nice colour."), []);
    assert_eq!(flagged("What a nice colour."), ["colour"]);
}

#[test]
fn store_round_trips_and_keeps_a_broken_file() {
    let folder = std::env::temp_dir().join(format!("oopskey-test-{}", std::process::id()));
    let store = Store::new(&folder);
    let mut settings = Settings::for_locale("en-GB");
    settings.toggle_excluded("Game.exe");
    store.save_settings(&settings).unwrap();
    assert_eq!(store.settings(Settings::for_locale("en-US")), settings);
    assert!(settings.is_excluded("GAME.EXE"));

    store.add_word("Oopskey").unwrap();
    store.add_word("Oopskey").unwrap();
    assert_eq!(store.words(), ["Oopskey"]);

    std::fs::write(folder.join("settings.json"), "{oops").unwrap();
    assert_eq!(store.settings(Settings::for_locale("en-US")).english, English::American);
    assert_eq!(std::fs::read_to_string(folder.join("settings.broken.json")).unwrap(), "{oops");
    std::fs::remove_dir_all(folder).unwrap();
}
