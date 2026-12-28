use crate::{
    ai_usage::Metric,
    local_metrics::CounterQuery,
    resource_data::{Process, Reading},
    status::Battery,
    widget_data::{WidgetData, local_override},
    widgets::Widget,
};
use windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RegGetValueW,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, GetKeyboardLayout, VK_CAPITAL, VK_NUMLOCK, VK_SCROLL,
};
use windows::Win32::UI::Shell::{
    QUNS_ACCEPTS_NOTIFICATIONS, QUNS_BUSY, QUNS_PRESENTATION_MODE, QUNS_QUIET_TIME,
    QUNS_RUNNING_D3D_FULL_SCREEN, SHQueryUserNotificationState,
};
use windows::core::w;

/// Shared battery data function used by `Battery`, `Battery Ring`, `Battery Core`,
/// `Battery Dots`, and `Battery Gauge`.
pub fn battery_data(battery: Battery) -> WidgetData {
    match battery.level {
        Some(level) => {
            let clamped = level.min(100);
            WidgetData::rows(vec![Metric::with_percent(
                "Battery",
                format!("{clamped}%"),
                battery.description(),
                clamped,
            )])
        }
        None => WidgetData::no_data("Battery", battery.description()),
    }
}

pub fn top_cpu_data(processes: &[Process]) -> WidgetData {
    let rows: Vec<Metric> = processes
        .iter()
        .filter_map(|p| {
            let pct = p.cpu.filter(|v| v.is_finite())?;
            let clamped = pct.clamp(0.0, 100.0);
            Some(Metric::with_percent(
                &p.name,
                format!("{clamped:.1}%"),
                "CPU",
                clamped.round() as u8,
            ))
        })
        .take(3)
        .collect();
    if rows.is_empty() {
        WidgetData::no_data("Top CPU", "No process samples")
    } else {
        WidgetData::rows(rows)
    }
}

pub fn top_ram_data(processes: &[Process]) -> WidgetData {
    let rows: Vec<Metric> = processes
        .iter()
        .filter_map(|p| {
            let bytes = p.ram?;
            Some(Metric::new(&p.name, format_bytes(bytes), "RAM"))
        })
        .take(3)
        .collect();
    if rows.is_empty() {
        WidgetData::no_data("Top RAM", "No process samples")
    } else {
        WidgetData::rows(rows)
    }
}

pub fn cpu_data(reading: &Reading) -> WidgetData {
    let Some(cpu) = reading.current().cpu.filter(|v| v.is_finite()) else {
        return WidgetData::no_data("CPU", "Sampling…");
    };
    let clamped = cpu.clamp(0.0, 100.0);
    let detail = reading
        .frequency_mhz
        .map(|mhz| format!("{:.2} GHz", f64::from(mhz) / 1000.0))
        .unwrap_or_else(|| format!("{} cores", reading.logical_processors));
    let series: Vec<f64> = reading
        .history
        .iter()
        .filter_map(|s| s.cpu.filter(|v| v.is_finite()).map(f64::from))
        .collect();
    WidgetData::with_series(
        vec![Metric::with_percent(
            "CPU",
            format!("{clamped:.0}%"),
            &detail,
            clamped.round() as u8,
        )],
        series,
    )
}

pub fn ram_data(reading: &Reading) -> WidgetData {
    let Some(ram) = reading.current().ram.filter(|v| v.is_finite()) else {
        return WidgetData::no_data("RAM", "Sampling…");
    };
    let clamped = ram.clamp(0.0, 100.0);
    let detail = reading
        .memory
        .map(|(total, available)| {
            let used = total.saturating_sub(available);
            format!("{} / {}", format_bytes(used), format_bytes(total))
        })
        .unwrap_or_default();
    WidgetData::rows(vec![Metric::with_percent(
        "RAM",
        format!("{clamped:.0}%"),
        &detail,
        clamped.round() as u8,
    )])
}

