//! Alt+Tab with a live picture of every window. How it chooses, orders and
//! closes windows, and the shape of its grid, follow Smooth
//! (https://github.com/fursonek/smooth, GPL-3.0-only).

use crate::apps::{self, OpenWindow};
use crate::{theme, wide};
use std::cell::{Cell, RefCell};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering::Relaxed};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::HiDpi::GetDpiForSystem;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

const STEP: u32 = WM_APP + 1;
const DONE: u32 = WM_APP + 2;
const CANCEL: u32 = WM_APP + 3;
const MOVE: u32 = WM_APP + 4;
const CLOSE: u32 = WM_APP + 5;
/// A letter or digit typed to filter, or zero to take one back.
const TYPE: u32 = WM_APP + 6;

const SHOW_TIMER: usize = 1;
const ALT_TIMER: usize = 2;
/// Marks the key slipped in by this program.
const OURS: usize = 0x4744_5357;
const PAD: f32 = 16.0;
const HEAD: f32 = 32.0;

static WINDOW: AtomicIsize = AtomicIsize::new(0);
static THREAD: AtomicU32 = AtomicU32::new(0);
static SWITCHING: AtomicBool = AtomicBool::new(false);
/// Windows by when they were used, the last one first.
static RECENT: Mutex<Vec<isize>> = Mutex::new(Vec::new());

// ---- the keys ----

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Command {
    /// Alt+Tab; true goes backwards.
    Step(bool),
    Done,
    Cancel,
    /// Columns and rows.
    Move(i32, i32),
    Close,
    Type(u8),
    Erase,
}

#[derive(Clone, Copy, Default)]
struct Held {
    alt: bool,
    ctrl: bool,
    win: bool,
    shift: bool,
}

/// What one key does: whether Windows is kept from seeing it, and what the
/// switcher is told.
fn decide(vk: u16, down: bool, held: Held, switching: bool) -> (bool, Option<Command>) {
    let key = VIRTUAL_KEY(vk);
    if matches!(key, VK_MENU | VK_LMENU | VK_RMENU) {
        // Alt itself always reaches Windows.
        return (false, (!down && switching).then_some(Command::Done));
    }
    if !down {
        return (false, None);
    }
    // Ctrl+Alt+Tab, AltGr and Win shortcuts stay with Windows.
    if key == VK_TAB && held.alt && !held.ctrl && !held.win {
        return (true, Some(Command::Step(held.shift)));
    }
    if !switching || !held.alt {
        return (false, None);
    }
    let command = match key {
        VK_ESCAPE => Command::Cancel,
        VK_RETURN => Command::Done,
        VK_LEFT => Command::Move(-1, 0),
        VK_RIGHT => Command::Move(1, 0),
        VK_UP => Command::Move(0, -1),
        VK_DOWN => Command::Move(0, 1),
        VK_DELETE => Command::Close,
        VK_BACK => Command::Erase,
        _ if matches!(vk, 0x30..=0x39 | 0x41..=0x5A | 0x20) => Command::Type(vk as u8),
        _ => return (false, None),
    };
    (true, Some(command))
}

thread_local! {
    /// Keys whose press never reached Windows, so their release must not either.
    static EATEN: RefCell<[bool; 256]> = const { RefCell::new([false; 256]) };
}

fn pressed(key: VIRTUAL_KEY) -> bool {
    unsafe { GetAsyncKeyState(i32::from(key.0)) < 0 }
}

unsafe extern "system" fn keyboard(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if code >= 0 {
            let event = &*(lp.0 as *const KBDLLHOOKSTRUCT);
            if event.dwExtraInfo != OURS {
                let vk = event.vkCode as u16;
                let down = matches!(wp.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
                let switching = SWITCHING.load(Relaxed);
                let held = Held {
                    alt: event.flags.0 & LLKHF_ALTDOWN.0 != 0,
                    ctrl: pressed(VK_CONTROL),
                    win: pressed(VK_LWIN) || pressed(VK_RWIN),
                    shift: pressed(VK_SHIFT),
                };
                let (swallow, command) = decide(vk, down, held, switching);
                if let Some(command) = command {
                    tell(command, switching);
                }
                let eaten = EATEN.with_borrow_mut(|eaten| {
                    let slot = &mut eaten[usize::from(vk) & 255];
                    if down {
                        *slot = swallow;
                        swallow
                    } else {
                        std::mem::take(slot)
                    }
                });
                if eaten {
                    return LRESULT(1);
                }
            }
        }
        CallNextHookEx(None, code, wp, lp)
    }
}

