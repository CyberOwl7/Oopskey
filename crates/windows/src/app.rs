//! The interface thread: tray icon, underlines, suggestion card and shortcut.

use std::cell::RefCell;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::mpsc::{Sender, channel};
use std::time::{Duration, Instant};

use oopskey_core::{Settings, Shortcut, Store};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::ValidateRect;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{Error, HSTRING, PCWSTR, Result, w};

use crate::beckon;
use crate::built_in::BuiltIn;
use crate::dialog;
use crate::draw::Theme;
use crate::menu::{Entry, Menu, Pick, Pressed};
use crate::overlay::{self, Overlay};
use crate::popup::{Action, Card, contains};
use crate::settings::{Act, Facts, Page, SettingsWindow};
use crate::system;
use crate::watcher::{Command, Mark, SharedView, View, Watcher};

const WM_VIEW: u32 = WM_APP + 1;
const WM_TRAY: u32 = WM_APP + 2;
/// Another window came to the front of the menu.
const WM_LEFT_MENU: u32 = WM_APP + 3;
/// Oopskey was started again while it runs.
const WM_STARTED_AGAIN: u32 = WM_APP + 4;
/// The spellcheck of other programs was turned off or on, or waits for them.
const WM_BUILT_IN: u32 = WM_APP + 5;
/// In no module of the crate that is used here.
const WM_MOUSELEAVE: u32 = 0x02A3;

const HOVER_TIMER: usize = 1;
const HOVER_TICK: u32 = 60;
/// How long the mouse rests on an underline before the card opens, and off it before it closes.
const HOVER_OPEN: Duration = Duration::from_millis(300);
const HOVER_CLOSE: Duration = Duration::from_millis(450);

const MENU_TIMER: usize = 1;
const MENU_TICK: u32 = 50;
/// How long a field may take to show its mistakes again after the tray menu.
const RETURN: Duration = Duration::from_secs(3);

const KEY_NEXT: i32 = 1;
const KEY_CLOSE: i32 = 2;
/// Row 0 of the card is this hotkey, row 1 the next, and so on.
const KEY_ROW: i32 = 10;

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
    built_in: BuiltIn,
    card: Option<Card>,
    /// The underline the mouse is on, and since when.
    hover: Option<(usize, Instant)>,
    away_since: Option<Instant>,
    menu_window: HWND,
    menu: Option<Menu>,
    /// The window that gets the focus back from the menu.
    before_menu: HWND,
    settings_window: SettingsWindow,
    /// The shortcut is registered, or none is wanted.
    shortcut_works: bool,
    /// The person wants to see the nearest mistake, once its window is in front again.
    wants_nearest: Option<Instant>,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// Runs `f` on the app, unless the app is already busy further up the call stack.
fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    let run = || APP.with(|app| app.try_borrow_mut().ok()?.as_mut().map(f));
    catch_unwind(AssertUnwindSafe(run)).unwrap_or_else(|_| give_up())
}

/// Says that something went wrong and ends the program. Otherwise it would be gone without a word.
fn give_up() -> ! {
    // From here on, messages to its windows find no app.
    let app = APP.with(|app| app.try_borrow_mut().ok().and_then(|mut app| app.take()));
    if let Some(app) = &app {
        app.remove_tray_icon();
        for window in [app.overlay.window, app.popup, app.menu_window] {
            let _ = unsafe { ShowWindow(window, SW_HIDE) };
        }
    }
    show_error("An unexpected error occurred.");
    std::process::exit(1);
}

