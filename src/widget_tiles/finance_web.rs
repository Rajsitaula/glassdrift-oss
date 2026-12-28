//! Custom tile renderers for Finance (15), Analytics (4), Developer (3),
//! Online & Mail (6), and Social (5) widgets, matching the reference catalog.

use super::{Color, Content, DARK, DEEP_GREEN, GREEN, MONTHS_SHORT, ORANGE, RED, WHITE, accent};
use crate::{
    widget_icons::Icon,
    widgets::{Widget, WidgetView},
};

const DODO_LIME: Color = [196, 246, 44];
const PLAUSIBLE_INDIGO: Color = [88, 80, 236];
const LINEAR_INDIGO: Color = [94, 106, 210];
const SUPABASE_EMERALD: Color = [62, 207, 142];
const GMAIL_SKY: Color = [14, 165, 233];
const YOUTUBE_RED: Color = [255, 0, 0];
const DATAFAST_ORANGE: Color = [249, 115, 22];

/// Renders any Finance, Analytics, Developer, Online & Mail, or Social widget.
pub(super) fn render(
    tile: &mut Content<'_>,
    view: &WidgetView,
    rect: [i32; 4],
    compact: bool,
) -> bool {
    use Widget::*;
    match view.kind {
        // --- Finance (15) ---
        NetRevenue => draw_total_revenue(tile, view, rect, compact),
        Polar => draw_revenue_card(
            tile,
            view,
            rect,
            compact,
            Icon::Globe,
            [24, 26, 31],
            WHITE,
            false,
        ),
        Stripe => draw_revenue_card(
            tile,
            view,
            rect,
            compact,
            Icon::Stripe,
            [17, 19, 24],
            WHITE,
            false,
        ),
        DodoPayments => draw_revenue_card(
            tile,
            view,
            rect,
            compact,
            Icon::DodoPayments,
            DODO_LIME,
            DARK,
            false,
        ),
        Shopify => draw_revenue_card(
            tile,
            view,
            rect,
            compact,
            Icon::Shopify,
            [17, 19, 24],
            WHITE,
            false,
        ),
        LemonSqueezy => draw_revenue_card(
            tile,
            view,
            rect,
            compact,
            Icon::LemonSqueezy,
            [17, 19, 24],
            WHITE,
            false,
        ),
        Paddle => draw_revenue_card(
            tile,
            view,
            rect,
            compact,
            Icon::Paddle,
            [17, 19, 24],
            WHITE,
            false,
        ),
        Gumroad => draw_revenue_card(tile, view, rect, compact, Icon::Gumroad, WHITE, DARK, true),
        PolarChart => draw_revenue_chart(
            tile,
            view,
            rect,
            compact,
            Icon::Globe,
            [24, 26, 31],
            WHITE,
            false,
        ),
        StripeChart => draw_revenue_chart(
            tile,
            view,
            rect,
            compact,
            Icon::Stripe,
            [17, 19, 24],
            WHITE,
            false,
        ),
        DodoChart => draw_revenue_chart(
            tile,
            view,
            rect,
            compact,
            Icon::DodoPayments,
            DODO_LIME,
            DARK,
            false,
        ),
        ShopifyChart => draw_revenue_chart(
            tile,
            view,
            rect,
            compact,
            Icon::Shopify,
            [17, 19, 24],
            WHITE,
            false,
        ),
        LemonSqueezyChart => draw_revenue_chart(
            tile,
            view,
            rect,
            compact,
            Icon::LemonSqueezy,
            [17, 19, 24],
            WHITE,
            false,
        ),
        PaddleChart => draw_revenue_chart(
            tile,
            view,
            rect,
            compact,
            Icon::Paddle,
            [17, 19, 24],
            WHITE,
            false,
        ),
        GumroadChart => {
            draw_revenue_chart(tile, view, rect, compact, Icon::Gumroad, WHITE, DARK, true)
        }

        // --- Analytics (4 + legacy Visitors) ---
        SearchConsole => draw_search_console(tile, view, rect, compact),
        DataFastChart | Visitors => draw_datafast_chart(tile, view, rect, compact),
        Plausible => draw_metric_spark_card(
            tile,
            view,
            rect,
            compact,
            Icon::Plausible,
            PLAUSIBLE_INDIGO,
            WHITE,
            "visitors · 7 days",
            DEEP_GREEN,
        ),
        Dub => draw_metric_spark_card(
            tile,
            view,
            rect,
            compact,
            Icon::Link,
            [11, 11, 13],
            WHITE,
            "clicks · 7 days",
            DEEP_GREEN,
        ),

        // --- Developer (3) ---
        Resend => draw_metric_spark_card(
            tile,
            view,
            rect,
            compact,
            Icon::Resend,
            [11, 11, 13],
            WHITE,
            "emails · 7 days",
            DEEP_GREEN,
        ),
        Linear => draw_metric_spark_card(
            tile,
            view,
            rect,
            compact,
            Icon::Linear,
            LINEAR_INDIGO,
            WHITE,
            "assigned",
            [140, 148, 160],
        ),
        Supabase => draw_metric_spark_card(
            tile,
            view,
            rect,
            compact,
            Icon::Supabase,
            [24, 26, 31],
            SUPABASE_EMERALD,
            "API requests · 24 hours",
            DEEP_GREEN,
        ),

        // --- Online & Mail (6 + legacy GitHubNotifications) ---
        WallpaperGallery => draw_wallpaper_gallery(tile, rect),
        Gmail => draw_gmail(tile, view, rect, compact),
        GitHubContributions => draw_github_activity(tile, view, rect, compact),
        GitHubActivity | GitHubNotifications => draw_github_unread(tile, view, rect, compact),
        GitHubOverview => draw_github_overview(tile, view, rect, compact),
        LeetCodeStats => draw_leetcode(tile, view, rect, compact),

        // --- Social (5) ---
        XFollowers => draw_social_card(
            tile,
            view,
            rect,
            compact,
            Icon::X,
            [11, 11, 13],
            false,
            "followers",
        ),
        TikTok => draw_social_card(
            tile,
            view,
            rect,
            compact,
            Icon::TikTok,
            [11, 11, 13],
            false,
            "followers",
        ),
        YouTube => draw_social_card(
            tile,
            view,
            rect,
            compact,
            Icon::YouTube,
            YOUTUBE_RED,
            false,
            "subscribers",
        ),
        Instagram => draw_social_card(
            tile,
            view,
            rect,
            compact,
            Icon::Instagram,
            [221, 42, 123],
            true,
            "followers",
        ),
        Facebook => draw_social_card(
            tile,
            view,
            rect,
            compact,
            Icon::Facebook,
            [24, 119, 242],
            false,
            "followers",
        ),
        _ => return false,
    }
    true
}

