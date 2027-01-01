//! The settings window, laid out like Beckon's: pages on the left, one row per setting on the
//! right. Every change counts at once. What a change does is up to `app`.

use oopskey_core::built_in::Left;
use oopskey_core::{Look, Settings, Shortcut};
use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::beckon::Answer;
use crate::draw::{self, Area, Painter, Surface, Theme};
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Checking,
    Apps,
    Dictionary,
    General,
}

const PAGES: [(Page, &str, char); 4] = [
    (Page::Checking, "Checking", '\u{E70F}'),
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
    Include(String),
    AddWord(String),
    RemoveWord(String),
    StopIgnoring(String),
    OpenDictionary,
    OpenFolder,
}

/// Everything that the rows show.
pub struct Facts {
    pub settings: Settings,
    pub paused: bool,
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
}

fn row(title: &str, about: &str, control: Control) -> Row {
    Row { title: title.to_owned(), about: about.to_owned(), control }
}

impl Row {
    fn height(&self) -> f32 {
        match self.control {
            Control::Header => HEADER,
            _ if self.about.is_empty() => SHORT,
            _ => TALL,
        }
    }
}

/// What the mouse or the keyboard can be on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Spot {
    Page(usize),
    /// A row and which part of its control.
    Row(usize, usize),
}

pub struct SettingsWindow {
    pub window: HWND,
    surface: Surface,
    theme: Theme,
    page: Page,
    rows: Vec<Row>,
    scroll: f32,
    /// Where everything was last drawn, for the mouse. Also what has scrolled out of sight.
    spots: Vec<(Area, Spot)>,
    hot: Option<Spot>,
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
            theme,
            page: Page::Checking,
            rows: Vec::new(),
            scroll: 0.0,
            spots: Vec::new(),
            hot: None,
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

