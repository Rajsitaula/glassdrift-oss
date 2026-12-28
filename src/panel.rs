use crate::{
    apps::{App, OpenWindow},
    dock::{Dib, Layout},
    glass::{self, LiveGlass, Material},
    theme, wide,
    widget_icons::Icon as WidgetIcon,
};
use std::cell::{Cell, RefCell};
use std::time::Instant;
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::Controls::*;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows::Win32::UI::Shell::SetWindowSubclass;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{Result, w};

pub const QUERY: usize = 101;
pub const RESULTS: usize = 102;
pub const DRAG_FRAME: usize = 1;
const WIDTH: f32 = 490.0;
const HEIGHT: f32 = 452.0;

#[derive(Clone)]
pub enum Row {
    App { app: App, category: &'static str },
    Window { window: OpenWindow, name: String },
    Clipboard { text: String },
    Calculation { expression: String, value: String },
}

impl Row {
    pub fn app(&self) -> Option<&App> {
        match self {
            Self::App { app, .. } => Some(app),
            Self::Window { .. } => None,
            Self::Clipboard { .. } => None,
            Self::Calculation { .. } => None,
        }
    }

    fn title(&self) -> &str {
        match self {
            Self::App { app, .. } => &app.name,
            Self::Window { window, .. } => &window.title,
            Self::Clipboard { text } => text.lines().next().unwrap_or(text),
            Self::Calculation { value, .. } => value,
        }
    }

    fn category(&self) -> &str {
        match self {
            Self::App { category, .. } => category,
            Self::Window { name, .. } => name,
            Self::Clipboard { .. } => "Clipboard",
            Self::Calculation { expression, .. } => expression,
        }
    }

    fn same_item(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::App { app: left, .. }, Self::App { app: right, .. }) => {
                left.key() == right.key()
            }
            (Self::Window { window: left, .. }, Self::Window { window: right, .. }) => {
                left.handle == right.handle && left.pid == right.pid
            }
            (Self::Clipboard { text: left }, Self::Clipboard { text: right }) => left == right,
            (
                Self::Calculation {
                    expression: le,
                    value: lv,
                },
                Self::Calculation {
                    expression: re,
                    value: rv,
                },
            ) => le == re && lv == rv,
            _ => false,
        }
    }

    fn file_directory(&self) -> Option<&str> {
        let app = self.app()?;
        if !matches!(self.category(), "File" | "Recent document") && !app.is_document() {
            return None;
        }
        std::path::Path::new(app.location()?).parent()?.to_str()
    }
}

pub struct Panel {
    pub hwnd: HWND,
    pub edit: HWND,
    pub list: HWND,
    pub prior: Cell<HWND>,
    pub open: Cell<bool>,
    pub menu_open: Cell<bool>,
    rows: RefCell<Vec<Row>>,
    material: Cell<Material>,
    glass: RefCell<LiveGlass>,
    chrome_buffer: RefCell<Option<Dib>>,
    results_buffer: RefCell<Option<Dib>>,
    current_clip: Cell<[i32; 4]>,
    font: RefCell<Fonts>,
    palette: RefCell<Palette>,
    geometry: Cell<Geometry>,
    floating: Cell<Option<[i32; 2]>>,
    drag: Cell<Option<Drag>>,
    animation: Cell<Animation>,
    region: Cell<Option<[i32; 4]>>,
    opacity: Cell<u8>,
    applied_alpha: Cell<Option<u8>>,
    status: RefCell<String>,
    refreshing: Cell<bool>,
    idle: Cell<crate::perf::BufferIdleTracker>,
}

#[derive(Clone, Copy, PartialEq)]
struct Geometry {
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    scale: f32,
    anchor: POINT,
    monitor: RECT,
}

impl Geometry {
    fn bounds(self) -> RECT {
        RECT {
            left: self.x,
            top: self.y,
            right: self.x + self.width,
            bottom: self.y + self.height,
        }
    }
}

fn backdrop_buffer(slot: &mut Option<Dib>, width: i32, height: i32) -> Option<&mut Dib> {
    if width <= 0 || height <= 0 {
        return None;
    }
    if slot
        .as_ref()
        .is_none_or(|dib| dib.width != width || dib.height != height)
    {
        *slot = Dib::new(width, height).ok();
    }
    slot.as_mut()
}

