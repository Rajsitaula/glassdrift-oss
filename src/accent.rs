//! The accent colour the whole look is built from: taken from the wallpaper,
//! from Windows, or picked by hand. The colour maths is adapted from Smooth's
//! crates/shapes/src/color.rs (MIT OR Apache-2.0).

use std::sync::Mutex;
use std::time::SystemTime;
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
use windows::Win32::UI::WindowsAndMessaging::{
    SPI_GETDESKWALLPAPER, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
};
use windows::core::w;

pub type Rgb = [u8; 3];

/// Used when the wallpaper is grey or cannot be read.
pub const FALLBACK: Rgb = [0x7a, 0xa2, 0xf7];

/// What the settings offer: follow the wallpaper, follow Windows, or one of these.
pub const CHOICES: [&str; 10] = [
    "", "windows", "#7aa2f7", "#a78bfa", "#f472b6", "#fb7185", "#fb923c", "#facc15", "#4ade80",
    "#2dd4bf",
];

fn hsl([r, g, b]: Rgb) -> (f32, f32, f32) {
    let [r, g, b] = [r, g, b].map(|c| f32::from(c) / 255.0);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let (l, d) = ((max + min) / 2.0, max - min);
    if d < 1e-5 {
        return (0.0, 0.0, l);
    }
    let s = d / (1.0 - (2.0 * l - 1.0).abs()).max(1e-5);
    let h = if max == r {
        ((g - b) / d).rem_euclid(6.0)
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    (h * 60.0, s.min(1.0), l)
}

pub fn hue(color: Rgb) -> f32 {
    hsl(color).0
}

pub fn saturation(color: Rgb) -> f32 {
    hsl(color).1
}

pub fn from_hsl(h: f32, s: f32, l: f32) -> Rgb {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let hp = h.rem_euclid(360.0) / 60.0;
    let x = c * (1.0 - (hp % 2.0 - 1.0).abs());
    let (r, g, b) = match hp as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = l - c / 2.0;
    [r, g, b].map(|v| ((v + m).clamp(0.0, 1.0) * 255.0).round() as u8)
}

pub fn contrast(a: Rgb, b: Rgb) -> f32 {
    let luminance = |color: Rgb| {
        let [r, g, b] = color.map(|c| {
            let c = f32::from(c) / 255.0;
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        });
        0.2126 * r + 0.7152 * g + 0.0722 * b
    };
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// Same hue, in the range where it works as an accent on dark glass.
pub fn vivid(color: Rgb) -> Rgb {
    let (h, s, l) = hsl(color);
    let mut out = from_hsl(h, s.clamp(0.55, 0.85), l.clamp(0.58, 0.68));
    // Blues and violets look darker than their lightness says.
    for _ in 0..8 {
        if contrast(out, [0x13, 0x13, 0x18]) >= 5.0 {
            break;
        }
        out = crate::glass::mix(out, [255; 3], 0.08);
    }
    out
}

/// Same hue, dark enough to carry white text.
pub fn deep(mut color: Rgb) -> Rgb {
    for _ in 0..24 {
        if contrast(color, [255; 3]) >= 4.6 {
            break;
        }
        color = crate::glass::mix(color, [0; 3], 0.07);
    }
    color
}

/// The hue covering the most of an image, weighted towards colours that read as
/// colours. `None` for a grey image.
fn dominant(pixels: &[u32]) -> Option<Rgb> {
    let mut weight = [0f32; 36];
    let mut sum = [[0f32; 3]; 36];
    for pixel in pixels {
        let color = crate::glass::rgb(*pixel);
        let (h, s, l) = hsl(color);
        let k = s * (1.0 - (2.0 * l - 1.0).abs()).powf(0.7);
        if k < 0.06 {
            continue;
        }
        let i = (h / 10.0) as usize % 36;
        weight[i] += k;
        for (total, channel) in sum[i].iter_mut().zip(color) {
            *total += f32::from(channel) * k;
        }
    }
    let spread = |i: usize| weight[i] + 0.6 * (weight[(i + 1) % 36] + weight[(i + 35) % 36]);
    let i = (0..36).max_by(|&a, &b| spread(a).total_cmp(&spread(b)))?;
    if weight[i] <= 0.0 || weight[i] < pixels.len() as f32 * 0.004 {
        return None;
    }
    Some(sum[i].map(|total| (total / weight[i]).round() as u8))
}

fn wallpaper_path() -> Option<std::path::PathBuf> {
    let mut buffer = [0u16; 520];
    unsafe {
        SystemParametersInfoW(
            SPI_GETDESKWALLPAPER,
            buffer.len() as u32,
            Some(buffer.as_mut_ptr().cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
        .ok()?;
    }
    let end = buffer.iter().position(|c| *c == 0)?;
    (end > 0).then(|| String::from_utf16_lossy(&buffer[..end]).into())
}

/// Read once for each picture: decoding it again on every repaint would stall.
fn from_wallpaper() -> Option<Rgb> {
    type Cached = (std::path::PathBuf, Option<SystemTime>, Option<Rgb>);
    static CACHE: Mutex<Option<Cached>> = Mutex::new(None);
    let path = wallpaper_path()?;
    let changed = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
    let mut cache = CACHE.lock().ok()?;
    if let Some((old, at, color)) = cache.as_ref()
        && *old == path
        && *at == changed
    {
        return *color;
    }
    let color = std::fs::read(&path)
        .ok()
        .and_then(|bytes| crate::pixabay::decode_wallpaper_sample(&bytes, 96, 54))
        .and_then(|pixels| dominant(&pixels));
    *cache = Some((path, changed, color));
    color
}

fn from_windows() -> Option<Rgb> {
    let mut value = 0u32;
    let mut size = size_of::<u32>() as u32;
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\DWM"),
            w!("AccentColor"),
            RRF_RT_REG_DWORD,
            None,
            Some((&mut value as *mut u32).cast()),
            Some(&mut size),
        )
        .ok()
        .ok()?;
    }
    // Stored as 0xAABBGGRR.
    let [r, g, b, _] = value.to_le_bytes();
    Some([r, g, b])
}

fn parse(hex: &str) -> Option<Rgb> {
    let hex = hex.strip_prefix('#').filter(|h| h.len() == 6)?;
    let value = u32::from_str_radix(hex, 16).ok()?;
    let [_, r, g, b] = value.to_be_bytes();
    Some([r, g, b])
}

/// The colour a setting stands for.
pub fn resolve(choice: &str) -> Rgb {
    let found = match choice {
        "" => from_wallpaper(),
        "windows" => from_windows(),
        hex => parse(hex),
    };
    found.unwrap_or(FALLBACK)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_accent_follows_the_image() {
        let mut pixels = vec![crate::glass::packed([0x80; 3]); 600];
        pixels.extend(vec![crate::glass::packed([0xd0, 0x50, 0x70]); 300]);
        pixels.extend(vec![crate::glass::packed([0x30, 0x60, 0xc0]); 100]);
        let h = hue(dominant(&pixels).unwrap());
        assert!(!(20.0..=330.0).contains(&h), "{h}");
        assert_eq!(dominant(&[crate::glass::packed([0x40; 3]); 100]), None);
        assert_eq!(dominant(&[]), None);
    }

    #[test]
    fn every_hue_stays_readable() {
        for h in (0..360).step_by(15) {
            let color = vivid(from_hsl(h as f32, 0.9, 0.4));
            assert!(contrast(color, [0x13, 0x13, 0x18]) >= 4.5, "{h}");
            assert!(contrast(deep(color), [255; 3]) >= 4.5, "{h}");
        }
    }

    #[test]
    fn hand_picked_colours_are_read_as_written() {
        assert_eq!(resolve("#a78bfa"), [0xa7, 0x8b, 0xfa]);
        assert_eq!(resolve("nonsense"), FALLBACK);
    }
}
