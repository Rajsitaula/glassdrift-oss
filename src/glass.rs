use crate::dock::Dib;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};
use std::time::Instant;
use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowRect, IsIconic, IsWindowVisible, SetWindowDisplayAffinity, WDA_EXCLUDEFROMCAPTURE,
    WDA_NONE,
};

pub const DRAG_INTERVAL_MS: u32 = 16;
pub const STILL_INTERVAL_MS: u32 = 1_000;
const DRAG_CAPTURE_STEP: i32 = 2;
static GLASS_FINISH: AtomicU8 = AtomicU8::new(0);

pub fn set_finish(finish: u8) {
    GLASS_FINISH.store(finish.min(2), Ordering::Relaxed);
}

/// The theme's glass body and card colours, and whether it is dark, held here so
/// painting a pixel costs one load. Starts as the light theme.
static TINT: AtomicU64 = AtomicU64::new(0x00fc_f8f6_00f4_e8e4);

pub fn set_tint(dark: bool, [sr, sg, sb]: [u8; 3], [cr, cg, cb]: [u8; 3]) {
    let surface = u32::from_be_bytes([u8::from(dark), sr, sg, sb]);
    let card = u32::from_be_bytes([0, cr, cg, cb]);
    TINT.store(
        u64::from(card) << 32 | u64::from(surface),
        Ordering::Relaxed,
    );
}

#[inline]
/// Whether the finish is Liquid, the clear one.
pub fn liquid() -> bool {
    GLASS_FINISH.load(Ordering::Relaxed) == 0
}

fn current_tint() -> (bool, [u8; 3], [u8; 3]) {
    let held = TINT.load(Ordering::Relaxed);
    let [dark, sr, sg, sb] = (held as u32).to_be_bytes();
    let [_, cr, cg, cb] = ((held >> 32) as u32).to_be_bytes();
    (dark != 0, [sr, sg, sb], [cr, cg, cb])
}

struct DragSource {
    region: RECT,
    step: i32,
    dib: Dib,
}

pub struct Sampler {
    buffer: Option<Dib>,
    snapshot: Option<Snapshot>,
    scratch: Vec<u32>,
    temp: Vec<u32>,
    frosted: Vec<u32>,
    region: Option<RECT>,
    drag_source: Option<DragSource>,
    revision: u64,
}

impl Sampler {
    pub fn new() -> Self {
        Self {
            buffer: None,
            snapshot: None,
            scratch: Vec::new(),
            temp: Vec::new(),
            frosted: Vec::new(),
            region: None,
            drag_source: None,
            revision: 0,
        }
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn update(
        &mut self,
        origin: POINT,
        width: i32,
        surface_height: i32,
        monitor: RECT,
        scale: f32,
    ) -> bool {
        // Upright, the live source is the column beside it, towards the middle.
        let upright = surface_height > width;
        let strip_height = if upright {
            surface_height
        } else {
            surface_height.min((56.0 * scale).round() as i32)
        };
        let panel_bottom = origin.y + surface_height;
        let above = origin.y - monitor.top;
        let below = monitor.bottom - panel_bottom;
        let beside = if origin.x - monitor.left < monitor.right - origin.x - width {
            origin.x + width
        } else {
            origin.x - width
        };
        let source_x = if upright { beside } else { origin.x };
        let (source_y, height) = if upright {
            (origin.y, surface_height)
        } else if above >= strip_height || above >= below {
            let height = strip_height.min(above);
            (origin.y - height, height)
        } else {
            (panel_bottom, strip_height.min(below))
        };
        if width <= 0 || height <= 0 {
            return self.clear();
        }
        self.size_buffer(width, height);
        let Some(buffer) = &mut self.buffer else {
            return self.clear();
        };
        unsafe {
            let desktop = GetDC(None);
            if desktop.is_invalid() {
                return self.clear();
            }
            // The adjacent strip gives the glass a live source without
            // copying its own icons and highlights back into the next frame.
            let copied = BitBlt(
                buffer.dc,
                0,
                0,
                width,
                height,
                Some(desktop),
                source_x,
                source_y,
                SRCCOPY,
            );
            let _ = GdiFlush();
            ReleaseDC(None, desktop);
            if copied.is_err() {
                return self.clear();
            }
        }
        self.finish(surface_height, 0, scale)
    }

    pub fn update_region(
        &mut self,
        surface: RECT,
        cover: Option<RECT>,
        monitor: RECT,
        scale: f32,
    ) -> bool {
        let pad = (20.0 * scale).round() as i32;
        let region = RECT {
            left: surface.left - pad,
            top: surface.top - pad,
            right: surface.right + pad,
            bottom: surface.bottom + pad,
        };
        let width = region.right - region.left;
        let height = region.bottom - region.top;
        self.size_buffer(width, height);
        let Some(buffer) = self.buffer.as_mut() else {
            return self.clear();
        };
        let visible = intersection(region, monitor).unwrap_or(region);
        let covered = cover.and_then(|cover| intersection(visible, cover));
        if let Some(hole) = covered {
            let copied = if let Some(drag) = self.drag_source.as_mut() {
                let (dw, dh) = (drag.dib.width, drag.dib.height);
                copy_region_stepped(
                    buffer,
                    region,
                    drag.dib.pixels(),
                    drag.region,
                    dw,
                    dh,
                    drag.step,
                    hole,
                )
            } else if let Some((source_region, frame)) = self.region.zip(self.snapshot.as_ref()) {
                copy_region(buffer, region, frame.pixels.as_slice(), source_region, hole)
            } else {
                false
            };
            if !copied {
                return false;
            }
        }
        if !read_screen(buffer, region, visible, covered) {
            return false;
        }
        // Extend the nearest display pixels if the panel sits against a monitor edge.
        if visible != region {
            let pixels = buffer.pixels();
            for y in region.top..region.bottom {
                for x in region.left..region.right {
                    let src_x = x.clamp(visible.left, visible.right - 1) - region.left;
                    let src_y = y.clamp(visible.top, visible.bottom - 1) - region.top;
                    let dst = ((y - region.top) * width + x - region.left) as usize;
                    pixels[dst] = pixels[(src_y * width + src_x) as usize];
                }
            }
        }
        let changed = self.finish(surface.bottom - surface.top, pad, scale);
        self.region = self.snapshot.as_ref().map(|_| region);
        changed
    }

    /// Whether the frame it has is of what is behind `surface`.
    fn holds(&self, surface: RECT, scale: f32) -> bool {
        let pad = (20.0 * scale).round() as i32;
        self.snapshot.is_some()
            && self.region.is_some_and(|region| {
                (region.left, region.top, region.right, region.bottom)
                    == (
                        surface.left - pad,
                        surface.top - pad,
                        surface.right + pad,
                        surface.bottom + pad,
                    )
            })
    }

    pub fn begin_drag(&mut self, monitor: RECT, cover: RECT) {
        let Some((region, frame)) = self.region.zip(self.snapshot.as_ref()) else {
            return;
        };
        let Some(covered) = intersection(monitor, cover) else {
            return;
        };
        if intersection(covered, region) != Some(covered) {
            return;
        }
        let step = DRAG_CAPTURE_STEP;
        let (dib_w, dib_h) = drag_capture_size(monitor, step);
        if dib_w <= 0 || dib_h <= 0 {
            return;
        }
        let Ok(mut dib) = Dib::new(dib_w, dib_h) else {
            return;
        };
        // Capture only the active monitor at half resolution (matching drag_frame's 2x stride)
        // instead of allocating a full virtual-desktop bitmap across all monitors.
        if read_screen_scaled(&dib, monitor)
            && copy_region_downsampled(&mut dib, monitor, step, &frame.pixels, region, covered)
        {
            self.drag_source = Some(DragSource {
                region: monitor,
                step,
                dib,
            });
        }
    }

    pub fn end_drag(&mut self) {
        self.drag_source = None;
    }

    pub fn drag_frame(&mut self, surface: RECT, monitor: RECT, scale: f32) -> Option<Snapshot> {
        let drag = self.drag_source.as_mut()?;
        let visible = intersection(drag.region, monitor).unwrap_or(drag.region);
        let width = (surface.right - surface.left + 1) / 2;
        let height = (surface.bottom - surface.top + 1) / 2;
        let (dw, dh) = (drag.dib.width, drag.dib.height);
        let pixels = sample_drag_region_stepped(
            drag.dib.pixels(),
            drag.region,
            dw,
            dh,
            drag.step,
            surface,
            visible,
        );
        crate::perf::record_capture(true, true);
        Some(Snapshot {
            width,
            height,
            surface_height: height,
            pad: 0,
            blurred: blur(
                &pixels,
                width as usize,
                height as usize,
                (2.0 * scale).round().max(1.0) as usize,
            ),
            pixels,
        })
    }

    fn size_buffer(&mut self, width: i32, height: i32) {
        if self
            .buffer
            .as_ref()
            .is_none_or(|dib| dib.width != width || dib.height != height)
        {
            self.buffer = Dib::new(width, height).ok();
        }
    }

    fn finish(&mut self, surface_height: i32, pad: i32, scale: f32) -> bool {
        let Some(buffer) = self.buffer.as_mut() else {
            return self.clear();
        };
        let (width, height) = (buffer.width, buffer.height);
        let pixels = buffer.pixels();
        // Failed or protected sources can yield black pixels. Avoid magnifying a blank frame.
        let looks_blank = pixels.iter().step_by(41).all(|pixel| pixel & 0xffffff == 0);
        if pad == 0 && looks_blank {
            let cleared = self.clear();
            crate::perf::record_capture(cleared, false);
            return cleared;
        }
        if self.snapshot.as_ref().is_some_and(|frame| {
            frame.width == width
                && frame.height == height
                && frame.surface_height == surface_height
                && frame.pad == pad
                && frames_equal_rgb(&frame.pixels, pixels)
        }) {
            crate::perf::record_capture(false, false);
            return false;
        }
        let blur_radius = (4.0 * scale).round().max(1.0) as usize;
        let mut frame = self.snapshot.take().unwrap_or_else(|| Snapshot {
            width,
            height,
            surface_height,
            pad,
            pixels: Vec::new(),
            blurred: Vec::new(),
        });
        frame.width = width;
        frame.height = height;
        frame.surface_height = surface_height;
        frame.pad = pad;
        frame.pixels.resize(pixels.len(), 0);
        frame.pixels.copy_from_slice(pixels);
        blur_into(
            &frame.pixels,
            &mut self.scratch,
            &mut frame.blurred,
            width as usize,
            height as usize,
            blur_radius,
        );
        self.snapshot = Some(frame);
        self.revision = self.revision.wrapping_add(1);
        crate::perf::record_capture(true, true);
        true
    }

    pub fn clear(&mut self) -> bool {
        self.region = None;
        self.end_drag();
        let had = self.snapshot.take().is_some();
        if had {
            self.revision = self.revision.wrapping_add(1);
        }
        had
    }

    /// Release retained DIBs and scratch pixel buffers when the owning window has stayed hidden.
    pub fn release_buffers(&mut self) -> bool {
        let had = self.buffer.is_some()
            || self.snapshot.is_some()
            || self.drag_source.is_some()
            || self.scratch.capacity() > 0
            || self.temp.capacity() > 0
            || self.frosted.capacity() > 0;
        self.buffer = None;
        self.region = None;
        self.end_drag();
        if self.snapshot.take().is_some() {
            self.revision = self.revision.wrapping_add(1);
        }
        self.scratch = Vec::new();
        self.temp = Vec::new();
        self.frosted = Vec::new();
        had
    }

    /// The snapshot blurred further, so large panels never leave the text
    /// behind them readable.
    pub fn frosted(&self, scale: f32) -> Option<Snapshot> {
        let frame = self.snapshot.as_ref()?;
        let (width, height) = (frame.width as usize, frame.height as usize);
        let radius = (11.0 * scale).round().max(1.0) as usize;
        let blurred = blur(&frame.blurred, width, height, radius);
        Some(Snapshot {
            width: frame.width,
            height: frame.height,
            surface_height: frame.surface_height,
            pad: frame.pad,
            blurred: blur(&blurred, width, height, radius),
            pixels: frame.pixels.clone(),
        })
    }

    fn frosted_view(&mut self, scale: f32) -> Option<SnapshotView<'_>> {
        let frame = self.snapshot.as_ref()?;
        let (width, height) = (frame.width as usize, frame.height as usize);
        let deep = if GLASS_FINISH.load(Ordering::Relaxed) == 1 {
            11.0
        } else {
            6.0
        };
        let radius = (deep * scale).round().max(1.0) as usize;
        blur_into(
            &frame.blurred,
            &mut self.scratch,
            &mut self.temp,
            width,
            height,
            radius,
        );
        blur_into(
            &self.temp,
            &mut self.scratch,
            &mut self.frosted,
            width,
            height,
            radius,
        );
        Some(SnapshotView {
            width: frame.width,
            height: frame.height,
            surface_height: frame.surface_height,
            pad: frame.pad,
            pixels: &frame.pixels,
            blurred: &self.frosted,
        })
    }

