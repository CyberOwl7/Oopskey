//! Checks German and English text. It has no platform code and no network code.

mod checker;
mod engine;
mod phrases;
mod rules;
mod settings;

pub use checker::{Checker, Fix, Issue, Kind};
pub use engine::Layout;
pub use settings::{Settings, Store};
