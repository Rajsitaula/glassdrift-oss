use crate::{
    ai_usage::Metric,
    net,
    widget_data::{
        DataResult, WidgetData, env_credential, local_override, parse_json_response, with_commas,
    },
    widgets::Widget,
};

pub fn parse_resend_response(status: u32, bytes: &[u8]) -> DataResult {
    let data = parse_json_response(status, bytes)?;
    let items = data["data"].as_array().map(Vec::as_slice).unwrap_or(&[]);
    if items.is_empty() {
        return Ok(WidgetData::no_data("Resend", "No recent emails"));
    }
    let delivered = items
        .iter()
        .filter(|e| {
            e["last_event"]
                .as_str()
                .is_some_and(|s| s.eq_ignore_ascii_case("delivered"))
        })
        .count();
    let bounced = items
        .iter()
        .filter(|e| {
            e["last_event"]
                .as_str()
                .is_some_and(|s| s.eq_ignore_ascii_case("bounced"))
        })
        .count();
    Ok(WidgetData::rows(vec![
        Metric::new("Emails", with_commas(items.len() as u64), "Recent"),
        Metric::new(
            "Delivered",
            with_commas(delivered as u64),
            &format!("{bounced} bounced"),
        ),
    ]))
}

pub fn parse_linear_response(status: u32, bytes: &[u8]) -> DataResult {
    let data = parse_json_response(status, bytes)?;
    if data["errors"]
        .as_array()
        .is_some_and(|errors| !errors.is_empty())
    {
        return Err("Linear returned an API error.".into());
    }
    let nodes = data["data"]["viewer"]["assignedIssues"]["nodes"]
        .as_array()
        .or_else(|| data["data"]["issues"]["nodes"].as_array())
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    if nodes.is_empty() {
        return Ok(WidgetData::no_data("Linear", "No open issues"));
    }
    let in_progress = nodes
        .iter()
        .filter(|i| {
            i["state"]["type"]
                .as_str()
                .is_some_and(|t| t.eq_ignore_ascii_case("started"))
        })
        .count();
    let next_id = nodes
        .first()
        .and_then(|i| i["identifier"].as_str())
        .unwrap_or("Issues");
    Ok(WidgetData::rows(vec![
        Metric::new("Assigned", with_commas(nodes.len() as u64), next_id),
        Metric::new("In progress", with_commas(in_progress as u64), "Linear"),
    ]))
}

pub fn parse_supabase_response(status: u32, bytes: &[u8]) -> DataResult {
    let data = parse_json_response(status, bytes)?;
    let projects = data.as_array().map(Vec::as_slice).unwrap_or(&[]);
    if projects.is_empty() {
        return Ok(WidgetData::no_data("Supabase", "No projects"));
    }
    let active = projects
        .iter()
        .filter(|p| {
            p["status"]
                .as_str()
                .is_some_and(|s| s.to_ascii_uppercase().starts_with("ACTIVE"))
        })
        .count();
    let region = projects
        .first()
        .and_then(|p| p["region"].as_str())
        .unwrap_or("Supabase");
    Ok(WidgetData::rows(vec![
        Metric::new("Projects", with_commas(projects.len() as u64), region),
        Metric::new("Active", with_commas(active as u64), "Healthy"),
    ]))
}

pub fn fetch_provider(widget: Widget) -> DataResult {
    if let Some(data) = local_override(widget) {
        return Ok(data);
    }
    match widget {
        Widget::Resend => {
            let Ok(key) = env_credential(&["GLASSDRIFT_RESEND_API_KEY"]) else {
                return Ok(WidgetData::connect(
                    "Resend",
                    crate::credentials::CONNECT_MESSAGE,
                ));
            };
            let (status, bytes) = net::get_response(
                "https://api.resend.com/emails",
                Some(&format!("Authorization: Bearer {key}")),
            )?;
            parse_resend_response(status, &bytes)
        }
        Widget::Linear => {
            let Ok(key) = env_credential(&["GLASSDRIFT_LINEAR_API_KEY"]) else {
                return Ok(WidgetData::connect(
                    "Linear",
                    crate::credentials::CONNECT_MESSAGE,
                ));
            };
            let body = br#"{"query":"{ viewer { assignedIssues(first: 50, filter: { state: { type: { nin: [\"completed\", \"canceled\"] } } }) { nodes { identifier state { type } } } } }"}"#;
            let (status, bytes) = net::post_json_response(
                "https://api.linear.app/graphql",
                Some(&format!("Authorization: {key}")),
                body,
            )?;
            parse_linear_response(status, &bytes)
        }
        Widget::Supabase => {
            let Ok(token) = env_credential(&["GLASSDRIFT_SUPABASE_ACCESS_TOKEN"]) else {
                return Ok(WidgetData::connect(
                    "Supabase",
                    crate::credentials::CONNECT_MESSAGE,
                ));
            };
            let (status, bytes) = net::get_response(
                "https://api.supabase.com/v1/projects",
                Some(&format!("Authorization: Bearer {token}")),
            )?;
            parse_supabase_response(status, &bytes)
        }
        _ => Err("Unsupported developer widget.".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resend_parses_success_empty_and_error() {
        let ok = parse_resend_response(
            200,
            br#"{"data":[{"last_event":"delivered"},{"last_event":"delivered"},{"last_event":"bounced"}]}"#,
        )
        .unwrap();
        assert_eq!(ok.rows[0].value, "3");
        assert_eq!(ok.rows[1].value, "2");
        assert!(ok.rows[1].detail.contains("1 bounced"));

        let empty = parse_resend_response(200, br#"{"data":[]}"#).unwrap();
        assert_eq!(empty.rows[0].value, "No data");

        let err = parse_resend_response(401, b"re_secret_123").unwrap_err();
        assert!(!err.contains("re_secret_123"));
    }

    #[test]
    fn linear_parses_success_empty_and_error() {
        let ok = parse_linear_response(
            200,
            br#"{"data":{"viewer":{"assignedIssues":{"nodes":[{"identifier":"GD-12","state":{"type":"started"}},{"identifier":"GD-15","state":{"type":"unstarted"}}]}}}}"#,
        )
        .unwrap();
        assert_eq!(ok.rows[0].value, "2");
        assert_eq!(ok.rows[0].detail, "GD-12");
        assert_eq!(ok.rows[1].value, "1");

        let empty = parse_linear_response(
            200,
            br#"{"data":{"viewer":{"assignedIssues":{"nodes":[]}}}}"#,
        )
        .unwrap();
        assert_eq!(empty.rows[0].value, "No data");

        assert!(parse_linear_response(200, br#"{"errors":[{"message":"bad"}]}"#).is_err());
        assert!(parse_linear_response(401, b"unauthorized").is_err());
    }

    #[test]
    fn supabase_parses_success_empty_and_error() {
        let ok = parse_supabase_response(
            200,
            br#"[{"name":"prod","region":"us-east-1","status":"ACTIVE_HEALTHY"},{"name":"dev","region":"us-east-1","status":"INACTIVE"}]"#,
        )
        .unwrap();
        assert_eq!(ok.rows[0].value, "2");
        assert_eq!(ok.rows[1].value, "1");

        let empty = parse_supabase_response(200, br#"[]"#).unwrap();
        assert_eq!(empty.rows[0].value, "No data");

        assert!(parse_supabase_response(403, b"denied").is_err());
    }
}
