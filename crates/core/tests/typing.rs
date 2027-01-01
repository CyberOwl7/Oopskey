//! Types texts letter by letter with automatic correction, like the watcher does.

use oopskey_core::{AutoCorrect, Checker, Layout, Settings};

struct Field {
    auto: AutoCorrect,
    checker: Checker,
    text: String,
}

impl Field {
    fn new(text: &str) -> Self {
        let mut auto = AutoCorrect::default();
        auto.enter(text);
        let checker = Checker::new(&Settings::default(), Layout::Qwertz);
        Self { auto, checker, text: text.to_owned() }
    }

    fn put(&mut self, text: &str) {
        self.text.push_str(text);
        self.auto.follow(&self.text);
    }

    fn correct(&mut self) {
        while let Some(found) = self.auto.next(&mut self.checker, self.text.chars().count(), false)
        {
            self.auto.made(found);
            self.text = self.auto.text();
        }
    }

    fn type_in(&mut self, text: &str) -> &str {
        for letter in text.chars() {
            self.put(letter.encode_utf8(&mut [0; 4]));
            self.correct();
        }
        &self.text
    }
}

#[test]
fn corrects_what_was_just_typed() {
    for (typed, right) in [
        ("I recieved teh package. ", "I received the package. "),
        ("Please bare with me for a moment. ", "Please bear with me for a moment. "),
        ("I could of done that. ", "I could have done that. "),
        ("We percieve it ", "We perceive it "),
        ("We definately need it ", "We definitely need it "),
        ("Das ist nähmlich so ", "Das ist nämlich so "),
        ("I recieved it and\u{a0}", "I received it and\u{a0}"),
        ("i think so ", "I think so "),
        ("Das ist warscheinlich viel leicht so. ", "Das ist wahrscheinlich vielleicht so. "),
        ("Wegen dem schlechten Wetter blieb ich. ", "Wegen des schlechten Wetters blieb ich. "),
    ] {
        assert_eq!(Field::new("").type_in(typed), right);
    }
}

#[test]
fn leaves_choices_and_unclear_words_alone() {
    for right in [
        "das haben wir auf lager, meine ich ",
        "lol idk, see src/recieve.rs or teh_file ",
        "Thanks, Siobhan and Wojciech will be there. ",
        "I recieve",
    ] {
        assert_eq!(Field::new("").type_in(right), right);
    }
}

#[test]
fn leaves_older_and_pasted_text_alone() {
    assert_eq!(Field::new("I recieved it. ").type_in("Good. "), "I recieved it. Good. ");
    let mut field = Field::new("");
    field.put("They wrote that they recieved teh package. ");
    field.correct();
    assert_eq!(field.text, "They wrote that they recieved teh package. ");
}

#[test]
fn does_not_repeat_what_was_taken_back() {
    let mut field = Field::new("");
    assert_eq!(field.type_in("I like teh cat "), "I like the cat ");
    field.text = "I like teh cat ".to_owned();
    field.put("");
    field.correct();
    assert_eq!(field.type_in("and teh dog. "), "I like teh cat and teh dog. ");
}
