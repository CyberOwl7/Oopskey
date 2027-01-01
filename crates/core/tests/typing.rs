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
        ("Maybe tommorow is better. ", "Maybe tomorrow is better. "),
        ("It looks wierd to me ", "It looks weird to me "),
        ("Das ist ein bischen viel ", "Das ist ein bisschen viel "),
        ("We definately need it ", "We definitely need it "),
        ("Das ist nähmlich so ", "Das ist nämlich so "),
        ("I recieved it and\u{a0}", "I received it and\u{a0}"),
        ("i think so ", "I think so "),
        ("Thiz iz a test. ", "This is a test. "),
        // The space came one letter too early or too late.
        ("hi thisi s a test. ", "hi this is a test. "),
        ("Put it i nthe box. ", "Put it in the box. "),
        ("It wil lbe fine. ", "It will be fine. "),
        ("I want tob e there. ", "I want to be there. "),
        ("Ich bi nhier. ", "Ich bin hier. "),
        ("Can yo udo that for me? ", "Can you do that for me? "),
        // These are right in English, and would make German words with the space moved.
        ("I need a break from all this. ", "I need a break from all this. "),
        ("It was a nice day. ", "It was a nice day. "),
        // A German word, but not in this sentence.
        ("but I did play it a buch. ", "but I did play it a bunch. "),
        ("I saw a buch of people there. ", "I saw a bunch of people there. "),
        // The first letter of the next word came too early.
        ("I still can notice ith happening. ", "I still can notice it happening. "),
        ("You can come ith him now. ", "You can come with him now. "),
        ("Ther are many ways ", "There are many ways "),
        ("The sofware is slow ", "The software is slow "),
        // It could be "to be" as well as "one".
        ("It is ready obe used ", "It is ready obe used "),
        ("wuz that you ", "wuz that you "),
        ("Also, anayalze the examples. ", "Also, analyze the examples. "),
        ("Das ist warscheinlich viel leicht so. ", "Das ist wahrscheinlich vielleicht so. "),
        ("Wegen dem schlechten Wetter blieb ich. ", "Wegen des schlechten Wetters blieb ich. "),
    ] {
        assert_eq!(Field::new("").type_in(typed), right);
    }
}

