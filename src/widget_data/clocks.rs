use crate::{
    ai_usage::Metric,
    status::Weather,
    widget_data::{
        WidgetData,
        system::{day_of_year, days_in_month, is_leap_year},
    },
};

const WEEKDAYS: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DateTimeParts {
    pub year: i32,
    pub month: u8,
    pub day: u8,
    /// 0 = Sunday .. 6 = Saturday
    pub weekday: u8,
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
}

impl DateTimeParts {
    pub fn from_systemtime(time: windows::Win32::Foundation::SYSTEMTIME) -> Self {
        Self {
            year: i32::from(time.wYear),
            month: time.wMonth.clamp(1, 12) as u8,
            day: time.wDay.clamp(1, 31) as u8,
            weekday: time.wDayOfWeek.min(6) as u8,
            hour: time.wHour.min(23) as u8,
            minute: time.wMinute.min(59) as u8,
            second: time.wSecond.min(59) as u8,
        }
    }

    pub fn weekday_name(self) -> &'static str {
        WEEKDAYS[usize::from(self.weekday.min(6))]
    }

    pub fn month_name(self) -> &'static str {
        MONTHS[usize::from(self.month.saturating_sub(1).min(11))]
    }
}

/// Applies a fixed UTC offset in minutes (e.g., `+345` for Nepal UTC+05:45, `-300` for EST),
/// accurately rolling over hours, days, weekdays, months, and leap years.
pub fn apply_utc_offset(utc: DateTimeParts, offset_minutes: i16) -> DateTimeParts {
    let total_minutes = i32::from(utc.hour.min(23)) * 60
        + i32::from(utc.minute.min(59))
        + i32::from(offset_minutes);
    let day_shift = total_minutes.div_euclid(1440);
    let minute_of_day = total_minutes.rem_euclid(1440);
    let hour = (minute_of_day / 60) as u8;
    let minute = (minute_of_day % 60) as u8;

    let (year, month, day) = shift_date(utc.year, utc.month, utc.day, day_shift);
    let weekday = (i32::from(utc.weekday.min(6)) + day_shift).rem_euclid(7) as u8;

    DateTimeParts {
        year,
        month,
        day,
        weekday,
        hour,
        minute,
        second: utc.second.min(59),
    }
}

fn shift_date(mut year: i32, mut month: u8, mut day: u8, mut delta_days: i32) -> (i32, u8, u8) {
    month = month.clamp(1, 12);
    day = day.clamp(1, days_in_month(year, month));
    while delta_days > 0 {
        let dim = days_in_month(year, month);
        if day < dim {
            day += 1;
        } else if month < 12 {
            month += 1;
            day = 1;
        } else {
            year += 1;
            month = 1;
            day = 1;
        }
        delta_days -= 1;
    }
    while delta_days < 0 {
        if day > 1 {
            day -= 1;
        } else if month > 1 {
            month -= 1;
            day = days_in_month(year, month);
        } else {
            year -= 1;
            month = 12;
            day = 31;
        }
        delta_days += 1;
    }
    (year, month, day)
}

/// Computes the Sunday–Saturday 7-day strip around `date`, handling month and leap-year boundaries.
pub fn week_layout(date: DateTimeParts) -> [u8; 7] {
    let start_offset = -i32::from(date.weekday.min(6));
    std::array::from_fn(|index| {
        let (_, _, day) = shift_date(date.year, date.month, date.day, start_offset + index as i32);
        day
    })
}

/// Computes the ISO-8601 week number (1..=53) for a given calendar date.
pub fn iso_week_number(year: i32, month: u8, day: u8, weekday_sun0: u8) -> u8 {
    let iso_weekday = if weekday_sun0 == 0 {
        7i32
    } else {
        i32::from(weekday_sun0.min(6))
    };
    let doy = i32::from(day_of_year(year, month, day));
    let week = (doy - iso_weekday + 10) / 7;
    if week < 1 {
        let prev_days = if is_leap_year(year - 1) { 366 } else { 365 };
        // Previous year's Dec 31 weekday:
        let shift = -doy;
        let dec31_wd = (i32::from(weekday_sun0.min(6)) + shift).rem_euclid(7) as u8;
        let dec31_iso = if dec31_wd == 0 {
            7
        } else {
            i32::from(dec31_wd)
        };
        ((prev_days - dec31_iso + 10) / 7).clamp(1, 53) as u8
    } else if week > 52 {
        let total = if is_leap_year(year) { 366 } else { 365 };
        if total - doy < 4 - iso_weekday { 1 } else { 53 }
    } else {
        week as u8
    }
}

