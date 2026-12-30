use serde::{Deserialize, Serialize};

use crate::playback::{MediaSegmentType, SegmentSkipAction};
use crate::serde_helpers::null_to_default;

pub const DEFAULT_TV_MAX_BITRATE_BPS: u64 = 80_000_000;
pub const DEFAULT_DESKTOP_MAX_BITRATE_BPS: u64 = 120_000_000;
pub const DEFAULT_IMAGE_CACHE_MAX_BYTES: usize = 24 * 1024 * 1024;
pub const DEFAULT_TEXTURE_CACHE_MAX_BYTES: usize = 32 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum BurnSubtitlesMode {
    Auto,
    OnlyImageFormats,
    #[default]
    AllComplexFormats,
    Always,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SubtitleSelectionMode {
    #[default]
    Default,
    Always,
    OnlyForced,
    None,
    Smart,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SubtitleAppearance {
    pub font_scale: f32,
    pub text_color_rgba: [u8; 4],
    pub background_opacity: f32,
    pub drop_shadow: bool,
    pub bottom_margin_px: f32,
    /// Positive delays cues; negative advances cues (ms).
    pub offset_ms: i64,
}

impl Default for SubtitleAppearance {
    fn default() -> Self {
        Self {
            font_scale: 1.0,
            text_color_rgba: [255, 255, 255, 255],
            background_opacity: 0.0,
            drop_shadow: true,
            bottom_margin_px: 72.0,
            offset_ms: 0,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MediaSegmentPreferences {
    #[serde(deserialize_with = "null_to_default")]
    pub intro: SegmentSkipAction,
    #[serde(deserialize_with = "null_to_default")]
    pub outro: SegmentSkipAction,
    #[serde(deserialize_with = "null_to_default")]
    pub recap: SegmentSkipAction,
    #[serde(deserialize_with = "null_to_default")]
    pub preview: SegmentSkipAction,
    #[serde(deserialize_with = "null_to_default")]
    pub commercial: SegmentSkipAction,
}

impl Default for MediaSegmentPreferences {
    fn default() -> Self {
        Self {
            intro: SegmentSkipAction::AskToSkip,
            outro: SegmentSkipAction::AskToSkip,
            recap: SegmentSkipAction::AskToSkip,
            preview: SegmentSkipAction::None,
            commercial: SegmentSkipAction::AskToSkip,
        }
    }
}

impl MediaSegmentPreferences {
    pub fn action_for(&self, kind: &MediaSegmentType) -> SegmentSkipAction {
        match kind {
            MediaSegmentType::Intro => self.intro,
            MediaSegmentType::Outro => self.outro,
            MediaSegmentType::Recap => self.recap,
            MediaSegmentType::Preview => self.preview,
            MediaSegmentType::Commercial => self.commercial,
            MediaSegmentType::Unknown(_) => SegmentSkipAction::None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UserSettings {
    pub max_bitrate_bps: u64,
    #[serde(deserialize_with = "null_to_default")]
    pub burn_subtitles: BurnSubtitlesMode,
    pub always_burn_in_subtitle_when_transcoding: bool,
    pub prefer_fmp4_hls: bool,
    pub enable_backdrops: bool,
    pub autoplay_next_episode: bool,
    pub allow_av1_direct_play: bool,
    pub skip_forward_seconds: u32,
    pub skip_back_seconds: u32,
    pub preferred_audio_language: Option<String>,
    pub preferred_subtitle_language: Option<String>,
    #[serde(deserialize_with = "null_to_default")]
    pub subtitle_mode: SubtitleSelectionMode,
    #[serde(deserialize_with = "null_to_default")]
    pub subtitle_appearance: SubtitleAppearance,
    #[serde(deserialize_with = "null_to_default")]
    pub segment_actions: MediaSegmentPreferences,
    pub image_cache_max_bytes: usize,
    pub texture_cache_max_bytes: usize,
}

impl Default for UserSettings {
    fn default() -> Self {
        Self::default_tv()
    }
}

impl UserSettings {
    pub fn default_tv() -> Self {
        Self {
            max_bitrate_bps: DEFAULT_TV_MAX_BITRATE_BPS,
            burn_subtitles: BurnSubtitlesMode::AllComplexFormats,
            always_burn_in_subtitle_when_transcoding: true,
            prefer_fmp4_hls: true,
            enable_backdrops: false,
            autoplay_next_episode: true,
            allow_av1_direct_play: true,
            skip_forward_seconds: 30,
            skip_back_seconds: 10,
            preferred_audio_language: None,
            preferred_subtitle_language: None,
            subtitle_mode: SubtitleSelectionMode::Default,
            subtitle_appearance: SubtitleAppearance::default(),
            segment_actions: MediaSegmentPreferences::default(),
            image_cache_max_bytes: DEFAULT_IMAGE_CACHE_MAX_BYTES,
            texture_cache_max_bytes: DEFAULT_TEXTURE_CACHE_MAX_BYTES,
        }
    }

    pub fn default_desktop() -> Self {
        Self {
            max_bitrate_bps: DEFAULT_DESKTOP_MAX_BITRATE_BPS,
            burn_subtitles: BurnSubtitlesMode::Auto,
            enable_backdrops: true,
            image_cache_max_bytes: 64 * 1024 * 1024,
            texture_cache_max_bytes: 128 * 1024 * 1024,
            ..Self::default_tv()
        }
    }
}