#[test]
fn a_mark_finishes_the_last_word_after_a_rest() {
    let mut field = Field::new("");
    field.type_in("They did it automaticaly.");
    let next = |field: &mut Field, rests| {
        field.auto.next(&mut field.checker, field.text.chars().count(), rests)
    };
    assert_eq!(next(&mut field, false), None);
    assert_eq!(next(&mut field, true).unwrap().right, "automatically");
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

#[test]
fn corrects_the_grammar_of_a_finished_sentence() {
    for (typed, right) in [
        ("The dog are running. ", "The dog is running. "),
        ("I have went there before. ", "I have gone there before. "),
        ("She drives very careful! ", "She drives very carefully! "),
        ("Its been a long day. ", "It's been a long day. "),
        ("Are you agree with this? ", "Do you agree with this? "),
        (
            "I have went there before (twice, in fact). ",
            "I have gone there before (twice, in fact). ",
        ),
        ("Ich glaube das er kommt. ", "Ich glaube, dass er kommt. "),
        ("Die Kinder spielt im Garten. Und ", "Die Kinder spielen im Garten. Und "),
        ("Er hat nach Hause gegangen. ", "Er ist nach Hause gegangen. "),
        ("Ich bin gestern ins kino gegangen. ", "Ich bin gestern ins Kino gegangen. "),
        ("Er hat gesagt dass er müde ist. ", "Er hat gesagt, dass er müde ist. "),
    ] {
        assert_eq!(Field::new("").type_in(typed), right);
    }
}

#[test]
fn waits_until_the_sentence_is_finished() {
    for unfinished in [
        "The dog are running",
        "The dog are running.",
        "Ich glaube das er kommt ",
        "Ich glaube das er kommt ca. ",
    ] {
        assert_eq!(Field::new("").type_in(unfinished), unfinished);
    }
    // Nothing may follow the last sentence of a message.
    let mut field = Field::new("");
    field.type_in("The dog are running.");
    let caret = field.text.chars().count();
    assert_eq!(field.auto.next(&mut field.checker, caret, true).unwrap().right, "is");
}

#[test]
fn finished_sentences_that_are_right_stay() {
    for right in [
        "He met Dr. Smith on the 3. floor... and left. ",
        "Is it?! Yes, it is; really: \"yes.\" (Or no.) ",
        "Two spaces.  Like this. ",
        "They met the pharaoh. ",
        "An app to watch anime. Just makes life easier. ",
        "Simply checks your spelling. ",
        "Was not able to reproduce this. ",
        "Helps people learn and makes it fun. ",
        "ich komme heute abend ins kino. ",
        "Ich fahre z. B. mit dem Auto. ",
        "that's fine. see you later! ",
    ] {
        assert_eq!(Field::new("").type_in(right), right);
    }
}

#[test]
fn grammar_that_was_taken_back_stays_only_there() {
    let mut field = Field::new("");
    assert_eq!(field.type_in("Ich glaube das er kommt. "), "Ich glaube, dass er kommt. ");
    assert_eq!(field.type_in("Ja. "), "Ich glaube, dass er kommt. Ja. ");
    field = Field::new("");
    field.type_in("The dog are running. ");
    field.text = "The dog are running. ".to_owned();
    field.put("");
    field.correct();
    assert_eq!(field.type_in("The cat are here. "), "The dog are running. The cat is here. ");
}

#[test]
fn counted_keys_tell_typed_text_from_pasted_text() {
    let late = "We saw that they recieved teh package. ";
    let mut field = Field::new("");
    field.put(late);
    field.auto.typed_before(late.chars().count(), late.chars().count());
    field.correct();
    assert_eq!(field.text, "We saw that they received the package. ");
    // A field that was only seen after the first words were typed.
    let mut field = Field::new("I recieved it and saw teh ");
    field.auto.typed_before(26, 4);
    field.correct();
    assert_eq!(field.text, "I recieved it and saw the ");
}

/// Who deletes everything and types the same again has not taken a correction back.
#[test]
fn corrects_the_same_again_after_everything_was_deleted() {
    for way in ["at once", "with Backspace", "by typing over it"] {
        let mut field = Field::new("");
        for _ in 0..3 {
            let text = field.type_in("Teh weather is greatt. ");
            assert_eq!(text, "The weather is great. ", "deleted {way}");
            if way == "with Backspace" {
                while field.text.pop().is_some() {
                    field.put("");
                }
            }
            field.text.clear();
            if way != "by typing over it" {
                field.put("");
            }
        }
    }
}

/// An app takes a moment to show a correction. Until then, nothing was taken back.
#[test]
fn notices_when_a_correction_has_arrived() {
    for (before, after) in [
        ("teh weather ", "the weather "),
        ("The weather is greatt. ", "The weather is great. "),
        ("Hello, thisi s a test. ", "Hello, this is a test. "),
        ("We saw that they recieved\u{a0}", "We saw that they received "),
    ] {
        let mut field = Field::new("");
        field.put(before);
        field.auto.typed_before(before.chars().count(), before.chars().count());
        let found = field.auto.next(&mut field.checker, before.chars().count(), false).unwrap();
        let made = field.auto.made(found);
        assert!(!made.is_in(before) && made.is_wrong_in(before), "{before:?}");
        assert!(made.is_in(after) && !made.is_wrong_in(after), "{after:?}");
    }
}

/// Short sentences out of everyday words. Each space and each word is read in both languages.
#[test]
fn everyday_sentences_stay() {
    let starts = [
        "I need a",
        "We had a",
        "They want a",
        "You got a",
        "I see a",
        "We made a",
        "They took a",
        "You found a",
        "I saw a",
        "We wrote a",
        "They lost a",
        "I gave him a",
        "It was a",
        "This is a",
    ];
    let ends = [
        "nice day",
        "new one",
        "hand with this",
        "good idea",
        "big house",
        "bit of time",
        "lot of fun",
        "test run",
        "long night",
        "small game",
        "real friend",
        "better plan",
        "man in red",
        "hot meal",
        "bad dream",
        "gift for her",
        "note on it",
        "red hat",
        "war story",
    ];
    let german_starts = ["Ich habe ein", "Wir sehen das", "Da war ein", "Das ist so ein"];
    let german_ends = ["Haus am See", "Bild an der Wand", "altes Auto", "Problem mit dem Licht"];
    let join = |starts: &[&str], ends: &[&str]| -> Vec<String> {
        let all = starts.iter().flat_map(|start| ends.iter().map(move |end| (start, end)));
        all.map(|(start, end)| format!("{start} {end}. ")).collect()
    };
    let mut field = Field::new("");
    let mut changed = Vec::new();
    for sentence in [join(&starts, &ends), join(&german_starts, &german_ends)].concat() {
        field.text.clear();
        field.auto = AutoCorrect::default();
        field.auto.enter("");
        let now = field.type_in(&sentence).to_owned();
        if now != sentence {
            changed.push((sentence, now));
        }
    }
    assert!(changed.is_empty(), "{} changed: {changed:#?}", changed.len());
}
