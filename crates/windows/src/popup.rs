//! The card with suggestions. It never takes the focus away from the field.

use oopskey_core::{Issue, Kind};
use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::draw::{self, Area, Rgba, Surface, Theme};
use crate::{overlay, system};

#[derive(Clone, Debug)]
pub enum Action {
    Fix(String),
    Learn,
    Ignore,
    /// Show the next mistake. Only where the mouse can't go to it.
    Next,
}

struct Row {
    action: Action,
    label: String,
    area: Area,
}

/// The card's content while it is open.
pub struct Card {
    pub generation: u64,
    pub index: usize,
    pub issue: Issue,
    /// Opened from the keyboard: rows show the number key that picks them.
    pub by_key: bool,
    /// Where the caret was then. Once it moves, the number keys are for typing again.
    pub caret: Option<usize>,
    rows: Vec<Row>,
    message: Area,
    /// What the card says above the suggestions.
    text: String,
    /// Which mistake this is, and of how many.
    place: (usize, usize),
    /// The line at the bottom that explains the keys.
    footer: Area,
    hot: Option<usize>,
    scale: f32,
    theme: Theme,
    surface: Surface,
}

const WIDTH: f32 = 260.0;
const EDGE: f32 = 12.0;
const FOOTER: f32 = 26.0;

impl Card {
    /// `place` says which mistake this is, and of how many. `is_marked` says whether the text has an
    /// underline that shows which words are meant.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        generation: u64,
        index: usize,
        issue: Issue,
        by_key: bool,
        place: (usize, usize),
        is_marked: bool,
        caret: Option<usize>,
        window: HWND,
        theme: Theme,
    ) -> Self {
        let mut rows: Vec<Row> = Vec::new();
        let mut add = |action, label: &str| {
            rows.push(Row { action, label: label.to_owned(), area: Area::default() })
        };
        for fix in &issue.fixes {
            add(Action::Fix(fix.replacement.clone()), &fix.label);
        }
        if issue.kind == Kind::Spelling {
            add(Action::Learn, "Add to dictionary");
        }
        add(Action::Ignore, "Ignore");
        if !is_marked && place.1 > 1 {
            add(Action::Next, &format!("Next mistake ({} of {})", place.0, place.1));
        }
        let text = if is_marked {
            issue.message.clone()
        } else {
            format!("“{}”: {}", issue.text.trim(), issue.message)
        };
        Self {
            generation,
            index,
            issue,
            by_key,
            caret,
            rows,
            message: Area::default(),
            text,
            place,
            footer: Area::default(),
            // Enter takes the best one.
            hot: by_key.then_some(0),
            scale: 1.0,
            theme,
            surface: Surface::new(window),
        }
    }

    /// Lays the card out and shows it under `anchor`, or above when there is no room below.
    pub fn open(&mut self, window: HWND, anchor: RECT) {
        let below = POINT { x: anchor.left, y: anchor.bottom };
        self.scale = system::scale_at(below);
        let px = |v: f32| (v * self.scale).round() as i32;

        let room = WIDTH - 2.0 * EDGE;
        self.message = Area::new(EDGE, EDGE, room, draw::height(&self.text, 12.0, room));
        let mut y = self.message.y + self.message.h + 8.0;
        let mut previous_was_fix = false;
        for row in &mut self.rows {
            let is_fix = matches!(row.action, Action::Fix(_));
            if previous_was_fix && !is_fix {
                y += 9.0;
            }
            row.area = Area::new(4.0, y, WIDTH - 8.0, if is_fix { 32.0 } else { 28.0 });
            y += row.area.h;
            previous_was_fix = is_fix;
        }
        if self.by_key {
            self.footer = Area::new(EDGE, y + 5.0, room, FOOTER - 5.0);
            y += FOOTER;
        }
        let (width, height) = (px(WIDTH), px(y + 4.0));

        let screen = system::work_area(below);
        let gap = px(6.0);
        let left = anchor.left.min(screen.right - width).max(screen.left);
        let top = if below.y + gap + height <= screen.bottom {
            below.y + gap
        } else {
            (anchor.top - gap - height).max(screen.top)
        };
        draw::dress_panel(window);
        let show = || unsafe {
            let flags = SWP_NOACTIVATE | SWP_SHOWWINDOW;
            let _ = SetWindowPos(window, Some(HWND_TOPMOST), left, top, width, height, flags);
        };
        draw::show_painted(window, show, || self.paint());
    }

    pub fn action(&self, row: usize) -> Option<Action> {
        self.rows.get(row).map(|r| r.action.clone())
    }

    pub fn row_count(&self) -> usize {
        self.rows.len()
    }

    pub fn row_at(&self, x: i32, y: i32) -> Option<usize> {
        let (x, y) = (x as f32 / self.scale, y as f32 / self.scale);
        self.rows.iter().position(|r| r.area.contains(x, y))
    }

    /// Goes to the row above or below with the keyboard.
    pub fn step(&mut self, down: bool) {
        let count = self.rows.len();
        let now = self.hot.unwrap_or(0);
        self.hot = Some((now + if down { 1 } else { count - 1 }) % count);
        self.paint();
    }

    pub fn hot(&self) -> Option<usize> {
        self.hot
    }

    pub fn set_hot(&mut self, window: HWND, row: Option<usize>) {
        // With the keyboard, one of them always is.
        let row = if self.by_key { row.or(self.hot) } else { row };
        if row != self.hot {
            self.hot = row;
            self.paint();
        }
        if row.is_some() {
            system::tell_when_mouse_leaves(window);
        }
    }

    pub fn paint(&self) {
        let theme = &self.theme;
        self.surface.draw(self.scale, |p, w, h| {
            p.panel(theme, w, h);
            // The color of the underline that this is about.
            let [r, g, b] = overlay::color(self.issue.kind).map(|part| part as f32 / 255.0);
            let message = self.message;
            let mark = Area::new(4.0, message.y + 1.0, 3.0, message.h - 2.0);
            p.fill(mark, 1.5, Rgba(r, g, b, 1.0));
            p.text_wrapped(&self.text, message, 12.0, theme.faint);
            let mut previous_was_fix = false;
            for (i, row) in self.rows.iter().enumerate() {
                let is_fix = matches!(row.action, Action::Fix(_));
                if previous_was_fix && !is_fix {
                    p.fill(
                        Area::new(EDGE, row.area.y - 5.0, w - 2.0 * EDGE, 1.0),
                        0.0,
                        theme.border,
                    );
                }
                previous_was_fix = is_fix;
                if self.hot == Some(i) {
                    p.fill(row.area, 5.0, theme.hover);
                }
                let mut text = row.area.inset(EDGE - 4.0, 0.0);
                if self.by_key && i < 9 {
                    p.text(&(i + 1).to_string(), text, 12.0, 400, theme.faint);
                    text = Area::new(text.x + 18.0, text.y, text.w - 18.0, text.h);
                }
                if is_fix {
                    p.text(&row.label, text, 15.0, 600, theme.text);
                } else {
                    p.text(&row.label, text, 13.0, 400, theme.faint);
                }
            }
            if self.by_key {
                let line = Area { y: self.footer.y - 1.0, h: 1.0, ..self.footer };
                p.fill(line, 0.0, theme.border);
                p.text("Enter applies, Esc closes", self.footer, 11.0, 400, theme.faint);
                let (this, all) = self.place;
                p.text_right(&format!("{this} of {all}"), self.footer, 11.0, theme.faint);
            }
        });
    }
}

pub fn contains(rect: &RECT, p: POINT) -> bool {
    p.x >= rect.left && p.x < rect.right && p.y >= rect.top && p.y < rect.bottom
}
