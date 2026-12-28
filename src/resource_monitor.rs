use crate::dock::Dib;
use crate::local_metrics::ResourceUsage;
use crate::resource_data::{Reading, Sample, Sampler};
use crate::theme::{self, Palette};
use crate::wide;
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, POINT, RECT};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{Result, w};

const WIDTH: i32 = 560;
const HEIGHT: i32 = 664;
pub const GLASS_TIMER: usize = 1;
const CLOSE: BoxRect = [507, 17, 539, 49];
const TASK_MANAGER: BoxRect = [389, 619, 540, 650];
type BoxRect = [i32; 4];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Overview,
    Cpu,
    Gpu,
    Memory,
    Storage,
    Network,
}
const PAGES: [Page; 6] = [
    Page::Overview,
    Page::Cpu,
    Page::Gpu,
    Page::Memory,
    Page::Storage,
    Page::Network,
];
const LABELS: [&str; 6] = ["Overview", "CPU", "GPU", "Memory", "Storage", "Network"];

pub enum Action {
    None,
    Close,
    TaskManager,
}

pub struct Monitor {
    pub hwnd: HWND,
    scale: Cell<f32>,
    page: Cell<Page>,
    offset: Cell<usize>,
    snapshot: RefCell<Option<Sampler>>,
    resources: Cell<ResourceUsage>,
    system_history: RefCell<VecDeque<Sample>>,
    gpu_history: RefCell<VecDeque<Option<f32>>>,
    buffer: RefCell<Option<Dib>>,
    glass: RefCell<crate::glass::LiveGlass>,
    idle: Cell<crate::perf::BufferIdleTracker>,
}

