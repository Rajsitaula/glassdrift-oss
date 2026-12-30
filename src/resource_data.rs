use crate::{local_metrics::CounterQuery, wide};
use std::collections::{HashMap, VecDeque};
use std::net::Ipv4Addr;
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{CloseHandle, FILETIME};
use windows::Win32::NetworkManagement::{IpHelper::*, Ndis::IfOperStatusUp};
use windows::Win32::Storage::FileSystem::{GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives};
use windows::Win32::System::Diagnostics::ToolHelp::*;
use windows::Win32::System::Power::{
    CallNtPowerInformation, GetSystemPowerStatus, PROCESSOR_POWER_INFORMATION,
    ProcessorInformation, SYSTEM_POWER_STATUS,
};
use windows::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows::Win32::System::SystemInformation::{
    GetTickCount64, GlobalMemoryStatusEx, MEMORYSTATUSEX,
};
use windows::Win32::System::Threading::{
    ALL_PROCESSOR_GROUPS, GetActiveProcessorCount, GetProcessTimes, GetSystemTimes, OpenProcess,
    PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::core::{PCWSTR, w};

const PERIOD: Duration = Duration::from_secs(2);
const HISTORY_LIMIT: usize = 450;

#[derive(Clone, Copy, Default)]
pub struct Sample {
    pub cpu: Option<f32>,
    pub ram: Option<f32>,
    pub disk_read: Option<f32>,
    pub disk_write: Option<f32>,
    pub download: Option<f32>,
    pub upload: Option<f32>,
}

#[derive(Clone)]
pub struct Process {
    pub pid: u32,
    pub name: String,
    pub cpu: Option<f32>,
    pub ram: Option<u64>,
}

#[derive(Clone)]
pub struct Drive {
    pub name: String,
    pub free: u64,
    pub total: u64,
}

#[derive(Clone)]
pub struct Adapter {
    pub name: String,
    pub ips: Vec<Ipv4Addr>,
    pub link: u64,
    pub received: u64,
    pub sent: u64,
}

#[derive(Clone, Copy)]
pub struct BatteryReading {
    pub percent: u8,
    pub charging: bool,
    pub plugged: bool,
    pub remaining_seconds: Option<u32>,
}

#[derive(Clone, Default)]
pub struct Reading {
    pub history: VecDeque<Sample>,
    pub cpu_user: Option<f32>,
    pub cpu_system: Option<f32>,
    pub cpu_idle: Option<f32>,
    pub cores: Vec<f32>,
    pub logical_processors: u32,
    pub frequency_mhz: Option<u32>,
    pub uptime_seconds: u64,
    pub memory: Option<(u64, u64)>,
    pub memory_commit: Option<(u64, u64)>,
    pub gpu_dedicated: Option<u64>,
    pub gpu_shared: Option<u64>,
    pub cpu_processes: Vec<Process>,
    pub ram_processes: Vec<Process>,
    pub drives: Vec<Drive>,
    pub adapters: Vec<Adapter>,
    pub battery: Option<BatteryReading>,
}

impl Reading {
    pub fn current(&self) -> Sample {
        self.history.back().copied().unwrap_or_default()
    }
}

pub fn average_cpu(history: &VecDeque<Sample>, minutes: usize) -> Option<f32> {
    let values = history
        .iter()
        .rev()
        .take(minutes * 30)
        .filter_map(|sample| sample.cpu);
    let (sum, count) = values.fold((0.0, 0u32), |(sum, count), value| (sum + value, count + 1));
    (count > 0).then(|| sum / count as f32)
}

pub struct Sampler {
    latest: Arc<Mutex<Arc<Reading>>>,
    _stop: mpsc::Sender<()>,
}

impl Sampler {
    pub fn start() -> Self {
        let (stop, receiver) = mpsc::channel();
        let latest = Arc::new(Mutex::new(Arc::new(Reading::default())));
        let output = Arc::clone(&latest);
        std::thread::spawn(move || {
            let mut collector = Collector::new();
            loop {
                let start = Instant::now();
                let reading = Arc::new(collector.sample());
                *output.lock().unwrap_or_else(|error| error.into_inner()) = reading;
                if receiver.recv_timeout(PERIOD.saturating_sub(start.elapsed()))
                    != Err(mpsc::RecvTimeoutError::Timeout)
                {
                    break;
                }
            }
        });
        Self {
            latest,
            _stop: stop,
        }
    }

    pub fn reading(&self) -> Arc<Reading> {
        Arc::clone(
            &self
                .latest
                .lock()
                .unwrap_or_else(|error| error.into_inner()),
        )
    }
}

type ProcessTimes = HashMap<u32, (u64, u64)>;
type NetworkTimes = HashMap<u32, (u64, u64)>;

struct Collector {
    last_at: Option<Instant>,
    cpu_times: Option<(u64, u64, u64)>,
    process_times: ProcessTimes,
    network_times: NetworkTimes,
    core_counter: Option<CounterQuery>,
    dedicated_counter: Option<CounterQuery>,
    shared_counter: Option<CounterQuery>,
    disk_read: Option<CounterQuery>,
    disk_write: Option<CounterQuery>,
    history: VecDeque<Sample>,
}

impl Collector {
    fn new() -> Self {
        Self {
            last_at: None,
            cpu_times: None,
            process_times: Default::default(),
            network_times: Default::default(),
            core_counter: CounterQuery::open(w!(r"\Processor Information(*)\% Processor Time")),
            dedicated_counter: CounterQuery::open(w!(r"\GPU Adapter Memory(*)\Dedicated Usage")),
            shared_counter: CounterQuery::open(w!(r"\GPU Adapter Memory(*)\Shared Usage")),
            disk_read: CounterQuery::open(w!(r"\LogicalDisk(*)\Disk Read Bytes/sec")),
            disk_write: CounterQuery::open(w!(r"\LogicalDisk(*)\Disk Write Bytes/sec")),
            history: VecDeque::with_capacity(HISTORY_LIMIT),
        }
    }

    fn sample(&mut self) -> Reading {
        let now = Instant::now();
        let elapsed = self
            .last_at
            .replace(now)
            .map(|time| now.duration_since(time).as_secs_f64())
            .filter(|time| *time > 0.0);
        let logical_processors = unsafe { GetActiveProcessorCount(ALL_PROCESSOR_GROUPS) };
        let cpu_times = system_times();
        let cpu_split = self
            .cpu_times
            .zip(cpu_times)
            .and_then(|(previous, current)| cpu_split(previous, current));
        self.cpu_times = cpu_times;

        let mut memory_status = MEMORYSTATUSEX {
            dwLength: size_of::<MEMORYSTATUSEX>() as u32,
            ..Default::default()
        };
        let memory_status =
            unsafe { GlobalMemoryStatusEx(&mut memory_status).is_ok() }.then_some(memory_status);
        let mut processes = read_processes(&mut self.process_times, elapsed, logical_processors);
        processes.sort_by(|a, b| b.cpu.unwrap_or(-1.0).total_cmp(&a.cpu.unwrap_or(-1.0)));
        let cpu_processes = processes
            .iter()
            .filter(|item| item.cpu.is_some())
            .take(10)
            .cloned()
            .collect();
        processes.sort_by_key(|item| std::cmp::Reverse(item.ram));
        let ram_processes = processes
            .into_iter()
            .filter(|item| item.ram.is_some())
            .take(10)
            .collect();

        let (adapters, rates) = read_network(&mut self.network_times, elapsed);
        let current = Sample {
            cpu: cpu_split.map(|(user, system, _)| (user + system).min(100.0)),
            ram: memory_status.map(|memory| memory.dwMemoryLoad.min(100) as f32),
            disk_read: counter_total(&self.disk_read),
            disk_write: counter_total(&self.disk_write),
            download: rates.map(|rate| rate.0),
            upload: rates.map(|rate| rate.1),
        };
        push_history(&mut self.history, current);
        Reading {
            history: self.history.clone(),
            cpu_user: cpu_split.map(|split| split.0),
            cpu_system: cpu_split.map(|split| split.1),
            cpu_idle: cpu_split.map(|split| split.2),
            cores: core_usage(&self.core_counter),
            logical_processors,
            frequency_mhz: frequency(logical_processors),
            uptime_seconds: unsafe { GetTickCount64() } / 1000,
            memory: memory_status.map(|memory| (memory.ullTotalPhys, memory.ullAvailPhys)),
            memory_commit: memory_status
                .map(|memory| (memory.ullTotalPageFile, memory.ullAvailPageFile)),
            gpu_dedicated: gpu_memory(&self.dedicated_counter),
            gpu_shared: gpu_memory(&self.shared_counter),
            cpu_processes,
            ram_processes,
            drives: drives(),
            adapters,
            battery: battery(),
        }
    }
}

fn push_history(history: &mut VecDeque<Sample>, sample: Sample) {
    if history.len() == HISTORY_LIMIT {
        history.pop_front();
    }
    history.push_back(sample);
}

fn filetime(t: FILETIME) -> u64 {
    (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime)
}

fn system_times() -> Option<(u64, u64, u64)> {
    let (mut idle, mut kernel, mut user) = (
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
    );
    unsafe { GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)).ok()? };
    Some((filetime(idle), filetime(kernel), filetime(user)))
}