    pub fn frame(&self) -> Option<&Snapshot> {
        self.snapshot.as_ref()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct RenderKey {
    dark: bool,
    width: i32,
    height: i32,
    scale_bits: u32,
    radius_bits: u32,
    sidebar_divider: Option<i32>,
    reduced_density: bool,
}

struct ScopedAffinity(HWND);

impl Drop for ScopedAffinity {
    fn drop(&mut self) {
        unsafe {
            let _ = SetWindowDisplayAffinity(self.0, WDA_NONE);
        }
    }
}

/// Shared live-glass surface controller for panels and popups.
///
/// `WDA_EXCLUDEFROMCAPTURE` is set only around a single `DwmFlush` + `BitBlt`,
/// never for the length of a drag: on some screens it hides the window outright.
pub struct LiveGlass {
    sampler: Sampler,
    image: Option<Dib>,
    key: Option<RenderKey>,
    dragging: bool,
    last_drag_step: Option<Instant>,
}

impl LiveGlass {
    pub fn new() -> Self {
        Self {
            sampler: Sampler::new(),
            image: None,
            key: None,
            dragging: false,
            last_drag_step: None,
        }
    }

    /// Hands a panel drawn for the README the glass it would have captured.
    #[cfg(test)]
    pub(crate) fn show_image(&mut self, image: Dib) {
        self.image = Some(image);
    }

    pub fn image(&self) -> Option<&Dib> {
        self.image.as_ref()
    }

    pub fn has_image(&self) -> bool {
        self.image.is_some()
    }

    pub fn is_dragging(&self) -> bool {
        self.dragging
    }

    pub fn drag_ready(&self) -> bool {
        self.last_drag_step
            .is_none_or(|t| t.elapsed().as_millis() >= u128::from(DRAG_INTERVAL_MS))
    }

    /// Takes the desktop around the window before it moves, to draw the glass
    /// from while it is dragged.
    pub fn begin_drag(&mut self, current_bounds: RECT) {
        if self.dragging {
            return;
        }
        self.dragging = true;
        self.last_drag_step = None;
        if let Some(monitor) = monitor_rect_for(current_bounds) {
            self.sampler.begin_drag(monitor, current_bounds);
        }
    }

    pub fn end_drag(&mut self) {
        self.dragging = false;
        self.last_drag_step = None;
        self.sampler.end_drag();
    }

    pub fn clear(&mut self, _: HWND) -> bool {
        self.end_drag();
        self.sampler.clear();
        self.key = None;
        self.image.take().is_some()
    }

    /// Free all glass bitmaps and scratch buffers after the owning window stays hidden.
    pub fn release_buffers(&mut self, _: HWND) -> bool {
        self.end_drag();
        let sampler_freed = self.sampler.release_buffers();
        self.key = None;
        let image_freed = self.image.take().is_some();
        sampler_freed || image_freed
    }

    pub fn capture(
        &mut self,
        hwnd: HWND,
        rect: RECT,
        disabled: bool,
        scale: f32,
        radius: f32,
        sidebar_divider: Option<i32>,
    ) -> bool {
        let (width, height) = (rect.right - rect.left, rect.bottom - rect.top);
        if disabled || width <= 0 || height <= 0 {
            self.sampler.clear();
            self.key = None;
            return self.image.take().is_some();
        }
        if unsafe { IsIconic(hwnd).as_bool() } {
            return false;
        }
        if self.dragging {
            self.last_drag_step = Some(Instant::now());
        }
        let Some(monitor) = monitor_rect_for(rect) else {
            return false;
        };

        // A dragged window keeps its glass if there is nothing to redraw it from.
        if self.dragging {
            let Some(drag_frame) = self.sampler.drag_frame(rect, monitor, scale) else {
                return false;
            };
            let Some(dib) = ensure_dib(&mut self.image, width, height) else {
                return false;
            };
            render_liquid_view(
                dib.pixels(),
                width,
                height,
                Some(drag_frame.as_view()),
                scale,
                scale * 0.5,
                radius,
                sidebar_divider,
                true,
            );
            self.key = None;
            return true;
        }

        let reduced_density =
            self.dragging && (width as usize).saturating_mul(height as usize) > 1_500_000;
        let next_key = RenderKey {
            dark: crate::theme::is_dark(),
            width,
            height,
            scale_bits: scale.to_bits(),
            radius_bits: radius.to_bits(),
            sidebar_divider,
            reduced_density,
        };
        let visible = unsafe { IsWindowVisible(hwnd).as_bool() };
        // Reading behind a window on screen means hiding it from capture for a
        // moment, which makes it blink. One that has not moved or changed keeps
        // the picture it has.
        if visible
            && !self.dragging
            && self.key == Some(next_key)
            && self.sampler.holds(rect, scale)
            && self
                .image
                .as_ref()
                .is_some_and(|dib| dib.width == width && dib.height == height)
        {
            return false;
        }
        let updated = if !visible {
            self.sampler.update_region(rect, None, monitor, scale)
        } else if unsafe { SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE).is_ok() } {
            let _reset = ScopedAffinity(hwnd);
            unsafe {
                let _ = DwmFlush();
            }
            self.sampler.update_region(rect, None, monitor, scale)
        } else {
            let cover = unsafe {
                let mut current = RECT::default();
                GetWindowRect(hwnd, &mut current).is_ok().then_some(current)
            };
            self.sampler.update_region(rect, cover, monitor, scale)
        };

        if !updated
            && self.key == Some(next_key)
            && self
                .image
                .as_ref()
                .is_some_and(|dib| dib.width == width && dib.height == height)
        {
            return false;
        }

        let frame = self.sampler.frosted_view(scale);
        if frame.is_none() && sidebar_divider.is_none() {
            self.key = None;
            return self.image.take().is_some();
        }
        let Some(dib) = ensure_dib(&mut self.image, width, height) else {
            return false;
        };
        render_liquid_view(
            dib.pixels(),
            width,
            height,
            frame,
            scale,
            scale,
            radius,
            sidebar_divider,
            reduced_density,
        );
        self.key = Some(next_key);
        true
    }
}

fn ensure_dib(slot: &mut Option<Dib>, width: i32, height: i32) -> Option<&mut Dib> {
    if width <= 0 || height <= 0 {
        return None;
    }
    if slot
        .as_ref()
        .is_none_or(|dib| dib.width != width || dib.height != height)
    {
        *slot = Dib::new(width, height).ok();
    }
    slot.as_mut()
}

fn monitor_rect_for(rect: RECT) -> Option<RECT> {
    let center = POINT {
        x: rect.left + (rect.right - rect.left) / 2,
        y: rect.top + (rect.bottom - rect.top) / 2,
    };
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    unsafe {
        let monitor = MonitorFromPoint(center, MONITOR_DEFAULTTONEAREST);
        GetMonitorInfoW(monitor, &mut info)
            .as_bool()
            .then_some(info.rcMonitor)
    }
}

fn drag_capture_size(monitor: RECT, step: i32) -> (i32, i32) {
    let step = step.max(1);
    let width = (monitor.right - monitor.left).max(0);
    let height = (monitor.bottom - monitor.top).max(0);
    ((width + step - 1) / step, (height + step - 1) / step)
}

fn frames_equal_rgb(a: &[u32], b: &[u32]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    // Fast strided probe rejects changed frames in ~1/37th the work before checking exact match.
    if !a
        .iter()
        .step_by(37)
        .zip(b.iter().step_by(37))
        .all(|(x, y)| (x ^ y) & 0xffffff == 0)
    {
        return false;
    }
    a.iter().zip(b.iter()).all(|(x, y)| (x ^ y) & 0xffffff == 0)
}

fn read_screen_scaled(buffer: &Dib, source: RECT) -> bool {
    let src_w = source.right - source.left;
    let src_h = source.bottom - source.top;
    if src_w <= 0 || src_h <= 0 || buffer.width <= 0 || buffer.height <= 0 {
        return false;
    }
    unsafe {
        let desktop = GetDC(None);
        if desktop.is_invalid() {
            return false;
        }
        let _ = SetStretchBltMode(buffer.dc, HALFTONE);
        let copied = StretchBlt(
            buffer.dc,
            0,
            0,
            buffer.width,
            buffer.height,
            Some(desktop),
            source.left,
            source.top,
            src_w,
            src_h,
            SRCCOPY,
        )
        .as_bool();
        let _ = GdiFlush();
        ReleaseDC(None, desktop);
        copied
    }
}

#[cfg(test)]
fn sample_drag_region(pixels: &[u32], desktop: RECT, surface: RECT, visible: RECT) -> Vec<u32> {
    sample_drag_region_stepped(
        pixels,
        desktop,
        desktop.right - desktop.left,
        desktop.bottom - desktop.top,
        1,
        surface,
        visible,
    )
}

fn sample_drag_region_stepped(
    pixels: &[u32],
    source_rect: RECT,
    source_width: i32,
    source_height: i32,
    source_step: i32,
    surface: RECT,
    visible: RECT,
) -> Vec<u32> {
    let step = source_step.max(1);
    let max_x = (source_width - 1).max(0);
    let max_y = (source_height - 1).max(0);
    let mut region = Vec::with_capacity(
        (((surface.right - surface.left + 1) / 2) * ((surface.bottom - surface.top + 1) / 2))
            as usize,
    );
    if pixels.is_empty() || source_width <= 0 || source_height <= 0 {
        return region;
    }
    // Sample in desktop coordinates so a fixed feature stays in the same place
    // on screen as the glass moves over it.
    for y in (surface.top..surface.bottom).step_by(2) {
        let sy =
            ((y.clamp(visible.top, visible.bottom - 1) - source_rect.top) / step).clamp(0, max_y);
        let row = sy * source_width;
        for x in (surface.left..surface.right).step_by(2) {
            let sx = ((x.clamp(visible.left, visible.right - 1) - source_rect.left) / step)
                .clamp(0, max_x);
            region.push(pixels[(row + sx) as usize]);
        }
    }
    region
}

fn copy_region_downsampled(
    buffer: &mut Dib,
    target: RECT,
    step: i32,
    pixels: &[u32],
    source: RECT,
    region: RECT,
) -> bool {
    if intersection(region, source) != Some(region) || step <= 0 {
        return false;
    }
    let source_width = source.right - source.left;
    let source_height = source.bottom - source.top;
    if source_width <= 0 || source_height <= 0 || buffer.width <= 0 || buffer.height <= 0 {
        return false;
    }
    let target_width = buffer.width;
    let target_height = buffer.height;
    let target_pixels = buffer.pixels();
    let dst_left = ((region.left - target.left) / step).clamp(0, target_width);
    let dst_right = ((region.right - target.left + step - 1) / step).clamp(0, target_width);
    let dst_top = ((region.top - target.top) / step).clamp(0, target_height);
    let dst_bottom = ((region.bottom - target.top + step - 1) / step).clamp(0, target_height);
    for dy in dst_top..dst_bottom {
        let sy = (target.top + dy * step - source.top).clamp(0, source_height - 1);
        for dx in dst_left..dst_right {
            let sx = (target.left + dx * step - source.left).clamp(0, source_width - 1);
            target_pixels[(dy * target_width + dx) as usize] =
                pixels[(sy * source_width + sx) as usize];
        }
    }
    true
}

#[allow(clippy::too_many_arguments)]
fn copy_region_stepped(
    buffer: &mut Dib,
    target: RECT,
    pixels: &[u32],
    source: RECT,
    source_width: i32,
    source_height: i32,
    step: i32,
    region: RECT,
) -> bool {
    if intersection(region, source) != Some(region)
        || source_width <= 0
        || source_height <= 0
        || step <= 0
    {
        return false;
    }
    let target_width = buffer.width;
    let target_pixels = buffer.pixels();
    for y in region.top..region.bottom {
        let sy = ((y - source.top) / step).clamp(0, source_height - 1);
        let to_row = (y - target.top) * target_width;
        for x in region.left..region.right {
            let sx = ((x - source.left) / step).clamp(0, source_width - 1);
            target_pixels[(to_row + x - target.left) as usize] =
                pixels[(sy * source_width + sx) as usize];
        }
    }
    true
}

fn copy_region(buffer: &mut Dib, target: RECT, pixels: &[u32], source: RECT, region: RECT) -> bool {
    if intersection(region, source) != Some(region) {
        return false;
    }
    let source_width = source.right - source.left;
    let target_width = buffer.width;
    let target_pixels = buffer.pixels();
    let length = (region.right - region.left) as usize;
    for y in region.top..region.bottom {
        let from = ((y - source.top) * source_width + region.left - source.left) as usize;
        let to = ((y - target.top) * target_width + region.left - target.left) as usize;
        target_pixels[to..to + length].copy_from_slice(&pixels[from..from + length]);
    }
    true
}

fn read_screen(buffer: &Dib, region: RECT, visible: RECT, covered: Option<RECT>) -> bool {
    let pieces = if let Some(hole) = covered {
        [
            RECT {
                bottom: hole.top,
                ..visible
            },
            RECT {
                top: hole.bottom,
                ..visible
            },
            RECT {
                top: hole.top,
                bottom: hole.bottom,
                right: hole.left,
                ..visible
            },
            RECT {
                top: hole.top,
                bottom: hole.bottom,
                left: hole.right,
                ..visible
            },
        ]
    } else {
        [visible, RECT::default(), RECT::default(), RECT::default()]
    };
    unsafe {
        let desktop = GetDC(None);
        if desktop.is_invalid() {
            return false;
        }
        let copied = pieces.into_iter().all(|rect| {
            rect.right <= rect.left
                || rect.bottom <= rect.top
                || BitBlt(
                    buffer.dc,
                    rect.left - region.left,
                    rect.top - region.top,
                    rect.right - rect.left,
                    rect.bottom - rect.top,
                    Some(desktop),
                    rect.left,
                    rect.top,
                    SRCCOPY,
                )
                .is_ok()
        });
        let _ = GdiFlush();
        ReleaseDC(None, desktop);
        copied
    }
}

fn intersection(a: RECT, b: RECT) -> Option<RECT> {
    let rect = RECT {
        left: a.left.max(b.left),
        top: a.top.max(b.top),
        right: a.right.min(b.right),
        bottom: a.bottom.min(b.bottom),
    };
    (rect.left < rect.right && rect.top < rect.bottom).then_some(rect)
}

#[derive(Clone, Copy)]
struct SnapshotView<'a> {
    width: i32,
    height: i32,
    surface_height: i32,
    pad: i32,
    pixels: &'a [u32],
    blurred: &'a [u32],
}

