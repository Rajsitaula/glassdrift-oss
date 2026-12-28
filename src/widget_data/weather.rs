use crate::{
    ai_usage::Metric,
    net,
    status::weather_condition,
    widget_data::{DataResult, WidgetData, local_override, parse_json_response},
    widgets::Widget,
};
use serde::Deserialize;

#[derive(Clone, Debug, PartialEq)]
pub struct ForecastData {
    pub place: String,
    pub temperature_c: Option<f64>,
    pub feels_like_c: Option<f64>,
    pub humidity_percent: Option<u8>,
    pub wind_kmh: Option<f64>,
    pub pressure_hpa: Option<f64>,
    pub weather_code: Option<u8>,
    pub precip_probability: Option<u8>,
    pub hourly_temps: Vec<f64>,
    pub hourly_labels: Vec<String>,
    pub daily_highs: Vec<f64>,
    pub daily_lows: Vec<f64>,
    pub daily_codes: Vec<u8>,
    pub sunrise: Option<String>,
    pub sunset: Option<String>,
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

fn iso_hhmm(raw: &str) -> Option<String> {
    let (_, time) = raw.split_once('T')?;
    let mut parts = time.split(':');
    let hour = parts.next()?.parse::<u8>().ok()?;
    let minute = parts.next()?.parse::<u8>().ok()?;
    (hour < 24 && minute < 60).then(|| format!("{hour:02}:{minute:02}"))
}

pub fn parse_open_meteo_response(
    place: &str,
    status: u32,
    bytes: &[u8],
) -> Result<ForecastData, String> {
    let data = parse_json_response(status, bytes)?;
    let current = &data["current"];
    let hourly = &data["hourly"];
    let daily = &data["daily"];

    let temperature_c = current["temperature_2m"].as_f64().filter(|v| v.is_finite());
    let feels_like_c = current["apparent_temperature"]
        .as_f64()
        .filter(|v| v.is_finite());
    let humidity_percent = current["relative_humidity_2m"]
        .as_f64()
        .filter(|v| v.is_finite())
        .map(|v| v.clamp(0.0, 100.0).round() as u8);
    let wind_kmh = current["wind_speed_10m"].as_f64().filter(|v| v.is_finite());
    let pressure_hpa = current["surface_pressure"]
        .as_f64()
        .filter(|v| v.is_finite());
    let weather_code = current["weather_code"]
        .as_u64()
        .and_then(|v| u8::try_from(v).ok());

    let hourly_temps: Vec<f64> = hourly["temperature_2m"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .take(12)
                .filter_map(|v| v.as_f64().filter(|n| n.is_finite()))
                .collect()
        })
        .unwrap_or_default();
    let hourly_labels: Vec<String> = hourly["time"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .take(12)
                .filter_map(|v| v.as_str().and_then(iso_hhmm))
                .collect()
        })
        .unwrap_or_default();
    let precip_probability = current["precipitation_probability"]
        .as_f64()
        .or_else(|| {
            hourly["precipitation_probability"]
                .as_array()
                .and_then(|a| a.first())
                .and_then(|v| v.as_f64())
        })
        .filter(|v| v.is_finite())
        .map(|v| v.clamp(0.0, 100.0).round() as u8);

    let daily_highs: Vec<f64> = daily["temperature_2m_max"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .take(5)
                .filter_map(|v| v.as_f64().filter(|n| n.is_finite()))
                .collect()
        })
        .unwrap_or_default();
    let daily_lows: Vec<f64> = daily["temperature_2m_min"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .take(5)
                .filter_map(|v| v.as_f64().filter(|n| n.is_finite()))
                .collect()
        })
        .unwrap_or_default();
    let daily_codes: Vec<u8> = daily["weather_code"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .take(5)
                .filter_map(|v| v.as_u64().and_then(|n| u8::try_from(n).ok()))
                .collect()
        })
        .unwrap_or_default();

    let sunrise = daily["sunrise"]
        .as_array()
        .and_then(|a| a.first())
        .and_then(|v| v.as_str())
        .and_then(iso_hhmm);
    let sunset = daily["sunset"]
        .as_array()
        .and_then(|a| a.first())
        .and_then(|v| v.as_str())
        .and_then(iso_hhmm);

    Ok(ForecastData {
        place: place.into(),
        temperature_c,
        feels_like_c,
        humidity_percent,
        wind_kmh,
        pressure_hpa,
        weather_code,
        precip_probability,
        hourly_temps,
        hourly_labels,
        daily_highs,
        daily_lows,
        daily_codes,
        sunrise,
        sunset,
    })
}

