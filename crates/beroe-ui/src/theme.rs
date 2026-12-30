//! Jellyfin TV theme tokens, layout metrics, and animation curves (`1920x1080`, `1em = 18px`).

use beroe_models::CardAspect;

use crate::{LOGICAL_CANVAS_HEIGHT, LOGICAL_CANVAS_WIDTH};

pub const BASE_EM_PX: f32 = 18.0;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Color {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Color {
    pub const fn new(r: f32, g: f32, b: f32, a: f32) -> Self {
        Self { r, g, b, a }
    }

    pub const fn from_rgb_hex(rgb: u32) -> Self {
        let r = ((rgb >> 16) & 0xFF) as u8;
        let g = ((rgb >> 8) & 0xFF) as u8;
        let b = (rgb & 0xFF) as u8;
        Self::from_rgba8(r, g, b, 255)
    }

    pub const fn from_rgba8(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self {
            r: r as f32 / 255.0,
            g: g as f32 / 255.0,
            b: b as f32 / 255.0,
            a: a as f32 / 255.0,
        }
    }

    pub const fn from_rgba_array(rgba: [u8; 4]) -> Self {
        Self::from_rgba8(rgba[0], rgba[1], rgba[2], rgba[3])
    }

    pub const fn with_alpha(self, alpha: f32) -> Self {
        Self {
            r: self.r,
            g: self.g,
            b: self.b,
            a: alpha,
        }
    }

    #[inline]
    pub fn scale_alpha(self, factor: f32) -> Self {
        Self {
            r: self.r,
            g: self.g,
            b: self.b,
            a: (self.a * factor).clamp(0.0, 1.0),
        }
    }

    #[inline]
    pub fn lerp(self, other: Self, t: f32) -> Self {
        let u = t.clamp(0.0, 1.0);
        Self {
            r: self.r + (other.r - self.r) * u,
            g: self.g + (other.g - self.g) * u,
            b: self.b + (other.b - self.b) * u,
            a: self.a + (other.a - self.a) * u,
        }
    }

    #[inline]
    pub const fn to_array(self) -> [f32; 4] {
        [self.r, self.g, self.b, self.a]
    }

    #[inline]
    pub fn to_rgba8(self) -> [u8; 4] {
        [
            (self.r.clamp(0.0, 1.0) * 255.0).round() as u8,
            (self.g.clamp(0.0, 1.0) * 255.0).round() as u8,
            (self.b.clamp(0.0, 1.0) * 255.0).round() as u8,
            (self.a.clamp(0.0, 1.0) * 255.0).round() as u8,
        ]
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, width: f32, height: f32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    pub const fn full_hd_canvas() -> Self {
        Self::new(
            0.0,
            0.0,
            LOGICAL_CANVAS_WIDTH as f32,
            LOGICAL_CANVAS_HEIGHT as f32,
        )
    }

    #[inline]
    pub const fn right(&self) -> f32 {
        self.x + self.width
    }

    #[inline]
    pub const fn bottom(&self) -> f32 {
        self.y + self.height
    }

    #[inline]
    pub fn center(&self) -> (f32, f32) {
        (self.x + self.width * 0.5, self.y + self.height * 0.5)
    }

    #[inline]
    pub fn is_non_empty(&self) -> bool {
        self.width > 0.0 && self.height > 0.0
    }

    #[inline]
    pub fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x && px <= self.right() && py >= self.y && py <= self.bottom()
    }

    #[inline]
    pub fn inset(&self, pad: f32) -> Self {
        Self {
            x: self.x + pad,
            y: self.y + pad,
            width: (self.width - pad * 2.0).max(0.0),
            height: (self.height - pad * 2.0).max(0.0),
        }
    }

    #[inline]
    pub fn expand(&self, pad: f32) -> Self {
        Self {
            x: self.x - pad,
            y: self.y - pad,
            width: (self.width + pad * 2.0).max(0.0),
            height: (self.height + pad * 2.0).max(0.0),
        }
    }

    #[inline]
    pub fn scaled_from_center(&self, scale: f32) -> Self {
        let (cx, cy) = self.center();
        let w = (self.width * scale).max(0.0);
        let h = (self.height * scale).max(0.0);
        Self {
            x: cx - w * 0.5,
            y: cy - h * 0.5,
            width: w,
            height: h,
        }
    }

    #[inline]
    pub fn intersect(&self, other: &Self) -> Self {
        let x0 = self.x.max(other.x);
        let y0 = self.y.max(other.y);
        let x1 = self.right().min(other.right());
        let y1 = self.bottom().min(other.bottom());
        Self {
            x: x0,
            y: y0,
            width: (x1 - x0).max(0.0),
            height: (y1 - y0).max(0.0),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LinearGradient {
    pub start_color: Color,
    pub end_color: Color,
    pub direction: [f32; 2],
}

impl LinearGradient {
    pub const fn solid(color: Color) -> Self {
        Self {
            start_color: color,
            end_color: color,
            direction: [0.0, 0.0],
        }
    }

    pub const fn top_to_bottom(top: Color, bottom: Color) -> Self {
        Self {
            start_color: top,
            end_color: bottom,
            direction: [0.0, 1.0],
        }
    }

    pub const fn bottom_to_top(bottom: Color, top: Color) -> Self {
        Self {
            start_color: bottom,
            end_color: top,
            direction: [0.0, -1.0],
        }
    }

    pub const fn left_to_right(left: Color, right: Color) -> Self {
        Self {
            start_color: left,
            end_color: right,
            direction: [1.0, 0.0],
        }
    }
}

pub mod palette {
    use super::{Color, LinearGradient};

    pub const TRANSPARENT: Color = Color::new(0.0, 0.0, 0.0, 0.0);
    pub const BG_CANVAS: Color = Color::from_rgb_hex(0x101010);
    pub const BG_DEFAULT: Color = BG_CANVAS;
    pub const BG_PAPER: Color = Color::from_rgb_hex(0x202020);
    pub const BG_CARD_SURFACE: Color = Color::from_rgb_hex(0x1C1C1E);
    pub const BG_CARD_ELEVATED: Color = Color::from_rgb_hex(0x242428);
    pub const BG_CARD_FALLBACK: Color = Color::from_rgb_hex(0x242424);
    pub const BG_RAISED_BUTTON: Color = Color::from_rgb_hex(0x424242);
    pub const BG_RAISED_BUTTON_HOVER: Color = Color::from_rgb_hex(0x616161);
    pub const BG_SKIP_PILL: Color = Color::from_rgb_hex(0x303030);
    pub const BG_BUBBLE: Color = Color::from_rgb_hex(0x282828);

    pub const ACCENT_PRIMARY: Color = Color::from_rgb_hex(0x00A4DC);
    pub const ACCENT_DARK: Color = Color::from_rgb_hex(0x00729A);
    pub const ACCENT_GLOW: Color = Color::new(0.0, 164.0 / 255.0, 220.0 / 255.0, 0.45);
    pub const ACCENT_CONTRAST: Color = Color::new(0.0, 0.0, 0.0, 0.87);
    pub const ICON_HALO: Color = Color::new(0.0, 164.0 / 255.0, 220.0 / 255.0, 0.20);

    pub const TEXT_PRIMARY: Color = Color::from_rgb_hex(0xFFFFFF);
    pub const TEXT_SKIP_PILL: Color = Color::new(1.0, 1.0, 1.0, 0.87);
    pub const TEXT_SECONDARY: Color = Color::new(1.0, 1.0, 1.0, 0.70);
    pub const TEXT_MUTED: Color = Color::new(1.0, 1.0, 1.0, 0.50);

    pub const DIVIDER: Color = Color::new(1.0, 1.0, 1.0, 0.12);
    pub const ACTION_HOVER: Color = Color::new(1.0, 1.0, 1.0, 0.08);
    pub const PROGRESS_TRACK: Color = Color::new(0.0, 0.0, 0.0, 0.50);
    pub const CHAPTER_TICK_UNWATCHED: Color = Color::new(1.0, 1.0, 1.0, 0.30);
    pub const CARD_SHADOW: Color = Color::new(0.0, 0.0, 0.0, 0.37);

    pub const STAR_RATING: Color = Color::from_rgb_hex(0xF2B01E);
    pub const ERROR_MAIN: Color = Color::from_rgb_hex(0xC62828);
    pub const FAVORITE_TINT: Color = Color::from_rgb_hex(0xD15353);
    pub const INFO_BANNER: Color = Color::from_rgb_hex(0x0288D1);

    pub const BACKDROP_SCRIM: Color = Color::new(16.0 / 255.0, 16.0 / 255.0, 16.0 / 255.0, 0.86);
    pub const OSD_SCRIM_OPAQUE: Color = Color::new(16.0 / 255.0, 16.0 / 255.0, 16.0 / 255.0, 0.75);
    pub const OSD_SCRIM_CLEAR: Color = Color::new(16.0 / 255.0, 16.0 / 255.0, 16.0 / 255.0, 0.0);

    pub const OSD_TOP_GRADIENT: LinearGradient =
        LinearGradient::top_to_bottom(OSD_SCRIM_OPAQUE, OSD_SCRIM_CLEAR);
    pub const OSD_BOTTOM_GRADIENT: LinearGradient =
        LinearGradient::bottom_to_top(OSD_SCRIM_OPAQUE, OSD_SCRIM_CLEAR);

    pub const CARD_PROCEDURAL_FALLBACKS: [Color; 5] = [
        Color::from_rgb_hex(0x00455C),
        Color::from_rgb_hex(0x44BAE1),
        Color::from_rgb_hex(0x00A4DB),
        Color::from_rgb_hex(0x1C4C5C),
        Color::from_rgb_hex(0x007EA8),
    ];

    pub fn procedural_card_color(seed: &str) -> Color {
        let mut hash: u32 = 2_166_136_261;
        for byte in seed.bytes() {
            hash ^= u32::from(byte);
            hash = hash.wrapping_mul(16_777_619);
        }
        CARD_PROCEDURAL_FALLBACKS[(hash as usize) % CARD_PROCEDURAL_FALLBACKS.len()]
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TypographyScale {
    pub base_em_px: f32,
    pub line_height_multiplier: f32,
    pub hero_title_px: f32,
    pub section_title_px: f32,
    pub skip_pill_px: f32,
    pub subtitle_osd_px: f32,
    pub body_px: f32,
    pub card_secondary_px: f32,
    pub alpha_picker_px: f32,
    pub detail_button_px: f32,
    pub badge_px: f32,
    pub quick_connect_code_px: f32,
}

impl TypographyScale {
    pub const TV_1080P: Self = Self {
        base_em_px: BASE_EM_PX,
        line_height_multiplier: 1.35,
        hero_title_px: 34.0,
        section_title_px: 26.0,
        skip_pill_px: 21.6,
        subtitle_osd_px: 32.0,
        body_px: 18.0,
        card_secondary_px: 15.5,
        alpha_picker_px: 15.5,
        detail_button_px: 14.5,
        badge_px: 13.5,
        quick_connect_code_px: 54.0,
    };

    #[inline]
    pub fn line_height(&self, px_size: f32) -> f32 {
        px_size * self.line_height_multiplier
    }
}

impl Default for TypographyScale {
    fn default() -> Self {
        Self::TV_1080P
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CardMetrics {
    pub portrait_carousel_width_px: f32,
    pub thumb_carousel_width_px: f32,
    pub square_carousel_width_px: f32,
    pub corner_radius_px: f32,
    pub focus_ring_radius_px: f32,
    pub focus_border_width_px: f32,
    pub focus_glow_radius_px: f32,
    pub focus_scale: f32,
    pub card_margin_px: f32,
    pub row_scale_padding_px: f32,
    pub shadow_offset_y_px: f32,
    pub shadow_blur_px: f32,
    pub shadow_alpha: f32,
    pub progress_bar_height_px: f32,
    pub badge_diameter_px: f32,
    pub badge_inset_px: f32,
}

impl CardMetrics {
    pub const TV_1080P: Self = Self {
        portrait_carousel_width_px: 300.0,
        thumb_carousel_width_px: 451.0,
        square_carousel_width_px: 300.0,
        corner_radius_px: 4.0,
        focus_ring_radius_px: 12.6,
        focus_border_width_px: 3.5,
        focus_glow_radius_px: 9.0,
        focus_scale: 1.07,
        card_margin_px: 7.2,
        row_scale_padding_px: 27.0,
        shadow_offset_y_px: 1.3,
        shadow_blur_px: 5.0,
        shadow_alpha: 0.37,
        progress_bar_height_px: 4.5,
        badge_diameter_px: 28.0,
        badge_inset_px: 8.0,
    };

    #[inline]
    pub const fn aspect_ratio(aspect: CardAspect) -> f32 {
        aspect.width_over_height()
    }

    #[inline]
    pub const fn grid_columns(aspect: CardAspect) -> usize {
        aspect.tv_grid_columns()
    }

    #[inline]
    pub fn carousel_card_size(&self, aspect: CardAspect) -> (f32, f32) {
        let w = match aspect {
            CardAspect::Poster2x3 => self.portrait_carousel_width_px,
            CardAspect::Thumb16x9 => self.thumb_carousel_width_px,
            CardAspect::Square1x1 => self.square_carousel_width_px,
        };
        let h = (w / aspect.width_over_height()).round();
        (w, h)
    }

    #[inline]
    pub fn grid_card_size(&self, aspect: CardAspect, available_width: f32) -> (f32, f32) {
        let cols = aspect.tv_grid_columns().max(1) as f32;
        let gap = self.card_margin_px * 2.0;
        let total_gaps = gap * (cols - 1.0);
        let w = ((available_width - total_gaps) / cols).max(1.0);
        let h = (w / aspect.width_over_height()).round();
        (w, h)
    }
}

impl Default for CardMetrics {
    fn default() -> Self {
        Self::TV_1080P
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct JellyfinTvTheme {
    pub typography: TypographyScale,
    pub cards: CardMetrics,
}

impl JellyfinTvTheme {
    pub const TV_1080P: Self = Self {
        typography: TypographyScale::TV_1080P,
        cards: CardMetrics::TV_1080P,
    };
}

#[inline]
pub fn cubic_ease_out(t: f32) -> f32 {
    let clamped = t.clamp(0.0, 1.0);
    let inv = 1.0 - clamped;
    1.0 - inv * inv * inv
}

#[inline]
pub fn smooth_step(edge0: f32, edge1: f32, x: f32) -> f32 {
    if (edge1 - edge0).abs() <= f32::EPSILON {
        return if x >= edge1 { 1.0 } else { 0.0 };
    }
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

pub const FOCUS_ANIMATION_DURATION_SECS: f32 = 0.200;
pub const POSTER_FADE_IN_DURATION_SECS: f32 = 0.180;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FocusAnimator {
    progress: f32,
    focused: bool,
    duration_secs: f32,
    max_scale: f32,
}

impl Default for FocusAnimator {
    fn default() -> Self {
        Self::new(false)
    }
}

impl FocusAnimator {
    pub const fn new(focused: bool) -> Self {
        Self {
            progress: if focused { 1.0 } else { 0.0 },
            focused,
            duration_secs: FOCUS_ANIMATION_DURATION_SECS,
            max_scale: CardMetrics::TV_1080P.focus_scale,
        }
    }

    #[inline]
    pub fn set_focused(&mut self, focused: bool) {
        self.focused = focused;
    }

    #[inline]
    pub const fn is_focused(&self) -> bool {
        self.focused
    }

    pub fn tick(&mut self, dt_secs: f32) -> bool {
        let dt = dt_secs.max(0.0);
        let step = if self.duration_secs > 0.0 {
            dt / self.duration_secs
        } else {
            1.0
        };
        let before = self.progress;
        if self.focused {
            self.progress = (self.progress + step).min(1.0);
        } else {
            self.progress = (self.progress - step).max(0.0);
        }
        (self.progress - before).abs() > 1e-5 && self.is_animating()
    }

    #[inline]
    pub fn is_animating(&self) -> bool {
        if self.focused {
            self.progress < 1.0 - 1e-4
        } else {
            self.progress > 1e-4
        }
    }

    #[inline]
    pub fn eased_factor(&self) -> f32 {
        if self.focused {
            cubic_ease_out(self.progress)
        } else {
            1.0 - cubic_ease_out(1.0 - self.progress)
        }
    }

    #[inline]
    pub fn current_scale(&self) -> f32 {
        1.0 + (self.max_scale - 1.0) * self.eased_factor()
    }

    #[inline]
    pub fn ring_alpha(&self) -> f32 {
        self.eased_factor()
    }
}

/// Critically-damped harmonic oscillator (`zeta = 1.0`) for scroll offsets.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpringScroller {
    position: f32,
    velocity: f32,
    target: f32,
    omega: f32,
}

impl Default for SpringScroller {
    fn default() -> Self {
        Self::new(0.0)
    }
}

impl SpringScroller {
    pub const DEFAULT_OMEGA: f32 = 20.0;
    pub const SAFE_ZONE_MIN_RATIO: f32 = 0.10;
    pub const SAFE_ZONE_MAX_RATIO: f32 = 0.85;

    pub const fn new(initial_offset: f32) -> Self {
        Self {
            position: initial_offset,
            velocity: 0.0,
            target: initial_offset,
            omega: Self::DEFAULT_OMEGA,
        }
    }

    pub fn with_omega(initial_offset: f32, omega: f32) -> Self {
        Self {
            position: initial_offset,
            velocity: 0.0,
            target: initial_offset,
            omega: omega.max(1.0),
        }
    }

    #[inline]
    pub const fn position(&self) -> f32 {
        self.position
    }

    #[inline]
    pub const fn target(&self) -> f32 {
        self.target
    }

    #[inline]
    pub fn set_target(&mut self, target: f32) {
        self.target = target;
    }

    #[inline]
    pub fn snap_to(&mut self, offset: f32) {
        self.position = offset;
        self.target = offset;
        self.velocity = 0.0;
    }

    pub fn ensure_in_safe_zone(
        &mut self,
        item_start: f32,
        item_size: f32,
        viewport_size: f32,
        content_size: f32,
    ) {
        let max_scroll = (content_size - viewport_size).max(0.0);
        let safe_min = viewport_size * Self::SAFE_ZONE_MIN_RATIO;
        let safe_max = viewport_size * Self::SAFE_ZONE_MAX_RATIO;

        let view_start = item_start - self.target;
        let view_end = view_start + item_size;

        let mut next_target = self.target;
        if view_start < safe_min {
            next_target = item_start - safe_min;
        } else if view_end > safe_max {
            next_target = (item_start + item_size) - safe_max;
        }

        if next_target < safe_min * 0.5 {
            next_target = 0.0;
        }

        self.target = next_target.clamp(0.0, max_scroll);
    }

    #[inline]
    pub fn is_animating(&self) -> bool {
        (self.target - self.position).abs() > 0.25 || self.velocity.abs() > 1.0
    }

    pub fn tick(&mut self, dt_secs: f32) -> f32 {
        let dt = dt_secs.max(0.0);
        if dt == 0.0 {
            return self.position;
        }

        let x0 = self.position - self.target;
        let v0 = self.velocity;
        let w = self.omega;
        let exp_term = (-w * dt).exp();

        let c1 = x0;
        let c2 = v0 + w * x0;

        self.position = self.target + (c1 + c2 * dt) * exp_term;
        self.velocity = (c2 - w * (c1 + c2 * dt)) * exp_term;

        if !self.is_animating() {
            self.position = self.target;
            self.velocity = 0.0;
        }
        self.position
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn palette_tokens_match_tv_spec() {
        for (color, expected) in [
            (palette::BG_CANVAS, [0x10, 0x10, 0x10, 0xFF]),
            (palette::BG_PAPER, [0x20, 0x20, 0x20, 0xFF]),
            (palette::BG_CARD_SURFACE, [0x1C, 0x1C, 0x1E, 0xFF]),
            (palette::BG_CARD_ELEVATED, [0x24, 0x24, 0x28, 0xFF]),
            (palette::ACCENT_PRIMARY, [0x00, 0xA4, 0xDC, 0xFF]),
            (palette::STAR_RATING, [0xF2, 0xB0, 0x1E, 0xFF]),
            (palette::FAVORITE_TINT, [0xD1, 0x53, 0x53, 0xFF]),
        ] {
            assert_eq!(color.to_rgba8(), expected);
        }
    }

    #[test]
    fn card_aspect_dimensions_match_1080p_carousel_and_grid_layout() {
        let cards = CardMetrics::TV_1080P;
        for (aspect, size, cols) in [
            (CardAspect::Poster2x3, (300.0, 450.0), 6),
            (CardAspect::Thumb16x9, (451.0, 254.0), 4),
            (CardAspect::Square1x1, (300.0, 300.0), 6),
        ] {
            assert_eq!(cards.carousel_card_size(aspect), size);
            assert_eq!(CardMetrics::grid_columns(aspect), cols);
        }
    }

    #[test]
    fn focus_animator_reaches_1_07x_over_200ms_cubic_ease_out() {
        let mut anim = FocusAnimator::new(false);
        assert!((anim.current_scale() - 1.0).abs() < 1e-6);

        anim.set_focused(true);
        assert!(anim.tick(0.100));
        assert!((anim.current_scale() - 1.06125).abs() < 1e-4);

        anim.tick(0.100);
        assert!(!anim.is_animating());
        assert!((anim.current_scale() - 1.07).abs() < 1e-5);
        assert!((anim.ring_alpha() - 1.0).abs() < 1e-5);
    }

    #[test]
    fn spring_scroller_converges_without_overshoot_and_enforces_safe_zone() {
        let mut scroller = SpringScroller::new(0.0);
        scroller.ensure_in_safe_zone(1800.0, 300.0, 1920.0, 5000.0);
        assert!((scroller.target() - 468.0).abs() < 1e-3);

        for _ in 0..60 {
            let pos = scroller.tick(1.0 / 60.0);
            assert!(pos <= scroller.target() + 1e-3);
        }
        assert!((scroller.position() - 468.0).abs() < 0.5);
    }
}
