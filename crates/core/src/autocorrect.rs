//! Decides which mistakes to correct while somebody types, without asking.
//!
//! Only words that were just typed count. Text that was there before or came from the clipboard
//! may belong to somebody else, or be wrong on purpose.

use std::collections::HashSet;
use std::ops::Range;

use crate::Checker;

/// More than this at once was pasted or put there by the app, not typed.
const MOST_TYPED: usize = 30;
/// How far behind the caret a correction may be.
const REACH: usize = 120;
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
}

impl Correction {
    fn end(&self) -> usize {
        self.start + self.wrong.chars().count()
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
    pub before: String,
    pub after: String,
}

#[derive(Default)]
pub struct AutoCorrect {
    text: Vec<char>,
    /// The part of `text` that was typed since the field got the focus or the caret jumped.
    typed: Range<usize>,
    done: Vec<Correction>,
    /// What the person took back, in small letters. They want it like that.
    refused: HashSet<String>,
}

impl AutoCorrect {
    /// Starts anew in another field.
    pub fn enter(&mut self, text: &str) {
        self.text = text.chars().collect();
        self.typed = 0..0;
        self.done.clear();
    }

    /// Takes over what is in the field now. If a correction was just taken back, this is what came
    /// back: the mistake from its first wrong letter on, and what was behind it then.
    pub fn follow(&mut self, text: &str) -> Option<String> {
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
        self.typed = if new_end - start > MOST_TYPED {
            0..0
        } else if start <= self.typed.end && old_end >= self.typed.start {
            self.typed.start.min(start)..moved(self.typed.end).max(new_end)
        } else {
            start..new_end
        };
        self.text = new;
        let is_back = |correction: &Correction| {
            let end = correction.end().min(self.text.len());
            self.text[correction.start.min(end)..end].iter().copied().eq(correction.wrong.chars())
        };
        let refused: Vec<Correction> =
            self.done.extract_if(.., |correction| is_back(correction)).collect();
        self.refused.extend(refused.iter().map(|correction| correction.wrong.to_lowercase()));
        let last = refused.last()?;
        let end = (last.end() + last.behind).min(self.text.len());
        Some(self.text[(last.start + last.kept()).min(end)..end].iter().collect())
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
        let whole: String = self.text[line..=finished].iter().collect();
        checker.sure_issues(&whole).into_iter().rev().find_map(|issue| {
            let (start, end) = (line + issue.start, line + issue.end);
            let between = &self.text[end..caret];
            let is_wanted = start >= self.typed.start
                && end <= finished
                && between.len() <= REACH
                // Anything else may take more or less than one press of an arrow key.
                && between.iter().chain(issue.text.chars().collect::<Vec<_>>().iter()).all(is_plain)
                && !self.refused.contains(&issue.text.to_lowercase());
            let right = issue.fixes.into_iter().next()?.replacement;
            is_wanted.then_some(Correction {
                start,
                wrong: issue.text,
                right,
                behind: between.len(),
            })
        })
    }

    /// Notes a correction that was made.
    pub fn made(&mut self, correction: Correction) -> Made {
        let range = correction.start..correction.end();
        let (old, new) = (range.len(), correction.right.chars().count());
        let context: String =
            self.text[range.start.saturating_sub(CONTEXT)..range.start].iter().collect();
        let made = Made {
            before: format!("{context}{}", correction.wrong),
            after: format!("{context}{}", correction.right),
        };
        self.text.splice(range, correction.right.chars());
        self.typed.end = self.typed.end + new - old;
        for earlier in self.done.iter_mut().filter(|earlier| earlier.start > correction.start) {
            earlier.start = earlier.start + new - old;
        }
        self.done.push(correction);
        if self.done.len() > REMEMBERED {
            self.done.remove(0);
        }
        made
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
