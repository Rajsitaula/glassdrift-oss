use std::{
    sync::{Condvar, Mutex},
    time::{Duration, Instant},
};
use windows::{
    Win32::{Media::Audio::*, System::Com::*},
    core::{GUID, Result},
};

pub const BANDS: usize = 40;
pub const WAVE: usize = 80;
const FFT: usize = 4096;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Frame {
    pub bands: [u8; BANDS],
    pub wave: [u8; WAVE],
    pub peak: u8,
}

impl Frame {
    pub const SILENCE: Self = Self {
        bands: [0; BANDS],
        wave: [0; WAVE],
        peak: 0,
    };
}

static GATE: (Mutex<bool>, Condvar) = (Mutex::new(false), Condvar::new());
static CURRENT: Mutex<Frame> = Mutex::new(Frame::SILENCE);

pub fn enable(enabled: bool) {
    let mut guard = GATE.0.lock().unwrap_or_else(|error| error.into_inner());
    if *guard != enabled {
        *guard = enabled;
        if enabled {
            GATE.1.notify_all();
        }
    }
}

fn is_enabled() -> bool {
    *GATE.0.lock().unwrap_or_else(|error| error.into_inner())
}

fn wait_until_enabled() {
    let mut guard = GATE.0.lock().unwrap_or_else(|error| error.into_inner());
    while !*guard {
        guard = GATE
            .1
            .wait(guard)
            .unwrap_or_else(|error| error.into_inner());
    }
}

pub fn frame() -> Frame {
    *CURRENT.lock().unwrap_or_else(|error| error.into_inner())
}

fn publish(frame: Frame) {
    *CURRENT.lock().unwrap_or_else(|error| error.into_inner()) = frame;
}

pub fn start() {
    let _ = std::thread::Builder::new()
        .name("glassdrift-audio".into())
        .spawn(capture);
}

fn capture() {
    if unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_err() {
        return;
    }
    let mut stream = None;
    let mut previous = Frame::SILENCE;
    let mut next_check = Instant::now();
    loop {
        if !is_enabled() {
            if stream.take().is_some() {
                publish(Frame::SILENCE);
                previous = Frame::SILENCE;
                next_check = Instant::now();
            }
            wait_until_enabled();
            continue;
        }
        if Instant::now() >= next_check {
            next_check = Instant::now() + Duration::from_secs(2);
            let endpoint = default_endpoint().ok();
            match endpoint {
                Some((device, id)) if stream.as_ref().is_none_or(|s: &Loopback| s.id != id) => {
                    stream = Loopback::new(device, id).ok();
                    previous = Frame::SILENCE;
                }
                None => stream = None,
                _ => {}
            }
        }
        if let Some(source) = stream.as_mut() {
            match source.read() {
                Ok(()) => {
                    let mut frame = source.analyzer.frame(source.rate);
                    smooth_bands(&mut frame.bands, &previous.bands);
                    publish(frame);
                    previous = frame;
                }
                Err(_) => {
                    stream = None;
                    previous = Frame::SILENCE;
                    publish(previous);
                }
            }
        } else {
            publish(Frame::SILENCE);
        }
        std::thread::sleep(Duration::from_millis(25));
    }
}

fn smooth_bands(current: &mut [u8; BANDS], previous: &[u8; BANDS]) {
    for (value, &last) in current.iter_mut().zip(previous) {
        // Fast attack, short release, and no lingering floor in silence.
        let weight = if *value > last { 0.76 } else { 0.36 };
        *value = (f32::from(last) + (f32::from(*value) - f32::from(last)) * weight).round() as u8;
        if *value < 3 {
            *value = 0;
        }
    }
}

fn default_endpoint() -> Result<(IMMDevice, String)> {
    unsafe {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let device = enumerator.GetDefaultAudioEndpoint(eRender, eMultimedia)?;
        let id = device.GetId()?;
        let name = id.to_string();
        CoTaskMemFree(Some(id.0.cast()));
        Ok((device, name?))
    }
}

#[derive(Clone, Copy)]
enum Encoding {
    Float,
    Pcm16,
    Pcm24,
    Pcm32,
}

