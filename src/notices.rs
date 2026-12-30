//! Short notices for Caps Lock, Num Lock, finished downloads and screenshots. How a download
//! is known to be finished, and that a program is never started by a click on
//! its notice, follow Smooth (https://github.com/fursonek/smooth, GPL-3.0-only).

use crate::glass::LiveGlass;
use crate::{theme, wide};
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, Once};
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::DataExchange::{
    AddClipboardFormatListener, IsClipboardFormatAvailable,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::HiDpi::GetDpiForSystem;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::{FOLDERID_Downloads, KF_FLAG_DEFAULT, SHGetKnownFolderPath};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

const SHOW: u32 = WM_APP + 1;
const HIDE_TIMER: usize = 1;
const RETRY_TIMER: usize = 2;
/// In design units; half of it rounds the ends.
const HEIGHT: f32 = 48.0;

static WINDOW: AtomicIsize = AtomicIsize::new(0);
static THREAD: AtomicU32 = AtomicU32::new(0);
static ON: AtomicBool = AtomicBool::new(false);
static SNIPS: AtomicBool = AtomicBool::new(false);
/// When keys for a screenshot were pressed last; 0 for never.
static SNIP_AT: AtomicU64 = AtomicU64::new(0);
/// What the next notice says, and what a click on it does.
static NEXT: Mutex<Option<(String, Click)>> = Mutex::new(None);

#[derive(Clone)]
enum Click {
    Nothing,
    Open(PathBuf),
    /// Copy the words of this screenshot.
    ReadText(Vec<u8>),
}

/// The clipboard format of a picture.
const CF_DIB: u32 = 8;

const UNFINISHED: [&str; 7] = [
    ".crdownload",
    ".part",
    ".partial",
    ".opdownload",
    ".download",
    ".!ut",
    ".!qb",
];

/// Browsers write under a name of their own and rename the file at the end.
fn complete(from: &str, to: &str) -> bool {
    let unfinished = |name: &str| {
        let name = name.to_lowercase();
        UNFINISHED.iter().any(|end| name.ends_with(end)) || name.ends_with(".tmp")
    };
    unfinished(from) && !unfinished(to)
}

/// Whether opening the file would start something.
fn starts_something(name: &str) -> bool {
    const PROGRAMS: &str = "exe com scr pif cpl msc msi msp msix msixbundle appx appxbundle \
        appinstaller application appref-ms bat cmd ps1 psm1 vbs vbe js jse wsf wsh ws wsc sct hta \
        chm jar jnlp py pyw ahk xll reg inf diagcab lnk url rdp website library-ms search-ms \
        settingcontent-ms iso img vhd vhdx";
    name.rsplit_once('.').is_some_and(|(_, end)| {
        let end = end.trim_end().to_lowercase();
        PROGRAMS.split_whitespace().any(|program| program == end)
    })
}

/// What happened to which name, from the records Windows writes.
fn changes(bytes: &[u8]) -> Vec<(FILE_ACTION, String)> {
    let word = |at: usize| Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?));
    let (mut at, mut out) = (0, Vec::new());
    while let (Some(next), Some(action), Some(length)) = (word(at), word(at + 4), word(at + 8)) {
        let Some(name) = bytes.get(at + 12..at + 12 + length as usize) else {
            break;
        };
        let units: Vec<u16> = name
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| u16::from_le_bytes(*pair))
            .collect();
        out.push((FILE_ACTION(action), String::from_utf16_lossy(&units)));
        if next == 0 {
            break;
        }
        at += next as usize;
    }
    out
}

fn downloads_folder() -> Option<PathBuf> {
    unsafe {
        let found = SHGetKnownFolderPath(&FOLDERID_Downloads, KF_FLAG_DEFAULT, None).ok()?;
        let path = found.to_string().ok().map(PathBuf::from);
        windows::Win32::System::Com::CoTaskMemFree(Some(found.0.cast()));
        path
    }
}

