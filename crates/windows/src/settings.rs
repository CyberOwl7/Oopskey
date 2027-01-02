//! The settings window, laid out like Beckon's: pages on the left, one row per setting on the
//! right. Every change counts at once. What a change does is up to `app`.

use oopskey_core::built_in::Left;
use oopskey_core::{Correction, Look, Settings, Shortcut};
use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONULL, MonitorFromWindow};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::beckon::Answer;
use crate::draw::{self, Area, Painter, Surface, Theme};
use crate::names;
use crate::system::{self, is_held};
use crate::textbox;
use crate::textfield::TextField;

const SIDE: f32 = 240.0;
const EDGE: f32 = 28.0;
const HEADER: f32 = 40.0;
const TALL: f32 = 64.0;
const SHORT: f32 = 48.0;
const GAP: f32 = 4.0;
const CONTROL: f32 = 30.0;
/// How wide the box for a new word is.
const WORD: f32 = 184.0;
/// The size of the text that explains a setting.
const SMALL: f32 = 12.0;
/// The bar at the bottom that says what was just done.
const BAR: f32 = 44.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Checking,
    AutoCorrect,
    Apps,
    Dictionary,
    General,
}

const PAGES: [(Page, &str, char); 5] = [
    (Page::Checking, "Checking", '\u{E70F}'),
    (Page::AutoCorrect, "Auto-correct", '\u{E8AC}'),
    (Page::Apps, "Apps", '\u{E71D}'),
    (Page::Dictionary, "Dictionary", '\u{E82D}'),
    (Page::General, "General and about", '\u{E946}'),
];

/// What the person wants changed.
#[derive(Debug, Clone, PartialEq)]
pub enum Act {
    Check,
    German,
    English,
    Unsure,
    Auto,
    BuiltIn,
    Games,
    Startup,
    Look(Look),
    /// None turns the shortcut off.
    Shortcut(Option<Shortcut>),
    /// The shortcut must not act while a new one is being pressed.
    Record(bool),
    PickApp,
    /// Leaves an app alone, or checks in it again.
    ToggleApp(String),
    AddWord(String),
    RemoveWord(String),
    Ignore(String),
    StopIgnoring(String),
    /// Never make this correction again.
    Never(Correction),
    ForgetCorrections,
    OpenDictionary,
    OpenFolder,
}

/// Everything that the rows show.
pub struct Facts {
    pub settings: Settings,
    pub paused: bool,
    /// The time when checking goes on, if it does so by itself.
    pub paused_until: Option<String>,
    /// What was corrected automatically, the latest last.
    pub corrections: Vec<Correction>,
    pub words: Vec<String>,
    pub ignored: Vec<String>,
    pub startup: bool,
    pub beckon: Answer,
    /// Programs whose own spellcheck is not as wanted.
    pub left: Left,
    pub folder: String,
}