pub fn network_data(reading: &Reading) -> WidgetData {
    let current = reading.current();
    match (
        current.download.filter(|v| v.is_finite()),
        current.upload.filter(|v| v.is_finite()),
    ) {
        (Some(down), Some(up)) => WidgetData::rows(vec![
            Metric::new("Down", format_rate(down.max(0.0)), "Network"),
            Metric::new("Up", format_rate(up.max(0.0)), "Network"),
        ]),
        _ => WidgetData::no_data("Network", "Sampling…"),
    }
}

pub fn language_data(lang_id: Option<u16>) -> WidgetData {
    let Some(id) = lang_id else {
        return WidgetData::no_data("Language", "Unavailable");
    };
    let (code, name) = language_from_lang_id(id);
    WidgetData::rows(vec![Metric::new("Language", code.into(), name)])
}

pub fn language_from_lang_id(lang_id: u16) -> (&'static str, &'static str) {
    match lang_id & 0x03FF {
        0x09 => ("EN", "English"),
        0x0C => ("FR", "French"),
        0x07 => ("DE", "German"),
        0x0A => ("ES", "Spanish"),
        0x10 => ("IT", "Italian"),
        0x16 => ("PT", "Portuguese"),
        0x11 => ("JA", "Japanese"),
        0x12 => ("KO", "Korean"),
        0x04 => ("ZH", "Chinese"),
        0x19 => ("RU", "Russian"),
        0x01 => ("AR", "Arabic"),
        0x39 => ("HI", "Hindi"),
        0x61 => ("NE", "Nepali"),
        0x13 => ("NL", "Dutch"),
        0x15 => ("PL", "Polish"),
        0x1F => ("TR", "Turkish"),
        0x22 => ("UK", "Ukrainian"),
        0x2A => ("VI", "Vietnamese"),
        _ => ("LANG", "Keyboard layout"),
    }
}

pub fn temperature_data(celsius: Option<f64>) -> WidgetData {
    let Some(temp) = celsius.filter(|v| v.is_finite() && *v > -50.0 && *v < 150.0) else {
        return WidgetData::no_data("Temperature", "No thermal sensor");
    };
    let percent = ((temp / 100.0) * 100.0).clamp(0.0, 100.0).round() as u8;
    WidgetData::rows(vec![Metric::with_percent(
        "Temperature",
        format!("{temp:.0}°C"),
        "Thermal zone",
        percent,
    )])
}

pub fn brightness_data(percent: Option<u8>) -> WidgetData {
    if let Some(data) = local_override(Widget::Brightness) {
        return data;
    }
    match percent {
        Some(level) => {
            let clamped = level.min(100);
            WidgetData::rows(vec![Metric::with_percent(
                "Brightness",
                format!("{clamped}%"),
                "Display",
                clamped,
            )])
        }
        None => WidgetData::no_data("Brightness", "Unsupported display"),
    }
}

pub fn theme_toggle_data(is_light: Option<bool>) -> WidgetData {
    match is_light {
        Some(true) => WidgetData::rows(vec![Metric::new("Theme", "Light".into(), "Windows apps")]),
        Some(false) => WidgetData::rows(vec![Metric::new("Theme", "Dark".into(), "Windows apps")]),
        None => WidgetData::no_data("Theme", "Unavailable"),
    }
}

pub fn do_not_disturb_data(quiet: Option<bool>) -> WidgetData {
    match quiet {
        Some(true) => WidgetData::rows(vec![Metric::new(
            "Do Not Disturb",
            "On".into(),
            "Focus active",
        )]),
        Some(false) => WidgetData::rows(vec![Metric::new(
            "Do Not Disturb",
            "Off".into(),
            "Accepting alerts",
        )]),
        None => WidgetData::no_data("Do Not Disturb", "Unavailable"),
    }
}

pub fn quick_toggles_data(is_light: Option<bool>, quiet: Option<bool>) -> WidgetData {
    let theme = match is_light {
        Some(true) => "Light",
        Some(false) => "Dark",
        None => "—",
    };
    let dnd = match quiet {
        Some(true) => "On",
        Some(false) => "Off",
        None => "—",
    };
    WidgetData::rows(vec![
        Metric::new("Theme", theme.into(), "Toggle"),
        Metric::new("DND", dnd.into(), "Focus"),
    ])
}

