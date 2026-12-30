//! Badges and progress on the dock's apps. Both follow Smooth
//! (https://github.com/fursonek/smooth, GPL-3.0-only).
//!
//! Store apps leave their unread counts in Windows' list of notifications.
//! Desktop programs tell the taskbar how far they are, so a window of ours
//! stands in for the taskbar's list of tasks and passes everything on to it.

use crate::apps::App;
use crate::wide;
use std::collections::HashMap;
use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicIsize, Ordering::Relaxed};
use std::thread::JoinHandle;
use std::time::SystemTime;
use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

/// Posted to the window given to [`set`] when a badge or a bar changes.
pub const CHANGED: u32 = WM_APP + 60;

/// Where programs look for the window that keeps the list of tasks.
const TASKS: PCWSTR = w!("TaskbandHWND");
/// Where Explorer's own is noted while ours takes its place.
const REAL: PCWSTR = w!("GlassDrift.Tasks");
const CLASS: &str = "GlassDriftTasks";
/// `SetOverlayIcon`, `SetProgressValue` and `SetProgressState`, as they arrive.
const OVERLAY: u32 = WM_USER + 79;
const VALUE: u32 = WM_USER + 64;
const STATE: u32 = WM_USER + 65;
/// The whole of a progress bar.
const WHOLE: isize = 65534;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Pace {
    Going,
    Paused,
    Failed,
}

/// What is drawn on one app.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Mark {
    /// Empty for a sign that only asks to be noticed.
    pub badge: Option<String>,
    /// Percent.
    pub progress: Option<(u8, Pace)>,
}

#[derive(Default)]
struct Told {
    progress: HashMap<isize, (u8, Pace)>,
    overlays: Vec<isize>,
    /// By the app's id in small letters.
    counts: HashMap<String, String>,
}

static TOLD: Mutex<Option<Told>> = Mutex::new(None);
static OWNER: AtomicIsize = AtomicIsize::new(0);
static THREAD: Mutex<Option<(u32, JoinHandle<()>)>> = Mutex::new(None);

fn tell(change: impl FnOnce(&mut Told) -> bool) {
    let changed = TOLD
        .lock()
        .is_ok_and(|mut told| change(told.get_or_insert_default()));
    if changed {
        unsafe {
            let owner = HWND(OWNER.load(Relaxed) as *mut _);
            let _ = PostMessageW(Some(owner), CHANGED, WPARAM(0), LPARAM(0));
        }
    }
}

/// The mark of an app, given which windows are open for which app.
pub fn mark(app: &App, windows: &[(App, isize)]) -> Mark {
    let Ok(told) = TOLD.lock() else {
        return Mark::default();
    };
    let Some(told) = told.as_ref() else {
        return Mark::default();
    };
    let mut mine = windows
        .iter()
        .filter(|(other, _)| other.same_destination(app))
        .map(|(_, window)| *window);
    let progress = mine
        .clone()
        .find_map(|window| told.progress.get(&window).copied());
    let badge = app
        .app_id()
        .and_then(|id| told.counts.get(&id.to_lowercase()).cloned())
        .or_else(|| {
            mine.any(|window| told.overlays.contains(&window))
                .then(String::new)
        });
    Mark { badge, progress }
}

/// What a window said about its progress, on top of what it said before.
fn progressed(was: Option<(u8, Pace)>, message: u32, value: isize) -> Option<(u8, Pace)> {
    // Paused, error and normal as the taskbar numbers them.
    const NORMAL: isize = 2;
    const ERROR: isize = 4;
    const PAUSED: isize = 8;
    let percent = |or| was.map_or(or, |(percent, _)| percent);
    match (message, value) {
        (VALUE, _) => Some((
            (value.clamp(0, WHOLE) * 100 / WHOLE) as u8,
            was.map_or(Pace::Going, |(_, pace)| pace),
        )),
        (_, NORMAL) => Some((percent(0), Pace::Going)),
        (_, PAUSED) => Some((percent(100), Pace::Paused)),
        (_, ERROR) => Some((percent(100), Pace::Failed)),
        // Finished, or at work without knowing for how long.
        _ => None,
    }
}

// ---- standing in for the list of tasks ----

fn class_of(window: HWND) -> String {
    let mut name = [0u16; 64];
    let length = unsafe { GetClassNameW(window, &mut name) }.max(0) as usize;
    String::from_utf16_lossy(&name[..length])
}

/// A list of tasks that is there and is not ours.
fn foreign(handle: HANDLE) -> Option<HWND> {
    let window = HWND(handle.0);
    (unsafe { IsWindow(Some(window)) }.as_bool() && class_of(window) != CLASS).then_some(window)
}

fn taskbar() -> Option<HWND> {
    unsafe { FindWindowW(w!("Shell_TrayWnd"), None) }.ok()
}

fn real_tasks() -> Option<HWND> {
    let bar = taskbar()?;
    unsafe { foreign(GetPropW(bar, REAL)).or_else(|| foreign(GetPropW(bar, TASKS))) }
}

