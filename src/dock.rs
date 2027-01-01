use crate::glass::{self, Material, Snapshot};
use crate::icons::Icon;
use crate::settings::DockEdge;
use crate::widget_icons::{self, Icon as WidgetIcon};
use crate::widget_tiles::{self, TileCanvas};
use crate::widgets::{Widget, WidgetView};
use std::time::Instant;
use windows::Win32::Foundation::{COLORREF, HWND, POINT, RECT, SIZE};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::Result;

pub const MAX_APPS: usize = 30;
pub const APP_SLOT_WIDTH: f32 = 53.0;
const LEFT: f32 = 11.0;
const BRAND_WIDTH: f32 = 48.0;
const BRAND_GAP: f32 = 7.0;
const BRAND_RESERVE: f32 = BRAND_WIDTH + BRAND_GAP;
const HEIGHT: f32 = 72.0;
const BOTTOM_MARGIN: f32 = 15.0;
const WIDGET_CARD_HEIGHT: f32 = 54.0;
/// How much an icon grows right under the pointer, and how far that reaches
/// in app slots to either side.
const MAGNIFY: f32 = 12.0;
const REACH: f32 = 2.3 * APP_SLOT_WIDTH;
/// How far the neighbours of a grown icon move out of its way.
const SWAY: f32 = 5.0;
/// Seconds for solid to pour in when a window slides under the dock, and for
/// clear glass to flow back over it once the window has gone.
const FILL_SECONDS: f32 = 1.2;
const CLEAR_SECONDS: f32 = 2.4;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Item {
    Brand,
    Pin(usize),
    Search,
    Battery,
    Hidden,
    Date,
    Weather,
}

#[derive(Clone, Copy)]
pub enum ResizeEdge {
    Top,
    Left,
    Right,
}

const STATUS_WIDTH: f32 = 168.0;
/// The same items stacked, in a dock that stands upright.
const STATUS_HEIGHT: f32 = 128.0;
const BATTERY_WIDTH: f32 = 51.0;
#[derive(Clone, Copy)]
pub struct Layout {
    pub origin: POINT,
    pub width: i32,
    pub height: i32,
    pub scale: f32,
    pub dpi_scale: f32,
    /// The side of the screen the dock stands on.
    pub edge: DockEdge,
    pub display_left: i32,
    pub display_width: i32,
    count: usize,
    slot_centers: [f32; MAX_APPS + 1],
    slot_widths: [f32; MAX_APPS + 1],
    battery: bool,
    boundaries: [usize; 3],
}

impl Layout {
    pub fn new(
        area: RECT,
        dpi: u32,
        size: u8,
        width_percent: Option<f32>,
        pin_widths: &[f32],
        [pinned, recent]: [usize; 2],
        battery: bool,
    ) -> Self {
        Self::row(
            area,
            dpi,
            size,
            width_percent,
            pin_widths,
            [pinned, recent],
            battery,
            STATUS_WIDTH,
        )
    }

    /// The dock on any side of `area`. An upright one is a row turned on its
    /// side, with every widget in its smallest form.
    #[allow(clippy::too_many_arguments)]
    pub fn on(
        edge: DockEdge,
        area: RECT,
        dpi: u32,
        size: u8,
        width_percent: Option<f32>,
        pin_widths: &[f32],
        counts: [usize; 2],
        battery: bool,
    ) -> Self {
        if !edge.upright() {
            let mut layout = Self::new(area, dpi, size, width_percent, pin_widths, counts, battery);
            if edge == DockEdge::Top {
                layout.edge = edge;
                layout.origin.y = area.top + (BOTTOM_MARGIN * layout.scale).round() as i32;
            }
            return layout;
        }
        let turned = RECT {
            left: area.top,
            top: area.left,
            right: area.bottom,
            bottom: area.right,
        };
        let squares = vec![APP_SLOT_WIDTH; pin_widths.len()];
        let mut layout = Self::row(
            turned,
            dpi,
            size,
            width_percent,
            &squares,
            counts,
            battery,
            STATUS_HEIGHT,
        );
        layout.edge = edge;
        std::mem::swap(&mut layout.width, &mut layout.height);
        let margin = (BOTTOM_MARGIN * 0.5 * layout.scale).round() as i32;
        layout.origin = POINT {
            x: if edge == DockEdge::Left {
                area.left + margin
            } else {
                area.right - layout.width - margin
            },
            y: area.top + (area.bottom - area.top - layout.height) / 2,
        };
        layout
    }

    #[allow(clippy::too_many_arguments)]
    fn row(
        area: RECT,
        dpi: u32,
        size: u8,
        width_percent: Option<f32>,
        pin_widths: &[f32],
        [pinned, recent]: [usize; 2],
        battery: bool,
        status: f32,
    ) -> Self {
        let dpi_scale = dpi as f32 / 96.0;
        let scale = dpi_scale * f32::from(size) / 100.0;
        let display_width = area.right - area.left;
        let screen_dip = display_width as f32 / scale;
        let status_width = status + if battery { BATTERY_WIDTH } else { 0.0 };
        let count = pin_widths.len();
        let boundaries = [pinned, count.saturating_sub(recent), count];
        let gaps = boundaries
            .iter()
            .enumerate()
            .filter(|&(i, &start)| start > 0 && (i == 0 || boundaries[i - 1] != start))
            .count();
        let fixed = 2.0 * LEFT + BRAND_RESERVE + 7.0 * gaps as f32 + status_width;
        let available = (screen_dip - fixed).max(2.0);
        let base_total = APP_SLOT_WIDTH * (count + 1) as f32;
        let base_width = APP_SLOT_WIDTH * (available / base_total).min(1.0);
        let extra_total: f32 = pin_widths.iter().map(|width| width - APP_SLOT_WIDTH).sum();
        let expansion = if extra_total > 0.0 {
            ((available - base_total) / extra_total).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let content = fixed + base_width * (count + 1) as f32 + extra_total * expansion;
        let width_dip = content
            .max(screen_dip * width_percent.unwrap_or(0.0) / 100.0)
            .min(screen_dip);
        let middle_width = content - 2.0 * LEFT - BRAND_RESERVE - status_width;
        let middle_min_x = LEFT + BRAND_RESERVE;
        let middle_max_x = (width_dip - LEFT - status_width - middle_width).max(middle_min_x);
        let mut x = ((width_dip - middle_width) * 0.5).clamp(middle_min_x, middle_max_x);
        let mut slot_centers = [0.0; MAX_APPS + 1];
        let mut slot_widths = [0.0; MAX_APPS + 1];
        for index in 0..count + 1 {
            if index > 0 && boundaries.contains(&index) {
                x += 7.0;
            }
            let requested = pin_widths.get(index).copied().unwrap_or(APP_SLOT_WIDTH);
            let width = base_width + (requested - APP_SLOT_WIDTH) * expansion;
            slot_centers[index] = x + width * 0.5;
            slot_widths[index] = width;
            x += width;
        }
        let width = ((width_dip * scale).ceil() as i32).min(display_width);
        let height = (HEIGHT * scale).ceil() as i32;
        let origin = POINT {
            x: area.left + (area.right - area.left - width) / 2,
            y: area.bottom - height - (BOTTOM_MARGIN * scale).round() as i32,
        };
        Self {
            origin,
            width,
            height,
            scale,
            dpi_scale,
            edge: DockEdge::Bottom,
            display_left: area.left,
            display_width,
            count,
            slot_centers,
            slot_widths,
            battery,
            boundaries,
        }
    }

    pub fn upright(self) -> bool {
        self.edge.upright()
    }

    /// The dock's length along its edge, in dock units.
    pub fn length(self) -> f32 {
        let pixels = if self.upright() {
            self.height
        } else {
            self.width
        };
        pixels as f32 / self.scale
    }

    /// A point of the window as (along the dock, across it), in dock units.
    pub fn split(self, point: POINT) -> [f32; 2] {
        let [x, y] = [point.x, point.y].map(|v| v as f32 / self.scale);
        if self.upright() { [y, x] } else { [x, y] }
    }

    /// The window point of a place along and across the dock.
    fn join(self, along: f32, across: f32) -> [f32; 2] {
        if self.upright() {
            [across, along]
        } else {
            [along, across]
        }
    }

    /// The box covering a stretch along the dock and across it.
    fn span_box(self, [a, b]: [f32; 2], [c, d]: [f32; 2]) -> [f32; 4] {
        let [left, top] = self.join(a, c);
        let [right, bottom] = self.join(b, d);
        [left, top, right, bottom]
    }

    /// The line down the middle of the icons. An upright dock leaves room for
    /// the running marks on the side of the screen's edge.
    fn cross(self) -> f32 {
        match self.edge {
            DockEdge::Left => 38.0,
            DockEdge::Right => 34.0,
            _ => 32.0,
        }
    }

    /// The sideways middle of an item within the window.
    pub fn x_of(self, item: Item) -> f32 {
        if self.upright() {
            self.cross()
        } else {
            self.center(item)
        }
    }

    /// Where on the screen a place along the dock is.
    pub fn screen_at(self, along: f32) -> i32 {
        let origin = if self.upright() {
            self.origin.y
        } else {
            self.origin.x
        };
        origin + (along * self.scale).round() as i32
    }

    /// The top left corner for a popup belonging to the item at `along`: clear
    /// of the dock, on the side away from the screen's edge.
    pub fn popup_at(self, along: f32, [width, height]: [i32; 2], gap: i32) -> POINT {
        let at = self.screen_at(along);
        let (x, y) = match self.edge {
            DockEdge::Bottom => (at - width / 2, self.origin.y - height - gap),
            DockEdge::Top => (at - width / 2, self.origin.y + self.height + gap),
            DockEdge::Left => (self.origin.x + self.width + gap, at - height / 2),
            DockEdge::Right => (self.origin.x - width - gap, at - height / 2),
        };
        POINT { x, y }
    }

    /// For windows that centre on a point, keep their bottom edge and are
    /// pushed back into the work area: that point, that bottom and the area. The
    /// area is cut back to clear the dock, which is what holds them beside it.
    pub fn popup_bounds(self, along: f32, mut work: RECT, gap: i32) -> (i32, i32, RECT) {
        let at = self.screen_at(along);
        // Beside an upright dock the window hangs about level with its item.
        let level = at + (240.0 * self.scale).round() as i32;
        match self.edge {
            DockEdge::Bottom => (at, self.origin.y - gap, work),
            DockEdge::Top => {
                work.top = (self.origin.y + self.height + gap).min(work.bottom - 1);
                (at, work.top, work)
            }
            DockEdge::Left => {
                work.left = (self.origin.x + self.width + gap).min(work.right - 1);
                (work.left, level, work)
            }
            DockEdge::Right => {
                work.right = (self.origin.x - gap).max(work.left + 1);
                (work.right, level, work)
            }
        }
    }

    /// The dock's window stretched away from the screen's edge by `reach`.
    pub fn reach_rect(self, reach: i32) -> RECT {
        let mut rect = RECT {
            left: self.origin.x,
            top: self.origin.y,
            right: self.origin.x + self.width,
            bottom: self.origin.y + self.height,
        };
        match self.edge {
            DockEdge::Bottom => rect.top -= reach,
            DockEdge::Top => rect.bottom += reach,
            DockEdge::Left => rect.right += reach,
            DockEdge::Right => rect.left -= reach,
        }
        rect
    }

    /// The window area of an item, for its tooltip.
    pub fn item_rect(self, item: Item) -> RECT {
        let px = |value: f32| (value * self.scale).round() as i32;
        let (center, half) = (self.center(item), self.item_half_width(item));
        let [left, top, right, bottom] = self.span_box([center - half, center + half], [0.0, 72.0]);
        RECT {
            left: px(left),
            top: px(top),
            right: px(right).min(self.width),
            bottom: px(bottom).min(self.height),
        }
    }

    pub fn resize_edge(self, point: POINT) -> Option<ResizeEdge> {
        let [along, across] = self.split(point);
        let length = self.length();
        // The grip for thickness is on the side away from the screen's edge.
        let grip = match self.edge {
            DockEdge::Bottom | DockEdge::Right => 1.0..=10.0,
            DockEdge::Top | DockEdge::Left => 60.0..=69.0,
        };
        if grip.contains(&across) && (along - length * 0.5).abs() <= 22.0 {
            Some(ResizeEdge::Top)
        } else if (20.0..=49.0).contains(&across) && (1.0..=10.0).contains(&along) {
            Some(ResizeEdge::Left)
        } else if (20.0..=49.0).contains(&across) && (1.0..=10.0).contains(&(length - along)) {
            Some(ResizeEdge::Right)
        } else {
            None
        }
    }

    pub fn drop_insertion(self, point: POINT, pinned: usize) -> Option<usize> {
        if point.x < 0 || point.x >= self.width || point.y < 0 || point.y >= self.height {
            return None;
        }
        let [x, _] = self.split(point);
        Some(
            (0..pinned)
                .find(|&i| x <= self.center(Item::Pin(i)))
                .unwrap_or(pinned),
        )
    }

    pub fn center(self, item: Item) -> f32 {
        let index = match item {
            Item::Brand => return LEFT + BRAND_WIDTH * 0.5,
            Item::Pin(index) => index,
            Item::Search => self.count,
            Item::Battery => return self.status_start() - 25.0,
            Item::Hidden => return self.status_start() + if self.upright() { 18.0 } else { 19.0 },
            Item::Date => return self.status_start() + if self.upright() { 60.0 } else { 73.0 },
            Item::Weather => {
                return self.status_start() + if self.upright() { 106.0 } else { 137.0 };
            }
        };
        self.slot_centers[index]
    }

    fn status_start(self) -> f32 {
        let status = if self.upright() {
            STATUS_HEIGHT
        } else {
            STATUS_WIDTH
        };
        self.length() - LEFT - status
    }

    pub fn item_half_width(self, item: Item) -> f32 {
        match item {
            Item::Brand => BRAND_WIDTH * 0.48,
            Item::Battery => 23.0,
            Item::Hidden => 16.0,
            Item::Date | Item::Weather if self.upright() => 22.0,
            Item::Date => 35.0,
            Item::Weather => 27.0,
            Item::Pin(index) => self.slot_widths[index] * 0.48,
            Item::Search => self.slot_widths[self.count] * 0.48,
        }
    }

    pub fn slot_width(&self, index: usize) -> f32 {
        self.slot_widths[index]
    }

    pub fn has_same_slots(self, other: Self) -> bool {
        self.slot_widths == other.slot_widths && self.slot_centers == other.slot_centers
    }

    pub fn search_anchor(self) -> POINT {
        POINT {
            x: self.origin.x + (self.center(Item::Search) * self.scale).round() as i32,
            y: self.origin.y + (33.0 * self.scale).round() as i32,
        }
    }

    pub fn pin_insertion(self, point: POINT, pinned: usize) -> Option<usize> {
        let [x, y] = self.split(point);
        let end = if pinned > 0 {
            self.marker_x(pinned) + 4.0
        } else {
            self.center(Item::Search) + self.slot_widths[self.count] * 0.5
        };
        if !(0.0..=end).contains(&x) || !(1.0..=68.0).contains(&y) {
            return None;
        }
        Some(
            (0..pinned)
                .find(|&i| x <= self.center(Item::Pin(i)))
                .unwrap_or(pinned),
        )
    }

    /// The place a pointer is squarely over, away from the edges where a drop
    /// goes in between instead.
    pub fn stack_place(self, point: POINT, pinned: usize) -> Option<usize> {
        let [x, y] = self.split(point);
        if !(1.0..=68.0).contains(&y) {
            return None;
        }
        (0..pinned.min(self.count))
            .find(|&i| (x - self.slot_centers[i]).abs() < self.slot_widths[i] * 0.3)
    }

    fn marker_x(self, insertion: usize) -> f32 {
        if insertion == 0 {
            self.slot_centers[0] - self.slot_widths[0] * 0.5
        } else {
            self.slot_centers[insertion - 1] + self.slot_widths[insertion - 1] * 0.5
        }
    }

    pub fn dragged_outside(self, point: POINT) -> bool {
        let margin = (18.0 * self.scale).round() as i32;
        point.y < -margin
            || point.y > self.height + margin
            || point.x < -margin
            || point.x > self.width + margin
    }

    pub fn items(self) -> impl Iterator<Item = Item> {
        [Item::Brand]
            .into_iter()
            .chain((0..self.count).map(Item::Pin))
            .chain([Item::Search])
            .chain(self.battery.then_some(Item::Battery))
            .chain([Item::Hidden, Item::Date, Item::Weather])
    }

    pub fn hit(self, point: POINT, visual: &Visual) -> Option<Item> {
        let [x, y] = self.split(point);
        // Against where items rest, never where the animation has them: an icon
        // that moved away from the pointer would drop its own hover and flicker.
        self.items().find(|item| {
            let center = self.center(*item) + visual.offset(*item);
            let half = match *item {
                Item::Pin(index) => self.slot_widths[index] * 0.5,
                Item::Search => self.slot_widths[self.count] * 0.5,
                _ => self.item_half_width(*item),
            };
            (x - center).abs() <= half && (4.0..=68.0).contains(&y)
        })
    }

    fn badge_center(self, index: usize) -> [f32; 2] {
        let center = self.center(Item::Pin(index));
        if self.upright() {
            [self.cross() + 18.0, center - 16.0]
        } else {
            [
                center + (self.slot_widths[index] * 0.5 - 8.0).max(0.0),
                12.0,
            ]
        }
    }

    pub fn remove_at(self, point: POINT) -> Option<usize> {
        let x = point.x as f32 / self.scale;
        let y = point.y as f32 / self.scale;
        (0..self.count).find(|&index| {
            let [cx, cy] = self.badge_center(index);
            (x - cx).hypot(y - cy) <= 10.0
        })
    }

    pub fn hash_into(&self, hasher: &mut impl std::hash::Hasher) {
        use std::hash::Hash;
        self.edge.hash(hasher);
        self.origin.x.hash(hasher);
        self.origin.y.hash(hasher);
        self.width.hash(hasher);
        self.height.hash(hasher);
        self.scale.to_bits().hash(hasher);
        self.dpi_scale.to_bits().hash(hasher);
        self.display_left.hash(hasher);
        self.display_width.hash(hasher);
        self.count.hash(hasher);
        self.battery.hash(hasher);
        self.boundaries.hash(hasher);
        for index in 0..=self.count {
            self.slot_centers[index].to_bits().hash(hasher);
            self.slot_widths[index].to_bits().hash(hasher);
        }
    }
}

pub struct Visual {
    /// Badges and progress, one for each pin that has any.
    pub marks: Vec<crate::badges::Mark>,
    /// For each pin, how many widgets share its place and which one shows.
    pub stacks: Vec<(u8, u8)>,
    /// A widget turning over: its pin, and its height from 1 down to 0.
    pub turning: Vec<(usize, u8)>,
    /// The place a dragged widget would join if let go now.
    pub onto: Option<usize>,
    pub hover: Option<Item>,
    pub pressed: Option<Item>,
    pub focus: Option<Item>,
    pub insertion: Option<usize>,
    /// Where the pointer is along the dock, in dock units.
    pub pointer: Option<f32>,
    /// A window is behind the dock, so nothing may show through it.
    covered: bool,
    /// How much of the dock has turned solid for that, from 0 to 1.
    flood: f32,
    /// Where the magnification is centred, and how far it has grown in.
    lens_x: f32,
    strength: f32,
    current: [f32; MAX_APPS + 6],
    offset: [f32; MAX_APPS],
    /// How fast each of those is moving, for the springs.
    speed: [f32; MAX_APPS + 6],
    drift: [f32; MAX_APPS],
    swell: f32,
    previous: Option<Instant>,
}

impl Default for Visual {
    fn default() -> Self {
        Self {
            marks: Vec::new(),
            stacks: Vec::new(),
            turning: Vec::new(),
            onto: None,
            hover: None,
            pressed: None,
            focus: None,
            insertion: None,
            pointer: None,
            covered: false,
            flood: 0.0,
            lens_x: 0.0,
            strength: 0.0,
            current: [0.0; MAX_APPS + 6],
            offset: [0.0; MAX_APPS],
            speed: [0.0; MAX_APPS + 6],
            drift: [0.0; MAX_APPS],
            swell: 0.0,
            previous: None,
        }
    }
}

impl Visual {
    fn slot(item: Item) -> usize {
        match item {
            Item::Pin(index) => index,
            Item::Search => MAX_APPS,
            Item::Battery => MAX_APPS + 1,
            Item::Hidden => MAX_APPS + 2,
            Item::Date => MAX_APPS + 3,
            Item::Weather => MAX_APPS + 4,
            Item::Brand => MAX_APPS + 5,
        }
    }

