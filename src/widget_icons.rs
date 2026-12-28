use resvg::{tiny_skia, usvg};
use std::{cell::RefCell, collections::HashMap, hash::Hash, rc::Rc};

macro_rules! icons {
    ($($icon:ident => $file:literal),+ $(,)?) => {
        #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
        pub enum Icon {
            $($icon),+
        }

        impl Icon {
            #[cfg(test)]
            const ALL: &[Self] = &[$(Self::$icon),+];

            fn svg(self) -> &'static str {
                match self {
                    $(Self::$icon => include_str!(concat!("../assets/widget-icons/", $file))),+
                }
            }
        }
    };
}

icons! {
    OpenAi => "lobe/openai.svg",
    Claude => "lobe/claude.svg",
    Gemini => "lobe/gemini-color.svg",
    Cursor => "lobe/cursor.svg",
    Grok => "lobe/grok.svg",
    DeepSeek => "lobe/deepseek.svg",
    Zai => "lobe/zai.svg",
    OpenCode => "lobe/opencode.svg",
    GitHub => "lobe/github.svg",
    X => "simple-icons/x.svg",
    Instagram => "simple-icons/instagram.svg",
    Facebook => "simple-icons/facebook.svg",
    YouTube => "simple-icons/youtube.svg",
    Stripe => "simple-icons/stripe.svg",
    Shopify => "simple-icons/shopify.svg",
    LemonSqueezy => "simple-icons/lemonsqueezy.svg",
    Paddle => "simple-icons/paddle.svg",
    Gumroad => "simple-icons/gumroad.svg",
    DodoPayments => "simple-icons/dodopayments.svg",
    Gmail => "simple-icons/gmail.svg",
    WhatsApp => "simple-icons/whatsapp.svg",
    LeetCode => "simple-icons/leetcode.svg",
    GoogleSearchConsole => "simple-icons/googlesearchconsole.svg",
    Plausible => "simple-icons/plausibleanalytics.svg",
    Resend => "simple-icons/resend.svg",
    Linear => "simple-icons/linear.svg",
    Supabase => "simple-icons/supabase.svg",
    TikTok => "simple-icons/tiktok.svg",
    Bitcoin => "simple-icons/bitcoin.svg",
    GoogleCalendar => "simple-icons/googlecalendar.svg",
    Sparkles => "lucide/sparkles.svg",
    Clock => "lucide/clock.svg",
    Media => "lucide/audio-lines.svg",
    Calendar => "lucide/calendar-days.svg",
    Sun => "lucide/sun.svg",
    SunFilled => "lucide/sun-filled.svg",
    MoonFilled => "lucide/moon-filled.svg",
    CloudFilled => "lucide/cloud-filled.svg",
    Dollar => "lucide/dollar-sign.svg",
    Chart => "lucide/chart-no-axes-combined.svg",
    Play => "lucide/play.svg",
    Pause => "lucide/pause.svg",
    Grid => "lucide/layout-grid.svg",
    Snowflake => "lucide/snowflake.svg",
    Link => "lucide/link.svg",
    Zap => "lucide/zap.svg",
    Bolt => "lucide/zap-filled.svg",
    Trash => "lucide/trash.svg",
    Search => "lucide/search.svg",
    Terminal => "lucide/terminal.svg",
    HardDrive => "lucide/hard-drive.svg",
    Camera => "lucide/camera.svg",
    AppWindow => "lucide/app-window.svg",
    Languages => "lucide/languages.svg",
    CloudSun => "lucide/cloud-sun.svg",
    Thermometer => "lucide/thermometer.svg",
    Image => "lucide/image.svg",
    Activity => "lucide/activity.svg",
    Layers => "lucide/layers.svg",
    Cpu => "lucide/cpu.svg",
    MemoryStick => "lucide/memory-stick.svg",
    Wifi => "lucide/wifi.svg",
    Battery => "lucide/battery.svg",
    BatteryCharging => "lucide/battery-charging.svg",
    BatteryMedium => "lucide/battery-medium.svg",
    BatteryFull => "lucide/battery-full.svg",
    Gauge => "lucide/gauge.svg",
    SlidersHorizontal => "lucide/sliders-horizontal.svg",
    MoonStar => "lucide/moon-star.svg",
    BellOff => "lucide/bell-off.svg",
    Bell => "lucide/bell.svg",
    Monitor => "lucide/monitor.svg",
    Keyboard => "lucide/keyboard.svg",
    Hourglass => "lucide/hourglass.svg",
    CalendarRange => "lucide/calendar-range.svg",
    Volume2 => "lucide/volume-2.svg",
    Mic => "lucide/mic.svg",
    Headphones => "lucide/headphones.svg",
    Disc3 => "lucide/disc-3.svg",
    CalendarClock => "lucide/calendar-clock.svg",
    Timer => "lucide/timer.svg",
    ListChecks => "lucide/list-checks.svg",
    StickyNote => "lucide/sticky-note.svg",
    Coins => "lucide/coins.svg",
    Wind => "lucide/wind.svg",
    CloudRain => "lucide/cloud-rain.svg",
    Sunrise => "lucide/sunrise.svg",
    FolderClock => "lucide/folder-clock.svg",
    TrendingUp => "lucide/trending-up.svg",
    ChartCandlestick => "lucide/chart-candlestick.svg",
    Globe => "lucide/globe.svg",
    Bluetooth => "lucide/bluetooth.svg",
    Plane => "lucide/plane.svg",
    ChevronRight => "lucide/chevron-right.svg",
    ChevronUp => "lucide/chevron-up.svg",
    Moon => "lucide/moon.svg",
    Flame => "lucide/flame.svg",
    SquarePen => "lucide/square-pen.svg",
    Crop => "lucide/crop.svg",
    SkipForward => "lucide/skip-forward.svg",
    Sunset => "lucide/sunset.svg",
    Droplet => "lucide/droplet.svg",
    Mail => "lucide/mail.svg",
    VolumeX => "lucide/volume-x.svg",
    MicOff => "lucide/mic-off.svg",
    PlaySolid => "glass/play.svg",
    PauseSolid => "glass/pause.svg",
    Previous => "glass/previous.svg",
    Next => "glass/next.svg",
    GlassDrift => "glass/glassdrift.svg",
    Calculator => "glass/calculator.svg",
}

