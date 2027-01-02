//! Drives Oopskey's own windows the way a person does, and reads what that does to its files.
//! Needs a signed-in desktop. Run with `--test-threads=1`, because only one copy can run.
#![cfg(windows)]

use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::*;
use windows::Win32::System::Registry::*;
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
        Command::new(env!("CARGO_BIN_EXE_oopskey"))
            .env("APPDATA", data)
            .env("LOCALAPPDATA", data.join("Local"))
            .spawn()
            .unwrap()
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

fn click(window: HWND, x: isize, y: isize) {
    for message in [WM_LBUTTONDOWN, WM_LBUTTONUP] {
        unsafe { PostMessageW(Some(window), message, WPARAM(0), LPARAM(y << 16 | x)) }.unwrap();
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
    // After the five pages, "Check my typing" and the shortcut comes the button that turns it off.
    keys(settings, &[VK_TAB; 8]);
    keys(settings, &[VK_SPACE]);
    app.saves("\"shortcut\": \"\"");
    keys(settings, &[VK_TAB]);
    screenshot("7-settings-focus.png");
    keys(settings, &[VK_SPACE]);
    app.saves("\"german\": false");
    click(settings, 400, 340);
    app.saves("\"english\": false");
    screenshot("7-settings-no-language.png");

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
    // Five pages, the box, "Add" and "Open", and then the words in alphabetical order.
    keys(settings, &[VK_TAB; 9]);
    keys(settings, &[VK_SPACE]);
    wait_for("the word to go", || (!app.file("dictionary.txt").contains("Beckon")).then_some(()));
    assert_eq!(app.file("dictionary.txt"), "Oopskey\nFlickwört\n");
    std::thread::sleep(Duration::from_millis(300));
    screenshot("8-settings-dictionary-undo.png");
    // Behind the two words is the button that takes this back.
    keys(settings, &[VK_TAB, VK_TAB, VK_SPACE]);
    wait_for("the word to return", || app.file("dictionary.txt").contains("Beckon").then_some(()));
}

#[test]
fn words_are_found() {
    let app = App::start("find", r#"{"theme":"light"}"#, "Oopskey\nBeckon\nFlickwort\n");
    keys(app.menu(), &[VK_D, VK_RETURN]);
    let settings = shown(w!("OopskeySettings"));
    is_in_front(settings);
    type_in(settings, "flick");
    std::thread::sleep(Duration::from_millis(300));
    screenshot("8-settings-dictionary-search.png");
    // The only word that fits is the first one on the list now.
    keys(settings, &[VK_TAB; 9]);
    keys(settings, &[VK_SPACE]);
    wait_for("the word to go", || {
        (app.file("dictionary.txt") == "Oopskey\nBeckon\n").then_some(())
    });
}

#[test]
fn a_pause_shows_when_it_ends() {
    let app = App::start("pause", r#"{"theme":"dark"}"#, "Oopskey\n");
    keys(app.menu(), &[VK_P, VK_RETURN]);
    gone(w!("OopskeyMenu"));
    let menu = app.menu();
    screenshot("5-tray-menu-paused.png");
    keys(menu, &[VK_S, VK_RETURN]);
    let settings = shown(w!("OopskeySettings"));
    is_in_front(settings);
    screenshot("6-settings-paused.png");
    // A narrow window breaks long texts into lines.
    let flags = SWP_NOMOVE | SWP_NOZORDER;
    unsafe { SetWindowPos(settings, None, 0, 0, 720, 700, flags) }.unwrap();
    // To the pages, and down to the next two.
    for name in ["6-settings-auto-correct-narrow.png", "6-settings-apps-narrow.png"] {
        let first = if name.contains("auto") { &[VK_TAB, VK_DOWN][..] } else { &[VK_DOWN] };
        keys(settings, first);
        std::thread::sleep(Duration::from_millis(300));
        screenshot(name);
    }
    // Once its window has been moved, it opens there again.
    let place = || {
        let mut area = RECT::default();
        unsafe { GetWindowRect(settings, &mut area) }.unwrap();
        area
    };
    let before = place();
    keys(settings, &[VK_ESCAPE]);
    gone(w!("OopskeySettings"));
    keys(app.menu(), &[VK_S, VK_RETURN]);
    shown(w!("OopskeySettings"));
    assert_eq!(place(), before);
}

#[test]
fn a_new_user_is_shown_around() {
    let data = std::env::temp_dir().join(format!("oopskey-new-{}", std::process::id()));
    let _app = App { process: App::launch(&data), data };
    shown(w!("OopskeySettings"));
    screenshot("6-settings-welcome.png");
}

/// The switches for typing in the settings of Windows. Puts them back in the end.
struct Typing([Option<u32>; 3]);

impl Typing {
    const TABLET: PCWSTR = w!("Software\\Microsoft\\TabletTip\\1.7");
    const INPUT: PCWSTR = w!("Software\\Microsoft\\Input\\Settings");
    const NAMES: [(PCWSTR, PCWSTR); 3] = [
        (Self::TABLET, w!("EnableAutocorrection")),
        (Self::TABLET, w!("EnableSpellchecking")),
        (Self::INPUT, w!("EnableHwkbTextPrediction")),
    ];

    fn now() -> [Option<u32>; 3] {
        Self::NAMES.map(|(key, name)| {
            let (mut value, mut size) = (0u32, 4);
            let data = Some(&raw mut value as *mut _);
            let kind = RRF_RT_REG_DWORD;
            unsafe { RegGetValueW(HKEY_CURRENT_USER, key, name, kind, None, data, Some(&mut size)) }
                .is_ok()
                .then_some(value)
        })
    }

    fn set(values: [Option<u32>; 3]) {
        for ((key, name), value) in Self::NAMES.into_iter().zip(values) {
            unsafe {
                let _ = match value {
                    Some(value) => {
                        let data = Some(&raw const value as *const _);
                        let kind = REG_DWORD.0;
                        RegSetKeyValueW(HKEY_CURRENT_USER, key, name, kind, data, 4)
                    }
                    None => RegDeleteKeyValueW(HKEY_CURRENT_USER, key, name),
                };
            }
        }
    }
}

impl Drop for Typing {
    fn drop(&mut self) {
        Self::set(self.0);
    }
}

struct Edge(Child);

impl Edge {
    fn start(data: &Path) -> Self {
        let program = ["ProgramFiles(x86)", "ProgramFiles"]
            .iter()
            .filter_map(std::env::var_os)
            .map(|p| Path::new(&p).join("Microsoft\\Edge\\Application\\msedge.exe"))
            .find(|p| p.exists())
            .expect("Edge is not installed");
        let process = Command::new(program)
            .arg(format!("--user-data-dir={}", data.display()))
            .args(["--no-first-run", "--no-default-browser-check", "about:blank"])
            .spawn()
            .unwrap();
        let edge = Self(process);
        for name in ["lockfile", "Local State", "Default/Preferences"] {
            wait_for(name, || data.join(name).exists().then_some(()));
        }
        std::thread::sleep(Duration::from_secs(3));
        edge
    }

    /// Closes it the way a person does, so that it saves its settings.
    fn close(mut self) {
        wait_for("Edge to close", || {
            let id = self.0.id().to_string();
            let _ = Command::new("taskkill").args(["/PID", &id]).output();
            self.0.try_wait().unwrap()
        });
    }
}

impl Drop for Edge {
    fn drop(&mut self) {
        let _ =
            Command::new("taskkill").args(["/F", "/T", "/PID", &self.0.id().to_string()]).output();
    }
}

#[test]
fn the_built_in_spellcheck_goes_off_and_comes_back() {
    let _typing = Typing(Typing::now());
    Typing::set([Some(1), None, Some(1)]);
    let app = App::start("built-in", r#"{"theme":"dark"}"#, "Oopskey\n");
    let data = app.data.join("Local/Microsoft/Edge/User Data");
    std::fs::create_dir_all(&data).unwrap();
    let is_off = || {
        let text = std::fs::read_to_string(data.join("Default/Preferences")).unwrap_or_default();
        text.contains("\"enable_spellchecking\":false")
    };
    let edge = Edge::start(&data);

    keys(app.menu(), &[VK_S, VK_RETURN]);
    let settings = shown(w!("OopskeySettings"));
    is_in_front(settings);
    // The last switch on the page.
    keys(settings, &[VK_TAB; 12]);
    keys(settings, &[VK_SPACE]);
    app.saves("\"turn_off_built_in\": true");
    wait_for("Windows to change", || (Typing::now() == [Some(0); 3]).then_some(()));
    std::thread::sleep(Duration::from_secs(2));
    screenshot("9-settings-built-in.png");
    assert!(!is_off(), "changed while Edge runs");
    edge.close();
    wait_for("Edge's spellcheck to go off", || is_off().then_some(()));
    // Edge has to take that as its own setting, and not put the old one back.
    Edge::start(&data).close();
    assert!(is_off(), "Edge turned it on again");

    keys(settings, &[VK_SPACE]);
    app.saves("\"turn_off_built_in\": false");
    wait_for("Edge's spellcheck to come back", || (!is_off()).then_some(()));
    wait_for("Windows to change back", || {
        (Typing::now() == [Some(1), None, Some(1)]).then_some(())
    });
    wait_for("the note to go", || app.file("built-in-spellcheck.json").is_empty().then_some(()));
}

#[test]
fn a_failed_save_is_not_kept_quiet() {
    let app = App::start("full", r#"{"theme":"dark"}"#, "Oopskey\n");
    // Nothing can be saved over a folder.
    let file = app.data.join("Oopskey/settings.json");
    std::fs::remove_file(&file).unwrap();
    std::fs::create_dir(&file).unwrap();
    keys(app.menu(), &[VK_UP, VK_UP, VK_UP, VK_UP, VK_UP, VK_RETURN]);
    // The settings open to say so.
    shown(w!("OopskeySettings"));
    screenshot("11-settings-failed-save.png");
}