fn first_row(view: &WidgetView) -> Option<&crate::ai_usage::Metric> {
    view.usage
        .as_ref()
        .and_then(|res| res.as_ref().ok())
        .and_then(|rows| rows.first())
}

#[allow(clippy::too_many_arguments)]
fn draw_circle_emblem(
    tile: &mut Content<'_>,
    icon: Icon,
    cx: i32,
    cy: i32,
    radius: i32,
    bg: Color,
    ink: Color,
    ring_outline: bool,
) {
    let rect = [cx - radius, cy - radius, cx + radius, cy + radius];
    tile.draw.fill(rect, radius, bg);
    if ring_outline {
        tile.draw.outline(rect, radius, 2, ink);
    }
    let inset = (radius * 42 / 100).max(3);
    tile.draw.icon(
        icon,
        [
            cx - radius + inset,
            cy - radius + inset,
            cx + radius - inset,
            cy + radius - inset,
        ],
        ink,
    );
}

fn delta_from_series(series: Option<&[f64]>) -> Option<(bool, i32)> {
    let pts = series?;
    if pts.len() < 2 {
        return None;
    }
    let mid = pts.len() / 2;
    let first_sum: f64 = pts[..mid].iter().copied().filter(|v| v.is_finite()).sum();
    let second_sum: f64 = pts[mid..].iter().copied().filter(|v| v.is_finite()).sum();
    if first_sum <= 1e-6 {
        return None;
    }
    let pct = (((second_sum - first_sum) / first_sum) * 100.0)
        .clamp(-999.0, 999.0)
        .round() as i32;
    Some((pct >= 0, pct.abs()))
}