pub(crate) const TREE_CACHE_CAP: usize = 48;
pub(crate) const RASTER_CACHE_CAP: usize = 64;
pub(crate) const SPRITE_CACHE_CAP: usize = 24;

struct LruCache<K, V> {
    cap: usize,
    tick: u64,
    entries: HashMap<K, (u64, V)>,
}

impl<K: Eq + Hash + Clone, V> LruCache<K, V> {
    fn new(cap: usize) -> Self {
        Self {
            cap: cap.max(1),
            tick: 0,
            entries: HashMap::new(),
        }
    }

    fn next_tick(&mut self) -> u64 {
        self.tick = self.tick.wrapping_add(1);
        self.tick
    }

    fn get_mut(&mut self, key: &K) -> Option<&mut V> {
        if !self.entries.contains_key(key) {
            return None;
        }
        let stamp = self.next_tick();
        let entry = self.entries.get_mut(key)?;
        entry.0 = stamp;
        Some(&mut entry.1)
    }

    fn insert(&mut self, key: K, value: V) -> &mut V {
        if !self.entries.contains_key(&key)
            && self.entries.len() >= self.cap
            && let Some(evict) = self
                .entries
                .iter()
                .min_by_key(|(_, (stamp, _))| *stamp)
                .map(|(k, _)| k.clone())
        {
            self.entries.remove(&evict);
        }
        let stamp = self.next_tick();
        &mut self
            .entries
            .entry(key)
            .insert_entry((stamp, value))
            .into_mut()
            .1
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.entries.len()
    }
}

type TreeCache = LruCache<(Icon, bool), usvg::Tree>;
type RasterCache = LruCache<(Icon, i32, [u8; 3]), Rc<[u32]>>;

