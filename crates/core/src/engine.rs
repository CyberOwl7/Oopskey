//! Flickwort's engine with its German and English data, which are part of the program.

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use flickwort_engine::{
    Context, Engine, Fix, FixKind, Grammar, Keyboard, Mistake, Net, Reader, Verdict, Words, check,
    language_of, mend, mistakes, proofread,
};

use crate::near::{common_words, is_one_slip, near_pairs, near_words};

/// German words that people put into English sentences on purpose.
const BORROWED: &[&str] =
    &["bitte", "danke", "doch", "genau", "kaputt", "nein", "schnell", "tschüss"];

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
    ($code:literal) => {
        load(
            include_bytes!(concat!(env!("OUT_DIR"), "/words_", $code, ".bin")),
            data!("context_", $code, ".bin"),
            data!("net_", $code, ".bin"),
            &[pack!("tech", $code), pack!("internet", $code), pack!("gaming", $code)],
        )
    };
}

fn load(
    words: &'static [u8],
    context: &'static [u8],
    net: &'static [u8],
    packs: &[&str],
) -> Engine {
    let context = Context::read(context).expect("the context data fits the engine");
    let net = Net::read(net).expect("the network fits the engine");
    let words = Words::read(words).expect("the word list fits the engine");
    let mut engine = Engine::new(words, Some(context), Some(net));
    // A checker marks and fixes what is there. It has no reason to look away from rude words.
    engine.allow_rude(true);
    // Words like "npm" and "geupdatet", which ordinary word lists don't have.
    engine.set_packs(&packs.join("\n"));
    engine
}

/// The words that can be offered, one on each line with how often it is used. Made by the build script.
const GERMAN_WORDS: &str = include_str!(concat!(env!("OUT_DIR"), "/offered_de.txt"));
const ENGLISH_WORDS: &str = include_str!(concat!(env!("OUT_DIR"), "/offered_en.txt"));
/// How often a word is used that is in most texts. There are a few hundred of them.
const EVERYDAY: f32 = 5.3;
/// How often the other word of a pair must be used if one of them is that common.
const WITH_COMMON: f32 = 4.0;
/// Words that are used less often are hardly ever right next to a misplaced space.
const USUAL: f32 = 3.5;

/// In lines with more words than this, a word is only judged by this many on each side of it.
const LONG_LINE: usize = 60;
const WORDS_AROUND: usize = 12;

