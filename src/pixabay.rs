//! Pixabay wallpaper search, 24-hour caching, no-hotlinking local download,
//! JPEG/PNG validation, attribution credit persistence, and thumbnail decoding.
//!
//! Follows the Pixabay API documentation (<https://pixabay.com/api/docs/>) and
//! terms (<https://pixabay.com/service/about/api/>):
//! - Rate limit: 100 requests per 60 seconds per API key; backs off 60s on HTTP 429.
//! - Caching: search responses and grid thumbnails cached for at most 24 hours
//!   under `%LOCALAPPDATA%\GlassDrift\pixabay\` and pruned on startup.
//! - Query parameter `q` is capped at 100 URL-encoded bytes per Pixabay docs.
//! - Pagination is capped at Pixabay's 500 accessible `totalHits` limit.
//! - No hotlinking: chosen wallpapers are downloaded locally to
//!   `%LOCALAPPDATA%\GlassDrift\wallpapers\pixabay-<id>.<jpg|png>` alongside
//!   `pixabay-<id>.json` credit metadata.

use crate::{credentials, dock::Dib, net};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs::{self, OpenOptions};
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime};
use windows::Win32::Foundation::GlobalFree;
use windows::Win32::Graphics::Gdi::{PatBlt, WHITENESS};
use windows::Win32::System::Com::StructuredStorage::CreateStreamOnHGlobal;
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows::Win32::System::Ole::{IPicture, OleLoadPicture};
use windows::core::Interface;

pub const API_KEY_VAR: &str = "GLASSDRIFT_PIXABAY_API_KEY";
pub const MAX_QUERY_ENCODED_LEN: usize = 100;
pub const PER_PAGE: u32 = 30;
pub const MAX_TOTAL_HITS: u32 = 500;
pub const CACHE_TTL: Duration = Duration::from_secs(24 * 60 * 60);
pub const MAX_DOWNLOAD_BYTES: usize = 25 * 1024 * 1024;
pub const MAX_THUMB_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_API_JSON_BYTES: usize = 2 * 1024 * 1024;
pub const DEBOUNCE_MS: u32 = 500;
pub const RATE_LIMIT_BACKOFF: Duration = Duration::from_secs(60);
pub const RATE_LIMIT_MESSAGE: &str = "Pixabay rate limit reached, try again in a minute";

