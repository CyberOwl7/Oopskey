use std::collections::{HashMap, HashSet, VecDeque};
use std::ops::Range;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicUsize, Ordering};

use flickwort_engine::{FixKind, Mistake};

use crate::Settings;
use crate::engine::{Engines, Language, Layout};
use crate::near::is_alike;

/// Lines remembered between checks, so that typing re-checks only the line being edited.
const CACHE_LINES: usize = 2000;
/// Longer lines are not prose, but data that somebody pasted.
const LONGEST_LINE: usize = 5000;

/// How many suggestions a misspelled word gets that the engine didn't have.
const MORE_WORDS: usize = 3;
/// How much likelier another word must be to be offered first. One is ten times.
const MUCH_LIKELIER: f32 = 1.0;
/// How many pairs of words are tried for one without its space.
const PAIRS_TRIED: usize = 5;

/// Shorthand that people use in chats on purpose.
const CASUAL: &[&str] = &[
    "afaik", "asap", "brb", "btw", "fwiw", "fyi", "gg", "idk", "iirc", "ikr", "imho", "imo", "irl",
    "lgtm", "lmao", "lol", "nvm", "ofc", "ok", "omg", "omw", "rofl", "smh", "tbh", "tldr", "ttyl",
    "wip", "wtf", "yw", "hdl", "kp", "mfg", "vllt", "vlt", "iwie", "iwas", "iwann", "digga", "ka",
];

const STRAY: &str = "Only right in another language";
const MISPLACED_SPACE: &str = "The space is in the wrong place";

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
    /// It is also clear what was meant.
    is_sure: bool,
    /// The only thing wrong is a small letter at the start of the line.
    is_line_start: bool,
}

pub struct Checker {
    engines: Engines,
    languages: Vec<Language>,
    show_unsure: bool,
    /// What was found in a line, for the language that the whole text is most likely in.
    cache: HashMap<(Language, String), Vec<Finding>>,
    /// More suggestions for a misspelled word between its neighbors.
    near: HashMap<String, (Vec<String>, bool)>,
    words: HashSet<String>,
    ignored: HashSet<String>,
    /// The last finished sentences that were looked at, and what to correct in them.
    finished: (String, Vec<Issue>),
    /// The same for the sentence that is being typed, up to its last finished word.
    unfinished: VecDeque<(String, Vec<Issue>)>,
}

