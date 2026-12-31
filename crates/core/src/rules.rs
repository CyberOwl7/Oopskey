//! Mistakes that follow a pattern but that the network overlooks, such as "since five years". Each
//! rule looks at a few neighboring words, so it only covers what can be told from those.

use crate::phrases::{Found, Word, like, words};

/// Looks up whether a word is spelled right in German.
pub type Knows<'a> = &'a dyn Fn(&str) -> bool;

pub fn find(line: &str, knows_german: Knows) -> Vec<Found> {
    let sentence = Sentence { line, words: words(line) };
    let mut found = Vec::new();
    for at in 0..sentence.words.len() {
        let hit = ENGLISH
            .iter()
            .find_map(|rule| rule(&sentence, at))
            .or_else(|| GERMAN.iter().find_map(|rule| rule(&sentence, at, knows_german)));
        if let Some(Hit { from, to, right, reason }) = hit {
            let range = sentence.words[from].range.start..sentence.words[to].range.end;
            let right = like(&line[range.clone()], &right);
            if right != line[range.clone()] {
                found.push(Found { range, right, reason });
            }
        }
    }
    found
}

/// What to put in place of the words `from..=to`.
struct Hit {
    from: usize,
    to: usize,
    right: String,
    reason: &'static str,
}

fn hit(from: usize, to: usize, right: impl Into<String>, reason: &'static str) -> Option<Hit> {
    Some(Hit { from, to, right: right.into(), reason })
}

struct Sentence<'a> {
    line: &'a str,
    words: Vec<Word>,
}

impl Sentence<'_> {
    /// The word at `at` in small letters, or nothing if there is none.
    fn key(&self, at: usize) -> &str {
        self.words.get(at).map_or("", |word| &word.key)
    }

    /// The word `ahead` words behind `at`, or nothing if there is a mark on the way.
    fn next(&self, at: usize, ahead: usize) -> &str {
        let is_joined = (at + 1..=at + ahead)
            .all(|index| self.words.get(index).is_some_and(|word| word.follows_space));
        if is_joined { self.key(at + ahead) } else { "" }
    }

    /// The word before `at`, or nothing if there is a mark between them.
    fn before(&self, at: usize) -> &str {
        if at > 0 && self.words[at].follows_space { self.key(at - 1) } else { "" }
    }

    fn written(&self, at: usize) -> &str {
        self.words.get(at).map_or("", |word| &self.line[word.range.clone()])
    }

    fn starts_sentence(&self, at: usize) -> bool {
        at == 0 || {
            let gap = &self.line[self.words[at - 1].range.end..self.words[at].range.start];
            gap.contains(['.', '!', '?', ':', '…'])
        }
    }

    /// Whether nothing but a mark follows.
    fn ends_clause(&self, at: usize) -> bool {
        self.next(at, 1).is_empty()
    }
}

fn is_in(word: &str, list: &str) -> bool {
    !word.is_empty() && list.split_whitespace().any(|entry| entry == word)
}

type English = fn(&Sentence, usize) -> Option<Hit>;
type German = fn(&Sentence, usize, Knows) -> Option<Hit>;

const ENGLISH: &[English] = &[
    apostrophe,
    modal_of,
    be_agree,
    more_better,
    fewer,
    perfect_since,
    since_for,
    married_to,
    want_that,
    suggest_to,
    if_would_have,
    lend_me,
    kinds_of,
    me_and,
    adverb,
    one_of,
    where_are,
    used_to,
    people,
    doesnt,
    participle_after_have,
    past_without_have,
    forward_to,
    past_day,
    advice,
    list_of,
    its,
];

const GERMAN: &[German] =
    &[genitive, small_day, small_adjective, sorry, perfect_with_be, feminine_dative];

const SUBJECTS: &str = "i you he she it we they";
const OBJECTS: &str = "me you him her it us them";
const NUMBERS: &str = "a an one two three four five six seven eight nine ten eleven twelve fifteen twenty thirty forty fifty \
     few several many some";

