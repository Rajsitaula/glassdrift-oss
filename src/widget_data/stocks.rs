//! Market data for `Stock Chart`, `Stock Watchlist` and `Crypto`.
//!
//! Prices come from Yahoo Finance's public chart endpoint. It needs no key but
//! is not an official API, so it can change or refuse requests without notice.
//! Symbols are stored in `Settings::stock_symbols` and `Settings::crypto_symbols`,
//! with a few well-known ones until the user sets their own. Every widget also
//! honours the local `ai-usage.json` feed.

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

/// The ticker to ask for a coin, given its ticker or common name.
pub fn crypto_ticker(raw: &str) -> Option<String> {
    let symbol = normalize_stock_symbol(raw)?;
    let coin = match symbol.as_str() {
        "BITCOIN" => "BTC",
        "ETHEREUM" => "ETH",
        "SOLANA" => "SOL",
        "DOGECOIN" => "DOGE",
        other => other,
    };
    Some(if coin.contains('-') {
        coin.to_owned()
    } else {
        format!("{coin}-USD")
    })
}

/// Today's line for one symbol.
pub fn parse_chart_response(symbol: &str, status: u32, bytes: &[u8]) -> Result<StockQuote, String> {
    match status {
        429 => return Err("Market data rate limit reached.".into()),
        404 => return Err(format!("No market data for {symbol}.")),
        _ => {}
    }
    let data = parse_json_response(status, bytes)?;
    let result = &data["chart"]["result"][0];
    let number = |value: &serde_json::Value| value.as_f64().filter(|v| v.is_finite() && *v > 0.0);
    let series: Vec<f64> = result["indicators"]["quote"][0]["close"]
        .as_array()
        .map(|closes| closes.iter().filter_map(number).collect())
        .unwrap_or_default();
    let close = number(&result["meta"]["regularMarketPrice"])
        .or_else(|| series.last().copied())
        .ok_or("No prices returned.")?;
    Ok(StockQuote {
        symbol: symbol.to_ascii_uppercase(),
        close,
        previous_close: number(&result["meta"]["chartPreviousClose"]),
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

fn quote(symbol: &str) -> Result<StockQuote, String> {
    let url = format!(
        "https://query1.finance.yahoo.com/v8/finance/chart/{}?range=1d&interval=15m",
        net::query(symbol)
    );
    let (status, bytes) = net::get_response(&url, None)?;
    parse_chart_response(symbol, status, &bytes)
}

/// The user's symbols, or the starter ones when there are none.
fn chosen(symbols: &[String], starter: &[&str], ticker: fn(&str) -> Option<String>) -> Vec<String> {
    let own: Vec<String> = symbols.iter().filter_map(|s| ticker(s)).take(3).collect();
    if own.is_empty() {
        starter.iter().map(|&s| s.to_owned()).collect()
    } else {
        own
    }
}

pub fn fetch_stock_chart(symbols: &[String]) -> DataResult {
    if let Some(data) = local_override(Widget::StockChart) {
        return Ok(data);
    }
    let symbol = chosen(symbols, &["NVDA"], normalize_stock_symbol).remove(0);
    Ok(quote(&symbol)?.to_chart_data())
}

pub fn fetch_stock_watchlist(symbols: &[String]) -> DataResult {
    if let Some(data) = local_override(Widget::StockWatchlist) {
        return Ok(data);
    }
    let mut quotes = Vec::new();
    let mut failure = String::new();
    for symbol in chosen(symbols, &["AAPL", "MSFT", "GOOGL"], normalize_stock_symbol) {
        match quote(&symbol) {
            Ok(found) => quotes.push(found),
            Err(error) => failure = error,
        }
    }
    if quotes.is_empty() {
        Err(failure)
    } else {
        Ok(stock_watchlist_data(&quotes))
    }
}

pub fn fetch_crypto(symbols: &[String]) -> DataResult {
    if let Some(data) = local_override(Widget::Crypto) {
        return Ok(data);
    }
    let symbol = chosen(symbols, &["BTC-USD"], crypto_ticker).remove(0);
    Ok(quote(&symbol)?.to_chart_data())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chart_response_parses_success_empty_and_error() {
        let body = br#"{"chart":{"result":[{"meta":{"regularMarketPrice":210.0,"chartPreviousClose":200.0},"indicators":{"quote":[{"close":[201.0,null,210.0]}]}}]}}"#;
        let quote = parse_chart_response("AAPL", 200, body).unwrap();
        let chart = quote.to_chart_data();
        assert_eq!(chart.rows[0].label, "AAPL");
        assert_eq!(chart.rows[0].value, "$210.00");
        assert_eq!(chart.rows[0].detail, "+5.0%");
        assert_eq!(chart.series, Some(vec![201.0, 210.0]));
        assert_eq!(stock_watchlist_data(&[quote]).rows[0].value, "$210.00");

        assert!(parse_chart_response("AAPL", 200, br#"{"chart":{"result":null}}"#).is_err());
        assert!(parse_chart_response("AAPL", 429, b"rate limit").is_err());
    }

    #[test]
    fn coins_are_asked_for_by_ticker() {
        assert_eq!(crypto_ticker("bitcoin").as_deref(), Some("BTC-USD"));
        assert_eq!(crypto_ticker("eth").as_deref(), Some("ETH-USD"));
        assert_eq!(crypto_ticker("SOL-EUR").as_deref(), Some("SOL-EUR"));
        assert_eq!(chosen(&[], &["NVDA"], normalize_stock_symbol), ["NVDA"]);
    }

    #[test]
    #[ignore = "asks Yahoo Finance for real prices"]
    fn live_prices_arrive() {
        assert!(fetch_stock_chart(&[]).unwrap().series.unwrap().len() > 1);
        assert_eq!(fetch_stock_watchlist(&[]).unwrap().rows.len(), 3);
        assert_eq!(fetch_crypto(&[]).unwrap().rows[0].label, "BTC-USD");
    }
}
