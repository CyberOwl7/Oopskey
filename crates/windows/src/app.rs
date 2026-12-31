//! The interface thread: tray icon, underlines, suggestion card and shortcut.

use std::cell::RefCell;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::mpsc::{Sender, channel};
use std::time::{Duration, Instant};

use oopskey_core::{Settings, Store};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::HBRUSH;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{Error, HSTRING, PCWSTR, Result, w};

use crate::beckon::{self, Answer};
use crate::overlay::{self, Overlay};
use crate::popup::{Action, Card, contains};
use crate::system;
use crate::watcher::{Command, Mark, SharedView, View, Watcher};

const WM_VIEW: u32 = WM_APP + 1;
const WM_TRAY: u32 = WM_APP + 2;

const HOVER_TIMER: usize = 1;
const HOVER_TICK: u32 = 60;
/// How long the mouse rests on an underline before the card opens, and off it before it closes.
const HOVER_OPEN: Duration = Duration::from_millis(300);
const HOVER_CLOSE: Duration = Duration::from_millis(450);

const KEY_NEXT: i32 = 1;
const KEY_CLOSE: i32 = 2;
/// Row 0 of the card is this hotkey, row 1 the next, and so on.
const KEY_ROW: i32 = 10;

const MENU_PAUSE: usize = 1;
const MENU_NEXT: usize = 2;
const MENU_APP: usize = 3;
const MENU_UNSURE: usize = 4;
const MENU_DICTIONARY: usize = 5;
const MENU_STARTUP: usize = 6;
const MENU_QUIT: usize = 7;
const MENU_GERMAN: usize = 8;
const MENU_ENGLISH: usize = 9;
const MENU_AUTO: usize = 10;
const MENU_GAMES: usize = 11;

struct App {
    main: HWND,
    popup: HWND,
    overlay: Overlay,
    icon: HICON,
    taskbar_created: u32,
    commands: Sender<Command>,
    shared: SharedView,
    view: View,
    store: Store,
    settings: Settings,
    paused: bool,
    card: Option<Card>,
    /// The underline the mouse is on, and since when.
    hover: Option<(usize, Instant)>,
    away_since: Option<Instant>,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// Runs `f` on the app, unless the app is already busy further up the call stack.
fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|app| app.try_borrow_mut().ok()?.as_mut().map(f))
}

pub fn show_error(message: &str) {
    let text = HSTRING::from(format!("Oopskey has to close.\n\n{message}"));
    unsafe {
        MessageBoxW(None, &text, w!("Oopskey"), MB_OK | MB_ICONERROR);
    }
}

pub fn run() -> Result<()> {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        // Held until the process ends. A second copy would draw every underline twice.
        let _only_one = CreateMutexW(None, false, w!("Local\\OopskeyIsRunning"))?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            return Ok(());
        }

        let store = Store::new(system::data_folder());
        let first_run = !store.dictionary_path().exists();
        let settings = store.settings();
        if first_run {
            store.save_settings(&settings).map_err(|e| Error::new(E_FAIL, e.to_string()))?;
            store.add_word("Oopskey").map_err(|e| Error::new(E_FAIL, e.to_string()))?;
        }

        let main = window(w!("OopskeyMain"), main_proc, WS_EX_TOOLWINDOW)?;
        let see_through = WS_EX_LAYERED | WS_EX_TRANSPARENT;
        let quiet = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
        let overlay = window(w!("OopskeyOverlay"), plain_proc, quiet | see_through)?;
        let popup = window(w!("OopskeyPopup"), popup_proc, quiet)?;

        let (commands, inbox) = channel();
        let shared = SharedView::default();
        let target = main.0 as isize;
        let (worker_view, worker_store, worker_settings) =
            (shared.clone(), store.clone(), settings.clone());
        std::thread::spawn(move || {
            let notify = Box::new(move || {
                let _ = PostMessageW(Some(HWND(target as *mut _)), WM_VIEW, WPARAM(0), LPARAM(0));
            });
            let work = AssertUnwindSafe(|| {
                Watcher::run(inbox, worker_view, worker_store, worker_settings, notify)
            });
            // Without this thread nothing gets checked, so don't sit in the tray as if it did.
            let problem = match catch_unwind(work) {
                Ok(Ok(())) => return,
                Ok(Err(error)) => error.to_string(),
                Err(_) => "An unexpected error occurred.".to_owned(),
            };
            show_error(&problem);
            let _ = PostMessageW(Some(HWND(target as *mut _)), WM_CLOSE, WPARAM(0), LPARAM(0));
        });

        let app = App {
            main,
            popup,
            overlay: Overlay { window: overlay },
            icon: icon()?,
            taskbar_created: RegisterWindowMessageW(w!("TaskbarCreated")),
            commands,
            shared,
            view: View::default(),
            store,
            settings,
            paused: false,
            card: None,
            hover: None,
            away_since: None,
        };
        app.add_tray_icon(first_run);
        APP.set(Some(app));
        let _ = RegisterHotKey(Some(main), KEY_NEXT, MOD_CONTROL | MOD_ALT, b'O' as u32);

        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
        with_app(|app| app.remove_tray_icon());
        Ok(())
    }
}