/// Sleeps until a name in the Downloads folder changes. Started once, and quiet
/// while notices are off.
fn watch_downloads() {
    let Some(folder) = downloads_folder() else {
        return;
    };
    std::thread::spawn(move || unsafe {
        let path = wide(&folder.to_string_lossy());
        let Ok(handle) = CreateFileW(
            PCWSTR(path.as_ptr()),
            FILE_LIST_DIRECTORY.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            None,
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS,
            None,
        ) else {
            return;
        };
        // Windows wants the buffer aligned to four bytes.
        let mut buffer = vec![0u32; 4096];
        let mut from = String::new();
        loop {
            let mut length = 0;
            if ReadDirectoryChangesW(
                handle,
                buffer.as_mut_ptr().cast(),
                size_of_val(&buffer[..]) as u32,
                false,
                FILE_NOTIFY_CHANGE_FILE_NAME,
                Some(&mut length),
                None,
                None,
            )
            .is_err()
            {
                break;
            }
            let bytes: Vec<u8> = buffer
                .iter()
                .flat_map(|word| word.to_le_bytes())
                .take(length as usize)
                .collect();
            for (action, name) in changes(&bytes) {
                match action {
                    FILE_ACTION_RENAMED_OLD_NAME => from = name,
                    FILE_ACTION_RENAMED_NEW_NAME
                        if complete(&std::mem::take(&mut from), &name) && ON.load(Relaxed) =>
                    {
                        let path = folder.join(&name);
                        if path.is_file() {
                            post(format!("Downloaded  {name}"), Click::Open(path));
                        }
                    }
                    _ => {}
                }
            }
        }
        let _ = CloseHandle(handle);
    });
}

fn post(text: String, click: Click) {
    if let Ok(mut next) = NEXT.lock() {
        *next = Some((text, click));
    }
    unsafe {
        let window = HWND(WINDOW.load(Relaxed) as *mut _);
        let _ = PostMessageW(Some(window), SHOW, WPARAM(0), LPARAM(0));
    }
}

unsafe extern "system" fn keyboard(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    thread_local!(static HELD: Cell<bool> = const { Cell::new(false) });
    unsafe {
        if code >= 0 {
            let event = &*(lp.0 as *const KBDLLHOOKSTRUCT);
            let key = VIRTUAL_KEY(event.vkCode as u16);
            let pressed = matches!(wp.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
            let held = |key: VIRTUAL_KEY| GetAsyncKeyState(i32::from(key.0)) < 0;
            // Print Screen, and Win+Shift+S. Both are left to Windows.
            if pressed
                && SNIPS.load(Relaxed)
                && (key == VK_SNAPSHOT
                    || key == VK_S && held(VK_SHIFT) && (held(VK_LWIN) || held(VK_RWIN)))
            {
                SNIP_AT.store(GetTickCount64(), Relaxed);
            }
            if matches!(key, VK_CAPITAL | VK_NUMLOCK) && ON.load(Relaxed) {
                let down = matches!(wp.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
                // Asked on release too: only a thread that asks is told how
                // the key stands the next time.
                let was = GetKeyState(i32::from(key.0)) & 1 != 0;
                if down && !HELD.replace(true) {
                    let name = if key == VK_CAPITAL {
                        "Caps Lock"
                    } else {
                        "Num Lock"
                    };
                    post(
                        format!("{name} {}", if was { "off" } else { "on" }),
                        Click::Nothing,
                    );
                }
                if !down {
                    HELD.set(false);
                }
            }
        }
        CallNextHookEx(None, code, wp, lp)
    }
}

/// Makes the notice ready from the thread that shows windows, so that [`say`]
/// works from any other, also while the notices themselves are off.
pub fn prepare() {
    create_window();
}

pub fn say(text: String) {
    post(text, Click::Nothing);
}

/// Turns the lock key and download notices on or off.
pub fn set(on: bool) {
    ON.store(on, Relaxed);
    watch_keys();
    if on && create_window() {
        static DOWNLOADS: Once = Once::new();
        DOWNLOADS.call_once(watch_downloads);
    }
}

/// Turns the offer to copy the text of a screenshot on or off.
pub fn set_snips(on: bool) {
    SNIPS.store(on, Relaxed);
    watch_keys();
}

/// Listens for keys while either kind of notice is wanted.
fn watch_keys() {
    if !ON.load(Relaxed) && !SNIPS.load(Relaxed) {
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
    std::thread::spawn(move || unsafe {
        let Ok(hook) = SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard), None, 0) else {
            let _ = send.send(0);
            return;
        };
        let _ = send.send(GetCurrentThreadId());
        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).as_bool() {}
        let _ = UnhookWindowsHookEx(hook);
    });
    THREAD.store(receive.recv().unwrap_or(0), Relaxed);
}