pub fn format_utc_offset(offset_minutes: i16) -> String {
    let sign = if offset_minutes >= 0 { '+' } else { '-' };
    let abs = i32::from(offset_minutes).abs();
    let hours = abs / 60;
    let mins = abs % 60;
    if mins == 0 {
        format!("UTC{sign}{hours}")
    } else {
        format!("UTC{sign}{hours}:{mins:02}")
    }
}

pub fn digital_clock_data(label: &str, now: DateTimeParts) -> WidgetData {
    WidgetData::rows(vec![Metric::new(
        label,
        format!("{:02}:{:02}", now.hour.min(23), now.minute.min(59)),
        &format!("{} {} {}", now.weekday_name(), now.month_name(), now.day),
    )])
}

pub fn segment_clock_data(now: DateTimeParts) -> WidgetData {
    WidgetData::rows(vec![Metric::new(
        "Segment Clock",
        format!(
            "{:02}:{:02}:{:02}",
            now.hour.min(23),
            now.minute.min(59),
            now.second.min(59)
        ),
        now.weekday_name(),
    )])
}

pub fn world_clocks_data(utc: DateTimeParts, zones: &[(&str, i16)]) -> WidgetData {
    if zones.is_empty() {
        return WidgetData::no_data("World Clocks", "No time zones");
    }
    let rows = zones
        .iter()
        .take(3)
        .map(|&(name, offset)| {
            let local = apply_utc_offset(utc, offset);
            Metric::new(
                name,
                format!("{:02}:{:02}", local.hour, local.minute),
                &format_utc_offset(offset),
            )
        })
        .collect();
    WidgetData::rows(rows)
}

pub fn world_time_data(utc: DateTimeParts, label: &str, offset_minutes: i16) -> WidgetData {
    let local = apply_utc_offset(utc, offset_minutes);
    WidgetData::rows(vec![Metric::new(
        label,
        format!("{:02}:{:02}", local.hour, local.minute),
        &format!(
            "{} · {}",
            local.weekday_name(),
            format_utc_offset(offset_minutes)
        ),
    )])
}

pub fn seven_days_data(date: DateTimeParts) -> WidgetData {
    let strip = week_layout(date);
    let formatted = strip
        .iter()
        .map(u8::to_string)
        .collect::<Vec<_>>()
        .join(" ");
    WidgetData::rows(vec![Metric::new(
        "7 Days",
        formatted,
        &format!("{} {}", date.month_name(), date.year),
    )])
}

pub fn today_data(date: DateTimeParts) -> WidgetData {
    WidgetData::rows(vec![Metric::new(
        "Today",
        format!("{} {}", date.month_name(), date.day),
        &format!(
            "{} · {:02}:{:02}",
            date.weekday_name(),
            date.hour.min(23),
            date.minute.min(59)
        ),
    )])
}

pub fn date_data(date: DateTimeParts) -> WidgetData {
    WidgetData::rows(vec![Metric::new(
        "Date",
        format!("{} {}, {}", date.month_name(), date.day, date.year),
        date.weekday_name(),
    )])
}

pub fn day_number_data(date: DateTimeParts) -> WidgetData {
    let doy = day_of_year(date.year, date.month, date.day);
    let total = if is_leap_year(date.year) { 366 } else { 365 };
    let week = iso_week_number(date.year, date.month, date.day, date.weekday);
    WidgetData::rows(vec![Metric::new(
        "Day Number",
        format!("Day {doy}"),
        &format!("of {total} · W{week:02}"),
    )])
}

