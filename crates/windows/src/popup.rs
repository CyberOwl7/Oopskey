//! The card with suggestions. It never takes the focus away from the field.

use oopskey_core::{Issue, Kind};
use windows::Win32::Foundation::{COLORREF, HWND, POINT, RECT};
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

use crate::canvas::Color;
use crate::{overlay, system};

#[derive(Clone, Debug)]
pub enum Action {
    Fix(String),
    Learn,
    Ignore,
}

struct Row {
    action: Action,
    label: String,
    area: RECT,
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
    message: RECT,
    hot: Option<usize>,
    scale: f32,
    dark: bool,
}

struct Theme {
    back: Color,
    text: Color,
    faint: Color,
    hot: Color,
    frame: Color,
}

const LIGHT: Theme = Theme {
    back: [255; 3],
    text: [28, 28, 30],
    faint: [99, 99, 106],
    hot: [237, 240, 247],
    frame: [200, 200, 207],
};
const DARK: Theme = Theme {
    back: [39, 39, 43],
    text: [242, 242, 245],
    faint: [168, 168, 178],
    hot: [58, 59, 67],
    frame: [82, 82, 90],
};

const WIDTH: f32 = 260.0;
const EDGE: f32 = 12.0;

impl Card {
    pub fn new(
        generation: u64,
        index: usize,
        issue: Issue,
        by_key: bool,
        caret: Option<usize>,
    ) -> Self {
        let mut rows: Vec<Row> = Vec::new();
        let mut add = |action, label: &str| {
            rows.push(Row { action, label: label.to_owned(), area: RECT::default() })
        };
        for fix in &issue.fixes {
            add(Action::Fix(fix.replacement.clone()), &fix.label);
        }
        if issue.kind == Kind::Spelling {
            add(Action::Learn, "Add to dictionary");
        }
        add(Action::Ignore, "Ignore");
        Self {
            generation,
            index,
            issue,
            by_key,
            caret,
            rows,
            message: RECT::default(),
            hot: None,
            scale: 1.0,
            dark: system::uses_dark_theme(),
        }
    }

    /// Lays the card out and shows it under `anchor`, or above when there is no room below.
    pub fn open(&mut self, window: HWND, anchor: RECT) {
        let below = POINT { x: anchor.left, y: anchor.bottom };
        self.scale = system::scale_at(below);
        let px = |v: f32| (v * self.scale).round() as i32;
        let (width, edge) = (px(WIDTH), px(EDGE));

        let mut message = RECT { left: edge, top: edge, right: width - edge, bottom: 0 };
        unsafe {
            let dc = GetDC(Some(window));
            let font = font(self.scale, 12.0, false);
            let old = SelectObject(dc, font.into());
            let flags = DT_WORDBREAK | DT_NOPREFIX | DT_CALCRECT;
            DrawTextW(dc, &mut wide(&self.issue.message), &mut message, flags);
            SelectObject(dc, old);
            let _ = DeleteObject(font.into());
            ReleaseDC(Some(window), dc);
        }
        message.right = width - edge;
        let mut y = message.bottom + px(8.0);
        let mut previous_was_fix = false;
        for row in &mut self.rows {
            let is_fix = matches!(row.action, Action::Fix(_));
            if previous_was_fix && !is_fix {
                y += px(9.0);
            }
            let height = px(if is_fix { 32.0 } else { 28.0 });
            row.area = RECT { left: px(4.0), top: y, right: width - px(4.0), bottom: y + height };
            y += height;
            previous_was_fix = is_fix;
        }
        let height = y + px(4.0);
        self.message = message;

        let screen = system::work_area(below);
        let gap = px(6.0);
        let left = anchor.left.min(screen.right - width).max(screen.left);
        let top = if below.y + gap + height <= screen.bottom {
            below.y + gap
        } else {
            (anchor.top - gap - height).max(screen.top)
        };
        unsafe {
            let round = DWMWCP_ROUND;
            let _ = DwmSetWindowAttribute(
                window,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                &round as *const _ as *const _,
                size_of_val(&round) as u32,
            );
            let flags = SWP_NOACTIVATE | SWP_SHOWWINDOW;
            let _ = SetWindowPos(window, Some(HWND_TOPMOST), left, top, width, height, flags);
            let _ = InvalidateRect(Some(window), None, false);
        }
    }

