//! Keys, clipboard, mouse and drawing of a text box. The editing itself is in `textfield`.

use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL};
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::Memory::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

use crate::draw::{self, Area, Painter, Theme};
use crate::system::is_held;
use crate::textfield::{TextField, View};

const SIZE: f32 = 13.0;
/// The clipboard's name for text, which the crate keeps in an unrelated module.
const CF_UNICODETEXT: u32 = 13;

/// Handles an editing key. False for a key that means nothing to a text box.
pub fn key(field: &mut TextField, key: VIRTUAL_KEY) -> bool {
    let (ctrl, shift) = (is_held(VK_CONTROL), is_held(VK_SHIFT));
    if is_held(VK_MENU) {
        return false;
    }
    match key {
        VK_A if ctrl => field.select_all(),
        VK_C | VK_INSERT if ctrl => copy(field),
        VK_X if ctrl => cut(field),
        VK_DELETE if shift => cut(field),
        VK_V if ctrl => paste(field),
        VK_INSERT if shift => paste(field),
        VK_Z if ctrl && !shift => _ = field.undo(),
        VK_Y | VK_Z if ctrl => _ = field.redo(),
        VK_BACK => _ = field.backspace(ctrl),
        VK_DELETE => _ = field.delete(ctrl),
        VK_LEFT => field.left(ctrl, shift),
        VK_RIGHT => field.right(ctrl, shift),
        VK_HOME => field.home(shift),
        VK_END => field.end(shift),
        _ => return false,
    }
    true
}

fn cut(field: &mut TextField) {
    copy(field);
    field.delete_selection();
}

fn copy(field: &TextField) {
    if !field.has_selection() {
        return;
    }
    let text: Vec<u16> = field.selected_text().encode_utf16().chain([0]).collect();
    unsafe {
        if OpenClipboard(None).is_err() {
            return;
        }
        let _ = EmptyClipboard();
        if let Ok(memory) = GlobalAlloc(GMEM_MOVEABLE, text.len() * 2) {
            let place = GlobalLock(memory) as *mut u16;
            if !place.is_null() {
                std::ptr::copy_nonoverlapping(text.as_ptr(), place, text.len());
                let _ = GlobalUnlock(memory);
            }
            // The clipboard owns the memory from here on, unless it refuses.
            if SetClipboardData(CF_UNICODETEXT, Some(HANDLE(memory.0))).is_err() {
                let _ = GlobalFree(Some(memory));
            }
        }
        let _ = CloseClipboard();
    }
}

fn paste(field: &mut TextField) {
    unsafe {
        if OpenClipboard(None).is_err() {
            return;
        }
        if let Ok(data) = GetClipboardData(CF_UNICODETEXT) {
            let memory = HGLOBAL(data.0);
            let text = GlobalLock(memory) as *const u16;
            if !text.is_null() {
                let most = GlobalSize(memory) / 2;
                let text = std::slice::from_raw_parts(text, most);
                let length = text.iter().position(|&unit| unit == 0).unwrap_or(most);
                field.insert(&String::from_utf16_lossy(&text[..length]));
                let _ = GlobalUnlock(memory);
            }
        }
        let _ = CloseClipboard();
    }
}

/// Puts the caret where the mouse is, or selects up to there.
pub fn point(field: &mut TextField, x: f32, extend: bool) {
    let view = field.view.get();
    let target = x - view.x + view.scroll;
    let text = field.as_str();
    let (mut place, mut before) = (text.len(), 0.0);
    for (i, c) in text.char_indices() {
        let after = draw::measure(&text[..i + c.len_utf8()], SIZE, 400);
        if target < (before + after) / 2.0 {
            place = i;
            break;
        }
        before = after;
    }
    field.move_to(place, extend);
}

pub fn draw(p: &Painter, field: &TextField, area: Area, theme: &Theme, has_focus: bool) {
    p.fill(area, 5.0, theme.field);
    if has_focus {
        p.frame(area, 5.0, theme.accent, 2.0);
    }
    let area = area.inset(10.0, 0.0);
    let text = field.as_str();
    let to = |i: usize| draw::measure(&text[..i], SIZE, 400);
    let (caret, all, room) = (to(field.caret()), to(text.len()), area.w - 2.0);
    let scroll = field.view.get().scroll.clamp((caret - room).max(0.0), caret);
    let scroll = scroll.min((all - room).max(0.0));
    field.view.set(View { x: area.x, scroll });
    let (x, line) = (area.x - scroll, area.inset(0.0, (area.h - 19.0) / 2.0));
    p.clip(area.inset(-2.0, 0.0), || {
        if field.has_selection() {
            let (from, until) = field.selection();
            let marked = Area::new(x + to(from), line.y, to(until) - to(from), line.h);
            p.fill(marked, 2.0, theme.accent.fade(0.45));
        }
        p.text(text, Area::new(x, area.y, all + 20.0, area.h), SIZE, 400, theme.text);
        if has_focus {
            p.fill(Area::new(x + caret, line.y, 1.5, line.h), 0.0, theme.text);
        }
    });
}