thread_local! {
    static TREES: RefCell<TreeCache> = RefCell::new(LruCache::new(TREE_CACHE_CAP));
    static RASTERS: RefCell<RasterCache> = RefCell::new(LruCache::new(RASTER_CACHE_CAP));
}

pub fn pixels(icon: Icon, size: i32, ink: [u8; 3]) -> Option<Rc<[u32]>> {
    if size <= 0 {
        return None;
    }
    RASTERS.with_borrow_mut(|rasters| {
        let key = (icon, size, ink);
        if let Some(pixels) = rasters.get_mut(&key) {
            return Some(Rc::clone(pixels));
        }
        let pixels = rasterize(icon, size as u32, ink)?;
        rasters.insert(key, Rc::clone(&pixels));
        Some(pixels)
    })
}

fn rasterize(icon: Icon, size: u32, ink: [u8; 3]) -> Option<Rc<[u32]>> {
    TREES.with_borrow_mut(|trees| {
        let svg = icon.svg();
        let thicken_outline = size <= 16 && svg.contains("stroke-width=\"2\"");
        let key = (icon, thicken_outline);
        if trees.get_mut(&key).is_none() {
            // Upstream Lobe assets size their 24-unit canvas in browser em units.
            let mut svg = svg.replace("\"1em\"", "\"24\"");
            if thicken_outline {
                svg = svg.replace("stroke-width=\"2\"", "stroke-width=\"2.8\"");
            }
            let parsed = usvg::Tree::from_str(&svg, &usvg::Options::default()).ok()?;
            trees.insert(key, parsed);
        }
        let tree = trees.get_mut(&key)?;
        let mut pixmap = tiny_skia::Pixmap::new(size, size)?;
        let width = tree.size().width();
        let height = tree.size().height();
        let edge = size as f32;
        let scale = edge / width.max(height);
        let transform = tiny_skia::Transform::from_row(
            scale,
            0.0,
            0.0,
            scale,
            (edge - width * scale) * 0.5,
            (edge - height * scale) * 0.5,
        );
        resvg::render(tree, transform, &mut pixmap.as_mut());
        Some(
            pixmap
                .pixels()
                .iter()
                .map(|pixel| {
                    let alpha = u32::from(pixel.alpha());
                    let [r, g, b] = if matches!(icon, Icon::Gemini | Icon::GlassDrift) {
                        [pixel.red(), pixel.green(), pixel.blue()].map(u32::from)
                    } else {
                        ink.map(|channel| (u32::from(channel) * alpha + 127) / 255)
                    };
                    (alpha << 24) | (r << 16) | (g << 8) | b
                })
                .collect(),
        )
    })
}

/// One frame of a dancing animal.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct Dancer {
    /// Cat, panda, then dog.
    pub animal: usize,
    pub pose: Pose,
    /// Eyes closed in a smile, for blinks and loud moments.
    pub happy: bool,
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Pose {
    Rest,
    LeftUp,
    RightUp,
}

const DANCERS: [&str; 3] = [
    include_str!("../assets/dancers/cat.svg"),
    include_str!("../assets/dancers/panda.svg"),
    include_str!("../assets/dancers/dog.svg"),
];

type SpriteCache = LruCache<(Dancer, i32), Rc<[u32]>>;

thread_local! {
    static SPRITES: RefCell<SpriteCache> = RefCell::new(LruCache::new(SPRITE_CACHE_CAP));
}

/// The drawing holds every frame as a named group; drop the unused ones.
fn frame_svg(dancer: Dancer) -> String {
    let mut svg = DANCERS[dancer.animal % DANCERS.len()].to_owned();
    let pose = match dancer.pose {
        Pose::Rest => "rest",
        Pose::LeftUp => "left",
        Pose::RightUp => "right",
    };
    let eyes = if dancer.happy { "happy" } else { "open" };
    for group in ["open", "happy", "rest", "left", "right"] {
        if group != pose
            && group != eyes
            && let Some(start) = svg.find(&format!("<g id=\"{group}\">"))
            && let Some(length) = svg[start..].find("</g>")
        {
            svg.replace_range(start..start + length + 4, "");
        }
    }
    svg
}