pub struct Engines {
    german: Engine,
    english: Engine,
    grammar: Grammar,
    /// The words that are not rare, in small letters, and how often they are used. For each language.
    usual: [HashMap<String, f32>; 2],
    /// Words that the person added, in small letters.
    learned: HashSet<String>,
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
            let german = scope.spawn(|| engine!("de"));
            let english = scope.spawn(|| engine!("en"));
            let grammar = Grammar::read(data!("grammar.bin")).expect("the network fits the engine");
            (german.join().unwrap(), english.join().unwrap(), grammar)
        });
        german.set_keyboard(layout.keyboard());
        english.set_keyboard(layout.keyboard());
        let usual = [GERMAN_WORDS, ENGLISH_WORDS].map(|words| common_words(words, USUAL));
        Self { german, english, grammar, usual, learned: HashSet::new() }
    }

    /// Words that are right in both languages.
    pub fn learn(&mut self, words: &[String]) {
        self.learned = words.iter().map(|word| word.to_lowercase()).collect();
        for engine in [&mut self.german, &mut self.english] {
            engine.set_learned(words.iter().map(String::as_str));
        }
    }

    /// Whether it is one of the words that are everywhere, like "this".
    pub fn is_everyday(&self, languages: &[Language], word: &str) -> bool {
        let word = word.to_lowercase();
        languages.iter().any(|language| self.often(*language, &word) >= EVERYDAY)
    }

    /// How often a word in small letters is used, or 0 if it is rare.
    fn often(&self, language: Language, word: &str) -> f32 {
        self.usual[language as usize].get(word).copied().unwrap_or(0.0)
    }

    /// Two words with the space one letter too early or too late, like "thisi s", and what was meant.
    /// The first language is the one of the line.
    pub fn misplaced_spaces(
        &self,
        languages: &[Language],
        line: &str,
    ) -> Vec<(Range<usize>, String)> {
        let mut words: Vec<Range<usize>> = Vec::new();
        for (start, word) in words_of(line) {
            let marks = |c: char| !c.is_alphanumeric();
            let bare = word.trim_start_matches(marks);
            let start = start + word.len() - bare.len();
            words.push(start..start + bare.trim_end_matches(marks).len());
        }
        let mut found: Vec<(Range<usize>, String)> = Vec::new();
        for pair in words.windows(2) {
            let (left, right) = (&line[pair[0].clone()], &line[pair[1].clone()]);
            let is_next = matches!(&line[pair[0].end..pair[1].start], " " | "\u{a0}");
            let is_free = found.last().is_none_or(|(range, _)| range.end <= pair[0].start);
            if !is_next || !is_free || !(left.chars().chain(right.chars())).all(char::is_alphabetic)
            {
                continue;
            }
            // A name, most likely, unless the sentence starts here.
            let before = line[..pair[0].start].trim_end();
            let is_start = before.is_empty() || before.ends_with(['.', '!', '?', ':']);
            // "What i sthis" has become "What I sthis" by now.
            let small = if left == "I" && !is_start { "i" } else { left };
            if small.starts_with(char::is_uppercase) && !is_start {
                continue;
            }
            // The first words of a line don't always tell its language, so the words may be right in any.
            let meant = languages
                .iter()
                .find_map(|language| self.with_space_moved(*language, languages, small, right));
            found.extend(meant.map(|meant| (pair[0].start..pair[1].end, meant)));
        }
        found
    }

    fn with_space_moved(
        &self,
        language: Language,
        readers: &[Language],
        left: &str,
        right: &str,
    ) -> Option<String> {
        // What fits both ways may be meant.
        let is_right = |reader: Language, word: &str| {
            let small = word.to_lowercase();
            let is_letter = word.chars().count() == 1;
            self.learned.contains(&small)
                || is_letter && matches!(small.as_str(), "a" | "i")
                || !is_letter && self.often(reader, &small) > 0.0
        };
        let joined = format!("{left}{right}");
        let small = joined.to_lowercase();
        // In "ther are", only the first word is wrong.
        let is_ordinary =
            |word: &str| word.chars().count() > 1 && self.is_everyday(&[language], word);
        if is_ordinary(left) || is_ordinary(right) {
            return None;
        }
        if readers.iter().any(|reader| is_right(*reader, left) && is_right(*reader, right))
            || readers.iter().any(|reader| self.often(*reader, &small) >= WITH_COMMON)
        {
            return None;
        }
        let share = |word: &str| {
            let is_letter = word.chars().count() == 1;
            let is_word = !is_letter || language == Language::English && matches!(word, "a" | "I");
            if is_word { self.often(language, &word.to_lowercase()) } else { 0.0 }
        };
        let last = left.char_indices().next_back()?.0;
        let first = right.chars().next()?.len_utf8();
        let later = (&joined[..left.len() + first], &joined[left.len() + first..]);
        let earlier = (&joined[..last], &joined[last..]);
        [earlier, later]
            .into_iter()
            .filter(|(one, other)| !one.is_empty() && !other.is_empty())
            .map(|(one, other)| {
                (share(one).min(share(other)), share(one).max(share(other)), one, other)
            })
            .filter(|(least, most, ..)| *least >= WITH_COMMON && *most >= EVERYDAY)
            .max_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(.., one, other)| format!("{one} {other}"))
    }

    /// Words that are only right in another language than the one around them, but one slip away from a
    /// word of this one, like "buch" in "we had a buch of them".
    pub fn strays(
        &self,
        language: Language,
        others: &[Language],
        line: &str,
    ) -> Vec<(Range<usize>, String)> {
        let words: Vec<(Range<usize>, &str)> = words_of(line)
            .map(|(start, word)| {
                let bare = word.trim_start_matches(|c: char| ",;:(".contains(c));
                let start = start + word.len() - bare.len();
                let bare = bare.trim_end_matches(|c: char| ",;:.!?)…".contains(c));
                (start..start + bare.len(), bare)
            })
            .collect();
        let is_known =
            |word: &str| self.knows(language, word) || !word.contains(char::is_alphabetic);
        let is_stray = |at: usize| {
            let word = words[at].1;
            word.chars().count() > 3
                && word.chars().all(char::is_lowercase)
                && !self.learned.contains(word)
                && !BORROWED.contains(&word)
                && !self.knows(language, word)
                && others.iter().any(|other| *other != language && self.knows(*other, word))
                // Two words of another language next to each other are there on purpose.
                && words[at.saturating_sub(2)..(at + 3).min(words.len())]
                    .iter()
                    .all(|(_, near)| *near == word || is_known(near))
        };
        let strays: Vec<&Range<usize>> =
            (0..words.len()).filter(|at| is_stray(*at)).map(|at| &words[at].0).collect();
        if strays.is_empty() || words.iter().filter(|(_, word)| is_known(word)).count() < 4 {
            return Vec::new();
        }
        let fixes = self.proofread(&[language], line);
        // If the words beside it have to change as well, before or after, it is no slip.
        let touches = |range: &Range<usize>, at: &Range<usize>| {
            range != at && range.end + 1 >= at.start && range.start <= at.end + 1
        };
        let is_alone = |fix: &Fix| {
            let at = fix.range.clone();
            // Reading all of a long line again for each of them would take seconds.
            let (from, to) = if words.len() > LONG_LINE {
                let index = words.partition_point(|(range, _)| range.end <= at.start);
                let last = (index + WORDS_AROUND).min(words.len() - 1);
                (words[index.saturating_sub(WORDS_AROUND)].0.start, words[last].0.end)
            } else {
                (0, line.len())
            };
            let right = format!("{}{}{}", &line[from..at.start], fix.text, &line[at.end..to]);
            let now = at.start - from..at.start - from + fix.text.len();
            fixes.iter().all(|other| !touches(&other.range, &at))
                && self
                    .proofread(&[language], &right)
                    .iter()
                    .all(|other| !touches(&other.range, &now))
        };
        fixes
            .iter()
            .filter(|fix| {
                fix.kind == FixKind::Spelling
                    && fix.others.is_empty()
                    && strays.contains(&&fix.range)
                    && is_one_slip(&line[fix.range.clone()], &fix.text)
                    && self.often(language, &fix.text.to_lowercase()) >= WITH_COMMON
                    && is_alone(fix)
            })
            .map(|fix| (fix.range.clone(), fix.text.clone()))
            .collect()
    }

    /// Whether `word` is an ordinary one with the first letter of the next word behind it, like "thisi".
    pub fn has_letter_of_next(&self, languages: &[Language], word: &str) -> bool {
        let Some((at, _)) = word.char_indices().next_back() else { return false };
        word[..at].chars().count() > 1 && self.is_everyday(languages, &word[..at])
    }

    /// The language of the last sentence in `text`. Its letters count too, if most words are unknown.
    pub fn language_of(&self, languages: &[Language], text: &str) -> Option<Language> {
        language_of(&self.engines(languages), text).map(|index| languages[index])
    }

    /// The words that are closest to a misspelled one, best first, and how likely each one is.
    pub fn near_words(
        &self,
        language: Language,
        wrong: &str,
        limit: usize,
    ) -> Vec<(f32, &'static str)> {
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

/// Everything between spaces, and where it starts.
fn words_of(line: &str) -> impl Iterator<Item = (usize, &str)> {
    let words = line.split(char::is_whitespace).filter(|word| !word.is_empty());
    words.map(|word| (word.as_ptr() as usize - line.as_ptr() as usize, word))
}

fn word_list(language: Language) -> &'static str {
    match language {
        Language::German => GERMAN_WORDS,
        Language::English => ENGLISH_WORDS,
    }
}
