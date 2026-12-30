use beroe_backend::{InputEvent, KeyCode, PointerButton};
use beroe_models::CardAspect;

pub const LOGICAL_WIDTH: f32 = 1920.0;
pub const LOGICAL_HEIGHT: f32 = 1080.0;
pub const CARD_FOCUS_SCALE: f32 = 1.07;
pub const CARD_CORNER_RADIUS: f32 = 4.0;
pub const FOCUS_RING_RADIUS: f32 = 13.0;
pub const FOCUS_TRANSITION_SEC: f32 = 0.20;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct UiColor {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl UiColor {
    pub const TRANSPARENT: Self = Self::rgba(0, 0, 0, 0);

    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 255 }
    }

    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    pub fn with_alpha(self, alpha: f32) -> Self {
        Self {
            a: (alpha.clamp(0.0, 1.0) * 255.0).round() as u8,
            ..self
        }
    }

    pub fn scale_alpha(self, factor: f32) -> Self {
        let next_a = ((self.a as f32) * factor.clamp(0.0, 1.0))
            .round()
            .clamp(0.0, 255.0) as u8;
        Self { a: next_a, ..self }
    }

    pub fn lerp(self, other: Self, t: f32) -> Self {
        let k = t.clamp(0.0, 1.0);
        let inv = 1.0 - k;
        Self {
            r: (self.r as f32 * inv + other.r as f32 * k).round() as u8,
            g: (self.g as f32 * inv + other.g as f32 * k).round() as u8,
            b: (self.b as f32 * inv + other.b as f32 * k).round() as u8,
            a: (self.a as f32 * inv + other.a as f32 * k).round() as u8,
        }
    }

    pub fn to_f32_array(self) -> [f32; 4] {
        [
            self.r as f32 / 255.0,
            self.g as f32 / 255.0,
            self.b as f32 / 255.0,
            self.a as f32 / 255.0,
        ]
    }
}

pub struct TvColors;

impl TvColors {
    pub const BG_CANVAS: UiColor = UiColor::rgb(0x10, 0x10, 0x10);
    pub const BG_SURFACE: UiColor = UiColor::rgb(0x1C, 0x1C, 0x1E);
    pub const BG_PAPER: UiColor = UiColor::rgb(0x20, 0x20, 0x20);
    pub const BG_CARD: UiColor = UiColor::rgb(0x24, 0x24, 0x28);
    pub const BG_RAISED_BUTTON: UiColor = UiColor::rgb(0x42, 0x42, 0x42);
    pub const BG_RAISED_HOVER: UiColor = UiColor::rgb(0x61, 0x61, 0x61);
    pub const BG_BUBBLE: UiColor = UiColor::rgb(0x28, 0x28, 0x28);

    pub const ACCENT: UiColor = UiColor::rgb(0x00, 0xA4, 0xDC);
    pub const ACCENT_DARK: UiColor = UiColor::rgb(0x00, 0x72, 0x9A);
    pub const BRAND_VIOLET: UiColor = UiColor::rgb(0xAA, 0x5C, 0xC3);
    pub const ACCENT_CONTRAST: UiColor = UiColor::rgba(0x00, 0x00, 0x00, 222);
    pub const ICON_HALO: UiColor = UiColor::rgba(0x00, 0xA4, 0xDC, 51);

    pub const TEXT_PRIMARY: UiColor = UiColor::rgb(0xFF, 0xFF, 0xFF);
    pub const TEXT_SECONDARY: UiColor = UiColor::rgba(0xFF, 0xFF, 0xFF, 179);
    pub const TEXT_MUTED: UiColor = UiColor::rgba(0xFF, 0xFF, 0xFF, 115);

    pub const DIVIDER: UiColor = UiColor::rgba(0xFF, 0xFF, 0xFF, 31);
    pub const ACTION_HOVER: UiColor = UiColor::rgba(0xFF, 0xFF, 0xFF, 20);
    pub const BACKDROP_SCRIM: UiColor = UiColor::rgba(0x10, 0x10, 0x10, 219);
    pub const CARD_SHADOW: UiColor = UiColor::rgba(0x00, 0x00, 0x00, 94);
    pub const PROGRESS_TRACK: UiColor = UiColor::rgba(0x00, 0x00, 0x00, 140);

    pub const STAR_RATING: UiColor = UiColor::rgb(0xF2, 0xB0, 0x1E);
    pub const ERROR_MAIN: UiColor = UiColor::rgb(0xC6, 0x28, 0x28);
    pub const FAVORITE_TINT: UiColor = UiColor::rgb(0xD1, 0x53, 0x53);

    pub const CARD_FALLBACKS: [UiColor; 5] = [
        UiColor::rgb(0x00, 0x45, 0x5C),
        UiColor::rgb(0x44, 0xBA, 0xE1),
        UiColor::rgb(0x00, 0xA4, 0xDB),
        UiColor::rgb(0x1C, 0x4C, 0x5C),
        UiColor::rgb(0x00, 0x7E, 0xA8),
    ];

    /// FNV-1a hash into [`Self::CARD_FALLBACKS`] so items without art get stable colors.
    pub fn procedural_card_color(seed: &str) -> UiColor {
        let mut hash: u32 = 2_166_136_261;
        for byte in seed.as_bytes() {
            hash ^= u32::from(*byte);
            hash = hash.wrapping_mul(16_777_619);
        }
        Self::CARD_FALLBACKS[(hash as usize) % Self::CARD_FALLBACKS.len()]
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct UiRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl UiRect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    #[inline]
    pub const fn right(&self) -> f32 {
        self.x + self.w
    }

    #[inline]
    pub const fn bottom(&self) -> f32 {
        self.y + self.h
    }

    #[inline]
    pub const fn center(&self) -> (f32, f32) {
        (self.x + self.w * 0.5, self.y + self.h * 0.5)
    }

    #[inline]
    pub fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x && px < self.x + self.w && py >= self.y && py < self.y + self.h
    }

    #[inline]
    pub fn intersects(&self, other: Self) -> bool {
        self.x < other.right()
            && self.right() > other.x
            && self.y < other.bottom()
            && self.bottom() > other.y
    }

    pub fn inset(&self, dx: f32, dy: f32) -> Self {
        Self {
            x: self.x + dx,
            y: self.y + dy,
            w: (self.w - dx * 2.0).max(0.0),
            h: (self.h - dy * 2.0).max(0.0),
        }
    }

    pub fn expand(&self, dx: f32, dy: f32) -> Self {
        Self {
            x: self.x - dx,
            y: self.y - dy,
            w: (self.w + dx * 2.0).max(0.0),
            h: (self.h + dy * 2.0).max(0.0),
        }
    }

