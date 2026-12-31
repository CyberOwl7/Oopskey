//! Fixed phrases that people get wrong, such as "bare with me". Most English ones come from the
//! rules of Harper (https://github.com/Automattic/harper, Apache License 2.0).
//!
//! Each line of the lists holds the wrong phrase, what is right, and why, with tabs between them.
//! Square brackets show which part of the phrase to replace. Without them it is all of it.

use std::collections::HashMap;
use std::ops::Range;

const LISTS: [&str; 2] =
    [include_str!("../data/phrases_en.tsv"), include_str!("../data/phrases_de.tsv")];

struct Phrase {
    words: Vec<&'static str>,
    replaced: Range<usize>,
    right: &'static str,
    reason: &'static str,
}

/// All phrases, by their first word.
pub struct Phrases(HashMap<&'static str, Vec<Phrase>>);

/// A wrong phrase in a text. The range is in bytes.
#[derive(Debug, PartialEq)]
pub struct Found {
    pub range: Range<usize>,
    pub right: String,
    pub reason: &'static str,
}

impl Phrases {
    pub fn load() -> Self {
        let mut all: HashMap<&str, Vec<Phrase>> = HashMap::new();
        for line in LISTS.iter().flat_map(|list| list.lines()) {
            let mut cells = line.split('\t');
            let (Some(wrong), Some(right)) = (cells.next(), cells.next()) else { continue };
            let pieces: Vec<&str> = wrong.split_whitespace().collect();
            let from = pieces.iter().position(|w| w.starts_with('[')).unwrap_or(0);
            let to = pieces.iter().position(|w| w.ends_with(']')).unwrap_or(pieces.len() - 1);
            let words: Vec<&str> = pieces.iter().map(|w| w.trim_matches(['[', ']'])).collect();
            let phrase =
                Phrase { replaced: from..to + 1, right, reason: cells.next().unwrap_or(""), words };
            all.entry(phrase.words[0]).or_default().push(phrase);
        }
        for phrases in all.values_mut() {
            phrases.sort_by_key(|p| std::cmp::Reverse(p.words.len()));
        }
        Self(all)
    }

    /// Finds the wrong phrases of one line, the longest where several fit.
    pub fn find(&self, line: &str) -> Vec<Found> {
        let words = words(line);
        let mut found = Vec::new();
        let mut at = 0;
        while at < words.len() {
            let fits = |phrase: &&Phrase| {
                let here = &words[at..];
                here.len() >= phrase.words.len()
                    && phrase.words.iter().zip(here).all(|(wanted, word)| *wanted == word.key)
                    // Nothing but spaces between the words.
                    && here[1..phrase.words.len()].iter().all(|word| word.follows_space)
            };
            let phrases = self.0.get(words[at].key.as_str());
            let Some(phrase) = phrases.and_then(|all| all.iter().find(fits)) else {
                at += 1;
                continue;
            };
            let replaced = &words[at + phrase.replaced.start..at + phrase.replaced.end];
            let range = replaced[0].range.start..replaced[replaced.len() - 1].range.end;
            let right = like(&line[range.clone()], phrase.right);
            if right != line[range.clone()] {
                found.push(Found { range, right, reason: phrase.reason });
            }
            at += phrase.words.len();
        }
        found
    }
}

pub(crate) struct Word {
    pub range: Range<usize>,
    /// In small letters, with a straight apostrophe.
    pub key: String,
    /// Whether there is nothing but spaces between it and the word before.
    pub follows_space: bool,
}

pub(crate) fn words(line: &str) -> Vec<Word> {
    let is_part = |c: char| c.is_alphanumeric() || matches!(c, '\'' | '’' | '-');
    let mut words = Vec::new();
    let mut end = 0;
    let mut rest = line;
    while let Some(skip) = rest.find(is_part) {
        let start = line.len() - rest.len() + skip;
        let length = line[start..].find(|c| !is_part(c)).unwrap_or(line.len() - start);
        words.push(Word {
            range: start..start + length,
            key: line[start..start + length].to_lowercase().replace('’', "'"),
            follows_space: line[end..start].chars().all(|c| c == ' '),
        });
        end = start + length;
        rest = &line[end..];
    }
    words
}

/// Gives `right` the capitals of what it replaces.
pub(crate) fn like(wrong: &str, right: &str) -> String {
    let mut letters = wrong.chars().filter(|c| c.is_alphabetic());
    let starts_upper = letters.next().is_some_and(char::is_uppercase);
    if starts_upper && wrong.chars().count() > 1 && letters.all(char::is_uppercase) {
        return right.to_uppercase();
    }
    let mut out = right.chars();
    match out.next() {
        Some(first) if starts_upper => first.to_uppercase().chain(out).collect(),
        _ => right.to_owned(),
    }
}
