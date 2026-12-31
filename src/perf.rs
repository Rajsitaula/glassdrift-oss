use std::collections::VecDeque;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::mem::size_of;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::FILETIME;
use windows::Win32::System::Memory::{
    HEAP_INFORMATION_CLASS, HeapSetInformation, SETPROCESSWORKINGSETSIZEEX_FLAGS,
    SetProcessWorkingSetSizeEx,
};
use windows::Win32::System::ProcessStatus::{
    K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
};
use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};

/// Grace period before a hidden window releases its retained bitmaps and glass scratch buffers.
pub const HIDDEN_RELEASE_GRACE: Duration = Duration::from_secs(30);

/// Maximum size of `%LOCALAPPDATA%\GlassDrift\stats.log` before truncation.
const MAX_STATS_LOG_BYTES: u64 = 256 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
pub enum TimerKind {
    DockAnimate = 0,
    DockRefresh,
    DockBackdrop,
    DockWidget,
    DockLocalWidget,
    DockAutoHide,
    DockHoverTooltip,
    DockStats,
    StudioGlass,
    AgendaGlass,
    MediaPanelGlass,
    ResourceMonitor,
    WallpaperBrowser,
    PanelGlass,
    TrayDismiss,
}

impl TimerKind {
    pub const COUNT: usize = 15;

    pub const ALL: [(Self, &'static str); Self::COUNT] = [
        (Self::DockAnimate, "anim"),
        (Self::DockRefresh, "refresh"),
        (Self::DockBackdrop, "backdrop"),
        (Self::DockWidget, "widget"),
        (Self::DockLocalWidget, "local"),
        (Self::DockAutoHide, "autohide"),
        (Self::DockHoverTooltip, "tooltip"),
        (Self::DockStats, "stats"),
        (Self::StudioGlass, "studio"),
        (Self::AgendaGlass, "agenda"),
        (Self::MediaPanelGlass, "media"),
        (Self::ResourceMonitor, "resmon"),
        (Self::WallpaperBrowser, "wallpapers"),
        (Self::PanelGlass, "panel"),
        (Self::TrayDismiss, "tray"),
    ];
}

static ENABLED: AtomicBool = AtomicBool::new(false);
static TIMER_TICKS: [AtomicU64; TimerKind::COUNT] = [const { AtomicU64::new(0) }; TimerKind::COUNT];
static REPAINTS_RENDERED: AtomicU64 = AtomicU64::new(0);
static REPAINTS_SKIPPED: AtomicU64 = AtomicU64::new(0);
static CAPTURES_TOTAL: AtomicU64 = AtomicU64::new(0);
static CAPTURES_CHANGED: AtomicU64 = AtomicU64::new(0);
static CAPTURES_BLURRED: AtomicU64 = AtomicU64::new(0);
static NET_FETCHES_TOTAL: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy, Debug)]
struct CpuSample {
    wall: Instant,
    cpu_100ns: u64,
}

#[derive(Default)]
struct DeltaState {
    cpu: Option<CpuSample>,
    timers: [u64; TimerKind::COUNT],
    repaints_rendered: u64,
    repaints_skipped: u64,
    captures_total: u64,
    captures_changed: u64,
    captures_blurred: u64,
    net_total: u64,
    net_window: VecDeque<Instant>,
}

static STATE: OnceLock<Mutex<DeltaState>> = OnceLock::new();

fn state() -> &'static Mutex<DeltaState> {
    STATE.get_or_init(|| Mutex::new(DeltaState::default()))
}

/// Inspect CLI arguments for the hidden `--stats` flag.
pub fn init() {
    let args: Vec<String> = std::env::args().collect();
    if has_stats_flag(&args) {
        ENABLED.store(true, Ordering::Relaxed);
        if let Ok(mut guard) = state().lock()
            && let Some(cpu_100ns) = process_cpu_100ns()
        {
            guard.cpu = Some(CpuSample {
                wall: Instant::now(),
                cpu_100ns,
            });
        }
    }
}

pub fn has_stats_flag<S: AsRef<str>>(args: &[S]) -> bool {
    args.iter().skip(1).any(|arg| arg.as_ref() == "--stats")
}

#[inline]
pub fn enabled() -> bool {
    ENABLED.load(Ordering::Relaxed)
}

#[inline]
pub fn record_timer(kind: TimerKind) {
    if enabled() {
        TIMER_TICKS[kind as usize].fetch_add(1, Ordering::Relaxed);
    }
}