/// 1. Total Revenue: green progress ring with month-pace tick mark, big total, and goal subtitle.
fn draw_total_revenue(tile: &mut Content<'_>, view: &WidgetView, rect: [i32; 4], compact: bool) {
    let [l, t, r, b] = rect;
    let row = first_row(view);
    let pct = row.and_then(|m| m.percent).unwrap_or(0).min(100);
    let month_days =
        crate::widget_data::system::days_in_month(i32::from(view.year), view.month as u8);
    let pace_pct = ((u32::from(view.day) * 100) / u32::from(month_days.max(1))).min(100) as u8;
    let month_str = MONTHS_SHORT[usize::from(view.month.saturating_sub(1)) % 12];

    if compact {
        let sq = tile.squircle_box(rect);
        let cx = (sq[0] + sq[2]) / 2;
        let cy = (sq[1] + sq[3]) / 2;
        tile.ring_progress(cx, cy, 22.0, 4, pct, GREEN);
        let val = row.map_or("—", |m| m.value.as_str());
        tile.text(
            val,
            [cx - 22, cy - 10, cx + 22, cy + 10],
            if val.len() > 5 { 10 } else { 13 },
        );
        return;
    }

    let rcx = l + 38;
    let rcy = (t + b) / 2;
    let rad = 22.0_f32;
    tile.ring_progress(rcx, rcy, rad, 5, pct, GREEN);
    // Crisp dark pace tick crossing the ring at current month elapsed angle.
    let pace_deg = -90.0 + 360.0 * f32::from(pace_pct) / 100.0;
    let pace_rad = pace_deg.to_radians();
    let p0 = [
        rcx + ((rad - 5.0) * pace_rad.cos()).round() as i32,
        rcy + ((rad - 5.0) * pace_rad.sin()).round() as i32,
    ];
    let p1 = [
        rcx + ((rad + 5.0) * pace_rad.cos()).round() as i32,
        rcy + ((rad + 5.0) * pace_rad.sin()).round() as i32,
    ];
    tile.draw.stroke(p0, p1, 2, tile.ink);
    tile.text(
        &format!("{pct}%"),
        [rcx - 19, rcy - 9, rcx + 19, rcy + 9],
        11,
    );

    let (val, detail) = match row {
        Some(m) if m.value != "No data" => (
            m.value.clone(),
            if m.detail.is_empty() {
                format!("{month_str} {pace_pct}%")
            } else {
                format!("{} · {month_str} {pace_pct}%", m.detail)
            },
        ),
        _ => (
            "Connect".to_owned(),
            format!("Connect a store · {month_str} {pace_pct}%"),
        ),
    };
    tile.name(&val, [l + 74, t + 10, r - 12, t + 42], 22);
    tile.draw.left_caption(
        &detail,
        [l + 74, t + 44, r - 12, b - 10],
        11,
        tile.muted,
        false,
    );
}

/// 2–8. Store Revenue Cards (Polar, Stripe, Dodo, Shopify, Lemon Squeezy, Paddle, Gumroad).
#[allow(clippy::too_many_arguments)]
fn draw_revenue_card(
    tile: &mut Content<'_>,
    view: &WidgetView,
    rect: [i32; 4],
    compact: bool,
    icon: Icon,
    emblem_bg: Color,
    emblem_ink: Color,
    ring_outline: bool,
) {
    let [l, t, r, b] = rect;
    let row = first_row(view);
    let val = match &view.usage {
        Some(Ok(rows)) if !rows.is_empty() && rows[0].value != "No data" => rows[0].value.as_str(),
        Some(Err(_)) => "Connect",
        _ => "—",
    };
    let sub = match &view.usage {
        Some(Ok(rows)) if !rows.is_empty() && !rows[0].detail.is_empty() => rows[0].detail.as_str(),
        Some(Err(err)) => err.as_str(),
        _ => "net revenue - 30 days",
    };

    if compact {
        let sq = tile.squircle_box(rect);
        let cx = (sq[0] + sq[2]) / 2;
        draw_circle_emblem(
            tile,
            icon,
            cx,
            sq[1] + 22,
            13,
            emblem_bg,
            emblem_ink,
            ring_outline,
        );
        tile.text(
            val,
            [sq[0] + 4, sq[1] + 40, sq[2] - 4, sq[3] - 6],
            if val.len() > 6 { 10 } else { 13 },
        );
        return;
    }

    let _ = row;
    draw_circle_emblem(
        tile,
        icon,
        r - 30,
        t + 28,
        16,
        emblem_bg,
        emblem_ink,
        ring_outline,
    );
    tile.name(
        val,
        [l + 16, t + 10, r - 54, t + 44],
        if val.len() > 8 { 20 } else { 24 },
    );
    tile.draw
        .left_caption(sub, [l + 16, t + 45, r - 14, b - 10], 11, tile.muted, false);
}