pub fn show_error(message: &str) {
    let title = "Oopskey has to close";
    let look = Store::new(system::data_folder()).settings().theme;
    if dialog::show(title, message, look).is_ok() {
        return;
    }
    // Plain, but it works when drawing doesn't.
    let text = HSTRING::from(format!("{title}.\n\n{message}"));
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
            if let Ok(running) = FindWindowW(w!("OopskeyMain"), None) {
                let mut process = 0;
                GetWindowThreadProcessId(running, Some(&mut process));
                let _ = AllowSetForegroundWindow(process);
                let _ = PostMessageW(Some(running), WM_STARTED_AGAIN, WPARAM(0), LPARAM(0));
            }
            return Ok(());
        }
        system::forbid_crash_reports(true);

        let store = Store::new(system::data_folder());
        let first_run = !store.dictionary_path().exists();
        let settings = store.settings();
        if first_run {
            store.save_settings(&settings).map_err(|e| Error::new(E_FAIL, e.to_string()))?;
            store.add_word("Oopskey").map_err(|e| Error::new(E_FAIL, e.to_string()))?;
        }

        let icon = icon()?;
        let window = |class, proc, style| window(class, proc, style, WS_POPUP, IDC_HAND, icon);
        let main = window(w!("OopskeyMain"), main_proc, WS_EX_TOOLWINDOW)?;
        let see_through = WS_EX_LAYERED | WS_EX_TRANSPARENT;
        let quiet = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
        let overlay = window(w!("OopskeyOverlay"), plain_proc, quiet | see_through)?;
        let popup = window(w!("OopskeyPopup"), popup_proc, quiet)?;
        let on_top = WS_EX_TOPMOST | WS_EX_TOOLWINDOW;
        let menu_window =
            self::window(w!("OopskeyMenu"), menu_proc, on_top, WS_POPUP, IDC_ARROW, icon)?;
        let settings_window = self::window(
            w!("OopskeySettings"),
            settings_proc,
            WS_EX_APPWINDOW,
            WS_OVERLAPPEDWINDOW,
            IDC_ARROW,
            icon,
        )?;
        let _ = SetWindowTextW(settings_window, w!("Oopskey Settings"));

        let (commands, inbox) = channel();
        let worker_commands = commands.clone();
        let shared = SharedView::default();
        let target = main.0 as isize;
        let (worker_view, worker_store, worker_settings) =
            (shared.clone(), store.clone(), settings.clone());
        std::thread::spawn(move || {
            let notify = Box::new(move || {
                let _ = PostMessageW(Some(HWND(target as *mut _)), WM_VIEW, WPARAM(0), LPARAM(0));
            });
            let work = AssertUnwindSafe(|| {
                let inbox = (worker_commands, inbox);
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

        let notify = move || {
            let main = Some(HWND(target as *mut _));
            let _ = PostMessageW(main, WM_BUILT_IN, WPARAM(0), LPARAM(0));
        };
        let built_in = BuiltIn::start(store.clone(), settings.turn_off_built_in, notify);

        let theme = Theme::current(settings.theme);
        system::color_windows_menus(theme.dark);
        let facts = facts(&settings, &store, false, &built_in);
        let mut app = App {
            main,
            popup,
            overlay: Overlay { window: overlay },
            icon,
            taskbar_created: RegisterWindowMessageW(w!("TaskbarCreated")),
            commands,
            shared,
            view: View::default(),
            store,
            settings,
            paused: false,
            built_in,
            card: None,
            hover: None,
            away_since: None,
            menu_window,
            menu: None,
            before_menu: HWND::default(),
            settings_window: SettingsWindow::new(settings_window, theme, &facts),
            shortcut_works: true,
            wants_nearest: None,
        };
        app.listen_to_shortcut(true);
        app.add_tray_icon(first_run);
        APP.set(Some(app));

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

fn window(
    class: PCWSTR,
    proc: Proc,
    extended: WINDOW_EX_STYLE,
    style: WINDOW_STYLE,
    cursor: PCWSTR,
    icon: HICON,
) -> Result<HWND> {
    unsafe {
        let instance: HINSTANCE = GetModuleHandleW(None)?.into();
        let description = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: if style == WS_POPUP { CS_DROPSHADOW } else { CS_DBLCLKS },
            lpfnWndProc: Some(proc),
            hInstance: instance,
            hCursor: LoadCursorW(None, cursor)?,
            hIcon: icon,
            lpszClassName: class,
            ..Default::default()
        };
        RegisterClassExW(&description);
        let name = w!("Oopskey");
        CreateWindowExW(extended, class, name, style, 0, 0, 0, 0, None, None, Some(instance), None)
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
        WM_TRAY if matches!(lp.0 as u32, WM_RBUTTONUP | WM_LBUTTONUP) => {
            with_app(App::open_tray_menu);
        }
        WM_STARTED_AGAIN => {
            with_app(|app| app.open_settings(None));
        }
        WM_BUILT_IN => {
            with_app(App::show_changes);
        }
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

/// The place of the mouse that a message tells.
fn point(lp: LPARAM) -> (i32, i32) {
    (lp.0 as i16 as i32, (lp.0 >> 16) as i16 as i32)
}

/// How far the wheel was turned, in notches.
fn notches(wp: WPARAM) -> f32 {
    (wp.0 >> 16) as i16 as f32 / WHEEL_DELTA as f32
}

unsafe extern "system" fn popup_proc(w: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let (x, y) = point(lp);
    match m {
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_PAINT => {
            with_app(|app| app.card.as_ref().map(Card::paint));
            let _ = unsafe { ValidateRect(Some(w), None) };
        }
        WM_MOUSEMOVE => {
            with_app(|app| app.card.as_mut().map(|card| card.set_hot(w, card.row_at(x, y))));
        }
        WM_MOUSELEAVE => {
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

unsafe extern "system" fn menu_proc(w: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let (x, y) = point(lp);
    match m {
        WM_PAINT => {
            with_app(|app| app.menu.as_ref().map(Menu::paint));
            let _ = unsafe { ValidateRect(Some(w), None) };
        }
        WM_MOUSEMOVE => {
            with_app(|app| app.menu.as_mut().map(|menu| menu.hover(Some((x, y)))));
        }
        WM_MOUSELEAVE => {
            with_app(|app| app.menu.as_mut().map(|menu| menu.hover(None)));
        }
        WM_MOUSEWHEEL => {
            with_app(|app| app.menu.as_mut().map(|menu| menu.wheel(notches(wp))));
        }
        WM_LBUTTONUP | WM_RBUTTONUP => {
            with_app(|app| {
                let pick = app.menu.as_ref().and_then(|menu| menu.click(x, y));
                pick.map(|pick| app.picked(pick))
            });
        }
        WM_KEYDOWN => {
            with_app(|app| {
                let key = VIRTUAL_KEY(wp.0 as u16);
                match app.menu.as_mut().map(|menu| menu.key(key)) {
                    Some(Pressed::Closed) => app.close_menu(),
                    Some(Pressed::Picked(pick)) => app.picked(pick),
                    _ => {}
                }
            });
        }
        // The menu itself may be busy now, for example because it is just being closed.
        WM_ACTIVATE if wp.0 as u32 & 0xFFFF == WA_INACTIVE => unsafe {
            let _ = PostMessageW(Some(w), WM_LEFT_MENU, WPARAM(0), LPARAM(0));
        },
        WM_LEFT_MENU if unsafe { GetForegroundWindow() } != w => {
            with_app(App::close_menu);
        }
        WM_TIMER => {
            with_app(App::close_menu_on_click_elsewhere);
        }
        _ => return unsafe { DefWindowProcW(w, m, wp, lp) },
    }
    LRESULT(0)
}

unsafe extern "system" fn settings_proc(w: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let key = VIRTUAL_KEY(wp.0 as u16);
    match m {
        WM_PAINT => {
            with_app(|app| app.settings_window.paint());
            let _ = unsafe { ValidateRect(Some(w), None) };
        }
        WM_ERASEBKGND => return LRESULT(1),
        WM_SIZE | WM_SETFOCUS | WM_KILLFOCUS => {
            with_app(|app| app.settings_window.paint());
        }
        WM_GETMINMAXINFO => {
            let scale = system::window_scale(w);
            let limits = unsafe { &mut *(lp.0 as *mut MINMAXINFO) };
            limits.ptMinTrackSize = POINT { x: (720.0 * scale) as i32, y: (420.0 * scale) as i32 };
        }
        WM_DPICHANGED => unsafe {
            let area = &*(lp.0 as *const RECT);
            let (width, height) = (area.right - area.left, area.bottom - area.top);
            let flags = SWP_NOZORDER | SWP_NOACTIVATE;
            let _ = SetWindowPos(w, None, area.left, area.top, width, height, flags);
        },
        WM_MOUSEMOVE => {
            with_app(|app| app.settings_window.mouse_moved(Some(point(lp))));
        }
        WM_MOUSELEAVE => {
            with_app(|app| app.settings_window.mouse_moved(None));
        }
        WM_MOUSEWHEEL => {
            with_app(|app| app.settings_window.wheel(notches(wp)));
        }
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            let twice = m == WM_LBUTTONDBLCLK;
            with_app(|app| app.settings_window.mouse_down(point(lp), twice));
        }
        WM_LBUTTONUP => {
            with_app(|app| {
                let facts = app.facts();
                let act = app.settings_window.mouse_up(point(lp), &facts);
                act.map(|act| app.act(act))
            });
        }
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            let taken = with_app(|app| {
                let facts = app.facts();
                let taken = app.settings_window.key(key, &facts)?;
                if let Some(act) = taken {
                    app.act(act);
                }
                Some(())
            });
            if taken.flatten().is_none() {
                return unsafe { DefWindowProcW(w, m, wp, lp) };
            }
        }
        WM_CHAR => {
            with_app(|app| app.settings_window.character(wp.0 as u16));
        }
        WM_ACTIVATE => {
            with_app(|app| {
                let facts = app.facts();
                // This also shows what changed in the meantime, such as a dictionary edited by hand.
                let act = app.settings_window.stop_recording(&facts);
                act.map(|act| app.act(act))
            });
            return unsafe { DefWindowProcW(w, m, wp, lp) };
        }
        WM_SETTINGCHANGE | WM_DWMCOLORIZATIONCOLORCHANGED => {
            with_app(App::show_changes);
        }
        WM_CLOSE => unsafe {
            let _ = ShowWindow(w, SW_HIDE);
        },
        _ => return unsafe { DefWindowProcW(w, m, wp, lp) },
    }
    LRESULT(0)
}

fn facts(settings: &Settings, store: &Store, paused: bool, built_in: &BuiltIn) -> Facts {
    Facts {
        settings: settings.clone(),
        paused,
        words: store.words(),
        ignored: store.ignored(),
        startup: system::starts_with_windows(),
        beckon: beckon::state(),
        left: built_in.left(),
        folder: store.folder().display().to_string(),
    }
}

/// A program's name without its ending.
pub fn short_name(app: &str) -> &str {
    let stem = app.len().saturating_sub(4);
    match app.get(stem..) {
        Some(ending) if ending.eq_ignore_ascii_case(".exe") => &app[..stem],
        _ => app,
    }
}

fn open_file(path: &std::path::Path) {
    unsafe {
        ShellExecuteW(None, w!("open"), &HSTRING::from(path), None, None, SW_SHOWNORMAL);
    }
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
        if let Some(since) = self.wants_nearest {
            let is_there = self.view.marks.iter().any(|mark| !mark.rects.is_empty())
                || !self.view.knows_positions && !self.view.marks.is_empty();
            if is_there || since.elapsed() > RETURN {
                self.wants_nearest = None;
            }
            if is_there && since.elapsed() <= RETURN {
                self.open_next();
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
        let mut card = Card::new(
            self.view.generation,
            index,
            mark.issue.clone(),
            by_key,
            self.view.caret,
            self.popup,
            Theme::current(self.settings.theme),
        );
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

    fn facts(&self) -> Facts {
        facts(&self.settings, &self.store, self.paused, &self.built_in)
    }

    /// Registers the shortcut, or lets go of it.
    fn listen_to_shortcut(&mut self, on: bool) {
        let main = Some(self.main);
        unsafe {
            let _ = UnregisterHotKey(main, KEY_NEXT);
            let Some(shortcut) = Shortcut::parse(&self.settings.shortcut).filter(|_| on) else {
                self.shortcut_works = true;
                return;
            };
            let held = [
                (shortcut.ctrl, MOD_CONTROL),
                (shortcut.alt, MOD_ALT),
                (shortcut.shift, MOD_SHIFT),
            ];
            let held = held.iter().filter(|(on, _)| *on).fold(HOT_KEY_MODIFIERS(0), |a, b| a | b.1);
            self.shortcut_works = RegisterHotKey(main, KEY_NEXT, held, shortcut.key).is_ok();
        }
    }

    fn open_tray_menu(&mut self) {
        let settings = &self.settings;
        let mut entries = vec![Entry::new(Pick::Check, "Check my typing").checked(!self.paused)];
        let app = self.view.app.clone();
        if !app.is_empty() {
            let label = format!("Check in {}", short_name(&app));
            let is_on = !settings.is_excluded(&app);
            entries.push(Entry::new(Pick::App(app), &label).checked(is_on));
        }
        entries.extend([
            Entry::new(Pick::Auto, "Correct mistakes automatically").checked(settings.auto_correct),
            Entry::line(),
            Entry::new(Pick::Nearest, "Fix nearest mistake")
                .icon('\u{E70F}')
                .keys(&settings.shortcut),
            Entry::new(Pick::Dictionary, "Dictionary").icon('\u{E82D}'),
            Entry::new(Pick::Settings, "Settings").icon('\u{E713}'),
            Entry::line(),
            Entry::new(Pick::Quit, "Quit Oopskey").icon('\u{E7E8}'),
        ]);
        self.open_menu(entries);
    }

    fn open_menu(&mut self, entries: Vec<Entry>) {
        self.close_card();
        let mut mouse = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut mouse);
            if self.menu.is_none() {
                self.before_menu = GetForegroundWindow();
            }
            SetTimer(Some(self.menu_window), MENU_TIMER, MENU_TICK, None);
        }
        let theme = Theme::current(self.settings.theme);
        self.menu = Some(Menu::open(self.menu_window, entries, theme, mouse));
    }

    fn close_menu(&mut self) {
        if self.menu.take().is_none() {
            return;
        }
        unsafe {
            let _ = KillTimer(Some(self.menu_window), MENU_TIMER);
            if GetForegroundWindow() == self.menu_window {
                let _ = SetForegroundWindow(self.before_menu);
            }
            let _ = ShowWindow(self.menu_window, SW_HIDE);
        }
    }

    /// Windows does not always let the menu have the focus, and then never says that it lost it.
    fn close_menu_on_click_elsewhere(&mut self) {
        let (mut mouse, mut area) = (POINT::default(), RECT::default());
        let is_pressed = [VK_LBUTTON, VK_RBUTTON]
            .iter()
            .any(|button| unsafe { GetAsyncKeyState(button.0 as i32) } < 0);
        let is_known = unsafe {
            GetCursorPos(&mut mouse).is_ok() && GetWindowRect(self.menu_window, &mut area).is_ok()
        };
        if is_pressed && is_known && !contains(&area, mouse) {
            self.close_menu();
        }
    }

    fn picked(&mut self, pick: Pick) {
        // Only the window in front may bring another one there, so the settings open before the
        // menu gives the focus back.
        match pick {
            Pick::Dictionary => self.open_settings(Some(Page::Dictionary)),
            Pick::Settings => self.open_settings(None),
            _ => {}
        }
        self.close_menu();
        match pick {
            Pick::Check => self.act(Act::Check),
            Pick::Auto => self.act(Act::Auto),
            Pick::App(app) | Pick::Exclude(app) => {
                self.change_settings(|s| s.toggle_excluded(&app));
                self.show_changes();
            }
            Pick::Nearest => {
                // The mistakes show again once their window has the focus back.
                self.wants_nearest = Some(Instant::now());
                let _ = unsafe { SetForegroundWindow(HWND(self.view.window as *mut _)) };
                self.refresh();
            }
            Pick::Dictionary | Pick::Settings => {}
            Pick::Quit => unsafe {
                // Not at once: the app is in use here, and the icon in the tray has to go too.
                let _ = PostMessageW(Some(self.main), WM_CLOSE, WPARAM(0), LPARAM(0));
            },
        }
    }

    fn open_settings(&mut self, page: Option<Page>) {
        let facts = self.facts();
        if let Some(page) = page {
            self.settings_window.open_page(page, &facts);
        }
        if !self.shortcut_works {
            let taken = format!("Another app already uses {}", self.settings.shortcut);
            self.settings_window.trouble = Some(taken);
        }
        self.settings_window.update(&facts, Theme::current(self.settings.theme));
        self.settings_window.show();
    }

    /// Makes the settings show what has changed, here or in Windows.
    fn show_changes(&mut self) {
        let theme = Theme::current(self.settings.theme);
        system::color_windows_menus(theme.dark);
        let facts = self.facts();
        self.settings_window.update(&facts, theme);
    }

    /// Does what the person wants in the settings.
    fn act(&mut self, act: Act) {
        let waits_for_keys = act == Act::Record(true);
        match act {
            Act::Check => {
                self.paused = !self.paused;
                let _ = self.commands.send(Command::Pause(self.paused));
                let _ = unsafe { Shell_NotifyIconW(NIM_MODIFY, &self.tray_data()) };
            }
            Act::German => self.change_settings(|s| s.german = !s.german),
            Act::English => self.change_settings(|s| s.english = !s.english),
            Act::Unsure => self.change_settings(|s| s.unsure_suggestions = !s.unsure_suggestions),
            Act::Auto => self.change_settings(|s| s.auto_correct = !s.auto_correct),
            Act::BuiltIn => {
                self.change_settings(|s| s.turn_off_built_in = !s.turn_off_built_in);
                self.built_in.turn_off(self.settings.turn_off_built_in);
            }
            Act::Games => self.change_settings(|s| s.pause_in_games = !s.pause_in_games),
            Act::Startup => system::set_starts_with_windows(!system::starts_with_windows()),
            Act::Look(look) => self.change_settings(|s| s.theme = look),
            Act::Record(_) => {}
            Act::Shortcut(shortcut) => {
                let text = shortcut.map(|s| s.to_string()).unwrap_or_default();
                let old = std::mem::replace(&mut self.settings.shortcut, text.clone());
                self.listen_to_shortcut(true);
                if self.shortcut_works {
                    self.change_settings(|_| {});
                } else {
                    self.settings.shortcut = old;
                    let taken = format!("Another app already uses {text}");
                    self.settings_window.trouble = Some(taken);
                }
            }
            Act::PickApp => {
                let mut apps = system::running_programs();
                apps.retain(|app| !self.settings.is_excluded(app));
                let entry = |app: &String| Entry::new(Pick::Exclude(app.clone()), short_name(app));
                let entries: Vec<Entry> = apps.iter().map(entry).collect();
                if !entries.is_empty() {
                    self.open_menu(entries);
                }
                return;
            }
            Act::Include(app) => self.change_settings(|s| s.toggle_excluded(&app)),
            Act::AddWord(word) => {
                let _ = self.store.add_word(&word);
                let _ = self.commands.send(Command::Reload);
            }
            Act::RemoveWord(word) => {
                let _ = self.store.remove_word(&word);
                let _ = self.commands.send(Command::Reload);
            }
            Act::StopIgnoring(key) => {
                let _ = self.store.stop_ignoring(&key);
                let _ = self.commands.send(Command::Reload);
            }
            Act::OpenDictionary => {
                // Nothing can open a file that someone has deleted.
                if !self.store.dictionary_path().exists() {
                    let _ = self.store.add_word("Oopskey");
                }
                open_file(&self.store.dictionary_path());
            }
            Act::OpenFolder => open_file(self.store.folder()),
        }
        self.listen_to_shortcut(!waits_for_keys);
        self.show_changes();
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
