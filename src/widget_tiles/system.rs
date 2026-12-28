//! Custom tile renderers for System (23) and Media & Audio (6) widgets,
//! matching the reference visual catalog across Wide, Medium, and Compact sizes.

use super::{
    BLUE, Color, Content, DARK, DEEP_GREEN, GREEN, MEDIA, MONTHS_SHORT, ORANGE, PURPLE, RED, SKY,
    WHITE,
};
use crate::{
    widget_icons::Icon,
    widgets::{Widget, WidgetView},
};

const SWATCHES: [Color; 3] = [[29, 122, 252], [2, 132, 199], [34, 197, 94]];

/// Renders any System or Media & Audio widget. Returns `true` if handled.
pub(super) fn render(
    tile: &mut Content<'_>,
    view: &WidgetView,
    rect: [i32; 4],
    compact: bool,
) -> bool {
    use Widget::*;
    match view.kind {
        Battery => draw_battery_liquid(tile, view, rect),
        BatteryRing => draw_battery_ring(tile, view, rect),
        BatteryCore => draw_battery_core(tile, view, rect),
        BatteryDots => draw_battery_dots(tile, view, rect),
        BatteryGauge => draw_battery_gauge(tile, view, rect),
        QuickToggles => draw_quick_toggles(tile, view, rect, compact),
        TopCpu => draw_top_processes(tile, view, rect, compact, "Top CPU", "CPU"),
        TopRam => draw_top_processes(tile, view, rect, compact, "Top RAM", "RAM"),
        Tray => draw_tray(tile, rect),
        Language => draw_language(tile, view, rect),
        Temperature => draw_temperature(tile, view, rect, compact),
        Cpu => draw_ring_stat(
            tile,
            rect,
            Icon::Cpu,
            view.resources.cpu.or_else(|| first_percent(view)),
            SKY,
        ),
        Ram => draw_ring_stat(
            tile,
            rect,
            Icon::MemoryStick,
            view.resources.memory.or_else(|| first_percent(view)),
            [37, 99, 235],
        ),
        Network => draw_network(tile, view, rect, compact),
        Brightness => draw_brightness(tile, view, rect, compact),
        ThemeToggle => draw_theme_toggle(tile, view, rect),
        DoNotDisturb => draw_circle_action(
            tile,
            rect,
            Icon::Moon,
            view.do_not_disturb == Some(true),
            [99, 102, 241],
        ),
        Notifications => draw_circle_action(
            tile,
            rect,
            if view.do_not_disturb == Some(true) {
                Icon::BellOff
            } else {
                Icon::Bell
            },
            false,
            BLUE,
        ),
        ShowDesktop => draw_circle_action(tile, rect, Icon::Monitor, false, BLUE),
        Keyboard => draw_circle_action(tile, rect, Icon::Keyboard, false, BLUE),
        MonthProgress => draw_progress_dots(
            tile,
            view,
            rect,
            compact,
            10,
            3,
            &format!(
                "{} {}",
                MONTHS_SHORT[usize::from(view.month.saturating_sub(1)) % 12],
                view.year
            ),
        ),
        DayProgress => draw_progress_dots(
            tile,
            view,
            rect,
            compact,
            10,
            3,
            &format!(
                "{} {}",
                MONTHS_SHORT[usize::from(view.month.saturating_sub(1)) % 12],
                view.day
            ),
        ),
        YearProgress => {
            draw_progress_dots(tile, view, rect, compact, 12, 4, &view.year.to_string())
        }
        NowPlaying => draw_now_playing(tile, view, rect, compact),
        AudioOutput => draw_audio_output(tile, view, rect, compact),
        Microphone => draw_microphone(tile, view, rect, compact),
        NowPlayingCompact => draw_now_playing_compact(tile, view, rect, compact),
        NowPlayingMini => draw_now_playing_mini(tile, view, rect),
        NowPlayingBar => draw_now_playing_bar(tile, view, rect, compact),
        _ => return false,
    }
    true
}

fn first_percent(view: &WidgetView) -> Option<u8> {
    view.usage
        .as_ref()
        .and_then(|res| res.as_ref().ok())
        .and_then(|rows| rows.first())
        .and_then(|r| r.percent)
}

fn battery_level(view: &WidgetView) -> Option<u8> {
    view.battery.level.or_else(|| first_percent(view))
}

fn battery_accent(level: Option<u8>, liquid: bool) -> Color {
    match level {
        Some(p) if p <= 15 => RED,
        Some(p) if p <= 25 => ORANGE,
        _ if liquid => [14, 140, 250],
        _ => GREEN,
    }
}

