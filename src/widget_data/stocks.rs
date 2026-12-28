//! Public market data parsers and fetchers for `Stock Chart`, `Stock Watchlist`, and `Crypto`.
//!
//! ## Free public sources and limits
//! - **Stocks (Stooq daily CSV)**: `https://stooq.com/q/d/l/?s={symbol}&i=d` requires no API key,
//!   provides end-of-day / delayed OHLCV bars, and applies per-IP rate limiting if polled aggressively.
//! - **Crypto (CoinGecko public API)**: `https://api.coingecko.com/api/v3/simple/price` works
//!   without a key on the public tier (~10–30 requests/minute, shared IP rate limits) or with an
//!   optional `GLASSDRIFT_COINGECKO_API_KEY` (`x-cg-demo-api-key` header).
//! - Symbols are stored in `Settings::stock_symbols` and `Settings::crypto_symbols`. Every widget
//!   also honours `%LOCALAPPDATA%\GlassDrift\ai-usage.json`.

use crate::{
    ai_usage::Metric,
    net,
    widget_data::{
        DataResult, WidgetData, format_currency, format_signed_percent, local_override,
        parse_json_response,
    },
    widgets::Widget,
};

#[derive(Clone, Debug, PartialEq)]
pub struct StockQuote {
    pub symbol: String,
    pub close: f64,
    pub previous_close: Option<f64>,
    pub series: Vec<f64>,
}

impl StockQuote {
    pub fn change_percent(&self) -> Option<f64> {
        let prev = self.previous_close.filter(|p| *p > 0.0 && p.is_finite())?;
        Some(((self.close - prev) / prev) * 100.0)
    }

    pub fn to_chart_data(&self) -> WidgetData {
        let detail = self
            .change_percent()
            .map(format_signed_percent)
            .unwrap_or_else(|| "Close".into());
        WidgetData::with_series(
            vec![Metric::new(
                &self.symbol,
                format_currency(self.close, "$"),
                &detail,
            )],
            self.series.clone(),
        )
    }
}

pub fn normalize_stock_symbol(raw: &str) -> Option<String> {
    let sym = raw.trim().to_ascii_uppercase();
    if sym.is_empty()
        || sym.len() > 16
        || !sym
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b".-^".contains(&c))
    {
        return None;
    }
    Some(sym)
}

pub fn stooq_query_symbol(symbol: &str) -> String {
    let lower = symbol.to_ascii_lowercase();
    if lower.contains('.') || lower.starts_with('^') {
        lower
    } else {
        format!("{lower}.us")
    }
}

pub fn parse_stooq_csv(symbol: &str, status: u32, bytes: &[u8]) -> Result<StockQuote, String> {
    match status {
        200..=299 => {}
        429 => return Err("Market data rate limit reached.".into()),
        other => return Err(format!("Market data returned HTTP {other}.")),
    }
    let text = std::str::from_utf8(bytes).map_err(|_| "Invalid market response.")?;
    let mut closes = Vec::new();
    for line in text.lines().skip(1) {
        let cols: Vec<&str> = line.split(',').collect();
        if cols.len() >= 5
            && let Ok(close) = cols[4].trim().parse::<f64>()
            && close.is_finite()
            && close > 0.0
        {
            closes.push(close);
        }
    }
    if closes.is_empty() {
        return Err("No stock prices returned.".into());
    }
    let start = closes.len().saturating_sub(30);
    let series = closes[start..].to_vec();
    let close = *series.last().unwrap();
    let previous_close = (series.len() >= 2).then(|| series[series.len() - 2]);
    Ok(StockQuote {
        symbol: symbol.to_ascii_uppercase(),
        close,
        previous_close,
        series,
    })
}

pub fn stock_watchlist_data(quotes: &[StockQuote]) -> WidgetData {
    if quotes.is_empty() {
        return WidgetData::connect("Stock Watchlist", "Add symbols in Settings");
    }
    let rows = quotes
        .iter()
        .take(3)
        .map(|q| {
            let detail = q
                .change_percent()
                .map(format_signed_percent)
                .unwrap_or_else(|| "Close".into());
            Metric::new(&q.symbol, format_currency(q.close, "$"), &detail)
        })
        .collect();
    WidgetData::rows(rows)
}

pub fn parse_coingecko_response(symbols: &[String], status: u32, bytes: &[u8]) -> DataResult {
    let data = parse_json_response(status, bytes)?;
    let Some(map) = data.as_object() else {
        return Ok(WidgetData::no_data("Crypto", "No quotes returned"));
    };
    let mut rows = Vec::new();
    let ordered: Vec<String> = if symbols.is_empty() {
        map.keys().cloned().collect()
    } else {
        symbols
            .iter()
            .map(|s| s.trim().to_ascii_lowercase())
            .collect()
    };
    for id in ordered {
        if rows.len() >= 3 {
            break;
        }
        let Some(entry) = map.get(&id) else {
            continue;
        };
        let Some(price) = entry["usd"].as_f64().filter(|v| v.is_finite()) else {
            continue;
        };
        let detail = entry["usd_24h_change"]
            .as_f64()
            .filter(|v| v.is_finite())
            .map(format_signed_percent)
            .unwrap_or_else(|| "USD".into());
        let label = id.to_ascii_uppercase();
        rows.push(Metric::new(&label, format_currency(price, "$"), &detail));
    }
    if rows.is_empty() {
        Ok(WidgetData::no_data("Crypto", "No matching coins"))
    } else {
        Ok(WidgetData::rows(rows))
    }
}

