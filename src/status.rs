use crate::net;
use serde::Deserialize;
use windows::Win32::Foundation::SYSTEMTIME;
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::System::SystemInformation::GetLocalTime;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Battery {
    pub level: Option<u8>,
    pub charging: bool,
    pub plugged: bool,
}

impl Battery {
    pub fn read() -> Self {
        let mut info = SYSTEM_POWER_STATUS::default();
        let available = unsafe { GetSystemPowerStatus(&mut info).is_ok() };
        Self::from_windows(info, available)
    }

    fn from_windows(info: SYSTEM_POWER_STATUS, available: bool) -> Self {
        Self {
            level: (available && info.BatteryLifePercent <= 100 && info.BatteryFlag & 128 == 0)
                .then_some(info.BatteryLifePercent),
            charging: available && info.BatteryFlag != 255 && info.BatteryFlag & 8 != 0,
            plugged: available && info.ACLineStatus == 1,
        }
    }

    pub fn description(self) -> &'static str {
        if self.level.is_none() {
            "No battery"
        } else if self.charging {
            "Charging"
        } else if self.plugged {
            "Plugged in"
        } else {
            "On battery"
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn power_status_preserves_charge_level_and_detects_no_battery() {
        let info = SYSTEM_POWER_STATUS {
            ACLineStatus: 1,
            BatteryFlag: 8,
            BatteryLifePercent: 78,
            ..Default::default()
        };
        let reading = Battery::from_windows(info, true);
        assert_eq!(reading.level, Some(78));
        assert!(reading.charging && reading.plugged);
        assert_eq!(reading.description(), "Charging");

        let plugged = Battery::from_windows(
            SYSTEM_POWER_STATUS {
                ACLineStatus: 1,
                BatteryFlag: 1,
                BatteryLifePercent: 100,
                ..Default::default()
            },
            true,
        );
        assert_eq!(plugged.level, Some(100));
        assert_eq!(plugged.description(), "Plugged in");

        let discharging = Battery::from_windows(
            SYSTEM_POWER_STATUS {
                ACLineStatus: 0,
                BatteryFlag: 2,
                BatteryLifePercent: 0,
                ..Default::default()
            },
            true,
        );
        assert_eq!(discharging.level, Some(0));
        assert_eq!(discharging.description(), "On battery");

        let unavailable = Battery::from_windows(info, false);
        assert_eq!(unavailable.level, None);
        assert!(!unavailable.charging && !unavailable.plugged);
        assert_eq!(unavailable.description(), "No battery");

        let invalid_percent = Battery::from_windows(
            SYSTEM_POWER_STATUS {
                BatteryFlag: 255,
                BatteryLifePercent: 101,
                ..info
            },
            true,
        );
        assert_eq!(invalid_percent.level, None);
        assert!(!invalid_percent.charging);

        let info = SYSTEM_POWER_STATUS {
            BatteryFlag: 128,
            BatteryLifePercent: 255,
            ..info
        };
        assert_eq!(
            Battery::from_windows(info, true).description(),
            "No battery"
        );
    }

    #[test]
    fn reading_formats_12_hour_clock_and_clamps_calendar_indices() {
        let battery = Battery {
            level: Some(80),
            charging: false,
            plugged: false,
        };
        let midnight = Reading::from_local_time(
            SYSTEMTIME {
                wMonth: 1,
                wDay: 5,
                wDayOfWeek: 0,
                wHour: 0,
                wMinute: 7,
                ..Default::default()
            },
            battery,
            0.0,
            "12°C",
            Some("Clear"),
        );
        assert_eq!(midnight.weekday, "Sunday");
        assert_eq!(midnight.date, "Jan 5");
        assert_eq!(midnight.time, "12:07");
        assert_eq!(midnight.meridiem, "AM");

        let afternoon = Reading::from_local_time(
            SYSTEMTIME {
                wMonth: 12,
                wDay: 31,
                wDayOfWeek: 6,
                wHour: 15,
                wMinute: 45,
                ..Default::default()
            },
            battery,
            0.0,
            "",
            None,
        );
        assert_eq!(afternoon.weekday, "Saturday");
        assert_eq!(afternoon.date, "Dec 31");
        assert_eq!(afternoon.time, "3:45");
        assert_eq!(afternoon.meridiem, "PM");

        let out_of_bounds = Reading::from_local_time(
            SYSTEMTIME {
                wMonth: 99,
                wDay: 1,
                wDayOfWeek: 99,
                wHour: 12,
                wMinute: 0,
                ..Default::default()
            },
            battery,
            0.0,
            "",
            None,
        );
        assert_eq!(out_of_bounds.weekday, "Saturday");
        assert_eq!(out_of_bounds.date, "Dec 1");
        assert_eq!(out_of_bounds.time, "12:00");
        assert_eq!(out_of_bounds.meridiem, "PM");
    }

    #[test]
    fn weather_codes_and_temperatures_format_as_expected() {
        assert_eq!(weather_condition(0), "Clear");
        assert_eq!(weather_condition(2), "Cloudy");
        assert_eq!(weather_condition(48), "Fog");
        assert_eq!(weather_condition(61), "Rain");
        assert_eq!(weather_condition(82), "Rain");
        assert_eq!(weather_condition(73), "Snow");
        assert_eq!(weather_condition(99), "Storm");
        assert_eq!(weather_condition(u8::MAX), "Weather");

        let sample = format_weather(
            "Kathmandu".into(),
            Conditions {
                temperature_2m: 18.6,
                weather_code: 0,
            },
        );
        assert_eq!(sample.display, "19°C");
        assert_eq!(sample.place, "Kathmandu");
        assert_eq!(sample.condition, "Clear");
    }
}

pub const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

pub struct Reading<'a> {
    pub battery: Battery,
    pub wave: f32,
    pub weekday: &'static str,
    pub date: String,
    pub time: String,
    pub meridiem: &'static str,
    pub weather: &'a str,
    pub condition: Option<&'a str>,
}