impl Encoding {
    fn sample(self, sample: &[u8]) -> f32 {
        let value = match self {
            Self::Float => f32::from_le_bytes(sample.try_into().unwrap()),
            Self::Pcm16 => i16::from_le_bytes(sample.try_into().unwrap()) as f32 / 32768.0,
            Self::Pcm24 => {
                i32::from_le_bytes([0, sample[0], sample[1], sample[2]]) as f32 / 2147483648.0
            }
            Self::Pcm32 => i32::from_le_bytes(sample.try_into().unwrap()) as f32 / 2147483648.0,
        };
        if value.is_finite() {
            value.clamp(-1.0, 1.0)
        } else {
            0.0
        }
    }
}

struct Loopback {
    id: String,
    audio: IAudioClient,
    capture: IAudioCaptureClient,
    analyzer: Analyzer,
    rate: f32,
    frame_bytes: usize,
    encoding: Encoding,
    channels: usize,
    sample_bytes: usize,
    last_packet: Instant,
}

impl Loopback {
    fn new(device: IMMDevice, id: String) -> Result<Self> {
        unsafe {
            let audio: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
            let format = audio.GetMixFormat()?;
            let base = format.read_unaligned();
            let tag = match base.wFormatTag {
                0xfffe if base.cbSize >= 22 => {
                    let subformat = format
                        .cast::<WAVEFORMATEXTENSIBLE>()
                        .read_unaligned()
                        .SubFormat;
                    if subformat == GUID::from_u128(0x00000003_0000_0010_8000_00aa00389b71) {
                        3
                    } else if subformat == GUID::from_u128(0x00000001_0000_0010_8000_00aa00389b71) {
                        1
                    } else {
                        0
                    }
                }
                tag => tag,
            };
            let encoding = match (tag, base.wBitsPerSample) {
                (3, 32) => Some(Encoding::Float),
                (1, 16) => Some(Encoding::Pcm16),
                (1, 24) => Some(Encoding::Pcm24),
                (1, 32) => Some(Encoding::Pcm32),
                _ => None,
            };
            let channels = usize::from(base.nChannels);
            let sample_bytes = usize::from(base.wBitsPerSample / 8);
            let initialized = if encoding.is_some()
                && channels > 0
                && usize::from(base.nBlockAlign) >= channels * sample_bytes
            {
                audio.Initialize(
                    AUDCLNT_SHAREMODE_SHARED,
                    AUDCLNT_STREAMFLAGS_LOOPBACK,
                    2_000_000,
                    0,
                    format,
                    None,
                )
            } else {
                Err(windows::Win32::Foundation::E_NOTIMPL.into())
            };
            CoTaskMemFree(Some(format.cast()));
            initialized?;
            let capture = audio.GetService()?;
            audio.Start()?;
            Ok(Self {
                id,
                audio,
                capture,
                analyzer: Analyzer::new(),
                rate: base.nSamplesPerSec as f32,
                frame_bytes: usize::from(base.nBlockAlign),
                encoding: encoding.unwrap(),
                channels,
                sample_bytes,
                last_packet: Instant::now(),
            })
        }
    }

    fn read(&mut self) -> Result<()> {
        unsafe {
            while self.capture.GetNextPacketSize()? != 0 {
                let mut data = std::ptr::null_mut();
                let mut frames = 0;
                let mut flags = 0;
                self.capture
                    .GetBuffer(&mut data, &mut frames, &mut flags, None, None)?;
                let frames = frames as usize;
                if data.is_null() || flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 {
                    for _ in 0..frames {
                        self.analyzer.push(0.0);
                    }
                } else {
                    let bytes = std::slice::from_raw_parts(data, frames * self.frame_bytes);
                    for sample in bytes.chunks_exact(self.frame_bytes) {
                        let value = sample
                            .chunks_exact(self.sample_bytes)
                            .take(self.channels)
                            .map(|channel| self.encoding.sample(channel))
                            .sum::<f32>()
                            / self.channels as f32;
                        self.analyzer.push(value);
                    }
                }
                self.capture.ReleaseBuffer(frames as u32)?;
                self.last_packet = Instant::now();
            }
        }
        if self.last_packet.elapsed() > Duration::from_millis(125) {
            self.analyzer.samples.fill(0.0);
        }
        Ok(())
    }
}

impl Drop for Loopback {
    fn drop(&mut self) {
        unsafe {
            let _ = self.audio.Stop();
        }
    }
}