impl SnapshotView<'_> {
    #[inline]
    fn color(self, x: f32, y: f32, sharp: bool) -> [u8; 3] {
        let pad = self.pad as f32;
        let x = (pad + x).round().clamp(0.0, (self.width - 1) as f32) as usize;
        let scale = (self.height - 2 * self.pad) as f32 / self.surface_height as f32;
        let y = (pad + y * scale)
            .round()
            .clamp(0.0, (self.height - 1) as f32) as usize;
        let index = y * self.width as usize + x;
        rgb(if sharp {
            self.pixels[index]
        } else {
            self.blurred[index]
        })
    }
}

pub struct Snapshot {
    width: i32,
    height: i32,
    surface_height: i32,
    pad: i32,
    pixels: Vec<u32>,
    blurred: Vec<u32>,
}

impl Snapshot {
    #[inline]
    fn as_view(&self) -> SnapshotView<'_> {
        SnapshotView {
            width: self.width,
            height: self.height,
            surface_height: self.surface_height,
            pad: self.pad,
            pixels: &self.pixels,
            blurred: &self.blurred,
        }
    }

    #[inline]
    fn color(&self, x: f32, y: f32, sharp: bool) -> [u8; 3] {
        self.as_view().color(x, y, sharp)
    }
}

#[derive(Clone, Copy, PartialEq)]
pub struct Material {
    pub scale: f32,
    pub contrast: bool,
    pub opacity: u8,
    pub tint: u8,
}