// Battery: rounded squircle with wavy sky-blue liquid fill rising to charge %,
// centered lightning bolt (when charging/plugged) + bold charge number.
fn draw_battery_liquid(tile: &mut Content<'_>, view: &WidgetView, rect: [i32; 4]) {
    let sq = tile.squircle_box(rect);
    let [x0, y0, x1, y1] = sq;
    let size = (x1 - x0).max(1);
    let rad = (size * 24 / 100).max(10);
    let level = battery_level(view);
    let charging = view.battery.charging || (view.battery.plugged && level.is_some());

    if let Some(pct) = level {
        let clamped = pct.min(100);
        let fill_h = (size * i32::from(clamped)) / 100;
        let top_col = match clamped {
            0..=15 => [252, 129, 129],
            16..=25 => [253, 186, 116],
            _ => [102, 206, 255],
        };
        let bot_col = battery_accent(Some(clamped), true);
        let wave_phase = if charging {
            (f32::from(view.media_phase) / 6000.0) * std::f32::consts::TAU
        } else {
            0.4
        };
        let surface_y = y1 - fill_h;
        let amp = if clamped == 0 || clamped == 100 {
            0.0
        } else {
            2.6
        };

        // Paint vertical slices clipped cleanly to the rounded squircle shape with wavy top crest.
        let r_f = rad as f32;
        for col in 0..size {
            let lx = col as f32 + 0.5;
            let wave = (lx / size as f32 * std::f32::consts::TAU * 1.45 + wave_phase).sin() * amp;
            let col_top = (surface_y as f32 + wave).round() as i32;
            let dx_edge = if lx < r_f {
                r_f - lx
            } else if lx > size as f32 - r_f {
                lx - (size as f32 - r_f)
            } else {
                0.0
            };
            let corner_inset = if dx_edge > 0.0 {
                (r_f - (r_f * r_f - dx_edge * dx_edge).max(0.0).sqrt()).ceil() as i32
            } else {
                0
            };
            let min_y = (y0 + corner_inset).max(col_top);
            let max_y = y1 - corner_inset;
            if min_y >= max_y {
                continue;
            }
            let h = max_y - min_y;
            let bands = 5.min(h).max(1);
            for band in 0..bands {
                let by0 = min_y + band * h / bands;
                let by1 = (min_y + (band + 1) * h / bands).max(by0 + 1);
                let grad_t = ((by0 - y0) as f32 / size as f32).clamp(0.0, 1.0);
                let shade = crate::glass::mix(top_col, bot_col, grad_t);
                tile.draw.fill([x0 + col, by0, x0 + col + 1, by1], 0, shade);
            }
        }
        tile.draw.outline(sq, rad, 1, tile.edge);
    } else {
        // Subtle empty liquid track at bottom so desktop PCs still show the liquid-gauge silhouette.
        let low_y = y1 - (size * 18 / 100).max(8);
        tile.draw
            .fill([x0 + 4, low_y, x1 - 4, y1 - 3], rad / 2, tile.track);
        tile.draw.outline(sq, rad, 1, tile.edge);
    }

    let label = level.map_or_else(|| "—".to_owned(), |p| p.min(100).to_string());
    let ink = if level.is_some_and(|p| p >= 45) {
        DARK
    } else {
        tile.ink
    };
    let cy = (y0 + y1) / 2;
    if charging && level.is_some() {
        tile.draw
            .icon(Icon::Zap, [x0 + 10, cy - 8, x0 + 25, cy + 8], ink);
        tile.draw
            .caption(&label, [x0 + 23, cy - 13, x1 - 6, cy + 13], 20, ink, true);
    } else {
        tile.draw
            .caption(&label, [x0 + 4, cy - 13, x1 - 4, cy + 13], 21, ink, true);
    }
}

// Battery Ring: circular progress ring around the charge number,
// with an orbiting white/green spark while plugged in.
fn draw_battery_ring(tile: &mut Content<'_>, view: &WidgetView, rect: [i32; 4]) {
    let sq = tile.squircle_box(rect);
    let [x0, y0, x1, y1] = sq;
    let cx = (x0 + x1) / 2;
    let cy = (y0 + y1) / 2;
    let radius = ((x1 - x0) as f32 * 0.36).max(16.0);
    let level = battery_level(view);
    let color = battery_accent(level, false);
    let pct = level.unwrap_or(0).min(100);
    tile.ring_progress(cx, cy, radius, 6, pct, color);

    let charging = view.battery.charging || (view.battery.plugged && level.is_some());
    if charging && level.is_some() {
        let base_deg = -90.0 + (f32::from(view.media_phase) / 6000.0) * 360.0;
        for (idx, (offset, r_dot, alpha)) in [
            (0.0_f32, 3_i32, 1.0_f32),
            (-11.0, 2, 0.72),
            (-21.0, 2, 0.42),
        ]
        .into_iter()
        .enumerate()
        {
            let rad = (base_deg + offset).to_radians();
            let sx = cx + (radius * rad.cos()).round() as i32;
            let sy = cy + (radius * rad.sin()).round() as i32;
            let dot_col = if idx == 0 {
                WHITE
            } else {
                crate::glass::mix(color, WHITE, alpha)
            };
            tile.draw.fill(
                [sx - r_dot, sy - r_dot, sx + r_dot, sy + r_dot],
                r_dot,
                dot_col,
            );
        }
    }

    let label = level.map_or_else(|| "—".to_owned(), |p| p.min(100).to_string());
    if charging && level.is_some() {
        tile.draw
            .icon(Icon::Zap, [cx - 18, cy - 6, cx - 7, cy + 6], tile.ink);
        tile.text(&label, [cx - 8, cy - 10, cx + 22, cy + 10], 16);
    } else {
        tile.text(&label, [cx - 20, cy - 10, cx + 20, cy + 10], 17);
    }
}

/// 3. Battery Core: 12 curved radial capsule cells around a glowing dark energy core.
fn draw_battery_core(tile: &mut Content<'_>, view: &WidgetView, rect: [i32; 4]) {
    let sq = tile.squircle_box(rect);
    let [x0, y0, x1, y1] = sq;
    let cx = (x0 + x1) / 2;
    let cy = (y0 + y1) / 2;
    let outer_r = ((x1 - x0) as f32 * 0.39).max(17.0);
    let level = battery_level(view);
    let color = battery_accent(level, false);
    let lit = level.map_or(0, |p| ((u32::from(p.min(100)) * 12 + 50) / 100) as usize);

    // 12 radial curved cells starting from 12 o'clock clockwise.
    for i in 0..12 {
        let start = -90.0 + i as f32 * 30.0 + 5.0;
        let end = start + 20.0;
        let cell_color = if i < lit { color } else { tile.track };
        tile.arc_stroke(cx, cy, outer_r, start, end, 4, cell_color);
    }

    // Soft glowing halo around central dark core.
    let core_r = ((x1 - x0) * 21 / 100).max(11);
    if level.is_some() {
        for (extra, weight) in [(6, 0.16_f32), (4, 0.32), (2, 0.68)] {
            let hr = core_r + extra;
            let halo = crate::glass::mix(tile.surface, color, weight);
            tile.draw
                .fill([cx - hr, cy - hr, cx + hr, cy + hr], hr, halo);
        }
    }
    tile.draw.fill(
        [cx - core_r, cy - core_r, cx + core_r, cy + core_r],
        core_r,
        [14, 21, 31],
    );
    tile.draw.outline(
        [cx - core_r, cy - core_r, cx + core_r, cy + core_r],
        core_r,
        2,
        if level.is_some() { color } else { tile.track },
    );

    let label = level.map_or_else(|| "—".to_owned(), |p| p.min(100).to_string());
    tile.draw.caption(
        &label,
        [cx - core_r, cy - 10, cx + core_r, cy + 10],
        15,
        WHITE,
        true,
    );
}