/// 9–15. Store Revenue Charts (Polar Chart, Stripe Chart, ..., Gumroad Chart).
#[allow(clippy::too_many_arguments)]
fn draw_revenue_chart(
    tile: &mut Content<'_>,
    view: &WidgetView,
    rect: [i32; 4],
    compact: bool,
    icon: Icon,
    emblem_bg: Color,
    emblem_ink: Color,
    ring_outline: bool,
) {
    if compact {
        draw_revenue_card(
            tile,
            view,
            rect,
            true,
            icon,
            emblem_bg,
            emblem_ink,
            ring_outline,
        );
        return;
    }
    let [l, t, r, b] = rect;
    draw_circle_emblem(
        tile,
        icon,
        l + 22,
        t + 18,
        9,
        emblem_bg,
        emblem_ink,
        ring_outline,
    );
    tile.name("Net revenue", [l + 36, t + 8, r - 84, t + 28], 12);

    let val = match &view.usage {
        Some(Ok(rows)) if !rows.is_empty() && rows[0].value != "No data" => rows[0].value.as_str(),
        Some(Err(_)) => "Connect",
        _ => "—",
    };
    tile.right_text(val, [r - 92, t + 6, r - 14, t + 26], 15);
    if let Some((up, pct)) = delta_from_series(view.series.as_deref()) {
        let arrow = if up { "▲" } else { "▼" };
        tile.draw.right_caption(
            &format!("{arrow} {pct}%"),
            [r - 86, t + 24, r - 14, t + 39],
            10,
            if up { DEEP_GREEN } else { RED },
            true,
        );
    }

    let series = view.series.as_deref().unwrap_or(&[]);
    let chart_rect = [l + 14, t + 39, r - 14, b - 7];
    if series.len() >= 2 {
        tile.area_sparkline(series, chart_rect, DEEP_GREEN, true, true);
    } else {
        tile.area_sparkline(&[0.0, 0.0], chart_rect, tile.track, false, false);
    }
}

/// 16. Search Console: crisp white badge + Google Search Console icon + big clicks + green delta.
fn draw_search_console(tile: &mut Content<'_>, view: &WidgetView, rect: [i32; 4], compact: bool) {
    let [l, t, r, b] = rect;
    let val = match &view.usage {
        Some(Ok(rows)) if !rows.is_empty() && rows[0].value != "No data" => rows[0].value.as_str(),
        Some(Err(_)) => "Connect",
        _ => "—",
    };
    if compact {
        let sq = tile.squircle_box(rect);
        let cx = (sq[0] + sq[2]) / 2;
        tile.draw
            .fill([cx - 14, sq[1] + 7, cx + 14, sq[1] + 35], 7, WHITE);
        tile.draw.icon(
            Icon::GoogleSearchConsole,
            [cx - 9, sq[1] + 12, cx + 9, sq[1] + 30],
            accent(),
        );
        tile.text(val, [sq[0] + 4, sq[1] + 39, sq[2] - 4, sq[3] - 6], 13);
        return;
    }

    tile.draw.fill([l + 12, t + 12, l + 64, t + 64], 12, WHITE);
    tile.draw
        .outline([l + 12, t + 12, l + 64, t + 64], 12, 1, tile.edge);
    tile.draw.icon(
        Icon::GoogleSearchConsole,
        [l + 22, t + 22, l + 54, t + 54],
        accent(),
    );
    tile.name(val, [l + 76, t + 10, r - 12, t + 42], 23);
    if let Some((up, pct)) = delta_from_series(view.series.as_deref()) {
        tile.draw.left_caption(
            "clicks",
            [l + 76, t + 43, l + 126, b - 10],
            12,
            tile.muted,
            false,
        );
        tile.draw.left_caption(
            &format!("{} {pct}%", if up { "▲" } else { "▼" }),
            [l + 124, t + 43, r - 12, b - 10],
            12,
            if up { DEEP_GREEN } else { RED },
            true,
        );
    } else {
        let sub = match &view.usage {
            Some(Ok(rows)) if !rows.is_empty() => rows[0].detail.as_str(),
            Some(Err(e)) => e.as_str(),
            _ => "clicks · 28 days",
        };
        tile.draw
            .left_caption(sub, [l + 76, t + 43, r - 12, b - 10], 11, tile.muted, false);
    }
}

