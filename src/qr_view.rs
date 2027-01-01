//! The window a QR code is shown in, to be read by a phone. Any click, Escape or
//! looking away closes it.

use crate::{qr, theme, wide};
use std::cell::RefCell;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForSystem;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

/// What a search result that shows a code is opened with.
pub const URI: &str = "glassdrift:qr:";

/// The empty edge a code needs around it, in squares.
const QUIET: i32 = 4;

thread_local! {
    static SHOWN: RefCell<Option<(qr::Code, String, i32)>> = const { RefCell::new(None) };
}

/// The text after `qr ` in search.
pub fn query(text: &str) -> Option<&str> {
    let (word, rest) = text.trim_start().split_once(' ')?;
    word.eq_ignore_ascii_case("qr").then(|| rest.trim())
}

/// Whether a code can hold the text.
pub fn fits(text: &str) -> bool {
    !text.is_empty() && qr::code(text).is_some()
}

pub fn show(text: &str) {
    let Some(code) = qr::code(text) else {
        return;
    };
    let scale = unsafe { GetDpiForSystem() }.max(96) as f32 / 96.0;
    let side = code.size as i32 + 2 * QUIET;
    let cell = ((340.0 * scale) as i32 / side).max(2);
    let (width, caption) = (side * cell, (34.0 * scale).round() as i32);
    SHOWN.set(Some((code, text.to_owned(), cell)));
    unsafe {
        let Ok(instance) = GetModuleHandleW(None) else {
            return;
        };
        let class = w!("GlassDriftQr");
        // Fails harmlessly once the class is there.
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(procedure),
            hInstance: instance.into(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: class,
            ..Default::default()
        });
        let mut point = POINT::default();
        let _ = GetCursorPos(&mut point);
        let mut monitor = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let _ = GetMonitorInfoW(
            MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST),
            &mut monitor,
        );
        let work = monitor.rcWork;
        if let Ok(window) = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            class,
            w!("GlassDrift QR code"),
            WS_POPUP | WS_BORDER,
            (work.left + work.right - width) / 2,
            (work.top + work.bottom - width - caption) / 2,
            width + 2,
            width + caption + 2,
            None,
            None,
            Some(instance.into()),
            None,
        ) {
            let fresh = !IsWindowVisible(window).as_bool();
            let _ = ShowWindow(window, SW_SHOW);
            if fresh {
                crate::motion::spring_in(window);
            }
            let _ = SetForegroundWindow(window);
        }
    }
}

fn paint(dc: HDC) {
    SHOWN.with_borrow(|shown| {
        let Some((code, text, cell)) = shown else {
            return;
        };
        let width = (code.size as i32 + 2 * QUIET) * cell;
        let height = width + unsafe { GetDpiForSystem() }.max(96) as i32 * 34 / 96;
        unsafe {
            // Black on white whatever the theme: cameras read it best.
            let fill = |rect: RECT, brush| {
                FillRect(dc, &rect, brush);
            };
            let white = HBRUSH(GetStockObject(WHITE_BRUSH).0);
            let black = HBRUSH(GetStockObject(BLACK_BRUSH).0);
            fill(
                RECT {
                    left: 0,
                    top: 0,
                    right: width,
                    bottom: height,
                },
                white,
            );
            for y in 0..code.size {
                for x in 0..code.size {
                    if code.dark(x, y) {
                        let left = (x as i32 + QUIET) * cell;
                        let top = (y as i32 + QUIET) * cell;
                        fill(
                            RECT {
                                left,
                                top,
                                right: left + cell,
                                bottom: top + cell,
                            },
                            black,
                        );
                    }
                }
            }
            let font = theme::font(-(height - width) * 2 / 5, 500);
            let old = SelectObject(dc, font.into());
            SetBkMode(dc, TRANSPARENT);
            SetTextColor(dc, theme::rgb(40, 40, 40));
            let mut units = wide(text.lines().next().unwrap_or_default());
            let count = units.len() - 1;
            let mut bounds = RECT {
                left: *cell * 2,
                top: width - cell,
                right: width - cell * 2,
                bottom: height - 4,
            };
            theme::draw_text(
                dc,
                &mut units[..count],
                &mut bounds,
                DT_CENTER | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
            );
            SelectObject(dc, old);
            let _ = DeleteObject(font.into());
        }
    });
}

unsafe extern "system" fn procedure(hwnd: HWND, message: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match message {
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let dc = BeginPaint(hwnd, &mut ps);
                paint(dc);
                let _ = EndPaint(hwnd, &ps);
            }
            WM_LBUTTONUP | WM_RBUTTONUP | WM_CLOSE => {
                let _ = DestroyWindow(hwnd);
            }
            WM_KEYDOWN if wp.0 == 0x1b => {
                let _ = DestroyWindow(hwnd);
            }
            WM_ACTIVATE if wp.0 & 0xffff == WA_INACTIVE as usize => {
                let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
            _ => return DefWindowProcW(hwnd, message, wp, lp),
        }
        LRESULT(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn qr_takes_the_text_after_the_word() {
        assert_eq!(query("qr https://example.com"), Some("https://example.com"));
        assert_eq!(query("QR "), Some(""));
        assert_eq!(query("qrcode x"), None);
        assert!(fits("hello") && !fits("") && !fits(&"x".repeat(5000)));
    }
}
