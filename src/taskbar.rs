//! Puts the Windows taskbar away while the dock stands in for it.
//!
//! What it was set to is written beside the settings first, so a run that ended
//! badly still gives the taskbar back the next time GlassDrift starts.

use std::path::{Path, PathBuf};

use windows::Win32::Foundation::{HWND, LPARAM};
use windows::Win32::UI::Shell::{
    ABM_GETSTATE, ABM_SETSTATE, ABS_AUTOHIDE, APPBARDATA, SHAppBarMessage,
};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowExW, FindWindowW, IsWindowVisible, SW_HIDE, SW_SHOWNA, ShowWindow,
};
use windows::core::{PCWSTR, w};

fn marker(settings: &Path) -> PathBuf {
    settings.with_file_name("taskbar-state")
}

/// Every taskbar: the main one, then one for each further display.
fn taskbars() -> Vec<HWND> {
    let mut bars: Vec<HWND> = unsafe { FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()) }
        .into_iter()
        .collect();
    let mut after = None;
    while let Ok(bar) =
        unsafe { FindWindowExW(None, after, w!("Shell_SecondaryTrayWnd"), PCWSTR::null()) }
    {
        bars.push(bar);
        after = Some(bar);
    }
    bars
}

fn appbar(state: isize) -> APPBARDATA {
    APPBARDATA {
        cbSize: std::mem::size_of::<APPBARDATA>() as u32,
        hWnd: unsafe { FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()) }.unwrap_or_default(),
        lParam: LPARAM(state),
        ..Default::default()
    }
}

/// Hides the taskbar. Safe to call again; Windows brings it back now and then.
pub fn hide(settings: &Path) {
    let marker = marker(settings);
    if !marker.exists() {
        let was = unsafe { SHAppBarMessage(ABM_GETSTATE, &mut appbar(0)) };
        // Without a note of how it was, it is left alone.
        if std::fs::write(&marker, was.to_string()).is_err() {
            return;
        }
        // Auto-hide gives its strip of the screen back to other windows.
        unsafe {
            SHAppBarMessage(
                ABM_SETSTATE,
                &mut appbar(was as isize | ABS_AUTOHIDE as isize),
            );
        }
    }
    for bar in taskbars() {
        unsafe {
            if IsWindowVisible(bar).as_bool() {
                let _ = ShowWindow(bar, SW_HIDE);
            }
        }
    }
}

/// Puts the taskbar back as it was. Does nothing unless GlassDrift hid it.
pub fn restore(settings: &Path) {
    let marker = marker(settings);
    let Ok(was) = std::fs::read_to_string(&marker) else {
        return;
    };
    for bar in taskbars() {
        unsafe {
            let _ = ShowWindow(bar, SW_SHOWNA);
        }
    }
    unsafe {
        SHAppBarMessage(ABM_SETSTATE, &mut appbar(was.trim().parse().unwrap_or(0)));
    }
    let _ = std::fs::remove_file(marker);
}