fn stand_in(ours: HWND) {
    let Some(bar) = taskbar() else {
        return;
    };
    unsafe {
        let now = GetPropW(bar, TASKS);
        if now.0 == ours.0 {
            return;
        }
        if let Some(real) = foreign(now) {
            let _ = SetPropW(bar, REAL, Some(HANDLE(real.0)));
        }
        if foreign(GetPropW(bar, REAL)).is_some() {
            let _ = SetPropW(bar, TASKS, Some(HANDLE(ours.0)));
        }
    }
}

/// Gives Explorer its own list of tasks back. Also repairs what a copy that was
/// ended by force left behind.
pub fn give_back() {
    let Some(bar) = taskbar() else {
        return;
    };
    unsafe {
        if let Some(real) = foreign(GetPropW(bar, REAL)) {
            if foreign(GetPropW(bar, TASKS)).is_none() {
                let _ = SetPropW(bar, TASKS, Some(HANDLE(real.0)));
            }
            let _ = RemovePropW(bar, REAL);
        }
    }
}

unsafe extern "system" fn procedure(window: HWND, message: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if !(WM_USER..WM_APP).contains(&message) {
            return DefWindowProcW(window, message, wp, lp);
        }
        let target = wp.0 as isize;
        if matches!(message, VALUE | STATE) {
            tell(|told| {
                let was = told.progress.get(&target).copied();
                let now = progressed(was, message, lp.0);
                match now {
                    Some(now) => told.progress.insert(target, now),
                    None => told.progress.remove(&target),
                };
                was != now
            });
        }
        if message == OVERLAY {
            tell(|told| {
                let had = told.overlays.contains(&target);
                told.overlays.retain(|held| *held != target);
                if lp.0 != 0 {
                    told.overlays.push(target);
                }
                had != (lp.0 != 0)
            });
        }
        // Everything goes on to Explorer, which still has its own taskbar.
        let mut result = 0usize;
        if let Some(real) = real_tasks() {
            SendMessageTimeoutW(
                real,
                message,
                wp,
                lp,
                SMTO_ABORTIFHUNG | SMTO_NOTIMEOUTIFNOTHUNG,
                1500,
                Some(&mut result),
            );
        }
        LRESULT(result as isize)
    }
}

// ---- the counts of Store apps ----

#[link(name = "winsqlite3", kind = "raw-dylib")]
unsafe extern "system" {
    fn sqlite3_open_v2(
        path: *const c_char,
        db: *mut *mut c_void,
        flags: c_int,
        vfs: *const c_char,
    ) -> c_int;
    fn sqlite3_close(db: *mut c_void) -> c_int;
    fn sqlite3_prepare_v2(
        db: *mut c_void,
        sql: *const c_char,
        length: c_int,
        statement: *mut *mut c_void,
        tail: *mut *const c_char,
    ) -> c_int;
    fn sqlite3_step(statement: *mut c_void) -> c_int;
    fn sqlite3_column_blob(statement: *mut c_void, column: c_int) -> *const u8;
    fn sqlite3_column_bytes(statement: *mut c_void, column: c_int) -> c_int;
    fn sqlite3_finalize(statement: *mut c_void) -> c_int;
}

/// Only badges are asked for: the text of notifications is never read.
const BADGES: &CStr = c"SELECT h.PrimaryId, n.Payload FROM Notification n \
    JOIN NotificationHandler h ON h.RecordId = n.HandlerId \
    WHERE n.Type = 'badge' ORDER BY n.ArrivalTime";

fn database() -> Option<PathBuf> {
    let local = std::env::var_os("LOCALAPPDATA")?;
    Some(PathBuf::from(local).join(r"Microsoft\Windows\Notifications\wpndatabase.db"))
}

/// Changes whenever a notification comes or goes, and costs little to ask.
fn stamp() -> [Option<(u64, SystemTime)>; 2] {
    let of = |path: PathBuf| {
        let metadata = std::fs::File::open(path).ok()?.metadata().ok()?;
        Some((metadata.len(), metadata.modified().ok()?))
    };
    let Some(path) = database() else {
        return [None; 2];
    };
    let mut log = path.clone().into_os_string();
    log.push("-wal");
    [of(path), of(log.into())]
}

fn count(xml: &str) -> Option<String> {
    let tag = &xml[xml.find("<badge")?..];
    let rest = &tag[tag.find("value=")? + 6..];
    let quote = rest.chars().next()?;
    let value = rest[1..].split(quote).next()?;
    match value.trim().parse::<u32>() {
        Ok(0) => None,
        Ok(number) if number > 99 => Some("99+".into()),
        Ok(number) => Some(number.to_string()),
        Err(_) => [
            "activity",
            "alarm",
            "alert",
            "attention",
            "error",
            "newMessage",
        ]
        .contains(&value)
        .then(String::new),
    }
}