    fn lift(&self, item: Item) -> f32 {
        self.current[Self::slot(item)]
    }

    /// Says whether a window is behind the dock, and whether it changed. The
    /// glass then flows towards solid or back, unless `at_once`.
    pub fn set_covered(&mut self, covered: bool, at_once: bool) -> bool {
        if at_once {
            self.flood = f32::from(covered);
        }
        std::mem::replace(&mut self.covered, covered) != covered
    }

    /// From 0 to 1 by how near an item rests to the pointer. It depends only
    /// on the pointer, so it flows from icon to icon with no steps.
    fn magnify(&self, layout: Layout, item: Item) -> f32 {
        let away = (layout.center(item) - self.lens_x) / REACH;
        if away.abs() >= 1.0 {
            return 0.0;
        }
        self.strength * 0.5 * (1.0 + (std::f32::consts::PI * away).cos())
    }

    /// The sideways step that opens room around the magnified icon.
    fn sway(&self, layout: Layout, item: Item) -> f32 {
        let away = (layout.center(item) - self.lens_x) / REACH;
        if away.abs() >= 1.0 || !matches!(item, Item::Pin(_) | Item::Search) {
            return 0.0;
        }
        self.strength * SWAY * (std::f32::consts::PI * away).sin()
    }

    fn offset(&self, item: Item) -> f32 {
        match item {
            Item::Pin(index) => self.offset[index],
            _ => 0.0,
        }
    }

    pub fn reordered(&mut self, layout: Layout, from: usize, to: usize) {
        self.offset.fill(0.0);
        self.drift.fill(0.0);
        let width = layout.slot_widths[from];
        let adjustment = (layout.slot_widths[to] - width) * 0.5;
        let destination =
            layout.slot_centers[to] + if from < to { adjustment } else { -adjustment };
        self.offset[to] = layout.slot_centers[from] - destination;
        if from < to {
            self.offset[from..to].fill(width);
        } else if from > to {
            self.offset[to + 1..=from].fill(-width);
        }
    }

    pub fn tick(&mut self, now: Instant, reduced: bool, layout: Layout) -> bool {
        let elapsed = self
            .previous
            .replace(now)
            .map_or(0.016, |last| now.duration_since(last).as_secs_f32());
        let mut moving = false;
        let wanted = f32::from(self.covered);
        if reduced {
            self.flood = wanted;
        } else if self.flood != wanted {
            // A stalled frame must not swallow the whole flow.
            let elapsed = elapsed.min(0.05);
            self.flood = if self.covered {
                (self.flood + elapsed / FILL_SECONDS).min(1.0)
            } else {
                (self.flood - elapsed / CLEAR_SECONDS).max(0.0)
            };
            moving = true;
        }
        let aim = self
            .pointer
            .or_else(|| self.focus.map(|item| layout.center(item)));
        if let Some(x) = aim {
            // Arriving from outside grows in place; after that the lens trails
            // the pointer by a hair, which hides the steps between its reports.
            if self.strength < 0.02 || reduced || (x - self.lens_x).abs() < 0.3 {
                self.lens_x = x;
            } else {
                self.lens_x += (x - self.lens_x) * (1.0 - (-elapsed * 40.0).exp());
                moving = true;
            }
        }
        let grown = f32::from(aim.is_some());
        if reduced {
            (self.strength, self.swell) = (grown, 0.0);
        } else {
            moving |= crate::motion::SPATIAL.step(
                &mut self.strength,
                &mut self.swell,
                grown,
                elapsed,
                0.004,
            );
        }
        for (index, value) in self.current.iter_mut().enumerate() {
            let target = f32::from(
                self.hover
                    .or(self.focus)
                    .is_some_and(|item| Self::slot(item) == index),
            );
            let speed = &mut self.speed[index];
            if reduced {
                (*value, *speed) = (target, 0.0);
            } else {
                moving |= crate::motion::FAST.step(value, speed, target, elapsed, 0.014);
                // The bounce may pass the top, never below resting.
                if *value < 0.0 {
                    (*value, *speed) = (0.0, 0.0);
                }
            }
        }
        for (offset, drift) in self.offset.iter_mut().zip(&mut self.drift) {
            if reduced {
                (*offset, *drift) = (0.0, 0.0);
            } else {
                moving |= crate::motion::SPATIAL.step(offset, drift, 0.0, elapsed, 0.2);
            }
        }
        if !moving {
            self.previous = None;
        }
        moving
    }

    pub fn hash_into(&self, hasher: &mut impl std::hash::Hasher) {
        std::hash::Hash::hash(&self.marks, hasher);
        std::hash::Hash::hash(&self.stacks, hasher);
        std::hash::Hash::hash(&self.turning, hasher);
        std::hash::Hash::hash(&self.onto, hasher);
        use std::hash::Hash;
        self.hover.hash(hasher);
        self.pressed.hash(hasher);
        self.focus.hash(hasher);
        self.insertion.hash(hasher);
        self.flood.to_bits().hash(hasher);
        self.lens_x.to_bits().hash(hasher);
        self.strength.to_bits().hash(hasher);
        for value in self.current {
            value.to_bits().hash(hasher);
        }
        for value in self.offset {
            value.to_bits().hash(hasher);
        }
    }
}

/// Top and bottom of the cards on the dock, as tall as its widgets.
fn card_span(icon_size: u8) -> [f32; 2] {
    let height = (f32::from(icon_size) + 20.0).clamp(43.0, WIDGET_CARD_HEIGHT);
    [32.0 - height * 0.5, 32.0 + height * 0.5]
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Indicator {
    #[default]
    Hidden,
    Running,
    Active,
}

pub struct Renderer {
    dib: Option<Dib>,
    text: Option<Dib>,
    glass: Option<GlassLayers>,
}

/// The dock's glass, shaded once and copied into every frame until something it
/// is made from changes: shading it afresh is most of the cost of a redraw.
struct GlassLayers {
    key: GlassKey,
    clear: Vec<u32>,
    /// As it is with a window behind it. Held only while that shows.
    solid: Option<Vec<u32>>,
}

#[derive(PartialEq)]
struct GlassKey {
    size: [i32; 2],
    scale: u32,
    material: Material,
    theme: u64,
    backdrop: Option<u64>,
}

pub struct Frame<'a> {
    pub layout: Layout,
    pub material: Material,
    pub backdrop: Option<&'a Snapshot>,
    /// Changes when the pixels of `backdrop` do.
    pub backdrop_revision: u64,
    pub visual: &'a Visual,
    pub items: &'a [EntryFrame<'a>],
    pub icon_size: u8,
    pub panel_open: bool,
    pub editing: bool,
    pub status: crate::status::Reading<'a>,
}

pub struct EntryFrame<'a> {
    pub icon: Option<&'a Icon>,
    pub indicator: Indicator,
    pub widget: Option<WidgetView>,
}

impl GlassLayers {
    fn shaded(
        layout: Layout,
        text: &mut Option<Dib>,
        bounds: [f32; 4],
        paint: impl Fn([f32; 2]) -> (Rgb, u8, f32),
    ) -> Vec<u32> {
        let mut pixels = vec![0; (layout.width * layout.height) as usize];
        Canvas {
            pixels: &mut pixels,
            layout,
            text,
            weight: 600,
        }
        .shape(bounds, paint);
        pixels
    }
}

/// Lays the dock's glass on an empty canvas. Where a window is behind the dock
/// there is no blurred picture of it, so the glass closes up: solid pours across
/// like water, and clear glass flows back the same way.
fn lay_glass(
    cache: &mut Option<GlassLayers>,
    canvas: &mut Canvas<'_>,
    frame: &Frame<'_>,
    bounds: [f32; 4],
) {
    const RADIUS: f32 = 15.0;
    let layout = canvas.layout;
    let material = frame.material;
    let key = GlassKey {
        size: [layout.width, layout.height],
        scale: layout.scale.to_bits(),
        material,
        theme: crate::theme::revision(),
        backdrop: frame.backdrop.map(|_| frame.backdrop_revision),
    };
    if cache.as_ref().is_none_or(|layers| layers.key != key) {
        let clear = GlassLayers::shaded(layout, canvas.text, bounds, |p| {
            material.shade(frame.backdrop, p, bounds, RADIUS)
        });
        // Solid takes no colour from the backdrop, so it outlives a change of it.
        let solid = cache.take().and_then(|old| {
            let same = old.key.size == key.size
                && old.key.scale == key.scale
                && old.key.material == key.material
                && old.key.theme == key.theme;
            old.solid.filter(|_| same)
        });
        *cache = Some(GlassLayers { key, clear, solid });
    }
    let Some(layers) = cache.as_mut() else {
        return;
    };
    let flood = frame.visual.flood;
    if flood <= 0.0 {
        layers.solid = None;
        canvas.pixels.copy_from_slice(&layers.clear);
        return;
    }
    let solid = layers.solid.get_or_insert_with(|| {
        GlassLayers::shaded(layout, canvas.text, bounds, |p| {
            let (color, alpha, d) = material.shade(None, p, bounds, RADIUS);
            (color, if alpha > 0 { 255 } else { 0 }, d)
        })
    });
    if flood >= 1.0 {
        canvas.pixels.copy_from_slice(solid);
        return;
    }
    let glint = glass::liquid() && !material.contrast;
    let width = layout.width as usize;
    for (at, pixel) in canvas.pixels.iter_mut().enumerate() {
        let (clear, solid) = (layers.clear[at], solid[at]);
        if solid == 0 {
            continue;
        }
        let point = [
            ((at % width) as f32 + 0.5) / layout.scale,
            ((at / width) as f32 + 0.5) / layout.scale,
        ];
        let (amount, crest) = wave_front(flood, point, bounds);
        *pixel = between(clear, solid, amount);
        if glint && crest > 0.0 {
            *pixel = over(*pixel, [255; 3], (110.0 * crest) as u32);
        }
    }
}