#[inline]
pub fn record_repaint(rendered: bool) {
    if enabled() {
        if rendered {
            REPAINTS_RENDERED.fetch_add(1, Ordering::Relaxed);
        } else {
            REPAINTS_SKIPPED.fetch_add(1, Ordering::Relaxed);
        }
    }
}

#[inline]
pub fn record_capture(changed: bool, blurred: bool) {
    if enabled() {
        CAPTURES_TOTAL.fetch_add(1, Ordering::Relaxed);
        if changed {
            CAPTURES_CHANGED.fetch_add(1, Ordering::Relaxed);
        }
        if blurred {
            CAPTURES_BLURRED.fetch_add(1, Ordering::Relaxed);
        }
    }
}

pub fn record_net_fetch() {
    if !enabled() {
        return;
    }
    NET_FETCHES_TOTAL.fetch_add(1, Ordering::Relaxed);
    if let Ok(mut guard) = state().lock() {
        let now = Instant::now();
        guard.net_window.push_back(now);
        prune_net_window(&mut guard.net_window, now);
    }
}

fn prune_net_window(window: &mut VecDeque<Instant>, now: Instant) {
    let cutoff = Duration::from_secs(60);
    while let Some(&front) = window.front() {
        if now.saturating_duration_since(front) > cutoff {
            window.pop_front();
        } else {
            break;
        }
    }
}

fn filetime_to_u64(ft: FILETIME) -> u64 {
    ((ft.dwHighDateTime as u64) << 32) | (ft.dwLowDateTime as u64)
}

fn process_cpu_100ns() -> Option<u64> {
    let mut create = FILETIME::default();
    let mut exit = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    unsafe {
        GetProcessTimes(
            GetCurrentProcess(),
            &mut create,
            &mut exit,
            &mut kernel,
            &mut user,
        )
        .ok()?;
    }
    Some(filetime_to_u64(kernel).saturating_add(filetime_to_u64(user)))
}

fn process_memory_bytes() -> Option<(u64, u64)> {
    let mut counters = PROCESS_MEMORY_COUNTERS_EX {
        cb: size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
        ..Default::default()
    };
    let ok = unsafe {
        K32GetProcessMemoryInfo(
            GetCurrentProcess(),
            (&mut counters as *mut PROCESS_MEMORY_COUNTERS_EX).cast::<PROCESS_MEMORY_COUNTERS>(),
            counters.cb,
        )
    };
    if ok.as_bool() {
        Some((counters.WorkingSetSize as u64, counters.PrivateUsage as u64))
    } else {
        None
    }
}

/// Compute single-core CPU% and Task-Manager-style system-normalized CPU%.
pub fn compute_cpu_percent(
    delta_cpu_100ns: u64,
    elapsed: Duration,
    logical_cpus: usize,
) -> (f64, f64) {
    let elapsed_100ns = elapsed.as_secs_f64() * 10_000_000.0;
    if elapsed_100ns <= 0.0 {
        return (0.0, 0.0);
    }
    let one_core = (delta_cpu_100ns as f64 / elapsed_100ns) * 100.0;
    let cpus = logical_cpus.max(1) as f64;
    let normalized = one_core / cpus;
    (normalized, one_core)
}

#[derive(Clone, Debug)]
pub struct StatsLine {
    pub working_set_bytes: u64,
    pub private_bytes: u64,
    pub cpu_system_pct: f64,
    pub cpu_one_core_pct: f64,
    pub repaints_rendered: u64,
    pub repaints_skipped: u64,
    pub captures_total: u64,
    pub captures_changed: u64,
    pub captures_blurred: u64,
    pub net_per_min: usize,
    pub net_delta: u64,
    pub timers: [u64; TimerKind::COUNT],
}

impl StatsLine {
    pub fn format(&self) -> String {
        let ws_mb = self.working_set_bytes as f64 / (1024.0 * 1024.0);
        let priv_mb = self.private_bytes as f64 / (1024.0 * 1024.0);
        let mut timers = String::new();
        for (kind, name) in TimerKind::ALL {
            let count = self.timers[kind as usize];
            if count > 0 {
                if !timers.is_empty() {
                    timers.push(' ');
                }
                timers.push_str(&format!("{name}={count}"));
            }
        }
        if timers.is_empty() {
            timers.push_str("none");
        }
        format!(
            "[stats] ws={ws_mb:.1}MB priv={priv_mb:.1}MB cpu={:.2}% ({:.2}% 1-core) repaints={} (skip={}) captures={} (changed={} blur={}) net={}/min (+{}) timers=[{timers}]",
            self.cpu_system_pct,
            self.cpu_one_core_pct,
            self.repaints_rendered,
            self.repaints_skipped,
            self.captures_total,
            self.captures_changed,
            self.captures_blurred,
            self.net_per_min,
            self.net_delta,
        )
    }
}