fn subject_of(object: &str) -> Option<&'static str> {
    Some(match object {
        "me" | "i" => "I",
        "him" | "he" => "he",
        "her" | "she" => "she",
        "us" | "we" => "we",
        "them" | "they" => "they",
        "you" => "you",
        _ => return None,
    })
}

fn object_of(subject: &str) -> Option<&'static str> {
    let at = SUBJECTS.split(' ').position(|word| word == subject)?;
    OBJECTS.split(' ').nth(at)
}

fn is_number(word: &str) -> bool {
    is_in(word, NUMBERS) || (word.len() <= 3 && word.parse::<u16>().is_ok_and(|number| number > 0))
}

/// "cant", which is a word of its own.
fn apostrophe(s: &Sentence, at: usize) -> Option<Hit> {
    let right = match s.key(at) {
        "cant" => "can't",
        "wont" => "won't",
        _ => return None,
    };
    let is_noun = is_in(s.before(at), "a an the his her their my our your is was as");
    if is_noun { None } else { hit(at, at, right, "The apostrophe is missing.") }
}

/// "could of"
fn modal_of(s: &Sentence, at: usize) -> Option<Hit> {
    let is_modal = is_in(
        s.key(at),
        "could should would must might couldn't shouldn't wouldn't mustn't mightn't",
    );
    if !is_modal || s.next(at, 1) != "of" || s.next(at, 2) == "course" {
        return None;
    }
    hit(at + 1, at + 1, "have", "\"Could've\" sounds like \"could of\", but means \"could have\".")
}

/// "I am agree", "Are you agree?"
fn be_agree(s: &Sentence, at: usize) -> Option<Hit> {
    const REASON: &str = "\"Agree\" is a verb, so it needs no \"be\".";
    match (s.key(at), s.next(at, 1), s.next(at, 2)) {
        ("am" | "are", "agree", _) => hit(at, at + 1, "agree", REASON),
        ("i'm", "agree", _) => hit(at, at + 1, "I agree", REASON),
        ("are", "you" | "we" | "they", "agree") if s.before(at).is_empty() => {
            hit(at, at, "do", REASON)
        }
        _ => None,
    }
}

fn more_better(s: &Sentence, at: usize) -> Option<Hit> {
    const COMPARED: &str = "better worse older younger taller shorter longer smaller bigger larger cheaper easier faster slower \
         stronger weaker higher lower harder simpler happier nicer safer newer hotter colder warmer cleaner smarter \
         richer poorer heavier earlier louder quieter prettier funnier darker brighter";
    let word = s.next(at, 1);
    if s.key(at) != "more" || !is_in(word, COMPARED) || s.before(at) == "the" {
        return None;
    }
    hit(at, at + 1, word, "The ending \"-er\" already means \"more\".")
}

fn fewer(s: &Sentence, at: usize) -> Option<Hit> {
    const COUNTED: &str = "people friends children kids students workers employees users customers players members women men \
         cars houses books words mistakes errors bugs problems issues questions things items options choices calories \
         emails messages files pages jobs meetings steps features games days cookies trees animals shops tickets";
    let is_wrong =
        s.key(at) == "less" && is_in(s.next(at, 1), COUNTED) && !is_in(s.before(at), "or no much");
    if is_wrong { hit(at, at, "fewer", "\"Less\" is for what you can't count.") } else { None }
}

/// Where "since" names a point or a length of time, rather than a reason.
fn is_since_time(s: &Sentence, at: usize) -> bool {
    const POINTS: &str = "yesterday monday tuesday wednesday thursday friday saturday sunday january february march april \
         june july august september october november december childhood";
    s.key(at) == "since"
        && (is_length_of_time(s, at)
            || is_in(s.next(at, 1), POINTS)
            || (s.next(at, 1).len() == 4 && s.next(at, 1).parse::<u16>().is_ok()))
}