struct Analyzer {
    samples: Vec<f32>,
    write: usize,
    hann: Vec<f32>,
    bins: Vec<[f32; 2]>,
    twiddle: Vec<[f32; 2]>,
}

impl Analyzer {
    fn new() -> Self {
        let angle = |i: usize| std::f32::consts::TAU * i as f32 / FFT as f32;
        Self {
            samples: vec![0.0; FFT],
            write: 0,
            hann: (0..FFT).map(|i| 0.5 - 0.5 * angle(i).cos()).collect(),
            bins: vec![[0.0; 2]; FFT],
            twiddle: (0..FFT / 2)
                .map(|i| [angle(i).cos(), -angle(i).sin()])
                .collect(),
        }
    }

    fn push(&mut self, sample: f32) {
        self.samples[self.write] = sample;
        self.write = (self.write + 1) % FFT;
    }

    fn frame(&mut self, sample_rate: f32) -> Frame {
        let mut output = Frame::SILENCE;
        let mut peak = 0.0f32;
        for i in 0..FFT {
            let sample = self.samples[(self.write + i) % FFT];
            peak = peak.max(sample.abs());
            let envelope = (sample.abs().sqrt() * 255.0) as u8;
            output.wave[i * WAVE / FFT] = output.wave[i * WAVE / FFT].max(envelope);
            let reversed = i.reverse_bits() >> (usize::BITS - FFT.ilog2());
            self.bins[reversed] = [sample * self.hann[i], 0.0];
        }
        output.peak = (peak.sqrt() * 255.0) as u8;
        if peak < 0.0001 || sample_rate <= 0.0 {
            return output;
        }
        for stage in 1..=FFT.ilog2() {
            let size = 1 << stage;
            for chunk in self.bins.chunks_exact_mut(size) {
                let (left, right) = chunk.split_at_mut(size / 2);
                for (i, (a, b)) in left.iter_mut().zip(right).enumerate() {
                    let [re, im] = self.twiddle[i * FFT / size];
                    let rotated = [b[0] * re - b[1] * im, b[0] * im + b[1] * re];
                    *b = [a[0] - rotated[0], a[1] - rotated[1]];
                    *a = [a[0] + rotated[0], a[1] + rotated[1]];
                }
            }
        }
        let max_hz = (sample_rate * 0.48).min(16_000.0);
        let min_hz = 45.0f32.min(max_hz);
        let bin = |index: usize| {
            let hz = min_hz * (max_hz / min_hz).powf(index as f32 / BANDS as f32);
            (hz * FFT as f32 / sample_rate).round() as usize
        };
        for (i, band) in output.bands.iter_mut().enumerate() {
            let lo = bin(i).clamp(1, FFT / 2 - 1);
            let hi = bin(i + 1).clamp(lo + 1, FFT / 2);
            let power = self.bins[lo..hi]
                .iter()
                .map(|[re, im]| re * re + im * im)
                .fold(0.0f32, f32::max);
            let db = 10.0 * (power / (FFT as f32 / 4.0).powi(2) + 1e-12).log10();
            let weighting = i as f32 * 0.23;
            *band = (((db + 63.0 + weighting) / 55.0).clamp(0.0, 1.0) * 255.0) as u8;
        }
        output
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires audio playing on the default Windows output"]
    fn captures_frequency_data_from_windows_output() {
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok().unwrap();
        }
        let (endpoint, id) = default_endpoint().unwrap();
        let mut source = Loopback::new(endpoint, id).unwrap();
        for _ in 0..120 {
            source.read().unwrap();
            let frame = source.analyzer.frame(source.rate);
            if frame.peak > 0 && frame.bands.iter().any(|&band| band > 0) {
                return;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        panic!("No audio signal arrived from the default Windows output.");
    }

    #[test]
    fn resolves_tones_into_separate_bands_and_preserves_silence() {
        let mut analyzer = Analyzer::new();
        let dominant = |analyzer: &mut Analyzer, hz: f32| {
            for i in 0..FFT {
                let angle = std::f32::consts::TAU * hz * i as f32 / 48_000.0;
                analyzer.push(0.3 * angle.sin());
            }
            let frame = analyzer.frame(48_000.0);
            assert!(frame.peak > 100);
            assert!(frame.wave.iter().all(|&value| value > 0));
            frame
                .bands
                .iter()
                .enumerate()
                .max_by_key(|(_, value)| *value)
                .unwrap()
                .0
        };
        assert_eq!(analyzer.frame(48_000.0), Frame::SILENCE);
        let bass = dominant(&mut analyzer, 110.0);
        let treble = dominant(&mut analyzer, 3200.0);
        assert!(treble > bass + 15);
        for _ in 0..FFT {
            analyzer.push(0.0);
        }
        assert_eq!(analyzer.frame(48_000.0), Frame::SILENCE);
    }

    #[test]
    fn silence_and_invalid_sample_rate_produce_zero_bars() {
        let mut analyzer = Analyzer::new();
        assert_eq!(analyzer.frame(48_000.0).bands, [0; BANDS]);

        for _ in 0..FFT {
            analyzer.push(0.00001);
        }
        assert_eq!(analyzer.frame(48_000.0).bands, [0; BANDS]);

        for i in 0..FFT {
            let angle = std::f32::consts::TAU * 440.0 * i as f32 / 48_000.0;
            analyzer.push(0.5 * angle.sin());
        }
        assert_eq!(analyzer.frame(0.0).bands, [0; BANDS]);
        assert_eq!(analyzer.frame(-48_000.0).bands, [0; BANDS]);
    }

    #[test]
    fn pure_440hz_tone_lights_expected_band() {
        let mut analyzer = Analyzer::new();
        for i in 0..FFT {
            let angle = std::f32::consts::TAU * 440.0 * i as f32 / 48_000.0;
            analyzer.push(0.4 * angle.sin());
        }
        let frame = analyzer.frame(48_000.0);
        let (dominant_band, &peak_bar) = frame
            .bands
            .iter()
            .enumerate()
            .max_by_key(|(_, value)| *value)
            .unwrap();
        // At 48 kHz with 40 log bands from 45 Hz to 16 kHz, 440 Hz (bin 38) sits in band 15 (bins 35..40).
        assert_eq!(dominant_band, 15);
        assert!(peak_bar > 150);
        assert_eq!(frame.bands[0], 0);
        assert_eq!(frame.bands[BANDS - 1], 0);
    }

    #[test]
    fn loud_and_overdriven_inputs_stay_within_bar_range() {
        let mut analyzer = Analyzer::new();
        for i in 0..FFT {
            let angle = std::f32::consts::TAU * 440.0 * i as f32 / 48_000.0;
            analyzer.push(10.0 * angle.sin());
        }
        let frame = analyzer.frame(48_000.0);
        assert_eq!(frame.peak, u8::MAX);
        assert_eq!(frame.bands[15], u8::MAX);
        assert!(frame.wave.iter().all(|&sample| sample > 0));

        // Verify smoothing also stays clamped at full scale without wrapping.
        let mut full = [u8::MAX; BANDS];
        smooth_bands(&mut full, &[u8::MAX; BANDS]);
        assert_eq!(full, [u8::MAX; BANDS]);

        assert_eq!(Encoding::Float.sample(&f32::NAN.to_le_bytes()), 0.0);
        assert_eq!(Encoding::Float.sample(&100.0f32.to_le_bytes()), 1.0);
        assert_eq!(Encoding::Float.sample(&(-100.0f32).to_le_bytes()), -1.0);
        assert_eq!(Encoding::Pcm16.sample(&i16::MIN.to_le_bytes()), -1.0);
        assert_eq!(Encoding::Pcm32.sample(&i32::MIN.to_le_bytes()), -1.0);
    }

    #[test]
    fn smoothing_attacks_fast_and_decays_monotonically_to_zero() {
        let mut rising = [200; BANDS];
        smooth_bands(&mut rising, &[0; BANDS]);
        assert_eq!(rising[0], 152);

        let mut current = [200; BANDS];
        let mut previous = current;
        for _ in 0..20 {
            let mut next = [0; BANDS];
            smooth_bands(&mut next, &previous);
            assert!(next[0] <= previous[0]);
            if previous[0] > 0 {
                assert!(next[0] < previous[0]);
            }
            previous = next;
            current = next;
        }
        assert_eq!(current, [0; BANDS]);
    }
}
