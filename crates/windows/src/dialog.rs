//! A message that has to be confirmed. It works on any thread and without the rest of the app.

use std::cell::RefCell;

use oopskey_core::Look;
use windows::Win32::Foundation::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{Result, w};

use crate::draw::{self, Area, Surface, Theme};
use crate::system;

const WIDTH: f32 = 420.0;
const EDGE: f32 = 24.0;
const TEXT: f32 = 13.5;

struct Dialog {
    surface: Surface,
    theme: Theme,
    title: String,
    text: String,
    scale: f32,
    text_height: f32,
}

thread_local! {
    static DIALOG: RefCell<Option<Dialog>> = const { RefCell::new(None) };
}

/// Shows the message and waits until the person closes it.
pub fn show(title: &str, text: &str, look: Look) -> Result<()> {
    unsafe {
        let instance: HINSTANCE = GetModuleHandleW(None)?.into();
        let class = w!("OopskeyDialog");
        RegisterClassW(&WNDCLASSW {
            style: CS_DROPSHADOW,
            lpfnWndProc: Some(proc),
            hInstance: instance,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: class,
            ..Default::default()
        });
        let mut mouse = POINT::default();
        let _ = GetCursorPos(&mut mouse);
        let (screen, scale) = (system::work_area(mouse), system::scale_at(mouse));
        let text_height = draw::height(text, TEXT, WIDTH - 2.0 * EDGE);
        let px = |v: f32| (v * scale).round() as i32;
        let (width, height) = (px(WIDTH), px(text_height + 132.0));
        let x = (screen.left + screen.right - width) / 2;
        let y = (screen.top + screen.bottom - height) / 2;
        let (style, name) = (WS_EX_TOPMOST, w!("Oopskey"));
        let window = CreateWindowExW(
            style,
            class,
            name,
            WS_POPUP,
            x,
            y,
            width,
            height,
            None,
            None,
            Some(instance),
            None,
        )?;
        let (surface, theme) = (Surface::new(window), Theme::current(look));
        let (title, text) = (title.to_owned(), text.to_owned());
        DIALOG.set(Some(Dialog { surface, theme, title, text, scale, text_height }));
        draw::dress_panel(window);
        let show = || {
            let _ = ShowWindow(window, SW_SHOW);
            let _ = SetForegroundWindow(window);
        };
        draw::show_painted(window, show, paint);
        let mut message = MSG::default();
        while IsWindow(Some(window)).as_bool() && GetMessageW(&mut message, None, 0, 0).as_bool() {
            DispatchMessageW(&message);
        }
        DIALOG.set(None);
        Ok(())
    }
}

fn button(h: f32) -> Area {
    Area::new(WIDTH - EDGE - 96.0, h - EDGE - 32.0, 96.0, 32.0)
}

fn paint() {
    DIALOG.with_borrow(|dialog| {
        let Some(Dialog { surface, theme, title, text, scale, text_height }) = dialog else {
            return;
        };
        surface.draw(*scale, |p, w, h| {
            p.panel(theme, w, h);
            let line = Area::new(EDGE, 18.0, WIDTH - 2.0 * EDGE, 28.0);
            p.text(title, line, 16.0, 600, theme.text);
            p.text_wrapped(text, Area { y: 54.0, h: *text_height, ..line }, TEXT, theme.text);
            p.fill(button(h), 5.0, theme.accent);
            p.text_center("Close", button(h), 13.0, 400, theme.on_accent);
        });
    });
}

unsafe extern "system" fn proc(w: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let closes = match m {
        WM_PAINT => {
            paint();
            false
        }
        WM_KEYDOWN => [VK_RETURN, VK_ESCAPE, VK_SPACE].contains(&VIRTUAL_KEY(wp.0 as u16)),
        WM_LBUTTONUP => DIALOG.with_borrow(|dialog| {
            let (x, y) = (lp.0 as i16 as f32, (lp.0 >> 16) as i16 as f32);
            dialog
                .as_ref()
                .is_some_and(|d| button(d.text_height + 132.0).contains(x / d.scale, y / d.scale))
        }),
        _ => false,
    };
    unsafe {
        if closes {
            let _ = DestroyWindow(w);
            return LRESULT(0);
        }
        // This also tells Windows that the window is painted.
        DefWindowProcW(w, m, wp, lp)
    }
}