    pub fn scaled_from_center(&self, scale: f32) -> Self {
        let (cx, cy) = self.center();
        let nw = (self.w * scale).max(0.0);
        let nh = (self.h * scale).max(0.0);
        Self {
            x: cx - nw * 0.5,
            y: cy - nh * 0.5,
            w: nw,
            h: nh,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct QuadStyle {
    pub fill: UiColor,
    pub radius: f32,
    pub border_width: f32,
    pub border_color: UiColor,
    pub shadow_blur: f32,
    pub shadow_color: UiColor,
}

impl QuadStyle {
    pub const fn solid(fill: UiColor, radius: f32) -> Self {
        Self {
            fill,
            radius,
            border_width: 0.0,
            border_color: UiColor::TRANSPARENT,
            shadow_blur: 0.0,
            shadow_color: UiColor::TRANSPARENT,
        }
    }

    pub const fn with_border(mut self, width: f32, color: UiColor) -> Self {
        self.border_width = width;
        self.border_color = color;
        self
    }

    pub const fn with_shadow(mut self, blur: f32, color: UiColor) -> Self {
        self.shadow_blur = blur;
        self.shadow_color = color;
        self
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum FontWeight {
    #[default]
    Regular,
    Medium,
    Bold,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TextAlign {
    #[default]
    Left,
    Center,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextStyle {
    pub size_px: f32,
    pub color: UiColor,
    pub weight: FontWeight,
    pub align: TextAlign,
    pub max_width: Option<f32>,
    pub max_lines: usize,
}

impl TextStyle {
    pub const fn new(size_px: f32, color: UiColor, weight: FontWeight) -> Self {
        Self {
            size_px,
            color,
            weight,
            align: TextAlign::Left,
            max_width: None,
            max_lines: 1,
        }
    }

    pub const fn with_align(mut self, align: TextAlign) -> Self {
        self.align = align;
        self
    }

    pub const fn with_max_width(mut self, max_width: f32) -> Self {
        self.max_width = Some(max_width);
        self
    }

    pub const fn with_max_lines(mut self, max_lines: usize) -> Self {
        self.max_lines = max_lines;
        self
    }
}

pub trait ScreenCanvas {
    fn draw_quad(&mut self, rect: UiRect, style: QuadStyle);

    fn draw_gradient(
        &mut self,
        rect: UiRect,
        start_color: UiColor,
        end_color: UiColor,
        vertical: bool,
        radius: f32,
    );

    /// Returns `false` when `cache_key` is not resident in GPU memory so callers can render a fallback.
    fn draw_image(&mut self, rect: UiRect, cache_key: &str, radius: f32, alpha: f32) -> bool;

    fn draw_image_tinted(
        &mut self,
        rect: UiRect,
        cache_key: &str,
        radius: f32,
        tint: UiColor,
    ) -> bool {
        let max_rgb = tint.r.max(tint.g).max(tint.b);
        let alpha = (f32::from(tint.a) / 255.0) * (f32::from(max_rgb) / 255.0);
        self.draw_image(rect, cache_key, radius, alpha)
    }

    fn is_image_resident(&self, _cache_key: &str) -> bool {
        false
    }

    fn draw_text(&mut self, pos: (f32, f32), text: &str, style: TextStyle);

    fn push_clip(&mut self, rect: UiRect);

    fn pop_clip(&mut self);

    fn measure_text(&self, text: &str, size_px: f32, weight: FontWeight) -> f32 {
        let weight_factor = match weight {
            FontWeight::Regular => 0.53,
            FontWeight::Medium => 0.55,
            FontWeight::Bold => 0.58,
        };
        let units: f32 = text
            .chars()
            .map(|ch| {
                if ch == ' ' {
                    0.30
                } else if matches!(ch, 'i' | 'l' | 'I' | '1' | ':' | '.' | ',' | '\'' | '|') {
                    0.28
                } else if matches!(ch, 'm' | 'w' | 'M' | 'W' | '@' | '%') {
                    0.82
                } else if ch.is_uppercase() {
                    0.66
                } else {
                    weight_factor
                }
            })
            .sum();
        units * size_px
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum DrawCommand {
    Quad {
        rect: UiRect,
        style: QuadStyle,
    },
    Gradient {
        rect: UiRect,
        start_color: UiColor,
        end_color: UiColor,
        vertical: bool,
        radius: f32,
    },
    Image {
        rect: UiRect,
        cache_key: String,
        radius: f32,
        alpha: f32,
    },
    Text {
        pos: (f32, f32),
        text: String,
        style: TextStyle,
    },
    PushClip(UiRect),
    PopClip,
}

#[derive(Clone, Debug, Default)]
pub struct DrawCommandList {
    commands: Vec<DrawCommand>,
    resident_textures: std::collections::HashSet<String>,
}

impl DrawCommandList {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn mark_texture_resident(&mut self, cache_key: impl Into<String>) {
        self.resident_textures.insert(cache_key.into());
    }

    pub fn clear(&mut self) {
        self.commands.clear();
    }

    pub fn commands(&self) -> &[DrawCommand] {
        &self.commands
    }

    pub fn into_commands(self) -> Vec<DrawCommand> {
        self.commands
    }
}

impl ScreenCanvas for DrawCommandList {
    fn draw_quad(&mut self, rect: UiRect, style: QuadStyle) {
        self.commands.push(DrawCommand::Quad { rect, style });
    }

    fn draw_gradient(
        &mut self,
        rect: UiRect,
        start_color: UiColor,
        end_color: UiColor,
        vertical: bool,
        radius: f32,
    ) {
        self.commands.push(DrawCommand::Gradient {
            rect,
            start_color,
            end_color,
            vertical,
            radius,
        });
    }

    fn draw_image(&mut self, rect: UiRect, cache_key: &str, radius: f32, alpha: f32) -> bool {
        let resident = self.resident_textures.contains(cache_key);
        self.commands.push(DrawCommand::Image {
            rect,
            cache_key: cache_key.to_string(),
            radius,
            alpha,
        });
        resident
    }

    fn is_image_resident(&self, cache_key: &str) -> bool {
        self.resident_textures.contains(cache_key)
    }

    fn draw_text(&mut self, pos: (f32, f32), text: &str, style: TextStyle) {
        self.commands.push(DrawCommand::Text {
            pos,
            text: text.to_string(),
            style,
        });
    }

    fn push_clip(&mut self, rect: UiRect) {
        self.commands.push(DrawCommand::PushClip(rect));
    }

    fn pop_clip(&mut self) {
        self.commands.push(DrawCommand::PopClip);
    }
}

#[inline]
pub fn ease_out_cubic(t: f32) -> f32 {
    let x = t.clamp(0.0, 1.0);
    1.0 - (1.0 - x).powi(3)
}

#[inline]
pub fn step_focus_progress(current: f32, focused: bool, dt_sec: f32) -> f32 {
    let step = if dt_sec > 0.0 {
        dt_sec / FOCUS_TRANSITION_SEC
    } else {
        0.0
    };
    if focused {
        (current + step).min(1.0)
    } else {
        (current - step).max(0.0)
    }
}

#[inline]
pub fn exp_smooth(current: f32, target: f32, speed: f32, dt_sec: f32) -> f32 {
    if (target - current).abs() <= 0.25 || dt_sec <= 0.0 {
        return target;
    }
    let decay = (-speed * dt_sec.min(0.1)).exp();
    let next = target + (current - target) * decay;
    if (target - next).abs() <= 0.25 {
        target
    } else {
        next
    }
}

/// Keeps the focused shelf card inside the `10%..85%` horizontal viewport band.
pub fn compute_safe_zone_scroll_x(
    current_target: f32,
    card_left: f32,
    card_width: f32,
    total_content_width: f32,
    viewport_width: f32,
    is_first_item: bool,
) -> f32 {
    if is_first_item || total_content_width <= viewport_width {
        return 0.0;
    }
    let safe_left = viewport_width * 0.10;
    let safe_right = viewport_width * 0.85;
    let max_scroll = (total_content_width - viewport_width).max(0.0);

    let vis_left = card_left - current_target;
    let vis_right = vis_left + card_width;

    let mut next = current_target;
    if vis_left < safe_left {
        next = card_left - safe_left;
    } else if vis_right > safe_right {
        next = (card_left + card_width) - safe_right;
    }
    next.clamp(0.0, max_scroll)
}

#[derive(Clone, Debug, Default)]
pub struct RequestedImageTracker {
    order: std::collections::VecDeque<String>,
    present: std::collections::HashSet<String>,
    capacity: usize,
}

impl RequestedImageTracker {
    pub fn with_capacity(capacity: usize) -> Self {
        Self {
            order: std::collections::VecDeque::with_capacity(capacity.min(256)),
            present: std::collections::HashSet::with_capacity(capacity.min(256)),
            capacity: capacity.max(16),
        }
    }

    pub fn contains(&self, key: &str) -> bool {
        self.present.contains(key)
    }

    pub fn mark_if_new(&mut self, key: &str) -> bool {
        if self.capacity == 0 {
            self.capacity = 512;
        }
        if self.present.contains(key) {
            return false;
        }
        if self.order.len() >= self.capacity {
            if let Some(evicted) = self.order.pop_front() {
                self.present.remove(&evicted);
            }
        }
        let owned = key.to_string();
        self.present.insert(owned.clone());
        self.order.push_back(owned);
        true
    }

    pub fn remove(&mut self, key: &str) -> bool {
        if self.present.remove(key) {
            self.order.retain(|k| k != key);
            true
        } else {
            false
        }
    }

    pub fn retain<F: FnMut(&str) -> bool>(&mut self, mut keep: F) {
        let present = &mut self.present;
        self.order.retain(|key| {
            if keep(key.as_str()) {
                true
            } else {
                present.remove(key.as_str());
                false
            }
        });
    }

    pub fn clear(&mut self) {
        self.order.clear();
        self.present.clear();
    }
}

#[derive(Clone, Debug)]
pub struct MediaCardSpec<'a> {
    pub image_rect: UiRect,
    pub aspect: CardAspect,
    pub image_cache_key: Option<&'a str>,
    pub fallback_seed: &'a str,
    pub primary_text: &'a str,
    pub secondary_text: Option<&'a str>,
    pub progress_ratio: f32,
    pub played: bool,
    pub unplayed_count: Option<u32>,
    pub focus_progress: f32,
    pub overlay_center_label: bool,
}

pub fn paint_checkmark_glyph(
    canvas: &mut dyn ScreenCanvas,
    cx: f32,
    cy: f32,
    size: f32,
    color: UiColor,
) {
    let unit = (size * 0.14).max(1.8);
    let pts: [(f32, f32); 6] = [
        (-2.2, 0.3),
        (-1.2, 1.3),
        (-0.2, 2.2),
        (0.9, 0.9),
        (2.0, -0.4),
        (3.0, -1.7),
    ];
    for (ox, oy) in pts {
        canvas.draw_quad(
            UiRect::new(
                cx + ox * unit - unit * 0.65,
                cy + oy * unit - unit * 0.65,
                unit * 1.45,
                unit * 1.45,
            ),
            QuadStyle::solid(color, unit * 0.6),
        );
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CardPass {
    FallbackSurface,
    Poster,
    Overlay,
    Text,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaCardLayer {
    ArtworkAndSurface,
    ChromeAndBadges,
    Labels,
}

#[inline]
fn scaled_card_rect(spec: &MediaCardSpec<'_>) -> (f32, UiRect) {
    let eased = ease_out_cubic(spec.focus_progress);
    let scale = 1.0 + (CARD_FOCUS_SCALE - 1.0) * eased;
    (eased, spec.image_rect.scaled_from_center(scale))
}

#[inline]
fn format_unplayed_badge(count: u32) -> std::borrow::Cow<'static, str> {
    if count > 99 {
        std::borrow::Cow::Borrowed("99+")
    } else {
        std::borrow::Cow::Owned(count.to_string())
    }
}

pub fn paint_media_card_poster(canvas: &mut dyn ScreenCanvas, spec: &MediaCardSpec<'_>) -> bool {
    let (_, img_rect) = scaled_card_rect(spec);
    match spec.image_cache_key {
        Some(key) if !key.is_empty() => canvas.draw_image(img_rect, key, CARD_CORNER_RADIUS, 1.0),
        _ => false,
    }
}

pub fn paint_media_card_labels_with_residency(
    canvas: &mut dyn ScreenCanvas,
    spec: &MediaCardSpec<'_>,
    image_resident: bool,
) {
    let (eased, img_rect) = scaled_card_rect(spec);

    if !image_resident && !spec.overlay_center_label {
        let (cx, cy) = img_rect.center();
        let title_size = match spec.aspect {
            CardAspect::Thumb16x9 => 20.0,
            _ => 18.0,
        };
        canvas.draw_text(
            (cx, cy - title_size * 0.65),
            spec.primary_text,
            TextStyle::new(
                title_size,
                TvColors::TEXT_PRIMARY.with_alpha(0.90),
                FontWeight::Bold,
            )
            .with_align(TextAlign::Center)
            .with_max_width((img_rect.w - 28.0).max(40.0)),
        );
    }

    if spec.overlay_center_label {
        let (cx, cy) = img_rect.center();
        canvas.draw_text(
            (cx, cy - 13.0),
            spec.primary_text,
            TextStyle::new(24.0, TvColors::TEXT_PRIMARY, FontWeight::Bold)
                .with_align(TextAlign::Center)
                .with_max_width((img_rect.w - 32.0).max(48.0)),
        );
    }

    if let Some(count) = spec.unplayed_count.filter(|c| *c > 0) {
        let label = format_unplayed_badge(count);
        let text_w = canvas.measure_text(&label, 14.5, FontWeight::Bold);
        let badge_h = 28.0;
        let badge_w = (text_w + 16.0).max(badge_h);
        let badge_rect = UiRect::new(
            img_rect.right() - badge_w - 8.0,
            img_rect.y + 8.0,
            badge_w,
            badge_h,
        );
        canvas.draw_text(
            (badge_rect.center().0, badge_rect.y + 5.5),
            &label,
            TextStyle::new(14.5, TvColors::ACCENT_CONTRAST, FontWeight::Bold)
                .with_align(TextAlign::Center),
        );
    }

    if !spec.overlay_center_label {
        let footer_top = img_rect.bottom() + 9.0;
        let title_color = if eased > 0.5 {
            TvColors::TEXT_PRIMARY
        } else {
            TvColors::TEXT_PRIMARY.with_alpha(0.94)
        };
        canvas.draw_text(
            (spec.image_rect.x, footer_top),
            spec.primary_text,
            TextStyle::new(
                18.0,
                title_color,
                if eased > 0.5 {
                    FontWeight::Medium
                } else {
                    FontWeight::Regular
                },
            )
            .with_max_width(spec.image_rect.w),
        );
        if let Some(sub) = spec.secondary_text.filter(|s| !s.is_empty()) {
            canvas.draw_text(
                (spec.image_rect.x, footer_top + 24.0),
                sub,
                TextStyle::new(15.5, TvColors::TEXT_SECONDARY, FontWeight::Regular)
                    .with_max_width(spec.image_rect.w),
            );
        }
    }
}

pub fn paint_media_card_pass(
    canvas: &mut dyn ScreenCanvas,
    spec: &MediaCardSpec<'_>,
    pass: CardPass,
) {
    let (eased, img_rect) = scaled_card_rect(spec);
    match pass {
        CardPass::FallbackSurface => {
            let resident = spec
                .image_cache_key
                .is_some_and(|k| !k.is_empty() && canvas.is_image_resident(k));
            if resident {
                canvas.draw_quad(
                    img_rect,
                    QuadStyle::solid(TvColors::BG_CARD, CARD_CORNER_RADIUS),
                );
            } else {
                let fallback_tint = TvColors::procedural_card_color(spec.fallback_seed);
                canvas.draw_gradient(
                    img_rect,
                    fallback_tint.with_alpha(0.85),
                    TvColors::BG_SURFACE.with_alpha(0.95),
                    true,
                    CARD_CORNER_RADIUS,
                );
            }
        }
        CardPass::Poster => {
            let _ = paint_media_card_poster(canvas, spec);
        }
        CardPass::Overlay => {
            if spec.overlay_center_label {
                canvas.draw_gradient(
                    img_rect,
                    UiColor::rgba(16, 16, 16, 55),
                    UiColor::rgba(16, 16, 16, 195),
                    true,
                    CARD_CORNER_RADIUS,
                );
            }

            let ratio = spec.progress_ratio.clamp(0.0, 1.0);
            if ratio > 0.005 && !spec.played {
                let bar_h = 5.0;
                let track_rect =
                    UiRect::new(img_rect.x, img_rect.bottom() - bar_h, img_rect.w, bar_h);
                canvas.draw_quad(track_rect, QuadStyle::solid(TvColors::PROGRESS_TRACK, 2.0));
                let fill_w = (img_rect.w * ratio).max(4.0).min(img_rect.w);
                canvas.draw_quad(
                    UiRect::new(track_rect.x, track_rect.y, fill_w, bar_h),
                    QuadStyle::solid(TvColors::ACCENT, 2.0),
                );
            }

            if let Some(count) = spec.unplayed_count.filter(|c| *c > 0) {
                let label = format_unplayed_badge(count);
                let text_w = canvas.measure_text(&label, 14.5, FontWeight::Bold);
                let badge_h = 28.0;
                let badge_w = (text_w + 16.0).max(badge_h);
                let badge_rect = UiRect::new(
                    img_rect.right() - badge_w - 8.0,
                    img_rect.y + 8.0,
                    badge_w,
                    badge_h,
                );
                canvas.draw_quad(
                    badge_rect,
                    QuadStyle::solid(TvColors::ACCENT, badge_h * 0.5),
                );
            } else if spec.played {
                let badge_d = 28.0;
                let badge_rect = UiRect::new(
                    img_rect.right() - badge_d - 8.0,
                    img_rect.y + 8.0,
                    badge_d,
                    badge_d,
                );
                canvas.draw_quad(
                    badge_rect,
                    QuadStyle::solid(TvColors::ACCENT, badge_d * 0.5),
                );
                let (cx, cy) = badge_rect.center();
                paint_checkmark_glyph(canvas, cx - 1.0, cy + 0.5, 14.0, TvColors::ACCENT_CONTRAST);
            }

            if eased > 0.01 {
                canvas.draw_quad(
                    img_rect.expand(6.0, 6.0),
                    QuadStyle::solid(UiColor::TRANSPARENT, FOCUS_RING_RADIUS)
                        .with_border(4.0, TvColors::ACCENT.with_alpha(eased))
                        .with_shadow(12.0 * eased, TvColors::ACCENT.with_alpha(0.28 * eased)),
                );
            }
        }
        CardPass::Text => {
            let resident = spec
                .image_cache_key
                .is_some_and(|k| !k.is_empty() && canvas.is_image_resident(k));
            paint_media_card_labels_with_residency(canvas, spec, resident);
        }
    }
}

pub fn paint_media_card_layer(
    canvas: &mut dyn ScreenCanvas,
    spec: &MediaCardSpec<'_>,
    layer: MediaCardLayer,
) {
    match layer {
        MediaCardLayer::ArtworkAndSurface => {
            paint_media_card_pass(canvas, spec, CardPass::FallbackSurface);
            paint_media_card_pass(canvas, spec, CardPass::Poster);
        }
        MediaCardLayer::ChromeAndBadges => {
            paint_media_card_pass(canvas, spec, CardPass::Overlay);
        }
        MediaCardLayer::Labels => {
            paint_media_card_pass(canvas, spec, CardPass::Text);
        }
    }
}

pub fn paint_media_card(canvas: &mut dyn ScreenCanvas, spec: &MediaCardSpec<'_>) {
    paint_media_card_pass(canvas, spec, CardPass::FallbackSurface);
    let image_resident = paint_media_card_poster(canvas, spec);
    paint_media_card_pass(canvas, spec, CardPass::Overlay);
    paint_media_card_labels_with_residency(canvas, spec, image_resident);
}

pub fn paint_tv_button(
    canvas: &mut dyn ScreenCanvas,
    rect: UiRect,
    label: &str,
    focus_progress: f32,
    is_primary_accent: bool,
    radius: f32,
) {
    let eased = ease_out_cubic(focus_progress);
    let draw_rect = rect.scaled_from_center(1.0 + 0.03 * eased);
    let base_bg = if is_primary_accent {
        TvColors::BG_RAISED_BUTTON.lerp(TvColors::ACCENT_DARK, 0.35)
    } else {
        TvColors::BG_RAISED_BUTTON
    };
    let fill = base_bg.lerp(TvColors::ACCENT, eased);
    let fg = TvColors::TEXT_PRIMARY.lerp(TvColors::ACCENT_CONTRAST, eased);

    canvas.draw_quad(
        draw_rect,
        QuadStyle::solid(fill, radius).with_shadow(6.0 * eased, TvColors::ACCENT.with_alpha(0.25)),
    );
    let (cx, cy) = draw_rect.center();
    canvas.draw_text(
        (cx, cy - 11.5),
        label,
        TextStyle::new(
            18.0,
            fg,
            if eased > 0.4 {
                FontWeight::Bold
            } else {
                FontWeight::Medium
            },
        )
        .with_align(TextAlign::Center)
        .with_max_width((draw_rect.w - 24.0).max(24.0)),
    );
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum KeyboardPurpose {
    ServerUrl,
    #[default]
    Username,
    Password,
    Search,
}

impl KeyboardPurpose {
    pub const fn submit_label(&self) -> &'static str {
        match self {
            Self::ServerUrl => "Connect",
            Self::Username => "Next",
            Self::Password => "Sign In",
            Self::Search => "Search",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum KeyboardLayer {
    #[default]
    Lower,
    Upper,
    Symbols,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KeyCapAction {
    Insert(&'static str),
    ToggleShift,
    ToggleSymbols,
    Space,
    CursorLeft,
    CursorRight,
    Backspace,
    Clear,
    ToggleRevealPassword,
    OpenSystemKeyboard,
    Submit,
}

#[derive(Clone, Debug, PartialEq)]
pub struct KeyCapLayout {
    pub row: usize,
    pub col: usize,
    pub rect: UiRect,
    pub label: &'static str,
    pub action: KeyCapAction,
    pub span: f32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KeyboardEvent {
    Ignored,
    Consumed,
    Changed(String),
    Submitted(String),
    Cancelled,
    RequestPlatformInput {
        initial_text: String,
        hint: String,
        secret: bool,
    },
    FocusExitedTop,
    FocusExitedBottom,
}

const URL_QUICK_TOKENS: [&str; 8] = [
    "http://", "https://", ":8096", ".local", ".lan", ".com", "/", ":",
];

const LOWER_ROWS: [&[&str]; 4] = [
    &["1", "2", "3", "4", "5", "6", "7", "8", "9", "0"],
    &["q", "w", "e", "r", "t", "y", "u", "i", "o", "p"],
    &["a", "s", "d", "f", "g", "h", "j", "k", "l", "-"],
    &["z", "x", "c", "v", "b", "n", "m", ".", "_", "/"],
];

const UPPER_ROWS: [&[&str]; 4] = [
    &["1", "2", "3", "4", "5", "6", "7", "8", "9", "0"],
    &["Q", "W", "E", "R", "T", "Y", "U", "I", "O", "P"],
    &["A", "S", "D", "F", "G", "H", "J", "K", "L", "@"],
    &["Z", "X", "C", "V", "B", "N", "M", ".", "_", "/"],
];

const SYMBOL_ROWS: [&[&str]; 4] = [
    &["!", "@", "#", "$", "%", "^", "&", "*", "(", ")"],
    &["-", "_", "=", "+", "[", "]", "{", "}", "\\", "|"],
    &[";", ":", "'", "\"", ",", ".", "<", ">", "/", "?"],
    &["~", "`", "0", "1", "2", "3", "4", "5", "6", "7", "8", "9"],
];

#[derive(Clone, Debug)]
pub struct OnScreenKeyboard {
    purpose: KeyboardPurpose,
    layer: KeyboardLayer,
    text: String,
    cursor_chars: usize,
    hint: String,
    reveal_password: bool,
    show_preview_bar: bool,
    trap_vertical_focus: bool,
    bounds: UiRect,
    focused_row: usize,
    focused_col: usize,
    preferred_center_x: Option<f32>,
    focus_anim: f32,
    caret_blink_sec: f32,
    suppress_next_text_digit: Option<char>,
    suppress_next_keydown_digit: Option<char>,
    digit_dedup_ttl_sec: f32,
}

impl Default for OnScreenKeyboard {
    fn default() -> Self {
        Self::new(
            KeyboardPurpose::Search,
            "Search movies, shows, episodes, and people",
            UiRect::new(310.0, 260.0, 1300.0, 470.0),
        )
    }
}

impl OnScreenKeyboard {
    pub fn new(purpose: KeyboardPurpose, hint: impl Into<String>, bounds: UiRect) -> Self {
        let initial_row = usize::from(purpose != KeyboardPurpose::ServerUrl);
        Self {
            purpose,
            layer: KeyboardLayer::Lower,
            text: String::new(),
            cursor_chars: 0,
            hint: hint.into(),
            reveal_password: false,
            show_preview_bar: true,
            trap_vertical_focus: true,
            bounds,
            focused_row: initial_row,
            focused_col: 0,
            preferred_center_x: None,
            focus_anim: 1.0,
            caret_blink_sec: 0.0,
            suppress_next_text_digit: None,
            suppress_next_keydown_digit: None,
            digit_dedup_ttl_sec: 0.0,
        }
    }

    pub fn set_trap_vertical_focus(&mut self, trap: bool) {
        self.trap_vertical_focus = trap;
    }

    pub fn set_show_preview_bar(&mut self, show: bool) {
        self.show_preview_bar = show;
    }

    pub fn set_bounds(&mut self, bounds: UiRect) {
        self.bounds = bounds;
    }

    pub const fn bounds(&self) -> UiRect {
        self.bounds
    }

    pub const fn purpose(&self) -> KeyboardPurpose {
        self.purpose
    }

    pub fn configure(&mut self, purpose: KeyboardPurpose, hint: impl Into<String>, initial: &str) {
        self.purpose = purpose;
        self.layer = KeyboardLayer::Lower;
        self.reveal_password = false;
        self.hint = hint.into();
        self.set_text(initial);
        self.focused_row = usize::from(purpose != KeyboardPurpose::ServerUrl);
        self.focused_col = 0;
        self.preferred_center_x = None;
        self.focus_anim = 1.0;
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn set_text(&mut self, value: &str) {
        self.text.clear();
        self.text.push_str(value);
        self.cursor_chars = self.text.chars().count();
        self.clear_digit_dedup();
    }

    pub const fn cursor_char_index(&self) -> usize {
        self.cursor_chars
    }

    pub const fn is_masked(&self) -> bool {
        matches!(self.purpose, KeyboardPurpose::Password) && !self.reveal_password
    }

    pub const fn focused_key(&self) -> (usize, usize) {
        (self.focused_row, self.focused_col)
    }

    #[inline]
    pub fn is_animating(&self, has_focus: bool) -> bool {
        has_focus || (self.focus_anim - 1.0).abs() > 0.005
    }

    pub fn tick(&mut self, dt_sec: f32) {
        if dt_sec > 0.0 {
            self.focus_anim = step_focus_progress(self.focus_anim, true, dt_sec);
            self.caret_blink_sec = (self.caret_blink_sec + dt_sec) % 1.06;
            if self.digit_dedup_ttl_sec > 0.0 {
                self.digit_dedup_ttl_sec = (self.digit_dedup_ttl_sec - dt_sec).max(0.0);
                if self.digit_dedup_ttl_sec == 0.0 {
                    self.clear_digit_dedup();
                }
            }
        }
    }

    fn clear_digit_dedup(&mut self) {
        self.suppress_next_text_digit = None;
        self.suppress_next_keydown_digit = None;
        self.digit_dedup_ttl_sec = 0.0;
    }

    pub fn insert_str(&mut self, fragment: &str) {
        if fragment.is_empty() {
            return;
        }
        let byte_idx = self.char_to_byte_index(self.cursor_chars);
        self.text.insert_str(byte_idx, fragment);
        self.cursor_chars += fragment.chars().count();
    }

    pub fn backspace(&mut self) -> bool {
        if self.cursor_chars == 0 || self.text.is_empty() {
            return false;
        }
        let end_byte = self.char_to_byte_index(self.cursor_chars);
        let start_byte = self.char_to_byte_index(self.cursor_chars - 1);
        self.text.replace_range(start_byte..end_byte, "");
        self.cursor_chars -= 1;
        true
    }

    pub fn delete_forward(&mut self) -> bool {
        let total = self.text.chars().count();
        if self.cursor_chars >= total {
            return false;
        }
        let start_byte = self.char_to_byte_index(self.cursor_chars);
        let end_byte = self.char_to_byte_index(self.cursor_chars + 1);
        self.text.replace_range(start_byte..end_byte, "");
        true
    }

    pub fn clear(&mut self) -> bool {
        if self.text.is_empty() {
            return false;
        }
        self.text.clear();
        self.cursor_chars = 0;
        true
    }

    fn char_to_byte_index(&self, char_idx: usize) -> usize {
        self.text
            .char_indices()
            .nth(char_idx)
            .map(|(idx, _)| idx)
            .unwrap_or(self.text.len())
    }

    pub fn layout_keys(&self) -> Vec<KeyCapLayout> {
        let pad_x = 24.0;
        let pad_y = 20.0;
        let preview_h = if self.show_preview_bar { 64.0 } else { 0.0 };
        let preview_gap = if self.show_preview_bar { 16.0 } else { 0.0 };

        let inner_x = self.bounds.x + pad_x;
        let inner_w = (self.bounds.w - pad_x * 2.0).max(200.0);
        let keys_top = self.bounds.y + pad_y + preview_h + preview_gap;
        let keys_h = (self.bounds.bottom() - pad_y - keys_top).max(160.0);

        let has_url_row = self.purpose == KeyboardPurpose::ServerUrl;
        let total_rows = 5 + usize::from(has_url_row);
        let row_gap = 10.0;
        let key_h =
            ((keys_h - row_gap * ((total_rows - 1) as f32)) / (total_rows as f32)).max(38.0);
        let col_gap = 10.0;

        let mut out = Vec::with_capacity(56);
        let mut next_row_idx = 0usize;

        if has_url_row {
            let y = keys_top + (next_row_idx as f32) * (key_h + row_gap);
            let count = URL_QUICK_TOKENS.len();
            let kw = (inner_w - col_gap * ((count - 1) as f32)) / (count as f32);
            for (col, token) in URL_QUICK_TOKENS.iter().enumerate() {
                out.push(KeyCapLayout {
                    row: next_row_idx,
                    col,
                    rect: UiRect::new(inner_x + (col as f32) * (kw + col_gap), y, kw, key_h),
                    label: token,
                    action: KeyCapAction::Insert(token),
                    span: 1.0,
                });
            }
            next_row_idx += 1;
        }

        let char_rows = match self.layer {
            KeyboardLayer::Lower => &LOWER_ROWS,
            KeyboardLayer::Upper => &UPPER_ROWS,
            KeyboardLayer::Symbols => &SYMBOL_ROWS,
        };

        for row_chars in char_rows {
            let y = keys_top + (next_row_idx as f32) * (key_h + row_gap);
            let count = row_chars.len();
            let kw = (inner_w - col_gap * ((count - 1) as f32)) / (count as f32);
            for (col, label) in row_chars.iter().enumerate() {
                out.push(KeyCapLayout {
                    row: next_row_idx,
                    col,
                    rect: UiRect::new(inner_x + (col as f32) * (kw + col_gap), y, kw, key_h),
                    label,
                    action: KeyCapAction::Insert(label),
                    span: 1.0,
                });
            }
            next_row_idx += 1;
        }

        let shift_label = match self.layer {
            KeyboardLayer::Upper => "ABC",
            _ => "Aa",
        };
        let sym_label = match self.layer {
            KeyboardLayer::Symbols => "abc",
            _ => "#+=",
        };

        let mut bottom_specs: Vec<(&'static str, KeyCapAction, f32)> = vec![
            (shift_label, KeyCapAction::ToggleShift, 1.5),
            (sym_label, KeyCapAction::ToggleSymbols, 1.5),
            ("Space", KeyCapAction::Space, 3.6),
            ("<", KeyCapAction::CursorLeft, 1.0),
            (">", KeyCapAction::CursorRight, 1.0),
            ("Bksp", KeyCapAction::Backspace, 1.6),
            ("Clear", KeyCapAction::Clear, 1.5),
        ];
        if self.purpose == KeyboardPurpose::Password {
            let reveal_lbl = if self.reveal_password { "Hide" } else { "Show" };
            bottom_specs.push((reveal_lbl, KeyCapAction::ToggleRevealPassword, 1.5));
        } else {
            bottom_specs.push(("OS Key", KeyCapAction::OpenSystemKeyboard, 1.6));
        }
        bottom_specs.push((self.purpose.submit_label(), KeyCapAction::Submit, 2.4));

        let y = keys_top + (next_row_idx as f32) * (key_h + row_gap);
        let total_span: f32 = bottom_specs.iter().map(|s| s.2).sum();
        let usable_w = (inner_w - col_gap * ((bottom_specs.len() - 1) as f32)).max(120.0);
        let mut cursor_x = inner_x;
        for (col, (label, action, span)) in bottom_specs.into_iter().enumerate() {
            let kw = usable_w * (span / total_span);
            out.push(KeyCapLayout {
                row: next_row_idx,
                col,
                rect: UiRect::new(cursor_x, y, kw, key_h),
                label,
                action,
                span,
            });
            cursor_x += kw + col_gap;
        }

        out
    }

    fn row_count(&self) -> usize {
        5 + usize::from(self.purpose == KeyboardPurpose::ServerUrl)
    }

    fn clamp_focus_to_layout(&mut self, keys: &[KeyCapLayout]) {
        let max_row = self.row_count().saturating_sub(1);
        self.focused_row = self.focused_row.min(max_row);
        let row_max_col = keys
            .iter()
            .filter(|k| k.row == self.focused_row)
            .map(|k| k.col)
            .max()
            .unwrap_or(0);
        self.focused_col = self.focused_col.min(row_max_col);
    }

    fn move_vertical(&mut self, delta_row: isize, keys: &[KeyCapLayout]) -> KeyboardEvent {
        let total_rows = self.row_count() as isize;
        let current_center_x = self.preferred_center_x.unwrap_or_else(|| {
            keys.iter()
                .find(|k| k.row == self.focused_row && k.col == self.focused_col)
                .map(|k| k.rect.center().0)
                .unwrap_or(self.bounds.center().0)
        });

        let target_row = (self.focused_row as isize) + delta_row;
        if target_row < 0 {
            return if self.trap_vertical_focus {
                KeyboardEvent::Consumed
            } else {
                KeyboardEvent::FocusExitedTop
            };
        }
        if target_row >= total_rows {
            return if self.trap_vertical_focus {
                KeyboardEvent::Consumed
            } else {
                KeyboardEvent::FocusExitedBottom
            };
        }

        let next_row = target_row as usize;
        if let Some(best) = keys.iter().filter(|k| k.row == next_row).min_by(|a, b| {
            let da = (a.rect.center().0 - current_center_x).abs();
            let db = (b.rect.center().0 - current_center_x).abs();
            da.partial_cmp(&db).unwrap_or(std::cmp::Ordering::Equal)
        }) {
            self.focused_row = next_row;
            self.focused_col = best.col;
            self.preferred_center_x = Some(current_center_x);
            self.focus_anim = 0.25;
        }
        KeyboardEvent::Consumed
    }

    fn activate_action(&mut self, action: KeyCapAction) -> KeyboardEvent {
        self.caret_blink_sec = 0.0;
        match action {
            KeyCapAction::Space => {
                self.insert_str(" ");
                KeyboardEvent::Changed(self.text.clone())
            }
            KeyCapAction::Insert(s) => {
                self.insert_str(s);
                KeyboardEvent::Changed(self.text.clone())
            }
            KeyCapAction::ToggleShift => {
                self.layer = match self.layer {
                    KeyboardLayer::Lower => KeyboardLayer::Upper,
                    KeyboardLayer::Upper => KeyboardLayer::Lower,
                    KeyboardLayer::Symbols => KeyboardLayer::Lower,
                };
                KeyboardEvent::Consumed
            }
            KeyCapAction::ToggleSymbols => {
                self.layer = match self.layer {
                    KeyboardLayer::Symbols => KeyboardLayer::Lower,
                    _ => KeyboardLayer::Symbols,
                };
                KeyboardEvent::Consumed
            }
            KeyCapAction::CursorLeft => {
                self.cursor_chars = self.cursor_chars.saturating_sub(1);
                KeyboardEvent::Consumed
            }
            KeyCapAction::CursorRight => {
                let total = self.text.chars().count();
                if self.cursor_chars < total {
                    self.cursor_chars += 1;
                }
                KeyboardEvent::Consumed
            }
            KeyCapAction::Backspace => {
                if self.backspace() {
                    KeyboardEvent::Changed(self.text.clone())
                } else {
                    KeyboardEvent::Consumed
                }
            }
            KeyCapAction::Clear => {
                if self.clear() {
                    KeyboardEvent::Changed(self.text.clone())
                } else {
                    KeyboardEvent::Consumed
                }
            }
            KeyCapAction::ToggleRevealPassword => {
                self.reveal_password = !self.reveal_password;
                KeyboardEvent::Consumed
            }
            KeyCapAction::OpenSystemKeyboard => KeyboardEvent::RequestPlatformInput {
                initial_text: self.text.clone(),
                hint: self.hint.clone(),
                secret: self.purpose == KeyboardPurpose::Password,
            },
            KeyCapAction::Submit => KeyboardEvent::Submitted(self.text.clone()),
        }
    }

    pub fn hit_test_key(&self, x: f32, y: f32) -> Option<(usize, usize)> {
        if !self.bounds.contains(x, y) {
            return None;
        }
        self.layout_keys()
            .into_iter()
            .find(|k| k.rect.contains(x, y))
            .map(|k| (k.row, k.col))
    }

    pub fn handle_input(&mut self, event: &InputEvent) -> KeyboardEvent {
        let keys = self.layout_keys();
        self.clamp_focus_to_layout(&keys);

        match event {
            InputEvent::KeyDown { key, .. } => {
                let dedup_char = key
                    .digit_value()
                    .map(|d| char::from(b'0' + d))
                    .or_else(|| (*key == KeyCode::Space).then_some(' '));
                if let Some(ch) = dedup_char {
                    if self.suppress_next_keydown_digit.take() == Some(ch) {
                        self.digit_dedup_ttl_sec = 0.0;
                        return KeyboardEvent::Consumed;
                    }
                    self.suppress_next_text_digit = Some(ch);
                    self.digit_dedup_ttl_sec = 0.10;
                    let mut buf = [0u8; 4];
                    self.insert_str(ch.encode_utf8(&mut buf));
                    self.caret_blink_sec = 0.0;
                    return KeyboardEvent::Changed(self.text.clone());
                }
                self.clear_digit_dedup();

                match key {
                    KeyCode::Back => KeyboardEvent::Cancelled,
                    KeyCode::Backspace | KeyCode::Red | KeyCode::Rewind => {
                        if self.backspace() {
                            self.caret_blink_sec = 0.0;
                            KeyboardEvent::Changed(self.text.clone())
                        } else {
                            KeyboardEvent::Consumed
                        }
                    }
                    KeyCode::Delete => {
                        if self.delete_forward() {
                            self.caret_blink_sec = 0.0;
                            KeyboardEvent::Changed(self.text.clone())
                        } else {
                            KeyboardEvent::Consumed
                        }
                    }
                    KeyCode::Yellow | KeyCode::FastForward => {
                        self.activate_action(KeyCapAction::Space)
                    }
                    KeyCode::Blue => self.activate_action(KeyCapAction::Clear),
                    KeyCode::Play | KeyCode::PlayPause => {
                        self.activate_action(KeyCapAction::Submit)
                    }
                    KeyCode::Left => {
                        let row_len = keys.iter().filter(|k| k.row == self.focused_row).count();
                        if row_len > 0 {
                            self.focused_col = if self.focused_col > 0 {
                                self.focused_col - 1
                            } else {
                                row_len - 1
                            };
                            self.preferred_center_x = None;
                            self.focus_anim = 0.25;
                        }
                        KeyboardEvent::Consumed
                    }
                    KeyCode::Right => {
                        let row_len = keys.iter().filter(|k| k.row == self.focused_row).count();
                        if row_len > 0 {
                            self.focused_col = (self.focused_col + 1) % row_len;
                            self.preferred_center_x = None;
                            self.focus_anim = 0.25;
                        }
                        KeyboardEvent::Consumed
                    }
                    KeyCode::Up => self.move_vertical(-1, &keys),
                    KeyCode::Down => self.move_vertical(1, &keys),
                    KeyCode::Ok => keys
                        .into_iter()
                        .find(|k| k.row == self.focused_row && k.col == self.focused_col)
                        .map_or(KeyboardEvent::Consumed, |k| self.activate_action(k.action)),
                    _ => KeyboardEvent::Ignored,
                }
            }
            InputEvent::TextInput { text } => {
                let sanitized: String = text.chars().filter(|c| !c.is_control()).collect();
                if sanitized.is_empty() {
                    return KeyboardEvent::Ignored;
                }
                let mut chars = sanitized.chars();
                if let (Some(ch), None) = (chars.next(), chars.next()) {
                    if ch.is_ascii_digit() || ch == ' ' {
                        if self.suppress_next_text_digit.take() == Some(ch) {
                            self.digit_dedup_ttl_sec = 0.0;
                            return KeyboardEvent::Consumed;
                        }
                        self.suppress_next_keydown_digit = Some(ch);
                        self.digit_dedup_ttl_sec = 0.10;
                    } else {
                        self.clear_digit_dedup();
                    }
                } else {
                    self.clear_digit_dedup();
                }
                self.insert_str(&sanitized);
                self.caret_blink_sec = 0.0;
                KeyboardEvent::Changed(self.text.clone())
            }
            InputEvent::PointerDown {
                button: PointerButton::Back,
                ..
            } => KeyboardEvent::Cancelled,
            InputEvent::PointerMove { x, y, .. } => {
                if let Some((row, col)) = keys
                    .iter()
                    .find(|k| k.rect.contains(*x, *y))
                    .map(|k| (k.row, k.col))
                {
                    if (self.focused_row, self.focused_col) != (row, col) {
                        self.focused_row = row;
                        self.focused_col = col;
                        self.preferred_center_x = None;
                        self.focus_anim = 0.35;
                    }
                    KeyboardEvent::Consumed
                } else {
                    KeyboardEvent::Ignored
                }
            }
            InputEvent::PointerDown {
                x,
                y,
                button: PointerButton::Primary,
            } => {
                if let Some(found) = keys.into_iter().find(|k| k.rect.contains(*x, *y)) {
                    self.focused_row = found.row;
                    self.focused_col = found.col;
                    self.preferred_center_x = None;
                    self.focus_anim = 1.0;
                    self.activate_action(found.action)
                } else if self.bounds.contains(*x, *y) {
                    KeyboardEvent::Consumed
                } else if self.trap_vertical_focus {
                    KeyboardEvent::Cancelled
                } else {
                    KeyboardEvent::Ignored
                }
            }
            _ => KeyboardEvent::Ignored,
        }
    }

    pub fn render(&self, canvas: &mut dyn ScreenCanvas, has_focus: bool) {
        canvas.draw_quad(
            self.bounds,
            QuadStyle::solid(TvColors::BG_SURFACE, 10.0)
                .with_border(1.5, TvColors::DIVIDER)
                .with_shadow(18.0, UiColor::rgba(0, 0, 0, 140)),
        );

        let pad_x = 24.0;
        let pad_y = 20.0;

        let mut preview_label: Option<((f32, f32), String, TextStyle)> = None;
        if self.show_preview_bar {
            let preview_rect = UiRect::new(
                self.bounds.x + pad_x,
                self.bounds.y + pad_y,
                (self.bounds.w - pad_x * 2.0).max(160.0),
                64.0,
            );
            canvas.draw_quad(
                preview_rect,
                QuadStyle::solid(TvColors::BG_CANVAS, 6.0).with_border(
                    2.0,
                    if has_focus {
                        TvColors::ACCENT
                    } else {
                        TvColors::DIVIDER
                    },
                ),
            );

            let display_str = if self.is_masked() {
                "*".repeat(self.text.chars().count())
            } else {
                self.text.clone()
            };

            let text_x = preview_rect.x + 18.0;
            let text_y = preview_rect.y + 18.0;
            let max_text_w = (preview_rect.w - 36.0).max(60.0);

            let (visible_text, caret_offset) = if display_str.is_empty() {
                (String::new(), 0.0)
            } else {
                let chars: Vec<char> = display_str.chars().collect();
                let cursor = self.cursor_chars.min(chars.len());
                let full_w = canvas.measure_text(&display_str, 21.0, FontWeight::Medium);
                if full_w <= max_text_w {
                    let prefix: String = chars[..cursor].iter().collect();
                    let w = canvas
                        .measure_text(&prefix, 21.0, FontWeight::Medium)
                        .min(max_text_w);
                    (display_str, w)
                } else {
                    let mut start = cursor;
                    while start > 0 {
                        let cand: String = chars[(start - 1)..cursor].iter().collect();
                        if canvas.measure_text(&cand, 21.0, FontWeight::Medium) > max_text_w - 8.0 {
                            break;
                        }
                        start -= 1;
                    }
                    let mut end = cursor;
                    while end < chars.len() {
                        let cand: String = chars[start..=end].iter().collect();
                        if canvas.measure_text(&cand, 21.0, FontWeight::Medium) > max_text_w {
                            break;
                        }
                        end += 1;
                    }
                    let prefix: String = chars[start..cursor].iter().collect();
                    let w = canvas
                        .measure_text(&prefix, 21.0, FontWeight::Medium)
                        .min(max_text_w);
                    let window: String = chars[start..end].iter().collect();
                    (window, w)
                }
            };

            if has_focus && self.caret_blink_sec < 0.58 {
                canvas.draw_quad(
                    UiRect::new(
                        text_x + caret_offset + 1.0,
                        preview_rect.y + 15.0,
                        2.5,
                        34.0,
                    ),
                    QuadStyle::solid(TvColors::ACCENT, 1.0),
                );
            }

            if visible_text.is_empty() {
                preview_label = Some((
                    (text_x, text_y),
                    self.hint.clone(),
                    TextStyle::new(20.0, TvColors::TEXT_MUTED, FontWeight::Regular)
                        .with_max_width(max_text_w),
                ));
            } else {
                preview_label = Some((
                    (text_x, text_y),
                    visible_text,
                    TextStyle::new(21.0, TvColors::TEXT_PRIMARY, FontWeight::Medium)
                        .with_max_width(max_text_w),
                ));
            }
        }

        let keys = self.layout_keys();
        let focus_eased = ease_out_cubic(self.focus_anim);

        // Pass 1: emit all keycap SDF quads in a single batch.
        for key in &keys {
            let is_focused =
                has_focus && key.row == self.focused_row && key.col == self.focused_col;
            let is_submit = matches!(key.action, KeyCapAction::Submit);
            let scale = if is_focused {
                1.0 + 0.05 * focus_eased
            } else {
                1.0
            };
            let rect = key.rect.scaled_from_center(scale);

            let fill = if is_focused {
                TvColors::BG_CARD.lerp(TvColors::ACCENT, focus_eased)
            } else if is_submit {
                TvColors::ACCENT_DARK
            } else {
                TvColors::BG_CARD
            };

            let quad_style = if is_focused {
                QuadStyle::solid(fill, 6.0)
                    .with_border(2.0, TvColors::TEXT_PRIMARY.with_alpha(0.30 * focus_eased))
                    .with_shadow(8.0 * focus_eased, TvColors::ACCENT.with_alpha(0.32))
            } else {
                QuadStyle::solid(fill, 6.0).with_border(1.0, TvColors::DIVIDER)
            };
            canvas.draw_quad(rect, quad_style);
        }

        // Pass 2: emit preview text and all keycap glyph-atlas labels in a single batch.
        if let Some((pos, text, style)) = preview_label {
            canvas.draw_text(pos, &text, style);
        }

        for key in &keys {
            let is_focused =
                has_focus && key.row == self.focused_row && key.col == self.focused_col;
            let is_submit = matches!(key.action, KeyCapAction::Submit);
            let scale = if is_focused {
                1.0 + 0.05 * focus_eased
            } else {
                1.0
            };
            let rect = key.rect.scaled_from_center(scale);
            let fg = if is_focused {
                TvColors::TEXT_PRIMARY.lerp(TvColors::ACCENT_CONTRAST, focus_eased)
            } else {
                TvColors::TEXT_PRIMARY
            };
            let font_size = if key.label.len() > 4 { 16.5 } else { 19.0 };
            let (cx, cy) = rect.center();
            canvas.draw_text(
                (cx, cy - font_size * 0.62),
                key.label,
                TextStyle::new(
                    font_size,
                    fg,
                    if is_focused || is_submit {
                        FontWeight::Bold
                    } else {
                        FontWeight::Medium
                    },
                )
                .with_align(TextAlign::Center)
                .with_max_width((rect.w - 8.0).max(16.0)),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key_down(key: KeyCode) -> InputEvent {
        InputEvent::KeyDown { key, repeat: false }
    }

    fn click_key(kb: &mut OnScreenKeyboard, pred: impl Fn(&KeyCapLayout) -> bool) -> KeyboardEvent {
        let key = kb
            .layout_keys()
            .into_iter()
            .find(pred)
            .expect("key missing");
        let (x, y) = key.rect.center();
        kb.handle_input(&InputEvent::PointerDown {
            x,
            y,
            button: PointerButton::Primary,
        })
    }

    #[test]
    fn url_keyboard_supports_quick_tokens_dpad_and_pointer_hit_testing() {
        let mut kb = OnScreenKeyboard::new(
            KeyboardPurpose::ServerUrl,
            "http://192.168.1.50:8096",
            UiRect::new(300.0, 300.0, 1320.0, 480.0),
        );

        assert_eq!(kb.focused_key(), (0, 0));
        assert_eq!(
            kb.handle_input(&key_down(KeyCode::Ok)),
            KeyboardEvent::Changed("http://".to_string())
        );
        assert_eq!(
            kb.handle_input(&key_down(KeyCode::Digit1)),
            KeyboardEvent::Changed("http://1".to_string())
        );
        assert_eq!(
            click_key(&mut kb, |k| matches!(k.action, KeyCapAction::Submit)),
            KeyboardEvent::Submitted("http://1".to_string())
        );
    }

    #[test]
    fn password_keyboard_masks_preview_and_toggles_reveal() {
        let mut kb = OnScreenKeyboard::new(
            KeyboardPurpose::Password,
            "Password",
            UiRect::new(300.0, 300.0, 1320.0, 440.0),
        );
        assert!(kb.is_masked());
        let _ = kb.handle_input(&InputEvent::TextInput {
            text: "s3cr3t!".to_string(),
        });
        assert_eq!(kb.text(), "s3cr3t!");

        assert_eq!(
            click_key(&mut kb, |k| matches!(
                k.action,
                KeyCapAction::ToggleRevealPassword
            )),
            KeyboardEvent::Consumed
        );
        assert!(!kb.is_masked());

        let mut recorder = DrawCommandList::new();
        kb.render(&mut recorder, true);
        assert!(!recorder.commands().is_empty());
    }

    #[test]
    fn keyboard_deduplicates_physical_digits_and_space_and_tracks_evicted_images() {
        let mut kb = OnScreenKeyboard::new(
            KeyboardPurpose::ServerUrl,
            "http://192.168.1.50:8096",
            UiRect::new(300.0, 300.0, 1320.0, 480.0),
        );
        for (k, t) in [
            (KeyCode::Digit1, "1"),
            (KeyCode::Digit1, "1"),
            (KeyCode::Space, " "),
        ] {
            let _ = kb.handle_input(&key_down(k));
            let _ = kb.handle_input(&InputEvent::TextInput {
                text: t.to_string(),
            });
        }
        assert_eq!(kb.text(), "11 ");

        let mut tracker = RequestedImageTracker::with_capacity(16);
        assert!(tracker.mark_if_new("poster:1"));
        assert!(!tracker.mark_if_new("poster:1"));
        tracker.retain(|k| k != "poster:1");
        assert!(tracker.mark_if_new("poster:1"));
    }

    #[test]
    fn symbol_layer_has_all_digits_and_keyboard_batches_quads_before_text() {
        let mut kb = OnScreenKeyboard::new(
            KeyboardPurpose::Search,
            "Search",
            UiRect::new(300.0, 260.0, 1300.0, 400.0),
        );
        assert_eq!(
            click_key(&mut kb, |k| matches!(k.action, KeyCapAction::ToggleSymbols)),
            KeyboardEvent::Consumed
        );
        let labels: Vec<&str> = kb.layout_keys().into_iter().map(|k| k.label).collect();
        for d in ["0", "1", "2", "3", "4", "5", "6", "7", "8", "9"] {
            assert!(labels.contains(&d));
        }

        let mut recorder = DrawCommandList::new();
        kb.render(&mut recorder, true);
        let first_text = recorder
            .commands()
            .iter()
            .position(|c| matches!(c, DrawCommand::Text { .. }))
            .expect("expected text commands");
        assert!(recorder.commands()[first_text..]
            .iter()
            .all(|c| matches!(c, DrawCommand::Text { .. })));
    }
}
