//! Liquid Glass Pixabay wallpaper search & picker window.
//!
//! Uses only GlassDrift's glass styling (`LiveGlass`, `theme::Palette`,
//! `theme::style_edit`, and custom-painted result grid — no unstyled stock controls).

use crate::{
    dock::Dib,
    glass::LiveGlass,
    pixabay::{self, Credit, Order, SearchPage, SearchQuery, WallpaperHit},
    theme::{self, Palette, rgb},
    wide,
};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::Controls::EM_SETSEL;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetFocus, SetFocus, VK_ESCAPE, VK_RETURN};
use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{Result, w};

pub const GLASS_TIMER: usize = 1;
pub const DEBOUNCE_TIMER: usize = 2;

const WIDTH: i32 = 860;
const HEIGHT: i32 = 620;
const GRID_COLS: usize = 3;
const GRID_ROWS: usize = 2;
const CARDS_PER_VIEW: usize = GRID_COLS * GRID_ROWS;
pub const THUMB_W: usize = 248;
pub const THUMB_H: usize = 136;

pub const EDIT_ID: usize = 101;
const SEARCH_BTN: usize = 102;
const ORDER_BTN: usize = 103;
const EDITORS_BTN: usize = 104;
const CATEGORY_BTN: usize = 105;
const CONNECT_BTN: usize = 106;
const PREV_BTN: usize = 107;
const NEXT_BTN: usize = 108;
const CLOSE_BTN: usize = 109;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoticeKind {
    Working,
    Success,
    Error,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notice {
    pub kind: NoticeKind,
    pub text: String,
}

impl Notice {
    fn new(kind: NoticeKind, text: impl Into<String>) -> Self {
        Self {
            kind,
            text: pixabay::sanitize_url_for_display(&text.into()),
        }
    }

    pub fn working(text: impl Into<String>) -> Self {
        Self::new(NoticeKind::Working, text)
    }

    pub fn success(text: impl Into<String>) -> Self {
        Self::new(NoticeKind::Success, text)
    }

    pub fn error(text: impl Into<String>) -> Self {
        Self::new(NoticeKind::Error, text)
    }
}

#[derive(Clone, Copy, Debug)]
struct BrowserLayout {
    scale: f32,
}

impl BrowserLayout {
    fn new(scale: f32) -> Self {
        Self {
            scale: scale.max(0.5),
        }
    }

    fn px(self, logical: i32) -> i32 {
        (logical as f32 * self.scale).round() as i32
    }

    fn rect(self, l: i32, t: i32, r: i32, b: i32) -> RECT {
        RECT {
            left: self.px(l),
            top: self.px(t),
            right: self.px(r),
            bottom: self.px(b),
        }
    }

    fn search_rect(self) -> RECT {
        self.rect(24, 58, 520, 94)
    }

    fn button_rect(self, id: usize) -> RECT {
        match id {
            CLOSE_BTN => self.rect(WIDTH - 52, 16, WIDTH - 20, 48),
            SEARCH_BTN => self.rect(530, 58, 610, 94),
            ORDER_BTN => self.rect(620, 58, 706, 94),
            EDITORS_BTN => self.rect(714, 58, 836, 94),
            CATEGORY_BTN => self.rect(24, 102, 224, 132),
            CONNECT_BTN => self.rect(236, 102, 412, 132),
            PREV_BTN => self.rect(WIDTH - 204, HEIGHT - 48, WIDTH - 118, HEIGHT - 18),
            NEXT_BTN => self.rect(WIDTH - 110, HEIGHT - 48, WIDTH - 24, HEIGHT - 18),
            _ => RECT::default(),
        }
    }

    fn pixabay_link_rect(self) -> RECT {
        self.rect(234, 18, 420, 44)
    }

    fn notice_rect(self) -> RECT {
        self.rect(424, 102, WIDTH - 24, 132)
    }

    fn active_credit_rect(self) -> RECT {
        self.rect(24, HEIGHT - 48, WIDTH - 220, HEIGHT - 18)
    }

    fn card_rect(self, slot: usize) -> RECT {
        let col = (slot % GRID_COLS) as i32;
        let row = (slot / GRID_COLS) as i32;
        let left = 24 + col * 276;
        let top = 146 + row * 204;
        self.rect(left, top, left + 260, top + 190)
    }

    fn card_thumb_rect(self, slot: usize) -> RECT {
        let col = (slot % GRID_COLS) as i32;
        let row = (slot / GRID_COLS) as i32;
        let left = 24 + col * 276 + 6;
        let top = 146 + row * 204 + 6;
        self.rect(left, top, left + THUMB_W as i32, top + THUMB_H as i32)
    }

    fn card_credit_rect(self, slot: usize) -> RECT {
        let col = (slot % GRID_COLS) as i32;
        let row = (slot / GRID_COLS) as i32;
        let left = 24 + col * 276 + 8;
        let top = 146 + row * 204 + 148;
        self.rect(left, top, left + 244, top + 36)
    }

    fn contains(rect: RECT, pt: POINT) -> bool {
        pt.x >= rect.left && pt.x < rect.right && pt.y >= rect.top && pt.y < rect.bottom
    }

    fn is_title_drag_point(self, client: POINT) -> bool {
        client.y >= 0
            && client.y < self.px(52)
            && !Self::contains(self.button_rect(CLOSE_BTN), client)
            && !Self::contains(self.pixabay_link_rect(), client)
    }

    fn hit_test_grid(self, hits: &[WallpaperHit], sub_page: usize, client: POINT) -> BrowserAction {
        let start = sub_page * CARDS_PER_VIEW;
        for slot in 0..CARDS_PER_VIEW {
            let Some(hit) = hits.get(start + slot) else {
                break;
            };
            let cr = self.card_credit_rect(slot);
            if Self::contains(cr, client) {
                let mid_x = cr.left + (cr.right - cr.left) * 2 / 3;
                let url = if client.x < mid_x {
                    hit.author_url()
                } else {
                    hit.page_url.clone()
                };
                return BrowserAction::OpenUrl(url);
            }
            if Self::contains(self.card_rect(slot), client) {
                return BrowserAction::SetWallpaper {
                    hit: hit.clone(),
                    all_monitors: true,
                };
            }
        }
        BrowserAction::None
    }

    fn hit_test_right_click(
        self,
        hits: &[WallpaperHit],
        sub_page: usize,
        client: POINT,
        screen: POINT,
    ) -> BrowserAction {
        let start = sub_page * CARDS_PER_VIEW;
        for slot in 0..CARDS_PER_VIEW {
            let Some(hit) = hits.get(start + slot) else {
                break;
            };
            if Self::contains(self.card_rect(slot), client) {
                return BrowserAction::RightClickHit {
                    hit: hit.clone(),
                    screen,
                };
            }
        }
        BrowserAction::None
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum BrowserAction {
    None,
    Close,
    SearchNow,
    FetchThumbs,
    ConnectPixabay,
    OpenUrl(String),
    SetWallpaper {
        hit: WallpaperHit,
        all_monitors: bool,
    },
    RightClickHit {
        hit: WallpaperHit,
        screen: POINT,
    },
}

#[derive(Clone)]
enum Status {
    NeedsKey,
    Loading,
    Ready(SearchPage),
    Error(String),
}

struct State {
    query: String,
    order: Order,
    editors_choice: bool,
    category_index: usize,
    api_page: u32,
    sub_page: usize,
    status: Status,
    thumbs: HashMap<u64, Vec<u32>>,
    active_credit: Option<Credit>,
    notice: Option<Notice>,
    downloading_id: Option<u64>,
    download_generation: u64,
    min_size: (u32, u32),
    generation: u64,
}

impl Default for State {
    fn default() -> Self {
        Self {
            query: String::new(),
            order: Order::Popular,
            editors_choice: false,
            category_index: 0,
            api_page: 1,
            sub_page: 0,
            status: Status::NeedsKey,
            thumbs: HashMap::new(),
            active_credit: None,
            notice: None,
            downloading_id: None,
            download_generation: 0,
            min_size: (1920, 1080),
            generation: 0,
        }
    }
}

impl State {
    fn begin_download(&mut self, hit_id: u64) -> u64 {
        self.download_generation = self.download_generation.wrapping_add(1);
        self.downloading_id = Some(hit_id);
        self.notice = Some(Notice::working("Downloading wallpaper…"));
        self.download_generation
    }

    fn finish_download_success(
        &mut self,
        generation: u64,
        credit: Credit,
        notice_text: String,
    ) -> bool {
        if generation != self.download_generation {
            return false;
        }
        self.downloading_id = None;
        self.active_credit = Some(credit);
        self.notice = Some(Notice::success(notice_text));
        true
    }

    fn finish_download_error(&mut self, generation: u64, error: String) -> bool {
        if generation != self.download_generation {
            return false;
        }
        self.downloading_id = None;
        self.notice = Some(Notice::error(error));
        true
    }
}

pub struct WallpaperBrowser {
    pub hwnd: HWND,
    edit: HWND,
    scale: Cell<f32>,
    edit_font: RefCell<HFONT>,
    edit_brush: HBRUSH,
    high_edit_brush: HBRUSH,
    dark_edit_brush: HBRUSH,
    state: RefCell<State>,
    glass: RefCell<LiveGlass>,
    buffer: RefCell<Option<Dib>>,
    bounds: Cell<RECT>,
    drag: Cell<Option<(POINT, POINT)>>,
    idle: Cell<crate::perf::BufferIdleTracker>,
}

impl WallpaperBrowser {
    pub fn new(instance: HINSTANCE, owner: HWND, proc: WNDPROC) -> Result<Self> {
        unsafe {
            let class = w!("GlassDriftWallpaperBrowser");
            if RegisterClassW(&WNDCLASSW {
                lpfnWndProc: proc,
                hInstance: instance,
                lpszClassName: class,
                hCursor: LoadCursorW(None, IDC_ARROW)?,
                ..Default::default()
            }) == 0
                && GetLastError() != ERROR_CLASS_ALREADY_EXISTS
            {
                return Err(windows::core::Error::from_win32());
            }
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_CONTROLPARENT | WS_EX_COMPOSITED,
                class,
                w!("GlassDrift Wallpaper Gallery"),
                WS_POPUP | WS_CLIPCHILDREN,
                0,
                0,
                WIDTH,
                HEIGHT,
                Some(owner),
                None,
                Some(instance),
                None,
            )?;
            let edit = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("Edit"),
                w!(""),
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(ES_AUTOHSCROLL as u32),
                0,
                0,
                1,
                1,
                Some(hwnd),
                Some(HMENU(EDIT_ID as *mut _)),
                Some(instance),
                None,
            )?;
            let font = theme::font(-15, 500);
            SendMessageW(edit, WM_SETFONT, Some(WPARAM(font.0 as usize)), None);
            theme::style_edit(
                edit,
                w!("Search Pixabay wallpapers (e.g. mountains, neon city)…"),
            );
            let _ = SetWindowSubclass(edit, Some(edit_subclass_proc), 1, hwnd.0 as usize);

            Ok(Self {
                hwnd,
                edit,
                scale: Cell::new(1.0),
                edit_font: RefCell::new(font),
                edit_brush: CreateSolidBrush(rgb(255, 255, 255)),
                high_edit_brush: CreateSolidBrush(rgb(0, 0, 0)),
                dark_edit_brush: CreateSolidBrush(Palette::for_appearance(false, true).control),
                state: RefCell::new(State::default()),
                glass: RefCell::new(LiveGlass::new()),
                buffer: RefCell::new(None),
                bounds: Cell::new(RECT::default()),
                drag: Cell::new(None),
                idle: Cell::new(crate::perf::BufferIdleTracker::new()),
            })
        }
    }

    fn layout(&self) -> BrowserLayout {
        BrowserLayout::new(self.scale.get())
    }

    fn px(&self, logical: i32) -> i32 {
        self.layout().px(logical)
    }

    pub fn visible(&self) -> bool {
        unsafe { IsWindowVisible(self.hwnd).as_bool() }
    }

    pub fn show(
        &self,
        area: RECT,
        scale: f32,
        min_size: (u32, u32),
        active_credit: Option<Credit>,
    ) {
        let scale = scale
            .min((area.right - area.left - 32) as f32 / WIDTH as f32)
            .min((area.bottom - area.top - 32) as f32 / HEIGHT as f32)
            .max(0.5);
        self.scale.set(scale);
        let w = self.px(WIDTH);
        let h = self.px(HEIGHT);
        let x = (area.left + area.right - w) / 2;
        let y = (area.top + area.bottom - h) / 2;
        let rect = RECT {
            left: x,
            top: y,
            right: x + w,
            bottom: y + h,
        };
        self.bounds.set(rect);
        {
            let mut tracker = self.idle.get();
            tracker.mark_shown();
            self.idle.set(tracker);
        }
        {
            let mut state = self.state.borrow_mut();
            state.min_size = min_size;
            state.active_credit = active_credit;
        }
        self.layout_edit();
        let palette = Palette::current();
        self.glass
            .borrow_mut()
            .capture(self.hwnd, rect, palette.high, scale, 18.0, None);
        unsafe {
            let corner = (36.0 * scale).round() as i32;
            let region = CreateRoundRectRgn(0, 0, w + 1, h + 1, corner, corner);
            if SetWindowRgn(self.hwnd, Some(region), true) == 0 {
                let _ = DeleteObject(region.into());
            }
            let fresh = !IsWindowVisible(self.hwnd).as_bool();
            let _ = SetWindowPos(self.hwnd, Some(HWND_TOPMOST), x, y, w, h, SWP_SHOWWINDOW);
            if fresh {
                crate::motion::spring_in(self.hwnd);
            }
            let _ = SetForegroundWindow(self.hwnd);
            let _ = SetFocus(Some(self.edit));
            let _ = SendMessageW(self.edit, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
            SetTimer(
                Some(self.hwnd),
                GLASS_TIMER,
                crate::glass::STILL_INTERVAL_MS,
                None,
            );
        }
        theme::round_window(self.hwnd, &palette);
        self.invalidate();
    }

    pub fn hide(&self) {
        self.glass.borrow_mut().end_drag();
        {
            // Release cached thumbnail pixel buffers immediately on close.
            let mut state = self.state.borrow_mut();
            state.thumbs.clear();
            state.thumbs.shrink_to_fit();
        }
        {
            let mut tracker = self.idle.get();
            tracker.mark_hidden(std::time::Instant::now());
            self.idle.set(tracker);
        }
        unsafe {
            let _ = KillTimer(Some(self.hwnd), GLASS_TIMER);
            let _ = KillTimer(Some(self.hwnd), DEBOUNCE_TIMER);
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
    }

    pub fn trim_if_hidden(&self, now: std::time::Instant) -> bool {
        if self.visible() {
            return false;
        }
        let mut tracker = self.idle.get();
        if !tracker.should_release(now) {
            return false;
        }
        let buf = self.buffer.borrow_mut().take().is_some();
        let glass = self.glass.borrow_mut().release_buffers(self.hwnd);
        tracker.mark_released();
        self.idle.set(tracker);
        buf || glass
    }

    pub fn refresh_glass(&self) {
        if !self.visible() {
            return;
        }
        let mut rect = RECT::default();
        if unsafe { GetWindowRect(self.hwnd, &mut rect) }.is_err() {
            return;
        }
        if self.glass.borrow_mut().capture(
            self.hwnd,
            rect,
            Palette::current().high,
            self.scale.get(),
            18.0,
            None,
        ) {
            self.invalidate();
        }
    }

    pub fn begin_search(&self) -> (u64, SearchQuery) {
        let mut state = self.state.borrow_mut();
        state.generation = state.generation.wrapping_add(1);
        state.status = Status::Loading;
        state.notice = None;
        let category = pixabay::CATEGORIES
            .get(state.category_index)
            .copied()
            .filter(|c| !c.is_empty())
            .map(str::to_owned);
        let query = SearchQuery {
            query: state.query.clone(),
            page: state.api_page,
            min_width: state.min_size.0,
            min_height: state.min_size.1,
            order: state.order,
            editors_choice: state.editors_choice,
            category,
        };
        let generation = state.generation;
        drop(state);
        self.invalidate();
        (generation, query)
    }

    pub fn apply_search_result(
        &self,
        generation: u64,
        result: pixabay::SearchResult,
    ) -> Vec<WallpaperHit> {
        let mut state = self.state.borrow_mut();
        if generation != state.generation {
            return Vec::new();
        }
        let mut to_fetch = Vec::new();
        match result {
            pixabay::SearchResult::NeedsKey => state.status = Status::NeedsKey,
            pixabay::SearchResult::Error(err) => state.status = Status::Error(err),
            pixabay::SearchResult::Page(page) => {
                state.sub_page = 0;
                for hit in page.hits.iter().take(CARDS_PER_VIEW) {
                    if !state.thumbs.contains_key(&hit.id) {
                        to_fetch.push(hit.clone());
                    }
                }
                state.status = Status::Ready(page);
            }
        }
        drop(state);
        self.invalidate();
        to_fetch
    }

    pub fn visible_missing_thumbs(&self) -> Vec<WallpaperHit> {
        let state = self.state.borrow();
        let Status::Ready(page) = &state.status else {
            return Vec::new();
        };
        let start = state.sub_page * CARDS_PER_VIEW;
        page.hits
            .iter()
            .skip(start)
            .take(CARDS_PER_VIEW)
            .filter(|h| !state.thumbs.contains_key(&h.id))
            .cloned()
            .collect()
    }

    pub fn set_thumbnail(&self, id: u64, pixels: Vec<u32>) {
        if pixels.len() != THUMB_W * THUMB_H {
            return;
        }
        let mut state = self.state.borrow_mut();
        if state.thumbs.len() >= 90 {
            state.thumbs.clear();
        }
        state.thumbs.insert(id, pixels);
        drop(state);
        if self.visible() {
            self.invalidate();
        }
    }

    pub fn begin_download(&self, hit_id: u64) -> u64 {
        let generation = self.state.borrow_mut().begin_download(hit_id);
        if self.visible() {
            self.invalidate();
        }
        generation
    }

    pub fn is_current_download(&self, generation: u64) -> bool {
        self.state.borrow().download_generation == generation
    }

    pub fn finish_download_success(&self, generation: u64, credit: Credit, notice: String) -> bool {
        let applied = self
            .state
            .borrow_mut()
            .finish_download_success(generation, credit, notice);
        if applied && self.visible() {
            self.invalidate();
        }
        applied
    }

    pub fn finish_download_error(&self, generation: u64, error: String) -> bool {
        let applied = self
            .state
            .borrow_mut()
            .finish_download_error(generation, error);
        if applied && self.visible() {
            self.invalidate();
        }
        applied
    }

    pub fn read_edit_query(&self) -> bool {
        let mut buf = [0u16; 256];
        let len = unsafe { GetWindowTextW(self.edit, &mut buf) }.max(0) as usize;
        let text = String::from_utf16_lossy(&buf[..len.min(buf.len())]);
        let mut state = self.state.borrow_mut();
        if state.query == text {
            return false;
        }
        state.query = text;
        state.api_page = 1;
        state.sub_page = 0;
        true
    }

    pub fn schedule_debounce(&self) {
        unsafe {
            SetTimer(Some(self.hwnd), DEBOUNCE_TIMER, pixabay::DEBOUNCE_MS, None);
        }
    }

    pub fn cancel_debounce(&self) {
        unsafe {
            let _ = KillTimer(Some(self.hwnd), DEBOUNCE_TIMER);
        }
    }

    pub fn ctl_color_edit(&self, hdc: HDC) -> LRESULT {
        let palette = Palette::current();
        unsafe {
            SetTextColor(hdc, palette.ink);
            SetBkColor(hdc, palette.control);
        }
        let brush = if palette.high {
            self.high_edit_brush
        } else if theme::is_dark() {
            self.dark_edit_brush
        } else {
            self.edit_brush
        };
        LRESULT(brush.0 as isize)
    }

    fn layout_edit(&self) {
        let r = self.search_rect();
        let pad_x = self.px(12);
        let pad_y = self.px(8);
        unsafe {
            let _ = SetWindowPos(
                self.edit,
                None,
                r.left + pad_x,
                r.top + pad_y,
                (r.right - r.left - pad_x * 2).max(40),
                (r.bottom - r.top - pad_y * 2).max(18),
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            let font = theme::font(-self.px(15).max(11), 500);
            SendMessageW(self.edit, WM_SETFONT, Some(WPARAM(font.0 as usize)), None);
            let old = self.edit_font.replace(font);
            let _ = DeleteObject(old.into());
        }
    }

    fn rect(&self, l: i32, t: i32, r: i32, b: i32) -> RECT {
        self.layout().rect(l, t, r, b)
    }

    fn search_rect(&self) -> RECT {
        self.layout().search_rect()
    }

    fn button_rect(&self, id: usize) -> RECT {
        self.layout().button_rect(id)
    }

    fn pixabay_link_rect(&self) -> RECT {
        self.layout().pixabay_link_rect()
    }

    fn notice_rect(&self) -> RECT {
        self.layout().notice_rect()
    }

    fn active_credit_rect(&self) -> RECT {
        self.layout().active_credit_rect()
    }

    fn card_rect(&self, slot: usize) -> RECT {
        self.layout().card_rect(slot)
    }

    fn card_thumb_rect(&self, slot: usize) -> RECT {
        self.layout().card_thumb_rect(slot)
    }

    fn card_credit_rect(&self, slot: usize) -> RECT {
        self.layout().card_credit_rect(slot)
    }

    fn contains(rect: RECT, pt: POINT) -> bool {
        BrowserLayout::contains(rect, pt)
    }

    pub fn begin_drag(&self, client: POINT, screen: POINT) -> bool {
        if self.layout().is_title_drag_point(client) {
            let rect = self.bounds.get();
            self.drag.set(Some((
                screen,
                POINT {
                    x: rect.left,
                    y: rect.top,
                },
            )));
            true
        } else {
            false
        }
    }

    pub fn drag_move(&self, screen: POINT) {
        let Some((start, origin)) = self.drag.get() else {
            return;
        };
        let rect = self.bounds.get();
        let w = rect.right - rect.left;
        let h = rect.bottom - rect.top;
        let x = origin.x + (screen.x - start.x);
        let y = origin.y + (screen.y - start.y);
        let moved = RECT {
            left: x,
            top: y,
            right: x + w,
            bottom: y + h,
        };
        self.bounds.set(moved);
        unsafe {
            let _ = SetWindowPos(self.hwnd, None, x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER);
        }
    }

    pub fn end_drag(&self) -> bool {
        if self.drag.take().is_some() {
            self.refresh_glass();
            true
        } else {
            false
        }
    }

    pub fn cancel_drag(&self) {
        self.drag.set(None);
    }

    pub fn click(&self, client: POINT) -> BrowserAction {
        if Self::contains(self.button_rect(CLOSE_BTN), client) {
            return BrowserAction::Close;
        }
        if Self::contains(self.pixabay_link_rect(), client) {
            return BrowserAction::OpenUrl("https://pixabay.com/".into());
        }
        if Self::contains(self.button_rect(SEARCH_BTN), client) {
            self.read_edit_query();
            self.cancel_debounce();
            return BrowserAction::SearchNow;
        }
        if Self::contains(self.button_rect(ORDER_BTN), client) {
            {
                let mut state = self.state.borrow_mut();
                state.order = state.order.toggle();
                state.api_page = 1;
                state.sub_page = 0;
            }
            return BrowserAction::SearchNow;
        }
        if Self::contains(self.button_rect(EDITORS_BTN), client) {
            {
                let mut state = self.state.borrow_mut();
                state.editors_choice = !state.editors_choice;
                state.api_page = 1;
                state.sub_page = 0;
            }
            return BrowserAction::SearchNow;
        }
        if Self::contains(self.button_rect(CATEGORY_BTN), client) {
            {
                let mut state = self.state.borrow_mut();
                state.category_index = (state.category_index + 1) % pixabay::CATEGORIES.len();
                state.api_page = 1;
                state.sub_page = 0;
            }
            return BrowserAction::SearchNow;
        }
        if Self::contains(self.button_rect(CONNECT_BTN), client) {
            return BrowserAction::ConnectPixabay;
        }
        if Self::contains(self.button_rect(PREV_BTN), client) {
            let mut needs_fetch = false;
            let mut moved = false;
            {
                let mut state = self.state.borrow_mut();
                if state.sub_page > 0 {
                    state.sub_page -= 1;
                    moved = true;
                } else if state.api_page > 1 {
                    state.api_page -= 1;
                    state.sub_page = 0;
                    needs_fetch = true;
                }
            }
            self.invalidate();
            return if needs_fetch {
                BrowserAction::SearchNow
            } else if moved {
                BrowserAction::FetchThumbs
            } else {
                BrowserAction::None
            };
        }
        if Self::contains(self.button_rect(NEXT_BTN), client) {
            let mut needs_fetch = false;
            let mut moved = false;
            {
                let mut state = self.state.borrow_mut();
                if let Status::Ready(page) = &state.status {
                    let next_start = (state.sub_page + 1) * CARDS_PER_VIEW;
                    if next_start < page.hits.len() {
                        state.sub_page += 1;
                        moved = true;
                    } else if state.api_page < page.total_pages {
                        state.api_page += 1;
                        state.sub_page = 0;
                        needs_fetch = true;
                    }
                }
            }
            self.invalidate();
            return if needs_fetch {
                BrowserAction::SearchNow
            } else if moved {
                BrowserAction::FetchThumbs
            } else {
                BrowserAction::None
            };
        }
        if Self::contains(self.active_credit_rect(), client) {
            let rect = self.active_credit_rect();
            let mid_x = rect.left + (rect.right - rect.left) / 2;
            let url = self.state.borrow().active_credit.as_ref().map(|c| {
                if client.x < mid_x {
                    c.author_url()
                } else {
                    c.page_url.clone()
                }
            });
            if let Some(url) = url {
                return BrowserAction::OpenUrl(url);
            }
        }
        // Check result grid cards
        let layout = self.layout();
        let state = self.state.borrow();
        if let Status::Ready(page) = &state.status {
            layout.hit_test_grid(&page.hits, state.sub_page, client)
        } else if matches!(state.status, Status::NeedsKey) {
            if client.y > layout.px(160) && client.y < layout.px(HEIGHT - 60) {
                BrowserAction::ConnectPixabay
            } else {
                BrowserAction::None
            }
        } else {
            BrowserAction::None
        }
    }

    pub fn right_click(&self, client: POINT, screen: POINT) -> BrowserAction {
        let layout = self.layout();
        let state = self.state.borrow();
        let Status::Ready(page) = &state.status else {
            return BrowserAction::None;
        };
        layout.hit_test_right_click(&page.hits, state.sub_page, client, screen)
    }

    pub fn paint(&self) {
        crate::panel::paint_buffered(self.hwnd, &self.buffer, |dc| self.paint_contents(dc));
    }

    fn paint_contents(&self, dc: HDC) {
        let w = self.px(WIDTH);
        let h = self.px(HEIGHT);
        let palette = Palette::current();
        let full = RECT {
            left: 0,
            top: 0,
            right: w,
            bottom: h,
        };
        match self.glass.borrow().image() {
            Some(glass) if !palette.high => unsafe {
                let _ = BitBlt(dc, 0, 0, w, h, Some(glass.dc), 0, 0, SRCCOPY);
            },
            _ => theme::backdrop(dc, full, &palette),
        }

        // Title & Pixabay attribution header (required by Pixabay API terms)
        self.draw_text(
            dc,
            "Wallpaper Gallery",
            self.rect(24, 16, 230, 44),
            (19, 600),
            palette.ink,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE,
        );
        self.draw_pill(
            dc,
            self.pixabay_link_rect(),
            "Powered by Pixabay",
            palette.card,
            palette.accent,
            palette.accent,
        );
        self.draw_pill(
            dc,
            self.button_rect(CLOSE_BTN),
            "×",
            palette.card,
            palette.edge,
            palette.ink,
        );

        // Glass search field frame
        let sr = self.search_rect();
        let field_fill = if palette.high {
            rgb(0, 0, 0)
        } else {
            rgb(255, 255, 255)
        };
        let focused = unsafe { GetFocus() == self.edit };
        theme::round(
            dc,
            sr,
            self.px(10),
            field_fill,
            if focused {
                palette.accent
            } else {
                palette.edge
            },
            if focused { 2 } else { 1 },
        );

        let state = self.state.borrow();
        let has_key = crate::credentials::get(&[pixabay::API_KEY_VAR]).is_some();

        self.draw_pill(
            dc,
            self.button_rect(SEARCH_BTN),
            "Search",
            palette.accent,
            palette.accent,
            rgb(255, 255, 255),
        );
        self.draw_pill(
            dc,
            self.button_rect(ORDER_BTN),
            state.order.label(),
            palette.card,
            palette.edge,
            palette.ink,
        );
        self.draw_pill(
            dc,
            self.button_rect(EDITORS_BTN),
            if state.editors_choice {
                "Editor's: On"
            } else {
                "Editor's: Off"
            },
            if state.editors_choice {
                palette.selection
            } else {
                palette.card
            },
            if state.editors_choice {
                palette.accent
            } else {
                palette.edge
            },
            palette.ink,
        );

        let cat_name = pixabay::CATEGORIES
            .get(state.category_index)
            .copied()
            .unwrap_or("");
        let cat_label = if cat_name.is_empty() {
            "Category: All".to_owned()
        } else {
            format!("Category: {cat_name}")
        };
        self.draw_pill(
            dc,
            self.button_rect(CATEGORY_BTN),
            &cat_label,
            palette.card,
            palette.edge,
            palette.ink,
        );
        self.draw_pill(
            dc,
            self.button_rect(CONNECT_BTN),
            if has_key {
                "Update Pixabay key…"
            } else {
                "Connect Pixabay…"
            },
            if has_key {
                palette.card
            } else {
                palette.accent
            },
            if has_key {
                palette.edge
            } else {
                palette.accent
            },
            if has_key {
                palette.ink
            } else {
                rgb(255, 255, 255)
            },
        );

        // Notice banner (Downloading…, Wallpaper updated, smaller-than-screen warning, or errors)
        if let Some(notice) = state.notice.as_ref() {
            let nr = self.notice_rect();
            let (fill, edge, ink, border_w) = match notice.kind {
                NoticeKind::Working => (palette.selection, palette.accent, palette.ink, 1),
                NoticeKind::Success => (palette.card, palette.positive, palette.positive, 1),
                NoticeKind::Error => (palette.card, palette.danger, palette.danger, 2),
            };
            theme::round(dc, nr, self.px(10), fill, edge, border_w);
            let pad = self.px(10);
            let text_r = RECT {
                left: nr.left + pad,
                top: nr.top,
                right: nr.right - pad,
                bottom: nr.bottom,
            };
            self.draw_text(
                dc,
                &notice.text,
                text_r,
                (12, 600),
                ink,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
            );
        }

        // Main content area
        match &state.status {
            Status::NeedsKey => {
                let box_r = self.rect(24, 160, WIDTH - 24, HEIGHT - 70);
                theme::round(dc, box_r, self.px(14), palette.card, palette.edge, 1);
                self.draw_text(
                    dc,
                    "Connect Pixabay to search free high-resolution wallpapers",
                    self.rect(48, 250, WIDTH - 48, 286),
                    (16, 600),
                    palette.ink,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                );
                self.draw_text(
                    dc,
                    "Click here or choose \"Connect Pixabay…\" above. Keys are stored with Windows DPAPI.",
                    self.rect(48, 292, WIDTH - 48, 326),
                    (13, 400),
                    palette.muted,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                );
            }
            Status::Loading => {
                let box_r = self.rect(24, 160, WIDTH - 24, HEIGHT - 70);
                theme::round(dc, box_r, self.px(14), palette.card, palette.edge, 1);
                self.draw_text(
                    dc,
                    "Searching Pixabay…",
                    box_r,
                    (15, 500),
                    palette.muted,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                );
            }
            Status::Error(err) => {
                let box_r = self.rect(24, 160, WIDTH - 24, HEIGHT - 70);
                theme::round(dc, box_r, self.px(14), palette.card, palette.edge, 1);
                self.draw_text(
                    dc,
                    err,
                    self.rect(48, 260, WIDTH - 48, 320),
                    (14, 500),
                    palette.ink,
                    DT_CENTER | DT_VCENTER | DT_WORDBREAK,
                );
            }
            Status::Ready(page) => {
                if let Some(empty) = page.empty_message.as_deref() {
                    let box_r = self.rect(24, 160, WIDTH - 24, HEIGHT - 70);
                    theme::round(dc, box_r, self.px(14), palette.card, palette.edge, 1);
                    self.draw_text(
                        dc,
                        empty,
                        box_r,
                        (15, 500),
                        palette.muted,
                        DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                    );
                } else {
                    let start = state.sub_page * CARDS_PER_VIEW;
                    let mut thumb_dib = Dib::new(THUMB_W as i32, THUMB_H as i32).ok();
                    for slot in 0..CARDS_PER_VIEW {
                        let Some(hit) = page.hits.get(start + slot) else {
                            break;
                        };
                        let card = self.card_rect(slot);
                        let is_downloading = state.downloading_id == Some(hit.id);
                        theme::round(
                            dc,
                            card,
                            self.px(12),
                            palette.card,
                            if is_downloading {
                                palette.accent
                            } else {
                                palette.edge
                            },
                            if is_downloading { 2 } else { 1 },
                        );
                        let tr = self.card_thumb_rect(slot);
                        if let (Some(pixels), Some(dib)) =
                            (state.thumbs.get(&hit.id), thumb_dib.as_mut())
                            && pixels.len() == dib.pixels().len()
                        {
                            dib.pixels().copy_from_slice(pixels);
                            unsafe {
                                let _ = SetStretchBltMode(dc, HALFTONE);
                                let _ = StretchBlt(
                                    dc,
                                    tr.left,
                                    tr.top,
                                    tr.right - tr.left,
                                    tr.bottom - tr.top,
                                    Some(dib.dc),
                                    0,
                                    0,
                                    THUMB_W as i32,
                                    THUMB_H as i32,
                                    SRCCOPY,
                                );
                            }
                        } else {
                            theme::round(dc, tr, self.px(8), palette.background, palette.edge, 1);
                            self.draw_text(
                                dc,
                                "Loading preview…",
                                tr,
                                (11, 400),
                                palette.muted,
                                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                            );
                        }
                        if is_downloading {
                            let badge = RECT {
                                left: tr.left + self.px(44),
                                top: tr.bottom - self.px(32),
                                right: tr.right - self.px(44),
                                bottom: tr.bottom - self.px(6),
                            };
                            theme::round(dc, badge, self.px(10), palette.accent, palette.accent, 1);
                            self.draw_text(
                                dc,
                                "Downloading…",
                                badge,
                                (11, 600),
                                rgb(255, 255, 255),
                                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                            );
                        }
                        let credit = hit.credit_text();
                        self.draw_text(
                            dc,
                            &credit,
                            self.card_credit_rect(slot),
                            (11, 500),
                            palette.ink,
                            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                        );
                    }
                }
            }
        }

        // Bottom active credit bar + pagination
        if let Some(credit) = state.active_credit.as_ref() {
            let label = format!("Active: {} (click to view)", credit.credit_text());
            self.draw_text(
                dc,
                &label,
                self.active_credit_rect(),
                (12, 500),
                palette.accent,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
            );
        } else {
            self.draw_text(
                dc,
                "Click a photo to set wallpaper · Right-click for options · Credits link to Pixabay",
                self.active_credit_rect(),
                (11, 400),
                palette.muted,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
            );
        }

        self.draw_pill(
            dc,
            self.button_rect(PREV_BTN),
            "Previous",
            palette.card,
            palette.edge,
            palette.ink,
        );
        self.draw_pill(
            dc,
            self.button_rect(NEXT_BTN),
            "Next",
            palette.card,
            palette.edge,
            palette.ink,
        );
    }

    fn draw_pill(
        &self,
        dc: HDC,
        rect: RECT,
        label: &str,
        fill: COLORREF,
        edge: COLORREF,
        ink: COLORREF,
    ) {
        theme::round(dc, rect, self.px(10), fill, edge, 1);
        self.draw_text(
            dc,
            label,
            rect,
            (13, 500),
            ink,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
        );
    }

    fn draw_text(
        &self,
        dc: HDC,
        text: &str,
        mut rect: RECT,
        (size, weight): (i32, i32),
        color: COLORREF,
        flags: DRAW_TEXT_FORMAT,
    ) {
        let mut wide_text = wide(text);
        unsafe {
            let font = theme::font(-self.px(size).max(10), weight);
            let old = SelectObject(dc, font.into());
            SetBkMode(dc, TRANSPARENT);
            SetTextColor(dc, color);
            let draw_len = wide_text.len().saturating_sub(1);
            let _ = crate::theme::draw_text(
                dc,
                &mut wide_text[..draw_len],
                &mut rect,
                flags | DT_NOPREFIX,
            );
            SelectObject(dc, old);
            let _ = DeleteObject(font.into());
        }
    }

    fn invalidate(&self) {
        unsafe {
            let _ = InvalidateRect(Some(self.hwnd), None, false);
        }
    }
}

impl Drop for WallpaperBrowser {
    fn drop(&mut self) {
        unsafe {
            let _ = DeleteObject((*self.edit_font.borrow()).into());
            let _ = DeleteObject(self.edit_brush.into());
            let _ = DeleteObject(self.high_edit_brush.into());
            let _ = DeleteObject(self.dark_edit_brush.into());
        }
    }
}

unsafe extern "system" fn edit_subclass_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _: usize,
    ref_data: usize,
) -> LRESULT {
    let parent = HWND(ref_data as *mut _);
    if message == WM_KEYDOWN {
        let key = wparam.0 as u16;
        if key == VK_RETURN.0 || key == VK_ESCAPE.0 {
            unsafe {
                let _ = PostMessageW(Some(parent), WM_KEYDOWN, wparam, lparam);
            }
            return LRESULT(0);
        }
    }
    unsafe { DefSubclassProc(hwnd, message, wparam, lparam) }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCALES: [f32; 8] = [0.5, 0.75, 1.0, 1.25, 1.5, 2.0, 2.5, 3.0];

    fn sample_hits() -> Vec<WallpaperHit> {
        (0..CARDS_PER_VIEW)
            .map(|i| WallpaperHit {
                id: 10_000 + i as u64,
                page_url: format!("https://pixabay.com/photos/scene-{i}-{}/", 10_000 + i),
                tags: "mountains, landscape, nature".into(),
                preview_url: format!("https://cdn.pixabay.com/photo/p{i}.jpg"),
                webformat_url: format!("https://pixabay.com/get/w{i}.jpg"),
                large_image_url: format!("https://pixabay.com/get/l{i}.jpg"),
                full_hd_url: None,
                image_url: None,
                image_width: 3840,
                image_height: 2160,
                user: format!("author{i}"),
                user_id: 500 + i as u64,
            })
            .collect()
    }

    fn rects_overlap(a: RECT, b: RECT) -> bool {
        a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom
    }

    fn rect_contains_rect(outer: RECT, inner: RECT) -> bool {
        inner.left >= outer.left
            && inner.right <= outer.right
            && inner.top >= outer.top
            && inner.bottom <= outer.bottom
    }

    #[test]
    fn photo_clicks_always_set_wallpaper_across_all_scales() {
        let hits = sample_hits();
        for scale in SCALES {
            let layout = BrowserLayout::new(scale);
            for (slot, expected) in hits.iter().enumerate() {
                let thumb = layout.card_thumb_rect(slot);
                let sample_points = [
                    POINT {
                        x: thumb.left + 1,
                        y: thumb.top + 1,
                    },
                    POINT {
                        x: (thumb.left + thumb.right) / 2,
                        y: thumb.top + 1,
                    },
                    POINT {
                        x: (thumb.left + thumb.right) / 2,
                        y: (thumb.top + thumb.bottom) / 2,
                    },
                    POINT {
                        x: (thumb.left + thumb.right) / 2,
                        y: thumb.bottom - 1,
                    },
                    POINT {
                        x: thumb.right - 1,
                        y: thumb.bottom - 1,
                    },
                ];
                for pt in sample_points {
                    let action = layout.hit_test_grid(&hits, 0, pt);
                    match action {
                        BrowserAction::SetWallpaper {
                            hit,
                            all_monitors: true,
                        } => assert_eq!(
                            hit.id, expected.id,
                            "scale={scale} slot={slot} pt=({},{}) hit wrong card",
                            pt.x, pt.y
                        ),
                        other => panic!(
                            "scale={scale} slot={slot} pt=({},{}) expected SetWallpaper, got {other:?}",
                            pt.x, pt.y
                        ),
                    }
                }
            }
        }
    }

    #[test]
    fn credit_clicks_open_author_or_pixabay_and_never_overlap_photos() {
        let hits = sample_hits();
        for scale in SCALES {
            let layout = BrowserLayout::new(scale);
            for (slot, expected) in hits.iter().enumerate() {
                let card = layout.card_rect(slot);
                let thumb = layout.card_thumb_rect(slot);
                let credit = layout.card_credit_rect(slot);

                assert!(
                    rect_contains_rect(card, thumb),
                    "scale={scale} slot={slot}: thumb escapes card"
                );
                assert!(
                    rect_contains_rect(card, credit),
                    "scale={scale} slot={slot}: credit escapes card"
                );
                assert!(
                    !rects_overlap(thumb, credit),
                    "scale={scale} slot={slot}: credit overlaps own thumb"
                );

                for other in 0..CARDS_PER_VIEW {
                    if other == slot {
                        continue;
                    }
                    assert!(
                        !rects_overlap(credit, layout.card_rect(other)),
                        "scale={scale} slot={slot}: credit overlaps card {other}"
                    );
                    assert!(
                        !rects_overlap(credit, layout.card_thumb_rect(other)),
                        "scale={scale} slot={slot}: credit overlaps thumb {other}"
                    );
                }

                let left_pt = POINT {
                    x: credit.left + 2,
                    y: (credit.top + credit.bottom) / 2,
                };
                assert_eq!(
                    layout.hit_test_grid(&hits, 0, left_pt),
                    BrowserAction::OpenUrl(expected.author_url()),
                    "scale={scale} slot={slot}: left credit click should open author"
                );

                let right_pt = POINT {
                    x: credit.right - 2,
                    y: (credit.top + credit.bottom) / 2,
                };
                assert_eq!(
                    layout.hit_test_grid(&hits, 0, right_pt),
                    BrowserAction::OpenUrl(expected.page_url.clone()),
                    "scale={scale} slot={slot}: right credit click should open Pixabay page"
                );
            }
        }
    }

    #[test]
    fn no_grid_cards_or_chrome_controls_overlap_at_any_scale() {
        for scale in SCALES {
            let layout = BrowserLayout::new(scale);
            let chrome = [
                layout.search_rect(),
                layout.button_rect(CLOSE_BTN),
                layout.button_rect(SEARCH_BTN),
                layout.button_rect(ORDER_BTN),
                layout.button_rect(EDITORS_BTN),
                layout.button_rect(CATEGORY_BTN),
                layout.button_rect(CONNECT_BTN),
                layout.button_rect(PREV_BTN),
                layout.button_rect(NEXT_BTN),
                layout.pixabay_link_rect(),
                layout.notice_rect(),
                layout.active_credit_rect(),
            ];
            for i in 0..chrome.len() {
                for j in (i + 1)..chrome.len() {
                    assert!(
                        !rects_overlap(chrome[i], chrome[j]),
                        "scale={scale}: chrome rect {i} overlaps {j}"
                    );
                }
            }
            for slot in 0..CARDS_PER_VIEW {
                let card = layout.card_rect(slot);
                for other in (slot + 1)..CARDS_PER_VIEW {
                    assert!(
                        !rects_overlap(card, layout.card_rect(other)),
                        "scale={scale}: card {slot} overlaps card {other}"
                    );
                }
                for (ci, &cr) in chrome.iter().enumerate() {
                    assert!(
                        !rects_overlap(card, cr),
                        "scale={scale}: card {slot} overlaps chrome rect {ci}"
                    );
                }
            }
        }
    }

    #[test]
    fn title_drag_never_swallows_card_or_header_link_clicks() {
        for scale in SCALES {
            let layout = BrowserLayout::new(scale);
            let close = layout.button_rect(CLOSE_BTN);
            let logo = layout.pixabay_link_rect();
            assert!(!layout.is_title_drag_point(POINT {
                x: (close.left + close.right) / 2,
                y: (close.top + close.bottom) / 2,
            }));
            assert!(!layout.is_title_drag_point(POINT {
                x: (logo.left + logo.right) / 2,
                y: (logo.top + logo.bottom) / 2,
            }));
            assert!(layout.is_title_drag_point(POINT {
                x: layout.px(40),
                y: layout.px(20),
            }));
            for slot in 0..CARDS_PER_VIEW {
                let card = layout.card_rect(slot);
                assert!(!layout.is_title_drag_point(POINT {
                    x: (card.left + card.right) / 2,
                    y: (card.top + card.bottom) / 2,
                }));
            }
        }
    }

    #[test]
    fn download_notice_lifecycle_handles_working_success_error_and_stale_generation() {
        let hits = sample_hits();
        let mut state = State {
            status: Status::Ready(SearchPage {
                query: "mountains".into(),
                page: 1,
                hits: hits.clone(),
                total_hits: hits.len() as u32,
                total_pages: 1,
                empty_message: None,
            }),
            ..State::default()
        };

        let gen1 = state.begin_download(hits[0].id);
        assert_eq!(state.downloading_id, Some(hits[0].id));
        assert_eq!(
            state.notice,
            Some(Notice::working("Downloading wallpaper…"))
        );

        let gen2 = state.begin_download(hits[3].id);
        assert_ne!(gen1, gen2);
        assert_eq!(state.downloading_id, Some(hits[3].id));

        // Late error from gen1 is ignored and does not disturb gen2.
        assert!(!state.finish_download_error(gen1, "Timed out".into()));
        assert_eq!(state.downloading_id, Some(hits[3].id));

        // Error from current gen2 shows an in-app Error notice, sanitizes any key=, and keeps results grid.
        assert!(state.finish_download_error(
            gen2,
            "Failed fetching https://pixabay.com/api/?key=SECRET123&q=sky".into()
        ));
        assert_eq!(state.downloading_id, None);
        let err_notice = state.notice.as_ref().expect("error notice");
        assert_eq!(err_notice.kind, NoticeKind::Error);
        assert!(!err_notice.text.contains("SECRET123"));
        assert!(matches!(state.status, Status::Ready(_)));

        // Subsequent download success updates active credit and shows Success notice.
        let gen3 = state.begin_download(hits[4].id);
        let credit = Credit::from_hit(&hits[4], 1920, 1080);
        assert!(state.finish_download_success(gen3, credit.clone(), "Wallpaper updated".into()));
        assert_eq!(state.downloading_id, None);
        assert_eq!(state.active_credit, Some(credit));
        assert_eq!(state.notice, Some(Notice::success("Wallpaper updated")));
    }
}
