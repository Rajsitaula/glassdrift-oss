//! Live "Now Playing" data from the Windows media session (SMTC).
//!
//! A single background thread polls `GlobalSystemMediaTransportControlsSessionManager`
//! and keeps the freshest snapshot in a process-wide cache that the widget layer reads.
//! The poller runs in an MTA apartment so async completion handlers are delivered by the
//! thread pool while it blocks on the current session.

use std::sync::{
    Mutex, OnceLock,
    atomic::{AtomicBool, Ordering},
    mpsc,
};
use std::time::{Duration, Instant};

use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession as Session,
    GlobalSystemMediaTransportControlsSessionManager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus,
};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};

const PLAYING_REFRESH_INTERVAL: Duration = Duration::from_millis(1_000);
const IDLE_REFRESH_INTERVAL: Duration = Duration::from_millis(2_500);

enum Signal {
    Command(Command),
    Wake,
}

static ACTIVE: AtomicBool = AtomicBool::new(false);
static COMMAND: OnceLock<mpsc::SyncSender<Signal>> = OnceLock::new();

#[derive(Clone, Copy)]
pub enum Command {
    Toggle,
    Previous,
    Next,
}

pub fn set_active(active: bool) {
    if ACTIVE.swap(active, Ordering::Relaxed) != active
        && let Some(sender) = COMMAND.get()
    {
        let _ = sender.try_send(Signal::Wake);
    }
}

pub fn send(command: Command) {
    if let Some(sender) = COMMAND.get() {
        let _ = sender.try_send(Signal::Command(command));
    }
}

fn poll_interval(playing: bool) -> Duration {
    if playing {
        PLAYING_REFRESH_INTERVAL
    } else {
        IDLE_REFRESH_INTERVAL
    }
}

pub fn toggle_playback() {
    send(Command::Toggle);
}

#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    pub title: String,
    pub artist: String,
    pub playing: bool,
}

static CURRENT: Mutex<Option<Snapshot>> = Mutex::new(None);

fn lock() -> std::sync::MutexGuard<'static, Option<Snapshot>> {
    CURRENT
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The freshest session seen by the poller, if any media session is open or paused.
pub fn snapshot() -> Option<Snapshot> {
    lock().clone()
}

/// Spawns the background monitor thread. Safe to call more than once.
pub fn start() {
    COMMAND.get_or_init(|| {
        crate::audio_visualizer::start();
        let (sender, receiver) = mpsc::sync_channel(4);
        std::thread::Builder::new()
            .name("glassdrift-now-playing".into())
            .spawn(move || monitor(receiver))
            .ok();
        sender
    });
}

fn ensure_manager(
    slot: &mut Option<GlobalSystemMediaTransportControlsSessionManager>,
) -> Option<&GlobalSystemMediaTransportControlsSessionManager> {
    if slot.is_none() {
        *slot = GlobalSystemMediaTransportControlsSessionManager::RequestAsync()
            .and_then(|request| request.get())
            .ok();
    }
    slot.as_ref()
}

fn apply_command(selected: &Option<Session>, command: Command) {
    if let Some(session) = selected {
        match command {
            Command::Toggle => toggle_session(session),
            Command::Previous => {
                let _ = session
                    .TrySkipPreviousAsync()
                    .and_then(|result| result.get());
            }
            Command::Next => {
                let _ = session.TrySkipNextAsync().and_then(|result| result.get());
            }
        }
    }
}

