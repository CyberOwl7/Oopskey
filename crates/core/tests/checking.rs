use std::sync::{LazyLock, Mutex, MutexGuard};

use oopskey_core::{Checker, Issue, Kind, Layout, Settings, Store};

/// Loading takes a moment, so all tests share one.
fn checker() -> MutexGuard<'static, Checker> {
    static CHECKER: LazyLock<Mutex<Checker>> =
        LazyLock::new(|| Mutex::new(Checker::new(&Settings::default(), Layout::Qwertz)));
    let mut checker = CHECKER.lock().unwrap_or_else(|e| e.into_inner());
    checker.configure(&Settings::default());
    checker.set_words(Vec::new());
    checker.set_ignored(Vec::new());
    checker
}

fn issues(text: &str) -> Vec<Issue> {
    checker().check(text)
}

fn flagged(text: &str) -> Vec<String> {
    issues(text).into_iter().map(|i| i.text).collect()
}

/// Applies the first fix of every issue, last to first.
fn fixed(text: &str) -> String {
    let mut chars: Vec<char> = text.chars().collect();
    for issue in issues(text).iter().rev() {
        chars.splice(issue.start..issue.end, issue.fixes[0].replacement.chars());
    }
    chars.into_iter().collect()
}

#[test]
fn fixes_english() {
    for (wrong, right) in [
        ("I recieved teh package.", "I received the package."),
        ("This is an test.", "This is a test."),
        ("He should of called.", "He should have called."),
        ("We waited for the the bus.", "We waited for the bus."),
        ("The dog are running.", "The dog is running."),
        ("I have went there before.", "I have gone there before."),
        ("The company changed it's name.", "The company changed its name."),
        ("Please bare with me.", "Please bear with me."),
        // What only the rules find, sometimes with something that the network finds because of it.
        ("I could of helped you.", "I could have helped you."),
        ("I live here since three years.", "I have lived here for three years."),
        ("Me and him was late.", "He and I were late."),
        ("Are you agree with this?", "Do you agree with this?"),
        ("I want that she comes.", "I want her to come."),
        ("If I would have known, I would have come.", "If I had known, I would have come."),
        ("She drives very careful.", "She drives very carefully."),
        ("Its been a long day.", "It's been a long day."),
    ] {
        assert_eq!(fixed(wrong), right);
    }
}

#[test]
fn fixes_german() {
    for (wrong, right) in [
        ("Ich glaube das er kommt.", "Ich glaube, dass er kommt."),
        ("Ihr seit zu spät.", "Ihr seid zu spät."),
        ("Ich fahre mit den Auto.", "Ich fahre mit dem Auto."),
        ("Die Kinder spielt im Garten.", "Die Kinder spielen im Garten."),
        ("Ich bin gestern ins kino gegangen.", "Ich bin gestern ins Kino gegangen."),
        ("Er hat gesagt dass er müde ist.", "Er hat gesagt, dass er müde ist."),
        ("Ich habe das Packet erhalten.", "Ich habe das Paket erhalten."),
        ("Wir gehen heute abend essen.", "Wir gehen heute Abend essen."),
        (
            "Wegen dem schlechten Wetter bleiben wir hier.",
            "Wegen des schlechten Wetters bleiben wir hier.",
        ),
        ("Er hat nach Hause gegangen.", "Er ist nach Hause gegangen."),
        ("Er fährt mit die Bahn.", "Er fährt mit der Bahn."),
        ("Ich habe Gestern viel gearbeitet.", "Ich habe gestern viel gearbeitet."),
        ("Es tut mir Leid.", "Es tut mir leid."),
    ] {
        assert_eq!(fixed(wrong), right);
    }
}

#[test]
fn reads_each_line_in_its_own_language() {
    let text = "Ich habe das Packet erhalten.\nThe dog are running.";
    assert_eq!(fixed(text), "Ich habe das Paket erhalten.\nThe dog is running.");
}

#[test]
fn right_text_has_no_issues() {
    for text in [
        "Ich glaube, dass wir morgen ins Kino gehen sollten.",
        "Die Rechtschreibprüfung läuft nur auf diesem Rechner.",
        "kannst du auf dem Heimweg noch Milch mitbringen",
        "I think we should go to the cinema tomorrow.",
        "do you want to come over later",
        "bin gerade auf dem Heimweg",
        "What a nice colour. What a nice color.",
        "Das Meeting ist um 10 Uhr, der Link kommt per Mail.",
        "Best regards,",
        "Sehr geehrte Frau Nguyen,",
        "Sie hat den Laptop geupdatet und danach neu gestartet.",
        "Install it with npm and write the YAML file.",
        // Near misses of the rules.
        "He is married with two kids.",
        "It has been two years since we met.",
        "I don't know if they would have come.",
        "All I want that you have is time.",
        "I could, of course, help you.",
        "Er hat gesagt, dass sie gegangen ist.",
        "Wegen den Kindern bleiben wir hier.",
        "Ich fahre mit dem Auto, mit der Bahn oder zu Fuß.",
    ] {
        assert_eq!(flagged(text), Vec::<String>::new(), "{text}");
    }
}

