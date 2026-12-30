use std::collections::BTreeMap;

use serde::{Deserialize, Deserializer, Serialize};

use crate::media::{ChapterInfo, MediaSourceInfo, MediaStream};
use crate::serde_helpers::{
    deserialize_non_negative_opt_u32, deserialize_non_negative_opt_u64,
    deserialize_non_negative_u64, deserialize_string_map, null_to_default,
};
use crate::settings::{MediaSegmentPreferences, SubtitleSelectionMode, UserSettings};

// Jellyfin timestamps use 100ns ticks.
pub const TICKS_PER_MS: u64 = 10_000;
pub const TICKS_PER_SECOND: u64 = 10_000_000;

#[inline]
pub const fn ticks_to_ms(ticks: u64) -> u64 {
    ticks / TICKS_PER_MS
}

#[inline]
pub const fn ms_to_ticks(ms: u64) -> u64 {
    ms.saturating_mul(TICKS_PER_MS)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PlayMethod {
    #[default]
    DirectPlay,
    DirectStream,
    Transcode,
}

impl PlayMethod {
    pub const fn as_jellyfin_str(&self) -> &'static str {
        match self {
            Self::DirectPlay => "DirectPlay",
            Self::DirectStream => "DirectStream",
            Self::Transcode => "Transcode",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum MediaTransportProtocol {
    #[default]
    HttpProgressive,
    Fmp4Hls,
}

impl MediaTransportProtocol {
    pub const fn webos_transport_type(&self) -> &'static str {
        match self {
            Self::HttpProgressive => "URI",
            Self::Fmp4Hls => "HLS",
        }
    }

    pub const fn recommended_tv_buffer_bytes(&self) -> usize {
        match self {
            Self::HttpProgressive => 32 * 1024 * 1024,
            Self::Fmp4Hls => 24 * 1024 * 1024,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SubtitleDelivery {
    #[default]
    None,
    ExternalText {
        stream_index: u32,
        url: String,
        format: String,
    },
    ServerBurnIn {
        stream_index: u32,
        format: String,
    },
    Embedded {
        stream_index: u32,
        codec: String,
        external_url: Option<String>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubtitleCue {
    pub index: usize,
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
}

impl SubtitleCue {
    #[inline]
    pub const fn is_active_at(&self, timestamp_ms: u64) -> bool {
        timestamp_ms >= self.start_ms && timestamp_ms < self.end_ms
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubtitleTrackData {
    pub stream_index: u32,
    pub language: Option<String>,
    pub format: String,
    #[serde(default, deserialize_with = "null_to_default")]
    pub cues: Vec<SubtitleCue>,
}

impl SubtitleTrackData {
    pub fn new(
        stream_index: u32,
        language: Option<String>,
        format: impl Into<String>,
        cues: Vec<SubtitleCue>,
    ) -> Self {
        let mut track = Self {
            stream_index,
            language,
            format: format.into(),
            cues,
        };
        track.sort_cues();
        track
    }

    pub fn sort_cues(&mut self) {
        self.cues.sort_by(|a, b| {
            a.start_ms
                .cmp(&b.start_ms)
                .then_with(|| a.end_ms.cmp(&b.end_ms))
                .then_with(|| a.index.cmp(&b.index))
        });
    }

    pub fn active_cues_at(
        &self,
        playback_position_ms: u64,
        subtitle_offset_ms: i64,
    ) -> Vec<&SubtitleCue> {
        let effective_signed = i128::from(playback_position_ms) - i128::from(subtitle_offset_ms);
        let Ok(effective_ms) = u64::try_from(effective_signed) else {
            return Vec::new();
        };

        self.cues
            .iter()
            .filter(|cue| cue.is_active_at(effective_ms))
            .collect()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum MediaSegmentType {
    #[default]
    #[serde(alias = "intro")]
    Intro,
    #[serde(alias = "outro", alias = "Credits", alias = "credits")]
    Outro,
    #[serde(alias = "recap")]
    Recap,
    #[serde(alias = "preview")]
    Preview,
    #[serde(alias = "commercial")]
    Commercial,
    #[serde(untagged)]
    Unknown(String),
}

impl MediaSegmentType {
    pub fn skip_button_label(&self) -> &'static str {
        match self {
            Self::Intro => "Skip Intro",
            Self::Outro => "Skip Credits",
            Self::Recap => "Skip Recap",
            Self::Preview => "Skip Preview",
            Self::Commercial => "Skip Ad",
            Self::Unknown(_) => "Skip Segment",
        }
    }

    const fn default_priority(&self) -> u8 {
        match self {
            Self::Intro | Self::Outro | Self::Recap | Self::Commercial => 2,
            Self::Preview => 1,
            Self::Unknown(_) => 0,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct MediaSegment {
    pub id: String,
    pub item_id: String,
    pub kind: MediaSegmentType,
    pub start_ms: u64,
    pub end_ms: u64,
}

impl<'de> Deserialize<'de> for MediaSegment {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        #[derive(Deserialize)]
        struct RawMediaSegment {
            #[serde(default, deserialize_with = "null_to_default", alias = "Id")]
            id: String,
            #[serde(default, deserialize_with = "null_to_default", alias = "ItemId")]
            item_id: String,
            #[serde(default, deserialize_with = "null_to_default", alias = "Type")]
            kind: MediaSegmentType,
            #[serde(default, deserialize_with = "deserialize_non_negative_opt_u64")]
            start_ms: Option<u64>,
            #[serde(default, deserialize_with = "deserialize_non_negative_opt_u64")]
            end_ms: Option<u64>,
            #[serde(
                default,
                deserialize_with = "deserialize_non_negative_opt_u64",
                alias = "StartTicks"
            )]
            start_ticks: Option<u64>,
            #[serde(
                default,
                deserialize_with = "deserialize_non_negative_opt_u64",
                alias = "EndTicks"
            )]
            end_ticks: Option<u64>,
        }

        let raw = RawMediaSegment::deserialize(deserializer)?;
        let start_ms = raw
            .start_ms
            .or_else(|| raw.start_ticks.map(ticks_to_ms))
            .unwrap_or(0);
        let end_ms = raw
            .end_ms
            .or_else(|| raw.end_ticks.map(ticks_to_ms))
            .unwrap_or(0);

        Ok(Self {
            id: raw.id,
            item_id: raw.item_id,
            kind: raw.kind,
            start_ms,
            end_ms,
        })
    }
}

impl MediaSegment {
    pub fn from_ticks(
        id: impl Into<String>,
        item_id: impl Into<String>,
        kind: MediaSegmentType,
        start_ticks: u64,
        end_ticks: u64,
    ) -> Self {
        Self {
            id: id.into(),
            item_id: item_id.into(),
            kind,
            start_ms: ticks_to_ms(start_ticks),
            end_ms: ticks_to_ms(end_ticks),
        }
    }

    #[inline]
    pub const fn contains_ms(&self, position_ms: u64) -> bool {
        position_ms >= self.start_ms && position_ms < self.end_ms
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SegmentSkipAction {
    None,
    #[default]
    AskToSkip,
    AutoSkip,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PlaybackPlan {
    #[serde(default, deserialize_with = "null_to_default")]
    pub item_id: String,
    #[serde(default, deserialize_with = "null_to_default")]
    pub item_title: String,
    #[serde(default)]
    pub series_title: Option<String>,
    #[serde(default)]
    pub episode_code: Option<String>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub media_source_id: String,
    #[serde(default, deserialize_with = "null_to_default")]
    pub play_session_id: String,
    #[serde(default, deserialize_with = "null_to_default")]
    pub stream_url: String,
    #[serde(default, deserialize_with = "null_to_default")]
    pub play_method: PlayMethod,
    #[serde(default, deserialize_with = "null_to_default")]
    pub transport: MediaTransportProtocol,
    #[serde(default)]
    pub container: Option<String>,
    #[serde(default)]
    pub video_codec: Option<String>,
    #[serde(default)]
    pub audio_codec: Option<String>,
    #[serde(default, deserialize_with = "deserialize_non_negative_opt_u32")]
    pub width: Option<u32>,
    #[serde(default, deserialize_with = "deserialize_non_negative_opt_u32")]
    pub height: Option<u32>,
    #[serde(default)]
    pub video_range_type: Option<String>,
    #[serde(default, deserialize_with = "deserialize_non_negative_opt_u64")]
    pub source_bitrate_bps: Option<u64>,
    #[serde(default, deserialize_with = "deserialize_non_negative_u64")]
    pub max_bitrate_bps: u64,
    #[serde(default, deserialize_with = "deserialize_non_negative_u64")]
    pub start_position_ms: u64,
    #[serde(default, deserialize_with = "deserialize_non_negative_opt_u64")]
    pub duration_ms: Option<u64>,
    #[serde(default)]
    pub prev_episode_id: Option<String>,
    #[serde(default)]
    pub next_episode_id: Option<String>,
    #[serde(default, deserialize_with = "deserialize_non_negative_opt_u32")]
    pub selected_audio_stream_index: Option<u32>,
    #[serde(default, deserialize_with = "deserialize_non_negative_opt_u32")]
    pub selected_subtitle_stream_index: Option<u32>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub subtitle_delivery: SubtitleDelivery,
    #[serde(default, deserialize_with = "null_to_default")]
    pub audio_tracks: Vec<MediaStream>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub subtitle_tracks: Vec<MediaStream>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub chapters: Vec<ChapterInfo>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub segments: Vec<MediaSegment>,
    #[serde(default, deserialize_with = "deserialize_string_map")]
    pub http_headers: BTreeMap<String, String>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub transcode_reasons: Vec<String>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub allow_av1_fallback: bool,
}

impl PlaybackPlan {
    pub fn active_segment_at(&self, position_ms: u64) -> Option<&MediaSegment> {
        let mut best: Option<&MediaSegment> = None;
        for seg in self.segments.iter().filter(|s| s.contains_ms(position_ms)) {
            if best.is_none_or(|cur| seg.kind.default_priority() > cur.kind.default_priority()) {
                best = Some(seg);
            }
        }
        best
    }

    pub fn active_actionable_segment_at(
        &self,
        position_ms: u64,
        prefs: &MediaSegmentPreferences,
    ) -> Option<(&MediaSegment, SegmentSkipAction)> {
        let rank_of = |a: SegmentSkipAction| match a {
            SegmentSkipAction::AutoSkip => 2u8,
            SegmentSkipAction::AskToSkip => 1u8,
            SegmentSkipAction::None => 0u8,
        };
        let mut best: Option<(&MediaSegment, SegmentSkipAction)> = None;
        for seg in self.segments.iter().filter(|s| s.contains_ms(position_ms)) {
            let action = prefs.action_for(&seg.kind);
            if action != SegmentSkipAction::None
                && best.is_none_or(|(_, cur)| rank_of(action) > rank_of(cur))
            {
                best = Some((seg, action));
            }
        }
        best
    }

    pub fn player_audio_track_ordinal(&self, stream_index: u32) -> Option<usize> {
        // Server HLS/remux output contains only the single selected audio stream at ordinal 0.
        if self.play_method != PlayMethod::DirectPlay {
            Some(0)
        } else {
            self.audio_tracks
                .iter()
                .position(|s| s.index == stream_index)
        }
    }

    pub fn embedded_subtitle_track_ordinal(&self, stream_index: u32) -> Option<usize> {
        self.subtitle_tracks
            .iter()
            .filter(|s| !s.is_external)
            .position(|s| s.index == stream_index)
    }

    #[inline]
    pub const fn requires_renegotiation_for_audio_switch(&self) -> bool {
        !matches!(self.play_method, PlayMethod::DirectPlay)
    }

    #[inline]
    pub const fn requires_active_encoding_cleanup(&self) -> bool {
        !matches!(self.play_method, PlayMethod::DirectPlay)
    }

    #[inline]
    pub const fn recommended_tv_buffer_bytes(&self) -> usize {
        self.transport.recommended_tv_buffer_bytes()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PlaybackReportEvent {
    #[default]
    TimeUpdate,
    Pause,
    Unpause,
    AudioTrackChange,
    SubtitleTrackChange,
    VolumeChange,
    QualityChange,
    PlaybackRateChange,
    SubtitleOffsetChange,
    StateChange,
}

impl PlaybackReportEvent {
    pub const fn as_jellyfin_str(&self) -> &'static str {
        match self {
            Self::TimeUpdate => "TimeUpdate",
            Self::Pause => "Pause",
            Self::Unpause => "Unpause",
            Self::AudioTrackChange => "AudioTrackChange",
            Self::SubtitleTrackChange => "SubtitleTrackChange",
            Self::VolumeChange => "VolumeChange",
            Self::QualityChange => "QualityChange",
            Self::PlaybackRateChange => "PlaybackRateChange",
            Self::SubtitleOffsetChange => "SubtitleOffsetChange",
            Self::StateChange => "StateChange",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct PlaybackProgressReport {
    #[serde(deserialize_with = "null_to_default", alias = "item_id")]
    pub item_id: String,
    #[serde(deserialize_with = "null_to_default", alias = "media_source_id")]
    pub media_source_id: String,
    #[serde(deserialize_with = "null_to_default", alias = "play_session_id")]
    pub play_session_id: String,
    #[serde(deserialize_with = "null_to_default", alias = "play_method")]
    pub play_method: PlayMethod,
    #[serde(
        deserialize_with = "deserialize_non_negative_u64",
        alias = "position_ticks"
    )]
    pub position_ticks: u64,
    #[serde(deserialize_with = "null_to_default", alias = "is_paused")]
    pub is_paused: bool,
    #[serde(deserialize_with = "null_to_default", alias = "is_muted")]
    pub is_muted: bool,
    #[serde(deserialize_with = "null_to_default", alias = "volume_level")]
    pub volume_level: u8,
    #[serde(
        deserialize_with = "deserialize_non_negative_opt_u32",
        alias = "audio_stream_index"
    )]
    pub audio_stream_index: Option<u32>,
    #[serde(
        deserialize_with = "deserialize_non_negative_opt_u32",
        alias = "subtitle_stream_index"
    )]
    pub subtitle_stream_index: Option<u32>,
    #[serde(deserialize_with = "null_to_default", alias = "can_seek")]
    pub can_seek: bool,
    #[serde(deserialize_with = "null_to_default", alias = "event_name")]
    pub event_name: PlaybackReportEvent,
    #[serde(deserialize_with = "null_to_default", alias = "failed")]
    pub failed: bool,
}

pub fn languages_match(stream_lang: Option<&str>, target: &str) -> bool {
    stream_lang
        .is_some_and(|actual| canonical_language_code(actual) == canonical_language_code(target))
}

pub fn canonical_language_code(code: &str) -> String {
    let lower = code.trim().to_ascii_lowercase();
    match lower.as_str() {
        "en" | "eng" => "eng".to_string(),
        "ja" | "jpn" => "jpn".to_string(),
        "de" | "deu" | "ger" => "deu".to_string(),
        "fr" | "fra" | "fre" => "fra".to_string(),
        "es" | "spa" => "spa".to_string(),
        "it" | "ita" => "ita".to_string(),
        "pt" | "por" => "por".to_string(),
        "zh" | "zho" | "chi" => "zho".to_string(),
        "ko" | "kor" => "kor".to_string(),
        "ru" | "rus" => "rus".to_string(),
        "nl" | "nld" | "dut" => "nld".to_string(),
        "pl" | "pol" => "pol".to_string(),
        "sv" | "swe" => "swe".to_string(),
        "cs" | "ces" | "cze" => "ces".to_string(),
        "tr" | "tur" => "tur".to_string(),
        "ar" | "ara" => "ara".to_string(),
        "hi" | "hin" => "hin".to_string(),
        "th" | "tha" => "tha".to_string(),
        "vi" | "vie" => "vie".to_string(),
        "id" | "ind" => "ind".to_string(),
        "uk" | "ukr" => "ukr".to_string(),
        "el" | "ell" | "gre" => "ell".to_string(),
        "he" | "heb" => "heb".to_string(),
        "fi" | "fin" => "fin".to_string(),
        "da" | "dan" => "dan".to_string(),
        "no" | "nor" | "nob" | "nno" => "nor".to_string(),
        "hu" | "hun" => "hun".to_string(),
        "ro" | "ron" | "rum" => "ron".to_string(),
        _ => lower,
    }
}

pub fn select_preferred_audio_stream(
    audios: &[MediaStream],
    default_audio_stream_index: Option<u32>,
    requested: Option<u32>,
    settings: &UserSettings,
) -> Option<u32> {
    if let Some(idx) = requested.filter(|&i| audios.iter().any(|s| s.index == i)) {
        return Some(idx);
    }
    if let Some(pref) = settings
        .preferred_audio_language
        .as_deref()
        .filter(|s| !s.trim().is_empty())
    {
        if let Some(hit) = audios
            .iter()
            .find(|s| s.is_default && languages_match(s.language.as_deref(), pref))
            .or_else(|| {
                audios
                    .iter()
                    .find(|s| languages_match(s.language.as_deref(), pref))
            })
        {
            return Some(hit.index);
        }
    }
    default_audio_stream_index
        .filter(|&i| audios.iter().any(|s| s.index == i))
        .or_else(|| audios.iter().find(|s| s.is_default).map(|s| s.index))
        .or_else(|| audios.first().map(|s| s.index))
}

pub fn select_preferred_subtitle_stream(
    subs: &[MediaStream],
    default_subtitle_stream_index: Option<u32>,
    audio_language: Option<&str>,
    settings: &UserSettings,
) -> Option<u32> {
    let pref = settings
        .preferred_subtitle_language
        .as_deref()
        .filter(|s| !s.trim().is_empty());
    let matches_pref = |s: &&MediaStream| match pref {
        Some(l) => languages_match(s.language.as_deref(), l),
        None => true,
    };

    match settings.subtitle_mode {
        SubtitleSelectionMode::None => None,
        SubtitleSelectionMode::OnlyForced => subs
            .iter()
            .find(|s| s.is_forced && matches_pref(s))
            .map(|s| s.index),
        SubtitleSelectionMode::Always => pref
            .and_then(|l| {
                subs.iter()
                    .find(|s| !s.is_forced && languages_match(s.language.as_deref(), l))
                    .or_else(|| {
                        subs.iter()
                            .find(|s| languages_match(s.language.as_deref(), l))
                    })
                    .map(|s| s.index)
            })
            .or_else(|| {
                default_subtitle_stream_index.filter(|&i| subs.iter().any(|s| s.index == i))
            })
            .or_else(|| subs.iter().find(|s| s.is_default).map(|s| s.index)),
        SubtitleSelectionMode::Smart => {
            let Some(sub_lang) = pref else {
                return select_default_subtitle_stream(subs, default_subtitle_stream_index, pref);
            };
            if !languages_match(audio_language, sub_lang) {
                subs.iter()
                    .find(|s| !s.is_forced && languages_match(s.language.as_deref(), sub_lang))
                    .or_else(|| {
                        subs.iter()
                            .find(|s| languages_match(s.language.as_deref(), sub_lang))
                    })
                    .map(|s| s.index)
                    .or_else(|| {
                        default_subtitle_stream_index.filter(|&i| {
                            subs.iter().any(|s| {
                                s.index == i
                                    && s.language.as_deref().is_none_or(|sl| {
                                        let t = sl.trim();
                                        t.is_empty() || t.eq_ignore_ascii_case("und")
                                    })
                            })
                        })
                    })
            } else {
                subs.iter()
                    .find(|s| s.is_forced && languages_match(s.language.as_deref(), sub_lang))
                    .map(|s| s.index)
            }
        }
        SubtitleSelectionMode::Default => {
            select_default_subtitle_stream(subs, default_subtitle_stream_index, pref)
        }
    }
}

fn select_default_subtitle_stream(
    subs: &[MediaStream],
    default_subtitle_stream_index: Option<u32>,
    pref: Option<&str>,
) -> Option<u32> {
    if let Some(sub_lang) = pref {
        if let Some(hit) = subs.iter().find(|s| {
            (s.is_default || s.is_forced) && languages_match(s.language.as_deref(), sub_lang)
        }) {
            return Some(hit.index);
        }
    }
    default_subtitle_stream_index
        .filter(|&i| subs.iter().any(|s| s.index == i))
        .or_else(|| {
            subs.iter()
                .find(|s| {
                    (s.is_default || s.is_forced)
                        && pref.is_none_or(|l| languages_match(s.language.as_deref(), l))
                })
                .map(|s| s.index)
        })
        .or_else(|| subs.iter().find(|s| s.is_default).map(|s| s.index))
}

impl MediaSourceInfo {
    pub fn select_audio_stream_index(
        &self,
        requested: Option<u32>,
        settings: &UserSettings,
    ) -> Option<u32> {
        let audios: Vec<MediaStream> = self.audio_streams().into_iter().cloned().collect();
        select_preferred_audio_stream(
            &audios,
            self.default_audio_stream_index,
            requested,
            settings,
        )
    }

    pub fn select_subtitle_stream_index(
        &self,
        chosen_audio_index: Option<u32>,
        settings: &UserSettings,
    ) -> Option<u32> {
        let subs: Vec<MediaStream> = self.subtitle_streams().into_iter().cloned().collect();
        let audio_lang = chosen_audio_index
            .and_then(|idx| self.media_streams.iter().find(|s| s.index == idx))
            .and_then(|s| s.language.as_deref());
        select_preferred_subtitle_stream(
            &subs,
            self.default_subtitle_stream_index,
            audio_lang,
            settings,
        )
    }
}
