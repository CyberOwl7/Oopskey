use std::collections::{HashMap, HashSet};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

use harper_core::linting::{Lint, LintGroup, LintKind, Linter, Suggestion};
use harper_core::parsers::PlainEnglish;
use harper_core::spell::{Dictionary, FstDictionary};
use harper_core::{Dialect, Document};

use crate::{English, Settings};

/// How many suggestions an issue keeps at most.
const MAX_FIXES: usize = 4;
/// Lines remembered between checks, so that typing re-checks only the line being edited.
const CACHE_LINES: usize = 2000;

/// Everyday chat shorthand that the engine would otherwise flag or expand.
const CASUAL: &[&str] = &[
    "afaik", "asap", "brb", "btw", "fwiw", "fyi", "gg", "idk", "iirc", "ikr", "imho", "imo", "irl",
    "lgtm", "lmao", "lol", "nvm", "ofc", "ok", "omg", "omw", "pls", "plz", "rofl", "smh", "tbh",
    "thx", "tldr", "ttyl", "ty", "wip", "wtf", "yw",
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
    pub fixes: Vec<Fix>,
}

impl Issue {
    /// Names this complaint wherever it appears, for "ignore".
    pub fn ignore_key(&self) -> String {
        match self.kind {
            Kind::Spelling => format!("spelling\t{}", self.text.to_lowercase()),
            Kind::Grammar => format!("{}\t{}", self.message, self.text.to_lowercase()),
        }
    }
}

pub struct Checker {
    dictionary: Arc<FstDictionary>,
    linter: LintGroup,
    style: bool,
    cache: HashMap<String, Vec<Issue>>,
    words: HashSet<String>,
    ignored: HashSet<String>,
}

impl Checker {
    pub fn new(settings: &Settings) -> Self {
        let dictionary = FstDictionary::curated();
        let dialect = match settings.english {
            English::American => Dialect::American,
            English::British => Dialect::British,
            English::Canadian => Dialect::Canadian,
            English::Australian => Dialect::Australian,
            English::Indian => Dialect::Indian,
        };
        Self {
            linter: LintGroup::new_curated(dictionary.clone(), dialect),
            dictionary,
            style: settings.style_suggestions,
            cache: HashMap::new(),
            words: HashSet::new(),
            ignored: HashSet::new(),
        }
    }

    pub fn set_words(&mut self, words: impl IntoIterator<Item = String>) {
        self.words = words.into_iter().map(|w| normalize(&w)).collect();
    }

    pub fn set_ignored(&mut self, keys: impl IntoIterator<Item = String>) {
        self.ignored = keys.into_iter().collect();
    }

