//! GlassDrift's own popup menu. The system menu keeps its own frame, spacing and
//! animation even when the items are owner drawn, so the whole window is ours.

use crate::{
    theme::{self, Palette},
    wide,
};
use std::cell::{Cell, RefCell};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetCapture, ReleaseCapture, SetCapture, SetFocus, VK_DOWN, VK_END, VK_ESCAPE, VK_HOME,
    VK_RETURN, VK_SPACE, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

/// `(command, label, checked)`. A command of zero is a separator.
pub type Entry<'a> = (usize, &'a str, bool);

const PADDING: i32 = 6;
const ROW: i32 = 38;
const SEPARATOR: i32 = 11;
const CHECK_COLUMN: i32 = 30;
const MIN_WIDTH: i32 = 200;
const MAX_WIDTH: i32 = 420;

struct Item {
    command: usize,
    label: String,
    checked: bool,
    top: i32,
    bottom: i32,
}

struct Menu {
    items: Vec<Item>,
    scale: f32,
    palette: Palette,
    buffer: RefCell<Option<crate::dock::Dib>>,
    glass: Option<crate::dock::Dib>,
    hover: Cell<Option<usize>>,
    choice: Cell<usize>,
    done: Cell<bool>,
}

impl Menu {
    fn px(&self, value: i32) -> i32 {
        (value as f32 * self.scale).round() as i32
    }

    fn item_at(&self, window: HWND, lp: LPARAM) -> Option<usize> {
        let (x, y) = (i32::from(lp.0 as i16), i32::from((lp.0 >> 16) as i16));
        let mut client = RECT::default();
        unsafe {
            let _ = GetClientRect(window, &mut client);
        }
        if x < 0 || x >= client.right {
            return None;
        }
        self.items
            .iter()
            .position(|item| item.command != 0 && y >= item.top && y < item.bottom)
    }

    fn inside(window: HWND, lp: LPARAM) -> bool {
        let (x, y) = (i32::from(lp.0 as i16), i32::from((lp.0 >> 16) as i16));
        let mut client = RECT::default();
        unsafe {
            let _ = GetClientRect(window, &mut client);
        }
        (0..client.right).contains(&x) && (0..client.bottom).contains(&y)
    }

    fn set_hover(&self, window: HWND, item: Option<usize>) {
        if self.hover.replace(item) != item {
            unsafe {
                let _ = InvalidateRect(Some(window), None, false);
            }
        }
    }

    /// Moves the highlight by one row, skipping separators and wrapping.
    fn step(&self, window: HWND, forward: bool) {
        let count = self.items.len();
        let mut index = self
            .hover
            .get()
            .unwrap_or(if forward { count - 1 } else { 0 });
        for _ in 0..count {
            index = (index + if forward { 1 } else { count - 1 }) % count;
            if self.items[index].command != 0 {
                self.set_hover(window, Some(index));
                return;
            }
        }
    }

    fn choose(&self, item: Option<usize>) {
        if let Some(item) = item.and_then(|index| self.items.get(index)) {
            self.choice.set(item.command);
            self.done.set(true);
        }
    }

    fn draw(&self, dc: HDC, client: RECT) {
        let palette = &self.palette;
        if let Some(glass) = self.glass.as_ref() {
            unsafe {
                let _ = BitBlt(
                    dc,
                    0,
                    0,
                    client.right,
                    client.bottom,
                    Some(glass.dc),
                    0,
                    0,
                    SRCCOPY,
                );
            }
        } else {
            theme::backdrop(dc, client, palette);
        }
        let font = theme::font(-self.px(theme::BODY), 400);
        let previous = unsafe {
            SetBkMode(dc, TRANSPARENT);
            SelectObject(dc, font.into())
        };
        for (index, item) in self.items.iter().enumerate() {
            let row = RECT {
                left: self.px(PADDING),
                top: item.top,
                right: client.right - self.px(PADDING),
                bottom: item.bottom,
            };
            if item.command == 0 {
                let middle = (item.top + item.bottom) / 2;
                let line = RECT {
                    left: row.left + self.px(8),
                    right: row.right - self.px(8),
                    top: middle,
                    bottom: middle + 1,
                };
                unsafe {
                    let brush = CreateSolidBrush(palette.edge);
                    FillRect(dc, &line, brush);
                    let _ = DeleteObject(brush.into());
                }
                continue;
            }
            let hovered = self.hover.get() == Some(index);
            if hovered {
                theme::round(
                    dc,
                    row,
                    row.bottom - row.top,
                    palette.selected,
                    if palette.high {
                        palette.accent
                    } else {
                        palette.selected
                    },
                    1,
                );
            }
            unsafe {
                SetTextColor(
                    dc,
                    if hovered {
                        theme::rgb(255, 255, 255)
                    } else {
                        palette.ink
                    },
                );
            }
            if item.checked {
                draw_text(
                    dc,
                    "✓",
                    RECT {
                        right: row.left + self.px(CHECK_COLUMN),
                        ..row
                    },
                    DT_CENTER,
                );
            }
            draw_text(
                dc,
                &item.label,
                RECT {
                    left: row.left + self.px(CHECK_COLUMN),
                    right: row.right - self.px(10),
                    ..row
                },
                DT_LEFT,
            );
        }
        unsafe {
            SelectObject(dc, previous);
            let _ = DeleteObject(font.into());
        }
    }
}

