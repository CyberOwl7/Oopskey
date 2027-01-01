//! How Oopskey's windows look: the colors, sizes and drawing that its menu, card and settings
//! share. They follow Beckon, so that both look like one family.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use oopskey_core::Look;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, HSTRING, Result, w};
use windows_numerics::Vector2;

use crate::system;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rgba(pub f32, pub f32, pub f32, pub f32);

impl Rgba {
    pub fn hex(rgb: u32, alpha: f32) -> Self {
        let part = |shift: u32| ((rgb >> shift) & 0xFF) as u8 as f32 / 255.0;
        Self(part(16), part(8), part(0), alpha)
    }

    pub fn fade(self, by: f32) -> Self {
        Self(self.0, self.1, self.2, self.3 * by)
    }

    fn d2d(self) -> D2D1_COLOR_F {
        D2D1_COLOR_F { r: self.0, g: self.1, b: self.2, a: self.3 }
    }
}

/// A rectangle in units of 1/96 inch, like every size here.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Area {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Area {
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }

    pub fn inset(&self, dx: f32, dy: f32) -> Self {
        Self::new(self.x + dx, self.y + dy, self.w - 2.0 * dx, self.h - 2.0 * dy)
    }

    fn d2d(&self) -> D2D_RECT_F {
        D2D_RECT_F { left: self.x, top: self.y, right: self.x + self.w, bottom: self.y + self.h }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Theme {
    pub dark: bool,
    /// Behind the settings.
    pub back: Rgba,
    /// Menus and cards on top of other windows.
    pub panel: Rgba,
    /// A row of the settings.
    pub row: Rgba,
    /// Buttons and text boxes.
    pub field: Rgba,
    pub border: Rgba,
    pub text: Rgba,
    pub faint: Rgba,
    pub hover: Rgba,
    pub accent: Rgba,
    pub on_accent: Rgba,
}

impl Theme {
    pub fn current(look: Look) -> Self {
        let dark = match look {
            Look::Dark => true,
            Look::Light => false,
            Look::System => system::is_dark(),
        };
        let accent = Rgba::hex(system::accent_color().unwrap_or(0x4CC2FF), 1.0);
        let brightness = 0.299 * accent.0 + 0.587 * accent.1 + 0.114 * accent.2;
        let on_accent = Rgba::hex(if brightness > 0.5 { 0x000000 } else { 0xFFFFFF }, 1.0);
        let (ink, shade) = if dark { (0xFFFFFF, 1.0) } else { (0x000000, 0.75) };
        let gray =
            |on_dark: u32, on_light: u32| Rgba::hex(if dark { on_dark } else { on_light }, 1.0);
        Self {
            dark,
            back: gray(0x202020, 0xF3F3F3),
            panel: gray(0x222222, 0xF7F7F7),
            row: gray(0x2B2B2B, 0xFFFFFF),
            field: Rgba::hex(ink, if dark { 0.08 } else { 0.05 }),
            border: Rgba::hex(ink, if dark { 0.14 } else { 0.12 }),
            text: Rgba::hex(ink, if dark { 0.95 } else { 0.90 }),
            faint: Rgba::hex(ink, if dark { 0.65 } else { 0.60 }),
            hover: Rgba::hex(ink, 0.08 * shade),
            accent,
            on_accent,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Style {
    Left,
    Center,
    Right,
    /// Several lines from the top.
    Wrapped,
    Icon,
}

struct Tools {
    d2d: ID2D1Factory,
    write: IDWriteFactory,
    text_font: HSTRING,
    icon_font: HSTRING,
    formats: RefCell<HashMap<(u32, u32, Style), IDWriteTextFormat>>,
}

thread_local! {
    static TOOLS: RefCell<Option<Rc<Tools>>> = const { RefCell::new(None) };
    /// Whether Windows rounds the corners of windows, which began with Windows 11.
    static ROUND: Cell<bool> = const { Cell::new(false) };
}

fn tools() -> Result<Rc<Tools>> {
    TOOLS.with(|tools| {
        if let Some(tools) = tools.borrow().as_ref() {
            return Ok(tools.clone());
        }
        let made = Rc::new(Tools::new()?);
        *tools.borrow_mut() = Some(made.clone());
        Ok(made)
    })
}

impl Tools {
    fn new() -> Result<Self> {
        unsafe {
            let write: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let mut fonts = None;
            write.GetSystemFontCollection(&mut fonts, false)?;
            let first_of = |names: [&str; 2]| {
                let is_there = |name: &str| {
                    let (mut index, mut found) = (0, BOOL(0));
                    let name = HSTRING::from(name);
                    fonts.as_ref().is_some_and(|fonts| {
                        fonts.FindFamilyName(&name, &mut index, &mut found).is_ok()
                            && found.as_bool()
                    })
                };
                HSTRING::from(if is_there(names[0]) { names[0] } else { names[1] })
            };
            Ok(Self {
                d2d: D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?,
                text_font: first_of(["Segoe UI Variable Text", "Segoe UI"]),
                icon_font: first_of(["Segoe Fluent Icons", "Segoe MDL2 Assets"]),
                write,
                formats: RefCell::default(),
            })
        }
    }

    fn format(&self, size: f32, weight: u32, style: Style) -> Result<IDWriteTextFormat> {
        let key = ((size * 10.0) as u32, weight, style);
        if let Some(format) = self.formats.borrow().get(&key) {
            return Ok(format.clone());
        }
        let font = if style == Style::Icon { &self.icon_font } else { &self.text_font };
        let format = unsafe {
            let format = self.write.CreateTextFormat(
                font,
                None,
                DWRITE_FONT_WEIGHT(weight as i32),
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size,
                w!(""),
            )?;
            format.SetTextAlignment(match style {
                Style::Left | Style::Wrapped => DWRITE_TEXT_ALIGNMENT_LEADING,
                Style::Right => DWRITE_TEXT_ALIGNMENT_TRAILING,
                Style::Center | Style::Icon => DWRITE_TEXT_ALIGNMENT_CENTER,
            })?;
            if style != Style::Wrapped {
                format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
                format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
                let trimming = DWRITE_TRIMMING {
                    granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                    ..Default::default()
                };
                let dots = self.write.CreateEllipsisTrimmingSign(&format)?;
                format.SetTrimming(&trimming, &dots)?;
            }
            format
        };
        self.formats.borrow_mut().insert(key, format.clone());
        Ok(format)
    }

    fn size(&self, text: &str, format: &IDWriteTextFormat, width: f32) -> Result<(f32, f32)> {
        let text: Vec<u16> = text.encode_utf16().collect();
        let mut size = DWRITE_TEXT_METRICS::default();
        unsafe {
            self.write.CreateTextLayout(&text, format, width, 10_000.0)?.GetMetrics(&mut size)?;
        }
        Ok((size.widthIncludingTrailingWhitespace, size.height))
    }
}

/// How wide a line of text is.
pub fn measure(text: &str, size: f32, weight: u32) -> f32 {
    let measured = tools()
        .and_then(|tools| tools.size(text, &tools.format(size, weight, Style::Left)?, 10_000.0));
    measured.map_or(text.chars().count() as f32 * size * 0.55, |(width, _)| width)
}

/// How high text is when it is broken into lines of `width`.
pub fn height(text: &str, size: f32, width: f32) -> f32 {
    let measured = tools()
        .and_then(|tools| tools.size(text, &tools.format(size, 400, Style::Wrapped)?, width));
    measured.map_or(size * 1.4, |(_, height)| height.ceil())
}

/// Draws in one window.
pub struct Surface {
    window: HWND,
    target: RefCell<Option<ID2D1HwndRenderTarget>>,
}

impl Surface {
    pub fn new(window: HWND) -> Self {
        Self { window, target: RefCell::new(None) }
    }

    /// Fills the whole window. `draw` gets its width and height.
    pub fn draw(&self, scale: f32, draw: impl FnOnce(&Painter, f32, f32)) {
        let mut target = self.target.borrow_mut();
        if self.try_draw(&mut target, scale, draw).is_err() {
            // The graphics card may have been reset. The next paint starts afresh.
            *target = None;
        }
    }

    fn try_draw(
        &self,
        kept: &mut Option<ID2D1HwndRenderTarget>,
        scale: f32,
        draw: impl FnOnce(&Painter, f32, f32),
    ) -> Result<()> {
        unsafe {
            let tools = tools()?;
            let mut area = RECT::default();
            GetClientRect(self.window, &mut area)?;
            let size = D2D_SIZE_U { width: area.right as u32, height: area.bottom as u32 };
            if size.width == 0 || size.height == 0 {
                return Ok(());
            }
            let target = match kept {
                Some(target) => {
                    if target.GetPixelSize() != size {
                        target.Resize(&size)?;
                    }
                    target
                }
                None => kept.insert(tools.d2d.CreateHwndRenderTarget(
                    &D2D1_RENDER_TARGET_PROPERTIES::default(),
                    &D2D1_HWND_RENDER_TARGET_PROPERTIES {
                        hwnd: self.window,
                        pixelSize: size,
                        presentOptions: D2D1_PRESENT_OPTIONS_NONE,
                    },
                )?),
            };
            target.SetDpi(96.0 * scale, 96.0 * scale);
            target.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let brush = target.CreateSolidColorBrush(&Rgba::hex(0, 1.0).d2d(), None)?;
            target.BeginDraw();
            let painter = Painter { target, tools: &tools, brush };
            draw(&painter, size.width as f32 / scale, size.height as f32 / scale);
            target.EndDraw(None, None)
        }
    }
}

pub struct Painter<'a> {
    target: &'a ID2D1HwndRenderTarget,
    tools: &'a Tools,
    brush: ID2D1SolidColorBrush,
}

impl Painter<'_> {
    fn ink(&self, color: Rgba) -> &ID2D1SolidColorBrush {
        unsafe { self.brush.SetColor(&color.d2d()) };
        &self.brush
    }

    pub fn clear(&self, color: Rgba) {
        unsafe { self.target.Clear(Some(&color.d2d())) };
    }

    /// The background and outline of a window that lies on top of others.
    pub fn panel(&self, theme: &Theme, w: f32, h: f32) {
        self.clear(theme.panel);
        let radius = if ROUND.get() { 8.0 } else { 0.0 };
        self.frame(Area::new(0.0, 0.0, w, h), radius, theme.border, 1.0);
    }

    pub fn fill(&self, area: Area, radius: f32, color: Rgba) {
        let rounded = D2D1_ROUNDED_RECT { rect: area.d2d(), radiusX: radius, radiusY: radius };
        unsafe { self.target.FillRoundedRectangle(&rounded, self.ink(color)) };
    }

    pub fn frame(&self, area: Area, radius: f32, color: Rgba, width: f32) {
        let rect = area.inset(width / 2.0, width / 2.0).d2d();
        let rounded = D2D1_ROUNDED_RECT { rect, radiusX: radius, radiusY: radius };
        unsafe { self.target.DrawRoundedRectangle(&rounded, self.ink(color), width, None) };
    }

    pub fn disc(&self, x: f32, y: f32, radius: f32, color: Rgba) {
        let point = Vector2 { x, y };
        let ellipse = D2D1_ELLIPSE { point, radiusX: radius, radiusY: radius };
        unsafe { self.target.FillEllipse(&ellipse, self.ink(color)) };
    }

    fn write(&self, text: &str, area: Area, size: f32, weight: u32, style: Style, color: Rgba) {
        let Ok(format) = self.tools.format(size, weight, style) else {
            return;
        };
        let text: Vec<u16> = text.encode_utf16().collect();
        let (options, mode) = (D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
        unsafe {
            self.target.DrawText(&text, &format, &area.d2d(), self.ink(color), options, mode);
        }
    }

    /// A line of text in the middle of the area's height, shortened when it does not fit.
    pub fn text(&self, text: &str, area: Area, size: f32, weight: u32, color: Rgba) {
        self.write(text, area, size, weight, Style::Left, color);
    }

    pub fn text_center(&self, text: &str, area: Area, size: f32, weight: u32, color: Rgba) {
        self.write(text, area, size, weight, Style::Center, color);
    }

    pub fn text_right(&self, text: &str, area: Area, size: f32, color: Rgba) {
        self.write(text, area, size, 400, Style::Right, color);
    }

    pub fn text_wrapped(&self, text: &str, area: Area, size: f32, color: Rgba) {
        self.write(text, area, size, 400, Style::Wrapped, color);
    }

    /// A character of Windows' icon font.
    pub fn icon(&self, icon: char, area: Area, size: f32, color: Rgba) {
        self.write(icon.encode_utf8(&mut [0; 4]), area, size, 400, Style::Icon, color);
    }

    pub fn switch(&self, area: Area, on: bool, hot: bool, theme: &Theme) {
        let (radius, grow) = (area.h / 2.0, if hot { 1.0 } else { 0.0 });
        if on {
            self.fill(area, radius, theme.accent);
            let x = area.x + area.w - radius;
            self.disc(x, area.y + radius, 6.0 + grow, theme.on_accent);
        } else {
            self.frame(area, radius, theme.faint, 1.0);
            self.disc(area.x + radius, area.y + radius, 5.0 + grow, theme.faint);
        }
    }

    /// Nothing is drawn outside of `area` until `draw` is done.
    pub fn clip(&self, area: Area, draw: impl FnOnce()) {
        unsafe {
            self.target.PushAxisAlignedClip(&area.d2d(), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            draw();
            self.target.PopAxisAlignedClip();
        }
    }
}

fn set<T>(window: HWND, what: DWMWINDOWATTRIBUTE, value: T) -> Result<()> {
    let value = &raw const value;
    unsafe { DwmSetWindowAttribute(window, what, value.cast(), size_of::<T>() as u32) }
}

/// Rounds the corners of a menu or card. Its outline is drawn by `Painter::panel`.
pub fn dress_panel(window: HWND) {
    ROUND.set(set(window, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND).is_ok());
    let _ = set(window, DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE);
}

/// Makes the frame that Windows draws around a window dark or light.
pub fn dress_frame(window: HWND, theme: &Theme) {
    let _ = set(window, DWMWA_USE_IMMERSIVE_DARK_MODE, BOOL::from(theme.dark));
}

/// Shows a window only once it is painted. Windows would show it white until then.
pub fn show_painted(window: HWND, show: impl FnOnce(), paint: impl FnOnce()) {
    let _ = set(window, DWMWA_CLOAK, BOOL::from(true));
    show();
    paint();
    let _ = set(window, DWMWA_CLOAK, BOOL::from(false));
}
