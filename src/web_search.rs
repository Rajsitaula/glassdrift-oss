//! Search-engine prefixes adapted from Smooth's GPL-3.0-only search module.

pub fn shortcut(query: &str) -> Option<(&'static str, String)> {
    let (key, rest) = query.trim().split_once(' ')?;
    let rest = rest.trim();
    if rest.is_empty() {
        return None;
    }
    let (name, base) = match key.to_lowercase().as_str() {
        "yt" => ("YouTube", "https://www.youtube.com/results?search_query="),
        "gh" => ("GitHub", "https://github.com/search?q="),
        "wiki" | "w" => ("Wikipedia", "https://en.wikipedia.org/w/index.php?search="),
        "maps" => ("Google Maps", "https://www.google.com/maps/search/"),
        "so" => ("Stack Overflow", "https://stackoverflow.com/search?q="),
        "crates" => ("crates.io", "https://crates.io/search?q="),
        _ => return None,
    };
    Some((name, format!("{base}{}", encode(rest))))
}

fn encode(text: &str) -> String {
    text.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

pub fn address(query: &str) -> Option<String> {
    let q = query.trim();
    if q.contains(char::is_whitespace) {
        return None;
    }
    if ["https://", "http://"]
        .iter()
        .any(|s| q.get(..s.len()).is_some_and(|b| b.eq_ignore_ascii_case(s)))
    {
        return (q.len() > 10).then(|| q.to_string());
    }
    let host = q.split(['/', '?', '#']).next()?;
    let (host, port) = host.split_once(':').unwrap_or((host, "443"));
    let tld = host.rsplit('.').next()?.to_ascii_lowercase();
    let known = [
        "com", "org", "net", "io", "dev", "pl", "eu", "de", "uk", "app", "ai", "gg", "tv", "me",
        "co", "gov", "edu", "xyz", "rs",
    ];
    (host.contains('.')
        && !host.starts_with('.')
        && !host.contains('@')
        && port.parse::<u16>().is_ok()
        && known.contains(&tld.as_str()))
    .then(|| format!("https://{q}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shortcuts_encode_queries_and_accept_real_addresses_only() {
        assert_eq!(
            shortcut("yt lo-fi mix").unwrap().1,
            "https://www.youtube.com/results?search_query=lo-fi%20mix"
        );
        assert!(shortcut("unknown query").is_none());
        assert_eq!(
            address("example.com/docs").as_deref(),
            Some("https://example.com/docs")
        );
        assert!(address("notes.txt").is_none());
        assert!(address("example.com/path with spaces").is_none());
    }
}