type Proc = unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT;

fn window(class: PCWSTR, proc: Proc, style: WINDOW_EX_STYLE) -> Result<HWND> {
    unsafe {
        let instance: HINSTANCE = GetModuleHandleW(None)?.into();
        let description = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_DROPSHADOW,
            lpfnWndProc: Some(proc),
            hInstance: instance,
            hCursor: LoadCursorW(None, IDC_HAND)?,
            hbrBackground: HBRUSH::default(),
            lpszClassName: class,
            ..Default::default()
        };
        RegisterClassExW(&description);
        let name = w!("Oopskey");
        CreateWindowExW(style, class, name, WS_POPUP, 0, 0, 0, 0, None, None, Some(instance), None)
    }
}

fn icon() -> Result<HICON> {
    let png = include_bytes!("../assets/oopskey-32.png");
    unsafe { CreateIconFromResourceEx(png, true, 0x0003_0000, 32, 32, LR_DEFAULTCOLOR) }
}

unsafe extern "system" fn plain_proc(w: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe { DefWindowProcW(w, m, wp, lp) }
}

unsafe extern "system" fn main_proc(w: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match m {
        WM_VIEW => {
            with_app(App::refresh);
        }
        WM_TIMER => {
            with_app(App::follow_mouse);
        }
        WM_HOTKEY => {
            with_app(|app| app.hotkey(wp.0 as i32));
        }
        WM_TRAY if matches!(lp.0 as u32, WM_RBUTTONUP | WM_LBUTTONUP) => show_menu(w),
        WM_DESTROY => unsafe { PostQuitMessage(0) },
        _ => {
            if with_app(|app| app.taskbar_created) == Some(m) {
                with_app(|app| app.add_tray_icon(false));
            }
            return unsafe { DefWindowProcW(w, m, wp, lp) };
        }
    }
    LRESULT(0)
}

unsafe extern "system" fn popup_proc(w: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let (x, y) = (lp.0 as i16 as i32, (lp.0 >> 16) as i16 as i32);
    match m {
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_PAINT => {
            let painted = with_app(|app| app.card.as_ref().map(|card| card.paint(w)));
            if painted.flatten().is_none() {
                return unsafe { DefWindowProcW(w, m, wp, lp) };
            }
        }
        WM_MOUSEMOVE => {
            with_app(|app| app.card.as_mut().map(|card| card.set_hot(w, card.row_at(x, y))));
        }
        // WM_MOUSELEAVE, which the crate keeps in an unrelated module.
        0x02A3 => {
            with_app(|app| app.card.as_mut().map(|card| card.set_hot(w, None)));
        }
        WM_LBUTTONUP => {
            with_app(|app| {
                let row = app.card.as_ref().and_then(|card| card.row_at(x, y));
                row.map(|row| app.pick(row))
            });
        }
        _ => return unsafe { DefWindowProcW(w, m, wp, lp) },
    }
    LRESULT(0)
}

impl App {
    /// Takes over what the worker found.
    fn refresh(&mut self) {
        let next = self.shared.lock().unwrap().clone();
        let is_over = |card: &Card| {
            card.generation != next.generation || (card.by_key && card.caret != next.caret)
        };
        if self.card.as_ref().is_some_and(is_over) {
            self.close_card();
        }
        self.view = next;
        self.overlay.draw(&self.view);
        unsafe {
            if self.view.marks.is_empty() {
                let _ = KillTimer(Some(self.main), HOVER_TIMER);
                self.hover = None;
            } else {
                SetTimer(Some(self.main), HOVER_TIMER, HOVER_TICK, None);
            }
        }
    }

    /// Opens the card when the mouse rests on an underline, and closes it when it leaves.
    fn follow_mouse(&mut self) {
        let mut mouse = POINT::default();
        if unsafe { GetCursorPos(&mut mouse) }.is_err() {
            return;
        }
        let under = self.mark_at(mouse);
        if let Some(card) = &self.card {
            let mut area = RECT::default();
            let _ = unsafe { GetWindowRect(self.popup, &mut area) };
            // The gap between the word and the card counts as part of the card.
            area.top -= 10;
            area.bottom += 10;
            if card.by_key || contains(&area, mouse) || under == Some(card.index) {
                self.away_since = None;
                return;
            }
            let since = *self.away_since.get_or_insert_with(Instant::now);
            if since.elapsed() >= HOVER_CLOSE {
                self.close_card();
            }
            return;
        }
        match (under, self.hover) {
            (Some(index), Some((old, since))) if index == old => {
                if since.elapsed() >= HOVER_OPEN {
                    self.open_card(index, false);
                }
            }
            (Some(index), _) => self.hover = Some((index, Instant::now())),
            (None, _) => self.hover = None,
        }
    }

