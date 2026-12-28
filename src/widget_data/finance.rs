use crate::{
    ai_usage::Metric,
    net,
    widget_data::{
        DataResult, WidgetData, env_credential, format_currency, local_override,
        parse_json_response,
    },
    widgets::Widget,
};
use serde_json::Value;

#[derive(Clone, Debug, PartialEq)]
pub struct RevenueSummary {
    pub provider: &'static str,
    pub currency_symbol: String,
    pub total: f64,
    pub period: String,
    pub count: usize,
    pub series: Vec<f64>,
}

impl RevenueSummary {
    pub fn to_widget_data(&self, chart: bool) -> WidgetData {
        if self.count == 0 && self.series.is_empty() {
            return WidgetData::no_data(self.provider, "No revenue recorded");
        }
        let rows = vec![
            Metric::new(
                self.provider,
                format_currency(self.total, &self.currency_symbol),
                &self.period,
            ),
            Metric::new("Orders", self.count.to_string(), &self.period),
        ];
        if chart {
            WidgetData::with_series(rows, self.series.clone())
        } else {
            WidgetData::rows(rows)
        }
    }
}

pub fn aggregate_total_revenue(summaries: &[RevenueSummary]) -> WidgetData {
    let active: Vec<&RevenueSummary> = summaries
        .iter()
        .filter(|s| s.count > 0 || !s.series.is_empty())
        .collect();
    if active.is_empty() {
        return WidgetData::connect(
            "Total Revenue",
            "Connect a payment provider or ai-usage.json",
        );
    }
    let total: f64 = active.iter().map(|s| s.total).sum();
    let orders: usize = active.iter().map(|s| s.count).sum();
    let symbol = active.first().map_or("$", |s| s.currency_symbol.as_str());
    WidgetData::rows(vec![
        Metric::new("Total Revenue", format_currency(total, symbol), "Combined"),
        Metric::new(
            "Orders",
            orders.to_string(),
            &format!("{} sources", active.len()),
        ),
    ])
}

fn currency_symbol(code: Option<&str>) -> String {
    match code.unwrap_or("USD").to_ascii_uppercase().as_str() {
        "EUR" => "€".into(),
        "GBP" => "£".into(),
        "JPY" => "¥".into(),
        "INR" => "₹".into(),
        "USD" | "" => "$".into(),
        other => format!("{other} "),
    }
}

fn parse_cents(value: &Value) -> Option<f64> {
    value
        .as_f64()
        .or_else(|| value.as_str()?.trim().parse::<f64>().ok())
        .filter(|v| v.is_finite())
        .map(|cents| cents / 100.0)
}

fn parse_decimal(value: &Value) -> Option<f64> {
    value
        .as_f64()
        .or_else(|| value.as_str()?.trim().parse::<f64>().ok())
        .filter(|v| v.is_finite())
}

fn summarize(
    provider: &'static str,
    period: &str,
    symbol: String,
    amounts: Vec<f64>,
) -> RevenueSummary {
    let total = amounts.iter().copied().sum();
    let count = amounts.len();
    RevenueSummary {
        provider,
        currency_symbol: symbol,
        total,
        period: period.into(),
        count,
        series: amounts,
    }
}

pub fn parse_polar_response(status: u32, bytes: &[u8]) -> Result<RevenueSummary, String> {
    let data = parse_json_response(status, bytes)?;
    let items = data["items"].as_array().map(Vec::as_slice).unwrap_or(&[]);
    let symbol = currency_symbol(items.first().and_then(|o| o["currency"].as_str()));
    let amounts: Vec<f64> = items
        .iter()
        .filter_map(|item| {
            parse_cents(&item["net_amount"]).or_else(|| parse_cents(&item["amount"]))
        })
        .collect();
    Ok(summarize("Polar", "Recent orders", symbol, amounts))
}

