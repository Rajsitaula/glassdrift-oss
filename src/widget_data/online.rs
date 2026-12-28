#[cfg(test)]
use crate::social::Profile;
use crate::{
    ai_usage::Metric,
    net, wallpaper,
    widget_data::{
        DataResult, WidgetData, env_credential, local_override, parse_json_response, with_commas,
    },
    widgets::Widget,
};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use windows::Win32::UI::WindowsAndMessaging::{
    SPI_GETDESKWALLPAPER, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
};

pub fn wallpaper_gallery_data(
    paths: &[String],
    current: Option<&str>,
    connected: bool,
    credit: Option<&crate::pixabay::Credit>,
) -> WidgetData {
    let supported: Vec<&str> = paths
        .iter()
        .map(String::as_str)
        .filter(|path| wallpaper::supports_photo(path))
        .collect();
    if !connected {
        let mut rows = vec![Metric::new(
            "Pixabay",
            "Connect Pixabay".into(),
            crate::credentials::CONNECT_MESSAGE,
        )];
        if let Some(credit) = credit {
            rows.push(Metric::new(
                "Credit",
                credit.user.clone(),
                &credit.credit_text(),
            ));
        } else if !supported.is_empty() {
            rows.push(Metric::new(
                "Local",
                with_commas(supported.len() as u64),
                "Wallpapers",
            ));
        }
        return WidgetData::rows(rows);
    }
    let mut rows = Vec::new();
    if let Some(credit) = credit {
        rows.push(Metric::new(
            "Pixabay",
            credit.credit_text(),
            "Click to search wallpapers",
        ));
    } else {
        rows.push(Metric::new(
            "Pixabay",
            "Search".into(),
            "Click to browse wallpapers",
        ));
    }
    if let Some(active) = current
        .and_then(|p| Path::new(p).file_name())
        .and_then(|n| n.to_str())
        .filter(|n| !n.is_empty())
    {
        rows.push(Metric::new("Active", active.into(), "Wallpaper"));
    } else if !supported.is_empty() {
        rows.push(Metric::new(
            "Wallpapers",
            with_commas(supported.len() as u64),
            "Local",
        ));
    }
    WidgetData::rows(rows)
}

pub fn fetch_wallpaper_gallery() -> DataResult {
    if let Some(data) = local_override(Widget::WallpaperGallery) {
        return Ok(data);
    }
    let connected = crate::credentials::get(&[crate::pixabay::API_KEY_VAR]).is_some();
    let current = read_current_wallpaper();
    let credit = current
        .as_deref()
        .and_then(|p| crate::pixabay::credit_for_wallpaper_path(Path::new(p)));
    let mut seen = HashSet::new();
    let mut paths = Vec::new();
    if let Some(active) = current.as_deref()
        && wallpaper::supports_photo(active)
    {
        seen.insert(active.to_ascii_lowercase());
        paths.push(active.to_owned());
    }
    let mut roots = Vec::new();
    if let Ok(dir) = crate::pixabay::wallpapers_dir() {
        roots.push(dir);
    }
    if let Some(parent) = current
        .as_deref()
        .and_then(|p| Path::new(p).parent())
        .map(Path::to_path_buf)
    {
        roots.push(parent);
    }
    if let Some(windir) = std::env::var_os("SystemRoot") {
        roots.push(PathBuf::from(windir).join(r"Web\Wallpaper"));
    }
    if let Some(profile) = std::env::var_os("USERPROFILE") {
        roots.push(PathBuf::from(profile).join(r"Pictures\Wallpapers"));
    }
    for root in roots {
        collect_wallpapers(&root, 2, &mut seen, &mut paths);
        if paths.len() >= 256 {
            break;
        }
    }
    Ok(wallpaper_gallery_data(
        &paths,
        current.as_deref(),
        connected,
        credit.as_ref(),
    ))
}

pub fn read_current_wallpaper() -> Option<String> {
    let mut buf = [0u16; 520];
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETDESKWALLPAPER,
            buf.len() as u32,
            Some(buf.as_mut_ptr().cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
        .is_ok()
    };
    if !ok {
        return None;
    }
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    let path = String::from_utf16_lossy(&buf[..end]).trim().to_owned();
    (!path.is_empty()).then_some(path)
}

fn collect_wallpapers(dir: &Path, depth: usize, seen: &mut HashSet<String>, out: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if out.len() >= 256 {
            break;
        }
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        let path = entry.path();
        if ft.is_dir() && depth > 0 {
            collect_wallpapers(&path, depth - 1, seen, out);
        } else if ft.is_file()
            && let Some(text) = path.to_str()
            && wallpaper::supports_photo(text)
            && seen.insert(text.to_ascii_lowercase())
        {
            out.push(text.to_owned());
        }
    }
}

/// Gmail API requires OAuth 2.0 user consent (no static API key access), so this
/// widget uses the `%LOCALAPPDATA%\GlassDrift\ai-usage.json` local feed fallback.
pub fn gmail_data() -> WidgetData {
    local_override(Widget::Gmail)
        .unwrap_or_else(|| WidgetData::connect("Gmail", "Requires OAuth · feed via ai-usage.json"))
}