/// 4. Battery Dots: 3×5 green dot-matrix digits above a 4×7 dot charge grid.
fn draw_battery_dots(tile: &mut Content<'_>, view: &WidgetView, rect: [i32; 4]) {
    let sq = tile.squircle_box(rect);
    let [x0, y0, x1, y1] = sq;
    let cx = (x0 + x1) / 2;
    let level = battery_level(view);
    let color = battery_accent(level, false);
    let digits = level.map_or_else(|| "--".to_owned(), |p| p.min(100).to_string());
    let digit_col = if level.is_some() { color } else { tile.muted };
    tile.dot_matrix_number(&digits, cx, y0 + 9, 2, 3, digit_col);

    let lit = level.map_or(0, |p| ((u32::from(p.min(100)) * 28 + 50) / 100) as usize);
    tile.dot_grid(
        [x0 + 8, y0 + 30, x1 - 8, y1 - 7],
        7,
        4,
        lit,
        true,
        color,
        tile.track,
    );
}

// Battery Gauge: car-style E-to-F fuel gauge with red reserve arc, ticks,
// orange needle, bold percentage, and live status indicator dot.
fn draw_battery_gauge(tile: &mut Content<'_>, view: &WidgetView, rect: [i32; 4]) {
    let sq = tile.squircle_box(rect);
    let [x0, y0, x1, y1] = sq;
    let cx = (x0 + x1) / 2;
    let cy = y0 + (y1 - y0) * 53 / 100;
    let r = ((x1 - x0) as f32 * 0.34).max(16.0);
    let start_deg = 190.0_f32;
    let end_deg = 350.0_f32;

    // Red low-fuel reserve arc on left (E) end.
    tile.arc_stroke(cx, cy, r + 2.0, start_deg, start_deg + 34.0, 3, RED);

    // 9 radial ticks from E to F.
    for i in 0..=8 {
        let deg = start_deg + (end_deg - start_deg) * (i as f32 / 8.0);
        let rad = deg.to_radians();
        let major = i == 0 || i == 4 || i == 8;
        let inner = r - if major { 6.0 } else { 4.0 };
        let outer = r + 1.0;
        let p0 = [
            cx + (inner * rad.cos()).round() as i32,
            cy + (inner * rad.sin()).round() as i32,
        ];
        let p1 = [
            cx + (outer * rad.cos()).round() as i32,
            cy + (outer * rad.sin()).round() as i32,
        ];
        tile.draw
            .stroke(p0, p1, if major { 2 } else { 1 }, tile.muted);
    }

    tile.draw
        .caption("E", [x0 + 13, cy - 8, x0 + 24, cy + 5], 9, tile.muted, true);
    tile.draw
        .caption("F", [x1 - 24, cy - 8, x1 - 13, cy + 5], 9, tile.muted, true);

    let level = battery_level(view);
    let frac = f32::from(level.unwrap_or(0).min(100)) / 100.0;
    let needle_deg = start_deg + (end_deg - start_deg) * frac;
    let needle_rad = needle_deg.to_radians();
    let tip = [
        cx + ((r - 2.0) * needle_rad.cos()).round() as i32,
        cy + ((r - 2.0) * needle_rad.sin()).round() as i32,
    ];
    tile.draw.stroke([cx, cy], tip, 2, ORANGE);
    tile.draw
        .fill([cx - 4, cy - 4, cx + 4, cy + 4], 4, [52, 58, 68]);
    tile.draw
        .fill([cx - 2, cy - 2, cx + 2, cy + 2], 2, [24, 28, 34]);

    let label = level.map_or_else(|| "—".to_owned(), |p| p.min(100).to_string());
    tile.text(&label, [x0 + 14, cy + 6, x1 - 14, y1 - 5], 15);
    let dot_col = if level.is_some() {
        battery_accent(level, false)
    } else {
        tile.track
    };
    tile.draw
        .fill([x1 - 15, y1 - 16, x1 - 9, y1 - 10], 3, dot_col);
}