pub fn notifications_data(quiet: Option<bool>) -> WidgetData {
    if let Some(data) = local_override(Widget::Notifications) {
        return data;
    }
    match quiet {
        Some(true) => WidgetData::rows(vec![Metric::new(
            "Notifications",
            "Paused".into(),
            "Focus active",
        )]),
        Some(false) => WidgetData::rows(vec![Metric::new(
            "Notifications",
            "Active".into(),
            "Use ai-usage.json for count",
        )]),
        None => WidgetData::no_data("Notifications", "Unavailable"),
    }
}

pub fn show_desktop_data() -> WidgetData {
    WidgetData::rows(vec![Metric::new(
        "Show Desktop",
        "Win+D".into(),
        "Toggle desktop",
    )])
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyboardLocks {
    pub caps: bool,
    pub num: bool,
    pub scroll: bool,
    pub lang_id: Option<u16>,
}

pub fn keyboard_data(locks: KeyboardLocks) -> WidgetData {
    let layout = locks
        .lang_id
        .map(|id| language_from_lang_id(id).0)
        .unwrap_or("—");
    WidgetData::rows(vec![
        Metric::new("Layout", layout.into(), "Keyboard"),
        Metric::new(
            "Caps Lock",
            if locks.caps { "On" } else { "Off" }.into(),
            if locks.num { "Num On" } else { "Num Off" },
        ),
    ])
}

pub fn is_leap_year(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || (year % 400 == 0)
}

pub fn days_in_month(year: i32, month: u8) -> u8 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if is_leap_year(year) {
                29
            } else {
                28
            }
        }
        _ => 30,
    }
}

pub fn day_of_year(year: i32, month: u8, day: u8) -> u16 {
    let clamped_month = month.clamp(1, 12);
    let max_day = days_in_month(year, clamped_month);
    let clamped_day = day.clamp(1, max_day);
    let mut total = 0u16;
    for m in 1..clamped_month {
        total += u16::from(days_in_month(year, m));
    }
    total + u16::from(clamped_day)
}

pub fn day_progress(hour: u8, minute: u8, second: u8) -> WidgetData {
    let elapsed =
        u32::from(hour.min(23)) * 3600 + u32::from(minute.min(59)) * 60 + u32::from(second.min(59));
    let pct = ((f64::from(elapsed) / 86_400.0) * 100.0).clamp(0.0, 100.0);
    let remaining_minutes = (86_400 - elapsed) / 60;
    WidgetData::rows(vec![Metric::with_percent(
        "Day Progress",
        format!("{pct:.0}%"),
        &format!(
            "{}h {:02}m left",
            remaining_minutes / 60,
            remaining_minutes % 60
        ),
        pct.round() as u8,
    )])
}

pub fn month_progress(year: i32, month: u8, day: u8) -> WidgetData {
    let total_days = days_in_month(year, month.clamp(1, 12));
    let clamped_day = day.clamp(1, total_days);
    let pct = ((f64::from(clamped_day) / f64::from(total_days)) * 100.0).clamp(0.0, 100.0);
    let left = total_days.saturating_sub(clamped_day);
    WidgetData::rows(vec![Metric::with_percent(
        "Month Progress",
        format!("{pct:.0}%"),
        &format!("Day {clamped_day}/{total_days} · {left}d left"),
        pct.round() as u8,
    )])
}

pub fn year_progress(year: i32, month: u8, day: u8) -> WidgetData {
    let total_days: u16 = if is_leap_year(year) { 366 } else { 365 };
    let doy = day_of_year(year, month, day);
    let pct = ((f64::from(doy) / f64::from(total_days)) * 100.0).clamp(0.0, 100.0);
    let left = total_days.saturating_sub(doy);
    WidgetData::rows(vec![Metric::with_percent(
        "Year Progress",
        format!("{pct:.0}%"),
        &format!("Day {doy}/{total_days} · {left}d left"),
        pct.round() as u8,
    )])
}