fn cpu_split(previous: (u64, u64, u64), current: (u64, u64, u64)) -> Option<(f32, f32, f32)> {
    let idle = current.0.checked_sub(previous.0)?;
    let kernel = current.1.checked_sub(previous.1)?;
    let user = current.2.checked_sub(previous.2)?;
    let sum = kernel.checked_add(user)?;
    if sum == 0 || idle > kernel {
        return None;
    }
    let pct = |ticks| 100.0 * ticks as f32 / sum as f32;
    Some((pct(user), pct(kernel - idle), pct(idle)))
}

fn frequency(logical: u32) -> Option<u32> {
    if logical == 0 || logical > 2048 {
        return None;
    }
    let mut data = vec![PROCESSOR_POWER_INFORMATION::default(); logical as usize];
    let bytes = (data.len() * size_of::<PROCESSOR_POWER_INFORMATION>()) as u32;
    let status = unsafe {
        CallNtPowerInformation(
            ProcessorInformation,
            None,
            0,
            Some(data.as_mut_ptr().cast()),
            bytes,
        )
    };
    if status.0 != 0 {
        return None;
    }
    average_mhz(data.iter().map(|core| core.CurrentMhz))
}

fn average_mhz(values: impl IntoIterator<Item = u32>) -> Option<u32> {
    let (sum, count) = values
        .into_iter()
        .filter(|&mhz| mhz > 0)
        .fold((0u64, 0u64), |(sum, count), mhz| {
            (sum + u64::from(mhz), count + 1)
        });
    sum.checked_div(count).map(|average| average as u32)
}