/// 17. DataFast Chart: dark circle badge + `Visitors` + count + orange area sparkline with end dot.
fn draw_datafast_chart(tile: &mut Content<'_>, view: &WidgetView, rect: [i32; 4], compact: bool) {
    let [l, t, r, b] = rect;
    let val = match &view.usage {
        Some(Ok(rows)) if !rows.is_empty() && rows[0].value != "No data" => rows[0].value.as_str(),
        Some(Err(_)) => "Connect",
        _ => "—",
    };
    if compact {
        let sq = tile.squircle_box(rect);
        let cx = (sq[0] + sq[2]) / 2;
        draw_circle_emblem(
            tile,
            Icon::Zap,
            cx,
            sq[1] + 22,
            13,
            [20, 22, 27],
            DATAFAST_ORANGE,
            false,
        );
        tile.text(val, [sq[0] + 4, sq[1] + 40, sq[2] - 4, sq[3] - 6], 13);
        return;
    }

    draw_circle_emblem(
        tile,
        Icon::Zap,
        l + 22,
        t + 18,
        9,
        [20, 22, 27],
        DATAFAST_ORANGE,
        false,
    );
    tile.name("Visitors", [l + 36, t + 8, r - 92, t + 28], 13);
    tile.right_text(val, [r - 96, t + 6, r - 14, t + 26], 15);
    if let Some((up, pct)) = delta_from_series(view.series.as_deref()) {
        tile.draw.right_caption(
            &format!("{} {pct}%", if up { "▲" } else { "▼" }),
            [r - 86, t + 24, r - 14, t + 39],
            10,
            if up { DEEP_GREEN } else { RED },
            true,
        );
    }
    let series = view.series.as_deref().unwrap_or(&[]);
    let chart_rect = [l + 14, t + 39, r - 14, b - 7];
    if series.len() >= 2 {
        tile.area_sparkline(series, chart_rect, DATAFAST_ORANGE, true, true);
    } else {
        tile.area_sparkline(&[0.0, 0.0], chart_rect, tile.track, false, false);
    }
}

/// 18–22. Plausible, Dub, Resend, Linear, Supabase: brand badge + metric/delta/sub + right sparkline.
#[allow(clippy::too_many_arguments)]
fn draw_metric_spark_card(
    tile: &mut Content<'_>,
    view: &WidgetView,
    rect: [i32; 4],
    compact: bool,
    icon: Icon,
    badge_bg: Color,
    badge_ink: Color,
    default_sub: &str,
    spark_col: Color,
) {
    let [l, t, r, b] = rect;
    let val = match &view.usage {
        Some(Ok(rows)) if !rows.is_empty() && rows[0].value != "No data" => rows[0].value.as_str(),
        Some(Err(_)) => "Connect",
        _ => "—",
    };
    let sub = match &view.usage {
        Some(Ok(rows)) if !rows.is_empty() && !rows[0].detail.is_empty() => rows[0].detail.as_str(),
        Some(Err(err)) => err.as_str(),
        _ => default_sub,
    };

    if compact {
        let sq = tile.squircle_box(rect);
        let cx = (sq[0] + sq[2]) / 2;
        tile.draw
            .fill([cx - 14, sq[1] + 7, cx + 14, sq[1] + 35], 7, badge_bg);
        tile.draw
            .icon(icon, [cx - 9, sq[1] + 12, cx + 9, sq[1] + 30], badge_ink);
        tile.text(
            val,
            [sq[0] + 4, sq[1] + 39, sq[2] - 4, sq[3] - 6],
            if val.len() > 6 { 10 } else { 13 },
        );
        return;
    }

    let badge_sz = 48;
    tile.draw.fill(
        [l + 12, t + 14, l + 12 + badge_sz, t + 14 + badge_sz],
        12,
        badge_bg,
    );
    tile.draw.icon(
        icon,
        [
            l + 22,
            t + 24,
            l + 12 + badge_sz - 10,
            t + 14 + badge_sz - 10,
        ],
        badge_ink,
    );

    let has_spark = r - l >= 240;
    let spark_l = if has_spark { r - 76 } else { r - 12 };
    let size = if val.len() > 7 { 17 } else { 21 };
    let change = view
        .usage
        .as_ref()
        .and_then(|res| res.as_ref().ok())
        .and_then(|rows| rows.get(1))
        .map(|row| row.value.as_str())
        .filter(|value| value.starts_with(['\u{25b2}', '\u{25bc}']));
    let end = tile.run(val, [l + 70, t + 35], size, tile.ink, true);
    if let Some(change) = change {
        let color = if change.starts_with('\u{25b2}') {
            DEEP_GREEN
        } else {
            RED
        };
        tile.run(change, [end + 5, t + 35], 10, color, true);
    }
    tile.draw.left_caption(
        sub,
        [l + 70, t + 44, spark_l - 4, b - 10],
        11,
        tile.muted,
        false,
    );
    if has_spark {
        let series = view.series.as_deref().unwrap_or(&[]);
        if series.len() >= 2 {
            tile.area_sparkline(
                series,
                [spark_l, t + 22, r - 12, b - 18],
                spark_col,
                false,
                false,
            );
        } else {
            tile.area_sparkline(
                &[0.0, 0.0],
                [spark_l, t + 36, r - 12, b - 24],
                tile.track,
                false,
                false,
            );
        }
    }
}

