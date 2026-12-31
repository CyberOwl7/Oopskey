//! The underlines. They sit in a window of their own that lets every click through.

use oopskey_core::Kind;
use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::canvas::{Canvas, Color};
use crate::system;
use crate::watcher::View;

pub const SPELLING: Color = [229, 72, 77];
pub const GRAMMAR: Color = [59, 130, 246];

pub fn color(kind: Kind) -> Color {
    match kind {
        Kind::Spelling => SPELLING,
        Kind::Grammar => GRAMMAR,
    }
}

pub struct Overlay {
    pub window: HWND,
}

impl Overlay {
    pub fn draw(&self, view: &View) {
        let badge = badge(view);
        let lines = view.marks.iter().flat_map(|m| m.rects.iter().map(move |r| (r, m.issue.kind)));
        let all: Vec<RECT> = lines.clone().map(|(r, _)| *r).chain(badge).collect();
        let Some(area) = all.into_iter().reduce(union) else {
            unsafe {
                let _ = ShowWindow(self.window, SW_HIDE);
            }
            return;
        };
        let origin = POINT { x: area.left, y: area.top };
        let scale = system::scale_at(origin);
        // Room below the text for the line itself.
        let extra = (4.0 * scale).ceil() as i32;
        let mut canvas = Canvas::new(area.right - area.left, area.bottom - area.top + extra);
        for (rect, kind) in lines {
            underline(&mut canvas, rect, origin, kind, scale);
        }
        if let Some(badge) = badge {
            dots(&mut canvas, badge, origin, scale);
        }
        canvas.show_in(self.window, origin);
        unsafe {
            let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW;
            let _ = SetWindowPos(self.window, Some(HWND_TOPMOST), 0, 0, 0, 0, flags);
        }
    }
}

/// Fields that can't say where their words are get one badge in the corner instead.
pub fn badge(view: &View) -> Option<RECT> {
    if view.knows_positions || view.marks.is_empty() {
        return None;
    }
    let corner = POINT { x: view.bounds.right, y: view.bounds.bottom };
    let size = (18.0 * system::scale_at(corner)) as i32;
    let (right, bottom) = (corner.x - size / 4, corner.y - size / 4);
    Some(RECT { left: right - size, top: bottom - size, right, bottom })
}

/// Spelling gets a wave and grammar a straight line, so color is not the only difference.
fn underline(canvas: &mut Canvas, rect: &RECT, origin: POINT, kind: Kind, scale: f32) {
    let middle = (rect.bottom - origin.y) as f32;
    let half = 0.75 * scale;
    let (wave, step) = (1.4 * scale, 4.0 * scale);
    for x in rect.left..rect.right {
        let line = match kind {
            Kind::Spelling => {
                let turn = (x - rect.left) as f32 / step;
                middle + wave * (turn * std::f32::consts::TAU / 2.0).sin()
            }
            Kind::Grammar => middle,
        };
        for y in (line - half - 1.0) as i32..=(line + half + 1.0) as i32 {
            let cover = half + 0.5 - (y as f32 + 0.5 - line).abs();
            canvas.blend(x - origin.x, y, color(kind), cover);
        }
    }
}

/// A red disc with an exclamation mark.
fn dots(canvas: &mut Canvas, badge: RECT, origin: POINT, scale: f32) {
    let radius = (badge.right - badge.left) as f32 / 2.0;
    let (cx, cy) =
        ((badge.left - origin.x) as f32 + radius, (badge.top - origin.y) as f32 + radius);
    for y in badge.top - origin.y..badge.bottom - origin.y {
        for x in badge.left - origin.x..badge.right - origin.x {
            let (dx, dy) = (x as f32 + 0.5 - cx, y as f32 + 0.5 - cy);
            canvas.blend(x, y, SPELLING, radius + 0.5 - dx.hypot(dy));
            let in_bar = dy > -radius * 0.55 && dy < radius * 0.15;
            let in_dot = dy > radius * 0.32 && dy < radius * 0.58;
            if in_bar || in_dot {
                canvas.blend(x, y, [255; 3], scale + 0.5 - dx.abs());
            }
        }
    }
}

fn union(a: RECT, b: RECT) -> RECT {
    RECT {
        left: a.left.min(b.left),
        top: a.top.min(b.top),
        right: a.right.max(b.right),
        bottom: a.bottom.max(b.bottom),
    }
}