pub fn parse_stripe_response(status: u32, bytes: &[u8]) -> Result<RevenueSummary, String> {
    let data = parse_json_response(status, bytes)?;
    let items = data["data"].as_array().map(Vec::as_slice).unwrap_or(&[]);
    let symbol = currency_symbol(items.first().and_then(|o| o["currency"].as_str()));
    let amounts: Vec<f64> = items
        .iter()
        .filter_map(|item| parse_cents(&item["net"]).or_else(|| parse_cents(&item["amount"])))
        .collect();
    Ok(summarize("Stripe", "Recent charges", symbol, amounts))
}

pub fn parse_dodo_response(status: u32, bytes: &[u8]) -> Result<RevenueSummary, String> {
    let data = parse_json_response(status, bytes)?;
    let items = data["items"].as_array().map(Vec::as_slice).unwrap_or(&[]);
    let symbol = currency_symbol(items.first().and_then(|o| o["currency"].as_str()));
    let amounts: Vec<f64> = items
        .iter()
        .filter(|item| {
            item["status"]
                .as_str()
                .is_none_or(|s| s.eq_ignore_ascii_case("succeeded"))
        })
        .filter_map(|item| parse_cents(&item["total_amount"]))
        .collect();
    Ok(summarize(
        "Dodo Payments",
        "Recent payments",
        symbol,
        amounts,
    ))
}

pub fn parse_shopify_response(status: u32, bytes: &[u8]) -> Result<RevenueSummary, String> {
    let data = parse_json_response(status, bytes)?;
    let items = data["orders"].as_array().map(Vec::as_slice).unwrap_or(&[]);
    let symbol = currency_symbol(items.first().and_then(|o| o["currency"].as_str()));
    let amounts: Vec<f64> = items
        .iter()
        .filter_map(|item| parse_decimal(&item["total_price"]))
        .collect();
    Ok(summarize("Shopify", "Recent orders", symbol, amounts))
}

pub fn parse_lemonsqueezy_response(status: u32, bytes: &[u8]) -> Result<RevenueSummary, String> {
    let data = parse_json_response(status, bytes)?;
    let items = data["data"].as_array().map(Vec::as_slice).unwrap_or(&[]);
    let symbol = currency_symbol(
        items
            .first()
            .and_then(|o| o["attributes"]["currency"].as_str()),
    );
    let amounts: Vec<f64> = items
        .iter()
        .filter_map(|item| parse_cents(&item["attributes"]["total"]))
        .collect();
    Ok(summarize("Lemon Squeezy", "Recent orders", symbol, amounts))
}

pub fn parse_paddle_response(status: u32, bytes: &[u8]) -> Result<RevenueSummary, String> {
    let data = parse_json_response(status, bytes)?;
    let items = data["data"].as_array().map(Vec::as_slice).unwrap_or(&[]);
    let symbol = currency_symbol(items.first().and_then(|o| o["currency_code"].as_str()));
    let amounts: Vec<f64> = items
        .iter()
        .filter_map(|item| parse_cents(&item["details"]["totals"]["total"]))
        .collect();
    Ok(summarize("Paddle", "Recent transactions", symbol, amounts))
}

pub fn parse_gumroad_response(status: u32, bytes: &[u8]) -> Result<RevenueSummary, String> {
    let data = parse_json_response(status, bytes)?;
    let items = data["sales"].as_array().map(Vec::as_slice).unwrap_or(&[]);
    let symbol = items
        .first()
        .and_then(|o| o["currency_symbol"].as_str())
        .map(str::to_owned)
        .unwrap_or_else(|| currency_symbol(items.first().and_then(|o| o["currency"].as_str())));
    let amounts: Vec<f64> = items
        .iter()
        .filter_map(|item| parse_cents(&item["price"]))
        .collect();
    Ok(summarize("Gumroad", "Recent sales", symbol, amounts))
}

