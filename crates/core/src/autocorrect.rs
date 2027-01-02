//! Decides which mistakes to correct while somebody types, without asking.
//!
//! Only words that were just typed count. Text that was there before or came from the clipboard
//! may belong to somebody else, or be wrong on purpose.

use std::collections::HashSet;
use std::ops::Range;

use crate::checker::sentence_ends;
use crate::{Checker, Issue, Kind};

/// More than this at once was pasted or put there by the app, not typed.
const MOST_TYPED: usize = 30;
/// How far behind the caret a correction may be.
const REACH: usize = 120;
/// The same for the grammar of a whole sentence, which is only known at its end.
const SENTENCE_REACH: usize = 200;
/// After this many words, a sentence is looked at without the one before.
const FEW_WORDS: usize = 4;
/// Corrections that are remembered, to notice when one is taken back.
const REMEMBERED: usize = 20;
/// How much of the text before a correction tells it from others.
const CONTEXT: usize = 20;

/// What to change. Positions count `char`s.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Correction {
    pub start: usize,
    pub wrong: String,
    pub right: String,
    /// How many characters are between the wrong text and the caret.
    pub behind: usize,
    pub kind: Kind,
}

impl Correction {
    fn end(&self) -> usize {
        self.start + self.wrong.chars().count()
    }

    /// How many characters before the caret have to be typed again.
    pub fn length(&self) -> usize {
        self.wrong.chars().count() - self.kept() + self.behind
    }

    /// How many letters at the start are right already. They need not be typed again.
    pub fn kept(&self) -> usize {
        self.wrong
            .chars()
            .zip(self.right.chars())
            .take_while(|(wrong, right)| wrong == right)
            .count()
    }
}

/// How to tell whether a correction is in the field: the text around it before and after.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Made {
    /// Where both start.
    start: usize,
    before: String,
    after: String,
}

impl Made {
    /// Whether `text` has the correction. It is not enough that it has a "the" somewhere, as "teh weather"
    /// does, and "greatt" starts with "great" before it is corrected.
    pub fn is_in(&self, text: &str) -> bool {
        let text = with_plain_spaces(text);
        let (before, after) = (with_plain_spaces(&self.before), with_plain_spaces(&self.after));
        let place = text.char_indices().nth(self.start).map_or("", |(at, _)| &text[at..]);
        // The text may have been scrolled.
        let is_old = before.starts_with(&after) && place.starts_with(&before);
        place.starts_with(&after) && !is_old || text.contains(&after) && !text.contains(&before)
    }

    /// Whether `text` still has what was wrong.
    pub fn is_wrong_in(&self, text: &str) -> bool {
        with_plain_spaces(text).contains(&with_plain_spaces(&self.before))
    }
}

/// Web pages turn spaces into "\u{a0}" and back when something next to them changes.
fn with_plain_spaces(text: &str) -> String {
    text.replace('\u{a0}', " ")
}

#[derive(Default)]
pub struct AutoCorrect {
    text: Vec<char>,
    /// The part of `text` that was typed since the field got the focus or the caret jumped.
    typed: Range<usize>,
    done: Vec<Correction>,
    /// Whether everything was deleted since the last correction. The same words may be typed again then.
    is_restarted: bool,
    /// How many letters may have been typed since the text was last taken over.
    letters: usize,
    /// Misspelled words that the person took back, in small letters. They want them like that.
    refused: HashSet<String>,
    /// Where the person took a correction of the grammar back. The same words may be wrong elsewhere.
    kept: Vec<Range<usize>>,
}

impl AutoCorrect {
    /// Starts anew in another field.
    pub fn enter(&mut self, text: &str) {
        self.text = text.chars().collect();
        self.typed = 0..0;
        self.done.clear();
        self.is_restarted = false;
        self.kept.clear();
    }

    /// Notes that the last `count` characters before the caret were typed for sure, because that many
    /// keys were pressed. A slow app may show them all at once, like pasted text.
    pub fn typed_before(&mut self, caret: usize, count: usize) {
        let caret = caret.min(self.text.len());
        let start = caret.saturating_sub(count);
        if count == 0 {
            return;
        }
        self.typed = if start <= self.typed.end && self.typed.start <= caret {
            self.typed.start.min(start)..self.typed.end.max(caret)
        } else {
            start..caret
        };
    }

