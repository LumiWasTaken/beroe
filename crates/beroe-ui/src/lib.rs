use std::collections::{HashMap, VecDeque};

pub use beroe_backend as backend;
pub use beroe_models as models;

use beroe_backend::{
    InputEvent, KeyCode, PlayerEvent, PointerButton, PointerIdleTracker, RenderMode, VideoRect,
};
use beroe_models::{
    AppAction, AuthSession, CollectionType, CoreEvent, DecodedImageBitmap, DecodedImageFormat,
    HomeFeed, ItemDetailBundle, LibraryQuery, LibraryView, MediaItemKind, PlaybackPlan,
    SavedAccountsState, SearchResults, ServerEndpoint, SubtitleTrackData, UserSettings,
};

pub mod render;
pub mod screens;
pub mod theme;

pub use render::{
    brand_mark_rgba64, BatchRenderer, CardDrawParams, FontWeight, FrameConfig, FrameStats, GlApi,
    GlError, GlFlavor, SdfRectSpec, TextAlign, TextRenderer, TextureCache, TextureHandle,
    UiRenderer, UvRect, BRAND_MARK_CACHE_KEY, BRAND_MARK_SIZE, PLAYBACK_TEXTURE_FLOOR_BYTES,
    TV_TEXTURE_VRAM_BUDGET_BYTES,
};
pub use screens::header::{
    paint_beroe_brand_mark, paint_jellyfin_brand_mark, BRAND_LOGO_CACHE_KEY,
};
pub use screens::{
    DetailScreen, HomeScreen, LibraryScreen, OnboardingScreen, OnboardingStep, PlayerOsd,
    ScreenCanvas, SearchScreen, SettingsRowId, SettingsScreen, TopHeaderBar,
};
pub use theme::{
    palette, CardMetrics, Color, FocusAnimator, JellyfinTvTheme, LinearGradient, Rect,
    SpringScroller, TypographyScale, BASE_EM_PX,
};

use screens::keyboard::{
    paint_tv_button, step_focus_progress, FontWeight as CanvasFontWeight, QuadStyle,
    TextAlign as CanvasTextAlign, TextStyle, TvColors, UiColor, UiRect, LOGICAL_HEIGHT,
    LOGICAL_WIDTH,
};
use screens::{
    DetailFocusSnapshot, DetailNavSignal, HeaderTabId, HomeFocusSnapshot, HomeNavSignal,
    LibraryFocusSnapshot, LibraryNavSignal, PlayerNavSignal, SearchFocusSnapshot, SearchNavSignal,
    SettingsNavSignal, SEARCH_DEBOUNCE_SEC,
};

pub type GlRenderer = UiRenderer;
pub const LOGICAL_CANVAS_WIDTH: u32 = 1920;
pub const LOGICAL_CANVAS_HEIGHT: u32 = 1080;

const ERROR_TOAST_DURATION_SEC: f32 = 4.5;
const IN_FLIGHT_IMAGE_TTL_SEC: f32 = 15.0;
const MAX_ROUTE_STACK_DEPTH: usize = 12;

#[allow(dead_code)]
trait ScreenActivityFallback {
    fn is_scrolling(&self) -> bool {
        false
    }

    fn is_animating(&self) -> bool {
        false
    }

    fn has_visual_activity(&self) -> bool {
        false
    }
}