/// 6. Quick Toggles: Wi-Fi split pill, Bluetooth split pill, Hotspot circle, Airplane circle.
fn draw_quick_toggles(tile: &mut Content<'_>, view: &WidgetView, rect: [i32; 4], compact: bool) {
    let [l, t, r, b] = rect;
    let tgl = view.toggles;
    let active_fill = if tile.dark_mode {
        [27, 63, 108]
    } else {
        [204, 228, 255]
    };
    let active_edge = [37, 131, 246];
    let active_ink = if tile.dark_mode {
        [147, 206, 255]
    } else {
        [14, 106, 224]
    };
    let off_fill = if tile.dark_mode {
        [44, 56, 72]
    } else {
        [224, 228, 234]
    };

    if compact {
        let sq = tile.squircle_box(rect);
        let [x0, y0, x1, y1] = sq;
        let mid_x = (x0 + x1) / 2;
        let mid_y = (y0 + y1) / 2;
        let items = [
            ([x0 + 5, y0 + 5, mid_x - 2, mid_y - 2], Icon::Wifi, tgl.wifi),
            (
                [mid_x + 2, y0 + 5, x1 - 5, mid_y - 2],
                Icon::Bluetooth,
                tgl.bluetooth,
            ),
            (
                [x0 + 5, mid_y + 2, mid_x - 2, y1 - 5],
                Icon::Link,
                tgl.hotspot,
            ),
            (
                [mid_x + 2, mid_y + 2, x1 - 5, y1 - 5],
                Icon::Plane,
                tgl.airplane,
            ),
        ];
        for (cell, icon, on) in items {
            let rad = (cell[2] - cell[0]) / 2;
            tile.draw
                .fill(cell, rad, if on { active_fill } else { off_fill });
            if on {
                tile.draw.outline(cell, rad, 1, active_edge);
            }
            tile.draw.icon(
                icon,
                [cell[0] + 6, cell[1] + 6, cell[2] - 6, cell[3] - 6],
                if on { active_ink } else { tile.ink },
            );
        }
        return;
    }

    let w = r - l;
    let h = b - t;
    let pad = 10;
    let gap = if w >= 260 { 8 } else { 5 };
    let inner_w = (w - pad * 2 - gap * 3).max(80);
    let pill_h = (h - 24).clamp(36, 48);
    let py = t + (h - pill_h) / 2;
    let circle_w = pill_h.min(inner_w / 5);
    let split_w = ((inner_w - circle_w * 2) / 2).max(46);

    let mut x = l + pad;
    for (icon, on) in [(Icon::Wifi, tgl.wifi), (Icon::Bluetooth, tgl.bluetooth)] {
        let pr = [x, py, x + split_w, py + pill_h];
        let rad = pill_h / 2;
        tile.draw
            .fill(pr, rad, if on { active_fill } else { off_fill });
        if on {
            tile.draw.outline(pr, rad, 1, active_edge);
        }
        let icon_ink = if on { active_ink } else { tile.ink };
        let mid = x + split_w / 2;
        let div_col = if on {
            crate::glass::mix(active_fill, active_edge, 0.45)
        } else {
            tile.edge
        };
        tile.draw
            .stroke([mid, py + 10], [mid, py + pill_h - 10], 1, div_col);
        let ic = 16.min(pill_h - 16);
        let left_cx = x + split_w / 4 + 2;
        let right_cx = x + split_w * 3 / 4 - 2;
        let cy = py + pill_h / 2;
        tile.draw.icon(
            icon,
            [left_cx - ic / 2, cy - ic / 2, left_cx + ic / 2, cy + ic / 2],
            icon_ink,
        );
        tile.draw.icon(
            Icon::ChevronRight,
            [
                right_cx - ic / 2 + 2,
                cy - ic / 2 + 2,
                right_cx + ic / 2 - 2,
                cy + ic / 2 - 2,
            ],
            icon_ink,
        );
        x += split_w + gap;
    }

    for (icon, on) in [(Icon::Link, tgl.hotspot), (Icon::Plane, tgl.airplane)] {
        let cr = [x, py, x + circle_w, py + pill_h];
        let rad = circle_w / 2;
        tile.draw
            .fill(cr, rad, if on { active_fill } else { off_fill });
        if on {
            tile.draw.outline(cr, rad, 1, active_edge);
        }
        let cx = x + circle_w / 2;
        let cy = py + pill_h / 2;
        let ic = 17.min(circle_w - 14);
        tile.draw.icon(
            icon,
            [cx - ic / 2, cy - ic / 2, cx + ic / 2, cy + ic / 2],
            if on { active_ink } else { tile.ink },
        );
        x += circle_w + gap;
    }
}

/// 7 & 8. Top CPU / Top RAM: 3 clean rows with colored app swatch, clean name, bold value.
fn draw_top_processes(
    tile: &mut Content<'_>,
    view: &WidgetView,
    rect: [i32; 4],
    compact: bool,
    title: &str,
    short: &str,
) {
    let [l, t, r, b] = rect;
    let rows = view
        .usage
        .as_ref()
        .and_then(|res| res.as_ref().ok())
        .map(Vec::as_slice)
        .unwrap_or(&[]);

    if compact {
        let sq = tile.squircle_box(rect);
        let [x0, y0, x1, y1] = sq;
        tile.detail(short, [x0 + 4, y0 + 8, x1 - 4, y0 + 24], 10);
        let val = rows.first().map_or("—", |row| row.value.as_str());
        tile.text(
            val,
            [x0 + 4, y0 + 24, x1 - 4, y0 + 48],
            if val.len() > 5 { 11 } else { 15 },
        );
        let name = rows
            .first()
            .map(|row| clean_process_name(&row.label))
            .unwrap_or("No data");
        tile.detail(name, [x0 + 4, y0 + 48, x1 - 4, y1 - 4], 9);
        return;
    }

    if rows.is_empty() || (rows.len() == 1 && rows[0].value == "No data") {
        tile.name(title, [l + 14, t + 14, r - 14, t + 38], 15);
        tile.draw.left_caption(
            "Sampling processes…",
            [l + 14, t + 38, r - 14, b - 12],
            12,
            tile.muted,
            false,
        );
        return;
    }

    let count = rows.len().min(3) as i32;
    let row_h = 20;
    let start_y = t + ((b - t) - count * row_h) / 2;
    let val_w = if short == "RAM" { 74 } else { 54 };
    for (i, row) in rows.iter().take(3).enumerate() {
        let y = start_y + i as i32 * row_h;
        let sw_y = y + 4;
        tile.draw.fill(
            [l + 14, sw_y, l + 26, sw_y + 12],
            3,
            SWATCHES[i % SWATCHES.len()],
        );
        let display = clean_process_name(&row.label);
        tile.draw.left_caption(
            display,
            [l + 34, y, r - val_w - 14, y + 20],
            12,
            tile.ink,
            false,
        );
        tile.right_text(&row.value, [r - val_w - 12, y, r - 12, y + 20], 12);
    }
}

fn clean_process_name(raw: &str) -> &str {
    raw.strip_suffix(".exe")
        .or_else(|| raw.strip_suffix(".EXE"))
        .unwrap_or(raw)
}

/// 9. Tray: clean compact squircle with centered chevron-up.
fn draw_tray(tile: &mut Content<'_>, rect: [i32; 4]) {
    let sq = tile.squircle_box(rect);
    let cx = (sq[0] + sq[2]) / 2;
    let cy = (sq[1] + sq[3]) / 2;
    tile.draw.icon(
        Icon::ChevronUp,
        [cx - 12, cy - 12, cx + 12, cy + 12],
        tile.muted,
    );
}

/// 10. Language: clean compact squircle with bold uppercase layout code (`ENG`).
fn draw_language(tile: &mut Content<'_>, view: &WidgetView, rect: [i32; 4]) {
    let sq = tile.squircle_box(rect);
    let raw = if !view.lang_code.is_empty() {
        view.lang_code.as_str()
    } else {
        view.usage
            .as_ref()
            .and_then(|res| res.as_ref().ok())
            .and_then(|rows| rows.first())
            .map(|r| r.value.as_str())
            .unwrap_or("—")
    };
    let code = match raw {
        "EN" => "ENG",
        "FR" => "FRA",
        "DE" => "DEU",
        "ES" => "ESP",
        "IT" => "ITA",
        "PT" => "POR",
        "JA" => "JPN",
        "KO" => "KOR",
        "ZH" => "ZHO",
        "RU" => "RUS",
        "AR" => "ARA",
        "HI" => "HIN",
        "NE" => "NEP",
        "No data" | "" => "—",
        other => other,
    };
    tile.text(code, [sq[0] + 4, sq[1] + 18, sq[2] - 4, sq[3] - 18], 18);
}

