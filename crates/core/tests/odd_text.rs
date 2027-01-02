//! Whatever is in a field, the checker goes on and its positions are right.

use std::time::{Duration, Instant};

use oopskey_core::{AutoCorrect, Checker, Layout, Settings};

/// Pieces that real text is made of, and ones that are easy to get wrong.
const PIECES: &[&str] = &[
    "teh",
    "recieve",
    "ich",
    "das",
    "Haus",
    "i",
    "I",
    "dont",
    "wa s",
    "thisi s",
    "buch",
    "ß",
    "ẞ",
    "İ",
    "ŉ",
    "ǆ",
    "ﬁ",
    "é",
    "e\u{301}",
    "👩‍👩‍👧",
    "🇩🇪",
    "\u{200b}",
    "\u{200d}",
    "\u{feff}",
    "\u{fffc}",
    "\u{a0}",
    "\u{202e}",
    "\0",
    "\r\n",
    "\n",
    "\r",
    "\t",
    " ",
    " ",
    " ",
    " ",
    ".",
    ",",
    "!",
    "?",
    "…",
    "\"",
    "“",
    "”",
    "'",
    "’",
    "(",
    ")",
    "-",
    "–",
    "...",
    "1",
    "3.5",
    "10:30",
    "@a",
    "#b",
    "https://a.b/c",
    "漢字",
    "привет",
    "مرحبا",
    "ไทย",
    "a.b",
    "file.txt",
    "C:\\x",
    "_",
    "*",
    "/",
    "",
    "However",
    "weil",
    "und",
    "the",
    "their",
    "is",
];

struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % sides as u64) as usize
    }

    fn text(&mut self, most: usize) -> String {
        (0..self.roll(most)).map(|_| PIECES[self.roll(PIECES.len())]).collect()
    }
}

#[test]
fn survives_odd_text() {
    let mut checker = Checker::new(&Settings::default(), Layout::Qwertz);
    // Another number and more time look further.
    let number = |name: &str, usual: u64| {
        std::env::var(name).ok().and_then(|value| value.parse().ok()).unwrap_or(usual)
    };
    let mut dice = Dice(number("OOPSKEY_SEED", 0x4F6F_7073));
    let most = Duration::from_secs(number("OOPSKEY_SECONDS", 5));
    let start = Instant::now();
    while start.elapsed() < most {
        let text = dice.text(30);
        for issue in checker.check(&text) {
            let found: String =
                text.chars().skip(issue.start).take(issue.end - issue.start).collect();
            assert_eq!(found, issue.text, "{text:?}");
        }
        let mut auto = AutoCorrect::default();
        auto.enter("");
        let mut typed = String::new();
        for c in text.chars() {
            typed.push(c);
            auto.follow(&typed);
            let caret = typed.chars().count();
            auto.typed_before(caret, 1);
            auto.after_space(&mut checker, caret);
            if let Some(fix) = auto.next(&mut checker, caret, dice.roll(2) == 0) {
                let old: Vec<char> = typed.chars().collect();
                let end = fix.start + fix.wrong.chars().count();
                assert_eq!(old[fix.start..end].iter().collect::<String>(), fix.wrong, "{typed:?}");
                typed = old[..fix.start]
                    .iter()
                    .copied()
                    .chain(fix.right.chars())
                    .chain(old[end..].iter().copied())
                    .collect();
                auto.made(fix);
            }
        }
    }
}