impl ScreenActivityFallback for OnboardingScreen {
    fn has_visual_activity(&self) -> bool {
        self.is_text_input_active() || self.step() == OnboardingStep::QuickConnect
    }
}
impl ScreenActivityFallback for HomeScreen {}
impl ScreenActivityFallback for LibraryScreen {}
impl ScreenActivityFallback for DetailScreen {}
impl ScreenActivityFallback for SearchScreen {
    fn has_visual_activity(&self) -> bool {
        self.is_searching() || self.is_text_input_active()
    }
}
impl ScreenActivityFallback for SettingsScreen {
    fn has_visual_activity(&self) -> bool {
        self.is_modal_open()
    }
}
impl ScreenActivityFallback for PlayerOsd {
    fn has_visual_activity(&self) -> bool {
        true
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ScreenId {
    Onboarding,
    Home,
    Library,
    Search,
    Detail,
    Player,
    Settings,
}

#[derive(Clone, Debug)]
enum RouteEntry {
    Onboarding,
    Home {
        saved_focus: Option<HomeFocusSnapshot>,
    },
    Library {
        screen: Box<LibraryScreen>,
        saved_focus: Option<LibraryFocusSnapshot>,
    },
    Search {
        screen: Box<SearchScreen>,
        saved_focus: Option<SearchFocusSnapshot>,
    },
    Detail {
        screen: Box<DetailScreen>,
        saved_focus: Option<DetailFocusSnapshot>,
    },
    Player {
        screen: Box<PlayerOsd>,
    },
    Settings {
        screen: Box<SettingsScreen>,
    },
}

impl RouteEntry {
    const fn id(&self) -> ScreenId {
        match self {
            Self::Onboarding => ScreenId::Onboarding,
            Self::Home { .. } => ScreenId::Home,
            Self::Library { .. } => ScreenId::Library,
            Self::Search { .. } => ScreenId::Search,
            Self::Detail { .. } => ScreenId::Detail,
            Self::Player { .. } => ScreenId::Player,
            Self::Settings { .. } => ScreenId::Settings,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum UserMenuItem {
    SwitchUser,
    SwitchServer,
    Settings,
    SignOut,
}

impl UserMenuItem {
    const ALL: [Self; 4] = [
        Self::SwitchUser,
        Self::SwitchServer,
        Self::Settings,
        Self::SignOut,
    ];

    const fn label(self) -> &'static str {
        match self {
            Self::SwitchUser => "Switch User",
            Self::SwitchServer => "Switch Server",
            Self::Settings => "Settings",
            Self::SignOut => "Sign Out",
        }
    }
}

#[derive(Clone, Copy, Debug)]
enum RouterSignal {
    Back,
    Home { favorites: bool },
    Search,
    Settings { focus_row: Option<SettingsRowId> },
    UserMenu,
    ExitPrompt,
}

impl From<HomeNavSignal> for RouterSignal {
    fn from(s: HomeNavSignal) -> Self {
        match s {
            HomeNavSignal::OpenSearch => Self::Search,
            HomeNavSignal::OpenSettings => Self::Settings { focus_row: None },
            HomeNavSignal::OpenUserMenu => Self::UserMenu,
            HomeNavSignal::RequestExitPrompt => Self::ExitPrompt,
        }
    }
}

impl From<LibraryNavSignal> for RouterSignal {
    fn from(s: LibraryNavSignal) -> Self {
        match s {
            LibraryNavSignal::NavigateBack => Self::Back,
            LibraryNavSignal::JumpToHome { favorites_tab } => Self::Home {
                favorites: favorites_tab,
            },
            LibraryNavSignal::OpenSearch => Self::Search,
            LibraryNavSignal::OpenSettings => Self::Settings { focus_row: None },
            LibraryNavSignal::OpenUserMenu => Self::UserMenu,
        }
    }
}

impl From<DetailNavSignal> for RouterSignal {
    fn from(s: DetailNavSignal) -> Self {
        match s {
            DetailNavSignal::NavigateBack => Self::Back,
            DetailNavSignal::JumpToHome { favorites_tab } => Self::Home {
                favorites: favorites_tab,
            },
            DetailNavSignal::OpenSearch => Self::Search,
            DetailNavSignal::OpenSettings => Self::Settings { focus_row: None },
            DetailNavSignal::OpenUserMenu => Self::UserMenu,
        }
    }
}

impl From<SearchNavSignal> for RouterSignal {
    fn from(s: SearchNavSignal) -> Self {
        match s {
            SearchNavSignal::NavigateBack => Self::Back,
            SearchNavSignal::JumpToHome { favorites_tab } => Self::Home {
                favorites: favorites_tab,
            },
            SearchNavSignal::OpenSettings => Self::Settings { focus_row: None },
            SearchNavSignal::OpenUserMenu => Self::UserMenu,
        }
    }
}

impl From<PlayerNavSignal> for RouterSignal {
    fn from(PlayerNavSignal::NavigateBack: PlayerNavSignal) -> Self {
        Self::Back
    }
}

impl From<SettingsNavSignal> for RouterSignal {
    fn from(s: SettingsNavSignal) -> Self {
        #[allow(unreachable_patterns, clippy::match_wildcard_for_single_variants)]
        match s {
            SettingsNavSignal::NavigateBack => Self::Back,
            SettingsNavSignal::JumpToHome { favorites_tab } => Self::Home {
                favorites: favorites_tab,
            },
            SettingsNavSignal::OpenSearch => Self::Search,
            _ => Self::UserMenu,
        }
    }
}

pub struct GlScreenCanvas<'a> {
    renderer: &'a mut UiRenderer,
}

impl<'a> GlScreenCanvas<'a> {
    pub fn new(renderer: &'a mut UiRenderer) -> Self {
        Self { renderer }
    }
}

#[inline]
const fn to_theme_rect(r: UiRect) -> Rect {
    Rect::new(r.x, r.y, r.w, r.h)
}

#[inline]
const fn to_theme_color(c: UiColor) -> Color {
    Color::from_rgba8(c.r, c.g, c.b, c.a)
}

#[inline]
const fn to_render_weight(w: CanvasFontWeight) -> FontWeight {
    match w {
        CanvasFontWeight::Regular => FontWeight::Regular,
        CanvasFontWeight::Medium => FontWeight::Medium,
        CanvasFontWeight::Bold => FontWeight::Bold,
    }
}

#[inline]
const fn to_render_align(a: CanvasTextAlign) -> TextAlign {
    match a {
        CanvasTextAlign::Left => TextAlign::Left,
        CanvasTextAlign::Center => TextAlign::Center,
        CanvasTextAlign::Right => TextAlign::Right,
    }
}

#[inline]
pub fn cover_uv_rect(tex_w: u32, tex_h: u32, rect_w: f32, rect_h: f32) -> UvRect {
    if (tex_w <= 2 && tex_h <= 2)
        || tex_w == 0
        || tex_h == 0
        || !(rect_w > 0.0 && rect_h > 0.0 && rect_w.is_finite() && rect_h.is_finite())
    {
        return UvRect::FULL;
    }
    let tex_aspect = (tex_w as f32) / (tex_h.max(1) as f32);
    let rect_aspect = rect_w / rect_h.max(1e-4);
    if (tex_aspect - rect_aspect).abs() <= 1e-4 {
        UvRect::FULL
    } else if tex_aspect > rect_aspect {
        let vis_u = (rect_aspect / tex_aspect).clamp(0.0, 1.0);
        let pad_u = (1.0 - vis_u) * 0.5;
        UvRect::new(pad_u, 0.0, 1.0 - pad_u, 1.0)
    } else {
        let vis_v = (tex_aspect / rect_aspect).clamp(0.0, 1.0);
        let pad_v = (1.0 - vis_v) * 0.5;
        UvRect::new(0.0, pad_v, 1.0, 1.0 - pad_v)
    }
}

#[inline]
pub fn contain_rect_left(bounds: UiRect, tex_w: u32, tex_h: u32) -> UiRect {
    if tex_w == 0
        || tex_h == 0
        || !(bounds.w > 0.0 && bounds.h > 0.0 && bounds.w.is_finite() && bounds.h.is_finite())
    {
        return bounds;
    }
    let tex_aspect = (tex_w as f32) / (tex_h.max(1) as f32);
    let box_aspect = bounds.w / bounds.h.max(1e-4);
    if (tex_aspect - box_aspect).abs() <= 1e-4 {
        bounds
    } else if tex_aspect > box_aspect {
        let fit_h = (bounds.w / tex_aspect).clamp(1.0, bounds.h);
        UiRect::new(
            bounds.x,
            bounds.y + (bounds.h - fit_h) * 0.5,
            bounds.w,
            fit_h,
        )
    } else {
        let fit_w = (bounds.h * tex_aspect).clamp(1.0, bounds.w);
        UiRect::new(bounds.x, bounds.y, fit_w, bounds.h)
    }
}

#[inline]
fn is_brand_mark_key(cache_key: &str) -> bool {
    matches!(cache_key, BRAND_MARK_CACHE_KEY | BRAND_LOGO_CACHE_KEY)
}

#[inline]
fn is_logo_contain_key(cache_key: &str) -> bool {
    cache_key.contains(":Logo:") || cache_key.starts_with("logo:")
}

impl GlScreenCanvas<'_> {
    pub fn draw_image_contain(
        &mut self,
        rect: UiRect,
        cache_key: &str,
        radius: f32,
        alpha: f32,
    ) -> bool {
        if is_brand_mark_key(cache_key) {
            return self.draw_image(rect, cache_key, radius, alpha);
        }
        let Some(h) = self.renderer.textures.get(cache_key) else {
            return false;
        };
        let a = (alpha * h.alpha).clamp(0.0, 1.0);
        if a > 0.001 {
            let fitted = contain_rect_left(rect, h.width, h.height);
            self.renderer.batch.draw_textured_quad_with_format(
                &self.renderer.gl,
                to_theme_rect(fitted),
                UvRect::FULL,
                h.texture_id,
                Color::new(1.0, 1.0, 1.0, a),
                radius,
                false,
            );
        }
        true
    }
}

impl ScreenCanvas for GlScreenCanvas<'_> {
    fn draw_quad(&mut self, rect: UiRect, style: QuadStyle) {
        if !self.renderer.batch.is_video_active()
            && rect.x <= 0.0
            && rect.y <= 0.0
            && rect.w >= LOGICAL_WIDTH
            && rect.h >= LOGICAL_HEIGHT
            && style.fill == TvColors::BG_CANVAS
            && style.border_width <= 0.001
            && style.shadow_blur <= 0.01
            && style.radius <= 0.05
        {
            // begin_frame already cleared the framebuffer to BG_CANVAS.
            return;
        }
        let has_glow = style.shadow_blur > 0.01
            && style.shadow_color.a > 0
            && (style.shadow_color.r > 0 || style.shadow_color.g > 0 || style.shadow_color.b > 0);
        let has_shadow = style.shadow_blur > 0.01 && style.shadow_color.a > 0 && !has_glow;
        let has_border = style.border_width > 0.001 && style.border_color.a > 0;
        let distinct_glow_and_border = has_glow
            && has_border
            && (style.border_color.r != style.shadow_color.r
                || style.border_color.g != style.shadow_color.g
                || style.border_color.b != style.shadow_color.b);

        if distinct_glow_and_border {
            let glow_spec = SdfRectSpec {
                rect: to_theme_rect(rect),
                fill: LinearGradient::solid(palette::TRANSPARENT),
                corner_radius: style.radius,
                border_width: 0.0,
                border_color: to_theme_color(style.shadow_color),
                glow_radius: style.shadow_blur,
                shadow_offset_y: 0.0,
                shadow_blur: 0.0,
                shadow_alpha: 0.0,
            };
            self.renderer
                .batch
                .draw_sdf_rect(&self.renderer.gl, &glow_spec);
        }

        let border_color = if has_border {
            to_theme_color(style.border_color)
        } else if has_glow {
            to_theme_color(style.shadow_color)
        } else {
            palette::TRANSPARENT
        };
        let spec = SdfRectSpec {
            rect: to_theme_rect(rect),
            fill: LinearGradient::solid(to_theme_color(style.fill)),
            corner_radius: style.radius,
            border_width: style.border_width,
            border_color,
            glow_radius: if has_glow && !distinct_glow_and_border {
                style.shadow_blur
            } else {
                0.0
            },
            shadow_offset_y: if has_shadow {
                CardMetrics::TV_1080P.shadow_offset_y_px
            } else {
                0.0
            },
            shadow_blur: if has_shadow { style.shadow_blur } else { 0.0 },
            shadow_alpha: if has_shadow {
                f32::from(style.shadow_color.a) / 255.0
            } else {
                0.0
            },
        };
        self.renderer.batch.draw_sdf_rect(&self.renderer.gl, &spec);
    }

    fn draw_gradient(
        &mut self,
        rect: UiRect,
        start: UiColor,
        end: UiColor,
        vertical: bool,
        radius: f32,
    ) {
        let (s, e) = (to_theme_color(start), to_theme_color(end));
        let grad = if vertical {
            LinearGradient::top_to_bottom(s, e)
        } else {
            LinearGradient::left_to_right(s, e)
        };
        self.renderer.batch.draw_linear_gradient(
            &self.renderer.gl,
            to_theme_rect(rect),
            grad,
            radius,
        );
    }

    fn draw_image(&mut self, rect: UiRect, cache_key: &str, radius: f32, alpha: f32) -> bool {
        if is_brand_mark_key(cache_key) {
            let a = alpha.clamp(0.0, 1.0);
            if a > 0.001 {
                self.renderer.batch.draw_textured_quad_with_format(
                    &self.renderer.gl,
                    to_theme_rect(rect),
                    UvRect::FULL,
                    self.renderer.batch.brand_mark_texture_id(),
                    Color::new(1.0, 1.0, 1.0, a),
                    radius,
                    false,
                );
            }
            return true;
        }
        let Some(h) = self.renderer.textures.get(cache_key) else {
            return false;
        };
        let a = (alpha * h.alpha).clamp(0.0, 1.0);
        if a > 0.001 {
            let (draw_rect, uv, opaque) = if is_logo_contain_key(cache_key) {
                (
                    to_theme_rect(contain_rect_left(rect, h.width, h.height)),
                    UvRect::FULL,
                    false,
                )
            } else {
                (
                    to_theme_rect(rect),
                    cover_uv_rect(h.width, h.height, rect.w, rect.h),
                    h.format == DecodedImageFormat::Rgb565,
                )
            };
            self.renderer.batch.draw_textured_quad_with_format(
                &self.renderer.gl,
                draw_rect,
                uv,
                h.texture_id,
                Color::new(1.0, 1.0, 1.0, a),
                radius,
                opaque,
            );
        }
        true
    }

    fn draw_image_tinted(
        &mut self,
        rect: UiRect,
        cache_key: &str,
        radius: f32,
        tint: UiColor,
    ) -> bool {
        if is_brand_mark_key(cache_key) {
            let mut c = to_theme_color(tint);
            c.a = c.a.clamp(0.0, 1.0);
            if c.a > 0.001 {
                self.renderer.batch.draw_textured_quad_with_format(
                    &self.renderer.gl,
                    to_theme_rect(rect),
                    UvRect::FULL,
                    self.renderer.batch.brand_mark_texture_id(),
                    c,
                    radius,
                    false,
                );
            }
            return true;
        }
        let Some(h) = self.renderer.textures.get(cache_key) else {
            return false;
        };
        let mut c = to_theme_color(tint);
        c.a = (c.a * h.alpha).clamp(0.0, 1.0);
        if c.a > 0.001 {
            let (draw_rect, uv, opaque) = if is_logo_contain_key(cache_key) {
                (
                    to_theme_rect(contain_rect_left(rect, h.width, h.height)),
                    UvRect::FULL,
                    false,
                )
            } else {
                (
                    to_theme_rect(rect),
                    cover_uv_rect(h.width, h.height, rect.w, rect.h),
                    h.format == DecodedImageFormat::Rgb565,
                )
            };
            self.renderer.batch.draw_textured_quad_with_format(
                &self.renderer.gl,
                draw_rect,
                uv,
                h.texture_id,
                c,
                radius,
                opaque,
            );
        }
        true
    }

    fn is_image_resident(&self, cache_key: &str) -> bool {
        is_brand_mark_key(cache_key) || self.renderer.textures.peek(cache_key).is_some()
    }

    fn draw_text(&mut self, pos: (f32, f32), text: &str, style: TextStyle) {
        if text.is_empty() || style.color.a == 0 {
            return;
        }
        let (weight, align, color) = (
            to_render_weight(style.weight),
            to_render_align(style.align),
            to_theme_color(style.color),
        );
        if style.max_lines > 1 {
            let max_w = style
                .max_width
                .unwrap_or((LOGICAL_WIDTH - pos.0).max(64.0))
                .max(1.0);
            let x = match align {
                TextAlign::Left => pos.0,
                TextAlign::Center => pos.0 - max_w * 0.5,
                TextAlign::Right => pos.0 - max_w,
            };
            let _ = self.renderer.text.draw_text_multiline(
                &self.renderer.gl,
                &mut self.renderer.batch,
                text,
                Rect::new(x, pos.1, max_w, 0.0),
                weight,
                style.size_px,
                TypographyScale::TV_1080P.line_height_multiplier,
                color,
                align,
                Some(style.max_lines),
            );
            return;
        }
        if let Some(w) = style.max_width {
            let max_w = w.max(1.0);
            let bx = match align {
                TextAlign::Left => pos.0,
                TextAlign::Center => pos.0 - max_w * 0.5,
                TextAlign::Right => pos.0 - max_w,
            };
            let _ = self.renderer.text.draw_text_ellipsis(
                &self.renderer.gl,
                &mut self.renderer.batch,
                text,
                Rect::new(bx, pos.1, max_w, style.size_px.max(1.0)),
                weight,
                style.size_px,
                color,
                align,
            );
            return;
        }
        let clean_owned: String;
        let line = if text.bytes().any(|b| b == b'\n' || b == b'\r') {
            clean_owned = text
                .chars()
                .map(|c| if c == '\n' || c == '\r' { ' ' } else { c })
                .collect();
            clean_owned.as_str()
        } else {
            text
        };
        if line.is_empty() {
            return;
        }
        let draw_x = match align {
            TextAlign::Left => pos.0,
            TextAlign::Center => {
                pos.0
                    - self
                        .renderer
                        .text
                        .measure_line(line, weight, style.size_px)
                        .width
                        * 0.5
            }
            TextAlign::Right => {
                pos.0
                    - self
                        .renderer
                        .text
                        .measure_line(line, weight, style.size_px)
                        .width
            }
        };
        let _ = self.renderer.text.draw_text_line(
            &self.renderer.gl,
            &mut self.renderer.batch,
            line,
            (draw_x, pos.1),
            weight,
            style.size_px,
            color,
        );
    }

    fn push_clip(&mut self, rect: UiRect) {
        self.renderer
            .batch
            .push_clip_rect(&self.renderer.gl, to_theme_rect(rect));
    }

    fn pop_clip(&mut self) {
        self.renderer.batch.pop_clip_rect(&self.renderer.gl);
    }

    fn measure_text(&self, text: &str, size_px: f32, weight: CanvasFontWeight) -> f32 {
        self.renderer
            .text
            .measure_line(text, to_render_weight(weight), size_px)
            .width
    }
}

macro_rules! impl_top_screen_accessors {
    ($(($ref_fn:ident, $mut_fn:ident, $variant:ident, $ty:ty)),+ $(,)?) => {
        $(
            pub fn $ref_fn(&self) -> Option<&$ty> {
                match self.route_stack.last() {
                    Some(RouteEntry::$variant { screen, .. }) => Some(screen),
                    _ => None,
                }
            }
            pub fn $mut_fn(&mut self) -> Option<&mut $ty> {
                match self.route_stack.last_mut() {
                    Some(RouteEntry::$variant { screen, .. }) => Some(screen),
                    _ => None,
                }
            }
        )+
    };
}

#[derive(Debug)]
pub struct UiApp {
    renderer: UiRenderer,
    settings: UserSettings,
    session: Option<AuthSession>,
    onboarding: OnboardingScreen,
    home: HomeScreen,
    route_stack: Vec<RouteEntry>,
    cached_suggestions: Vec<String>,
    in_flight_images: HashMap<String, f32>,
    outbox: VecDeque<AppAction>,
    pointer_tracker: PointerIdleTracker,
    render_mode: RenderMode,
    video_rect: Option<VideoRect>,
    pending_frame_dt: f32,
    onboarding_busy: bool,
    user_menu_open: bool,
    user_menu_index: usize,
    user_menu_anims: [f32; 4],
    exit_prompt_open: bool,
    exit_confirm_focused: bool,
    exit_cancel_anim: f32,
    exit_confirm_anim: f32,
    error_toast: Option<(String, f32)>,
}

impl UiApp {
    pub fn new(mut renderer: UiRenderer, settings: UserSettings) -> Self {
        renderer.textures.set_max_vram_bytes(
            &renderer.gl,
            settings
                .texture_cache_max_bytes
                .min(TV_TEXTURE_VRAM_BUDGET_BYTES),
        );
        let mut home = HomeScreen::new();
        home.apply_settings(&settings);
        Self {
            renderer,
            settings,
            session: None,
            onboarding: OnboardingScreen::new(),
            home,
            route_stack: vec![RouteEntry::Onboarding],
            cached_suggestions: Vec::new(),
            in_flight_images: HashMap::with_capacity(64),
            outbox: VecDeque::with_capacity(32),
            pointer_tracker: PointerIdleTracker::default(),
            render_mode: RenderMode::OpenGlFramebuffer,
            video_rect: None,
            pending_frame_dt: 0.0,
            onboarding_busy: false,
            user_menu_open: false,
            user_menu_index: 0,
            user_menu_anims: [1.0, 0.0, 0.0, 0.0],
            exit_prompt_open: false,
            exit_confirm_focused: false,
            exit_cancel_anim: 1.0,
            exit_confirm_anim: 0.0,
            error_toast: None,
        }
    }