fn core_usage(query: &Option<CounterQuery>) -> Vec<f32> {
    parse_core_usage(
        query
            .as_ref()
            .and_then(CounterQuery::sample)
            .unwrap_or_default(),
    )
}

fn parse_core_usage(samples: impl IntoIterator<Item = (String, f64)>) -> Vec<f32> {
    let mut cores: Vec<_> = samples
        .into_iter()
        .filter_map(|(name, value)| {
            let (group, core) = name.split_once(',')?;
            Some((
                (group.parse::<u16>().ok()?, core.parse::<u16>().ok()?),
                value.clamp(0.0, 100.0) as f32,
            ))
        })
        .collect();
    cores.sort_by_key(|(key, _)| *key);
    cores.into_iter().map(|(_, value)| value).collect()
}

fn gpu_memory(query: &Option<CounterQuery>) -> Option<u64> {
    sum_gpu_memory(query.as_ref()?.sample()?)
}

fn sum_gpu_memory(samples: impl IntoIterator<Item = (String, f64)>) -> Option<u64> {
    samples
        .into_iter()
        .map(|(_, bytes)| bytes as u64)
        .reduce(u64::saturating_add)
}

fn counter_total(query: &Option<CounterQuery>) -> Option<f32> {
    total_counter_rate(query.as_ref()?.sample()?)
}

fn total_counter_rate(samples: impl IntoIterator<Item = (String, f64)>) -> Option<f32> {
    samples.into_iter().find_map(|(name, rate)| {
        name.eq_ignore_ascii_case("_Total")
            .then_some(rate.max(0.0) as f32)
    })
}

fn utf16(value: &[u16]) -> String {
    let end = value
        .iter()
        .position(|&unit| unit == 0)
        .unwrap_or(value.len());
    String::from_utf16_lossy(&value[..end])
}

