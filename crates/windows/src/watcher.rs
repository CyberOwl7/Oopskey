//! The worker thread: follows the focused field, checks it and publishes what to mark.

use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use oopskey_core::{AutoCorrect, Checker, Correction, Issue, Made, Settings, Store};
use windows::Win32::Foundation::RECT;

use crate::beckon::{self, Answer};
use crate::hold::Hold;
use crate::keys::{Keys, Pressed};
use crate::reader::{Field, Range, Reader};
use crate::system;

const TICK: Duration = Duration::from_millis(120);
/// With no key or mouse input for this long, the field is looked at less often.
const IDLE_AFTER: Duration = Duration::from_millis(1800);
const IDLE_TICK: Duration = Duration::from_millis(1000);
/// The word at the caret is left alone until typing pauses this long.
const PAUSE: Duration = Duration::from_millis(1200);

/// The same while somebody types and wants mistakes corrected.
const TYPING_TICK: Duration = Duration::from_millis(30);
/// The same right after a space, which finishes a word.
const SPACE_TICK: Duration = Duration::from_millis(8);
/// How long that lasts.
const AFTER_SPACE: Duration = Duration::from_millis(120);
/// How old the last look at the field may be for a correction without another look.
const FRESH: Duration = Duration::from_millis(100);
/// An app that takes this long to say what has the focus did not really answer.
const BUSY: Duration = Duration::from_millis(500);
/// How long keys may wait until the field shows what was typed before them. Nobody notices that.
const CATCH_UP: Duration = Duration::from_millis(150);
/// How much room corrections leave after the last key if keys can't be made to wait.
const BREATH: Duration = Duration::from_millis(30);
/// This long after the last key, a field shows what was typed, unless letters are clearly missing.
const LONG_BREATH: Duration = Duration::from_millis(350);
/// How long to wait for missing letters. A busy browser can stand still for seconds.
const PATIENCE: Duration = Duration::from_millis(3000);
/// Text that changes this long after the last key was not typed with one.
const LATE: Duration = Duration::from_millis(1000);
/// After this long without a change, a mark behind a word finishes the sentence.
const REST: Duration = Duration::from_millis(300);
/// After this long, a field counts as a new one.
const AWAY: Duration = Duration::from_secs(3);
/// This many corrections in a row may go wrong before a field gets no more.
const MOST_FAILURES: usize = 3;
/// How long an answer about the window in front counts. A game may go full screen later.
const GAME_CHECK: Duration = Duration::from_secs(2);
/// How much may be typed again while somebody goes on typing. More than that is seen, and the next keys
/// would have to wait for it.
const MOST_IN_FLOW: usize = 12;
/// After this long without a key, there is time for corrections that are further back.
const LULL: Duration = Duration::from_millis(600);
/// How long an app may take to show a correction.
const ARRIVAL: Duration = PATIENCE;

pub enum Command {
    Fix {
        generation: u64,
        index: usize,
        replacement: String,
    },
    Ignore(Issue),
    Learn(String),
    Configure(Settings),
    Pause(bool),
    /// The dictionary or the ignore list has changed.
    Reload,
    /// The space bar was pressed.
    Space,
}

/// What to correct as soon as a space is typed.
struct Prepared {
    /// What was pressed before that.
    pressed: Pressed,
    /// The field with the space.
    field: Field,
    correction: Correction,
    looked: Instant,
}

#[derive(Clone, PartialEq)]
pub struct Mark {
    pub issue: Issue,
    /// Empty when the field can't say where its words are.
    pub rects: Vec<RECT>,
}

/// What the interface shows.
#[derive(Clone, Default, PartialEq)]
pub struct View {
    /// Changes whenever the list of issues does.
    pub generation: u64,
    /// Program that was last typed in, such as "notepad.exe".
    pub app: String,
    /// The window of that program.
    pub window: isize,
    pub bounds: RECT,
    pub caret: Option<usize>,
    pub knows_positions: bool,
    pub marks: Vec<Mark>,
}

pub type SharedView = Arc<Mutex<View>>;