    pub fn load_with<F: FnMut(&str) -> *const std::ffi::c_void>(
        loader: F,
        settings: UserSettings,
    ) -> Result<Self, GlError> {
        let gl = GlApi::load_with(loader)?;
        let vram = settings
            .texture_cache_max_bytes
            .min(TV_TEXTURE_VRAM_BUDGET_BYTES);
        Ok(Self::new(UiRenderer::new(gl, vram)?, settings))
    }

    pub fn new_headless(settings: UserSettings) -> Result<Self, GlError> {
        let (gl, _) = GlApi::headless_mock(GlFlavor::Gles2);
        let vram = settings
            .texture_cache_max_bytes
            .min(TV_TEXTURE_VRAM_BUDGET_BYTES);
        Ok(Self::new(UiRenderer::new(gl, vram)?, settings))
    }

    pub fn bootstrap_saved_accounts(&mut self, saved: &SavedAccountsState) {
        let boot_actions = self.onboarding.bootstrap_from_saved(saved);
        if let Some(session) = saved.active_session().cloned() {
            let _ = self.onboarding.apply_event(&CoreEvent::ServersDiscovered {
                servers: Vec::new(),
            });
            self.onboarding_busy = false;
            self.push_action(AppAction::ResumeSession { session });
        } else {
            self.onboarding_busy = true;
            self.enqueue_actions(boot_actions);
        }
    }

    pub fn active_screen(&self) -> ScreenId {
        self.route_stack
            .last()
            .map_or(ScreenId::Onboarding, RouteEntry::id)
    }

    pub fn screen_stack(&self) -> Vec<ScreenId> {
        self.route_stack.iter().map(RouteEntry::id).collect()
    }

    pub fn stack_depth(&self) -> usize {
        self.route_stack.len()
    }

    pub const fn is_exit_prompt_open(&self) -> bool {
        self.exit_prompt_open
    }

    pub const fn is_user_menu_open(&self) -> bool {
        self.user_menu_open
    }

    pub fn open_user_menu(&mut self) {
        self.exit_prompt_open = false;
        self.user_menu_open = true;
        self.user_menu_index = 0;
        self.user_menu_anims = [1.0, 0.0, 0.0, 0.0];
    }

    pub fn is_text_input_active(&self) -> bool {
        match self.route_stack.last() {
            None | Some(RouteEntry::Onboarding) => self.onboarding.is_text_input_active(),
            Some(RouteEntry::Search { screen, .. }) => screen.is_text_input_active(),
            _ => false,
        }
    }

    pub fn error_toast(&self) -> Option<&str> {
        self.error_toast.as_ref().map(|(m, _)| m.as_str())
    }

    pub const fn renderer(&self) -> &UiRenderer {
        &self.renderer
    }

    pub fn renderer_mut(&mut self) -> &mut UiRenderer {
        &mut self.renderer
    }

    pub const fn textures(&self) -> &TextureCache {
        &self.renderer.textures
    }

    pub fn textures_mut(&mut self) -> &mut TextureCache {
        &mut self.renderer.textures
    }

    pub const fn settings(&self) -> &UserSettings {
        &self.settings
    }

    pub const fn session(&self) -> Option<&AuthSession> {
        self.session.as_ref()
    }

    pub fn set_render_mode(&mut self, mode: RenderMode) {
        self.render_mode = mode;
    }

    pub const fn render_mode(&self) -> RenderMode {
        self.render_mode
    }

    pub fn set_video_rect(&mut self, video_rect: Option<VideoRect>) {
        self.video_rect = video_rect;
    }

    pub const fn onboarding(&self) -> &OnboardingScreen {
        &self.onboarding
    }

    pub fn onboarding_mut(&mut self) -> &mut OnboardingScreen {
        &mut self.onboarding
    }

    pub const fn home(&self) -> &HomeScreen {
        &self.home
    }

    pub fn home_mut(&mut self) -> &mut HomeScreen {
        &mut self.home
    }

    impl_top_screen_accessors! {
        (active_library, active_library_mut, Library, LibraryScreen),
        (active_detail, active_detail_mut, Detail, DetailScreen),
        (active_search, active_search_mut, Search, SearchScreen),
        (active_player, active_player_mut, Player, PlayerOsd),
        (active_settings, active_settings_mut, Settings, SettingsScreen),
    }

    pub fn take_actions(&mut self) -> Vec<AppAction> {
        self.outbox.drain(..).collect()
    }

    pub fn poll_action(&mut self) -> Option<AppAction> {
        self.outbox.pop_front()
    }

    pub const fn pending_actions(&self) -> &VecDeque<AppAction> {
        &self.outbox
    }

    pub fn enqueue_decoded_image(&mut self, bitmap: DecodedImageBitmap) -> bool {
        self.in_flight_images.remove(&bitmap.cache_key);
        let accepted = self.renderer.textures.enqueue_decoded(bitmap);
        if !accepted {
            self.sync_image_trackers();
        }
        accepted
    }

    pub fn clear_in_flight_image(&mut self, cache_key: &str) {
        if self.in_flight_images.remove(cache_key).is_some() {
            self.sync_image_trackers();
        }
    }

    pub fn clear_textures(&mut self) {
        self.renderer.textures.clear(&self.renderer.gl);
        self.in_flight_images.clear();
        self.sync_image_trackers();
    }

    pub fn set_settings(&mut self, settings: UserSettings) {
        self.renderer.textures.set_max_vram_bytes(
            &self.renderer.gl,
            settings
                .texture_cache_max_bytes
                .min(TV_TEXTURE_VRAM_BUDGET_BYTES),
        );
        self.home.apply_settings(&settings);
        for entry in &mut self.route_stack {
            match entry {
                RouteEntry::Detail { screen, .. } => screen.apply_settings(&settings),
                RouteEntry::Search { screen, .. } => screen.apply_settings(&settings),
                RouteEntry::Player { screen } => screen.apply_settings(&settings),
                RouteEntry::Settings { screen } => screen.apply_settings(&settings),
                RouteEntry::Onboarding | RouteEntry::Home { .. } | RouteEntry::Library { .. } => {}
            }
        }
        self.settings = settings;
        self.sync_image_trackers();
    }

    pub fn set_session(&mut self, session: Option<AuthSession>) {
        self.exit_prompt_open = false;
        self.user_menu_open = false;
        self.clear_routes_stopping_player();
        self.in_flight_images.clear();
        self.session = session;
        self.home.set_session(self.session.as_ref());
        self.sync_image_trackers();
        self.route_stack.push(if self.session.is_some() {
            RouteEntry::Home { saved_focus: None }
        } else {
            RouteEntry::Onboarding
        });
    }

    pub fn set_home_feed(&mut self, feed: HomeFeed) {
        self.apply_event(&CoreEvent::HomeLoaded { feed });
    }

    pub fn set_favorites(&mut self, favorites: SearchResults) {
        self.apply_event(&CoreEvent::FavoritesLoaded { favorites });
    }

    pub fn open_library(&mut self, view: LibraryView) {
        if !view.id.is_empty()
            && self.active_library().is_some_and(|lib| {
                lib.view().id == view.id
                    && lib.query().genres.is_empty()
                    && lib.query().tags.is_empty()
            })
        {
            return;
        }
        let is_folder = matches!(view.collection_type, CollectionType::Folders);
        let is_boxset = matches!(
            &view.collection_type,
            CollectionType::Other(s) if s.eq_ignore_ascii_case("boxset")
        );
        let mut screen = LibraryScreen::new(view.clone());
        screen.set_session(self.session.as_ref());
        if (is_folder || is_boxset)
            && (screen.query().recursive
                || !screen.query().include_item_types.is_empty()
                || screen.query().folder_first != is_folder)
        {
            let mut snap = screen.capture_snapshot();
            snap.query.parent_id = (!view.id.trim().is_empty()).then(|| view.id.clone());
            snap.query.include_item_types.clear();
            snap.query.recursive = false;
            snap.query.folder_first = is_folder;
            screen.restore_snapshot(&snap);
        }
        let actions = screen.initial_load_actions();
        self.push_route(RouteEntry::Library {
            screen: Box::new(screen),
            saved_focus: None,
        });
        self.enqueue_actions(actions);
    }

