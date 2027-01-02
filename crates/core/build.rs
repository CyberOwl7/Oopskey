//! Prepares the word lists, which would otherwise take most of the time that the app needs to start.

use std::path::{Path, PathBuf};
use std::{env, fs};

use flickwort_engine::Words;

/// Words rarer than this are hardly ever meant. From 0 to 8, one more is ten times as often.
const RAREST: f32 = 2.6;

fn main() {
    let target = PathBuf::from(env::var_os("OUT_DIR").expect("cargo sets it"));
    for code in ["de", "en"] {
        let list =
            Path::new("../../vendor/flickwort/engine/words").join(format!("words_{code}.txt"));
        println!("cargo::rerun-if-changed={}", list.display());
        let list = fs::read_to_string(&list).expect("the submodule is there");
        fs::write(target.join(format!("words_{code}.bin")), Words::parse(&list).bytes()).unwrap();
        fs::write(target.join(format!("offered_{code}.txt")), offered(&list)).unwrap();
    }
}

/// The lines with the words that can be offered for a misspelled one. Those with a mark never are.
fn offered(list: &str) -> String {
    let is_offered = |line: &&str| {
        let mut fields = line.split('\t').skip(1);
        let often = fields.next().and_then(|often| often.trim().parse::<f32>().ok());
        often.is_some_and(|often| often >= RAREST)
            && fields.next().is_none_or(|mark| mark.trim().is_empty())
    };
    list.lines().filter(is_offered).flat_map(|line| [line.trim_end(), "\n"]).collect()
}
