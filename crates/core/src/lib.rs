//! Checks German and English text. It has no platform code and no network code.

mod autocorrect;
pub mod built_in;
mod checker;
mod engine;
mod near;
mod settings;
mod shortcut;

pub use autocorrect::{AutoCorrect, Correction, Made, with_plain_spaces};
pub use checker::{Checker, Fix, Issue, Kind};
pub use engine::Layout;
pub use settings::{Look, Settings, Store};
pub use shortcut::Shortcut;
