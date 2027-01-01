//! Flickwort's engine with its German and English data, which are part of the program.

use std::collections::HashSet;
use std::ops::Range;

use flickwort_engine::{
    Context, Engine, Fix, Grammar, Keyboard, Mistake, Net, Reader, Verdict, Words, check,
    language_of, mend, mistakes, proofread,
};

use crate::near::{common_words, near_pairs, near_words};

/// The keyboard that the text was typed on. Slips to a key next to the right one are likelier.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layout {
    Qwertz,
    Qwerty,
}

impl Layout {
    fn keyboard(self) -> Keyboard {
        let rows = match self {
            Layout::Qwertz => ["qwertzuiopü", "asdfghjklöä", "yxcvbnm"],
            Layout::Qwerty => ["qwertyuiop", "asdfghjkl'", "zxcvbnm"],
        };
        // Each row of a real keyboard sits a little to the right of the one above it.
        let keys = rows.iter().zip([0.0, 0.25, 0.75]).enumerate().flat_map(|(y, (row, shift))| {
            row.chars().enumerate().map(move |(x, key)| (key, x as f32 + shift, y as f32))
        });
        Keyboard { keys: keys.collect(), key_width: 1.0, key_height: 1.0 }
    }
}

macro_rules! data {
    ($($name:expr),+) => {
        include_bytes!(concat!("../../../vendor/flickwort/app/src/main/assets/", $($name),+)).as_slice()
    };
}

macro_rules! pack {
    ($name:literal, $code:literal) => {
        include_str!(concat!(
            "../../../vendor/flickwort/app/src/main/assets/pack_",
            $name,
            "_",
            $code,
            ".txt"
        ))
    };
}

macro_rules! engine {
    ($code:literal, $words:expr) => {
        load(
            $words,
            data!("context_", $code, ".bin"),
            data!("net_", $code, ".bin"),
            &[pack!("tech", $code), pack!("internet", $code), pack!("gaming", $code)],
        )
    };
}

fn load(words: &str, context: &'static [u8], net: &'static [u8], packs: &[&str]) -> Engine {
    let context = Context::read(context).expect("the context data fits the engine");
    let net = Net::read(net).expect("the network fits the engine");
    let mut engine = Engine::new(Words::parse(words), Some(context), Some(net));
    // A checker marks and fixes what is there. It has no reason to look away from rude words.
    engine.allow_rude(true);
    // Words like "npm" and "geupdatet", which ordinary word lists don't have.
    engine.set_packs(&packs.join("\n"));
    engine
}

const GERMAN_WORDS: &str = include_str!("../../../vendor/flickwort/engine/words/words_de.txt");
const ENGLISH_WORDS: &str = include_str!("../../../vendor/flickwort/engine/words/words_en.txt");
/// How often a word is used that is in most texts. There are a few hundred of them.
const EVERYDAY: f32 = 5.3;

pub struct Engines {
    german: Engine,
    english: Engine,
    grammar: Grammar,
    /// In small letters, for each language.
    everyday: [HashSet<String>; 2],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Language {
    German,
    English,
}

impl Engines {
    pub fn load(layout: Layout) -> Self {
        // Each takes a moment, and they don't need each other.
        let (mut german, mut english, grammar) = std::thread::scope(|scope| {
            let german = scope.spawn(|| engine!("de", GERMAN_WORDS));
            let english = scope.spawn(|| engine!("en", ENGLISH_WORDS));
            let grammar = Grammar::read(data!("grammar.bin")).expect("the network fits the engine");
            (german.join().unwrap(), english.join().unwrap(), grammar)
        });
        german.set_keyboard(layout.keyboard());
        english.set_keyboard(layout.keyboard());
        let everyday = [GERMAN_WORDS, ENGLISH_WORDS].map(|words| common_words(words, EVERYDAY));
        Self { german, english, grammar, everyday }
    }

    /// Words that are right in both languages.
    pub fn learn(&mut self, words: &[String]) {
        for engine in [&mut self.german, &mut self.english] {
            engine.set_learned(words.iter().map(String::as_str));
        }
    }

    /// Whether it is one of the words that are everywhere, like "this".
    pub fn is_everyday(&self, languages: &[Language], word: &str) -> bool {
        let word = word.to_lowercase();
        languages.iter().any(|language| self.everyday[*language as usize].contains(&word))
    }

    /// The language of the last sentence in `text`. Its letters count too, if most words are unknown.
    pub fn language_of(&self, languages: &[Language], text: &str) -> Option<Language> {
        language_of(&self.engines(languages), text).map(|index| languages[index])
    }

    /// The words that are closest to a misspelled one, best first.
    pub fn near_words(&self, language: Language, wrong: &str, limit: usize) -> Vec<&'static str> {
        near_words(word_list(language), wrong, limit)
    }

    /// Two common words that lost the space and a letter between them, the most common ones first.
    pub fn near_pairs(&self, language: Language, wrong: &str) -> Vec<String> {
        near_pairs(word_list(language), wrong)
    }

    /// Whether the word at `range` is right as it is.
    pub fn is_right(&self, languages: &[Language], text: &str, range: Range<usize>) -> bool {
        let checked = check(&self.engines(languages), text, 1);
        checked.iter().any(|word| word.range == range && word.verdict == Verdict::Right)
    }

    pub fn knows(&self, language: Language, word: &str) -> bool {
        self.engine(language).knows(word)
    }

    /// Finds what to fix in one paragraph. The first language is the likelier one.
    pub fn proofread(&self, languages: &[Language], text: &str) -> Vec<Fix> {
        proofread(&self.readers(languages), text)
    }

    /// The mistakes in a line that are known word by word.
    pub fn mistakes(&self, language: Language, line: &str) -> Vec<Mistake> {
        mistakes(line, language == Language::German, &|word| self.knows(language, word))
    }

    /// What is certainly the wrong word in a sentence that may still go on, and the right one.
    pub fn mend(
        &self,
        languages: &[Language],
        text: &str,
        ends: bool,
    ) -> Vec<(Range<usize>, String)> {
        let fixes = mend(&self.readers(languages), text, ends);
        fixes.into_iter().map(|fix| (fix.range, fix.text)).collect()
    }

    /// The misspelled words that can only have been meant in one way, whatever the sentence says.
    pub fn sure_spellings(
        &self,
        languages: &[Language],
        text: &str,
    ) -> Vec<(Range<usize>, String)> {
        let checked = check(&self.engines(languages), text, 1);
        let sure = checked.into_iter().filter(|w| w.is_certain && w.verdict == Verdict::Misspelled);
        sure.filter_map(|w| Some((w.range, w.suggestions.into_iter().next()?))).collect()
    }

    fn readers(&self, languages: &[Language]) -> Vec<Reader<'_>> {
        let reader =
            |l: &Language| Reader { engine: self.engine(*l), grammar: Some(&self.grammar) };
        languages.iter().map(reader).collect()
    }

    fn engines(&self, languages: &[Language]) -> Vec<&Engine> {
        languages.iter().map(|l| self.engine(*l)).collect()
    }

    fn engine(&self, language: Language) -> &Engine {
        match language {
            Language::German => &self.german,
            Language::English => &self.english,
        }
    }
}

fn word_list(language: Language) -> &'static str {
    match language {
        Language::German => GERMAN_WORDS,
        Language::English => ENGLISH_WORDS,
    }
}