    pub fn action(&self, row: usize) -> Option<Action> {
        self.rows.get(row).map(|r| r.action.clone())
    }

    pub fn row_count(&self) -> usize {
        self.rows.len()
    }

    pub fn row_at(&self, x: i32, y: i32) -> Option<usize> {
        self.rows.iter().position(|r| contains(&r.area, POINT { x, y }))
    }

    pub fn set_hot(&mut self, window: HWND, row: Option<usize>) {
        if row != self.hot {
            self.hot = row;
            unsafe {
                let _ = InvalidateRect(Some(window), None, false);
            }
        }
        if row.is_some() {
            let mut track = TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: window,
                dwHoverTime: 0,
            };
            unsafe {
                let _ = TrackMouseEvent(&mut track);
            }
        }
    }

    pub fn paint(&self, window: HWND) {
        let theme = if self.dark { DARK } else { LIGHT };
        let px = |v: f32| (v * self.scale).round() as i32;
        unsafe {
            let mut paint = PAINTSTRUCT::default();
            let target = BeginPaint(window, &mut paint);
            let mut area = RECT::default();
            let _ = GetClientRect(window, &mut area);
            // Draw off screen first, so the card doesn't flicker.
            let dc = CreateCompatibleDC(Some(target));
            let bitmap = CreateCompatibleBitmap(target, area.right, area.bottom);
            let old_bitmap = SelectObject(dc, bitmap.into());
            SetBkMode(dc, TRANSPARENT);
            fill(dc, area, theme.frame);
            let line = px(1.0).max(1);
            let inside =
                RECT { left: 0, top: line, right: area.right - line, bottom: area.bottom - line };
            fill(dc, inside, theme.back);
            let stripe = RECT { right: px(4.0), ..area };
            fill(dc, stripe, overlay::color(self.issue.kind));

            text(dc, &self.issue.message, self.message, theme.faint, self.scale, 12.0, false, true);
            for (i, row) in self.rows.iter().enumerate() {
                let is_fix = matches!(row.action, Action::Fix(_));
                if self.hot == Some(i) {
                    fill(dc, row.area, theme.hot);
                }
                let mut area = row.area;
                area.left = px(EDGE);
                area.right -= px(8.0);
                if self.by_key && i < 9 {
                    let number = (i + 1).to_string();
                    text(dc, &number, area, theme.faint, self.scale, 12.0, false, false);
                    area.left += px(18.0);
                }
                let (size, ink) = if is_fix { (15.0, theme.text) } else { (13.0, theme.faint) };
                text(dc, &row.label, area, ink, self.scale, size, is_fix, false);
            }
            let _ = BitBlt(target, 0, 0, area.right, area.bottom, Some(dc), 0, 0, SRCCOPY);
            SelectObject(dc, old_bitmap);
            let _ = DeleteObject(bitmap.into());
            let _ = DeleteDC(dc);
            let _ = EndPaint(window, &paint);
        }
    }
}

pub fn contains(rect: &RECT, p: POINT) -> bool {
    p.x >= rect.left && p.x < rect.right && p.y >= rect.top && p.y < rect.bottom
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

fn colorref([r, g, b]: Color) -> COLORREF {
    COLORREF(r as u32 | (g as u32) << 8 | (b as u32) << 16)
}

fn fill(dc: HDC, area: RECT, color: Color) {
    unsafe {
        let brush = CreateSolidBrush(colorref(color));
        FillRect(dc, &area, brush);
        let _ = DeleteObject(brush.into());
    }
}

#[allow(clippy::too_many_arguments)]
fn text(
    dc: HDC,
    text: &str,
    mut area: RECT,
    color: Color,
    scale: f32,
    size: f32,
    bold: bool,
    wrap: bool,
) {
    let flags = if wrap { DT_WORDBREAK } else { DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS };
    unsafe {
        let font = font(scale, size, bold);
        let old = SelectObject(dc, font.into());
        SetTextColor(dc, colorref(color));
        DrawTextW(dc, &mut wide(text), &mut area, flags | DT_NOPREFIX);
        SelectObject(dc, old);
        let _ = DeleteObject(font.into());
    }
}

fn font(scale: f32, size: f32, bold: bool) -> HFONT {
    unsafe {
        CreateFontW(
            -(size * scale).round() as i32,
            0,
            0,
            0,
            if bold { 600 } else { 400 },
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY,
            0,
            w!("Segoe UI"),
        )
    }
}