    /// Notes that this many letters were typed since the text was last taken over.
    pub fn expect_letters(&mut self, count: usize) {
        self.letters = count;
    }

    /// Takes over what is in the field now. If a correction was just taken back, this is the
    /// correction.
    pub fn follow(&mut self, text: &str) -> Option<Correction> {
        let new: Vec<char> = text.chars().collect();
        if new == self.text {
            return None;
        }
        let same = |pair: &(&char, &char)| pair.0 == pair.1;
        let start = self.text.iter().zip(&new).take_while(same).count();
        let most = self.text.len().min(new.len()) - start;
        let after = self.text.iter().rev().zip(new.iter().rev()).take(most).take_while(same);
        let after = after.count();
        let old_end = self.text.len() - after;
        let new_end = new.len() - after;
        let moved = |at: usize| if at >= old_end { at - old_end + new_end } else { at.min(start) };

        for correction in &mut self.done {
            if correction.start >= old_end {
                correction.start = moved(correction.start);
            }
        }
        for kept in &mut self.kept {
            if kept.start >= old_end {
                *kept = moved(kept.start)..moved(kept.end);
            }
        }
        // What was deleted or written anew is no longer what the person kept.
        self.kept.retain(|kept| kept.end <= start || kept.start >= new_end);
        self.typed = if new_end - start > MOST_TYPED {
            0..0
        } else if start <= self.typed.end && old_end >= self.typed.start {
            self.typed.start.min(start)..moved(self.typed.end).max(new_end)
        } else {
            start..new_end
        };
        // All at once, or by typing over all of it.
        self.is_restarted |= new.len() <= 1 && old_end > start;
        if new.iter().all(|c| c.is_whitespace()) {
            self.done.clear();
        }
        // Undo brings back letters that nobody typed.
        let letters = std::mem::take(&mut self.letters).max(1);
        let is_typed = self.is_restarted && new_end - start <= letters;
        self.text = new;
        let has = |start: usize, words: &str| {
            let there = self.text.get(start..).unwrap_or_default();
            words.chars().count() <= there.len() && words.chars().zip(there).all(|(a, b)| a == *b)
        };
        // "glaube," starts with "glaube" too, and is not back for that.
        let is_back = |correction: &Correction| {
            let (wrong, right) = (&correction.wrong, &correction.right);
            has(correction.start, wrong)
                && !(right.starts_with(wrong.as_str()) && has(correction.start, right))
        };
        let mut back: Vec<Correction> =
            self.done.extract_if(.., |correction| is_back(correction)).collect();
        if is_typed {
            back.clear();
        }
        for correction in &back {
            match correction.kind {
                Kind::Spelling => _ = self.refused.insert(correction.wrong.to_lowercase()),
                Kind::Grammar => self.kept.push(correction.start..correction.end()),
            }
        }
        back.into_iter().last()
    }

    /// The next thing to correct, with the caret at `caret`. `rests` says that nothing was typed for a
    /// while. Then a mark behind a word finishes it too, as the last one of a message.
    pub fn next(&self, checker: &mut Checker, caret: usize, rests: bool) -> Option<Correction> {
        let before = self.text.get(..caret)?;
        let line = before.iter().rposition(|c| matches!(c, '\n' | '\r')).map_or(0, |at| at + 1);
        // The word at the caret is not finished, and "recieve." may become a file name.
        let is_end = |c: &char| c.is_whitespace() || rests && matches!(c, '.' | '!' | '?' | '…');
        let finished = before.iter().rposition(is_end)?;
        if finished < line || !(self.typed.start < finished && caret <= self.typed.end) {
            return None;
        }
        // Only the last sentences count. A long paragraph would take so long to read that the next
        // key is always there first.
        let ends = sentence_ends(&self.text[line..=finished]);
        let start_of =
            |count: usize| line + ends.len().checked_sub(count + 1).map_or(0, |index| ends[index]);
        let text = |range: Range<usize>| self.text[range].iter().collect::<String>();
        // Once a sentence is finished, all of its grammar counts.
        let (from, to) = (start_of(2), line + ends.last().unwrap_or(&0));
        let whole = checker.sentence_issues(&text(from..to));
        let whole = whole
            .into_iter()
            .filter_map(|issue| self.correction_of(issue, from, finished, caret, SENTENCE_REACH));
        // The one before is done after a few more words, and would only take time.
        let current: String = text(to..finished + 1);
        let has_begun = current.split_whitespace().count() > FEW_WORDS;
        let from = if has_begun { to } else { start_of(1) };
        let sure = checker.sure_issues(&text(from..finished + 1));
        let sure = sure
            .into_iter()
            .filter_map(|issue| self.correction_of(issue, from, finished, caret, REACH));
        let wanted: Vec<Correction> = whole.chain(sure).collect();
        // The last one first. Of two at the same place, the one that knows the whole sentence.
        wanted
            .into_iter()
            .rev()
            .max_by_key(|correction| correction.start + correction.wrong.chars().count())
    }