/// 23. Wallpaper Gallery: compact rounded squircle artwork swatch (diagonal light beam gradient).
fn draw_wallpaper_gallery(tile: &mut Content<'_>, rect: [i32; 4]) {
    let sq = tile.squircle_box(rect);
    let [x0, y0, x1, y1] = sq;
    let size = (x1 - x0).max(1);
    let rad = (size * 24 / 100).max(10);
    tile.draw.fill(sq, rad, [15, 17, 22]);
    // Crisp layered diagonal warm/cool light-beam strokes inside the rounded squircle.
    let bands: [(i32, i32, Color); 7] = [
        (-16, 10, [134, 72, 24]),
        (-10, 9, [218, 134, 62]),
        (-4, 8, [238, 222, 206]),
        (2, 8, [168, 206, 232]),
        (8, 8, [88, 132, 168]),
        (14, 7, [48, 72, 98]),
        (20, 7, [24, 30, 42]),
    ];
    let inset = (rad / 2).max(4);
    for (offset, width, color) in bands {
        let p0 = [
            (x0 + inset).max(x0 + inset + offset),
            (y1 - inset + offset).clamp(y0 + inset, y1 - inset),
        ];
        let p1 = [
            (x1 - inset + offset).clamp(x0 + inset, x1 - inset),
            (y0 + inset + offset).clamp(y0 + inset, y1 - inset),
        ];
        tile.draw.stroke(p0, p1, width, color);
    }
    tile.draw.outline(sq, rad, 2, tile.edge);
}

/// 24. Gmail: vibrant sky-blue mail envelope badge + big unread count + subtitle.
fn draw_gmail(tile: &mut Content<'_>, view: &WidgetView, rect: [i32; 4], compact: bool) {
    let [l, t, r, b] = rect;
    let (count, sub) = match first_row(view) {
        Some(row) if row.value != "No data" => (row.value.as_str(), row.detail.as_str()),
        _ => ("0", "Unread · Local feed"),
    };
    if compact {
        let sq = tile.squircle_box(rect);
        let cx = (sq[0] + sq[2]) / 2;
        tile.badge(Icon::Mail, cx - 14, sq[1] + 7, 28, GMAIL_SKY);
        tile.text(count, [sq[0] + 4, sq[1] + 38, sq[2] - 4, sq[3] - 6], 16);
        return;
    }

    tile.badge(Icon::Mail, l + 12, t + 11, 52, GMAIL_SKY);
    tile.name(count, [l + 76, t + 8, r - 12, t + 42], 24);
    tile.draw
        .left_caption(sub, [l + 76, t + 42, r - 12, b - 8], 12, tile.muted, false);
}

/// 25. GitHub Activity (`GitHubContributions`): today / week / flame streak over green grid.
fn draw_github_activity(tile: &mut Content<'_>, view: &WidgetView, rect: [i32; 4], compact: bool) {
    let [l, t, r, b] = rect;
    if let Some(cal) = view.calendar.as_deref() {
        if compact {
            tile.contributions(cal, [l + 5, t + 14, r - 5, b - 14], 7, 3);
            return;
        }
        let w = r - l;
        let cols = if w >= 240 { 14 } else { 10 };
        let stride = (w - 20) / 3;
        for (i, (label, val)) in ["today", "week", "streak"]
            .into_iter()
            .zip(view.social_summary)
            .enumerate()
        {
            let x = l + 10 + i as i32 * stride;
            let num_x = if i == 2 {
                tile.draw
                    .icon(Icon::Flame, [x, t + 7, x + 13, t + 20], ORANGE);
                x + 15
            } else {
                x
            };
            let txt = super::social_metric(val);
            let end = tile.run(&txt, [num_x, t + 19], 13, tile.ink, true);
            tile.run(label, [end + 3, t + 19], 11, tile.muted, false);
        }
        tile.contributions(cal, [l + 12, t + 28, r - 10, b - 4], cols, 3);
        return;
    }

    draw_social_card(
        tile,
        view,
        rect,
        compact,
        Icon::GitHub,
        [24, 27, 34],
        false,
        "GitHub Activity",
    );
}