fn draw_text(dc: HDC, value: &str, mut bounds: RECT, alignment: DRAW_TEXT_FORMAT) {
    let mut units = wide(value);
    let length = units.len() - 1;
    crate::theme::draw_text(
        dc,
        &mut units[..length],
        &mut bounds,
        alignment | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
    );
}

/// Shows the menu with its top-left corner at `point` and blocks until the user
/// picks a command or dismisses it. Returns zero when dismissed.
pub fn track(owner: HWND, point: POINT, entries: &[Entry<'_>]) -> usize {
    if entries.is_empty() {
        return 0;
    }
    unsafe {
        let Ok(module) = GetModuleHandleW(None) else {
            return 0;
        };
        let instance: HINSTANCE = module.into();
        let class = w!("GlassDriftMenu");
        // Registering again fails harmlessly once the class exists.
        RegisterClassW(&WNDCLASSW {
            style: CS_DROPSHADOW,
            lpfnWndProc: Some(menu_proc),
            hInstance: instance,
            lpszClassName: class,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            ..Default::default()
        });

        let monitor = MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST);
        let (mut dpi, mut unused) = (96, 96);
        let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut unused);
        let scale = dpi as f32 / 96.0;
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(monitor, &mut info).as_bool() {
            return 0;
        }

        let mut menu = Menu {
            items: Vec::with_capacity(entries.len()),
            scale,
            palette: Palette::current(),
            buffer: Default::default(),
            glass: None,
            hover: Cell::new(None),
            choice: Cell::new(0),
            done: Cell::new(false),
        };
        let mut top = menu.px(PADDING);
        for &(command, label, checked) in entries {
            let bottom = top + menu.px(if command == 0 { SEPARATOR } else { ROW });
            menu.items.push(Item {
                command,
                label: label.to_owned(),
                checked,
                top,
                bottom,
            });
            top = bottom;
        }
        let height = top + menu.px(PADDING);

        let screen = GetDC(None);
        let font = theme::font(-menu.px(theme::BODY), 400);
        let previous = SelectObject(screen, font.into());
        let widest = entries
            .iter()
            .map(|(_, label, _)| {
                let units = wide(label);
                let mut extent = SIZE::default();
                let _ = GetTextExtentPoint32W(screen, &units[..units.len() - 1], &mut extent);
                extent.cx
            })
            .max()
            .unwrap_or(0);
        SelectObject(screen, previous);
        let _ = DeleteObject(font.into());
        ReleaseDC(None, screen);
        let width = (widest + menu.px(PADDING * 2 + CHECK_COLUMN + 24))
            .clamp(menu.px(MIN_WIDTH), menu.px(MAX_WIDTH));

        // Open toward whichever side has room, like other menus.
        let work = info.rcWork;
        let x = if point.x + width > work.right {
            point.x - width
        } else {
            point.x
        };
        let y = if point.y + height > work.bottom {
            point.y - height
        } else {
            point.y
        };
        let x = x.clamp(work.left, (work.right - width).max(work.left));
        let y = y.clamp(work.top, (work.bottom - height).max(work.top));

        if !menu.palette.high {
            let area = RECT {
                left: x,
                top: y,
                right: x + width,
                bottom: y + height,
            };
            menu.glass = theme::glass_image(area, info.rcMonitor, scale, 8.0);
        }

        let foreground = GetForegroundWindow();
        let Ok(window) = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            class,
            PCWSTR::null(),
            WS_POPUP,
            x,
            y,
            width,
            height,
            Some(owner),
            None,
            Some(instance),
            Some((&menu as *const Menu).cast()),
        ) else {
            return 0;
        };
        theme::round_window(window, &menu.palette);
        let fresh = !IsWindowVisible(window).as_bool();
        let _ = ShowWindow(window, SW_SHOW);
        if fresh {
            crate::motion::spring_in(window);
        }
        let _ = SetForegroundWindow(window);
        let _ = SetFocus(Some(window));
        SetCapture(window);

        let mut message = MSG::default();
        while !menu.done.get() {
            let result = GetMessageW(&mut message, None, 0, 0);
            if result.0 <= 0 {
                if result.0 == 0 {
                    PostQuitMessage(message.wParam.0 as i32);
                }
                break;
            }
            DispatchMessageW(&message);
            // Capture is lost when another window takes over.
            if GetCapture() != window {
                break;
            }
        }

        if GetCapture() == window {
            menu.done.set(true);
            let _ = ReleaseCapture();
        }
        let owned_focus = GetForegroundWindow() == window;
        let _ = DestroyWindow(window);
        if owned_focus && !foreground.is_invalid() {
            let _ = SetForegroundWindow(foreground);
        }
        menu.choice.get()
    }
}