impl Material {
    /// Light liquid glass for panels: the desktop shows through gently
    /// magnified, still recognisable under a thin veil that thickens only over
    /// dark backgrounds. It bends and splits colour at the rim and catches a
    /// sheen from the upper left.
    pub fn liquid(
        self,
        frame: &Snapshot,
        point: [f32; 2],
        bounds: [f32; 4],
        radius: f32,
    ) -> [u8; 3] {
        liquid_at(self.scale, frame.as_view(), point, bounds, radius)
    }

    pub fn shade(
        self,
        frame: Option<&Snapshot>,
        point: [f32; 2],
        bounds: [f32; 4],
        radius: f32,
    ) -> ([u8; 3], u8, f32) {
        self.shade_for(crate::theme::is_dark(), frame, point, bounds, radius)
    }

    fn shade_for(
        self,
        dark: bool,
        frame: Option<&Snapshot>,
        [x, y]: [f32; 2],
        bounds: [f32; 4],
        radius: f32,
    ) -> ([u8; 3], u8, f32) {
        let d = distance([x, y], bounds, radius);
        if d > 1.0 {
            return ([0; 3], 0, d);
        }
        let depth = ((y - bounds[1]) / (bounds[3] - bounds[1])).clamp(0.0, 1.0);
        let line = (1.1 - (d + 0.45).abs()).clamp(0.0, 1.0);
        if self.contrast {
            return (mix([0, 0, 0], [255; 3], line), 255, d);
        }
        let tint = f32::from(self.tint) / 100.0;
        let skin = crate::theme::skin_for(dark);
        let neutral = if dark { [19, 21, 27] } else { [244, 245, 248] };
        let ink = mix(neutral, skin.surface, tint);
        let opacity = f32::from(self.opacity) / 100.0;
        if GLASS_FINISH.load(Ordering::Relaxed) == 2 {
            let fill = mix(ink, [255; 3], line * (0.34 - 0.18 * depth));
            return (fill, 255, d);
        }
        if let Some(frame) = frame {
            let frosted = GLASS_FINISH.load(Ordering::Relaxed) == 1;
            let lens = Lens::of(bounds);
            let inset = (-d).max(0.0);
            // Frosted blurs; Liquid stays nearly sharp, softened by a pixel.
            let sample = |sx: f32, sy: f32| {
                let at = |dx: f32, dy: f32| {
                    frame.color((sx + dx) * self.scale, (sy + dy) * self.scale, !frosted)
                };
                if frosted {
                    return at(0.0, 0.0);
                }
                let taps = [at(-0.7, -0.7), at(0.7, -0.7), at(-0.7, 0.7), at(0.7, 0.7)];
                std::array::from_fn(|i| {
                    (taps.iter().map(|tap| u16::from(tap[i])).sum::<u16>() / 4) as u8
                })
            };
            let source = if !frosted && inset < lens.band {
                lens.see(inset, [x, y], sample)
            } else {
                sample(x, y)
            };
            let luma = (f32::from(source[0]) * 54.0
                + f32::from(source[1]) * 183.0
                + f32::from(source[2]) * 19.0)
                / 65_280.0;
            // Clear glass closes up only where the ink would be lost.
            let against = if dark { luma } else { 1.0 - luma };
            if frosted {
                let center = mix(source, ink, 0.55 + 0.40 * opacity);
                let highlight = line * (0.30 - depth * 0.18);
                return (mix(center, [235, 247, 255], highlight), 255, d);
            }
            let weight = if dark { 0.25 } else { 0.50 };
            let cover = weight * opacity + 0.40 * against * against;
            let center = mix(rich(source), ink, cover);
            let shine = lens.shine(inset, normal([x, y], bounds, radius));
            (lit(center, shine), 255, d)
        } else {
            let color = mix(ink, [229, 241, 248], line * (0.40 - 0.21 * depth));
            let alpha = (0.25 + 0.64 * opacity) * 255.0;
            (color, alpha.round() as u8, d)
        }
    }
}

pub fn rgb(pixel: u32) -> [u8; 3] {
    [(pixel >> 16) as u8, (pixel >> 8) as u8, pixel as u8]
}

pub fn packed([r, g, b]: [u8; 3]) -> u32 {
    (u32::from(r) << 16) | (u32::from(g) << 8) | u32::from(b)
}

pub fn mix(a: [u8; 3], b: [u8; 3], weight: f32) -> [u8; 3] {
    std::array::from_fn(|i| {
        (f32::from(a[i]) * (1.0 - weight) + f32::from(b[i]) * weight).round() as u8
    })
}

#[inline]
pub fn distance([x, y]: [f32; 2], [l, t, r, b]: [f32; 4], radius: f32) -> f32 {
    let dx = (x - (l + r) * 0.5).abs() - (r - l) * 0.5 + radius;
    let dy = (y - (t + b) * 0.5).abs() - (b - t) * 0.5 + radius;
    if dx > 0.0 && dy > 0.0 {
        (dx * dx + dy * dy).sqrt() - radius
    } else {
        dx.max(dy) - radius
    }
}

/// The widest the lens at the edge of a panel gets.
const BEVEL: f32 = 30.0;

// The liquid optics follow LiquidGlassWindows by pxlkeshi (MIT). See
// THIRD_PARTY_NOTICES.md.

/// How far in from the rim the lens reaches, as a part of the shorter side.
const LENS_BAND: f32 = 0.3;
/// The furthest a rim looks in towards the middle of its pane.
const REACH: f32 = 120.0;
/// How far red and blue are sampled apart.
const CHROMA: f32 = 2.0;
/// Of the light falling on the rim, how much the hairline keeps where none hits.
const HAIRLINE: f32 = 0.22;
const SPECULAR: f32 = 0.62;

/// The shape of the lens on a pane of some size.
#[derive(Clone, Copy)]
struct Lens {
    centre: [f32; 2],
    band: f32,
    size: f32,
    reach: [f32; 2],
    spine: [f32; 2],
}

impl Lens {
    fn of([left, top, right, bottom]: [f32; 4]) -> Self {
        let [half_w, half_h] = [(right - left) * 0.5, (bottom - top) * 0.5];
        let size = half_w.min(half_h) * 2.0;
        Self {
            centre: [left + half_w, top + half_h],
            band: (LENS_BAND * size).min(BEVEL),
            size,
            // A long pill pulls from no further than a little past its short
            // side.
            reach: [
                half_w.min(half_h * 1.5).min(REACH),
                half_h.min(half_w * 1.5).min(REACH),
            ],
            spine: [(half_w - half_h).max(0.0), (half_h - half_w).max(0.0)],
        }
    }