pub struct Watcher {
    reader: Reader,
    checker: Checker,
    store: Store,
    settings: Settings,
    paused: bool,
    view: SharedView,
    notify: Box<dyn Fn()>,
    /// To be told about spaces.
    commands: Sender<Command>,
    last_space: Instant,
    prepared: Option<Prepared>,
    field: Option<Field>,
    found: Vec<(Issue, Option<Range>)>,
    /// Whether `found` belongs to the text that is in the field.
    is_checked: bool,
    generation: u64,
    text_changed: Instant,
    last_look: Instant,
    /// When the field was last about to be read.
    looked: Instant,
    auto: AutoCorrect,
    /// The last correction and when it was made, until the field shows it.
    expected: Option<(Made, Instant)>,
    /// The correction that was taken back, until what came back is no longer selected.
    returned: Option<(Correction, Instant)>,
    /// The window with the field that `auto` knows, and when it was last looked at.
    last: Option<(isize, Instant)>,
    keys: Option<Keys>,
    /// Whether text appears without keys, as from a screen keyboard or dictation.
    types_without_keys: bool,
    /// What was pressed before the field was last looked at.
    pressed: Option<Pressed>,
    /// What was pressed when the text last changed.
    counted: Option<Pressed>,
    /// How many letters were typed since `auto` last saw the text.
    fresh: usize,
    /// What was pressed when a field surely showed everything, and where the caret was then.
    settled: Option<(Pressed, usize)>,
    /// What was pressed and where the caret was when it was last seen right behind a letter.
    in_word: Option<(Pressed, usize)>,
    /// How many corrections in a row went wrong.
    failures: usize,
    /// Whether corrections don't work in this field. It gets no more.
    is_unsuited: bool,
    window: isize,
    app: String,
    is_game: bool,
    /// When Beckon last answered about this window.
    game_asked: Option<Instant>,
}

impl Watcher {
    pub fn run(
        (sender, commands): (Sender<Command>, Receiver<Command>),
        view: SharedView,
        store: Store,
        settings: Settings,
        notify: Box<dyn Fn()>,
    ) -> windows::core::Result<()> {
        let mut checker = Checker::new(&settings, system::keyboard_layout());
        checker.set_ignored(store.ignored());
        let mut watcher = Self {
            reader: Reader::new()?,
            checker,
            store,
            settings,
            paused: false,
            view,
            notify,
            commands: sender,
            last_space: Instant::now(),
            prepared: None,
            field: None,
            found: Vec::new(),
            is_checked: false,
            generation: 0,
            text_changed: Instant::now(),
            last_look: Instant::now(),
            looked: Instant::now(),
            auto: AutoCorrect::default(),
            expected: None,
            returned: None,
            last: None,
            keys: None,
            types_without_keys: false,
            pressed: None,
            counted: None,
            fresh: 0,
            settled: None,
            in_word: None,
            failures: 0,
            is_unsuited: false,
            window: 0,
            app: String::new(),
            is_game: false,
            game_asked: None,
        };
        loop {
            let types =
                watcher.settings.auto_correct && watcher.text_changed.elapsed() < IDLE_AFTER;
            let tick = if types && watcher.last_space.elapsed() < AFTER_SPACE {
                SPACE_TICK
            } else if types {
                TYPING_TICK
            } else {
                TICK
            };
            match commands.recv_timeout(tick) {
                Ok(Command::Space) => {
                    watcher.last_space = Instant::now();
                    if watcher.correct_at_once() {
                        continue;
                    }
                }
                Ok(command) => watcher.obey(command),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return Ok(()),
            }
            let idle = system::since_last_input() > IDLE_AFTER;
            if !idle || watcher.last_look.elapsed() > IDLE_TICK {
                watcher.look();
                watcher.last_look = Instant::now();
            }
        }
    }

    fn obey(&mut self, command: Command) {
        match command {
            Command::Fix { generation, index, replacement } => {
                if generation == self.generation
                    && let Some(field) = &self.field
                    && let Some((issue, range)) = self.found.get(index)
                {
                    field.apply(issue, range.as_ref(), &replacement);
                }
            }
            Command::Ignore(issue) => {
                let _ = self.store.ignore(&issue.ignore_key());
                self.checker.set_ignored(self.store.ignored());
            }
            Command::Learn(word) => {
                let _ = self.store.add_word(&word);
                self.checker.set_words(self.store.words());
            }
            Command::Configure(settings) => {
                self.checker.configure(&settings);
                self.settings = settings;
            }
            Command::Pause(paused) => self.paused = paused,
            Command::Space => {}
            Command::Reload => {
                self.checker.set_words(self.store.words());
                self.checker.set_ignored(self.store.ignored());
            }
        }
        self.field = None;
        self.prepared = None;
        self.last_look = Instant::now() - 2 * IDLE_TICK;
    }

