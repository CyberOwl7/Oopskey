//! The editing model behind a text box: text, caret, selection, and undo. It comes from Beckon.
//! See `textbox` for keys, clipboard, mouse and drawing.

/// Byte offsets into `text`; always on char boundaries.
#[derive(Debug, Clone, Default)]
pub struct TextField {
    text: String,
    caret: usize,
    anchor: usize,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    /// What the last edit was, so a run of typed letters undoes as one word.
    last: EditKind,
    /// Where the box was last drawn, so a click can find its character.
    pub view: std::cell::Cell<View>,
}

/// Where the text begins, and how far it is scrolled to keep the caret in sight.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct View {
    pub x: f32,
    pub scroll: f32,
}

#[derive(Debug, Clone, PartialEq)]
struct Snapshot {
    text: String,
    caret: usize,
    anchor: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
enum EditKind {
    #[default]
    None,
    Typing,
    Deleting,
    Other,
}

const UNDO_LIMIT: usize = 200;

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

impl std::ops::Deref for TextField {
    type Target = str;
    fn deref(&self) -> &str {
        &self.text
    }
}

impl TextField {
    pub fn as_str(&self) -> &str {
        &self.text
    }

    pub fn caret(&self) -> usize {
        self.caret
    }

    /// The selected range (start, end); empty when start == end.
    pub fn selection(&self) -> (usize, usize) {
        (self.caret.min(self.anchor), self.caret.max(self.anchor))
    }

    pub fn has_selection(&self) -> bool {
        self.caret != self.anchor
    }

    pub fn selected_text(&self) -> &str {
        let (a, b) = self.selection();
        &self.text[a..b]
    }

    /// Replaces everything (not undoable: used when a box is reset or filled by code).
    pub fn set(&mut self, text: &str) {
        self.text = text.to_string();
        self.caret = self.text.len();
        self.anchor = self.caret;
        self.undo.clear();
        self.redo.clear();
        self.last = EditKind::None;
    }

    pub fn clear(&mut self) {
        self.set("");
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot { text: self.text.clone(), caret: self.caret, anchor: self.anchor }
    }

    fn restore(&mut self, s: Snapshot) {
        self.text = s.text;
        self.caret = s.caret.min(self.text.len());
        self.anchor = s.anchor.min(self.text.len());
    }

    /// Records the state before an edit of `kind`; runs of the same kind of
    /// small edit (typing a word, holding Backspace) share one undo step.
    fn checkpoint(&mut self, kind: EditKind) {
        let merge = kind == self.last && matches!(kind, EditKind::Typing | EditKind::Deleting);
        if !merge {
            self.undo.push(self.snapshot());
            if self.undo.len() > UNDO_LIMIT {
                self.undo.remove(0);
            }
        }
        self.redo.clear();
        self.last = kind;
    }

    /// Ends the current undo run (the caret moved, for example).
    fn break_run(&mut self) {
        self.last = EditKind::None;
    }

    fn prev_boundary(&self, i: usize) -> usize {
        self.text[..i].char_indices().next_back().map_or(0, |(j, _)| j)
    }

    fn next_boundary(&self, i: usize) -> usize {
        self.text[i..].chars().next().map_or(self.text.len(), |c| i + c.len_utf8())
    }

    fn at(&self, i: usize) -> Option<char> {
        self.text[i..].chars().next()
    }

    fn before(&self, i: usize) -> Option<char> {
        self.text[..i].chars().next_back()
    }

    /// Goes back from `i` over characters that are `in_run`.
    fn back_while(&self, i: usize, in_run: impl Fn(char) -> bool) -> usize {
        self.text[..i].trim_end_matches(in_run).len()
    }

    /// Goes on from `i` over characters that are `in_run`.
    fn on_while(&self, i: usize, in_run: impl Fn(char) -> bool) -> usize {
        self.text.len() - self.text[i..].trim_start_matches(in_run).len()
    }

    /// Start of the word before `i` (Ctrl+Left): skips spaces, then word chars.
    pub fn word_left(&self, i: usize) -> usize {
        let j = self.back_while(i, char::is_whitespace);
        let Some(first) = self.before(j) else {
            return j;
        };
        let word = is_word(first);
        self.back_while(j, |c| !c.is_whitespace() && is_word(c) == word)
    }