pub fn fetch_stock_chart(symbols: &[String]) -> DataResult {
    if let Some(data) = local_override(Widget::StockChart) {
        return Ok(data);
    }
    let Some(symbol) = symbols.iter().find_map(|s| normalize_stock_symbol(s)) else {
        return Ok(WidgetData::connect(
            "Stock Chart",
            "Add stock_symbols in Settings",
        ));
    };
    let url = format!(
        "https://stooq.com/q/d/l/?s={}&i=d",
        net::query(&stooq_query_symbol(&symbol))
    );
    let (status, bytes) = net::get_response(&url, None)?;
    Ok(parse_stooq_csv(&symbol, status, &bytes)?.to_chart_data())
}

pub fn fetch_stock_watchlist(symbols: &[String]) -> DataResult {
    if let Some(data) = local_override(Widget::StockWatchlist) {
        return Ok(data);
    }
    let valid: Vec<String> = symbols
        .iter()
        .filter_map(|s| normalize_stock_symbol(s))
        .take(3)
        .collect();
    if valid.is_empty() {
        return Ok(WidgetData::connect(
            "Stock Watchlist",
            "Add stock_symbols in Settings",
        ));
    }
    let mut quotes = Vec::new();
    for symbol in valid {
        let url = format!(
            "https://stooq.com/q/d/l/?s={}&i=d",
            net::query(&stooq_query_symbol(&symbol))
        );
        if let Ok((status, bytes)) = net::get_response(&url, None)
            && let Ok(quote) = parse_stooq_csv(&symbol, status, &bytes)
        {
            quotes.push(quote);
        }
    }
    if quotes.is_empty() {
        Ok(WidgetData::no_data("Stock Watchlist", "Quotes unavailable"))
    } else {
        Ok(stock_watchlist_data(&quotes))
    }
}

pub fn fetch_crypto(symbols: &[String]) -> DataResult {
    if let Some(data) = local_override(Widget::Crypto) {
        return Ok(data);
    }
    let ids: Vec<String> = symbols
        .iter()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty() && s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-'))
        .take(3)
        .collect();
    if ids.is_empty() {
        return Ok(WidgetData::connect(
            "Crypto",
            "Add crypto_symbols in Settings",
        ));
    }
    let url = format!(
        "https://api.coingecko.com/api/v3/simple/price?ids={}&vs_currencies=usd&include_24hr_change=true",
        net::query(&ids.join(","))
    );
    let header = crate::credentials::get(&["GLASSDRIFT_COINGECKO_API_KEY"])
        .map(|key| format!("x-cg-demo-api-key: {key}"));
    let (status, bytes) = net::get_response(&url, header.as_deref())?;
    parse_coingecko_response(&ids, status, &bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stooq_csv_parses_success_empty_and_error_for_chart_and_watchlist() {
        let csv = b"Date,Open,High,Low,Close,Volume\n2026-06-18,195.0,201.0,194.0,200.0,1000\n2026-06-19,200.0,212.0,199.0,210.0,1200\n";
        let quote = parse_stooq_csv("AAPL", 200, csv).unwrap();
        let chart = quote.to_chart_data();
        assert_eq!(chart.rows[0].label, "AAPL");
        assert_eq!(chart.rows[0].value, "$210.00");
        assert_eq!(chart.rows[0].detail, "+5.0%");
        assert_eq!(chart.series, Some(vec![200.0, 210.0]));

        let list = stock_watchlist_data(&[quote]);
        assert_eq!(list.rows[0].label, "AAPL");
        assert_eq!(list.rows[0].value, "$210.00");
        assert_eq!(stock_watchlist_data(&[]).rows[0].value, "Connect");

        assert!(
            parse_stooq_csv("AAPL", 200, b"Date,Open,High,Low,Close,Volume\nNo data\n").is_err()
        );
        assert!(parse_stooq_csv("AAPL", 429, b"rate limit").is_err());
    }

    #[test]
    fn coingecko_parses_success_empty_and_error() {
        let symbols = vec!["bitcoin".into(), "ethereum".into()];
        let body = br#"{"bitcoin":{"usd":64250.5,"usd_24h_change":2.45},"ethereum":{"usd":3120.0,"usd_24h_change":-1.2}}"#;
        let ok = parse_coingecko_response(&symbols, 200, body).unwrap();
        assert_eq!(ok.rows[0].label, "BITCOIN");
        assert_eq!(ok.rows[0].value, "$64.3K");
        assert_eq!(ok.rows[0].detail, "+2.5%");
        assert_eq!(ok.rows[1].label, "ETHEREUM");
        assert_eq!(ok.rows[1].detail, "-1.2%");

        let empty = parse_coingecko_response(&symbols, 200, br#"{}"#).unwrap();
        assert_eq!(empty.rows[0].value, "No data");

        let err = parse_coingecko_response(&symbols, 429, b"cg_secret_key").unwrap_err();
        assert!(!err.contains("cg_secret_key"));
    }
}