pub const CATEGORIES: [&str; 10] = [
    "",
    "backgrounds",
    "nature",
    "travel",
    "places",
    "animals",
    "buildings",
    "science",
    "computer",
    "transportation",
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Order {
    #[default]
    Popular,
    Latest,
}

impl Order {
    pub fn as_param(self) -> &'static str {
        match self {
            Self::Popular => "popular",
            Self::Latest => "latest",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Popular => "Popular",
            Self::Latest => "Latest",
        }
    }

    pub fn toggle(self) -> Self {
        match self {
            Self::Popular => Self::Latest,
            Self::Latest => Self::Popular,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchQuery {
    pub query: String,
    pub page: u32,
    pub min_width: u32,
    pub min_height: u32,
    pub order: Order,
    pub editors_choice: bool,
    pub category: Option<String>,
}

impl SearchQuery {
    #[cfg(test)]
    pub fn new(query: impl Into<String>, min_width: u32, min_height: u32) -> Self {
        Self {
            query: query.into(),
            page: 1,
            min_width: if min_width == 0 { 1920 } else { min_width },
            min_height: if min_height == 0 { 1080 } else { min_height },
            order: Order::Popular,
            editors_choice: false,
            category: None,
        }
    }

    pub fn effective_category(&self) -> Option<&str> {
        if let Some(cat) = self.category.as_deref().filter(|c| !c.is_empty()) {
            Some(cat)
        } else if self.query.trim().is_empty() {
            Some("backgrounds")
        } else {
            None
        }
    }

    pub fn effective_order(&self) -> Order {
        if self.query.trim().is_empty() && self.category.as_deref().unwrap_or("").is_empty() {
            Order::Popular
        } else {
            self.order
        }
    }

    /// Builds the Pixabay Search API URL (`q` URL-encoded and capped at 100 bytes).
    pub fn build_search_url(&self, api_key: &str) -> String {
        let encoded_q = encode_query_capped(&self.query, MAX_QUERY_ENCODED_LEN);
        let page = self.page.max(1);
        let mut url = format!(
            "https://pixabay.com/api/?key={}&q={encoded_q}&image_type=photo&orientation=horizontal&safesearch=true&order={}&per_page={PER_PAGE}&page={page}&min_width={}&min_height={}",
            net::query(api_key),
            self.effective_order().as_param(),
            self.min_width,
            self.min_height,
        );
        if self.editors_choice {
            url.push_str("&editors_choice=true");
        }
        if let Some(cat) = self.effective_category()
            && CATEGORIES.contains(&cat)
        {
            url.push_str("&category=");
            url.push_str(cat);
        }
        url
    }

    /// Stable FNV-1a cache key hash covering all query parameters (never the API key).
    pub fn cache_key(&self) -> String {
        let encoded_q = encode_query_capped(&self.query, MAX_QUERY_ENCODED_LEN);
        let canonical = format!(
            "q={encoded_q}|p={}|w={}|h={}|o={}|e={}|c={}",
            self.page.max(1),
            self.min_width,
            self.min_height,
            self.effective_order().as_param(),
            self.editors_choice,
            self.effective_category().unwrap_or(""),
        );
        format!("{:016x}", fnv1a_64(canonical.as_bytes()))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WallpaperHit {
    pub id: u64,
    pub page_url: String,
    pub tags: String,
    pub preview_url: String,
    pub webformat_url: String,
    pub large_image_url: String,
    pub full_hd_url: Option<String>,
    pub image_url: Option<String>,
    pub image_width: u32,
    pub image_height: u32,
    pub user: String,
    pub user_id: u64,
}

impl WallpaperHit {
    /// Returns the highest-resolution available download URL and whether it comes
    /// from full API access (`fullHDURL` or `imageURL`) rather than `largeImageURL`.
    pub fn best_download_url(&self) -> Option<(&str, bool)> {
        if let Some(url) = self.image_url.as_deref().filter(|u| !u.is_empty()) {
            return Some((url, true));
        }
        if let Some(url) = self.full_hd_url.as_deref().filter(|u| !u.is_empty()) {
            return Some((url, true));
        }
        (!self.large_image_url.is_empty()).then_some((self.large_image_url.as_str(), false))
    }

    pub fn thumbnail_url(&self) -> &str {
        if !self.webformat_url.is_empty() {
            &self.webformat_url
        } else {
            &self.preview_url
        }
    }

    pub fn author_url(&self) -> String {
        let slug: String = self
            .user
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
            .collect();
        if slug.is_empty() {
            format!("https://pixabay.com/users/{}/", self.user_id)
        } else {
            format!("https://pixabay.com/users/{slug}-{}/", self.user_id)
        }
    }

    pub fn credit_text(&self) -> String {
        format!("Photo by {} on Pixabay", self.user)
    }

    pub fn matches_query_terms(&self, query: &str) -> bool {
        let query_terms = normalized_terms(query);
        if query_terms.is_empty() {
            return true;
        }
        let tag_terms = normalized_terms(&self.tags);
        if tag_terms.is_empty() {
            return false;
        }
        query_terms.iter().any(|qt| {
            tag_terms
                .iter()
                .any(|tt| tt == qt || (qt.len() >= 3 && tt.contains(qt.as_str())))
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Credit {
    pub id: u64,
    pub user: String,
    pub user_id: u64,
    pub page_url: String,
    #[serde(default)]
    pub downloaded_width: u32,
    #[serde(default)]
    pub downloaded_height: u32,
}

impl Credit {
    pub fn from_hit(hit: &WallpaperHit, downloaded_width: u32, downloaded_height: u32) -> Self {
        Self {
            id: hit.id,
            user: hit.user.clone(),
            user_id: hit.user_id,
            page_url: hit.page_url.clone(),
            downloaded_width,
            downloaded_height,
        }
    }

    pub fn credit_text(&self) -> String {
        format!("Photo by {} on Pixabay", sanitize_plain_text(&self.user))
    }

    pub fn author_url(&self) -> String {
        let slug: String = self
            .user
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
            .collect();
        if slug.is_empty() {
            format!("https://pixabay.com/users/{}/", self.user_id)
        } else {
            format!("https://pixabay.com/users/{slug}-{}/", self.user_id)
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchPage {
    pub query: String,
    pub page: u32,
    pub total_hits: u32,
    pub total_pages: u32,
    pub hits: Vec<WallpaperHit>,
    pub empty_message: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SearchResult {
    NeedsKey,
    Page(SearchPage),
    Error(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageFormat {
    Jpeg,
    Png,
}

impl ImageFormat {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Jpeg => "jpg",
            Self::Png => "png",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ValidatedImage {
    pub format: ImageFormat,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DownloadedWallpaper {
    pub path: PathBuf,
    pub credit: Credit,
    pub smaller_than_screen: Option<String>,
}

static RATE_LIMITED_UNTIL: Mutex<Option<Instant>> = Mutex::new(None);

fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf29ce484222325u64;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

/// Strips control characters and HTML angle brackets so API strings never render markup.
pub fn sanitize_plain_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut last_space = true;
    for ch in raw.chars() {
        if ch.is_control() || matches!(ch, '<' | '>') {
            continue;
        }
        if ch.is_whitespace() {
            if !last_space {
                out.push(' ');
                last_space = true;
            }
        } else {
            out.push(ch);
            last_space = false;
        }
    }
    out.trim().to_owned()
}

/// Encodes `query` for Pixabay's `q` parameter so the URL-encoded string never
/// exceeds `max_encoded_bytes` (100 bytes per Pixabay docs) without splitting `%XX`.
pub fn encode_query_capped(raw: &str, max_encoded_bytes: usize) -> String {
    let clean = sanitize_plain_text(raw);
    let mut out = String::new();
    for ch in clean.chars() {
        let mut buf = [0u8; 4];
        let piece = if ch == ' ' {
            "+".to_owned()
        } else {
            net::query(ch.encode_utf8(&mut buf))
        };
        if out.len() + piece.len() > max_encoded_bytes {
            break;
        }
        out.push_str(&piece);
    }
    while out.ends_with('+') {
        out.pop();
    }
    out
}

/// Strips the `key` query parameter from any URL before logging or displaying.
pub fn sanitize_url_for_display(url: &str) -> String {
    let Some((base, query)) = url.split_once('?') else {
        return url.to_owned();
    };
    let kept: Vec<&str> = query
        .split('&')
        .filter(|pair| {
            let name = pair.split_once('=').map_or(*pair, |(k, _)| k);
            !name.eq_ignore_ascii_case("key")
        })
        .collect();
    if kept.is_empty() {
        base.to_owned()
    } else {
        format!("{base}?{}", kept.join("&"))
    }
}

/// Allows only HTTPS URLs hosted on `pixabay.com` or its subdomains (e.g. `cdn.pixabay.com`).
pub fn is_allowed_pixabay_url(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else {
        return false;
    };
    let Some((host, path)) = rest.split_once('/') else {
        return false;
    };
    if host.is_empty()
        || path.is_empty()
        || !host
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b".-".contains(&c))
    {
        return false;
    }
    let lower = host.to_ascii_lowercase();
    lower == "pixabay.com" || lower.ends_with(".pixabay.com")
}

fn normalized_terms(text: &str) -> Vec<String> {
    let mut terms = Vec::new();
    let mut current = String::new();
    for ch in text.chars() {
        if ch.is_alphanumeric() {
            for lc in ch.to_lowercase() {
                current.push(lc);
            }
        } else if !current.is_empty() {
            terms.push(std::mem::take(&mut current));
        }
    }
    if !current.is_empty() {
        terms.push(current);
    }
    terms
}

/// Parses and filters a Pixabay API search response.
pub fn parse_search_response(
    query: &SearchQuery,
    status: u32,
    bytes: &[u8],
) -> Result<SearchPage, String> {
    match status {
        200..=299 => {}
        429 => return Err(RATE_LIMIT_MESSAGE.into()),
        400 | 401 | 403 => {
            return Err("Pixabay rejected the API key. Check your key in Connect Pixabay.".into());
        }
        other => {
            return Err(format!(
                "Pixabay returned HTTP {other}. Please try again later."
            ));
        }
    }
    let data: Value =
        serde_json::from_slice(bytes).map_err(|_| "Pixabay returned an invalid response.")?;
    let total_hits = data["totalHits"]
        .as_u64()
        .unwrap_or(0)
        .min(u64::from(MAX_TOTAL_HITS)) as u32;
    let total_pages = total_hits.div_ceil(PER_PAGE).max(1);
    let raw_hits = data["hits"].as_array().map(Vec::as_slice).unwrap_or(&[]);

    let mut hits = Vec::new();
    for item in raw_hits {
        let Some(id) = item["id"].as_u64().filter(|&id| id > 0) else {
            continue;
        };
        let image_width = item["imageWidth"].as_u64().unwrap_or(0) as u32;
        let image_height = item["imageHeight"].as_u64().unwrap_or(0) as u32;
        // Filter out portrait images and hits smaller than the minimum monitor size.
        if image_width < image_height
            || image_width < query.min_width
            || image_height < query.min_height
        {
            continue;
        }
        let page_url = item["pageURL"]
            .as_str()
            .filter(|u| is_allowed_pixabay_url(u))
            .map(str::to_owned)
            .unwrap_or_else(|| format!("https://pixabay.com/photos/{id}/"));
        let preview_url = item["previewURL"]
            .as_str()
            .filter(|u| is_allowed_pixabay_url(u))
            .map(str::to_owned)
            .unwrap_or_default();
        let webformat_url = item["webformatURL"]
            .as_str()
            .filter(|u| is_allowed_pixabay_url(u))
            .map(str::to_owned)
            .unwrap_or_default();
        let large_image_url = item["largeImageURL"]
            .as_str()
            .filter(|u| is_allowed_pixabay_url(u))
            .map(str::to_owned)
            .unwrap_or_default();
        let full_hd_url = item["fullHDURL"]
            .as_str()
            .filter(|u| is_allowed_pixabay_url(u))
            .map(str::to_owned);
        let image_url = item["imageURL"]
            .as_str()
            .filter(|u| is_allowed_pixabay_url(u))
            .map(str::to_owned);
        if large_image_url.is_empty() && full_hd_url.is_none() && image_url.is_none() {
            continue;
        }
        let tags = sanitize_plain_text(item["tags"].as_str().unwrap_or(""));
        let user_raw = sanitize_plain_text(item["user"].as_str().unwrap_or(""));
        let user = if user_raw.is_empty() {
            "Pixabay artist".into()
        } else {
            user_raw
        };
        let user_id = item["user_id"].as_u64().unwrap_or(0);
        let hit = WallpaperHit {
            id,
            page_url,
            tags,
            preview_url,
            webformat_url,
            large_image_url,
            full_hd_url,
            image_url,
            image_width,
            image_height,
            user,
            user_id,
        };
        if !hit.matches_query_terms(&query.query) {
            continue;
        }
        hits.push(hit);
    }

    let clean_q = sanitize_plain_text(&query.query);
    let empty_message = if hits.is_empty() {
        Some(if clean_q.is_empty() {
            "No wallpapers found".into()
        } else {
            format!("No wallpapers found for \"{clean_q}\"")
        })
    } else {
        None
    };

    Ok(SearchPage {
        query: clean_q,
        page: query.page.max(1),
        total_hits,
        total_pages,
        hits,
        empty_message,
    })
}

/// Validates that `bytes` is a real JPEG or PNG image within `MAX_DOWNLOAD_BYTES`
/// and returns its decoded format and pixel dimensions.
pub fn validate_image_bytes(bytes: &[u8]) -> Result<ValidatedImage, String> {
    if bytes.is_empty() || bytes.len() > MAX_DOWNLOAD_BYTES {
        return Err("Downloaded file size is invalid.".into());
    }
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return validate_png(bytes);
    }
    if bytes.len() >= 4 && bytes[0] == 0xFF && bytes[1] == 0xD8 {
        return validate_jpeg(bytes);
    }
    Err("Downloaded file is not a valid JPEG or PNG image.".into())
}

fn validate_png(bytes: &[u8]) -> Result<ValidatedImage, String> {
    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    decoder.set_limits(png::Limits {
        bytes: 128 * 1024 * 1024,
    });
    let mut reader = decoder
        .read_info()
        .map_err(|_| "Downloaded file is not a valid PNG image.")?;
    let info = reader.info();
    let (width, height) = (info.width, info.height);
    if width == 0 || height == 0 || width > 16_384 || height > 16_384 {
        return Err("PNG dimensions are out of range.".into());
    }
    let out_len = reader.output_buffer_size();
    if out_len == 0 || out_len > 128 * 1024 * 1024 {
        return Err("PNG image buffer is too large.".into());
    }
    let mut buf = vec![0u8; out_len];
    reader
        .next_frame(&mut buf)
        .map_err(|_| "Downloaded PNG image is corrupted or truncated.")?;
    Ok(ValidatedImage {
        format: ImageFormat::Png,
        width,
        height,
    })
}

fn validate_jpeg(bytes: &[u8]) -> Result<ValidatedImage, String> {
    // Must end with EOI (0xFF 0xD9), allowing trailing padding NULs/whitespace.
    let trimmed_end = bytes
        .iter()
        .rposition(|&b| b != 0 && !b.is_ascii_whitespace())
        .map_or(0, |i| i + 1);
    if trimmed_end < 4 || bytes[trimmed_end - 2] != 0xFF || bytes[trimmed_end - 1] != 0xD9 {
        return Err("Downloaded JPEG image is truncated.".into());
    }
    let mut pos = 2usize;
    let mut dims: Option<(u32, u32)> = None;
    let mut saw_sos = false;
    while pos + 1 < trimmed_end {
        if bytes[pos] != 0xFF {
            return Err("Downloaded file is not a valid JPEG image.".into());
        }
        while pos < trimmed_end && bytes[pos] == 0xFF {
            pos += 1;
        }
        if pos >= trimmed_end {
            break;
        }
        let marker = bytes[pos];
        pos += 1;
        if marker == 0xD9 {
            break;
        }
        if marker == 0x01 || (0xD0..=0xD8).contains(&marker) {
            continue;
        }
        if pos + 2 > trimmed_end {
            return Err("Downloaded JPEG header is truncated.".into());
        }
        let seg_len = u16::from_be_bytes([bytes[pos], bytes[pos + 1]]) as usize;
        if seg_len < 2 || pos + seg_len > trimmed_end {
            return Err("Downloaded JPEG segment length is invalid.".into());
        }
        // SOF0 (Baseline), SOF1 (Extended), SOF2 (Progressive)
        if matches!(marker, 0xC0..=0xC2) {
            if seg_len < 7 {
                return Err("Downloaded JPEG SOF segment is truncated.".into());
            }
            let height = u32::from(u16::from_be_bytes([bytes[pos + 3], bytes[pos + 4]]));
            let width = u32::from(u16::from_be_bytes([bytes[pos + 5], bytes[pos + 6]]));
            if width == 0 || height == 0 || width > 16_384 || height > 16_384 {
                return Err("JPEG dimensions are out of range.".into());
            }
            dims = Some((width, height));
        }
        if marker == 0xDA {
            saw_sos = true;
            break;
        }
        pos += seg_len;
    }
    let Some((width, height)) = dims else {
        return Err("Downloaded JPEG is missing frame dimensions.".into());
    };
    if !saw_sos {
        return Err("Downloaded JPEG is missing image scan data.".into());
    }
    Ok(ValidatedImage {
        format: ImageFormat::Jpeg,
        width,
        height,
    })
}

pub fn app_data_dir() -> Result<PathBuf, String> {
    let local_data = std::env::var_os("LOCALAPPDATA")
        .filter(|value| !value.is_empty())
        .ok_or("Windows did not provide a local app data directory.")?;
    Ok(PathBuf::from(local_data).join(crate::DATA_DIR))
}

pub fn cache_dir() -> Result<PathBuf, String> {
    Ok(app_data_dir()?.join("pixabay"))
}

pub fn thumb_cache_dir() -> Result<PathBuf, String> {
    Ok(cache_dir()?.join("thumbs"))
}

pub fn wallpapers_dir() -> Result<PathBuf, String> {
    Ok(app_data_dir()?.join("wallpapers"))
}

/// Builds a safe wallpaper file path inside `dir` strictly from the numeric `id`.
pub fn wallpaper_path_in(dir: &Path, id: u64, format: ImageFormat) -> PathBuf {
    dir.join(format!("pixabay-{id}.{}", format.extension()))
}

/// Builds a safe credit sidecar path inside `dir` strictly from the numeric `id`.
pub fn credit_path_in(dir: &Path, id: u64) -> PathBuf {
    dir.join(format!("pixabay-{id}.json"))
}

fn is_fresh(path: &Path, ttl: Duration) -> bool {
    fs::metadata(path)
        .ok()
        .and_then(|meta| meta.modified().ok())
        .and_then(|modified| SystemTime::now().duration_since(modified).ok())
        .is_some_and(|age| age < ttl)
}

/// Deletes cached Pixabay JSON responses and grid thumbnails older than 24 hours.
/// Chosen wallpapers in `%LOCALAPPDATA%\GlassDrift\wallpapers\` are never deleted.
pub fn prune_expired_cache() {
    if let Ok(dir) = cache_dir() {
        prune_dir_older_than(&dir, CACHE_TTL);
    }
    if let Ok(dir) = thumb_cache_dir() {
        prune_dir_older_than(&dir, CACHE_TTL);
    }
}

pub(crate) fn prune_dir_older_than(dir: &Path, ttl: Duration) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if !ft.is_file() {
            continue;
        }
        let path = entry.path();
        if !is_fresh(&path, ttl) {
            let _ = fs::remove_file(&path);
        }
    }
}

fn write_file_safely(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|_| "Could not create GlassDrift data folder.")?;
    }
    let tmp = path.with_extension("tmp");
    let res = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(&tmp)
        .and_then(|mut f| {
            f.write_all(bytes)?;
            f.sync_all()
        });
    if res.is_err() {
        let _ = fs::remove_file(&tmp);
        return Err("Could not write file.".into());
    }
    if fs::rename(&tmp, path).is_err() {
        let _ = fs::remove_file(path);
        if fs::rename(&tmp, path).is_err() {
            let _ = fs::remove_file(&tmp);
            return Err("Could not replace file.".into());
        }
    }
    Ok(())
}

/// Executes a Pixabay search with 24-hour disk caching and 429 rate-limit backoff.
pub fn search(query: &SearchQuery) -> SearchResult {
    let Some(api_key) = credentials::get(&[API_KEY_VAR]) else {
        return SearchResult::NeedsKey;
    };
    let cache_file = cache_dir()
        .ok()
        .map(|dir| dir.join(format!("query-{}.json", query.cache_key())));
    if let Some(path) = cache_file.as_deref()
        && is_fresh(path, CACHE_TTL)
        && let Ok(cached_bytes) = fs::read(path)
        && let Ok(page) = parse_search_response(query, 200, &cached_bytes)
    {
        return SearchResult::Page(page);
    }

    if let Ok(guard) = RATE_LIMITED_UNTIL.lock()
        && guard.is_some_and(|until| Instant::now() < until)
    {
        return SearchResult::Error(RATE_LIMIT_MESSAGE.into());
    }

    let url = query.build_search_url(&api_key);
    let (status, bytes) = match net::get_response_no_redirect(&url, MAX_API_JSON_BYTES) {
        Ok(res) => res,
        Err(err) => return SearchResult::Error(err),
    };
    if status == 429 {
        if let Ok(mut guard) = RATE_LIMITED_UNTIL.lock() {
            *guard = Some(Instant::now() + RATE_LIMIT_BACKOFF);
        }
        return SearchResult::Error(RATE_LIMIT_MESSAGE.into());
    }
    match parse_search_response(query, status, &bytes) {
        Ok(page) => {
            if let Some(path) = cache_file.as_deref() {
                let _ = write_file_safely(path, &bytes);
            }
            SearchResult::Page(page)
        }
        Err(err) => SearchResult::Error(err),
    }
}

/// Downloads the chosen Pixabay wallpaper to `%LOCALAPPDATA%\GlassDrift\wallpapers\pixabay-<id>.<ext>`,
/// validates it as a real JPEG or PNG, saves its `pixabay-<id>.json` credit sidecar,
/// and reports if the image is smaller than the target monitor.
pub fn download_wallpaper(
    hit: &WallpaperHit,
    screen_size: (u32, u32),
) -> Result<DownloadedWallpaper, String> {
    let dir = wallpapers_dir()?;
    download_wallpaper_to(hit, &dir, screen_size)
}

fn download_wallpaper_to(
    hit: &WallpaperHit,
    dir: &Path,
    screen_size: (u32, u32),
) -> Result<DownloadedWallpaper, String> {
    let Some((url, is_full_res)) = hit.best_download_url() else {
        return Err("This Pixabay item has no downloadable image URL.".into());
    };
    if !is_allowed_pixabay_url(url) {
        return Err("Blocked wallpaper URL outside pixabay.com.".into());
    }
    let (status, bytes) = net::get_bytes_limited(url, MAX_DOWNLOAD_BYTES)?;
    match status {
        200..=299 => {}
        429 => return Err(RATE_LIMIT_MESSAGE.into()),
        other => return Err(format!("Could not download wallpaper (HTTP {other}).")),
    }
    let validated = validate_image_bytes(&bytes)?;
    save_validated_wallpaper(dir, hit, &bytes, validated, is_full_res, screen_size)
}

pub(crate) fn save_validated_wallpaper(
    dir: &Path,
    hit: &WallpaperHit,
    bytes: &[u8],
    validated: ValidatedImage,
    is_full_res: bool,
    screen_size: (u32, u32),
) -> Result<DownloadedWallpaper, String> {
    let image_path = wallpaper_path_in(dir, hit.id, validated.format);
    let credit_path = credit_path_in(dir, hit.id);
    write_file_safely(&image_path, bytes)?;

    let credit = Credit::from_hit(hit, validated.width, validated.height);
    let credit_json =
        serde_json::to_vec_pretty(&credit).map_err(|_| "Could not encode wallpaper credit.")?;
    write_file_safely(&credit_path, &credit_json)?;

    let smaller_than_screen = if validated.width < screen_size.0 || validated.height < screen_size.1
    {
        let reason = if !is_full_res {
            " (standard Pixabay API keys return largeImageURL up to 1280px)"
        } else {
            ""
        };
        Some(format!(
            "Downloaded image is {}×{}, smaller than your {}×{} screen{reason}.",
            validated.width, validated.height, screen_size.0, screen_size.1
        ))
    } else {
        None
    };

    Ok(DownloadedWallpaper {
        path: image_path,
        credit,
        smaller_than_screen,
    })
}

/// Reads the persisted Pixabay credit sidecar next to a downloaded wallpaper path,
/// if the path is a `pixabay-<id>.<jpg|png>` file.
pub fn credit_for_wallpaper_path(wallpaper_path: &Path) -> Option<Credit> {
    let stem = wallpaper_path.file_stem()?.to_str()?;
    let id_str = stem.strip_prefix("pixabay-")?;
    if id_str.is_empty() || !id_str.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let sidecar = wallpaper_path.with_extension("json");
    let bytes = fs::read(sidecar).ok()?;
    let mut credit: Credit = serde_json::from_slice(&bytes).ok()?;
    credit.user = sanitize_plain_text(&credit.user);
    if !is_allowed_pixabay_url(&credit.page_url) {
        credit.page_url = format!("https://pixabay.com/photos/{}/", credit.id);
    }
    Some(credit)
}

/// Fetches and caches a Pixabay grid thumbnail (max 24h) and decodes it to premultiplied BGRA.
pub fn fetch_thumbnail_bgra(
    hit: &WallpaperHit,
    target_w: usize,
    target_h: usize,
) -> Option<Vec<u32>> {
    let url = hit.thumbnail_url();
    if !is_allowed_pixabay_url(url) {
        return None;
    }
    let cache_path = thumb_cache_dir()
        .ok()
        .map(|dir| dir.join(format!("thumb-{}.img", hit.id)));
    let bytes = if let Some(path) = cache_path.as_deref()
        && is_fresh(path, CACHE_TTL)
        && let Ok(cached) = fs::read(path)
    {
        cached
    } else {
        let (status, downloaded) = net::get_bytes_limited(url, MAX_THUMB_BYTES).ok()?;
        if !(200..=299).contains(&status) {
            return None;
        }
        let _ = validate_image_bytes(&downloaded).ok()?;
        if let Some(path) = cache_path.as_deref() {
            let _ = write_file_safely(path, &downloaded);
        }
        downloaded
    };
    decode_thumbnail_bgra(&bytes, target_w, target_h)
}

/// Decodes a validated JPEG or PNG thumbnail into a `target_w x target_h` premultiplied BGRA buffer.
pub fn decode_thumbnail_bgra(bytes: &[u8], target_w: usize, target_h: usize) -> Option<Vec<u32>> {
    if target_w == 0 || target_h == 0 || target_w > 1024 || target_h > 1024 {
        return None;
    }
    if bytes.len() > MAX_THUMB_BYTES {
        return None;
    }
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return decode_png_thumbnail(bytes, target_w, target_h);
    }
    decode_ole_thumbnail(bytes, target_w as i32, target_h as i32)
}

/// Like `decode_thumbnail_bgra`, for the user's own wallpaper, which is often
/// larger than a downloaded thumbnail may be.
pub fn decode_wallpaper_sample(bytes: &[u8], width: usize, height: usize) -> Option<Vec<u32>> {
    if bytes.len() > 40 * 1024 * 1024 {
        return None;
    }
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return decode_png_thumbnail(bytes, width, height);
    }
    decode_ole_thumbnail(bytes, width as i32, height as i32)
}

fn decode_png_thumbnail(bytes: &[u8], target_w: usize, target_h: usize) -> Option<Vec<u32>> {
    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().ok()?;
    let mut source = vec![0u8; reader.output_buffer_size()];
    let frame = reader.next_frame(&mut source).ok()?;
    let (w, h) = (frame.width as usize, frame.height as usize);
    if w == 0 || h == 0 || w.checked_mul(h)? > 16_000_000 {
        return None;
    }
    let buf_len = frame.buffer_size().min(source.len());
    let mut rgba = Vec::with_capacity(w * h * 4);
    match frame.color_type {
        png::ColorType::Rgba => rgba.extend_from_slice(&source[..buf_len]),
        png::ColorType::Rgb => {
            for rgb in source[..buf_len].as_chunks::<3>().0 {
                rgba.extend_from_slice(&[rgb[0], rgb[1], rgb[2], 255]);
            }
        }
        png::ColorType::Grayscale => {
            for &g in &source[..buf_len] {
                rgba.extend_from_slice(&[g, g, g, 255]);
            }
        }
        png::ColorType::GrayscaleAlpha => {
            for ga in source[..buf_len].as_chunks::<2>().0 {
                rgba.extend_from_slice(&[ga[0], ga[0], ga[0], ga[1]]);
            }
        }
        png::ColorType::Indexed => return None,
    }
    if rgba.len() < w * h * 4 {
        return None;
    }
    // Center-crop ("cover") into target_w x target_h.
    let scale = (target_w as f32 / w as f32).max(target_h as f32 / h as f32);
    let crop_w = (target_w as f32 / scale).min(w as f32);
    let crop_h = (target_h as f32 / scale).min(h as f32);
    let ox = (w as f32 - crop_w) * 0.5;
    let oy = (h as f32 - crop_h) * 0.5;
    let mut out = vec![0u32; target_w * target_h];
    for ty in 0..target_h {
        let sy = ((oy + (ty as f32 + 0.5) / scale) as usize).min(h - 1);
        for tx in 0..target_w {
            let sx = ((ox + (tx as f32 + 0.5) / scale) as usize).min(w - 1);
            let idx = (sy * w + sx) * 4;
            let r = u32::from(rgba[idx]);
            let g = u32::from(rgba[idx + 1]);
            let b = u32::from(rgba[idx + 2]);
            out[ty * target_w + tx] = (0xFFu32 << 24) | (r << 16) | (g << 8) | b;
        }
    }
    Some(out)
}

fn decode_ole_thumbnail(bytes: &[u8], target_w: i32, target_h: i32) -> Option<Vec<u32>> {
    let size = bytes.len();
    if size == 0 {
        return None;
    }
    unsafe {
        let hglobal = GlobalAlloc(GMEM_MOVEABLE, size).ok()?;
        let ptr = GlobalLock(hglobal);
        if ptr.is_null() {
            let _ = GlobalFree(Some(hglobal));
            return None;
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr.cast::<u8>(), size);
        let _ = GlobalUnlock(hglobal);
        let Ok(stream) = CreateStreamOnHGlobal(hglobal, true) else {
            let _ = GlobalFree(Some(hglobal));
            return None;
        };
        let mut raw_pic: *mut std::ffi::c_void = std::ptr::null_mut();
        if OleLoadPicture(&stream, size as i32, false, &IPicture::IID, &mut raw_pic).is_err()
            || raw_pic.is_null()
        {
            return None;
        }
        let picture = IPicture::from_raw(raw_pic);
        let src_w = picture.Width().ok()?;
        let src_h = picture.Height().ok()?;
        if src_w <= 0 || src_h <= 0 {
            return None;
        }
        let mut dib = Dib::new(target_w, target_h).ok()?;
        let _ = PatBlt(dib.dc, 0, 0, target_w, target_h, WHITENESS);
        // Center-crop in HIMETRIC coordinates.
        let target_aspect = target_w as f64 / target_h as f64;
        let src_aspect = src_w as f64 / src_h as f64;
        let (crop_x, crop_y, crop_w, crop_h) = if src_aspect > target_aspect {
            let cw = (src_h as f64 * target_aspect).round() as i32;
            ((src_w - cw) / 2, 0, cw.max(1), src_h)
        } else {
            let ch = (src_w as f64 / target_aspect).round() as i32;
            (0, (src_h - ch) / 2, src_w, ch.max(1))
        };
        // IPicture::Render uses bottom-up Y in HIMETRIC units.
        let y_src = src_h - crop_y;
        picture
            .Render(
                dib.dc,
                0,
                0,
                target_w,
                target_h,
                crop_x,
                y_src,
                crop_w,
                -crop_h,
                std::ptr::null(),
            )
            .ok()?;
        let pixels: Vec<u32> = dib
            .pixels()
            .iter()
            .map(|&p| (p & 0x00FF_FFFF) | 0xFF00_0000)
            .collect();
        Some(pixels)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_RESPONSE: &[u8] = br#"{
        "total": 4200,
        "totalHits": 500,
        "hits": [
            {
                "id": 736885,
                "pageURL": "https://pixabay.com/photos/tree-sunset-clouds-sky-silhouette-736885/",
                "tags": "mountains, sunset, alpine landscape",
                "previewURL": "https://cdn.pixabay.com/photo/2015/04/23/22/00/tree-736885_150.jpg",
                "webformatURL": "https://pixabay.com/get/g123_640.jpg",
                "largeImageURL": "https://pixabay.com/get/g123_1280.jpg",
                "fullHDURL": "https://pixabay.com/get/g123_1920.jpg",
                "imageWidth": 3840,
                "imageHeight": 2160,
                "user": "Bessi",
                "user_id": 909086
            },
            {
                "id": 900001,
                "pageURL": "https://pixabay.com/photos/portrait-900001/",
                "tags": "mountains, portrait",
                "previewURL": "https://cdn.pixabay.com/photo/portrait_150.jpg",
                "webformatURL": "https://pixabay.com/get/p_640.jpg",
                "largeImageURL": "https://pixabay.com/get/p_1280.jpg",
                "imageWidth": 2000,
                "imageHeight": 3000,
                "user": "PortraitAuthor",
                "user_id": 11
            },
            {
                "id": 900002,
                "pageURL": "https://pixabay.com/photos/unrelated-900002/",
                "tags": "coffee, espresso, mug",
                "previewURL": "https://cdn.pixabay.com/photo/coffee_150.jpg",
                "webformatURL": "https://pixabay.com/get/c_640.jpg",
                "largeImageURL": "https://pixabay.com/get/c_1280.jpg",
                "imageWidth": 3000,
                "imageHeight": 2000,
                "user": "Barista",
                "user_id": 12
            },
            {
                "id": 900003,
                "pageURL": "https://pixabay.com/photos/tiny-900003/",
                "tags": "mountains, peak",
                "previewURL": "https://cdn.pixabay.com/photo/tiny_150.jpg",
                "webformatURL": "https://pixabay.com/get/t_640.jpg",
                "largeImageURL": "https://pixabay.com/get/t_1280.jpg",
                "imageWidth": 1280,
                "imageHeight": 720,
                "user": "Tiny",
                "user_id": 13
            },
            {
                "id": 900004,
                "pageURL": "https://pixabay.com/photos/sanitized-900004/",
                "tags": "<b>mountains</b>, snow\npeaks",
                "previewURL": "https://cdn.pixabay.com/photo/s_150.jpg",
                "webformatURL": "https://pixabay.com/get/s_640.jpg",
                "largeImageURL": "https://pixabay.com/get/s_1280.jpg",
                "imageWidth": 2560,
                "imageHeight": 1440,
                "user": "<script>Alex</script>",
                "user_id": 44
            }
        ]
    }"#;

    #[test]
    fn search_parser_filters_portrait_small_unrelated_and_sanitizes_markup() {
        let query = SearchQuery::new("mountains", 1920, 1080);
        let page = parse_search_response(&query, 200, SAMPLE_RESPONSE).unwrap();
        assert_eq!(page.total_hits, 500);
        assert_eq!(page.hits.len(), 2);

        let first = &page.hits[0];
        assert_eq!(first.id, 736885);
        assert_eq!(
            first.best_download_url(),
            Some(("https://pixabay.com/get/g123_1920.jpg", true))
        );
        assert_eq!(first.credit_text(), "Photo by Bessi on Pixabay");
        assert_eq!(
            first.author_url(),
            "https://pixabay.com/users/Bessi-909086/"
        );

        // Missing optional fullHDURL/imageURL falls back to largeImageURL, and markup is stripped.
        let second = &page.hits[1];
        assert_eq!(second.id, 900004);
        assert_eq!(
            second.best_download_url(),
            Some(("https://pixabay.com/get/s_1280.jpg", false))
        );
        assert!(!second.user.contains('<') && !second.user.contains('>'));
        assert!(!second.tags.contains('<') && !second.tags.contains('\n'));
    }

    #[test]
    fn search_parser_handles_empty_hits_rate_limit_and_errors_without_leaking_key() {
        let query = SearchQuery::new("unicorn fjord", 1920, 1080);
        let empty =
            parse_search_response(&query, 200, br#"{"total":0,"totalHits":0,"hits":[]}"#).unwrap();
        assert!(empty.hits.is_empty());
        assert_eq!(
            empty.empty_message.as_deref(),
            Some("No wallpapers found for \"unicorn fjord\"")
        );

        let rate = parse_search_response(&query, 429, b"rate limit").unwrap_err();
        assert_eq!(rate, RATE_LIMIT_MESSAGE);

        let auth =
            parse_search_response(&query, 400, b"Invalid API key secret_px_999").unwrap_err();
        assert!(!auth.contains("secret_px_999"));
        assert!(parse_search_response(&query, 200, b"{not json").is_err());
    }

    #[test]
    fn query_url_encoding_caps_at_100_bytes_and_sanitizes_key() {
        let long = "mountain ".repeat(25);
        let encoded = encode_query_capped(&long, MAX_QUERY_ENCODED_LEN);
        assert!(encoded.len() <= MAX_QUERY_ENCODED_LEN);
        assert!(!encoded.ends_with('+'));

        let empty_q = SearchQuery::new("   ", 2560, 1440);
        let url = empty_q.build_search_url("secret_key_abc");
        assert!(url.contains("category=backgrounds"));
        assert!(url.contains("order=popular"));
        assert!(url.contains("safesearch=true"));
        assert!(url.contains("min_width=2560&min_height=1440"));

        let safe = sanitize_url_for_display(&url);
        assert!(!safe.contains("secret_key_abc"));
        assert!(!safe.contains("key="));
        assert!(safe.contains("category=backgrounds"));
    }

    #[test]
    fn host_allowlist_accepts_pixabay_https_only() {
        assert!(is_allowed_pixabay_url("https://pixabay.com/photos/1/"));
        assert!(is_allowed_pixabay_url(
            "https://cdn.pixabay.com/photo/a.jpg"
        ));
        assert!(!is_allowed_pixabay_url(
            "http://cdn.pixabay.com/photo/a.jpg"
        ));
        assert!(!is_allowed_pixabay_url("https://evilpixabay.com/a.jpg"));
        assert!(!is_allowed_pixabay_url(
            "https://pixabay.com.evil.example/a.jpg"
        ));
        assert!(!is_allowed_pixabay_url("https://user@pixabay.com/a.jpg"));
    }

    #[test]
    fn image_validator_accepts_real_png_and_jpeg_and_rejects_fake_bytes() {
        // Real 2x1 PNG encoded with the png crate.
        let mut png_bytes = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut png_bytes, 2, 1);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder.write_header().unwrap();
            writer
                .write_image_data(&[255, 0, 0, 255, 0, 255, 0, 255])
                .unwrap();
        }
        let validated_png = validate_image_bytes(&png_bytes).unwrap();
        assert_eq!(validated_png.format, ImageFormat::Png);
        assert_eq!((validated_png.width, validated_png.height), (2, 1));

        // Minimal structurally valid JPEG (SOI + SOF0 1920x1080 + SOS + EOI).
        let jpeg_bytes: Vec<u8> = vec![
            0xFF, 0xD8, // SOI
            0xFF, 0xC0, 0x00, 0x0B, 0x08, 0x04, 0x38, 0x07, 0x80, 0x01, 0x01, 0x11,
            0x00, // SOF0 1920x1080
            0xFF, 0xDA, 0x00, 0x08, 0x01, 0x01, 0x00, 0x00, 0x3F, 0x00, // SOS
            0x00, // dummy entropy byte
            0xFF, 0xD9, // EOI
        ];
        let validated_jpg = validate_image_bytes(&jpeg_bytes).unwrap();
        assert_eq!(validated_jpg.format, ImageFormat::Jpeg);
        assert_eq!((validated_jpg.width, validated_jpg.height), (1920, 1080));

        assert!(validate_image_bytes(b"<html>not an image</html>").is_err());
        assert!(validate_image_bytes(b"").is_err());
        assert!(validate_image_bytes(&jpeg_bytes[..jpeg_bytes.len() - 2]).is_err());
    }

    #[test]
    fn wallpaper_save_uses_numeric_id_only_persists_credit_and_flags_small_images() {
        let dir =
            std::env::temp_dir().join(format!("glassdrift-pixabay-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let hit = WallpaperHit {
            id: 424242,
            page_url: "https://pixabay.com/photos/mountains-424242/".into(),
            tags: "mountains".into(),
            preview_url: "https://cdn.pixabay.com/photo/p.jpg".into(),
            webformat_url: "https://pixabay.com/get/w.jpg".into(),
            large_image_url: "https://pixabay.com/get/l.jpg".into(),
            full_hd_url: None,
            image_url: None,
            image_width: 4000,
            image_height: 2250,
            user: "../../evil<name>".into(),
            user_id: 77,
        };
        let saved = save_validated_wallpaper(
            &dir,
            &hit,
            b"fake-already-validated",
            ValidatedImage {
                format: ImageFormat::Jpeg,
                width: 1280,
                height: 720,
            },
            false,
            (1920, 1080),
        )
        .unwrap();
        assert_eq!(saved.path, dir.join("pixabay-424242.jpg"));
        assert!(saved.smaller_than_screen.is_some());

        let loaded = credit_for_wallpaper_path(&saved.path).unwrap();
        assert_eq!(loaded.id, 424242);
        assert_eq!(loaded.user_id, 77);
        assert!(!loaded.user.contains('<'));
        assert!(loaded.credit_text().ends_with("on Pixabay"));

        let _ = fs::remove_dir_all(&dir);
    }
}
