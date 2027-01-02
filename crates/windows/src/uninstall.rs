//! Leaves Windows as it was before Oopskey, for the uninstaller, which then deletes the program.

use std::time::Duration;

use oopskey_core::Store;
use windows::Win32::Foundation::{CloseHandle, LPARAM, WPARAM};
use windows::Win32::System::Threading::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

use crate::{built_in, system};

pub const ARGUMENT: &str = "--uninstall";
/// How long the Oopskey that runs may take to quit.
const PATIENCE: Duration = Duration::from_secs(10);

/// Ends the Oopskey that runs and undoes what it changed in Windows and in other programs. Prints the
/// programs that have to close before that is possible. Gives 0 if nothing is left to do.
pub fn run() -> i32 {
    if !quit() {
        return 1;
    }
    system::set_starts_with_windows(false);
    system::forbid_crash_reports(false);
    let left = built_in::restore(&Store::new(system::data_folder()));
    for program in &left.open {
        println!("{program}");
    }
    if left.open.is_empty() { 0 } else { 2 }
}

/// Asks the Oopskey that runs to quit. True once none does.
fn quit() -> bool {
    unsafe {
        let Ok(main) = FindWindowW(w!("OopskeyMain"), None) else { return true };
        let mut id = 0;
        GetWindowThreadProcessId(main, Some(&mut id));
        let Ok(process) = OpenProcess(PROCESS_SYNCHRONIZE, false, id) else { return false };
        let _ = PostMessageW(Some(main), WM_CLOSE, WPARAM(0), LPARAM(0));
        let result = WaitForSingleObject(process, PATIENCE.as_millis() as u32);
        let _ = CloseHandle(process);
        result.0 == 0
    }
}