/// 11. Temperature: 270° thermal arc gauge (`58°` / `CPU`) beside CPU & RAM bars.
fn draw_temperature(tile: &mut Content<'_>, view: &WidgetView, rect: [i32; 4], compact: bool) {
    let [l, t, r, b] = rect;
    let temp = view.temperature_c.filter(|v| v.is_finite());
    let temp_color = match temp {
        Some(c) if c >= 80.0 => RED,
        Some(c) if c >= 65.0 => ORANGE,
        _ => DEEP_GREEN,
    };
    let temp_frac = temp.map_or(0.0, |c| (c as f32 / 100.0).clamp(0.0, 1.0));
    let temp_text = temp.map_or_else(|| "—".to_owned(), |c| format!("{c:.0}°"));

    if compact {
        let sq = tile.squircle_box(rect);
        let cx = (sq[0] + sq[2]) / 2;
        let cy = (sq[1] + sq[3]) / 2;
        let rad = 22.0;
        tile.arc_stroke(cx, cy, rad, 135.0, 405.0, 5, tile.track);
        if temp_frac > 0.0 {
            tile.arc_stroke(cx, cy, rad, 135.0, 135.0 + 270.0 * temp_frac, 5, temp_color);
        }
        tile.text(&temp_text, [cx - 18, cy - 11, cx + 18, cy + 9], 15);
        tile.detail("CPU", [cx - 16, cy + 12, cx + 16, cy + 25], 8);
        return;
    }

    let gcx = l + 44;
    let gcy = (t + b) / 2;
    let rad = 24.0;
    tile.arc_stroke(gcx, gcy, rad, 135.0, 405.0, 5, tile.track);
    if temp_frac > 0.0 {
        tile.arc_stroke(
            gcx,
            gcy,
            rad,
            135.0,
            135.0 + 270.0 * temp_frac,
            5,
            temp_color,
        );
    }
    tile.text(&temp_text, [gcx - 20, gcy - 12, gcx + 20, gcy + 9], 16);
    tile.detail("CPU", [gcx - 18, gcy + 13, gcx + 18, gcy + 27], 9);

    let rx = l + 84;
    let rr = r - 12;
    let val_w = 42;
    let label_w = 34;
    let bar_x = rx + label_w + 4;
    let bar_w = (rr - val_w - bar_x - 6).max(24);
    for (idx, (name, pct)) in [("CPU", view.resources.cpu), ("RAM", view.resources.memory)]
        .into_iter()
        .enumerate()
    {
        let y = t + 14 + idx as i32 * 26;
        tile.draw
            .left_caption(name, [rx, y, rx + label_w, y + 20], 12, tile.muted, true);
        tile.bar(bar_x, y + 8, bar_w, 5, pct.unwrap_or(0), BLUE);
        let pct_str = pct.map_or_else(|| "—".to_owned(), |p| format!("{p}%"));
        tile.right_text(&pct_str, [rr - val_w, y, rr, y + 20], 13);
    }
}

/// 12 & 13. CPU / RAM: compact squircle with colored ring, chip/memory icon, and integer value.
fn draw_ring_stat(
    tile: &mut Content<'_>,
    rect: [i32; 4],
    icon: Icon,
    pct: Option<u8>,
    color: Color,
) {
    let sq = tile.squircle_box(rect);
    let cx = (sq[0] + sq[2]) / 2;
    let cy = (sq[1] + sq[3]) / 2;
    let rad = ((sq[2] - sq[0]) as f32 * 0.36).max(16.0);
    tile.ring_progress(cx, cy, rad, 5, pct.unwrap_or(0), color);
    tile.draw
        .icon(icon, [cx - 8, cy - 16, cx + 8, cy - 1], tile.ink);
    let label = pct.map_or_else(|| "—".to_owned(), |p| p.min(100).to_string());
    tile.text(&label, [cx - 18, cy, cx + 18, cy + 19], 15);
}

/// 14. Network: sky-blue ↓ download and purple ↑ upload speeds over dual-line chart.
fn draw_network(tile: &mut Content<'_>, view: &WidgetView, rect: [i32; 4], compact: bool) {
    let [l, t, r, b] = rect;
    let rows = view
        .usage
        .as_ref()
        .and_then(|res| res.as_ref().ok())
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let down = rows
        .first()
        .filter(|row| row.value != "No data")
        .map(|row| row.value.as_str())
        .unwrap_or("0 B/s");
    let up = rows.get(1).map(|row| row.value.as_str()).unwrap_or("0 B/s");

    if compact {
        let sq = tile.squircle_box(rect);
        let [x0, y0, x1, y1] = sq;
        tile.draw.caption(
            &format!("↓ {down}"),
            [x0 + 2, y0 + 14, x1 - 2, y0 + 36],
            10,
            SKY,
            true,
        );
        tile.draw.caption(
            &format!("↑ {up}"),
            [x0 + 2, y0 + 36, x1 - 2, y1 - 10],
            10,
            PURPLE,
            true,
        );
        return;
    }

    let mid = (l + r) / 2;
    tile.draw
        .left_caption("↓", [l + 14, t + 8, l + 28, t + 30], 15, SKY, true);
    tile.name(down, [l + 28, t + 8, mid, t + 30], 13);
    tile.right_text(up, [mid, t + 8, r - 28, t + 30], 13);
    tile.draw
        .right_caption("↑", [r - 28, t + 8, r - 14, t + 30], 15, PURPLE, true);

    let chart_rect = [l + 14, t + 34, r - 14, b - 10];
    let down_series = if view.network_down.len() >= 2 {
        view.network_down.as_slice()
    } else {
        &[0.0, 0.0]
    };
    let up_series = if view.network_up.len() >= 2 {
        view.network_up.as_slice()
    } else {
        &[0.0, 0.0]
    };
    tile.area_sparkline(down_series, chart_rect, SKY, false, false);
    tile.area_sparkline(up_series, chart_rect, PURPLE, false, false);
}