fn tell(command: Command, switching: bool) {
    let window = HWND(WINDOW.load(Relaxed) as *mut _);
    let (message, value) = match command {
        Command::Step(back) => {
            if !switching {
                SWITCHING.store(true, Relaxed);
                // Without a key in between, letting go of Alt would open the
                // menu of the window in front. It also lets us bring the
                // chosen window forward.
                mask();
            }
            (STEP, isize::from(back))
        }
        Command::Done => {
            SWITCHING.store(false, Relaxed);
            (DONE, 0)
        }
        Command::Cancel => {
            SWITCHING.store(false, Relaxed);
            (CANCEL, 0)
        }
        Command::Move(x, y) => (MOVE, (y * 16 + x) as isize),
        Command::Close => (CLOSE, 0),
        Command::Type(key) => (TYPE, key as isize),
        Command::Erase => (TYPE, 0),
    };
    unsafe {
        let _ = PostMessageW(Some(window), message, WPARAM(0), LPARAM(value));
    }
}

/// Presses a key that means nothing.
fn mask() {
    let key = |flags| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(0xE8),
                dwFlags: flags,
                dwExtraInfo: OURS,
                ..Default::default()
            },
        },
    };
    unsafe {
        SendInput(
            &[key(KEYBD_EVENT_FLAGS(0)), key(KEYEVENTF_KEYUP)],
            size_of::<INPUT>() as i32,
        );
    }
}

/// Window `handle` is in use now.
fn used(recent: &mut Vec<isize>, handle: isize) {
    recent.retain(|held| *held != handle);
    recent.insert(0, handle);
    recent.truncate(100);
}

unsafe extern "system" fn foreground(
    _: HWINEVENTHOOK,
    _: u32,
    window: HWND,
    _: i32,
    _: i32,
    _: u32,
    _: u32,
) {
    if let Ok(mut recent) = RECENT.lock() {
        used(&mut recent, window.0 as isize);
    }
}

/// Takes Alt+Tab over, or gives it back to Windows.
pub fn set(on: bool) {
    if !on {
        let thread = THREAD.swap(0, Relaxed);
        if thread != 0 {
            unsafe {
                let _ = PostThreadMessageW(thread, WM_QUIT, WPARAM(0), LPARAM(0));
            }
        }
        return;
    }
    if THREAD.load(Relaxed) != 0 || !create_window() {
        return;
    }
    let (send, receive) = std::sync::mpsc::channel();
    // Its own thread, so that typing never waits for the dock to draw.
    std::thread::spawn(move || unsafe {
        let Ok(hook) = SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard), None, 0) else {
            let _ = send.send(0);
            return;
        };
        let events = SetWinEventHook(
            EVENT_SYSTEM_FOREGROUND,
            EVENT_SYSTEM_FOREGROUND,
            None,
            Some(foreground),
            0,
            0,
            WINEVENT_OUTOFCONTEXT,
        );
        let _ = send.send(GetCurrentThreadId());
        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).as_bool() {}
        let _ = UnhookWinEvent(events);
        let _ = UnhookWindowsHookEx(hook);
        SWITCHING.store(false, Relaxed);
    });
    THREAD.store(receive.recv().unwrap_or(0), Relaxed);
}

// ---- which window, and where ----

/// Whether every word typed stands in the title.
fn matches(title: &str, typed: &str) -> bool {
    let title = title.to_lowercase();
    typed.split_whitespace().all(|word| title.contains(word))
}

/// The windows for Alt+Tab, the last used first. `windows` are front to back,
/// and those never used keep that order at the end.
fn by_use(windows: &[isize], recent: &[isize]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..windows.len()).collect();
    order.sort_by_key(|&i| {
        recent
            .iter()
            .position(|held| *held == windows[i])
            .unwrap_or(recent.len())
    });
    order
}