/// Sample deltas since the previous report and log a zero-PII telemetry line when `--stats` is active.
pub fn report_interval() {
    if !enabled() {
        return;
    }
    let now = Instant::now();
    let (working_set_bytes, private_bytes) = process_memory_bytes().unwrap_or((0, 0));
    let cpu_now = process_cpu_100ns();
    let cpus = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1);

    let line = {
        let Ok(mut guard) = state().lock() else {
            return;
        };
        let (cpu_system_pct, cpu_one_core_pct) = match (guard.cpu, cpu_now) {
            (Some(prev), Some(curr)) => {
                let delta = curr.saturating_sub(prev.cpu_100ns);
                let elapsed = now.saturating_duration_since(prev.wall);
                compute_cpu_percent(delta, elapsed, cpus)
            }
            _ => (0.0, 0.0),
        };
        if let Some(curr) = cpu_now {
            guard.cpu = Some(CpuSample {
                wall: now,
                cpu_100ns: curr,
            });
        }

        let mut timers = [0u64; TimerKind::COUNT];
        for (i, slot) in TIMER_TICKS.iter().enumerate() {
            let total = slot.load(Ordering::Relaxed);
            timers[i] = total.saturating_sub(guard.timers[i]);
            guard.timers[i] = total;
        }

        let r_rend = REPAINTS_RENDERED.load(Ordering::Relaxed);
        let r_skip = REPAINTS_SKIPPED.load(Ordering::Relaxed);
        let c_tot = CAPTURES_TOTAL.load(Ordering::Relaxed);
        let c_chg = CAPTURES_CHANGED.load(Ordering::Relaxed);
        let c_blr = CAPTURES_BLURRED.load(Ordering::Relaxed);
        let n_tot = NET_FETCHES_TOTAL.load(Ordering::Relaxed);

        prune_net_window(&mut guard.net_window, now);

        let stats = StatsLine {
            working_set_bytes,
            private_bytes,
            cpu_system_pct,
            cpu_one_core_pct,
            repaints_rendered: r_rend.saturating_sub(guard.repaints_rendered),
            repaints_skipped: r_skip.saturating_sub(guard.repaints_skipped),
            captures_total: c_tot.saturating_sub(guard.captures_total),
            captures_changed: c_chg.saturating_sub(guard.captures_changed),
            captures_blurred: c_blr.saturating_sub(guard.captures_blurred),
            net_per_min: guard.net_window.len(),
            net_delta: n_tot.saturating_sub(guard.net_total),
            timers,
        };

        guard.repaints_rendered = r_rend;
        guard.repaints_skipped = r_skip;
        guard.captures_total = c_tot;
        guard.captures_changed = c_chg;
        guard.captures_blurred = c_blr;
        guard.net_total = n_tot;

        stats.format()
    };

    eprintln!("{line}");
    append_stats_log(&line);
}

fn stats_log_path() -> Option<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA")?;
    if base.is_empty() {
        return None;
    }
    Some(PathBuf::from(base).join(crate::DATA_DIR).join("stats.log"))
}

fn append_stats_log(line: &str) {
    let Some(path) = stats_log_path() else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let truncate = fs::metadata(&path)
        .map(|meta| meta.len() >= MAX_STATS_LOG_BYTES)
        .unwrap_or(false);
    let file = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(truncate)
        .append(!truncate)
        .open(&path);
    if let Ok(mut file) = file {
        let _ = writeln!(file, "{line}");
    }
}

/// Ask Windows to trim unused pages from the process working set, and the
/// heaps to give up what they are holding on to. For when nothing of ours is in
/// use: after start-up, between uses, and once hidden windows drop their buffers.
pub fn trim_working_set() {
    unsafe {
        // HeapOptimizeResources, version 1: hand freed heap blocks back.
        let optimize = [1u32, 0];
        let _ = HeapSetInformation(
            None,
            HEAP_INFORMATION_CLASS(3),
            Some(optimize.as_ptr().cast()),
            size_of_val(&optimize),
        );
        let _ = SetProcessWorkingSetSizeEx(
            GetCurrentProcess(),
            usize::MAX,
            usize::MAX,
            SETPROCESSWORKINGSETSIZEEX_FLAGS(0),
        );
    }
}

/// Pure state machine tracking when a hidden window has been idle long enough to drop its buffers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BufferIdleTracker {
    hidden_since: Option<Instant>,
    released: bool,
}