    /// Opens in the middle of the screen that has the mouse, or comes to the front.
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
            draw::dress_frame(window, &self.theme);
            let show = || {
                let _ = ShowWindow(window, SW_SHOWNORMAL);
                let _ = SetForegroundWindow(window);
            };
            draw::show_painted(window, show, || self.paint());
        }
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
            Page::Dictionary => dictionary(facts),
            Page::General => general(facts),
        };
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
        let mut rows = vec![
            row(
                "Check my typing",
                "Underlines mistakes wherever you type. Turned off, it comes back with the next start",
                Control::Switch(!facts.paused, Act::Check),
            ),
            row("German", "", Control::Switch(settings.german, Act::German)),
            row("English", "", Control::Switch(settings.english, Act::English)),
            row(
                "Also show unsure suggestions",
                "Changes that are only likely to be right, such as missing commas in quick messages",
                Control::Switch(settings.unsure_suggestions, Act::Unsure),
            ),
            row("Correcting", "", Control::Header),
            row(
                "Correct mistakes automatically",
                "Fixes words as you type and grammar after each sentence. Ctrl+Z takes one back",
                Control::Switch(settings.auto_correct, Act::Auto),
            ),
            row(
                "Fix nearest mistake",
                about_shortcut,
                Control::Shortcut(settings.shortcut.clone()),
            ),
            row("Other spellcheckers", "", Control::Header),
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
        84.0 + self.rows.iter().map(|row| row.height() + GAP).sum::<f32>() + 20.0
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
        let (_, height) = self.size();
        self.scroll = self.scroll.clamp(0.0, (self.content_height() - height).max(0.0));
        let mut spots = Vec::new();
        self.surface.draw(self.scale(), |p, w, h| {
            p.clear(self.theme.back);
            self.draw_pages(p, &mut spots);
            p.clip(Area::new(SIDE, 0.0, w - SIDE, h), || self.draw_rows(p, w, h, &mut spots));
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
        let (x, width) = (SIDE + 8.0, w - SIDE - 8.0 - EDGE);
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
            }
            let used = self.draw_control(p, i, row, area, spots);
            let text = Area::new(x + 18.0, area.y, (width - used - 52.0).max(80.0), area.h);
            if row.about.is_empty() {
                p.text(&row.title, text, 14.0, 400, theme.text);
            } else {
                let middle = area.y + area.h / 2.0;
                let title = Area::new(text.x, middle - 22.0, text.w, 22.0);
                p.text(&row.title, title, 14.0, 400, theme.text);
                p.text(&row.about, Area::new(text.x, middle, text.w, 20.0), 12.0, 400, theme.faint);
            }
        }
    }

    /// Draws a control at the right edge of its row, and says how wide it is.
    fn draw_control(
        &self,
        p: &Painter,
        index: usize,
        row: &Row,
        area: Area,
        spots: &mut Vec<(Area, Spot)>,
    ) -> f32 {
        let theme = &self.theme;
        let (right, top) = (area.x + area.w - 18.0, area.y + (area.h - CONTROL) / 2.0);
        let place = |from_right: f32, width| Area::new(right - from_right, top, width, CONTROL);
        let is_hot = |part| self.hot == Some(Spot::Row(index, part));
        let back = |part| if is_hot(part) { theme.hover } else { theme.field };
        let button_width = |label: &str| draw::measure(label, 13.0, 400) + 28.0;
        let button = |label: &str, part: usize| {
            let width = button_width(label);
            let area = place(width, width);
            p.fill(area, 5.0, back(part));
            p.text_center(label, area, 13.0, 400, theme.text);
            (area, Spot::Row(index, part))
        };
        match &row.control {
            Control::None | Control::Header => 0.0,
            Control::Switch(on, _) => {
                let area = place(88.0, 88.0);
                let label = Area { w: 36.0, ..area };
                p.text(if *on { "On" } else { "Off" }, label, 13.0, 400, theme.text);
                p.switch(Area::new(right - 44.0, top + 5.0, 44.0, 20.0), *on, is_hot(0), theme);
                spots.push((area, Spot::Row(index, 0)));
                88.0
            }
            Control::Choice(options) => {
                let widths: Vec<f32> =
                    options.iter().map(|(name, ..)| button_width(name)).collect();
                let all = widths.iter().map(|w| w + 4.0).sum::<f32>() - 4.0;
                let mut left = all;
                for (part, ((name, chosen, _), width)) in options.iter().zip(widths).enumerate() {
                    let area = place(left, width);
                    left -= width + 4.0;
                    p.fill(area, 5.0, if *chosen { theme.accent } else { back(part) });
                    let ink = if *chosen { theme.on_accent } else { theme.text };
                    p.text_center(name, area, 13.0, 400, ink);
                    spots.push((area, Spot::Row(index, part)));
                }
                all
            }
            Control::Button(label, _) => {
                let spot = button(label, 0);
                spots.push(spot);
                spot.0.w
            }
            Control::Word => {
                let add = button("Add", 1);
                let area = place(add.0.w + 6.0 + 240.0, 240.0);
                let has_focus = self.writes() && unsafe { GetFocus() } == self.window;
                textbox::draw(p, &self.word, area, theme, has_focus);
                spots.extend([(area, Spot::Row(index, 0)), add]);
                add.0.w + 246.0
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
                210.0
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
        self.spots.iter().find(|(area, _)| area.contains(x, y)).map(|(_, spot)| *spot)
    }

    fn point(&self, (x, y): (i32, i32)) -> (f32, f32) {
        let scale = self.scale();
        (x as f32 / scale, y as f32 / scale)
    }

    pub fn mouse_moved(&mut self, at: Option<(i32, i32)>) {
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
        let is_word =
            |spot| matches!(spot, Spot::Row(i, 0) if matches!(self.rows[i].control, Control::Word));
        if self.spot_at(x, y).is_some_and(is_word) {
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
        if self.recording
            && !matches!(spot, Some(Spot::Row(..)))
            && !matches!(spot, Some(Spot::Page(_)))
        {
            return self.stop_recording(facts);
        }
        self.press(spot?, facts)
    }

    pub fn wheel(&mut self, lines: f32) {
        self.scroll -= lines * 48.0;
        self.paint();
    }

    /// Does what a click on a spot does.
    fn press(&mut self, spot: Spot, facts: &Facts) -> Option<Act> {
        let was_recording = self.recording;
        let act = match spot {
            Spot::Page(i) => {
                self.open_page(PAGES[i].0, facts);
                None
            }
            Spot::Row(i, part) => match &self.rows.get(i)?.control {
                Control::None | Control::Header => None,
                Control::Switch(_, act) | Control::Button(_, act) => Some(act.clone()),
                Control::Choice(options) => options.get(part).map(|(.., act)| act.clone()),
                Control::Word if part == 1 => self.add_word(),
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

    fn add_word(&mut self) -> Option<Act> {
        let word = self.word.as_str().trim().to_owned();
        self.word.clear();
        self.focus = None;
        self.paint();
        (!word.is_empty()).then_some(Act::AddWord(word))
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
            VK_TAB => {
                self.move_focus(is_held(VK_SHIFT));
                None
            }
            VK_RETURN if writes => self.add_word(),
            _ if writes && textbox::key(&mut self.word, key) => {
                self.paint();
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

    pub fn character(&mut self, unit: u16) {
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
            self.paint();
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

/// Names in a sentence, without the later ones when there are many.
fn list(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [one, two] => format!("{one} and {two}"),
        [one, two, rest @ ..] => format!("{one}, {two} and {} more", rest.len()),
    }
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
        row("Apps left alone", "", Control::Header),
        row(
            "Leave another app alone",
            "Oopskey reads and changes nothing in the apps on this list",
            Control::Button("Running apps…", Act::PickApp),
        ),
    ];
    let mut apps = facts.settings.excluded_apps.clone();
    apps.sort_by_key(|app| app.to_lowercase());
    rows.extend(apps.iter().map(|app| {
        row(crate::app::short_name(app), "", Control::Button("Remove", Act::Include(app.clone())))
    }));
    rows
}

fn dictionary(facts: &Facts) -> Vec<Row> {
    let mut rows = vec![
        row("Add a word", "It is never marked as a mistake again", Control::Word),
        row(
            "Edit as a text file",
            "One word on each line, for many changes at once",
            Control::Button("Open", Act::OpenDictionary),
        ),
        row("Your words", "", Control::Header),
    ];
    if facts.words.is_empty() {
        rows.push(row("No words yet", "", Control::None));
    }
    let mut words: Vec<&String> = facts.words.iter().collect();
    words.sort_by_key(|word| word.to_lowercase());
    rows.extend(
        words
            .into_iter()
            .map(|word| row(word, "", Control::Button("Remove", Act::RemoveWord(word.clone())))),
    );
    if !facts.ignored.is_empty() {
        rows.push(row("Ignored suggestions", "", Control::Header));
    }
    rows.extend(facts.ignored.iter().map(|key| {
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
        row("About", "", Control::Header),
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
