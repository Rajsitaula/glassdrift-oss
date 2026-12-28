#[cfg(test)]
use crate::social::{self, Profile};
#[cfg(test)]
use crate::widget_data::DataResult;
use crate::{
    ai_usage::Metric,
    widget_data::{WidgetData, local_override, with_commas},
    widgets::Widget,
};

#[cfg(test)]
pub fn profile_to_widget_data(label: &str, profile: Option<&Profile>) -> WidgetData {
    let Some(profile) = profile else {
        return WidgetData::connect(label, "Connect account or ai-usage.json");
    };
    let mut rows = vec![Metric::new(
        label,
        social::count(profile.count),
        profile.label,
    )];
    if let Some((detail_value, detail_label)) = profile.detail {
        rows.push(Metric::new(
            detail_label,
            social::count(detail_value),
            label,
        ));
    }
    WidgetData::rows(rows)
}

#[cfg(test)]
pub fn parse_social_widget_response(widget: Widget, status: u32, bytes: &[u8]) -> DataResult {
    let Some(provider) = widget.social_provider() else {
        return Err("Unsupported social provider.".into());
    };
    let profile = provider.parse_response(status, bytes)?;
    Ok(profile_to_widget_data(widget.name(), Some(&profile)))
}

/// TikTok has no official public API for arbitrary creator stats without OAuth app review.
/// Supports manual follower count or `%LOCALAPPDATA%\GlassDrift\ai-usage.json`.
pub fn tiktok_data(handle: Option<&str>, manual_count: Option<u64>) -> WidgetData {
    if let Some(data) = local_override(Widget::TikTok) {
        return data;
    }
    match manual_count {
        Some(followers) => {
            let detail = handle
                .map(str::trim)
                .filter(|h| !h.is_empty())
                .map(|h| format!("@{} · manual", h.trim_start_matches('@')))
                .unwrap_or_else(|| "Manual count".into());
            WidgetData::rows(vec![Metric::new("TikTok", with_commas(followers), &detail)])
        }
        None => WidgetData::connect("TikTok", "No public API · use ai-usage.json"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn x_youtube_and_instagram_parse_success_empty_and_error() {
        let x = parse_social_widget_response(
            Widget::XFollowers,
            200,
            br#"{"data":{"public_metrics":{"followers_count":12500,"tweet_count":340}}}"#,
        )
        .unwrap();
        assert_eq!(x.rows[0].label, "X Profile");
        assert_eq!(x.rows[0].value, "12.5K");
        assert_eq!(x.rows[1].value, "340");

        let yt = parse_social_widget_response(
            Widget::YouTube,
            200,
            br#"{"items":[{"statistics":{"subscriberCount":"45200","videoCount":"88"}}]}"#,
        )
        .unwrap();
        assert_eq!(yt.rows[0].label, "YouTube");
        assert_eq!(yt.rows[0].value, "45.2K");
        assert_eq!(yt.rows[1].value, "88");

        let ig = parse_social_widget_response(
            Widget::Instagram,
            200,
            br#"{"business_discovery":{"followers_count":9800,"media_count":120}}"#,
        )
        .unwrap();
        assert_eq!(ig.rows[0].label, "Instagram");
        assert_eq!(ig.rows[0].value, "9.8K");

        assert!(parse_social_widget_response(Widget::XFollowers, 200, br#"{"data":{}}"#).is_err());
        assert!(parse_social_widget_response(Widget::YouTube, 200, br#"{"items":[]}"#).is_err());
        let err =
            parse_social_widget_response(Widget::Instagram, 401, b"ig_tok_secret").unwrap_err();
        assert!(!err.contains("ig_tok_secret"));
    }

    #[test]
    fn tiktok_and_empty_profile_never_invent_data() {
        assert_eq!(
            profile_to_widget_data("X Profile", None).rows[0].value,
            "Connect"
        );
        assert_eq!(tiktok_data(None, None).rows[0].value, "Connect");
        let manual = tiktok_data(Some("@creator"), Some(15_400));
        assert_eq!(manual.rows[0].value, "15,400");
        assert_eq!(manual.rows[0].detail, "@creator · manual");
    }
}