/// Where Alt+Tab begins: the window in use before this one. The first one if it
/// is not what is in front, such as after minimising it.
fn begin(count: usize, away: bool, back: bool) -> usize {
    let count = count.max(1);
    match (back, away) {
        (true, _) => count - 1,
        (false, true) => 0,
        (false, false) => 1 % count,
    }
}

/// Columns, and the size of a tile, for `count` windows in a room this large.
fn grid(count: usize, [width, height]: [f32; 2]) -> (usize, f32, f32) {
    let count = count.max(1);
    let room = [width * 0.86 - 2.0 * PAD, height * 0.74 - 2.0 * PAD];
    let tile = |columns: usize| {
        (room[0] / columns as f32)
            .min(330.0)
            .min((room[1] / count.div_ceil(columns) as f32 - HEAD) * 1.6)
    };
    let most = (1..=count.min(9)).map(tile).fold(0.0, f32::max);
    // A little narrower is fine if it spares a tall grid with gaps.
    let shape = |columns: usize| {
        let rows = count.div_ceil(columns);
        let tile = tile(columns);
        let wide = columns as f32 * tile / (rows as f32 * (tile / 1.6 + HEAD));
        let empty = (columns * rows - count) as f32 / columns as f32;
        (wide / 2.6).ln().abs() + 0.75 * empty
    };
    let columns = (1..=count.min(9))
        .filter(|&columns| tile(columns) >= most * 0.95)
        .min_by(|&a, &b| shape(a).total_cmp(&shape(b)))
        .unwrap_or(1);
    let tile = tile(columns);
    (columns, tile, tile / 1.6 + HEAD)
}

/// Column and row of a tile. A last row that is not full stands in the middle.
fn cell(index: usize, count: usize, columns: usize) -> (f32, f32) {
    let row = index / columns;
    let free = columns - (count - row * columns).min(columns);
    ((index % columns) as f32 + free as f32 / 2.0, row as f32)
}

// ---- the window ----

struct Switch {
    /// Those shown, which are the ones that match what was typed.
    windows: Vec<OpenWindow>,
    every: Vec<OpenWindow>,
    typed: String,
    chosen: usize,
    tiles: Vec<RECT>,
    columns: usize,
    scale: f32,
    thumbnails: Vec<isize>,
    shown: bool,
    /// Where the pointer was at the start: it chooses only once it moves.
    pointer: POINT,
}

thread_local! {
    static SWITCH: RefCell<Option<Switch>> = const { RefCell::new(None) };
    static CREATED: Cell<bool> = const { Cell::new(false) };
}

fn create_window() -> bool {
    if CREATED.get() {
        return true;
    }
    unsafe {
        let Ok(instance) = GetModuleHandleW(None) else {
            return false;
        };
        let class = w!("GlassDriftSwitcher");
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(procedure),
            hInstance: instance.into(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: class,
            ..Default::default()
        });
        let Ok(window) = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            class,
            w!("GlassDrift window switcher"),
            WS_POPUP,
            0,
            0,
            1,
            1,
            None,
            None,
            Some(instance.into()),
            None,
        ) else {
            return false;
        };
        let round = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(
            window,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            (&round as *const DWM_WINDOW_CORNER_PREFERENCE).cast(),
            4,
        );
        WINDOW.store(window.0 as isize, Relaxed);
    }
    CREATED.set(true);
    true
}

fn start(window: HWND, back: bool) -> Option<Switch> {
    let found = apps::windows();
    if found.is_empty() {
        return None;
    }
    let handles: Vec<isize> = found.iter().map(|w| w.handle).collect();
    let front = unsafe { GetForegroundWindow() };
    let order = {
        let mut recent = RECENT.lock().ok()?;
        if handles.contains(&(front.0 as isize)) {
            used(&mut recent, front.0 as isize);
        }
        by_use(&handles, &recent)
    };
    let windows: Vec<OpenWindow> = order.into_iter().map(|i| found[i].clone()).collect();
    let first = HWND(windows[0].handle as *mut _);
    let away = first != front || unsafe { IsIconic(first).as_bool() };
    let mut pointer = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut pointer);
        // A quick press switches at once, without showing anything.
        SetTimer(Some(window), SHOW_TIMER, 90, None);
        SetTimer(Some(window), ALT_TIMER, 50, None);
    }
    Some(Switch {
        chosen: begin(windows.len(), away, back),
        every: windows.clone(),
        typed: String::new(),
        windows,
        tiles: Vec::new(),
        columns: 1,
        scale: 1.0,
        thumbnails: Vec::new(),
        shown: false,
        pointer,
    })
}