/// "since five years"
fn is_length_of_time(s: &Sentence, at: usize) -> bool {
    const UNITS: &str = "second seconds minute minutes hour hours day days week weeks month months year years decade decades";
    // "since three years ago", "since two weeks is a long time"
    const NOT_BEFORE: &str =
        "ago have has had passed is are was were before after later earlier old";
    let number = 1 + usize::from(s.next(at, 1) == "a" && is_in(s.next(at, 2), "few"));
    is_number(s.next(at, number))
        && is_in(s.next(at, number + 1), UNITS)
        && !is_in(s.next(at, number + 2), NOT_BEFORE)
}

fn since_for(s: &Sentence, at: usize) -> Option<Hit> {
    if s.key(at) != "since" || !is_length_of_time(s, at) {
        return None;
    }
    hit(at, at, "for", "\"For\" goes with how long, \"since\" with when it started.")
}

/// "I live here since Monday"
fn perfect_since(s: &Sentence, at: usize) -> Option<Hit> {
    const VERBS: &str = "live=lived work=worked know=known study=studied learn=learned wait=waited play=played \
         have=had am=been is=been are=been";
    let subject = s.before(at);
    let may_start = at > 0 && {
        let before = s.before(at - 1);
        before.is_empty() || is_in(before, "that because and but so")
    };
    if !is_in(subject, SUBJECTS) || !may_start {
        return None;
    }
    let verb = s.key(at);
    let is_third = is_in(subject, "he she it");
    let base = if verb == "has" { "have" } else { verb };
    let (_, participle) = VERBS
        .split_whitespace()
        .filter_map(|pair| pair.split_once('='))
        .find(|(plain, _)| base == *plain || (is_third && base.strip_suffix('s') == Some(plain)))?;
    let since = (1..=3).find(|ahead| s.next(at, *ahead) == "since")?;
    // "I am happy since Monday" could be many things, but "I am here since Monday" only one
    let is_plain = participle != "been" || (since == 2 && is_in(s.next(at, 1), "here there"));
    // "I have worked since Monday" is right
    let is_perfect = participle == "had" && s.next(at, 1).ends_with("ed");
    if !is_plain || is_perfect || since == 1 && participle == "had" || !is_since_time(s, at + since)
    {
        return None;
    }
    let have = if is_third { "has" } else { "have" };
    let reason = "It started in the past and still goes on.";
    hit(at, at, format!("{have} {participle}"), reason)
}

fn married_to(s: &Sentence, at: usize) -> Option<Hit> {
    const FAMILY: &str = "kids children child kid son sons daughter daughters baby family no";
    if s.key(at) != "married" || s.next(at, 1) != "with" || s.next(at, 2).is_empty() {
        return None;
    }
    if (2..=4).any(|ahead| is_in(s.next(at, ahead), FAMILY)) {
        return None;
    }
    hit(at + 1, at + 1, "to", "You are married \"to\" somebody.")
}

/// "I want that you come"
fn want_that(s: &Sentence, at: usize) -> Option<Hit> {
    const NO_VERBS: &str = "can could will would should must may might all both not don't doesn't never always was were had did";
    if !is_in(s.key(at), "want wants wanted") || s.next(at, 1) != "that" {
        return None;
    }
    let is_said = is_in(s.before(at), SUBJECTS) || is_in(s.before(at), "don't doesn't didn't");
    // "all I want that you have"
    if !is_said || is_in(s.key(at.saturating_sub(2)), "all everything thing what") {
        return None;
    }
    let (subject, verb) = (s.next(at, 2), s.next(at, 3));
    let object = object_of(subject)?;
    if verb.is_empty() || is_in(verb, NO_VERBS) {
        return None;
    }
    let base = match verb {
        "am" | "are" | "is" => "be",
        "has" => "have",
        "goes" => "go",
        "does" => "do",
        _ if is_in(subject, "he she it") => verb.strip_suffix('s').unwrap_or(verb),
        _ => verb,
    };
    let reason = "You want somebody \"to\" do something.";
    hit(at + 1, at + 3, format!("{object} to {base}"), reason)
}