/// 15. Brightness: sun icon + bold label + % above thick near-black pill slider.
fn draw_brightness(tile: &mut Content<'_>, view: &WidgetView, rect: [i32; 4], compact: bool) {
    let [l, t, r, b] = rect;
    let pct = view.brightness.or_else(|| first_percent(view));
    let label = pct.map_or_else(|| "—".to_owned(), |p| format!("{p}%"));
    let fill_col = if tile.dark_mode {
        [238, 242, 248]
    } else {
        DARK
    };

    if compact {
        let sq = tile.squircle_box(rect);
        let cx = (sq[0] + sq[2]) / 2;
        tile.draw.icon(
            Icon::Sun,
            [cx - 10, sq[1] + 9, cx + 10, sq[1] + 29],
            tile.ink,
        );
        tile.text(&label, [sq[0] + 4, sq[1] + 31, sq[2] - 4, sq[1] + 49], 13);
        tile.pill_slider(
            [sq[0] + 10, sq[3] - 15, sq[2] - 10, sq[3] - 7],
            pct,
            fill_col,
        );
        return;
    }

    tile.draw
        .icon(Icon::Sun, [l + 14, t + 10, l + 30, t + 26], tile.muted);
    tile.name("Brightness", [l + 36, t + 8, r - 56, t + 29], 13);
    tile.right_detail(&label, [r - 58, t + 8, r - 14, t + 29], 13);
    tile.pill_slider([l + 14, t + 36, r - 14, b - 14], pct, fill_col);
}

/// 16. Theme Toggle: compact squircle with sliding sun/moon pill switch.
fn draw_theme_toggle(tile: &mut Content<'_>, view: &WidgetView, rect: [i32; 4]) {
    let sq = tile.squircle_box(rect);
    let cx = (sq[0] + sq[2]) / 2;
    let cy = (sq[1] + sq[3]) / 2;
    let pw = 50;
    let ph = 28;
    let track = [cx - pw / 2, cy - ph / 2, cx + pw / 2, cy + ph / 2];
    let track_col = if tile.dark_mode {
        [52, 64, 80]
    } else {
        [216, 220, 226]
    };
    tile.draw.fill(track, ph / 2, track_col);

    let is_light = view.light_theme != Some(false);
    let knob = ph - 6;
    let kx = if is_light {
        track[0] + 3
    } else {
        track[2] - 3 - knob
    };
    let ky = track[1] + 3;
    tile.draw
        .fill([kx, ky, kx + knob, ky + knob], knob / 2, WHITE);

    let sun_rect = [track[0] + 7, cy - 7, track[0] + 21, cy + 7];
    let moon_rect = [track[2] - 21, cy - 7, track[2] - 7, cy + 7];
    tile.draw.icon(
        Icon::Sun,
        sun_rect,
        if is_light { DARK } else { tile.muted },
    );
    tile.draw.icon(
        Icon::Moon,
        moon_rect,
        if is_light { tile.muted } else { DARK },
    );
}

/// 17–20. Do Not Disturb / Notifications / Show Desktop / Keyboard: circular disc inside squircle.
fn draw_circle_action(
    tile: &mut Content<'_>,
    rect: [i32; 4],
    icon: Icon,
    active: bool,
    accent: Color,
) {
    let sq = tile.squircle_box(rect);
    let cx = (sq[0] + sq[2]) / 2;
    let cy = (sq[1] + sq[3]) / 2;
    let r = 22;
    let disc = if active {
        accent
    } else if tile.dark_mode {
        [48, 60, 76]
    } else {
        [224, 228, 234]
    };
    tile.draw.fill([cx - r, cy - r, cx + r, cy + r], r, disc);
    tile.draw.icon(
        icon,
        [cx - 11, cy - 11, cx + 11, cy + 11],
        if active { WHITE } else { tile.ink },
    );
}

/// 21–23. Month / Day / Year Progress: circular dot matrix with elapsed label & bold %.
fn draw_progress_dots(
    tile: &mut Content<'_>,
    view: &WidgetView,
    rect: [i32; 4],
    compact: bool,
    cols: usize,
    rows: usize,
    caption: &str,
) {
    let [l, t, r, b] = rect;
    let pct = first_percent(view).unwrap_or(0).min(100);
    let total = cols * rows;
    let filled = ((u32::from(pct) * total as u32 + 50) / 100) as usize;
    let on_col = if tile.dark_mode {
        [240, 244, 250]
    } else {
        DARK
    };

    if compact {
        let sq = tile.squircle_box(rect);
        let c_cols = 5;
        let c_rows = 3;
        let c_filled = ((u32::from(pct) * (c_cols * c_rows) as u32 + 50) / 100) as usize;
        tile.dot_grid(
            [sq[0] + 9, sq[1] + 9, sq[2] - 9, sq[1] + 42],
            c_cols,
            c_rows,
            c_filled,
            false,
            on_col,
            tile.track,
        );
        tile.text(
            &format!("{pct}%"),
            [sq[0] + 4, sq[1] + 44, sq[2] - 4, sq[3] - 4],
            14,
        );
        return;
    }

    let grid_cols = if r - l < 240 && cols > 10 { 10 } else { cols };
    let grid_total = grid_cols * rows;
    let grid_filled = if grid_cols == cols {
        filled
    } else {
        ((u32::from(pct) * grid_total as u32 + 50) / 100) as usize
    };
    tile.dot_grid(
        [l + 16, t + 8, r - 16, b - 24],
        grid_cols,
        rows,
        grid_filled,
        false,
        on_col,
        tile.track,
    );
    tile.draw.left_caption(
        caption,
        [l + 16, b - 24, r - 60, b - 6],
        12,
        tile.muted,
        false,
    );
    tile.right_text(&format!("{pct}%"), [r - 60, b - 24, r - 16, b - 6], 13);
}

