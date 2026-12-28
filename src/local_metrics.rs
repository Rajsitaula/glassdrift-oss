use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::mem::MaybeUninit;
use std::sync::{
    Arc,
    atomic::{AtomicU8, Ordering},
    mpsc,
};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::FILETIME;
use windows::Win32::System::Performance::*;
use windows::Win32::System::StationsAndDesktops::{
    CloseDesktop, DESKTOP_CONTROL_FLAGS, DESKTOP_READOBJECTS, GetUserObjectInformationW,
    OpenInputDesktop, UOI_NAME,
};
use windows::Win32::System::SystemInformation::{
    GetLocalTime, GetTickCount64, GlobalMemoryStatusEx, MEMORYSTATUSEX,
};
use windows::Win32::System::Threading::GetSystemTimes;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
use windows::core::{PCWSTR, w};

#[derive(Clone, Copy, Default, Deserialize, PartialEq, Eq, Serialize)]
pub struct ScreenTime {
    date: u32,
    seconds_by_hour: [u16; 24],
}

impl ScreenTime {
    pub fn is_empty(&self) -> bool {
        self.date == 0
    }

    pub fn today(&self) -> [u16; 24] {
        if self.date == local_date_hour().0 {
            self.seconds_by_hour
        } else {
            [0; 24]
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct ResourceUsage {
    pub cpu: Option<u8>,
    pub gpu: Option<u8>,
    pub memory: Option<u8>,
}

#[derive(Default)]
pub struct Metrics {
    pub resources: ResourceUsage,
    gpu: Option<GpuSampler>,
    previous_cpu: Option<(u64, u64)>,
    previous_active: Option<(Instant, u32, usize)>,
    remaining_ms: u32,
}

impl Metrics {
    pub fn sample_gpu(&mut self, enabled: bool) {
        self.resources.gpu = if enabled {
            self.gpu.get_or_insert_with(GpuSampler::start).reading()
        } else {
            self.gpu = None;
            None
        };
    }

    pub fn tick(&mut self, screen: &mut ScreenTime, track: bool) {
        let cpu = system_times();
        self.resources.cpu = self
            .previous_cpu
            .zip(cpu)
            .and_then(|(previous, current)| cpu_percent(previous, current));
        self.previous_cpu = cpu;
        let mut memory = MEMORYSTATUSEX {
            dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
            ..Default::default()
        };
        self.resources.memory = unsafe { GlobalMemoryStatusEx(&mut memory).is_ok() }
            .then_some(memory.dwMemoryLoad.min(100) as u8);

        let now = Instant::now();
        let (date, hour) = local_date_hour();
        if screen.date != date && (track || !screen.is_empty()) {
            *screen = ScreenTime {
                date,
                ..Default::default()
            };
            self.remaining_ms = 0;
        }
        let active = (track && session_active()).then_some((now, date, hour));
        let previous = std::mem::replace(&mut self.previous_active, active);
        if let (Some((previous, previous_day, previous_hour)), Some(_)) = (previous, active)
            && previous_day == date
        {
            record_screen_ms(
                screen,
                &mut self.remaining_ms,
                previous_hour,
                now.duration_since(previous).as_millis(),
            );
        }
    }
}

const UNAVAILABLE_GPU: u8 = u8::MAX;

struct GpuSampler {
    reading: Arc<AtomicU8>,
    _stop: mpsc::Sender<()>,
}

impl GpuSampler {
    fn start() -> Self {
        let reading = Arc::new(AtomicU8::new(UNAVAILABLE_GPU));
        let worker_reading = Arc::clone(&reading);
        let (stop, stopped) = mpsc::channel();
        std::thread::spawn(move || {
            let mut query = None;
            loop {
                if query.is_none() {
                    query = GpuQuery::open();
                }
                let value = query.as_ref().and_then(GpuQuery::sample);
                worker_reading.store(value.unwrap_or(UNAVAILABLE_GPU), Ordering::Relaxed);
                let delay = Duration::from_secs(if query.is_some() { 2 } else { 15 });
                if stopped.recv_timeout(delay) != Err(mpsc::RecvTimeoutError::Timeout) {
                    break;
                }
            }
        });
        Self {
            reading,
            _stop: stop,
        }
    }

    fn reading(&self) -> Option<u8> {
        let value = self.reading.load(Ordering::Relaxed);
        (value != UNAVAILABLE_GPU).then_some(value)
    }
}

struct GpuQuery(CounterQuery);

impl GpuQuery {
    fn open() -> Option<Self> {
        CounterQuery::open(w!(r"\GPU Engine(*)\Utilization Percentage")).map(Self)
    }

    fn sample(&self) -> Option<u8> {
        busiest_engine(self.0.sample()?)
    }
}

pub(crate) struct CounterQuery {
    query: PDH_HQUERY,
    counter: PDH_HCOUNTER,
}

impl CounterQuery {
    pub(crate) fn open(counter: PCWSTR) -> Option<Self> {
        unsafe {
            let mut query = PDH_HQUERY::default();
            if PdhOpenQueryW(PCWSTR::null(), 0, &mut query) != 0 {
                return None;
            }
            let mut result = Self {
                query,
                counter: PDH_HCOUNTER::default(),
            };
            if PdhAddEnglishCounterW(query, counter, 0, &mut result.counter) != 0 {
                return None;
            }
            Some(result)
        }
    }

    pub(crate) fn sample(&self) -> Option<Vec<(String, f64)>> {
        unsafe {
            if PdhCollectQueryData(self.query) != 0 {
                return None;
            }
            let mut bytes = 0u32;
            let mut count = 0u32;
            let code = PdhGetFormattedCounterArrayW(
                self.counter,
                PDH_FMT_DOUBLE,
                &mut bytes,
                &mut count,
                None,
            );
            const MAX_BUFFER: u32 = 4 * 1024 * 1024;
            if code != PDH_MORE_DATA || bytes == 0 || bytes > MAX_BUFFER {
                return None;
            }
            // PDH writes the row array followed by its instance-name strings into the
            // same allocation. Allocate in row units to preserve the required alignment.
            let slots =
                (bytes as usize).div_ceil(std::mem::size_of::<PDH_FMT_COUNTERVALUE_ITEM_W>());
            let mut buffer = vec![MaybeUninit::<PDH_FMT_COUNTERVALUE_ITEM_W>::uninit(); slots];
            let output = buffer.as_mut_ptr().cast();
            if PdhGetFormattedCounterArrayW(
                self.counter,
                PDH_FMT_DOUBLE,
                &mut bytes,
                &mut count,
                Some(output),
            ) != 0
                || count as usize > slots
            {
                return None;
            }
            let items = std::slice::from_raw_parts(output, count as usize);
            Some(
                items
                    .iter()
                    .filter_map(|item| {
                        let value = item.FmtValue;
                        if !matches!(value.CStatus, PDH_CSTATUS_VALID_DATA | PDH_CSTATUS_NEW_DATA)
                            || item.szName.is_null()
                        {
                            return None;
                        }
                        Some((item.szName.to_string().ok()?, value.Anonymous.doubleValue))
                    })
                    .collect(),
            )
        }
    }
}

impl Drop for CounterQuery {
    fn drop(&mut self) {
        unsafe {
            let _ = PdhCloseQuery(self.query);
        }
    }
}

fn cpu_percent(previous: (u64, u64), current: (u64, u64)) -> Option<u8> {
    let span = current.1.checked_sub(previous.1)?;
    let busy = span.saturating_sub(current.0.checked_sub(previous.0)?);
    (span > 0).then(|| (100u128 * u128::from(busy) / u128::from(span)).min(100) as u8)
}

fn record_screen_ms(
    screen: &mut ScreenTime,
    remaining_ms: &mut u32,
    hour: usize,
    elapsed_ms: u128,
) {
    if elapsed_ms <= 5_000 && hour < screen.seconds_by_hour.len() {
        let milliseconds = elapsed_ms as u32 + *remaining_ms;
        *remaining_ms = milliseconds % 1000;
        let total = &mut screen.seconds_by_hour[hour];
        *total = total.saturating_add((milliseconds / 1000) as u16).min(7200);
    }
}

fn is_input_recent(now_tick_ms: u32, last_input_ms: u32) -> bool {
    const IDLE_LIMIT_MS: u32 = 5 * 60 * 1000;
    now_tick_ms.wrapping_sub(last_input_ms) < IDLE_LIMIT_MS
}

fn busiest_engine(samples: impl IntoIterator<Item = (String, f64)>) -> Option<u8> {
    let mut totals = HashMap::<String, f64>::new();
    for (instance, utilization) in samples {
        let Some((_, suffix)) = instance.split_once("_luid_") else {
            continue;
        };
        let Some((engine, _)) = suffix.split_once("_engtype_") else {
            continue;
        };
        if utilization.is_finite() && utilization >= 0.0 {
            *totals.entry(engine.to_owned()).or_default() += utilization;
        }
    }
    totals
        .into_values()
        .reduce(f64::max)
        .map(|value| value.round().min(100.0) as u8)
}

fn local_date_hour() -> (u32, usize) {
    let time = unsafe { GetLocalTime() };
    (
        u32::from(time.wYear) * 10000 + u32::from(time.wMonth) * 100 + u32::from(time.wDay),
        usize::from(time.wHour.min(23)),
    )
}

fn system_times() -> Option<(u64, u64)> {
    let mut idle = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    unsafe { GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)).ok()? };
    let ticks =
        |time: FILETIME| (u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime);
    Some((ticks(idle), ticks(kernel).saturating_add(ticks(user))))
}

fn session_active() -> bool {
    let mut input = LASTINPUTINFO {
        cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
        ..Default::default()
    };
    unsafe {
        if !GetLastInputInfo(&mut input).as_bool()
            || !is_input_recent(GetTickCount64() as u32, input.dwTime)
        {
            return false;
        }
        let Ok(desktop) = OpenInputDesktop(DESKTOP_CONTROL_FLAGS(0), false, DESKTOP_READOBJECTS)
        else {
            return false;
        };
        let mut name = [0u16; 64];
        let mut required = 0;
        let read = GetUserObjectInformationW(
            windows::Win32::Foundation::HANDLE(desktop.0),
            UOI_NAME,
            Some(name.as_mut_ptr().cast()),
            std::mem::size_of_val(&name) as u32,
            Some(&mut required),
        );
        let _ = CloseDesktop(desktop);
        let end = name
            .iter()
            .position(|&unit| unit == 0)
            .unwrap_or(name.len());
        read.is_ok() && String::from_utf16_lossy(&name[..end]).eq_ignore_ascii_case("Default")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resource_monitor_reads_windows_memory_and_cpu_counters() {
        let mut metrics = Metrics::default();
        let mut screen = ScreenTime::default();
        metrics.tick(&mut screen, false);
        assert!(metrics.resources.memory.is_some_and(|value| value <= 100));
        assert!(metrics.previous_cpu.is_some());
        assert!(screen.is_empty());
    }

    #[test]
    fn gpu_usage_sums_processes_on_each_engine_and_uses_the_busiest_engine() {
        let rows = [
            ("pid_1_luid_0x0_0x1_phys_0_eng_0_engtype_3D", 25.0),
            ("pid_2_luid_0x0_0x1_phys_0_eng_0_engtype_3D", 31.0),
            ("pid_1_luid_0x0_0x1_phys_0_eng_1_engtype_Copy", 49.0),
            ("pid_2_luid_0x0_0x2_phys_0_eng_0_engtype_3D", 40.0),
        ];
        assert_eq!(
            busiest_engine(rows.map(|(name, value)| (name.to_owned(), value))),
            Some(56)
        );
        assert_eq!(busiest_engine(std::iter::empty()), None);
        assert_eq!(
            busiest_engine([
                ("pid_1_luid_0_engtype_3D".into(), 80.0),
                ("pid_2_luid_0_engtype_3D".into(), 60.0),
                ("pid_3_luid_0_engtype_3D".into(), f64::NAN),
                ("pid_4_luid_0_engtype_3D".into(), f64::INFINITY),
                ("pid_5_luid_0_engtype_3D".into(), -10.0),
                ("malformed".into(), 99.0),
            ]),
            Some(100)
        );
        assert_eq!(
            busiest_engine([("pid_1_luid_0_engtype_3D".into(), 0.0)]),
            Some(0)
        );
    }

    #[test]
    fn cpu_percent_handles_zero_max_and_wrapped_counters() {
        assert_eq!(cpu_percent((10, 100), (10, 100)), None);
        assert_eq!(cpu_percent((0, 0), (100, 100)), Some(0));
        assert_eq!(cpu_percent((0, 0), (50, 100)), Some(50));
        assert_eq!(cpu_percent((0, 0), (0, 100)), Some(100));
        assert_eq!(cpu_percent((0, 0), (150, 100)), Some(0));
        assert_eq!(cpu_percent((50, 200), (50, 100)), None);
        assert_eq!(cpu_percent((50, 100), (40, 200)), None);
        assert_eq!(cpu_percent((0, 0), (0, u64::MAX)), Some(100));
        assert_eq!(cpu_percent((0, 0), (u64::MAX / 2, u64::MAX)), Some(50));
    }

    #[test]
    fn input_recency_handles_zero_boundary_and_u32_wrap() {
        assert!(is_input_recent(1000, 1000));
        assert!(is_input_recent(299_999, 0));
        assert!(!is_input_recent(300_000, 0));
        assert!(is_input_recent(500, u32::MAX - 1_000));
        assert!(!is_input_recent(300_000, u32::MAX - 1_000));
    }

    #[test]
    fn screen_time_accumulates_subseconds_ignores_spikes_and_clamps_max() {
        let mut screen = ScreenTime::default();
        let mut remainder = 0;
        record_screen_ms(&mut screen, &mut remainder, 9, 600);
        assert_eq!(screen.seconds_by_hour[9], 0);
        assert_eq!(remainder, 600);
        record_screen_ms(&mut screen, &mut remainder, 9, 700);
        assert_eq!(screen.seconds_by_hour[9], 1);
        assert_eq!(remainder, 300);
        record_screen_ms(&mut screen, &mut remainder, 9, 5_001);
        assert_eq!(screen.seconds_by_hour[9], 1);
        assert_eq!(remainder, 300);

        screen.seconds_by_hour[9] = 7198;
        record_screen_ms(&mut screen, &mut remainder, 9, 5_000);
        assert_eq!(screen.seconds_by_hour[9], 7200);
    }

    #[test]
    #[ignore = "requires a Windows GPU driver exposing GPU Engine performance counters"]
    fn samples_the_local_windows_gpu_counter() {
        let query = GpuQuery::open().expect("GPU Engine counter must be available on this PC");
        query.sample();
        std::thread::sleep(Duration::from_millis(1_100));
        assert!(query.sample().is_some_and(|value| value <= 100));
    }
}