    fn mark_at(&self, point: POINT) -> Option<usize> {
        if overlay::badge(&self.view).is_some_and(|badge| contains(&badge, point)) {
            return Some(0);
        }
        let hit = |mark: &Mark| {
            mark.rects.iter().any(|r| contains(&RECT { bottom: r.bottom + 4, ..*r }, point))
        };
        self.view.marks.iter().position(hit)
    }

    fn open_card(&mut self, index: usize, by_key: bool) {
        self.close_card();
        let Some(mark) = self.view.marks.get(index) else {
            return;
        };
        let Some(anchor) = mark.rects.last().copied().or(overlay::badge(&self.view)) else {
            return;
        };
        let mut card =
            Card::new(self.view.generation, index, mark.issue.clone(), by_key, self.view.caret);
        card.open(self.popup, anchor);
        if by_key {
            let main = Some(self.main);
            unsafe {
                let _ = RegisterHotKey(main, KEY_CLOSE, HOT_KEY_MODIFIERS(0), VK_ESCAPE.0 as u32);
                for row in 0..card.row_count().min(9) {
                    let digit = b'1' as u32 + row as u32;
                    let _ = RegisterHotKey(main, KEY_ROW + row as i32, HOT_KEY_MODIFIERS(0), digit);
                }
            }
        }
        self.card = Some(card);
        self.away_since = None;
    }

    fn close_card(&mut self) {
        let Some(card) = self.card.take() else {
            return;
        };
        self.hover = None;
        unsafe {
            let _ = ShowWindow(self.popup, SW_HIDE);
            if card.by_key {
                let _ = UnregisterHotKey(Some(self.main), KEY_CLOSE);
                for row in 0..9 {
                    let _ = UnregisterHotKey(Some(self.main), KEY_ROW + row);
                }
            }
        }
    }

    fn hotkey(&mut self, key: i32) {
        match key {
            KEY_NEXT => self.open_next(),
            KEY_CLOSE => self.close_card(),
            row => self.pick((row - KEY_ROW) as usize),
        }
    }

    /// Opens the mistake nearest the caret, or the one before it when that is already open.
    fn open_next(&mut self) {
        let shown: Vec<usize> = (0..self.view.marks.len())
            .filter(|&i| !self.view.knows_positions || !self.view.marks[i].rects.is_empty())
            .collect();
        let caret = self.view.caret.unwrap_or(usize::MAX);
        let distance = |i: &usize| self.view.marks[*i].issue.end.abs_diff(caret);
        let next = match &self.card {
            Some(card) => {
                let before = shown.iter().rev().find(|&&i| i < card.index);
                before.or(shown.last()).copied()
            }
            None => shown.into_iter().min_by_key(distance),
        };
        if let Some(index) = next {
            self.open_card(index, true);
        }
    }

    fn pick(&mut self, row: usize) {
        let Some(card) = &self.card else {
            return;
        };
        let (generation, index, issue) = (card.generation, card.index, card.issue.clone());
        let command = match card.action(row) {
            Some(Action::Fix(replacement)) => Command::Fix { generation, index, replacement },
            Some(Action::Learn) => Command::Learn(issue.text),
            Some(Action::Ignore) => Command::Ignore(issue),
            None => return,
        };
        self.close_card();
        let _ = self.commands.send(command);
    }

    fn change_settings(&mut self, change: impl FnOnce(&mut Settings)) {
        change(&mut self.settings);
        let _ = self.store.save_settings(&self.settings);
        let _ = self.commands.send(Command::Configure(self.settings.clone()));
    }

    fn tray_data(&self) -> NOTIFYICONDATAW {
        let mut data = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.main,
            uID: 1,
            uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
            uCallbackMessage: WM_TRAY,
            hIcon: self.icon,
            ..Default::default()
        };
        let tip = if self.paused { "Oopskey (paused)" } else { "Oopskey" };
        copy_text(&mut data.szTip, tip);
        data
    }

    fn add_tray_icon(&self, welcome: bool) {
        let mut data = self.tray_data();
        if welcome {
            data.uFlags |= NIF_INFO;
            copy_text(&mut data.szInfoTitle, "Oopskey is checking your typing");
            copy_text(
                &mut data.szInfo,
                "Rest the mouse on an underlined word for suggestions, or press Ctrl+Alt+O. \
                 Your text never leaves this PC.",
            );
        }
        unsafe {
            let _ = Shell_NotifyIconW(NIM_ADD, &data);
        }
    }

    fn remove_tray_icon(&self) {
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &self.tray_data());
        }
    }
}

