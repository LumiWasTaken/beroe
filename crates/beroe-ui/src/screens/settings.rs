use beroe_backend::{InputEvent, KeyCode, PointerButton};
use beroe_models::{
    AppAction, AuthSession, BurnSubtitlesMode, CoreEvent, SegmentSkipAction, SubtitleSelectionMode,
    UserSettings, DEFAULT_DESKTOP_MAX_BITRATE_BPS, DEFAULT_TV_MAX_BITRATE_BPS,
};

use super::header::{
    HeaderEvent, HeaderFocusSlot, HeaderTabId, HeaderTabItem, TopHeaderBar, HEADER_HEIGHT,
};
use super::keyboard::{
    ease_out_cubic, exp_smooth, paint_checkmark_glyph, step_focus_progress, FontWeight, QuadStyle,
    ScreenCanvas, TextAlign, TextStyle, TvColors, UiColor, UiRect, LOGICAL_HEIGHT, LOGICAL_WIDTH,
};

const CONTENT_X: f32 = 340.0;
const CONTENT_WIDTH: f32 = 1240.0;
const ROW_HEIGHT: f32 = 84.0;
const ROW_GAP_Y: f32 = 12.0;
const SECTION_HEADER_HEIGHT: f32 = 48.0;
const SECTION_TOP_GAP: f32 = 28.0;
const ACCOUNT_BANNER_HEIGHT: f32 = 78.0;
const MODAL_MAX_VISIBLE_OPTIONS: usize = 7;
const CACHE_CLEARED_FEEDBACK_SEC: f32 = 2.2;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SettingsCategory {
    Playback,
    Subtitles,
    Display,
    Account,
}

impl SettingsCategory {
    pub const ALL: [Self; 4] = [
        Self::Playback,
        Self::Subtitles,
        Self::Display,
        Self::Account,
    ];

    pub const fn title(&self) -> &'static str {
        match self {
            Self::Playback => "Playback",
            Self::Subtitles => "Subtitles",
            Self::Display => "Display",
            Self::Account => "Account",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum MaxBitratePreset {
    Auto,
    Mbps120,
    #[default]
    Mbps80,
    Mbps60,
    Mbps40,
    Mbps20,
}

impl MaxBitratePreset {
    pub const ALL: [Self; 6] = [
        Self::Auto,
        Self::Mbps120,
        Self::Mbps80,
        Self::Mbps60,
        Self::Mbps40,
        Self::Mbps20,
    ];

    pub const fn label(&self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::Mbps120 => "120 Mbps",
            Self::Mbps80 => "80 Mbps",
            Self::Mbps60 => "60 Mbps",
            Self::Mbps40 => "40 Mbps",
            Self::Mbps20 => "20 Mbps",
        }
    }

    pub const fn detail(&self) -> &'static str {
        match self {
            Self::Auto => "Automatic platform ceiling based on network and decoder profile",
            Self::Mbps120 => "4K UHD Blu-ray remuxes over Gigabit Ethernet or fast Wi-Fi",
            Self::Mbps80 => "Recommended ceiling for 100BASE-TX Smart TV Ethernet ports",
            Self::Mbps60 => "High-bitrate 4K HDR streaming with headroom",
            Self::Mbps40 => "Balanced 4K streaming for shared home networks",
            Self::Mbps20 => "1080p Blu-ray and conservative remote streaming",
        }
    }

    /// Returns `0` for `Auto` (resolved to the platform default by core).
    pub const fn to_bps(&self) -> u64 {
        match self {
            Self::Auto => 0,
            Self::Mbps120 => DEFAULT_DESKTOP_MAX_BITRATE_BPS,
            Self::Mbps80 => DEFAULT_TV_MAX_BITRATE_BPS,
            Self::Mbps60 => 60_000_000,
            Self::Mbps40 => 40_000_000,
            Self::Mbps20 => 20_000_000,
        }
    }

    pub const fn from_bps(bps: u64) -> Self {
        match bps {
            0 => Self::Auto,
            b if b > DEFAULT_DESKTOP_MAX_BITRATE_BPS => Self::Auto,
            100_000_000.. => Self::Mbps120,
            70_000_000.. => Self::Mbps80,
            50_000_000.. => Self::Mbps60,
            30_000_000.. => Self::Mbps40,
            _ => Self::Mbps20,
        }
    }
}

const BURN_SUBTITLES_OPTIONS: [BurnSubtitlesMode; 4] = [
    BurnSubtitlesMode::Auto,
    BurnSubtitlesMode::OnlyImageFormats,
    BurnSubtitlesMode::AllComplexFormats,
    BurnSubtitlesMode::Always,
];

const fn burn_mode_info(mode: BurnSubtitlesMode) -> (&'static str, &'static str) {
    match mode {
        BurnSubtitlesMode::Auto => (
            "Auto",
            "Native rendering on Desktop; burn complex and bitmap on TV",
        ),
        BurnSubtitlesMode::OnlyImageFormats => (
            "Only image formats",
            "Only burn PGS, VOBSUB, and DVB bitmap subtitles",
        ),
        BurnSubtitlesMode::AllComplexFormats => (
            "All complex formats",
            "Burn ASS/SSA and bitmap subtitles; keep SRT/VTT external",
        ),
        BurnSubtitlesMode::Always => (
            "Always",
            "Burn every active subtitle track into video on the server",
        ),
    }
}

const LANGUAGE_OPTIONS: [(Option<&str>, &str, &str); 11] = [
    (
        None,
        "Default",
        "Use server and media stream default track preference",
    ),
    (
        Some("jpn"),
        "Japanese (jpn)",
        "Prefer Japanese audio or subtitle streams",
    ),
    (
        Some("eng"),
        "English (eng)",
        "Prefer English audio or subtitle streams",
    ),
    (
        Some("deu"),
        "German (deu)",
        "Prefer German audio or subtitle streams",
    ),
    (
        Some("fra"),
        "French (fra)",
        "Prefer French audio or subtitle streams",
    ),
    (
        Some("spa"),
        "Spanish (spa)",
        "Prefer Spanish audio or subtitle streams",
    ),
    (
        Some("ita"),
        "Italian (ita)",
        "Prefer Italian audio or subtitle streams",
    ),
    (
        Some("por"),
        "Portuguese (por)",
        "Prefer Portuguese audio or subtitle streams",
    ),
    (
        Some("kor"),
        "Korean (kor)",
        "Prefer Korean audio or subtitle streams",
    ),
    (
        Some("zho"),
        "Chinese (zho)",
        "Prefer Chinese audio or subtitle streams",
    ),
    (
        Some("rus"),
        "Russian (rus)",
        "Prefer Russian audio or subtitle streams",
    ),
];

fn normalize_lang_code(code: Option<&str>) -> Option<String> {
    let raw = code?.trim();
    if raw.is_empty() {
        return None;
    }
    let lower = raw.to_ascii_lowercase();
    let mapped = match lower.as_str() {
        "ja" | "jpn" => "jpn",
        "en" | "eng" => "eng",
        "de" | "deu" | "ger" => "deu",
        "fr" | "fra" | "fre" => "fra",
        "es" | "spa" => "spa",
        "it" | "ita" => "ita",
        "pt" | "por" => "por",
        "ko" | "kor" => "kor",
        "zh" | "zho" | "chi" => "zho",
        "ru" | "rus" => "rus",
        _ => return Some(lower),
    };
    Some(mapped.to_string())
}

fn language_option_index(current: Option<&str>) -> usize {
    let norm = normalize_lang_code(current);
    LANGUAGE_OPTIONS
        .iter()
        .position(|(code, _, _)| *code == norm.as_deref())
        .unwrap_or(0)
}

fn language_display_label(current: Option<&str>) -> String {
    let norm = normalize_lang_code(current);
    if let Some((_, label, _)) = LANGUAGE_OPTIONS
        .iter()
        .find(|(code, _, _)| *code == norm.as_deref())
    {
        (*label).to_string()
    } else {
        norm.unwrap_or_else(|| "Default".to_string())
    }
}

const SUBTITLE_MODE_OPTIONS: [SubtitleSelectionMode; 5] = [
    SubtitleSelectionMode::Default,
    SubtitleSelectionMode::Smart,
    SubtitleSelectionMode::Always,
    SubtitleSelectionMode::OnlyForced,
    SubtitleSelectionMode::None,
];

const fn subtitle_mode_info(mode: SubtitleSelectionMode) -> (&'static str, &'static str) {
    match mode {
        SubtitleSelectionMode::Default => {
            ("Default", "Honor default and forced subtitle stream flags")
        }
        SubtitleSelectionMode::Smart => (
            "Smart",
            "Full subtitles on foreign audio; forced only when audio matches",
        ),
        SubtitleSelectionMode::Always => (
            "Always",
            "Always enable preferred or first available subtitle track",
        ),
        SubtitleSelectionMode::OnlyForced => (
            "Only Forced",
            "Only display forced foreign-dialogue subtitle tracks",
        ),
        SubtitleSelectionMode::None => (
            "None",
            "Keep subtitles off unless manually selected during playback",
        ),
    }
}

const SUBTITLE_SIZE_OPTIONS: [(f32, &str, &str); 4] = [
    (0.75, "75%", "Compact subtitle text"),
    (1.00, "100%", "Default 10-foot TV subtitle size"),
    (1.25, "125%", "Large subtitle text"),
    (1.50, "150%", "Extra-large subtitle text"),
];

fn subtitle_size_index(scale: f32) -> usize {
    SUBTITLE_SIZE_OPTIONS
        .iter()
        .enumerate()
        .min_by(|(_, a), (_, b)| {
            (a.0 - scale)
                .abs()
                .partial_cmp(&(b.0 - scale).abs())
                .unwrap_or(std::cmp::Ordering::Equal)
        })
        .map_or(1, |(i, _)| i)
}

const SUBTITLE_BG_OPTIONS: [(f32, &str, &str); 5] = [
    (
        0.00,
        "0% (None)",
        "Transparent background with drop-shadow outline",
    ),
    (
        0.25,
        "25% (Low)",
        "Subtle translucent backing box behind cues",
    ),
    (
        0.50,
        "50% (Medium)",
        "Balanced semi-transparent subtitle box",
    ),
    (
        0.75,
        "75% (High)",
        "High-contrast dark subtitle backing box",
    ),
    (1.00, "100% (Solid)", "Opaque black subtitle box"),
];