    /// Corrects the word that a space has just finished. What to do is known already, so nobody has to
    /// wait for the field to show the space.
    fn correct_at_once(&mut self) -> bool {
        let Some(Prepared { pressed: before, field, correction, looked }) = self.prepared.take()
        else {
            return false;
        };
        let Some(keys) = self.keys.clone() else { return false };
        // Nothing but that one space.
        let pressed = Pressed {
            letters: before.letters + 1,
            spaces: before.spaces + 1,
            after_space: 0,
            in_a_row: before.in_a_row + 1,
            ..before
        };
        let is_same_window = system::foreground().is_some_and(|(window, _)| window == self.window);
        trace(format_args!(
            "space, looked {:?} same {is_same_window} waits {}",
            looked.elapsed(),
            self.expected.is_some()
        ));
        if looked.elapsed() > FRESH || !is_same_window || self.expected.is_some() {
            return false;
        }
        let Some(_hold) = Hold::start_behind_others() else { return false };
        let is_quiet = || {
            system::has_space_arrived() && keys.pressed() == pressed && !system::holds_modifier()
        };
        let sent = field.correct(&correction, is_quiet);
        trace(format_args!(
            "at once {correction:?} {sent} now {:?} wanted {pressed:?}",
            keys.pressed()
        ));
        if !sent {
            return false;
        }
        let (new, old) = (correction.right.chars().count(), correction.wrong.chars().count());
        self.auto.follow(&field.text);
        self.settled = field.caret.map(|caret| (pressed, caret + new - old));
        self.expected = Some((self.auto.made(correction), Instant::now()));
        self.text_changed = Instant::now();
        true
    }

    /// Finds out what there will be to correct once the word at the caret is finished.
    fn prepare(&mut self, field: &Field, caret: usize) {
        let mut around = field.text.chars().skip(caret.saturating_sub(1));
        let is_word_end = caret > 0
            && around.next().is_some_and(|c| !c.is_whitespace())
            && around.next().is_none_or(char::is_whitespace);
        let Some(pressed) = self.pressed.filter(|_| is_word_end && !self.types_without_keys) else {
            return;
        };
        // From here on, it only counts if the space bar was pressed again.
        system::has_space_arrived();
        self.prepared = self.auto.after_space(&mut self.checker, caret).and_then(|correction| {
            if correction.length() > MOST_IN_FLOW {
                return None;
            }
            let field = field.after_space(caret, &correction)?;
            Some(Prepared { pressed, field, correction, looked: self.looked })
        });
    }

    fn look(&mut self) {
        let Some((window, process)) = system::foreground() else {
            return self.clear();
        };
        if process == std::process::id() {
            // Oopskey's own menu takes the focus for a moment, its settings for longer.
            if !system::is_tool_window(window) && self.field.is_some() {
                self.clear();
            }
            return;
        }
        if window != self.window {
            self.window = window;
            self.is_game = false;
            self.game_asked = None;
            self.counted = None;
            self.app = system::program_name(process).unwrap_or_default();
            // The dictionary may have been edited by hand in the meantime.
            self.checker.set_words(self.store.words());
        }
        // The game comes last: Beckon is only asked when the answer matters.
        if self.paused || self.settings.is_excluded(&self.app) || self.is_in_game() {
            self.counted = None;
            return self.clear();
        }
        if self.settings.auto_correct && self.keys.is_none() {
            let commands = self.commands.clone();
            self.keys = Keys::watch(move || _ = commands.send(Command::Space));
        }
        self.prepared = None;
        self.looked = Instant::now();
        let pressed = self.keys.as_ref().map(Keys::pressed);
        if pressed != self.pressed {
            self.types_without_keys = false;
        }
        self.pressed = pressed;
        // The first look at a field can come late, after much was typed in it.
        self.counted = self.counted.or(pressed);
        let asked = Instant::now();
        let Some(field) = self.reader.focused() else {
            // Letters typed while nothing can be typed into are commands. But an app that is too
            // busy to answer may well have a field.
            let was_field = self.last.is_some_and(|(_, at)| at.elapsed() < AWAY);
            if asked.elapsed() < BUSY && !was_field {
                self.counted = self.pressed;
            }
            return self.clear();
        };

        let same_field =
            self.field.as_ref().is_some_and(|old| self.reader.is_same_field(old, &field));
        let same_text = same_field && self.field.as_ref().is_some_and(|old| old.text == field.text);
        let is_new = !same_field && !self.returns_to(&field);
        if is_new {
            trace(format_args!("new field {:?}", field.text));
            self.auto.enter(&field.text);
            self.settled = None;
            self.in_word = None;
            self.expected = None;
            self.returned = None;
            // A browser has many sites in one window, and only some of them are difficult.
            self.failures = 0;
            self.is_unsuited = false;
        }
        if !same_text {
            if same_field {
                self.text_changed = Instant::now();
                let is_own = self.expected.is_some();
                let has_key = self.keys.as_ref().is_some_and(|k| k.since_last() < LATE);
                self.types_without_keys |= !is_own && !has_key;
            }
            self.is_checked = false;
            self.count_typed(is_new);
        }
        // This comes first, because looking for everything to mark in a long text takes a while.
        let was_expected = self.expected.is_some();
        self.auto_correct(&field);
        let has_corrected = self.expected.is_some() && !was_expected;
        // After a correction, the next look finds another text to mark.
        if !self.is_checked && !has_corrected {
            self.is_checked = true;
            let issues = self.checker.check(&field.text);
            // Browsers make a new field of the same one at times. An open card stays open then.
            if !issues.iter().eq(self.found.iter().map(|(issue, _)| issue)) {
                self.generation += 1;
            }
            self.found = issues
                .into_iter()
                .map(|issue| {
                    let range = field.locate(&issue);
                    (issue, range)
                })
                .collect();
        }
        if self.is_checked {
            self.publish(&field);
        }
        self.last = Some((self.window, Instant::now()));
        self.field = Some(field);
    }

