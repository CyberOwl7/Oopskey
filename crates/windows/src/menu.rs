//! Oopskey's own menu, for the tray icon and for picking an app, instead of the plain one of
//! Windows.
//!
//! Up, Down, Home and End move, Enter and Space pick, Esc closes, and a letter jumps to the next
//! entry that starts with it.

use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::draw::{self, Area, Surface, Theme};
use crate::system;

const EDGE: f32 = 4.0;
const ROW: f32 = 32.0;
const LINE: f32 = 9.0;
const TEXT: f32 = 13.0;
const NARROWEST: f32 = 200.0;
const WIDEST: f32 = 380.0;
/// Longer menus scroll.
const HIGHEST: f32 = 18.0 * ROW;

const CHECK: char = '\u{E73E}';

/// What an entry does.
#[derive(Debug, Clone, PartialEq)]
pub enum Pick {
    Check,
    /// Stop checking for a while.
    Rest,
    /// Check in this program or leave it alone.
    App(String),
    Auto,
    Nearest,
    Dictionary,
    Settings,
    Quit,
    /// Leave this program alone, picked from a list of the running ones.
    Exclude(String),
}

pub struct Entry {
    /// None for a line between groups.
    pick: Option<Pick>,
    label: String,
    icon: Option<char>,
    /// On the right: the shortcut that does the same, or more about it.
    keys: String,
}

impl Entry {
    pub fn new(pick: Pick, label: &str) -> Self {
        Self { pick: Some(pick), label: label.to_owned(), icon: None, keys: String::new() }
    }

    pub fn line() -> Self {
        Self { pick: None, label: String::new(), icon: None, keys: String::new() }
    }

    pub fn checked(mut self, on: bool) -> Self {
        self.icon = on.then_some(CHECK);
        self
    }

    pub fn icon(mut self, icon: char) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn keys(mut self, keys: &str) -> Self {
        self.keys = keys.to_owned();
        self
    }

    fn height(&self) -> f32 {
        if self.pick.is_some() { ROW } else { LINE }
    }
}

pub struct Menu {
    window: HWND,
    surface: Surface,
    entries: Vec<Entry>,
    theme: Theme,
    scale: f32,
    /// How much of the list shows, and from where.
    view: f32,
    scroll: f32,
    hot: Option<usize>,
    /// Where the mouse was last. Windows also reports moves when only the menu moved.
    mouse: Option<(i32, i32)>,
}

/// What a key did.
pub enum Pressed {
    Moved,
    Closed,
    Picked(Pick),
    Nothing,
}

impl Menu {
    /// Shows the menu at a point of the screen and gives it the focus.
    pub fn open(window: HWND, entries: Vec<Entry>, theme: Theme, at: POINT) -> Self {
        let scale = system::scale_at(at);
        let screen = system::work_area(at);
        let px = |v: f32| (v * scale).round() as i32;
        let room = |e: &Entry| {
            let keys =
                if e.keys.is_empty() { 0.0 } else { draw::measure(&e.keys, 12.0, 400) + 28.0 };
            draw::measure(&e.label, TEXT, 400) + keys
        };
        let text = entries.iter().map(room).fold(0.0, f32::max);
        let width = px((text + 64.0).clamp(NARROWEST, WIDEST));
        let list: f32 = entries.iter().map(Entry::height).sum();
        let space = (screen.bottom - screen.top) as f32 / scale - 2.0 * EDGE - 8.0;
        let view = list.min(HIGHEST).min(space);
        let height = px(view + 2.0 * EDGE);

        let left = if at.x + width <= screen.right { at.x } else { at.x - width };
        let top = if at.y + height <= screen.bottom { at.y } else { at.y - height };
        let gap = px(4.0);
        let left = left.min(screen.right - width - gap).max(screen.left + gap);
        let top = top.min(screen.bottom - height - gap).max(screen.top + gap);

        let surface = Surface::new(window);
        let menu = Self {
            window,
            surface,
            entries,
            theme,
            scale,
            view,
            scroll: 0.0,
            hot: None,
            mouse: None,
        };
        draw::dress_panel(window);
        let show = || unsafe {
            let flags = SWP_SHOWWINDOW;
            let _ = SetWindowPos(window, Some(HWND_TOPMOST), left, top, width, height, flags);
            let _ = SetForegroundWindow(window);
            let _ = SetFocus(Some(window));
        };
        draw::show_painted(window, show, || menu.paint());
        menu
    }

    fn rows(&self) -> impl Iterator<Item = (f32, &Entry)> {
        self.entries.iter().scan(EDGE - self.scroll, |y, entry| {
            let top = *y;
            *y += entry.height();
            Some((top, entry))
        })
    }