/// 26. GitHub / GitHub Notifications: big count + `Unread - handle` on left, circular GitHub emblem top-right.
fn draw_github_unread(tile: &mut Content<'_>, view: &WidgetView, rect: [i32; 4], compact: bool) {
    let [l, t, r, b] = rect;
    if compact {
        let sq = tile.squircle_box(rect);
        let cx = (sq[0] + sq[2]) / 2;
        draw_circle_emblem(
            tile,
            Icon::GitHub,
            cx,
            sq[1] + 22,
            13,
            [20, 23, 30],
            WHITE,
            false,
        );
        let val = if view.value.len() > 7 {
            "—"
        } else {
            view.value.as_str()
        };
        tile.text(val, [sq[0] + 4, sq[1] + 40, sq[2] - 4, sq[3] - 6], 13);
        return;
    }

    let val = if view.value.is_empty() {
        "Connect"
    } else {
        view.value.as_str()
    };
    let sub = if view.detail.is_empty() {
        "Unread GitHub notifications"
    } else {
        view.detail.as_str()
    };
    draw_circle_emblem(
        tile,
        Icon::GitHub,
        r - 28,
        t + 26,
        14,
        [20, 23, 30],
        WHITE,
        false,
    );
    tile.name(
        val,
        [l + 16, t + 10, r - 50, t + 42],
        if val.len() > 8 { 17 } else { 24 },
    );
    tile.draw
        .left_caption(sub, [l + 16, t + 44, r - 14, b - 10], 11, tile.muted, false);
}

/// 27. GitHub Overview: black GitHub square badge + 3 aligned rows (Unread, PRs, Stars).
fn draw_github_overview(tile: &mut Content<'_>, view: &WidgetView, rect: [i32; 4], compact: bool) {
    let [l, t, r, _b] = rect;
    if view.social_summary.iter().any(Option::is_some) {
        if compact {
            let sq = tile.squircle_box(rect);
            for (i, (label, val)) in ["New", "PRs", "Stars"]
                .into_iter()
                .zip(view.social_summary)
                .enumerate()
            {
                let y = sq[1] + 8 + i as i32 * 18;
                tile.draw.left_caption(
                    label,
                    [sq[0] + 6, y, sq[0] + 36, y + 17],
                    9,
                    tile.muted,
                    false,
                );
                tile.right_text(
                    &super::social_metric(val),
                    [sq[0] + 34, y, sq[2] - 6, y + 17],
                    10,
                );
            }
            return;
        }
        tile.badge(Icon::GitHub, l + 12, t + 12, 52, [15, 17, 22]);
        for (i, (label, val)) in ["Unread", "PRs", "Stars"]
            .into_iter()
            .zip(view.social_summary)
            .enumerate()
        {
            let y = t + 8 + i as i32 * 20;
            tile.draw
                .left_caption(label, [l + 76, y, r - 64, y + 19], 12, tile.muted, false);
            tile.right_text(&super::social_metric(val), [r - 66, y, r - 14, y + 19], 13);
        }
        return;
    }
    draw_social_card(
        tile,
        view,
        rect,
        compact,
        Icon::GitHub,
        [15, 17, 22],
        false,
        "GitHub Overview",
    );
}

