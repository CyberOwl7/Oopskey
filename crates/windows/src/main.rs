#![windows_subsystem = "windows"]

#[cfg(windows)]
fn main() {
    if std::env::args().nth(1).as_deref() == Some(oopskey::uninstall::ARGUMENT) {
        std::process::exit(oopskey::uninstall::run());
    }
    if let Err(error) = oopskey::app::run() {
        oopskey::app::show_error(&error.to_string());
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("Oopskey runs on Windows only for now.");
}