fn process_cpu(
    previous: (u64, u64),
    current: (u64, u64),
    elapsed: f64,
    logical: u32,
) -> Option<f32> {
    if previous.0 != current.0 || elapsed <= 0.0 || logical == 0 {
        return None;
    }
    let ticks = current.1.checked_sub(previous.1)?;
    Some(
        (100.0 * ticks as f64 / (elapsed * 10_000_000.0 * f64::from(logical))).clamp(0.0, 100.0)
            as f32,
    )
}

fn read_processes(previous: &mut ProcessTimes, elapsed: Option<f64>, logical: u32) -> Vec<Process> {
    let mut readings = Vec::new();
    let mut latest = HashMap::new();
    unsafe {
        let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return readings;
        };
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut has_entry = Process32FirstW(snapshot, &mut entry);
        while has_entry.is_ok() {
            let pid = entry.th32ProcessID;
            if pid != 0
                && let Ok(handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid)
            {
                let (mut creation, mut exit, mut kernel, mut user) = (
                    FILETIME::default(),
                    FILETIME::default(),
                    FILETIME::default(),
                    FILETIME::default(),
                );
                let cpu =
                    if GetProcessTimes(handle, &mut creation, &mut exit, &mut kernel, &mut user)
                        .is_ok()
                    {
                        let current = (
                            filetime(creation),
                            filetime(kernel).saturating_add(filetime(user)),
                        );
                        latest.insert(pid, current);
                        previous
                            .get(&pid)
                            .zip(elapsed)
                            .and_then(|(&old, elapsed)| process_cpu(old, current, elapsed, logical))
                    } else {
                        None
                    };
                let mut memory = PROCESS_MEMORY_COUNTERS {
                    cb: size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
                    ..Default::default()
                };
                let cb = memory.cb;
                let ram = K32GetProcessMemoryInfo(handle, &mut memory, cb)
                    .as_bool()
                    .then_some(memory.WorkingSetSize as u64);
                let _ = CloseHandle(handle);
                readings.push(Process {
                    pid,
                    name: utf16(&entry.szExeFile),
                    cpu,
                    ram,
                });
            }
            has_entry = Process32NextW(snapshot, &mut entry);
        }
        let _ = CloseHandle(snapshot);
    }
    *previous = latest;
    readings
}

fn local_addresses() -> HashMap<u32, Vec<Ipv4Addr>> {
    let mut bytes = 0;
    let mut addresses = HashMap::<u32, Vec<Ipv4Addr>>::new();
    unsafe {
        let _ = GetIpAddrTable(None, &mut bytes, false);
        if bytes == 0 || bytes > 1024 * 1024 {
            return addresses;
        }
        let mut buffer = vec![0u32; (bytes as usize).div_ceil(4)];
        let table = buffer.as_mut_ptr().cast::<MIB_IPADDRTABLE>();
        if GetIpAddrTable(Some(table), &mut bytes, false) != 0 {
            return addresses;
        }
        let count = (*table).dwNumEntries as usize;
        let end = std::mem::offset_of!(MIB_IPADDRTABLE, table)
            + count.saturating_mul(size_of::<MIB_IPADDRROW_XP>());
        if end > buffer.len() * size_of::<u32>() {
            return addresses;
        }
        let entries = std::slice::from_raw_parts(
            std::ptr::addr_of!((*table).table).cast::<MIB_IPADDRROW_XP>(),
            count,
        );
        for entry in entries {
            let ip = Ipv4Addr::from(entry.dwAddr.to_ne_bytes());
            if !ip.is_unspecified() && !ip.is_loopback() {
                addresses.entry(entry.dwIndex).or_default().push(ip);
            }
        }
    }
    addresses
}

