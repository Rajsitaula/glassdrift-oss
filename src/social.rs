use crate::{net, widget_icons::Icon};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::time::Instant;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Provider {
    GitHub,
    GitHubContributions,
    GitHubNotifications,
    GitHubOverview,
    Instagram,
    Facebook,
    YouTube,
    X,
}

pub const CALENDAR_WEEKS: usize = 54;
pub type Calendar = [[Option<u8>; 7]; CALENDAR_WEEKS];

pub struct Profile {
    pub calendar: Option<std::sync::Arc<Calendar>>,
    pub summary: [Option<u64>; 3],
    pub count: u64,
    pub label: &'static str,
    pub detail: Option<(u64, &'static str)>,
}

pub struct Lookup {
    pub handle: String,
    pub started: Instant,
    pub manual: bool,
    pub result: Option<Result<Profile, String>>,
}

impl Provider {
    pub fn appearance(self) -> (Icon, [u8; 3]) {
        match self {
            Self::GitHub
            | Self::GitHubContributions
            | Self::GitHubNotifications
            | Self::GitHubOverview => (Icon::GitHub, [36, 43, 55]),
            Self::Instagram => (Icon::Instagram, [168, 45, 104]),
            Self::Facebook => (Icon::Facebook, [23, 100, 215]),
            Self::YouTube => (Icon::YouTube, [199, 34, 46]),
            Self::X => (Icon::X, [26, 30, 40]),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::YouTube => "subscribers",
            Self::GitHubContributions => "contributions",
            Self::GitHubNotifications => "unread",
            _ => "followers",
        }
    }

    pub fn profile_url(self, handle: &str) -> Option<String> {
        let normalized = self.normalize(handle).ok()?;
        let target = net::query(&normalized);
        Some(match self {
            Self::GitHubNotifications => "https://github.com/notifications".into(),
            Self::GitHub | Self::GitHubContributions | Self::GitHubOverview => {
                format!("https://github.com/{target}")
            }
            Self::Instagram => format!("https://www.instagram.com/{target}/"),
            Self::Facebook => format!("https://www.facebook.com/{target}"),
            Self::YouTube if normalized.starts_with("UC") && normalized.len() == 24 => {
                format!("https://www.youtube.com/channel/{target}")
            }
            Self::YouTube => format!("https://www.youtube.com/@{target}"),
            Self::X => format!("https://x.com/{target}"),
        })
    }

    pub fn prompt(self) -> &'static str {
        match self {
            Self::Facebook => "Enter a Facebook Page username or numeric Page ID.",
            Self::Instagram => "Enter an Instagram Business or Creator username.",
            Self::YouTube => "Enter a YouTube @handle or channel ID.",
            _ => "Enter the account username.",
        }
    }