/// `None` when the list cannot be read just now.
fn counts() -> Option<HashMap<String, String>> {
    let path = CString::new(database()?.to_str()?).ok()?;
    let mut found = HashMap::new();
    // Every pointer lives through the calls, and both handles are closed.
    unsafe {
        let mut db = std::ptr::null_mut();
        let mut statement = std::ptr::null_mut();
        // 1 is read only.
        let opened = sqlite3_open_v2(path.as_ptr(), &mut db, 1, std::ptr::null()) == 0;
        let ready = opened
            && sqlite3_prepare_v2(
                db,
                BADGES.as_ptr(),
                -1,
                &mut statement,
                std::ptr::null_mut(),
            ) == 0;
        let mut end = 0;
        loop {
            if !ready {
                break;
            }
            end = sqlite3_step(statement);
            // 100 is a row.
            if end != 100 {
                break;
            }
            let text = |column| {
                let start = sqlite3_column_blob(statement, column);
                let length = sqlite3_column_bytes(statement, column).max(0) as usize;
                if start.is_null() {
                    String::new()
                } else {
                    String::from_utf8_lossy(std::slice::from_raw_parts(start, length)).into_owned()
                }
            };
            let (app, xml) = (text(0).to_lowercase(), text(1));
            // The last one counts, also when it takes the number away.
            match count(&xml) {
                Some(value) => found.insert(app, value),
                None => found.remove(&app),
            };
        }
        sqlite3_finalize(statement);
        sqlite3_close(db);
        // 101 is the end of the rows.
        (end == 101).then_some(found)
    }
}

fn run(ready: std::sync::mpsc::Sender<u32>) {
    unsafe {
        let Ok(instance) = GetModuleHandleW(None) else {
            return;
        };
        let class = wide(CLASS);
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(procedure),
            hInstance: instance.into(),
            lpszClassName: PCWSTR(class.as_ptr()),
            ..Default::default()
        });
        let Ok(window) = CreateWindowExW(
            Default::default(),
            PCWSTR(class.as_ptr()),
            None,
            Default::default(),
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            Some(instance.into()),
            None,
        ) else {
            return;
        };
        // Programs running as administrator may report to us too.
        for message in WM_USER..WM_USER + 128 {
            let _ = ChangeWindowMessageFilterEx(window, message, MSGFLT_ALLOW, None);
        }
        give_back();
        stand_in(window);
        // Programs then tell the new list where they are.
        let _ = SendNotifyMessageW(
            HWND_BROADCAST,
            RegisterWindowMessageW(w!("TaskbarButtonCreated")),
            WPARAM(0),
            LPARAM(0),
        );
        SetTimer(None, 0, 2000, None);
        let _ = ready.send(GetCurrentThreadId());
        let mut seen = [None; 2];
        let mut message = MSG::default();
        let mut first = true;
        while GetMessageW(&mut message, None, 0, 0).as_bool() {
            if message.message == WM_TIMER {
                // Explorer makes a new list whenever it starts again.
                stand_in(window);
                let now = stamp();
                if (first || now != seen)
                    && let Some(found) = counts()
                {
                    seen = now;
                    first = false;
                    tell(|told| {
                        let changed = told.counts != found;
                        told.counts = found;
                        changed
                    });
                }
                tell(|told| {
                    let before = told.progress.len() + told.overlays.len();
                    let open = |window: isize| IsWindow(Some(HWND(window as *mut _))).as_bool();
                    told.progress.retain(|window, _| open(*window));
                    told.overlays.retain(|window| open(*window));
                    before != told.progress.len() + told.overlays.len()
                });
            }
            DispatchMessageW(&message);
        }
        give_back();
        let _ = DestroyWindow(window);
    }
}

/// Starts or stops the marks. `owner` is told with [`CHANGED`].
pub fn set(on: bool, owner: HWND) {
    OWNER.store(owner.0 as isize, Relaxed);
    let Ok(mut thread) = THREAD.lock() else {
        return;
    };
    if on {
        if thread.is_none() {
            let (send, receive) = std::sync::mpsc::channel();
            let handle = std::thread::spawn(move || run(send));
            if let Ok(id) = receive.recv() {
                *thread = Some((id, handle));
            }
        }
        return;
    }
    if let Some((id, handle)) = thread.take() {
        unsafe {
            let _ = PostThreadMessageW(id, WM_QUIT, WPARAM(0), LPARAM(0));
        }
        let _ = handle.join();
        if let Ok(mut told) = TOLD.lock() {
            *told = None;
        }
    }
    give_back();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_grows_pauses_and_ends() {
        let half = progressed(None, VALUE, WHOLE / 2);
        assert_eq!(half, Some((50, Pace::Going)));
        assert_eq!(progressed(half, STATE, 8), Some((50, Pace::Paused)));
        assert_eq!(progressed(half, STATE, 0), None);
    }

    #[test]
    fn badges_are_numbers_or_signs() {
        assert_eq!(count(r#"<badge value="7"/>"#).as_deref(), Some("7"));
        assert_eq!(count("<badge value='250'/>").as_deref(), Some("99+"));
        assert_eq!(count(r#"<badge value="newMessage"/>"#).as_deref(), Some(""));
        assert_eq!(count(r#"<badge value="0"/>"#), None);
        assert_eq!(count(r#"<toast value="3"/>"#), None);
    }
}
