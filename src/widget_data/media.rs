use crate::{
    ai_usage::Metric,
    media::Snapshot,
    widget_data::{WidgetData, local_override},
    widgets::Widget,
};
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::{
    EDataFlow, IMMDeviceEnumerator, MMDeviceEnumerator, eCapture, eMultimedia, eRender,
};
use windows::Win32::System::Com::StructuredStorage::PropVariantToStringAlloc;
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree, STGM_READ,
};
use windows::core::GUID;

/// `PKEY_Device_FriendlyName` (`{A45C254E-DF1C-4EFD-8020-67D146A850E0}`, pid 14).
const PKEY_DEVICE_FRIENDLY_NAME: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0),
    pid: 14,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AudioEndpoint {
    pub name: String,
    pub volume_percent: u8,
    pub muted: bool,
}

/// Shared data formatter for `Now Playing`, `Now Playing (compact)`,
/// `Now Playing Mini`, and `Now Playing Bar`.
pub fn now_playing_data(snapshot: Option<&Snapshot>) -> WidgetData {
    let Some(snapshot) = snapshot else {
        return WidgetData::no_data("Now Playing", "Nothing playing");
    };
    let title = snapshot.title.trim();
    let artist = snapshot.artist.trim();
    let primary = if !title.is_empty() {
        title
    } else if !artist.is_empty() {
        artist
    } else {
        "Unknown track"
    };
    let state = if snapshot.playing {
        "Playing"
    } else {
        "Paused"
    };
    let detail = if !title.is_empty() && !artist.is_empty() {
        format!("{artist} · {state}")
    } else {
        state.into()
    };
    WidgetData::rows(vec![Metric::new("Now Playing", primary.into(), &detail)])
}

pub fn audio_endpoint_data(
    widget: Widget,
    label: &str,
    endpoint: Option<&AudioEndpoint>,
) -> WidgetData {
    if let Some(data) = local_override(widget) {
        return data;
    }
    let Some(endpoint) = endpoint else {
        return WidgetData::no_data(label, "No device");
    };
    let clamped = endpoint.volume_percent.min(100);
    let value = if endpoint.muted {
        "Muted".into()
    } else {
        format!("{clamped}%")
    };
    let detail = if endpoint.name.trim().is_empty() {
        "Default device"
    } else {
        endpoint.name.trim()
    };
    WidgetData::rows(vec![Metric::with_percent(
        label,
        value,
        detail,
        if endpoint.muted { 0 } else { clamped },
    )])
}

// --- Isolated Windows WASAPI helpers (not run on Windows during Pi builds) ---

pub fn read_audio_output() -> Option<AudioEndpoint> {
    read_default_endpoint(eRender, "Audio Output")
}

pub fn read_microphone() -> Option<AudioEndpoint> {
    read_default_endpoint(eCapture, "Microphone")
}

/// Mutes or unmutes the default microphone, or the default speakers.
pub fn toggle_mute(microphone: bool) -> bool {
    let flow = if microphone { eCapture } else { eRender };
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let Ok(enumerator) =
            CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL)
        else {
            return false;
        };
        let volume = enumerator
            .GetDefaultAudioEndpoint(flow, eMultimedia)
            .and_then(|device| device.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None));
        volume
            .and_then(|volume| {
                let muted = volume.GetMute()?.as_bool();
                volume.SetMute(!muted, std::ptr::null())
            })
            .is_ok()
    }
}

fn read_default_endpoint(flow: EDataFlow, fallback_name: &str) -> Option<AudioEndpoint> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
        let device = enumerator.GetDefaultAudioEndpoint(flow, eMultimedia).ok()?;
        let endpoint_volume: IAudioEndpointVolume = device.Activate(CLSCTX_ALL, None).ok()?;
        let scalar = endpoint_volume.GetMasterVolumeLevelScalar().ok()?;
        let muted = endpoint_volume.GetMute().ok()?.as_bool();
        let name = device
            .OpenPropertyStore(STGM_READ)
            .ok()
            .and_then(|store| store.GetValue(&PKEY_DEVICE_FRIENDLY_NAME).ok())
            .and_then(|prop| {
                let raw = PropVariantToStringAlloc(&prop).ok()?;
                let text = raw.to_string().ok();
                CoTaskMemFree(Some(raw.0.cast()));
                text
            })
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| fallback_name.into());
        Some(AudioEndpoint {
            name,
            volume_percent: (scalar.clamp(0.0, 1.0) * 100.0).round() as u8,
            muted,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn now_playing_variants_share_snapshot_formatting() {
        assert_eq!(now_playing_data(None).rows[0].value, "No data");

        let playing = Snapshot {
            title: "Midnight City".into(),
            artist: "M83".into(),
            playing: true,
            ..Default::default()
        };
        let data = now_playing_data(Some(&playing));
        assert_eq!(data.rows[0].value, "Midnight City");
        assert_eq!(data.rows[0].detail, "M83 · Playing");

        let paused_artist_only = Snapshot {
            title: String::new(),
            artist: "Boards of Canada".into(),
            playing: false,
            ..Default::default()
        };
        let data = now_playing_data(Some(&paused_artist_only));
        assert_eq!(data.rows[0].value, "Boards of Canada");
        assert_eq!(data.rows[0].detail, "Paused");
    }

    #[test]
    fn audio_endpoint_formats_volume_mute_and_missing_device() {
        assert_eq!(
            audio_endpoint_data(Widget::AudioOutput, "Audio Output", None).rows[0].value,
            "No data"
        );

        let speakers = AudioEndpoint {
            name: "Studio Speakers".into(),
            volume_percent: 72,
            muted: false,
        };
        let out = audio_endpoint_data(Widget::AudioOutput, "Audio Output", Some(&speakers));
        assert_eq!(out.rows[0].value, "72%");
        assert_eq!(out.rows[0].detail, "Studio Speakers");
        assert_eq!(out.rows[0].percent, Some(72));

        let muted_mic = AudioEndpoint {
            name: "USB Mic".into(),
            volume_percent: 85,
            muted: true,
        };
        let mic = audio_endpoint_data(Widget::Microphone, "Microphone", Some(&muted_mic));
        assert_eq!(mic.rows[0].value, "Muted");
        assert_eq!(mic.rows[0].percent, Some(0));
    }
}
