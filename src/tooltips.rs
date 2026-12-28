use crate::dock::{Item, Layout};
use crate::theme;
use crate::wide;
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{DeleteObject, HFONT};
use windows::Win32::UI::Controls::{
    SetWindowTheme, TOOLTIPS_CLASSW, TTDT_INITIAL, TTF_ABSOLUTE, TTF_SUBCLASS, TTF_TRACK,
    TTM_ADDTOOLW, TTM_DELTOOLW, TTM_SETDELAYTIME, TTM_SETTIPBKCOLOR, TTM_SETTIPTEXTCOLOR,
    TTM_TRACKACTIVATE, TTM_TRACKPOSITION, TTS_ALWAYSTIP, TTS_NOPREFIX, TTTOOLINFOW,
};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::WM_SETFONT;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PWSTR, Result, w};

pub struct Tooltips {
    font: HFONT,
    hwnd: HWND,
    dock: HWND,
    items: Vec<Vec<u16>>,
    focused: Option<usize>,
}

const KEYBOARD_TOOL: usize = 100;

impl Tooltips {
    pub fn new(dock: HWND, instance: HINSTANCE) -> Result<Self> {
        // The owner and tooltip are on the same UI thread as the dock.
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
                TOOLTIPS_CLASSW,
                w!(""),
                WS_POPUP | WINDOW_STYLE(TTS_ALWAYSTIP | TTS_NOPREFIX),
                0,
                0,
                0,
                0,
                Some(dock),
                None,
                Some(instance),
                None,
            )?
        };
        unsafe {
            let _ = SetWindowTheme(hwnd, w!(""), w!(""));
            SendMessageW(
                hwnd,
                TTM_SETDELAYTIME,
                Some(WPARAM(TTDT_INITIAL as usize)),
                Some(LPARAM(450)),
            );
        }
        // Tooltips use the app font instead of the system's.
        let dpi = unsafe { GetDpiForWindow(dock) }.max(96) as i32;
        let font = theme::font(-(theme::CAPTION * dpi / 96), 400);
        unsafe {
            SendMessageW(hwnd, WM_SETFONT, Some(WPARAM(font.0 as usize)), None);
        }
        Ok(Self {
            hwnd,
            font,
            dock,
            items: Vec::new(),
            focused: None,
        })
    }

    pub fn update(
        &mut self,
        layout: Layout,
        names: &[String],
        shortcut: Option<&str>,
        editing: bool,
        high_contrast: bool,
    ) {
        self.clear();
        let (background, text) = crate::studio::tooltip_colors(high_contrast);
        unsafe {
            SendMessageW(
                self.hwnd,
                TTM_SETTIPBKCOLOR,
                Some(WPARAM(background.0 as usize)),
                None,
            );
            SendMessageW(
                self.hwnd,
                TTM_SETTIPTEXTCOLOR,
                Some(WPARAM(text.0 as usize)),
                None,
            );
        }
        for (id, item) in layout.items().enumerate() {
            let name = match item {
                Item::Brand => "Start · Windows menu".to_owned(),
                Item::Pin(index) if editing => format!("Remove {}", names[index]),
                Item::Pin(index) => names[index].clone(),
                Item::Search => shortcut.map_or_else(
                    || "Quick access".to_owned(),
                    |keys| format!("Quick access ({keys})"),
                ),
                Item::Battery => "Battery and power".to_owned(),
                Item::Hidden => "Show hidden Windows tray icons".to_owned(),
                Item::Date => "Open calendar".to_owned(),
                Item::Weather => "Time and weather · Configure city".to_owned(),
            };
            let center = layout.center(item);
            let px = |value: f32| (value * layout.scale).round() as i32;
            let mut label = wide(&name);
            let tool = TTTOOLINFOW {
                cbSize: std::mem::size_of::<TTTOOLINFOW>() as u32,
                uFlags: TTF_SUBCLASS,
                hwnd: self.dock,
                uId: id + 1,
                rect: RECT {
                    left: px(center - layout.item_half_width(item)),
                    top: px(4.0),
                    right: px(center + layout.item_half_width(item)),
                    bottom: px(56.0),
                },
                lpszText: PWSTR(label.as_mut_ptr()),
                ..Default::default()
            };
            // The UTF-16 buffer stays live until the corresponding tool is removed.
            unsafe {
                SendMessageW(
                    self.hwnd,
                    TTM_ADDTOOLW,
                    None,
                    Some(LPARAM((&tool as *const TTTOOLINFOW) as isize)),
                );
            }
            self.items.push(label);
        }
    }

    pub fn focus(&mut self, layout: Layout, item: Option<Item>) {
        let id = item.and_then(|item| layout.items().position(|candidate| candidate == item));
        if id == self.focused {
            return;
        }
        self.clear_focus();
        let Some((item, id)) = item.zip(id) else {
            return;
        };
        let Some(label) = self.items.get_mut(id) else {
            return;
        };
        let tool = TTTOOLINFOW {
            cbSize: std::mem::size_of::<TTTOOLINFOW>() as u32,
            hwnd: self.dock,
            uId: KEYBOARD_TOOL,
            uFlags: TTF_TRACK | TTF_ABSOLUTE,
            lpszText: PWSTR(label.as_mut_ptr()),
            ..Default::default()
        };
        let info = LPARAM((&tool as *const TTTOOLINFOW) as isize);
        let x = layout.origin.x + (layout.center(item) * layout.scale).round() as i32 - 38;
        let y = layout.origin.y - (29.0 * layout.scale).round() as i32;
        let point = LPARAM((u32::from(x as u16) | (u32::from(y as u16) << 16)) as isize);
        unsafe {
            SendMessageW(self.hwnd, TTM_ADDTOOLW, None, Some(info));
            SendMessageW(self.hwnd, TTM_TRACKPOSITION, None, Some(point));
            SendMessageW(self.hwnd, TTM_TRACKACTIVATE, Some(WPARAM(1)), Some(info));
        }
        self.focused = Some(id);
    }

    fn clear_focus(&mut self) {
        if self.focused.take().is_none() {
            return;
        }
        let tool = TTTOOLINFOW {
            cbSize: std::mem::size_of::<TTTOOLINFOW>() as u32,
            hwnd: self.dock,
            uId: KEYBOARD_TOOL,
            ..Default::default()
        };
        unsafe {
            let info = LPARAM((&tool as *const TTTOOLINFOW) as isize);
            SendMessageW(self.hwnd, TTM_TRACKACTIVATE, None, Some(info));
            SendMessageW(self.hwnd, TTM_DELTOOLW, None, Some(info));
        }
    }

    fn clear(&mut self) {
        self.clear_focus();
        for id in 1..=self.items.len() {
            let tool = TTTOOLINFOW {
                cbSize: std::mem::size_of::<TTTOOLINFOW>() as u32,
                hwnd: self.dock,
                uId: id,
                ..Default::default()
            };
            unsafe {
                SendMessageW(
                    self.hwnd,
                    TTM_DELTOOLW,
                    None,
                    Some(LPARAM((&tool as *const TTTOOLINFOW) as isize)),
                );
            }
        }
        self.items.clear();
    }
}

impl Drop for Tooltips {
    fn drop(&mut self) {
        self.clear();
        unsafe {
            let _ = DestroyWindow(self.hwnd);
            let _ = DeleteObject(self.font.into());
        }
    }
}