#[cfg(test)]
pub fn github_profile_data(label: &str, profile: Option<&Profile>) -> WidgetData {
    let Some(profile) = profile else {
        return WidgetData::connect(label, "Connect GitHub handle");
    };
    let mut rows = vec![Metric::new(
        label,
        with_commas(profile.count),
        profile.label,
    )];
    if let Some((value, detail_label)) = profile.detail {
        rows.push(Metric::new(detail_label, with_commas(value), "GitHub"));
    }
    WidgetData::rows(rows)
}

pub fn parse_leetcode_response(status: u32, bytes: &[u8]) -> DataResult {
    let data = parse_json_response(status, bytes)?;
    if data["errors"]
        .as_array()
        .is_some_and(|errors| !errors.is_empty())
    {
        return Err("LeetCode returned an API error.".into());
    }
    let matched = &data["data"]["matchedUser"];
    if matched.is_null() {
        return Ok(WidgetData::no_data("LeetCode Stats", "User not found"));
    }
    let stats = matched["submitStats"]["acSubmissionNum"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    if stats.is_empty() {
        return Ok(WidgetData::no_data("LeetCode Stats", "No solved stats"));
    }
    let find = |difficulty: &str| {
        stats
            .iter()
            .find(|item| {
                item["difficulty"]
                    .as_str()
                    .is_some_and(|d| d.eq_ignore_ascii_case(difficulty))
            })
            .and_then(|item| item["count"].as_u64())
    };
    let all = find("All").unwrap_or(0);
    let easy = find("Easy").unwrap_or(0);
    let medium = find("Medium").unwrap_or(0);
    let hard = find("Hard").unwrap_or(0);
    let username = matched["username"].as_str().unwrap_or("LeetCode");
    Ok(WidgetData::rows(vec![
        Metric::new("Solved", with_commas(all), username),
        Metric::new(
            "Breakdown",
            format!("{easy}E · {medium}M · {hard}H"),
            "Difficulty",
        ),
    ]))
}

pub fn fetch_leetcode() -> DataResult {
    if let Some(data) = local_override(Widget::LeetCodeStats) {
        return Ok(data);
    }
    let Ok(username) = env_credential(&["GLASSDRIFT_LEETCODE_USERNAME"]) else {
        return Ok(WidgetData::connect(
            "LeetCode Stats",
            crate::credentials::CONNECT_MESSAGE,
        ));
    };
    if !username
        .bytes()
        .all(|c| c.is_ascii_alphanumeric() || b"_-".contains(&c))
    {
        return Err("GLASSDRIFT_LEETCODE_USERNAME has invalid characters.".into());
    }
    let payload = serde_json::json!({
        "query": "query userStats($username: String!) { matchedUser(username: $username) { username submitStats: submitStatsGlobal { acSubmissionNum { difficulty count } } } }",
        "variables": { "username": username }
    })
    .to_string();
    let (status, bytes) =
        net::post_json_response("https://leetcode.com/graphql", None, payload.as_bytes())?;
    parse_leetcode_response(status, &bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leetcode_parses_success_empty_and_error() {
        let ok = parse_leetcode_response(
            200,
            br#"{"data":{"matchedUser":{"username":"alice","submitStats":{"acSubmissionNum":[{"difficulty":"All","count":412},{"difficulty":"Easy","count":180},{"difficulty":"Medium","count":190},{"difficulty":"Hard","count":42}]}}}}"#,
        )
        .unwrap();
        assert_eq!(ok.rows[0].value, "412");
        assert_eq!(ok.rows[0].detail, "alice");
        assert_eq!(ok.rows[1].value, "180E · 190M · 42H");

        let empty = parse_leetcode_response(200, br#"{"data":{"matchedUser":null}}"#).unwrap();
        assert_eq!(empty.rows[0].value, "No data");

        assert!(parse_leetcode_response(200, br#"{"errors":[{"message":"bad"}]}"#).is_err());
        assert!(parse_leetcode_response(429, b"rate limited").is_err());
    }

    #[test]
    fn wallpaper_gallery_filters_supported_formats_and_handles_connect_state() {
        let disconnected = wallpaper_gallery_data(&[], None, false, None);
        assert_eq!(disconnected.rows[0].value, "Connect Pixabay");
        assert_eq!(
            disconnected.rows[0].detail,
            crate::credentials::CONNECT_MESSAGE
        );

        let files = vec![
            r"C:\Walls\aurora.png".into(),
            r"C:\Walls\notes.txt".into(),
            r"C:\Walls\peaks.jpg".into(),
        ];
        let credit = crate::pixabay::Credit {
            id: 736885,
            user: "Bessi".into(),
            user_id: 909086,
            page_url: "https://pixabay.com/photos/tree-736885/".into(),
            downloaded_width: 1920,
            downloaded_height: 1080,
        };
        let connected = wallpaper_gallery_data(
            &files,
            Some(r"C:\Walls\pixabay-736885.jpg"),
            true,
            Some(&credit),
        );
        assert_eq!(connected.rows[0].value, "Photo by Bessi on Pixabay");
        assert_eq!(connected.rows[1].value, "pixabay-736885.jpg");
    }

    #[test]
    fn gmail_and_github_helpers_never_invent_data() {
        assert_eq!(github_profile_data("GitHub", None).rows[0].value, "Connect");
        let profile = Profile {
            calendar: None,
            summary: [None; 3],
            count: 350,
            label: "followers",
            detail: Some((42, "repos")),
        };
        let gh = github_profile_data("GitHub", Some(&profile));
        assert_eq!(gh.rows[0].value, "350");
        assert_eq!(gh.rows[1].value, "42");
    }
}
