use crate::{
    ai_usage::Metric,
    apps::App,
    resource_data::Drive,
    widget_data::{WidgetData, system::format_bytes, with_commas},
};
use windows::Win32::UI::Shell::{SHQUERYRBINFO, SHQueryRecycleBinW};
use windows::core::PCWSTR;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RecycleBinStatus {
    pub items: u64,
    pub bytes: u64,
}

pub fn apps_summary(installed: &[App], pinned: &[App]) -> WidgetData {
    if installed.is_empty() && pinned.is_empty() {
        return WidgetData::no_data("Apps", "No apps indexed");
    }
    WidgetData::rows(vec![
        Metric::new("Apps", with_commas(installed.len() as u64), "Installed"),
        Metric::new("Pinned", with_commas(pinned.len() as u64), "On dock"),
    ])
}

pub fn recently_opened_data(recent_apps: &[App], recent_docs: &[App]) -> WidgetData {
    let mut rows = Vec::new();
    for item in recent_apps.iter().take(2) {
        rows.push(Metric::new("App", item.name.clone(), "Recent"));
    }
    if let Some(doc) = recent_docs.first() {
        rows.push(Metric::new("File", doc.name.clone(), "Recent"));
    }
    if rows.is_empty() {
        WidgetData::no_data("Recently Opened", "No recent items")
    } else {
        WidgetData::rows(rows)
    }
}

pub fn recycle_bin_data(status: Option<RecycleBinStatus>) -> WidgetData {
    let Some(status) = status else {
        return WidgetData::no_data("Recycle Bin", "Unavailable");
    };
    if status.items == 0 {
        WidgetData::rows(vec![Metric::new("Recycle Bin", "Empty".into(), "0 B")])
    } else {
        WidgetData::rows(vec![Metric::new(
            "Recycle Bin",
            format!("{} items", with_commas(status.items)),
            &format_bytes(status.bytes),
        )])
    }
}

pub fn search_data(shortcut_label: &str, indexed_apps: usize) -> WidgetData {
    let shortcut = if shortcut_label.trim().is_empty() {
        "Quick Access"
    } else {
        shortcut_label.trim()
    };
    WidgetData::rows(vec![
        Metric::new("Search", shortcut.into(), "Launcher"),
        Metric::new("Indexed", with_commas(indexed_apps as u64), "Apps"),
    ])
}

pub fn commands_data(actions: &[App]) -> WidgetData {
    if actions.is_empty() {
        return WidgetData::no_data("Commands", "No commands");
    }
    let first = actions[0].name.as_str();
    WidgetData::rows(vec![
        Metric::new("Commands", with_commas(actions.len() as u64), "Available"),
        Metric::new("Featured", first.into(), "Action"),
    ])
}

pub fn storage_data(drives: &[Drive]) -> WidgetData {
    let rows: Vec<Metric> = drives
        .iter()
        .filter(|d| d.total > 0)
        .take(3)
        .map(|d| {
            let used = d.total.saturating_sub(d.free);
            let pct = ((used as f64 / d.total as f64) * 100.0)
                .clamp(0.0, 100.0)
                .round() as u8;
            Metric::with_percent(
                &d.name,
                format!("{} free", format_bytes(d.free)),
                &format!("of {}", format_bytes(d.total)),
                pct,
            )
        })
        .collect();
    if rows.is_empty() {
        WidgetData::no_data("Storage", "No drives detected")
    } else {
        WidgetData::rows(rows)
    }
}

pub fn screenshot_capture_data() -> WidgetData {
    WidgetData::rows(vec![Metric::new(
        "Screenshot",
        "Win+Shift+S".into(),
        "Capture screen",
    )])
}

// --- Isolated Windows Shell helper (not run on Windows during Pi builds) ---

pub fn read_recycle_bin() -> Option<RecycleBinStatus> {
    let mut info = SHQUERYRBINFO {
        cbSize: std::mem::size_of::<SHQUERYRBINFO>() as u32,
        ..Default::default()
    };
    unsafe { SHQueryRecycleBinW(PCWSTR::null(), &mut info).ok()? };
    Some(RecycleBinStatus {
        items: info.i64NumItems.max(0) as u64,
        bytes: info.i64Size.max(0) as u64,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apps;

    #[test]
    fn apps_recent_and_commands_handle_populated_and_empty_lists() {
        assert_eq!(apps_summary(&[], &[]).rows[0].value, "No data");
        assert_eq!(recently_opened_data(&[], &[]).rows[0].value, "No data");
        assert_eq!(commands_data(&[]).rows[0].value, "No data");

        let actions = apps::actions();
        let summary = apps_summary(&actions, &actions[..2]);
        assert_eq!(summary.rows[0].value, "11");
        assert_eq!(summary.rows[1].value, "2");

        let recent = recently_opened_data(&actions[..1], &actions[1..2]);
        assert_eq!(recent.rows.len(), 2);
        assert_eq!(recent.rows[0].value, "Windows Settings");

        let cmds = commands_data(&actions);
        assert_eq!(cmds.rows[0].value, "11");
    }

    #[test]
    fn recycle_bin_storage_search_and_screenshot_format_cleanly() {
        assert_eq!(recycle_bin_data(None).rows[0].value, "No data");
        assert_eq!(
            recycle_bin_data(Some(RecycleBinStatus { items: 0, bytes: 0 })).rows[0].value,
            "Empty"
        );
        let full = recycle_bin_data(Some(RecycleBinStatus {
            items: 12,
            bytes: 5 * 1024 * 1024,
        }));
        assert_eq!(full.rows[0].value, "12 items");
        assert_eq!(full.rows[0].detail, "5 MB");

        assert_eq!(storage_data(&[]).rows[0].value, "No data");
        let drives = vec![Drive {
            name: "C:".into(),
            free: 250 * 1024 * 1024 * 1024,
            total: 1000 * 1024 * 1024 * 1024,
        }];
        let st = storage_data(&drives);
        assert_eq!(st.rows[0].label, "C:");
        assert_eq!(st.rows[0].percent, Some(75));

        assert_eq!(search_data("Ctrl+Alt+Space", 42).rows[1].value, "42");
        assert_eq!(screenshot_capture_data().rows[0].value, "Win+Shift+S");
    }
}