pub(crate) fn paint_buffered(hwnd: HWND, buffer: &RefCell<Option<Dib>>, draw: impl FnOnce(HDC)) {
    let mut paint = PAINTSTRUCT::default();
    let mut rect = RECT::default();
    unsafe {
        let dc = BeginPaint(hwnd, &mut paint);
        let _ = GetClientRect(hwnd, &mut rect);
        let mut buffer = buffer.borrow_mut();
        if let Some(frame) = backdrop_buffer(&mut buffer, rect.right, rect.bottom) {
            draw(frame.dc);
            let _ = BitBlt(
                dc,
                0,
                0,
                rect.right,
                rect.bottom,
                Some(frame.dc),
                0,
                0,
                SRCCOPY,
            );
        } else {
            draw(dc);
        }
        let _ = EndPaint(hwnd, &paint);
    }
}

#[derive(Clone, Copy)]
struct Drag {
    pointer: POINT,
    origin: [i32; 2],
    moved: bool,
}

#[derive(Clone, Copy, Default)]
struct Animation {
    progress: f32,
    previous: Option<Instant>,
}

impl Panel {
    pub fn new(
        hwnd: HWND,
        instance: HINSTANCE,
        subclass: windows::Win32::UI::Shell::SUBCLASSPROC,
    ) -> Result<Self> {
        // These standard controls are parented to the panel on the UI thread.
        unsafe {
            let edit = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                WC_EDITW,
                w!(""),
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(ES_AUTOHSCROLL as u32),
                0,
                0,
                0,
                0,
                Some(hwnd),
                Some(HMENU(QUERY as *mut _)),
                Some(instance),
                None,
            )?;
            let list = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                WC_LISTBOXW,
                w!("Search results"),
                WS_CHILD
                    | WS_VISIBLE
                    | WS_TABSTOP
                    | WINDOW_STYLE(
                        (LBS_NOTIFY | LBS_OWNERDRAWFIXED | LBS_HASSTRINGS | LBS_NOINTEGRALHEIGHT)
                            as u32,
                    ),
                0,
                0,
                0,
                0,
                Some(hwnd),
                Some(HMENU(RESULTS as *mut _)),
                Some(instance),
                None,
            )?;
            for control in [edit, list] {
                if !SetWindowSubclass(control, subclass, 1, 0).as_bool() {
                    return Err(windows::core::Error::from_win32());
                }
            }
            SendMessageW(edit, EM_SETLIMITTEXT, Some(WPARAM(512)), None);
            theme::style_edit(edit, w!("Search apps and files"));
            Ok(Self {
                hwnd,
                edit,
                list,
                prior: Cell::new(HWND::default()),
                open: Cell::new(false),
                menu_open: Cell::new(false),
                rows: RefCell::new(Vec::new()),
                font: RefCell::new(Fonts::new(1.0)),
                palette: RefCell::new(Palette::new(false)),
                geometry: Cell::new(Geometry {
                    x: 0,
                    y: 0,
                    width: 0,
                    height: 0,
                    scale: 1.0,
                    anchor: POINT::default(),
                    monitor: RECT::default(),
                }),
                floating: Cell::new(None),
                drag: Cell::new(None),
                animation: Cell::new(Animation::default()),
                region: Cell::new(None),
                opacity: Cell::new(245),
                applied_alpha: Cell::new(None),
                material: Cell::new(Material {
                    scale: 1.0,
                    contrast: false,
                    opacity: 84,
                    tint: 65,
                }),
                glass: RefCell::new(LiveGlass::new()),
                chrome_buffer: RefCell::new(None),
                results_buffer: RefCell::new(None),
                current_clip: Cell::new([0; 4]),
                status: RefCell::new(String::new()),
                refreshing: Cell::new(false),
                idle: Cell::new(crate::perf::BufferIdleTracker::new()),
            })
        }
    }

    pub fn set_floating(&self, position: Option<[i32; 2]>) {
        self.floating.set(position);
    }

    pub fn drag_header(&self, point: POINT) -> bool {
        self.open.get() && (0..(55.0 * self.geometry.get().scale) as i32).contains(&point.y)
    }

    pub fn begin_drag(&self, pointer: POINT) {
        let geometry = self.geometry.get();
        self.drag.set(Some(Drag {
            pointer,
            origin: [geometry.x, geometry.y],
            moved: false,
        }));
        if self.animation.get().progress < 1.0 {
            self.animation.set(Animation {
                progress: 1.0,
                previous: None,
            });
            self.apply_frame();
        }
    }

    pub fn drag_to(&self, pointer: POINT) {
        let Some(mut drag) = self.drag.get() else {
            return;
        };
        let dx = pointer.x - drag.pointer.x;
        let dy = pointer.y - drag.pointer.y;
        if !drag.moved && dx.abs().max(dy.abs()) < 3 {
            return;
        }
        let mut geometry = self.geometry.get();
        let monitor = unsafe { MonitorFromPoint(pointer, MONITOR_DEFAULTTONEAREST) };
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let mut x = drag.origin[0] + dx;
        let mut y = drag.origin[1] + dy;
        if unsafe { GetMonitorInfoW(monitor, &mut info).as_bool() } {
            let work = info.rcWork;
            x = x.clamp(work.left, (work.right - geometry.width).max(work.left));
            y = y.clamp(work.top, (work.bottom - geometry.height).max(work.top));
            geometry.monitor = info.rcMonitor;
        }
        if (x, y) == (geometry.x, geometry.y) {
            return;
        }
        if !drag.moved {
            if !self.material.get().contrast {
                self.glass
                    .borrow_mut()
                    .begin_drag(self.hwnd, geometry.bounds());
                unsafe {
                    SetTimer(Some(self.hwnd), DRAG_FRAME, glass::DRAG_INTERVAL_MS, None);
                }
            }
            drag.moved = true;
            self.drag.set(Some(drag));
        }
        // Move the composed surface as a unit, including the native edit and list.
        geometry.x = x;
        geometry.y = y;
        self.geometry.set(geometry);
        unsafe {
            let _ = SetWindowPos(
                self.hwnd,
                None,
                x,
                y,
                0,
                0,
                SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOREDRAW | SWP_NOSENDCHANGING,
            );
        }
        if self.glass.borrow().drag_ready() {
            self.draw_drag_frame();
        }
    }

    pub fn finish_drag(&self) -> Option<[i32; 2]> {
        let drag = self.drag.take()?;
        self.stop_drag_frames();
        if !drag.moved {
            return None;
        }
        let geometry = self.geometry.get();
        let position = [geometry.x, geometry.y];
        self.floating.set(Some(position));
        Some(position)
    }

    fn stop_drag_frames(&self) {
        unsafe {
            let _ = KillTimer(Some(self.hwnd), DRAG_FRAME);
        }
        self.glass.borrow_mut().end_drag(self.hwnd);
    }

    pub fn draw_drag_frame(&self) {
        if !self.drag.get().is_some_and(|drag| drag.moved) {
            return;
        }
        let geometry = self.geometry.get();
        let material = self.material.get();
        let had_image = self.glass.borrow().has_image();
        let changed = self.glass.borrow_mut().capture(
            self.hwnd,
            geometry.bounds(),
            material.contrast,
            geometry.scale,
            24.0,
            None,
        );
        let has_image = self.glass.borrow().has_image();
        if had_image != has_image {
            self.apply_frame();
        }
        if changed {
            self.repaint_glass(true);
        }
    }

    pub fn position(&self, layout: Layout, dock_work: RECT, mut material: Material) {
        if self.drag.get().is_some() {
            return;
        }
        let floating = self.floating.get();
        let current = self.geometry.get();
        let anchored_open = self.open.get() && floating.is_none();
        let search = if anchored_open {
            current.anchor
        } else {
            layout.search_anchor()
        };
        let reference = floating.map_or(search, |[x, y]| POINT { x, y });
        let monitor = unsafe { MonitorFromPoint(reference, MONITOR_DEFAULTTONEAREST) };
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let mut display_scale = layout.dpi_scale;
        let has_monitor = unsafe { GetMonitorInfoW(monitor, &mut info).as_bool() };
        let work = if floating.is_some() && has_monitor {
            let (mut x, mut y) = (96, 96);
            if unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut x, &mut y).is_ok() } {
                display_scale = x as f32 / 96.0;
            }
            info.rcWork
        } else {
            dock_work
        };
        let scale = display_scale.min((work.bottom - work.top).max(1) as f32 / (HEIGHT + 86.0));
        let px = |value: f32| (scale * value).round() as i32;
        let width = px(WIDTH).min(work.right - work.left);
        let height = px(HEIGHT);
        let [x, y] = floating.unwrap_or(if anchored_open {
            [current.x, current.y]
        } else {
            [
                search.x - (width as f32 * 0.68) as i32,
                layout.origin.y - height - px(6.0),
            ]
        });
        let x = x.clamp(work.left, work.right - width);
        let y = y.clamp(work.top, work.bottom - height);
        let anchor = if floating.is_some() {
            POINT {
                x: x + width / 2,
                y: y + height,
            }
        } else {
            search
        };
        let next = Geometry {
            x,
            y,
            width,
            height,
            scale,
            anchor,
            monitor: if has_monitor { info.rcMonitor } else { work },
        };
        let contrast = material.contrast;
        material.scale = scale;
        if current == next
            && self.material.get() == material
            && (!self.open.get() || contrast || self.glass.borrow().has_image())
        {
            return;
        }
        let previous = self.geometry.replace(next);
        self.material.set(material);
        self.opacity.set(if contrast {
            255
        } else {
            209 + (u16::from(material.opacity) * 46 / 100) as u8
        });
        if previous.scale != scale {
            self.font.replace(Fonts::new(scale));
        }
        if self.palette.borrow().contrast != contrast
            || self.palette.borrow().dark != theme::is_dark()
        {
            self.palette.replace(Palette::new(contrast));
        }
        unsafe {
            if previous.width != width || previous.scale != scale {
                let font = self.font.borrow().body.0 as usize;
                for child in [self.edit, self.list] {
                    SendMessageW(child, WM_SETFONT, Some(WPARAM(font)), Some(LPARAM(1)));
                }
                let _ = MoveWindow(
                    self.edit,
                    px(34.0),
                    px(71.0),
                    (width - px(68.0)).max(1),
                    px(22.0),
                    true,
                );
                let _ = MoveWindow(
                    self.list,
                    px(20.0),
                    px(110.0),
                    (width - px(40.0)).max(1),
                    px(306.0),
                    true,
                );
                SendMessageW(
                    self.list,
                    LB_SETITEMHEIGHT,
                    None,
                    Some(LPARAM(px(34.0) as isize)),
                );
            }
            let _ = InvalidateRect(Some(self.hwnd), None, false);
        }
        if self.open.get() {
            self.capture();
        }
        self.glass.borrow_mut().end_drag(self.hwnd);
        self.apply_frame();
    }

    pub fn query(&self) -> String {
        let mut buffer = [0; 513];
        let count = unsafe { GetWindowTextW(self.edit, &mut buffer) }.max(0) as usize;
        String::from_utf16_lossy(&buffer[..count])
    }

    pub fn reset_query(&self) {
        self.set_query("");
    }

    pub fn set_query(&self, query: &str) {
        let text = wide(query);
        unsafe {
            let _ = SetWindowTextW(self.edit, windows::core::PCWSTR(text.as_ptr()));
            let end = (text.len() - 1) as isize;
            SendMessageW(
                self.edit,
                EM_SETSEL,
                Some(WPARAM(end as usize)),
                Some(LPARAM(end)),
            );
        }
    }

    pub fn update_rows(&self, rows: Vec<Row>, status: String, keep_selection: bool) {
        if self.refreshing.replace(true) {
            return;
        }
        let selection = keep_selection
            .then(|| self.selected_row())
            .flatten()
            .and_then(|selected| rows.iter().position(|row| row.same_item(&selected)))
            .unwrap_or(0);
        let status_changed = *self.status.borrow() != status;
        self.status.replace(status);
        let unchanged = {
            let old = self.rows.borrow();
            old.len() == rows.len()
                && old.iter().zip(&rows).all(|(a, b)| {
                    a.title() == b.title() && a.category() == b.category() && a.same_item(b)
                })
        };
        self.rows.replace(rows);
        if unchanged {
            unsafe {
                if !keep_selection && SendMessageW(self.list, LB_GETCURSEL, None, None).0 > 0 {
                    SendMessageW(self.list, LB_SETCURSEL, Some(WPARAM(0)), None);
                }
                if status_changed {
                    let _ = InvalidateRect(Some(self.hwnd), None, false);
                }
            }
            self.refreshing.set(false);
            return;
        }
        let names: Vec<_> = self
            .rows
            .borrow()
            .iter()
            .map(|row| match row.file_directory() {
                Some(path) => wide(&format!("{} · {path}", row.title())),
                None => wide(row.title()),
            })
            .collect();
        unsafe {
            SendMessageW(self.list, WM_SETREDRAW, None, None);
            SendMessageW(self.list, LB_RESETCONTENT, None, None);
            for name in &names {
                SendMessageW(
                    self.list,
                    LB_ADDSTRING,
                    None,
                    Some(LPARAM(name.as_ptr() as isize)),
                );
            }
            if !names.is_empty() {
                SendMessageW(self.list, LB_SETCURSEL, Some(WPARAM(selection)), None);
            }
            SendMessageW(self.list, WM_SETREDRAW, Some(WPARAM(1)), None);
            let _ = InvalidateRect(Some(self.list), None, false);
            let _ = InvalidateRect(Some(self.hwnd), None, false);
        }
        self.refreshing.set(false);
    }

    fn selected_row(&self) -> Option<Row> {
        let index = unsafe { SendMessageW(self.list, LB_GETCURSEL, None, None).0 };
        self.rows.borrow().get(index as usize).cloned()
    }

    pub fn selected(&self) -> Option<App> {
        self.selected_row()?.app().cloned()
    }

    pub fn selected_window(&self) -> Option<OpenWindow> {
        match self.selected_row()? {
            Row::Window { window, .. } => Some(window),
            Row::App { .. } | Row::Clipboard { .. } | Row::Calculation { .. } => None,
        }
    }

    pub fn selected_clipboard_text(&self) -> Option<String> {
        match self.selected_row()? {
            Row::Clipboard { text } => Some(text),
            Row::Calculation { value, .. } => Some(value),
            _ => None,
        }
    }

    pub fn navigate(&self, delta: isize) {
        let len = self.rows.borrow().len() as isize;
        if len > 0 {
            unsafe {
                let index = SendMessageW(self.list, LB_GETCURSEL, None, None).0;
                let next = (index + delta).clamp(0, len - 1) as usize;
                SendMessageW(self.list, LB_SETCURSEL, Some(WPARAM(next)), None);
                let _ = InvalidateRect(Some(self.list), None, false);
            }
        }
    }

    pub fn select_at(&self, pointer: windows::Win32::Foundation::POINT) {
        let mut point = pointer;
        unsafe {
            if ScreenToClient(self.list, &mut point).as_bool() {
                let encoded = LPARAM(
                    (u32::from(point.x as u16) | (u32::from(point.y as u16) << 16)) as isize,
                );
                let hit = SendMessageW(self.list, LB_ITEMFROMPOINT, None, Some(encoded)).0 as u32;
                if hit >> 16 == 0 {
                    SendMessageW(
                        self.list,
                        LB_SETCURSEL,
                        Some(WPARAM((hit & 0xffff) as usize)),
                        None,
                    );
                }
            }
        }
    }

    pub fn show(&self, animate: bool) {
        {
            let mut tracker = self.idle.get();
            tracker.mark_shown();
            self.idle.set(tracker);
        }
        self.open.set(true);
        self.capture();
        if !animate {
            self.animation.set(Animation {
                progress: 1.0,
                previous: None,
            });
        } else {
            let mut animation = self.animation.get();
            animation.previous = Some(Instant::now());
            self.animation.set(animation);
        }
        self.apply_frame();
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            let _ = SetForegroundWindow(self.hwnd);
            let _ = SetFocus(Some(self.edit));
        }
    }

    pub fn close(&self, animate: bool, restore: bool) {
        self.drag.set(None);
        self.stop_drag_frames();
        self.open.set(false);
        if animate {
            let mut animation = self.animation.get();
            animation.previous = Some(Instant::now());
            self.animation.set(animation);
        } else {
            self.animation.set(Animation::default());
            {
                let mut tracker = self.idle.get();
                tracker.mark_hidden(Instant::now());
                self.idle.set(tracker);
            }
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
        }
        let prior = self.prior.get();
        if restore && !prior.is_invalid() {
            unsafe {
                let _ = SetForegroundWindow(prior);
            }
        }
    }

    pub fn tick(&self) -> bool {
        let mut animation = self.animation.get();
        let Some(previous) = animation.previous else {
            return false;
        };
        let now = Instant::now();
        let step = now.duration_since(previous).as_secs_f32() / 0.30;
        let target = if self.open.get() { 1.0 } else { 0.0 };
        animation.progress = if self.open.get() {
            (animation.progress + step).min(1.0)
        } else {
            (animation.progress - step).max(0.0)
        };
        let moving = animation.progress != target;
        animation.previous = moving.then_some(now);
        self.animation.set(animation);
        if animation.progress == 0.0 && !moving {
            {
                let mut tracker = self.idle.get();
                tracker.mark_hidden(now);
                self.idle.set(tracker);
            }
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
        } else {
            self.apply_frame();
        }
        moving
    }

    pub fn trim_if_hidden(&self, now: Instant) -> bool {
        if self.open.get() || unsafe { IsWindowVisible(self.hwnd).as_bool() } {
            return false;
        }
        let mut tracker = self.idle.get();
        if !tracker.should_release(now) {
            return false;
        }
        let chrome = self.chrome_buffer.borrow_mut().take().is_some();
        let results = self.results_buffer.borrow_mut().take().is_some();
        let glass = self.glass.borrow_mut().release_buffers(self.hwnd);
        tracker.mark_released();
        self.idle.set(tracker);
        chrome || results || glass
    }

    fn apply_frame(&self) {
        let geometry = self.geometry.get();
        let progress = self.animation.get().progress;
        // Normalize the step response of a critically damped spring. Reversing
        // progress uses the same curve and keeps the current clip and alpha continuous.
        let t = progress * 7.0;
        let eased =
            ((1.0 - (1.0 + t) * (-t).exp()) / (1.0 - 8.0 * (-7.0f32).exp())).clamp(0.0, 1.0);
        let seed = (21.0 * geometry.scale).round() as i32;
        let anchor_x = (geometry.anchor.x - geometry.x).clamp(0, geometry.width);
        let target_travel = (geometry.anchor.y - (geometry.y + geometry.height) + seed / 2).max(0);
        let travel = ((1.0 - eased) * target_travel as f32).round() as i32;
        let left = ((anchor_x - seed / 2).max(0) as f32 * (1.0 - eased)).round() as i32;
        let right_start = (anchor_x + seed / 2).min(geometry.width);
        let right =
            (right_start as f32 + (geometry.width - right_start) as f32 * eased).round() as i32;
        let top = ((geometry.height - seed).max(0) as f32 * (1.0 - eased)).round() as i32;
        let radius = ((12.0 + 26.0 * eased) * geometry.scale).round() as i32;
        let clip = [left, top, right.max(left + 1) + 1, geometry.height + 1];
        self.current_clip.set(clip);
        let resting_alpha = if self.glass.borrow().has_image() {
            255
        } else {
            self.opacity.get()
        };
        let alpha = (f32::from(resting_alpha) * (0.12 + 0.88 * eased)) as u8;
        unsafe {
            if self.region.get() != Some(clip) {
                let region = CreateRoundRectRgn(clip[0], clip[1], clip[2], clip[3], radius, radius);
                if !region.is_invalid() {
                    if SetWindowRgn(self.hwnd, Some(region), true) != 0 {
                        self.region.set(Some(clip));
                    } else {
                        let _ = DeleteObject(region.into());
                    }
                }
            }
            if self.applied_alpha.get() != Some(alpha)
                && SetLayeredWindowAttributes(self.hwnd, COLORREF(0), alpha, LWA_ALPHA).is_ok()
            {
                self.applied_alpha.set(Some(alpha));
            }
            let mut rect = RECT::default();
            let top = geometry.y + travel;
            if GetWindowRect(self.hwnd, &mut rect).is_err()
                || rect
                    != (RECT {
                        left: geometry.x,
                        top,
                        right: geometry.x + geometry.width,
                        bottom: top + geometry.height,
                    })
            {
                let _ = SetWindowPos(
                    self.hwnd,
                    None,
                    geometry.x,
                    top,
                    geometry.width,
                    geometry.height,
                    SWP_NOACTIVATE | SWP_NOZORDER,
                );
            }
        }
    }

    pub fn capture(&self) -> bool {
        if self.drag.get().is_some() {
            return false;
        }
        let geometry = self.geometry.get();
        let material = self.material.get();
        let visible = unsafe { IsWindowVisible(self.hwnd).as_bool() };
        if material.contrast || !self.open.get() {
            // Keep the current image until the closing animation is out of view.
            if !material.contrast && visible {
                return false;
            }
            let changed = self.glass.borrow_mut().clear(self.hwnd);
            if changed && self.open.get() {
                self.apply_frame();
                unsafe {
                    let _ = InvalidateRect(Some(self.hwnd), None, false);
                }
            }
            return changed;
        }
        if visible && self.animation.get().previous.is_some() {
            return false;
        }
        let had_image = self.glass.borrow().has_image();
        let changed = self.glass.borrow_mut().capture(
            self.hwnd,
            geometry.bounds(),
            false,
            geometry.scale,
            24.0,
            None,
        );
        let has_image = self.glass.borrow().has_image();
        if had_image != has_image {
            self.apply_frame();
        }
        if changed {
            self.repaint_glass(false);
        }
        changed
    }

    fn repaint_glass(&self, urgent: bool) {
        unsafe {
            // The edit has its own opaque background and stays untouched by glass frames.
            let _ = InvalidateRect(Some(self.hwnd), None, false);
            let _ = InvalidateRect(Some(self.list), None, false);
            if urgent {
                let _ = UpdateWindow(self.hwnd);
                let _ = UpdateWindow(self.list);
            }
        }
    }

    pub fn paint_results(&self) {
        paint_buffered(self.list, &self.results_buffer, |dc| {
            self.paint_results_contents(dc)
        });
    }

    pub fn paint_results_contents(&self, dc: HDC) {
        let mut rect = RECT::default();
        let scale = self.geometry.get().scale;
        unsafe {
            let _ = GetClientRect(self.list, &mut rect);
            if let Some(dib) = self.glass.borrow().image() {
                let _ = BitBlt(
                    dc,
                    0,
                    0,
                    rect.right,
                    rect.bottom,
                    Some(dib.dc),
                    (20.0 * scale).round() as i32,
                    (110.0 * scale).round() as i32,
                    SRCCOPY,
                );
            } else {
                FillRect(dc, &rect, self.palette.borrow().background_brush);
            }
            let first = SendMessageW(self.list, LB_GETTOPINDEX, None, None).0.max(0) as usize;
            let selected = SendMessageW(self.list, LB_GETCURSEL, None, None).0 as usize;
            let row_height = SendMessageW(self.list, LB_GETITEMHEIGHT, None, None)
                .0
                .max(1) as i32;
            for (index, row) in self.rows.borrow().iter().enumerate().skip(first) {
                let top = (index - first) as i32 * row_height;
                if top >= rect.bottom {
                    break;
                }
                self.draw_row(
                    dc,
                    RECT {
                        top,
                        bottom: (top + row_height).min(rect.bottom),
                        ..rect
                    },
                    row,
                    index == selected,
                );
            }
        }
    }

    pub fn paint_for_capture(&self, dc: HDC) {
        self.paint_contents(dc);
    }

    pub fn control_color(&self, dc: HDC, edit: bool) -> isize {
        let palette = self.palette.borrow();
        let (color, brush) = if edit {
            (palette.input, palette.input_brush)
        } else {
            (palette.background, palette.background_brush)
        };
        unsafe {
            SetTextColor(dc, palette.ink);
            SetBkColor(dc, color);
        }
        brush.0 as isize
    }

    pub fn paint(&self) {
        paint_buffered(self.hwnd, &self.chrome_buffer, |dc| self.paint_contents(dc));
    }

    fn paint_contents(&self, dc: HDC) {
        let geometry = self.geometry.get();
        let palette = self.palette.borrow();
        let fonts = self.font.borrow();
        unsafe {
            let mut bounds = RECT::default();
            let _ = GetClientRect(self.hwnd, &mut bounds);
            if let Some(dib) = self.glass.borrow().image() {
                let _ = BitBlt(
                    dc,
                    0,
                    0,
                    bounds.right,
                    bounds.bottom,
                    Some(dib.dc),
                    0,
                    0,
                    SRCCOPY,
                );
            } else {
                FillRect(dc, &bounds, palette.background_brush);
            }
            let px = |value: f32| (geometry.scale * value).round() as i32;
            let border = RECT {
                left: px(20.0),
                right: bounds.right - px(20.0),
                top: px(62.0),
                bottom: px(101.0),
            };
            theme::field(
                dc,
                border,
                self.edit,
                &theme::Palette::new(palette.contrast),
                geometry.scale,
            );

            text(
                dc,
                fonts.title,
                palette.ink,
                if crate::window_search::query(&self.query()).is_some() {
                    "Switch windows"
                } else {
                    "Quick access"
                },
                RECT {
                    left: px(21.0),
                    top: px(16.0),
                    right: bounds.right - px(21.0),
                    bottom: px(53.0),
                },
                DT_LEFT,
            );
            let grip = CreateSolidBrush(palette.muted);
            for x in [bounds.right - px(39.0), bounds.right - px(32.0)] {
                for y in [px(24.0), px(31.0), px(38.0)] {
                    FillRect(
                        dc,
                        &RECT {
                            left: x,
                            top: y,
                            right: x + px(3.0),
                            bottom: y + px(3.0),
                        },
                        grip,
                    );
                }
            }
            let _ = DeleteObject(grip.into());
            let status = self.status.borrow();
            text(
                dc,
                fonts.small,
                palette.muted,
                &status,
                RECT {
                    left: px(22.0),
                    top: px(421.0),
                    right: bounds.right - px(22.0),
                    bottom: px(443.0),
                },
                DT_LEFT,
            );
        }
    }

    fn draw_row(&self, dc: HDC, mut bounds: RECT, row: &Row, selected: bool) {
        let palette = self.palette.borrow();
        let fonts = self.font.borrow();
        let scale = self.geometry.get().scale;
        unsafe {
            if selected {
                theme::round(
                    dc,
                    bounds,
                    (16.0 * scale).round() as i32,
                    palette.selection,
                    if palette.contrast {
                        palette.accent
                    } else {
                        palette.selection
                    },
                    1,
                );
            }
            bounds.left += (12.0 * scale).round() as i32;
            bounds.right -= (12.0 * scale).round() as i32;
            let custom_icon = match row {
                Row::Calculation { .. } => Some(WidgetIcon::Calculator),
                Row::App { app, .. } if app.name.eq_ignore_ascii_case("calculator") => {
                    Some(WidgetIcon::Calculator)
                }
                _ => None,
            };
            if let Some(icon) = custom_icon {
                let size = (26.0 * scale).round().max(18.0) as i32;
                if let Some(pixels) =
                    crate::widget_icons::pixels(icon, size, crate::theme::channels(palette.accent))
                    && let Ok(mut image) = Dib::new(size, size)
                {
                    image.pixels().copy_from_slice(&pixels);
                    let top = bounds.top + ((bounds.bottom - bounds.top - size) / 2);
                    let _ = GdiFlush();
                    let _ = AlphaBlend(
                        dc,
                        bounds.left,
                        top,
                        size,
                        size,
                        image.dc,
                        0,
                        0,
                        size,
                        size,
                        BLENDFUNCTION {
                            BlendOp: AC_SRC_OVER as u8,
                            SourceConstantAlpha: 255,
                            AlphaFormat: AC_SRC_ALPHA as u8,
                            ..Default::default()
                        },
                    );
                    bounds.left += size + (9.0 * scale).round() as i32;
                }
            }
            let category = RECT {
                left: bounds.right - (114.0 * scale).round() as i32,
                ..bounds
            };
            bounds.right = category.left - (10.0 * scale).round() as i32;
            text(
                dc,
                fonts.small,
                palette.muted,
                row.category(),
                category,
                DT_RIGHT,
            );
            if let Some(directory) = row.file_directory() {
                let split = bounds.top + (18.0 * scale).round() as i32;
                text(
                    dc,
                    fonts.body,
                    palette.ink,
                    row.title(),
                    RECT {
                        bottom: split,
                        ..bounds
                    },
                    DT_LEFT,
                );
                text(
                    dc,
                    fonts.small,
                    palette.muted,
                    directory,
                    RECT {
                        top: split,
                        ..bounds
                    },
                    DT_LEFT | DT_PATH_ELLIPSIS,
                );
            } else {
                text(dc, fonts.body, palette.ink, row.title(), bounds, DT_LEFT);
            }
        }
    }
}