fn monitor(signals: mpsc::Receiver<Signal>) {
    unsafe {
        // MTA: completion handlers run on thread-pool threads, so blocking below never
        // deadlocks against an apartment that needs a message pump.
        if CoInitializeEx(None, COINIT_MULTITHREADED).is_err() {
            return;
        }
    }
    let mut manager: Option<GlobalSystemMediaTransportControlsSessionManager> = None;
    let mut selected: Option<Session> = None;
    let mut next_refresh = Instant::now();
    loop {
        if !ACTIVE.load(Ordering::Relaxed) {
            selected = None;
            // Park indefinitely when no Now Playing widget or media panel is open.
            match signals.recv() {
                Ok(Signal::Command(command)) => {
                    if let Some(mgr) = ensure_manager(&mut manager) {
                        let snapshot = refresh(mgr);
                        selected = snapshot.as_ref().map(|(session, _)| session.clone());
                        *lock() = snapshot.map(|(_, snapshot)| snapshot);
                        apply_command(&selected, command);
                    }
                }
                Ok(Signal::Wake) => {
                    next_refresh = Instant::now();
                }
                Err(_) => return,
            }
            continue;
        }

        if Instant::now() >= next_refresh {
            let playing = if let Some(mgr) = ensure_manager(&mut manager) {
                let snapshot = refresh(mgr);
                let playing = snapshot.as_ref().is_some_and(|(_, s)| s.playing);
                selected = snapshot.as_ref().map(|(session, _)| session.clone());
                *lock() = snapshot.map(|(_, snapshot)| snapshot);
                playing
            } else {
                false
            };
            next_refresh = Instant::now() + poll_interval(playing);
        }
        let timeout = next_refresh.saturating_duration_since(Instant::now());
        match signals.recv_timeout(timeout) {
            Ok(Signal::Command(command)) => {
                apply_command(&selected, command);
                next_refresh = Instant::now();
            }
            Ok(Signal::Wake) => {
                next_refresh = Instant::now();
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => return,
        }
    }
}

fn toggle_session(session: &Session) {
    let status = session
        .GetPlaybackInfo()
        .and_then(|info| info.PlaybackStatus());
    let command = match status {
        Ok(GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing) => {
            session.TryPauseAsync()
        }
        Ok(_) => session.TryPlayAsync(),
        Err(_) => session.TryTogglePlayPauseAsync(),
    };
    if !command.and_then(|result| result.get()).unwrap_or(false) && status.is_ok() {
        let _ = session
            .TryTogglePlayPauseAsync()
            .and_then(|result| result.get());
    }
}

fn refresh(
    manager: &GlobalSystemMediaTransportControlsSessionManager,
) -> Option<(Session, Snapshot)> {
    let sessions = manager.GetSessions().ok()?;
    let count = sessions.Size().unwrap_or(0);
    let mut best: Option<(Session, Snapshot)> = None;
    for index in 0..count {
        let Ok(session) = sessions.GetAt(index) else {
            continue;
        };
        let Ok(status) = session
            .GetPlaybackInfo()
            .and_then(|info| info.PlaybackStatus())
        else {
            continue;
        };
        let playing = status == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing;
        let paused = status == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Paused;
        if !playing && !paused {
            continue;
        }
        let Ok(properties) = session
            .TryGetMediaPropertiesAsync()
            .and_then(|props| props.get())
        else {
            continue;
        };
        // Prefer actively playing sessions over merely paused ones.
        if best.as_ref().is_some_and(|(_, snapshot)| snapshot.playing) {
            continue;
        }
        let snapshot = Snapshot {
            title: properties
                .Title()
                .map(hstring_to_string)
                .unwrap_or_default(),
            artist: first_of(
                properties.AlbumArtist(),
                properties.Artist(),
                properties.Subtitle(),
            ),
            playing,
        };
        best = Some((session, snapshot));
    }
    best
}

fn hstring_to_string(value: windows::core::HSTRING) -> String {
    value.to_string()
}

fn first_of(
    primary: windows::core::Result<windows::core::HSTRING>,
    secondary: windows::core::Result<windows::core::HSTRING>,
    tertiary: windows::core::Result<windows::core::HSTRING>,
) -> String {
    [primary, secondary, tertiary]
        .into_iter()
        .filter_map(Result::ok)
        .map(hstring_to_string)
        .find(|value| !value.trim().is_empty())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn media_poll_interval_backs_off_when_not_playing() {
        assert_eq!(poll_interval(true), Duration::from_millis(1_000));
        assert!(poll_interval(false) >= Duration::from_secs(2));
        assert!(poll_interval(false) > poll_interval(true));
    }
}