    /// Counts the letters that were surely typed. A busy app shows many letters at once, and the first ones
    /// may be there before the field was looked at for the first time.
    fn count_typed(&mut self, is_new: bool) {
        // Reading the field can take seconds in a busy app, so the keys are counted again.
        let pressed = self.keys.as_ref().map(Keys::pressed);
        let before = std::mem::replace(&mut self.counted, pressed);
        let Some((now, then)) = pressed.zip(before) else { return };
        let is_only_letters = now.others == then.others && now.backspaces == then.backspaces;
        // After a shortcut that led here, only what came behind it was typed here.
        let letters = (now.letters - then.letters).min(now.in_a_row);
        self.fresh = if is_new || !is_only_letters { letters } else { self.fresh + letters };
    }

    /// Whether this is the field from a moment ago. Browsers make a new one of it at times, or have
    /// none for an instant. What was typed before that still counts.
    fn returns_to(&self, field: &Field) -> bool {
        let known = self.auto.text();
        let is_recent =
            |(window, at): (isize, Instant)| window == self.window && at.elapsed() < AWAY;
        self.last.is_some_and(is_recent)
            && !known.trim().is_empty()
            && with_plain_spaces(&field.text).starts_with(with_plain_spaces(&known).trim_end())
    }

    /// Whether the window in front is a game, in which Oopskey keeps still.
    fn is_in_game(&mut self) -> bool {
        if !self.settings.pause_in_games {
            return false;
        }
        if self.game_asked.is_none_or(|asked| asked.elapsed() > GAME_CHECK) {
            // While Beckon is busy, the last answer stands and the next look asks again.
            let answer = beckon::ask(self.window);
            if answer != Answer::Busy {
                self.is_game = answer == Answer::Game;
                self.game_asked = Some(Instant::now());
            }
        }
        self.is_game
    }