fn subtitle_bg_index(opacity: f32) -> usize {
    SUBTITLE_BG_OPTIONS
        .iter()
        .enumerate()
        .min_by(|(_, a), (_, b)| {
            (a.0 - opacity)
                .abs()
                .partial_cmp(&(b.0 - opacity).abs())
                .unwrap_or(std::cmp::Ordering::Equal)
        })
        .map_or(0, |(i, _)| i)
}

const SEGMENT_SKIP_OPTIONS: [SegmentSkipAction; 3] = [
    SegmentSkipAction::AskToSkip,
    SegmentSkipAction::AutoSkip,
    SegmentSkipAction::None,
];

const fn segment_skip_info(action: SegmentSkipAction) -> (&'static str, &'static str) {
    match action {
        SegmentSkipAction::AskToSkip => {
            ("Ask to Skip", "Show interactive Skip button during segment")
        }
        SegmentSkipAction::AutoSkip => (
            "Auto Skip",
            "Automatically seek past segment and show brief notice",
        ),
        SegmentSkipAction::None => ("None", "Play segment normally without skip prompts"),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SettingsRowId {
    MaxStreamingBitrate,
    PreferredAudioLanguage,
    PreferFmp4Hls,
    AllowAv1,
    AutoplayNextEpisode,
    IntroSkipAction,
    OutroSkipAction,
    PreferredSubtitleLanguage,
    SubtitleMode,
    SubtitleSize,
    SubtitleBackground,
    BurnSubtitles,
    ShowBackdrops,
    ClearImageCache,
    SwitchUser,
    SwitchServer,
    SignOut,
}

impl SettingsRowId {
    pub const ALL: [Self; 17] = [
        Self::MaxStreamingBitrate,
        Self::PreferredAudioLanguage,
        Self::PreferFmp4Hls,
        Self::AllowAv1,
        Self::AutoplayNextEpisode,
        Self::IntroSkipAction,
        Self::OutroSkipAction,
        Self::PreferredSubtitleLanguage,
        Self::SubtitleMode,
        Self::SubtitleSize,
        Self::SubtitleBackground,
        Self::BurnSubtitles,
        Self::ShowBackdrops,
        Self::ClearImageCache,
        Self::SwitchUser,
        Self::SwitchServer,
        Self::SignOut,
    ];

    pub const fn category(&self) -> SettingsCategory {
        match self {
            Self::MaxStreamingBitrate
            | Self::PreferredAudioLanguage
            | Self::PreferFmp4Hls
            | Self::AllowAv1
            | Self::AutoplayNextEpisode
            | Self::IntroSkipAction
            | Self::OutroSkipAction => SettingsCategory::Playback,
            Self::PreferredSubtitleLanguage
            | Self::SubtitleMode
            | Self::SubtitleSize
            | Self::SubtitleBackground
            | Self::BurnSubtitles => SettingsCategory::Subtitles,
            Self::ShowBackdrops | Self::ClearImageCache => SettingsCategory::Display,
            Self::SwitchUser | Self::SwitchServer | Self::SignOut => SettingsCategory::Account,
        }
    }

    pub const fn label(&self) -> &'static str {
        match self {
            Self::MaxStreamingBitrate => "Max streaming bitrate",
            Self::PreferredAudioLanguage => "Preferred audio language",
            Self::PreferFmp4Hls => "Prefer fMP4-HLS container",
            Self::AllowAv1 => "Allow AV1 Direct Play",
            Self::AutoplayNextEpisode => "Autoplay next episode",
            Self::IntroSkipAction => "Intro skip",
            Self::OutroSkipAction => "Outro skip",
            Self::PreferredSubtitleLanguage => "Preferred subtitle language",
            Self::SubtitleMode => "Subtitle mode",
            Self::SubtitleSize => "Subtitle size",
            Self::SubtitleBackground => "Subtitle background",
            Self::BurnSubtitles => "Burn subtitles",
            Self::ShowBackdrops => "Show backdrops",
            Self::ClearImageCache => "Clear image cache",
            Self::SwitchUser => "Switch User",
            Self::SwitchServer => "Switch Server",
            Self::SignOut => "Sign Out",
        }
    }

    pub const fn description(&self) -> &'static str {
        match self {
            Self::MaxStreamingBitrate => {
                "Maximum video streaming quality before server transcoding"
            }
            Self::PreferredAudioLanguage => {
                "Default spoken language selected when multiple audio tracks exist"
            }
            Self::PreferFmp4Hls => {
                "Request fragmented MP4 segments for HLS streams to Direct Stream HEVC and HDR"
            }
            Self::AllowAv1 => {
                "Enable hardware AV1 Direct Play when supported by the display decoder"
            }
            Self::AutoplayNextEpisode => {
                "Automatically start the next episode when playback reaches the end"
            }
            Self::IntroSkipAction => "Behavior when playback enters an opening credits segment",
            Self::OutroSkipAction => "Behavior when playback enters an ending credits segment",
            Self::PreferredSubtitleLanguage => {
                "Language selected automatically by Default, Smart, and Always subtitle modes"
            }
            Self::SubtitleMode => "Automatic subtitle track selection rule when starting playback",
            Self::SubtitleSize => "Scale factor applied to external text subtitles during playback",
            Self::SubtitleBackground => "Background box opacity behind external text subtitles",
            Self::BurnSubtitles => {
                "Choose when styled or bitmap subtitles are burned into video by the server"
            }
            Self::ShowBackdrops => {
                "Display darkened fanart backdrops behind Home and Item Detail screens"
            }
            Self::ClearImageCache => "Purge cached posters, backdrops, and decoded GPU textures",
            Self::SwitchUser => {
                "Return to the user selection screen on the current Jellyfin server"
            }
            Self::SwitchServer => "Connect to a different saved or LAN-discovered Jellyfin server",
            Self::SignOut => "End the active session and remove its stored access token",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsNavSignal {
    NavigateBack,
    JumpToHome { favorites_tab: bool },
    OpenSearch,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SettingsInputResult {
    pub actions: Vec<AppAction>,
    pub signal: Option<SettingsNavSignal>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PickerKind {
    Bitrate,
    AudioLanguage,
    IntroSkip,
    OutroSkip,
    SubtitleLanguage,
    SubtitleMode,
    SubtitleSize,
    SubtitleBackground,
    BurnSubtitles,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ActivePickerModal {
    kind: PickerKind,
    focused_option: usize,
    scroll_offset: usize,
}

impl ActivePickerModal {
    fn new(kind: PickerKind, focused_option: usize, total_count: usize) -> Self {
        let mut m = Self {
            kind,
            focused_option: focused_option.min(total_count.saturating_sub(1)),
            scroll_offset: 0,
        };
        m.sync_scroll(total_count);
        m
    }

    fn sync_scroll(&mut self, total_count: usize) {
        if total_count <= MODAL_MAX_VISIBLE_OPTIONS {
            self.scroll_offset = 0;
            return;
        }
        if self.focused_option < self.scroll_offset {
            self.scroll_offset = self.focused_option;
        } else if self.focused_option >= self.scroll_offset + MODAL_MAX_VISIBLE_OPTIONS {
            self.scroll_offset = self.focused_option + 1 - MODAL_MAX_VISIBLE_OPTIONS;
        }
        let max_scroll = total_count.saturating_sub(MODAL_MAX_VISIBLE_OPTIONS);
        self.scroll_offset = self.scroll_offset.min(max_scroll);
    }
}

#[derive(Clone, Copy, Debug)]
struct RowLayout {
    row: SettingsRowId,
    index: usize,
    section_title_y: Option<f32>,
    account_banner_y: Option<f32>,
    rect: UiRect,
}

#[derive(Clone, Debug)]
pub struct SettingsScreen {
    header: TopHeaderBar,
    focus_in_header: bool,
    settings: UserSettings,
    bitrate_preset: MaxBitratePreset,
    session: Option<AuthSession>,
    focused_index: usize,
    row_focus_progress: [f32; SettingsRowId::ALL.len()],
    fmp4_toggle_anim: f32,
    av1_toggle_anim: f32,
    autoplay_toggle_anim: f32,
    backdrops_toggle_anim: f32,
    cache_cleared_feedback_sec: f32,
    scroll_y: f32,
    target_scroll_y: f32,
    modal: Option<ActivePickerModal>,
    modal_anim: f32,
}

impl Default for SettingsScreen {
    fn default() -> Self {
        Self::new()
    }
}

impl SettingsScreen {
    pub fn new() -> Self {
        Self::with_settings(UserSettings::default())
    }

    pub fn with_settings(settings: UserSettings) -> Self {
        let mut header = TopHeaderBar::new_library("Settings");
        header.set_tabs(
            vec![
                HeaderTabItem::new(HeaderTabId::Home, "Home"),
                HeaderTabItem::new(HeaderTabId::Favorites, "Favorites"),
            ],
            HeaderTabId::Custom("Settings".to_string()),
        );
        header.set_focused_slot(HeaderFocusSlot::BackButton);
        let bitrate_preset = MaxBitratePreset::from_bps(settings.max_bitrate_bps);
        let fmp4_toggle_anim = if settings.prefer_fmp4_hls { 1.0 } else { 0.0 };
        let av1_toggle_anim = if settings.allow_av1_direct_play {
            1.0
        } else {
            0.0
        };
        let autoplay_toggle_anim = if settings.autoplay_next_episode {
            1.0
        } else {
            0.0
        };
        let backdrops_toggle_anim = if settings.enable_backdrops { 1.0 } else { 0.0 };
        let mut row_focus_progress = [0.0; SettingsRowId::ALL.len()];
        row_focus_progress[0] = 1.0;
        Self {
            header,
            focus_in_header: false,
            settings,
            bitrate_preset,
            session: None,
            focused_index: 0,
            row_focus_progress,
            fmp4_toggle_anim,
            av1_toggle_anim,
            autoplay_toggle_anim,
            backdrops_toggle_anim,
            cache_cleared_feedback_sec: 0.0,
            scroll_y: 0.0,
            target_scroll_y: 0.0,
            modal: None,
            modal_anim: 0.0,
        }
    }

    pub fn header(&self) -> &TopHeaderBar {
        &self.header
    }

    pub fn header_mut(&mut self) -> &mut TopHeaderBar {
        &mut self.header
    }

    pub fn settings(&self) -> &UserSettings {
        &self.settings
    }

    pub fn session(&self) -> Option<&AuthSession> {
        self.session.as_ref()
    }

    pub const fn is_modal_open(&self) -> bool {
        self.modal.is_some()
    }

    pub const fn bitrate_preset(&self) -> MaxBitratePreset {
        self.bitrate_preset
    }

    pub const fn burn_subtitles_mode(&self) -> BurnSubtitlesMode {
        self.settings.burn_subtitles
    }

    pub fn set_settings(&mut self, settings: UserSettings) {
        self.bitrate_preset = MaxBitratePreset::from_bps(settings.max_bitrate_bps);
        self.fmp4_toggle_anim = if settings.prefer_fmp4_hls { 1.0 } else { 0.0 };
        self.av1_toggle_anim = if settings.allow_av1_direct_play {
            1.0
        } else {
            0.0
        };
        self.autoplay_toggle_anim = if settings.autoplay_next_episode {
            1.0
        } else {
            0.0
        };
        self.backdrops_toggle_anim = if settings.enable_backdrops { 1.0 } else { 0.0 };
        self.settings = settings;
    }

    pub fn apply_settings(&mut self, settings: &UserSettings) {
        self.set_settings(settings.clone());
    }

    pub fn set_session(&mut self, session: Option<&AuthSession>) {
        self.session = session.cloned();
        self.header.set_session(session);
    }

    pub fn focused_row(&self) -> Option<SettingsRowId> {
        (!self.focus_in_header)
            .then(|| SettingsRowId::ALL.get(self.focused_index).copied())
            .flatten()
    }

    pub fn focus_row(&mut self, row: SettingsRowId) {
        if let Some(idx) = SettingsRowId::ALL.iter().position(|r| *r == row) {
            self.focus_in_header = false;
            self.modal = None;
            self.focused_index = idx;
            self.sync_vertical_scroll();
        }
    }

    pub fn clear_requested_images(&mut self) {
        self.header.clear_requested_images();
    }

    pub fn sync_resident_images<F: FnMut(&str) -> bool>(&mut self, keep: F) {
        self.header.sync_resident_images(keep);
    }

    pub fn apply_event(&mut self, event: &CoreEvent) -> Vec<AppAction> {
        match event {
            CoreEvent::Authenticated { session } => self.set_session(Some(session)),
            CoreEvent::SignedOut => self.set_session(None),
            _ => {}
        }
        self.header.take_pending_image_requests()
    }

    #[inline]
    pub fn is_scrolling(&self) -> bool {
        (self.scroll_y - self.target_scroll_y).abs() > 0.2
    }

    pub fn is_animating(&self) -> bool {
        let fmp4_tgt = if self.settings.prefer_fmp4_hls {
            1.0
        } else {
            0.0
        };
        let av1_tgt = if self.settings.allow_av1_direct_play {
            1.0
        } else {
            0.0
        };
        let autoplay_tgt = if self.settings.autoplay_next_episode {
            1.0
        } else {
            0.0
        };
        let bg_tgt = if self.settings.enable_backdrops {
            1.0
        } else {
            0.0
        };
        let modal_tgt = if self.modal.is_some() { 1.0 } else { 0.0 };
        self.is_scrolling()
            || self.cache_cleared_feedback_sec > 0.0
            || (self.fmp4_toggle_anim - fmp4_tgt).abs() > 0.005
            || (self.av1_toggle_anim - av1_tgt).abs() > 0.005
            || (self.autoplay_toggle_anim - autoplay_tgt).abs() > 0.005
            || (self.backdrops_toggle_anim - bg_tgt).abs() > 0.005
            || (self.modal_anim - modal_tgt).abs() > 0.005
            || self
                .header
                .is_animating(self.focus_in_header && self.modal.is_none())
            || self.row_focus_progress.iter().enumerate().any(|(idx, &p)| {
                let tgt =
                    if !self.focus_in_header && self.modal.is_none() && idx == self.focused_index {
                        1.0
                    } else {
                        0.0
                    };
                (p - tgt).abs() > 0.005
            })
    }

    #[inline]
    pub fn has_visual_activity(&self) -> bool {
        self.is_animating()
    }

    pub fn tick(&mut self, dt_sec: f32) -> Vec<AppAction> {
        let dt = dt_sec.max(0.0);
        if self.cache_cleared_feedback_sec > 0.0 {
            self.cache_cleared_feedback_sec = (self.cache_cleared_feedback_sec - dt).max(0.0);
        }
        self.header
            .tick(dt, self.focus_in_header && self.modal.is_none());
        for (idx, prog) in self.row_focus_progress.iter_mut().enumerate() {
            let active = !self.focus_in_header && self.modal.is_none() && idx == self.focused_index;
            *prog = step_focus_progress(*prog, active, dt);
        }
        self.fmp4_toggle_anim =
            step_focus_progress(self.fmp4_toggle_anim, self.settings.prefer_fmp4_hls, dt);
        self.av1_toggle_anim = step_focus_progress(
            self.av1_toggle_anim,
            self.settings.allow_av1_direct_play,
            dt,
        );
        self.autoplay_toggle_anim = step_focus_progress(
            self.autoplay_toggle_anim,
            self.settings.autoplay_next_episode,
            dt,
        );
        self.backdrops_toggle_anim = step_focus_progress(
            self.backdrops_toggle_anim,
            self.settings.enable_backdrops,
            dt,
        );
        self.modal_anim = step_focus_progress(self.modal_anim, self.modal.is_some(), dt);
        self.scroll_y = exp_smooth(self.scroll_y, self.target_scroll_y, 16.0, dt);
        self.header.take_pending_image_requests()
    }

    fn compute_layout(&self) -> (Vec<RowLayout>, f32) {
        let mut layouts = Vec::with_capacity(SettingsRowId::ALL.len());
        let mut y = HEADER_HEIGHT + 22.0;
        let mut prev_cat: Option<SettingsCategory> = None;
        for (index, &row) in SettingsRowId::ALL.iter().enumerate() {
            let cat = row.category();
            let (mut section_title_y, mut account_banner_y) = (None, None);
            if prev_cat != Some(cat) {
                if prev_cat.is_some() {
                    y += SECTION_TOP_GAP;
                }
                section_title_y = Some(y);
                y += SECTION_HEADER_HEIGHT;
                if cat == SettingsCategory::Account {
                    account_banner_y = Some(y);
                    y += ACCOUNT_BANNER_HEIGHT + ROW_GAP_Y;
                }
                prev_cat = Some(cat);
            }
            let rect = UiRect::new(CONTENT_X, y, CONTENT_WIDTH, ROW_HEIGHT);
            layouts.push(RowLayout {
                row,
                index,
                section_title_y,
                account_banner_y,
                rect,
            });
            y += ROW_HEIGHT + ROW_GAP_Y;
        }
        (layouts, y + 64.0)
    }

    fn sync_vertical_scroll(&mut self) {
        if self.focus_in_header || self.focused_index == 0 {
            self.target_scroll_y = 0.0;
            return;
        }
        let (layouts, total_h) = self.compute_layout();
        let Some(item) = layouts.get(self.focused_index) else {
            return;
        };
        let anchor_top = item.section_title_y.unwrap_or(item.rect.y).min(item.rect.y);
        let (safe_top, safe_bottom) = (132.0, LOGICAL_HEIGHT - 96.0);
        let mut next = self.target_scroll_y;
        if anchor_top - next < safe_top {
            next = anchor_top - safe_top;
        } else if item.rect.bottom() - next > safe_bottom {
            next = item.rect.bottom() - safe_bottom;
        }
        self.target_scroll_y = next.clamp(0.0, (total_h - LOGICAL_HEIGHT).max(0.0));
    }

    const fn modal_title(kind: PickerKind) -> &'static str {
        match kind {
            PickerKind::Bitrate => "Max streaming bitrate",
            PickerKind::AudioLanguage => "Preferred audio language",
            PickerKind::IntroSkip => "Intro skip",
            PickerKind::OutroSkip => "Outro skip",
            PickerKind::SubtitleLanguage => "Preferred subtitle language",
            PickerKind::SubtitleMode => "Subtitle mode",
            PickerKind::SubtitleSize => "Subtitle size",
            PickerKind::SubtitleBackground => "Subtitle background",
            PickerKind::BurnSubtitles => "Burn subtitles",
        }
    }

    fn modal_options(&self, kind: PickerKind) -> Vec<(&'static str, &'static str, bool)> {
        match kind {
            PickerKind::Bitrate => MaxBitratePreset::ALL
                .iter()
                .map(|p| (p.label(), p.detail(), *p == self.bitrate_preset))
                .collect(),
            PickerKind::AudioLanguage => {
                let sel = language_option_index(self.settings.preferred_audio_language.as_deref());
                LANGUAGE_OPTIONS
                    .iter()
                    .enumerate()
                    .map(|(i, (_, l, d))| (*l, *d, i == sel))
                    .collect()
            }
            PickerKind::IntroSkip => SEGMENT_SKIP_OPTIONS
                .iter()
                .map(|a| {
                    let (l, d) = segment_skip_info(*a);
                    (l, d, *a == self.settings.segment_actions.intro)
                })
                .collect(),
            PickerKind::OutroSkip => SEGMENT_SKIP_OPTIONS
                .iter()
                .map(|a| {
                    let (l, d) = segment_skip_info(*a);
                    (l, d, *a == self.settings.segment_actions.outro)
                })
                .collect(),
            PickerKind::SubtitleLanguage => {
                let sel =
                    language_option_index(self.settings.preferred_subtitle_language.as_deref());
                LANGUAGE_OPTIONS
                    .iter()
                    .enumerate()
                    .map(|(i, (_, l, d))| (*l, *d, i == sel))
                    .collect()
            }
            PickerKind::SubtitleMode => SUBTITLE_MODE_OPTIONS
                .iter()
                .map(|m| {
                    let (l, d) = subtitle_mode_info(*m);
                    (l, d, *m == self.settings.subtitle_mode)
                })
                .collect(),
            PickerKind::SubtitleSize => {
                let sel = subtitle_size_index(self.settings.subtitle_appearance.font_scale);
                SUBTITLE_SIZE_OPTIONS
                    .iter()
                    .enumerate()
                    .map(|(i, (_, l, d))| (*l, *d, i == sel))
                    .collect()
            }
            PickerKind::SubtitleBackground => {
                let sel = subtitle_bg_index(self.settings.subtitle_appearance.background_opacity);
                SUBTITLE_BG_OPTIONS
                    .iter()
                    .enumerate()
                    .map(|(i, (_, l, d))| (*l, *d, i == sel))
                    .collect()
            }
            PickerKind::BurnSubtitles => BURN_SUBTITLES_OPTIONS
                .iter()
                .map(|m| {
                    let (l, d) = burn_mode_info(*m);
                    (l, d, *m == self.settings.burn_subtitles)
                })
                .collect(),
        }
    }

    fn modal_sheet_rect(option_count: usize) -> UiRect {
        let vis = option_count.clamp(1, MODAL_MAX_VISIBLE_OPTIONS);
        let (w, h) = (740.0, 92.0 + (vis as f32) * 70.0 + 24.0);
        UiRect::new((LOGICAL_WIDTH - w) * 0.5, (LOGICAL_HEIGHT - h) * 0.5, w, h)
    }

    fn modal_option_rect(sheet: UiRect, vis_slot: usize) -> UiRect {
        UiRect::new(
            sheet.x + 24.0,
            sheet.y + 88.0 + (vis_slot as f32) * 70.0,
            sheet.w - 48.0,
            64.0,
        )
    }

    fn open_picker(&mut self, kind: PickerKind, selected_idx: usize) {
        let total = self.modal_options(kind).len();
        self.modal = Some(ActivePickerModal::new(kind, selected_idx, total));
        self.modal_anim = 0.25;
    }

    fn save_action(&self) -> AppAction {
        AppAction::SaveSettings {
            settings: self.settings.clone(),
        }
    }

    fn select_bitrate(&mut self, preset: MaxBitratePreset) -> Vec<AppAction> {
        let next_bps = preset.to_bps();
        let changed = self.bitrate_preset != preset || self.settings.max_bitrate_bps != next_bps;
        self.bitrate_preset = preset;
        self.settings.max_bitrate_bps = next_bps;
        if changed {
            vec![self.save_action()]
        } else {
            Vec::new()
        }
    }

    fn select_audio_language(&mut self, idx: usize) -> Vec<AppAction> {
        let next = LANGUAGE_OPTIONS
            .get(idx)
            .and_then(|(c, _, _)| c.map(str::to_string));
        if normalize_lang_code(self.settings.preferred_audio_language.as_deref()) != next {
            self.settings.preferred_audio_language = next;
            vec![self.save_action()]
        } else {
            Vec::new()
        }
    }

    fn select_subtitle_language(&mut self, idx: usize) -> Vec<AppAction> {
        let next = LANGUAGE_OPTIONS
            .get(idx)
            .and_then(|(c, _, _)| c.map(str::to_string));
        if normalize_lang_code(self.settings.preferred_subtitle_language.as_deref()) != next {
            self.settings.preferred_subtitle_language = next;
            vec![self.save_action()]
        } else {
            Vec::new()
        }
    }

    fn select_subtitle_mode(&mut self, mode: SubtitleSelectionMode) -> Vec<AppAction> {
        if self.settings.subtitle_mode != mode {
            self.settings.subtitle_mode = mode;
            vec![self.save_action()]
        } else {
            Vec::new()
        }
    }

    fn select_subtitle_size(&mut self, idx: usize) -> Vec<AppAction> {
        let scale = SUBTITLE_SIZE_OPTIONS.get(idx).map_or(1.0, |(s, _, _)| *s);
        if (self.settings.subtitle_appearance.font_scale - scale).abs() > 1e-4 {
            self.settings.subtitle_appearance.font_scale = scale;
            vec![self.save_action()]
        } else {
            Vec::new()
        }
    }

    fn select_subtitle_bg(&mut self, idx: usize) -> Vec<AppAction> {
        let op = SUBTITLE_BG_OPTIONS.get(idx).map_or(0.0, |(o, _, _)| *o);
        if (self.settings.subtitle_appearance.background_opacity - op).abs() > 1e-4 {
            self.settings.subtitle_appearance.background_opacity = op;
            vec![self.save_action()]
        } else {
            Vec::new()
        }
    }

    fn select_intro_skip(&mut self, action: SegmentSkipAction) -> Vec<AppAction> {
        if self.settings.segment_actions.intro != action {
            self.settings.segment_actions.intro = action;
            vec![self.save_action()]
        } else {
            Vec::new()
        }
    }

    fn select_outro_skip(&mut self, action: SegmentSkipAction) -> Vec<AppAction> {
        if self.settings.segment_actions.outro != action {
            self.settings.segment_actions.outro = action;
            vec![self.save_action()]
        } else {
            Vec::new()
        }
    }

    fn select_burn_mode(&mut self, mode: BurnSubtitlesMode) -> Vec<AppAction> {
        if self.settings.burn_subtitles != mode {
            self.settings.burn_subtitles = mode;
            vec![self.save_action()]
        } else {
            Vec::new()
        }
    }

    fn commit_modal_choice(&mut self, kind: PickerKind, idx: usize) -> Vec<AppAction> {
        match kind {
            PickerKind::Bitrate => {
                self.select_bitrate(MaxBitratePreset::ALL.get(idx).copied().unwrap_or_default())
            }
            PickerKind::AudioLanguage => self.select_audio_language(idx),
            PickerKind::IntroSkip => {
                self.select_intro_skip(SEGMENT_SKIP_OPTIONS.get(idx).copied().unwrap_or_default())
            }
            PickerKind::OutroSkip => {
                self.select_outro_skip(SEGMENT_SKIP_OPTIONS.get(idx).copied().unwrap_or_default())
            }
            PickerKind::SubtitleLanguage => self.select_subtitle_language(idx),
            PickerKind::SubtitleMode => self
                .select_subtitle_mode(SUBTITLE_MODE_OPTIONS.get(idx).copied().unwrap_or_default()),
            PickerKind::SubtitleSize => self.select_subtitle_size(idx),
            PickerKind::SubtitleBackground => self.select_subtitle_bg(idx),
            PickerKind::BurnSubtitles => {
                self.select_burn_mode(BURN_SUBTITLES_OPTIONS.get(idx).copied().unwrap_or_default())
            }
        }
    }

    fn step_row_horizontal(&mut self, row: SettingsRowId, delta: isize) -> Vec<AppAction> {
        let clamp_step = |cur: usize, len: usize| -> usize {
            (cur as isize + delta).clamp(0, (len.saturating_sub(1)) as isize) as usize
        };
        match row {
            SettingsRowId::MaxStreamingBitrate => {
                let cur = MaxBitratePreset::ALL
                    .iter()
                    .position(|p| *p == self.bitrate_preset)
                    .unwrap_or(2);
                self.select_bitrate(
                    MaxBitratePreset::ALL[clamp_step(cur, MaxBitratePreset::ALL.len())],
                )
            }
            SettingsRowId::PreferredAudioLanguage => {
                let cur = language_option_index(self.settings.preferred_audio_language.as_deref());
                self.select_audio_language(clamp_step(cur, LANGUAGE_OPTIONS.len()))
            }
            SettingsRowId::IntroSkipAction => {
                let cur = SEGMENT_SKIP_OPTIONS
                    .iter()
                    .position(|a| *a == self.settings.segment_actions.intro)
                    .unwrap_or(0);
                self.select_intro_skip(
                    SEGMENT_SKIP_OPTIONS[clamp_step(cur, SEGMENT_SKIP_OPTIONS.len())],
                )
            }
            SettingsRowId::OutroSkipAction => {
                let cur = SEGMENT_SKIP_OPTIONS
                    .iter()
                    .position(|a| *a == self.settings.segment_actions.outro)
                    .unwrap_or(0);
                self.select_outro_skip(
                    SEGMENT_SKIP_OPTIONS[clamp_step(cur, SEGMENT_SKIP_OPTIONS.len())],
                )
            }
            SettingsRowId::PreferredSubtitleLanguage => {
                let cur =
                    language_option_index(self.settings.preferred_subtitle_language.as_deref());
                self.select_subtitle_language(clamp_step(cur, LANGUAGE_OPTIONS.len()))
            }
            SettingsRowId::SubtitleMode => {
                let cur = SUBTITLE_MODE_OPTIONS
                    .iter()
                    .position(|m| *m == self.settings.subtitle_mode)
                    .unwrap_or(0);
                self.select_subtitle_mode(
                    SUBTITLE_MODE_OPTIONS[clamp_step(cur, SUBTITLE_MODE_OPTIONS.len())],
                )
            }
            SettingsRowId::SubtitleSize => {
                let cur = subtitle_size_index(self.settings.subtitle_appearance.font_scale);
                self.select_subtitle_size(clamp_step(cur, SUBTITLE_SIZE_OPTIONS.len()))
            }
            SettingsRowId::SubtitleBackground => {
                let cur = subtitle_bg_index(self.settings.subtitle_appearance.background_opacity);
                self.select_subtitle_bg(clamp_step(cur, SUBTITLE_BG_OPTIONS.len()))
            }
            SettingsRowId::BurnSubtitles => {
                let cur = BURN_SUBTITLES_OPTIONS
                    .iter()
                    .position(|m| *m == self.settings.burn_subtitles)
                    .unwrap_or(2);
                self.select_burn_mode(
                    BURN_SUBTITLES_OPTIONS[clamp_step(cur, BURN_SUBTITLES_OPTIONS.len())],
                )
            }
            SettingsRowId::PreferFmp4Hls if self.settings.prefer_fmp4_hls != (delta > 0) => {
                self.settings.prefer_fmp4_hls = delta > 0;
                vec![self.save_action()]
            }
            SettingsRowId::AllowAv1 if self.settings.allow_av1_direct_play != (delta > 0) => {
                self.settings.allow_av1_direct_play = delta > 0;
                vec![self.save_action()]
            }
            SettingsRowId::AutoplayNextEpisode
                if self.settings.autoplay_next_episode != (delta > 0) =>
            {
                self.settings.autoplay_next_episode = delta > 0;
                vec![self.save_action()]
            }
            SettingsRowId::ShowBackdrops if self.settings.enable_backdrops != (delta > 0) => {
                self.settings.enable_backdrops = delta > 0;
                vec![self.save_action()]
            }
            _ => Vec::new(),
        }
    }

    fn activate_row(&mut self, row: SettingsRowId) -> Vec<AppAction> {
        match row {
            SettingsRowId::MaxStreamingBitrate => {
                let idx = MaxBitratePreset::ALL
                    .iter()
                    .position(|p| *p == self.bitrate_preset)
                    .unwrap_or(2);
                self.open_picker(PickerKind::Bitrate, idx);
                Vec::new()
            }
            SettingsRowId::PreferredAudioLanguage => {
                let idx = language_option_index(self.settings.preferred_audio_language.as_deref());
                self.open_picker(PickerKind::AudioLanguage, idx);
                Vec::new()
            }
            SettingsRowId::IntroSkipAction => {
                let idx = SEGMENT_SKIP_OPTIONS
                    .iter()
                    .position(|a| *a == self.settings.segment_actions.intro)
                    .unwrap_or(0);
                self.open_picker(PickerKind::IntroSkip, idx);
                Vec::new()
            }
            SettingsRowId::OutroSkipAction => {
                let idx = SEGMENT_SKIP_OPTIONS
                    .iter()
                    .position(|a| *a == self.settings.segment_actions.outro)
                    .unwrap_or(0);
                self.open_picker(PickerKind::OutroSkip, idx);
                Vec::new()
            }
            SettingsRowId::PreferredSubtitleLanguage => {
                let idx =
                    language_option_index(self.settings.preferred_subtitle_language.as_deref());
                self.open_picker(PickerKind::SubtitleLanguage, idx);
                Vec::new()
            }
            SettingsRowId::SubtitleMode => {
                let idx = SUBTITLE_MODE_OPTIONS
                    .iter()
                    .position(|m| *m == self.settings.subtitle_mode)
                    .unwrap_or(0);
                self.open_picker(PickerKind::SubtitleMode, idx);
                Vec::new()
            }
            SettingsRowId::SubtitleSize => {
                let idx = subtitle_size_index(self.settings.subtitle_appearance.font_scale);
                self.open_picker(PickerKind::SubtitleSize, idx);
                Vec::new()
            }
            SettingsRowId::SubtitleBackground => {
                let idx = subtitle_bg_index(self.settings.subtitle_appearance.background_opacity);
                self.open_picker(PickerKind::SubtitleBackground, idx);
                Vec::new()
            }
            SettingsRowId::BurnSubtitles => {
                let idx = BURN_SUBTITLES_OPTIONS
                    .iter()
                    .position(|m| *m == self.settings.burn_subtitles)
                    .unwrap_or(2);
                self.open_picker(PickerKind::BurnSubtitles, idx);
                Vec::new()
            }
            SettingsRowId::PreferFmp4Hls => {
                self.settings.prefer_fmp4_hls = !self.settings.prefer_fmp4_hls;
                vec![self.save_action()]
            }
            SettingsRowId::AllowAv1 => {
                self.settings.allow_av1_direct_play = !self.settings.allow_av1_direct_play;
                vec![self.save_action()]
            }
            SettingsRowId::AutoplayNextEpisode => {
                self.settings.autoplay_next_episode = !self.settings.autoplay_next_episode;
                vec![self.save_action()]
            }
            SettingsRowId::ShowBackdrops => {
                self.settings.enable_backdrops = !self.settings.enable_backdrops;
                vec![self.save_action()]
            }
            SettingsRowId::ClearImageCache => {
                self.cache_cleared_feedback_sec = CACHE_CLEARED_FEEDBACK_SEC;
                vec![AppAction::ClearImageCache]
            }
            SettingsRowId::SwitchUser => vec![AppAction::SwitchUser],
            SettingsRowId::SwitchServer => vec![AppAction::SwitchServer],
            SettingsRowId::SignOut => vec![AppAction::SignOut],
        }
    }

    fn handle_modal_input(&mut self, event: &InputEvent) -> SettingsInputResult {
        let Some(modal_state) = self.modal else {
            return SettingsInputResult::default();
        };
        let count = self.modal_options(modal_state.kind).len();
        let vis_count = count
            .saturating_sub(modal_state.scroll_offset)
            .min(MODAL_MAX_VISIBLE_OPTIONS);
        let sheet = Self::modal_sheet_rect(count);
        match event {
            InputEvent::KeyDown { key, .. } => match key {
                KeyCode::Back => self.modal = None,
                KeyCode::Up => {
                    if let Some(m) = &mut self.modal {
                        m.focused_option = m.focused_option.saturating_sub(1);
                        m.sync_scroll(count);
                    }
                }
                KeyCode::Down => {
                    if let Some(m) = &mut self.modal {
                        if m.focused_option + 1 < count {
                            m.focused_option += 1;
                        }
                        m.sync_scroll(count);
                    }
                }
                KeyCode::Ok => {
                    self.modal = None;
                    return SettingsInputResult {
                        actions: self
                            .commit_modal_choice(modal_state.kind, modal_state.focused_option),
                        signal: None,
                    };
                }
                _ => {}
            },
            InputEvent::PointerWheel { delta_y, .. } => {
                if count > 0 {
                    if let Some(m) = &mut self.modal {
                        if *delta_y < -0.1 && m.focused_option + 1 < count {
                            m.focused_option += 1;
                            m.sync_scroll(count);
                        } else if *delta_y > 0.1 {
                            m.focused_option = m.focused_option.saturating_sub(1);
                            m.sync_scroll(count);
                        }
                    }
                }
            }
            InputEvent::PointerMove { x, y, .. } => {
                if let Some(slot) =
                    (0..vis_count).find(|&s| Self::modal_option_rect(sheet, s).contains(*x, *y))
                {
                    if let Some(m) = &mut self.modal {
                        m.focused_option = (m.scroll_offset + slot).min(count.saturating_sub(1));
                    }
                }
            }
            InputEvent::PointerDown {
                x,
                y,
                button: PointerButton::Primary,
            } => {
                if !sheet.contains(*x, *y) {
                    self.modal = None;
                } else if let Some(slot) =
                    (0..vis_count).find(|&s| Self::modal_option_rect(sheet, s).contains(*x, *y))
                {
                    let chosen = (modal_state.scroll_offset + slot).min(count.saturating_sub(1));
                    self.modal = None;
                    return SettingsInputResult {
                        actions: self.commit_modal_choice(modal_state.kind, chosen),
                        signal: None,
                    };
                }
            }
            _ => {}
        }
        SettingsInputResult::default()
    }

    fn handle_header_outcome(&mut self, outcome: HeaderEvent) -> SettingsInputResult {
        let mut res = SettingsInputResult::default();
        match outcome {
            HeaderEvent::Ignored | HeaderEvent::Consumed => {}
            HeaderEvent::NavigateBack => res.signal = Some(SettingsNavSignal::NavigateBack),
            HeaderEvent::SelectTab(HeaderTabId::Home) => {
                res.signal = Some(SettingsNavSignal::JumpToHome {
                    favorites_tab: false,
                })
            }
            HeaderEvent::SelectTab(HeaderTabId::Favorites) => {
                res.signal = Some(SettingsNavSignal::JumpToHome {
                    favorites_tab: true,
                })
            }
            HeaderEvent::SelectTab(_) => {}
            HeaderEvent::OpenSearch => res.signal = Some(SettingsNavSignal::OpenSearch),
            HeaderEvent::OpenSettings | HeaderEvent::FocusContentBelow => {
                self.focus_in_header = false;
                self.sync_vertical_scroll();
            }
            HeaderEvent::OpenUserMenu => self.focus_row(SettingsRowId::SwitchUser),
        }
        res
    }

    fn hit_test_row(
        &self,
        layouts: &[RowLayout],
        x: f32,
        y: f32,
    ) -> Option<(usize, SettingsRowId)> {
        layouts.iter().find_map(|item| {
            UiRect::new(
                item.rect.x,
                item.rect.y - self.scroll_y,
                item.rect.w,
                item.rect.h,
            )
            .contains(x, y)
            .then_some((item.index, item.row))
        })
    }

    pub fn handle_input(&mut self, event: &InputEvent) -> SettingsInputResult {
        let normalized_back;
        let event = if matches!(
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
        if self.modal.is_some() {
            return self.handle_modal_input(event);
        }
        let header_y = -self.scroll_y;
        let (layouts, total_h) = self.compute_layout();

        match event {
            InputEvent::PointerMove { x, y, .. } => {
                if self.header.hit_test(*x, *y, header_y).is_some() {
                    self.focus_in_header = true;
                    let _ = self.header.handle_input(event, header_y);
                } else if let Some((idx, _)) = self.hit_test_row(&layouts, *x, *y) {
                    self.focus_in_header = false;
                    self.focused_index = idx;
                }
                return SettingsInputResult::default();
            }
            InputEvent::PointerDown {
                x,
                y,
                button: PointerButton::Primary,
            } => {
                let h_out = self.header.handle_input(event, header_y);
                if h_out != HeaderEvent::Ignored {
                    self.focus_in_header = true;
                    return self.handle_header_outcome(h_out);
                }
                if let Some((idx, row)) = self.hit_test_row(&layouts, *x, *y) {
                    self.focus_in_header = false;
                    self.focused_index = idx;
                    return SettingsInputResult {
                        actions: self.activate_row(row),
                        signal: None,
                    };
                }
                return SettingsInputResult::default();
            }
            InputEvent::PointerWheel { delta_y, .. } => {
                if delta_y.abs() > 0.01 {
                    let max_sy = (total_h - LOGICAL_HEIGHT).max(0.0);
                    self.target_scroll_y =
                        (self.target_scroll_y - delta_y * 120.0).clamp(0.0, max_sy);
                }
                return SettingsInputResult::default();
            }
            _ => {}
        }

        if self.focus_in_header {
            let outcome = self.header.handle_input(event, header_y);
            if outcome != HeaderEvent::Ignored {
                return self.handle_header_outcome(outcome);
            }
        }

        let mut res = SettingsInputResult::default();
        if let InputEvent::KeyDown { key, .. } = event {
            let row = SettingsRowId::ALL[self.focused_index];
            match key {
                KeyCode::Back => res.signal = Some(SettingsNavSignal::NavigateBack),
                KeyCode::Search => res.signal = Some(SettingsNavSignal::OpenSearch),
                KeyCode::Home => {
                    res.signal = Some(SettingsNavSignal::JumpToHome {
                        favorites_tab: false,
                    })
                }
                KeyCode::Up if self.focused_index > 0 => {
                    self.focused_index -= 1;
                    self.sync_vertical_scroll();
                }
                KeyCode::Up => {
                    self.focus_in_header = true;
                    self.target_scroll_y = 0.0;
                    self.header.set_focused_slot(HeaderFocusSlot::BackButton);
                }
                KeyCode::Down if self.focused_index + 1 < SettingsRowId::ALL.len() => {
                    self.focused_index += 1;
                    self.sync_vertical_scroll();
                }
                KeyCode::Left => res.actions = self.step_row_horizontal(row, -1),
                KeyCode::Right => res.actions = self.step_row_horizontal(row, 1),
                KeyCode::Ok => res.actions = self.activate_row(row),
                _ => {}
            }
        }
        res
    }

    pub fn render(&self, canvas: &mut dyn ScreenCanvas) {
        let full_screen = UiRect::new(0.0, 0.0, LOGICAL_WIDTH, LOGICAL_HEIGHT);
        canvas.draw_quad(full_screen, QuadStyle::solid(TvColors::BG_CANVAS, 0.0));
        canvas.draw_gradient(
            UiRect::new(0.0, 0.0, LOGICAL_WIDTH, 420.0),
            UiColor::rgba(0x18, 0x22, 0x28, 72),
            UiColor::TRANSPARENT,
            true,
            0.0,
        );

        let (layouts, _) = self.compute_layout();

        // Pass 1: all visible SDF surfaces (account banner + row cards + pills/switches).
        let mut visible_banner_rect: Option<UiRect> = None;
        for item in &layouts {
            if let Some(banner_y) = item.account_banner_y {
                let draw_y = banner_y - self.scroll_y;
                if draw_y + ACCOUNT_BANNER_HEIGHT > -40.0 && draw_y < LOGICAL_HEIGHT + 40.0 {
                    let brect =
                        UiRect::new(CONTENT_X, draw_y, CONTENT_WIDTH, ACCOUNT_BANNER_HEIGHT);
                    self.render_account_banner_quads(canvas, brect);
                    visible_banner_rect = Some(brect);
                }
            }
            let row_y = item.rect.y - self.scroll_y;
            if row_y + item.rect.h >= -40.0 && row_y <= LOGICAL_HEIGHT + 40.0 {
                let vis_rect = UiRect::new(item.rect.x, row_y, item.rect.w, item.rect.h);
                let f_prog = self
                    .row_focus_progress
                    .get(item.index)
                    .copied()
                    .unwrap_or(0.0);
                self.render_row_quads(canvas, item.row, vis_rect, f_prog);
            }
        }

        // Optional resident avatar image pass between SDF batch and text batch.
        let mut banner_avatar_drawn = false;
        if let (Some(brect), Some(avatar_key)) =
            (visible_banner_rect, self.header.user_avatar_cache_key())
        {
            let badge_d = 48.0;
            let badge_rect = UiRect::new(
                brect.x + 22.0,
                brect.y + (brect.h - badge_d) * 0.5,
                badge_d,
                badge_d,
            );
            banner_avatar_drawn = canvas.draw_image(badge_rect, &avatar_key, badge_d * 0.5, 1.0);
        }

        // Pass 2: all visible text labels.
        for item in &layouts {
            if let Some(sec_y) = item.section_title_y {
                let draw_y = sec_y - self.scroll_y;
                if (-60.0..=LOGICAL_HEIGHT + 40.0).contains(&draw_y) {
                    canvas.draw_text(
                        (CONTENT_X + 4.0, draw_y + 8.0),
                        item.row.category().title(),
                        TextStyle::new(26.0, TvColors::TEXT_PRIMARY, FontWeight::Bold),
                    );
                }
            }
            if let Some(banner_y) = item.account_banner_y {
                let draw_y = banner_y - self.scroll_y;
                if draw_y + ACCOUNT_BANNER_HEIGHT > -40.0 && draw_y < LOGICAL_HEIGHT + 40.0 {
                    self.render_account_banner_text(
                        canvas,
                        UiRect::new(CONTENT_X, draw_y, CONTENT_WIDTH, ACCOUNT_BANNER_HEIGHT),
                        !banner_avatar_drawn,
                    );
                }
            }
            let row_y = item.rect.y - self.scroll_y;
            if row_y + item.rect.h >= -40.0 && row_y <= LOGICAL_HEIGHT + 40.0 {
                let vis_rect = UiRect::new(item.rect.x, row_y, item.rect.w, item.rect.h);
                let f_prog = self
                    .row_focus_progress
                    .get(item.index)
                    .copied()
                    .unwrap_or(0.0);
                self.render_row_text(canvas, item.row, vis_rect, f_prog);
            }
        }

        self.header.render(
            canvas,
            -self.scroll_y,
            self.focus_in_header && self.modal.is_none(),
        );
        if let Some(modal_state) = self.modal {
            self.render_modal(canvas, modal_state);
        }
    }

    fn account_banner_info(&self) -> (&str, String, &str) {
        match &self.session {
            Some(sess) => {
                let user = if sess.username.is_empty() {
                    "Jellyfin User"
                } else {
                    &sess.username
                };
                let srv = if sess.server_name.is_empty() {
                    sess.server_url.clone()
                } else {
                    format!("{} ({})", sess.server_name, sess.server_url)
                };
                (user, srv, sess.user_id.as_str())
            }
            None => (
                "No active session",
                "Sign in to sync playback progress and preferences".to_string(),
                "guest",
            ),
        }
    }

    fn render_account_banner_quads(&self, canvas: &mut dyn ScreenCanvas, rect: UiRect) {
        canvas.draw_quad(
            rect,
            QuadStyle::solid(TvColors::BG_PAPER, 8.0).with_border(1.0, TvColors::DIVIDER),
        );
        let (_, _, seed) = self.account_banner_info();
        let badge_d = 48.0;
        let badge_rect = UiRect::new(
            rect.x + 22.0,
            rect.y + (rect.h - badge_d) * 0.5,
            badge_d,
            badge_d,
        );
        canvas.draw_quad(
            badge_rect,
            QuadStyle::solid(TvColors::procedural_card_color(seed), badge_d * 0.5),
        );
    }

    fn render_account_banner_text(
        &self,
        canvas: &mut dyn ScreenCanvas,
        rect: UiRect,
        draw_initial_fallback: bool,
    ) {
        let (username, server_line, _) = self.account_banner_info();
        let badge_d = 48.0;
        let badge_rect = UiRect::new(
            rect.x + 22.0,
            rect.y + (rect.h - badge_d) * 0.5,
            badge_d,
            badge_d,
        );
        if draw_initial_fallback {
            let initial = username
                .chars()
                .find(|c| !c.is_whitespace())
                .map(|c| c.to_uppercase().to_string())
                .unwrap_or_else(|| "U".to_string());
            canvas.draw_text(
                (badge_rect.center().0, badge_rect.y + 11.0),
                &initial,
                TextStyle::new(20.0, TvColors::TEXT_PRIMARY, FontWeight::Bold)
                    .with_align(TextAlign::Center),
            );
        }
        let text_x = badge_rect.right() + 18.0;
        canvas.draw_text(
            (text_x, rect.y + 14.0),
            username,
            TextStyle::new(19.0, TvColors::TEXT_PRIMARY, FontWeight::Bold)
                .with_max_width(rect.w - 110.0),
        );
        canvas.draw_text(
            (text_x, rect.y + 42.0),
            &server_line,
            TextStyle::new(15.5, TvColors::TEXT_SECONDARY, FontWeight::Regular)
                .with_max_width(rect.w - 110.0),
        );
    }

    fn render_row_quads(
        &self,
        canvas: &mut dyn ScreenCanvas,
        row: SettingsRowId,
        rect: UiRect,
        focus: f32,
    ) {
        let eased = ease_out_cubic(focus);
        let draw_rect = rect.scaled_from_center(1.0 + 0.014 * eased);
        let is_destructive = row == SettingsRowId::SignOut;
        let accent_col = if is_destructive {
            TvColors::ERROR_MAIN
        } else {
            TvColors::ACCENT
        };

        canvas.draw_quad(
            draw_rect,
            QuadStyle::solid(TvColors::BG_SURFACE.lerp(TvColors::BG_CARD, eased), 8.0)
                .with_border(1.0 + 2.2 * eased, TvColors::DIVIDER.lerp(accent_col, eased))
                .with_shadow(10.0 * eased, accent_col.with_alpha(0.24 * eased)),
        );

        match row {
            SettingsRowId::MaxStreamingBitrate
            | SettingsRowId::PreferredAudioLanguage
            | SettingsRowId::IntroSkipAction
            | SettingsRowId::OutroSkipAction
            | SettingsRowId::PreferredSubtitleLanguage
            | SettingsRowId::SubtitleMode
            | SettingsRowId::SubtitleSize
            | SettingsRowId::SubtitleBackground
            | SettingsRowId::BurnSubtitles => {
                let (pill_w, pill_h) = (276.0, 44.0);
                let pill_rect = UiRect::new(
                    draw_rect.right() - pill_w - 24.0,
                    draw_rect.y + (draw_rect.h - pill_h) * 0.5,
                    pill_w,
                    pill_h,
                );
                let bg = TvColors::BG_BUBBLE.lerp(TvColors::ACCENT, eased);
                canvas.draw_quad(pill_rect, QuadStyle::solid(bg, 22.0));
            }
            SettingsRowId::PreferFmp4Hls => {
                self.render_toggle_switch_quads(canvas, draw_rect, self.fmp4_toggle_anim, eased);
            }
            SettingsRowId::AllowAv1 => {
                self.render_toggle_switch_quads(canvas, draw_rect, self.av1_toggle_anim, eased);
            }
            SettingsRowId::AutoplayNextEpisode => {
                self.render_toggle_switch_quads(
                    canvas,
                    draw_rect,
                    self.autoplay_toggle_anim,
                    eased,
                );
            }
            SettingsRowId::ShowBackdrops => {
                self.render_toggle_switch_quads(
                    canvas,
                    draw_rect,
                    self.backdrops_toggle_anim,
                    eased,
                );
            }
            SettingsRowId::ClearImageCache
            | SettingsRowId::SwitchUser
            | SettingsRowId::SwitchServer
            | SettingsRowId::SignOut => {
                let (pill_w, pill_h) = (196.0, 44.0);
                let pill_rect = UiRect::new(
                    draw_rect.right() - pill_w - 24.0,
                    draw_rect.y + (draw_rect.h - pill_h) * 0.5,
                    pill_w,
                    pill_h,
                );
                let bg = if is_destructive {
                    TvColors::BG_RAISED_BUTTON.lerp(TvColors::ERROR_MAIN, 0.35 + 0.65 * eased)
                } else {
                    TvColors::BG_RAISED_BUTTON.lerp(TvColors::ACCENT, eased)
                };
                canvas.draw_quad(pill_rect, QuadStyle::solid(bg, 6.0));
            }
        }
    }

    fn render_row_text(
        &self,
        canvas: &mut dyn ScreenCanvas,
        row: SettingsRowId,
        rect: UiRect,
        focus: f32,
    ) {
        let eased = ease_out_cubic(focus);
        let draw_rect = rect.scaled_from_center(1.0 + 0.014 * eased);
        let is_destructive = row == SettingsRowId::SignOut;
        let (text_x, max_label_w) = (draw_rect.x + 26.0, draw_rect.w - 390.0);
        let title_col = if is_destructive && eased > 0.35 {
            UiColor::rgb(0xFF, 0x8A, 0x80)
        } else {
            TvColors::TEXT_PRIMARY
        };
        let weight = if eased > 0.4 {
            FontWeight::Bold
        } else {
            FontWeight::Medium
        };
        canvas.draw_text(
            (text_x, draw_rect.y + 16.0),
            row.label(),
            TextStyle::new(19.0, title_col, weight).with_max_width(max_label_w),
        );
        canvas.draw_text(
            (text_x, draw_rect.y + 45.0),
            row.description(),
            TextStyle::new(15.0, TvColors::TEXT_SECONDARY, FontWeight::Regular)
                .with_max_width(max_label_w),
        );

        match row {
            SettingsRowId::MaxStreamingBitrate => {
                self.render_selector_pill_text(
                    canvas,
                    draw_rect,
                    &format!("<   {}   >", self.bitrate_preset.label()),
                    eased,
                );
            }
            SettingsRowId::PreferredAudioLanguage => {
                let label =
                    language_display_label(self.settings.preferred_audio_language.as_deref());
                self.render_selector_pill_text(
                    canvas,
                    draw_rect,
                    &format!("<   {label}   >"),
                    eased,
                );
            }
            SettingsRowId::IntroSkipAction => {
                let (label, _) = segment_skip_info(self.settings.segment_actions.intro);
                self.render_selector_pill_text(
                    canvas,
                    draw_rect,
                    &format!("<   {label}   >"),
                    eased,
                );
            }
            SettingsRowId::OutroSkipAction => {
                let (label, _) = segment_skip_info(self.settings.segment_actions.outro);
                self.render_selector_pill_text(
                    canvas,
                    draw_rect,
                    &format!("<   {label}   >"),
                    eased,
                );
            }
            SettingsRowId::PreferredSubtitleLanguage => {
                let label =
                    language_display_label(self.settings.preferred_subtitle_language.as_deref());
                self.render_selector_pill_text(
                    canvas,
                    draw_rect,
                    &format!("<   {label}   >"),
                    eased,
                );
            }
            SettingsRowId::SubtitleMode => {
                let (label, _) = subtitle_mode_info(self.settings.subtitle_mode);
                self.render_selector_pill_text(
                    canvas,
                    draw_rect,
                    &format!("<   {label}   >"),
                    eased,
                );
            }
            SettingsRowId::SubtitleSize => {
                let idx = subtitle_size_index(self.settings.subtitle_appearance.font_scale);
                let label = SUBTITLE_SIZE_OPTIONS[idx].1;
                self.render_selector_pill_text(
                    canvas,
                    draw_rect,
                    &format!("<   {label}   >"),
                    eased,
                );
            }
            SettingsRowId::SubtitleBackground => {
                let idx = subtitle_bg_index(self.settings.subtitle_appearance.background_opacity);
                let label = SUBTITLE_BG_OPTIONS[idx].1;
                self.render_selector_pill_text(
                    canvas,
                    draw_rect,
                    &format!("<   {label}   >"),
                    eased,
                );
            }
            SettingsRowId::BurnSubtitles => {
                let (label, _) = burn_mode_info(self.settings.burn_subtitles);
                self.render_selector_pill_text(
                    canvas,
                    draw_rect,
                    &format!("<   {label}   >"),
                    eased,
                );
            }
            SettingsRowId::PreferFmp4Hls => {
                self.render_toggle_switch_text(canvas, draw_rect, self.settings.prefer_fmp4_hls);
            }
            SettingsRowId::AllowAv1 => {
                self.render_toggle_switch_text(
                    canvas,
                    draw_rect,
                    self.settings.allow_av1_direct_play,
                );
            }
            SettingsRowId::AutoplayNextEpisode => {
                self.render_toggle_switch_text(
                    canvas,
                    draw_rect,
                    self.settings.autoplay_next_episode,
                );
            }
            SettingsRowId::ShowBackdrops => {
                self.render_toggle_switch_text(canvas, draw_rect, self.settings.enable_backdrops);
            }
            SettingsRowId::ClearImageCache => {
                let pill_label = if self.cache_cleared_feedback_sec > 0.0 {
                    "Cache Cleared"
                } else {
                    "Clear Cache"
                };
                self.render_action_pill_text(canvas, draw_rect, pill_label, false, eased);
            }
            SettingsRowId::SwitchUser | SettingsRowId::SwitchServer | SettingsRowId::SignOut => {
                self.render_action_pill_text(canvas, draw_rect, row.label(), is_destructive, eased);
            }
        }
    }

    fn render_selector_pill_text(
        &self,
        canvas: &mut dyn ScreenCanvas,
        row_rect: UiRect,
        value_text: &str,
        eased: f32,
    ) {
        let (pill_w, pill_h) = (276.0, 44.0);
        let pill_rect = UiRect::new(
            row_rect.right() - pill_w - 24.0,
            row_rect.y + (row_rect.h - pill_h) * 0.5,
            pill_w,
            pill_h,
        );
        let fg = TvColors::TEXT_PRIMARY.lerp(TvColors::ACCENT_CONTRAST, eased);
        let weight = if eased > 0.4 {
            FontWeight::Bold
        } else {
            FontWeight::Medium
        };
        canvas.draw_text(
            (pill_rect.center().0, pill_rect.y + 10.5),
            value_text,
            TextStyle::new(16.5, fg, weight)
                .with_align(TextAlign::Center)
                .with_max_width(pill_w - 20.0),
        );
    }

    fn render_toggle_switch_quads(
        &self,
        canvas: &mut dyn ScreenCanvas,
        row_rect: UiRect,
        anim_progress: f32,
        eased_focus: f32,
    ) {
        let t = ease_out_cubic(anim_progress);
        let (track_w, track_h, knob_d) = (58.0, 32.0, 24.0);
        let track_rect = UiRect::new(
            row_rect.right() - track_w - 26.0,
            row_rect.y + (row_rect.h - track_h) * 0.5,
            track_w,
            track_h,
        );
        let border_col = TvColors::TEXT_PRIMARY.with_alpha(0.65 * eased_focus);
        canvas.draw_quad(
            track_rect,
            QuadStyle::solid(
                TvColors::BG_RAISED_BUTTON.lerp(TvColors::ACCENT, t),
                track_h * 0.5,
            )
            .with_border(if eased_focus > 0.1 { 1.5 } else { 0.0 }, border_col),
        );
        let knob_x = track_rect.x + 4.0 + (track_w - knob_d - 8.0) * t;
        let knob_y = track_rect.y + (track_h - knob_d) * 0.5;
        canvas.draw_quad(
            UiRect::new(knob_x, knob_y, knob_d, knob_d),
            QuadStyle::solid(
                TvColors::TEXT_PRIMARY.lerp(TvColors::ACCENT_CONTRAST, t * 0.85),
                knob_d * 0.5,
            ),
        );
    }

    fn render_toggle_switch_text(
        &self,
        canvas: &mut dyn ScreenCanvas,
        row_rect: UiRect,
        enabled: bool,
    ) {
        let track_x = row_rect.right() - 58.0 - 26.0;
        let (state_label, label_col) = if enabled {
            ("On", TvColors::ACCENT)
        } else {
            ("Off", TvColors::TEXT_SECONDARY)
        };
        canvas.draw_text(
            (track_x - 16.0, row_rect.y + (row_rect.h - 22.0) * 0.5),
            state_label,
            TextStyle::new(16.5, label_col, FontWeight::Bold).with_align(TextAlign::Right),
        );
    }

    fn render_action_pill_text(
        &self,
        canvas: &mut dyn ScreenCanvas,
        row_rect: UiRect,
        label: &str,
        destructive: bool,
        eased: f32,
    ) {
        let (pill_w, pill_h) = (196.0, 44.0);
        let pill_rect = UiRect::new(
            row_rect.right() - pill_w - 24.0,
            row_rect.y + (row_rect.h - pill_h) * 0.5,
            pill_w,
            pill_h,
        );
        let fg = if destructive {
            TvColors::TEXT_PRIMARY
        } else {
            TvColors::TEXT_PRIMARY.lerp(TvColors::ACCENT_CONTRAST, eased)
        };
        canvas.draw_text(
            (pill_rect.center().0, pill_rect.y + 10.5),
            label,
            TextStyle::new(16.5, fg, FontWeight::Bold).with_align(TextAlign::Center),
        );
    }

    fn render_modal(&self, canvas: &mut dyn ScreenCanvas, modal: ActivePickerModal) {
        let fade = ease_out_cubic(self.modal_anim.max(0.15));
        canvas.draw_quad(
            UiRect::new(0.0, 0.0, LOGICAL_WIDTH, LOGICAL_HEIGHT),
            QuadStyle::solid(UiColor::rgba(10, 10, 10, 204).scale_alpha(fade), 0.0),
        );

        let options = self.modal_options(modal.kind);
        let title = Self::modal_title(modal.kind);
        let total = options.len();
        let sheet = Self::modal_sheet_rect(total);
        canvas.draw_quad(
            sheet,
            QuadStyle::solid(TvColors::BG_PAPER, 10.0)
                .with_border(1.5, TvColors::DIVIDER)
                .with_shadow(24.0, UiColor::rgba(0, 0, 0, 150)),
        );
        canvas.draw_quad(
            UiRect::new(sheet.x + 24.0, sheet.y + 68.0, sheet.w - 48.0, 1.0),
            QuadStyle::solid(TvColors::DIVIDER, 0.0),
        );
        canvas.draw_text(
            (sheet.x + 28.0, sheet.y + 24.0),
            title,
            TextStyle::new(24.0, TvColors::TEXT_PRIMARY, FontWeight::Bold),
        );

        let end = (modal.scroll_offset + MODAL_MAX_VISIBLE_OPTIONS).min(total);
        let list_clip = UiRect::new(
            sheet.x + 16.0,
            sheet.y + 82.0,
            sheet.w - 32.0,
            sheet.h - 98.0,
        );
        canvas.push_clip(list_clip);

        for (slot, idx) in (modal.scroll_offset..end).enumerate() {
            let (_, _, is_selected) = options[idx];
            let opt_rect = Self::modal_option_rect(sheet, slot);
            let is_focused = idx == modal.focused_option;
            if is_focused {
                canvas.draw_quad(opt_rect, QuadStyle::solid(TvColors::ACCENT, 6.0));
            } else if is_selected {
                canvas.draw_quad(opt_rect, QuadStyle::solid(TvColors::ACTION_HOVER, 6.0));
            }
            if is_selected {
                let check_col = if is_focused {
                    TvColors::ACCENT_CONTRAST
                } else {
                    TvColors::ACCENT
                };
                paint_checkmark_glyph(
                    canvas,
                    opt_rect.x + 24.0,
                    opt_rect.center().1,
                    15.0,
                    check_col,
                );
            }
        }
        if total > MODAL_MAX_VISIBLE_OPTIONS {
            let track_h = MODAL_MAX_VISIBLE_OPTIONS as f32 * 70.0 - 6.0;
            let track_y = sheet.y + 88.0;
            let track_x = sheet.right() - 14.0;
            canvas.draw_quad(
                UiRect::new(track_x, track_y, 4.0, track_h),
                QuadStyle::solid(TvColors::DIVIDER, 2.0),
            );
            let thumb_h = (track_h * (MODAL_MAX_VISIBLE_OPTIONS as f32 / total as f32)).max(28.0);
            let max_scroll = (total - MODAL_MAX_VISIBLE_OPTIONS) as f32;
            let thumb_y = track_y + (track_h - thumb_h) * (modal.scroll_offset as f32 / max_scroll);
            canvas.draw_quad(
                UiRect::new(track_x, thumb_y, 4.0, thumb_h),
                QuadStyle::solid(TvColors::ACCENT, 2.0),
            );
        }
        for (slot, idx) in (modal.scroll_offset..end).enumerate() {
            let (opt_label, opt_detail, _) = options[idx];
            let opt_rect = Self::modal_option_rect(sheet, slot);
            let is_focused = idx == modal.focused_option;
            let (primary_col, secondary_col) = if is_focused {
                (TvColors::ACCENT_CONTRAST, UiColor::rgba(0, 0, 0, 185))
            } else {
                (TvColors::TEXT_PRIMARY, TvColors::TEXT_SECONDARY)
            };
            let text_x = opt_rect.x + 50.0;
            canvas.draw_text(
                (text_x, opt_rect.y + 9.0),
                opt_label,
                TextStyle::new(18.0, primary_col, FontWeight::Bold)
                    .with_max_width(opt_rect.w - 66.0),
            );
            canvas.draw_text(
                (text_x, opt_rect.y + 35.0),
                opt_detail,
                TextStyle::new(14.0, secondary_col, FontWeight::Regular)
                    .with_max_width(opt_rect.w - 66.0),
            );
        }

        canvas.pop_clip();
    }
}

#[cfg(test)]
mod tests {
    use super::super::keyboard::{DrawCommand, DrawCommandList};
    use super::*;

    fn key_down(key: KeyCode) -> InputEvent {
        InputEvent::KeyDown { key, repeat: false }
    }

    #[test]
    fn settings_screen_cycles_selectors_toggles_booleans_and_emits_account_actions() {
        let mut screen = SettingsScreen::new();
        screen.header_mut().set_clock_override(Some((21, 30)));
        screen.set_session(Some(&AuthSession {
            server_id: "srv-1".to_string(),
            server_url: "https://jelly.example.com".to_string(),
            server_name: "Cinema".to_string(),
            user_id: "usr-1".to_string(),
            username: "Alice".to_string(),
            access_token: "tok".to_string(),
            device_id: "dev-1".to_string(),
            primary_image_tag: None,
            last_used_unix_ms: None,
        }));

        assert_eq!(
            screen.focused_row(),
            Some(SettingsRowId::MaxStreamingBitrate)
        );
        assert_eq!(screen.bitrate_preset(), MaxBitratePreset::Mbps80);

        let _ = screen.handle_input(&key_down(KeyCode::Ok));
        assert!(screen.is_modal_open());
        let _ = screen.handle_input(&key_down(KeyCode::Up));
        let modal_res = screen.handle_input(&key_down(KeyCode::Ok));
        assert!(!screen.is_modal_open());
        assert_eq!(screen.bitrate_preset(), MaxBitratePreset::Mbps120);
        assert_eq!(
            screen.settings().max_bitrate_bps,
            DEFAULT_DESKTOP_MAX_BITRATE_BPS
        );
        assert_eq!(modal_res.actions.len(), 1);

        let auto_res = screen.handle_input(&key_down(KeyCode::Left));
        assert_eq!(screen.bitrate_preset(), MaxBitratePreset::Auto);
        assert_eq!(screen.settings().max_bitrate_bps, 0);
        assert_eq!(auto_res.actions.len(), 1);

        let _ = screen.handle_input(&key_down(KeyCode::Down));
        assert_eq!(
            screen.focused_row(),
            Some(SettingsRowId::PreferredAudioLanguage)
        );
        assert_eq!(
            screen.handle_input(&key_down(KeyCode::Right)).actions.len(),
            1
        );
        assert_eq!(
            screen.settings().preferred_audio_language.as_deref(),
            Some("jpn")
        );
        // Open scrollable 11-option language modal and scroll to the bottom option.
        let _ = screen.handle_input(&key_down(KeyCode::Ok));
        assert!(screen.is_modal_open());
        for _ in 0..10 {
            let _ = screen.handle_input(&key_down(KeyCode::Down));
        }
        let mut modal_canvas = DrawCommandList::new();
        screen.render(&mut modal_canvas);
        assert!(modal_canvas
            .commands()
            .iter()
            .any(|cmd| matches!(cmd, DrawCommand::PushClip(_))));
        let _ = screen.handle_input(&key_down(KeyCode::Ok));
        assert_eq!(
            screen.settings().preferred_audio_language.as_deref(),
            Some("rus")
        );

        screen.focus_row(SettingsRowId::PreferFmp4Hls);
        assert_eq!(screen.handle_input(&key_down(KeyCode::Ok)).actions.len(), 1);
        assert!(!screen.settings().prefer_fmp4_hls);

        screen.focus_row(SettingsRowId::AllowAv1);
        assert_eq!(screen.handle_input(&key_down(KeyCode::Ok)).actions.len(), 1);
        assert!(!screen.settings().allow_av1_direct_play);

        screen.focus_row(SettingsRowId::AutoplayNextEpisode);
        assert_eq!(screen.handle_input(&key_down(KeyCode::Ok)).actions.len(), 1);
        assert!(!screen.settings().autoplay_next_episode);

        screen.focus_row(SettingsRowId::IntroSkipAction);
        assert_eq!(
            screen.handle_input(&key_down(KeyCode::Right)).actions.len(),
            1
        );
        assert_eq!(
            screen.settings().segment_actions.intro,
            SegmentSkipAction::AutoSkip
        );

        screen.focus_row(SettingsRowId::OutroSkipAction);
        assert_eq!(
            screen.handle_input(&key_down(KeyCode::Right)).actions.len(),
            1
        );
        assert_eq!(
            screen.settings().segment_actions.outro,
            SegmentSkipAction::AutoSkip
        );

        screen.focus_row(SettingsRowId::PreferredSubtitleLanguage);
        assert_eq!(
            screen.handle_input(&key_down(KeyCode::Right)).actions.len(),
            1
        );
        assert_eq!(
            screen.settings().preferred_subtitle_language.as_deref(),
            Some("jpn")
        );

        screen.focus_row(SettingsRowId::SubtitleMode);
        assert_eq!(
            screen.handle_input(&key_down(KeyCode::Right)).actions.len(),
            1
        );
        assert_eq!(
            screen.settings().subtitle_mode,
            SubtitleSelectionMode::Smart
        );

        screen.focus_row(SettingsRowId::SubtitleSize);
        assert_eq!(
            screen.handle_input(&key_down(KeyCode::Right)).actions.len(),
            1
        );
        assert!((screen.settings().subtitle_appearance.font_scale - 1.25).abs() < 1e-4);

        screen.focus_row(SettingsRowId::SubtitleBackground);
        assert_eq!(
            screen.handle_input(&key_down(KeyCode::Right)).actions.len(),
            1
        );
        assert!((screen.settings().subtitle_appearance.background_opacity - 0.25).abs() < 1e-4);

        screen.focus_row(SettingsRowId::BurnSubtitles);
        assert_eq!(
            screen.handle_input(&key_down(KeyCode::Right)).actions.len(),
            1
        );
        assert_eq!(screen.burn_subtitles_mode(), BurnSubtitlesMode::Always);

        screen.focus_row(SettingsRowId::ShowBackdrops);
        assert_eq!(screen.handle_input(&key_down(KeyCode::Ok)).actions.len(), 1);
        assert!(screen.settings().enable_backdrops);

        screen.focus_row(SettingsRowId::ClearImageCache);
        assert_eq!(
            screen.handle_input(&key_down(KeyCode::Ok)).actions,
            vec![AppAction::ClearImageCache]
        );

        for (row, expected_action) in [
            (SettingsRowId::SwitchUser, AppAction::SwitchUser),
            (SettingsRowId::SwitchServer, AppAction::SwitchServer),
            (SettingsRowId::SignOut, AppAction::SignOut),
        ] {
            screen.focus_row(row);
            assert_eq!(
                screen.handle_input(&key_down(KeyCode::Ok)).actions,
                vec![expected_action]
            );
        }

        let _ = screen.tick(0.05);
        assert!(screen.is_animating());
        for _ in 0..60 {
            let _ = screen.tick(0.05);
        }
        assert!(!screen.is_animating());
        // Scroll back to top and render top categories, then scroll to bottom and render Account.
        screen.focus_row(SettingsRowId::MaxStreamingBitrate);
        for _ in 0..30 {
            let _ = screen.tick(0.05);
        }
        let mut top_canvas = DrawCommandList::new();
        screen.render(&mut top_canvas);
        assert!(top_canvas.commands().iter().any(
            |cmd| matches!(cmd, DrawCommand::Text { text, .. } if text == SettingsCategory::Playback.title())
        ));
        screen.focus_row(SettingsRowId::SignOut);
        for _ in 0..30 {
            let _ = screen.tick(0.05);
        }
        let mut bot_canvas = DrawCommandList::new();
        screen.render(&mut bot_canvas);
        assert!(bot_canvas.commands().iter().any(
            |cmd| matches!(cmd, DrawCommand::Text { text, .. } if text == SettingsCategory::Account.title())
        ));
        assert_eq!(
            screen.handle_input(&key_down(KeyCode::Back)).signal,
            Some(SettingsNavSignal::NavigateBack)
        );
    }
}