    pub fn open_filtered_library(
        &mut self,
        parent_id: Option<String>,
        title: String,
        genre: Option<String>,
        tag: Option<String>,
        include_item_types: Vec<MediaItemKind>,
    ) {
        let clean_parent = parent_id
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let genres: Vec<String> = genre
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .into_iter()
            .collect();
        let tags: Vec<String> = tag
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .into_iter()
            .collect();
        if self.active_library().is_some_and(|lib| {
            lib.query().parent_id == clean_parent
                && lib.query().genres == genres
                && lib.query().tags == tags
                && lib.query().include_item_types == include_item_types
        }) {
            return;
        }
        let display_title = if !title.trim().is_empty() {
            title.trim().to_string()
        } else {
            genres
                .first()
                .or_else(|| tags.first())
                .cloned()
                .unwrap_or_else(|| "Library".to_string())
        };
        let collection_type = match include_item_types.as_slice() {
            [MediaItemKind::Movie] => CollectionType::Movies,
            [MediaItemKind::Series] => CollectionType::TvShows,
            [MediaItemKind::BoxSet] => CollectionType::BoxSets,
            [MediaItemKind::Episode] => CollectionType::HomeVideos,
            _ => CollectionType::Mixed,
        };
        let view = LibraryView {
            id: clean_parent.clone().unwrap_or_default(),
            name: display_title,
            collection_type,
            ..Default::default()
        };
        let mut screen = LibraryScreen::new(view);
        screen.set_session(self.session.as_ref());
        let mut snap = screen.capture_snapshot();
        snap.query = LibraryQuery {
            parent_id: clean_parent,
            include_item_types,
            genres,
            tags,
            recursive: true,
            limit: snap.query.limit,
            ..LibraryQuery::default()
        };
        screen.restore_snapshot(&snap);
        let actions = screen.initial_load_actions();
        self.push_route(RouteEntry::Library {
            screen: Box::new(screen),
            saved_focus: None,
        });
        self.enqueue_actions(actions);
    }

    pub fn open_detail(&mut self, item_id: impl Into<String>) {
        let id = item_id.into();
        self.push_detail_screen(&id);
        self.push_action(AppAction::OpenItemDetail { item_id: id });
    }

    pub fn open_detail_bundle(&mut self, bundle: ItemDetailBundle) {
        if !bundle.item.id.is_empty() {
            if let Some(existing) = self.active_detail_mut() {
                if existing.item_id() == bundle.item.id || existing.item_id().is_empty() {
                    let actions = existing.apply_event(&CoreEvent::ItemDetailLoaded {
                        detail: Box::new(bundle),
                    });
                    self.enqueue_actions(actions);
                    return;
                }
            }
        }
        let mut screen = DetailScreen::from_bundle(bundle);
        screen.set_session(self.session.as_ref());
        screen.apply_settings(&self.settings);
        self.push_route(RouteEntry::Detail {
            screen: Box::new(screen),
            saved_focus: None,
        });
    }

    pub fn open_search(&mut self) {
        if self.active_screen() == ScreenId::Search {
            return;
        }
        let mut screen = SearchScreen::new();
        screen.set_session(self.session.as_ref());
        screen.apply_settings(&self.settings);
        if !self.cached_suggestions.is_empty() {
            screen.set_suggestions(self.cached_suggestions.clone());
        }
        self.push_route(RouteEntry::Search {
            screen: Box::new(screen),
            saved_focus: None,
        });
    }

    pub fn open_settings_at(&mut self, focus_row: Option<SettingsRowId>) {
        if let Some(existing) = self.active_settings_mut() {
            if let Some(row) = focus_row {
                existing.focus_row(row);
            }
            return;
        }
        let mut screen = SettingsScreen::with_settings(self.settings.clone());
        screen.set_session(self.session.as_ref());
        if let Some(row) = focus_row {
            screen.focus_row(row);
        }
        self.push_route(RouteEntry::Settings {
            screen: Box::new(screen),
        });
    }

    pub fn open_settings(&mut self) {
        self.open_settings_at(None);
    }

    /// Trims resident UI textures to `PLAYBACK_TEXTURE_FLOOR_BYTES` before starting video decode.
    pub fn open_player(
        &mut self,
        plan: PlaybackPlan,
        external_subtitles: Option<SubtitleTrackData>,
    ) {
        let _ = self
            .renderer
            .textures
            .trim_to_bytes(&self.renderer.gl, PLAYBACK_TEXTURE_FLOOR_BYTES);
        self.sync_image_trackers();
        let settings_copy = self.settings.clone();
        if let Some(existing) = self.active_player_mut() {
            existing.apply_settings(&settings_copy);
            existing.set_plan(plan, external_subtitles);
            return;
        }
        let osd = PlayerOsd::from_plan(plan, external_subtitles, &settings_copy);
        self.push_route(RouteEntry::Player {
            screen: Box::new(osd),
        });
    }

    pub fn navigate_back(&mut self) -> bool {
        self.pop_route_internal(true)
    }

    pub fn apply_event(&mut self, event: &CoreEvent) {
        match event {
            CoreEvent::ImageDecoded { bitmap } => {
                let _ = self.enqueue_decoded_image(bitmap.clone());
            }
            CoreEvent::ServersDiscovered { .. }
            | CoreEvent::ServerConnected { .. }
            | CoreEvent::PublicUsersLoaded { .. }
            | CoreEvent::QuickConnectUpdated { .. }
            | CoreEvent::AccountsUpdated { .. } => {
                self.onboarding_busy = false;
                let actions = self.onboarding.apply_event(event);
                self.enqueue_actions(actions);
            }
            CoreEvent::Authenticated { session } => {
                self.onboarding_busy = false;
                if self.onboarding.active_server().is_none() && !session.server_url.is_empty() {
                    let mut srv = ServerEndpoint::new(&session.server_name, &session.server_url);
                    srv.id = (!session.server_id.is_empty()).then(|| session.server_id.clone());
                    let _ = self
                        .onboarding
                        .apply_event(&CoreEvent::ServerConnected { server: srv });
                }
                let actions = self.onboarding.apply_event(event);
                self.set_session(Some(session.clone()));
                self.enqueue_actions(actions);
                self.push_action(AppAction::LoadHome);
            }
            CoreEvent::SignedOut => {
                self.onboarding_busy = false;
                self.reset_to_onboarding(self.account_exit_step());
            }
            CoreEvent::HomeLoaded { feed } => {
                self.refresh_cached_suggestions(feed);
                let mut actions = self.home.apply_event(event);
                actions.extend(self.broadcast_to_routes(event));
                self.enqueue_actions(actions);
            }
            CoreEvent::FavoritesLoaded { .. } => {
                let actions = self.home.apply_event(event);
                self.enqueue_actions(actions);
            }
            CoreEvent::ItemDetailLoaded { detail } => {
                if detail.item.is_browsable_container()
                    && !detail.item.id.is_empty()
                    && self.session.is_some()
                    && !self.has_player_route()
                {
                    if self
                        .active_detail()
                        .is_some_and(|d| d.item_id() == detail.item.id || d.item_id().is_empty())
                    {
                        let _ = self.route_stack.pop();
                        self.restore_top_snapshot();
                    }
                    self.open_library(detail.item.to_library_view());
                    return;
                }
                let (mut matched, mut actions) = (false, Vec::new());
                for entry in &mut self.route_stack {
                    if let RouteEntry::Detail { screen, .. } = entry {
                        if screen.item_id() == detail.item.id || screen.item_id().is_empty() {
                            actions.extend(screen.apply_event(event));
                            matched = true;
                        }
                    }
                }
                if !matched && self.session.is_some() && !self.has_player_route() {
                    self.open_detail_bundle((**detail).clone());
                    if let Some(screen) = self.active_detail_mut() {
                        actions.extend(screen.tick(0.0));
                    }
                }
                self.enqueue_actions(actions);
            }
            CoreEvent::PlaybackPlanReady {
                plan,
                external_subtitles,
            } => {
                self.open_player((**plan).clone(), external_subtitles.clone());
            }
            CoreEvent::LibraryPageLoaded { page, .. } => {
                let mut actions = Vec::new();
                for entry in &mut self.route_stack {
                    if let RouteEntry::Library { screen, .. } = entry {
                        let was_empty = screen.total_item_count() == 0;
                        actions.extend(screen.apply_event(event));
                        if was_empty && page.start_index == 0 && screen.total_item_count() > 0 {
                            let snap = screen.capture_snapshot();
                            screen.restore_snapshot(&snap);
                        }
                    } else {
                        match entry {
                            RouteEntry::Detail { screen, .. } => {
                                actions.extend(screen.apply_event(event))
                            }
                            RouteEntry::Search { screen, .. } => {
                                actions.extend(screen.apply_event(event))
                            }
                            RouteEntry::Player { screen } => {
                                actions.extend(screen.apply_event(event))
                            }
                            RouteEntry::Settings { screen } => {
                                actions.extend(screen.apply_event(event))
                            }
                            RouteEntry::Onboarding
                            | RouteEntry::Home { .. }
                            | RouteEntry::Library { .. } => {}
                        }
                    }
                }
                self.enqueue_actions(actions);
            }
            CoreEvent::LibraryFiltersLoaded { .. }
            | CoreEvent::SeasonsLoaded { .. }
            | CoreEvent::SeasonEpisodesLoaded { .. }
            | CoreEvent::SearchResultsLoaded { .. }
            | CoreEvent::ExternalSubtitlesLoaded { .. } => {
                let actions = self.broadcast_to_routes(event);
                self.enqueue_actions(actions);
            }
            CoreEvent::ItemUserDataUpdated { .. } => {
                let mut actions = self.home.apply_event(event);
                actions.extend(self.broadcast_to_routes(event));
                self.enqueue_actions(actions);
            }
            CoreEvent::Error { context, message } => {
                log::warn!("ui core error ({context}): {message}");
                self.onboarding_busy = false;
                self.in_flight_images.clear();
                self.sync_image_trackers();
                if self.active_screen() == ScreenId::Onboarding {
                    let actions = self.onboarding.apply_event(event);
                    self.enqueue_actions(actions);
                } else {
                    let mut actions = self.home.apply_event(event);
                    actions.extend(self.broadcast_to_routes(event));
                    self.enqueue_actions(actions);
                    self.error_toast = Some((message.clone(), ERROR_TOAST_DURATION_SEC));
                    if self.active_player().is_some_and(|osd| osd.plan().is_none()) {
                        let _ = self.navigate_back();
                    }
                }
            }
        }
    }

    pub fn apply_player_event(&mut self, event: &PlayerEvent) {
        let ended = matches!(event, PlayerEvent::EndOfStream);
        let failure = match event {
            PlayerEvent::DecodeError {
                message,
                recoverable,
            } => Some((message.clone(), *recoverable)),
            PlayerEvent::Error { message } => Some((message.clone(), false)),
            _ => None,
        };
        if let Some((ref message, _)) = failure {
            log::warn!("video player error: {message}");
            self.error_toast = Some((message.clone(), ERROR_TOAST_DURATION_SEC));
        }

        let can_av1_fallback = self
            .active_player()
            .and_then(PlayerOsd::plan)
            .is_some_and(|plan| plan.allow_av1_fallback);

        if let Some(player) = self.active_player_mut() {
            let actions = player.apply_player_event(event);
            if matches!(failure, Some((_, true))) && can_av1_fallback {
                player.set_buffering(true);
            }
            self.enqueue_actions(actions);
        } else if ended {
            self.push_action(AppAction::PlaybackEnded);
        } else if let Some((message, _)) = failure.clone() {
            self.push_action(AppAction::PlaybackFailed { message });
        }

        if ended && self.active_screen() == ScreenId::Player {
            let _ = self.pop_route_internal(false);
        } else if let Some((_, recoverable)) = failure {
            if (!recoverable || !can_av1_fallback) && self.active_screen() == ScreenId::Player {
                let _ = self.pop_route_internal(false);
            }
        }
    }

