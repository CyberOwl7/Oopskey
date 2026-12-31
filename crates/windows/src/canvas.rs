//! A see-through picture that can be shown on top of other windows.

use windows::Win32::Foundation::{COLORREF, HWND, POINT, SIZE};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::WindowsAndMessaging::{ULW_ALPHA, UpdateLayeredWindow};

pub type Color = [u8; 3];

pub struct Canvas {
    pub width: i32,
    pub height: i32,
    /// Blue, green, red and alpha, with the colors already multiplied by alpha.
    pixels: Vec<[u8; 4]>,
}

impl Canvas {
    pub fn new(width: i32, height: i32) -> Self {
        Self { width, height, pixels: vec![[0; 4]; (width * height) as usize] }
    }

    /// Colors a pixel. `cover` runs from 0, untouched, to 1, solid.
    pub fn blend(&mut self, x: i32, y: i32, [r, g, b]: Color, cover: f32) {
        if x < 0 || y < 0 || x >= self.width || y >= self.height || cover <= 0.0 {
            return;
        }
        let cover = cover.min(1.0);
        let pixel = &mut self.pixels[(y * self.width + x) as usize];
        for (old, new) in pixel.iter_mut().zip([b, g, r, 255]) {
            *old = (new as f32 * cover + *old as f32 * (1.0 - cover)).round() as u8;
        }
    }

    /// Shows the picture in a layered window, with its top left corner at `at`.
    pub fn show_in(&self, window: HWND, at: POINT) {
        unsafe {
            let screen = GetDC(None);
            let memory = CreateCompatibleDC(Some(screen));
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: self.width,
                    biHeight: -self.height,
                    biPlanes: 1,
                    biBitCount: 32,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits = std::ptr::null_mut();
            if let Ok(bitmap) = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0) {
                let bytes = self.pixels.as_ptr() as *const u8;
                std::ptr::copy_nonoverlapping(bytes, bits as *mut u8, self.pixels.len() * 4);
                let old = SelectObject(memory, bitmap.into());
                let size = SIZE { cx: self.width, cy: self.height };
                let blend = BLENDFUNCTION {
                    BlendOp: AC_SRC_OVER as u8,
                    SourceConstantAlpha: 255,
                    AlphaFormat: AC_SRC_ALPHA as u8,
                    ..Default::default()
                };
                let _ = UpdateLayeredWindow(
                    window,
                    Some(screen),
                    Some(&at),
                    Some(&size),
                    Some(memory),
                    Some(&POINT::default()),
                    COLORREF(0),
                    Some(&blend),
                    ULW_ALPHA,
                );
                SelectObject(memory, old);
                let _ = DeleteObject(bitmap.into());
            }
            let _ = DeleteDC(memory);
            ReleaseDC(None, screen);
        }
    }
}