    pub fn normalize(self, input: &str) -> Result<String, &'static str> {
        let handle = input.trim().trim_start_matches('@');
        let valid = (1..=100).contains(&handle.chars().count())
            && handle.chars().all(|c| {
                if self == Self::YouTube {
                    c.is_alphanumeric() || "-_.".contains(c)
                } else {
                    c.is_ascii_alphanumeric()
                        || match self {
                            Self::Instagram => "_.".contains(c),
                            Self::Facebook => c == '.',
                            Self::GitHub
                            | Self::GitHubContributions
                            | Self::GitHubNotifications
                            | Self::GitHubOverview => c == '-',
                            Self::X => c == '_',
                            Self::YouTube => unreachable!(),
                        }
                }
            })
            && handle.chars().any(char::is_alphanumeric);
        valid
            .then(|| handle.into())
            .ok_or("Enter a valid username or channel identifier.")
    }

    pub fn fetch(self, handle: &str) -> Result<Profile, String> {
        let handle = self.normalize(handle)?;
        let target = net::query(&handle);
        match self {
            Self::GitHubContributions => return fetch_calendar(&target),
            Self::GitHubNotifications => {
                let count = github_unread(&handle)?;
                return Ok(Profile {
                    calendar: None,
                    summary: [Some(count), None, None],
                    count,
                    label: "Unread",
                    detail: None,
                });
            }
            Self::GitHubOverview => return github_overview(&handle, &target),
            _ => {}
        }
        let mut header = None;
        let url = match self {
            Self::GitHub => format!("https://api.github.com/users/{target}"),
            Self::GitHubContributions | Self::GitHubNotifications | Self::GitHubOverview => {
                unreachable!()
            }
            Self::Instagram => {
                let id = credential("GLASSDRIFT_INSTAGRAM_ACCOUNT_ID")?;
                if !id.bytes().all(|c| c.is_ascii_digit()) {
                    return Err("GLASSDRIFT_INSTAGRAM_ACCOUNT_ID must be numeric.".into());
                }
                header = Some(bearer("GLASSDRIFT_INSTAGRAM_TOKEN")?);
                let fields = net::query(&format!(
                    "business_discovery.username({handle}){{followers_count,media_count}}"
                ));
                format!("https://graph.facebook.com/v27.0/{id}?fields={fields}")
            }
            Self::Facebook => {
                header = Some(bearer("GLASSDRIFT_FACEBOOK_TOKEN")?);
                let fields = "fields=fan_count,followers_count";
                if handle.bytes().all(|c| c.is_ascii_digit()) {
                    format!("https://graph.facebook.com/v27.0/{target}?{fields}")
                } else {
                    let page = net::query(&format!("https://www.facebook.com/{handle}"));
                    format!("https://graph.facebook.com/v27.0/?id={page}&{fields}")
                }
            }
            Self::YouTube => {
                header = Some(format!(
                    "X-Goog-Api-Key: {}",
                    credential("GLASSDRIFT_YOUTUBE_API_KEY")?
                ));
                let filter = if handle.starts_with("UC") && handle.len() == 24 {
                    "id"
                } else {
                    "forHandle"
                };
                format!(
                    "https://youtube.googleapis.com/youtube/v3/channels?part=statistics&{filter}={target}"
                )
            }
            Self::X => {
                header = Some(bearer("GLASSDRIFT_X_BEARER_TOKEN")?);
                format!("https://api.x.com/2/users/by/username/{target}?user.fields=public_metrics")
            }
        };
        let (status, bytes) = net::get_response(&url, header.as_deref())?;
        self.parse_response(status, &bytes)
    }

    pub(crate) fn parse_response(self, status: u32, bytes: &[u8]) -> Result<Profile, String> {
        match status {
            200..=299 => {}
            401..=403 => {
                return Err(
                    "API access denied. Check the credential, permissions, or quota.".into(),
                );
            }
            404 => return Err("Account not found.".into()),
            429 => return Err("Provider rate limit reached.".into()),
            other => {
                return Err(format!(
                    "Provider returned HTTP {other}. Check the account and API access."
                ));
            }
        }
        let data: Value =
            serde_json::from_slice(bytes).map_err(|_| "Invalid response from provider.")?;
        self.parse(&data)
    }

    fn parse(self, data: &Value) -> Result<Profile, String> {
        let (row, main, label, extra, extra_label) = match self {
            Self::GitHub => (data, "followers", "followers", "public_repos", "repos"),
            Self::GitHubContributions | Self::GitHubNotifications | Self::GitHubOverview => {
                unreachable!()
            }
            Self::Instagram => (
                &data["business_discovery"],
                "followers_count",
                "followers",
                "media_count",
                "posts",
            ),
            Self::Facebook if data["followers_count"].is_null() => {
                (data, "fan_count", "Page likes", "", "")
            }
            Self::Facebook => (
                data,
                "followers_count",
                "followers",
                "fan_count",
                "Page likes",
            ),
            Self::YouTube if data["items"][0]["statistics"]["hiddenSubscriberCount"] == true => {
                return Err("This channel hides its subscriber count.".into());
            }
            Self::YouTube => (
                &data["items"][0]["statistics"],
                "subscriberCount",
                "subscribers",
                "videoCount",
                "videos",
            ),
            Self::X => (
                &data["data"]["public_metrics"],
                "followers_count",
                "followers",
                "tweet_count",
                "posts",
            ),
        };
        let count = |key: &str| {
            row[key]
                .as_u64()
                .or_else(|| row[key].as_str()?.parse().ok())
        };
        Ok(Profile {
            calendar: None,
            summary: [None; 3],
            count: count(main).ok_or("Account not found or its count is unavailable.")?,
            label,
            detail: count(extra).map(|value| (value, extra_label)),
        })
    }
}

fn parse_github_json(status: u32, bytes: &[u8]) -> Result<Value, String> {
    match status {
        200 => {}
        429 => return Err("GitHub rate limit reached.".into()),
        _ => {
            return Err(format!(
                "GitHub returned HTTP {status}. Check the username or token permissions."
            ));
        }
    }
    serde_json::from_slice(bytes).map_err(|_| "Invalid GitHub response.".into())
}

fn github_json(path: &str, header: Option<&str>) -> Result<Value, String> {
    let (status, bytes) = net::get_response(&format!("https://api.github.com/{path}"), header)?;
    parse_github_json(status, &bytes)
}