    pub fn paint(&self) {
        let theme = &self.theme;
        self.surface.draw(self.scale, |p, w, h| {
            p.panel(theme, w, h);
            p.clip(Area::new(0.0, EDGE, w, h - 2.0 * EDGE), || {
                for (i, (y, entry)) in self.rows().enumerate() {
                    let row = Area::new(EDGE, y, w - 2.0 * EDGE, entry.height());
                    if entry.pick.is_none() {
                        let line = Area::new(row.x + 8.0, y + LINE / 2.0, row.w - 16.0, 1.0);
                        p.fill(line, 0.0, theme.border);
                        continue;
                    }
                    if self.hot == Some(i) {
                        p.fill(row, 5.0, theme.hover);
                    }
                    if let Some(icon) = entry.icon {
                        p.icon(icon, Area::new(row.x + 8.0, y, 20.0, ROW), 14.0, theme.text);
                    }
                    let text = Area::new(row.x + 36.0, y, row.w - 48.0, ROW);
                    p.text(&entry.label, text, TEXT, 400, theme.text);
                    p.text_right(&entry.keys, text, 12.0, theme.faint);
                }
            });
            let list: f32 = self.entries.iter().map(Entry::height).sum();
            if list > self.view + 0.5 {
                let long = self.view * self.view / list;
                let y = EDGE + (self.view - long) * self.scroll / (list - self.view);
                p.fill(Area::new(w - 3.5, y, 2.0, long), 1.0, theme.faint.fade(0.6));
            }
        });
    }

    fn entry_at(&self, x: i32, y: i32) -> Option<usize> {
        let (x, y) = (x as f32 / self.scale, y as f32 / self.scale);
        if x < 0.0 || y < EDGE || y >= EDGE + self.view {
            return None;
        }
        let hit = |(top, entry): (f32, &Entry)| y >= top && y < top + entry.height();
        self.rows().position(hit).filter(|&i| self.entries[i].pick.is_some())
    }

    /// The mouse is at a point of the window, or has left it.
    pub fn hover(&mut self, at: Option<(i32, i32)>) {
        if at == self.mouse {
            return;
        }
        self.mouse = at;
        let hot = at.and_then(|(x, y)| self.entry_at(x, y));
        if hot != self.hot {
            self.hot = hot;
            self.paint();
        }
        if at.is_some() {
            system::tell_when_mouse_leaves(self.window);
        }
    }

    pub fn click(&self, x: i32, y: i32) -> Option<Pick> {
        self.entries[self.entry_at(x, y)?].pick.clone()
    }

    pub fn wheel(&mut self, lines: f32) {
        let list: f32 = self.entries.iter().map(Entry::height).sum();
        self.scroll = (self.scroll - lines * ROW).clamp(0.0, (list - self.view).max(0.0));
        self.hot = self.mouse.and_then(|(x, y)| self.entry_at(x, y));
        self.paint();
    }

    pub fn key(&mut self, key: VIRTUAL_KEY) -> Pressed {
        let count = self.entries.len();
        let can = |i: &usize| self.entries[*i].pick.is_some();
        let after = self.hot.map_or(0, |i| i + 1);
        let next = match key {
            VK_ESCAPE => return Pressed::Closed,
            VK_RETURN | VK_SPACE => {
                let pick = self.hot.and_then(|i| self.entries[i].pick.clone());
                return pick.map_or(Pressed::Nothing, Pressed::Picked);
            }
            VK_DOWN => (after..count).chain(0..count).find(can),
            VK_UP => {
                let before = self.hot.unwrap_or(0);
                (0..before).rev().chain((0..count).rev()).find(can)
            }
            VK_HOME => (0..count).find(can),
            VK_END => (0..count).rev().find(can),
            _ => {
                let Some(letter) = char::from_u32(key.0 as u32).filter(char::is_ascii_alphanumeric)
                else {
                    return Pressed::Nothing;
                };
                let starts = |i: &usize| {
                    let first = self.entries[*i].label.chars().next();
                    can(i) && first.is_some_and(|c| c.eq_ignore_ascii_case(&letter))
                };
                (after..count).chain(0..count).find(starts).or(self.hot)
            }
        };
        self.hot = next;
        let place = next.and_then(|i| self.rows().nth(i)).map(|(top, e)| (top, top + e.height()));
        if let Some((top, bottom)) = place {
            self.scroll += (top - EDGE).min(0.0) + (bottom - EDGE - self.view).max(0.0);
        }
        self.paint();
        Pressed::Moved
    }
}