impl BufferIdleTracker {
    pub const fn new() -> Self {
        Self {
            hidden_since: None,
            released: false,
        }
    }

    pub fn mark_shown(&mut self) {
        self.hidden_since = None;
        self.released = false;
    }

    pub fn mark_hidden(&mut self, now: Instant) {
        if self.hidden_since.is_none() {
            self.hidden_since = Some(now);
        }
    }

    pub fn should_release(&self, now: Instant) -> bool {
        !self.released
            && self
                .hidden_since
                .is_some_and(|since| now.saturating_duration_since(since) >= HIDDEN_RELEASE_GRACE)
    }

    pub fn mark_released(&mut self) {
        self.released = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stats_flag_detected_only_as_exact_argument() {
        assert!(!has_stats_flag(&["glassdrift.exe"]));
        assert!(!has_stats_flag(&["glassdrift.exe", "--stats-extra"]));
        assert!(!has_stats_flag(&["--stats"]));
        assert!(has_stats_flag(&["glassdrift.exe", "--stats"]));
        assert!(has_stats_flag(&["glassdrift.exe", "--foo", "--stats"]));
    }

    #[test]
    fn cpu_percent_handles_zero_elapsed_and_normalizes_by_cores() {
        assert_eq!(compute_cpu_percent(10_000, Duration::ZERO, 8), (0.0, 0.0));
        // 100 ms CPU time in 10 s wall time = 1.0% single-core, 0.25% on 4 cores.
        let (sys, one) = compute_cpu_percent(1_000_000, Duration::from_secs(10), 4);
        assert!((one - 1.0).abs() < 1e-6);
        assert!((sys - 0.25).abs() < 1e-6);
    }

    #[test]
    fn buffer_idle_tracker_waits_grace_period_and_releases_once() {
        let t0 = Instant::now();
        let mut tracker = BufferIdleTracker::new();
        assert!(!tracker.should_release(t0 + Duration::from_secs(60)));

        tracker.mark_hidden(t0);
        assert!(!tracker.should_release(t0 + Duration::from_secs(29)));
        assert!(tracker.should_release(t0 + HIDDEN_RELEASE_GRACE));

        // Repeated hide calls must not reset the timer.
        tracker.mark_hidden(t0 + Duration::from_secs(25));
        assert!(tracker.should_release(t0 + HIDDEN_RELEASE_GRACE));

        // Releasing marks it done so it does not keep firing.
        tracker.mark_released();
        assert!(!tracker.should_release(t0 + Duration::from_secs(120)));

        // Showing again resets state for the next hide cycle.
        tracker.mark_shown();
        assert!(!tracker.should_release(t0 + Duration::from_secs(120)));
        tracker.mark_hidden(t0 + Duration::from_secs(120));
        assert!(!tracker.should_release(t0 + Duration::from_secs(149)));
        assert!(tracker.should_release(t0 + Duration::from_secs(150)));
    }

    #[test]
    fn net_window_prunes_fetches_older_than_one_minute() {
        let t0 = Instant::now();
        let mut window = VecDeque::from([
            t0,
            t0 + Duration::from_secs(20),
            t0 + Duration::from_secs(55),
        ]);
        prune_net_window(&mut window, t0 + Duration::from_secs(61));
        assert_eq!(window.len(), 2);
        prune_net_window(&mut window, t0 + Duration::from_secs(116));
        assert!(window.is_empty());
    }

    #[test]
    fn stats_line_format_contains_metrics_without_extra_data() {
        let mut timers = [0u64; TimerKind::COUNT];
        timers[TimerKind::DockWidget as usize] = 2;
        timers[TimerKind::DockLocalWidget as usize] = 1;
        let line = StatsLine {
            working_set_bytes: 42 * 1024 * 1024,
            private_bytes: 28 * 1024 * 1024,
            cpu_system_pct: 0.12,
            cpu_one_core_pct: 0.96,
            repaints_rendered: 1,
            repaints_skipped: 3,
            captures_total: 2,
            captures_changed: 0,
            captures_blurred: 0,
            net_per_min: 1,
            net_delta: 1,
            timers,
        }
        .format();
        assert!(line.contains("ws=42.0MB"));
        assert!(line.contains("priv=28.0MB"));
        assert!(line.contains("cpu=0.12%"));
        assert!(line.contains("repaints=1 (skip=3)"));
        assert!(line.contains("captures=2 (changed=0 blur=0)"));
        assert!(line.contains("net=1/min (+1)"));
        assert!(line.contains("widget=2"));
        assert!(line.contains("local=1"));
        assert!(!line.contains("autohide="));
    }
}