fn copy_text(target: &mut [u16], text: &str) {
    let room = target.len() - 1;
    for (to, from) in target.iter_mut().zip(text.encode_utf16().take(room)) {
        *to = from;
    }
}

/// The tray menu. Windows runs its own message loop while the menu is open, so the app must not
/// stay borrowed during that time.
fn show_menu(window: HWND) {
    let Some((paused, settings, app)) =
        with_app(|app| (app.paused, app.settings.clone(), app.view.app.clone()))
    else {
        return;
    };
    let ticked = |on: bool| if on { MF_STRING | MF_CHECKED } else { MF_STRING };
    let picked = unsafe {
        let Ok(menu) = CreatePopupMenu() else {
            return;
        };
        let _ = AppendMenuW(menu, ticked(!paused), MENU_PAUSE, w!("Check my typing"));
        if !app.is_empty() {
            let name = app.strip_suffix(".exe").unwrap_or(&app);
            let label = HSTRING::from(format!("Check in {}", name.replace('&', "&&")));
            let _ = AppendMenuW(menu, ticked(!settings.is_excluded(&app)), MENU_APP, &label);
        }
        match beckon::state() {
            Answer::NotRunning => {}
            Answer::TooOld => {
                let label = w!("Pause in games (needs a newer Beckon)");
                let _ = AppendMenuW(menu, MF_STRING | MF_GRAYED, MENU_GAMES, label);
            }
            _ => {
                let games = ticked(settings.pause_in_games);
                let _ = AppendMenuW(menu, games, MENU_GAMES, w!("Pause in games"));
            }
        }
        let auto = ticked(settings.auto_correct);
        let _ = AppendMenuW(menu, auto, MENU_AUTO, w!("Correct mistakes automatically"));
        let _ = AppendMenuW(menu, MF_STRING, MENU_NEXT, w!("Fix nearest mistake\tCtrl+Alt+O"));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
        let _ = AppendMenuW(menu, ticked(settings.german), MENU_GERMAN, w!("German"));
        let _ = AppendMenuW(menu, ticked(settings.english), MENU_ENGLISH, w!("English"));
        let unsure = ticked(settings.unsure_suggestions);
        let _ = AppendMenuW(menu, unsure, MENU_UNSURE, w!("Also show unsure suggestions"));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
        let _ = AppendMenuW(menu, MF_STRING, MENU_DICTIONARY, w!("Edit my dictionary"));
        let startup = ticked(system::starts_with_windows());
        let _ = AppendMenuW(menu, startup, MENU_STARTUP, w!("Start with Windows"));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
        let _ = AppendMenuW(menu, MF_STRING, MENU_QUIT, w!("Quit Oopskey"));

        let mut mouse = POINT::default();
        let _ = GetCursorPos(&mut mouse);
        // Without this, the menu would stay open when the person clicks elsewhere.
        let _ = SetForegroundWindow(window);
        let flags = TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON;
        let picked = TrackPopupMenu(menu, flags, mouse.x, mouse.y, None, window, None);
        let _ = DestroyMenu(menu);
        picked.0 as usize
    };
    match picked {
        MENU_PAUSE => {
            with_app(|app| {
                app.paused = !app.paused;
                let _ = app.commands.send(Command::Pause(app.paused));
                let _ = unsafe { Shell_NotifyIconW(NIM_MODIFY, &app.tray_data()) };
            });
        }
        MENU_NEXT => {
            with_app(App::open_next);
        }
        MENU_APP => {
            with_app(|state| state.change_settings(|s| s.toggle_excluded(&app)));
        }
        MENU_GERMAN => {
            with_app(|app| app.change_settings(|s| s.german = !s.german));
        }
        MENU_ENGLISH => {
            with_app(|app| app.change_settings(|s| s.english = !s.english));
        }
        MENU_AUTO => {
            with_app(|app| app.change_settings(|s| s.auto_correct = !s.auto_correct));
        }
        MENU_GAMES => {
            with_app(|app| app.change_settings(|s| s.pause_in_games = !s.pause_in_games));
        }
        MENU_UNSURE => {
            with_app(|app| {
                app.change_settings(|s| s.unsure_suggestions = !s.unsure_suggestions);
            });
        }
        MENU_DICTIONARY => {
            let path = with_app(|app| app.store.dictionary_path()).unwrap_or_default();
            let path = HSTRING::from(path.as_path());
            unsafe {
                ShellExecuteW(None, w!("open"), &path, None, None, SW_SHOWNORMAL);
            }
        }
        MENU_STARTUP => system::set_starts_with_windows(!system::starts_with_windows()),
        MENU_QUIT => unsafe {
            let _ = DestroyWindow(window);
        },
        _ => {}
    }
}
