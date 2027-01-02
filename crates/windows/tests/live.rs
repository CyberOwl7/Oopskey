//! Runs against real Windows controls and a real browser, so it needs a signed-in desktop.
//! Run with `--test-threads=1`, because only one window can have the focus.
#![cfg(windows)]

use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::atomic::{AtomicIsize, Ordering};
use std::time::{Duration, Instant};

use oopskey::reader::{Field, Reader};
use oopskey_core::{Checker, Layout, Settings};
use windows::Win32::Foundation::*;
use windows::Win32::System::LibraryLoader::LoadLibraryW;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PCWSTR, w};

const WRONG: &str = "I recieved teh package.\r\nIch fahre mit den Auto.";
const RIGHT: &str = "I received the package.\r\nIch fahre mit dem Auto.";

/// Waits until `f` gives an answer.
fn wait_for<T>(what: &str, mut f: impl FnMut() -> Option<T>) -> T {
    let start = Instant::now();
    loop {
        if let Some(answer) = f() {
            return answer;
        }
        assert!(start.elapsed() < Duration::from_secs(40), "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn checker() -> Checker {
    Checker::new(&Settings::default(), Layout::Qwertz)
}

fn same(a: &str, b: &str) -> bool {
    let plain = |s: &str| s.replace("\r\n", "\n").replace('\r', "\n").trim_end().to_owned();
    plain(a) == plain(b)
}

/// A window with one focused text control, on a thread of its own.
struct Host(isize);

impl Host {
    fn new(class: PCWSTR, style: i32, text: &str) -> Self {
        let (sender, receiver) = std::sync::mpsc::channel();
        let (class, text) = (class.0 as usize, HSTRING::from(text));
        std::thread::spawn(move || unsafe {
            let _ = LoadLibraryW(w!("Msftedit.dll"));
            let window = CreateWindowExW(
                WS_EX_TOPMOST,
                PCWSTR(class as *const u16),
                &text,
                WS_OVERLAPPEDWINDOW | WS_VISIBLE | WINDOW_STYLE(style as u32),
                100,
                100,
                600,
                300,
                None,
                None,
                None,
                None,
            )
            .unwrap();
            // Windows lets a program take the focus only after input. In a window that already has
            // it, this key would open the menu instead.
            if GetForegroundWindow() != window {
                tap(VK_MENU);
                let _ = SetForegroundWindow(window);
            }
            let _ = SetFocus(Some(window));
            sender.send(window.0 as isize).unwrap();
            let mut message = MSG::default();
            while GetMessageW(&mut message, None, 0, 0).as_bool() {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        });
        let host = Self(receiver.recv().unwrap());
        wait_for("the test window to get the focus", || unsafe {
            let mut info =
                GUITHREADINFO { cbSize: size_of::<GUITHREADINFO>() as u32, ..Default::default() };
            GetGUIThreadInfo(0, &mut info).ok()?;
            let is_ready = info.hwndFocus == host.window() && info.flags.0 & GUI_INMENUMODE.0 == 0;
            is_ready.then_some(())
        });
        host
    }

    fn window(&self) -> HWND {
        HWND(self.0 as *mut _)
    }

    fn text(&self) -> String {
        let mut buffer = [0u16; 1000];
        let length = unsafe { GetWindowTextW(self.window(), &mut buffer) };
        String::from_utf16_lossy(&buffer[..length as usize])
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        unsafe {
            let _ = PostMessageW(Some(self.window()), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

fn tap(key: VIRTUAL_KEY) {
    press(&[key]);
}

/// Presses the keys together.
fn press(keys: &[VIRTUAL_KEY]) {
    let event = |key: VIRTUAL_KEY, flags| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: key,
                // Like a real keyboard says it.
                wScan: unsafe { MapVirtualKeyW(key.0 as u32, MAPVK_VK_TO_VSC) } as u16,
                dwFlags: flags,
                ..Default::default()
            },
        },
    };
    let down = keys.iter().map(|&k| event(k, KEYBD_EVENT_FLAGS(0)));
    let up = keys.iter().rev().map(|&k| event(k, KEYEVENTF_KEYUP));
    let all: Vec<INPUT> = down.chain(up).collect();
    unsafe { SendInput(&all, size_of::<INPUT>() as i32) };
}

/// Finds, locates and fixes everything in the focused field, one mistake at a time.
fn fix_all(reader: &Reader) {
    let mut checker = checker();
    let field = wait_for("a field with text", || reader.focused().filter(|f| !f.text.is_empty()));
    let count = checker.check(&field.text).len();
    assert_eq!(count, 3, "{:?}", field.text);
    for left in (1..=count).rev() {
        let field = wait_for("the previous fix to arrive", || {
            reader.focused().filter(|f| checker.check(&f.text).len() == left)
        });
        let issue = checker.check(&field.text).remove(0);
        let range = field.locate(&issue).expect("the word was not found in the field");
        // A browser may have the text of a new page before it shows it. The app looks again, too.
        wait_for("the word on screen", || (!field.rects(&range).is_empty()).then_some(()));
        // A browser that is busy may not select it in time. Then nothing has changed.
        let is_fixed = (0..3).any(|_| {
            let is_fixed = field.apply(&issue, Some(&range), &issue.fixes[0].replacement);
            if !is_fixed {
                std::thread::sleep(Duration::from_millis(1000));
            }
            is_fixed
        });
        assert!(is_fixed, "{issue:?} in {:?}", reader.focused().map(|field| field.text));
    }
}

fn multiline() -> i32 {
    ES_MULTILINE | ES_WANTRETURN | ES_AUTOVSCROLL
}

#[test]
fn fixes_a_plain_text_box() {
    let host = Host::new(w!("EDIT"), multiline(), WRONG);
    fix_all(&Reader::new().unwrap());
    wait_for("the fixed text", || same(&host.text(), RIGHT).then_some(()));
}

#[test]
fn fixes_a_rich_text_box() {
    let host = Host::new(w!("RICHEDIT50W"), multiline(), WRONG);
    fix_all(&Reader::new().unwrap());
    wait_for("the fixed text", || same(&host.text(), RIGHT).then_some(()));
}

#[test]
fn never_reads_passwords_or_read_only_text() {
    let reader = Reader::new().unwrap();
    for style in [ES_PASSWORD, ES_READONLY | multiline()] {
        let _host = Host::new(w!("EDIT"), style, "teh secrit");
        std::thread::sleep(Duration::from_millis(700));
        assert!(reader.focused().is_none());
    }
}

#[test]
fn refuses_to_fix_text_that_has_changed() {
    let host = Host::new(w!("EDIT"), multiline(), WRONG);
    let reader = Reader::new().unwrap();
    let field = wait_for("the field", || reader.focused());
    let issue = checker().check(&field.text).remove(0);
    let range = field.locate(&issue).unwrap();
    unsafe { SetWindowTextW(host.window(), w!("Something else entirely.")).unwrap() };
    assert!(!field.apply(&issue, Some(&range), "received"));
    assert_eq!(host.text(), "Something else entirely.");
}

struct Browser {
    process: Child,
    profile: PathBuf,
}

impl Browser {
    /// Opens the page in a window without an address bar.
    fn open(name: &str, body: &str) -> Self {
        Self::open_as("--app=", name, body)
    }

    fn open_as(kind: &str, name: &str, body: &str) -> Self {
        let profile = std::env::temp_dir().join(format!("oopskey-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&profile).unwrap();
        let page = profile.join("page.html");
        let style = "body{font:22px Segoe UI;margin:40px} #t{width:640px;height:200px;font:inherit;\
                     border:1px solid #999;padding:12px;outline:0}";
        let focus = "onload=()=>{t.focus();document.title='ready'}";
        let html = format!(
            "<!doctype html><meta charset=utf-8><style>{style}</style>{body}<script>{focus}</script>"
        );
        std::fs::write(&page, html).unwrap();
        let edge = ["ProgramFiles(x86)", "ProgramFiles"]
            .iter()
            .filter_map(std::env::var_os)
            .map(|p| Path::new(&p).join("Microsoft\\Edge\\Application\\msedge.exe"))
            .find(|p| p.exists())
            .expect("Edge is not installed");
        let process = Command::new(edge)
            .arg(format!("{kind}file:///{}", page.display().to_string().replace('\\', "/")))
            .arg(format!("--user-data-dir={}", profile.join("profile").display()))
            .args(["--no-first-run", "--disable-sync", "--window-size=800,480"])
            .args(["--window-position=80,80", "--disable-features=msEdgeSidebarV2"])
            .spawn()
            .unwrap();
        Self { process, profile }
    }
}

impl Drop for Browser {
    fn drop(&mut self) {
        let id = self.process.id().to_string();
        let _ = Command::new("taskkill").args(["/F", "/T", "/PID", &id]).output();
        std::thread::sleep(Duration::from_millis(500));
        let _ = std::fs::remove_dir_all(&self.profile);
    }
}

fn package_field(reader: &Reader) -> Option<Field> {
    reader.focused().filter(|f| f.text.contains("package"))
}

#[test]
fn fixes_text_in_a_browser() {
    for (name, body) in [
        ("textarea", format!("<textarea id=t spellcheck=false>{WRONG}</textarea>")),
        (
            "editable",
            "<div id=t contenteditable spellcheck=false>I recieved <b>teh</b> package.\
             <br>Ich fahre mit den Auto.</div>"
                .to_owned(),
        ),
    ] {
        let _browser = Browser::open(name, &body);
        let reader = Reader::new().unwrap();
        wait_for("the browser", || package_field(&reader));
        fix_all(&reader);
        wait_for("the fixed text", || {
            package_field(&reader).filter(|f| checker().check(&f.text).is_empty())
        });
    }
}

struct RunningApp(Child, PathBuf);

impl Drop for RunningApp {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
        let _ = std::fs::remove_dir_all(&self.1);
    }
}

/// Starts the program with its files in a folder of its own.
fn run_app(name: &str, settings: &str) -> RunningApp {
    let data = std::env::temp_dir().join(format!("oopskey-{name}-{}", std::process::id()));
    std::fs::create_dir_all(data.join("Oopskey")).unwrap();
    std::fs::write(data.join("Oopskey/settings.json"), settings).unwrap();
    let process = Command::new(env!("CARGO_BIN_EXE_oopskey")).env("APPDATA", &data).spawn();
    RunningApp(process.unwrap(), data)
}

/// Position of one of the app's own windows, when it is showing.
fn shown(class: PCWSTR) -> Option<RECT> {
    unsafe {
        let window = FindWindowW(class, None).ok()?;
        let mut area = RECT::default();
        GetWindowRect(window, &mut area).ok()?;
        IsWindowVisible(window).as_bool().then_some(area)
    }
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
fn the_app_underlines_suggests_and_fixes() {
    let _browser =
        Browser::open("app", &format!("<textarea id=t spellcheck=false>{WRONG}</textarea>"));
    let reader = Reader::new().unwrap();
    wait_for("the browser", || package_field(&reader));
    let _app = run_app("app", "{}");

    wait_for("underlines", || shown(w!("OopskeyOverlay")));
    std::thread::sleep(Duration::from_millis(500));
    screenshot("1-underlines.png");

    // Rest the mouse on "recieved" and click the first suggestion.
    let field = package_field(&reader).unwrap();
    let issue = checker().check(&field.text).remove(0);
    let word = field.rects(&field.locate(&issue).unwrap())[0];
    unsafe { SetCursorPos((word.left + word.right) / 2, (word.top + word.bottom) / 2).unwrap() };
    let card = wait_for("the card", || shown(w!("OopskeyPopup")));
    std::thread::sleep(Duration::from_millis(300));
    screenshot("2-card.png");
    unsafe {
        SetCursorPos(card.left + 60, card.top + (card.bottom - card.top) * 2 / 5).unwrap();
        mouse_event(MOUSEEVENTF_LEFTDOWN, 0, 0, 0, 0);
        mouse_event(MOUSEEVENTF_LEFTUP, 0, 0, 0, 0);
    }
    std::thread::sleep(Duration::from_millis(1000));
    let (now, text) = (shown(w!("OopskeyPopup")), package_field(&reader).map(|field| field.text));
    println!("clicked on the card at {card:?}, which is at {now:?} now, and the text is {text:?}");
    wait_for("the clicked fix", || package_field(&reader).filter(|f| !f.text.contains("recieved")));
    unsafe { SetCursorPos(5, 5).unwrap() };

    // Fix the other two from the keyboard.
    for left in [1, 0] {
        std::thread::sleep(Duration::from_millis(2500));
        press(&[VK_CONTROL, VK_MENU, VIRTUAL_KEY(b'O' as u16)]);
        wait_for("the card from the keyboard", || shown(w!("OopskeyPopup")));
        screenshot(&format!("3-keyboard-{left}.png"));
        // By its number, or with Enter after a look at the others.
        if left == 1 {
            tap(VIRTUAL_KEY(b'1' as u16));
        } else {
            [VK_DOWN, VK_UP, VK_RETURN].into_iter().for_each(tap);
        }
        wait_for("the fix from the keyboard", || {
            package_field(&reader).filter(|f| checker().check(&f.text).len() == left)
        });
    }
    wait_for("the underlines to go", || shown(w!("OopskeyOverlay")).is_none().then_some(()));
    screenshot("4-done.png");
    assert!(same(&package_field(&reader).unwrap().text, RIGHT));
}

/// Types quickly, one key after the other.
fn type_in(text: &str) {
    type_with_gaps(text, &[40]);
}

/// Waits between the keys for these milliseconds, in turn.
fn type_with_gaps(text: &str, gaps: &[u64]) {
    for (letter, gap) in text.encode_utf16().zip(gaps.iter().cycle()) {
        let found = unsafe { VkKeyScanW(letter) };
        let key = VIRTUAL_KEY(found as u16 & 0xFF);
        match found >> 8 {
            0 => tap(key),
            1 => press(&[VK_SHIFT, key]),
            _ => panic!("no key for {letter}"),
        }
        std::thread::sleep(Duration::from_millis(*gap));
    }
}

/// Types like people do: each key is held for a while, and the next one is often down before it is up.
fn type_by_hand(text: &str, gaps: &[u64]) {
    let send = |key: VIRTUAL_KEY, flags| {
        let input = INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: key,
                    wScan: unsafe { MapVirtualKeyW(key.0 as u32, MAPVK_VK_TO_VSC) } as u16,
                    dwFlags: flags,
                    ..Default::default()
                },
            },
        };
        unsafe { SendInput(&[input], size_of::<INPUT>() as i32) };
    };
    let mut held = None;
    for (letter, gap) in text.encode_utf16().zip(gaps.iter().cycle()) {
        let found = unsafe { VkKeyScanW(letter) };
        assert_eq!(found >> 8, 0, "only small letters");
        let key = VIRTUAL_KEY(found as u16 & 0xFF);
        if held == Some(key) {
            send(key, KEYEVENTF_KEYUP);
            held = None;
        }
        send(key, KEYBD_EVENT_FLAGS(0));
        std::thread::sleep(Duration::from_millis(20));
        if let Some(last) = held.replace(key) {
            send(last, KEYEVENTF_KEYUP);
        }
        std::thread::sleep(Duration::from_millis(gap.saturating_sub(20)));
    }
    if let Some(last) = held {
        send(last, KEYEVENTF_KEYUP);
    }
}

/// Puts in characters without keys, like a screen keyboard.
fn type_without_keys(text: &str) {
    for unit in text.encode_utf16() {
        let event = |flags| INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wScan: unit,
                    dwFlags: KEYEVENTF_UNICODE | flags,
                    ..Default::default()
                },
            },
        };
        let events = [event(KEYBD_EVENT_FLAGS(0)), event(KEYEVENTF_KEYUP)];
        unsafe { SendInput(&events, size_of::<INPUT>() as i32) };
        std::thread::sleep(Duration::from_millis(40));
    }
}

