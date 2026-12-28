//! Made-up readings every widget starts with, replaced as soon as the system or
//! a connected account has something real.

use crate::{
    ai_usage::Metric,
    social::CALENDAR_WEEKS,
    widgets::{Widget, WidgetView},
};

fn row(label: &str, value: &str, detail: &str) -> Metric {
    Metric::new(label, value.into(), detail)
}

/// Whether there is nothing real to show.
fn empty(view: &WidgetView) -> bool {
    match &view.usage {
        None => true,
        // AI tools have no account to connect here, so "not set up" arrives as
        // an error. Elsewhere a failure from a set-up account stays on show.
        Some(Err(error)) => {
            crate::ai_usage::appearance(view.kind).is_some() || error.contains("Connect")
        }
        Some(Ok(rows)) => rows
            .first()
            .is_none_or(|first| matches!(first.value.as_str(), "No data" | "Connect" | "")),
    }
}

fn rows(view: &mut WidgetView, rows: Vec<Metric>) {
    view.usage = Some(Ok(rows));
}

fn wave(points: usize, rise: f64) -> Vec<f64> {
    (0..points)
        .map(|i| {
            let t = i as f64 / (points - 1) as f64;
            100.0 + rise * t + 3.0 * (t * 17.0).sin() + 1.6 * (t * 41.0).sin()
        })
        .collect()
}

fn profile(view: &mut WidgetView, value: &str, detail: &str) {
    if matches!(view.value.as_str(), "" | "Connect account") {
        view.value = value.into();
        view.detail = detail.into();
    }
}

fn revenue(view: &mut WidgetView, total: &str, rise: f64) {
    if empty(view) {
        rows(
            view,
            vec![row("Net revenue", total, "net revenue - 30 days")],
        );
        view.series = Some(wave(24, rise));
    }
}

fn revenue_chart(view: &mut WidgetView, total: &str, change: &str) {
    if empty(view) {
        rows(view, vec![row("Net revenue", total, change)]);
        view.series = Some(wave(24, 10.0));
    }
}

fn processes(view: &mut WidgetView, values: [&str; 3]) {
    if empty(view) {
        let names = ["Google Chrome", "Visual Studio Code", "Spotify"];
        rows(
            view,
            names
                .into_iter()
                .zip(values)
                .map(|(name, value)| row(name, value, ""))
                .collect(),
        );
    }
}

/// Sample limits: label, reading, when it resets and how full its bar is.
fn limits(view: &mut WidgetView, sample: &[(&str, &str, &str, Option<u8>)]) {
    if empty(view) {
        let sample = sample
            .iter()
            .map(|&(label, value, detail, percent)| match percent {
                Some(percent) => Metric::with_percent(label, value.into(), detail, percent),
                None => row(label, value, detail),
            })
            .collect();
        rows(view, sample);
    }
}

/// A metric with its change and a trend line.
fn trend(view: &mut WidgetView, value: &str, change: &str, detail: &str, rise: f64) {
    if empty(view) {
        rows(
            view,
            vec![row("Total", value, detail), row("Change", change, "")],
        );
        view.series = Some(wave(24, rise));
    }
}

fn calendar() -> std::sync::Arc<crate::social::Calendar> {
    std::sync::Arc::new(std::array::from_fn(|week| {
        std::array::from_fn(|day| {
            (week < CALENDAR_WEEKS)
                .then(|| (((week * 37 + day * 53) ^ (week * day * 11)) / 3 % 5) as u8)
        })
    }))
}