/// "He suggested me to leave"
fn suggest_to(s: &Sentence, at: usize) -> Option<Hit> {
    const NO_VERBS: &str = "the a an my your his her our their this that you him them me us";
    let object = s.next(at, 1);
    let verb = s.next(at, 3);
    if !is_in(s.key(at), "suggest suggests suggested") || !is_in(object, "me him her us them") {
        return None;
    }
    let is_name = s.written(at + 3).starts_with(char::is_uppercase);
    if s.next(at, 2) != "to" || verb.is_empty() || is_in(verb, NO_VERBS) || is_name {
        return None;
    }
    let right = format!("that {} {verb}", subject_of(object)?);
    hit(at + 1, at + 3, right, "You suggest \"that\" somebody does something.")
}

/// "If I would have known"
fn if_would_have(s: &Sentence, at: usize) -> Option<Hit> {
    const DONE: &str = "known gone seen done been had made come told said thought got gotten taken given found left kept \
         bought brought caught felt heard held lost met paid read run sent slept spent stood taught understood won written \
         eaten driven spoken chosen broken forgotten put set let";
    let done = s.next(at, 4);
    let is_wrong = s.key(at) == "if"
        && is_in(s.next(at, 1), SUBJECTS)
        && s.next(at, 2) == "would"
        && s.next(at, 3) == "have"
        && (is_in(done, DONE) || done.ends_with("ed"))
        // "I don't know if they would have come" asks whether
        && !is_in(s.before(at), "know knew wonder wondered ask asked asking sure unsure see tell doubt idea check say unclear");
    let reason = "After \"if\", what didn't happen goes with \"had\".";
    if is_wrong { hit(at + 2, at + 3, "had", reason) } else { None }
}

fn lend_me(s: &Sentence, at: usize) -> Option<Hit> {
    let is_wrong = s.key(at) == "borrow"
        && is_in(s.before(at), "you he she they to please")
        && is_in(s.next(at, 1), "me him us them")
        && !s.ends_clause(at + 1);
    if is_wrong {
        hit(at, at, "lend", "To give is to \"lend\", to take is to \"borrow\".")
    } else {
        None
    }
}

fn kinds_of(s: &Sentence, at: usize) -> Option<Hit> {
    let word = s.next(at, 1);
    if !is_in(s.key(at), "these those") || !is_in(word, "kind sort type") || s.next(at, 2) != "of" {
        return None;
    }
    hit(at + 1, at + 1, format!("{word}s"), "\"These\" and \"those\" go with more than one.")
}

/// "Me and him went", "Me and my sister went"
fn me_and(s: &Sentence, at: usize) -> Option<Hit> {
    const VERBS: &str = "was were are is had have has went go did do can could will would should came saw want wanted got live \
         lived like liked made play played used met talked decided";
    const REASON: &str = "Who does something is \"I\", \"he\", \"she\", \"we\" or \"they\".";
    if !s.starts_sentence(at) || s.next(at, 1) != "and" {
        return None;
    }
    let is_object = |word| is_in(word, "me him her us them");
    let (one, other) = (s.key(at), s.next(at, 2));
    if is_in(s.next(at, 3), VERBS) && (is_object(one) || is_object(other)) {
        let (one, other) = (subject_of(one)?, subject_of(other)?);
        let (first, second) = if one == "I" { (other, one) } else { (one, other) };
        let verb = match s.next(at, 3) {
            "was" => Some("were"),
            "is" | "am" => Some("are"),
            "has" => Some("have"),
            _ => None,
        };
        let right = format!("{first} and {second}");
        return match verb {
            Some(verb) => hit(at, at + 3, format!("{right} {verb}"), REASON),
            None => hit(at, at + 2, right, REASON),
        };
    }
    if one != "me" || !is_in(other, "my his her our the a") {
        return None;
    }
    let last = (3..=4).find(|ahead| is_in(s.next(at, ahead + 1), VERBS))?;
    let person = &s.line[s.words[at + 2].range.start..s.words[at + last].range.end];
    hit(at, at + last, format!("{person} and I"), REASON)
}