unsafe fn text(
    dc: HDC,
    font: HFONT,
    color: COLORREF,
    value: &str,
    mut bounds: RECT,
    alignment: DRAW_TEXT_FORMAT,
) {
    if value.is_empty() {
        return;
    }
    let mut value = wide(value);
    let length = value.len() - 1;
    unsafe {
        let old = SelectObject(dc, font.into());
        SetBkMode(dc, TRANSPARENT);
        SetTextColor(dc, color);
        let ellipsis = if alignment.contains(DT_PATH_ELLIPSIS) {
            DRAW_TEXT_FORMAT(0)
        } else {
            DT_END_ELLIPSIS
        };
        DrawTextW(
            dc,
            &mut value[..length],
            &mut bounds,
            alignment | DT_VCENTER | DT_SINGLELINE | ellipsis | DT_NOPREFIX,
        );
        SelectObject(dc, old);
    }
}

struct Fonts {
    title: HFONT,
    body: HFONT,
    small: HFONT,
}

impl Fonts {
    fn new(scale: f32) -> Self {
        let px = |value: f32| -(value * scale).round() as i32;
        Self {
            title: theme::font(px(theme::TITLE as f32), 600),
            body: theme::font(px(theme::BODY as f32), 400),
            small: theme::font(px(theme::CAPTION as f32), 400),
        }
    }
}

impl Drop for Fonts {
    fn drop(&mut self) {
        unsafe {
            for font in [self.title, self.body, self.small] {
                let _ = DeleteObject(font.into());
            }
        }
    }
}

struct Palette {
    background: COLORREF,
    input: COLORREF,
    ink: COLORREF,
    muted: COLORREF,
    accent: COLORREF,
    selection: COLORREF,
    background_brush: HBRUSH,
    input_brush: HBRUSH,
    contrast: bool,
    dark: bool,
}

impl Palette {
    fn new(contrast: bool) -> Self {
        let theme = theme::Palette::new(contrast);
        unsafe {
            Self {
                background: theme.background,
                input: theme.control,
                ink: theme.ink,
                muted: theme.muted,
                accent: theme.accent,
                selection: theme.selection,
                contrast,
                dark: theme::is_dark(),
                background_brush: CreateSolidBrush(theme.background),
                input_brush: CreateSolidBrush(theme.control),
            }
        }
    }
}

impl Drop for Palette {
    fn drop(&mut self) {
        unsafe {
            for brush in [self.background_brush, self.input_brush] {
                let _ = DeleteObject(brush.into());
            }
        }
    }
}