unsafe extern "system" fn menu_proc(window: HWND, message: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if message == WM_NCCREATE {
            let create = &*(lp.0 as *const CREATESTRUCTW);
            SetWindowLongPtrW(window, GWLP_USERDATA, create.lpCreateParams as isize);
        }
        // Valid while `track` runs; it destroys the window before returning.
        let Some(menu) = (GetWindowLongPtrW(window, GWLP_USERDATA) as *const Menu).as_ref() else {
            return DefWindowProcW(window, message, wp, lp);
        };
        match message {
            WM_ERASEBKGND => return LRESULT(1),
            WM_PAINT => {
                let mut client = RECT::default();
                let _ = GetClientRect(window, &mut client);
                crate::panel::paint_buffered(window, &menu.buffer, |dc| menu.draw(dc, client));
            }
            WM_MOUSEMOVE => menu.set_hover(window, menu.item_at(window, lp)),
            WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN if !Menu::inside(window, lp) => {
                menu.done.set(true);
            }
            WM_LBUTTONUP => menu.choose(menu.item_at(window, lp)),
            WM_KEYDOWN => match wp.0 as u16 {
                key if key == VK_ESCAPE.0 => menu.done.set(true),
                key if key == VK_DOWN.0 => menu.step(window, true),
                key if key == VK_UP.0 => menu.step(window, false),
                key if key == VK_HOME.0 => {
                    menu.hover.set(None);
                    menu.step(window, true);
                }
                key if key == VK_END.0 => {
                    menu.hover.set(None);
                    menu.step(window, false);
                }
                key if key == VK_RETURN.0 || key == VK_SPACE.0 => menu.choose(menu.hover.get()),
                _ => {}
            },
            WM_ACTIVATE if wp.0 & 0xffff == WA_INACTIVE as usize => menu.done.set(true),
            _ => return DefWindowProcW(window, message, wp, lp),
        }
        LRESULT(0)
    }
}

/// The menu as it looks, for the README's animation.
#[cfg(test)]
pub(crate) fn picture(entries: &[Entry<'_>], hover: Option<usize>) -> crate::dock::Dib {
    let mut top = PADDING;
    let items = entries
        .iter()
        .map(|&(command, label, checked)| {
            let from = top;
            top += if command == 0 { SEPARATOR } else { ROW };
            Item {
                command,
                label: label.to_owned(),
                checked,
                top: from,
                bottom: top,
            }
        })
        .collect();
    let (width, height) = (MIN_WIDTH, top + PADDING);
    let mut glass = crate::dock::Dib::new(width, height).unwrap();
    crate::glass::stage::glass(&mut glass, [200, 60], [720, 320], 8.0);
    let menu = Menu {
        items,
        scale: 1.0,
        palette: Palette::current(),
        buffer: Default::default(),
        glass: Some(glass),
        hover: Cell::new(hover),
        choice: Cell::new(0),
        done: Cell::new(false),
    };
    let shown = crate::dock::Dib::new(width, height).unwrap();
    menu.draw(
        shown.dc,
        RECT {
            left: 0,
            top: 0,
            right: width,
            bottom: height,
        },
    );
    unsafe {
        let _ = GdiFlush();
    }
    shown
}