/// "He runs quick."
fn adverb(s: &Sentence, at: usize) -> Option<Hit> {
    const VERBS: &str = "run runs ran drive drives drove sing sings sang speak speaks spoke work works worked walk walks walked \
         write writes wrote play plays played dance dances danced talk talks talked act acts acted behave behaves behaved \
         sleep sleeps slept listen listens listened explain explains explained move moves moved";
    const PAIRS: &str = "quick=quickly careful=carefully careless=carelessly beautiful=beautifully good=well bad=badly \
         perfect=perfectly quiet=quietly correct=correctly regular=regularly polite=politely nice=nicely proper=properly \
         different=differently terrible=terribly horrible=horribly nervous=nervously serious=seriously \
         professional=professionally";
    if !is_in(s.key(at), VERBS) {
        return None;
    }
    let ahead = 1 + usize::from(is_in(s.next(at, 1), "very so really too pretty extremely"));
    let word = s.next(at, ahead);
    let (_, right) =
        PAIRS.split_whitespace().filter_map(|pair| pair.split_once('=')).find(|p| p.0 == word)?;
    if !s.ends_clause(at + ahead) {
        return None;
    }
    hit(at + ahead, at + ahead, right, "It says how something is done, so it needs the adverb.")
}

/// "Each of the students have", "One of my friends are"
fn one_of(s: &Sentence, at: usize) -> Option<Hit> {
    const OPENERS: &str =
        "do does did can could will would should to may might must let make help if that who";
    if !is_in(s.key(at), "each neither either one") || s.next(at, 1) != "of" {
        return None;
    }
    if !is_in(s.next(at, 2), "the my your his her our their these those")
        || is_in(s.before(at), OPENERS)
    {
        return None;
    }
    let ahead = (4..=5).find(|ahead| is_in(s.next(at, *ahead), "have are were"))?;
    let right = match s.key(at + ahead) {
        "have" => "has",
        "are" => "is",
        _ => "was",
    };
    let reason = "It is about a single one of them.";
    s.next(at, ahead - 1).ends_with('s').then_some(())?;
    hit(at + ahead, at + ahead, right, reason)
}

/// "Were are my glasses?"
fn where_are(s: &Sentence, at: usize) -> Option<Hit> {
    let is_wrong = s.starts_sentence(at)
        && is_in(s.key(at), "were we're")
        && is_in(s.next(at, 1), "are is did do does can was");
    if is_wrong { hit(at, at, "where", "\"Where\" asks for a place.") } else { None }
}

/// "I use to live in London."
fn used_to(s: &Sentence, at: usize) -> Option<Hit> {
    let is_wrong = s.key(at) == "use"
        && at > 0
        && s.starts_sentence(at - 1)
        && is_in(s.before(at), "i we they he she it you")
        && s.next(at, 1) == "to"
        && is_in(
            s.next(at, 2),
            "live be have work go play think love like hate believe know smoke eat drink",
        );
    if is_wrong { hit(at, at, "used", "What was once so goes with \"used to\".") } else { None }
}

/// "Two person were injured."
fn people(s: &Sentence, at: usize) -> Option<Hit> {
    let number = s.before(at);
    let is_wrong = s.key(at) == "person"
        && is_number(number)
        && !is_in(number, "a an one 1 some")
        && (s.ends_clause(at) || is_in(s.next(at, 1), "are were have had can will in at who"));
    if is_wrong { hit(at, at, "people", "More than one person are \"people\".") } else { None }
}

/// "He don't want to go."
fn doesnt(s: &Sentence, at: usize) -> Option<Hit> {
    let is_wrong = s.key(at) == "don't"
        && is_in(s.before(at), "he she it")
        && !is_in(s.key(at.saturating_sub(2)), "and or make let help that does did why");
    let reason = "\"He\", \"she\" and \"it\" go with \"doesn't\".";
    if is_wrong { hit(at, at, "doesn't", reason) } else { None }
}