fn plain(text: &str) -> String {
    text.replace('\u{a0}', " ").trim_end().to_owned()
}

/// Types into the focused field while the app corrects it, and takes a correction back.
///
/// The app remembers what was taken back, so each field needs another word for that.
fn type_with_corrections(name: &str, (wrong, right): (&str, &str), reader: &Reader) {
    let text = || {
        let text = reader.focused().map(|field| plain(&field.text)).unwrap_or_default();
        text.strip_prefix("Hello. ").map(str::to_owned).unwrap_or(text)
    };
    let caret_is_at_end = || {
        reader.focused().is_some_and(|field| {
            let before: String = field.text.chars().take(field.caret.unwrap_or(0)).collect();
            plain(&before) == plain(&field.text)
        })
    };
    let becomes = |wanted: &str| {
        let mut last = String::new();
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(20) {
            last = text();
            if last == wanted && caret_is_at_end() {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        panic!("{last:?} did not become {wanted:?} with the caret behind it in {name}");
    };
    type_in("I recieved it and ");
    becomes("I received it and");
    // The caret is back where it was.
    type_in("could of sent it. ");
    becomes("I received it and could have sent it.");

    type_in(&format!("We {wrong} it "));
    becomes(&format!("I received it and could have sent it. We {right} it"));
    // It was corrected right behind the word, so what was typed after that may go along with it.
    let wrong = wrong.split(' ').next().unwrap();
    let mut steps = Vec::new();
    for _ in 0..12 {
        press(&[VK_CONTROL, VIRTUAL_KEY(b'Z' as u16)]);
        std::thread::sleep(Duration::from_millis(300));
        steps.push(text());
        if text().contains(wrong) {
            break;
        }
    }
    assert!(text().contains(wrong), "undoing in {name} led to {steps:?}");
    std::thread::sleep(Duration::from_millis(3000));
    assert!(text().contains(wrong), "{:?} after a while", text());
    // The next key goes behind it and doesn't overwrite what came back.
    let field = reader.focused().unwrap();
    assert!(!field.has_selection, "something is still selected in {name}");
    assert!(caret_is_at_end(), "the caret is at {:?} of {:?} in {name}", field.caret, field.text);
    let before = text();
    type_in("so");
    std::thread::sleep(Duration::from_millis(1000));
    assert_eq!(text().replace(' ', ""), format!("{before}so").replace(' ', ""), "in {name}");
}

#[test]
fn corrects_while_typing() {
    let _app = run_app("auto", r#"{"auto_correct":true}"#);
    let reader = Reader::new().unwrap();
    let words = [("beleive", "believe"), ("percieve", "perceive")];
    let classes = [("EDIT", w!("EDIT")), ("RichEdit", w!("RICHEDIT50W"))];
    for ((name, class), words) in classes.into_iter().zip(words) {
        let _host = Host::new(class, multiline(), "");
        // It takes a moment until the app has read its data and knows the field.
        std::thread::sleep(Duration::from_millis(5000));
        type_with_corrections(name, words, &reader);
    }
    let words = [("recieve", "receive"), ("definately need", "definitely need")];
    let tags = [("auto-area", "textarea"), ("auto-div", "div contenteditable")];
    for ((name, tag), words) in tags.into_iter().zip(words) {
        let close = tag.split(' ').next().unwrap();
        let to_end = "onfocus=\"setTimeout(()=>{if(t.setSelectionRange)t.setSelectionRange(99,99);\
                      else{getSelection().selectAllChildren(t);getSelection().collapseToEnd()}})\"";
        let body = format!("<{tag} id=t spellcheck=false {to_end}>Hello.&nbsp;</{close}>");
        let _browser = Browser::open(name, &body);
        wait_for("the browser", || {
            reader
                .focused()
                .filter(|field| field.text.starts_with("Hello.") && field.caret == Some(7))
        });
        std::thread::sleep(Duration::from_millis(3000));
        type_with_corrections(name, words, &reader);
    }
}

/// What the stand-in for Beckon says about every window: 2 for a game, 1 for none, 0 for a Beckon
/// that doesn't know the question.
static VERDICT: AtomicIsize = AtomicIsize::new(0);

unsafe extern "system" fn beckon_proc(w: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if m == RegisterWindowMessageW(w!("Beckon.IsGame")) {
            return LRESULT(VERDICT.load(Ordering::SeqCst));
        }
        DefWindowProcW(w, m, wp, lp)
    }
}

/// A window that looks like Beckon's to other programs.
fn stand_in_for_beckon() -> Host {
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || unsafe {
        let class = w!("Beckon.Main");
        let description = WNDCLASSW {
            lpfnWndProc: Some(beckon_proc),
            lpszClassName: class,
            ..Default::default()
        };
        RegisterClassW(&description);
        let style = WS_EX_TOOLWINDOW;
        let window =
            CreateWindowExW(style, class, None, WS_POPUP, 0, 0, 0, 0, None, None, None, None);
        sender.send(window.unwrap().0 as isize).unwrap();
        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).as_bool() {
            DispatchMessageW(&message);
        }
    });
    Host(receiver.recv().unwrap())
}