fn read_network(
    previous: &mut NetworkTimes,
    elapsed: Option<f64>,
) -> (Vec<Adapter>, Option<(f32, f32)>) {
    let mut adapters = Vec::new();
    let mut latest = HashMap::new();
    let mut seen_previous = false;
    let (mut received, mut sent) = (0u64, 0u64);
    unsafe {
        let mut table: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
        if GetIfTable2(&mut table).0 != 0 || table.is_null() {
            return (adapters, None);
        }
        let mut addresses = local_addresses();
        let rows = std::slice::from_raw_parts(
            std::ptr::addr_of!((*table).Table).cast::<MIB_IF_ROW2>(),
            (*table).NumEntries as usize,
        );
        for row in rows {
            // Count physical Ethernet and Wi-Fi traffic once, even when a VPN
            // reports the same packets again through a virtual interface.
            if row.OperStatus != IfOperStatusUp
                || row.InterfaceAndOperStatusFlags._bitfield & 1 == 0
                || !matches!(row.Type, IF_TYPE_ETHERNET_CSMACD | IF_TYPE_IEEE80211)
            {
                continue;
            }
            let current = (row.InOctets, row.OutOctets);
            latest.insert(row.InterfaceIndex, current);
            if let Some(&(old_received, old_sent)) = previous.get(&row.InterfaceIndex) {
                seen_previous = true;
                received = received.saturating_add(current.0.saturating_sub(old_received));
                sent = sent.saturating_add(current.1.saturating_sub(old_sent));
            }
            adapters.push(Adapter {
                name: utf16(&row.Alias),
                ips: addresses.remove(&row.InterfaceIndex).unwrap_or_default(),
                link: row.ReceiveLinkSpeed.max(row.TransmitLinkSpeed),
                received: row.InOctets,
                sent: row.OutOctets,
            });
        }
        FreeMibTable(table.cast());
    }
    *previous = latest;
    let rates = network_rates(received, sent, elapsed, seen_previous);
    (adapters, rates)
}

fn network_rates(
    received: u64,
    sent: u64,
    elapsed: Option<f64>,
    seen_previous: bool,
) -> Option<(f32, f32)> {
    elapsed
        .filter(|&seconds| seen_previous && seconds > 0.0)
        .map(|seconds| {
            (
                (received as f64 / seconds) as f32,
                (sent as f64 / seconds) as f32,
            )
        })
}

fn drives() -> Vec<Drive> {
    const DRIVE_FIXED: u32 = 3;
    let flags = unsafe { GetLogicalDrives() };
    let mut result = Vec::new();
    for i in 0..26 {
        if flags & (1 << i) == 0 {
            continue;
        }
        let name = format!("{}:\\", char::from(b'A' + i));
        let root = wide(&name);
        let (mut total, mut free) = (0, 0);
        if unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) } == DRIVE_FIXED
            && unsafe {
                GetDiskFreeSpaceExW(
                    PCWSTR(root.as_ptr()),
                    None,
                    Some(&mut total),
                    Some(&mut free),
                )
                .is_ok()
            }
            && total > 0
        {
            result.push(Drive {
                name,
                free: free.min(total),
                total,
            });
        }
    }
    result
}