    /// What `next` would say if a space were typed at `caret` now.
    pub fn after_space(&mut self, checker: &mut Checker, caret: usize) -> Option<Correction> {
        if caret > self.text.len() || self.typed.end != caret {
            return None;
        }
        self.text.insert(caret, ' ');
        self.typed.end += 1;
        let correction = self.next(checker, caret + 1, false);
        self.typed.end -= 1;
        self.text.remove(caret);
        correction
    }

    /// Makes a correction of an issue in the text that starts at `from`, if it may be corrected.
    fn correction_of(
        &self,
        issue: Issue,
        from: usize,
        finished: usize,
        caret: usize,
        reach: usize,
    ) -> Option<Correction> {
        let (start, end) = (from + issue.start, from + issue.end);
        let between = &self.text[end..caret];
        let right = issue.fixes.into_iter().next()?.replacement;
        let is_wanted = start >= self.typed.start
            && end <= finished
            && between.len() <= reach
            // Anything else may take more or less than one press of an arrow key.
            && between.iter().copied().chain(issue.text.chars()).all(|c| is_plain(&c))
            && !self.refused.contains(&issue.text.to_lowercase())
            && !self.kept.iter().any(|kept| start < kept.end && kept.start < end)
            // Two rules that disagree must not change it back and forth.
            && !self.done.iter().any(|done| {
                done.start == start && done.wrong == right && done.right == issue.text
            });
        is_wanted.then_some(Correction {
            start,
            wrong: issue.text,
            right,
            behind: between.len(),
            kind: issue.kind,
        })
    }

    /// Notes a correction that was made.
    pub fn made(&mut self, correction: Correction) -> Made {
        let range = correction.start..correction.end();
        let (old, new) = (range.len(), correction.right.chars().count());
        let context: String =
            self.text[range.start.saturating_sub(CONTEXT)..range.start].iter().collect();
        let made = Made {
            start: range.start.saturating_sub(CONTEXT),
            before: format!("{context}{}", correction.wrong),
            after: format!("{context}{}", correction.right),
        };
        self.text.splice(range, correction.right.chars());
        self.typed.end = self.typed.end + new - old;
        for earlier in self.done.iter_mut().filter(|earlier| earlier.start > correction.start) {
            earlier.start = earlier.start + new - old;
        }
        for kept in self.kept.iter_mut().filter(|kept| kept.start > correction.start) {
            *kept = kept.start + new - old..kept.end + new - old;
        }
        if std::mem::take(&mut self.is_restarted) {
            self.done.clear();
        }
        self.done.push(correction);
        if self.done.len() > REMEMBERED {
            self.done.remove(0);
        }
        made
    }

    /// TEMPORARY
    pub fn state(&self) -> String {
        format!(
            "typed {:?} letters {} restarted {} refused {:?} kept {:?} done {:?}",
            self.typed, self.letters, self.is_restarted, self.refused, self.kept, self.done
        )
    }

    /// The text of the field as far as this knows.
    pub fn text(&self) -> String {
        self.text.iter().collect()
    }
}

/// Whether one press of an arrow key goes over it. Web pages have "\u{a0}" for a space at the end.
fn is_plain(c: &char) -> bool {
    c.is_ascii_graphic() || " \u{a0}äöüÄÖÜß’„“”–…€éèàêç".contains(*c)
}
