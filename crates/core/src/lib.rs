//! Oopskey's checking engine. It has no platform code and no network code.

mod checker;
mod settings;

pub use checker::{Checker, Fix, Issue, Kind};
pub use settings::{English, Settings, Store};