fn battery() -> Option<BatteryReading> {
    let mut power = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut power).ok()? };
    if power.BatteryLifePercent > 100 || power.BatteryFlag & 128 != 0 {
        return None;
    }
    Some(BatteryReading {
        percent: power.BatteryLifePercent,
        charging: power.BatteryFlag & 8 != 0,
        plugged: power.ACLineStatus == 1,
        remaining_seconds: (power.BatteryLifeTime != u32::MAX).then_some(power.BatteryLifeTime),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kernel_idle_time_is_separate_from_cpu_system_usage() {
        assert_eq!(cpu_split((0, 0, 0), (70, 80, 20)), Some((20.0, 10.0, 70.0)));
        assert_eq!(cpu_split((0, 0, 0), (80, 70, 30)), None);
    }

    #[test]
    fn process_cpu_is_normalized_across_cores_and_reused_pids_are_ignored() {
        assert_eq!(process_cpu((1, 0), (1, 10_000_000), 1.0, 4), Some(25.0));
        assert_eq!(process_cpu((1, 0), (2, 10_000_000), 1.0, 4), None);
    }

    #[test]
    fn cpu_split_handles_zero_max_wrapped_and_overflow() {
        assert_eq!(cpu_split((10, 20, 30), (10, 20, 30)), None);
        assert_eq!(cpu_split((10, 20, 30), (5, 25, 35)), None);
        assert_eq!(cpu_split((10, 20, 30), (10, 15, 35)), None);
        assert_eq!(cpu_split((10, 20, 30), (10, 25, 25)), None);
        assert_eq!(cpu_split((0, 0, 0), (0, u64::MAX, 1)), None);
        assert_eq!(cpu_split((0, 0, 0), (100, 100, 0)), Some((0.0, 0.0, 100.0)));
        assert_eq!(cpu_split((0, 0, 0), (0, 0, 100)), Some((100.0, 0.0, 0.0)));
        assert_eq!(cpu_split((0, 0, 0), (0, 100, 0)), Some((0.0, 100.0, 0.0)));
    }

    #[test]
    fn process_cpu_handles_zero_elapsed_zero_cores_wrap_and_clamp() {
        assert_eq!(process_cpu((1, 100), (1, 200), 0.0, 4), None);
        assert_eq!(process_cpu((1, 100), (1, 200), -1.0, 4), None);
        assert_eq!(process_cpu((1, 100), (1, 200), 1.0, 0), None);
        assert_eq!(process_cpu((1, 200), (1, 100), 1.0, 4), None);
        assert_eq!(process_cpu((1, 100), (1, 100), 1.0, 4), Some(0.0));
        assert_eq!(process_cpu((1, 0), (1, u64::MAX), 1.0, 1), Some(100.0));
    }

    #[test]
    fn history_trims_at_limit_and_averages_recent_window() {
        let mut history = VecDeque::new();
        assert_eq!(average_cpu(&history, 1), None);

        for i in 0..(HISTORY_LIMIT + 25) {
            push_history(
                &mut history,
                Sample {
                    cpu: Some(i as f32),
                    ..Default::default()
                },
            );
        }
        assert_eq!(history.len(), HISTORY_LIMIT);
        assert_eq!(history.front().unwrap().cpu, Some(25.0));
        assert_eq!(
            history.back().unwrap().cpu,
            Some((HISTORY_LIMIT + 24) as f32)
        );
        assert_eq!(average_cpu(&history, 0), None);

        let mut short = VecDeque::new();
        for value in [Some(10.0), None, Some(30.0)] {
            push_history(
                &mut short,
                Sample {
                    cpu: value,
                    ..Default::default()
                },
            );
        }
        assert_eq!(average_cpu(&short, 1), Some(20.0));
    }

    #[test]
    fn counter_parsers_frequency_and_network_rates_handle_edges() {
        assert_eq!(average_mhz([]), None);
        assert_eq!(average_mhz([0, 0]), None);
        assert_eq!(average_mhz([0, 2400, 3600]), Some(3000));
        assert_eq!(average_mhz([u32::MAX, u32::MAX]), Some(u32::MAX));

        assert_eq!(
            parse_core_usage([
                ("0,10".into(), 120.0),
                ("0,2".into(), -5.0),
                ("_Total".into(), 50.0),
                ("1,0".into(), 42.5),
            ]),
            vec![0.0, 100.0, 42.5]
        );

        assert_eq!(sum_gpu_memory([]), None);
        assert_eq!(
            sum_gpu_memory([("a".into(), 1024.0), ("b".into(), 2048.0)]),
            Some(3072)
        );
        assert_eq!(
            total_counter_rate([("C:".into(), 10.0), ("_total".into(), -3.0)]),
            Some(0.0)
        );
        assert_eq!(total_counter_rate([("C:".into(), 10.0)]), None);

        assert_eq!(network_rates(1000, 500, Some(2.0), false), None);
        assert_eq!(network_rates(1000, 500, Some(0.0), true), None);
        assert_eq!(
            network_rates(1000, 500, Some(2.0), true),
            Some((500.0, 250.0))
        );
        assert_eq!(utf16(&[b'O' as u16, b'K' as u16, 0, b'X' as u16]), "OK");
        assert_eq!(utf16(&[b'A' as u16, b'B' as u16]), "AB");
    }

    #[test]
    fn collects_local_windows_details_and_populates_history() {
        let mut collector = Collector::new();
        let first = collector.sample();
        assert!(first.logical_processors > 0);
        assert!(
            first
                .memory
                .is_some_and(|(total, available)| total > 0 && available <= total)
        );
        assert!(!first.ram_processes.is_empty());
        assert!(!first.drives.is_empty());
        std::thread::sleep(Duration::from_millis(120));
        let second = collector.sample();
        assert_eq!(second.history.len(), 2);
        assert!(second.current().cpu.is_some());
        assert!(!second.cpu_processes.is_empty());
    }
}
