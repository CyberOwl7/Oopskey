#![cfg(windows)]
use std::process::Command;
use std::time::Duration;

use oopskey::reader::Reader;
use windows::Win32::Foundation::*;
use windows::Win32::System::Com::*;
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::BOOL;

fn wait(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
}

fn tap(key: VIRTUAL_KEY) {
    let event = |flags| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: key, dwFlags: flags, ..Default::default() } },
    };
    unsafe {
        SendInput(&[event(KEYBD_EVENT_FLAGS(0))], size_of::<INPUT>() as i32);
        wait(20);
        SendInput(&[event(KEYEVENTF_KEYUP)], size_of::<INPUT>() as i32);
    }
}

fn type_in(text: &str) {
    for c in text.chars() {
        tap(if c == ' ' { VK_SPACE } else { VIRTUAL_KEY(c.to_ascii_uppercase() as u16) });
        wait(80);
    }
}

unsafe extern "system" fn collect(window: HWND, list: LPARAM) -> BOOL {
    unsafe {
        let mut class = [0u16; 64];
        let n = GetClassNameW(window, &mut class) as usize;
        if IsWindowVisible(window).as_bool()
            && String::from_utf16_lossy(&class[..n]) == "Chrome_WidgetWin_1"
            && GetWindowTextLengthW(window) > 0
        {
            (*(list.0 as *mut Vec<HWND>)).push(window);
        }
        true.into()
    }
}

fn describe(uia: &IUIAutomation) -> String {
    unsafe {
        let e = match uia.GetFocusedElement() {
            Ok(e) => e,
            Err(error) => return format!("no focused element: {error}"),
        };
        let value: Option<IUIAutomationValuePattern> = e.GetCurrentPatternAs(UIA_ValuePatternId).ok();
        let text: Option<IUIAutomationTextPattern> = e.GetCurrentPatternAs(UIA_TextPatternId).ok();
        let body = text.as_ref().and_then(|t| t.DocumentRange().ok()).map(|r| r.GetText(200));
        format!(
            "type {:?} class {:?} name {:?} framework {:?} password {:?} readonly {:?} value {:?} text {:?}",
            e.CurrentControlType().map(|t| t.0),
            e.CurrentClassName(),
            e.CurrentName(),
            e.CurrentFrameworkId(),
            e.CurrentIsPassword(),
            value.as_ref().map(|v| v.CurrentIsReadOnly()),
            value.as_ref().map(|v| v.CurrentValue()),
            body
        )
    }
}

#[test]
fn probe() {
    let name = std::env::var("PROBE").unwrap();
    let data = std::env::temp_dir().join(format!("oopskey-probe-{}", std::process::id()));
    std::fs::create_dir_all(data.join("Oopskey")).unwrap();
    std::fs::write(data.join("Oopskey/settings.json"), r#"{"auto_correct":true}"#).unwrap();
    let mut app =
        Command::new(env!("CARGO_BIN_EXE_oopskey")).env("APPDATA", &data).spawn().unwrap();
    wait(3000);
    let mut windows: Vec<HWND> = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(collect), LPARAM(&raw mut windows as isize));
        println!("{name}: windows {}", windows.len());
        tap(VK_F24);
        if let Some(w) = windows.first() {
            println!("front {:?}", SetForegroundWindow(*w));
        }
    }
    let reader = Reader::new().unwrap();
    let uia: IUIAutomation =
        unsafe { CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER).unwrap() };
    for i in 0..5 {
        println!("{name} {i}: {}", describe(&uia));
        wait(1000);
    }
    type_in("i beleive teh seperate box is here ");
    wait(2500);
    println!("{name} after: {}", describe(&uia));
    println!("{name} reader: {:?}", reader.focused().map(|f| (f.is_for_prose(), f.caret, f.text)));
    let _ = app.kill();
}