fn github_unread(handle: &str) -> Result<u64, String> {
    let auth = bearer("GLASSDRIFT_GITHUB_TOKEN")?;
    let user = github_json("user", Some(&auth))?;
    if !user["login"]
        .as_str()
        .is_some_and(|login| login.eq_ignore_ascii_case(handle))
    {
        return Err("The GitHub token belongs to a different username.".into());
    }
    github_sum("notifications?all=false", 50, Some(&auth), |row| {
        row["unread"].as_bool().map(u64::from)
    })
}

fn github_sum(
    path: &str,
    per_page: usize,
    auth: Option<&str>,
    value: impl Fn(&Value) -> Option<u64>,
) -> Result<u64, String> {
    let mut total = 0u64;
    for page in 1..=20 {
        let data = github_json(&format!("{path}&per_page={per_page}&page={page}"), auth)?;
        let rows = data.as_array().ok_or("GitHub did not return a list.")?;
        for row in rows {
            total = total.saturating_add(value(row).ok_or("A GitHub count is unavailable.")?);
        }
        if rows.len() < per_page {
            return Ok(total);
        }
    }
    Err("The GitHub count exceeds the widget's page limit.".into())
}

fn github_overview(handle: &str, target: &str) -> Result<Profile, String> {
    let query = net::query(&format!("is:pr is:open author:{handle}"));
    let prs = github_json(&format!("search/issues?q={query}&per_page=1"), None)
        .ok()
        .and_then(|data| {
            (data["incomplete_results"] == false)
                .then(|| data["total_count"].as_u64())
                .flatten()
        });
    let stars = github_sum(
        &format!("users/{target}/repos?type=owner&sort=full_name"),
        100,
        None,
        |repo| repo["stargazers_count"].as_u64(),
    )
    .ok();
    let unread = github_unread(handle).ok();
    let summary = [unread, prs, stars];
    if summary.iter().all(Option::is_none) {
        return Err("GitHub overview is unavailable.".into());
    }
    Ok(Profile {
        calendar: None,
        summary,
        count: 0,
        label: "GitHub overview",
        detail: None,
    })
}

fn fetch_calendar(target: &str) -> Result<Profile, String> {
    let (status, body) = net::get_response(
        &format!("https://github.com/users/{target}/contributions"),
        None,
    )?;
    parse_calendar_response(status, &body)
}

fn parse_calendar_response(status: u32, body: &[u8]) -> Result<Profile, String> {
    match status {
        200 => parse_calendar(std::str::from_utf8(body).map_err(|_| "Invalid GitHub calendar.")?),
        404 => Err("GitHub account not found.".into()),
        429 => Err("GitHub rate limit reached.".into()),
        _ => Err(format!("GitHub returned HTTP {status}.")),
    }
}

fn parse_calendar(html: &str) -> Result<Profile, String> {
    fn attribute<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
        Some(tag.split_once(name)?.1.split_once('"')?.0)
    }
    let total = html
        .split_once("id=\"js-contribution-activity-description\"")
        .and_then(|(_, tail)| tail.split_once('>'))
        .and_then(|(_, tail)| tail.split_once("</h2>"))
        .and_then(|(heading, _)| heading.split_whitespace().next())
        .and_then(|number| number.replace(',', "").parse::<u64>().ok());
    let mut calendar = [[None; 7]; CALENDAR_WEEKS];
    for tag in html
        .split("<td")
        .skip(1)
        .filter_map(|tail| tail.split_once('>'))
    {
        let tag = tag.0;
        if attribute(tag, "data-date=\"").is_none() {
            continue;
        }
        if let Some((day, week)) = attribute(tag, "id=\"contribution-day-component-")
            .and_then(|id| id.split_once('-'))
            .and_then(|(day, week)| Some((day.parse::<usize>().ok()?, week.parse::<usize>().ok()?)))
            && let Some(cell) = calendar.get_mut(week).and_then(|week| week.get_mut(day))
            && let Some(level) =
                attribute(tag, "data-level=\"").and_then(|level| level.parse::<u8>().ok())
            && level <= 4
        {
            *cell = Some(level);
        }
    }
    let count = total
        .filter(|_| calendar.iter().flatten().any(Option::is_some))
        .ok_or("GitHub did not return a readable public contribution calendar.")?;
    let mut daily = [[None; 7]; CALENDAR_WEEKS];
    for tooltip in html.split("<tool-tip").skip(1) {
        let Some((tag, rest)) = tooltip.split_once('>') else {
            continue;
        };
        if let Some((week, day)) = attribute(tag, "for=\"contribution-day-component-")
            .and_then(|id| id.split_once('-'))
            .and_then(|(day, week)| Some((week.parse::<usize>().ok()?, day.parse::<usize>().ok()?)))
            && let Some(slot) = daily.get_mut(week).and_then(|week| week.get_mut(day))
            && let Some(text) = rest.split_whitespace().next()
        {
            *slot = if text == "No" {
                Some(0)
            } else {
                text.replace(',', "").parse::<u64>().ok()
            };
        }
    }
    let days: Vec<_> = calendar
        .iter()
        .flatten()
        .zip(daily.iter().flatten())
        .filter_map(|(level, count)| level.map(|_| *count))
        .collect();
    let today = days.last().copied().flatten();
    let week = days
        .iter()
        .rev()
        .take(7)
        .try_fold(0u64, |sum, day| Some(sum.saturating_add((*day)?)));
    let streak = today.and_then(|today| {
        let mut streak = 0;
        for day in days.iter().rev().skip(usize::from(today == 0)) {
            if (*day)? == 0 {
                break;
            }
            streak += 1;
        }
        Some(streak)
    });
    Ok(Profile {
        calendar: Some(std::sync::Arc::new(calendar)),
        summary: [today, week, streak],
        count,
        label: "contributions in the last year",
        detail: None,
    })
}

