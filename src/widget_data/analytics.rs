use crate::{
    ai_usage::Metric,
    net,
    widget_data::{
        DataResult, WidgetData, env_credential, local_override, parse_json_response, with_commas,
    },
    widgets::Widget,
};
use serde_json::Value;

pub fn parse_search_console_response(status: u32, bytes: &[u8]) -> DataResult {
    let data = parse_json_response(status, bytes)?;
    let rows = data["rows"].as_array().map(Vec::as_slice).unwrap_or(&[]);
    if rows.is_empty() {
        return Ok(WidgetData::no_data("Search Console", "No search rows"));
    }
    let clicks: f64 = rows
        .iter()
        .filter_map(|r| r["clicks"].as_f64().filter(|v| v.is_finite()))
        .sum();
    let impressions: f64 = rows
        .iter()
        .filter_map(|r| r["impressions"].as_f64().filter(|v| v.is_finite()))
        .sum();
    let ctr = if impressions > 0.0 {
        (clicks / impressions) * 100.0
    } else {
        0.0
    };
    let series: Vec<f64> = rows
        .iter()
        .filter_map(|r| r["clicks"].as_f64().filter(|v| v.is_finite()))
        .collect();
    Ok(WidgetData::with_series(
        vec![
            Metric::new("Clicks", with_commas(clicks.round().max(0.0) as u64), "GSC"),
            Metric::new(
                "Impressions",
                with_commas(impressions.round().max(0.0) as u64),
                &format!("{ctr:.1}% CTR"),
            ),
        ],
        series,
    ))
}

pub fn parse_datafast_response(status: u32, bytes: &[u8]) -> DataResult {
    let data = parse_json_response(status, bytes)?;
    let points = data["data"]
        .as_array()
        .or_else(|| data["timeseries"].as_array())
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    if points.is_empty() {
        return Ok(WidgetData::no_data("DataFast Chart", "No visitor data"));
    }
    let series: Vec<f64> = points
        .iter()
        .filter_map(|p| {
            p["visitors"]
                .as_f64()
                .or_else(|| p["count"].as_f64())
                .filter(|v| v.is_finite())
        })
        .collect();
    if series.is_empty() {
        return Ok(WidgetData::no_data("DataFast Chart", "No visitor data"));
    }
    let total: f64 = series.iter().copied().sum();
    let peak = series.iter().copied().fold(0.0_f64, f64::max);
    Ok(WidgetData::with_series(
        vec![
            Metric::new(
                "Visitors",
                with_commas(total.round().max(0.0) as u64),
                "DataFast",
            ),
            Metric::new(
                "Peak",
                with_commas(peak.round().max(0.0) as u64),
                "Per bucket",
            ),
        ],
        series,
    ))
}

pub fn parse_plausible_response(status: u32, bytes: &[u8]) -> DataResult {
    let data = parse_json_response(status, bytes)?;
    let (visitors, pageviews) = if let Some(results) = data["results"].as_object() {
        (
            results.get("visitors").and_then(|v| v["value"].as_u64()),
            results.get("pageviews").and_then(|v| v["value"].as_u64()),
        )
    } else if let Some(first) = data["results"].as_array().and_then(|arr| arr.first()) {
        let metrics = first["metrics"].as_array();
        (
            metrics.and_then(|m| m.first()).and_then(Value::as_u64),
            metrics.and_then(|m| m.get(1)).and_then(Value::as_u64),
        )
    } else {
        (None, None)
    };

    let Some(visitors) = visitors else {
        return Ok(WidgetData::no_data("Plausible", "No visitor stats"));
    };
    let mut rows = vec![Metric::new("Visitors", with_commas(visitors), "Plausible")];
    if let Some(views) = pageviews {
        rows.push(Metric::new("Pageviews", with_commas(views), "Plausible"));
    }
    Ok(WidgetData::rows(rows))
}

pub fn parse_dub_response(status: u32, bytes: &[u8]) -> DataResult {
    let data = parse_json_response(status, bytes)?;
    let clicks = data["clicks"]
        .as_u64()
        .or_else(|| {
            data.as_array().map(|items| {
                items
                    .iter()
                    .filter_map(|item| item["clicks"].as_u64())
                    .sum()
            })
        })
        .filter(|_| !data.as_array().is_some_and(Vec::is_empty));
    let Some(clicks) = clicks else {
        return Ok(WidgetData::no_data("Dub", "No link clicks"));
    };
    let leads = data["leads"].as_u64();
    let mut rows = vec![Metric::new("Clicks", with_commas(clicks), "Dub")];
    if let Some(leads) = leads {
        rows.push(Metric::new("Leads", with_commas(leads), "Dub"));
    }
    Ok(WidgetData::rows(rows))
}

