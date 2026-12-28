//! Window matching adapted from Smooth's search ranking (GPL-3.0-only).
//! Modified for GlassDrift. See THIRD_PARTY_NOTICES.md.

use crate::apps::{App, OpenWindow};
use crate::panel::Row;

pub fn query(raw: &str) -> Option<&str> {
    let (scope, query) = raw.trim_start().split_once(':')?;
    scope.eq_ignore_ascii_case("windows").then(|| query.trim())
}

pub fn rows(query: &str, windows: &[OpenWindow], catalog: &[App]) -> Vec<Row> {
    let explorer = crate::apps::default_pins().remove(0);
    let mut matches: Vec<_> = windows
        .iter()
        .filter_map(|window| {
            let name = window
                .application(catalog, &explorer)
                .map_or_else(|| "Window".to_owned(), |app| app.name);
            // Smooth checks both names. Preserve z-order for equally ranked windows.
            let relevance = if query.is_empty() {
                0
            } else {
                score(query, &name).max(score(query, &window.title))?
            };
            Some((relevance, window, name))
        })
        .collect();
    matches.sort_by_key(|(rank, _, _)| std::cmp::Reverse(*rank));
    matches
        .into_iter()
        .take(9)
        .map(|(_, window, name)| Row::Window {
            window: window.clone(),
            name,
        })
        .collect()
}

fn fold(c: char) -> char {
    match c.to_lowercase().next().unwrap_or(c) {
        'ą' | 'á' | 'à' | 'â' | 'ä' | 'ã' | 'å' | 'ă' => 'a',
        'ć' | 'ç' | 'č' => 'c',
        'ď' | 'đ' => 'd',
        'ę' | 'é' | 'è' | 'ê' | 'ë' | 'ě' => 'e',
        'í' | 'ì' | 'î' | 'ï' => 'i',
        'ł' | 'ľ' | 'ĺ' => 'l',
        'ń' | 'ñ' | 'ň' => 'n',
        'ó' | 'ò' | 'ô' | 'ö' | 'õ' | 'ø' | 'ő' => 'o',
        'ř' | 'ŕ' => 'r',
        'ś' | 'š' | 'ß' | 'ș' | 'ş' => 's',
        'ť' | 'ț' | 'ţ' => 't',
        'ú' | 'ù' | 'û' | 'ü' | 'ů' | 'ű' => 'u',
        'ź' | 'ż' | 'ž' => 'z',
        'ý' | 'ÿ' => 'y',
        c => c,
    }
}

/// Higher is better; `None` when `query` does not match. Every query word must match somewhere.
fn score(query: &str, name: &str) -> Option<i32> {
    let name: Vec<char> = name.chars().collect();
    let low: Vec<char> = name.iter().map(|&c| fold(c)).collect();
    let start = |i: usize| {
        i == 0
            || !low[i - 1].is_alphanumeric()
            || (name[i].is_uppercase() && name[i - 1].is_lowercase())
            || (low[i].is_ascii_digit() && !low[i - 1].is_ascii_digit())
    };
    let mut total = 0;
    let mut any = false;
    for word in query.split_whitespace() {
        any = true;
        let q: Vec<char> = word.chars().map(fold).collect();
        total += word_score(&q, &low, &start)?;
    }
    any.then_some(total - (low.len() as i32) / 4)
}

fn word_score(q: &[char], low: &[char], start: &dyn Fn(usize) -> bool) -> Option<i32> {
    let n = q.len();
    if n > low.len() {
        return None;
    }
    let mut best: Option<i32> = None;
    for i in 0..=low.len() - n {
        if low[i..i + n] == *q {
            let s = if i == 0 && n == low.len() {
                1000
            } else if i == 0 {
                800
            } else if start(i) {
                600
            } else {
                300 - i.min(40) as i32
            };
            best = best.max(Some(s + n as i32 * 4));
        }
    }
    if best.is_some() {
        return best;
    }
    // Initials: "vsc" finds Visual Studio Code.
    let initials: Vec<char> = (0..low.len())
        .filter(|&i| low[i].is_alphanumeric() && start(i))
        .map(|i| low[i])
        .collect();
    if n >= 2 && initials.starts_with(q) {
        return Some(500 + n as i32 * 4);
    }
    // Letters in order, starting at a word, without big holes.
    if n < 3 {
        return None;
    }
    (0..low.len())
        .filter(|&i| low[i] == q[0] && start(i))
        .filter_map(|s| {
            let (mut at, mut gaps) = (s, 0i32);
            for &c in &q[1..] {
                let next = low[at + 1..].iter().position(|&x| x == c)?;
                gaps += next as i32;
                at += next + 1;
            }
            (gaps <= n as i32).then_some(200 - gaps * 15)
        })
        .max()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_scope_is_case_insensitive_and_preserves_other_searches() {
        assert_eq!(query(" WINDOWS: draft "), Some("draft"));
        assert_eq!(query("windows:"), Some(""));
        assert_eq!(query("files: windows"), None);
        assert_eq!(query(r"C:\\Windows"), None);
    }

    #[test]
    fn matches_accented_titles_and_app_initials() {
        assert!(score("priklad", "Příklad • Notepad").is_some());
        assert!(score("vsc", "Visual Studio Code").is_some());
        assert!(score("quarterly figures", "Quarterly figures.xlsx").is_some());
        assert!(score("quarterly calendar", "Quarterly figures.xlsx").is_none());
    }
}
