//! Ends a program from the Resource Monitor or `kill <name>` in search, always
//! asking first.

use crate::wide;
use std::sync::atomic::{AtomicBool, Ordering};
use windows::Win32::Foundation::{CloseHandle, HWND};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Threading::{OpenProcess, PROCESS_TERMINATE, TerminateProcess};
use windows::Win32::UI::WindowsAndMessaging::{
    IDYES, MB_DEFBUTTON2, MB_ICONWARNING, MB_OK, MB_SETFOREGROUND, MB_TOPMOST, MB_YESNO,
    MessageBoxW, SetForegroundWindow,
};
use windows::core::PCWSTR;

/// What a search result that ends a program is opened with.
pub const URI: &str = "glassdrift:kill:";

/// Windows stops working, or signs out, without these.
const PROTECTED: [&str; 14] = [
    "[system process]",
    "system",
    "registry",
    "memory compression",
    "smss.exe",
    "csrss.exe",
    "wininit.exe",
    "winlogon.exe",
    "services.exe",
    "lsass.exe",
    "svchost.exe",
    "fontdrvhost.exe",
    "dwm.exe",
    "explorer.exe",
];

static ASKING: AtomicBool = AtomicBool::new(false);

/// Whether the question is on screen.
pub fn asking() -> bool {
    ASKING.load(Ordering::Relaxed)
}

/// The name being looked for in `kill <name>`.
pub fn query(text: &str) -> Option<&str> {
    let (word, rest) = text.trim_start().split_once(' ')?;
    word.eq_ignore_ascii_case("kill").then(|| rest.trim())
}

/// Whether a process may be offered for ending.
pub fn allowed(pid: u32, name: &str) -> bool {
    pid != 0
        && pid != std::process::id()
        && !PROTECTED.iter().any(|item| name.eq_ignore_ascii_case(item))
}

fn processes() -> Vec<(u32, String)> {
    let mut found = Vec::new();
    unsafe {
        let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return found;
        };
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut more = Process32FirstW(snapshot, &mut entry);
        while more.is_ok() {
            let end = entry.szExeFile.iter().position(|&unit| unit == 0);
            let name = &entry.szExeFile[..end.unwrap_or(entry.szExeFile.len())];
            found.push((entry.th32ProcessID, String::from_utf16_lossy(name)));
            more = Process32NextW(snapshot, &mut entry);
        }
        let _ = CloseHandle(snapshot);
    }
    found
}

/// Whether Windows lets us end it; programs run as administrator do not.
fn endable(pid: u32) -> bool {
    unsafe {
        OpenProcess(PROCESS_TERMINATE, false, pid)
            .map(|handle| {
                let _ = CloseHandle(handle);
            })
            .is_ok()
    }
}

/// Running programs matching `filter` with how many processes each has, those
/// that start with it first.
pub fn running(filter: &str) -> Vec<(String, usize)> {
    let found = processes()
        .into_iter()
        .filter(|(pid, name)| allowed(*pid, name) && endable(*pid))
        .map(|(_, name)| name);
    matching(found, filter)
}

fn matching(names: impl Iterator<Item = String>, filter: &str) -> Vec<(String, usize)> {
    let filter = filter.to_lowercase();
    let mut groups = std::collections::BTreeMap::<(bool, String), (String, usize)>::new();
    for name in names {
        let lower = name.to_lowercase();
        if lower.contains(&filter) {
            groups
                .entry((!lower.starts_with(&filter), lower))
                .or_insert((name, 0))
                .1 += 1;
        }
    }
    groups.into_values().collect()
}

fn message(owner: Option<HWND>, text: &str, style: u32) -> bool {
    let (text, title) = (wide(text), wide("GlassDrift"));
    let style = windows::Win32::UI::WindowsAndMessaging::MESSAGEBOX_STYLE(style);
    unsafe {
        MessageBoxW(
            owner,
            PCWSTR(text.as_ptr()),
            PCWSTR(title.as_ptr()),
            style | MB_TOPMOST | MB_SETFOREGROUND,
        ) == IDYES
    }
}

/// Asks, then ends one process, or with no `pid` every process of that name.
/// Runs on its own thread, and gives the focus back to `back` afterwards.
pub fn ask(name: String, pid: Option<u32>, back: Option<isize>) {
    if ASKING.swap(true, Ordering::Relaxed) {
        return;
    }
    std::thread::spawn(move || {
        let targets = |wanted: &str| -> Vec<u32> {
            processes()
                .into_iter()
                .filter(|(id, found)| {
                    found.eq_ignore_ascii_case(wanted)
                        && pid.is_none_or(|pid| pid == *id)
                        && allowed(*id, found)
                })
                .map(|(id, _)| id)
                .collect()
        };
        let count = targets(&name).len();
        let question = match count {
            0 => None,
            1 => Some(format!("End {name}?")),
            _ => Some(format!("End all {count} processes of {name}?")),
        };
        if let Some(question) = question {
            let text = format!("{question}\n\nUnsaved work in it will be lost.");
            let style = MB_YESNO.0 | MB_ICONWARNING.0 | MB_DEFBUTTON2.0;
            if message(None, &text, style) {
                // Looked up again: the answer may have taken a while.
                let mut refused = false;
                for id in targets(&name) {
                    unsafe {
                        match OpenProcess(PROCESS_TERMINATE, false, id) {
                            Ok(handle) => {
                                refused |= TerminateProcess(handle, 1).is_err();
                                let _ = CloseHandle(handle);
                            }
                            Err(_) => refused = true,
                        }
                    }
                }
                if refused {
                    let text = format!("Windows would not end {name}. Try Task Manager.");
                    message(None, &text, MB_OK.0 | MB_ICONWARNING.0);
                }
            }
        }
        if let Some(back) = back {
            unsafe {
                let _ = SetForegroundWindow(HWND(back as *mut _));
            }
        }
        ASKING.store(false, Ordering::Relaxed);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kill_takes_a_name_after_the_word() {
        assert_eq!(query("kill notepad"), Some("notepad"));
        assert_eq!(query("  KILL  "), Some(""));
        assert_eq!(query("kill"), None);
        assert_eq!(query("killer app"), None);
    }

    #[test]
    fn windows_and_glassdrift_are_never_offered() {
        assert!(!allowed(700, "CSRSS.EXE"));
        assert!(!allowed(700, "explorer.exe"));
        assert!(!allowed(std::process::id(), "glassdrift.exe"));
        assert!(allowed(700, "notepad.exe"));
    }

    #[test]
    fn matches_are_grouped_with_prefixes_first() {
        let names = ["Snote.exe", "note.exe", "Note.exe", "paint.exe"];
        assert_eq!(
            matching(names.into_iter().map(String::from), "note"),
            [("note.exe".to_owned(), 2), ("Snote.exe".to_owned(), 1)]
        );
    }
}