thread_local! {
    static GLASS: RefCell<LiveGlass> = RefCell::new(LiveGlass::new());
    static SHOWN: RefCell<(String, Click)> =
        const { RefCell::new((String::new(), Click::Nothing)) };
}

fn create_window() -> bool {
    if WINDOW.load(Relaxed) != 0 {
        return true;
    }
    unsafe {
        let Ok(instance) = GetModuleHandleW(None) else {
            return false;
        };
        let class = w!("GlassDriftNotice");
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(procedure),
            hInstance: instance.into(),
            hCursor: LoadCursorW(None, IDC_HAND).unwrap_or_default(),
            lpszClassName: class,
            ..Default::default()
        });
        let Ok(window) = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            class,
            w!("GlassDrift notice"),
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
        let _ = AddClipboardFormatListener(window);
        WINDOW.store(window.0 as isize, Relaxed);
    }
    true
}

/// Low in the middle of the main screen, clear of a dock along the bottom.
fn show(window: HWND) {
    let Some((text, click)) = NEXT.lock().ok().and_then(|mut next| next.take()) else {
        return;
    };
    let plain = matches!(click, Click::Nothing);
    let seconds = if plain { 2 } else { 8 };
    let scale = unsafe { GetDpiForSystem() }.max(96) as f32 / 96.0;
    let px = |value: f32| (value * scale).round() as i32;
    let width = px(match click {
        Click::Open(_) => 380.0,
        Click::ReadText(_) => 240.0,
        // Room for what became of reading a picture.
        Click::Nothing if text.len() > 20 => 320.0,
        Click::Nothing => 200.0,
    });
    let height = px(HEIGHT);
    SHOWN.set((text, click));
    unsafe {
        let mut work = RECT::default();
        let _ = SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            Some((&mut work as *mut RECT).cast()),
            Default::default(),
        );
        let left = (work.left + work.right - width) / 2;
        let top = work.bottom - height - px(120.0);
        let place = RECT {
            left,
            top,
            right: left + width,
            bottom: top + height,
        };
        // The glass is read from the screen, so not with the last notice on it.
        let _ = ShowWindow(window, SW_HIDE);
        GLASS.with_borrow_mut(|glass| {
            glass.capture(
                window,
                place,
                theme::Palette::current().high,
                scale,
                HEIGHT / 2.0,
                None,
            );
        });
        theme::apply_round_region(window, height);
        let _ = SetWindowPos(
            window,
            Some(HWND_TOPMOST),
            left,
            top,
            width,
            height,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
        // Shaped again now that the window has its size.
        theme::apply_round_region(window, height);
        let _ = InvalidateRect(Some(window), None, true);
        SetTimer(Some(window), HIDE_TIMER, seconds * 1000, None);
    }
}

/// A picture has just come to the clipboard after the keys for a screenshot.
/// The notice takes its own copy: Windows goes on touching the clipboard after
/// a snip, and something else may be copied before the notice is clicked.
fn offer_text(window: HWND) {
    let at = SNIP_AT.load(Relaxed);
    unsafe {
        if at == 0
            || !SNIPS.load(Relaxed)
            || GetTickCount64().saturating_sub(at) > 60_000
            || IsClipboardFormatAvailable(CF_DIB).is_err()
        {
            return;
        }
        let Some(picture) = crate::ocr::clipboard_picture(window) else {
            // Another program has the clipboard open just now.
            SetTimer(Some(window), RETRY_TIMER, 300, None);
            return;
        };
        SNIP_AT.store(0, Relaxed);
        post(
            "Click to copy the text".to_owned(),
            Click::ReadText(picture),
        );
    }
}

fn clicked(window: HWND) {
    match SHOWN.with_borrow(|(_, click)| click.clone()) {
        Click::Nothing => {}
        Click::Open(file) => open(&file),
        Click::ReadText(picture) => crate::ocr::copy_words(window, Some(picture)),
    }
}

/// Opens the file, or only shows where it is if opening would run it.
fn open(file: &std::path::Path) {
    let name = file.to_string_lossy();
    let result = if starts_something(&name) {
        use std::os::windows::process::CommandExt;
        let folder = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
        std::process::Command::new(std::path::Path::new(&folder).join("explorer.exe"))
            .raw_arg(format!("/select,\"{name}\""))
            .spawn()
            .map(|_| ())
    } else {
        let path = wide(&name);
        unsafe {
            windows::Win32::UI::Shell::ShellExecuteW(
                None,
                w!("open"),
                PCWSTR(path.as_ptr()),
                None,
                None,
                SW_SHOWNORMAL,
            );
        }
        Ok(())
    };
    // Nothing to tell anyone: the file is still in Downloads.
    let _ = result;
}