    /// The backdrop seen through the rim: each point looks towards the middle,
    /// as far as a circular lens bends it, red and blue a little apart.
    fn see(self, inset: f32, [x, y]: [f32; 2], sample: impl Fn(f32, f32) -> [u8; 3]) -> [u8; 3] {
        let from_centre = 1.0 - (inset / self.band).clamp(0.0, 1.0);
        let bent = 1.0 - (1.0 - from_centre * from_centre).max(0.0).sqrt();
        // Measured from the pane's spine, so a long one bends straight in along
        // its sides and only turns at its ends.
        let [px, py] = [(x, 0), (y, 1)].map(|(at, axis)| {
            let from = at - self.centre[axis];
            from - from.clamp(-self.spine[axis], self.spine[axis])
        });
        let length = (px * px + py * py).sqrt().max(1e-3);
        let [dx, dy] = [px / length, py / length];
        let [sx, sy] = [x - bent * dx * self.reach[0], y - bent * dy * self.reach[1]];
        // The fringes fade out at the very edge.
        let apart = CHROMA * (inset / (0.02 * self.size)).clamp(0.0, 1.0);
        [
            sample(sx - dx * apart, sy - dy * apart)[0],
            sample(sx, sy)[1],
            sample(sx + dx * apart, sy + dy * apart)[2],
        ]
    }

    /// How much light the rim throws back: a hairline all round, gathering at
    /// the corner facing the upper left and at the one opposite.
    fn shine(self, inset: f32, [nx, ny]: [f32; 2]) -> f32 {
        let facing = -(nx + ny) * std::f32::consts::FRAC_1_SQRT_2;
        let lobe = facing.max(0.0).powi(3) + 0.8 * (-facing).max(0.0).powi(3);
        let lit = HAIRLINE + (1.0 - HAIRLINE) * lobe.min(1.0);
        let line = if inset < 8.0 {
            0.85 * (-inset * inset).exp() + 0.15 * (-inset).exp()
        } else {
            0.0
        };
        let near = 1.0 - (inset / self.band).clamp(0.0, 1.0);
        (SPECULAR * lit * (line + 0.14 * lobe * near * near * near)).min(1.0)
    }
}

/// Adds `light` as light does, so that a little of it still shows on dark glass.
fn lit(color: [u8; 3], light: f32) -> [u8; 3] {
    color.map(|channel| {
        let linear = (f32::from(channel) / 255.0).powi(2);
        ((linear + (1.0 - linear) * light).sqrt() * 255.0).round() as u8
    })
}

/// The colours behind, a fifth richer.
fn rich(source: [u8; 3]) -> [u8; 3] {
    let luma = 0.2126 * f32::from(source[0])
        + 0.7152 * f32::from(source[1])
        + 0.0722 * f32::from(source[2]);
    source.map(|channel| (luma + (f32::from(channel) - luma) * 1.2).clamp(0.0, 255.0) as u8)
}

/// Which way the edge of a pane faces, nearest to a point.
fn normal([x, y]: [f32; 2], bounds: [f32; 4], radius: f32) -> [f32; 2] {
    [
        distance([x + 0.5, y], bounds, radius) - distance([x - 0.5, y], bounds, radius),
        distance([x, y + 0.5], bounds, radius) - distance([x, y - 0.5], bounds, radius),
    ]
}

/// A bead of coloured liquid glass, for what is switched on: the colour seen
/// through, a bright crown, and light caught on the rim. Liquid finish only.
pub fn bead([x, y]: [f32; 2], bounds: [f32; 4], radius: f32, color: [u8; 3]) -> ([u8; 3], u8, f32) {
    let d = distance([x, y], bounds, radius);
    if d > 1.0 {
        return ([0; 3], 0, d);
    }
    let height = (bounds[3] - bounds[1]).max(1.0);
    let t = ((y - bounds[1]) / height).clamp(0.0, 1.0);
    let inset = (-d).max(0.0);
    let crown = (1.0 - t / 0.55).max(0.0).powi(2);
    // Light gathers again along the foot, as it does in a drop.
    let foot = ((t - 0.6) / 0.4).clamp(0.0, 1.0);
    let glow = (1.0 - inset / (height * 0.22)).clamp(0.0, 1.0);
    let body = mix(color, [255; 3], 0.34 * crown + 0.16 * glow + 0.10 * foot);
    let fill = lit(body, shine([x, y], bounds, radius));
    let alpha = 208.0 + 40.0 * (1.0 - inset / 3.0).clamp(0.0, 1.0);
    (fill, alpha.round() as u8, d)
}

/// White on a deep colour, near black on a pale one.
pub fn ink_on([r, g, b]: [u8; 3]) -> [u8; 3] {
    let luma = 0.2126 * f32::from(r) + 0.7152 * f32::from(g) + 0.0722 * f32::from(b);
    if luma > 168.0 { [18, 22, 30] } else { [255; 3] }
}

/// The light on the rim of a pane, for what draws its own fill inside one.
pub fn shine(point: [f32; 2], bounds: [f32; 4], radius: f32) -> f32 {
    let inset = (-distance(point, bounds, radius)).max(0.0);
    Lens::of(bounds).shine(inset, normal(point, bounds, radius))
}

#[inline]
fn glass_pixel(source: [u8; 3], t: f32) -> [u8; 3] {
    let finish = GLASS_FINISH.load(Ordering::Relaxed);
    let (dark, surface, card) = current_tint();
    if finish == 2 {
        return mix(surface, card, t * 0.72);
    }
    let luma =
        (u32::from(source[0]) * 54 + u32::from(source[1]) * 183 + u32::from(source[2]) * 19) / 256;
    // Dark text needs help over dark backdrops, light text over bright ones.
    let against = if dark {
        luma as f32 / 255.0
    } else {
        1.0 - luma as f32 / 255.0
    };
    if finish == 1 {
        let vivid = source.map(|channel| {
            (luma as f32 + (f32::from(channel) - luma as f32) * 1.35).clamp(0.0, 255.0) as u8
        });
        let glass = mix(vivid, surface, 0.80 + 0.12 * against);
        // The far corner sinks slightly, which gives the slab its depth.
        let sheen = if dark { 0.08 } else { 0.20 } * (1.0 - (t / 0.55).min(1.0)).powi(2);
        let depth = 0.07 * ((t - 0.55) / 0.45).clamp(0.0, 1.0);
        let shade = if dark { [0, 0, 0] } else { card };
        return mix(mix(glass, [255; 3], sheen), shade, depth);
    }
    let veil = if dark { 0.28 } else { 0.42 };
    mix(rich(source), surface, veil + 0.34 * against)
}

#[inline]
fn diagonal([x, y]: [f32; 2], [left, top, right, bottom]: [f32; 4]) -> f32 {
    (((x - left) / (right - left) + (y - top) / (bottom - top)) * 0.5).clamp(0.0, 1.0)
}

#[inline]
fn interior_at(scale: f32, frame: SnapshotView<'_>, point: [f32; 2], bounds: [f32; 4]) -> [u8; 3] {
    // Flat in the middle: what is behind is seen as it is, only blurred.
    let source = frame.color(point[0] * scale, point[1] * scale, false);
    glass_pixel(source, diagonal(point, bounds))
}

#[inline]
fn liquid_at(
    scale: f32,
    frame: SnapshotView<'_>,
    [x, y]: [f32; 2],
    bounds: [f32; 4],
    radius: f32,
) -> [u8; 3] {
    let edge = distance([x, y], bounds, radius);
    let inset = (-edge).max(0.0);
    let line = (1.0 - (inset - 0.7).abs() / 1.2).max(0.0);
    if GLASS_FINISH.load(Ordering::Relaxed) == 1 {
        // A plain pane with one fine lit edge: nothing bends or splits.
        return mix(
            interior_at(scale, frame, [x, y], bounds),
            [255; 3],
            line * 0.28,
        );
    }
    let lens = Lens::of(bounds);
    if inset >= lens.band {
        return interior_at(scale, frame, [x, y], bounds);
    }
    let source = lens.see(inset, [x, y], |sx, sy| {
        frame.color(sx * scale, sy * scale, false)
    });
    let glass = glass_pixel(source, diagonal([x, y], bounds));
    lit(glass, lens.shine(inset, normal([x, y], bounds, radius)))
}

pub fn render_liquid(
    pixels: &mut [u32],
    width: i32,
    height: i32,
    frame: &Snapshot,
    scale: f32,
    radius: f32,
) {
    render_liquid_view(
        pixels,
        width,
        height,
        Some(frame.as_view()),
        scale,
        scale,
        radius,
        None,
        false,
    );
}

