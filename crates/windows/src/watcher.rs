//! The worker thread: follows the focused field, checks it and publishes what to mark.

use std::collections::HashSet;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use oopskey_core::{AutoCorrect, Checker, Issue, Made, Settings, Store};
use windows::Win32::Foundation::RECT;

use crate::beckon::{self, Answer};
use crate::reader::{Field, Range, Reader};
use crate::system;

const TICK: Duration = Duration::from_millis(120);
/// With no key or mouse input for this long, the field is looked at less often.
const IDLE_AFTER: Duration = Duration::from_millis(1800);
const IDLE_TICK: Duration = Duration::from_millis(1000);
/// The word at the caret is left alone until typing pauses this long.
const PAUSE: Duration = Duration::from_millis(1200);

/// Automatic corrections wait for a break this long, so that they never meet the next key.
const BREATH: Duration = Duration::from_millis(250);
/// How long an answer about the window in front counts. A game may go full screen later.
const GAME_CHECK: Duration = Duration::from_secs(2);
/// How long an app may take to show a correction.
const ARRIVAL: Duration = Duration::from_millis(1500);

fn trace(text: &str) {
    use std::io::Write;
    if let Some(path) = std::env::var_os("OOPSKEY_TRACE") {
        static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
        let t = START.get_or_init(Instant::now).elapsed().as_millis();
        let mut f = std::fs::OpenOptions::new().append(true).create(true).open(path).unwrap();
        let _ = writeln!(f, "{t} {text}");
    }
}

pub enum Command {
    Fix { generation: u64, index: usize, replacement: String },
    Ignore(Issue),
    Learn(String),
    Configure(Settings),
    Pause(bool),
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
    field: Option<Field>,
    found: Vec<(Issue, Option<Range>)>,
    generation: u64,
    text_changed: Instant,
    last_look: Instant,
    auto: AutoCorrect,
    /// The last correction and when it was made, until the field shows it.
    expected: Option<(Made, Instant)>,
    /// Windows where a correction went wrong. They get no more.
    unsuited: HashSet<isize>,
    window: isize,
    app: String,
    is_game: bool,
    /// When Beckon last answered about this window.
    game_asked: Option<Instant>,
}

impl Watcher {
    pub fn run(
        commands: Receiver<Command>,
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
            field: None,
            found: Vec::new(),
            generation: 0,
            text_changed: Instant::now(),
            last_look: Instant::now(),
            auto: AutoCorrect::default(),
            expected: None,
            unsuited: HashSet::new(),
            window: 0,
            app: String::new(),
            is_game: false,
            game_asked: None,
        };
        loop {
            match commands.recv_timeout(TICK) {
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
        }
        self.field = None;
        self.last_look = Instant::now() - 2 * IDLE_TICK;
    }

    fn look(&mut self) {
        let Some((window, process)) = system::foreground() else {
            return self.clear();
        };
        // Oopskey's own menu takes the focus for a moment.
        if process == std::process::id() {
            return;
        }
        if window != self.window {
            self.window = window;
            self.is_game = false;
            self.game_asked = None;
            self.app = system::program_name(process).unwrap_or_default();
            // The dictionary may have been edited by hand in the meantime.
            self.checker.set_words(self.store.words());
        }
        // The game comes last: Beckon is only asked when the answer matters.
        if self.paused || self.settings.is_excluded(&self.app) || self.is_in_game() {
            return self.clear();
        }
        let Some(field) = self.reader.focused() else {
            return self.clear();
        };

        let same_field =
            self.field.as_ref().is_some_and(|old| self.reader.is_same_field(old, &field));
        let same_text = same_field && self.field.as_ref().is_some_and(|old| old.text == field.text);
        if !same_field {
            trace(&format!("ENTER {:?}", self.app));
            self.auto.enter(&field.text);
            self.expected = None;
        }
        if !same_text {
            if same_field {
                self.text_changed = Instant::now();
            }
            let issues = self.checker.check(&field.text);
            self.found = issues
                .into_iter()
                .map(|issue| {
                    let range = field.locate(&issue);
                    (issue, range)
                })
                .collect();
            self.generation += 1;
        }
        self.publish(&field);
        self.auto_correct(&field);
        self.field = Some(field);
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
        self.auto.follow(&field.text);
        let next = field.caret.and_then(|c| self.auto.next(&mut self.checker, c));
        trace(&format!("{:?} caret {:?} sel {} idle {:?} mod {} prose {} unsuited {} exp {} next {next:?}", field.text, field.caret, field.has_selection, system::since_last_input(), system::holds_modifier(), field.is_for_prose(), self.unsuited.contains(&self.window), self.expected.is_some()));
        if let Some((made, since)) = &self.expected {
            if !field.text.contains(&made.after) {
                // The app may need a moment.
                if since.elapsed() < ARRIVAL {
                    return;
                }
                // If it is as before, it was taken back. Anything else went wrong.
                if !field.text.contains(&made.before) {
                    self.unsuited.insert(self.window);
                }
            }
            self.expected = None;
        }
        self.auto.follow(&field.text);
        let is_wanted = self.settings.auto_correct && !self.unsuited.contains(&self.window);
        let is_pause = || system::since_last_input() >= BREATH && !system::holds_modifier();
        let Some(caret) = field.caret.filter(|_| is_wanted && !field.has_selection) else {
            return;
        };
        if !is_pause() || !field.is_for_prose() {
            return;
        }
        let Some(correction) = self.auto.next(&mut self.checker, caret) else {
            return;
        };
        // Looking for it took a moment, so make sure that everything is still the same.
        let is_same = |now: Field| {
            now.text == field.text
                && now.caret == field.caret
                && !now.has_selection
                && self.reader.is_same_field(&now, field)
        };
        let a = self.reader.focused().is_some_and(is_same); let b = is_pause();
        let c = a && b && field.correct(&correction);
        trace(&format!("TRY same {a} pause {b} correct {c}"));
        if c {
            self.expected = Some((self.auto.made(correction), Instant::now()));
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
        let app = if self.app.eq_ignore_ascii_case("explorer.exe") {
            // The way to the tray menu leads through the taskbar, which is not the app meant.
            self.view.lock().unwrap().app.clone()
        } else {
            self.app.clone()
        };
        self.show(View { app, ..View::default() });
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
