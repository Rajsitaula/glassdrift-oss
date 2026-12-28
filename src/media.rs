//! Live "Now Playing" data from the Windows media session (SMTC).
//!
//! A single background thread polls `GlobalSystemMediaTransportControlsSessionManager`
//! and keeps the freshest snapshot in a process-wide cache that the widget layer reads.
//! The poller runs in an MTA apartment so async completion handlers are delivered by the
//! thread pool while it blocks on the current session.

use std::sync::{
    Arc, Mutex, OnceLock,
    atomic::{AtomicBool, Ordering},
    mpsc,
};
use std::time::{Duration, Instant};

use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession as Session,
    GlobalSystemMediaTransportControlsSessionManager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus,
};
use windows::Media::MediaPlaybackAutoRepeatMode;
use windows::Storage::Streams::IRandomAccessStreamReference;
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppBGRA, IWICImagingFactory,
    WICBitmapDitherTypeNone, WICBitmapInterpolationModeFant, WICBitmapPaletteTypeCustom,
    WICDecodeMetadataCacheOnDemand, WICRect,
};
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::{IMMDeviceEnumerator, MMDeviceEnumerator, eMultimedia, eRender};
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, IStream,
};
use windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime;
use windows::Win32::System::WinRT::CreateStreamOverRandomAccessStream;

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
    /// Go to that many seconds into the track.
    Seek(f32),
    Shuffle(bool),
    Repeat(Repeat),
    /// The volume of the default output, 0 to 1.
    Volume(f32),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Repeat {
    #[default]
    Off,
    All,
    One,
}

/// The side of the square the cover art is kept at.
pub const COVER: u32 = 512;

/// The track's picture, cut square, as top-down BGRA.
#[derive(Debug)]
pub struct Cover {
    pub pixels: Vec<u32>,
    /// A dark shade of its own colour, to write over.
    pub shade: [u8; 3],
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
    pub cover: Option<Arc<Cover>>,
    /// Seconds into the track when it was read, and its length; no length
    /// means the player does not tell.
    pub position: f32,
    pub duration: f32,
    /// None where the player cannot be asked.
    pub shuffle: Option<bool>,
    pub repeat: Option<Repeat>,
    /// The default output's volume, and whether it is muted.
    pub volume: Option<(f32, bool)>,
    pub read: Option<Instant>,
}

impl Snapshot {
    /// Seconds into the track now: a playing one has moved on since it was read.
    pub fn elapsed(&self) -> f32 {
        let since = match self.read {
            Some(read) if self.playing => read.elapsed().as_secs_f32(),
            _ => 0.0,
        };
        (self.position + since).clamp(0.0, self.duration.max(0.0))
    }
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

/// Stands in for a player, for the pictures.
#[cfg(test)]
pub fn preview(snapshot: Snapshot) {
    *lock() = Some(snapshot);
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
    if let Command::Volume(level) = command {
        if let Ok(output) = output() {
            let level = level.clamp(0.0, 1.0);
            unsafe {
                let _ = output.SetMasterVolumeLevelScalar(level, std::ptr::null());
                let _ = output.SetMute(false, std::ptr::null());
            }
        }
    } else if let Some(session) = selected {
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
            Command::Seek(seconds) => {
                let start = session
                    .GetTimelineProperties()
                    .and_then(|line| line.StartTime())
                    .map_or(0, |time| time.Duration);
                let to = start + (f64::from(seconds.max(0.0)) * 1e7) as i64;
                let _ = session
                    .TryChangePlaybackPositionAsync(to)
                    .and_then(|result| result.get());
            }
            Command::Shuffle(on) => {
                let _ = session
                    .TryChangeShuffleActiveAsync(on)
                    .and_then(|result| result.get());
            }
            Command::Repeat(mode) => {
                let mode = match mode {
                    Repeat::Off => MediaPlaybackAutoRepeatMode::None,
                    Repeat::All => MediaPlaybackAutoRepeatMode::List,
                    Repeat::One => MediaPlaybackAutoRepeatMode::Track,
                };
                let _ = session
                    .TryChangeAutoRepeatModeAsync(mode)
                    .and_then(|result| result.get());
            }
            Command::Volume(_) => {}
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
                        publish(snapshot.map(|(_, snapshot)| snapshot));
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
                publish(snapshot.map(|(_, snapshot)| snapshot));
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

/// Makes this the current snapshot. The cover is only read when the track is
/// another, or while its player has not handed one over yet.
fn publish(mut next: Option<Snapshot>) {
    if let Some(next) = next.as_mut()
        && let Some(last) = lock().as_ref()
        && (&last.title, &last.artist) == (&next.title, &next.artist)
        && next.cover.is_none()
    {
        next.cover.clone_from(&last.cover);
    }
    *lock() = next;
}

fn output() -> windows::core::Result<IAudioEndpointVolume> {
    unsafe {
        let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        devices
            .GetDefaultAudioEndpoint(eRender, eMultimedia)?
            .Activate(CLSCTX_ALL, None)
    }
}

fn volume() -> Option<(f32, bool)> {
    let output = output().ok()?;
    unsafe {
        Some((
            output.GetMasterVolumeLevelScalar().ok()?,
            output.GetMute().ok()?.as_bool(),
        ))
    }
}

/// Decodes the player's picture, cut square from its middle.
fn read_cover(picture: &IRandomAccessStreamReference) -> windows::core::Result<Cover> {
    let stream = picture.OpenReadAsync()?.get()?;
    unsafe {
        let stream: IStream = CreateStreamOverRandomAccessStream(&stream)?;
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_ALL)?;
        let frame = factory
            .CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand)?
            .GetFrame(0)?;
        let (mut width, mut height) = (0, 0);
        frame.GetSize(&mut width, &mut height)?;
        let side = width.min(height).max(1);
        let clipper = factory.CreateBitmapClipper()?;
        clipper.Initialize(
            &frame,
            &WICRect {
                X: ((width - side) / 2) as i32,
                Y: ((height - side) / 2) as i32,
                Width: side as i32,
                Height: side as i32,
            },
        )?;
        let scaler = factory.CreateBitmapScaler()?;
        scaler.Initialize(&clipper, COVER, COVER, WICBitmapInterpolationModeFant)?;
        let converter = factory.CreateFormatConverter()?;
        converter.Initialize(
            &scaler,
            &GUID_WICPixelFormat32bppBGRA,
            WICBitmapDitherTypeNone,
            None,
            0.0,
            WICBitmapPaletteTypeCustom,
        )?;
        let mut bytes = vec![0u8; (COVER * COVER * 4) as usize];
        converter.CopyPixels(std::ptr::null(), COVER * 4, &mut bytes)?;
        let pixels: Vec<u32> = bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|p| u32::from_le_bytes([p[0], p[1], p[2], 255]))
            .collect();
        let shade = shade(&pixels);
        Ok(Cover { pixels, shade })
    }
}

