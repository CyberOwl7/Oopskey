use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::panic::{AssertUnwindSafe, catch_unwind};

use flickwort_engine::FixKind;

use crate::Settings;
use crate::engine::{Engines, Language, Layout};
use crate::phrases::Phrases;

/// Lines remembered between checks, so that typing re-checks only the line being edited.
const CACHE_LINES: usize = 2000;
/// Longer lines are not prose, but data that somebody pasted.
const LONGEST_LINE: usize = 5000;

/// Shorthand that people use in chats on purpose.
const CASUAL: &[&str] = &[
    "afaik", "asap", "brb", "btw", "fwiw", "fyi", "gg", "idk", "iirc", "ikr", "imho", "imo", "irl",
    "lgtm", "lmao", "lol", "nvm", "ofc", "ok", "omg", "omw", "rofl", "smh", "tbh", "tldr", "ttyl",
    "wip", "wtf", "yw", "hdl", "kp", "mfg", "vllt", "vlt", "iwie", "iwas", "iwann", "digga", "ka",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Spelling,
    Grammar,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fix {
    pub label: String,
    /// What the flagged text becomes. Empty means the text is removed.
    pub replacement: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Issue {
    /// Position in the checked text, counted in `char`s. `end` is exclusive.
    pub start: usize,
    pub end: usize,
    pub text: String,
    pub kind: Kind,
    pub message: String,
    /// Best first.
    pub fixes: Vec<Fix>,
}

impl Issue {
    /// Names this complaint wherever it appears, for "ignore".
    pub fn ignore_key(&self) -> String {
        match (self.kind, self.fixes.first()) {
            (Kind::Grammar, Some(fix)) => {
                format!("{}\t{}", self.text.to_lowercase(), fix.replacement)
            }
            _ => format!("spelling\t{}", self.text.to_lowercase()),
        }
    }
}

/// An issue before it is known whether the person wants to see it.
#[derive(Clone)]
struct Finding {
    issue: Issue,
    is_certain: bool,
    /// The only thing wrong is a small letter at the start of the line.
    is_line_start: bool,
}

pub struct Checker {
    engines: Engines,
    phrases: Phrases,
    languages: Vec<Language>,
    show_unsure: bool,
    /// What was found in a line, for the language that the whole text is most likely in.
    cache: HashMap<(Language, String), Vec<Finding>>,
    words: HashSet<String>,
    ignored: HashSet<String>,
}

impl Checker {
    pub fn new(settings: &Settings, layout: Layout) -> Self {
        let mut checker = Self {
            engines: Engines::load(layout),
            phrases: Phrases::load(),
            languages: Vec::new(),
            show_unsure: false,
            cache: HashMap::new(),
            words: HashSet::new(),
            ignored: HashSet::new(),
        };
        checker.configure(settings);
        checker
    }

    pub fn configure(&mut self, settings: &Settings) {
        self.languages.clear();
        self.languages.extend(settings.german.then_some(Language::German));
        self.languages.extend(settings.english.then_some(Language::English));
        self.show_unsure = settings.unsure_suggestions;
        self.cache.clear();
    }

    pub fn set_words(&mut self, words: Vec<String>) {
        let normal: HashSet<String> = words.iter().map(|w| normalize(w)).collect();
        if normal != self.words {
            self.engines.learn(&words);
            self.words = normal;
            self.cache.clear();
        }
    }

    pub fn set_ignored(&mut self, keys: impl IntoIterator<Item = String>) {
        self.ignored = keys.into_iter().collect();
    }

    /// Checks `text` and returns its issues in reading order, none overlapping.
    pub fn check(&mut self, text: &str) -> Vec<Issue> {
        let Some(language) = self.language_of(text) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        let mut offset = 0;
        // Whether the line above runs on into this one, as in hard-wrapped text.
        let mut runs_on = false;
        let mut before = None;
        for piece in text.split_inclusive(is_line_break) {
            // The "\n" of "\r\n" comes as a piece of its own and is not a blank line.
            let second_half = piece == "\n" && before == Some('\r');
            before = piece.chars().next_back();
            let line = piece.trim_end_matches(is_line_break);
            for found in self.check_line(language, line) {
                let is_wanted = (found.is_certain || self.show_unsure)
                    && !(found.is_line_start && runs_on)
                    && !self.is_accepted(&found.issue);
                if is_wanted {
                    let issue = found.issue;
                    let (start, end) = (issue.start + offset, issue.end + offset);
                    out.push(Issue { start, end, ..issue });
                }
            }
            if !second_half {
                let line = line.trim_end();
                runs_on = !line.is_empty() && !line.ends_with(['.', '!', '?', ':', '…', '"', '”']);
            }
            offset += piece.chars().count();
        }
        out
    }

    /// The language that has more of the words. `None` if no language is turned on.
    fn language_of(&self, text: &str) -> Option<Language> {
        let words: Vec<&str> =
            text.split(|c: char| !c.is_alphabetic()).filter(|w| w.len() > 1).take(200).collect();
        let known =
            |language: Language| words.iter().filter(|w| self.engines.knows(language, w)).count();
        self.languages.iter().copied().rev().max_by_key(|l| known(*l))
    }

    fn is_accepted(&self, issue: &Issue) -> bool {
        self.ignored.contains(&issue.ignore_key())
            || (issue.kind == Kind::Spelling && self.words.contains(&normalize(&issue.text)))
    }

    fn check_line(&mut self, language: Language, line: &str) -> Vec<Finding> {
        if line.trim().is_empty() || line.len() > LONGEST_LINE {
            return Vec::new();
        }
        let key = (language, line.to_owned());
        if let Some(hit) = self.cache.get(&key) {
            return hit.clone();
        }
        // A fault with one odd line must not stop all checking.
        let attempt = AssertUnwindSafe(|| self.check_line_uncached(language, line));
        let found = catch_unwind(attempt).unwrap_or_default();
        if self.cache.len() >= CACHE_LINES {
            self.cache.clear();
        }
        self.cache.insert(key, found.clone());
        found
    }

    fn check_line_uncached(&self, language: Language, line: &str) -> Vec<Finding> {
        if !self.is_known_language(line) {
            return Vec::new();
        }
        let mut languages = self.languages.clone();
        languages.sort_by_key(|l| *l != language);

        // Few people start a chat message with a capital.
        let is_sentence = line.trim_end().ends_with(['.', '!', '?', '…']);
        let mut found: Vec<(Range<usize>, Finding)> = Vec::new();
        for fix in self.engines.proofread(&languages, line) {
            let is_spelling = fix.kind == FixKind::Spelling;
            let replacements = std::iter::once(&fix.text).chain(&fix.others);
            let (range, mut replacements) = with_neighbor(line, fix.range.clone(), replacements);
            let wrong = &line[range.clone()];
            if CASUAL.contains(&wrong.to_lowercase().as_str()) || is_code_like(line, &range) {
                continue;
            }
            let is_line_start = line[..range.start].trim().is_empty();
            if !is_sentence {
                // Nor do they need a mark at the end, or an "I" before "am on my way".
                let is_line_end = line[range.end..].trim().is_empty()
                    && replacements[0].strip_suffix(['.', '?', '!']) == Some(wrong);
                if is_line_end || is_line_start && fix.range.is_empty() && !is_mark(&fix.text) {
                    continue;
                }
                if is_line_start && fix.kind == FixKind::Marks && wrong != "i" {
                    for replacement in &mut replacements {
                        *replacement = with_first_letter_of(wrong, replacement);
                    }
                    if replacements[0] == wrong {
                        continue;
                    }
                }
            }
            let is_line_start =
                is_line_start && wrong != "i" && replacements[0] == capitalized(wrong);
            let message = message(fix.kind, wrong, &replacements[0]);
            let kind = if is_spelling { Kind::Spelling } else { Kind::Grammar };
            let issue = issue(line, &range, kind, message, replacements);
            // An unknown word is worth a mark even if it isn't clear which one was meant.
            let is_certain = fix.is_certain || is_spelling;
            found.push((range, Finding { issue, is_certain, is_line_start }));
        }
        for phrase in self.phrases.find(line) {
            let overlaps = |range: &Range<usize>| {
                range.start < phrase.range.end && phrase.range.start < range.end
            };
            found.retain(|(range, _)| !overlaps(range));
            let message = phrase.reason.to_owned();
            let issue = issue(line, &phrase.range, Kind::Grammar, message, vec![phrase.right]);
            let finding = Finding { issue, is_certain: true, is_line_start: false };
            found.push((phrase.range, finding));
        }
        found.sort_by_key(|(range, _)| (range.start, range.end));
        let mut end = 0;
        found.retain(|(range, _)| {
            let is_free = range.start >= end;
            end = end.max(range.end);
            is_free
        });
        found.into_iter().map(|(_, finding)| finding).collect()
    }

    /// False when most words are unknown, which means another language or not prose at all.
    fn is_known_language(&self, line: &str) -> bool {
        let words: Vec<&str> =
            line.split(|c: char| !c.is_alphabetic()).filter(|w| w.chars().count() > 1).collect();
        let most_known = self
            .languages
            .iter()
            .map(|l| words.iter().filter(|w| self.engines.knows(*l, w)).count())
            .max()
            .unwrap_or(0);
        words.len() < 4 || most_known * 2 >= words.len()
    }
}

fn issue(
    line: &str,
    range: &Range<usize>,
    kind: Kind,
    message: String,
    replacements: Vec<String>,
) -> Issue {
    let start = line[..range.start].chars().count();
    let text = line[range.clone()].to_owned();
    let fixes = replacements.into_iter().map(|replacement| {
        let shown = replacement.trim();
        let label = match shown {
            "" if text.trim().is_empty() => "One space".to_owned(),
            "" => format!("Remove “{}”", text.trim()),
            _ => shown.to_owned(),
        };
        Fix { label, replacement }
    });
    let end = start + text.chars().count();
    Issue { start, end, kind, message, fixes: fixes.collect(), text }
}

/// Something that is only missing has no place to underline. Then the word before it is marked
/// too, or the one behind it at the start of a line.
fn with_neighbor<'a>(
    line: &str,
    range: Range<usize>,
    replacements: impl Iterator<Item = &'a String>,
) -> (Range<usize>, Vec<String>) {
    if !line[range.clone()].trim().is_empty() {
        return (range, replacements.cloned().collect());
    }
    let is_gap = |c: char| c.is_whitespace();
    let before = line[..range.start].trim_end();
    let start =
        before.rfind(is_gap).map_or(0, |i| i + line[i..].chars().next().unwrap().len_utf8());
    if start < range.start {
        let kept = &line[start..range.start];
        return (start..range.end, replacements.map(|r| format!("{kept}{r}")).collect());
    }
    let after = &line[range.end..];
    let skipped = after.len() - after.trim_start().len();
    let end = after[skipped..].find(is_gap).map_or(line.len(), |i| range.end + skipped + i);
    let kept = &line[range.end..end];
    (range.start..end, replacements.map(|r| format!("{r}{kept}")).collect())
}

fn message(kind: FixKind, wrong: &str, right: &str) -> String {
    let letters = |s: &str| s.chars().filter(|c| c.is_alphanumeric()).collect::<String>();
    let count = |s: &str| s.split_whitespace().count();
    let commas = |s: &str| s.matches(',').count();
    let text = match kind {
        FixKind::Spelling => "Not spelled like this",
        FixKind::Order => "The words are in the wrong order",
        FixKind::Grammar if count(right) > count(wrong) => "A word is missing",
        FixKind::Grammar if count(right) < count(wrong) => "A word is too much",
        FixKind::Grammar => "Another word or form fits here",
        FixKind::Marks if letters(wrong) != letters(right) => {
            if right.starts_with(char::is_uppercase) {
                "Starts with a capital letter"
            } else {
                "Starts with a small letter"
            }
        }
        FixKind::Marks if commas(right) > commas(wrong) => "A comma is missing",
        FixKind::Marks if commas(right) < commas(wrong) => "The comma is too much",
        FixKind::Marks => "Punctuation or spacing",
    };
    text.to_owned()
}

fn is_mark(text: &str) -> bool {
    !text.contains(char::is_alphanumeric)
}

fn with_first_letter_of(word: &str, text: &str) -> String {
    let mut letters = text.chars();
    match (word.chars().next(), letters.next()) {
        (Some(kept), Some(first)) if first.to_lowercase().eq(kept.to_lowercase()) => {
            std::iter::once(kept).chain(letters).collect()
        }
        _ => text.to_owned(),
    }
}

fn capitalized(word: &str) -> String {
    let mut letters = word.chars();
    letters.next().map_or(String::new(), |c| c.to_uppercase().chain(letters).collect())
}

fn is_line_break(c: char) -> bool {
    matches!(c, '\n' | '\r' | '\u{b}' | '\u{c}' | '\u{2028}' | '\u{2029}')
}

/// Paths, links, handles, file names and identifiers are not prose, so nothing in them is flagged.
fn is_code_like(line: &str, range: &Range<usize>) -> bool {
    let word = &line[range.clone()];
    // A phrase was flagged, so the pieces on each side are ordinary words.
    if word.trim().contains(char::is_whitespace) {
        return false;
    }
    let from = line[..range.start].rfind(char::is_whitespace).map_or(0, |i| i + 1);
    let to = line[range.end..].find(char::is_whitespace).map_or(line.len(), |i| range.end + i);
    let around: Vec<char> = line.get(from..to).unwrap_or(word).trim().chars().collect();
    let letters: Vec<char> = word.chars().collect();

    let symbols = ['\\', '@', '_', '=', '<', '>', '{', '}', '\u{fffc}'];
    let is_address =
        around.windows(3).any(|w| w == [':', '/', '/'] || (w[0] == '/' && w[2] == '/'));
    // "notes.txt" or "v1.2", but not "end.Next", which is a missing space.
    let has_inner_dot = around.windows(3).any(|w| {
        w[1] == '.' && w[0].is_alphanumeric() && (w[2].is_lowercase() || w[2].is_numeric())
    });
    let is_tag = around.len() > 1 && matches!(around[0], '#' | '/' | '-' | '$');
    let has_digit = letters.iter().any(|c| c.is_numeric());
    let is_camel = letters.windows(2).any(|w| w[0].is_lowercase() && w[1].is_uppercase());

    around.iter().any(|c| symbols.contains(c))
        || is_address
        || has_inner_dot
        || is_tag
        || has_digit
        || is_camel
}

/// Folds case and drops a possessive, so adding "Oopskey" also accepts "oopskey" and "Oopskey's".
fn normalize(word: &str) -> String {
    let word = word.trim().replace('\u{2019}', "'").to_lowercase();
    word.strip_suffix("'s").map(str::to_owned).unwrap_or(word)
}