#[test]
fn chat_messages_keep_their_small_letters() {
    assert_eq!(fixed("ich gehe ins kino"), "ich gehe ins Kino");
    assert_eq!(flagged("hey, are you up?"), Vec::<String>::new());
    assert_eq!(fixed("i am late"), "I am late");
}

#[test]
fn chat_messages_need_no_commas() {
    let message = "hey kommst du heute wenn du zeit hast";
    assert_eq!(fixed(message), "hey kommst du heute wenn du Zeit hast");
    assert_eq!(fixed("Ich komme wenn ich Zeit habe."), "Ich komme, wenn ich Zeit habe.");
    let mut c = checker();
    c.configure(&Settings { unsure_suggestions: true, ..Settings::default() });
    assert!(c.check(message).len() > 1);
}

#[test]
fn a_mark_can_go_into_the_fix_of_a_phrase() {
    let text = "Wir essen heute abend weil morgen keine Zeit ist.";
    assert_eq!(fixed(text), "Wir essen heute Abend, weil morgen keine Zeit ist.");
}

#[test]
fn tells_spelling_from_grammar() {
    let issues = issues("He should of recieved it.");
    let has = |kind, text| issues.iter().any(|i| i.kind == kind && i.text.contains(text));
    assert!(has(Kind::Grammar, "of") && has(Kind::Spelling, "recieved"), "{issues:?}");
}

#[test]
fn issues_never_overlap_and_point_at_their_text() {
    let text = "😀 Teh café was closd.\r\nAlot of peple recieved an test, i think.\rIch glaube das er kommt.";
    let chars: Vec<char> = text.chars().collect();
    let issues = issues(text);
    assert!(issues.len() >= 6, "{issues:?}");
    for issue in &issues {
        assert_eq!(chars[issue.start..issue.end].iter().collect::<String>(), issue.text);
        assert!(!issue.text.is_empty() && !issue.fixes.is_empty(), "{issue:?}");
    }
    for pair in issues.windows(2) {
        assert!(pair[0].end <= pair[1].start, "{pair:?}");
    }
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
    assert!(flagged("Watashi wa gakusei desu yo ne.").is_empty());
    assert!(flagged("Je voudrais réserver une chambre pour demain soir.").is_empty());
}

#[test]
fn languages_can_be_turned_off() {
    let mut c = checker();
    c.configure(&Settings { english: false, ..Settings::default() });
    assert!(!c.check("Ihr seit zu spät.").is_empty());
    c.configure(&Settings { english: false, german: false, ..Settings::default() });
    assert_eq!(c.check("Ihr seit zu spät. He go home."), []);
}

#[test]
fn a_wrapped_line_does_not_need_a_capital() {
    assert!(flagged("This sentence goes on\r\nuntil the next line.").is_empty());
    assert_eq!(flagged("This one is done.\nthis one is new."), ["this"]);
}

#[test]
fn personal_dictionary_covers_case_and_possessive() {
    let mut c = checker();
    assert!(!c.check("I like my new oopskeyy very much.").is_empty());
    c.set_words(vec!["Oopskeyy".to_owned()]);
    assert_eq!(c.check("I like oopskeyy very much. It is Oopskeyy's job."), []);
}

#[test]
fn ignoring_hides_only_that_complaint() {
    let mut c = checker();
    let text = "This is an test, and I recieved it today.";
    let issues = c.check(text);
    assert_eq!(issues.len(), 2, "{issues:?}");
    c.set_ignored([issues[0].ignore_key()]);
    assert_eq!(c.check(text), issues[1..]);
}

#[test]
fn store_round_trips_and_keeps_a_broken_file() {
    let folder = std::env::temp_dir().join(format!("oopskey-test-{}", std::process::id()));
    let store = Store::new(&folder);
    let mut settings = Settings { german: false, ..Settings::default() };
    settings.toggle_excluded("Game.exe");
    store.save_settings(&settings).unwrap();
    assert_eq!(store.settings(), settings);
    assert!(settings.is_excluded("GAME.EXE"));

    store.add_word("Oopskey").unwrap();
    store.add_word("Oopskey").unwrap();
    assert_eq!(store.words(), ["Oopskey"]);

    std::fs::write(folder.join("settings.json"), "{oops").unwrap();
    assert_eq!(store.settings(), Settings::default());
    assert_eq!(std::fs::read_to_string(folder.join("settings.broken.json")).unwrap(), "{oops");
    std::fs::remove_dir_all(folder).unwrap();
}