/// "She has wrote a letter."
fn participle_after_have(s: &Sentence, at: usize) -> Option<Hit> {
    const PAIRS: &str = "wrote=written went=gone did=done took=taken ate=eaten drove=driven spoke=spoken broke=broken \
         chose=chosen forgot=forgotten gave=given began=begun drank=drunk sang=sung swam=swum wore=worn threw=thrown \
         flew=flown knew=known grew=grown drew=drawn rode=ridden fell=fallen came=come became=become ran=run stole=stolen";
    const HAVE: &str = "have has had haven't hasn't hadn't i've we've you've they've";
    if !is_in(s.key(at), HAVE) {
        return None;
    }
    let ahead = 1 + usize::from(is_in(s.next(at, 1), "never already just also not always"));
    let word = s.next(at, ahead);
    let (_, right) =
        PAIRS.split_whitespace().filter_map(|pair| pair.split_once('=')).find(|p| p.0 == word)?;
    hit(at + ahead, at + ahead, right, "After \"have\" comes the past participle.")
}

/// "I done my homework."
fn past_without_have(s: &Sentence, at: usize) -> Option<Hit> {
    let right = match s.key(at) {
        "done" => "did",
        "seen" => "saw",
        _ => return None,
    };
    let is_wrong = at > 0
        && is_in(s.before(at), "i you he she we they")
        && (s.before(at - 1).is_empty() || is_in(s.before(at - 1), "and but because"))
        && !s.ends_clause(at);
    let reason = "Without \"have\" it is the simple past.";
    if is_wrong { hit(at, at, right, reason) } else { None }
}

/// "I'm looking forward to see you."
fn forward_to(s: &Sentence, at: usize) -> Option<Hit> {
    const VERBS: &str = "see=seeing meet=meeting hear=hearing work=working visit=visiting get=getting start=starting go=going \
         talk=talking speak=speaking read=reading try=trying play=playing have=having be=being use=using learn=learning";
    if !is_in(s.key(at), "look looking looks looked")
        || s.next(at, 1) != "forward"
        || s.next(at, 2) != "to"
    {
        return None;
    }
    let verb = s.next(at, 3);
    let (_, right) =
        VERBS.split_whitespace().filter_map(|pair| pair.split_once('=')).find(|p| p.0 == verb)?;
    // "I look forward to work" may mean the job
    if verb == "work" && s.ends_clause(at + 3) {
        return None;
    }
    hit(at + 3, at + 3, right, "\"Look forward to\" goes with the \"-ing\" form.")
}

/// "Last week we go to Berlin."
fn past_day(s: &Sentence, at: usize) -> Option<Hit> {
    const PAIRS: &str = "go=went goes=went buy=bought buys=bought see=saw sees=saw eat=ate eats=ate have=had has=had am=was \
         is=was are=were do=did does=did meet=met meets=met get=got gets=got come=came comes=came make=made makes=made \
         take=took takes=took";
    if !s.starts_sentence(at) {
        return None;
    }
    let ahead = match (s.key(at), s.next(at, 1)) {
        ("last", "week" | "month" | "year" | "night" | "weekend" | "summer" | "winter") => 2,
        ("yesterday", _) => 1,
        _ => return None,
    };
    // a comma may follow
    let subject = at + ahead;
    if !is_in(s.key(subject), SUBJECTS) || s.starts_sentence(subject) {
        return None;
    }
    let verb = s.next(subject, 1);
    let (_, right) =
        PAIRS.split_whitespace().filter_map(|pair| pair.split_once('=')).find(|p| p.0 == verb)?;
    hit(subject + 1, subject + 1, right, "It is over, so it needs the past tense.")
}

/// "What's your advise?"
fn advice(s: &Sentence, at: usize) -> Option<Hit> {
    let is_wrong = s.key(at) == "advise"
        && is_in(
            s.before(at),
            "my your his her our their some any good bad great the this that's of for",
        );
    let reason = "To \"advise\" is what you do, \"advice\" is what you give.";
    if is_wrong { hit(at, at, "advice", reason) } else { None }
}