#[allow(clippy::too_many_arguments)]
fn render_liquid_view(
    pixels: &mut [u32],
    width: i32,
    height: i32,
    frame: Option<SnapshotView<'_>>,
    layout_scale: f32,
    sample_scale: f32,
    radius: f32,
    sidebar_divider: Option<i32>,
    reduced_density: bool,
) {
    if width <= 0 || height <= 0 {
        return;
    }
    let w = width as usize;
    let h = height as usize;
    let inv_scale = 1.0 / layout_scale;
    let bounds = [
        0.0,
        0.0,
        width as f32 * inv_scale,
        height as f32 * inv_scale,
    ];
    let direct_view = frame.filter(|view| {
        (layout_scale - sample_scale).abs() <= 1e-5
            && view.pad >= 0
            && view.width - 2 * view.pad == width
            && view.height - 2 * view.pad == height
            && view.surface_height == height
    });
    let safe_x = ((radius.max(BEVEL) * layout_scale).ceil() as usize + 1).min(w / 2);
    let safe_y = ((BEVEL * layout_scale).ceil() as usize + 1).min(h / 2);

    let dark = crate::theme::is_dark();
    let tint_sidebar = |col: usize, glass: [u8; 3]| {
        let tint = if dark { [87, 112, 143] } else { [255; 3] };
        match sidebar_divider {
            Some(divider) if col as i32 == divider => mix(glass, tint, 0.7),
            Some(divider) if (col as i32) < divider => mix(glass, tint, 0.28),
            _ => glass,
        }
    };
    let paint_pixel = |col: usize, y: f32, vertical: f32| -> u32 {
        let x = col as f32 * inv_scale;
        let glass = match frame {
            Some(view) => liquid_at(sample_scale, view, [x, y], bounds, radius),
            None => crate::theme::frost(None, x / bounds[2].max(1.0), vertical),
        };
        packed(tint_sidebar(col, glass))
    };

    let paint_single_row = |py: usize, row: &mut [u32]| {
        let y = py as f32 * inv_scale;
        let vertical = y / bounds[3].max(1.0);
        if let Some(view) = direct_view
            && py >= safe_y
            && py + safe_y < h
            && safe_x * 2 < w
        {
            let interior_end = w - safe_x;
            for (col, pixel) in row[..safe_x].iter_mut().enumerate() {
                *pixel = paint_pixel(col, y, vertical);
            }
            for (offset, dst) in row[safe_x..interior_end].iter_mut().enumerate() {
                let col = safe_x + offset;
                let glass = interior_at(sample_scale, view, [col as f32 * inv_scale, y], bounds);
                *dst = packed(tint_sidebar(col, glass));
            }
            for (offset, pixel) in row[interior_end..].iter_mut().enumerate() {
                *pixel = paint_pixel(interior_end + offset, y, vertical);
            }
        } else {
            for (col, pixel) in row.iter_mut().enumerate() {
                *pixel = paint_pixel(col, y, vertical);
            }
        }
    };

    let paint_rows = |y_start: usize, band: &mut [u32]| {
        if reduced_density {
            for (pair_idx, pair) in band.chunks_mut(w * 2).enumerate() {
                let py = y_start + pair_idx * 2;
                let (top_row, rest) = pair.split_at_mut(w.min(pair.len()));
                let y = py as f32 * inv_scale;
                let vertical = y / bounds[3].max(1.0);
                let mut col = 0usize;
                while col < top_row.len() {
                    let px = paint_pixel(col, y, vertical);
                    top_row[col] = px;
                    if col + 1 < top_row.len() {
                        let on_divider = sidebar_divider
                            .is_some_and(|div| col as i32 == div || (col + 1) as i32 == div);
                        top_row[col + 1] = if on_divider {
                            paint_pixel(col + 1, y, vertical)
                        } else {
                            px
                        };
                    }
                    col += 2;
                }
                if rest.len() == w {
                    rest.copy_from_slice(top_row);
                }
            }
        } else {
            for (dy, row) in band.chunks_exact_mut(w).enumerate() {
                paint_single_row(y_start + dy, row);
            }
        }
    };

    let workers = worker_count(w * h).min(h);
    if workers <= 1 {
        paint_rows(0, pixels);
        return;
    }
    let mut rows_per_worker = h.div_ceil(workers);
    if reduced_density && !rows_per_worker.is_multiple_of(2) {
        rows_per_worker += 1;
    }
    let mut bands = pixels.chunks_mut(rows_per_worker * w);
    let Some(first_band) = bands.next() else {
        return;
    };
    std::thread::scope(|scope| {
        for (index, band) in bands.enumerate() {
            let y_start = (index + 1) * rows_per_worker;
            scope.spawn(move || paint_rows(y_start, band));
        }
        paint_rows(0, first_band);
    });
}

pub fn bitmap_info(width: i32, height: i32) -> BITMAPINFO {
    BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: -height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    }
}

fn worker_count(pixel_count: usize) -> usize {
    const MIN_PARALLEL_PIXELS: usize = 96_000;
    if pixel_count < MIN_PARALLEL_PIXELS {
        return 1;
    }
    static WORKERS: OnceLock<usize> = OnceLock::new();
    *WORKERS.get_or_init(|| {
        std::thread::available_parallelism()
            .map(usize::from)
            .unwrap_or(4)
            .clamp(1, 8)
    })
}

fn blur(pixels: &[u32], width: usize, height: usize, radius: usize) -> Vec<u32> {
    let mut scratch = Vec::new();
    let mut output = Vec::new();
    blur_into(pixels, &mut scratch, &mut output, width, height, radius);
    output
}

fn blur_into(
    source: &[u32],
    scratch: &mut Vec<u32>,
    output: &mut Vec<u32>,
    width: usize,
    height: usize,
    radius: usize,
) {
    let len = width * height;
    output.resize(len, 0);
    if len == 0 || source.len() < len {
        return;
    }
    if radius == 0 {
        output.copy_from_slice(&source[..len]);
        return;
    }
    scratch.resize(len, 0);
    let workers = worker_count(len).min(height);
    if workers <= 1 {
        blur_horizontal_rows(&source[..len], &mut scratch[..len], width, radius);
        blur_vertical_rows(
            &scratch[..len],
            &mut output[..len],
            0,
            width,
            height,
            radius,
        );
        return;
    }
    let rows_per_worker = height.div_ceil(workers);
    let band_len = rows_per_worker * width;
    std::thread::scope(|scope| {
        let mut pairs = source[..len]
            .chunks(band_len)
            .zip(scratch[..len].chunks_mut(band_len));
        if let Some((first_src, first_dst)) = pairs.next() {
            for (src_band, dst_band) in pairs {
                scope.spawn(move || blur_horizontal_rows(src_band, dst_band, width, radius));
            }
            blur_horizontal_rows(first_src, first_dst, width, radius);
        }
    });
    let horiz = &scratch[..len];
    std::thread::scope(|scope| {
        let mut bands = output[..len].chunks_mut(band_len);
        if let Some(first_dst) = bands.next() {
            for (index, dst_band) in bands.enumerate() {
                let y_start = (index + 1) * rows_per_worker;
                scope.spawn(move || {
                    blur_vertical_rows(horiz, dst_band, y_start, width, height, radius);
                });
            }
            blur_vertical_rows(horiz, first_dst, 0, width, height, radius);
        }
    });
}

fn blur_horizontal_rows(source: &[u32], output: &mut [u32], width: usize, r: usize) {
    let denom = (r * 2 + 1) as u64;
    let recip = ((1u64 << 32) / denom) + 1;
    let r1 = (r + 1) as u32;
    let last = width - 1;
    for (src_row, dst_row) in source
        .chunks_exact(width)
        .zip(output.chunks_exact_mut(width))
    {
        let first = rgb(src_row[0]);
        let mut sum = [
            u32::from(first[0]) * r1,
            u32::from(first[1]) * r1,
            u32::from(first[2]) * r1,
        ];
        for i in 1..=r {
            let sample = rgb(src_row[i.min(last)]);
            sum[0] += u32::from(sample[0]);
            sum[1] += u32::from(sample[1]);
            sum[2] += u32::from(sample[2]);
        }
        for (x, out) in dst_row.iter_mut().enumerate() {
            *out = packed([
                ((u64::from(sum[0]) * recip) >> 32) as u8,
                ((u64::from(sum[1]) * recip) >> 32) as u8,
                ((u64::from(sum[2]) * recip) >> 32) as u8,
            ]);
            let removed = rgb(src_row[x.saturating_sub(r)]);
            let added = rgb(src_row[(x + r + 1).min(last)]);
            sum[0] = sum[0] + u32::from(added[0]) - u32::from(removed[0]);
            sum[1] = sum[1] + u32::from(added[1]) - u32::from(removed[1]);
            sum[2] = sum[2] + u32::from(added[2]) - u32::from(removed[2]);
        }
    }
}