impl ForecastData {
    pub fn to_widget_data(&self, widget: Widget) -> WidgetData {
        match widget {
            Widget::DockWeather => match self.temperature_c {
                Some(temp) => {
                    let cond = self
                        .weather_code
                        .map(weather_condition)
                        .unwrap_or("Weather");
                    WidgetData::rows(vec![Metric::new(
                        "Weather",
                        format!("{temp:.0}°C"),
                        &format!("{} · {cond}", self.place),
                    )])
                }
                None => WidgetData::no_data("Weather", "No weather reading"),
            },
            Widget::WeatherDetails => {
                let mut rows = Vec::new();
                if let Some(feels) = self.feels_like_c {
                    rows.push(Metric::new(
                        "Feels like",
                        format!("{feels:.0}°C"),
                        &self.place,
                    ));
                }
                if let Some(hum) = self.humidity_percent {
                    rows.push(Metric::with_percent(
                        "Humidity",
                        format!("{hum}%"),
                        "Relative",
                        hum,
                    ));
                }
                if let Some(wind) = self.wind_kmh {
                    let detail = self
                        .pressure_hpa
                        .map(|p| format!("{p:.0} hPa"))
                        .unwrap_or_else(|| "Wind".into());
                    rows.push(Metric::new("Wind", format!("{wind:.0} km/h"), &detail));
                }
                if rows.is_empty() {
                    WidgetData::no_data("Weather Details", "No detail metrics")
                } else {
                    WidgetData::rows(rows)
                }
            }
            Widget::TodayForecast => {
                let count = self.daily_highs.len().min(self.daily_lows.len());
                if count == 0 {
                    return WidgetData::no_data("Today & Forecast", "No daily forecast");
                }
                let labels = ["Today", "Tomorrow", "Day 3"];
                let rows = (0..count.min(3))
                    .map(|i| {
                        let cond = self
                            .daily_codes
                            .get(i)
                            .copied()
                            .map(weather_condition)
                            .unwrap_or("Forecast");
                        Metric::new(
                            labels[i],
                            format!("{:.0}° / {:.0}°", self.daily_highs[i], self.daily_lows[i]),
                            cond,
                        )
                    })
                    .collect();
                WidgetData::rows(rows)
            }
            Widget::WeatherStatus => match self.weather_code {
                Some(code) => {
                    let cond = weather_condition(code);
                    let detail = self
                        .precip_probability
                        .map(|p| format!("{p}% rain chance"))
                        .unwrap_or_else(|| self.place.clone());
                    WidgetData::rows(vec![Metric::new("Status", cond.into(), &detail)])
                }
                None => WidgetData::no_data("Weather Status", "No status"),
            },
            Widget::HourlyWeather => {
                if self.hourly_temps.is_empty() {
                    return WidgetData::no_data("Hourly", "No hourly forecast");
                }
                let high = self
                    .hourly_temps
                    .iter()
                    .copied()
                    .fold(f64::NEG_INFINITY, f64::max);
                let low = self
                    .hourly_temps
                    .iter()
                    .copied()
                    .fold(f64::INFINITY, f64::min);
                let start = self
                    .hourly_labels
                    .first()
                    .map_or("Next 12h", String::as_str);
                WidgetData::with_series(
                    vec![
                        Metric::new("Hourly", format!("{:.0}°C", self.hourly_temps[0]), start),
                        Metric::new("Range", format!("{low:.0}°–{high:.0}°"), "Next 12h"),
                    ],
                    self.hourly_temps.clone(),
                )
            }
            Widget::SunriseSunset => match (&self.sunrise, &self.sunset) {
                (Some(rise), Some(set)) => WidgetData::rows(vec![
                    Metric::new("Sunrise", rise.clone(), &self.place),
                    Metric::new("Sunset", set.clone(), &self.place),
                ]),
                _ => WidgetData::no_data("Sunrise & Sunset", "No sun times"),
            },
            _ => WidgetData::no_data("Weather", "Unsupported weather widget"),
        }
    }
}