/// "The list of items are on the desk."
fn list_of(s: &Sentence, at: usize) -> Option<Hit> {
    if s.key(at) != "the" || !s.starts_sentence(at) || s.next(at, 2) != "of" {
        return None;
    }
    if !is_in(
        s.next(at, 1),
        "list box bag quality price cost size color colour result level amount",
    ) {
        return None;
    }
    let ahead = (4..=5).find(|ahead| is_in(s.next(at, *ahead), "are were have"))?;
    if (3..ahead).any(|between| s.next(at, between) == "and") {
        return None;
    }
    let right = match s.key(at + ahead) {
        "are" => "is",
        "were" => "was",
        _ => "has",
    };
    let reason = "The verb goes with the first noun, which is only one.";
    hit(at + ahead, at + ahead, right, reason)
}

/// "The cat licked it's paws.", "Its been a long day."
fn its(s: &Sentence, at: usize) -> Option<Hit> {
    const OWNED: &str = "own name names tail paws paw head legs eyes ears mouth wings nest license owner owners users \
         customers surface performance parent feet nose shape";
    const NOT_OWNED: &str = "been a an the not because gonna okay ok my your raining snowing";
    // "I think it's paws", "that it's users who"
    const CLAUSE: &str =
        "that if because think know say said when and but hope guess so like as or whether where";
    match s.key(at) {
        "it's" => {
            let is_wrong = is_in(s.next(at, 1), OWNED)
                && !s.before(at).is_empty()
                && !is_in(s.before(at), CLAUSE);
            let reason = "\"It's\" means \"it is\". What belongs to it is \"its\".";
            if is_wrong { hit(at, at, "its", reason) } else { None }
        }
        "its" if is_in(s.next(at, 1), NOT_OWNED) => {
            hit(at, at, "it's", "\"It is\" and \"it has\" become \"it's\".")
        }
        _ => None,
    }
}

/// "wegen dem schlechten Wetter"
fn genitive(s: &Sentence, at: usize, knows: Knows) -> Option<Hit> {
    if !is_in(s.key(at), "wegen während trotz statt anstatt") || !is_in(s.next(at, 1), "dem den") {
        return None;
    }
    // the noun is the first word with a capital, behind up to two adjectives
    let is_noun = |ahead: &usize| s.written(at + ahead).starts_with(char::is_uppercase);
    let ahead = (2..=4).take_while(|ahead| !s.next(at, *ahead).is_empty()).find(is_noun)?;
    if !(2..ahead).all(|ahead| s.next(at, ahead).ends_with("en")) {
        return None;
    }
    let noun = s.written(at + ahead);
    // "wegen den Kindern", which is about more than one
    if s.next(at, 1) == "den" && noun.ends_with(['n', 's']) && noun != "Regen" {
        return None;
    }
    let ends_hissing = noun.ends_with(['s', 'ß', 'x', 'z']) || noun.ends_with("sch");
    let endings = if ends_hissing { ["es", "ses"] } else { ["s", "es"] };
    let form = endings.iter().map(|ending| format!("{noun}{ending}")).find(|form| knows(form));
    let form = match form {
        Some(form) => form,
        // "dem Kunden" is "des Kunden"
        None if noun.ends_with('n') => noun.to_owned(),
        None => return None,
    };
    let between = &s.line[s.words[at + 1].range.end..s.words[at + ahead].range.start];
    let reason = "In geschriebenem Deutsch steht hier der Genitiv.";
    hit(at + 1, at + ahead, format!("des{between}{form}"), reason)
}

/// "Ich habe Gestern gearbeitet."
fn small_day(s: &Sentence, at: usize, _: Knows) -> Option<Hit> {
    const NOUN: &str = "das dem ein im vom von am zum ins des hier";
    let word = s.written(at);
    let is_wrong = matches!(word, "Gestern" | "Heute" | "Vorgestern" | "Übermorgen")
        && !s.before(at).is_empty()
        && !is_in(s.before(at), NOUN)
        // a title has capitals everywhere
        && !s.written(at + 1).starts_with(char::is_uppercase);
    let reason = "Das ist kein Nomen und wird kleingeschrieben.";
    small(s, at, is_wrong, reason)
}