pub fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.1} GB", b / GB)
    } else if b >= MB {
        format!("{:.0} MB", b / MB)
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

pub fn format_rate(bytes_per_sec: f32) -> String {
    let rate = f64::from(bytes_per_sec.max(0.0));
    if rate >= 1_048_576.0 {
        format!("{:.1} MB/s", rate / 1_048_576.0)
    } else if rate >= 1024.0 {
        format!("{:.0} KB/s", rate / 1024.0)
    } else {
        format!("{:.0} B/s", rate)
    }
}

// --- Isolated Windows API helpers (not run on Windows during Pi builds) ---

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct QuickTogglesState {
    pub wifi: bool,
    pub bluetooth: bool,
    pub hotspot: bool,
    pub airplane: bool,
}

pub fn read_quick_toggles() -> QuickTogglesState {
    use windows::Devices::Radios::{Radio, RadioKind, RadioState};
    let read_hklm_dword = |subkey: windows::core::PCWSTR, name: windows::core::PCWSTR| {
        let mut value = 0u32;
        let mut size = std::mem::size_of::<u32>() as u32;
        let ok = unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                subkey,
                name,
                RRF_RT_REG_DWORD,
                None,
                Some((&mut value as *mut u32).cast()),
                Some(&mut size),
            )
            .is_ok()
        };
        ok.then_some(value)
    };
    let airplane = read_hklm_dword(
        w!("SYSTEM\\CurrentControlSet\\Control\\RadioManagement\\SystemRadioState"),
        w!(""),
    )
    .is_some_and(|v| v != 0);
    let radio_on = |kind| {
        Radio::GetRadiosAsync()
            .and_then(|radios| radios.get())
            .is_ok_and(|radios| {
                radios.into_iter().any(|radio| {
                    radio.Kind().is_ok_and(|k| k == kind)
                        && radio.State().is_ok_and(|s| s == RadioState::On)
                })
            })
    };
    let wifi = !airplane && radio_on(RadioKind::WiFi);
    let bluetooth = !airplane && radio_on(RadioKind::Bluetooth);
    let hotspot = !airplane
        && read_hklm_dword(
            w!("SYSTEM\\CurrentControlSet\\Services\\icssvc\\Settings"),
            w!("Enabled"),
        )
        .is_some_and(|v| v != 0);
    QuickTogglesState {
        wifi,
        bluetooth,
        hotspot,
        airplane,
    }
}

pub fn read_keyboard_lang_id() -> Option<u16> {
    let hkl = unsafe { GetKeyboardLayout(0) };
    let lang = (hkl.0 as usize & 0xFFFF) as u16;
    (lang != 0).then_some(lang)
}

pub fn read_keyboard_locks() -> KeyboardLocks {
    let toggled = |vk: u16| (unsafe { GetKeyState(i32::from(vk)) } & 1) != 0;
    KeyboardLocks {
        caps: toggled(VK_CAPITAL.0),
        num: toggled(VK_NUMLOCK.0),
        scroll: toggled(VK_SCROLL.0),
        lang_id: read_keyboard_lang_id(),
    }
}

pub fn read_light_theme() -> Option<bool> {
    let mut value = 0u32;
    let mut size = std::mem::size_of::<u32>() as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some((&mut value as *mut u32).cast()),
            Some(&mut size),
        )
    };
    status.is_ok().then_some(value != 0)
}

pub fn read_do_not_disturb() -> Option<bool> {
    let state = unsafe { SHQueryUserNotificationState() }.ok()?;
    Some(
        matches!(
            state,
            QUNS_BUSY | QUNS_QUIET_TIME | QUNS_PRESENTATION_MODE | QUNS_RUNNING_D3D_FULL_SCREEN
        ) && state != QUNS_ACCEPTS_NOTIFICATIONS,
    )
}