/// Premultiplied BGRA pixels of a `size` square dancer.
pub fn dancer(dancer: Dancer, size: i32) -> Option<Rc<[u32]>> {
    if size <= 0 {
        return None;
    }
    SPRITES.with_borrow_mut(|sprites| {
        if let Some(pixels) = sprites.get_mut(&(dancer, size)) {
            return Some(Rc::clone(pixels));
        }
        let tree = usvg::Tree::from_str(&frame_svg(dancer), &usvg::Options::default()).ok()?;
        let mut pixmap = tiny_skia::Pixmap::new(size as u32, size as u32)?;
        let scale = size as f32 / tree.size().width();
        resvg::render(
            &tree,
            tiny_skia::Transform::from_scale(scale, scale),
            &mut pixmap.as_mut(),
        );
        let pixels: Rc<[u32]> = pixmap
            .pixels()
            .iter()
            .map(|pixel| {
                u32::from_le_bytes([pixel.blue(), pixel.green(), pixel.red(), pixel.alpha()])
            })
            .collect();
        sprites.insert((dancer, size), Rc::clone(&pixels));
        Some(pixels)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_dancer_frame_renders() {
        for animal in 0..3 {
            let mut frames = Vec::new();
            for pose in [Pose::Rest, Pose::LeftUp, Pose::RightUp] {
                for happy in [false, true] {
                    let frame = dancer(
                        Dancer {
                            animal,
                            pose,
                            happy,
                        },
                        48,
                    )
                    .unwrap();
                    assert!(frame.iter().any(|pixel| pixel >> 24 == 255));
                    assert!(!frames.contains(&frame), "{animal} {pose:?} {happy}");
                    frames.push(frame);
                }
            }
        }
    }

    #[test]
    fn bundled_art_renders_at_compact_dock_and_gallery_sizes() {
        for &icon in Icon::ALL {
            for size in [10, 16, 25, 40, 60] {
                let pixels = pixels(icon, size, [242, 247, 252]).unwrap();
                assert_eq!(pixels.len(), (size * size) as usize);
                assert!(
                    pixels.iter().any(|pixel| pixel >> 24 > 185),
                    "{icon:?} {size}"
                );
                assert!(pixels.contains(&0), "{icon:?} {size}");
                assert!(pixels.iter().all(|pixel| {
                    let alpha = pixel >> 24;
                    [0, 8, 16]
                        .iter()
                        .all(|&shift| (pixel >> shift) & 255 <= alpha)
                }));
            }
        }
        let gemini = pixels(Icon::Gemini, 25, [255; 3]).unwrap();
        assert!(gemini.iter().any(|pixel| {
            let [r, g, b, a] = pixel.to_le_bytes();
            a > 200 && (r.abs_diff(g) > 30 || b.abs_diff(g) > 30)
        }));
        let brand = pixels(Icon::GlassDrift, 48, [255; 3]).unwrap();
        assert!(brand.iter().any(|pixel| {
            let [b, g, r, a] = pixel.to_le_bytes();
            a > 200 && b > r.saturating_add(40) && g > 80
        }));
    }

    #[test]
    fn every_icon_renders_non_empty_at_16_24_48_and_96_px() {
        for &icon in Icon::ALL {
            for size in [16, 24, 48, 96] {
                let rendered = pixels(icon, size, [242, 247, 252]).unwrap();
                assert_eq!(rendered.len(), (size * size) as usize);
                assert!(
                    rendered.iter().any(|&pixel| pixel >> 24 > 0),
                    "{icon:?} at {size}px rendered empty"
                );
            }
        }
    }

    fn collect_files(dir: &std::path::Path, ext: &str, out: &mut Vec<std::path::PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                collect_files(&path, ext, out);
            } else if path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case(ext))
            {
                out.push(path);
            }
        }
    }

    #[test]
    fn every_svg_in_assets_parses_and_has_no_external_references() {
        let assets_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets");
        let mut svgs = Vec::new();
        collect_files(&assets_dir, "svg", &mut svgs);
        assert!(!svgs.is_empty());

        for path in svgs {
            let raw = std::fs::read_to_string(&path).unwrap();
            let normalized = raw.replace("\"1em\"", "\"24\"");
            assert!(
                usvg::Tree::from_str(&normalized, &usvg::Options::default()).is_ok(),
                "failed to parse SVG: {}",
                path.display()
            );

            let lower = raw
                .to_ascii_lowercase()
                .replace("xmlns=\"http://www.w3.org/2000/svg\"", "")
                .replace("xmlns:xlink=\"http://www.w3.org/1999/xlink\"", "");
            for forbidden in ["http://", "https://", "file://", "href=", "<image"] {
                assert!(
                    !lower.contains(forbidden),
                    "SVG {} contains forbidden external reference {forbidden:?}",
                    path.display()
                );
            }
            let mut rest = lower.as_str();
            while let Some((_, after)) = rest.split_once("url(") {
                let target = after
                    .split_once(')')
                    .map(|(inside, _)| inside.trim().trim_matches(['"', '\'']))
                    .unwrap_or("");
                assert!(
                    target.starts_with('#'),
                    "SVG {} has non-local url({target})",
                    path.display()
                );
                rest = after;
            }
        }
    }

    #[test]
    fn every_include_bytes_and_include_str_literal_file_exists() {
        let src_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut sources = Vec::new();
        collect_files(&src_dir, "rs", &mut sources);
        assert!(!sources.is_empty());

        let needles = [
            concat!("include_bytes", "!(\""),
            concat!("include_str", "!(\""),
        ];
        for source in sources {
            let contents = std::fs::read_to_string(&source).unwrap();
            let parent = source.parent().unwrap();
            for needle in needles {
                let mut rest = contents.as_str();
                while let Some((_, after)) = rest.split_once(needle) {
                    if let Some((rel, tail)) = after.split_once('"') {
                        let resolved = parent.join(rel);
                        assert!(
                            resolved.is_file(),
                            "{} references missing asset {}",
                            source.display(),
                            resolved.display()
                        );
                        rest = tail;
                    } else {
                        break;
                    }
                }
            }
        }
    }

    #[test]
    fn lru_cache_evicts_least_recently_used_and_respects_cap() {
        let mut cache = LruCache::new(3);
        cache.insert("a", 1);
        cache.insert("b", 2);
        cache.insert("c", 3);
        assert_eq!(cache.len(), 3);
        // Touch "a" so "b" becomes least recently used.
        assert_eq!(cache.get_mut(&"a"), Some(&mut 1));
        cache.insert("d", 4);
        assert_eq!(cache.len(), 3);
        assert!(cache.get_mut(&"b").is_none());
        assert_eq!(cache.get_mut(&"a"), Some(&mut 1));
        assert_eq!(cache.get_mut(&"c"), Some(&mut 3));
        assert_eq!(cache.get_mut(&"d"), Some(&mut 4));
    }

    #[test]
    fn icon_and_tree_caches_never_exceed_configured_caps() {
        for &icon in Icon::ALL {
            let _ = pixels(icon, 24, [255, 255, 255]);
        }
        TREES.with_borrow(|trees| assert!(trees.len() <= TREE_CACHE_CAP));
        RASTERS.with_borrow(|rasters| assert!(rasters.len() <= RASTER_CACHE_CAP));

        for size in [24, 32, 40, 48] {
            for animal in 0..3 {
                for pose in [Pose::Rest, Pose::LeftUp, Pose::RightUp] {
                    let _ = dancer(
                        Dancer {
                            animal,
                            pose,
                            happy: false,
                        },
                        size,
                    );
                }
            }
        }
        SPRITES.with_borrow(|sprites| assert!(sprites.len() <= SPRITE_CACHE_CAP));
    }
}