/// In the glass, theme and accent chosen for the dock.
fn paint(window: HWND, dc: HDC) {
    let palette = theme::Palette::current();
    let mut area = RECT::default();
    unsafe {
        let _ = GetClientRect(window, &mut area);
        GLASS.with_borrow(|glass| {
            if let Some(glass) = glass.image() {
                let _ = BitBlt(
                    dc,
                    0,
                    0,
                    area.right,
                    area.bottom,
                    Some(glass.dc),
                    0,
                    0,
                    SRCCOPY,
                );
            } else {
                let back = CreateSolidBrush(palette.background);
                FillRect(dc, &area, back);
                let _ = DeleteObject(back.into());
                theme::outline(dc, area, area.bottom, theme::channels(palette.edge));
            }
        });
        SetBkMode(dc, TRANSPARENT);
        SHOWN.with_borrow(|(text, click)| {
            let mut left = area.bottom / 3;
            let mut right = area.right - area.bottom / 3;
            if matches!(click, Click::ReadText(_)) {
                // The copy icon sits on a dot of the accent colour.
                let inset = area.bottom / 8;
                let dot = RECT {
                    left: inset,
                    top: inset,
                    right: area.bottom - inset,
                    bottom: area.bottom - inset,
                };
                theme::round(
                    dc,
                    dot,
                    dot.right - dot.left,
                    palette.accent,
                    palette.accent,
                    1,
                );
                let icons = theme::icon_font(-(area.bottom * 16 / 44));
                let before = SelectObject(dc, icons.into());
                SetTextColor(dc, theme::rgb(255, 255, 255));
                let mut glyph = wide("\u{E8C8}");
                let mut place = dot;
                DrawTextW(
                    dc,
                    &mut glyph[..1],
                    &mut place,
                    DT_CENTER | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX,
                );
                SelectObject(dc, before);
                let _ = DeleteObject(icons.into());
                left = dot.right;
                right = area.right - inset;
            }
            let font = theme::font(-(area.bottom * 13 / 44), 600);
            let old = SelectObject(dc, font.into());
            SetTextColor(dc, palette.ink);
            let mut units = wide(text);
            let length = units.len() - 1;
            let mut bounds = RECT {
                left,
                right,
                ..area
            };
            theme::draw_text(
                dc,
                &mut units[..length],
                &mut bounds,
                DT_CENTER | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
            );
            SelectObject(dc, old);
            let _ = DeleteObject(font.into());
        });
    }
}

