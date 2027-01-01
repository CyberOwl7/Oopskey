//! More suggestions for a misspelled word. The engine only offers what is likely enough to be corrected
//! without a question. Whoever opens the menu wants to find the right word, even with two letters wrong.

use std::collections::HashMap;
use std::sync::LazyLock;

/// Words rarer than this are hardly ever meant. From 0 to 8, one more is ten times as often.
const RAREST: f32 = 2.6;
/// How much more often a word must be used to make up for one more wrong letter.
const PER_LETTER: f32 = 2.2;
/// How many letters a word can have more or less. "Smal" lacks two of "schmal", which is one slip.
const LONGER: usize = 2;
/// Letters that stand for one sound, and what people write for them. Mixing them up is one slip.
const GROUPS: [(&str, &str); 24] = [
    ("sch", "s"),
    ("sch", "sh"),
    ("sch", "ch"),
    ("sch", "sc"),
    ("sch", "shc"),
    ("sch", "hsc"),
    ("sch", "csh"),
    ("ch", "c"),
    ("ch", "h"),
    ("ck", "k"),
    ("ck", "c"),
    ("tz", "z"),
    ("ie", "i"),
    ("ph", "f"),
    ("ph", "p"),
    ("th", "t"),
    ("pf", "f"),
    ("qu", "kw"),
    ("chs", "x"),
    ("äu", "eu"),
    ("ei", "ai"),
    ("ß", "ss"),
    ("ng", "n"),
    ("dt", "t"),
];
/// How much that counts, next to a wrong letter.
const GROUP: f32 = 0.6;
/// How common words must be to belong to a pair without its space.
const COMMON: f32 = 6.0;

/// The words of a list and how often each is used, without the ones that are never offered.
fn offered(list: &'static str) -> impl Iterator<Item = (&'static str, f32)> {
    list.lines().filter_map(|line| {
        let mut fields = line.split('\t');
        let (word, often) = (fields.next()?, fields.next()?.trim().parse().ok()?);
        fields.next().is_none_or(|mark| mark.trim().is_empty()).then_some((word, often))
    })
}

/// The words, in small letters, that are used at least this often, and how often that is.
pub fn common_words(list: &'static str, least: f32) -> HashMap<String, f32> {
    let mut found = HashMap::new();
    for (word, often) in offered(list).filter(|word| word.1 >= least) {
        let most = found.entry(word.to_lowercase()).or_insert(often);
        *most = often.max(*most);
    }
    found
}

/// The words of the list that are closest to `wrong`, best first, and how likely each one is. One more
/// is ten times as likely.
pub fn near_words(list: &'static str, wrong: &str, limit: usize) -> Vec<(f32, &'static str)> {
    let wrong: Vec<char> = wrong.to_lowercase().chars().collect();
    let most = if wrong.len() < 5 { 1.0 } else { 2.0 };
    let mut found: Vec<(f32, &str)> = offered(list)
        .filter(|&(word, often)| {
            often >= RAREST && word.chars().count().abs_diff(wrong.len()) <= LONGER
        })
        .filter_map(|(word, often)| {
            let right: Vec<char> = word.chars().flat_map(char::to_lowercase).collect();
            let cost = slips(&wrong, &right);
            (cost > 0.0 && cost <= most).then_some((often - PER_LETTER * cost, word))
        })
        .collect();
    found.sort_by(|a, b| b.0.total_cmp(&a.0));
    found.truncate(limit);
    found
}

/// Pairs of common words that become `wrong` without their space and one letter, like "to be" for
/// "obe". The most common ones come first.
pub fn near_pairs(list: &'static str, wrong: &str) -> Vec<String> {
    let wrong = wrong.to_lowercase();
    let common: Vec<(&str, f32)> = offered(list).filter(|word| word.1 >= COMMON).collect();
    let often = |part: &str| common.iter().find(|word| word.0 == part).map(|word| word.1);
    let mut found = Vec::new();
    for (at, _) in wrong.char_indices().skip(1) {
        let (left, right) = wrong.split_at(at);
        let (left_known, right_known) = (often(left), often(right));
        for &(word, share) in &common {
            if let Some(known) = right_known.filter(|_| lacks_one(left, word)) {
                found.push((share + known, format!("{word} {right}")));
            }
            if let Some(known) = left_known.filter(|_| lacks_one(right, word)) {
                found.push((share + known, format!("{left} {word}")));
            }
        }
    }
    found.sort_by(|a, b| b.0.total_cmp(&a.0));
    found.into_iter().map(|found| found.1).collect()
}