/// Part way from one premultiplied pixel to another.
fn between(from: u32, to: u32, amount: f32) -> u32 {
    let amount = (amount * 256.0) as u32;
    let mut value = 0;
    for shift in [0, 8, 16, 24] {
        let [a, b] = [from, to].map(|pixel| pixel >> shift & 255);
        value |= (a * (256 - amount) + b * amount) >> 8 << shift;
    }
    value
}

/// Where the flow has reached at a point: how solid it is there, and how much
/// light the crest of the wave throws on it.
fn wave_front(flood: f32, [x, y]: [f32; 2], bounds: [f32; 4]) -> (f32, f32) {
    const SOFT: f32 = 70.0;
    const MARGIN: f32 = SOFT + 30.0;
    // Gathers speed and settles, as a pour does.
    let eased = flood * flood * (3.0 - 2.0 * flood);
    let width = bounds[2] - bounds[0];
    let ripple = 16.0 * (y * 0.085 + flood * 11.0).sin() + 7.0 * (y * 0.19 - flood * 19.0).sin();
    let front = bounds[0] - MARGIN + (width + MARGIN * 2.0) * (1.0 - eased) + ripple;
    let past = x - front;
    let t = (past / SOFT + 0.5).clamp(0.0, 1.0);
    let crest = (1.0 - past.abs() / 30.0).max(0.0).powi(2);
    // No light left standing when the flow is at either end.
    let strength = (eased.min(1.0 - eased) * 8.0).min(1.0);
    (t * t * (3.0 - 2.0 * t), crest * strength)
}

impl Renderer {
    pub fn new() -> Self {
        Self {
            dib: None,
            text: None,
            glass: None,
        }
    }

    /// Release retained dock back-buffers when the dock has stayed hidden.
    pub fn release_buffers(&mut self) -> bool {
        let had = self.dib.is_some() || self.text.is_some();
        self.dib = None;
        self.text = None;
        self.glass = None;
        had
    }

    pub fn draw(&mut self, hwnd: HWND, frame: Frame<'_>) -> Result<()> {
        let layout = frame.layout;
        if self
            .dib
            .as_ref()
            .is_none_or(|dib| dib.width != layout.width || dib.height != layout.height)
        {
            self.dib = Some(Dib::new(layout.width, layout.height)?);
        }
        let dib = self.dib.as_mut().expect("dock surface allocated");
        let mut canvas = Canvas {
            pixels: dib.pixels(),
            layout,
            text: &mut self.text,
            weight: 600,
        };
        canvas.pixels.fill(0);
        let length = layout.length();
        let bounds = layout.span_box([1.0, length - 1.0], [1.0, 69.0]);
        lay_glass(&mut self.glass, &mut canvas, &frame, bounds);
        let date = layout.center(Item::Date);
        let weather = layout.center(Item::Weather);
        let [top, bottom] = card_span(frame.icon_size);
        let cross = layout.cross();
        let skin = crate::theme::skin();
        // Lines across the dock, at a place along it.
        let across = if layout.upright() {
            cross - 17.0..cross + 17.0
        } else {
            18.0..52.0
        };
        let divider = |canvas: &mut Canvas<'_>, at: f32, opacity| {
            let line = layout.span_box([at - 0.45, at + 0.45], [across.start, across.end]);
            canvas.round(line, 0.45, skin.line, opacity);
        };
        if layout.upright() {
            canvas.card(
                [cross - 29.0, date - 22.0, cross + 29.0, weather + 22.0],
                frame.material.contrast,
            );
            let seam = date + 22.0;
            canvas.round(
                [cross - 13.0, seam, cross + 13.0, seam + 0.6],
                0.3,
                skin.line,
                68,
            );
        } else {
            canvas.card(
                [date - 35.0, top, weather + 27.0, bottom],
                frame.material.contrast,
            );
            let seam = date + 36.5;
            canvas.round([seam, 21.0, seam + 0.6, 47.0], 0.3, skin.line, 68);
        }
        divider(&mut canvas, LEFT + BRAND_WIDTH + 3.5, 108);
        let mut previous = 0;
        for boundary in layout.boundaries {
            if boundary <= previous {
                continue;
            }
            let x = layout.marker_x(boundary) + 3.5;
            let opacity = if boundary == layout.count { 108 } else { 58 };
            divider(&mut canvas, x, opacity);
            previous = boundary;
        }

        let raised = frame
            .visual
            .pressed
            .or(frame.visual.hover)
            .or(frame.visual.focus);
        for item in layout.items().filter(|item| Some(*item) != raised).chain(
            raised.filter(|item| !matches!(item, Item::Pin(index) if *index >= layout.count)),
        ) {
            canvas.item(item, &frame);
        }
        if let Some(insertion) = frame.visual.insertion {
            let x = layout.marker_x(insertion);
            let reach = if layout.upright() {
                [cross - 23.0, cross + 23.0]
            } else {
                [11.0, 57.0]
            };
            canvas.round(
                layout.span_box([x - 1.2, x + 1.2], reach),
                1.2,
                skin.accent,
                245,
            );
        }
        if let Some(place) = frame.visual.onto.filter(|&place| place < layout.count) {
            let middle = layout.center(Item::Pin(place));
            let half = layout.slot_widths[place] * 0.5 - 2.0;
            let bounds = layout.span_box([middle - half, middle + half], [9.0, 59.0]);
            canvas.shape(bounds, |p| {
                let d = glass::distance(p, bounds, CARD_RADIUS + 2.0);
                let ring = (1.0 - (d + 1.0).abs()).clamp(0.0, 1.0);
                (skin.accent, (45.0 + 210.0 * ring) as u8, d)
            });
        }
        // The thickness grip is on the side away from the screen's edge.
        let (at, ends) = match layout.edge {
            DockEdge::Bottom => (4.5, [25.0, 44.0]),
            DockEdge::Top => (62.5, [25.0, 44.0]),
            DockEdge::Left => (64.5, [cross - 10.0, cross + 10.0]),
            DockEdge::Right => (3.0, [cross - 10.0, cross + 10.0]),
        };
        let middle = length * 0.5;
        canvas.round(
            layout.span_box([middle - 13.0, middle + 13.0], [at, at + 3.0]),
            1.5,
            skin.line,
            140,
        );
        for x in [5.5, length - 5.5] {
            canvas.round(
                layout.span_box([x - 1.5, x + 1.5], ends),
                1.5,
                skin.line,
                140,
            );
        }
        if frame.editing {
            for index in 0..frame.items.len() {
                let [x, y] = layout.badge_center(index);
                canvas.round([x - 9.1, y - 9.1, x + 9.1, y + 9.1], 9.1, [46, 21, 29], 255);
                canvas.round(
                    [x - 7.2, y - 7.2, x + 7.2, y + 7.2],
                    7.2,
                    [226, 101, 114],
                    255,
                );
                canvas.round(
                    [x - 3.6, y - 0.9, x + 3.6, y + 0.9],
                    0.7,
                    [255, 247, 244],
                    255,
                );
            }
        }
        dib.present(hwnd, layout.origin)
    }

    pub fn print(&self, dc: HDC) {
        if let Some(dib) = &self.dib {
            // WM_PRINT supplies a DC from the caller. The buffer is our last rendered frame.
            unsafe {
                let _ = AlphaBlend(
                    dc,
                    0,
                    0,
                    dib.width,
                    dib.height,
                    dib.dc,
                    0,
                    0,
                    dib.width,
                    dib.height,
                    BLENDFUNCTION {
                        BlendOp: AC_SRC_OVER as u8,
                        SourceConstantAlpha: 255,
                        AlphaFormat: AC_SRC_ALPHA as u8,
                        ..Default::default()
                    },
                );
            }
        }
    }
}

pub struct Dib {
    pub dc: HDC,
    bitmap: HBITMAP,
    previous: HGDIOBJ,
    bits: *mut u32,
    pub width: i32,
    pub height: i32,
}

impl Dib {
    pub fn new(width: i32, height: i32) -> Result<Self> {
        let info = BITMAPINFO {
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
        };
        // The selected bitmap owns the buffer until it is explicitly deselected in Drop.
        unsafe {
            let dc = CreateCompatibleDC(None);
            if dc.is_invalid() {
                return Err(windows::core::Error::from_win32());
            }
            let mut bits = std::ptr::null_mut();
            let bitmap = match CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0)
            {
                Ok(bitmap) => bitmap,
                Err(error) => {
                    let _ = DeleteDC(dc);
                    return Err(error);
                }
            };
            let previous = SelectObject(dc, bitmap.into());
            Ok(Self {
                dc,
                bitmap,
                previous,
                bits: bits.cast(),
                width,
                height,
            })
        }
    }

    pub fn pixels(&mut self) -> &mut [u32] {
        // This DIB is only selected into our DC, and the UI thread is its sole owner.
        unsafe {
            std::slice::from_raw_parts_mut(self.bits, self.width as usize * self.height as usize)
        }
    }

    fn present(&self, hwnd: HWND, origin: POINT) -> Result<()> {
        let size = SIZE {
            cx: self.width,
            cy: self.height,
        };
        let source = POINT::default();
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        // All parameters stay live, and the pixel buffer is premultiplied BGRA.
        unsafe {
            UpdateLayeredWindow(
                hwnd,
                None,
                Some(&origin),
                Some(&size),
                Some(self.dc),
                Some(&source),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            )
        }
    }
}

impl Drop for Dib {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.previous);
            let _ = DeleteObject(self.bitmap.into());
            let _ = DeleteDC(self.dc);
        }
    }
}

type Rgb = [u8; 3];

struct Canvas<'a> {
    pixels: &'a mut [u32],
    layout: Layout,
    text: &'a mut Option<Dib>,
    /// The weight of the next label.
    weight: i32,
}