fn canonical_provider(widget: Widget) -> Option<(Widget, bool)> {
    Some(match widget {
        Widget::Polar => (Widget::Polar, false),
        Widget::PolarChart => (Widget::Polar, true),
        Widget::Stripe => (Widget::Stripe, false),
        Widget::StripeChart => (Widget::Stripe, true),
        Widget::DodoPayments => (Widget::DodoPayments, false),
        Widget::DodoChart => (Widget::DodoPayments, true),
        Widget::Shopify => (Widget::Shopify, false),
        Widget::ShopifyChart => (Widget::Shopify, true),
        Widget::LemonSqueezy => (Widget::LemonSqueezy, false),
        Widget::LemonSqueezyChart => (Widget::LemonSqueezy, true),
        Widget::Paddle => (Widget::Paddle, false),
        Widget::PaddleChart => (Widget::Paddle, true),
        Widget::Gumroad => (Widget::Gumroad, false),
        Widget::GumroadChart => (Widget::Gumroad, true),
        _ => return None,
    })
}

fn missing_credential_hint(source: Widget) -> Option<&'static str> {
    let missing = match source {
        Widget::Polar | Widget::PolarChart => env_credential(&["GLASSDRIFT_POLAR_TOKEN"]).is_err(),
        Widget::Stripe | Widget::StripeChart => {
            env_credential(&["GLASSDRIFT_STRIPE_API_KEY"]).is_err()
        }
        Widget::DodoPayments | Widget::DodoChart => {
            env_credential(&["GLASSDRIFT_DODO_API_KEY"]).is_err()
        }
        Widget::Shopify | Widget::ShopifyChart => {
            env_credential(&["GLASSDRIFT_SHOPIFY_DOMAIN"]).is_err()
                || env_credential(&["GLASSDRIFT_SHOPIFY_ACCESS_TOKEN"]).is_err()
        }
        Widget::LemonSqueezy | Widget::LemonSqueezyChart => {
            env_credential(&["GLASSDRIFT_LEMONSQUEEZY_API_KEY"]).is_err()
        }
        Widget::Paddle | Widget::PaddleChart => {
            env_credential(&["GLASSDRIFT_PADDLE_API_KEY"]).is_err()
        }
        Widget::Gumroad | Widget::GumroadChart => {
            env_credential(&["GLASSDRIFT_GUMROAD_ACCESS_TOKEN"]).is_err()
        }
        _ => false,
    };
    missing.then_some(crate::credentials::CONNECT_MESSAGE)
}

const ALL_SOURCES: [Widget; 7] = [
    Widget::Polar,
    Widget::Stripe,
    Widget::DodoPayments,
    Widget::Shopify,
    Widget::LemonSqueezy,
    Widget::Paddle,
    Widget::Gumroad,
];

pub fn fetch_provider(widget: Widget) -> DataResult {
    if let Some(data) = local_override(widget) {
        return Ok(data);
    }
    if widget == Widget::NetRevenue {
        let mut summaries = Vec::new();
        for source in ALL_SOURCES {
            if missing_credential_hint(source).is_none()
                && let Ok(summary) = fetch_summary_only(source)
            {
                summaries.push(summary);
            }
        }
        return Ok(aggregate_total_revenue(&summaries));
    }
    let Some((source, chart)) = canonical_provider(widget) else {
        return Err("Unsupported finance widget.".into());
    };
    if let Some(hint) = missing_credential_hint(source) {
        return Ok(WidgetData::connect(widget.name(), hint));
    }
    let summary = fetch_summary_only(source)?;
    Ok(summary.to_widget_data(chart))
}