    /// Start of the next word after `i` (Ctrl+Right): skips the current word, then spaces.
    pub fn word_right(&self, i: usize) -> usize {
        let word = self.at(i).is_some_and(is_word);
        let j = self.on_while(i, |c| !c.is_whitespace() && is_word(c) == word);
        self.on_while(j, char::is_whitespace)
    }

    /// The word (or run of spaces) around `i`, for double-click.
    pub fn word_at(&self, i: usize) -> (usize, usize) {
        let i = i.min(self.text.len());
        let Some(c) = self.at(i).or_else(|| self.before(i)) else {
            return (0, 0);
        };
        let class = |c: char| (c.is_whitespace(), is_word(c));
        let same = |other: char| class(other) == class(c);
        (self.back_while(i, same), self.on_while(i, same))
    }

    /// Moves the caret to `i`; with `extend`, keeps the anchor so the selection grows.
    pub fn move_to(&mut self, i: usize, extend: bool) {
        let i = i.min(self.text.len());
        self.caret = i;
        if !extend {
            self.anchor = i;
        }
        self.break_run();
    }

    pub fn select(&mut self, a: usize, b: usize) {
        self.anchor = a.min(self.text.len());
        self.caret = b.min(self.text.len());
        self.break_run();
    }

    pub fn select_all(&mut self) {
        self.select(0, self.text.len());
    }

    pub fn left(&mut self, word: bool, extend: bool) {
        let i = if self.has_selection() && !extend && !word {
            self.selection().0
        } else if word {
            self.word_left(self.caret)
        } else {
            self.prev_boundary(self.caret)
        };
        self.move_to(i, extend);
    }

    pub fn right(&mut self, word: bool, extend: bool) {
        let i = if self.has_selection() && !extend && !word {
            self.selection().1
        } else if word {
            self.word_right(self.caret)
        } else {
            self.next_boundary(self.caret)
        };
        self.move_to(i, extend);
    }

    pub fn home(&mut self, extend: bool) {
        self.move_to(0, extend);
    }

    pub fn end(&mut self, extend: bool) {
        self.move_to(self.text.len(), extend);
    }

    fn replace_selection(&mut self, s: &str) {
        let (a, b) = self.selection();
        self.text.replace_range(a..b, s);
        self.caret = a + s.len();
        self.anchor = self.caret;
    }

    /// Types one character over the selection. Returns false for control characters.
    pub fn type_char(&mut self, c: char) -> bool {
        if c.is_control() {
            return false;
        }
        // A space ends a word, so the next word is its own undo step.
        let kind = if self.has_selection() { EditKind::Other } else { EditKind::Typing };
        self.checkpoint(kind);
        let mut buf = [0u8; 4];
        self.replace_selection(c.encode_utf8(&mut buf));
        // Typing over a selection and the letters after it undo together.
        self.last = EditKind::Typing;
        if c.is_whitespace() {
            self.break_run();
        }
        true
    }

    /// Inserts pasted text; line breaks and tabs become spaces.
    pub fn insert(&mut self, s: &str) -> bool {
        let clean: String = s
            .chars()
            .filter(|c| *c != '\r')
            .map(|c| if c == '\n' || c == '\t' { ' ' } else { c })
            .filter(|c| !c.is_control())
            .collect();
        if clean.is_empty() && !self.has_selection() {
            return false;
        }
        self.checkpoint(EditKind::Other);
        self.replace_selection(&clean);
        self.break_run();
        true
    }

    /// Removes the selection. Returns whether anything changed.
    pub fn delete_selection(&mut self) -> bool {
        if !self.has_selection() {
            return false;
        }
        self.checkpoint(EditKind::Other);
        self.replace_selection("");
        self.break_run();
        true
    }

    /// Backspace (Ctrl: the word before the caret).
    pub fn backspace(&mut self, word: bool) -> bool {
        if self.has_selection() {
            return self.delete_selection();
        }
        if self.caret == 0 {
            return false;
        }
        let from = if word { self.word_left(self.caret) } else { self.prev_boundary(self.caret) };
        self.remove(from, self.caret, word)
    }