impl Checker {
    pub fn new(settings: &Settings, layout: Layout) -> Self {
        let mut checker = Self {
            engines: Engines::load(layout),
            languages: Vec::new(),
            show_unsure: false,
            cache: HashMap::new(),
            near: HashMap::new(),
            words: HashSet::new(),
            ignored: HashSet::new(),
            finished: Default::default(),
            unfinished: Default::default(),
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
        self.finished = Default::default();
        self.unfinished = Default::default();
        self.near.clear();
    }

    pub fn set_words(&mut self, words: Vec<String>) {
        let normal: HashSet<String> = words.iter().map(|w| normalize(w)).collect();
        if normal != self.words {
            self.engines.learn(&words);
            self.words = normal;
            self.cache.clear();
            self.finished = Default::default();
            self.unfinished = Default::default();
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
        self.fill_cache(language, text);
        let mut out = Vec::new();
        // Misspelled words that may have been meant in more than one way.
        let mut vague = Vec::new();
        let mut offset = 0;
        // Whether the line above runs on into this one, as in hard-wrapped text.
        let mut runs_on = false;
        let mut before = None;
        // Few people start a chat message with a capital, even if a question mark ends it.
        let is_message = !text.trim().contains(is_line_break);
        for piece in text.split_inclusive(is_line_break) {
            // The "\n" of "\r\n" comes as a piece of its own and is not a blank line.
            let second_half = piece == "\n" && before == Some('\r');
            before = piece.chars().next_back();
            let line = piece.trim_end_matches(is_line_break);
            let known = self.cache.get(&(language, line.to_owned()));
            for found in known.into_iter().flatten().cloned() {
                let is_certain = found.is_certain && !(found.is_line_start && is_message);
                let is_wanted = (is_certain || self.show_unsure)
                    && !(found.is_line_start && runs_on)
                    && !self.is_accepted(&found.issue);
                if is_wanted {
                    let issue = found.issue;
                    if issue.kind == Kind::Spelling && !found.is_sure {
                        vague.push((out.len(), line, issue.start));
                    }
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
        for (at, line, start) in vague {
            self.add_near(language, line, start, &mut out[at]);
        }
        out
    }

    /// Adds more suggestions to a misspelled word, which starts at `start` in `line`.
    fn add_near(&mut self, language: Language, line: &str, start: usize, issue: &mut Issue) {
        let wrong = &issue.text;
        if !(3..=20).contains(&wrong.chars().count()) || !wrong.chars().all(char::is_alphabetic) {
            return;
        }
        let start = byte_index(line, start);
        let range = start..start + wrong.len();
        let before = line[..range.start].split_whitespace().next_back().unwrap_or_default();
        let behind = line[range.end..].split_whitespace().next().unwrap_or_default();
        let key = format!("{language:?} {before} {wrong} {behind}");
        if !self.near.contains_key(&key) {
            if self.near.len() > CACHE_LINES {
                self.near.clear();
            }
            let first = issue.fixes.first().map(|fix| fix.replacement.clone());
            let found = self.find_near(language, line, range, first.as_deref());
            self.near.insert(key.clone(), found);
        }
        let is_new = |more: &&String| {
            issue.fixes.iter().all(|fix| fix.replacement.to_lowercase() != more.to_lowercase())
        };
        let (words, is_better) = &self.near[&key];
        let new: Vec<&String> = words.iter().filter(is_new).take(MORE_WORDS).collect();
        let fix = |more: &String| Fix { label: more.clone(), replacement: more.clone() };
        let new: Vec<Fix> = new.into_iter().map(fix).collect();
        // The best one goes first, or is at least among the first few.
        let at = if *is_better { 0 } else { issue.fixes.len() };
        issue.fixes.splice(at..at, new);
    }

    /// Words for the misspelled one at `range`, and whether they are much likelier than the `first` one
    /// that is offered so far.
    fn find_near(
        &self,
        language: Language,
        line: &str,
        range: Range<usize>,
        first: Option<&str>,
    ) -> (Vec<String>, bool) {
        let mut languages = self.languages.clone();
        languages.sort_by_key(|l| *l != language);
        let language = self.engines.language_of(&languages, &line[..range.end]).unwrap_or(language);
        let wrong = &line[range.clone()];
        let has_capital = wrong.starts_with(char::is_uppercase);
        // Two words are only worth a place if the sentence is right with them.
        let fits = |pair: &String| {
            let mut better = line.to_owned();
            better.replace_range(range.clone(), pair);
            let new = range.start..range.start + pair.len();
            let fixes = self.engines.proofread(&languages, &better);
            !fixes.iter().any(|fix| fix.range.start <= new.end && new.start <= fix.range.end)
        };
        let pairs = self.engines.near_pairs(language, wrong);
        let pair = pairs.into_iter().take(PAIRS_TRIED).find(fits);
        let words = self.engines.near_words(language, wrong, 2 * MORE_WORDS);
        let share = |wanted: &str| {
            let found = words.iter().find(|word| word.1.to_lowercase() == wanted.to_lowercase());
            found.map(|word| word.0)
        };
        let least = words.last().map_or(0.0, |word| word.0);
        let is_better = pair.is_none()
            && first.is_some_and(|first| {
                words
                    .first()
                    .is_some_and(|best| best.0 > share(first).unwrap_or(least) + MUCH_LIKELIER)
            });
        let found = pair
            .as_deref()
            .into_iter()
            .chain(words.iter().map(|word| word.1))
            .map(|word| if has_capital { capitalized(word) } else { word.to_owned() })
            .collect();
        (found, is_better)
    }

    /// What to correct without asking in a line that is still being typed. It ends with the space or
    /// the mark behind the last finished word.
    pub(crate) fn sure_issues(&mut self, line: &str) -> Vec<Issue> {
        // The same is asked many times while the next word is typed, and must take no time then.
        let known = self.unfinished.iter().position(|(text, _)| text == line);
        let index = known.unwrap_or_else(|| {
            // A fault with one odd line must not end the app.
            let attempt = AssertUnwindSafe(|| self.find_sure_issues(line));
            let found = catch_unwind(attempt).unwrap_or_default();
            self.unfinished.push_front((line.to_owned(), found));
            // The line as it is, and as it will be with the next space.
            self.unfinished.truncate(4);
            0
        });
        let wanted = self.unfinished[index].1.iter().filter(|issue| !self.is_accepted(issue));
        wanted.cloned().collect()
    }

    fn find_sure_issues(&self, line: &str) -> Vec<Issue> {
        let Some(language) = self.language_of(line).filter(|_| line.len() <= LONGEST_LINE) else {
            return Vec::new();
        };
        let mut languages = self.languages.clone();
        languages.sort_by_key(|l| *l != language);
        // Each of these takes a while, and the person goes on typing.
        let (mut certain, spellings, found) = std::thread::scope(|scope| {
            let certain = scope.spawn(|| self.engines.mend(&languages, line, false));
            let spellings = scope.spawn(|| self.engines.sure_spellings(&languages, line));
            let found = self.check_line(language, line);
            (certain.join().unwrap_or_default(), spellings.join().unwrap_or_default(), found)
        });
        certain.extend(spellings);
        let is_english = self.language_of_line(&languages, line) == Language::English;
        let last_word = line.trim_end().rfind(char::is_whitespace).unwrap_or(0);
        let is_certain = |issue: &Issue| {
            let start = byte_index(line, issue.start);
            let range = start..start + issue.text.len();
            certain
                .iter()
                .any(|(wrong, right)| *wrong == range && *right == issue.fixes[0].replacement)
        };
        let last_word = line[..last_word].chars().count();
        let found = found.into_iter().map(|mut found| {
            if let Some(word) = self.before_early_letter(&languages, line, &found.issue) {
                found.issue.fixes.retain(|fix| fix.replacement == word);
                found.is_sure = true;
            }
            found
        });
        let found = found.filter(|found| {
            let issue = &found.issue;
            // Whether another word fits the sentence is only clear once it goes on.
            let is_sure = found.is_sure && issue.end <= last_word;
            let Some(fix) = issue.fixes.first() else { return false };
            if issue.message == MISPLACED_SPACE {
                return true;
            }
            // What comes behind it says which word is meant.
            if issue.message == STRAY {
                let behind = line[byte_index(line, issue.end)..].chars().next();
                let is_clear = issue.end <= last_word || behind.is_some_and(|c| !c.is_whitespace());
                return is_clear;
            }
            // In "thisi s", the last letter belongs to what comes next.
            let is_followed = line[byte_index(line, issue.end)..].chars().eq([' '])
                || line[byte_index(line, issue.end)..].chars().eq(['\u{a0}']);
            if is_followed && self.engines.has_letter_of_next(&languages, &issue.text) {
                return false;
            }
            let is_everyday = issue.end <= last_word && self.is_everyday_slip(&languages, issue);
            let is_slip = issue.kind == Kind::Grammar
                || is_slip(&issue.text, &fix.replacement)
                    && if is_english {
                        // a name, most likely
                        !issue.text.starts_with(char::is_uppercase)
                    } else {
                        // a rare form of the word, most likely
                        issue.text.chars().next_back() == fix.replacement.chars().next_back()
                    };
            let is_slip =
                is_slip || is_everyday || found.is_certain && is_misspelling(issue, found.is_sure);
            // Small letters can be a choice, but hardly this one.
            let is_capital = issue.text.to_lowercase() == fix.replacement.to_lowercase();
            let is_i = issue.text == "i" && fix.replacement == "I" && found.is_certain;
            let start = byte_index(line, issue.start);
            is_i || is_slip
                && !is_capital
                && !may_go_on(line, start, &issue.text, &fix.replacement)
                && (is_sure
                    || is_everyday
                    || is_certain(issue)
                    || issue.end <= last_word && is_misspelling(issue, found.is_sure))
        });
        found.map(|found| self.without_new_capital(&languages, line, found.issue)).collect()
    }

    /// The word that is meant by "ith happening": the first letter of the next word came too early, before
    /// the space. Only if the sentence doesn't make another word likelier, as in "come ith him".
    fn before_early_letter(
        &self,
        languages: &[Language],
        line: &str,
        issue: &Issue,
    ) -> Option<String> {
        let (at, letter) = issue.text.char_indices().next_back()?;
        let word = &issue.text[..at];
        let behind = &line[byte_index(line, issue.end)..];
        let (next, _) = behind.strip_prefix([' ', '\u{a0}'])?.split_once(char::is_whitespace)?;
        // "it's" is "it" too.
        let best = issue.fixes.iter().find(|fix| !fix.replacement.contains(['\'', '’']))?;
        let is_early = issue.kind == Kind::Spelling
            && word.chars().count() > 1
            && next.chars().count() > 1
            && next.starts_with(letter)
            && best.replacement == word
            && self.engines.is_everyday(languages, word);
        is_early.then(|| word.to_owned())
    }

    /// Whether only one word comes into question, and that is one of the most common of all. "Thiz" is
    /// neither a name nor something rare then.
    fn is_everyday_slip(&self, languages: &[Language], issue: &Issue) -> bool {
        let [fix] = issue.fixes.as_slice() else { return false };
        issue.kind == Kind::Spelling
            && is_slip(&issue.text, &fix.replacement)
            && self.engines.is_everyday(languages, &fix.replacement)
            // Short words are close to many others.
            && (issue.text.chars().count() > 3 || is_alike(&issue.text, &fix.replacement))
            && !issue.text.chars().skip(1).any(char::is_uppercase)
    }

    /// "The sofware" is hardly about something with the name "Software".
    fn without_new_capital(&self, languages: &[Language], line: &str, mut issue: Issue) -> Issue {
        let small = with_small_letter_of(&issue.text, &issue.fixes[0].replacement);
        if issue.kind == Kind::Spelling && small != issue.fixes[0].replacement {
            let start = byte_index(line, issue.start);
            let mut better = line.to_owned();
            better.replace_range(start..start + issue.text.len(), &small);
            if self.engines.is_right(languages, &better, start..start + small.len()) {
                issue.fixes[0] = Fix { label: small.clone(), replacement: small };
            }
        }
        issue
    }

    /// What to correct without asking in a line that ends with a finished sentence. All of its
    /// grammar can be judged now, unlike while it was typed.
    pub(crate) fn sentence_issues(&mut self, line: &str) -> Vec<Issue> {
        // The line stays the same while the next sentence is typed.
        if self.finished.0 != line {
            let attempt = AssertUnwindSafe(|| self.find_sentence_issues(line));
            self.finished = (line.to_owned(), catch_unwind(attempt).unwrap_or_default());
        }
        let wanted = self.finished.1.iter().filter(|issue| !self.is_accepted(issue));
        wanted.cloned().collect()
    }

    fn find_sentence_issues(&self, line: &str) -> Vec<Issue> {
        let Some(language) = self.language_of(line).filter(|_| line.len() <= LONGEST_LINE) else {
            return Vec::new();
        };
        let letters: Vec<char> = line.chars().collect();
        let ends = sentence_ends(&letters);
        // Of an English word like "pharaoh", the list may only know the one with a capital.
        let is_german = self.language_of_line(&self.languages, line) == Language::German;
        let found = self.check_line(language, line).into_iter().filter(|found| {
            let issue = &found.issue;
            let Some(fix) = issue.fixes.first() else { return false };
            let is_capital = issue.text.to_lowercase() == fix.replacement.to_lowercase();
            (issue.kind == Kind::Grammar && found.is_certain || is_german && is_capital && found.is_sure)
                && !found.is_line_start
                && !may_go_on(line, byte_index(line, issue.start), &issue.text, &fix.replacement)
                // Two spaces may be a habit.
                && !issue.text.split_whitespace().eq(fix.replacement.split_whitespace())
                && keeps_marks(&issue.text, &fix.replacement)
                && if is_capital {
                    wants_capitals(&letters, &ends, issue.start)
                } else {
                    let end = ends.iter().find(|end| **end >= issue.end);
                    let end = *end.unwrap_or(&letters.len());
                    let sentence: String = letters[..end].iter().collect();
                    self.is_clearly_meant(language, &sentence, &issue.text, &fix.replacement)
                }
        });
        found.map(|found| found.issue).collect()
    }

    /// Whether other words in the last sentence of `text` are likely enough to put them there
    /// unasked. That takes more than to underline them.
    fn is_clearly_meant(&self, language: Language, text: &str, wrong: &str, right: &str) -> bool {
        let (old, new) = (bare_words(wrong), bare_words(right));
        // A word that is missing or too much has no second opinion.
        if old == new || old.len() != new.len() {
            return true;
        }
        let mut languages = self.languages.clone();
        languages.sort_by_key(|l| *l != language);
        let mended = self.engines.mend(&languages, text, true);
        let mut changed = old.iter().zip(&new).filter(|(old, new)| old != new);
        changed.all(|(old, new)| {
            mended.iter().any(|(range, right)| {
                let wrong = bare_words(&text[range.clone()]);
                wrong.iter().zip(&bare_words(right)).any(|pair| pair == (old, new))
            })
        })
    }

    /// The language that has more of the words. `None` if no language is turned on.
    fn language_of(&self, text: &str) -> Option<Language> {
        let words: Vec<&str> =
            text.split(|c: char| !c.is_alphabetic()).filter(|w| w.len() > 1).take(200).collect();
        let known =
            |language: Language| words.iter().filter(|w| self.engines.knows(language, w)).count();
        self.languages.iter().copied().rev().max_by_key(|l| known(*l))
    }

    /// The language that has more of the words in `line`, or the first one if that says nothing.
    fn language_of_line(&self, languages: &[Language], line: &str) -> Language {
        let words = line.split(|c: char| !c.is_alphabetic()).filter(|w| w.len() > 1);
        let words: Vec<&str> = words.collect();
        let known = |language| words.iter().filter(|w| self.engines.knows(language, w)).count();
        let best = languages.iter().rev().max_by_key(|language| known(**language));
        *best.expect("a language is turned on")
    }

    fn is_accepted(&self, issue: &Issue) -> bool {
        self.ignored.contains(&issue.ignore_key())
            || (issue.kind == Kind::Spelling && self.words.contains(&normalize(&issue.text)))
    }

    /// Checks the lines of `text` that are not in the cache yet, several at a time.
    fn fill_cache(&mut self, language: Language, text: &str) {
        let mut lines: Vec<&str> = text
            .split(is_line_break)
            .filter(|line| !line.trim().is_empty() && line.len() <= LONGEST_LINE)
            .filter(|line| !self.cache.contains_key(&(language, (*line).to_owned())))
            .collect();
        lines.sort_unstable();
        lines.dedup();
        if lines.is_empty() {
            return;
        }
        let next = AtomicUsize::new(0);
        let work = || {
            let mut done = Vec::new();
            while let Some(line) = lines.get(next.fetch_add(1, Ordering::Relaxed)) {
                // A fault with one odd line must not stop all checking.
                let attempt = AssertUnwindSafe(|| self.check_line(language, line));
                done.push((*line, catch_unwind(attempt).unwrap_or_default()));
            }
            done
        };
        // Half of the processor stays free for what the person is doing.
        let cores = std::thread::available_parallelism().map_or(1, |count| count.get() / 2);
        let count = lines.len().min(cores).max(1);
        let found: Vec<_> = std::thread::scope(|scope| {
            let others: Vec<_> = (1..count).map(|_| scope.spawn(work)).collect();
            let own = work();
            others.into_iter().flat_map(|other| other.join().unwrap()).chain(own).collect()
        });
        if self.cache.len() + found.len() > CACHE_LINES {
            self.cache.clear();
        }
        let entries = found.into_iter().map(|(line, found)| ((language, line.to_owned()), found));
        self.cache.extend(entries);
    }

    fn check_line(&self, language: Language, line: &str) -> Vec<Finding> {
        if !self.is_known_language(line) {
            return Vec::new();
        }
        let mut languages = self.languages.clone();
        languages.sort_by_key(|l| *l != language);

        let line_language = self.language_of_line(&languages, line);
        let is_english = line_language == Language::English;
        let known = self.known_mistakes(line_language, &languages, line);
        // The network understands the rest of the sentence better without these mistakes.
        let mut patched = Patched::new(line, known);
        let original = line;
        let line = &patched.text.clone();

        // Few people start a chat message with a capital.
        let is_sentence = line.trim_end().ends_with(['.', '!', '?', '…']);
        let is_quick = !is_sentence && line.trim_start().starts_with(char::is_lowercase);
        let ends_with_comma = line.trim_end().ends_with(',');
        let mut found: Vec<(Range<usize>, Finding)> = Vec::new();
        // Where a chat message gets a period, which people often leave out.
        let mut new_sentence = None;
        for fix in self.engines.proofread(&languages, line) {
            let is_spelling = fix.kind == FixKind::Spelling;
            let replacements = std::iter::once(&fix.text).chain(&fix.others);
            let (range, mut replacements) = with_neighbor(line, fix.range.clone(), replacements);
            let wrong = &line[range.clone()];
            if CASUAL.contains(&wrong.to_lowercase().as_str()) || is_code_like(line, &range) {
                continue;
            }
            // The end of "Dear Ms. Smith," belongs there, and "links" is more often a side than URLs.
            if ends_with_comma && line[range.end..].trim().is_empty() && wrong.ends_with(',')
                || wrong == "links" && replacements[0] == "Links"
            {
                continue;
            }
            // "The auto correct behavior" is fine, but to the network "auto" is a car.
            let is_phrase = matches!(fix.kind, FixKind::Order | FixKind::Grammar);
            if is_phrase && is_english && follows_auto(line, &range) {
                continue;
            }
            if is_english
                && (wrong.split_once(' ').is_some_and(|(noun, end)| {
                    end == "further" && replacements[0] == format!("further {noun}")
                }) || goes_on_with_verb(line, &range, &replacements[0]))
            {
                continue;
            }
            if is_line_start_greeting(line, &range, &replacements[0])
                || is_english && goes_on_with_ing(line, &range, &replacements[0])
            {
                continue;
            }
            // Both are possible nearly everywhere. Only the writer knows whether it was "a" or "the".
            if is_english && !fix.is_certain && is_other_article(wrong, &replacements[0]) {
                continue;
            }
            // Of a short line, the words alone don't tell the language.
            let reads_english = || {
                let language = self.engines.language_of(&languages, &line[..range.end]);
                is_english || language == Some(Language::English)
            };
            if lacks_subject(line, &range, &replacements[0]) && reads_english() {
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
            // Nobody sets every comma in a quick chat message.
            let is_pause = is_quick
                && fix.kind == FixKind::Marks
                && (replacements[0].strip_suffix([',', '.', ';', ':', '!', '?']) == Some(wrong)
                    || new_sentence == Some(line[..range.start].trim_end().len()));
            if is_pause && replacements[0].ends_with(['.', '!', '?']) {
                new_sentence = Some(range.end);
            }
            let is_line_start =
                is_line_start && wrong != "i" && replacements[0] == capitalized(wrong);
            let message = message(fix.kind, wrong, &replacements[0]);
            let kind = if is_spelling { Kind::Spelling } else { Kind::Grammar };
            let Some(range) = patched.original_range(range, &replacements[0], fix.kind) else {
                continue;
            };
            let issue = issue(original, &range, kind, message, replacements);
            // An unknown word is worth a mark even if it isn't clear which one was meant.
            let is_certain = (fix.is_certain || is_spelling) && !is_pause;
            let is_sure = fix.is_certain && is_spelling;
            found.push((range, Finding { issue, is_certain, is_sure, is_line_start }));
        }
        for Patch { found: Mistake { range, right, reason }, .. } in patched.patches {
            let message = match reason {
                "" => message_for_mistake(&original[range.clone()], &right),
                _ => reason.to_owned(),
            };
            let kind = if message == STRAY { Kind::Spelling } else { Kind::Grammar };
            let issue = issue(original, &range, kind, message, vec![right]);
            let finding = Finding { issue, is_certain: true, is_sure: false, is_line_start: false };
            found.push((range, finding));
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

    /// The mistakes that are known word by word, in order.
    fn known_mistakes(
        &self,
        language: Language,
        languages: &[Language],
        line: &str,
    ) -> Vec<Mistake> {
        let mut order = languages.to_vec();
        order.sort_by_key(|l| *l != language);
        let moved = self.engines.misplaced_spaces(&order, line).into_iter();
        let mut known: Vec<Mistake> = moved
            .filter(|(range, _)| {
                let end = range.start + line[range.clone()].find(char::is_whitespace).unwrap_or(0);
                !is_code_like(line, &(range.start..end))
            })
            .map(|(range, right)| Mistake { range, right, reason: MISPLACED_SPACE })
            .collect();
        // In German, people use English words on purpose.
        if language == Language::English {
            let strays = self.engines.strays(language, languages, line).into_iter();
            let strays = strays.filter(|(range, _)| !is_code_like(line, range));
            known.extend(strays.map(|(range, right)| Mistake { range, right, reason: STRAY }));
        }
        let others = self.engines.mistakes(language, line);
        let others: Vec<Mistake> = others
            .into_iter()
            .filter(|other| known.iter().all(|moved| !overlap(&moved.range, &other.range)))
            .collect();
        known.extend(others);
        known.sort_by_key(|mistake| mistake.range.start);
        known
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

/// A line with some mistakes already fixed.
struct Patched {
    text: String,
    patches: Vec<Patch>,
}

struct Patch {
    found: Mistake,
    /// Where the fix is in the new text.
    range: Range<usize>,
}

impl Patched {
    /// The mistakes must be in order.
    fn new(line: &str, known: Vec<Mistake>) -> Self {
        let mut text = String::new();
        let mut patches: Vec<Patch> = Vec::new();
        let mut end = 0;
        for found in known {
            if found.range.start < end {
                continue;
            }
            text.push_str(&line[end..found.range.start]);
            let start = text.len();
            text.push_str(&found.right);
            end = found.range.end;
            patches.push(Patch { found, range: start..text.len() });
        }
        text.push_str(&line[end..]);
        Self { text, patches }
    }

    /// Where `range` of the new text is in the original line. A mark that
    /// belongs to an earlier fix becomes a part of that, and there is nothing else to show then.
    fn original_range(
        &mut self,
        range: Range<usize>,
        right: &str,
        kind: FixKind,
    ) -> Option<Range<usize>> {
        let mut shift = 0;
        for patch in &mut self.patches {
            let (new, old) = (&mut patch.range, &patch.found.range);
            if new.end <= range.start {
                shift = old.end as isize - new.end as isize;
            } else if overlap(new, &range) {
                // Only one fix can go into another, because it moves everything behind it.
                let is_untouched = patch.found.right.len() == new.len();
                if kind == FixKind::Marks
                    && is_untouched
                    && new.start <= range.start
                    && range.end <= new.end
                {
                    let inside = range.start - new.start..range.end - new.start;
                    patch.found.right.replace_range(inside, right);
                }
                return None;
            }
        }
        let moved = |at: usize| at.checked_add_signed(shift).expect("fixes are in order");
        Some(moved(range.start)..moved(range.end))
    }
}

fn overlap(one: &Range<usize>, other: &Range<usize>) -> bool {
    one.start < other.end && other.start < one.end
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

/// Whether the verb at `range` has the same subject as an earlier one. In "It appears to wait, then
/// selects it", the network takes "selects" for a part of "to wait".
fn goes_on_with_verb(line: &str, range: &Range<usize>, right: &str) -> bool {
    const SUBJECTS: &[&str] = &["it", "he", "she", "this", "that", "which", "who"];
    let before = sentence_before(line, range.start);
    let is_next = before.last().is_some_and(|word| ["then", "and", "but"].contains(&word.as_str()));
    // "Runs in the background and keeps your files in sync."
    let has_opening_verb = || {
        let opening = before.iter().position(|word| !is_adverb(word)).unwrap_or(before.len());
        before.get(opening).is_some_and(|word| word.len() > 3 && word.ends_with('s'))
            && before.get(opening + 1).is_some_and(|word| AFTER_VERB.contains(&word.as_str()))
    };
    is_plain_form(&line[range.clone()], right)
        && is_next
        && (has_opening_verb()
            || before.windows(2).any(|pair| {
                SUBJECTS.contains(&pair[0].as_str()) && pair[1].len() > 2 && pair[1].ends_with('s')
            }))
}

/// Whether the verb at `start` may go on after one that opens the sentence, as in "Helps people learn
/// and makes it fun". "Dogs bark and runs" looks the same, so only the person can tell.
fn may_go_on(line: &str, start: usize, wrong: &str, right: &str) -> bool {
    let before = sentence_before(line, start);
    let opening = before.iter().find(|word| !is_adverb(word));
    is_plain_form(wrong, right)
        && opening.is_some_and(|word| word.len() > 3 && word.ends_with('s'))
        && before.iter().any(|word| ["and", "but", "then"].contains(&word.as_str()))
}

/// Words that follow a verb more often than a plural.
const AFTER_VERB: &[&str] = &[
    "a",
    "all",
    "an",
    "any",
    "as",
    "at",
    "every",
    "everything",
    "for",
    "from",
    "great",
    "her",
    "his",
    "in",
    "into",
    "it",
    "its",
    "like",
    "me",
    "my",
    "no",
    "on",
    "our",
    "some",
    "the",
    "their",
    "them",
    "this",
    "to",
    "up",
    "us",
    "well",
    "with",
    "you",
    "your",
];

/// Whether the sentence leaves out its subject, as many descriptions and messages do: "Just makes
/// life easier." The network takes that for a command and wants "make", or puts "It" or "I" before it.
fn lacks_subject(line: &str, range: &Range<usize>, right: &str) -> bool {
    let wrong = &line[range.clone()];
    const SUBJECTS: &[&str] = &["i", "it", "he", "she", "we", "you", "they", "this", "that"];
    let adds_subject = matches!(bare_words(right).as_slice(), [subject, rest @ ..]
        if SUBJECTS.contains(&subject.as_str()) && rest == bare_words(wrong).as_slice());
    (is_plain_form(wrong, right) || adds_subject)
        && sentence_before(line, range.start).iter().all(|word| is_adverb(word))
}

/// "Hi this is a test." is fine in a message, without a comma and with a small letter.
fn is_line_start_greeting(line: &str, range: &Range<usize>, right: &str) -> bool {
    const GREETINGS: &[&str] = &[
        "ah", "alright", "hallo", "hello", "hey", "hi", "hm", "hmm", "ja", "moin", "na", "nah",
        "ne", "nein", "nice", "no", "nope", "oh", "ok", "okay", "so", "sure", "thanks", "danke",
        "well", "wow", "yeah", "yep", "yes", "yo",
    ];
    let wrong = line[range.clone()].to_lowercase();
    line[..range.start].trim().is_empty()
        && GREETINGS.contains(&wrong.as_str())
        && right.trim_end_matches(',').to_lowercase() == wrong
}

/// Whether the form with "ing" at `range` is right behind "is", "keeps" and the like. In "it's not
/// correcting", the network takes "correct" for what something is or isn't.
fn goes_on_with_ing(line: &str, range: &Range<usize>, right: &str) -> bool {
    const BEFORE: &[&str] = &[
        "am", "are", "aren't", "be", "been", "being", "by", "is", "isn't", "keep", "keeps", "kept",
        "start", "started", "starts", "stop", "stopped", "stops", "was", "wasn't", "were",
        "weren't", "without",
    ];
    // "I am interesting in this" has to be "interested".
    const FEELINGS: &[&str] = &[
        "amazing",
        "annoying",
        "boring",
        "confusing",
        "disappointing",
        "exciting",
        "interesting",
        "relaxing",
        "satisfying",
        "shocking",
        "surprising",
        "tiring",
        "worrying",
    ];
    let (wrong, right) = (line[range.clone()].to_lowercase(), right.to_lowercase());
    let Some(stem) = wrong.strip_suffix("ing").filter(|stem| stem.len() > 1) else { return false };
    let doubled = &stem[..stem.len() - stem.chars().next_back().map_or(0, char::len_utf8)];
    let is_form = |end: &str| {
        let forms = [format!("{stem}{end}"), format!("{stem}e{end}"), format!("{doubled}{end}")];
        forms.contains(&right)
    };
    let before = sentence_before(line, range.start);
    // "Is it updating?"
    let is_between = |word: &str| {
        is_adverb(word)
            || ["i", "it", "he", "she", "we", "you", "they", "this", "that"].contains(&word)
    };
    let verb = before.iter().rfind(|word| !is_between(word)).map(|word| word.replace('’', "'"));
    let is_behind_verb = verb.is_some_and(|verb| {
        BEFORE.contains(&verb.as_str())
            || verb != "let's" && ["'s", "'m", "'re"].iter().any(|end| verb.ends_with(end))
    });
    let is_past = is_form("ed") || stem.ends_with('e') && is_form("d");
    is_behind_verb && (is_form("") || is_past && !FEELINGS.contains(&wrong.as_str()))
}

/// The words of the sentence that are before `at`, in small letters.
fn sentence_before(line: &str, at: usize) -> Vec<String> {
    let start = line[..at].rfind(['.', '!', '?']).map_or(0, |mark| mark + 1);
    bare_words(&line[start..at])
}

/// Whether `right` is what follows "they", and `wrong` the same after "it".
fn is_plain_form(wrong: &str, right: &str) -> bool {
    let (wrong, right) = (wrong.to_lowercase().replace('’', "'"), right.to_lowercase());
    let right = right.replace('’', "'");
    wrong.strip_suffix("es") == Some(&right)
        || wrong.strip_suffix('s') == Some(&right)
        || wrong.strip_suffix("ies").is_some_and(|stem| right.strip_suffix('y') == Some(stem))
        || [("has", "have"), ("hasn't", "haven't"), ("doesn't", "don't")]
            .contains(&(wrong.as_str(), right.as_str()))
}

/// Words that can come before the verb of a sentence without a subject. After "please", it is a
/// command.
fn is_adverb(word: &str) -> bool {
    const ADVERBS: &[&str] = &[
        "also",
        "already",
        "always",
        "and",
        "but",
        "even",
        "ever",
        "just",
        "maybe",
        "never",
        "not",
        "now",
        "often",
        "perhaps",
        "quite",
        "so",
        "sometimes",
        "soon",
        "still",
        "then",
        "thus",
        "yet",
    ];
    ADVERBS.contains(&word) || word.len() > 3 && word.ends_with("ly")
}

/// Words with a period that does not end a sentence, in small letters.
const ABBREVIATIONS: &[&str] = &[
    "abs", "approx", "art", "bspw", "bzgl", "bzw", "ca", "dr", "etc", "evtl", "fig", "ggf", "inkl",
    "jr", "mio", "mr", "mrd", "mrs", "ms", "nr", "prof", "sog", "sr", "st", "str", "tel", "usw",
    "vgl", "vs", "zzgl",
];

/// Where the sentences of a line end, behind their last mark. Only what has a space or nothing
/// behind it is an end, and "..." is often a pause.
pub(crate) fn sentence_ends(line: &[char]) -> Vec<usize> {
    let is_mark = |c: &char| matches!(c, '.' | '!' | '?');
    let is_closing = |c: &char| matches!(c, '"' | '“' | '”' | '\'' | '’' | ')' | '«' | '»');
    let mut ends = Vec::new();
    for at in (0..line.len()).filter(|at| is_mark(&line[*at])) {
        let end = at + 1 + line[at + 1..].iter().take_while(|c| is_closing(c)).count();
        if line.get(end).is_some_and(|c| !c.is_whitespace()) {
            continue;
        }
        if line[at] == '.' {
            let start = line[..at].iter().rposition(|c| c.is_whitespace()).map_or(0, |i| i + 1);
            let word: String = line[start..at].iter().filter(|c| c.is_alphanumeric()).collect();
            let word = word.to_lowercase();
            let is_number =
                !word.is_empty() && word.len() < 3 && word.chars().all(|c| c.is_ascii_digit());
            // "z. B." and "J. Smith", but not "so do I."
            let is_letter = word.chars().count() == 1 && word != "i";
            let has_dots = line[start..at].contains(&'.');
            if is_number || is_letter || has_dots || ABBREVIATIONS.contains(&word.as_str()) {
                continue;
            }
        }
        ends.push(end);
    }
    ends
}

/// Whether a small letter at `at` is a slip. Who starts a sentence with one writes everything like
/// that, and a pause in the middle needs no capital behind it.
fn wants_capitals(line: &[char], ends: &[usize], at: usize) -> bool {
    let start = ends.iter().rfind(|end| **end <= at).copied().unwrap_or(0);
    let first = line[start..].iter().find(|c| c.is_alphabetic());
    let before = line[..at].iter().rfind(|c| !c.is_whitespace());
    first.is_some_and(|c| c.is_uppercase()) && !matches!(before, Some('.' | '…'))
}

/// The words of a text in small letters, without the marks around them.
fn bare_words(text: &str) -> Vec<String> {
    let bare = |word: &str| word.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase();
    text.split_whitespace().map(bare).filter(|word| !word.is_empty()).collect()
}

/// Whether all marks that were typed are still there, in the same order, and only commas,
/// apostrophes and hyphens are new.
fn keeps_marks(wrong: &str, right: &str) -> bool {
    let is_mark = |c: &char| !c.is_alphanumeric() && !c.is_whitespace();
    let mut old = wrong.chars().filter(is_mark).peekable();
    let is_fine = |c| old.next_if_eq(&c).is_some() || matches!(c, ',' | '\'' | '’' | '-');
    right.chars().filter(is_mark).all(is_fine) && old.next().is_none()
}

/// Whether somebody who meant `right` may have typed `wrong`. Rare and foreign words, which the word
/// lists don't have, are further from what is offered for them.
fn is_slip(wrong: &str, right: &str) -> bool {
    let is_native = |c: char| c.is_ascii() || "äöüÄÖÜß’".contains(c);
    let (a, b): (Vec<char>, Vec<char>) =
        (wrong.to_lowercase().chars().collect(), right.to_lowercase().chars().collect());
    let start = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let (a, b) = (&a[start..], &b[start..]);
    let end = a.iter().rev().zip(b.iter().rev()).take_while(|(x, y)| x == y).count();
    let (a, b) = (&a[..a.len() - end], &b[..b.len() - end]);
    let is_swapped = a.len() == 2 && b.len() == 2 && a[0] == b[1] && a[1] == b[0];
    wrong.chars().all(is_native) && (a.len() <= 1 && b.len() <= 1 || is_swapped)
}

/// Whether a longer word can hardly have been meant as anything else, even if more than one letter of
/// it is wrong. Names and foreign words are rarely this close to an ordinary word.
fn is_misspelling(issue: &Issue, is_sure: bool) -> bool {
    if issue.kind != Kind::Spelling {
        return false;
    }
    let wrong: Vec<char> = issue.text.to_lowercase().chars().collect();
    let right = issue.fixes[0].replacement.to_lowercase();
    let right: Vec<char> = right.chars().collect();
    let has_capital = issue.text.starts_with(char::is_uppercase);
    // Another end is another form of the word. Long words that no list has are often right.
    let is_clear = issue.fixes.len() == 1 && wrong.len() <= 11 && wrong.last() == right.last();
    !has_capital
        && wrong.len() >= 5
        && wrong.first() == right.first()
        && right.iter().all(|c| c.is_alphabetic())
        && match distance(&wrong, &right) {
            0 | 1 => is_sure || is_clear,
            2 => is_sure || is_clear && is_scrambled(&wrong, &right),
            3 => is_clear && wrong.len() >= 7 && is_scrambled(&wrong, &right),
            _ => false,
        }
}

/// Whether both have the same letters in another order, give or take one, like "anayalze".
fn is_scrambled(a: &[char], b: &[char]) -> bool {
    let (mut a, mut b) = (a.to_vec(), b.to_vec());
    a.retain(|letter| b.iter().position(|other| other == letter).map(|at| b.remove(at)).is_none());
    a.len() <= 1 && b.len() <= 1
}

/// How many letters are missing, too much, wrong, or swapped with the next one.
fn distance(a: &[char], b: &[char]) -> usize {
    let mut rows = vec![vec![0; b.len() + 1]; a.len() + 1];
    for i in 0..=a.len() {
        for j in 0..=b.len() {
            rows[i][j] = if i == 0 || j == 0 {
                i + j
            } else {
                let is_same = a[i - 1] == b[j - 1];
                let other = rows[i - 1][j - 1] + usize::from(!is_same);
                let best = other.min(rows[i - 1][j] + 1).min(rows[i][j - 1] + 1);
                let is_swapped = i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1];
                if is_swapped { best.min(rows[i - 2][j - 2] + 1) } else { best }
            };
        }
    }
    rows[a.len()][b.len()]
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
        // An article that was added changes the capital as well.
        FixKind::Order if count(right) > count(wrong) => "A word is missing",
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

fn message_for_mistake(wrong: &str, right: &str) -> String {
    let joined = |s: &str| s.to_lowercase().replace([' ', '-', '\'', '’'], "");
    let text = if wrong.to_lowercase() == right.to_lowercase() {
        return message(FixKind::Marks, wrong, right);
    } else if joined(wrong) != joined(right) {
        "Another word or form fits here"
    } else if right.contains(['\'', '’']) {
        "The apostrophe is missing"
    } else if right.contains('-') {
        "Written with a hyphen"
    } else if wrong.contains(' ') && !right.contains(' ') {
        "Written as one word"
    } else {
        "Written as separate words"
    };
    text.to_owned()
}

/// Whether `range` has "auto" as a word of its own in it or just before it, as in "auto save".
fn follows_auto(line: &str, range: &Range<usize>) -> bool {
    let before = line[..range.start].split_whitespace().next_back();
    let inside = line[range.clone()].split_whitespace();
    before.into_iter().chain(inside).any(|word| word.eq_ignore_ascii_case("auto"))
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

/// Gives `text` a small first letter if `word` has one.
fn with_small_letter_of(word: &str, text: &str) -> String {
    let mut letters = text.chars();
    match letters.next() {
        Some(first) if first.is_uppercase() && word.starts_with(char::is_lowercase) => {
            first.to_lowercase().chain(letters).collect()
        }
        _ => text.to_owned(),
    }
}

fn is_other_article(wrong: &str, right: &str) -> bool {
    let (wrong, right) = (wrong.to_lowercase(), right.to_lowercase());
    let is_open = |word: &str| word == "a" || word == "an";
    wrong == "the" && is_open(&right) || is_open(&wrong) && right == "the"
}

/// Where the `char` with this number starts.
fn byte_index(text: &str, at: usize) -> usize {
    text.char_indices().nth(at).map_or(text.len(), |(index, _)| index)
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