    /// Checks `text` and returns its issues in reading order, none overlapping.
    pub fn check(&mut self, text: &str) -> Vec<Issue> {
        let mut out = Vec::new();
        let mut offset = 0;
        // Whether the line above runs on into this one, as in hard-wrapped text.
        let mut runs_on = false;
        for piece in text.split_inclusive(is_line_break) {
            // The "\n" of "\r\n" comes as a piece of its own and is not a blank line.
            let second_half = piece == "\n" && text_before(text, offset) == Some('\r');
            let line = piece.trim_end_matches(is_line_break);
            for issue in self.check_line(line) {
                let at_line_start = line.chars().take(issue.start).all(char::is_whitespace);
                let wrapped = runs_on && at_line_start && issue.message.contains("capital letter");
                if !wrapped && !self.is_accepted(&issue) {
                    out.push(Issue {
                        start: issue.start + offset,
                        end: issue.end + offset,
                        ..issue
                    });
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

    fn is_accepted(&self, issue: &Issue) -> bool {
        self.ignored.contains(&issue.ignore_key())
            || (issue.kind == Kind::Spelling && self.words.contains(&normalize(&issue.text)))
    }

    fn check_line(&mut self, line: &str) -> Vec<Issue> {
        if line.trim().is_empty() {
            return Vec::new();
        }
        if let Some(hit) = self.cache.get(line) {
            return hit.clone();
        }
        // A fault in one of the engine's many rules must not stop all checking.
        let attempt = AssertUnwindSafe(|| self.check_line_uncached(line));
        let issues = catch_unwind(attempt).unwrap_or_default();
        if self.cache.len() >= CACHE_LINES {
            self.cache.clear();
        }
        self.cache.insert(line.to_owned(), issues.clone());
        issues
    }

    fn check_line_uncached(&mut self, line: &str) -> Vec<Issue> {
        let document = Document::new(line, &PlainEnglish, &self.dictionary);
        if !self.looks_english(&document) {
            return Vec::new();
        }
        let source: Vec<char> = line.chars().collect();
        let mut lints = self.linter.lint(&document);
        lints.retain(|l| {
            l.span.start < l.span.end
                && l.span.end <= source.len()
                && (self.style || !is_style(l.lint_kind))
                && !CASUAL.contains(&l.get_str(&source).to_lowercase().as_str())
                && !is_code_like(&source, l.span.start, l.span.end)
        });
        // Best first: the engine's own priority, then lints that offer a fix, then the shorter one.
        lints.sort_by_key(|l| (l.priority, l.suggestions.is_empty(), l.span.len()));

        let mut issues: Vec<Issue> = Vec::new();
        for lint in &lints {
            let (start, end) = (lint.span.start, lint.span.end);
            match issues.iter_mut().find(|i| i.start < end && start < i.end) {
                Some(issue) if (issue.start, issue.end) == (start, end) => add_fixes(issue, lint),
                Some(_) => {}
                None => {
                    let mut issue = Issue {
                        start,
                        end,
                        text: lint.get_str(&source),
                        kind: match lint.lint_kind {
                            LintKind::Spelling | LintKind::Typo => Kind::Spelling,
                            _ => Kind::Grammar,
                        },
                        message: lint.message.replace('`', "\""),
                        fixes: Vec::new(),
                    };
                    add_fixes(&mut issue, lint);
                    issues.push(issue);
                }
            }
        }
        issues.sort_by_key(|i| i.start);
        issues
    }

    /// False when most words are unknown, which means another language or not prose at all.
    fn looks_english(&self, document: &Document) -> bool {
        let (mut words, mut unknown) = (0, 0);
        for token in document.tokens().filter(|t| t.kind.is_word()) {
            words += 1;
            let word = token.get_ch(document.get_source());
            unknown += usize::from(!self.dictionary.contains_word(word));
        }
        words < 4 || unknown * 2 <= words
    }
}

fn is_line_break(c: char) -> bool {
    matches!(c, '\n' | '\r' | '\u{b}' | '\u{c}' | '\u{2028}' | '\u{2029}')
}

fn text_before(text: &str, char_index: usize) -> Option<char> {
    text.chars().nth(char_index.checked_sub(1)?)
}

fn is_style(kind: LintKind) -> bool {
    matches!(
        kind,
        LintKind::Enhancement | LintKind::Readability | LintKind::Style | LintKind::Redundancy
    )
}

fn add_fixes(issue: &mut Issue, lint: &Lint) {
    for suggestion in &lint.suggestions {
        if issue.fixes.len() >= MAX_FIXES {
            return;
        }
        let replacement: String = match suggestion {
            Suggestion::ReplaceWith(c) => c.iter().collect(),
            Suggestion::InsertAfter(c) => issue.text.chars().chain(c.iter().copied()).collect(),
            Suggestion::Remove => String::new(),
        };
        let seen = issue.fixes.iter().any(|f| f.replacement.trim() == replacement.trim());
        if seen || replacement == issue.text {
            continue;
        }
        let label = if replacement.trim().is_empty() {
            format!("Remove \u{201c}{}\u{201d}", issue.text.trim())
        } else {
            replacement.trim().to_owned()
        };
        issue.fixes.push(Fix { label, replacement });
    }
}

/// Paths, links, handles, file names and identifiers are not prose, so nothing in them is flagged.
fn is_code_like(source: &[char], start: usize, end: usize) -> bool {
    let word = &source[start..end];
    // A phrase was flagged, so the pieces on each side are ordinary words.
    if word.iter().any(|c| c.is_whitespace()) {
        return false;
    }
    let from = source[..start].iter().rposition(|c| c.is_whitespace()).map_or(0, |i| i + 1);
    let to = source[end..].iter().position(|c| c.is_whitespace()).map_or(source.len(), |i| end + i);
    let around = &source[from..to];

    let symbols = ['\\', '@', '_', '=', '<', '>', '{', '}', '\u{fffc}'];
    let is_address =
        around.windows(3).any(|w| w == [':', '/', '/'] || (w[0] == '/' && w[2] == '/'));
    // "notes.txt" or "v1.2", but not "end.Next", which is a missing space.
    let has_inner_dot = around.windows(3).any(|w| {
        w[1] == '.' && w[0].is_alphanumeric() && (w[2].is_lowercase() || w[2].is_numeric())
    });
    let is_tag = around.len() > 1 && matches!(around[0], '#' | '/' | '-' | '$');
    let has_digit = word.iter().any(|c| c.is_numeric());
    let is_camel = word.windows(2).any(|w| w[0].is_lowercase() && w[1].is_uppercase());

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