    /// Delete (Ctrl: to the start of the next word).
    pub fn delete(&mut self, word: bool) -> bool {
        if self.has_selection() {
            return self.delete_selection();
        }
        if self.caret >= self.text.len() {
            return false;
        }
        let to = if word { self.word_right(self.caret) } else { self.next_boundary(self.caret) };
        self.remove(self.caret, to, word)
    }

    /// Deletes a character, or a `word` (which is its own undo step).
    fn remove(&mut self, from: usize, to: usize, word: bool) -> bool {
        self.checkpoint(if word { EditKind::Other } else { EditKind::Deleting });
        self.text.replace_range(from..to, "");
        self.caret = from;
        self.anchor = from;
        if word {
            self.break_run();
        }
        true
    }

    pub fn undo(&mut self) -> bool {
        let Some(s) = self.undo.pop() else {
            return false;
        };
        self.redo.push(self.snapshot());
        self.restore(s);
        self.break_run();
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(s) = self.redo.pop() else {
            return false;
        };
        self.undo.push(self.snapshot());
        self.restore(s);
        self.break_run();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn typed(s: &str) -> TextField {
        let mut f = TextField::default();
        for c in s.chars() {
            f.type_char(c);
        }
        f
    }

    #[test]
    fn typing_and_caret() {
        let mut f = typed("helo");
        f.left(false, false);
        f.type_char('l');
        assert_eq!(f.as_str(), "hello");
        assert_eq!(f.caret(), 4);
        f.end(false);
        assert_eq!(f.caret(), 5);
    }

    #[test]
    fn selection_replace_and_delete() {
        let mut f = typed("hello world");
        f.select_all();
        assert_eq!(f.selected_text(), "hello world");
        f.type_char('x');
        assert_eq!(f.as_str(), "x");
        let mut f = typed("hello world");
        f.home(false);
        f.right(true, true);
        assert_eq!(f.selected_text(), "hello ");
        f.delete(false);
        assert_eq!(f.as_str(), "world");
    }

    #[test]
    fn words() {
        let f = typed("foo bar.baz  qux");
        assert_eq!(f.word_left(f.len()), 13);
        assert_eq!(f.word_left(13), 8);
        assert_eq!(f.word_left(8), 7);
        assert_eq!(f.word_left(7), 4);
        assert_eq!(f.word_right(0), 4);
        assert_eq!(f.word_right(4), 7);
        assert_eq!(f.word_at(5), (4, 7));
        assert_eq!(f.word_at(16), (13, 16));
        let mut g = typed("one two");
        g.backspace(true);
        assert_eq!(g.as_str(), "one ");
        g.home(false);
        g.delete(true);
        assert_eq!(g.as_str(), "");
    }

    #[test]
    fn undo_redo_by_word() {
        let mut f = typed("hello world");
        assert!(f.undo());
        assert_eq!(f.as_str(), "hello ");
        assert!(f.undo());
        assert_eq!(f.as_str(), "");
        assert!(f.redo());
        assert_eq!(f.as_str(), "hello ");
        assert!(f.redo());
        assert_eq!(f.as_str(), "hello world");
        f.backspace(false);
        f.backspace(false);
        f.undo();
        assert_eq!(f.as_str(), "hello world");
        f.select_all();
        f.insert("a\r\nb\tc");
        assert_eq!(f.as_str(), "a b c");
        f.undo();
        assert_eq!(f.as_str(), "hello world");
    }

    #[test]
    fn typing_over_selection_undoes_at_once() {
        let mut f = typed("Settings");
        f.select_all();
        for c in "TestPin".chars() {
            f.type_char(c);
        }
        assert_eq!(f.as_str(), "TestPin");
        f.undo();
        assert_eq!(f.as_str(), "Settings");
    }

    #[test]
    fn unicode() {
        let mut f = typed("héllo ✓");
        f.left(false, false);
        f.backspace(false);
        assert_eq!(f.as_str(), "héllo✓");
        f.home(false);
        f.right(false, false);
        f.right(false, true);
        assert_eq!(f.selected_text(), "é");
    }
}