    /// Corrects a certain mistake that was just typed, if the person wants that and pauses.
    fn auto_correct(&mut self, field: &Field) {
        trace(format_args!(
            "look {:?} caret {:?} sel {} pressed {:?} settled {:?} expected {:?} unsuited {} keyless {} fresh {} auto {}",
            field.text,
            field.caret,
            field.has_selection,
            self.pressed,
            self.settled,
            self.expected.as_ref().map(|e| &e.0),
            self.is_unsuited,
            self.types_without_keys,
            self.fresh,
            self.auto.state()
        ));
        if let Some((made, since)) = &self.expected {
            if made.is_in(&field.text) {
                self.failures = 0;
                // What is typed from here on is taken back on its own.
                system::end_undo_step();
            } else if since.elapsed() < ARRIVAL && !field.text.trim().is_empty() {
                // The app may need a moment.
                return;
            } else if !field.text.trim().is_empty() && !made.is_wrong_in(&field.text) {
                // It was not taken back, and the message was not sent either.
                self.failures += 1;
                if self.failures >= MOST_FAILURES {
                    self.is_unsuited = true;
                }
            }
            self.expected = None;
        }
        self.auto.expect_letters(self.fresh);
        if let Some(correction) = self.auto.follow(&field.text) {
            trace(format_args!("taken back {correction:?}"));
            self.returned = Some((correction, Instant::now()));
        }
        // A busy app may say where the caret is only later, and the letters still count then.
        if let Some(caret) = field.caret {
            self.auto.typed_before(caret, std::mem::take(&mut self.fresh));
        }
        if let Some((correction, since)) = &self.returned {
            // Ctrl is still held from Ctrl+Z at first.
            let is_pause = || self.no_key_since_look(BREATH) && !system::holds_modifier();
            if since.elapsed() > AWAY || is_pause() && field.deselect(correction, is_pause) {
                self.returned = None;
            }
        }
        let is_wanted = self.settings.auto_correct && !self.is_unsuited;
        let Some(caret) = field.caret.filter(|_| is_wanted && !field.has_selection) else {
            return;
        };
        if !self.shows_all_that_was_typed(field, caret) || !field.is_for_prose() {
            trace(format_args!("behind"));
            return;
        }
        let rests = self.text_changed.elapsed() >= REST;
        let Some(correction) = self.auto.next(&mut self.checker, caret, rests) else {
            return self.prepare(field, caret);
        };
        trace(format_args!("wants {correction:?}"));
        if system::holds_modifier() {
            trace(format_args!("modifier"));
            return;
        }
        if correction.length() > MOST_IN_FLOW && !self.no_key_since_look(LULL) {
            return self.prepare(field, caret);
        }
        // What is typed from here on comes after the correction, so there is no need for a pause.
        let counts_keys = self.keys.is_some() && !self.types_without_keys;
        let hold = if counts_keys { Hold::start_behind_others() } else { Hold::start() };
        let pause = if hold.is_some() { Duration::ZERO } else { BREATH };
        let Some((field, correction)) = self.catch_up(field, correction) else {
            trace(format_args!("not caught up"));
            return;
        };
        let is_quiet = || self.no_key_since_look(pause) && !system::holds_modifier();
        let sent = field.correct(&correction, is_quiet);
        trace(format_args!("sent {sent} now {:?}", self.keys.as_ref().map(Keys::pressed)));
        if sent {
            if let Some((_, place)) = &mut self.settled {
                let (new, old) =
                    (correction.right.chars().count(), correction.wrong.chars().count());
                *place = (*place + new).saturating_sub(old);
            }
            self.expected = Some((self.auto.made(correction), Instant::now()));
        }
    }