impl Canvas<'_> {
    fn item(&mut self, item: Item, frame: &Frame<'_>) {
        let lift = frame.visual.lift(item);
        let near = frame.visual.magnify(self.layout, item);
        let along = self.layout.center(item)
            + frame.visual.offset(item)
            + frame.visual.sway(self.layout, item);
        let sink = if frame.visual.pressed == Some(item) {
            2.5
        } else {
            0.0
        };
        let upright = self.layout.upright();
        let [center_x, center_y] = if upright {
            [self.layout.cross(), along + sink]
        } else {
            [along, 32.0 + sink]
        };
        // How far a growing icon moves to stay on the line it rests on.
        let anchor = if upright { 0.0 } else { 1.0 };
        match item {
            Item::Brand => {
                let resting = (f32::from(frame.icon_size) + 6.0).clamp(20.0, BRAND_WIDTH - 4.0);
                let diameter = resting + near * MAGNIFY * 0.7;
                // Magnified icons stand on the line they rest on and grow upwards.
                let center_y = center_y + anchor * (resting - diameter) * 0.5;
                // Rasterize once at a fixed crisp cache size per scale so hover animations
                // scale smoothly via bilinear sampling without churning the SVG raster cache.
                let base_px = ((BRAND_WIDTH - 2.0) * self.layout.scale).round().max(32.0) as i32;
                if let Some(pixels) =
                    widget_icons::pixels(WidgetIcon::GlassDrift, base_px, crate::theme::skin().ink)
                {
                    let side = base_px as usize;
                    if !frame.material.contrast && !upright {
                        self.reflect_pixels(
                            &pixels,
                            side,
                            side,
                            center_x,
                            center_y + diameter * 0.43,
                            diameter,
                        );
                    }
                    self.smooth(&pixels, side, side, center_x, center_y, diameter);
                }
            }
            Item::Battery | Item::Hidden | Item::Date | Item::Weather => {
                self.status_item(item, [center_x, center_y], frame)
            }
            Item::Pin(index) => {
                let Some(entry) = frame.items.get(index) else {
                    return;
                };
                if let Some(widget) = &entry.widget {
                    let y = center_y - 1.5 * lift;
                    let height = frame
                        .visual
                        .turning
                        .iter()
                        .find(|(turning, _)| *turning == index)
                        .map(|(_, height)| f32::from(*height) / 100.0);
                    match height {
                        Some(height) => self.turned(index, center_x, y, widget, frame, height),
                        None => self.widget(index, center_x, y, widget, frame),
                    }
                    if let Some(&(count, shown)) = frame.visual.stacks.get(index) {
                        self.stack_dots(index, center_x, y, count, shown);
                    }
                } else if let Some(icon) = entry.icon {
                    let resting = (f32::from(frame.icon_size) + 10.0)
                        .min(self.layout.slot_widths[index] - 5.0)
                        .max(1.0);
                    let diameter = resting * (1.0 + near * MAGNIFY / 39.0);
                    let center_y = center_y + anchor * (resting - diameter) * 0.5;
                    let light_tile = needs_light_icon_backing(icon);
                    if !frame.material.contrast && !light_tile && !upright {
                        self.reflection(icon, center_x, center_y + diameter * 0.43, diameter);
                    }
                    let icon_diameter = if light_tile {
                        let half = diameter * 0.44;
                        self.round(
                            [
                                center_x - half,
                                center_y - half,
                                center_x + half,
                                center_y + half,
                            ],
                            diameter * 0.19,
                            [23, 32, 44],
                            115,
                        );
                        self.round(
                            [
                                center_x - half + 0.8,
                                center_y - half + 0.8,
                                center_x + half - 0.8,
                                center_y + half - 0.8,
                            ],
                            diameter * 0.17,
                            [250, 251, 253],
                            255,
                        );
                        diameter * 0.76
                    } else {
                        diameter
                    };
                    self.icon(icon, center_x, center_y, icon_diameter);
                }
                if let Some(mark) = frame.visual.marks.get(index) {
                    self.badge_and_bar(mark, center_x, center_y);
                }
                let skin = crate::theme::skin();
                match entry.indicator {
                    Indicator::Active => {
                        self.mark_bar(along, 8.5, 3.0, skin.surface, 240);
                        self.mark_bar(along, 7.0, 1.6, skin.accent, 255);
                    }
                    Indicator::Running => {
                        self.mark_bar(along, 2.4, 4.8, skin.surface, 230);
                        self.mark_bar(along, 1.45, 2.9, skin.ink, 255);
                    }
                    Indicator::Hidden => {}
                }
            }
            Item::Search => {
                let grow = 1.0 + 0.28 * near;
                let center_y = center_y - 3.0 * near;
                self.mark(
                    [center_x - 2.0 * grow, center_y - 2.0 * grow],
                    6.6 * grow,
                    true,
                );
                self.line(
                    [center_x + 3.2 * grow, center_y + 3.2 * grow],
                    [center_x + 8.5 * grow, center_y + 8.5 * grow],
                );
                if frame.panel_open {
                    self.mark_bar(along, 6.0, 2.0, crate::theme::skin().accent, 255);
                }
            }
        }
        if frame.visual.focus == Some(item) {
            let width = self.layout.item_half_width(item).max(2.0) - 1.0;
            let outline = if upright {
                [
                    center_x - 25.0,
                    center_y - width,
                    center_x + 25.0,
                    center_y + width,
                ]
            } else {
                [center_x - width, 7.0, center_x + width, 54.0]
            };
            self.shape(outline, |p| {
                (
                    crate::theme::skin().ink,
                    220,
                    glass::distance(p, outline, 11.0).abs() - 0.65,
                )
            });
        }
    }

    fn badge_and_bar(&mut self, mark: &crate::badges::Mark, x: f32, y: f32) {
        use crate::badges::Pace;
        if let Some((percent, pace)) = mark.progress {
            let skin = crate::theme::skin();
            let color = match pace {
                Pace::Going => [52, 199, 89],
                Pace::Paused => [245, 183, 50],
                Pace::Failed => [232, 72, 85],
            };
            let [left, right] = [x - 17.0, x + 17.0];
            self.round([left, y + 17.0, right, y + 22.0], 2.5, skin.surface, 235);
            let to = left + 34.0 * f32::from(percent.min(100)) / 100.0;
            if percent > 0 {
                self.round(
                    [left, y + 17.0, to.max(left + 5.0), y + 22.0],
                    2.5,
                    color,
                    255,
                );
            }
        }
        let Some(badge) = &mark.badge else {
            return;
        };
        let (cx, cy) = (x + 13.0, y - 14.0);
        let red = [232, 72, 85];
        if badge.is_empty() {
            self.round([cx - 4.5, cy - 4.5, cx + 4.5, cy + 4.5], 4.5, red, 255);
            return;
        }
        let half = if badge.len() > 1 { 11.0 } else { 8.0 };
        self.round([cx - half, cy - 8.0, cx + half, cy + 8.0], 8.0, red, 255);
        let weight = std::mem::replace(&mut self.weight, 700);
        self.label_sized(cx, cy - 7.5, badge, 10.0, [255; 3], half * 2.0, 15.0);
        self.weight = weight;
    }

    /// The mark under a running or open item, on the side of the screen's edge.
    fn mark_bar(&mut self, along: f32, half: f32, thick: f32, color: Rgb, alpha: u8) {
        let middle = match self.layout.edge {
            DockEdge::Left => 5.5,
            DockEdge::Right => 64.5,
            _ => 60.5,
        };
        let bar = self.layout.span_box(
            [along - half, along + half],
            [middle - thick * 0.5, middle + thick * 0.5],
        );
        self.round(bar, half.min(thick * 0.5), color, alpha);
    }

    /// The liquid battery: its level as water, with the number floating in it.
    fn battery_face(&mut self, x: f32, bounds: [f32; 4], level: u8, powered: bool, wave: f32) {
        let middle = (bounds[1] + bounds[3]) / 2.0;
        let colors = match level {
            0..=15 => [[252, 129, 129], [239, 68, 68]],
            16..=25 => [[253, 186, 116], [245, 158, 11]],
            _ => [[102, 206, 255], [14, 140, 250]],
        };
        self.liquid(bounds, 10.0, level, wave, colors);
        // Dark on the bright liquid, the theme's ink on the bare chip.
        let on = if level >= 45 {
            [12, 18, 28]
        } else {
            crate::theme::skin().ink
        };
        // A bolt says it; the word never fitted a chip this narrow.
        if powered {
            let side = (11.0 * self.layout.scale).round().max(8.0) as i32;
            if let Some(bolt) = widget_icons::pixels(WidgetIcon::Bolt, side, on) {
                let at = if level < 100 { x - 12.0 } else { x - 15.0 };
                let side = side as usize;
                self.blit_pixels(&bolt, side, side, at, middle, 11.0);
            }
        }
        let shift = if powered { 6.0 } else { 0.0 };
        let number = level.to_string();
        let weight = std::mem::replace(&mut self.weight, 700);
        self.label_sized(x + shift, middle - 11.0, &number, 16.0, on, 34.0, 22.0);
        self.weight = weight;
    }

    fn status_item(&mut self, item: Item, [x, y]: [f32; 2], frame: &Frame<'_>) {
        let reading = &frame.status;
        let half = self.layout.item_half_width(item) - 1.0;
        let [top, bottom] = card_span(frame.icon_size);
        let bounds = if self.layout.upright() {
            let wide = if matches!(item, Item::Date | Item::Weather) {
                29.0
            } else {
                half
            };
            let tall = if item == Item::Battery { 20.0 } else { half };
            [x - wide, y - tall, x + wide, y + tall]
        } else {
            [x - half, top, x + half, bottom]
        };
        // The contents are placed for a middle 32 down.
        let down = y - 32.0;
        let hover = frame.visual.hover == Some(item) || frame.visual.focus == Some(item);
        let skin = crate::theme::skin();
        if matches!(item, Item::Battery | Item::Hidden) {
            self.card(bounds, frame.material.contrast);
        }
        if hover {
            self.round(
                [
                    bounds[0] + 2.0,
                    bounds[1] + 2.0,
                    bounds[2] - 2.0,
                    bounds[3] - 2.0,
                ],
                9.0,
                skin.hover,
                150,
            );
        }
        let (ink, dim) = (skin.ink, skin.dim);
        match item {
            Item::Battery => {
                if let Some(level) = reading.battery.level {
                    let powered = reading.battery.charging || reading.battery.plugged;
                    self.battery_face(x, bounds, level, powered, reading.wave);
                }
            }
            Item::Hidden => {
                self.line([x - 6.0, down + 35.0], [x, down + 29.0]);
                self.line([x, down + 29.0], [x + 6.0, down + 35.0]);
            }
            // Time over date, the way the two are read; weather stands beside them.
            Item::Date => {
                let time = format!("{} {}", reading.time, reading.meridiem);
                let size = if self.layout.upright() { 11.5 } else { 15.0 };
                let width = if self.layout.upright() { 56.0 } else { 70.0 };
                self.label_sized(x, down + 16.0, &time, size, ink, width, 21.0);
                // A column has no room for the weekday beside the date.
                let date = if self.layout.upright() {
                    reading.date.to_string()
                } else {
                    format!("{}, {}", short_weekday(reading.weekday), reading.date)
                };
                self.label_sized(x, down + 37.0, &date, 9.5, dim, width, 15.0);
            }
            Item::Weather => {
                if let Some(condition) = reading.condition {
                    self.weather_icon(x, down + 25.0, condition);
                    self.label_sized(x, down + 34.0, reading.weather, 11.0, ink, 52.0, 18.0);
                } else {
                    // Nothing set up yet, or no answer yet: a quiet cloud, not a sentence.
                    self.weather_icon(x, down + 27.0, "Cloudy");
                    self.label_sized(x, down + 37.0, "Weather", 9.0, dim, 52.0, 15.0);
                }
            }
            _ => {}
        }
    }

    fn weather_icon(&mut self, x: f32, y: f32, condition: &str) {
        if condition == "Clear" {
            let gold = [255, 204, 119];
            self.round([x - 2.8, y - 2.8, x + 2.8, y + 2.8], 2.8, gold, 255);
            for (dx, dy) in [
                (0.0, 4.7),
                (0.0, -4.7),
                (4.7, 0.0),
                (-4.7, 0.0),
                (3.4, 3.4),
                (-3.4, -3.4),
                (3.4, -3.4),
                (-3.4, 3.4),
            ] {
                self.round(
                    [x + dx - 0.65, y + dy - 0.65, x + dx + 0.65, y + dy + 0.65],
                    0.65,
                    gold,
                    255,
                );
            }
        } else {
            let cloud = crate::theme::skin().dim;
            self.round([x - 5.4, y - 1.5, x + 5.4, y + 2.4], 1.9, cloud, 255);
            self.round([x - 3.0, y - 4.1, x + 2.6, y + 1.6], 2.7, cloud, 255);
            if matches!(condition, "Rain" | "Snow" | "Storm") {
                for dx in [-2.9, 0.0, 2.9] {
                    self.round(
                        [x + dx - 0.55, y + 3.6, x + dx + 0.55, y + 5.1],
                        0.55,
                        [114, 207, 248],
                        255,
                    );
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn label_sized(
        &mut self,
        x: f32,
        top: f32,
        label: &str,
        size: f32,
        ink: Rgb,
        width_dip: f32,
        height_dip: f32,
    ) {
        self.label_aligned(x, top, label, size, ink, width_dip, height_dip, DT_CENTER);
    }

    #[allow(clippy::too_many_arguments)]
    fn label_aligned(
        &mut self,
        x: f32,
        top: f32,
        label: &str,
        size: f32,
        ink: Rgb,
        width_dip: f32,
        height_dip: f32,
        alignment: DRAW_TEXT_FORMAT,
    ) {
        let scale = self.layout.scale;
        let width = (width_dip * scale).ceil() as i32;
        let height = (height_dip * scale).ceil() as i32;
        let face = LOGFONTW {
            lfHeight: -(size * scale).round() as i32,
            lfWeight: self.weight,
            lfCharSet: DEFAULT_CHARSET,
            lfFaceName: crate::theme::face_name(self.weight),
            ..Default::default()
        };
        let mut label = crate::wide(label);
        let length = label.len() - 1;
        let Some(coverage) = crate::theme::text_coverage(
            &face,
            &mut label[..length],
            [width, height],
            alignment | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
        ) else {
            return;
        };
        let left = (x * scale).round() as i32 - width / 2;
        let top = (top * scale).round() as i32;
        for y in 0..height {
            for x in 0..width {
                let alpha = u32::from(coverage[(y * width + x) as usize]);
                let (dx, dy) = (left + x, top + y);
                if alpha > 0
                    && (0..self.layout.width).contains(&dx)
                    && (0..self.layout.height).contains(&dy)
                {
                    let dest = &mut self.pixels[(dy * self.layout.width + dx) as usize];
                    *dest = over(*dest, ink, alpha);
                }
            }
        }
    }

    /// Draws a widget squeezed to part of its height about its middle, as one
    /// does that turns over.
    fn turned(
        &mut self,
        index: usize,
        x: f32,
        y: f32,
        widget: &WidgetView,
        frame: &Frame<'_>,
        height: f32,
    ) {
        let s = self.layout.scale;
        let half = self.layout.slot_widths[index] * 0.5;
        let tall = WIDGET_CARD_HEIGHT.max(half * 2.0) * 0.5;
        let clamp = |v: f32, size: i32| ((v * s).round() as i32).clamp(0, size) as usize;
        let [left, right] = [x - half, x + half].map(|v| clamp(v, self.layout.width));
        let [top, bottom] = [y - tall, y + tall].map(|v| clamp(v, self.layout.height));
        let stride = self.layout.width as usize;
        let rows = |pixels: &[u32]| -> Vec<u32> {
            (top..bottom)
                .flat_map(|row| pixels[row * stride + left..row * stride + right].to_vec())
                .collect()
        };
        let under = rows(self.pixels);
        self.widget(index, x, y, widget, frame);
        let over = rows(self.pixels);
        let (width, middle) = (right - left, y * s);
        let card = if self.layout.upright() {
            (self.layout.slot_widths[index] - 6.0).max(1.0)
        } else {
            (f32::from(frame.icon_size) + 20.0).clamp(43.0, WIDGET_CARD_HEIGHT)
        } * 0.5
            * s;
        for row in top..bottom {
            // The row of the full widget that lands here.
            let from = middle + (row as f32 + 0.5 - middle) / height.max(0.01);
            let inside = (from - middle).abs() <= card;
            let source = if inside && from >= top as f32 && from < bottom as f32 {
                &over[(from as usize - top) * width..][..width]
            } else {
                &under[(row - top) * width..][..width]
            };
            self.pixels[row * stride + left..row * stride + right].copy_from_slice(source);
        }
    }

    /// One dot for each widget of a stack, down the right edge.
    fn stack_dots(&mut self, index: usize, x: f32, y: f32, count: u8, shown: u8) {
        if count < 2 {
            return;
        }
        let skin = crate::theme::skin();
        let count = count.min(6);
        let right = x + (self.layout.slot_widths[index] - 6.0) * 0.5 - 2.0;
        for dot in 0..count {
            let cy = y + (f32::from(dot) - f32::from(count - 1) * 0.5) * 6.5;
            let (color, alpha) = if dot == shown {
                (skin.accent, 255)
            } else {
                (skin.ink, 90)
            };
            self.round([right - 4.0, cy - 2.0, right, cy + 2.0], 2.0, color, alpha);
        }
    }

    fn widget(&mut self, index: usize, x: f32, y: f32, widget: &WidgetView, frame: &Frame<'_>) {
        let available = (self.layout.slot_widths[index] - 6.0).max(1.0);
        type TileDraw = fn(&mut dyn TileCanvas, &WidgetView);
        let (size, draw): ([i32; 2], TileDraw) = if available >= 185.0 {
            (widget_tiles::PREVIEW_SIZE, widget_tiles::detailed)
        } else if available >= 105.0 {
            (widget_tiles::MEDIUM_SIZE, widget_tiles::medium)
        } else {
            (widget_tiles::COMPACT_SIZE, widget_tiles::compact)
        };
        let [mut width, height] = size.map(|value| value as f32);
        let card_height = if self.layout.upright() {
            available
        } else {
            (f32::from(frame.icon_size) + 20.0).clamp(43.0, WIDGET_CARD_HEIGHT)
        };
        let scale = (available / width).min(card_height / height);
        let stretched = widget.kind == Widget::QuickToggles && available >= 105.0;
        if stretched {
            width = (available / scale).floor();
        }
        let half = available * 0.5;
        let vertical = card_height * 0.5;
        let bounds = [x - half, y - vertical, x + half, y + vertical];
        self.card(bounds, frame.material.contrast);
        let mut media_view;
        let widget = if widget.kind == Widget::NowPlaying
            && widget.active
            && (widget.visualizer != crate::widgets::Visualizer::Off
                || widget.visualizer_appearance.pets.contains(&true))
            && frame.visual.hover != Some(Item::Pin(index))
            && frame.visual.focus != Some(Item::Pin(index))
        {
            media_view = widget.clone();
            media_view.media_controls = false;
            &media_view
        } else {
            widget
        };
        let mut tile = DockTile {
            canvas: self,
            origin: [x - width * scale / 2.0, y - height * scale / 2.0],
            scale,
        };
        if stretched {
            widget_tiles::quick_toggles(&mut tile, widget, width as i32);
        } else {
            draw(&mut tile, widget);
        }
    }

    /// The surface resting on the dock under a widget, the tray, the battery and
    /// the clock: one flat tile with one hairline, for the dock's own glass,
    /// rim and all, is already under it.
    fn card(&mut self, bounds: [f32; 4], contrast: bool) {
        let skin = crate::theme::skin();
        let liquid = glass::liquid();
        self.shape(bounds, |p| {
            let d = glass::distance(p, bounds, CARD_RADIUS);
            let line = (1.0 - (d + 0.5).abs()).clamp(0.0, 1.0);
            let (fill, edge) = if contrast {
                (255.0, 255.0)
            } else {
                (72.0, 120.0)
            };
            let base = if contrast { [0; 3] } else { skin.card };
            // On Liquid the hairline catches the light as the dock's rim does.
            let (hair, edge) = if liquid && !contrast {
                let shine = glass::shine(p, bounds, CARD_RADIUS);
                ([255; 3], (fill + 420.0 * shine).min(230.0))
            } else {
                (skin.line, edge)
            };
            (
                glass::mix(base, hair, line),
                (fill + (edge - fill) * line).round() as u8,
                d,
            )
        });
    }

    fn icon(&mut self, icon: &Icon, cx: f32, cy: f32, diameter: f32) {
        self.smooth(&icon.pixels, icon.width, icon.height, cx, cy, diameter);
    }

    /// Draws a picture that may be moving or growing: placed on fractions of a
    /// pixel, so it glides instead of stepping.
    fn smooth(
        &mut self,
        pixels: &[u32],
        width: usize,
        height: usize,
        cx: f32,
        cy: f32,
        diameter: f32,
    ) {
        let size = diameter * self.layout.scale;
        blit_smooth(
            self.pixels,
            [self.layout.width, self.layout.height],
            pixels,
            [width, height],
            [
                cx * self.layout.scale - size / 2.0,
                cy * self.layout.scale - size / 2.0,
            ],
            size,
        );
    }

    fn blit_pixels(
        &mut self,
        pixels: &[u32],
        src_width: usize,
        src_height: usize,
        cx: f32,
        cy: f32,
        diameter: f32,
    ) {
        if pixels.is_empty() || src_width == 0 || src_height == 0 {
            return;
        }
        let scale = self.layout.scale;
        let size = (diameter * scale).round().max(1.0) as usize;
        let x0 = (cx * scale - size as f32 / 2.0).round() as i32;
        let y0 = (cy * scale - size as f32 / 2.0).round() as i32;
        for y in 0..size {
            let dest_y = y0 + y as i32;
            if dest_y < 0 || dest_y >= self.layout.height {
                continue;
            }
            for x in 0..size {
                let dest_x = x0 + x as i32;
                if dest_x < 0 || dest_x >= self.layout.width {
                    continue;
                }
                let sx = ((x as f32 + 0.5) * src_width as f32 / size as f32 - 0.5)
                    .clamp(0.0, src_width.saturating_sub(1) as f32);
                let sy = ((y as f32 + 0.5) * src_height as f32 / size as f32 - 0.5)
                    .clamp(0.0, src_height.saturating_sub(1) as f32);
                let x0 = sx.floor() as usize;
                let y0 = sy.floor() as usize;
                let x1 = (x0 + 1).min(src_width - 1);
                let y1 = (y0 + 1).min(src_height - 1);
                let fx = sx - x0 as f32;
                let fy = sy - y0 as f32;
                let samples = [
                    pixels[y0 * src_width + x0],
                    pixels[y0 * src_width + x1],
                    pixels[y1 * src_width + x0],
                    pixels[y1 * src_width + x1],
                ];
                let mut value = 0u32;
                for shift in [0, 8, 16, 24] {
                    let top = (samples[0] >> shift & 255) as f32 * (1.0 - fx)
                        + (samples[1] >> shift & 255) as f32 * fx;
                    let bottom = (samples[2] >> shift & 255) as f32 * (1.0 - fx)
                        + (samples[3] >> shift & 255) as f32 * fx;
                    value |= ((top * (1.0 - fy) + bottom * fy).round() as u32) << shift;
                }
                let alpha = value >> 24;
                let background = &mut self.pixels[(dest_y * self.layout.width + dest_x) as usize];
                if alpha != 0 {
                    *background = composite(*background, value, alpha);
                }
            }
        }
    }

    fn reflection(&mut self, icon: &Icon, cx: f32, top: f32, diameter: f32) {
        // Clear glass shows what is behind it, not a mirror of the icons.
        if glass::liquid() {
            return;
        }
        self.reflect_pixels(&icon.pixels, icon.width, icon.height, cx, top, diameter);
    }

    fn reflect_pixels(
        &mut self,
        pixels: &[u32],
        src_width: usize,
        src_height: usize,
        cx: f32,
        top: f32,
        diameter: f32,
    ) {
        if glass::liquid() {
            return;
        }
        if pixels.is_empty() || src_width == 0 || src_height == 0 {
            return;
        }
        let scale = self.layout.scale;
        let width = (diameter * scale).round().max(1.0) as usize;
        let height = (diameter * scale * 0.42).round().max(1.0) as usize;
        let x0 = (cx * scale - width as f32 / 2.0).round() as i32;
        let y0 = (top * scale).round() as i32;
        for y in 0..height {
            let dest_y = y0 + y as i32;
            if dest_y < 0 || dest_y >= (66.0 * scale).round() as i32 {
                continue;
            }
            let fade = (1.0 - y as f32 / height as f32).powf(1.35) * 0.37;
            let sy = src_height - 1 - y * src_height / height;
            for x in 0..width {
                let dest_x = x0 + x as i32;
                if dest_x < 0 || dest_x >= self.layout.width {
                    continue;
                }
                let value = pixels[sy * src_width + x * src_width / width];
                let alpha = ((value >> 24) as f32 * fade).round() as u32;
                if alpha == 0 {
                    continue;
                }
                let channel = |shift| (((value >> shift) & 255u32) as f32 * fade).round() as u32;
                let reflection =
                    (alpha << 24) | (channel(16) << 16) | (channel(8) << 8) | channel(0);
                let background = &mut self.pixels[(dest_y * self.layout.width + dest_x) as usize];
                *background = composite(*background, reflection, alpha);
            }
        }
    }

    fn mark(&mut self, [x, y]: [f32; 2], radius: f32, ring: bool) {
        let extent = radius + 2.0;
        let bounds = [x - extent, y - extent, x + extent, y + extent];
        self.shape(bounds, |[px, py]| {
            let d = (px - x).hypot(py - y) - radius;
            let d = if ring { d.abs() - 0.75 } else { d };
            (crate::theme::skin().surface, 235, d - 0.8)
        });
        self.shape(bounds, |[px, py]| {
            let d = (px - x).hypot(py - y) - radius;
            (
                crate::theme::skin().ink,
                255,
                if ring { d.abs() - 0.8 } else { d },
            )
        });
    }

    fn line(&mut self, [x, y]: [f32; 2], [u, v]: [f32; 2]) {
        let bounds = [
            x.min(u) - 2.0,
            y.min(v) - 2.0,
            x.max(u) + 2.0,
            y.max(v) + 2.0,
        ];
        let skin = crate::theme::skin();
        for (color, radius) in [(skin.surface, 1.55), (skin.ink, 0.8)] {
            self.shape(bounds, |[px, py]| {
                let (dx, dy) = (u - x, v - y);
                let t = (((px - x) * dx + (py - y) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
                (
                    color,
                    255,
                    (px - x - t * dx).hypot(py - y - t * dy) - radius,
                )
            });
        }
    }

    fn arc(
        &mut self,
        [x, y]: [f32; 2],
        radius: f32,
        [start, end]: [f32; 2],
        width: f32,
        color: Rgb,
    ) {
        let sweep = (end - start).clamp(0.0, 360.0);
        let tip = |degrees: f32| {
            let (sin, cos) = degrees.to_radians().sin_cos();
            [x + radius * cos, y + radius * sin]
        };
        let (from, to) = (tip(start), tip(start + sweep));
        let reach = radius + width;
        self.shape([x - reach, y - reach, x + reach, y + reach], |[px, py]| {
            let angle = (py - y).atan2(px - x).to_degrees();
            let along = (angle - start).rem_euclid(360.0);
            let distance = if along <= sweep {
                ((px - x).hypot(py - y) - radius).abs()
            } else {
                // Past an end: measure to the nearer tip, which rounds the cap.
                (px - from[0])
                    .hypot(py - from[1])
                    .min((px - to[0]).hypot(py - to[1]))
            };
            (color, 255, distance - width * 0.5)
        });
    }

    /// Liquid standing at `percent` inside a rounded box: one smooth wave on top,
    /// lighter at the surface than at the bottom.
    fn liquid(
        &mut self,
        bounds: [f32; 4],
        radius: f32,
        percent: u8,
        phase: f32,
        [light, deep]: [Rgb; 2],
    ) {
        let [left, top, right, bottom] = bounds;
        let (width, height) = ((right - left).max(1.0), (bottom - top).max(1.0));
        let percent = percent.min(100);
        let level = bottom - height * f32::from(percent) / 100.0;
        let amplitude = if percent == 0 || percent == 100 {
            0.0
        } else {
            height * 0.035
        };
        let surface = |px: f32| {
            level + ((px - left) / width * std::f32::consts::TAU * 1.4 + phase).sin() * amplitude
        };
        self.shape(bounds, |[px, py]| {
            let color = glass::mix(light, deep, ((py - top) / height).clamp(0.0, 1.0));
            let inside = glass::distance([px, py], bounds, radius);
            (color, 255, inside.max(surface(px) - py))
        });
    }

    fn round(&mut self, bounds: [f32; 4], radius: f32, color: Rgb, alpha: u8) {
        self.shape(bounds, |p| {
            (color, alpha, glass::distance(p, bounds, radius))
        });
    }

    fn shape(&mut self, bounds: [f32; 4], paint: impl Fn([f32; 2]) -> (Rgb, u8, f32)) {
        let s = self.layout.scale;
        let px = |x: f32, size: i32| ((x * s).floor() as i32).clamp(0, size);
        for y in px(bounds[1] - 1.0, self.layout.height)..px(bounds[3] + 2.0, self.layout.height) {
            for x in px(bounds[0] - 1.0, self.layout.width)..px(bounds[2] + 2.0, self.layout.width)
            {
                let point = [(x as f32 + 0.5) / s, (y as f32 + 0.5) / s];
                let (color, alpha, distance) = paint(point);
                let alpha =
                    (f32::from(alpha) * (0.5 - distance * s).clamp(0.0, 1.0)).round() as u32;
                if alpha == 0 {
                    continue;
                }
                let pixel = &mut self.pixels[(y * self.layout.width + x) as usize];
                *pixel = over(*pixel, color, alpha);
            }
        }
    }
}

/// The corner of a widget's card: Material 3 Expressive's large shape.
const CARD_RADIUS: f32 = 16.0;

struct DockTile<'a, 'frame> {
    canvas: &'a mut Canvas<'frame>,
    origin: [f32; 2],
    scale: f32,
}

impl DockTile<'_, '_> {
    fn point(&self, [x, y]: [i32; 2]) -> [f32; 2] {
        [
            self.origin[0] + x as f32 * self.scale,
            self.origin[1] + y as f32 * self.scale,
        ]
    }

    fn bounds(&self, [l, t, r, b]: [i32; 4]) -> [f32; 4] {
        let [l, t] = self.point([l, t]);
        let [r, b] = self.point([r, b]);
        [l, t, r, b]
    }

    /// Draws a square premultiplied image centred in a tile rectangle.
    fn sprite(&mut self, rect: [i32; 4], render: impl FnOnce(i32) -> Option<std::rc::Rc<[u32]>>) {
        let [left, top, right, bottom] = self
            .bounds(rect)
            .map(|dip| (dip * self.canvas.layout.scale).round() as i32);
        let size = (right - left).min(bottom - top);
        let Some(pixels) = render(size) else {
            return;
        };
        let x = (left + right - size) / 2;
        let y = (top + bottom - size) / 2;
        let width = self.canvas.layout.width;
        let height = self.canvas.layout.height;
        for dy in y.max(0)..(y + size).min(height) {
            for dx in x.max(0)..(x + size).min(width) {
                let source = pixels[((dy - y) * size + dx - x) as usize];
                let index = (dy * width + dx) as usize;
                self.canvas.pixels[index] =
                    composite(self.canvas.pixels[index], source, source >> 24);
            }
        }
    }
}

impl TileCanvas for DockTile<'_, '_> {
    fn fill(&mut self, rect: [i32; 4], radius: i32, color: Rgb) {
        self.canvas
            .round(self.bounds(rect), radius as f32 * self.scale, color, 255);
    }

    fn outline(&mut self, rect: [i32; 4], radius: i32, width: i32, color: Rgb) {
        // A tile's own hairline would be a second border inside the dock's.
        if width == 1 && color != crate::theme::skin().accent {
            return;
        }
        let b = self.bounds(rect);
        let r = (radius as f32 * self.scale).min((b[2] - b[0]).min(b[3] - b[1]) * 0.5);
        let half = (width as f32 * self.scale * 0.5).max(0.5);
        self.canvas
            .shape([b[0] - half, b[1] - half, b[2] + half, b[3] + half], |p| {
                (color, 255, glass::distance(p, b, r).abs() - half)
            });
    }

    fn bead(&mut self, rect: [i32; 4], radius: i32, color: Rgb) {
        if !glass::liquid() {
            return self.fill(rect, radius, color);
        }
        let bounds = self.bounds(rect);
        let radius = radius as f32 * self.scale;
        self.canvas
            .shape(bounds, |p| glass::bead(p, bounds, radius, color));
    }
    fn icon(&mut self, icon: WidgetIcon, rect: [i32; 4], ink: Rgb) {
        self.sprite(rect, |size| widget_icons::pixels(icon, size, ink));
    }

    fn arc(&mut self, center: [i32; 2], radius: f32, degrees: [f32; 2], width: i32, color: Rgb) {
        let center = self.point(center);
        self.canvas.arc(
            center,
            radius * self.scale,
            degrees,
            width as f32 * self.scale,
            color,
        );
    }

    fn liquid(&mut self, rect: [i32; 4], radius: i32, percent: u8, phase: f32, colors: [Rgb; 2]) {
        let bounds = self.bounds(rect);
        self.canvas
            .liquid(bounds, radius as f32 * self.scale, percent, phase, colors);
    }

    fn dancer(&mut self, dancer: widget_icons::Dancer, rect: [i32; 4]) {
        self.sprite(rect, |size| widget_icons::dancer(dancer, size));
    }

    fn stroke(&mut self, from: [i32; 2], to: [i32; 2], width: i32, color: Rgb) {
        let [x, y] = self.point(from);
        let [u, v] = self.point(to);
        let radius = width as f32 * self.scale / 2.0;
        let [dx, dy] = [u - x, v - y];
        let length_sq = (dx * dx + dy * dy).max(f32::EPSILON);
        self.canvas.shape(
            [
                x.min(u) - radius,
                y.min(v) - radius,
                x.max(u) + radius,
                y.max(v) + radius,
            ],
            |[px, py]| {
                let t = (((px - x) * dx + (py - y) * dy) / length_sq).clamp(0.0, 1.0);
                (
                    color,
                    255,
                    (px - x - t * dx).hypot(py - y - t * dy) - radius,
                )
            },
        );
    }

    fn caption(&mut self, text: &str, rect: [i32; 4], size: i32, color: Rgb, bold: bool) {
        self.canvas.weight = if bold { 700 } else { 400 };
        self.draw_caption(text, rect, size, color, DT_CENTER);
    }

    fn left_caption(&mut self, text: &str, rect: [i32; 4], size: i32, color: Rgb, bold: bool) {
        self.canvas.weight = if bold { 700 } else { 400 };
        self.draw_caption(text, rect, size, color, DT_LEFT);
    }

    fn right_caption(&mut self, text: &str, rect: [i32; 4], size: i32, color: Rgb, bold: bool) {
        self.canvas.weight = if bold { 700 } else { 400 };
        self.draw_caption(text, rect, size, color, DT_RIGHT);
    }
}

impl DockTile<'_, '_> {
    fn draw_caption(
        &mut self,
        text: &str,
        rect: [i32; 4],
        size: i32,
        color: Rgb,
        align: DRAW_TEXT_FORMAT,
    ) {
        let [l, t, r, b] = self.bounds(rect);
        let size = size as f32 * self.scale;
        let top = t + ((b - t - size * 1.2) / 2.0).max(0.0);
        self.canvas
            .label_aligned((l + r) * 0.5, top, text, size, color, r - l, b - top, align);
        self.canvas.weight = 600;
    }
}

/// Scales a premultiplied picture into a square at `origin`, both in fractions
/// of a pixel. Shrinking averages every source pixel under a target one.
pub(crate) fn blit_smooth(
    target: &mut [u32],
    [target_width, target_height]: [i32; 2],
    source: &[u32],
    [width, height]: [usize; 2],
    [left, top]: [f32; 2],
    size: f32,
) {
    if source.is_empty() || width == 0 || height == 0 || size < 1.0 {
        return;
    }
    let step = [width as f32 / size, height as f32 / size];
    // The stretch of the source one target pixel covers, never under a pixel.
    let span = step.map(|s| s.max(1.0));
    let at = |x: i32, y: i32| {
        if x < 0 || y < 0 || x >= width as i32 || y >= height as i32 {
            0
        } else {
            source[y as usize * width + x as usize]
        }
    };
    for y in (top.floor() as i32).max(0)..((top + size).ceil() as i32).min(target_height) {
        let sy = (y as f32 + 0.5 - top) * step[1] - span[1] * 0.5;
        for x in (left.floor() as i32).max(0)..((left + size).ceil() as i32).min(target_width) {
            let sx = (x as f32 + 0.5 - left) * step[0] - span[0] * 0.5;
            let mut sum = [0.0f32; 4];
            for row in sy.floor() as i32..(sy + span[1]).ceil() as i32 {
                let tall = ((row + 1) as f32).min(sy + span[1]) - (row as f32).max(sy);
                for column in sx.floor() as i32..(sx + span[0]).ceil() as i32 {
                    let wide = ((column + 1) as f32).min(sx + span[0]) - (column as f32).max(sx);
                    let value = at(column, row);
                    let weight = wide * tall;
                    for (channel, sum) in sum.iter_mut().enumerate() {
                        *sum += (value >> (channel * 8) & 255) as f32 * weight;
                    }
                }
            }
            let mut value = 0u32;
            for (channel, sum) in sum.iter().enumerate() {
                let part = (sum / (span[0] * span[1])).round().min(255.0) as u32;
                value |= part << (channel * 8);
            }
            let alpha = value >> 24;
            if alpha != 0 {
                let pixel = &mut target[(y * target_width + x) as usize];
                *pixel = composite(*pixel, value, alpha);
            }
        }
    }
}

pub(crate) fn composite(background: u32, foreground: u32, alpha: u32) -> u32 {
    let channel = |shift| {
        ((foreground >> shift) & 255u32)
            + (((background >> shift) & 255u32) * (255u32 - alpha) + 127u32) / 255u32
    };
    (channel(24) << 24) | (channel(16) << 16) | (channel(8) << 8) | channel(0)
}

fn needs_light_icon_backing(icon: &Icon) -> bool {
    let mut visible = 0usize;
    let mut opaque = 0usize;
    let mut luminance_sum = 0u64;
    let mut chroma_sum = 0u64;
    for &pixel in &icon.pixels {
        let alpha = (pixel >> 24) & 255;
        if alpha < 32 {
            continue;
        }
        visible += 1;
        if alpha > 220 {
            opaque += 1;
        }
        // Icon buffers are premultiplied BGRA, so recover the source color
        // before measuring it. Transparent dark glyphs need a light tile.
        let unpremultiply =
            |shift: u32| -> u32 { ((((pixel >> shift) & 255) * 255 + alpha / 2) / alpha).min(255) };
        let red = unpremultiply(16) as u64;
        let green = unpremultiply(8) as u64;
        let blue = unpremultiply(0) as u64;
        luminance_sum += 2126 * red + 7152 * green + 722 * blue;
        chroma_sum += red.max(green).max(blue) - red.min(green).min(blue);
    }
    if visible == 0 {
        return false;
    }
    let low_luminance = luminance_sum / (visible as u64) < 68 * 10_000;
    let monochrome = chroma_sum / (visible as u64) < 38;
    let transparent_glyph = opaque * 100 < icon.pixels.len() * 68;
    low_luminance && monochrome && transparent_glyph
}

pub fn over(background: u32, [r, g, b]: Rgb, alpha: u32) -> u32 {
    let inverse = 255 - alpha;
    let channel = |foreground: u32, shift: u32| -> u32 {
        (foreground * alpha + ((background >> shift) & 255u32) * inverse + 127) / 255
    };
    ((alpha + ((background >> 24) * inverse + 127) / 255) << 24)
        | (channel(u32::from(r), 16) << 16)
        | (channel(u32::from(g), 8) << 8)
        | channel(u32::from(b), 0)
}

/// The dock's battery tile, drawn over whatever `dc` already shows in `area`.
pub(crate) fn battery_chip(dc: HDC, area: RECT, scale: f32, level: u8, powered: bool) {
    let (width, height) = (area.right - area.left, area.bottom - area.top);
    let Ok(mut chip) = Dib::new(width, height) else {
        return;
    };
    unsafe {
        let _ = BitBlt(
            chip.dc,
            0,
            0,
            width,
            height,
            Some(dc),
            area.left,
            area.top,
            SRCCOPY,
        );
        let _ = GdiFlush();
    }
    // Only the canvas's size and scale matter here, not where a dock would go.
    let mut layout = Layout::new(area, 96, 100, None, &[APP_SLOT_WIDTH], [1, 0], true);
    (layout.scale, layout.width, layout.height) = (scale, width, height);
    let bounds = [0.0, 0.0, width as f32 / scale, height as f32 / scale];
    let mut text = None;
    let mut canvas = Canvas {
        pixels: chip.pixels(),
        layout,
        text: &mut text,
        weight: 400,
    };
    canvas.round(bounds, 10.0, crate::theme::skin().card, 190);
    canvas.battery_face(bounds[2] / 2.0, bounds, level, powered, 0.62);
    unsafe {
        let _ = BitBlt(
            dc,
            area.left,
            area.top,
            width,
            height,
            Some(chip.dc),
            0,
            0,
            SRCCOPY,
        );
    }
}

/// "Monday" as "Mon".
fn short_weekday(weekday: &str) -> &str {
    weekday.get(..3).unwrap_or(weekday)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn popups_open_on_the_inner_side_of_every_edge() {
        let area = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1040,
        };
        for edge in [
            DockEdge::Bottom,
            DockEdge::Top,
            DockEdge::Left,
            DockEdge::Right,
        ] {
            let layout = Layout::on(
                edge,
                area,
                96,
                100,
                None,
                &[232.0, APP_SLOT_WIDTH],
                [2, 0],
                true,
            );
            assert!(layout.origin.x >= 0 && layout.origin.x + layout.width <= 1920);
            assert!(layout.origin.y >= 0 && layout.origin.y + layout.height <= 1040);
            assert_eq!(layout.height > layout.width, edge.upright());
            let at = layout.popup_at(300.0, [200, 100], 8);
            assert!(match edge {
                DockEdge::Bottom => at.y + 100 <= layout.origin.y,
                DockEdge::Top => at.y >= layout.origin.y + layout.height,
                DockEdge::Left => at.x >= layout.origin.x + layout.width,
                DockEdge::Right => at.x + 200 <= layout.origin.x,
            });
            // Every item is hit where it is drawn, and none overlaps the next.
            let mut reached = 0.0;
            for item in layout.items() {
                let (center, half) = (layout.center(item), layout.item_half_width(item));
                assert!(center - half >= reached - 1.0, "{edge:?} {item:?}");
                reached = center + half;
                let [x, y] = layout.join(center, 32.0);
                let point = POINT {
                    x: (x * layout.scale) as i32,
                    y: (y * layout.scale) as i32,
                };
                assert_eq!(layout.hit(point, &Visual::default()), Some(item));
            }
            assert!(reached <= layout.length());
        }
    }

    #[test]
    #[ignore = "renders a full-width README dock preview with synthetic data"]
    fn render_full_dock_demo_frames() {
        use crate::{
            status::{Battery, Reading},
            widgets::{Visualizer, Widgets},
        };
        use std::io::BufWriter;

        crate::theme::register_fonts();
        crate::theme::set_accent("#f472b6");
        crate::theme::configure(
            crate::settings::Appearance::Dark,
            crate::settings::GlassFinish::Liquid,
        );
        let output = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/previews/dock");
        std::fs::create_dir_all(&output).unwrap();
        let display = RECT {
            left: 0,
            top: 0,
            right: 1600,
            bottom: 900,
        };
        // Real icons of well-known programs: those of this list that are
        // installed. None of it shows anyone's own documents or accounts.
        let _ = unsafe {
            windows::Win32::System::Com::CoInitializeEx(
                None,
                windows::Win32::System::Com::COINIT_APARTMENTTHREADED,
            )
        };
        let local = std::env::var("LOCALAPPDATA").unwrap_or_default();
        let office = r"C:\Program Files\Microsoft Office\root\Office16";
        let icons: Vec<_> = [
            r"C:\Windows\explorer.exe".to_owned(),
            r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe".to_owned(),
            r"C:\Program Files\Google\Chrome\Application\chrome.exe".to_owned(),
            format!(r"{local}\Programs\Microsoft VS Code\Code.exe"),
            format!(r"{office}\WINWORD.EXE"),
            format!(r"{office}\EXCEL.EXE"),
            r"C:\Program Files\VideoLAN\VLC\vlc.exe".to_owned(),
            r"C:\Windows\System32\notepad.exe".to_owned(),
        ]
        .into_iter()
        .filter(|path| std::path::Path::new(path).exists())
        .take(6)
        .map(|path| {
            let app = crate::apps::App::parse_path(&path).expect("a program");
            crate::icons::load(&app, 64, None).expect("its icon")
        })
        .collect();
        let sets = [
            [Widget::SystemMonitor, Widget::AiLimits, Widget::NowPlaying],
            [Widget::DockWeather, Widget::StockChart, Widget::Todos],
            [Widget::NetRevenue, Widget::Visitors, Widget::Calendar],
            [
                Widget::GitHubActivity,
                Widget::WeatherDetails,
                Widget::Pomodoro,
            ],
            [Widget::Crypto, Widget::Notes, Widget::YouTube],
        ];
        let widgets = Widgets::default();
        let mut renderer = Renderer::new();
        for (frame_index, kinds) in sets.into_iter().enumerate() {
            let views = kinds.map(|kind| {
                let mut view = widgets.view(kind, Visualizer::Off, Default::default());
                (view.hour, view.minute, view.second) = (14, 47, 12);
                view
            });
            let widths: Vec<f32> = std::iter::repeat_n(53.0, icons.len())
                .chain(kinds.map(|kind| kind.default_size().slot_width()))
                .collect();
            let layout = Layout::new(display, 96, 100, None, &widths, [widths.len(), 0], true);
            let entries = (0..widths.len())
                .map(|index| EntryFrame {
                    icon: icons.get(index),
                    indicator: match index {
                        0 | 2 => Indicator::Running,
                        1 => Indicator::Active,
                        _ => Indicator::Hidden,
                    },
                    widget: index.checked_sub(icons.len()).map(|i| views[i].clone()),
                })
                .collect::<Vec<_>>();
            let weather = "24°";
            let condition = "Partly cloudy";
            let battery = Battery {
                level: Some(83),
                charging: true,
                plugged: true,
            };
            let status = Reading {
                battery,
                wave: 0.62,
                weekday: "Monday",
                date: "Dec 28".into(),
                time: "2:47".into(),
                meridiem: "PM",
                weather,
                condition: Some(condition),
            };
            let mut visual = Visual::default();
            // The pointer visits one app after another.
            let index = frame_index % icons.len().max(1);
            visual.hover = Some(Item::Pin(index));
            visual.current[index] = 1.0;
            let material = Material {
                scale: 1.0,
                contrast: false,
                opacity: 70,
                tint: 65,
            };
            let behind = glass::stage::snapshot(
                [(1600 - layout.width) / 2, 260],
                [layout.width, layout.height],
                [1600, 460],
            );
            let frame = Frame {
                layout,
                material,
                backdrop: Some(&behind),
                backdrop_revision: 0,
                visual: &visual,
                items: &entries,
                icon_size: 29,
                panel_open: false,
                editing: false,
                status,
            };
            let _ = renderer.draw(HWND::default(), frame);
            let dock = renderer.dib.as_mut().unwrap();
            let canvas_width = 1600usize;
            let canvas_height = 460usize;
            let mut background = vec![0u32; canvas_width * canvas_height];
            for (i, pixel) in background.iter_mut().enumerate() {
                let at = [(i % canvas_width) as i32, (i / canvas_width) as i32];
                *pixel = 0xff00_0000 | glass::packed(glass::stage::wallpaper(at, [1600, 460]));
            }
            let dock_width = dock.width;
            let dock_height = dock.height;
            let dock_pixels = dock.pixels();
            let left = (canvas_width as i32 - dock_width) / 2;
            let top = 260i32;
            for dy in 0..dock_height {
                for dx in 0..dock_width {
                    let x = left + dx;
                    let y = top + dy;
                    if !(0..canvas_width as i32).contains(&x)
                        || !(0..canvas_height as i32).contains(&y)
                    {
                        continue;
                    }
                    let src = dock_pixels[(dy * dock_width + dx) as usize];
                    let alpha = src >> 24;
                    let rgb = [(src >> 16) & 255, (src >> 8) & 255, src & 255];
                    let dest = &mut background[y as usize * canvas_width + x as usize];
                    *dest = over(*dest, [rgb[0] as u8, rgb[1] as u8, rgb[2] as u8], alpha);
                }
            }
            let path = output.join(format!("frame-{frame_index:02}.png"));
            let file = std::fs::File::create(path).unwrap();
            let mut encoder = png::Encoder::new(
                BufWriter::new(file),
                canvas_width as u32,
                canvas_height as u32,
            );
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder.write_header().unwrap();
            let rgba = background
                .iter()
                .flat_map(|p| {
                    [
                        ((p >> 16) & 255) as u8,
                        ((p >> 8) & 255) as u8,
                        (p & 255) as u8,
                        255,
                    ]
                })
                .collect::<Vec<_>>();
            writer.write_image_data(&rgba).unwrap();
        }
    }

    #[test]
    fn solid_flows_over_slowly_and_clears_slower_still() {
        let display = RECT {
            right: 1200,
            bottom: 900,
            ..Default::default()
        };
        let layout = Layout::new(display, 96, 100, None, &[53.0], [1, 0], false);
        let mut visual = Visual::default();
        let mut now = std::time::Instant::now();
        let mut seconds = |visual: &mut Visual, covered| {
            assert!(visual.set_covered(covered, false));
            let mut frames = 0;
            while visual.tick(now, false, layout) {
                now += std::time::Duration::from_millis(10);
                frames += 1;
            }
            frames as f32 / 100.0
        };
        assert!((seconds(&mut visual, true) - FILL_SECONDS).abs() < 0.05);
        assert_eq!(visual.flood, 1.0);
        assert!((seconds(&mut visual, false) - CLEAR_SECONDS).abs() < 0.05);
        assert_eq!(visual.flood, 0.0);
        // The ends of the flow leave nothing half done.
        let bounds = [1.0, 1.0, 600.0, 69.0];
        for y in [2.0, 35.0, 68.0] {
            assert_eq!(wave_front(0.0, [599.0, y], bounds), (0.0, 0.0));
            assert_eq!(wave_front(1.0, [2.0, y], bounds), (1.0, 0.0));
        }
    }

    const STAGE: [i32; 2] = [1280, 360];
    const DOCK_TOP: i32 = 260;
    /// The widgets beside the apps on the README's dock.
    const SHOWN: [crate::widgets::Widget; 3] = [
        crate::widgets::Widget::SystemMonitor,
        crate::widgets::Widget::QuickToggles,
        crate::widgets::Widget::NowPlaying,
    ];

    /// The dock with well-known programs on it, and nothing of anyone's own.
    struct Demo {
        layout: Layout,
        icons: Vec<Icon>,
        widgets: Vec<crate::widgets::WidgetView>,
        renderer: Renderer,
    }

    impl Demo {
        fn new() -> Self {
            crate::theme::register_fonts();
            crate::theme::set_accent("#3b82f6");
            crate::theme::configure(
                crate::settings::Appearance::Light,
                crate::settings::GlassFinish::Liquid,
            );
            let _apartment = crate::apps::Apartment::enter();
            let local = std::env::var("LOCALAPPDATA").unwrap_or_default();
            let office = r"C:\Program Files\Microsoft Office\root\Office16";
            let icons: Vec<_> = [
                r"C:\Windows\explorer.exe".to_owned(),
                r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe".to_owned(),
                r"C:\Program Files\Google\Chrome\Application\chrome.exe".to_owned(),
                format!(r"{local}\Programs\Microsoft VS Code\Code.exe"),
                format!(r"{office}\WINWORD.EXE"),
                format!(r"{office}\EXCEL.EXE"),
                r"C:\Windows\System32\notepad.exe".to_owned(),
                r"C:\Windows\System32\mspaint.exe".to_owned(),
            ]
            .into_iter()
            .filter(|path| std::path::Path::new(path).exists())
            .take(6)
            .map(|path| {
                let app = crate::apps::App::parse_path(&path).expect("a program");
                crate::icons::load(&app, 64, None).expect("its icon")
            })
            .collect();
            let display = RECT {
                right: STAGE[0],
                bottom: 900,
                ..Default::default()
            };
            let held = crate::widgets::Widgets::default();
            let widgets: Vec<_> = SHOWN
                .iter()
                .map(|&kind| held.view(kind, crate::widgets::Visualizer::Off, Default::default()))
                .collect();
            let widths: Vec<f32> = std::iter::repeat_n(53.0, icons.len())
                .chain(SHOWN.iter().map(|kind| kind.default_size().slot_width()))
                .collect();
            let layout = Layout::new(display, 96, 100, None, &widths, [widths.len(), 0], false);
            Self {
                layout,
                icons,
                widgets,
                renderer: Renderer::new(),
            }
        }

        fn left(&self) -> i32 {
            (STAGE[0] - self.layout.width) / 2
        }

        /// Draws the dock over `under`, which fills the stage.
        fn draw(&mut self, under: &mut [u32], visual: &Visual, running: &[usize]) {
            let entries: Vec<_> = self
                .icons
                .iter()
                .enumerate()
                .map(|(index, icon)| EntryFrame {
                    icon: Some(icon),
                    indicator: if running.contains(&index) {
                        Indicator::Running
                    } else {
                        Indicator::Hidden
                    },
                    widget: None,
                })
                .chain(self.widgets.iter().map(|view| EntryFrame {
                    icon: None,
                    indicator: Indicator::Hidden,
                    widget: Some(view.clone()),
                }))
                .collect();
            let status = crate::status::Reading {
                battery: crate::status::Battery {
                    level: Some(83),
                    charging: false,
                    plugged: false,
                },
                wave: 0.62,
                weekday: "Monday",
                date: "Dec 28".into(),
                time: "2:47".into(),
                meridiem: "PM",
                weather: "24\u{b0}",
                condition: Some("Partly cloudy"),
            };
            let frame = Frame {
                layout: self.layout,
                material: Material {
                    scale: 1.0,
                    contrast: false,
                    opacity: 70,
                    tint: 65,
                },
                backdrop: None,
                backdrop_revision: 0,
                visual,
                items: &entries,
                icon_size: 29,
                panel_open: false,
                editing: false,
                status,
            };
            let _ = self.renderer.draw(HWND::default(), frame);
            let left = self.left();
            let [width, height] = [self.layout.width, self.layout.height];
            let dock = self.renderer.dib.as_mut().unwrap().pixels();
            over_at(under, dock, [width, height], [left, DOCK_TOP], 0.0);
        }
    }

    fn wallpaper() -> Vec<u32> {
        (0..STAGE[0] * STAGE[1])
            .map(|i| {
                let at = [i % STAGE[0], i / STAGE[0]];
                0xff00_0000 | glass::packed(glass::stage::wallpaper(at, STAGE))
            })
            .collect()
    }

    /// Lays a premultiplied picture on the stage; `radius` rounds an opaque one.
    fn over_at(
        stage: &mut [u32],
        picture: &[u32],
        [width, height]: [i32; 2],
        [left, top]: [i32; 2],
        radius: f32,
    ) {
        let bounds = [0.0, 0.0, width as f32, height as f32];
        for y in 0..height {
            for x in 0..width {
                let (at_x, at_y) = (left + x, top + y);
                if !(0..STAGE[0]).contains(&at_x) || !(0..STAGE[1]).contains(&at_y) {
                    continue;
                }
                let mut pixel = picture[(y * width + x) as usize];
                if radius > 0.0 {
                    let d = glass::distance([x as f32 + 0.5, y as f32 + 0.5], bounds, radius);
                    let cover = ((0.5 - d).clamp(0.0, 1.0) * 255.0) as u32;
                    pixel = over(0, glass::rgb(pixel), cover);
                }
                let under = &mut stage[(at_y * STAGE[0] + at_x) as usize];
                *under = composite(*under, pixel, pixel >> 24);
            }
        }
    }

    /// The arrow pointer, tip at `at`.
    fn pointer(stage: &mut [u32], [x, y]: [i32; 2]) {
        const ARROW: [&str; 16] = [
            "#",
            "##",
            "#o#",
            "#oo#",
            "#ooo#",
            "#oooo#",
            "#ooooo#",
            "#oooooo#",
            "#ooooooo#",
            "#oooooooo#",
            "#ooooo#####",
            "#oo#oo#",
            "#o# #oo#",
            "##  #oo#",
            "     #oo#",
            "      ##",
        ];
        for (row, line) in ARROW.iter().enumerate() {
            for (column, mark) in line.chars().enumerate() {
                let (px, py) = (x + column as i32, y + row as i32);
                if mark != ' ' && (0..STAGE[0]).contains(&px) && (0..STAGE[1]).contains(&py) {
                    stage[(py * STAGE[0] + px) as usize] = if mark == '#' {
                        0xff10_1014
                    } else {
                        0xffff_ffff
                    };
                }
            }
        }
    }

    fn save_stage(name: &str, stage: &[u32]) {
        let folder = std::path::PathBuf::from(std::env::var_os("GLASSDRIFT_PREVIEWS").unwrap());
        let file = std::fs::File::create(folder.join(name)).unwrap();
        let mut encoder = png::Encoder::new(file, STAGE[0] as u32, STAGE[1] as u32);
        encoder.set_color(png::ColorType::Rgb);
        let rgb: Vec<u8> = stage.iter().flat_map(|p| glass::rgb(*p)).collect();
        encoder
            .write_header()
            .unwrap()
            .write_image_data(&rgb)
            .unwrap();
    }

    fn resting_on(layout: Layout, x: f32) -> Visual {
        let mut visual = Visual {
            pointer: Some(x),
            ..Default::default()
        };
        visual.hover = layout.hit(POINT { x: x as i32, y: 32 }, &visual);
        visual.tick(std::time::Instant::now(), true, layout);
        visual
    }

    #[test]
    #[ignore = "renders README frames from synthetic data; run with --test-threads=1"]
    fn render_readme_magnify_frames() {
        let mut demo = Demo::new();
        let layout = demo.layout;
        let last = demo.icons.len() - 1;
        let (from, to) = (layout.center(Item::Pin(0)), layout.center(Item::Pin(last)));
        for n in 0..28 {
            // Out and back again, easing at each end.
            let t = 0.5 - 0.5 * (n as f32 / 28.0 * std::f32::consts::TAU).cos();
            let x = from + (to - from) * t;
            let mut stage = wallpaper();
            demo.draw(&mut stage, &resting_on(layout, x), &[0, 2]);
            pointer(&mut stage, [demo.left() + x as i32, DOCK_TOP + 36]);
            save_stage(&format!("readme-magnify-{n:02}.png"), &stage);
        }
    }

    #[test]
    #[ignore = "renders README frames from synthetic data; run with --test-threads=1"]
    fn render_readme_close_frames() {
        let mut demo = Demo::new();
        let layout = demo.layout;
        let x = layout.center(Item::Pin(2));
        let tip = [demo.left() + x as i32, DOCK_TOP + 30];
        let entries = [
            (1, "Google Chrome", false),
            (2, "Launch again", false),
            (4, "Remove from dock", false),
            (5, "Close app", false),
        ];
        let menu_at = [tip[0] - 24, DOCK_TOP - 148];
        // Which row is lit, and where the pointer is, while the menu shows.
        let steps: [(Option<usize>, [i32; 2]); 5] = [
            (None, tip),
            (Some(0), [menu_at[0] + 60, menu_at[1] + 22]),
            (Some(1), [menu_at[0] + 66, menu_at[1] + 54]),
            (Some(2), [menu_at[0] + 72, menu_at[1] + 86]),
            (Some(3), [menu_at[0] + 78, menu_at[1] + 118]),
        ];
        let mut frame = 0;
        let mut emit = |stage: &[u32], times: usize| {
            for _ in 0..times {
                save_stage(&format!("readme-close-{frame:02}.png"), stage);
                frame += 1;
            }
        };
        let mut stage = wallpaper();
        demo.draw(&mut stage, &resting_on(layout, x), &[0, 2]);
        pointer(&mut stage, tip);
        emit(&stage, 4);
        for (lit, at) in steps {
            let mut stage = wallpaper();
            demo.draw(&mut stage, &Visual::default(), &[0, 2]);
            let mut menu = crate::menu::picture(&entries, lit);
            let size = [menu.width, menu.height];
            over_at(&mut stage, menu.pixels(), size, menu_at, 8.0);
            pointer(&mut stage, at);
            emit(&stage, if lit == Some(3) { 6 } else { 2 });
        }
        // Closed: its dot has gone.
        let mut stage = wallpaper();
        demo.draw(&mut stage, &Visual::default(), &[0]);
        pointer(&mut stage, [menu_at[0] + 78, menu_at[1] + 118]);
        emit(&stage, 9);
    }

    #[test]
    #[ignore = "renders README frames from synthetic data; run with --test-threads=1"]
    fn render_readme_flow_frames() {
        let mut demo = Demo::new();
        // A window comes down behind the dock, stays, and leaves: how far it is
        // down, and how solid the dock has turned.
        let mut script = vec![(0.0, 0.0); 4];
        script.extend((1..=6).map(|n| (n as f32 / 6.0, 0.0)));
        script.extend((1..=12).map(|n| (1.0, n as f32 / 12.0)));
        script.extend([(1.0, 1.0); 6]);
        script.extend((1..=6).map(|n| (1.0 - n as f32 / 6.0, 1.0)));
        script.extend((1..=24).map(|n| (0.0, 1.0 - n as f32 / 24.0)));
        script.extend([(0.0, 0.0); 6]);
        for (n, (down, flood)) in script.into_iter().enumerate() {
            let mut stage = wallpaper();
            let bottom = (20.0 + down * 320.0) as i32;
            for y in 0..bottom.min(STAGE[1]) {
                for x in 130..1150 {
                    // A plain window: a title bar, then lines of text.
                    let from_end = bottom - y;
                    let color = if (150..178).contains(&from_end) {
                        [52, 61, 84]
                    } else if from_end < 150 && from_end % 26 < 9 && (180..1020).contains(&x) {
                        [108, 122, 160]
                    } else if from_end < 178 {
                        [232, 236, 244]
                    } else {
                        continue;
                    };
                    stage[(y * STAGE[0] + x) as usize] = 0xff00_0000 | glass::packed(color);
                }
            }
            let visual = Visual {
                flood,
                ..Default::default()
            };
            demo.draw(&mut stage, &visual, &[0, 2]);
            save_stage(&format!("readme-flow-{n:02}.png"), &stage);
        }
    }

    #[test]
    fn wide_widget_reserves_space_and_responds_at_its_edge() {
        let display = RECT {
            right: 1200,
            bottom: 900,
            ..Default::default()
        };
        let layout = Layout::new(display, 96, 100, None, &[53.0, 232.0, 53.0], [2, 1], false);
        let widget = Item::Pin(1);
        let right_side = POINT {
            x: (layout.center(widget) + 100.0) as i32,
            y: 32,
        };
        assert!(layout.hit(right_side, &Visual::default()) == Some(widget));
        assert_eq!(layout.pin_insertion(right_side, 2), Some(2));
        assert_eq!(layout.item_half_width(Item::Pin(0)), APP_SLOT_WIDTH * 0.48);
        assert!(layout.marker_x(2) < layout.center(Item::Pin(2)));
    }

    #[test]
    fn widget_expansion_yields_to_app_slots_on_a_crowded_dock() {
        let display = RECT {
            right: 520,
            bottom: 900,
            ..Default::default()
        };
        let layout = Layout::new(display, 96, 100, None, &[232.0, 53.0, 164.0], [3, 0], false);
        assert_eq!(layout.width, 520);
        assert_eq!(layout.item_half_width(Item::Pin(1)), APP_SLOT_WIDTH * 0.48);
        assert!(layout.item_half_width(Item::Pin(0)) < 232.0 * 0.48);
        assert!(
            layout.center(Item::Search) + layout.item_half_width(Item::Search)
                < layout.status_start()
        );
    }

    #[test]
    fn switching_unequal_widgets_preserves_their_animated_start_positions() {
        let display = RECT {
            right: 1200,
            bottom: 900,
            ..Default::default()
        };
        let before = Layout::new(display, 96, 100, None, &[53.0, 232.0, 164.0], [3, 0], false);
        let after = Layout::new(display, 96, 100, None, &[232.0, 164.0, 53.0], [3, 0], false);
        let mut visual = Visual::default();
        visual.reordered(before, 0, 2);
        for (old, new) in [(0, 2), (1, 0), (2, 1)] {
            assert_eq!(
                after.center(Item::Pin(new)) + visual.offset(Item::Pin(new)),
                before.center(Item::Pin(old))
            );
        }
        visual.reordered(after, 2, 0);
        for (old, new) in [(2, 0), (0, 1), (1, 2)] {
            assert_eq!(
                before.center(Item::Pin(new)) + visual.offset(Item::Pin(new)),
                after.center(Item::Pin(old))
            );
        }
    }

    #[test]
    fn full_width_leaves_dock_height_and_app_spacing_unchanged() {
        let display = RECT {
            left: -128,
            top: 0,
            right: 2432,
            bottom: 1440,
        };
        let compact = Layout::new(display, 144, 75, None, &[APP_SLOT_WIDTH; 8], [4, 1], false);
        let expanded = Layout::new(
            display,
            144,
            75,
            Some(100.0),
            &[APP_SLOT_WIDTH; 8],
            [4, 1],
            false,
        );
        assert_eq!(expanded.width, 2560);
        assert_eq!(expanded.origin.x, display.left);
        assert_eq!(expanded.origin.y, compact.origin.y);
        assert_eq!(expanded.height, compact.height);
        assert_eq!(
            expanded.item_half_width(Item::Search),
            compact.item_half_width(Item::Search)
        );
        assert!(expanded.center(Item::Weather) > expanded.width as f32 / expanded.scale - 60.0);
    }

    #[test]
    fn battery_absence_removes_the_tile_and_its_space() {
        let display = RECT {
            right: 1920,
            bottom: 1080,
            ..Default::default()
        };
        let desktop = Layout::new(display, 96, 100, None, &[APP_SLOT_WIDTH; 3], [3, 0], false);
        let laptop = Layout::new(display, 96, 100, None, &[APP_SLOT_WIDTH; 3], [3, 0], true);
        assert!(!desktop.items().any(|item| item == Item::Battery));
        assert!(laptop.items().any(|item| item == Item::Battery));
        assert_eq!(laptop.width - desktop.width, BATTERY_WIDTH as i32);
    }

    #[test]
    fn brand_icon_sits_on_left_edge_and_stays_clear_of_pins_and_resize_handle() {
        let display = RECT {
            right: 1920,
            bottom: 1080,
            ..Default::default()
        };
        for width_percent in [None, Some(100.0)] {
            let layout = Layout::new(
                display,
                96,
                100,
                width_percent,
                &[APP_SLOT_WIDTH; 4],
                [4, 0],
                false,
            );
            assert_eq!(layout.items().next(), Some(Item::Brand));
            let brand_x = layout.center(Item::Brand);
            let brand_half = layout.item_half_width(Item::Brand);
            assert!(brand_x - brand_half > 10.0, "must clear left resize edge");
            assert!(
                brand_x + brand_half
                    < layout.center(Item::Pin(0)) - layout.item_half_width(Item::Pin(0)),
                "must stay clear of first pinned item"
            );
            let hit = layout.hit(
                POINT {
                    x: brand_x.round() as i32,
                    y: 32,
                },
                &Visual::default(),
            );
            assert_eq!(hit, Some(Item::Brand));
            assert!(
                layout
                    .resize_edge(POINT {
                        x: brand_x.round() as i32,
                        y: 32,
                    })
                    .is_none()
            );
        }
    }

    /// One picture per widget category for the README, drawn by the dock's own
    /// tile code with the sample readings.
    #[test]
    #[ignore = "writes docs/previews/widgets"]
    fn render_readme_widget_sheets() {
        use crate::widgets::{Visualizer, Widgets};
        crate::theme::register_fonts();
        crate::theme::set_accent("#f472b6");
        crate::theme::configure(
            crate::settings::Appearance::Dark,
            crate::settings::GlassFinish::Liquid,
        );
        let widgets = Widgets::default();
        let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/previews/widgets");
        std::fs::create_dir_all(&folder).unwrap();
        let mut categories: Vec<&str> = Vec::new();
        for kind in Widget::ALL {
            if !categories.contains(&kind.category()) {
                categories.push(kind.category());
            }
        }
        const CELL: [f32; 2] = [320.0, 118.0];
        for category in categories {
            let kinds: Vec<Widget> = Widget::ALL
                .into_iter()
                .filter(|k| k.category() == category)
                .collect();
            let columns = kinds.len().min(3);
            let display = RECT {
                left: 0,
                top: 0,
                right: 1600,
                bottom: 900,
            };
            let mut layout = Layout::new(display, 96, 100, None, &[100.0], [1, 0], true);
            layout.scale = 2.0;
            layout.width = (CELL[0] * columns as f32 * 2.0) as i32;
            layout.height = (CELL[1] * kinds.len().div_ceil(columns) as f32 * 2.0) as i32;
            let sheet = [layout.width, layout.height];
            let behind = glass::stage::snapshot([0, 0], sheet, sheet);
            let mut pixels: Vec<u32> = (0..layout.width * layout.height)
                .map(|i| {
                    let at = [i % layout.width, i / layout.width];
                    0xff00_0000 | glass::packed(glass::stage::wallpaper(at, sheet))
                })
                .collect();
            let material = Material {
                scale: 2.0,
                contrast: false,
                opacity: 70,
                tint: 65,
            };
            let mut text = None;
            let mut canvas = Canvas {
                pixels: &mut pixels,
                layout,
                text: &mut text,
                weight: 600,
            };
            for (n, kind) in kinds.iter().copied().enumerate() {
                let x = (n % columns) as f32 * CELL[0];
                let y = (n / columns) as f32 * CELL[1];
                let mut view = widgets.view(kind, Visualizer::Off, Default::default());
                (view.hour, view.minute, view.second) = (14, 47, 12);
                let compact = kind.default_size() == crate::widgets::WidgetSize::Compact;
                let size = if compact {
                    widget_tiles::COMPACT_SIZE
                } else {
                    widget_tiles::PREVIEW_SIZE
                };
                let [w, h] = size.map(|v| v as f32);
                let left = x + (CELL[0] - w) / 2.0;
                let top = y + 12.0;
                let bounds = [left - 2.0, top, left + w + 2.0, top + h];
                canvas.shape(bounds, |p| material.shade(Some(&behind), p, bounds, 18.0));
                let mut tile = DockTile {
                    canvas: &mut canvas,
                    origin: [left, top],
                    scale: 1.0,
                };
                if compact {
                    widget_tiles::compact(&mut tile, &view);
                } else {
                    widget_tiles::detailed(&mut tile, &view);
                }
                canvas.weight = 600;
                canvas.label_aligned(
                    x + CELL[0] / 2.0,
                    top + h + 6.0,
                    kind.name(),
                    12.0,
                    [236, 238, 246],
                    CELL[0],
                    20.0,
                    DT_CENTER,
                );
            }
            let rgb: Vec<u8> = pixels.iter().flat_map(|p| glass::rgb(*p)).collect();
            let slug: String = category
                .to_lowercase()
                .split(|c: char| !c.is_ascii_alphanumeric())
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join("-");
            let file = std::fs::File::create(folder.join(format!("{slug}.png"))).unwrap();
            let mut encoder = png::Encoder::new(file, layout.width as u32, layout.height as u32);
            encoder.set_color(png::ColorType::Rgb);
            encoder
                .write_header()
                .unwrap()
                .write_image_data(&rgb)
                .unwrap();
        }
    }

    #[test]
    #[ignore = "renders README frames from synthetic data; run with --test-threads=1"]
    fn render_readme_badge_frames() {
        use crate::badges::{Mark, Pace};
        let mut demo = Demo::new();
        let count = demo.icons.len();
        for n in 0..24 {
            let mut marks = vec![Mark::default(); count];
            let percent = (n * 6).min(100) as u8;
            if percent < 100 {
                marks[1 % count].progress = Some((percent, Pace::Going));
            }
            marks[2 % count].progress = Some((60, Pace::Paused));
            marks[0].badge = Some(if n < 10 { "3" } else { "4" }.to_owned());
            if n >= 16 {
                marks[1 % count].badge = Some(String::new());
            }
            marks[3 % count].badge = Some("99+".to_owned());
            let visual = Visual {
                marks,
                ..Default::default()
            };
            let mut stage = wallpaper();
            demo.draw(&mut stage, &visual, &[0, 1, 2, 3]);
            save_stage(&format!("readme-badges-{n:02}.png"), &stage);
        }
    }

    /// The dock travelling round the screen: along the bottom, up to the left,
    /// over to the top, down to the right and home again.
    #[test]
    #[ignore = "renders a README picture from synthetic data; run with --test-threads=1"]
    fn render_readme_edge_frames() {
        use crate::widgets::{Visualizer, Widgets};
        const CANVAS: [i32; 2] = [1280, 800];
        /// Frames from resting on one edge to resting on the next.
        const STEPS: usize = 20;
        crate::theme::register_fonts();
        crate::theme::set_accent("#a78bfa");
        let demo = Demo::new();
        let widgets = Widgets::default();
        let kinds = [Widget::SystemMonitor, Widget::NowPlaying, Widget::Calendar];
        let views: Vec<_> = kinds
            .iter()
            .map(|&kind| {
                let mut view = widgets.view(kind, Visualizer::Off, Default::default());
                (view.hour, view.minute, view.second) = (14, 47, 12);
                view
            })
            .collect();
        let apps = 4.min(demo.icons.len());
        let widths: Vec<f32> = std::iter::repeat_n(53.0, apps)
            .chain(kinds.iter().map(|kind| kind.default_size().slot_width()))
            .collect();
        let whole = RECT {
            right: CANVAS[0],
            bottom: CANVAS[1],
            ..Default::default()
        };
        // The same dock drawn where it rests on each edge.
        let docks: Vec<(Layout, Vec<u32>)> = [
            DockEdge::Bottom,
            DockEdge::Left,
            DockEdge::Top,
            DockEdge::Right,
        ]
        .into_iter()
        .map(|edge| {
            let layout = Layout::on(
                edge,
                whole,
                96,
                100,
                None,
                &widths,
                [widths.len(), 0],
                false,
            );
            let entries: Vec<_> = (0..widths.len())
                .map(|index| EntryFrame {
                    icon: demo.icons.get(index).filter(|_| index < apps),
                    indicator: if index < apps && index % 2 == 0 {
                        Indicator::Running
                    } else {
                        Indicator::Hidden
                    },
                    widget: index.checked_sub(apps).map(|i| views[i].clone()),
                })
                .collect();
            let behind = glass::stage::snapshot(
                [layout.origin.x, layout.origin.y],
                [layout.width, layout.height],
                CANVAS,
            );
            let mut renderer = Renderer::new();
            let visual = Visual::default();
            let _ = renderer.draw(
                HWND::default(),
                Frame {
                    layout,
                    material: Material {
                        scale: 1.0,
                        contrast: false,
                        opacity: 70,
                        tint: 65,
                    },
                    backdrop: Some(&behind),
                    backdrop_revision: 0,
                    visual: &visual,
                    items: &entries,
                    icon_size: 29,
                    panel_open: false,
                    editing: false,
                    status: crate::status::Reading {
                        battery: crate::status::Battery {
                            level: Some(83),
                            charging: false,
                            plugged: false,
                        },
                        wave: 0.62,
                        weekday: "Monday",
                        date: "Dec 28".into(),
                        time: "2:47".into(),
                        meridiem: "PM",
                        weather: "24\u{b0}",
                        condition: Some("Partly cloudy"),
                    },
                },
            );
            (layout, renderer.dib.as_mut().unwrap().pixels().to_vec())
        })
        .collect();
        let wall: Vec<u32> = (0..CANVAS[0] * CANVAS[1])
            .map(|i| {
                let at = [i % CANVAS[0], i / CANVAS[0]];
                0xff00_0000 | glass::packed(glass::stage::wallpaper(at, CANVAS))
            })
            .collect();
        let lay = |picture: &mut [u32], at: usize, [dx, dy]: [f32; 2], opacity: f32| {
            let (layout, dock) = &docks[at];
            for y in 0..layout.height {
                for x in 0..layout.width {
                    let at_x = layout.origin.x + x + dx.round() as i32;
                    let at_y = layout.origin.y + y + dy.round() as i32;
                    if (0..CANVAS[0]).contains(&at_x) && (0..CANVAS[1]).contains(&at_y) {
                        let over = dock[(y * layout.width + x) as usize];
                        // Premultiplied, so fading scales every channel.
                        let over = between(0, over, opacity);
                        let under = &mut picture[(at_y * CANVAS[0] + at_x) as usize];
                        *under = composite(*under, over, over >> 24);
                    }
                }
            }
        };
        // Clockwise: the way each dock leaves, towards the corner it shares with
        // the next. The next one arrives out of that same corner.
        let [wide, tall] = [CANVAS[0] as f32, CANVAS[1] as f32];
        let leaving = [[-wide, 0.0], [0.0, -tall], [wide, 0.0], [0.0, tall]];
        let arriving = [[0.0, tall], [-wide, 0.0], [0.0, -tall], [wide, 0.0]];
        let folder = std::path::PathBuf::from(std::env::var_os("GLASSDRIFT_PREVIEWS").unwrap());
        for step in 0..4 * STEPS {
            let (from, t) = (step / STEPS, (step % STEPS) as f32 / STEPS as f32);
            let next = (from + 1) % 4;
            let mut picture = wall.clone();
            let out = (t / 0.6).min(1.0);
            lay(
                &mut picture,
                from,
                leaving[from].map(|far| far * out.powi(3)),
                1.0 - out * out,
            );
            let into = (t - 0.3) / 0.7;
            if into > 0.0 {
                let short = 1.0 - crate::motion::SPATIAL.at(into * 0.45);
                let offset = arriving[next].map(|far| far * short);
                lay(&mut picture, next, offset, (into * 3.0).min(1.0));
            }
            let file = std::fs::File::create(folder.join(format!("readme-edges-{step:02}.png")));
            let mut encoder = png::Encoder::new(file.unwrap(), CANVAS[0] as u32, CANVAS[1] as u32);
            encoder.set_color(png::ColorType::Rgb);
            let rgb: Vec<u8> = picture.iter().flat_map(|p| glass::rgb(*p)).collect();
            encoder
                .write_header()
                .unwrap()
                .write_image_data(&rgb)
                .unwrap();
        }
    }
}
