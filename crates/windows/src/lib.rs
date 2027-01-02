//! The Windows side of Oopskey: reads the focused text field, marks mistakes and applies fixes.
#![cfg(windows)]

pub mod app;
mod beckon;
mod built_in;
mod canvas;
mod dialog;
mod draw;
mod hold;
mod keys;
mod menu;
mod names;
mod overlay;
mod popup;
pub mod reader;
mod settings;
mod system;
mod textbox;
mod textfield;
mod watcher;