/// 24. Now Playing: preserves live visualizer/dancers while matching the clean reference layout.
fn draw_now_playing(tile: &mut Content<'_>, view: &WidgetView, rect: [i32; 4], compact: bool) {
    let [l, t, r, b] = rect;
    if !view.media_controls {
        tile.music_idle(view, [l + 8, t + 4, r - 8, b - 4]);
        return;
    }
    if compact {
        if view.value.is_empty() {
            if view.visualizer_appearance.pets.contains(&true) {
                tile.pets(view, [l + 4, t + 6, r - 4, b - 6]);
            } else {
                tile.badge(Icon::Media, (l + r) / 2 - 18, (t + b) / 2 - 18, 36, MEDIA);
            }
        } else {
            let icon = if view.active {
                Icon::PauseSolid
            } else {
                Icon::PlaySolid
            };
            tile.badge(Icon::Media, l + 8, t + 8, 24, MEDIA);
            tile.badge(icon, r - 32, t + 8, 24, MEDIA);
            tile.text(&view.value, [l + 4, t + 40, r - 4, b - 8], 11);
        }
        return;
    }

    tile.badge(Icon::Media, l + 12, t + 11, 52, MEDIA);
    if view.value.is_empty() {
        tile.name("Nothing playing", [l + 74, t + 11, r - 12, t + 38], 15);
        tile.pets(view, [r - 92, t + 30, r - 10, b - 6]);
        tile.draw.left_caption(
            "Play media on Windows",
            [l + 74, t + 39, r - 92, t + 62],
            11,
            tile.muted,
            false,
        );
    } else {
        let btn_x = r - 44;
        tile.name(&view.value, [l + 74, t + 9, btn_x - 8, t + 33], 14);
        let subtitle = if !view.media_artist.is_empty() {
            view.media_artist.as_str()
        } else if view.active {
            "Playing"
        } else {
            "Paused"
        };
        tile.draw.left_caption(
            subtitle,
            [l + 74, t + 32, btn_x - 8, t + 50],
            11,
            tile.muted,
            false,
        );
        tile.music_idle(view, [l + 74, t + 50, btn_x - 8, b - 4]);
        let btn_bg = if tile.dark_mode {
            [52, 66, 84]
        } else {
            [222, 226, 232]
        };
        let cy = (t + b) / 2;
        tile.draw
            .fill([btn_x, cy - 16, btn_x + 32, cy + 16], 16, btn_bg);
        let icon = if view.active {
            Icon::PauseSolid
        } else {
            Icon::PlaySolid
        };
        tile.draw
            .icon(icon, [btn_x + 9, cy - 7, btn_x + 23, cy + 7], tile.ink);
    }
}

/// 25. Audio Output: speaker circle + device name + % above thick vivid-blue pill slider.
fn draw_audio_output(tile: &mut Content<'_>, view: &WidgetView, rect: [i32; 4], compact: bool) {
    let [l, t, r, b] = rect;
    let pct = view.audio_output_vol.or_else(|| first_percent(view));
    let muted = view.audio_output_muted;
    let effective = if muted { Some(0) } else { pct };
    let label = if muted {
        "Muted".to_owned()
    } else {
        pct.map_or_else(|| "—".to_owned(), |p| format!("{p}%"))
    };
    let icon = if muted { Icon::VolumeX } else { Icon::Volume2 };
    let blue = [10, 132, 255];

    if compact {
        let sq = tile.squircle_box(rect);
        let cx = (sq[0] + sq[2]) / 2;
        tile.draw.icon(
            icon,
            [cx - 10, sq[1] + 9, cx + 10, sq[1] + 29],
            if muted { RED } else { tile.ink },
        );
        tile.text(&label, [sq[0] + 4, sq[1] + 31, sq[2] - 4, sq[1] + 49], 12);
        tile.pill_slider(
            [sq[0] + 10, sq[3] - 15, sq[2] - 10, sq[3] - 7],
            effective,
            blue,
        );
        return;
    }

    let disc = if tile.dark_mode {
        [48, 60, 76]
    } else {
        [224, 228, 234]
    };
    tile.draw.fill([l + 14, t + 7, l + 36, t + 29], 11, disc);
    tile.draw.icon(
        icon,
        [l + 19, t + 12, l + 31, t + 24],
        if muted { RED } else { tile.muted },
    );
    let name = if !view.audio_output_name.is_empty() {
        view.audio_output_name.as_str()
    } else {
        "Speakers"
    };
    tile.name(name, [l + 44, t + 7, r - 64, t + 29], 13);
    tile.right_detail(&label, [r - 64, t + 7, r - 14, t + 29], 13);
    tile.pill_slider([l + 14, t + 36, r - 14, b - 14], effective, blue);
}

/// 26. Microphone: two large circular call-mute buttons (mic + headphones).
fn draw_microphone(tile: &mut Content<'_>, view: &WidgetView, rect: [i32; 4], compact: bool) {
    let [l, t, r, b] = rect;
    let cx = (l + r) / 2;
    let cy = (t + b) / 2;
    let neutral = if tile.dark_mode {
        [48, 60, 76]
    } else {
        [224, 228, 234]
    };
    let mic_icon = if view.mic_muted {
        Icon::MicOff
    } else {
        Icon::Mic
    };
    let spk_icon = if view.audio_output_muted {
        Icon::VolumeX
    } else {
        Icon::Headphones
    };

    if compact {
        let sq = tile.squircle_box(rect);
        let rad = 13;
        let ly = (sq[1] + sq[3]) / 2;
        let lx = sq[0] + 19;
        let rx = sq[2] - 19;
        tile.draw.fill(
            [lx - rad, ly - rad, lx + rad, ly + rad],
            rad,
            if view.mic_muted { RED } else { neutral },
        );
        tile.draw.icon(
            mic_icon,
            [lx - 7, ly - 7, lx + 7, ly + 7],
            if view.mic_muted { WHITE } else { tile.ink },
        );
        tile.draw.fill(
            [rx - rad, ly - rad, rx + rad, ly + rad],
            rad,
            if view.audio_output_muted {
                RED
            } else {
                neutral
            },
        );
        tile.draw.icon(
            spk_icon,
            [rx - 7, ly - 7, rx + 7, ly + 7],
            if view.audio_output_muted {
                WHITE
            } else {
                tile.ink
            },
        );
        return;
    }

    let rad = 24;
    let gap = 10;
    let lx = cx - rad - gap / 2;
    let rx = cx + rad + gap / 2;
    tile.draw.fill(
        [lx - rad, cy - rad, lx + rad, cy + rad],
        rad,
        if view.mic_muted { RED } else { neutral },
    );
    tile.draw.icon(
        mic_icon,
        [lx - 11, cy - 11, lx + 11, cy + 11],
        if view.mic_muted { WHITE } else { tile.ink },
    );
    tile.draw.fill(
        [rx - rad, cy - rad, rx + rad, cy + rad],
        rad,
        if view.audio_output_muted {
            RED
        } else {
            neutral
        },
    );
    tile.draw.icon(
        spk_icon,
        [rx - 11, cy - 11, rx + 11, cy + 11],
        if view.audio_output_muted {
            WHITE
        } else {
            tile.ink
        },
    );
}