/// 28. LeetCode Stats: `N solved` + flame streak header over 3×14 orange circular dot heatmap.
fn draw_leetcode(tile: &mut Content<'_>, view: &WidgetView, rect: [i32; 4], compact: bool) {
    let [l, t, r, b] = rect;
    let rows = view
        .usage
        .as_ref()
        .and_then(|res| res.as_ref().ok())
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let solved = rows
        .first()
        .filter(|m| m.value != "No data")
        .map(|m| m.value.as_str())
        .unwrap_or("—");
    let streak = rows.get(1).map(|m| m.value.as_str()).unwrap_or("0");

    if compact {
        let sq = tile.squircle_box(rect);
        let cx = (sq[0] + sq[2]) / 2;
        tile.badge(Icon::LeetCode, cx - 13, sq[1] + 7, 26, ORANGE);
        tile.text(solved, [sq[0] + 4, sq[1] + 37, sq[2] - 4, sq[1] + 56], 14);
        tile.detail("solved", [sq[0] + 4, sq[1] + 54, sq[2] - 4, sq[3] - 4], 9);
        return;
    }

    let end = tile.run(solved, [l + 14, t + 20], 14, tile.ink, true);
    tile.run("solved", [end + 4, t + 20], 11, tile.muted, false);
    let right = r - 14 - crate::theme::text_width("streak", 11, 400);
    let count = right - 4 - crate::theme::text_width(streak, 13, 700);
    tile.run("streak", [right, t + 20], 11, tile.muted, false);
    tile.run(streak, [count, t + 20], 13, tile.ink, true);
    tile.draw
        .icon(Icon::Flame, [count - 16, t + 7, count - 2, t + 21], ORANGE);

    // 3×14 warm amber/orange dot heatmap driven by series (or faint empty track if disconnected).
    let cols = if r - l >= 240 { 14 } else { 10 };
    let grid_rows = 3usize;
    let shades = [
        tile.track,
        [253, 212, 146],
        [252, 186, 86],
        [249, 147, 36],
        [234, 88, 12],
    ];
    let series = view.series.as_deref().unwrap_or(&[]);
    let [gl, gt, gr, gb] = [l + 14, t + 28, r - 14, b - 8];
    let cell_w = (gr - gl) as f32 / cols as f32;
    let cell_h = (gb - gt) as f32 / grid_rows as f32;
    let rad = ((cell_w.min(cell_h) * 0.36).round() as i32).max(2);
    for row in 0..grid_rows {
        for col in 0..cols {
            let idx = row * cols + col;
            let level = series
                .get(idx)
                .map(|&v| (v.clamp(0.0, 4.0).round() as usize).min(4))
                .unwrap_or(0);
            let cx = gl + ((col as f32 + 0.5) * cell_w).round() as i32;
            let cy = gt + ((row as f32 + 0.5) * cell_h).round() as i32;
            tile.draw
                .fill([cx - rad, cy - rad, cx + rad, cy + rad], rad, shades[level]);
        }
    }
}

/// 29–33. Social cards (X, TikTok, YouTube, Instagram gradient, Facebook).
#[allow(clippy::too_many_arguments)]
fn draw_social_card(
    tile: &mut Content<'_>,
    view: &WidgetView,
    rect: [i32; 4],
    compact: bool,
    icon: Icon,
    badge_bg: Color,
    instagram_grad: bool,
    fallback_sub: &str,
) {
    let [l, t, r, b] = rect;
    let (val, sub) = if !view.value.is_empty() {
        (
            view.value.as_str(),
            if view.detail.is_empty() {
                fallback_sub
            } else {
                view.detail.as_str()
            },
        )
    } else if let Some(row) = first_row(view) {
        (row.value.as_str(), row.detail.as_str())
    } else {
        ("Connect", fallback_sub)
    };

    if compact {
        let sq = tile.squircle_box(rect);
        let cx = (sq[0] + sq[2]) / 2;
        if instagram_grad {
            draw_instagram_badge(tile, cx - 14, sq[1] + 7, 28);
        } else {
            tile.badge(icon, cx - 14, sq[1] + 7, 28, badge_bg);
        }
        let short = if val.len() > 7 { "—" } else { val };
        tile.text(short, [sq[0] + 4, sq[1] + 39, sq[2] - 4, sq[3] - 6], 13);
        return;
    }

    if instagram_grad {
        draw_instagram_badge(tile, l + 12, t + 11, 52);
    } else {
        tile.badge(icon, l + 12, t + 11, 52, badge_bg);
    }
    tile.name(
        val,
        [l + 76, t + 9, r - 12, t + 42],
        if val.len() > 8 { 17 } else { 23 },
    );
    tile.draw
        .left_caption(sub, [l + 76, t + 43, r - 12, b - 10], 12, tile.muted, false);
}

fn draw_instagram_badge(tile: &mut Content<'_>, x: i32, y: i32, size: i32) {
    let rad = size / 4;
    tile.draw
        .fill([x, y, x + size, y + size], rad, [221, 42, 123]);
    let third = size / 3;
    tile.draw
        .fill([x, y, x + size, y + third + 2], rad, [129, 52, 175]);
    tile.draw.fill(
        [x, y + size - third - 2, x + size, y + size],
        rad,
        [245, 133, 41],
    );
    tile.draw.fill(
        [x, y + third - 1, x + size, y + size - third + 1],
        0,
        [221, 42, 123],
    );
    let inset = (size * 20 / 100).max(2);
    tile.draw.icon(
        Icon::Instagram,
        [x + inset, y + inset, x + size - inset, y + size - inset],
        WHITE,
    );
}