#[test]
fn keeps_still_in_games_that_beckon_recognizes() {
    let _host = Host::new(w!("EDIT"), multiline(), WRONG);
    let _beckon = stand_in_for_beckon();
    let underlines = || shown(w!("OopskeyOverlay"));
    let gone = || underlines().is_none().then_some(());
    {
        let _app = run_app("games", "{}");
        // A Beckon that can't tell changes nothing.
        wait_for("underlines beside an old Beckon", underlines);
        VERDICT.store(2, Ordering::SeqCst);
        wait_for("the underlines to go in a game", gone);
        std::thread::sleep(Duration::from_millis(3000));
        assert!(underlines().is_none());
        VERDICT.store(1, Ordering::SeqCst);
        wait_for("underlines after the game", underlines);
    }
    VERDICT.store(2, Ordering::SeqCst);
    let _app = run_app("no-games", r#"{"pause_in_games":false}"#);
    wait_for("underlines in a game when pausing is off", underlines);
}

#[test]
fn corrects_nothing_unless_asked_to() {
    let _app = run_app("manual", "{}");
    let reader = Reader::new().unwrap();
    let _host = Host::new(w!("EDIT"), multiline(), "");
    std::thread::sleep(Duration::from_millis(5000));
    type_in("I recieved it and ");
    std::thread::sleep(Duration::from_millis(3000));
    assert_eq!(plain(&reader.focused().unwrap().text), "I recieved it and");
}

/// Moves the mouse all the time, like one that trembles, until this is dropped.
struct Tremble(std::sync::Arc<std::sync::atomic::AtomicBool>);

impl Tremble {
    fn start() -> Self {
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stopped = stop.clone();
        std::thread::spawn(move || {
            for step in (0..).map(|i| if i % 2 == 0 { 1 } else { -1 }) {
                if stopped.load(Ordering::Relaxed) {
                    return;
                }
                unsafe { mouse_event(MOUSEEVENTF_MOVE, step, 0, 0, 0) };
                std::thread::sleep(Duration::from_millis(20));
            }
        });
        Self(stop)
    }
}

impl Drop for Tremble {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

/// People don't stop typing to let something be corrected.
#[test]
fn corrects_while_typing_goes_on() {
    const TYPED: &str = "The core seems to functoin and I recieved it. It doesnt apear to fix \
                         mistkaes automaticaly.";
    const WANTED: &str = "The core seems to function and I received it. It doesn't appear to fix \
                          mistakes automatically.";
    let _app = run_app("steady", r#"{"auto_correct":true}"#);
    let reader = Reader::new().unwrap();
    let text = || reader.focused().map(|field| plain(&field.text)).unwrap_or_default();
    let try_it = |name: &str| {
        std::thread::sleep(Duration::from_millis(4000));
        type_with_gaps(TYPED, &[130, 60, 170, 110, 90]);
        // The first sentence is right by now. A slow computer may still be busy with the second.
        let early = text();
        assert!(early.starts_with(&WANTED[..45]), "{early:?} while typing in {name}");
        let mut seen = vec![early];
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(3) {
            let now = text();
            if seen.last() != Some(&now) {
                seen.push(now);
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(seen.last().unwrap(), WANTED, "in {name} after {seen:#?}");
    };
    {
        let host = Host::new(w!("EDIT"), multiline(), "");
        std::thread::sleep(Duration::from_millis(4000));
        type_without_keys("I recieved it and thought that it is wierd to me ");
        std::thread::sleep(Duration::from_millis(3000));
        assert_eq!(plain(&host.text()), "I received it and thought that it is weird to me");
    }
    for (name, class) in [("EDIT", w!("EDIT")), ("RichEdit", w!("RICHEDIT50W"))] {
        let host = Host::new(class, multiline(), "");
        try_it(name);
        assert_eq!(host.text(), WANTED);
    }
    let script = include_str!("assets/prosemirror.js");
    let body = format!(
        "<style>#t{{white-space:pre-wrap}}</style><div id=p></div><script>{script}</script>\
         <script>startEditor(p)</script>"
    );
    let _browser = Browser::open("steady-editor", &body);
    wait_for("the editor", || reader.focused().filter(|field| field.is_for_prose()));
    try_it("ProseMirror");

    // With a mouse that never rests, it has to do with the pauses between the words.
    let _tremble = Tremble::start();
    press(&[VK_CONTROL, VIRTUAL_KEY(b'A' as u16)]);
    tap(VK_DELETE);
    std::thread::sleep(Duration::from_millis(1500));
    type_in("I recieved it and ");
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(text(), "I received it and", "with a mouse that moves");
}

/// A keyboard hook like the ones of Beckon and AutoHotkey. Windows asks it about every single key, and
/// while there is one, keys that are sent together don't stay together.
struct KeyboardHook(u32);

/// How many milliseconds the hook takes for each key.
static HOOK_TAKES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(2);

impl KeyboardHook {
    fn install() -> Self {
        unsafe extern "system" fn look_at(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
            std::thread::sleep(Duration::from_millis(HOOK_TAKES.load(Ordering::Relaxed)));
            unsafe { CallNextHookEx(None, code, w, l) }
        }
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::spawn(move || unsafe {
            let hook = SetWindowsHookExW(WH_KEYBOARD_LL, Some(look_at), None, 0).unwrap();
            sender.send(GetCurrentThreadId()).unwrap();
            let mut message = MSG::default();
            while GetMessageW(&mut message, None, 0, 0).as_bool() {}
            UnhookWindowsHookEx(hook).unwrap();
        });
        Self(receiver.recv().unwrap())
    }
}

impl Drop for KeyboardHook {
    fn drop(&mut self) {
        let _ = unsafe { PostThreadMessageW(self.0, WM_QUIT, WPARAM(0), LPARAM(0)) };
    }
}

/// A key that is pressed while a correction is on its way must come after it, not into it.
#[test]
fn keeps_keys_in_order_beside_a_keyboard_hook() {
    const SENTENCES: [(&str, &str); 4] = [
        (
            "I definately need it and we see beer soon. ",
            "I definitely need it and we see beer soon.",
        ),
        ("We recieved teh book too. ", "We received the book too."),
        ("It is wierd to me but good food. ", "It is weird to me but good food."),
        ("They will come tommorow and agree soon. ", "They will come tomorrow and agree soon."),
    ];
    let _hook = KeyboardHook::install();
    let _app = run_app("hook", r#"{"auto_correct":true}"#);
    let reader = Reader::new().unwrap();
    let try_it = |name: &str| {
        std::thread::sleep(Duration::from_millis(4000));
        let mut wanted = String::new();
        for (wrong, right) in SENTENCES.iter().cycle().take(6) {
            type_with_gaps(wrong, &[45, 35, 50, 40, 60]);
            wanted = format!("{wanted} {right}").trim_start().to_owned();
            std::thread::sleep(Duration::from_millis(2000));
            let text = reader.focused().map(|field| plain(&field.text)).unwrap_or_default();
            assert_eq!(text, wanted, "in {name}");
        }
    };
    {
        let _host = Host::new(w!("EDIT"), multiline(), "");
        try_it("EDIT");
    }
    let _browser = Browser::open("hook", "<textarea id=t spellcheck=false></textarea>");
    wait_for("the browser", || reader.focused().filter(|field| field.is_for_prose()));
    try_it("textarea");
}

fn send_key(key: VIRTUAL_KEY, flags: KEYBD_EVENT_FLAGS) {
    let input = INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: key,
                wScan: unsafe { MapVirtualKeyW(key.0 as u32, MAPVK_VK_TO_VSC) } as u16,
                dwFlags: flags,
                ..Default::default()
            },
        },
    };
    unsafe { SendInput(&[input], size_of::<INPUT>() as i32) };
}

/// A key may still be with another program's hook when a correction starts, and nobody else knows of it.
#[test]
fn waits_for_keys_that_another_hook_still_has() {
    let _hook = KeyboardHook::install();
    let _app = run_app("slow-hook", r#"{"auto_correct":true}"#);
    let reader = Reader::new().unwrap();
    let _browser = Browser::open("slow-hook", "<textarea id=t spellcheck=false></textarea>");
    wait_for("the browser", || reader.focused().filter(|field| field.is_for_prose()));
    std::thread::sleep(Duration::from_millis(4000));
    HOOK_TAKES.store(12, Ordering::Relaxed);
    let mut wanted = String::new();
    let mut wrong = Vec::new();
    // The key behind the space comes a little later each time.
    for gap in (0..24).map(|step| step % 12) {
        type_with_gaps("It is wierd", &[60]);
        // The next key is down before the space bar is up.
        send_key(VK_SPACE, KEYBD_EVENT_FLAGS(0));
        std::thread::sleep(Duration::from_millis(gap));
        send_key(VK_T, KEYBD_EVENT_FLAGS(0));
        send_key(VK_SPACE, KEYEVENTF_KEYUP);
        send_key(VK_T, KEYEVENTF_KEYUP);
        std::thread::sleep(Duration::from_millis(60));
        type_with_gaps("o me. ", &[60]);
        std::thread::sleep(Duration::from_millis(900));
        wanted = format!("{wanted} It is weird to me.").trim_start().to_owned();
        let text = reader.focused().map(|field| plain(&field.text)).unwrap_or_default();
        if text != wanted {
            wrong.push((gap, text.chars().rev().take(24).collect::<Vec<_>>()));
            wanted = text;
        }
    }
    HOOK_TAKES.store(2, Ordering::Relaxed);
    let wrong: Vec<(u64, String)> =
        wrong.into_iter().map(|(gap, end)| (gap, end.into_iter().rev().collect())).collect();
    assert!(wrong.is_empty(), "{} of 24: {wrong:?}", wrong.len());
}

/// Nobody wants to see words being selected while they type. The page looks at every frame and after
/// every change, and puts what it has seen into its title.
#[test]
fn corrects_without_selecting() {
    const LOOK: &str = r#"<script>
        let selected = 0, short = 0, longest = 0, space = 0, text = '', waits = [];
        const words = ['received', 'the ', 'separate'];
        // Oopskey's own keys have no place on the keyboard.
        addEventListener('keydown', e => { if (e.code === 'Space') space = performance.now() }, true);
        const look = frame => {
            const e = document.activeElement, isBox = 'value' in e;
            if (e === document.body) return;
            const count = isBox ? e.selectionEnd - e.selectionStart : `${getSelection()}`.length;
            text = (isBox ? e.value : e.textContent).replaceAll('\u00a0', ' ');
            const length = text.length;
            if (text.includes(words[waits.length]))
                waits.push(Math.round(performance.now() - space));
            selected = Math.max(selected, count);
            if (frame && length < longest) short++;
            longest = Math.max(longest, length);
            document.title = `selected ${selected}, ${short} frames with letters missing, ` +
                `corrected after ${waits} ms`;
        };
        for (const event of ['selectionchange', 'keydown', 'input'])
            document.addEventListener(event, () => look(false), true);
        const each = () => { look(true); requestAnimationFrame(each) };
        each();
    </script>"#;
    let _app = run_app("unselected", r#"{"auto_correct":true}"#);
    let reader = Reader::new().unwrap();
    let title = || unsafe {
        let mut title = [0u16; 200];
        let length = GetWindowTextW(GetForegroundWindow(), &mut title) as usize;
        String::from_utf16_lossy(&title[..length])
    };
    let script = include_str!("assets/prosemirror.js");
    let editor = format!(
        "<style>#t{{white-space:pre-wrap}}</style><div id=p></div><script>{script}</script>\
         <script>startEditor(p)</script>"
    );
    for (name, body) in [
        ("unselected-area", "<textarea id=t spellcheck=false></textarea>"),
        ("unselected-div", "<div id=t contenteditable spellcheck=false></div>"),
        ("unselected-editor", editor.as_str()),
    ] {
        let _browser = Browser::open(name, &format!("{body}{LOOK}"));
        wait_for("the browser", || reader.focused().filter(|field| field.is_for_prose()));
        std::thread::sleep(Duration::from_millis(4000));
        type_with_gaps("We recieved teh seperate box. ", &[60, 40, 80]);
        std::thread::sleep(Duration::from_millis(2000));
        let text = reader.focused().map(|field| plain(&field.text)).unwrap_or_default();
        assert_eq!(text, "We received the separate box.", "in {name}");
        if let Some(folder) = std::env::var_os("OOPSKEY_SHOTS") {
            let _ = std::fs::create_dir_all(&folder);
            let _ = std::fs::write(Path::new(&folder).join(format!("{name}.txt")), title());
        }
        assert!(title().starts_with("selected 0,"), "{:?} in {name}", title());
    }
}

/// Discord's message box, again and again, as somebody does who tries it out.
#[test]
fn corrects_in_an_editor_like_the_one_of_discord() {
    let _app = run_app("slate", r#"{"auto_correct":true}"#);
    let reader = Reader::new().unwrap();
    let text = || {
        let text = reader.focused().map(|field| plain(&field.text)).unwrap_or_default();
        text.replace('\u{feff}', "")
    };
    let script = include_str!("assets/slate.js");
    // React only makes it a moment later.
    let focus = "let wait=setInterval(()=>{if(window.t){clearInterval(wait);t.focus()}},50)";
    let body =
        format!("<div id=p></div><script>{script}</script><script>startSlate(p);{focus}</script>");
    let _browser = Browser::open("slate", &body);
    wait_for("the editor", || reader.focused().filter(|field| field.is_for_prose()));
    std::thread::sleep(Duration::from_millis(4000));
    let mut wrong = Vec::new();
    for (round, gaps) in
        [[90, 70, 120], [140, 100, 180], [60, 50, 70], [90, 70, 120]].iter().enumerate()
    {
        for (typed, right) in [
            ("hi thisi s a test. ", "hi this is a test."),
            ("we recieved teh seperate box. ", "we received the separate box."),
            ("teh weather is greatt. ", "the weather is great."),
        ] {
            type_by_hand(typed, gaps);
            std::thread::sleep(Duration::from_millis(1500));
            let now = text();
            if now != right {
                wrong.push(format!("round {round}: {typed:?} became {now:?}"));
            }
            if round % 2 == 0 {
                press(&[VK_CONTROL, VIRTUAL_KEY(b'A' as u16)]);
                tap(VK_DELETE);
            } else {
                for _ in 0..typed.len() + 3 {
                    tap(VK_BACK);
                    std::thread::sleep(Duration::from_millis(20));
                }
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Fast typists leave no gap, and everybody presses Backspace now and then.
#[test]
fn corrects_without_a_pause() {
    let _app = run_app("fast", r#"{"auto_correct":true}"#);
    let reader = Reader::new().unwrap();
    let text = || reader.focused().map(|field| plain(&field.text)).unwrap_or_default();
    let early_ones = std::cell::Cell::new(0);
    let try_it = |name: &str| {
        std::thread::sleep(Duration::from_millis(4000));
        for before in ["", "I received it and then we saw him again. "] {
            type_in("I recievw");
            tap(VK_BACK);
            std::thread::sleep(Duration::from_millis(40));
            type_in("ed it and then we saw him");
            let early = text();
            let wanted = format!("{before}I received it and then");
            // If the app is slow to show what was typed, the word is too far back by now, and waits for
            // a pause.
            early_ones.set(early_ones.get() + early.starts_with(&wanted) as usize);
            type_in(" again. ");
            std::thread::sleep(Duration::from_millis(1500));
            assert_eq!(text(), format!("{wanted} we saw him again."), "in {name}");
        }
    };
    {
        let _host = Host::new(w!("EDIT"), multiline(), "");
        try_it("EDIT");
    }
    let _browser = Browser::open("fast", "<textarea id=t spellcheck=false></textarea>");
    wait_for("the browser", || reader.focused().filter(|field| field.is_for_prose()));
    try_it("textarea");
    assert!(early_ones.get() > 0, "nothing was corrected before the pause");
}

/// People search from the address bar, in words and sentences. Addresses stay as they are.
#[test]
fn corrects_searches_in_the_address_bar() {
    let _app = run_app("address", r#"{"auto_correct":true}"#);
    let _browser = Browser::open_as("", "address", "<textarea id=t>A package.</textarea>");
    let reader = Reader::new().unwrap();
    wait_for("the browser", || package_field(&reader));
    for (typed, wanted) in [
        ("how I recieved my seperate letter ", "how I received my separate letter"),
        ("example.com/recieved teh ", "example.com/recieved teh"),
    ] {
        press(&[VK_CONTROL, VIRTUAL_KEY(b'L' as u16)]);
        std::thread::sleep(Duration::from_millis(1000));
        type_with_gaps(typed, &[90, 60, 120]);
        std::thread::sleep(Duration::from_millis(1500));
        let field = reader.focused().expect("the address bar has the focus");
        let state = (field.caret, field.has_selection);
        assert_eq!(plain(&field.text), wanted, "{:?} {state:?}", field.text);
    }
}

/// Going back over several words while somebody types gets in their way. It waits until they pause.
#[test]
fn goes_far_back_only_in_a_pause() {
    let _app = run_app("far", r#"{"auto_correct":true}"#);
    let reader = Reader::new().unwrap();
    let text = || reader.focused().map(|field| plain(&field.text)).unwrap_or_default();
    let _browser = Browser::open("far", "<textarea id=t spellcheck=false></textarea>");
    wait_for("the browser", || reader.focused().filter(|field| field.is_for_prose()));
    std::thread::sleep(Duration::from_millis(4000));
    type_by_hand("it are not correcting this ", &[90, 120, 70]);
    type_by_hand("because we go on with teh text ", &[90, 120, 70]);
    let early = text();
    assert!(early.starts_with("it are not correcting this because"), "{early:?}");
    std::thread::sleep(Duration::from_millis(3000));
    assert_eq!(text(), "it is not correcting this because we go on with the text");
}

/// Some mistakes only show once the sentence is finished, and the first words are far back by then.
#[test]
fn corrects_grammar_after_a_sentence() {
    const SENTENCES: [(&str, &str); 3] = [
        ("The dog are running. ", "The dog is running."),
        (
            "Ich glaube das er morgen mit seinen Eltern in die Stadt kommt. ",
            "Ich glaube, dass er morgen mit seinen Eltern in die Stadt kommt.",
        ),
        // Without a space at the end, a short rest finishes it.
        ("She drives very careful.", "She drives very carefully."),
    ];
    let _app = run_app("sentence", r#"{"auto_correct":true}"#);
    let reader = Reader::new().unwrap();
    let text = || reader.focused().map(|field| plain(&field.text)).unwrap_or_default();
    let try_it = |name: &str| {
        std::thread::sleep(Duration::from_millis(4000));
        let mut wanted = String::new();
        for (wrong, right) in SENTENCES {
            type_with_gaps(wrong, &[130, 60, 170, 110, 90]);
            wanted = format!("{wanted} {right}").trim_start().to_owned();
            let start = Instant::now();
            while text() != wanted && start.elapsed() < Duration::from_secs(10) {
                std::thread::sleep(Duration::from_millis(100));
            }
            assert_eq!(text(), wanted, "in {name}");
        }
        // The caret is at the end again.
        type_with_gaps(" Good", &[100]);
        std::thread::sleep(Duration::from_millis(1000));
        assert_eq!(text(), format!("{wanted} Good"), "in {name}");
    };
    for (name, class) in [("EDIT", w!("EDIT")), ("RichEdit", w!("RICHEDIT50W"))] {
        let _host = Host::new(class, multiline(), "");
        try_it(name);
    }
    for (name, tag) in [("area", "textarea"), ("div", "div contenteditable")] {
        let close = tag.split(' ').next().unwrap();
        let body = format!("<{tag} id=t spellcheck=false></{close}>");
        let _browser = Browser::open(&format!("sentence-{name}"), &body);
        wait_for("the browser", || reader.focused().filter(|field| field.is_for_prose()));
        try_it(name);
    }
}

/// The settings list what was corrected. What was taken back is not on that list, and what should not
/// be corrected again goes to the ignored ones.
#[test]
fn a_correction_can_be_stopped_for_good() {
    let app = run_app("never", r#"{"auto_correct":true,"theme":"dark"}"#);
    let host = Host::new(w!("EDIT"), multiline(), "");
    std::thread::sleep(Duration::from_millis(5000));
    type_in("I recieved it and ");
    wait_for("the first correction", || host.text().contains("received").then_some(()));
    std::thread::sleep(Duration::from_millis(1000));
    type_in("we beleive it ");
    wait_for("the second correction", || host.text().contains("believe").then_some(()));
    std::thread::sleep(Duration::from_millis(1000));
    wait_for("it to be taken back", || {
        press(&[VK_CONTROL, VIRTUAL_KEY(b'Z' as u16)]);
        std::thread::sleep(Duration::from_millis(500));
        host.text().contains("beleive").then_some(())
    });
    std::thread::sleep(Duration::from_millis(1000));

    drop(host);
    // Starting it again opens the settings.
    let again = Command::new(env!("CARGO_BIN_EXE_oopskey")).env("APPDATA", &app.1).status();
    assert!(again.unwrap().success());
    wait_for("the settings", || shown(w!("OopskeySettings")));
    std::thread::sleep(Duration::from_millis(500));
    let settings = unsafe { FindWindowW(w!("OopskeySettings"), None) }.unwrap();
    let send = |keys: &[VIRTUAL_KEY]| {
        for key in keys {
            let key = WPARAM(key.0 as usize);
            unsafe { PostMessageW(Some(settings), WM_KEYDOWN, key, LPARAM(0)) }.unwrap();
        }
    };
    // To the second page, past the other three and the switch, to the latest correction.
    send(&[VK_TAB, VK_DOWN, VK_TAB, VK_TAB, VK_TAB, VK_TAB, VK_TAB]);
    std::thread::sleep(Duration::from_millis(500));
    screenshot("10-settings-auto-correct.png");
    send(&[VK_SPACE]);
    let ignored = || std::fs::read_to_string(app.1.join("Oopskey/ignored.txt")).unwrap_or_default();
    wait_for("the word to be ignored", || (!ignored().is_empty()).then_some(()));
    assert_eq!(ignored(), "spelling\trecieved\n");
    std::thread::sleep(Duration::from_millis(500));
    screenshot("11-settings-never-again.png");
}