pub fn read_temperature_celsius() -> Option<f64> {
    let query = CounterQuery::open(w!("\\Thermal Zone Information(*)\\Temperature"))?;
    let samples = query.sample()?;
    samples
        .into_iter()
        .map(|(_, kelvin)| kelvin)
        .filter(|kelvin| kelvin.is_finite() && *kelvin > 200.0 && *kelvin < 450.0)
        .reduce(f64::max)
        .map(|kelvin| kelvin - 273.15)
}

pub fn read_brightness_percent() -> Option<u8> {
    // Monitor DDC/CI and WMI brightness require Win32 features not enabled in Cargo.toml.
    // Returns None so the widget reports "No data" or uses ai-usage.json rather than fake values.
    None
}

pub fn write_light_theme(light: bool) -> bool {
    use windows::Win32::System::Registry::{
        KEY_SET_VALUE, REG_DWORD, REG_OPTION_NON_VOLATILE, RegCloseKey, RegCreateKeyExW,
        RegSetValueExW,
    };
    let value: u32 = u32::from(light);
    let bytes = value.to_ne_bytes();
    unsafe {
        let mut key = Default::default();
        if RegCreateKeyExW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            None,
            None,
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            None,
            &mut key,
            None,
        )
        .is_err()
        {
            return false;
        }
        let apps = RegSetValueExW(key, w!("AppsUseLightTheme"), None, REG_DWORD, Some(&bytes));
        let sys = RegSetValueExW(
            key,
            w!("SystemUsesLightTheme"),
            None,
            REG_DWORD,
            Some(&bytes),
        );
        let _ = RegCloseKey(key);
        apps.is_ok() && sys.is_ok()
    }
}

pub fn broadcast_theme_change() {
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        HWND_BROADCAST, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_SETTINGCHANGE,
    };
    let param = crate::wide("ImmersiveColorSet");
    unsafe {
        let _ = SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            WPARAM(0),
            LPARAM(param.as_ptr() as isize),
            SMTO_ABORTIFHUNG,
            1_000,
            None,
        );
    }
}

fn send_win_chord(key_code: Option<u8>) {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, SendInput, VIRTUAL_KEY,
        VK_LWIN,
    };

    let key = |vk: VIRTUAL_KEY, up: bool| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                dwFlags: if up {
                    KEYEVENTF_KEYUP
                } else {
                    Default::default()
                },
                ..Default::default()
            },
        },
    };
    if let Some(code) = key_code {
        let vk = VIRTUAL_KEY(u16::from(code));
        let inputs = [
            key(VK_LWIN, false),
            key(vk, false),
            key(vk, true),
            key(VK_LWIN, true),
        ];
        unsafe {
            let _ = SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
        }
    } else {
        let inputs = [key(VK_LWIN, false), key(VK_LWIN, true)];
        unsafe {
            let _ = SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
        }
    }
}

/// Opens or toggles the native Windows Start menu (`Win`).
pub fn open_windows_start() {
    send_win_chord(None);
}

/// Opens the native Windows Quick Link / Power User menu (`Win+X`).
pub fn open_windows_quick_menu() {
    send_win_chord(Some(b'X'));
}