fn blur_vertical_rows(
    horiz: &[u32],
    output: &mut [u32],
    y_start: usize,
    width: usize,
    height: usize,
    r: usize,
) {
    let denom = (r * 2 + 1) as u64;
    let recip = ((1u64 << 32) / denom) + 1;
    let mut sums = vec![[0u32; 3]; width];
    let max_y = (height - 1) as isize;
    for k in -(r as isize)..=(r as isize) {
        let sy = (y_start as isize + k).clamp(0, max_y) as usize;
        let row = &horiz[sy * width..(sy + 1) * width];
        for (acc, &px) in sums.iter_mut().zip(row.iter()) {
            let [cr, cg, cb] = rgb(px);
            acc[0] += u32::from(cr);
            acc[1] += u32::from(cg);
            acc[2] += u32::from(cb);
        }
    }
    let last_y = height - 1;
    for (dy, dst_row) in output.chunks_exact_mut(width).enumerate() {
        let y = y_start + dy;
        for (out, acc) in dst_row.iter_mut().zip(sums.iter()) {
            *out = packed([
                ((u64::from(acc[0]) * recip) >> 32) as u8,
                ((u64::from(acc[1]) * recip) >> 32) as u8,
                ((u64::from(acc[2]) * recip) >> 32) as u8,
            ]);
        }
        let rem_row = &horiz[y.saturating_sub(r) * width..][..width];
        let add_row = &horiz[(y + r + 1).min(last_y) * width..][..width];
        for ((acc, &add_px), &rem_px) in sums.iter_mut().zip(add_row.iter()).zip(rem_row.iter()) {
            let [ar, ag, ab] = rgb(add_px);
            let [rr, rg, rb] = rgb(rem_px);
            acc[0] = acc[0] + u32::from(ar) - u32::from(rr);
            acc[1] = acc[1] + u32::from(ag) - u32::from(rg);
            acc[2] = acc[2] + u32::from(ab) - u32::from(rb);
        }
    }
}

/// Draws panels for the README the way the live windows look: the same glass
/// pipeline, over a drawn wallpaper instead of the screen.
#[cfg(test)]
pub(crate) mod stage {
    use super::*;

    /// The wallpaper at a point of a picture `canvas` pixels big: nearly black,
    /// with ribbons of light for the glass to bend.
    pub fn wallpaper([x, y]: [i32; 2], [w, h]: [i32; 2]) -> [u8; 3] {
        let [u, v] = [x as f32 / w as f32, y as f32 / h as f32];
        let mut color = [11.0 + 5.0 * v, 12.0 + 4.0 * v, 20.0 + 10.0 * (1.0 - v)];
        let toward = |color: &mut [f32; 3], light: [f32; 3], part: f32| {
            for (channel, light) in color.iter_mut().zip(light) {
                *channel += (light - *channel) * part;
            }
        };
        for ([cx, cy], radius, light) in [
            ([0.12, 0.18], 0.50, [104.0, 30.0, 112.0]),
            ([0.90, 0.30], 0.46, [16.0, 92.0, 134.0]),
            ([0.58, 1.02], 0.50, [128.0, 62.0, 34.0]),
        ] {
            let near = 1.0 - (((u - cx).powi(2) + (v - cy).powi(2)).sqrt() / radius).min(1.0);
            toward(&mut color, light, near * near * (3.0 - 2.0 * near));
        }
        for (rest, swing, turns, phase, width, left, right) in [
            (
                0.20,
                0.10,
                5.0,
                0.4,
                16.0,
                [255.0, 70.0, 170.0],
                [120.0, 90.0, 255.0],
            ),
            (
                0.47,
                0.13,
                4.0,
                2.6,
                7.0,
                [130.0, 100.0, 255.0],
                [40.0, 210.0, 240.0],
            ),
            (
                0.66,
                0.08,
                7.0,
                1.1,
                22.0,
                [40.0, 200.0, 235.0],
                [255.0, 80.0, 160.0],
            ),
            (
                0.86,
                0.11,
                4.5,
                4.2,
                12.0,
                [255.0, 150.0, 60.0],
                [255.0, 60.0, 130.0],
            ),
        ] {
            let line = h as f32 * (rest + swing * (u * turns + phase).sin());
            let off = (y as f32 - line).abs();
            let light = std::array::from_fn(|i| left[i] + (right[i] - left[i]) * u);
            toward(&mut color, light, 0.28 * (-off / 20.0).exp());
            toward(
                &mut color,
                light,
                0.92 * (width * 0.5 - off + 0.5).clamp(0.0, 1.0),
            );
        }
        color.map(|c| c.round() as u8)
    }

    /// The wallpaper behind a surface standing at `origin` of the picture, for
    /// drawing that shades itself.
    pub fn snapshot(origin: [i32; 2], size: [i32; 2], canvas: [i32; 2]) -> Snapshot {
        let pixels: Vec<u32> = (0..size[0] * size[1])
            .map(|i| {
                packed(wallpaper(
                    [origin[0] + i % size[0], origin[1] + i / size[0]],
                    canvas,
                ))
            })
            .collect();
        Snapshot {
            width: size[0],
            height: size[1],
            surface_height: size[1],
            pad: 0,
            blurred: blur(&pixels, size[0] as usize, size[1] as usize, 4),
            pixels,
        }
    }

    /// Fills a panel standing at `origin` of the picture with its glass.
    pub fn glass(panel: &mut Dib, origin: [i32; 2], canvas: [i32; 2], radius: f32) {
        let (width, height) = (panel.width, panel.height);
        let pad = 20;
        let mut sampler = Sampler::new();
        sampler.size_buffer(width + 2 * pad, height + 2 * pad);
        let buffer = sampler.buffer.as_mut().unwrap();
        for (i, pixel) in buffer.pixels().iter_mut().enumerate() {
            let i = i as i32;
            let at = [
                origin[0] - pad + i % (width + 2 * pad),
                origin[1] - pad + i / (width + 2 * pad),
            ];
            *pixel = packed(wallpaper(at, canvas));
        }
        sampler.finish(height, pad, 1.0);
        let view = sampler.frosted_view(1.0);
        render_liquid_view(
            panel.pixels(),
            width,
            height,
            view,
            1.0,
            1.0,
            radius,
            None,
            false,
        );
    }