pub fn fetch_provider(widget: Widget) -> DataResult {
    if let Some(data) = local_override(widget) {
        return Ok(data);
    }
    match widget {
        Widget::Visitors => Ok(WidgetData::no_data(
            "Visitors",
            "Connect a local metrics feed",
        )),
        Widget::SearchConsole => {
            let (Ok(token), Ok(site)) = (
                env_credential(&["GLASSDRIFT_GSC_ACCESS_TOKEN"]),
                env_credential(&["GLASSDRIFT_GSC_SITE_URL"]),
            ) else {
                return Ok(WidgetData::connect(
                    "Search Console",
                    crate::credentials::CONNECT_MESSAGE,
                ));
            };
            let url = format!(
                "https://www.googleapis.com/webmasters/v3/sites/{}/searchAnalytics/query",
                net::query(&site)
            );
            let body = br#"{"dimensions":["date"],"rowLimit":14}"#;
            let (status, bytes) = net::post_json_response(
                &url,
                Some(&format!("Authorization: Bearer {token}")),
                body,
            )?;
            parse_search_console_response(status, &bytes)
        }
        Widget::DataFastChart => {
            let Ok(key) = env_credential(&["GLASSDRIFT_DATAFAST_API_KEY"]) else {
                return Ok(WidgetData::connect(
                    "DataFast Chart",
                    crate::credentials::CONNECT_MESSAGE,
                ));
            };
            let (status, bytes) = net::get_response(
                "https://datafa.st/api/v1/analytics/timeseries",
                Some(&format!("Authorization: Bearer {key}")),
            )?;
            parse_datafast_response(status, &bytes)
        }
        Widget::Plausible => {
            let (Ok(key), Ok(site_id)) = (
                env_credential(&["GLASSDRIFT_PLAUSIBLE_API_KEY"]),
                env_credential(&["GLASSDRIFT_PLAUSIBLE_SITE_ID"]),
            ) else {
                return Ok(WidgetData::connect(
                    "Plausible",
                    crate::credentials::CONNECT_MESSAGE,
                ));
            };
            let url = format!(
                "https://plausible.io/api/v1/stats/aggregate?site_id={}&period=7d&metrics=visitors,pageviews",
                net::query(&site_id)
            );
            let (status, bytes) =
                net::get_response(&url, Some(&format!("Authorization: Bearer {key}")))?;
            parse_plausible_response(status, &bytes)
        }
        Widget::Dub => {
            let Ok(key) = env_credential(&["GLASSDRIFT_DUB_API_KEY"]) else {
                return Ok(WidgetData::connect(
                    "Dub",
                    crate::credentials::CONNECT_MESSAGE,
                ));
            };
            let (status, bytes) = net::get_response(
                "https://api.dub.co/analytics?interval=7d",
                Some(&format!("Authorization: Bearer {key}")),
            )?;
            parse_dub_response(status, &bytes)
        }
        _ => Err("Unsupported analytics widget.".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_console_parses_success_empty_and_error() {
        let ok = parse_search_console_response(
            200,
            br#"{"rows":[{"clicks":120,"impressions":2400},{"clicks":80,"impressions":1600}]}"#,
        )
        .unwrap();
        assert_eq!(ok.rows[0].value, "200");
        assert_eq!(ok.rows[1].value, "4,000");
        assert_eq!(ok.series, Some(vec![120.0, 80.0]));

        let empty = parse_search_console_response(200, br#"{"rows":[]}"#).unwrap();
        assert_eq!(empty.rows[0].value, "No data");

        let err = parse_search_console_response(401, b"gsc_token_leak").unwrap_err();
        assert!(!err.contains("gsc_token_leak"));
    }

    #[test]
    fn datafast_parses_success_empty_and_error() {
        let ok = parse_datafast_response(
            200,
            br#"{"data":[{"visitors":45},{"visitors":75},{"visitors":30}]}"#,
        )
        .unwrap();
        assert_eq!(ok.rows[0].value, "150");
        assert_eq!(ok.rows[1].value, "75");
        assert_eq!(ok.series, Some(vec![45.0, 75.0, 30.0]));

        let empty = parse_datafast_response(200, br#"{"data":[]}"#).unwrap();
        assert_eq!(empty.rows[0].value, "No data");

        assert!(parse_datafast_response(429, b"rate limit").is_err());
    }

    #[test]
    fn plausible_parses_v1_v2_empty_and_error() {
        let v1 = parse_plausible_response(
            200,
            br#"{"results":{"visitors":{"value":1234},"pageviews":{"value":3456}}}"#,
        )
        .unwrap();
        assert_eq!(v1.rows[0].value, "1,234");
        assert_eq!(v1.rows[1].value, "3,456");

        let v2 = parse_plausible_response(200, br#"{"results":[{"metrics":[500,900]}]}"#).unwrap();
        assert_eq!(v2.rows[0].value, "500");
        assert_eq!(v2.rows[1].value, "900");

        let empty = parse_plausible_response(200, br#"{"results":{}}"#).unwrap();
        assert_eq!(empty.rows[0].value, "No data");

        assert!(parse_plausible_response(403, b"forbidden").is_err());
    }

    #[test]
    fn dub_parses_success_empty_and_error() {
        let ok = parse_dub_response(200, br#"{"clicks":842,"leads":19}"#).unwrap();
        assert_eq!(ok.rows[0].value, "842");
        assert_eq!(ok.rows[1].value, "19");

        let empty = parse_dub_response(200, br#"[]"#).unwrap();
        assert_eq!(empty.rows[0].value, "No data");

        assert!(parse_dub_response(500, b"server error").is_err());
    }
}