pub fn toggle_show_desktop() {
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
    use windows::Win32::UI::Shell::{IShellDispatch4, Shell};

    let toggled = unsafe {
        CoCreateInstance::<_, IShellDispatch4>(&Shell, None, CLSCTX_INPROC_SERVER)
            .and_then(|shell| shell.ToggleDesktop())
            .is_ok()
    };
    if !toggled {
        send_win_chord(Some(b'D'));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::resource_data::Sample;
    use std::collections::VecDeque;

    #[test]
    fn shared_battery_data_handles_present_and_absent_battery() {
        let charging = battery_data(Battery {
            level: Some(82),
            charging: true,
            plugged: true,
        });
        assert_eq!(charging.rows[0].value, "82%");
        assert_eq!(charging.rows[0].detail, "Charging");
        assert_eq!(charging.rows[0].percent, Some(82));

        let desktop = battery_data(Battery {
            level: None,
            charging: false,
            plugged: true,
        });
        assert_eq!(desktop.rows[0].value, "No data");
        assert_eq!(desktop.rows[0].detail, "No battery");
    }

    #[test]
    fn progress_calculations_cover_boundaries_and_leap_years() {
        let midnight = day_progress(0, 0, 0);
        assert_eq!(midnight.rows[0].value, "0%");
        assert_eq!(midnight.rows[0].percent, Some(0));

        let noon = day_progress(12, 0, 0);
        assert_eq!(noon.rows[0].value, "50%");
        assert_eq!(noon.rows[0].percent, Some(50));

        let feb_leap = month_progress(2024, 2, 29);
        assert_eq!(feb_leap.rows[0].value, "100%");
        assert!(feb_leap.rows[0].detail.contains("29/29"));

        let feb_common = month_progress(2025, 2, 14);
        assert_eq!(feb_common.rows[0].value, "50%");
        assert!(feb_common.rows[0].detail.contains("14/28"));

        let leap_end = year_progress(2024, 12, 31);
        assert_eq!(leap_end.rows[0].value, "100%");
        assert!(leap_end.rows[0].detail.contains("366/366"));

        let common_start = year_progress(2025, 1, 1);
        assert!(common_start.rows[0].detail.contains("1/365"));
    }

    #[test]
    fn resource_and_system_formatters_handle_populated_and_empty_states() {
        assert_eq!(top_cpu_data(&[]).rows[0].value, "No data");
        assert_eq!(top_ram_data(&[]).rows[0].value, "No data");

        let procs = vec![
            Process {
                name: "rust-analyzer".into(),
                cpu: Some(42.5),
                ram: Some(2 * 1024 * 1024 * 1024),
            },
            Process {
                name: "chrome".into(),
                cpu: Some(12.0),
                ram: Some(512 * 1024 * 1024),
            },
        ];
        assert_eq!(top_cpu_data(&procs).rows[0].label, "rust-analyzer");
        assert_eq!(top_cpu_data(&procs).rows[0].value, "42.5%");
        assert_eq!(top_ram_data(&procs).rows[0].value, "2.0 GB");

        let mut reading = Reading {
            logical_processors: 8,
            frequency_mhz: Some(3600),
            memory: Some((16 * 1024 * 1024 * 1024, 8 * 1024 * 1024 * 1024)),
            history: VecDeque::from([Sample {
                cpu: Some(33.0),
                ram: Some(50.0),
                download: Some(2_097_152.0),
                upload: Some(512_000.0),
                ..Default::default()
            }]),
            ..Default::default()
        };
        let cpu = cpu_data(&reading);
        assert_eq!(cpu.rows[0].value, "33%");
        assert_eq!(cpu.series, Some(vec![33.0]));
        assert_eq!(ram_data(&reading).rows[0].value, "50%");
        assert_eq!(ram_data(&reading).rows[0].detail, "8.0 GB / 16.0 GB");
        assert_eq!(network_data(&reading).rows[0].value, "2.0 MB/s");

        reading.history.clear();
        assert_eq!(cpu_data(&reading).rows[0].value, "No data");
        assert_eq!(ram_data(&reading).rows[0].value, "No data");
        assert_eq!(network_data(&reading).rows[0].value, "No data");
    }

    #[test]
    fn language_temperature_toggles_and_keyboard_format_cleanly() {
        assert_eq!(language_data(Some(0x0409)).rows[0].value, "EN");
        assert_eq!(language_data(None).rows[0].value, "No data");
        assert_eq!(temperature_data(Some(64.2)).rows[0].value, "64°C");
        assert_eq!(temperature_data(None).rows[0].value, "No data");
        assert_eq!(theme_toggle_data(Some(false)).rows[0].value, "Dark");
        assert_eq!(do_not_disturb_data(Some(true)).rows[0].value, "On");
        assert_eq!(
            quick_toggles_data(Some(true), Some(false)).rows[0].value,
            "Light"
        );
        let kb = keyboard_data(KeyboardLocks {
            caps: true,
            num: true,
            scroll: false,
            lang_id: Some(0x0411),
        });
        assert_eq!(kb.rows[0].value, "JA");
        assert_eq!(kb.rows[1].value, "On");
    }
}