    pub fn handle_input(&mut self, event: InputEvent) {
        self.dispatch_input(&event);
    }

    pub fn dispatch_input(&mut self, event: &InputEvent) {
        if matches!(event, InputEvent::QuitRequested) {
            self.push_action(AppAction::ExitApp);
            return;
        }
        let normalized_back;
        let ev = if matches!(
            event,
            InputEvent::PointerDown {
                button: PointerButton::Back,
                ..
            }
        ) {
            normalized_back = InputEvent::KeyDown {
                key: KeyCode::Back,
                repeat: false,
            };
            &normalized_back
        } else {
            event
        };
        match ev {
            InputEvent::KeyDown { key, .. } => self.pointer_tracker.on_key_down(*key),
            InputEvent::PointerMove { x, y, .. } => {
                let _ = self.pointer_tracker.on_pointer_move(*x, *y);
            }
            InputEvent::PointerDown { .. } | InputEvent::PointerWheel { .. } => {
                self.pointer_tracker.record_activity();
            }
            InputEvent::PointerHidden => {
                self.pointer_tracker.set_idle();
                return;
            }
            InputEvent::AppVisibilityChanged { visible } => {
                if !visible {
                    self.pointer_tracker.set_idle();
                    if let Some(player) = self.active_player_mut() {
                        if player.plan().is_some() && !player.is_paused() {
                            let _ = player.apply_player_event(&PlayerEvent::Paused);
                            self.push_action(AppAction::Pause);
                        }
                    }
                }
                return;
            }
            InputEvent::WindowResized { .. }
            | InputEvent::FocusChanged { .. }
            | InputEvent::KeyUp { .. }
            | InputEvent::PointerUp { .. } => return,
            _ => {}
        }
        if self.exit_prompt_open {
            self.handle_exit_prompt_input(ev);
            return;
        }
        if self.user_menu_open {
            self.handle_user_menu_input(ev);
            return;
        }

        let (actions, sig) = match self.route_stack.last_mut() {
            None | Some(RouteEntry::Onboarding) => (self.onboarding.handle_input(ev), None),
            Some(RouteEntry::Home { .. }) => {
                let r = self.home.handle_input(ev);
                (r.actions, r.signal.map(RouterSignal::from))
            }
            Some(RouteEntry::Library { screen, .. }) => {
                let r = screen.handle_input(ev);
                (r.actions, r.signal.map(RouterSignal::from))
            }
            Some(RouteEntry::Search { screen, .. }) => {
                let r = screen.handle_input(ev);
                (r.actions, r.signal.map(RouterSignal::from))
            }
            Some(RouteEntry::Detail { screen, .. }) => {
                let r = screen.handle_input(ev);
                (r.actions, r.signal.map(RouterSignal::from))
            }
            Some(RouteEntry::Player { screen }) => {
                let r = screen.handle_input(ev);
                (r.actions, r.signal.map(RouterSignal::from))
            }
            Some(RouteEntry::Settings { screen }) => {
                let r = screen.handle_input(ev);
                (r.actions, r.signal.map(RouterSignal::from))
            }
        };
        let already_emitted_stop = actions.iter().any(|a| {
            matches!(
                a,
                AppAction::StopPlayback { .. }
                    | AppAction::PlaybackEnded
                    | AppAction::PlaybackFailed { .. }
            )
        });
        self.process_screen_actions(actions);
        if let Some(router_sig) = sig {
            self.apply_router_signal(router_sig, !already_emitted_stop);
        }
    }

    pub fn tick(&mut self, dt_sec: f32) {
        let dt = dt_sec.max(0.0);
        self.pending_frame_dt += dt;
        let _ = self.pointer_tracker.tick(dt);
        if dt > 0.0 && !self.in_flight_images.is_empty() {
            let prev_len = self.in_flight_images.len();
            self.in_flight_images.retain(|_, ttl| {
                *ttl -= dt;
                *ttl > 0.0
            });
            if self.in_flight_images.len() != prev_len {
                self.sync_image_trackers();
            }
        }
        self.sync_image_trackers();
        if let Some((_, rem)) = &mut self.error_toast {
            *rem -= dt;
            if *rem <= 0.0 {
                self.error_toast = None;
            }
        }
        if self.exit_prompt_open {
            self.exit_cancel_anim =
                step_focus_progress(self.exit_cancel_anim, !self.exit_confirm_focused, dt);
            self.exit_confirm_anim =
                step_focus_progress(self.exit_confirm_anim, self.exit_confirm_focused, dt);
        }
        if self.user_menu_open {
            for (i, anim) in self.user_menu_anims.iter_mut().enumerate() {
                *anim = step_focus_progress(*anim, i == self.user_menu_index, dt);
            }
        }
        let actions = match self.route_stack.last_mut() {
            None | Some(RouteEntry::Onboarding) => self.onboarding.tick(dt),
            Some(RouteEntry::Home { .. }) => self.home.tick(dt),
            Some(RouteEntry::Library { screen, .. }) => screen.tick(dt),
            Some(RouteEntry::Search { screen, .. }) => screen.tick(dt),
            Some(RouteEntry::Detail { screen, .. }) => screen.tick(dt),
            Some(RouteEntry::Player { screen }) => screen.tick(dt),
            Some(RouteEntry::Settings { screen }) => screen.tick(dt),
        };
        self.process_screen_actions(actions);
    }

    pub fn render_to_canvas(&self, canvas: &mut dyn ScreenCanvas) {
        Self::paint_active_layer(
            &self.route_stack,
            &self.onboarding,
            &self.home,
            self.session.as_ref(),
            self.user_menu_open,
            &self.user_menu_anims,
            self.exit_prompt_open,
            self.exit_cancel_anim,
            self.exit_confirm_anim,
            self.error_toast.as_ref(),
            canvas,
        );
    }

    /// Renders a frame at physical `(width, height)`, preserving `RGBA(0, 0, 0, 0)` punch-through during playback.
    pub fn render(&mut self, width: u32, height: u32) -> FrameStats {
        let config = match self.active_player() {
            Some(osd) => osd.frame_config(width, height, self.render_mode, self.video_rect),
            None => FrameConfig {
                logical_width: LOGICAL_WIDTH,
                logical_height: LOGICAL_HEIGHT,
                physical_width: width.max(1),
                physical_height: height.max(1),
                render_mode: self.render_mode,
                video_active: false,
                video_rect: None,
                preserve_fbo_video: false,
            },
        };
        self.render_with_config(config)
    }

    pub fn take_pending_frame_dt(&mut self) -> f32 {
        std::mem::take(&mut self.pending_frame_dt)
    }

    pub fn paint_and_finish_frame(&mut self) -> FrameStats {
        {
            let mut canvas = GlScreenCanvas::new(&mut self.renderer);
            Self::paint_active_layer(
                &self.route_stack,
                &self.onboarding,
                &self.home,
                self.session.as_ref(),
                self.user_menu_open,
                &self.user_menu_anims,
                self.exit_prompt_open,
                self.exit_cancel_anim,
                self.exit_confirm_anim,
                self.error_toast.as_ref(),
                &mut canvas,
            );
        }
        self.renderer.end_frame()
    }

    pub fn render_with_config(&mut self, config: FrameConfig) -> FrameStats {
        let dt = self.take_pending_frame_dt();
        let upload_budget = if self.is_scrolling() {
            0
        } else {
            self.renderer.textures.max_uploads_per_frame()
        };
        let _ = self
            .renderer
            .begin_frame_with_budget(config, dt, upload_budget);
        self.paint_and_finish_frame()
    }

    pub fn is_scrolling(&self) -> bool {
        match self.route_stack.last() {
            Some(RouteEntry::Home { .. }) => {
                let s: &HomeScreen = &self.home;
                s.is_scrolling()
            }
            Some(RouteEntry::Library { screen, .. }) => {
                let s: &LibraryScreen = screen.as_ref();
                s.is_scrolling()
            }
            Some(RouteEntry::Detail { screen, .. }) => {
                let s: &DetailScreen = screen.as_ref();
                s.is_scrolling()
            }
            Some(RouteEntry::Search { screen, .. }) => {
                let s: &SearchScreen = screen.as_ref();
                s.is_scrolling()
            }
            Some(RouteEntry::Settings { screen }) => {
                let s: &SettingsScreen = screen.as_ref();
                s.is_scrolling()
            }
            None | Some(RouteEntry::Onboarding | RouteEntry::Player { .. }) => false,
        }
    }

    pub fn is_animating(&self) -> bool {
        let exit_anim = self.exit_prompt_open && {
            let c_tgt = if self.exit_confirm_focused { 0.0 } else { 1.0 };
            (self.exit_cancel_anim - c_tgt).abs() > 0.005
                || (self.exit_confirm_anim - (1.0 - c_tgt)).abs() > 0.005
        };
        let user_menu_anim = self.user_menu_open
            && self.user_menu_anims.iter().enumerate().any(|(i, &v)| {
                let tgt = if i == self.user_menu_index { 1.0 } else { 0.0 };
                (v - tgt).abs() > 0.005
            });
        let screen_active = match self.route_stack.last() {
            None | Some(RouteEntry::Onboarding) => {
                let s: &OnboardingScreen = &self.onboarding;
                self.onboarding_busy
                    || s.has_visual_activity()
                    || s.is_animating()
                    || s.is_scrolling()
            }
            Some(RouteEntry::Home { .. }) => {
                let s: &HomeScreen = &self.home;
                s.has_visual_activity() || s.is_animating() || s.is_scrolling()
            }
            Some(RouteEntry::Library { screen, .. }) => {
                let s: &LibraryScreen = screen.as_ref();
                s.has_visual_activity() || s.is_animating() || s.is_scrolling()
            }
            Some(RouteEntry::Detail { screen, .. }) => {
                let s: &DetailScreen = screen.as_ref();
                s.has_visual_activity() || s.is_animating() || s.is_scrolling()
            }
            Some(RouteEntry::Search { screen, .. }) => {
                let s: &SearchScreen = screen.as_ref();
                s.has_visual_activity() || s.is_animating() || s.is_scrolling()
            }
            Some(RouteEntry::Settings { screen }) => {
                let s: &SettingsScreen = screen.as_ref();
                s.has_visual_activity() || s.is_animating() || s.is_scrolling()
            }
            Some(RouteEntry::Player { .. }) => true,
        };
        screen_active || exit_anim || user_menu_anim
    }

    pub fn has_visual_activity(&self) -> bool {
        self.is_animating()
            || self.renderer.textures.needs_redraw()
            || !self.outbox.is_empty()
            || self.error_toast.is_some()
    }

    pub fn destroy(&mut self) {
        self.renderer.destroy();
    }