    /// Looking for the `correction` took a moment, in which more may have been typed. This waits until
    /// the field shows that, and says what to correct then.
    fn catch_up(&mut self, seen: &Field, correction: Correction) -> Option<(Field, Correction)> {
        let start = Instant::now();
        loop {
            let pressed = self.keys.as_ref().map(Keys::pressed);
            let now = self.reader.focused()?;
            if now.has_selection || !self.reader.is_same_field(&now, seen) {
                return None;
            }
            let caret = now.caret?;
            if pressed == self.pressed {
                // The field was known to show all of this.
                let is_same = now.text == seen.text && now.caret == seen.caret;
                return is_same.then_some((now, correction));
            }
            if self.is_up_to_date(pressed, caret) {
                self.pressed = pressed;
                if let Some(text) = self.auto.follow(&now.text) {
                    self.returned = Some((text, Instant::now()));
                    return None;
                }
                let correction = self.auto.next(&mut self.checker, caret, false)?;
                return Some((now, correction));
            }
            if start.elapsed() > CATCH_UP {
                return None;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Whether the field is not behind what was typed. Each letter moved the caret by one since it
    /// was last certain. After a longer pause it is certain again.
    fn shows_all_that_was_typed(&mut self, field: &Field, caret: usize) -> bool {
        let has_new_space = self.shows_new_space(field, caret);
        let pause = if self.lacks_letters(caret) { PATIENCE } else { LONG_BREATH };
        let is_certain = has_new_space
            || self.is_up_to_date(self.pressed, caret)
            || self.no_key_since_look(pause);
        if is_certain {
            self.settled = self.pressed.map(|pressed| (pressed, caret));
        }
        is_certain
    }

    /// Whether the last key was a space, and the field has just got one. Keys arrive in order, so all
    /// that were pressed before have arrived too. This needs no pause after a click or a shortcut.
    fn shows_new_space(&mut self, field: &Field, caret: usize) -> bool {
        let Some(now) = self.pressed else { return false };
        let last = caret.checked_sub(1).and_then(|at| field.text.chars().nth(at));
        if last.is_some_and(|c| !c.is_whitespace()) {
            self.in_word = Some((now, caret));
        }
        let Some((then, place)) = self.in_word else { return false };
        last.is_some_and(char::is_whitespace)
            && now.after_space == 0
            && now.spaces == then.spaces + 1
            && (now.backspaces, now.others) == (then.backspaces, then.others)
            && caret == place + now.letters - then.letters
    }

    /// Whether only some of the letters typed since it was last certain have moved the caret.
    /// A caret further back than that means that the text was scrolled.
    fn lacks_letters(&self, caret: usize) -> bool {
        let Some((now, (then, place))) = self.pressed.zip(self.settled) else { return false };
        let is_only_letters = now.others == then.others && now.backspaces == then.backspaces;
        is_only_letters && (place..place + now.letters - then.letters).contains(&caret)
    }

    /// Whether everything that was `pressed` has moved the caret to where it is.
    fn is_up_to_date(&self, pressed: Option<Pressed>, caret: usize) -> bool {
        let Some((now, (then, place))) = pressed.zip(self.settled) else { return false };
        let (more, less) = (now.letters - then.letters, now.backspaces - then.backspaces);
        now.others == then.others && place + more == caret + less
    }

    fn no_key_since_look(&self, pause: Duration) -> bool {
        match &self.keys {
            Some(keys) if !self.types_without_keys => {
                Some(keys.pressed()) == self.pressed && keys.since_last() >= pause
            }
            // Without a count, only a pause says that.
            _ => system::since_last_input() >= LONG_BREATH,
        }
    }

    fn publish(&self, field: &Field) {
        let typing = self.text_changed.elapsed() < PAUSE;
        let marks = self
            .found
            .iter()
            .map(|(issue, range)| {
                let at_caret = field.caret.is_none_or(|c| issue.start <= c && c <= issue.end);
                let rects = match range {
                    Some(range) if !(typing && at_caret) => field.rects(range),
                    _ => Vec::new(),
                };
                Mark { issue: issue.clone(), rects }
            })
            .collect();
        self.show(View {
            generation: self.generation,
            app: self.app.clone(),
            window: self.window,
            bounds: field.bounds,
            caret: field.caret,
            knows_positions: field.knows_positions(),
            marks: if typing && !field.knows_positions() { Vec::new() } else { marks },
        });
    }

    fn clear(&mut self) {
        self.field = None;
        self.found.clear();
        self.generation += 1;
        // The way to the tray menu leads through a taskbar, which is not the app meant.
        let is_taskbar =
            ["explorer.exe", "beckon.exe"].iter().any(|a| self.app.eq_ignore_ascii_case(a));
        let (app, window) = if is_taskbar {
            let shown = self.view.lock().unwrap();
            (shown.app.clone(), shown.window)
        } else {
            (self.app.clone(), self.window)
        };
        self.show(View { app, window, ..View::default() });
    }

    fn show(&self, view: View) {
        let mut shown = self.view.lock().unwrap();
        if *shown != view {
            *shown = view;
            drop(shown);
            (self.notify)();
        }
    }
}

/// TEMPORARY
pub fn trace(what: std::fmt::Arguments) {
    use std::io::Write;
    use std::sync::LazyLock;
    static START: LazyLock<Instant> = LazyLock::new(Instant::now);
    let Some(folder) = std::env::var_os("OOPSKEY_SHOTS") else { return };
    let path = std::path::Path::new(&folder).join("trace.txt");
    let file = std::fs::OpenOptions::new().create(true).append(true).open(path);
    if let Ok(mut file) = file {
        let _ = writeln!(file, "{} {} {what}", std::process::id(), START.elapsed().as_millis());
    }
}

/// Web pages turn spaces into "\u{a0}" and back when something next to them changes.
fn with_plain_spaces(text: &str) -> String {
    text.replace('\u{a0}', " ")
}