impl Monitor {
    pub fn new(instance: HINSTANCE, procedure: WNDPROC) -> Result<Self> {
        unsafe {
            let class = w!("GlassDriftResourceMonitor");
            if RegisterClassW(&WNDCLASSW {
                lpfnWndProc: procedure,
                hInstance: instance,
                hCursor: LoadCursorW(None, IDC_ARROW)?,
                lpszClassName: class,
                ..Default::default()
            }) == 0
            {
                return Err(windows::core::Error::from_win32());
            }
            let hwnd = CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
                class,
                w!("GlassDrift Resource Monitor"),
                WS_POPUP,
                0,
                0,
                WIDTH,
                HEIGHT,
                None,
                None,
                Some(instance),
                None,
            )?;
            Ok(Self {
                hwnd,
                scale: Cell::new(1.0),
                page: Cell::new(Page::Overview),
                offset: Cell::new(0),
                snapshot: Default::default(),
                resources: Default::default(),
                system_history: Default::default(),
                gpu_history: Default::default(),
                buffer: Default::default(),
                glass: RefCell::new(crate::glass::LiveGlass::new()),
                idle: Cell::new(crate::perf::BufferIdleTracker::new()),
            })
        }
    }

    pub fn visible(&self) -> bool {
        unsafe { IsWindowVisible(self.hwnd).as_bool() }
    }

    pub fn show(&self, anchor: POINT, work: RECT, dpi_scale: f32, resources: ResourceUsage) {
        {
            let mut tracker = self.idle.get();
            tracker.mark_shown();
            self.idle.set(tracker);
        }
        let scale = dpi_scale
            .min((work.right - work.left - 16) as f32 / WIDTH as f32)
            .min((work.bottom - work.top - 16) as f32 / HEIGHT as f32)
            .max(0.25);
        self.scale.set(scale);
        let (width, height) = (
            (WIDTH as f32 * scale).round() as i32,
            (HEIGHT as f32 * scale).round() as i32,
        );
        let x = (anchor.x - width / 2).clamp(work.left, (work.right - width).max(work.left));
        let y = (anchor.y - height - 10).clamp(work.top, (work.bottom - height).max(work.top));
        self.page.set(Page::Overview);
        self.offset.set(0);
        self.resources.set(resources);
        self.snapshot.replace(Some(Sampler::start()));
        let area = RECT {
            left: x,
            top: y,
            right: x + width,
            bottom: y + height,
        };
        self.glass.borrow_mut().capture(
            self.hwnd,
            area,
            Palette::current().high,
            scale,
            19.0,
            None,
        );
        unsafe {
            let corner = (38.0 * scale).round() as i32;
            let region = CreateRoundRectRgn(0, 0, width + 1, height + 1, corner, corner);
            if SetWindowRgn(self.hwnd, Some(region), true) == 0 {
                let _ = DeleteObject(region.into());
            }
            let _ = SetWindowPos(
                self.hwnd,
                Some(HWND_TOPMOST),
                x,
                y,
                width,
                height,
                SWP_SHOWWINDOW,
            );
            let _ = SetForegroundWindow(self.hwnd);
            SetTimer(
                Some(self.hwnd),
                GLASS_TIMER,
                crate::glass::STILL_INTERVAL_MS,
                None,
            );
        }
        self.invalidate();
    }

    pub fn hide(&self) {
        self.snapshot.borrow_mut().take();
        self.glass.borrow_mut().end_drag(self.hwnd);
        {
            let mut tracker = self.idle.get();
            tracker.mark_hidden(std::time::Instant::now());
            self.idle.set(tracker);
        }
        unsafe {
            let _ = KillTimer(Some(self.hwnd), GLASS_TIMER);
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
        let mut area = RECT::default();
        if unsafe { GetWindowRect(self.hwnd, &mut area) }.is_err() {
            return;
        }
        if self.glass.borrow_mut().capture(
            self.hwnd,
            area,
            Palette::current().high,
            self.scale.get(),
            19.0,
            None,
        ) {
            self.invalidate();
        }
    }

    pub fn refresh(&self, usage: ResourceUsage, pinned: bool) {
        let visible = self.visible();
        if !visible && !pinned {
            self.system_history.borrow_mut().clear();
            self.gpu_history.borrow_mut().clear();
            return;
        }
        self.resources.set(usage);
        append(
            &mut self.system_history.borrow_mut(),
            Sample {
                cpu: usage.cpu.map(f32::from),
                ram: usage.memory.map(f32::from),
                ..Default::default()
            },
            450,
        );
        append(
            &mut self.gpu_history.borrow_mut(),
            usage.gpu.map(f32::from),
            54,
        );
        if visible {
            self.invalidate();
        }
    }

    pub fn cycle(&self, reverse: bool) {
        let index = PAGES
            .iter()
            .position(|&page| page == self.page.get())
            .unwrap_or(0);
        let next = if reverse {
            (index + PAGES.len() - 1) % PAGES.len()
        } else {
            (index + 1) % PAGES.len()
        };
        self.change_page(PAGES[next]);
    }

    pub fn scroll(&self, direction: i16) {
        let snapshot = self.snapshot.borrow();
        let Some(sample) = snapshot.as_ref().map(Sampler::reading) else {
            return;
        };
        let count = row_count(self.page.get(), &sample);
        let limit = count.saturating_sub(visible_rows(self.page.get()));
        let offset = self.offset.get();
        self.offset.set(if direction < 0 {
            (offset + 1).min(limit)
        } else {
            offset.saturating_sub(1)
        });
        self.invalidate();
    }

    pub fn click(&self, point: POINT) -> Action {
        let point = [
            (point.x as f32 / self.scale.get()) as i32,
            (point.y as f32 / self.scale.get()) as i32,
        ];
        if within(point, CLOSE) {
            return Action::Close;
        }
        if within(point, TASK_MANAGER) {
            return Action::TaskManager;
        }
        if let Some(page) = PAGES
            .iter()
            .copied()
            .enumerate()
            .find_map(|(i, page)| within(point, tab(i)).then_some(page))
        {
            self.change_page(page);
        } else if self.page.get() == Page::Overview {
            for (bounds, page) in [
                (tile(0, 0), Page::Cpu),
                (tile(1, 0), Page::Gpu),
                (tile(0, 1), Page::Memory),
                (tile(1, 1), Page::Storage),
                (tile(0, 2), Page::Network),
            ] {
                if within(point, bounds) {
                    self.change_page(page);
                    break;
                }
            }
        }
        Action::None
    }

    fn change_page(&self, page: Page) {
        self.page.set(page);
        self.offset.set(0);
        self.invalidate();
    }

    fn invalidate(&self) {
        unsafe {
            let _ = InvalidateRect(Some(self.hwnd), None, false);
        }
    }

    pub fn paint(&self) {
        crate::panel::paint_buffered(self.hwnd, &self.buffer, |dc| {
            let surface = Surface {
                dc,
                scale: self.scale.get(),
            };
            let snapshot = self.snapshot.borrow();
            let data = snapshot.as_ref().map(Sampler::reading).unwrap_or_default();
            let usage = self.resources.get();
            let page = self.page.get();
            let area = surface.rect([0, 0, WIDTH, HEIGHT]);
            let palette = Palette::current();
            match self.glass.borrow().image() {
                Some(glass) if !palette.high => unsafe {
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
                },
                _ => theme::backdrop(dc, area, &palette),
            }
            surface.text(
                "Resource Monitor",
                [20, 14, 345, 51],
                24,
                600,
                ink(),
                DT_LEFT,
            );
            surface.text(
                "LIVE SYSTEM DATA",
                [345, 16, 493, 51],
                10,
                600,
                mint(),
                DT_RIGHT,
            );
            surface.card(CLOSE, 32, card(), edge());
            surface.line([518, 28], [528, 38], muted(), 1);
            surface.line([528, 28], [518, 38], muted(), 1);
            for (i, name) in LABELS.iter().enumerate() {
                let bounds = tab(i);
                let active = page == PAGES[i];
                surface.card(
                    bounds,
                    32,
                    if active {
                        Palette::current().selected
                    } else {
                        card()
                    },
                    if active {
                        Palette::current().selected
                    } else {
                        edge()
                    },
                );
                surface.text(
                    name,
                    bounds,
                    13,
                    600,
                    if active { rgb(255, 255, 255) } else { muted() },
                    DT_CENTER,
                );
            }
            match page {
                Page::Overview => self.overview(&surface, &data, usage),
                Page::Cpu => self.cpu(&surface, &data, usage),
                Page::Gpu => self.gpu(&surface, &data, usage),
                Page::Memory => self.memory(&surface, &data, usage),
                Page::Storage => self.storage(&surface, &data),
                Page::Network => self.network(&surface, &data),
            }
            surface.line([20, 613], [540, 613], edge(), 1);
            let status = if row_count(page, &data) > visible_rows(page) {
                "Scroll for more entries"
            } else if data.history.is_empty() {
                "Collecting system data…"
            } else {
                "Refreshes every 2 seconds"
            };
            surface.text(status, [20, 619, 374, 650], 12, 400, muted(), DT_LEFT);
            surface.card(TASK_MANAGER, 28, card(), edge());
            surface.text("Open Task Manager", TASK_MANAGER, 12, 600, ink(), DT_CENTER);
        });
    }

    fn overview(&self, p: &Surface, data: &Reading, usage: ResourceUsage) {
        let current = data.current();
        let drive = data.drives.first();
        let disk = drive.map(|drive| ratio(drive.total - drive.free, drive.total));
        let cpu_sub = data.frequency_mhz.map_or_else(
            || "Processor utilization".into(),
            |mhz| {
                format!(
                    "{:.2} GHz · {} logical processors",
                    f64::from(mhz) / 1000.0,
                    data.logical_processors
                )
            },
        );
        let ram_sub = data.memory.map_or_else(
            || "Physical memory".into(),
            |(total, free)| format!("{} / {}", bytes(total - free.min(total)), bytes(total)),
        );
        let power_title = if data.battery.is_some() {
            "Battery"
        } else {
            "Uptime"
        };
        let power_value = data.battery.map_or_else(
            || {
                if data.history.is_empty() {
                    "—".into()
                } else {
                    uptime(data.uptime_seconds)
                }
            },
            |reading| format!("{}%", reading.percent),
        );
        let power_sub = data.battery.map_or_else(
            || "Since Windows started".into(),
            |reading| {
                let state = if reading.charging {
                    "Charging"
                } else if reading.plugged {
                    "Plugged in"
                } else {
                    "On battery"
                };
                if let Some(seconds) = reading.remaining_seconds.filter(|_| !reading.plugged) {
                    format!("{state} · {} left", uptime(u64::from(seconds)))
                } else {
                    state.into()
                }
            },
        );
        for (bounds, name, value, note, color, level, link) in [
            (
                tile(0, 0),
                "CPU",
                pct(current.cpu.or(usage.cpu.map(f32::from))),
                cpu_sub,
                mint(),
                current.cpu.or(usage.cpu.map(f32::from)),
                true,
            ),
            (
                tile(1, 0),
                "GPU",
                pct(usage.gpu.map(f32::from)),
                "Busiest GPU engine".into(),
                sky(),
                usage.gpu.map(f32::from),
                true,
            ),
            (
                tile(0, 1),
                "Memory",
                pct(current.ram.or(usage.memory.map(f32::from))),
                ram_sub,
                amber(),
                current.ram.or(usage.memory.map(f32::from)),
                true,
            ),
            (
                tile(1, 1),
                "Storage",
                pct(disk),
                drive.map_or_else(
                    || "Fixed volumes".into(),
                    |drive| format!("{}   {} free", drive.name, bytes(drive.free)),
                ),
                sky(),
                disk,
                true,
            ),
            (
                tile(0, 2),
                "Network",
                rate(current.download),
                format!("↓ Download   ↑ {}", rate(current.upload)),
                sky(),
                None,
                true,
            ),
            (
                tile(1, 2),
                power_title,
                power_value,
                power_sub,
                mint(),
                data.battery.map(|battery| f32::from(battery.percent)),
                false,
            ),
        ] {
            p.summary(bounds, name, &value, &note, color, level, link);
        }
        p.card([20, 447, 540, 604], 25, card(), edge());
        p.text(
            "Utilization history",
            [34, 450, 277, 481],
            15,
            600,
            ink(),
            DT_LEFT,
        );
        p.legend("CPU", 330, 466, mint());
        p.legend("GPU", 397, 466, sky());
        p.legend("RAM", 464, 466, amber());
        let bounds = [36, 491, 525, 587];
        p.grid(bounds);
        let history = self.system_history.borrow();
        p.history(bounds, &history, mint(), |row| row.cpu, 100.0);
        p.history(bounds, &history, amber(), |row| row.ram, 100.0);
        p.gpu_line(bounds, &self.gpu_history.borrow());
    }

    fn cpu(&self, p: &Surface, data: &Reading, usage: ResourceUsage) {
        let current = data.current();
        p.card([20, 117, 540, 263], 25, card(), edge());
        p.text(
            "CPU utilization",
            [35, 122, 293, 152],
            16,
            600,
            ink(),
            DT_LEFT,
        );
        p.text(
            &pct(current.cpu.or(usage.cpu.map(f32::from))),
            [404, 120, 522, 157],
            25,
            650,
            mint(),
            DT_RIGHT,
        );
        let bounds = [36, 168, 525, if data.cores.is_empty() { 246 } else { 211 }];
        p.grid(bounds);
        let history = self.system_history.borrow();
        p.history(bounds, &history, mint(), |sample| sample.cpu, 100.0);
        if !data.cores.is_empty() {
            p.text(
                "Logical processors",
                [36, 219, 165, 252],
                11,
                500,
                muted(),
                DT_LEFT,
            );
            p.cores([177, 221, 525, 250], &data.cores);
        }
        p.card([20, 274, 540, 438], 25, card(), edge());
        p.metric([36, 282, 180, 326], "User", &pct(data.cpu_user), sky());
        p.metric(
            [205, 282, 351, 326],
            "System",
            &pct(data.cpu_system),
            amber(),
        );
        p.metric([374, 282, 521, 326], "Idle", &pct(data.cpu_idle), mint());
        p.line([36, 328], [525, 328], edge(), 1);
        p.metric(
            [36, 332, 220, 376],
            "Reported clock",
            &data.frequency_mhz.map_or_else(
                || "—".into(),
                |mhz| format!("{:.2} GHz", f64::from(mhz) / 1000.0),
            ),
            ink(),
        );
        p.metric(
            [255, 332, 521, 376],
            "Uptime",
            &uptime(data.uptime_seconds),
            ink(),
        );
        p.line([36, 379], [525, 379], edge(), 1);
        for (i, minutes) in [1, 5, 15].into_iter().enumerate() {
            let x = 36 + i as i32 * 169;
            p.metric(
                [x, 385, x + 150, 430],
                &format!("{minutes} min avg"),
                &pct(crate::resource_data::average_cpu(&history, minutes)),
                ink(),
            );
        }
        p.processes(
            [20, 450, 540, 603],
            "Top processes by CPU",
            &data.cpu_processes[self
                .offset
                .get()
                .min(data.cpu_processes.len().saturating_sub(4))..],
            true,
            4,
        );
    }

    fn gpu(&self, p: &Surface, data: &Reading, usage: ResourceUsage) {
        p.card([20, 117, 540, 351], 25, card(), edge());
        p.text(
            "GPU utilization",
            [35, 123, 254, 157],
            17,
            600,
            ink(),
            DT_LEFT,
        );
        p.text(
            &pct(usage.gpu.map(f32::from)),
            [387, 119, 522, 164],
            29,
            650,
            sky(),
            DT_RIGHT,
        );
        p.text(
            "Busiest engine across adapters",
            [36, 155, 355, 177],
            12,
            400,
            muted(),
            DT_LEFT,
        );
        let bounds = [36, 187, 525, 328];
        p.grid(bounds);
        p.gpu_line(bounds, &self.gpu_history.borrow());
        p.card([20, 363, 540, 501], 25, card(), edge());
        p.text(
            "Video memory in use",
            [36, 370, 521, 408],
            16,
            600,
            ink(),
            DT_LEFT,
        );
        p.metric(
            [36, 420, 252, 484],
            "Dedicated",
            &data.gpu_dedicated.map_or_else(|| "—".into(), bytes),
            sky(),
        );
        p.metric(
            [290, 420, 521, 484],
            "Shared",
            &data.gpu_shared.map_or_else(|| "—".into(), bytes),
            mint(),
        );
    }

    fn memory(&self, p: &Surface, data: &Reading, usage: ResourceUsage) {
        let current = data.current();
        p.card([20, 117, 540, 300], 25, card(), edge());
        p.text(
            "Physical memory utilization",
            [35, 122, 389, 155],
            17,
            600,
            ink(),
            DT_LEFT,
        );
        p.text(
            &pct(current.ram.or(usage.memory.map(f32::from))),
            [399, 120, 522, 161],
            26,
            650,
            amber(),
            DT_RIGHT,
        );
        let bounds = [36, 172, 525, 279];
        p.grid(bounds);
        p.history(
            bounds,
            &self.system_history.borrow(),
            amber(),
            |sample| sample.ram,
            100.0,
        );
        p.card([20, 312, 540, 427], 25, card(), edge());
        if let Some((total, available)) = data.memory {
            for (i, (label, value)) in [
                ("In use", total.saturating_sub(available)),
                ("Available", available),
                ("Total", total),
            ]
            .into_iter()
            .enumerate()
            {
                let x = 36 + i as i32 * 169;
                p.metric([x, 318, x + 150, 366], label, &bytes(value), ink());
            }
        }
        if let Some((limit, available)) = data.memory_commit {
            p.line([36, 375], [525, 375], edge(), 1);
            p.text(
                &format!(
                    "Committed   {} / {}",
                    bytes(limit.saturating_sub(available)),
                    bytes(limit)
                ),
                [36, 381, 522, 417],
                14,
                500,
                muted(),
                DT_LEFT,
            );
        }
        p.processes(
            [20, 439, 540, 603],
            "Top processes by working set",
            &data.ram_processes[self
                .offset
                .get()
                .min(data.ram_processes.len().saturating_sub(4))..],
            false,
            4,
        );
    }

    fn storage(&self, p: &Surface, data: &Reading) {
        let current = data.current();
        p.card([20, 117, 540, 291], 25, card(), edge());
        p.text(
            "Disk activity",
            [36, 121, 521, 150],
            16,
            600,
            ink(),
            DT_LEFT,
        );
        p.legend(&format!("Read {}", rate(current.disk_read)), 36, 166, sky());
        p.legend(
            &format!("Write {}", rate(current.disk_write)),
            285,
            166,
            amber(),
        );
        let bounds = [36, 187, 525, 270];
        let max = max_rates(
            &data.history,
            |sample| sample.disk_read,
            |sample| sample.disk_write,
        );
        p.grid(bounds);
        p.history(bounds, &data.history, sky(), |sample| sample.disk_read, max);
        p.history(
            bounds,
            &data.history,
            amber(),
            |sample| sample.disk_write,
            max,
        );
        p.text(
            "Fixed volumes",
            [20, 301, 540, 330],
            16,
            600,
            ink(),
            DT_LEFT,
        );
        for (i, drive) in data
            .drives
            .iter()
            .skip(self.offset.get())
            .take(visible_rows(Page::Storage))
            .enumerate()
        {
            let y = 337 + i as i32 * 64;
            p.card([20, y, 540, y + 56], 21, card(), edge());
            p.text(
                &drive.name,
                [35, y + 4, 175, y + 28],
                14,
                600,
                ink(),
                DT_LEFT,
            );
            p.text(
                &format!("{} free of {}", bytes(drive.free), bytes(drive.total)),
                [180, y + 4, 524, y + 28],
                13,
                500,
                muted(),
                DT_RIGHT,
            );
            p.bar(
                [36, y + 37, 525, y + 43],
                Some(ratio(drive.total - drive.free, drive.total)),
                sky(),
            );
        }
        if data.drives.is_empty() {
            p.text(
                "No fixed volumes reported",
                [20, 338, 540, 384],
                13,
                400,
                muted(),
                DT_LEFT,
            );
        }
    }

    fn network(&self, p: &Surface, data: &Reading) {
        let current = data.current();
        p.card([20, 117, 540, 291], 25, card(), edge());
        p.text(
            "Network activity",
            [36, 121, 521, 150],
            16,
            600,
            ink(),
            DT_LEFT,
        );
        p.legend(
            &format!("Download {}", rate(current.download)),
            36,
            166,
            sky(),
        );
        p.legend(
            &format!("Upload {}", rate(current.upload)),
            285,
            166,
            mint(),
        );
        let bounds = [36, 187, 525, 270];
        let max = max_rates(
            &data.history,
            |sample| sample.download,
            |sample| sample.upload,
        );
        p.grid(bounds);
        p.history(bounds, &data.history, sky(), |sample| sample.download, max);
        p.history(bounds, &data.history, mint(), |sample| sample.upload, max);
        p.text(
            "Active physical adapters",
            [20, 301, 540, 330],
            16,
            600,
            ink(),
            DT_LEFT,
        );
        for (i, adapter) in data
            .adapters
            .iter()
            .skip(self.offset.get())
            .take(visible_rows(Page::Network))
            .enumerate()
        {
            let y = 337 + i as i32 * 84;
            p.card([20, y, 540, y + 76], 21, card(), edge());
            p.text(
                &adapter.name,
                [35, y + 4, 359, y + 29],
                15,
                600,
                ink(),
                DT_LEFT,
            );
            if adapter.link > 0 {
                p.text(
                    &format!("{} Mbps link", adapter.link / 1_000_000),
                    [363, y + 4, 525, y + 29],
                    12,
                    500,
                    muted(),
                    DT_RIGHT,
                );
            }
            let ips = adapter
                .ips
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(", ");
            let local = if ips.is_empty() {
                "No local IPv4 address".into()
            } else {
                format!("Local IP   {ips}")
            };
            p.text(&local, [35, y + 28, 524, y + 47], 12, 500, muted(), DT_LEFT);
            p.text(
                &format!(
                    "{} received · {} sent",
                    bytes(adapter.received),
                    bytes(adapter.sent)
                ),
                [35, y + 48, 524, y + 67],
                12,
                500,
                muted(),
                DT_LEFT,
            );
        }
        if data.adapters.is_empty() {
            p.text(
                "No active Ethernet or Wi-Fi adapters reported",
                [20, 338, 540, 384],
                13,
                400,
                muted(),
                DT_LEFT,
            );
        }
    }
}