fn drop_thumbnails(switch: &mut Switch) {
    for thumbnail in switch.thumbnails.drain(..) {
        unsafe {
            let _ = DwmUnregisterThumbnail(thumbnail);
        }
    }
}

/// Lays the tiles out in the middle of the screen in use, and shows them.
fn lay_out(window: HWND, switch: &mut Switch) {
    drop_thumbnails(switch);
    let mut monitor = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    unsafe {
        let _ = GetMonitorInfoW(
            MonitorFromWindow(GetForegroundWindow(), MONITOR_DEFAULTTOPRIMARY),
            &mut monitor,
        );
    }
    let work = monitor.rcWork;
    let scale = unsafe { GetDpiForSystem() }.max(96) as f32 / 96.0;
    let count = switch.windows.len().max(1);
    // A line above the grid says what was typed.
    let head = if switch.typed.is_empty() { 0.0 } else { 34.0 };
    let room = [work.right - work.left, work.bottom - work.top].map(|v| v as f32 / scale);
    let (columns, tile_width, tile_height) = grid(count, room);
    let px = |value: f32| (value * scale).round() as i32;
    let width = px(columns as f32 * tile_width + 2.0 * PAD);
    let height = px(count.div_ceil(columns) as f32 * tile_height + 2.0 * PAD + head);
    switch.scale = scale;
    switch.columns = columns;
    switch.tiles = (0..switch.windows.len())
        .map(|i| {
            let (x, y) = cell(i, count, columns);
            let left = PAD + x * tile_width;
            let top = PAD + head + y * tile_height;
            RECT {
                left: px(left + 4.0),
                top: px(top + 4.0),
                right: px(left + tile_width - 4.0),
                bottom: px(top + tile_height - 4.0),
            }
        })
        .collect();
    unsafe {
        let _ = SetWindowPos(
            window,
            Some(HWND_TOPMOST),
            (work.left + work.right - width) / 2,
            (work.top + work.bottom - height) / 2,
            width,
            height,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
        for (i, held) in switch.windows.iter().enumerate() {
            let source = HWND(held.handle as *mut _);
            let Ok(thumbnail) = DwmRegisterThumbnail(window, source) else {
                continue;
            };
            let size = DwmQueryThumbnailSourceSize(thumbnail).unwrap_or_default();
            let tile = switch.tiles[i];
            let space = RECT {
                left: tile.left + px(7.0),
                top: tile.top + px(30.0),
                right: tile.right - px(7.0),
                bottom: tile.bottom - px(7.0),
            };
            let ratio = ((space.right - space.left) as f32 / size.cx.max(1) as f32)
                .min((space.bottom - space.top) as f32 / size.cy.max(1) as f32);
            let (w, h) = (
                (size.cx as f32 * ratio) as i32,
                (size.cy as f32 * ratio) as i32,
            );
            let left = (space.left + space.right - w) / 2;
            let top = (space.top + space.bottom - h) / 2;
            let _ = DwmUpdateThumbnailProperties(
                thumbnail,
                &DWM_THUMBNAIL_PROPERTIES {
                    dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_VISIBLE | DWM_TNP_OPACITY,
                    rcDestination: RECT {
                        left,
                        top,
                        right: left + w,
                        bottom: top + h,
                    },
                    opacity: 255,
                    fVisible: true.into(),
                    ..Default::default()
                },
            );
            switch.thumbnails.push(thumbnail);
        }
        let _ = InvalidateRect(Some(window), None, false);
    }
    switch.shown = true;
}

fn finish(window: HWND, mut switch: Switch, take: bool) {
    SWITCHING.store(false, Relaxed);
    drop_thumbnails(&mut switch);
    unsafe {
        let _ = KillTimer(Some(window), SHOW_TIMER);
        let _ = KillTimer(Some(window), ALT_TIMER);
        let _ = ShowWindow(window, SW_HIDE);
    }
    if take && let Some(chosen) = switch.windows.get(switch.chosen) {
        apps::activate(chosen, false);
        if let Ok(mut recent) = RECENT.lock() {
            used(&mut recent, chosen.handle);
        }
    }
}

/// The × of the chosen tile.
fn close_button(tile: RECT, scale: f32) -> RECT {
    let side = (24.0 * scale).round() as i32;
    let inset = (4.0 * scale).round() as i32;
    RECT {
        left: tile.right - inset - side,
        top: tile.top + inset,
        right: tile.right - inset,
        bottom: tile.top + inset + side,
    }
}

fn inside(rect: RECT, point: POINT) -> bool {
    (rect.left..rect.right).contains(&point.x) && (rect.top..rect.bottom).contains(&point.y)
}

fn close_chosen(window: HWND, mut switch: Switch) {
    if switch.chosen >= switch.windows.len() {
        return SWITCH.set(Some(switch));
    }
    let closed = switch.windows.remove(switch.chosen);
    apps::close(&closed);
    switch.every.retain(|held| held.handle != closed.handle);
    if switch.every.is_empty() {
        return finish(window, switch, false);
    }
    switch.chosen = switch.chosen.min(switch.windows.len().saturating_sub(1));
    lay_out(window, &mut switch);
    SWITCH.set(Some(switch));
}

fn command(window: HWND, message: u32, value: isize) {
    let held = SWITCH.take();
    if message == STEP {
        let back = value != 0;
        let next = match held {
            Some(mut switch) => {
                let count = switch.windows.len() as isize;
                let by = if back { -1 } else { 1 };
                let count = count.max(1);
                switch.chosen = (switch.chosen as isize + by).rem_euclid(count) as usize;
                Some(switch)
            }
            None => start(window, back),
        };
        if next.is_none() {
            SWITCHING.store(false, Relaxed);
        }
        SWITCH.set(next);
    } else {
        let Some(mut switch) = held else {
            return;
        };
        match message {
            DONE => return finish(window, switch, true),
            CANCEL => return finish(window, switch, false),
            CLOSE => return close_chosen(window, switch),
            TYPE => {
                // A digit picks by number, until letters have been typed.
                let key = value as u8;
                if switch.typed.is_empty() && matches!(key, b'1'..=b'9') {
                    let index = usize::from(key - b'1');
                    if index < switch.windows.len() {
                        switch.chosen = index;
                        return finish(window, switch, true);
                    }
                }
                if key == 0 {
                    switch.typed.pop();
                } else {
                    switch.typed.push(char::from(key).to_ascii_lowercase());
                }
                switch.windows = switch
                    .every
                    .iter()
                    .filter(|held| matches(&held.title, &switch.typed))
                    .cloned()
                    .collect();
                switch.chosen = 0;
                lay_out(window, &mut switch);
            }
            MOVE => {
                let x = (value + 8).rem_euclid(16) - 8;
                let y = (value - x) / 16;
                let by = x + y * switch.columns as isize;
                let count = switch.windows.len().max(1) as isize;
                switch.chosen = (switch.chosen as isize + by).rem_euclid(count) as usize;
            }
            _ => {}
        }
        SWITCH.set(Some(switch));
    }
    unsafe {
        let _ = InvalidateRect(Some(window), None, false);
    }
}

fn write(
    dc: HDC,
    value: &str,
    mut bounds: RECT,
    size: i32,
    weight: i32,
    ink: windows::Win32::Foundation::COLORREF,
    format: DRAW_TEXT_FORMAT,
) {
    unsafe {
        let font = theme::font(-size, weight);
        let old = SelectObject(dc, font.into());
        SetTextColor(dc, ink);
        let mut units = wide(value);
        let length = units.len() - 1;
        theme::draw_text(
            dc,
            &mut units[..length],
            &mut bounds,
            format | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
        );
        SelectObject(dc, old);
        let _ = DeleteObject(font.into());
    }
}

fn paint(dc: HDC, area: RECT) {
    SWITCH.with_borrow(|switch| {
        let Some(switch) = switch else {
            return;
        };
        let skin = theme::skin();
        let color = |[r, g, b]: [u8; 3]| theme::rgb(r.into(), g.into(), b.into());
        let px = |value: f32| (value * switch.scale).round() as i32;
        unsafe {
            let back = CreateSolidBrush(color(skin.surface));
            FillRect(dc, &area, back);
            let _ = DeleteObject(back.into());
            SetBkMode(dc, TRANSPARENT);
        }
        if !switch.typed.is_empty() {
            let line = RECT {
                left: px(PAD),
                top: px(PAD - 6.0),
                right: area.right - px(PAD),
                bottom: px(PAD + 26.0),
            };
            let value = if switch.windows.is_empty() {
                format!("{}  ·  no window matches", switch.typed)
            } else {
                switch.typed.clone()
            };
            write(dc, &value, line, px(15.0), 600, color(skin.ink), DT_CENTER);
        }
        for (i, (held, tile)) in switch.windows.iter().zip(&switch.tiles).enumerate() {
            let chosen = i == switch.chosen;
            theme::round(
                dc,
                *tile,
                px(24.0),
                color(if chosen { skin.hover } else { skin.card }),
                color(if chosen { skin.accent } else { skin.card }),
                px(2.0),
            );
            let text = |value: &str, bounds, weight, ink, format| {
                write(dc, value, bounds, px(12.0), weight, ink, format);
            };
            let title = RECT {
                left: tile.left + px(12.0),
                top: tile.top + px(5.0),
                right: tile.right - px(32.0),
                bottom: tile.top + px(27.0),
            };
            text(
                &held.title,
                title,
                if chosen { 600 } else { 400 },
                color(if chosen { skin.ink } else { skin.dim }),
                DT_LEFT,
            );
            let corner = close_button(*tile, switch.scale);
            if chosen {
                text("×", corner, 600, color(skin.ink), DT_CENTER);
            } else if i < 9 {
                let number = (i + 1).to_string();
                text(&number, corner, 600, color(skin.dim), DT_CENTER);
            }
        }
    });
}

unsafe extern "system" fn procedure(window: HWND, message: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let point = || POINT {
        x: i32::from(lp.0 as u16 as i16),
        y: i32::from((lp.0 >> 16) as u16 as i16),
    };
    unsafe {
        match message {
            STEP..=TYPE => command(window, message, lp.0),
            WM_TIMER if wp.0 == SHOW_TIMER => {
                let _ = KillTimer(Some(window), SHOW_TIMER);
                if let Some(mut switch) = SWITCH.take() {
                    lay_out(window, &mut switch);
                    SWITCH.set(Some(switch));
                }
            }
            // The release of Alt can be lost, such as to the lock screen.
            WM_TIMER if wp.0 == ALT_TIMER => {
                if !pressed(VK_MENU) {
                    command(window, DONE, 0);
                }
            }
            WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
            WM_MOUSEMOVE => {
                let mut cursor = POINT::default();
                let _ = GetCursorPos(&mut cursor);
                let at = point();
                let changed = SWITCH.with_borrow_mut(|switch| {
                    let switch = switch.as_mut()?;
                    if cursor == switch.pointer {
                        return None;
                    }
                    let over = switch.tiles.iter().position(|tile| inside(*tile, at))?;
                    (std::mem::replace(&mut switch.chosen, over) != over).then_some(())
                });
                if changed.is_some() {
                    let _ = InvalidateRect(Some(window), None, false);
                }
            }
            WM_LBUTTONUP => {
                let at = point();
                let Some(mut switch) = SWITCH.take() else {
                    return LRESULT(0);
                };
                match switch.tiles.iter().position(|tile| inside(*tile, at)) {
                    Some(over) => {
                        let on_close = inside(close_button(switch.tiles[over], switch.scale), at)
                            && over == switch.chosen;
                        switch.chosen = over;
                        if on_close {
                            close_chosen(window, switch);
                        } else {
                            finish(window, switch, true);
                        }
                    }
                    None => SWITCH.set(Some(switch)),
                }
            }
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let dc = BeginPaint(window, &mut ps);
                let mut area = RECT::default();
                let _ = GetClientRect(window, &mut area);
                // Drawn aside first, so the grid does not flicker.
                let memory = CreateCompatibleDC(Some(dc));
                let bitmap = CreateCompatibleBitmap(dc, area.right, area.bottom);
                let old = SelectObject(memory, bitmap.into());
                paint(memory, area);
                let _ = BitBlt(
                    dc,
                    0,
                    0,
                    area.right,
                    area.bottom,
                    Some(memory),
                    0,
                    0,
                    SRCCOPY,
                );
                SelectObject(memory, old);
                let _ = DeleteObject(bitmap.into());
                let _ = DeleteDC(memory);
                let _ = EndPaint(window, &ps);
            }
            WM_ERASEBKGND => return LRESULT(1),
            _ => return DefWindowProcW(window, message, wp, lp),
        }
        LRESULT(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_alt_tab_is_taken_from_windows() {
        let alt = Held {
            alt: true,
            ..Default::default()
        };
        let tab = VK_TAB.0;
        assert_eq!(
            decide(tab, true, alt, false),
            (true, Some(Command::Step(false)))
        );
        for held in [
            Held::default(),
            Held { ctrl: true, ..alt },
            Held { win: true, ..alt },
        ] {
            assert_eq!(decide(tab, true, held, false), (false, None));
        }
        assert_eq!(decide(VK_DELETE.0, true, alt, false), (false, None));
        assert_eq!(
            decide(VK_DELETE.0, true, alt, true),
            (true, Some(Command::Close))
        );
        assert_eq!(
            decide(VK_LMENU.0, false, alt, true),
            (false, Some(Command::Done))
        );
        assert_eq!(decide(VK_LMENU.0, false, alt, false), (false, None));
    }

    #[test]
    fn typing_keeps_the_titles_that_have_the_words() {
        assert!(matches("Notes - Visual Studio Code", "code notes"));
        assert!(!matches("Calculator", "code"));
    }

    #[test]
    fn the_window_used_before_comes_next() {
        assert_eq!(by_use(&[10, 20, 30], &[30, 10]), [2, 0, 1]);
        assert_eq!(begin(3, false, false), 1);
        assert_eq!(begin(3, true, false), 0);
        assert_eq!(begin(3, false, true), 2);
        assert_eq!(begin(1, false, false), 0);
    }

    #[test]
    fn any_number_of_windows_fits_the_screen() {
        for room in [[1920.0, 1080.0], [1366.0, 768.0], [1080.0, 1920.0]] {
            for count in 1..60 {
                let (columns, width, height) = grid(count, room);
                assert!(columns as f32 * width + 2.0 * PAD <= room[0]);
                assert!(count.div_ceil(columns) as f32 * height + 2.0 * PAD <= room[1] * 0.8);
            }
        }
        assert_eq!(cell(3, 5, 3), (0.5, 1.0));
    }

    #[test]
    #[ignore = "renders README frames from synthetic data; run with --test-threads=1"]
    fn render_readme_switcher_frames() {
        use crate::dock::Dib;
        theme::register_fonts();
        theme::set_accent("#7aa2f7");
        theme::configure(
            crate::settings::Appearance::Dark,
            crate::settings::GlassFinish::Liquid,
        );
        let folder = std::path::PathBuf::from(std::env::var_os("GLASSDRIFT_PREVIEWS").unwrap());
        let titles = [
            "main.rs - glassdrift",
            "Trip plan - Notes",
            "Budget - Sheet",
            "Holiday photos",
            "Calculator",
            "Release notes - Notes",
        ];
        let windows: Vec<OpenWindow> = titles
            .iter()
            .enumerate()
            .map(|(i, title)| OpenWindow::sample(i as isize + 1, title))
            .collect();
        // The window picked at each step, and what has been typed.
        let steps = [
            (1, ""),
            (2, ""),
            (3, ""),
            (4, ""),
            (0, "n"),
            (0, "no"),
            (1, "no"),
        ];
        for (n, (chosen, typed)) in steps.into_iter().enumerate() {
            let shown: Vec<OpenWindow> = windows
                .iter()
                .filter(|held| matches(&held.title, typed))
                .cloned()
                .collect();
            let count = shown.len();
            let head = if typed.is_empty() { 0.0 } else { 34.0 };
            let (columns, tile_width, tile_height) = grid(count, [900.0, 700.0]);
            let width = (columns as f32 * tile_width + 2.0 * PAD) as i32;
            let height = (count.div_ceil(columns) as f32 * tile_height + 2.0 * PAD + head) as i32;
            let tiles: Vec<RECT> = (0..count)
                .map(|i| {
                    let (x, y) = cell(i, count, columns);
                    let left = PAD + x * tile_width;
                    let top = PAD + head + y * tile_height;
                    RECT {
                        left: left as i32 + 4,
                        top: top as i32 + 4,
                        right: (left + tile_width) as i32 - 4,
                        bottom: (top + tile_height) as i32 - 4,
                    }
                })
                .collect();
            let mut page = Dib::new(width, height).unwrap();
            SWITCH.set(Some(Switch {
                windows: shown.clone(),
                every: windows.clone(),
                typed: typed.to_owned(),
                chosen,
                tiles: tiles.clone(),
                columns,
                scale: 1.0,
                thumbnails: Vec::new(),
                shown: true,
                pointer: POINT::default(),
            }));
            let area = RECT {
                right: width,
                bottom: height,
                ..Default::default()
            };
            paint(page.dc, area);
            // Stand-ins for the live pictures: each window as a few plain shapes.
            for (held, tile) in shown.iter().zip(&tiles) {
                let space = RECT {
                    left: tile.left + 7,
                    top: tile.top + 30,
                    right: tile.right - 7,
                    bottom: tile.bottom - 7,
                };
                let fill = |r: [i32; 4], [red, green, blue]: [u32; 3]| unsafe {
                    let brush = CreateSolidBrush(theme::rgb(red, green, blue));
                    FillRect(
                        page.dc,
                        &RECT {
                            left: space.left + r[0],
                            top: space.top + r[1],
                            right: space.left + r[2],
                            bottom: space.top + r[3],
                        },
                        brush,
                    );
                    let _ = DeleteObject(brush.into());
                };
                let [w, h] = [space.right - space.left, space.bottom - space.top];
                let kind = held.handle;
                let paper = if matches!(kind, 1 | 5) {
                    [30, 34, 46]
                } else {
                    [236, 238, 244]
                };
                fill([0, 0, w, h], paper);
                fill([0, 0, w, 12], [96, 106, 134]);
                match kind {
                    4 => {
                        for i in 0..6 {
                            let [x, y] = [8 + (i % 3) * (w - 12) / 3, 20 + (i / 3) * (h - 24) / 2];
                            let color = [[232, 134, 92], [96, 165, 190], [130, 176, 110]];
                            fill(
                                [x, y, x + (w - 28) / 3, y + (h - 36) / 2],
                                color[(i % 3) as usize],
                            );
                        }
                    }
                    5 => {
                        for i in 0..12 {
                            let [x, y] = [10 + (i % 4) * (w - 16) / 4, 36 + (i / 4) * (h - 40) / 3];
                            fill([x, y, x + (w - 40) / 4, y + (h - 58) / 3], [72, 80, 104]);
                        }
                        fill([10, 18, w - 10, 30], [130, 170, 250]);
                    }
                    3 => {
                        for row in 0..(h - 24) / 14 {
                            for column in 0..4 {
                                let [x, y] = [8 + column * (w - 12) / 4, 20 + row * 14];
                                fill([x, y, x + (w - 32) / 4, y + 9], [188, 206, 196]);
                            }
                        }
                    }
                    _ => {
                        for row in 0..(h - 24) / 12 {
                            let long = w - 20 - (row * 37 % 70);
                            fill(
                                [10, 20 + row * 12, long, 25 + row * 12],
                                if kind == 1 {
                                    [122, 162, 247]
                                } else {
                                    [150, 158, 180]
                                },
                            );
                        }
                    }
                }
            }
            unsafe {
                let _ = windows::Win32::Graphics::Gdi::GdiFlush();
            }
            // Every step has the same stage, so the GIF does not jump.
            let canvas = [760, 460];
            crate::glass::stage::save(
                &folder.join(format!("readme-switcher-{n}.png")),
                page.pixels(),
                [width, height],
                [(canvas[0] - width) / 2, (canvas[1] - height) / 2],
                canvas,
                18.0,
            );
        }
        SWITCH.set(None);
    }
}