    fn broadcast_to_routes(&mut self, event: &CoreEvent) -> Vec<AppAction> {
        let mut actions = Vec::new();
        for entry in &mut self.route_stack {
            match entry {
                RouteEntry::Library { screen, .. } => actions.extend(screen.apply_event(event)),
                RouteEntry::Detail { screen, .. } => actions.extend(screen.apply_event(event)),
                RouteEntry::Search { screen, .. } => actions.extend(screen.apply_event(event)),
                RouteEntry::Player { screen } => actions.extend(screen.apply_event(event)),
                RouteEntry::Settings { screen } => actions.extend(screen.apply_event(event)),
                RouteEntry::Onboarding | RouteEntry::Home { .. } => {}
            }
        }
        actions
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_active_layer(
        route_stack: &[RouteEntry],
        onboarding: &OnboardingScreen,
        home: &HomeScreen,
        session: Option<&AuthSession>,
        user_menu_open: bool,
        user_menu_anims: &[f32; 4],
        exit_open: bool,
        cancel_anim: f32,
        confirm_anim: f32,
        toast: Option<&(String, f32)>,
        canvas: &mut dyn ScreenCanvas,
    ) {
        let top_id = route_stack
            .last()
            .map_or(ScreenId::Onboarding, RouteEntry::id);
        match route_stack.last() {
            None | Some(RouteEntry::Onboarding) => onboarding.render(canvas),
            Some(RouteEntry::Home { .. }) => home.render(canvas),
            Some(RouteEntry::Library { screen, .. }) => screen.render(canvas),
            Some(RouteEntry::Search { screen, .. }) => screen.render(canvas),
            Some(RouteEntry::Detail { screen, .. }) => screen.render(canvas),
            Some(RouteEntry::Player { screen }) => screen.render(canvas),
            Some(RouteEntry::Settings { screen }) => screen.render(canvas),
        }
        if user_menu_open {
            Self::render_user_menu(canvas, session, user_menu_anims);
        }
        if exit_open {
            Self::render_exit_prompt(canvas, cancel_anim, confirm_anim);
        }
        if top_id != ScreenId::Onboarding {
            if let Some((msg, rem)) = toast {
                Self::render_error_toast(canvas, msg, *rem);
            }
        }
    }

    fn apply_router_signal(&mut self, sig: RouterSignal, stop_player_on_back: bool) {
        match sig {
            RouterSignal::Back => {
                let _ = self.pop_route_internal(stop_player_on_back);
            }
            RouterSignal::Home { favorites } => self.jump_to_home(favorites),
            RouterSignal::Search => self.open_search(),
            RouterSignal::Settings { focus_row } => self.open_settings_at(focus_row),
            RouterSignal::UserMenu => self.open_user_menu(),
            RouterSignal::ExitPrompt => {
                self.user_menu_open = false;
                self.exit_prompt_open = true;
                self.exit_confirm_focused = false;
                self.exit_cancel_anim = 1.0;
                self.exit_confirm_anim = 0.0;
            }
        }
    }

    fn has_player_route(&self) -> bool {
        self.route_stack
            .iter()
            .any(|e| matches!(e, RouteEntry::Player { .. }))
    }

    fn clear_routes_stopping_player(&mut self) {
        let mut stop_positions = Vec::new();
        for entry in self.route_stack.drain(..) {
            if let RouteEntry::Player { screen } = entry {
                stop_positions.push(screen.position_ms());
            }
        }
        for position_ms in stop_positions {
            self.push_action(AppAction::StopPlayback { position_ms });
        }
    }

    fn pop_route_internal(&mut self, stop_player: bool) -> bool {
        self.user_menu_open = false;
        if self.route_stack.len() <= 1 {
            return false;
        }
        if let Some(RouteEntry::Player { screen }) = self.route_stack.pop() {
            if stop_player {
                self.push_action(AppAction::StopPlayback {
                    position_ms: screen.position_ms(),
                });
            }
        }
        self.restore_top_snapshot();
        self.sync_image_trackers();
        true
    }

    fn sync_image_trackers(&mut self) {
        let textures = &self.renderer.textures;
        let in_flight = &self.in_flight_images;
        let outbox = &self.outbox;
        let mut keep = |key: &str| -> bool {
            textures.contains_or_pending(key)
                || in_flight.contains_key(key)
                || outbox.iter().any(
                    |a| matches!(a, AppAction::RequestImage { cache_key, .. } if cache_key == key),
                )
        };
        self.onboarding.sync_resident_images(&mut keep);
        self.home.sync_resident_images(&mut keep);
        for entry in &mut self.route_stack {
            match entry {
                RouteEntry::Library { screen, .. } => screen.sync_resident_images(&mut keep),
                RouteEntry::Detail { screen, .. } => screen.sync_resident_images(&mut keep),
                RouteEntry::Search { screen, .. } => screen.sync_resident_images(&mut keep),
                RouteEntry::Settings { screen } => screen.sync_resident_images(&mut keep),
                RouteEntry::Onboarding | RouteEntry::Home { .. } | RouteEntry::Player { .. } => {}
            }
        }
    }

    fn account_exit_step(&self) -> OnboardingStep {
        if self.onboarding.active_server().is_some() {
            OnboardingStep::PublicUsers
        } else {
            OnboardingStep::ServerSelect
        }
    }

    fn save_top_snapshot(&mut self) {
        match self.route_stack.last_mut() {
            Some(RouteEntry::Home { saved_focus }) => {
                *saved_focus = Some(self.home.capture_snapshot())
            }
            Some(RouteEntry::Library {
                screen,
                saved_focus,
            }) => *saved_focus = Some(screen.capture_snapshot()),
            Some(RouteEntry::Search {
                screen,
                saved_focus,
            }) => *saved_focus = Some(screen.capture_snapshot()),
            Some(RouteEntry::Detail {
                screen,
                saved_focus,
            }) => *saved_focus = Some(screen.capture_snapshot()),
            None
            | Some(
                RouteEntry::Onboarding | RouteEntry::Player { .. } | RouteEntry::Settings { .. },
            ) => {}
        }
    }

    fn restore_top_snapshot(&mut self) {
        match self.route_stack.last_mut() {
            Some(RouteEntry::Home { saved_focus }) => {
                if let Some(s) = saved_focus.take() {
                    self.home.restore_snapshot(&s);
                }
            }
            Some(RouteEntry::Library {
                screen,
                saved_focus,
            }) => {
                if let Some(s) = saved_focus.take() {
                    screen.restore_snapshot(&s);
                }
            }
            Some(RouteEntry::Search {
                screen,
                saved_focus,
            }) => {
                if let Some(s) = saved_focus.take() {
                    screen.restore_snapshot(&s);
                }
            }
            Some(RouteEntry::Detail {
                screen,
                saved_focus,
            }) => {
                if let Some(s) = saved_focus.take() {
                    screen.restore_snapshot(&s);
                }
            }
            None
            | Some(
                RouteEntry::Onboarding | RouteEntry::Player { .. } | RouteEntry::Settings { .. },
            ) => {}
        }
    }

    fn push_route(&mut self, next: RouteEntry) {
        self.exit_prompt_open = false;
        self.user_menu_open = false;
        self.save_top_snapshot();

        if self.route_stack.len() > 1 {
            let mut stop_positions = Vec::new();
            let mut idx = 1;
            while idx < self.route_stack.len() {
                let is_dup = match (&self.route_stack[idx], &next) {
                    (RouteEntry::Search { .. }, RouteEntry::Search { .. }) => true,
                    (RouteEntry::Settings { .. }, RouteEntry::Settings { .. }) => true,
                    (
                        RouteEntry::Library { screen: a, .. },
                        RouteEntry::Library { screen: b, .. },
                    ) => {
                        !b.view().id.is_empty()
                            && a.view().id == b.view().id
                            && a.query().genres == b.query().genres
                            && a.query().tags == b.query().tags
                            && a.query().include_item_types == b.query().include_item_types
                    }
                    (
                        RouteEntry::Detail { screen: a, .. },
                        RouteEntry::Detail { screen: b, .. },
                    ) => !b.item_id().is_empty() && a.item_id() == b.item_id(),
                    (RouteEntry::Player { .. }, RouteEntry::Player { .. }) => true,
                    _ => false,
                };
                if is_dup {
                    if let RouteEntry::Player { screen } = self.route_stack.remove(idx) {
                        stop_positions.push(screen.position_ms());
                    }
                } else {
                    idx += 1;
                }
            }
            for position_ms in stop_positions {
                self.push_action(AppAction::StopPlayback { position_ms });
            }
        }

        while self.route_stack.len() >= MAX_ROUTE_STACK_DEPTH && self.route_stack.len() > 1 {
            let drop_idx = self
                .route_stack
                .iter()
                .enumerate()
                .skip(1)
                .find(|(_, e)| !matches!(e, RouteEntry::Player { .. }))
                .map_or(1, |(i, _)| i);
            if let RouteEntry::Player { screen } = self.route_stack.remove(drop_idx) {
                self.push_action(AppAction::StopPlayback {
                    position_ms: screen.position_ms(),
                });
            }
        }

        self.route_stack.push(next);
    }

    fn push_detail_screen(&mut self, item_id: &str) {
        if !item_id.is_empty() {
            if let Some(existing) = self.active_detail_mut() {
                if existing.item_id() == item_id {
                    return;
                }
            }
        }
        let mut screen = DetailScreen::new(item_id);
        screen.set_session(self.session.as_ref());
        screen.apply_settings(&self.settings);
        self.push_route(RouteEntry::Detail {
            screen: Box::new(screen),
            saved_focus: None,
        });
    }

    fn push_placeholder_player(&mut self) {
        let _ = self
            .renderer
            .textures
            .trim_to_bytes(&self.renderer.gl, PLAYBACK_TEXTURE_FLOOR_BYTES);
        self.sync_image_trackers();
        if let Some(existing) = self.active_player_mut() {
            existing.set_buffering(true);
            return;
        }
        let mut osd = PlayerOsd::new();
        osd.set_buffering(true);
        osd.apply_settings(&self.settings);
        self.push_route(RouteEntry::Player {
            screen: Box::new(osd),
        });
    }

    fn jump_to_home(&mut self, favorites_tab: bool) {
        self.exit_prompt_open = false;
        self.user_menu_open = false;
        self.clear_routes_stopping_player();
        self.route_stack
            .push(RouteEntry::Home { saved_focus: None });
        let active_tab = if favorites_tab {
            HeaderTabId::Favorites
        } else {
            HeaderTabId::Home
        };
        self.home.restore_snapshot(&HomeFocusSnapshot {
            in_header: false,
            active_tab,
            shelf_index: 0,
            shelf_positions: Vec::new(),
            scroll_y: 0.0,
        });
        self.sync_image_trackers();
        if favorites_tab {
            self.push_action(AppAction::LoadFavorites);
        }
    }

    fn reset_to_onboarding(&mut self, step: OnboardingStep) {
        self.exit_prompt_open = false;
        self.user_menu_open = false;
        self.clear_routes_stopping_player();
        self.in_flight_images.clear();
        self.session = None;
        self.home.set_session(None);
        self.sync_image_trackers();
        self.route_stack.push(RouteEntry::Onboarding);
        self.onboarding.set_step(step);
    }

    fn process_screen_actions(&mut self, actions: Vec<AppAction>) {
        for action in actions {
            match &action {
                AppAction::OpenLibrary { view } => {
                    let v = view.clone();
                    self.push_action(action);
                    self.open_library(v);
                }
                AppAction::OpenFilteredLibrary {
                    parent_id,
                    title,
                    genre,
                    tag,
                    include_item_types,
                } => {
                    let (pid, ttl, g, t, kinds) = (
                        parent_id.clone(),
                        title.clone(),
                        genre.clone(),
                        tag.clone(),
                        include_item_types.clone(),
                    );
                    self.push_action(action);
                    self.open_filtered_library(pid, ttl, g, t, kinds);
                }
                AppAction::OpenItemDetail { item_id } => {
                    let id = item_id.clone();
                    self.push_detail_screen(&id);
                    self.push_action(action);
                }
                AppAction::Search { query } => {
                    if self.active_screen() != ScreenId::Search {
                        let q = query.clone();
                        self.open_search();
                        if let Some(search) = self.active_search_mut() {
                            search.set_query(&q);
                            let _ = search.tick(SEARCH_DEBOUNCE_SEC + 0.05);
                        }
                    }
                    self.push_action(action);
                }
                AppAction::StartPlayback { .. } | AppAction::PlayContainer { .. } => {
                    self.push_placeholder_player();
                    self.push_action(action);
                }
                AppAction::SaveSettings { settings } => {
                    self.set_settings(settings.clone());
                    self.push_action(action);
                }
                AppAction::ClearImageCache => {
                    self.clear_textures();
                    self.push_action(action);
                }
                AppAction::SwitchUser => {
                    let step = self.account_exit_step();
                    self.reset_to_onboarding(step);
                    self.push_action(action);
                    if let Some(srv) = self.onboarding.active_server() {
                        self.push_action(AppAction::LoadPublicUsers {
                            server_url: srv.base_url.clone(),
                        });
                    } else {
                        self.onboarding.set_discovering(true);
                        self.push_action(AppAction::DiscoverServers);
                    }
                }
                AppAction::SwitchServer => {
                    self.clear_textures();
                    self.reset_to_onboarding(OnboardingStep::ServerSelect);
                    self.onboarding.set_discovering(true);
                    self.push_action(action);
                    self.push_action(AppAction::DiscoverServers);
                }
                AppAction::SignOut => {
                    let step = self.account_exit_step();
                    self.clear_textures();
                    self.reset_to_onboarding(step);
                    self.push_action(action);
                    if let Some(srv) = self.onboarding.active_server() {
                        if step == OnboardingStep::PublicUsers {
                            self.push_action(AppAction::LoadPublicUsers {
                                server_url: srv.base_url.clone(),
                            });
                        } else {
                            self.onboarding.set_discovering(true);
                            self.push_action(AppAction::DiscoverServers);
                        }
                    } else {
                        self.onboarding.set_discovering(true);
                        self.push_action(AppAction::DiscoverServers);
                    }
                }
                _ => self.push_action(action),
            }
        }
    }

    fn enqueue_actions(&mut self, actions: Vec<AppAction>) {
        for action in actions {
            self.push_action(action);
        }
    }

    fn push_action(&mut self, action: AppAction) {
        if matches!(action, AppAction::CancelQuickConnect) {
            self.onboarding_busy = false;
        } else if matches!(
            action,
            AppAction::DiscoverServers
                | AppAction::ConnectToServer { .. }
                | AppAction::LoadPublicUsers { .. }
                | AppAction::AuthenticateByName { .. }
                | AppAction::StartQuickConnect { .. }
                | AppAction::PollQuickConnect { .. }
                | AppAction::ResumeSession { .. }
        ) {
            self.onboarding_busy = true;
        }
        if let AppAction::RequestImage { ref cache_key, .. } = action {
            let duplicate = self.renderer.textures.contains_or_pending(cache_key)
                || self.in_flight_images.contains_key(cache_key)
                || self.outbox.iter().any(
                    |a| matches!(a, AppAction::RequestImage { cache_key: k, .. } if k == cache_key),
                );
            if duplicate {
                return;
            }
            if self.in_flight_images.len() >= 512 {
                self.in_flight_images.clear();
            }
            self.in_flight_images
                .insert(cache_key.clone(), IN_FLIGHT_IMAGE_TTL_SEC);
        }
        self.outbox.push_back(action);
    }

    fn refresh_cached_suggestions(&mut self, feed: &HomeFeed) {
        let mut names = Vec::with_capacity(6);
        for item in feed
            .resume
            .iter()
            .chain(feed.next_up.iter())
            .chain(feed.latest_rows.iter().flat_map(|r| r.items.iter()))
        {
            let label = item
                .series_name
                .as_deref()
                .filter(|s| !s.is_empty())
                .unwrap_or(&item.name);
            let label_lower = label.to_lowercase();
            if !label.is_empty()
                && !names
                    .iter()
                    .any(|s: &String| s.to_lowercase() == label_lower)
            {
                names.push(label.to_string());
                if names.len() >= 6 {
                    break;
                }
            }
        }
        if !names.is_empty() {
            self.cached_suggestions = names;
        }
    }

    fn user_menu_rects() -> (UiRect, [UiRect; 4]) {
        let panel = UiRect::new(LOGICAL_WIDTH - 64.0 - 384.0, 92.0, 384.0, 344.0);
        let first_y = panel.y + 98.0;
        let rows = std::array::from_fn(|i| {
            UiRect::new(
                panel.x + 18.0,
                first_y + (i as f32) * 56.0,
                panel.w - 36.0,
                48.0,
            )
        });
        (panel, rows)
    }

    fn activate_user_menu_item(&mut self, item: UserMenuItem) {
        self.user_menu_open = false;
        match item {
            UserMenuItem::SwitchUser => self.process_screen_actions(vec![AppAction::SwitchUser]),
            UserMenuItem::SwitchServer => {
                self.process_screen_actions(vec![AppAction::SwitchServer])
            }
            UserMenuItem::Settings => self.open_settings_at(None),
            UserMenuItem::SignOut => self.process_screen_actions(vec![AppAction::SignOut]),
        }
    }

    fn handle_user_menu_input(&mut self, event: &InputEvent) {
        let (panel, rows) = Self::user_menu_rects();
        match event {
            InputEvent::KeyDown { key, .. } => match key {
                KeyCode::Back | KeyCode::Menu => self.user_menu_open = false,
                KeyCode::Up => {
                    self.user_menu_index = self.user_menu_index.saturating_sub(1);
                }
                KeyCode::Down => {
                    if self.user_menu_index + 1 < UserMenuItem::ALL.len() {
                        self.user_menu_index += 1;
                    }
                }
                KeyCode::Home => self.jump_to_home(false),
                KeyCode::Search => {
                    self.user_menu_open = false;
                    self.open_search();
                }
                KeyCode::Ok => {
                    let chosen = UserMenuItem::ALL[self.user_menu_index.min(3)];
                    self.activate_user_menu_item(chosen);
                }
                _ => {}
            },
            InputEvent::PointerMove { x, y, .. } => {
                if let Some(i) = rows.iter().position(|r| r.contains(*x, *y)) {
                    self.user_menu_index = i;
                }
            }
            InputEvent::PointerDown {
                x,
                y,
                button: PointerButton::Primary,
            } => {
                if let Some(i) = rows.iter().position(|r| r.contains(*x, *y)) {
                    self.user_menu_index = i;
                    self.activate_user_menu_item(UserMenuItem::ALL[i]);
                } else if !panel.contains(*x, *y) {
                    self.user_menu_open = false;
                }
            }
            _ => {}
        }
    }

    fn session_avatar_cache_key(session: &AuthSession) -> Option<String> {
        let uid = session.user_id.trim();
        let tag = session.primary_image_tag.as_deref().map(str::trim)?;
        if uid.is_empty() || tag.is_empty() {
            return None;
        }
        let scope = if !session.server_id.trim().is_empty() {
            Some(session.server_id.trim())
        } else {
            let url = session.server_url.trim().trim_end_matches('/');
            (!url.is_empty()).then_some(url)
        };
        match scope {
            Some(sc) => Some(format!("user:{sc}:{uid}:Primary:{tag}:w96")),
            None => Some(format!("user:{uid}:Primary:{tag}:w96")),
        }
    }

    fn render_user_menu(
        canvas: &mut dyn ScreenCanvas,
        session: Option<&AuthSession>,
        anims: &[f32; 4],
    ) {
        let (panel, rows) = Self::user_menu_rects();
        canvas.draw_quad(
            UiRect::new(0.0, 0.0, LOGICAL_WIDTH, LOGICAL_HEIGHT),
            QuadStyle::solid(UiColor::rgba(10, 12, 16, 148), 0.0),
        );
        canvas.draw_quad(
            panel,
            QuadStyle::solid(TvColors::BG_PAPER, 14.0)
                .with_border(1.5, TvColors::DIVIDER)
                .with_shadow(18.0, TvColors::CARD_SHADOW),
        );

        let username = session
            .map(|s| s.username.trim())
            .filter(|u| !u.is_empty())
            .unwrap_or("User");
        let server_label = session
            .and_then(|s| {
                let n = s.server_name.trim();
                if !n.is_empty() {
                    Some(n)
                } else {
                    let u = s.server_url.trim();
                    (!u.is_empty()).then_some(u)
                }
            })
            .unwrap_or("Connected Server");

        let avatar_box = UiRect::new(panel.x + 22.0, panel.y + 18.0, 50.0, 50.0);
        let drew_avatar = session
            .and_then(Self::session_avatar_cache_key)
            .is_some_and(|key| canvas.draw_image(avatar_box, &key, 25.0, 1.0));
        if !drew_avatar {
            canvas.draw_quad(
                avatar_box,
                QuadStyle::solid(TvColors::ACCENT.with_alpha(0.22), 25.0)
                    .with_border(1.5, TvColors::ACCENT.with_alpha(0.65)),
            );
            let mut initial = String::with_capacity(4);
            if let Some(ch) = username.chars().next() {
                for up in ch.to_uppercase() {
                    initial.push(up);
                }
            }
            if initial.is_empty() {
                initial.push('U');
            }
            let (ax, _) = avatar_box.center();
            canvas.draw_text(
                (ax, avatar_box.y + 12.0),
                &initial,
                TextStyle::new(21.0, TvColors::TEXT_PRIMARY, CanvasFontWeight::Bold)
                    .with_align(CanvasTextAlign::Center),
            );
        }

        let text_x = avatar_box.right() + 14.0;
        let text_max_w = panel.right() - 22.0 - text_x;
        canvas.draw_text(
            (text_x, panel.y + 19.0),
            username,
            TextStyle::new(20.5, TvColors::TEXT_PRIMARY, CanvasFontWeight::Bold)
                .with_max_width(text_max_w),
        );
        canvas.draw_text(
            (text_x, panel.y + 46.0),
            server_label,
            TextStyle::new(15.0, TvColors::TEXT_SECONDARY, CanvasFontWeight::Regular)
                .with_max_width(text_max_w),
        );
        canvas.draw_quad(
            UiRect::new(panel.x + 18.0, panel.y + 82.0, panel.w - 36.0, 1.0),
            QuadStyle::solid(TvColors::DIVIDER, 0.0),
        );

        for (i, item) in UserMenuItem::ALL.iter().copied().enumerate() {
            let rect = rows[i];
            let p = anims[i].clamp(0.0, 1.0);
            let is_sign_out = item == UserMenuItem::SignOut;
            let accent = if is_sign_out {
                TvColors::ERROR_MAIN
            } else {
                TvColors::ACCENT
            };
            let fill = UiColor::TRANSPARENT.lerp(accent.with_alpha(0.20), p);
            let mut style = QuadStyle::solid(fill, 10.0);
            if p > 0.02 {
                style = style.with_border(2.0, accent.with_alpha(p));
            }
            canvas.draw_quad(rect, style);

            let text_col = if is_sign_out {
                TvColors::ERROR_MAIN.lerp(TvColors::TEXT_PRIMARY, p * 0.35)
            } else {
                TvColors::TEXT_SECONDARY.lerp(TvColors::TEXT_PRIMARY, 0.45 + p * 0.55)
            };
            let weight = if p > 0.5 {
                CanvasFontWeight::Bold
            } else {
                CanvasFontWeight::Medium
            };
            canvas.draw_text(
                (rect.x + 18.0, rect.y + 12.0),
                item.label(),
                TextStyle::new(18.5, text_col, weight).with_max_width(rect.w - 36.0),
            );
        }
    }

    fn exit_prompt_rects() -> (UiRect, UiRect, UiRect) {
        let dialog = UiRect::new((LOGICAL_WIDTH - 580.0) * 0.5, 400.0, 580.0, 260.0);
        (
            dialog,
            UiRect::new(dialog.x + 70.0, dialog.y + 174.0, 200.0, 52.0),
            UiRect::new(dialog.x + 310.0, dialog.y + 174.0, 200.0, 52.0),
        )
    }

    fn handle_exit_prompt_input(&mut self, event: &InputEvent) {
        let (dialog, cancel_btn, exit_btn) = Self::exit_prompt_rects();
        match event {
            InputEvent::KeyDown { key, .. } => match key {
                KeyCode::Back => self.exit_prompt_open = false,
                KeyCode::Left => self.exit_confirm_focused = false,
                KeyCode::Right => self.exit_confirm_focused = true,
                KeyCode::Ok => {
                    self.exit_prompt_open = false;
                    if self.exit_confirm_focused {
                        self.push_action(AppAction::ExitApp);
                    }
                }
                _ => {}
            },
            InputEvent::PointerMove { x, y, .. } => {
                if cancel_btn.contains(*x, *y) {
                    self.exit_confirm_focused = false;
                } else if exit_btn.contains(*x, *y) {
                    self.exit_confirm_focused = true;
                }
            }
            InputEvent::PointerDown {
                x,
                y,
                button: PointerButton::Primary,
            } => {
                if cancel_btn.contains(*x, *y) || !dialog.contains(*x, *y) {
                    self.exit_prompt_open = false;
                } else if exit_btn.contains(*x, *y) {
                    self.exit_prompt_open = false;
                    self.push_action(AppAction::ExitApp);
                }
            }
            _ => {}
        }
    }

    fn render_exit_prompt(canvas: &mut dyn ScreenCanvas, cancel_anim: f32, confirm_anim: f32) {
        let (dialog, cancel_btn, exit_btn) = Self::exit_prompt_rects();
        canvas.draw_quad(
            UiRect::new(0.0, 0.0, LOGICAL_WIDTH, LOGICAL_HEIGHT),
            QuadStyle::solid(UiColor::rgba(16, 16, 16, 204), 0.0),
        );
        canvas.draw_quad(
            dialog,
            QuadStyle::solid(TvColors::BG_PAPER, 12.0)
                .with_border(1.5, TvColors::DIVIDER)
                .with_shadow(18.0, TvColors::CARD_SHADOW),
        );
        let (cx, _) = dialog.center();
        canvas.draw_text(
            (cx, dialog.y + 38.0),
            "Exit Beroe?",
            TextStyle::new(28.0, TvColors::TEXT_PRIMARY, CanvasFontWeight::Bold)
                .with_align(CanvasTextAlign::Center),
        );
        canvas.draw_text(
            (cx, dialog.y + 92.0),
            "Close Beroe and return to the TV Home screen?",
            TextStyle::new(18.0, TvColors::TEXT_SECONDARY, CanvasFontWeight::Regular)
                .with_align(CanvasTextAlign::Center)
                .with_max_width(dialog.w - 64.0),
        );
        paint_tv_button(canvas, cancel_btn, "Cancel", cancel_anim, false, 8.0);
        paint_tv_button(canvas, exit_btn, "Exit", confirm_anim, true, 8.0);
    }

    fn render_error_toast(canvas: &mut dyn ScreenCanvas, message: &str, remaining_sec: f32) {
        let fade = (remaining_sec / 0.35).clamp(0.0, 1.0);
        if fade <= 0.01 {
            return;
        }
        let rect = UiRect::new(64.0, LOGICAL_HEIGHT - 96.0, 760.0, 56.0);
        canvas.draw_quad(
            rect,
            QuadStyle::solid(TvColors::BG_PAPER.scale_alpha(0.96 * fade), 8.0)
                .with_border(1.5, TvColors::ERROR_MAIN.scale_alpha(fade))
                .with_shadow(10.0, TvColors::CARD_SHADOW.scale_alpha(fade)),
        );
        canvas.draw_quad(
            UiRect::new(rect.x, rect.y, 6.0, rect.h),
            QuadStyle::solid(TvColors::ERROR_MAIN.scale_alpha(fade), 4.0),
        );
        canvas.draw_text(
            (rect.x + 22.0, rect.y + 16.0),
            message,
            TextStyle::new(
                17.5,
                TvColors::TEXT_PRIMARY.scale_alpha(fade),
                CanvasFontWeight::Medium,
            )
            .with_max_width(rect.w - 36.0),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cover_uv_rect_crops_center_without_stretching_and_preserves_tiny_textures() {
        // 16:9 texture inside a 2:3 portrait card crops U around 0.5.
        let uv_h = cover_uv_rect(1600, 900, 300.0, 450.0);
        assert!((uv_h.v0 - 0.0).abs() < 1e-5 && (uv_h.v1 - 1.0).abs() < 1e-5);
        assert!((uv_h.u0 + uv_h.u1 - 1.0).abs() < 1e-5);
        assert!(((uv_h.u1 - uv_h.u0) - (2.0 / 3.0) / (16.0 / 9.0)).abs() < 1e-4);

        // 2:3 poster inside a 16:9 thumb card crops V around 0.5.
        let uv_v = cover_uv_rect(600, 900, 480.0, 270.0);
        assert!((uv_v.u0 - 0.0).abs() < 1e-5 && (uv_v.u1 - 1.0).abs() < 1e-5);
        assert!((uv_v.v0 + uv_v.v1 - 1.0).abs() < 1e-5);
        assert!(((uv_v.v1 - uv_v.v0) - (2.0 / 3.0) / (16.0 / 9.0)).abs() < 1e-4);

        // 1x1 solid white texture stays UvRect::FULL.
        assert_eq!(cover_uv_rect(1, 1, 480.0, 270.0), UvRect::FULL);

        // Wide clearlogo fits left-aligned without cropping.
        let logo_box = UiRect::new(420.0, 140.0, 560.0, 110.0);
        let fitted_wide = contain_rect_left(logo_box, 800, 100);
        assert!((fitted_wide.x - 420.0).abs() < 1e-4);
        assert!((fitted_wide.w - 560.0).abs() < 1e-4);
        assert!((fitted_wide.h - 70.0).abs() < 1e-4);
    }

    #[test]
    fn router_handles_user_menu_filtered_library_and_container_drilldown() {
        use beroe_models::MediaItem;

        let mut app = UiApp::new_headless(UserSettings::default_tv()).expect("headless ui");
        app.set_session(Some(AuthSession {
            server_id: "srv-1".to_string(),
            server_url: "https://media.example.org".to_string(),
            server_name: "Media Server".to_string(),
            user_id: "usr-1".to_string(),
            username: "Viewer".to_string(),
            ..Default::default()
        }));
        let _ = app.take_actions();

        app.open_library(LibraryView {
            id: "lib-anime".to_string(),
            name: "Anime".to_string(),
            collection_type: CollectionType::TvShows,
            ..Default::default()
        });
        let _ = app.take_actions();

        app.process_screen_actions(vec![AppAction::OpenFilteredLibrary {
            parent_id: Some("lib-anime".to_string()),
            title: "Fantasy".to_string(),
            genre: Some("Fantasy".to_string()),
            tag: Some("Magic".to_string()),
            include_item_types: vec![MediaItemKind::Series],
        }]);
        assert_eq!(
            app.screen_stack(),
            vec![ScreenId::Home, ScreenId::Library, ScreenId::Library]
        );
        assert_eq!(
            app.active_library().map(|l| l.query().genres.clone()),
            Some(vec!["Fantasy".to_string()])
        );
        assert_eq!(
            app.active_library().map(|l| l.query().tags.clone()),
            Some(vec!["Magic".to_string()])
        );
        assert!(app.navigate_back());
        assert_eq!(
            app.active_library().map(|l| l.view().name.as_str()),
            Some("Anime")
        );

        let boxset = MediaItem {
            id: "box-1".to_string(),
            name: "Film Collection".to_string(),
            kind: MediaItemKind::BoxSet,
            ..Default::default()
        };
        app.process_screen_actions(vec![AppAction::OpenLibrary {
            view: boxset.to_library_view(),
        }]);
        assert_eq!(
            app.active_library()
                .and_then(|l| l.query().parent_id.as_deref()),
            Some("box-1")
        );
        assert_eq!(
            app.active_library().map(|l| l.query().recursive),
            Some(false)
        );

        app.process_screen_actions(vec![AppAction::OpenItemDetail {
            item_id: "person-7".to_string(),
        }]);
        app.apply_event(&CoreEvent::ItemDetailLoaded {
            detail: Box::new(ItemDetailBundle {
                item: MediaItem {
                    id: "person-7".to_string(),
                    name: "Voice Actor".to_string(),
                    kind: MediaItemKind::Person,
                    ..Default::default()
                },
                ..Default::default()
            }),
        });
        assert_eq!(app.active_screen(), ScreenId::Detail);
        assert_eq!(
            app.active_detail().map(DetailScreen::item_id),
            Some("person-7")
        );

        app.process_screen_actions(vec![AppAction::OpenItemDetail {
            item_id: "box-2".to_string(),
        }]);
        app.apply_event(&CoreEvent::ItemDetailLoaded {
            detail: Box::new(ItemDetailBundle {
                item: MediaItem {
                    id: "box-2".to_string(),
                    name: "Sci-Fi Anthology".to_string(),
                    kind: MediaItemKind::BoxSet,
                    ..Default::default()
                },
                ..Default::default()
            }),
        });
        assert_eq!(app.active_screen(), ScreenId::Library);
        assert_eq!(
            app.active_library()
                .and_then(|l| l.query().parent_id.as_deref()),
            Some("box-2")
        );

        app.open_user_menu();
        assert!(app.is_user_menu_open());
        app.handle_input(InputEvent::KeyDown {
            key: KeyCode::Back,
            repeat: false,
        });
        assert!(!app.is_user_menu_open());

        app.open_user_menu();
        app.handle_input(InputEvent::KeyDown {
            key: KeyCode::Down,
            repeat: false,
        });
        app.handle_input(InputEvent::KeyDown {
            key: KeyCode::Down,
            repeat: false,
        });
        app.handle_input(InputEvent::KeyDown {
            key: KeyCode::Ok,
            repeat: false,
        });
        assert!(!app.is_user_menu_open());
        assert_eq!(app.active_screen(), ScreenId::Settings);

        app.open_user_menu();
        app.handle_input(InputEvent::KeyDown {
            key: KeyCode::Ok,
            repeat: false,
        });
        assert_eq!(app.active_screen(), ScreenId::Onboarding);
        assert!(app.take_actions().contains(&AppAction::SwitchUser));
        app.destroy();
    }
}