impl<'a> Reading<'a> {
    pub fn new(battery: Battery, wave: f32, weather: &'a str, condition: Option<&'a str>) -> Self {
        Self::from_local_time(unsafe { GetLocalTime() }, battery, wave, weather, condition)
    }

    fn from_local_time(
        time: SYSTEMTIME,
        battery: Battery,
        wave: f32,
        weather: &'a str,
        condition: Option<&'a str>,
    ) -> Self {
        let weekdays = [
            "Sunday",
            "Monday",
            "Tuesday",
            "Wednesday",
            "Thursday",
            "Friday",
            "Saturday",
        ];
        Self {
            battery,
            wave,
            weekday: weekdays[usize::from(time.wDayOfWeek.min(6))],
            date: format!(
                "{} {}",
                MONTHS[usize::from(time.wMonth.saturating_sub(1).min(11))],
                time.wDay
            ),
            time: format!("{}:{:02}", (time.wHour + 11) % 12 + 1, time.wMinute),
            meridiem: if time.wHour < 12 { "AM" } else { "PM" },
            weather,
            condition,
        }
    }
}

#[derive(Deserialize)]
struct Places {
    #[serde(default)]
    results: Vec<Place>,
}
#[derive(Deserialize)]
struct Place {
    name: String,
    latitude: f64,
    longitude: f64,
}
#[derive(Deserialize)]
struct Forecast {
    current: Conditions,
}
#[derive(Deserialize)]
struct Conditions {
    temperature_2m: f64,
    weather_code: u8,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Weather {
    pub display: String,
    pub place: String,
    pub condition: &'static str,
}

pub fn weather(city: &str) -> Result<Weather, String> {
    let url = format!(
        "https://geocoding-api.open-meteo.com/v1/search?name={}&count=1",
        net::query(city)
    );
    let places: Places =
        serde_json::from_slice(&net::get(&url)?).map_err(|_| "Location lookup failed.")?;
    let place = places.results.into_iter().next().ok_or("City not found.")?;
    let url = format!(
        "https://api.open-meteo.com/v1/forecast?latitude={}&longitude={}&current=temperature_2m,weather_code",
        place.latitude, place.longitude
    );
    let forecast: Forecast =
        serde_json::from_slice(&net::get(&url)?).map_err(|_| "Weather is unavailable.")?;
    Ok(format_weather(place.name, forecast.current))
}

pub(crate) fn weather_condition(weather_code: u8) -> &'static str {
    match weather_code {
        0 => "Clear",
        1..=3 => "Cloudy",
        45 | 48 => "Fog",
        51..=67 | 80..=82 => "Rain",
        71..=77 | 85 | 86 => "Snow",
        95..=99 => "Storm",
        _ => "Weather",
    }
}

fn format_weather(place: String, conditions: Conditions) -> Weather {
    Weather {
        display: format!("{:.0}°C", conditions.temperature_2m),
        place,
        condition: weather_condition(conditions.weather_code),
    }
}
