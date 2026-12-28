use crate::{
    agenda::Entry,
    ai_usage::{self, Metric},
    net,
    widget_data::{DataResult, WidgetData, local_override, parse_json_response},
    widgets::Widget,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PomodoroPhase {
    Work,
    Break,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PomodoroState {
    pub work_secs: u32,
    pub break_secs: u32,
    pub phase: PomodoroPhase,
    pub remaining_secs: u32,
    pub completed: u32,
    pub running: bool,
}

impl Default for PomodoroState {
    fn default() -> Self {
        Self::new(25 * 60, 5 * 60)
    }
}

impl PomodoroState {
    pub fn new(work_secs: u32, break_secs: u32) -> Self {
        let work_secs = work_secs.max(60);
        let break_secs = break_secs.max(60);
        Self {
            work_secs,
            break_secs,
            phase: PomodoroPhase::Work,
            remaining_secs: work_secs,
            completed: 0,
            running: false,
        }
    }

    pub fn toggle(&mut self) {
        self.running = !self.running;
    }

    pub fn reset(&mut self) {
        self.running = false;
        self.phase = PomodoroPhase::Work;
        self.remaining_secs = self.work_secs;
    }

    pub fn tick(&mut self, elapsed_secs: u32) {
        if !self.running || elapsed_secs == 0 {
            return;
        }
        let mut left = elapsed_secs;
        while left > 0 {
            if left < self.remaining_secs {
                self.remaining_secs -= left;
                return;
            }
            left -= self.remaining_secs;
            match self.phase {
                PomodoroPhase::Work => {
                    self.completed = self.completed.saturating_add(1);
                    self.phase = PomodoroPhase::Break;
                    self.remaining_secs = self.break_secs;
                }
                PomodoroPhase::Break => {
                    self.phase = PomodoroPhase::Work;
                    self.remaining_secs = self.work_secs;
                }
            }
        }
    }

    pub fn to_widget_data(&self) -> WidgetData {
        let total = match self.phase {
            PomodoroPhase::Work => self.work_secs,
            PomodoroPhase::Break => self.break_secs,
        };
        let elapsed = total.saturating_sub(self.remaining_secs);
        let percent = if total > 0 {
            ((u64::from(elapsed) * 100) / u64::from(total)).min(100) as u8
        } else {
            0
        };
        let label = match self.phase {
            PomodoroPhase::Work => "Focus",
            PomodoroPhase::Break => "Break",
        };
        let state = if self.running { "Running" } else { "Paused" };
        WidgetData::rows(vec![
            Metric::with_percent(label, format_mm_ss(self.remaining_secs), state, percent),
            Metric::new("Sessions", self.completed.to_string(), "Completed"),
        ])
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CountdownTimer {
    pub duration_secs: u32,
    pub remaining_secs: u32,
    pub running: bool,
}

impl Default for CountdownTimer {
    fn default() -> Self {
        Self::new(5 * 60)
    }
}

impl CountdownTimer {
    pub fn new(duration_secs: u32) -> Self {
        Self {
            duration_secs,
            remaining_secs: duration_secs,
            running: false,
        }
    }

    pub fn toggle(&mut self) {
        if self.remaining_secs == 0 {
            self.remaining_secs = self.duration_secs;
        }
        self.running = !self.running;
    }

    pub fn reset(&mut self) {
        self.running = false;
        self.remaining_secs = self.duration_secs;
    }

    pub fn tick(&mut self, elapsed_secs: u32) {
        if !self.running {
            return;
        }
        self.remaining_secs = self.remaining_secs.saturating_sub(elapsed_secs);
        if self.remaining_secs == 0 {
            self.running = false;
        }
    }

    pub fn finished(&self) -> bool {
        self.duration_secs > 0 && self.remaining_secs == 0
    }

    pub fn to_widget_data(&self) -> WidgetData {
        if self.duration_secs == 0 {
            return WidgetData::no_data("Timer", "Set a countdown duration");
        }
        let elapsed = self.duration_secs.saturating_sub(self.remaining_secs);
        let percent = ((u64::from(elapsed) * 100) / u64::from(self.duration_secs)).min(100) as u8;
        let detail = if self.finished() {
            "Done"
        } else if self.running {
            "Running"
        } else {
            "Paused"
        };
        WidgetData::rows(vec![Metric::with_percent(
            "Timer",
            format_mm_ss(self.remaining_secs),
            detail,
            percent,
        )])
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TodoItem {
    pub text: String,
    pub done: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TodoList {
    pub items: Vec<TodoItem>,
}

impl TodoList {
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn add(&mut self, text: &str) -> bool {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return false;
        }
        self.items.push(TodoItem {
            text: trimmed.to_owned(),
            done: false,
        });
        true
    }

    #[allow(dead_code)] // Covered by tests; the dock has no per-item UI yet.
    pub fn toggle(&mut self, index: usize) -> bool {
        if let Some(item) = self.items.get_mut(index) {
            item.done = !item.done;
            true
        } else {
            false
        }
    }

    #[allow(dead_code)] // Covered by tests; the dock has no per-item UI yet.
    pub fn remove(&mut self, index: usize) -> bool {
        if index < self.items.len() {
            self.items.remove(index);
            true
        } else {
            false
        }
    }

    pub fn completed_count(&self) -> usize {
        self.items.iter().filter(|item| item.done).count()
    }

    /// Removes every completed todo and returns how many were removed.
    pub fn clear_completed(&mut self) -> usize {
        let before = self.items.len();
        self.items.retain(|item| !item.done);
        before - self.items.len()
    }

    /// Marks the first pending todo as done.
    pub fn complete_next(&mut self) -> bool {
        if let Some(item) = self.items.iter_mut().find(|item| !item.done) {
            item.done = true;
            true
        } else {
            false
        }
    }

    pub fn to_widget_data(&self) -> WidgetData {
        if self.items.is_empty() {
            return WidgetData::no_data("Todos", "No tasks yet");
        }
        let done = self.completed_count();
        let total = self.items.len();
        let percent = ((done * 100) / total).min(100) as u8;
        let mut rows = vec![Metric::with_percent(
            "Todos",
            format!("{done}/{total}"),
            "Completed",
            percent,
        )];
        for item in self.items.iter().filter(|item| !item.done).take(2) {
            rows.push(Metric::new("Next", item.text.clone(), "Pending"));
        }
        WidgetData::rows(rows)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotesState {
    pub entries: Vec<String>,
}

impl NotesState {
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn add(&mut self, text: &str) -> bool {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return false;
        }
        self.entries.push(trimmed.to_owned());
        true
    }

    pub fn update(&mut self, index: usize, text: &str) -> bool {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return false;
        }
        if let Some(slot) = self.entries.get_mut(index) {
            *slot = trimmed.to_owned();
            true
        } else {
            false
        }
    }

    #[allow(dead_code)] // Covered by tests; the dock has no per-item UI yet.
    pub fn remove(&mut self, index: usize) -> bool {
        if index < self.entries.len() {
            self.entries.remove(index);
            true
        } else {
            false
        }
    }

    pub fn to_widget_data(&self) -> WidgetData {
        if self.entries.is_empty() {
            return WidgetData::no_data("Notes", "No notes saved");
        }
        let rows = self
            .entries
            .iter()
            .take(3)
            .enumerate()
            .map(|(i, note)| Metric::new(&format!("Note {}", i + 1), note.clone(), ""))
            .collect();
        WidgetData::rows(rows)
    }
}

pub fn day_timeline(entries: &[Entry], today: u32, hour: u8, minute: u8) -> WidgetData {
    let elapsed_minutes = u32::from(hour.min(23)) * 60 + u32::from(minute.min(59));
    let percent = ((elapsed_minutes * 100) / (24 * 60)).min(100) as u8;
    let mut today_entries: Vec<&Entry> =
        entries.iter().filter(|entry| entry.date == today).collect();
    today_entries.sort_by(|a, b| {
        (a.time != "All day", &a.time, &a.title).cmp(&(b.time != "All day", &b.time, &b.title))
    });
    let mut rows = vec![Metric::with_percent(
        "Day",
        format!("{percent}%"),
        &format!("{} events today", today_entries.len()),
        percent,
    )];
    for entry in today_entries.into_iter().take(2) {
        rows.push(Metric::new(&entry.time, entry.title.clone(), &entry.kind));
    }
    WidgetData::rows(rows)
}

pub fn calendar_summary(entries: &[Entry], today: u32) -> WidgetData {
    let mut upcoming: Vec<&Entry> = entries.iter().filter(|entry| entry.date >= today).collect();
    if upcoming.is_empty() {
        return WidgetData::no_data("Calendar", "No upcoming events");
    }
    upcoming.sort_by(|a, b| {
        (a.date, a.time != "All day", &a.time, &a.title).cmp(&(
            b.date,
            b.time != "All day",
            &b.time,
            &b.title,
        ))
    });
    let rows = upcoming
        .into_iter()
        .take(3)
        .map(|entry| {
            let label = if entry.date == today {
                entry.time.clone()
            } else {
                format!(
                    "{:04}-{:02}-{:02}",
                    entry.date / 10_000,
                    entry.date / 100 % 100,
                    entry.date % 100
                )
            };
            Metric::new(&label, entry.title.clone(), &entry.kind)
        })
        .collect();
    WidgetData::rows(rows)
}

pub fn whatsapp(local_feed: Option<&Value>) -> WidgetData {
    if let Some(rows) =
        local_feed.and_then(|data| ai_usage::parse_overrides(data, Widget::WhatsApp))
    {
        return WidgetData::rows(rows);
    }
    WidgetData::connect("WhatsApp", "No official API; use ai-usage.json")
}

/// Fetches exchange rates from the public Frankfurter (ECB) API without requiring an API key.
pub fn fetch_currency(base: &str, targets: &[&str]) -> DataResult {
    if let Some(data) = local_override(Widget::Currency) {
        return Ok(data);
    }
    let base = base.trim().to_ascii_uppercase();
    if base.len() != 3 || !base.bytes().all(|b| b.is_ascii_alphabetic()) {
        return Err("Enter a 3-letter base currency code such as USD.".into());
    }
    let clean_targets: Vec<String> = targets
        .iter()
        .map(|code| code.trim().to_ascii_uppercase())
        .filter(|code| {
            code.len() == 3 && code.bytes().all(|b| b.is_ascii_alphabetic()) && *code != base
        })
        .take(3)
        .collect();
    let url = if clean_targets.is_empty() {
        format!("https://api.frankfurter.dev/v1/latest?base={base}")
    } else {
        format!(
            "https://api.frankfurter.dev/v1/latest?base={base}&symbols={}",
            clean_targets.join(",")
        )
    };
    let (status, bytes) = net::get_response(&url, None)?;
    parse_currency_response(status, &bytes)
}

pub fn parse_currency_response(status: u32, bytes: &[u8]) -> DataResult {
    let data = parse_json_response(status, bytes)?;
    let base = data["base"].as_str().unwrap_or("USD");
    let date = data["date"].as_str().unwrap_or("");
    let Some(rates) = data["rates"].as_object() else {
        return Ok(WidgetData::no_data(
            "Currency",
            "No exchange rates available",
        ));
    };
    let rows: Vec<Metric> = rates
        .iter()
        .filter_map(|(quote, value)| {
            let rate = value.as_f64()?;
            rate.is_finite()
                .then(|| Metric::new(&format!("{base}/{quote}"), format!("{rate:.4}"), date))
        })
        .take(3)
        .collect();
    if rows.is_empty() {
        Ok(WidgetData::no_data(
            "Currency",
            "No exchange rates available",
        ))
    } else {
        Ok(WidgetData::rows(rows))
    }
}

fn format_mm_ss(seconds: u32) -> String {
    if seconds >= 3600 {
        format!(
            "{}:{:02}:{:02}",
            seconds / 3600,
            (seconds / 60) % 60,
            seconds % 60
        )
    } else {
        format!("{:02}:{:02}", seconds / 60, seconds % 60)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn pomodoro_transitions_between_work_and_break_and_resets() {
        let mut p = PomodoroState::new(120, 60);
        p.tick(30);
        assert_eq!(p.remaining_secs, 120);
        p.toggle();
        p.tick(60);
        assert_eq!(p.phase, PomodoroPhase::Work);
        assert_eq!(p.remaining_secs, 60);
        assert_eq!(p.to_widget_data().rows[0].percent, Some(50));

        p.tick(60);
        assert_eq!(p.phase, PomodoroPhase::Break);
        assert_eq!(p.completed, 1);
        assert_eq!(p.remaining_secs, 60);

        p.tick(60);
        assert_eq!(p.phase, PomodoroPhase::Work);
        assert_eq!(p.remaining_secs, 120);

        p.reset();
        assert!(!p.running);
        assert_eq!(p.remaining_secs, 120);
    }

    #[test]
    fn countdown_timer_counts_down_and_stops_at_zero() {
        let mut timer = CountdownTimer::new(100);
        timer.toggle();
        timer.tick(25);
        assert_eq!(timer.remaining_secs, 75);
        assert_eq!(timer.to_widget_data().rows[0].percent, Some(25));

        timer.tick(90);
        assert!(timer.finished());
        assert!(!timer.running);
        assert_eq!(timer.to_widget_data().rows[0].detail, "Done");

        assert_eq!(
            CountdownTimer::new(0).to_widget_data().rows[0].value,
            "No data"
        );
    }

    #[test]
    fn todos_and_notes_handle_add_toggle_update_remove_and_empty() {
        let mut todos = TodoList::default();
        assert_eq!(todos.to_widget_data().rows[0].value, "No data");
        assert!(!todos.add("   "));
        assert!(todos.add("Ship widgets"));
        assert!(todos.add("Run tests"));
        assert!(todos.toggle(0));
        let data = todos.to_widget_data();
        assert_eq!(data.rows[0].value, "1/2");
        assert_eq!(data.rows[0].percent, Some(50));
        assert_eq!(data.rows[1].value, "Run tests");
        assert!(todos.remove(0));
        assert_eq!(todos.items.len(), 1);

        let mut todos = TodoList::default();
        todos.add("One");
        todos.add("Two");
        todos.add("Three");
        assert_eq!(todos.clear_completed(), 0);
        assert!(todos.complete_next());
        assert!(todos.toggle(2));
        assert_eq!(todos.clear_completed(), 2);
        assert_eq!(todos.items.len(), 1);
        assert_eq!(todos.items[0].text, "Two");
        assert!(todos.complete_next());
        assert!(!todos.complete_next());
        assert_eq!(todos.clear_completed(), 1);
        assert!(todos.is_empty());

        let mut notes = NotesState::default();
        assert_eq!(notes.to_widget_data().rows[0].value, "No data");
        assert!(!notes.add(""));
        assert!(notes.add("First note"));
        assert!(notes.update(0, "Updated note"));
        assert_eq!(notes.to_widget_data().rows[0].value, "Updated note");
        assert!(notes.remove(0));
        assert_eq!(notes.to_widget_data().rows[0].value, "No data");
    }

    #[test]
    fn day_timeline_calendar_and_whatsapp_handle_entries_and_empty_states() {
        let entries = vec![
            Entry {
                date: 20261218,
                time: "14:00".into(),
                title: "Review".into(),
                kind: "Event".into(),
            },
            Entry {
                date: 20261218,
                time: "All day".into(),
                title: "Launch".into(),
                kind: "Event".into(),
            },
        ];
        let timeline = day_timeline(&entries, 20261218, 12, 0);
        assert_eq!(timeline.rows[0].percent, Some(50));
        assert_eq!(timeline.rows[1].value, "Launch");

        let cal = calendar_summary(&entries, 20261218);
        assert_eq!(cal.rows.len(), 2);
        assert_eq!(calendar_summary(&[], 20261218).rows[0].value, "No data");

        assert_eq!(whatsapp(None).rows[0].value, "Connect");
        let override_data = json!({
            Widget::WhatsApp.uri(): [{"label": "Unread", "value": "3", "detail": "Chats"}]
        });
        assert_eq!(whatsapp(Some(&override_data)).rows[0].value, "3");
    }

    #[test]
    fn currency_parser_handles_success_empty_and_error() {
        let body =
            br#"{"base":"USD","date":"2026-12-18","rates":{"EUR":0.9215,"GBP":0.785,"JPY":154.2}}"#;
        let ok = parse_currency_response(200, body).unwrap();
        assert_eq!(ok.rows.len(), 3);
        assert_eq!(ok.rows[0].label, "USD/EUR");
        assert_eq!(ok.rows[0].value, "0.9215");

        let empty = parse_currency_response(200, br#"{"base":"USD","rates":{}}"#).unwrap();
        assert_eq!(empty.rows[0].value, "No data");

        assert!(parse_currency_response(500, b"oops").is_err());
        assert!(parse_currency_response(200, b"{bad").is_err());
    }
}