/// "Das Essen war sehr Lecker."
fn small_adjective(s: &Sentence, at: usize, _: Knows) -> Option<Hit> {
    const BEFORE: &str =
        "sehr immer ist war sind waren bin schmeckt schmecken zu ganz so richtig echt finde wird";
    const WORDS: &str = "gut schön lecker schlecht toll müde krank kalt warm heiß groß klein teuer billig wichtig falsch \
         langweilig interessant lustig traurig glücklich schwer leicht schnell langsam nett süß laut leise hungrig fertig kaputt";
    let is_wrong = s.written(at).starts_with(char::is_uppercase)
        && !s.written(at).chars().skip(1).any(char::is_uppercase)
        && is_in(s.key(at), WORDS)
        && is_in(s.before(at), BEFORE)
        && s.ends_clause(at);
    small(s, at, is_wrong, "Adjektive werden kleingeschrieben.")
}

/// "Es tut mir Leid."
fn sorry(s: &Sentence, at: usize, _: Knows) -> Option<Hit> {
    let is_wrong = s.written(at) == "Leid"
        && at >= 2
        && is_in(s.before(at), "mir dir ihm ihr uns euch ihnen")
        && is_in(s.key(at - 2), "tut tat es");
    small(s, at, is_wrong, "„Leidtun“ ist ein Verb: „es tut mir leid“.")
}

/// Marks the word for its capital only. `like` would give it back, so the word before it is a part.
fn small(s: &Sentence, at: usize, is_wrong: bool, reason: &'static str) -> Option<Hit> {
    if !is_wrong {
        return None;
    }
    let before = &s.line[s.words[at - 1].range.start..s.words[at].range.start];
    hit(at - 1, at, format!("{before}{}", s.key(at)), reason)
}

/// "Er hat nach Hause gegangen."
fn perfect_with_be(s: &Sentence, at: usize, _: Knows) -> Option<Hit> {
    const PAIRS: &str = "habe=bin hast=bist hat=ist haben=sind habt=seid hatte=war hatten=waren";
    const MOVED: &str = "gegangen gekommen geblieben gestorben aufgestanden eingeschlafen aufgewacht angekommen gewesen \
         gereist umgezogen spazierengegangen mitgekommen zurückgekommen";
    const OTHERS: &str = "und oder ist sind bin war waren aber";
    let have = s.key(at);
    let (_, right) =
        PAIRS.split_whitespace().filter_map(|pair| pair.split_once('=')).find(|p| p.0 == have)?;
    let last = (1..=9).find(|ahead| !s.next(at, *ahead).is_empty() && s.ends_clause(at + ahead))?;
    let done = s.key(at + last);
    let between = |word: &str| (1..last).any(|ahead| is_in(s.next(at, ahead), word));
    // somebody can "drive a car", but only "go" home
    let is_moved = is_in(done, MOVED) || (done == "gefahren" && between("nach"));
    if !is_moved || between(OTHERS) {
        return None;
    }
    hit(at, at, right, "Bewegung und Veränderung stehen mit „sein“.")
}

/// "Er fährt mit die Bahn."
fn feminine_dative(s: &Sentence, at: usize, _: Knows) -> Option<Hit> {
    const NOUNS: &str = "bahn frau mutter schwester tochter arbeit schule stadt uni hand tür zeit katze familie firma straße \
         post polizei oma tante bank küche maus tastatur kamera musik u-bahn s-bahn kasse sonne schweiz türkei";
    const ENDINGS: [&str; 6] = ["ung", "heit", "keit", "schaft", "ion", "tät"];
    if s.key(at) != "die" || !is_in(s.before(at), "mit bei von zu aus nach seit") {
        return None;
    }
    let is_noun = s.written(at + 1).starts_with(char::is_uppercase);
    let noun = s.next(at, 1);
    let is_feminine = is_in(noun, NOUNS) || ENDINGS.iter().any(|end| noun.ends_with(end));
    let reason = "Nach dieser Präposition steht der Dativ.";
    if is_noun && is_feminine { hit(at, at, "der", reason) } else { None }
}