/// The picture's colour, the stronger ones counting for more, taken down until
/// white reads on it.
pub fn shade(pixels: &[u32]) -> [u8; 3] {
    let (mut sum, mut weight) = ([0.0f32; 3], 0.0f32);
    for &pixel in pixels.iter().step_by(23) {
        let [_, r, g, b] = pixel.to_be_bytes().map(f32::from);
        let strength = r.max(g).max(b) - r.min(g).min(b);
        let much = 1.0 + strength * strength / 512.0;
        for (sum, channel) in sum.iter_mut().zip([r, g, b]) {
            *sum += channel * much;
        }
        weight += much;
    }
    let mean = sum.map(|channel| channel / weight.max(1.0));
    let top = mean[0].max(mean[1]).max(mean[2]).max(1.0);
    let down = (112.0 / top).min(1.0);
    mean.map(|channel| (channel * down) as u8)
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
        let title = properties
            .Title()
            .map(hstring_to_string)
            .unwrap_or_default();
        let known = lock()
            .as_ref()
            .is_some_and(|last| last.title == title && last.cover.is_some());
        let timeline = session.GetTimelineProperties().ok();
        let seconds = |time: windows::core::Result<windows::Foundation::TimeSpan>| {
            time.map_or(0.0, |time| time.Duration as f32 / 1e7)
        };
        let (start, end, position) = timeline.as_ref().map_or((0.0, 0.0, 0.0), |line| {
            (
                seconds(line.StartTime()),
                seconds(line.EndTime()),
                seconds(line.Position()),
            )
        });
        // Players report where they were at some moment, not where they are.
        let stale = timeline
            .as_ref()
            .and_then(|line| line.LastUpdatedTime().ok())
            .map_or(0.0, |then| {
                let now = unsafe { GetSystemTimeAsFileTime() };
                let now = i64::from(now.dwHighDateTime) << 32 | i64::from(now.dwLowDateTime);
                let age = (now - then.UniversalTime) as f32 / 1e7;
                if playing && (0.0..86_400.0).contains(&age) {
                    age
                } else {
                    0.0
                }
            });
        let info = session.GetPlaybackInfo().ok();
        let snapshot = Snapshot {
            cover: (!known)
                .then(|| properties.Thumbnail().ok())
                .flatten()
                .and_then(|picture| read_cover(&picture).ok())
                .map(Arc::new),
            title,
            position: position - start + stale,
            duration: (end - start).max(0.0),
            shuffle: info
                .as_ref()
                .and_then(|info| info.IsShuffleActive().ok())
                .and_then(|on| on.Value().ok()),
            repeat: info
                .as_ref()
                .and_then(|info| info.AutoRepeatMode().ok())
                .and_then(|mode| mode.Value().ok())
                .map(|mode| match mode {
                    MediaPlaybackAutoRepeatMode::Track => Repeat::One,
                    MediaPlaybackAutoRepeatMode::List => Repeat::All,
                    _ => Repeat::Off,
                }),
            volume: volume(),
            read: Some(Instant::now()),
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