pub(crate) fn fetch_batch(
    widgets: &[Widget],
    out: &mut std::collections::BTreeMap<Widget, DataResult>,
) {
    let mut cache = std::collections::BTreeMap::<Widget, Result<RevenueSummary, String>>::new();
    for &widget in widgets {
        if let Some(data) = local_override(widget) {
            out.insert(widget, Ok(data));
            continue;
        }
        if widget == Widget::NetRevenue {
            let mut summaries = Vec::new();
            for source in ALL_SOURCES {
                if missing_credential_hint(source).is_none() {
                    let entry = cache
                        .entry(source)
                        .or_insert_with(|| fetch_summary_only(source));
                    if let Ok(summary) = entry {
                        summaries.push(summary.clone());
                    }
                }
            }
            out.insert(widget, Ok(aggregate_total_revenue(&summaries)));
            continue;
        }
        let Some((source, chart)) = canonical_provider(widget) else {
            out.insert(widget, Err("Unsupported finance widget.".into()));
            continue;
        };
        if let Some(hint) = missing_credential_hint(source) {
            out.insert(widget, Ok(WidgetData::connect(widget.name(), hint)));
            continue;
        }
        let result = cache
            .entry(source)
            .or_insert_with(|| fetch_summary_only(source))
            .as_ref()
            .map(|summary| summary.to_widget_data(chart))
            .map_err(Clone::clone);
        out.insert(widget, result);
    }
}