enum Control {
    None,
    Header,
    Switch(bool, Act),
    Choice(Vec<(&'static str, bool, Act)>),
    Button(&'static str, Act),
    /// The box for a new word and its button.
    Word,
    Shortcut(String),
}

struct Row {
    title: String,
    about: String,
    control: Control,
    /// How high `about` is, once it is broken into lines.
    about_height: f32,
}

fn row(title: &str, about: &str, control: Control) -> Row {
    Row { title: title.to_owned(), about: about.to_owned(), control, about_height: 0.0 }
}

fn header(title: &str) -> Row {
    row(title, "", Control::Header)
}

impl Row {
    fn height(&self) -> f32 {
        match self.control {
            Control::Header => HEADER,
            _ if self.about.is_empty() => SHORT,
            _ => TALL.max(self.about_height + 48.0),
        }
    }

    /// How much room is left for text in a row of this width.
    fn text_width(&self, width: f32) -> f32 {
        (width - self.control.width() - 52.0).max(80.0)
    }
}

fn button_width(label: &str) -> f32 {
    draw::measure(label, 13.0, 400) + 28.0
}

impl Control {
    fn width(&self) -> f32 {
        match self {
            Control::None | Control::Header => 0.0,
            Control::Switch(..) => 88.0,
            Control::Choice(options) => {
                options.iter().map(|(name, ..)| button_width(name) + GAP).sum::<f32>() - GAP
            }
            Control::Button(label, _) => button_width(label),
            Control::Word => button_width("Add") + 6.0 + WORD,
            Control::Shortcut(_) => 210.0,
        }
    }
}

/// What was just done, and how to take it back.
struct Note {
    text: String,
    undo: Option<Act>,
}

/// What the mouse or the keyboard can be on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Spot {
    Page(usize),
    /// A row and which part of its control.
    Row(usize, usize),
    Undo,
}

pub struct SettingsWindow {
    pub window: HWND,
    surface: Surface,
    /// Whether the person knows it in the place where it is.
    was_open: bool,
    theme: Theme,
    page: Page,
    rows: Vec<Row>,
    /// The width that the heights of the rows are for.
    laid_out: f32,
    note: Option<Note>,
    scroll: f32,
    /// Where everything was last drawn, for the mouse. Also what has scrolled out of sight.
    spots: Vec<(Area, Spot)>,
    hot: Option<Spot>,
    mouse: Option<(i32, i32)>,
    /// Where the keyboard is, once Tab was pressed.
    focus: Option<Spot>,
    word: TextField,
    selecting: bool,
    /// While the scroll bar is dragged: how far below its top it is held.
    dragging: Option<f32>,
    recording: bool,
    /// Why the shortcut that was pressed last is not in use.
    pub trouble: Option<String>,
    /// Half of a character that Windows sends in two parts.
    half: Option<u16>,
}

impl SettingsWindow {
    pub fn new(window: HWND, theme: Theme, facts: &Facts) -> Self {
        let mut new = Self {
            window,
            surface: Surface::new(window),
            was_open: false,
            theme,
            page: Page::Checking,
            rows: Vec::new(),
            laid_out: 0.0,
            note: None,
            scroll: 0.0,
            spots: Vec::new(),
            hot: None,
            mouse: None,
            focus: None,
            word: TextField::default(),
            selecting: false,
            dragging: None,
            recording: false,
            trouble: None,
            half: None,
        };
        new.update(facts, theme);
        new
    }

    /// Comes to the front, where it was last, or in the middle of the screen that has the mouse.
    pub fn show(&mut self) {
        let window = self.window;
        unsafe {
            if IsWindowVisible(window).as_bool() {
                if IsIconic(window).as_bool() {
                    let _ = ShowWindow(window, SW_RESTORE);
                }
                let _ = SetForegroundWindow(window);
                return self.paint();
            }
            // The screen where it was may be gone.
            if self.was_open && !MonitorFromWindow(window, MONITOR_DEFAULTTONULL).is_invalid() {
                return self.appear();
            }
            let mut mouse = POINT::default();
            let _ = GetCursorPos(&mut mouse);
            let (screen, scale) = (system::work_area(mouse), system::scale_at(mouse));
            let (across, down) = (screen.right - screen.left, screen.bottom - screen.top);
            let width = ((960.0 * scale) as i32).min(across);
            let height = ((700.0 * scale) as i32).min(down);
            let (x, y) = (screen.left + (across - width) / 2, screen.top + (down - height) / 2);
            // Twice, because the first move may bring another scale with it.
            for _ in 0..2 {
                let _ =
                    SetWindowPos(window, None, x, y, width, height, SWP_NOZORDER | SWP_NOACTIVATE);
            }
        }
        self.was_open = true;
        self.appear();
    }

    fn appear(&mut self) {
        let window = self.window;
        draw::dress_frame(window, &self.theme);
        let show = || unsafe {
            // SW_SHOW also brings it back as large as the whole screen, if it was closed like that.
            let how = if IsIconic(window).as_bool() { SW_RESTORE } else { SW_SHOW };
            let _ = ShowWindow(window, how);
            let _ = SetForegroundWindow(window);
        };
        draw::show_painted(window, show, || self.paint());
    }

    /// Says at the bottom what was just done. `undo` takes it back.
    pub fn tell(&mut self, text: String, undo: Option<Act>) {
        self.note = Some(Note { text, undo });
    }

    pub fn is_shown(&self) -> bool {
        unsafe { IsWindowVisible(self.window) }.as_bool()
    }

    pub fn open_page(&mut self, page: Page, facts: &Facts) {
        self.page = page;
        self.scroll = 0.0;
        self.focus = None;
        self.recording = false;
        self.trouble = None;
        self.note = None;
        // A word that was only looked for must not hide the others later.
        self.word.clear();
        self.update(facts, self.theme);
    }

    /// Shows how things are now.
    pub fn update(&mut self, facts: &Facts, theme: Theme) {
        if theme.dark != self.theme.dark {
            draw::dress_frame(self.window, &theme);
        }
        self.theme = theme;
        self.rows = match self.page {
            Page::Checking => self.checking(facts),
            Page::Apps => apps(facts),
            Page::AutoCorrect => auto_correct(facts),
            Page::Dictionary => dictionary(facts, self.word.as_str()),
            Page::General => general(facts),
        };
        self.laid_out = 0.0;
        if self.is_shown() {
            self.paint();
        }
    }

    fn checking(&self, facts: &Facts) -> Vec<Row> {
        let settings = &facts.settings;
        let about_shortcut = match &self.trouble {
            Some(trouble) => trouble,
            None if self.recording => "Press the new keys together, or Esc to keep the old ones",
            None => "Opens the suggestions for the mistake closest to where you type",
        };
        let off = settings.turn_off_built_in;
        let about_built_in = match facts.left.open.as_slice() {
            [] => "Also in browsers and apps, and the words that Windows suggests above your text"
                .to_owned(),
            names => {
                let state = if off { "Still on" } else { "Still off" };
                let them = if names.len() == 1 { "it" } else { "them" };
                format!("{state} in {} until you quit and reopen {them}", list(names))
            }
        };
        let about_check = match &facts.paused_until {
            _ if !settings.german && !settings.english => {
                "Nothing is checked while German and English are both off".to_owned()
            }
            Some(time) => format!("Paused until {time}"),
            None if facts.paused => "Off until you turn it on or start Oopskey again".to_owned(),
            None => "Underlines mistakes wherever you type".to_owned(),
        };
        let mut rows = vec![
            row("Check my typing", &about_check, Control::Switch(!facts.paused, Act::Check)),
            row(
                "Fix nearest mistake",
                about_shortcut,
                Control::Shortcut(settings.shortcut.clone()),
            ),
            header("What to check"),
            row("German", "", Control::Switch(settings.german, Act::German)),
            row("English", "", Control::Switch(settings.english, Act::English)),
            row(
                "Also show unsure suggestions",
                "Changes that are only likely to be right, such as missing commas in quick messages",
                Control::Switch(settings.unsure_suggestions, Act::Unsure),
            ),
            header("Other spellcheckers"),
            row(
                "Turn off built-in spellcheck",
                &about_built_in,
                Control::Switch(off, Act::BuiltIn),
            ),
        ];
        if !facts.left.stubborn.is_empty() {
            rows.push(row(
                &format!("Turned on again by {}", list(&facts.left.stubborn)),
                "Turn it off there, in the settings or with a right-click where you type",
                Control::None,
            ));
        }
        rows
    }

    fn scale(&self) -> f32 {
        system::window_scale(self.window)
    }

    /// The size of the inside of the window.
    fn size(&self) -> (f32, f32) {
        let mut area = RECT::default();
        let _ = unsafe { GetClientRect(self.window, &mut area) };
        let scale = self.scale();
        (area.right as f32 / scale, area.bottom as f32 / scale)
    }

    fn content_height(&self) -> f32 {
        let note = if self.note.is_some() { BAR + 12.0 } else { 0.0 };
        84.0 + self.rows.iter().map(|row| row.height() + GAP).sum::<f32>() + 20.0 + note
    }

    /// Breaks the texts into lines, if the window is as wide as `width` only now.
    fn lay_out(&mut self, width: f32) {
        if width == self.laid_out {
            return;
        }
        self.laid_out = width;
        let width = rows_width(width);
        for row in self.rows.iter_mut().filter(|row| !row.about.is_empty()) {
            row.about_height = draw::height(&row.about, SMALL, row.text_width(width));
        }
    }

    /// The mark of the scroll bar: its top and height. None when everything fits.
    fn scroll_mark(&self, height: f32) -> Option<(f32, f32)> {
        let (content, track) = (self.content_height(), height - 8.0);
        if content <= height + 0.5 {
            return None;
        }
        let long = (track * height / content).max(28.0);
        Some((4.0 + (track - long) * self.scroll / (content - height), long))
    }

    pub fn paint(&mut self) {
        let (width, height) = self.size();
        self.lay_out(width);
        self.scroll = self.scroll.clamp(0.0, (self.content_height() - height).max(0.0));
        let mut spots = Vec::new();
        self.surface.draw(self.scale(), |p, w, h| {
            p.clear(self.theme.back);
            self.draw_pages(p, &mut spots);
            p.clip(Area::new(SIDE, 0.0, w - SIDE, h), || self.draw_rows(p, w, h, &mut spots));
            self.draw_note(p, w, h, &mut spots);
            if let Some((y, long)) = self.scroll_mark(h) {
                let wide = if self.dragging.is_some() { 6.0 } else { 3.0 };
                let mark = Area::new(w - 2.0 - wide, y, wide, long);
                p.fill(mark, wide / 2.0, self.theme.faint.fade(0.9));
            }
            let focused = spots.iter().find(|(_, spot)| Some(*spot) == self.focus);
            if let Some((area, _)) = focused {
                p.frame(area.inset(-2.0, -2.0), 7.0, self.theme.text, 2.0);
            }
        });
        self.spots = spots;
    }

    fn draw_pages(&self, p: &Painter, spots: &mut Vec<(Area, Spot)>) {
        let theme = &self.theme;
        p.icon('\u{E713}', Area::new(EDGE - 2.0, 18.0, 22.0, 32.0), 18.0, theme.accent);
        let title = Area::new(EDGE + 26.0, 18.0, SIDE - EDGE - 26.0, 32.0);
        p.text("Oopskey Settings", title, 14.0, 600, theme.text);
        for (i, (page, name, icon)) in PAGES.into_iter().enumerate() {
            let area = Area::new(12.0, 64.0 + i as f32 * 40.0, SIDE - 24.0, 38.0);
            if page == self.page {
                p.fill(area, 6.0, theme.hover);
                p.fill(Area::new(area.x, area.y + 11.0, 3.0, 16.0), 1.5, theme.accent);
            } else if self.hot == Some(Spot::Page(i)) {
                p.fill(area, 6.0, theme.hover.fade(0.6));
            }
            p.icon(icon, Area::new(area.x + 10.0, area.y, 24.0, area.h), 14.0, theme.text);
            let text = Area::new(area.x + 44.0, area.y, area.w - 50.0, area.h);
            p.text(name, text, 13.5, 400, theme.text);
            spots.push((area, Spot::Page(i)));
        }
    }

    fn draw_rows(&self, p: &Painter, w: f32, h: f32, spots: &mut Vec<(Area, Spot)>) {
        let theme = &self.theme;
        let (x, width) = (SIDE + 8.0, rows_width(w));
        let mut y = 20.0 - self.scroll;
        let name =
            PAGES.iter().find(|(page, ..)| *page == self.page).map_or("", |(_, name, _)| name);
        p.text(name, Area::new(x, y, width, 44.0), 26.0, 600, theme.text);
        y += 64.0;
        for (i, row) in self.rows.iter().enumerate() {
            let area = Area::new(x, y, width, row.height());
            y += area.h + GAP;
            if matches!(row.control, Control::Header) {
                let text = Area::new(x + 2.0, area.y + 10.0, width, area.h - 10.0);
                p.text(&row.title, text, 14.0, 600, theme.text);
                continue;
            }
            // Out of sight, only where the control is matters, for the Tab key.
            if area.y < h && area.y + area.h > 0.0 {
                p.fill(area, 6.0, theme.row);
                let is_switch = matches!(row.control, Control::Switch(..));
                if is_switch && self.hot == Some(Spot::Row(i, 0)) {
                    p.fill(area, 6.0, theme.hover.fade(0.5));
                }
            }
            self.draw_control(p, i, row, area, spots);
            let text = Area::new(x + 18.0, area.y, row.text_width(width), area.h);
            if row.about.is_empty() {
                p.text(&row.title, text, 14.0, 400, theme.text);
            } else {
                let top = area.y + (area.h - 24.0 - row.about_height) / 2.0;
                p.text(&row.title, Area { y: top, h: 22.0, ..text }, 14.0, 400, theme.text);
                let about = Area { y: top + 24.0, h: row.about_height, ..text };
                p.text_wrapped(&row.about, about, SMALL, theme.faint);
            }
        }
    }

    /// The bar that says what was just done, above the rows at the bottom.
    fn draw_note(&self, p: &Painter, w: f32, h: f32, spots: &mut Vec<(Area, Spot)>) {
        let (Some(note), theme) = (&self.note, &self.theme) else {
            return;
        };
        let bar = Area::new(SIDE + 8.0, h - BAR - 12.0, rows_width(w), BAR);
        p.fill(bar, 6.0, theme.panel);
        p.fill(bar, 6.0, theme.hover);
        p.frame(bar, 6.0, theme.border, 1.0);
        let mut text = bar.inset(18.0, 0.0);
        if note.undo.is_some() {
            let width = button_width("Undo");
            let top = bar.y + (BAR - CONTROL) / 2.0;
            let area = Area::new(bar.x + bar.w - 18.0 - width, top, width, CONTROL);
            let back = if self.hot == Some(Spot::Undo) { theme.hover } else { theme.field };
            p.fill(area, 5.0, back);
            p.text_center("Undo", area, 13.0, 400, theme.text);
            spots.push((area, Spot::Undo));
            text.w -= width + 12.0;
        }
        p.text(&note.text, text, 13.0, 400, theme.text);
    }

    /// Draws a control at the right edge of its row.
    fn draw_control(
        &self,
        p: &Painter,
        index: usize,
        row: &Row,
        area: Area,
        spots: &mut Vec<(Area, Spot)>,
    ) {
        let theme = &self.theme;
        let (right, top) = (area.x + area.w - 18.0, area.y + (area.h - CONTROL) / 2.0);
        let place = |from_right: f32, width| Area::new(right - from_right, top, width, CONTROL);
        let is_hot = |part| self.hot == Some(Spot::Row(index, part));
        let back = |part| if is_hot(part) { theme.hover } else { theme.field };
        let button = |label: &str, part: usize| {
            let width = button_width(label);
            let area = place(width, width);
            p.fill(area, 5.0, back(part));
            p.text_center(label, area, 13.0, 400, theme.text);
            (area, Spot::Row(index, part))
        };
        match &row.control {
            Control::None | Control::Header => {}
            Control::Switch(on, _) => {
                let label = Area { w: 36.0, ..place(88.0, 88.0) };
                p.text(if *on { "On" } else { "Off" }, label, 13.0, 400, theme.text);
                p.switch(Area::new(right - 44.0, top + 5.0, 44.0, 20.0), *on, is_hot(0), theme);
                // The whole row, which is easier to hit.
                spots.push((area, Spot::Row(index, 0)));
            }
            Control::Choice(options) => {
                let mut left = row.control.width();
                for (part, (name, chosen, _)) in options.iter().enumerate() {
                    let width = button_width(name);
                    let area = place(left, width);
                    left -= width + GAP;
                    p.fill(area, 5.0, if *chosen { theme.accent } else { back(part) });
                    let ink = if *chosen { theme.on_accent } else { theme.text };
                    p.text_center(name, area, 13.0, 400, ink);
                    spots.push((area, Spot::Row(index, part)));
                }
            }
            Control::Button(label, _) => spots.push(button(label, 0)),
            Control::Word => {
                let add = button("Add", 1);
                let area = place(add.0.w + 6.0 + WORD, WORD);
                let has_focus = self.writes() && unsafe { GetFocus() } == self.window;
                textbox::draw(p, &self.word, area, theme, has_focus);
                spots.extend([(area, Spot::Row(index, 0)), add]);
            }
            Control::Shortcut(keys) => {
                let area = place(210.0, 174.0);
                let (label, ink) = match keys.as_str() {
                    _ if self.recording => ("Press keys…", theme.text),
                    "" => ("Off", theme.faint),
                    keys => (keys, theme.text),
                };
                if self.recording {
                    p.frame(area, 5.0, theme.accent, 2.0);
                } else {
                    p.fill(area, 5.0, back(0));
                }
                let weight = if self.recording { 400 } else { 600 };
                p.text_center(label, area, 13.0, weight, ink);
                let off = place(32.0, 32.0);
                if is_hot(1) {
                    p.fill(off, 5.0, theme.hover);
                }
                p.icon('\u{E711}', off, 10.0, theme.faint);
                spots.extend([(area, Spot::Row(index, 0)), (off, Spot::Row(index, 1))]);
            }
        }
    }

    /// Whether keys go into the box for a new word.
    fn writes(&self) -> bool {
        let Some(at) = self.rows.iter().position(|row| matches!(row.control, Control::Word)) else {
            return false;
        };
        self.focus.is_none() || self.focus == Some(Spot::Row(at, 0))
    }

    fn spot_at(&self, x: f32, y: f32) -> Option<Spot> {
        // The bar at the bottom lies on top of the rows, and comes last. The rest of it is nothing.
        let (_, height) = self.size();
        let is_on_bar = self.note.is_some() && x >= SIDE && y >= height - BAR - 12.0;
        let hit = |(area, spot): &&(Area, Spot)| {
            area.contains(x, y) && (!is_on_bar || *spot == Spot::Undo)
        };
        self.spots.iter().find(hit).map(|(_, spot)| *spot)
    }

    fn is_word(&self, spot: Spot) -> bool {
        let Spot::Row(i, 0) = spot else {
            return false;
        };
        self.rows.get(i).is_some_and(|row| matches!(row.control, Control::Word))
    }

    /// Whether the mouse is where text is written.
    pub fn is_over_text(&self, at: (i32, i32)) -> bool {
        let (x, y) = self.point(at);
        self.spot_at(x, y).is_some_and(|spot| self.is_word(spot))
    }

    fn point(&self, (x, y): (i32, i32)) -> (f32, f32) {
        let scale = self.scale();
        (x as f32 / scale, y as f32 / scale)
    }

    pub fn mouse_moved(&mut self, at: Option<(i32, i32)>) {
        self.mouse = at;
        let at = at.map(|at| self.point(at));
        if let (Some((_, y)), Some(held)) = (at, self.dragging) {
            let (_, height) = self.size();
            if let Some((_, long)) = self.scroll_mark(height) {
                let part = (y - held - 4.0) / (height - 8.0 - long).max(1.0);
                self.scroll = part * (self.content_height() - height);
            }
            return self.paint();
        }
        if let (Some((x, _)), true) = (at, self.selecting) {
            textbox::point(&mut self.word, x, true);
            return self.paint();
        }
        let hot = at.and_then(|(x, y)| self.spot_at(x, y));
        if hot != self.hot {
            self.hot = hot;
            self.paint();
        }
        if at.is_some() {
            system::tell_when_mouse_leaves(self.window);
        }
    }

    pub fn mouse_down(&mut self, at: (i32, i32), twice: bool) {
        let (x, y) = self.point(at);
        let (width, height) = self.size();
        unsafe { SetCapture(self.window) };
        if let Some((top, long)) = self.scroll_mark(height).filter(|_| x > width - 14.0) {
            let is_on = y >= top && y < top + long;
            self.dragging = Some(if is_on { y - top } else { long / 2.0 });
            return self.mouse_moved(Some(at));
        }
        self.focus = None;
        if self.spot_at(x, y).is_some_and(|spot| self.is_word(spot)) {
            textbox::point(&mut self.word, x, is_held(VK_SHIFT));
            if twice {
                let (from, until) = self.word.word_at(self.word.caret());
                self.word.select(from, until);
            }
            self.selecting = !twice;
        }
        self.paint();
    }

    pub fn mouse_up(&mut self, at: (i32, i32), facts: &Facts) -> Option<Act> {
        let _ = unsafe { ReleaseCapture() };
        if self.dragging.take().is_some() || std::mem::take(&mut self.selecting) {
            self.paint();
            return None;
        }
        let (x, y) = self.point(at);
        let spot = self.spot_at(x, y);
        if self.recording && spot.is_none() {
            return self.stop_recording(facts);
        }
        self.press(spot?, facts)
    }

    pub fn wheel(&mut self, lines: f32) {
        self.scroll -= lines * 48.0;
        self.paint();
        // Something else is under the mouse now.
        let hot = self.mouse.map(|at| self.point(at)).and_then(|(x, y)| self.spot_at(x, y));
        if hot != self.hot {
            self.hot = hot;
            self.paint();
        }
    }

    /// Does what a click on a spot does.
    fn press(&mut self, spot: Spot, facts: &Facts) -> Option<Act> {
        let was_recording = self.recording;
        let act = match spot {
            Spot::Undo => self.note.take().and_then(|note| note.undo),
            Spot::Page(i) => {
                self.open_page(PAGES[i].0, facts);
                None
            }
            Spot::Row(i, part) => match &self.rows.get(i)?.control {
                Control::None | Control::Header => None,
                Control::Switch(_, act) | Control::Button(_, act) => Some(act.clone()),
                Control::Choice(options) => options.get(part).map(|(.., act)| act.clone()),
                Control::Word if part == 1 => self.add_word(facts),
                Control::Word => None,
                Control::Shortcut(_) => {
                    self.trouble = None;
                    self.recording = part == 0;
                    self.update(facts, self.theme);
                    return Some(if part == 0 { Act::Record(true) } else { Act::Shortcut(None) });
                }
            },
        };
        // Anything else ends the wait for a shortcut.
        if was_recording {
            self.recording = false;
            return Some(act.unwrap_or(Act::Record(false)));
        }
        act
    }

    /// The window is no longer in front, or the person changed their mind.
    pub fn stop_recording(&mut self, facts: &Facts) -> Option<Act> {
        let was = std::mem::take(&mut self.recording);
        self.update(facts, self.theme);
        was.then_some(Act::Record(false))
    }

    fn add_word(&mut self, facts: &Facts) -> Option<Act> {
        let word = self.word.as_str().trim().to_owned();
        self.word.clear();
        self.focus = None;
        if facts.words.contains(&word) {
            self.tell(format!("“{word}” is in your dictionary already"), None);
        }
        self.update(facts, self.theme);
        (!word.is_empty() && !facts.words.contains(&word)).then_some(Act::AddWord(word))
    }

    /// Opens the page this many places further down.
    fn turn_page(&mut self, by: usize, facts: &Facts) -> usize {
        let now = PAGES.iter().position(|(page, ..)| *page == self.page).unwrap_or(0);
        let next = (now + by) % PAGES.len();
        self.open_page(PAGES[next].0, facts);
        next
    }

    /// Takes a key. None when it means nothing here, so that Windows gets it.
    pub fn key(&mut self, key: VIRTUAL_KEY, facts: &Facts) -> Option<Option<Act>> {
        if self.recording {
            return Some(self.record(key, facts));
        }
        if is_held(VK_MENU) {
            return None;
        }
        let writes = self.writes();
        let act = match key {
            VK_TAB if is_held(VK_CONTROL) => {
                let by = if is_held(VK_SHIFT) { PAGES.len() - 1 } else { 1 };
                self.turn_page(by, facts);
                None
            }
            VK_UP | VK_DOWN if matches!(self.focus, Some(Spot::Page(_))) => {
                let by = if key == VK_UP { PAGES.len() - 1 } else { 1 };
                let page = self.turn_page(by, facts);
                self.focus = Some(Spot::Page(page));
                self.paint();
                None
            }
            VK_Z if is_held(VK_CONTROL)
                && self.word.as_str().is_empty()
                && self.note.as_ref().is_some_and(|note| note.undo.is_some()) =>
            {
                self.press(Spot::Undo, facts)
            }
            VK_TAB => {
                self.move_focus(is_held(VK_SHIFT));
                None
            }
            VK_RETURN if writes => self.add_word(facts),
            _ if writes && textbox::key(&mut self.word, key) => {
                // The list shows only the words that fit.
                self.update(facts, self.theme);
                None
            }
            VK_RETURN | VK_SPACE if !writes => self.focus.and_then(|spot| self.press(spot, facts)),
            VK_UP | VK_DOWN | VK_PRIOR | VK_NEXT => {
                let (_, height) = self.size();
                self.wheel(match key {
                    VK_UP => 1.0,
                    VK_DOWN => -1.0,
                    VK_PRIOR => height / 60.0,
                    _ => -height / 60.0,
                });
                None
            }
            VK_ESCAPE => {
                unsafe {
                    let _ = PostMessageW(
                        Some(self.window),
                        WM_CLOSE,
                        Default::default(),
                        Default::default(),
                    );
                }
                None
            }
            _ => return None,
        };
        Some(act)
    }

    fn record(&mut self, key: VIRTUAL_KEY, facts: &Facts) -> Option<Act> {
        let modifiers = [
            VK_CONTROL,
            VK_MENU,
            VK_SHIFT,
            VK_LCONTROL,
            VK_RCONTROL,
            VK_LMENU,
            VK_RMENU,
            VK_LSHIFT,
            VK_RSHIFT,
            VK_LWIN,
            VK_RWIN,
            VK_CAPITAL,
        ];
        if key == VK_ESCAPE {
            return self.stop_recording(facts);
        }
        if modifiers.contains(&key) {
            return None;
        }
        let (ctrl, alt, shift) = (is_held(VK_CONTROL), is_held(VK_MENU), is_held(VK_SHIFT));
        let Some(shortcut) = Shortcut::new(ctrl, alt, shift, key.0 as u32) else {
            self.trouble = Some("Use a letter or digit with Ctrl or Alt, or an F key".to_owned());
            self.update(facts, self.theme);
            return None;
        };
        if let Some(typed) =
            system::typed_with_altgr(shortcut.key).filter(|_| ctrl && alt && !shift)
        {
            self.trouble =
                Some(format!("{shortcut} types {typed} on your keyboard. Try another one"));
            self.update(facts, self.theme);
            return None;
        }
        self.recording = false;
        self.trouble = None;
        Some(Act::Shortcut(Some(shortcut)))
    }

    pub fn character(&mut self, unit: u16, facts: &Facts) {
        let units = [self.half.take().unwrap_or(0), unit];
        if (0xD800..0xDC00).contains(&unit) {
            self.half = Some(unit);
            return;
        }
        let whole = if units[0] == 0 { &units[1..] } else { &units[..] };
        let Some(Ok(c)) = char::decode_utf16(whole.iter().copied()).next() else {
            return;
        };
        if self.writes() && !self.recording && self.word.type_char(c) {
            self.scroll = 0.0;
            self.update(facts, self.theme);
        }
    }

    /// Goes to the next control, or the one before, and brings it into sight.
    fn move_focus(&mut self, back: bool) {
        let count = self.spots.len();
        if count == 0 {
            return;
        }
        let now = self.spots.iter().position(|(_, spot)| Some(*spot) == self.focus);
        let next = match now {
            Some(i) if back => (i + count - 1) % count,
            Some(i) => (i + 1) % count,
            None if back => count - 1,
            None => 0,
        };
        let (area, spot) = self.spots[next];
        self.focus = Some(spot);
        if matches!(spot, Spot::Row(..)) {
            let (_, height) = self.size();
            self.scroll += (area.y - 24.0).min(0.0) + (area.y + area.h + 24.0 - height).max(0.0);
        }
        self.paint();
    }
}

/// How wide the rows are in a window of this width.
fn rows_width(window: f32) -> f32 {
    window - SIDE - 8.0 - EDGE
}

/// Names in a sentence, without the later ones when there are many.
fn list(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [one, two] => format!("{one} and {two}"),
        [one, two, rest @ ..] => format!("{one}, {two} and {} more", rest.len()),
    }
}

fn auto_correct(facts: &Facts) -> Vec<Row> {
    let is_on = facts.settings.auto_correct;
    let mut rows = vec![
        row(
            "Correct mistakes automatically",
            "Fixes words as you type and grammar after each sentence. Changes only what is certainly \
             wrong. Ctrl+Z takes a correction back",
            Control::Switch(is_on, Act::Auto),
        ),
        header("Last corrections"),
    ];
    if facts.corrections.is_empty() {
        let about = "What Oopskey corrects by itself shows up here, until you quit it";
        rows.push(row("Nothing yet", about, Control::None));
        return rows;
    }
    rows.extend(facts.corrections.iter().rev().map(|correction| {
        let right = match correction.right.as_str() {
            "" => "nothing",
            right => right,
        };
        let title = format!("{} → {right}", correction.wrong);
        row(&title, "", Control::Button("Never again", Act::Never(correction.clone())))
    }));
    rows.push(row(
        "Clear this list",
        "It is kept in memory only, and gone when you quit Oopskey",
        Control::Button("Clear", Act::ForgetCorrections),
    ));
    rows
}

fn apps(facts: &Facts) -> Vec<Row> {
    let games = facts.settings.pause_in_games;
    let about_games = match facts.beckon {
        Answer::NotRunning => "Needs Beckon to tell which windows are games. It is not running now",
        Answer::TooOld => "Needs a newer Beckon to tell which windows are games",
        _ => "Reads and changes nothing while a game that Beckon knows is in front",
    };
    let mut rows = vec![
        row("Pause in games", about_games, Control::Switch(games, Act::Games)),
        header("Apps left alone"),
        row(
            "Leave another app alone",
            "Oopskey reads and changes nothing in the apps on this list",
            Control::Button("Running apps…", Act::PickApp),
        ),
    ];
    let mut apps = facts.settings.excluded_apps.clone();
    apps.sort_by_key(|app| names::app(app).to_lowercase());
    rows.extend(apps.iter().map(|app| {
        row(&names::app(app), "", Control::Button("Remove", Act::ToggleApp(app.clone())))
    }));
    rows
}

fn dictionary(facts: &Facts, wanted: &str) -> Vec<Row> {
    let wanted = wanted.trim();
    let fits = |text: &str| text.to_lowercase().contains(&wanted.to_lowercase());
    let mut rows = vec![
        row("Add or find a word", "Your words are never marked as mistakes", Control::Word),
        row(
            "Edit as a text file",
            "One word on each line, for many changes at once",
            Control::Button("Open", Act::OpenDictionary),
        ),
        header(&format!("Your words ({})", facts.words.len())),
    ];
    let mut words: Vec<&String> = facts.words.iter().filter(|word| fits(word)).collect();
    if facts.words.is_empty() {
        rows.push(row("No words yet", "", Control::None));
    } else if words.is_empty() {
        rows.push(row(&format!("None with “{wanted}”. Enter adds it"), "", Control::None));
    }
    words.sort_by_key(|word| word.to_lowercase());
    rows.extend(
        words
            .into_iter()
            .map(|word| row(word, "", Control::Button("Remove", Act::RemoveWord(word.clone())))),
    );
    let ignored: Vec<&String> =
        facts.ignored.iter().filter(|key| fits(key.trim_start_matches("spelling\t"))).collect();
    if !ignored.is_empty() {
        rows.push(header("Ignored suggestions"));
    }
    rows.extend(ignored.into_iter().map(|key| {
        // See Issue::ignore_key.
        let (title, about) = match key.split_once('\t') {
            Some(("spelling", word)) => (word, "Not marked as misspelled".to_owned()),
            Some((text, fix)) if !fix.is_empty() => (text, format!("Not changed to “{fix}”")),
            Some((text, _)) => (text, "Not marked as too much".to_owned()),
            None => (key.as_str(), String::new()),
        };
        row(title, &about, Control::Button("Show again", Act::StopIgnoring(key.clone())))
    }));
    rows
}

fn general(facts: &Facts) -> Vec<Row> {
    let look = facts.settings.theme;
    let looks = [("System", Look::System), ("Dark", Look::Dark), ("Light", Look::Light)];
    let looks = looks.map(|(name, option)| (name, look == option, Act::Look(option))).to_vec();
    vec![
        row("Theme", "System follows the light or dark mode of Windows", Control::Choice(looks)),
        row("Start with Windows", "", Control::Switch(facts.startup, Act::Startup)),
        header("About"),
        row(
            concat!("Oopskey ", env!("CARGO_PKG_VERSION")),
            "Works on this PC only and never connects to the internet",
            Control::None,
        ),
        row(
            "Your settings and words",
            &facts.folder,
            Control::Button("Open folder", Act::OpenFolder),
        ),
    ]
}