pub fn clock_and_weather_data(now: DateTimeParts, weather: Option<&Weather>) -> WidgetData {
    let mut rows = vec![Metric::new(
        "Time",
        format!("{:02}:{:02}", now.hour.min(23), now.minute.min(59)),
        now.weekday_name(),
    )];
    match weather {
        Some(w) => rows.push(Metric::new(
            "Weather",
            w.display.clone(),
            &format!("{} · {}", w.place, w.condition),
        )),
        None => rows.push(Metric::new(
            "Weather",
            "No data".into(),
            "Set city in Settings",
        )),
    }
    WidgetData::rows(rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utc_offset_handles_nepal_half_hour_and_year_boundaries() {
        // 2024-02-28 21:30 UTC (Wednesday = 3) + 05:45 (Kathmandu) -> 2024-02-29 03:15 (Thursday = 4)
        let utc = DateTimeParts {
            year: 2024,
            month: 2,
            day: 28,
            weekday: 3,
            hour: 21,
            minute: 30,
            second: 0,
        };
        let ktm = apply_utc_offset(utc, 345);
        assert_eq!((ktm.year, ktm.month, ktm.day), (2024, 2, 29));
        assert_eq!((ktm.hour, ktm.minute, ktm.weekday), (3, 15, 4));

        // 2026-01-01 02:00 UTC (Thursday = 4) - 05:00 (New York) -> 2025-12-31 21:00 (Wednesday = 3)
        let new_year_utc = DateTimeParts {
            year: 2026,
            month: 1,
            day: 1,
            weekday: 4,
            hour: 2,
            minute: 0,
            second: 0,
        };
        let nyc = apply_utc_offset(new_year_utc, -300);
        assert_eq!((nyc.year, nyc.month, nyc.day), (2025, 12, 31));
        assert_eq!((nyc.hour, nyc.minute, nyc.weekday), (21, 0, 3));
    }

    #[test]
    fn week_layout_crosses_leap_february_and_year_end() {
        let march_first_2024 = DateTimeParts {
            year: 2024,
            month: 3,
            day: 1,
            weekday: 5, // Friday
            hour: 9,
            minute: 0,
            second: 0,
        };
        assert_eq!(week_layout(march_first_2024), [25, 26, 27, 28, 29, 1, 2]);

        let jan_first_2026 = DateTimeParts {
            year: 2026,
            month: 1,
            day: 1,
            weekday: 4, // Thursday
            hour: 9,
            minute: 0,
            second: 0,
        };
        assert_eq!(week_layout(jan_first_2026), [28, 29, 30, 31, 1, 2, 3]);
    }

    #[test]
    fn day_number_iso_week_world_time_and_clock_weather_format_cleanly() {
        let date = DateTimeParts {
            year: 2026,
            month: 1,
            day: 1,
            weekday: 4,
            hour: 8,
            minute: 5,
            second: 9,
        };
        let dn = day_number_data(date);
        assert_eq!(dn.rows[0].value, "Day 1");
        assert_eq!(dn.rows[0].detail, "of 365 · W01");

        assert_eq!(date_data(date).rows[0].value, "January 1, 2026");
        assert_eq!(segment_clock_data(date).rows[0].value, "08:05:09");
        assert_eq!(today_data(date).rows[0].value, "January 1");

        let wt = world_time_data(date, "Tokyo", 540);
        assert_eq!(wt.rows[0].value, "17:05");
        assert!(wt.rows[0].detail.contains("UTC+9"));

        let wc = world_clocks_data(date, &[("KTM", 345), ("LON", 0), ("TYO", 540)]);
        assert_eq!(wc.rows.len(), 3);
        assert_eq!(wc.rows[0].value, "13:50");
        assert_eq!(world_clocks_data(date, &[]).rows[0].value, "No data");

        let cw_none = clock_and_weather_data(date, None);
        assert_eq!(cw_none.rows[1].value, "No data");
        let w = Weather {
            display: "18°C".into(),
            place: "Kathmandu".into(),
            condition: "Clear",
        };
        let cw_some = clock_and_weather_data(date, Some(&w));
        assert_eq!(cw_some.rows[1].value, "18°C");
    }
}