fn fetch_summary_only(widget: Widget) -> Result<RevenueSummary, String> {
    match widget {
        Widget::Polar | Widget::PolarChart => {
            let key = env_credential(&["GLASSDRIFT_POLAR_TOKEN"])?;
            let (s, b) = net::get_response(
                "https://api.polar.sh/v1/orders/?limit=100",
                Some(&format!("Authorization: Bearer {key}")),
            )?;
            parse_polar_response(s, &b)
        }
        Widget::Stripe | Widget::StripeChart => {
            let key = env_credential(&["GLASSDRIFT_STRIPE_API_KEY"])?;
            let (s, b) = net::get_response(
                "https://api.stripe.com/v1/balance_transactions?limit=100&type=charge",
                Some(&format!("Authorization: Bearer {key}")),
            )?;
            parse_stripe_response(s, &b)
        }
        Widget::DodoPayments | Widget::DodoChart => {
            let key = env_credential(&["GLASSDRIFT_DODO_API_KEY"])?;
            let (s, b) = net::get_response(
                "https://live.dodopayments.com/payments?page_size=100",
                Some(&format!("Authorization: Bearer {key}")),
            )?;
            parse_dodo_response(s, &b)
        }
        Widget::Shopify | Widget::ShopifyChart => {
            let domain = env_credential(&["GLASSDRIFT_SHOPIFY_DOMAIN"])?;
            if !domain
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b".-".contains(&c))
            {
                return Err("GLASSDRIFT_SHOPIFY_DOMAIN has an invalid host.".into());
            }
            let key = env_credential(&["GLASSDRIFT_SHOPIFY_ACCESS_TOKEN"])?;
            let url =
                format!("https://{domain}/admin/api/2025-01/orders.json?status=any&limit=100");
            let (s, b) = net::get_response(&url, Some(&format!("X-Shopify-Access-Token: {key}")))?;
            parse_shopify_response(s, &b)
        }
        Widget::LemonSqueezy | Widget::LemonSqueezyChart => {
            let key = env_credential(&["GLASSDRIFT_LEMONSQUEEZY_API_KEY"])?;
            let (s, b) = net::get_response(
                "https://api.lemonsqueezy.com/v1/orders?page[size]=100",
                Some(&format!("Authorization: Bearer {key}")),
            )?;
            parse_lemonsqueezy_response(s, &b)
        }
        Widget::Paddle | Widget::PaddleChart => {
            let key = env_credential(&["GLASSDRIFT_PADDLE_API_KEY"])?;
            let (s, b) = net::get_response(
                "https://api.paddle.com/transactions?per_page=100&status=completed",
                Some(&format!("Authorization: Bearer {key}")),
            )?;
            parse_paddle_response(s, &b)
        }
        Widget::Gumroad | Widget::GumroadChart => {
            let key = env_credential(&["GLASSDRIFT_GUMROAD_ACCESS_TOKEN"])?;
            let (s, b) = net::get_response(
                "https://api.gumroad.com/v2/sales",
                Some(&format!("Authorization: Bearer {key}")),
            )?;
            parse_gumroad_response(s, &b)
        }
        _ => Err("Unsupported finance widget.".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Case<'a> {
        name: &'a str,
        parser: fn(u32, &[u8]) -> Result<RevenueSummary, String>,
        ok_body: &'a [u8],
        empty_body: &'a [u8],
        expected_total: &'a str,
    }

    #[test]
    fn every_finance_provider_parses_success_empty_and_error() {
        let cases = [
            Case {
                name: "Polar",
                parser: parse_polar_response,
                ok_body: br#"{"items":[{"net_amount":499,"currency":"usd"},{"net_amount":1501,"currency":"usd"}]}"#,
                empty_body: br#"{"items":[]}"#,
                expected_total: "$20.00",
            },
            Case {
                name: "Stripe",
                parser: parse_stripe_response,
                ok_body: br#"{"data":[{"net":1250,"currency":"usd"},{"net":750,"currency":"usd"}]}"#,
                empty_body: br#"{"data":[]}"#,
                expected_total: "$20.00",
            },
            Case {
                name: "Dodo Payments",
                parser: parse_dodo_response,
                ok_body: br#"{"items":[{"total_amount":2500,"currency":"USD","status":"succeeded"},{"total_amount":999,"currency":"USD","status":"failed"}]}"#,
                empty_body: br#"{"items":[]}"#,
                expected_total: "$25.00",
            },
            Case {
                name: "Shopify",
                parser: parse_shopify_response,
                ok_body: br#"{"orders":[{"total_price":"19.50","currency":"USD"},{"total_price":"10.50","currency":"USD"}]}"#,
                empty_body: br#"{"orders":[]}"#,
                expected_total: "$30.00",
            },
            Case {
                name: "Lemon Squeezy",
                parser: parse_lemonsqueezy_response,
                ok_body: br#"{"data":[{"attributes":{"total":4900,"currency":"EUR"}}]}"#,
                empty_body: br#"{"data":[]}"#,
                expected_total: "€49.00",
            },
            Case {
                name: "Paddle",
                parser: parse_paddle_response,
                ok_body: br#"{"data":[{"currency_code":"GBP","details":{"totals":{"total":"3500"}}}]}"#,
                empty_body: br#"{"data":[]}"#,
                expected_total: "£35.00",
            },
            Case {
                name: "Gumroad",
                parser: parse_gumroad_response,
                ok_body: br#"{"sales":[{"price":499,"currency_symbol":"$"},{"price":499,"currency_symbol":"$"}]}"#,
                empty_body: br#"{"sales":[]}"#,
                expected_total: "$9.98",
            },
        ];

        for case in cases {
            let summary = (case.parser)(200, case.ok_body).unwrap();
            let plain = summary.to_widget_data(false);
            assert_eq!(plain.rows[0].label, case.name);
            assert_eq!(plain.rows[0].value, case.expected_total);
            assert!(plain.series.is_none());

            let chart = summary.to_widget_data(true);
            assert!(chart.series.as_ref().is_some_and(|s| !s.is_empty()));

            let empty = (case.parser)(200, case.empty_body)
                .unwrap()
                .to_widget_data(false);
            assert_eq!(empty.rows[0].value, "No data");

            let err = (case.parser)(401, b"secret_key_leaked").unwrap_err();
            assert!(!err.contains("secret_key_leaked"));
            assert!((case.parser)(200, b"{invalid").is_err());
        }
    }

    #[test]
    fn total_revenue_aggregates_and_reports_connect_when_empty() {
        assert_eq!(aggregate_total_revenue(&[]).rows[0].value, "Connect");
        let polar =
            parse_polar_response(200, br#"{"items":[{"net_amount":1000,"currency":"usd"}]}"#)
                .unwrap();
        let stripe =
            parse_stripe_response(200, br#"{"data":[{"net":2500,"currency":"usd"}]}"#).unwrap();
        let combined = aggregate_total_revenue(&[polar, stripe]);
        assert_eq!(combined.rows[0].value, "$35.00");
        assert_eq!(combined.rows[1].value, "2");
    }
}