pub fn fetch_forecast(city: &str) -> Result<ForecastData, String> {
    let trimmed = city.trim();
    if trimmed.is_empty() {
        return Err("Set a weather city in Settings.".into());
    }
    let geo_url = format!(
        "https://geocoding-api.open-meteo.com/v1/search?name={}&count=1",
        net::query(trimmed)
    );
    let places: Places =
        serde_json::from_slice(&net::get(&geo_url)?).map_err(|_| "Location lookup failed.")?;
    let place = places.results.into_iter().next().ok_or("City not found.")?;
    let url = format!(
        "https://api.open-meteo.com/v1/forecast?latitude={}&longitude={}&current=temperature_2m,apparent_temperature,relative_humidity_2m,wind_speed_10m,surface_pressure,weather_code,precipitation_probability&hourly=temperature_2m,weather_code,precipitation_probability&daily=temperature_2m_max,temperature_2m_min,weather_code,sunrise,sunset&timezone=auto&forecast_days=5",
        place.latitude, place.longitude
    );
    let (status, bytes) = net::get_response(&url, None)?;
    parse_open_meteo_response(&place.name, status, &bytes)
}

pub fn fetch_weather_widget(widget: Widget, city: &str) -> DataResult {
    if let Some(data) = local_override(widget) {
        return Ok(data);
    }
    if city.trim().is_empty() {
        return Ok(WidgetData::connect(
            widget.name(),
            "Set weather city in Calendar",
        ));
    }
    let forecast = fetch_forecast(city)?;
    Ok(forecast.to_widget_data(widget))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_FORECAST: &[u8] = br#"{
        "current": {
            "temperature_2m": 21.4,
            "apparent_temperature": 20.8,
            "relative_humidity_2m": 58,
            "wind_speed_10m": 12.3,
            "surface_pressure": 1014.2,
            "weather_code": 0,
            "precipitation_probability": 10
        },
        "hourly": {
            "time": ["2026-06-21T09:00", "2026-06-21T10:00", "2026-06-21T11:00"],
            "temperature_2m": [19.0, 21.0, 23.0],
            "weather_code": [0, 1, 2],
            "precipitation_probability": [5, 10, 15]
        },
        "daily": {
            "time": ["2026-06-21", "2026-06-22"],
            "temperature_2m_max": [25.0, 22.0],
            "temperature_2m_min": [14.0, 13.0],
            "weather_code": [0, 61],
            "sunrise": ["2026-06-21T05:14", "2026-06-22T05:14"],
            "sunset": ["2026-06-21T19:02", "2026-06-22T19:02"]
        }
    }"#;

    #[test]
    fn open_meteo_parser_feeds_all_six_weather_widgets() {
        let forecast = parse_open_meteo_response("Kathmandu", 200, SAMPLE_FORECAST).unwrap();

        let basic = forecast.to_widget_data(Widget::DockWeather);
        assert_eq!(basic.rows[0].value, "21°C");
        assert!(basic.rows[0].detail.contains("Clear"));

        let details = forecast.to_widget_data(Widget::WeatherDetails);
        assert_eq!(details.rows.len(), 3);
        assert_eq!(details.rows[1].value, "58%");
        assert_eq!(details.rows[2].detail, "1014 hPa");

        let today = forecast.to_widget_data(Widget::TodayForecast);
        assert_eq!(today.rows.len(), 2);
        assert_eq!(today.rows[0].value, "25° / 14°");
        assert_eq!(today.rows[1].detail, "Rain");

        let status = forecast.to_widget_data(Widget::WeatherStatus);
        assert_eq!(status.rows[0].value, "Clear");
        assert_eq!(status.rows[0].detail, "10% rain chance");

        let hourly = forecast.to_widget_data(Widget::HourlyWeather);
        assert_eq!(hourly.series, Some(vec![19.0, 21.0, 23.0]));
        assert_eq!(hourly.rows[0].detail, "09:00");

        let sun = forecast.to_widget_data(Widget::SunriseSunset);
        assert_eq!(sun.rows[0].value, "05:14");
        assert_eq!(sun.rows[1].value, "19:02");
    }

    #[test]
    fn weather_parser_handles_empty_and_error_responses() {
        let empty = parse_open_meteo_response("Kathmandu", 200, br#"{}"#).unwrap();
        for widget in [
            Widget::DockWeather,
            Widget::WeatherDetails,
            Widget::TodayForecast,
            Widget::WeatherStatus,
            Widget::HourlyWeather,
            Widget::SunriseSunset,
        ] {
            assert_eq!(empty.to_widget_data(widget).rows[0].value, "No data");
        }
        assert!(parse_open_meteo_response("Kathmandu", 503, b"unavailable").is_err());
        assert!(parse_open_meteo_response("Kathmandu", 200, b"{bad").is_err());
    }
}