/// Whether `part` is `word` without one of its letters.
fn lacks_one(part: &str, word: &str) -> bool {
    word.len() > part.len()
        && word.char_indices().any(|(at, letter)| {
            word[..at].chars().chain(word[at + letter.len_utf8()..].chars()).eq(part.chars())
        })
}

/// Whether `wrong` sounds like `right` or has two of its letters in the wrong order.
pub fn is_alike(wrong: &str, right: &str) -> bool {
    let letters = |word: &str| word.to_lowercase().chars().collect::<Vec<_>>();
    slips(&letters(wrong), &letters(right)) <= 0.8
}

/// Whether `wrong` is `right` with no more than one letter missing, too much, or wrong.
pub fn is_one_slip(wrong: &str, right: &str) -> bool {
    let letters = |word: &str| word.to_lowercase().chars().collect::<Vec<_>>();
    slips(&letters(wrong), &letters(right)) <= 1.0
}

/// How far `wrong` is from `right`. Each wrong letter counts as one, and less if it sounds alike.
fn slips(wrong: &[char], right: &[char]) -> f32 {
    const ALIKE: [&str; 7] = ["aeiouyäöü", "ckq", "sz", "sc", "fv", "dt", "bp"];
    let other = |a: char, b: char| {
        if a == b {
            0.0
        } else if ALIKE.iter().any(|group| group.contains(a) && group.contains(b)) {
            0.6
        } else {
            1.0
        }
    };
    // A letter that is there twice or should be.
    let extra = |word: &[char], at: usize| {
        if at > 1 && word[at - 1] == word[at - 2] { 0.5 } else { 1.0 }
    };
    static LETTERS: LazyLock<Vec<(Vec<char>, Vec<char>)>> = LazyLock::new(|| {
        GROUPS.iter().map(|(one, other)| (one.chars().collect(), other.chars().collect())).collect()
    });
    // Most words have none of them, and there are many words.
    let has =
        |word: &[char], part: &[char]| word.windows(part.len()).any(|letters| letters == part);
    let groups: Vec<&(Vec<char>, Vec<char>)> = LETTERS
        .iter()
        .filter(|(one, other)| {
            has(right, one) && has(wrong, other) || has(wrong, one) && has(right, other)
        })
        .collect();
    let mut rows = vec![vec![0.0; right.len() + 1]; wrong.len() + 1];
    for i in 0..=wrong.len() {
        for j in 0..=right.len() {
            let mut best = if i == 0 && j == 0 { 0.0 } else { f32::INFINITY };
            if i > 0 {
                best = best.min(rows[i - 1][j] + extra(wrong, i));
            }
            if j > 0 {
                best = best.min(rows[i][j - 1] + extra(right, j));
            }
            if i > 0 && j > 0 {
                best = best.min(rows[i - 1][j - 1] + other(wrong[i - 1], right[j - 1]));
            }
            if i > 1 && j > 1 && wrong[i - 1] == right[j - 2] && wrong[i - 2] == right[j - 1] {
                best = best.min(rows[i - 2][j - 2] + 0.8);
            }
            for (one, other) in &groups {
                for (a, b) in [(one, other), (other, one)] {
                    if wrong[..i].ends_with(a) && right[..j].ends_with(b) {
                        best = best.min(rows[i - a.len()][j - b.len()] + GROUP);
                    }
                }
            }
            rows[i][j] = best;
        }
    }
    rows[wrong.len()][right.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_slips() {
        let slips = |a: &str, b: &str| {
            slips(&a.chars().collect::<Vec<_>>(), &b.chars().collect::<Vec<_>>())
        };
        for (wrong, right, cost) in [
            ("word", "word", 0.0),
            ("wrod", "word", 0.8),
            ("rebost", "robust", 1.2),
            ("leter", "letter", 0.5),
            ("swacher", "schwacher", 0.6),
            ("smal", "schmal", 0.6),
            ("", "ab", 2.0),
        ] {
            assert!((slips(wrong, right) - cost).abs() < 0.01, "{wrong} {right}");
        }
    }

    #[test]
    fn finds_pairs() {
        let list = "to\t7.4\nof\t7.3\nbe\t6.8\nused\t5.9\nobey\t4.0\n";
        assert_eq!(near_pairs(list, "obe"), ["to be", "of be"]);
    }
}