pub fn fill(view: &mut WidgetView) {
    use Widget::*;
    let weather = matches!(
        view.kind,
        DockWeather
            | WeatherDetails
            | TodayForecast
            | WeatherStatus
            | HourlyWeather
            | SunriseSunset
            | WeekStrip
            | Today
            | ClockAndWeather
    );
    let no_weather = weather && view.weather_display.is_empty();
    if no_weather {
        view.weather_display = "32\u{b0}".into();
        view.weather_place = "Sample city".into();
    }
    view.resources.cpu.get_or_insert(13);
    view.resources.gpu.get_or_insert(21);
    view.resources.memory.get_or_insert(65);
    view.battery.level.get_or_insert(72);
    view.brightness.get_or_insert(60);
    match view.kind {
        DockWeather if no_weather => {
            view.weather_condition = String::new();
            view.detail = "H 40\u{b0}  L 29\u{b0}".into();
        }
        WeatherDetails if no_weather => {
            view.weather_condition = "Clear night".into();
            rows(
                view,
                vec![
                    row("Wind", "15 km/h", ""),
                    row("Rain", "0 mm", ""),
                    row("H/L", "40\u{b0} / 29\u{b0}", ""),
                ],
            );
        }
        TodayForecast if no_weather => rows(
            view,
            vec![
                row("Today", "39\u{b0} / 29\u{b0}", "Clear"),
                row("Tomorrow", "38\u{b0} / 28\u{b0}", "Clear"),
                row("Day 3", "36\u{b0} / 29\u{b0}", "Clear"),
            ],
        ),
        WeatherStatus if no_weather => {
            view.weather_condition = "Partly cloudy".into();
            view.weather_display = "17\u{b0}".into();
        }
        HourlyWeather if empty(view) => {
            view.series = Some(vec![32.0, 32.0, 31.0, 31.0, 30.0, 30.0]);
        }
        SunriseSunset if empty(view) => rows(
            view,
            vec![row("Sunrise", "6:10 AM", ""), row("Sunset", "6:05 PM", "")],
        ),
        StockChart if empty(view) => {
            rows(view, vec![row("NVDA", "231.75", "+1.48%")]);
            view.series = Some(wave(28, 9.0));
        }
        StockWatchlist if empty(view) => rows(
            view,
            vec![
                row("AAPL", "329.30", "-1.12%"),
                row("MSFT", "515.88", "+0.58%"),
                row("GOOGL", "338.88", "-1.51%"),
            ],
        ),
        Crypto if empty(view) => {
            rows(view, vec![row("BTC/USDT", "80,852.40", "+2.41%")]);
            view.series = Some(wave(28, 5.0));
        }
        XFollowers => profile(view, "2.4K", "followers"),
        TikTok => profile(view, "8.9K", "@yourname"),
        YouTube => profile(view, "12.4K", "@yourchannel"),
        Instagram => profile(view, "21.7K", "@northwind.studio"),
        Facebook => profile(view, "3.1K", "@yourpage"),
        GitHubActivity | GitHubNotifications => profile(view, "7", "Unread - yourname"),
        GitHubOverview if view.social_summary.iter().all(Option::is_none) => {
            view.social_summary = [Some(7), Some(3), Some(248)];
        }
        GitHubContributions if view.calendar.is_none() => {
            view.calendar = Some(calendar());
            view.social_summary = [Some(6), Some(37), Some(23)];
        }
        Gmail if empty(view) => rows(view, vec![row("Gmail", "12", "Unread \u{b7} +4 today")]),
        LeetCodeStats if empty(view) => {
            rows(
                view,
                vec![row("Solved", "412", ""), row("Streak", "14", "")],
            );
            view.series = Some((0..42).map(|i| f64::from((i * 7 + i / 3) % 5)).collect());
        }
        Resend => trend(view, "1,248", "\u{25b2} 12%", "emails \u{b7} 7 days", 7.0),
        Linear => trend(view, "6", "", "assigned \u{b7} 2 in progress", 0.0),
        Supabase => trend(
            view,
            "41.8K",
            "\u{25b2} 7%",
            "API requests \u{b7} 24 hours",
            9.0,
        ),
        Plausible => trend(
            view,
            "8,214",
            "\u{25b2} 16%",
            "visitors \u{b7} 7 days",
            14.0,
        ),
        Dub => trend(view, "3,906", "\u{25b2} 9%", "clicks \u{b7} 7 days", 12.0),
        SearchConsole => trend(view, "834", "\u{25b2} 19%", "clicks", 8.0),
        Visitors | DataFastChart => trend(view, "4,049", "\u{25b2} 32%", "Visitors", 10.0),
        NowPlaying | NowPlayingCompact | NowPlayingMini | NowPlayingBar
            if view.value.is_empty() =>
        {
            view.value = "Golden Hour Drive".into();
            view.media_artist = "Nova Lane".into();
        }
        AudioOutput if view.audio_output_name.is_empty() => {
            view.audio_output_name = "Speakers".into();
            view.audio_output_vol = Some(62);
        }
        Storage if empty(view) => rows(
            view,
            vec![Metric::with_percent("Drive", "24 GB".into(), "free", 95)],
        ),
        NetRevenue if empty(view) => rows(
            view,
            vec![Metric::with_percent(
                "Total",
                "$8,551".into(),
                "of $15,000",
                57,
            )],
        ),
        Polar => revenue(view, "$1,407", 8.0),
        Stripe => revenue(view, "$5,336", 12.0),
        DodoPayments => revenue(view, "$3,630", 9.0),
        Shopify => revenue(view, "$17,491", 14.0),
        LemonSqueezy => revenue(view, "$2,970", 7.0),
        Paddle => revenue(view, "$8,807", 11.0),
        Gumroad => revenue(view, "$1,613", 6.0),
        PolarChart => revenue_chart(view, "$651", "+27%"),
        StripeChart => revenue_chart(view, "$2,980", "+31%"),
        DodoChart => revenue_chart(view, "$1,101", "+19%"),
        ShopifyChart => revenue_chart(view, "$4,610", "+18%"),
        LemonSqueezyChart => revenue_chart(view, "$812", "+27%"),
        PaddleChart => revenue_chart(view, "$2,272", "+12%"),
        GumroadChart => revenue_chart(view, "$453", "+36%"),
        AiLimits => limits(
            view,
            &[
                ("Claude", "41%", "2h 14m", Some(41)),
                ("ChatGPT", "34%", "2h 30m", Some(34)),
            ],
        ),
        ClaudeUsage => limits(view, &[("Session", "7%", "4h 55m", Some(7))]),
        ClaudePlanUsage => limits(
            view,
            &[
                ("Session", "7%", "4h 55m", Some(7)),
                ("Weekly", "48%", "6 Tue", Some(48)),
                ("Opus", "36.8M", "most used", None),
            ],
        ),
        ChatGptUsage | CodexUsage => limits(
            view,
            &[
                ("Session", "34%", "2h 8m", Some(34)),
                ("Weekly", "21%", "Thu 15", Some(21)),
            ],
        ),
        GeminiUsage => limits(
            view,
            &[
                ("Pro", "18%", "13h 50m", Some(18)),
                ("Flash", "6%", "13h 50m", Some(6)),
            ],
        ),
        GrokUsage => limits(view, &[("Credits", "28%", "Fri 30", Some(28))]),
        DeepSeekBalance => limits(
            view,
            &[
                ("Balance", "$18.42", "", None),
                ("Today", "$0.36", "", None),
                ("7 days", "$2.91", "", None),
            ],
        ),
        GlmUsage => limits(
            view,
            &[
                ("Session", "41%", "2h 50m", Some(41)),
                ("Weekly", "12%", "Fri 16", Some(12)),
                ("MCP", "9%", "Sat 31", Some(9)),
            ],
        ),
        OpenCodeUsage => limits(view, &[("Session", "182.4K", "last 5h", None)]),
        OpenCodePlanUsage => limits(
            view,
            &[
                ("Session", "0", "last 5h", None),
                ("Weekly", "248.4K", "last 7d", None),
                ("Muse-spark", "248.4K", "most used", None),
            ],
        ),
        CursorUsage => limits(
            view,
            &[
                ("Auto", "39%", "Wed 28", Some(39)),
                ("API", "12%", "Wed 28", Some(12)),
            ],
        ),
        TopCpu => processes(view, ["15%", "6.2%", "1.4%"]),
        TopRam => processes(view, ["2.4 GB", "812 MB", "340 MB"]),
        Temperature if view.temperature_c.is_none() => view.temperature_c = Some(58.0),
        Language if view.lang_code.is_empty() => view.lang_code = "ENG".into(),
        Todos if view.todos_total == 0 => {
            view.todos_total = 2;
            view.todos_open = 1;
            view.todos_next = "Ship the next update".into();
        }
        Notes if view.note_title.is_empty() => {
            view.note_title = "Meeting notes".into();
            view.note_body = "Discuss launch timeline and assign owners".into();
        }
        Upcoming if view.value.is_empty() => {
            view.value = "Design review".into();
            view.detail = "4:05 PM \u{b7} in 23 min".into();
        }
        ScreenTime | DayTimeline if view.screen_hours.iter().all(|&s| s == 0) => {
            view.value = "1h 38m".into();
            view.screen_hours[9] = 2400;
            view.screen_hours[10] = 500;
            view.screen_hours[14] = 1100;
            view.screen_hours[15] = 1900;
        }
        Calendar if empty(view) => rows(
            view,
            vec![row("Event", "Design review", "4:05 PM \u{b7} in 23 min")],
        ),
        WhatsApp if empty(view) => rows(view, vec![row("WhatsApp", "3", "Anna")]),
        Currency if empty(view) => rows(view, vec![row("EUR/CNY", "3,808.56", "500")]),
        RecycleBin if view.recycle_items.is_none() => view.recycle_items = Some(1),
        _ => {}
    }
}