fn credential(name: &str) -> Result<String, String> {
    crate::credentials::get(&[name]).ok_or_else(|| crate::credentials::CONNECT_MESSAGE.into())
}

fn bearer(name: &str) -> Result<String, String> {
    Ok(format!("Authorization: Bearer {}", credential(name)?))
}

pub fn count(value: u64) -> String {
    for (base, suffix) in [(1_000_000_000, "B"), (1_000_000, "M"), (1_000, "K")] {
        if value >= base {
            return format!("{:.1}{suffix}", value as f64 / base as f64);
        }
    }
    value.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reads_provider_counts_and_preserves_zero() {
        for (provider, data, count, detail) in [
            (
                Provider::GitHub,
                json!({"followers": 0, "public_repos": 12}),
                0,
                (12, "repos"),
            ),
            (
                Provider::Instagram,
                json!({"business_discovery": {"followers_count": 10, "media_count": 2}}),
                10,
                (2, "posts"),
            ),
            (
                Provider::Facebook,
                json!({"followers_count": 50, "fan_count": 30}),
                50,
                (30, "Page likes"),
            ),
            (
                Provider::YouTube,
                json!({"items": [{"statistics": {"subscriberCount": "100", "videoCount": "4"}}]}),
                100,
                (4, "videos"),
            ),
            (
                Provider::X,
                json!({"data":{"public_metrics":{"followers_count": 4, "tweet_count": 8}}}),
                4,
                (8, "posts"),
            ),
        ] {
            let profile = provider.parse(&data).unwrap();
            assert_eq!(profile.count, count);
            assert_eq!(profile.detail, Some(detail));
        }
        let facebook = Provider::Facebook.parse(&json!({"fan_count": 0})).unwrap();
        assert_eq!(facebook.label, "Page likes");
        let hidden = json!({"items": [{"statistics": {"subscriberCount": "0", "hiddenSubscriberCount": true}}]});
        assert!(Provider::YouTube.parse(&hidden).is_err());
        assert!(Provider::X.parse(&json!({"errors": [{}]})).is_err());
    }

    #[test]
    fn handles_empty_data_and_malformed_json_for_each_provider() {
        for (provider, empty_body) in [
            (Provider::GitHub, br#"{}"#.as_slice()),
            (Provider::YouTube, br#"{"items": []}"#.as_slice()),
            (Provider::X, br#"{"data": {}}"#.as_slice()),
            (
                Provider::Instagram,
                br#"{"business_discovery": {}}"#.as_slice(),
            ),
            (Provider::Facebook, br#"{}"#.as_slice()),
        ] {
            let err = provider.parse_response(200, empty_body).err().unwrap();
            assert_eq!(err, "Account not found or its count is unavailable.");

            let malformed = provider.parse_response(200, b"{not json").err().unwrap();
            assert_eq!(malformed, "Invalid response from provider.");
        }
    }

    #[test]
    fn maps_rate_limit_and_error_statuses_without_leaking_tokens() {
        let secret = "ghp_super_secret_token_987654321";
        let leaky_body =
            format!(r#"{{"message":"Bad credentials for Bearer {secret}","token":"{secret}"}}"#);

        for provider in [
            Provider::GitHub,
            Provider::YouTube,
            Provider::X,
            Provider::Instagram,
            Provider::Facebook,
        ] {
            for (status, expected_phrase) in [
                (401, "API access denied"),
                (402, "API access denied"),
                (403, "API access denied"),
                (404, "Account not found"),
                (429, "rate limit"),
                (500, "HTTP 500"),
                (503, "HTTP 503"),
            ] {
                let err = provider
                    .parse_response(status, leaky_body.as_bytes())
                    .err()
                    .unwrap();
                assert!(
                    err.contains(expected_phrase),
                    "status {status} error was: {err}"
                );
                assert!(!err.contains(secret), "error leaked token: {err}");
                assert!(!err.contains("Bearer"), "error leaked auth header: {err}");
            }
        }

        for status in [401, 403, 404, 500] {
            let err = parse_github_json(status, leaky_body.as_bytes()).unwrap_err();
            assert!(err.contains(&format!("HTTP {status}")));
            assert!(!err.contains(secret));
        }
        let github_rate = parse_github_json(429, leaky_body.as_bytes()).unwrap_err();
        assert_eq!(github_rate, "GitHub rate limit reached.");
        assert!(!github_rate.contains(secret));
        assert_eq!(
            parse_github_json(200, b"invalid").unwrap_err(),
            "Invalid GitHub response."
        );
    }

    #[test]
    fn parses_github_contribution_calendar_and_error_responses() {
        let html = r#"
            <h2 id="js-contribution-activity-description">1,234 contributions in the last year</h2>
            <table>
              <td data-date="2026-12-16" id="contribution-day-component-0-0" data-level="1"></td>
              <td data-date="2026-12-17" id="contribution-day-component-1-0" data-level="3"></td>
              <td data-date="2026-12-18" id="contribution-day-component-2-0" data-level="2"></td>
            </table>
            <tool-tip for="contribution-day-component-0-0">No contributions on Dec 16.</tool-tip>
            <tool-tip for="contribution-day-component-1-0">4 contributions on Dec 17.</tool-tip>
            <tool-tip for="contribution-day-component-2-0">2 contributions on Dec 18.</tool-tip>
        "#;
        let profile = parse_calendar_response(200, html.as_bytes()).unwrap();
        assert_eq!(profile.count, 1234);
        assert_eq!(profile.summary, [Some(2), Some(6), Some(2)]);
        assert!(profile.calendar.is_some());

        assert_eq!(
            parse_calendar_response(200, b"<html></html>")
                .err()
                .unwrap(),
            "GitHub did not return a readable public contribution calendar."
        );
        assert_eq!(
            parse_calendar_response(200, &[0xff, 0xfe]).err().unwrap(),
            "Invalid GitHub calendar."
        );
        assert_eq!(
            parse_calendar_response(404, b"missing").err().unwrap(),
            "GitHub account not found."
        );
        assert_eq!(
            parse_calendar_response(429, b"secret_token_xyz")
                .err()
                .unwrap(),
            "GitHub rate limit reached."
        );
    }

    #[test]
    fn youtube_hidden_subscribers_and_handle_normalization_errors_are_readable() {
        let hidden =
            br#"{"items":[{"statistics":{"subscriberCount":"0","hiddenSubscriberCount":true}}]}"#;
        let err = Provider::YouTube.parse_response(200, hidden).err().unwrap();
        assert_eq!(err, "This channel hides its subscriber count.");

        assert_eq!(
            Provider::GitHub.normalize("   ").unwrap_err(),
            "Enter a valid username or channel identifier."
        );
        assert_eq!(Provider::X.normalize("@valid_user").unwrap(), "valid_user");
    }

    #[test]
    #[ignore = "requires network access to the public GitHub API"]
    fn fetches_public_github_overview_metrics() {
        let profile = Provider::GitHubOverview.fetch("octocat").unwrap();
        assert!(profile.summary[1].is_some());
        assert!(profile.summary[2].is_some_and(|stars| stars > 0));
    }

    #[test]
    #[ignore = "requires network access to GitHub"]
    fn fetches_live_github_contribution_calendar() {
        let profile = Provider::GitHubContributions.fetch("torvalds").unwrap();
        let graph = profile.calendar.unwrap();
        assert!(profile.count > 0);
        assert!(profile.summary.iter().all(Option::is_some));
        assert!(graph.iter().flatten().flatten().any(|level| *level > 0));
        assert!(graph.iter().flatten().flatten().count() >= 365);
    }

    #[test]
    #[ignore = "requires network access to the public GitHub API"]
    fn fetches_live_public_github_profile() {
        let profile = Provider::GitHub.fetch("@octocat").unwrap();
        assert!(profile.count > 0);
        assert!(profile.detail.is_some());
    }
}