    /// Saves the picture: the wallpaper with the panel's rounded shape on it.
    pub fn save(
        path: &std::path::Path,
        panel: &[u32],
        size: [i32; 2],
        origin: [i32; 2],
        canvas: [i32; 2],
        radius: f32,
    ) {
        let bounds = [0.0, 0.0, size[0] as f32, size[1] as f32];
        let mut rgb_bytes = Vec::with_capacity((canvas[0] * canvas[1] * 3) as usize);
        for y in 0..canvas[1] {
            for x in 0..canvas[0] {
                let [px, py] = [x - origin[0], y - origin[1]];
                let mut color = wallpaper([x, y], canvas);
                if (0..size[0]).contains(&px) && (0..size[1]).contains(&py) {
                    let edge = distance([px as f32 + 0.5, py as f32 + 0.5], bounds, radius);
                    let cover = (0.5 - edge).clamp(0.0, 1.0);
                    color = mix(color, rgb(panel[(py * size[0] + px) as usize]), cover);
                }
                rgb_bytes.extend(color);
            }
        }
        let file = std::fs::File::create(path).unwrap();
        let mut encoder = png::Encoder::new(file, canvas[0] as u32, canvas[1] as u32);
        encoder.set_color(png::ColorType::Rgb);
        encoder
            .write_header()
            .unwrap()
            .write_image_data(&rgb_bytes)
            .unwrap();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glass_follows_the_theme_over_contrasting_app_content() {
        let material = Material {
            scale: 1.0,
            contrast: false,
            opacity: 65,
            tint: 100,
        };
        let over = |dark, behind: u32| {
            let (color, alpha, _) =
                material.shade_for(dark, None, [40.0, 20.0], [0.0, 0.0, 80.0, 40.0], 10.0);
            assert!(alpha < 255);
            rgb(crate::dock::over(behind, color, alpha.into()))
        };
        let dark = over(true, 0xffffffff);
        assert!(dark.into_iter().all(|channel| channel < 130), "{dark:?}");
        let light = over(false, 0xff000000);
        assert!(light.into_iter().all(|channel| channel > 130), "{light:?}");
    }

    #[test]
    fn rim_displaces_a_line_from_the_background() {
        let width = 48;
        let height = 36;
        let mut pixels = vec![0; (width * height) as usize];
        pixels[(8 * width) as usize..(15 * width) as usize].fill(0x00ff00);
        let frame = Snapshot {
            width,
            height,
            surface_height: height,
            pad: 0,
            blurred: blur(&pixels, width as usize, height as usize, 4),
            pixels,
        };
        let material = Material {
            scale: 1.0,
            contrast: false,
            opacity: 84,
            tint: 65,
        };
        let (rim, _, _) = material.shade(Some(&frame), [24.0, 2.8], [0.0, 0.0, 48.0, 36.0], 8.0);
        assert_eq!(frame.color(24.0, 3.0, true)[1], 0);
        assert!(rim[1] > 90, "the band should appear nearer the edge");
    }

    #[test]
    fn panel_bevel_moves_background_detail_away_from_its_original_pixel() {
        let (width, height) = (128, 112);
        let mut pixels = vec![0x091023; (width * height) as usize];
        for row in pixels.chunks_exact_mut(width as usize) {
            row[32..=46].fill(0xff1d08);
        }
        let frame = Snapshot {
            width,
            height,
            surface_height: height,
            pad: 0,
            blurred: blur(&pixels, width as usize, height as usize, 4),
            pixels,
        };
        let material = Material {
            scale: 1.0,
            contrast: false,
            opacity: 84,
            tint: 65,
        };
        assert_eq!(frame.color(5.0, 60.0, true)[0], 9);
        let bent = material.liquid(&frame, [3.0, 60.0], [0.0, 0.0, 128.0, 112.0], 24.0);
        assert!(bent[0] > bent[2].saturating_add(40), "{bent:?}");
    }

    #[test]
    fn moving_the_panel_resamples_the_desktop_instead_of_moving_the_texture() {
        let desktop = RECT {
            left: -4,
            top: -2,
            right: 8,
            bottom: 2,
        };
        let pixels: Vec<_> = (0..48).collect();
        let first = RECT {
            left: -4,
            top: -2,
            right: 2,
            bottom: 2,
        };
        let next = RECT {
            left: 0,
            right: 6,
            ..first
        };
        assert_eq!(
            sample_drag_region(&pixels, desktop, first, desktop),
            [0, 2, 4, 24, 26, 28]
        );
        assert_eq!(
            sample_drag_region(&pixels, desktop, next, desktop),
            [4, 6, 8, 28, 30, 32]
        );
    }

    #[test]
    fn fast_panel_render_matches_liquid_material() {
        let (width, height, pad) = (160i32, 120i32, 20i32);
        let (bw, bh) = ((width + 2 * pad) as usize, (height + 2 * pad) as usize);
        let pixels: Vec<u32> = (0..(bw * bh))
            .map(|i| {
                let (x, y) = ((i % bw) as u32, (i / bw) as u32);
                packed([
                    (x * 255 / bw as u32) as u8,
                    (y * 255 / bh as u32) as u8,
                    120,
                ])
            })
            .collect();
        let frame = Snapshot {
            width: bw as i32,
            height: bh as i32,
            surface_height: height,
            pad,
            blurred: blur(&pixels, bw, bh, 7),
            pixels,
        };
        let mut rendered = vec![0u32; (width * height) as usize];
        render_liquid(&mut rendered, width, height, &frame, 1.0, 20.0);
        let material = Material {
            scale: 1.0,
            contrast: false,
            opacity: 65,
            tint: 100,
        };
        let bounds = [0.0, 0.0, width as f32, height as f32];
        for &[px, py] in &[[2, 2], [4, 60], [80, 3], [80, 60], [130, 90], [157, 117]] {
            let expected = material.liquid(&frame, [px as f32, py as f32], bounds, 20.0);
            let actual = rgb(rendered[(py * width + px) as usize]);
            for c in 0..3 {
                assert!(
                    expected[c].abs_diff(actual[c]) <= 1,
                    "at ({px}, {py}) expected {expected:?}, got {actual:?}"
                );
            }
        }
    }

    #[test]
    fn dragging_never_hides_the_window_from_capture() {
        use windows::Win32::System::LibraryLoader::GetModuleHandleW;
        use windows::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, GetWindowDisplayAffinity, WINDOW_EX_STYLE, WS_POPUP,
        };
        use windows::core::w;

        unsafe {
            let instance = GetModuleHandleW(None).unwrap().into();
            let hwnd = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("Static"),
                w!(""),
                WS_POPUP,
                0,
                0,
                32,
                32,
                None,
                None,
                Some(instance),
                None,
            )
            .unwrap();
            let bounds = RECT {
                left: 0,
                top: 0,
                right: 32,
                bottom: 32,
            };
            let affinity = || {
                let mut value = u32::MAX;
                GetWindowDisplayAffinity(hwnd, &mut value).unwrap();
                value
            };
            assert_eq!(affinity(), WDA_NONE.0);
            // A window being dragged is never hidden from capture: on some
            // screens that hides it from the person dragging it.
            let mut glass = LiveGlass::new();
            glass.begin_drag(bounds);
            assert_eq!(affinity(), WDA_NONE.0);
            glass.capture(hwnd, bounds, false, 1.0, 8.0, None);
            assert_eq!(affinity(), WDA_NONE.0);
            glass.end_drag();
            let _ = DestroyWindow(hwnd);
        }
    }

    #[test]
    fn drag_capture_size_halves_5k_monitor_dimensions() {
        let monitor = RECT {
            left: 0,
            top: 0,
            right: 5120,
            bottom: 2880,
        };
        let (w, h) = drag_capture_size(monitor, DRAG_CAPTURE_STEP);
        assert_eq!((w, h), (2560, 1440));
        // 2560 * 1440 * 4 bytes = 14.7 MB (vs 59 MB full monitor or 140+ MB virtual desktop).
        assert!((w as u64) * (h as u64) * 4 < 16 * 1024 * 1024);
    }

    #[test]
    fn stepped_drag_sampling_tracks_screen_coordinates_at_half_resolution() {
        let monitor = RECT {
            left: 0,
            top: 0,
            right: 8,
            bottom: 4,
        };
        // 4x2 downsampled grid (step = 2).
        let pixels = vec![10, 20, 30, 40, 50, 60, 70, 80];
        let first = RECT {
            left: 0,
            top: 0,
            right: 4,
            bottom: 4,
        };
        let shifted = RECT {
            left: 2,
            top: 0,
            right: 6,
            bottom: 4,
        };
        assert_eq!(
            sample_drag_region_stepped(&pixels, monitor, 4, 2, 2, first, monitor),
            [10, 20, 50, 60]
        );
        assert_eq!(
            sample_drag_region_stepped(&pixels, monitor, 4, 2, 2, shifted, monitor),
            [20, 30, 60, 70]
        );
    }

    #[test]
    fn sampler_release_buffers_frees_scratch_memory_and_bumps_revision() {
        let mut sampler = Sampler::new();
        sampler.scratch = vec![1; 4096];
        sampler.temp = vec![2; 4096];
        sampler.frosted = vec![3; 4096];
        sampler.snapshot = Some(Snapshot {
            width: 4,
            height: 4,
            surface_height: 4,
            pad: 0,
            pixels: vec![0x112233; 16],
            blurred: vec![0x112233; 16],
        });
        let rev_before = sampler.revision();
        assert!(sampler.release_buffers());
        assert_eq!(sampler.scratch.capacity(), 0);
        assert_eq!(sampler.temp.capacity(), 0);
        assert_eq!(sampler.frosted.capacity(), 0);
        assert!(sampler.frame().is_none());
        assert_ne!(sampler.revision(), rev_before);
        assert!(!sampler.release_buffers());
    }

    #[test]
    fn frames_equal_rgb_ignores_alpha_and_catches_single_pixel_change() {
        let mut a = vec![0xFF112233u32; 200];
        let mut b = vec![0x00112233u32; 200];
        assert!(frames_equal_rgb(&a, &b));
        b[199] = 0x00112234;
        assert!(!frames_equal_rgb(&a, &b));
        a[0] = 0x00abcdef;
        assert!(!frames_equal_rgb(&a, &b));
    }

    #[test]
    fn still_glass_interval_respects_one_hz_idle_ceiling() {
        const {
            assert!(STILL_INTERVAL_MS >= 1_000);
        }
    }
}

#[cfg(test)]
mod over_text {
    use super::*;

    /// Text behind the search bar must not come through it as shapes or
    /// coloured fringes, even at its rim.
    #[test]
    fn text_behind_the_search_bar_is_neither_sharp_nor_coloured() {
        let [width, height, pad] = [660, 68, 40];
        // Drawn with the default finish, Liquid: the one that bends the rim.
        // Choosing one here would change it under the other tests.
        {
            let mut sampler = Sampler::new();
            sampler.size_buffer(width + 2 * pad, height + 2 * pad);
            let across = width + 2 * pad;
            for (i, pixel) in sampler
                .buffer
                .as_mut()
                .unwrap()
                .pixels()
                .iter_mut()
                .enumerate()
            {
                // Lines of letter-sized black marks on white.
                let [x, y] = [i as i32 % across, i as i32 / across];
                let ink = y % 22 < 14 && x % 9 < 4;
                *pixel = if ink { 0x0020_2020 } else { 0x00ff_ffff };
            }
            sampler.finish(height, pad, 1.0);
            let mut panel = Dib::new(width, height).unwrap();
            render_liquid_view(
                panel.pixels(),
                width,
                height,
                sampler.frosted_view(1.0),
                1.0,
                1.0,
                34.0,
                None,
                false,
            );
            let pixels = panel.pixels();
            let at = |x: i32, y: i32| rgb(pixels[(y * width + x) as usize]);
            // Clear of the lit edge and of the round ends.
            for y in 3..height - 4 {
                for x in 40..width - 41 {
                    let here = at(x, y);
                    let spread = here.iter().max().unwrap() - here.iter().min().unwrap();
                    assert!(spread < 24, "colour fringe {here:?} at {x},{y}");
                    for next in [at(x + 1, y), at(x, y + 1)] {
                        let step = here[1].abs_diff(next[1]);
                        assert!(step < 24, "sharp detail at {x},{y}: {step}");
                    }
                }
            }
        }
    }
}