impl Drop for Monitor {
    fn drop(&mut self) {
        self.snapshot.get_mut().take();
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

struct Surface {
    dc: HDC,
    scale: f32,
}

impl Surface {
    fn px(&self, value: i32) -> i32 {
        (value as f32 * self.scale).round() as i32
    }
    fn rect(&self, [l, t, r, b]: BoxRect) -> RECT {
        RECT {
            left: self.px(l),
            top: self.px(t),
            right: self.px(r),
            bottom: self.px(b),
        }
    }
    fn card(&self, bounds: BoxRect, corner: i32, fill: COLORREF, edge: COLORREF) {
        let rect = self.rect(bounds);
        if corner == 0 {
            unsafe {
                let brush = CreateSolidBrush(fill);
                FillRect(self.dc, &rect, brush);
                let _ = DeleteObject(brush.into());
            }
            return;
        }
        theme::round(self.dc, rect, self.px(corner), fill, edge, 1);
    }
    fn line(&self, start: [i32; 2], end: [i32; 2], color: COLORREF, width: i32) {
        self.path(&[start, end], color, width);
    }
    fn path(&self, points: &[[i32; 2]], color: COLORREF, width: i32) {
        if points.len() < 2 {
            return;
        }
        let points: Vec<_> = points
            .iter()
            .map(|&[x, y]| POINT {
                x: self.px(x),
                y: self.px(y),
            })
            .collect();
        unsafe {
            let pen = CreatePen(PS_SOLID, self.px(width).max(1), color);
            let old = SelectObject(self.dc, pen.into());
            let _ = Polyline(self.dc, &points);
            SelectObject(self.dc, old);
            let _ = DeleteObject(pen.into());
        }
    }
    fn text(
        &self,
        value: &str,
        bounds: BoxRect,
        size: i32,
        weight: i32,
        color: COLORREF,
        align: DRAW_TEXT_FORMAT,
    ) {
        let mut units = wide(value);
        let count = units.len().saturating_sub(1);
        let mut bounds = self.rect(bounds);
        unsafe {
            let font = crate::theme::font(-self.px(size), weight);
            let old = SelectObject(self.dc, font.into());
            SetBkMode(self.dc, TRANSPARENT);
            SetTextColor(self.dc, color);
            DrawTextW(
                self.dc,
                &mut units[..count],
                &mut bounds,
                align | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
            );
            SelectObject(self.dc, old);
            let _ = DeleteObject(font.into());
        }
    }
    fn bar(&self, [l, t, r, b]: BoxRect, pct: Option<f32>, color: COLORREF) {
        self.card([l, t, r, b], b - t, edge(), edge());
        let w = ((r - l) as f32 * pct.unwrap_or(0.0).clamp(0.0, 100.0) / 100.0).round() as i32;
        if w > 0 {
            self.card([l, t, l + w, b], b - t, color, color);
        }
    }
    fn metric(&self, [l, t, r, b]: BoxRect, label: &str, value: &str, color: COLORREF) {
        self.text(label, [l, t, r, t + 19], 12, 500, muted(), DT_LEFT);
        self.text(value, [l, t + 18, r, b], 20, 650, color, DT_LEFT);
    }
    #[allow(clippy::too_many_arguments)]
    fn summary(
        &self,
        [l, t, r, b]: BoxRect,
        label: &str,
        value: &str,
        note: &str,
        color: COLORREF,
        level: Option<f32>,
        link: bool,
    ) {
        self.card([l, t, r, b], 25, card(), edge());
        self.text(
            label,
            [l + 14, t + 5, r - 32, t + 29],
            13,
            600,
            muted(),
            DT_LEFT,
        );
        if link {
            self.text(
                "›",
                [r - 30, t + 5, r - 12, t + 29],
                18,
                500,
                color,
                DT_RIGHT,
            );
        }
        self.text(
            value,
            [l + 14, t + 26, r - 14, t + 60],
            25,
            650,
            color,
            DT_LEFT,
        );
        self.text(
            note,
            [l + 14, t + 58, r - 14, t + 77],
            11,
            400,
            muted(),
            DT_LEFT,
        );
        if level.is_some() {
            self.bar([l + 14, b - 12, r - 14, b - 7], level, color);
        }
    }
    fn legend(&self, label: &str, x: i32, y: i32, color: COLORREF) {
        self.card([x, y - 3, x + 7, y + 4], 6, color, color);
        let right = if x < 300 { x + 235 } else { (x + 60).min(540) };
        self.text(
            label,
            [x + 13, y - 12, right, y + 12],
            11,
            500,
            muted(),
            DT_LEFT,
        );
    }
    fn grid(&self, bounds: BoxRect) {
        self.card(bounds, 14, inset(), inset());
        let [l, t, r, b] = bounds;
        for i in 1..4 {
            let y = t + (b - t) * i / 4;
            self.line([l + 3, y], [r - 3, y], edge(), 1);
        }
    }
    fn history(
        &self,
        bounds: BoxRect,
        samples: &VecDeque<Sample>,
        color: COLORREF,
        select: fn(&Sample) -> Option<f32>,
        max: f32,
    ) {
        let len = samples.len().min(54);
        self.series(
            bounds,
            len,
            samples.iter().skip(samples.len() - len).map(select),
            color,
            max,
        );
    }
    fn gpu_line(&self, bounds: BoxRect, samples: &VecDeque<Option<f32>>) {
        self.series(bounds, samples.len(), samples.iter().copied(), sky(), 100.0);
    }
    fn series(
        &self,
        [l, t, r, b]: BoxRect,
        len: usize,
        values: impl Iterator<Item = Option<f32>>,
        color: COLORREF,
        max: f32,
    ) {
        let mut path = Vec::new();
        for (index, value) in values.enumerate() {
            if let Some(value) = value {
                let x = r - 5 - (r - l - 10) * (len.saturating_sub(1 + index) as i32) / 53;
                let y =
                    b - 5 - ((b - t - 10) as f32 * (value / max).clamp(0.0, 1.0)).round() as i32;
                path.push([x, y]);
            } else {
                self.path(&path, color, 2);
                path.clear();
            }
        }
        if let [[x, y]] = path.as_slice() {
            self.card([x - 2, y - 2, x + 3, y + 3], 5, color, color);
        } else {
            self.path(&path, color, 2);
        }
    }
    fn cores(&self, [l, t, r, b]: BoxRect, cores: &[f32]) {
        let group = cores.len().div_ceil(32);
        let chunks = cores.chunks(group);
        let step = (r - l) / chunks.len().max(1) as i32;
        for (i, values) in chunks.enumerate() {
            let x = l + i as i32 * step;
            let value = values.iter().copied().reduce(f32::max).unwrap_or(0.0);
            self.card([x, t, x + step - 2, b], 5, inset(), edge());
            let height = ((b - t) as f32 * value / 100.0).round() as i32;
            if height > 0 {
                self.card([x, b - height, x + step - 2, b], 5, mint(), mint());
            }
        }
    }
    fn processes(
        &self,
        [l, t, r, b]: BoxRect,
        heading: &str,
        processes: &[crate::resource_data::Process],
        cpu: bool,
        limit: usize,
    ) {
        self.card([l, t, r, b], 25, card(), edge());
        self.text(
            heading,
            [l + 15, t + 4, r - 14, t + 34],
            15,
            600,
            ink(),
            DT_LEFT,
        );
        if processes.is_empty() {
            self.text(
                "Waiting for process samples…",
                [l + 15, t + 43, r - 14, t + 77],
                13,
                400,
                muted(),
                DT_LEFT,
            );
        }
        for (i, process) in processes.iter().take(limit).enumerate() {
            let y = t + 36 + i as i32 * 26;
            let value = if cpu {
                pct(process.cpu)
            } else {
                process.ram.map_or_else(|| "—".into(), bytes)
            };
            self.line([l + 15, y], [r - 15, y], edge(), 1);
            self.text(
                &process.name,
                [l + 15, y + 1, r - 121, y + 26],
                13,
                500,
                ink(),
                DT_LEFT,
            );
            self.text(
                &value,
                [r - 115, y + 1, r - 15, y + 26],
                13,
                600,
                muted(),
                DT_RIGHT,
            );
        }
    }
}

fn ink() -> COLORREF {
    Palette::current().ink
}
fn muted() -> COLORREF {
    Palette::current().muted
}
fn card() -> COLORREF {
    Palette::current().control
}
fn inset() -> COLORREF {
    Palette::current().header
}
fn edge() -> COLORREF {
    Palette::current().edge
}
fn mint() -> COLORREF {
    Palette::current().positive
}
fn sky() -> COLORREF {
    Palette::current().accent
}
fn amber() -> COLORREF {
    Palette::current().warning
}
const fn rgb(r: u32, g: u32, b: u32) -> COLORREF {
    COLORREF(r | (g << 8) | (b << 16))
}
fn tab(i: usize) -> BoxRect {
    let x = 20 + i as i32 * 87;
    [x, 73, x + 81, 105]
}
fn tile(col: i32, row: i32) -> BoxRect {
    let (x, y) = (20 + col * 268, 117 + row * 110);
    [x, y, x + 252, y + 100]
}
fn within([x, y]: [i32; 2], [l, t, r, b]: BoxRect) -> bool {
    (l..r).contains(&x) && (t..b).contains(&y)
}
fn visible_rows(page: Page) -> usize {
    if page == Page::Network { 3 } else { 4 }
}
fn row_count(page: Page, data: &Reading) -> usize {
    match page {
        Page::Cpu => data.cpu_processes.len(),
        Page::Memory => data.ram_processes.len(),
        Page::Storage => data.drives.len(),
        Page::Network => data.adapters.len(),
        _ => 0,
    }
}

fn append<T>(history: &mut VecDeque<T>, value: T, limit: usize) {
    if history.len() == limit {
        history.pop_front();
    }
    history.push_back(value);
}
fn pct(value: Option<f32>) -> String {
    value.map_or_else(|| "—".into(), |value| format!("{value:.0}%"))
}
fn ratio(used: u64, total: u64) -> f32 {
    if total == 0 {
        0.0
    } else {
        100.0 * used as f32 / total as f32
    }
}
fn bytes(value: u64) -> String {
    let units = ["B", "KB", "MB", "GB", "TB", "PB"];
    let mut size = value as f64;
    let mut unit = 0;
    while size >= 1024.0 && unit + 1 < units.len() {
        size /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{size:.0} {}", units[unit])
    } else {
        format!("{size:.1} {}", units[unit])
    }
}
fn rate(value: Option<f32>) -> String {
    value.map_or_else(|| "—".into(), |value| format!("{}/s", bytes(value as u64)))
}
fn uptime(seconds: u64) -> String {
    let minutes = seconds / 60;
    if minutes >= 1440 {
        format!("{}d {}h", minutes / 1440, minutes / 60 % 24)
    } else if minutes >= 60 {
        format!("{}h {}m", minutes / 60, minutes % 60)
    } else {
        format!("{minutes}m")
    }
}
fn max_rates(history: &VecDeque<Sample>, first: SeriesSelector, second: SeriesSelector) -> f32 {
    history
        .iter()
        .rev()
        .take(54)
        .flat_map(|item| [first(item), second(item)])
        .flatten()
        .fold(1.0, f32::max)
}
type SeriesSelector = fn(&Sample) -> Option<f32>;