#[test]
fn leaves_what_the_network_misreads_alone() {
    let settings = Settings { unsure_suggestions: true, ..Settings::default() };
    let mut checker = Checker::new(&settings, Layout::Qwertz);
    for right in [
        "I am not happy with the auto correct behavior, though.",
        "The auto correct behavior is odd.",
        "Are you able to accelerate the editing process of a sentence further?",
        "Currently it appears to wait for me to stop, then selects the sentence and corrects it.",
        "It asks me despite me checking the auto correct.",
    ] {
        assert_eq!(checker.check(right), []);
    }
}

#[test]
fn older_settings_get_the_new_ones_and_words_can_go() {
    let folder = std::env::temp_dir().join(format!("oopskey-words-{}", std::process::id()));
    let store = Store::new(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("settings.json"), r#"{"german":false}"#).unwrap();
    assert_eq!(store.settings(), Settings { german: false, ..Settings::default() });
    store.add_word("Flickwort").unwrap();
    store.add_word("Beckon").unwrap();
    store.remove_word("Flickwort").unwrap();
    assert_eq!(store.words(), ["Beckon"]);
    store.ignore("spelling\tteh").unwrap();
    store.stop_ignoring("spelling\tteh").unwrap();
    assert!(store.ignored().is_empty());
    std::fs::remove_dir_all(folder).unwrap();
}

#[test]
fn offers_what_is_two_slips_away() {
    let mut checker = Checker::new(&Settings::default(), Layout::Qwertz);
    for (text, wrong, right) in [
        ("More efficient, more error rebost,", "rebost", "robust"),
        ("Latest build installed and ready obe used?", "obe", "to be"),
        ("Heizt nur den Handrücken. Zu swacher Druck.", "swacher", "schwacher"),
        ("Der Weg ist zu smal für uns.", "smal", "schmal"),
        ("Das ist ein shwerer Koffer.", "shwerer", "schwerer"),
        ("Ich habe keinen Plaz mehr.", "Plaz", "Platz"),
    ] {
        let found = checker.check(text);
        let issue = found.iter().find(|issue| issue.text == wrong).expect(wrong);
        assert!(issue.fixes.iter().any(|fix| fix.replacement == right), "{issue:?}");
    }
}

/// Descriptions and messages often leave out "it".
#[test]
fn a_sentence_needs_no_subject() {
    let settings = Settings { unsure_suggestions: true, ..Default::default() };
    let mut checker = Checker::new(&settings, Layout::Qwertz);
    for right in [
        "An Android app to watch anime. Just makes life easier.",
        "Just works.",
        "Simply checks your spelling.",
        "Only takes a minute.",
        "Doesn't need an account.",
        "Basically does the same thing.",
        "A small tool. Runs in the background and keeps your files in sync.",
        "Was a great day.",
        "Was not able to reproduce this.",
    ] {
        assert_eq!(checker.check(right), [], "{right}");
    }
    for (wrong, word) in [
        ("They just makes life easier.", "makes"),
        ("I just wants to help.", "wants"),
        ("Please makes sure it works.", "makes"),
        ("Can you just makes it work?", "makes"),
    ] {
        let found = checker.check(wrong);
        assert!(found.iter().any(|issue| issue.text == word), "{wrong} {found:?}");
    }
}

#[test]
fn leaves_the_choice_of_an_article_to_the_writer() {
    let settings = Settings { unsure_suggestions: true, ..Default::default() };
    let mut checker = Checker::new(&settings, Layout::Qwertz);
    assert_eq!(checker.check("We definitely need the cat"), []);
}

/// The network takes these for mistakes.
#[test]
fn leaves_messages_about_what_goes_on_alone() {
    for text in [
        "It's not correcting on its own.",
        "It is not correcting on its own. Also more false positives.",
        "It isn't updating by itself.",
        "Is it updating automatically?",
        "hi this is a test.",
        "Yeah merge all the progress.",
        "I am in an app called Tobe.",
    ] {
        assert_eq!(flagged(text), Vec::<String>::new(), "{text}");
    }
    assert!(!flagged("I am interesting in this.").is_empty());
}

/// Words of the other language are often there on purpose.
#[test]
fn leaves_borrowed_words_alone() {
    for text in [
        "I think the word \"buch\" means book.",
        "The German word for book is Buch.",
        "He felt some schadenfreude about it.",
        "We took the autobahn to get there.",
        "I said danke to him and left.",
        "She is a wunderbar person.",
        "Ich finde das echt nice von dir.",
        "Er hat das file gestern gelöscht.",
        "Ich muss das noch mal checken und dann pushen.",
    ] {
        assert_eq!(flagged(text), Vec::<String>::new(), "{text}");
    }
}

#[test]
fn a_long_line_without_an_end_takes_no_time() {
    let text = "this is a sentence wich never ends ".repeat(40);
    let start = std::time::Instant::now();
    let found = issues(text.trim());
    assert_eq!(found.iter().filter(|issue| issue.text == "wich").count(), 40);
    // It took over ten seconds once. The machines that test this can be slow.
    assert!(start.elapsed().as_secs() < 5, "{:?}", start.elapsed());
}
