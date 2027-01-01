//! Drives Oopskey's own windows the way a person does, and reads what that does to its files.
//! Needs a signed-in desktop. Run with `--test-threads=1`, because only one copy can run.
#![cfg(windows)]

use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

const WM_TRAY: u32 = WM_APP + 2;

fn wait_for<T>(what: &str, mut f: impl FnMut() -> Option<T>) -> T {
    let start = Instant::now();
    loop {
        if let Some(answer) = f() {
            return answer;
        }
        assert!(start.elapsed() < Duration::from_secs(20), "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

struct App {
    process: Child,
    data: PathBuf,
}

impl App {
    fn start(name: &str, settings: &str, words: &str) -> Self {
        let data = std::env::temp_dir().join(format!("oopskey-{name}-{}", std::process::id()));
        std::fs::create_dir_all(data.join("Oopskey")).unwrap();
        std::fs::write(data.join("Oopskey/settings.json"), settings).unwrap();
        std::fs::write(data.join("Oopskey/dictionary.txt"), words).unwrap();
        let process = Self::launch(&data);
        let app = Self { process, data };
        wait_for("the app", || unsafe { FindWindowW(w!("OopskeyMain"), None).ok() });
        app
    }

    fn launch(data: &Path) -> Child {
        Command::new(env!("CARGO_BIN_EXE_oopskey")).env("APPDATA", data).spawn().unwrap()
    }

    fn file(&self, name: &str) -> String {
        std::fs::read_to_string(self.data.join("Oopskey").join(name)).unwrap_or_default()
    }

    /// Waits until a setting is saved with this value.
    fn saves(&self, setting: &str) {
        wait_for(setting, || self.file("settings.json").contains(setting).then_some(()));
    }

    /// Clicks the icon in the tray.
    fn menu(&self) -> HWND {
        unsafe {
            // A real click lets Oopskey come to the front. Here, a key that does nothing allows
            // this test to, and the test passes that on.
            let key = |flags| INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT { wVk: VK_F24, dwFlags: flags, ..Default::default() },
                },
            };
            let press = [key(KEYBD_EVENT_FLAGS(0)), key(KEYEVENTF_KEYUP)];
            SendInput(&press, size_of::<INPUT>() as i32);
            let _ = AllowSetForegroundWindow(self.process.id());
            let main = FindWindowW(w!("OopskeyMain"), None).unwrap();
            let click = LPARAM(WM_RBUTTONUP as isize);
            PostMessageW(Some(main), WM_TRAY, WPARAM(0), click).unwrap();
        }
        shown(w!("OopskeyMenu"))
    }
}

impl Drop for App {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
        let _ = std::fs::remove_dir_all(&self.data);
    }
}

fn find(class: PCWSTR) -> Option<HWND> {
    unsafe { FindWindowW(class, None).ok().filter(|w| IsWindowVisible(*w).as_bool()) }
}

fn shown(class: PCWSTR) -> HWND {
    let window = wait_for("a window to open", || find(class));
    std::thread::sleep(Duration::from_millis(300));
    window
}

fn gone(class: PCWSTR) {
    wait_for("a window to close", || find(class).is_none().then_some(()));
}

fn keys(window: HWND, keys: &[VIRTUAL_KEY]) {
    for key in keys {
        unsafe { PostMessageW(Some(window), WM_KEYDOWN, WPARAM(key.0 as usize), LPARAM(0)) }
            .unwrap();
    }
}

fn type_in(window: HWND, text: &str) {
    for unit in text.encode_utf16() {
        unsafe { PostMessageW(Some(window), WM_CHAR, WPARAM(unit as usize), LPARAM(0)) }.unwrap();
    }
}

fn is_in_front(window: HWND) {
    wait_for("the window to be in front", || unsafe {
        (GetForegroundWindow() == window).then_some(())
    });
}

/// Saves the screen for a person to look at, where OOPSKEY_SHOTS says.
fn screenshot(name: &str) {
    let Some(folder) = std::env::var_os("OOPSKEY_SHOTS") else {
        return;
    };
    std::fs::create_dir_all(&folder).unwrap();
    let file = Path::new(&folder).join(name);
    let script = format!(
        "Add-Type -AssemblyName System.Drawing,System.Windows.Forms;\
         $b=[Windows.Forms.SystemInformation]::VirtualScreen;\
         $i=New-Object Drawing.Bitmap $b.Width,$b.Height;\
         [Drawing.Graphics]::FromImage($i).CopyFromScreen($b.Location,[Drawing.Point]::Empty,$b.Size);\
         $i.Save('{}')",
        file.display()
    );
    Command::new("powershell").args(["-NoProfile", "-Command", &script]).status().unwrap();
}

#[test]
fn the_tray_menu_works_with_keys() {
    let app = App::start("menu", r#"{"theme":"dark"}"#, "Oopskey\n");
    let menu = app.menu();
    keys(menu, &[VK_DOWN]);
    std::thread::sleep(Duration::from_millis(200));
    screenshot("5-tray-menu.png");
    keys(menu, &[VK_ESCAPE]);
    gone(w!("OopskeyMenu"));
    // From the end, because "Check in ..." is only there once a program was in front.
    keys(app.menu(), &[VK_UP, VK_UP, VK_UP, VK_UP, VK_UP, VK_RETURN]);
    app.saves("\"auto_correct\": true");
    keys(app.menu(), &[VK_UP, VK_RETURN]);
    gone(w!("OopskeyMenu"));
    gone(w!("OopskeyMain"));
}

#[test]
fn settings_are_saved_at_once() {
    let app = App::start("settings", r#"{"theme":"dark"}"#, "Oopskey\nBeckon\n");
    keys(app.menu(), &[VK_S, VK_RETURN]);
    let settings = shown(w!("OopskeySettings"));
    is_in_front(settings);
    screenshot("6-settings-checking.png");
    // After the four pages and "Check my typing" comes German.
    keys(settings, &[VK_TAB; 6]);
    keys(settings, &[VK_SPACE]);
    app.saves("\"german\": false");
    // On to unsure suggestions, automatic corrections, and the button that turns the shortcut off.
    keys(settings, &[VK_TAB; 5]);
    screenshot("7-settings-focus.png");
    keys(settings, &[VK_SPACE]);
    app.saves("\"shortcut\": \"\"");

    keys(settings, &[VK_ESCAPE]);
    gone(w!("OopskeySettings"));
    // Starting Oopskey again opens the settings of the one that runs.
    assert!(App::launch(&app.data).wait().unwrap().success());
    shown(w!("OopskeySettings"));
}

#[test]
fn words_are_added_and_removed() {
    let app = App::start("words", r#"{"theme":"light"}"#, "Oopskey\nBeckon\n");
    keys(app.menu(), &[VK_D, VK_RETURN]);
    let settings = shown(w!("OopskeySettings"));
    is_in_front(settings);
    type_in(settings, "Flickwört");
    std::thread::sleep(Duration::from_millis(300));
    screenshot("8-settings-dictionary-light.png");
    keys(settings, &[VK_RETURN]);
    wait_for("the new word", || app.file("dictionary.txt").contains("Flickwört").then_some(()));
    // Four pages, the box, "Add" and "Open", and then the words in alphabetical order.
    keys(settings, &[VK_TAB; 8]);
    keys(settings, &[VK_SPACE]);
    wait_for("the word to go", || (!app.file("dictionary.txt").contains("Beckon")).then_some(()));
    assert_eq!(app.file("dictionary.txt"), "Oopskey\nFlickwört\n");
}