/// 27. Now Playing (compact): artwork badge + title/artist + subtle circular play/pause button.
fn draw_now_playing_compact(
    tile: &mut Content<'_>,
    view: &WidgetView,
    rect: [i32; 4],
    compact: bool,
) {
    let [l, t, r, b] = rect;
    let art_col = [48, 52, 60];
    let play_icon = if view.active {
        Icon::PauseSolid
    } else {
        Icon::PlaySolid
    };

    if compact {
        let sq = tile.squircle_box(rect);
        let cx = (sq[0] + sq[2]) / 2;
        tile.badge(Icon::Disc3, cx - 14, sq[1] + 8, 28, art_col);
        let title = if view.value.is_empty() {
            "Idle"
        } else {
            view.value.as_str()
        };
        tile.text(title, [sq[0] + 4, sq[1] + 41, sq[2] - 4, sq[3] - 6], 10);
        return;
    }

    tile.badge(Icon::Disc3, l + 12, t + 14, 48, art_col);
    let btn_x = r - 44;
    let title = if view.value.is_empty() {
        "Nothing playing"
    } else {
        view.value.as_str()
    };
    let artist = if !view.media_artist.is_empty() {
        view.media_artist.as_str()
    } else if view.value.is_empty() {
        "Play media"
    } else if view.active {
        "Playing"
    } else {
        "Paused"
    };
    tile.name(title, [l + 70, t + 14, btn_x - 8, t + 38], 14);
    tile.draw.left_caption(
        artist,
        [l + 70, t + 38, btn_x - 8, t + 58],
        12,
        tile.muted,
        false,
    );
    let btn_bg = if tile.dark_mode {
        [52, 66, 84]
    } else {
        [222, 226, 232]
    };
    let cy = (t + b) / 2;
    tile.draw
        .fill([btn_x, cy - 16, btn_x + 32, cy + 16], 16, btn_bg);
    tile.draw
        .icon(play_icon, [btn_x + 9, cy - 7, btn_x + 23, cy + 7], tile.ink);
}

/// 28. Now Playing Mini: squircle with circular progress ring around play/pause button.
fn draw_now_playing_mini(tile: &mut Content<'_>, view: &WidgetView, rect: [i32; 4]) {
    let sq = tile.squircle_box(rect);
    let cx = (sq[0] + sq[2]) / 2;
    let cy = (sq[1] + sq[3]) / 2;
    let rad = ((sq[2] - sq[0]) as f32 * 0.34).max(16.0);
    let pct = if view.active {
        ((u32::from(view.media_phase) * 100) / 6000).clamp(15, 95) as u8
    } else if !view.value.is_empty() {
        38
    } else {
        0
    };
    tile.ring_progress(cx, cy, rad, 4, pct, tile.ink);
    let icon = if view.active {
        Icon::PauseSolid
    } else {
        Icon::PlaySolid
    };
    tile.draw
        .icon(icon, [cx - 8, cy - 8, cx + 8, cy + 8], tile.ink);
}

/// 29. Now Playing Bar: artwork badge + title/artist + horizontal progress bar + play/pause + skip.
fn draw_now_playing_bar(tile: &mut Content<'_>, view: &WidgetView, rect: [i32; 4], compact: bool) {
    if compact {
        draw_now_playing_mini(tile, view, rect);
        return;
    }
    let [l, t, r, b] = rect;
    tile.badge(Icon::Disc3, l + 12, t + 14, 48, [48, 52, 60]);
    let controls_l = r - 68;
    let title = if view.value.is_empty() {
        "Nothing playing"
    } else {
        view.value.as_str()
    };
    let artist = if !view.media_artist.is_empty() {
        view.media_artist.as_str()
    } else if view.value.is_empty() {
        "Play media"
    } else if view.active {
        "Playing"
    } else {
        "Paused"
    };
    tile.name(title, [l + 70, t + 10, controls_l - 8, t + 31], 13);
    tile.draw.left_caption(
        artist,
        [l + 70, t + 30, controls_l - 8, t + 47],
        11,
        tile.muted,
        false,
    );
    let prog = if view.active {
        ((u32::from(view.media_phase) * 100) / 6000).clamp(12, 95) as u8
    } else if !view.value.is_empty() {
        35
    } else {
        0
    };
    tile.bar(
        l + 70,
        t + 54,
        (controls_l - l - 80).max(30),
        4,
        prog,
        tile.ink,
    );

    let cy = (t + b) / 2;
    let btn_bg = if tile.dark_mode {
        [52, 66, 84]
    } else {
        [222, 226, 232]
    };
    tile.draw
        .fill([controls_l, cy - 14, controls_l + 28, cy + 14], 14, btn_bg);
    let play_icon = if view.active {
        Icon::PauseSolid
    } else {
        Icon::PlaySolid
    };
    tile.draw.icon(
        play_icon,
        [controls_l + 8, cy - 6, controls_l + 20, cy + 6],
        tile.ink,
    );
    tile.draw.icon(
        Icon::SkipForward,
        [controls_l + 38, cy - 7, controls_l + 52, cy + 7],
        tile.ink,
    );
}