unsafe extern "system" fn procedure(window: HWND, message: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match message {
            SHOW => show(window),
            WM_TIMER if wp.0 == HIDE_TIMER => {
                let _ = KillTimer(Some(window), HIDE_TIMER);
                let _ = ShowWindow(window, SW_HIDE);
            }
            WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
            WM_LBUTTONUP => {
                let _ = ShowWindow(window, SW_HIDE);
                clicked(window);
            }
            WM_CLIPBOARDUPDATE => offer_text(window),
            WM_TIMER if wp.0 == RETRY_TIMER => {
                let _ = KillTimer(Some(window), RETRY_TIMER);
                offer_text(window);
            }
            WM_RBUTTONUP => {
                let _ = ShowWindow(window, SW_HIDE);
            }
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let dc = BeginPaint(window, &mut ps);
                paint(window, dc);
                let _ = EndPaint(window, &ps);
            }
            _ => return DefWindowProcW(window, message, wp, lp),
        }
        LRESULT(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_download_is_finished_when_it_gets_its_name() {
        assert!(complete("Unconfirmed 1.crdownload", "report.pdf"));
        assert!(!complete("a.crdownload", "report.pdf.crdownload"));
        assert!(!complete("report.pdf", "report (old).pdf"));
        assert!(starts_something("setup.EXE") && !starts_something("photo.jpg"));
        assert!(changes(&[0; 4]).is_empty());
    }

    #[test]
    #[ignore = "renders README frames from synthetic data; run with --test-threads=1"]
    fn render_readme_snip_frames() {
        use crate::dock::Dib;
        use crate::glass::stage;
        const CANVAS: [i32; 2] = [640, 320];
        theme::register_fonts();
        theme::set_accent("#7aa2f7");
        theme::configure(
            crate::settings::Appearance::Dark,
            crate::settings::GlassFinish::Liquid,
        );
        let folder = std::path::PathBuf::from(std::env::var_os("GLASSDRIFT_PREVIEWS").unwrap());
        assert!(create_window());
        let window = HWND(WINDOW.load(Relaxed) as *mut _);
        // How far the selection has been dragged, and the notice then shown.
        let steps: [(f32, Option<bool>); 9] = [
            (0.0, None),
            (0.25, None),
            (0.55, None),
            (0.8, None),
            (1.0, None),
            (1.0, Some(false)),
            (1.0, Some(false)),
            (0.0, Some(true)),
            (0.0, Some(true)),
        ];
        for (n, (drag, notice)) in steps.into_iter().enumerate() {
            let mut frame = Dib::new(CANVAS[0], CANVAS[1]).unwrap();
            for (i, pixel) in frame.pixels().iter_mut().enumerate() {
                let i = i as i32;
                let at = [i % CANVAS[0], i / CANVAS[0]];
                *pixel = 0xff00_0000 | crate::glass::packed(stage::wallpaper(at, CANVAS));
            }
            let dc = frame.dc;
            let fill = |r: RECT, [red, green, blue]: [u32; 3]| unsafe {
                let brush = CreateSolidBrush(theme::rgb(red, green, blue));
                FillRect(dc, &r, brush);
                let _ = DeleteObject(brush.into());
            };
            let rect = |left, top, right, bottom| RECT {
                left,
                top,
                right,
                bottom,
            };
            fill(rect(90, 30, 550, 210), [236, 238, 244]);
            fill(rect(90, 30, 550, 56), [96, 106, 134]);
            if drag > 0.0 {
                let right = 120 + (400.0 * drag) as i32;
                let bottom = 76 + (108.0 * drag) as i32;
                fill(rect(120, 76, right, bottom), [190, 208, 252]);
            }
            unsafe {
                SetBkMode(dc, TRANSPARENT);
                let font = theme::font(-20, 500);
                let old = SelectObject(dc, font.into());
                SetTextColor(dc, theme::rgb(32, 36, 48));
                for (i, line) in [
                    "Meet at the station at 9:40.",
                    "Platform 2, the green train.",
                    "Bring a jacket and water.",
                ]
                .into_iter()
                .enumerate()
                {
                    let top = 80 + 34 * i as i32;
                    let mut units = wide(line);
                    let length = units.len() - 1;
                    let mut bounds = rect(130, top, 540, top + 30);
                    theme::draw_text(
                        dc,
                        &mut units[..length],
                        &mut bounds,
                        DT_LEFT | DT_SINGLELINE | DT_VCENTER,
                    );
                }
                SelectObject(dc, old);
                let _ = DeleteObject(font.into());
            }
            if let Some(copied) = notice {
                let (text, click, width) = if copied {
                    ("Text copied from the picture", Click::Nothing, 320)
                } else {
                    ("Click to copy the text", Click::ReadText(Vec::new()), 240)
                };
                let height = HEIGHT as i32;
                let at = [(CANVAS[0] - width) / 2, 240];
                let mut behind = Dib::new(width, height).unwrap();
                stage::glass(&mut behind, at, CANVAS, HEIGHT / 2.0);
                GLASS.with_borrow_mut(|glass| glass.show_image(behind));
                SHOWN.set((text.to_owned(), click));
                let pill = Dib::new(width, height).unwrap();
                unsafe {
                    let _ = SetWindowPos(window, None, 0, 0, width, height, SWP_NOACTIVATE);
                    paint(window, pill.dc);
                    let region = CreateRoundRectRgn(
                        at[0],
                        at[1],
                        at[0] + width + 1,
                        at[1] + height + 1,
                        height,
                        height,
                    );
                    SelectClipRgn(dc, Some(region));
                    let _ = BitBlt(
                        dc,
                        at[0],
                        at[1],
                        width,
                        height,
                        Some(pill.dc),
                        0,
                        0,
                        SRCCOPY,
                    );
                    SelectClipRgn(dc, None);
                    let _ = DeleteObject(region.into());
                }
            }
            unsafe {
                let _ = GdiFlush();
            }
            stage::save(
                &folder.join(format!("readme-snip-{n}.png")),
                frame.pixels(),
                CANVAS,
                [0, 0],
                CANVAS,
                0.0,
            );
        }
    }
}
