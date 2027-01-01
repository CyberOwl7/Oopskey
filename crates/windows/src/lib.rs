//! The Windows side of Oopskey: reads the focused text field, marks mistakes and applies fixes.
#![cfg(windows)]

pub mod app;
mod beckon;
mod canvas;
mod keys;
mod overlay;
mod popup;
pub mod reader;
mod system;
mod watcher;
