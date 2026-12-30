use std::collections::BTreeMap;
use std::fmt;

use beroe_backend::{AudioCapabilities, AudioOutputKind, CodecCapabilities};
use beroe_models::{
    deserialize_non_negative_u64, ms_to_ticks, null_to_default, ticks_to_ms, BurnSubtitlesMode,
    ChapterInfo, MediaItem, MediaProtocol, MediaSegment, MediaSegmentType, MediaSourceInfo,
    MediaStream, MediaTransportProtocol, PlayMethod, PlaybackPlan, PlaybackProgressReport,
    PlaybackReportEvent, SubtitleDelivery, SubtitleSelectionMode, UserSettings,
};
use serde::{Deserialize, Serialize};

use crate::http::{
    append_api_key_if_same_origin, encode_path_segment, is_same_origin, HttpError,
    JellyfinHttpClient,
};

const DEFAULT_MUSIC_TRANSCODE_BITRATE_BPS: u64 = 384_000;
const SEGMENT_TYPES_QUERY: &str = "Intro,Outro,Recap,Preview,Commercial";

pub type PlaybackResult<T> = Result<T, PlaybackError>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PlaybackError {
    InvalidRequest { reason: String },
    ServerErrorCode { code: String },
    NoCompatibleStream { item_id: String },
    Http(HttpError),
}

impl fmt::Display for PlaybackError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidRequest { reason } => write!(f, "invalid playback request: {reason}"),
            Self::ServerErrorCode { code } => write!(f, "playback error code: {code}"),
            Self::NoCompatibleStream { item_id } => {
                write!(f, "no compatible stream for {item_id}")
            }
            Self::Http(err) => write!(f, "{err}"),
        }
    }
}

impl std::error::Error for PlaybackError {}

impl From<HttpError> for PlaybackError {
    fn from(value: HttpError) -> Self {
        Self::Http(value)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct DeviceProfile {
    pub name: String,
    pub max_streaming_bitrate: u64,
    pub max_static_bitrate: u64,
    pub music_streaming_transcoding_bitrate: u64,
    pub direct_play_profiles: Vec<DirectPlayProfile>,
    pub transcoding_profiles: Vec<TranscodingProfile>,
    pub codec_profiles: Vec<CodecProfile>,
    pub subtitle_profiles: Vec<SubtitleProfile>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct DirectPlayProfile {
    #[serde(rename = "Type")]
    pub media_type: String,
    pub container: String,
    pub video_codec: String,
    pub audio_codec: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct TranscodingProfile {
    #[serde(rename = "Type")]
    pub media_type: String,
    pub context: String,
    pub protocol: String,
    pub container: String,
    pub video_codec: String,
    pub audio_codec: String,
    pub max_audio_channels: String,
    pub min_segments: u32,
    pub segment_length: u32,
    pub break_on_non_key_frames: bool,
    pub enable_subtitles_in_manifest: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct CodecProfile {
    #[serde(rename = "Type")]
    pub kind: String,
    pub codec: String,
    pub conditions: Vec<ProfileCondition>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct ProfileCondition {
    pub condition: String,
    pub property: String,
    pub value: String,
    pub is_required: bool,
}

impl ProfileCondition {
    fn lte(property: &str, value: impl ToString) -> Self {
        Self {
            condition: "LessThanEqual".to_string(),
            property: property.to_string(),
            value: value.to_string(),
            is_required: true,
        }
    }

    fn equals_any(property: &str, value: impl Into<String>, is_required: bool) -> Self {
        Self {
            condition: "EqualsAny".to_string(),
            property: property.to_string(),
            value: value.into(),
            is_required,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct SubtitleProfile {
    pub format: String,
    pub method: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SubtitleStrategy {
    ExternalText,
    ServerBurnIn,
    NativeEmbedAndExternal,
}

fn effective_max_bitrate(codecs: &CodecCapabilities, settings: &UserSettings) -> u64 {
    if settings.max_bitrate_bps > 0 {
        settings.max_bitrate_bps
    } else {
        codecs.default_max_bitrate_bps
    }
}

// SPDIF/ARC caps compressed passthrough at 6ch; inactive eARC falls back to 2ch PCM.
fn effective_audio_channels(audio: &AudioCapabilities) -> u8 {
    let raw = audio.max_channels.max(1);
    match audio.output_kind {
        AudioOutputKind::TvSpeaker | AudioOutputKind::Headphones => raw.min(2),
        AudioOutputKind::ExternalEarc if !audio.earc_active => raw.min(2),
        AudioOutputKind::ExternalArc | AudioOutputKind::Optical => raw.min(6),
        AudioOutputKind::ExternalEarc | AudioOutputKind::SystemDefault => raw,
    }
}

fn classify_subtitle_strategy(
    format: &str,
    codecs: &CodecCapabilities,
    settings: &UserSettings,
) -> SubtitleStrategy {
    let lower = format.to_ascii_lowercase();
    let is_plain = matches!(lower.as_str(), "srt" | "subrip" | "vtt" | "webvtt" | "text");
    let is_image = matches!(
        lower.as_str(),
        "pgssub" | "pgs" | "hdmv_pgs_subtitle" | "dvdsub" | "dvd_subtitle" | "dvbsub" | "vobsub"
    );
    match settings.burn_subtitles {
        BurnSubtitlesMode::Always => SubtitleStrategy::ServerBurnIn,
        BurnSubtitlesMode::AllComplexFormats if is_plain => SubtitleStrategy::ExternalText,
        BurnSubtitlesMode::AllComplexFormats => SubtitleStrategy::ServerBurnIn,
        BurnSubtitlesMode::OnlyImageFormats if is_image => SubtitleStrategy::ServerBurnIn,
        BurnSubtitlesMode::OnlyImageFormats if is_plain => SubtitleStrategy::ExternalText,
        BurnSubtitlesMode::OnlyImageFormats if codecs.supports_native_complex_subtitles => {
            SubtitleStrategy::NativeEmbedAndExternal
        }
        BurnSubtitlesMode::OnlyImageFormats => SubtitleStrategy::ExternalText,
        BurnSubtitlesMode::Auto if is_plain => SubtitleStrategy::ExternalText,
        BurnSubtitlesMode::Auto if codecs.supports_native_complex_subtitles => {
            SubtitleStrategy::NativeEmbedAndExternal
        }
        BurnSubtitlesMode::Auto => SubtitleStrategy::ServerBurnIn,
    }
}

pub fn subtitle_stream_requires_burn_in(
    plan: &PlaybackPlan,
    stream_index: u32,
    codecs: &CodecCapabilities,
    settings: &UserSettings,
) -> bool {
    if plan.play_method == PlayMethod::Transcode
        && settings.always_burn_in_subtitle_when_transcoding
    {
        return true;
    }
    plan.subtitle_tracks
        .iter()
        .find(|s| s.index == stream_index)
        .is_some_and(|sub| {
            classify_subtitle_strategy(&sub.codec, codecs, settings)
                == SubtitleStrategy::ServerBurnIn
        })
}

pub fn subtitle_stream_prefers_native_embed(
    plan: &PlaybackPlan,
    stream_index: u32,
    codecs: &CodecCapabilities,
    settings: &UserSettings,
) -> bool {
    plan.subtitle_tracks
        .iter()
        .find(|s| s.index == stream_index)
        .is_some_and(|sub| {
            !sub.is_external
                && classify_subtitle_strategy(&sub.codec, codecs, settings)
                    == SubtitleStrategy::NativeEmbedAndExternal
        })
}

/// Returns `true` when switching subtitles requires re-POSTing `PlaybackInfo` at the current timestamp.
pub fn subtitle_switch_requires_renegotiation(
    plan: &PlaybackPlan,
    target_stream_index: Option<u32>,
    codecs: &CodecCapabilities,
    settings: &UserSettings,
) -> bool {
    let was_burn_in = matches!(
        plan.subtitle_delivery,
        SubtitleDelivery::ServerBurnIn { .. }
    );
    match target_stream_index {
        None => was_burn_in,
        Some(next_idx) => {
            let will_burn_in = subtitle_stream_requires_burn_in(plan, next_idx, codecs, settings);
            if !was_burn_in && !will_burn_in {
                false
            } else {
                !matches!(
                    plan.subtitle_delivery,
                    SubtitleDelivery::ServerBurnIn { stream_index, .. } if stream_index == next_idx
                )
            }
        }
    }
}

pub fn build_device_profile(
    codecs: &CodecCapabilities,
    audio: &AudioCapabilities,
    settings: &UserSettings,
) -> DeviceProfile {
    let max_bitrate = effective_max_bitrate(codecs, settings);
    let max_channels = effective_audio_channels(audio);
    let allow_av1 = codecs.supports_av1 && settings.allow_av1_direct_play;

    let enabled_csv = |list: &[(&str, bool)]| -> String {
        list.iter()
            .filter_map(|&(name, ok)| ok.then_some(name))
            .collect::<Vec<_>>()
            .join(",")
    };
    let primary_v = enabled_csv(&[
        ("hevc", codecs.supports_hevc),
        ("h264", codecs.supports_h264),
        ("vp9", codecs.supports_vp9),
        ("av1", allow_av1),
    ]);
    let ts_v = enabled_csv(&[
        ("hevc", codecs.supports_hevc),
        ("h264", codecs.supports_h264),
        ("mpeg2video", codecs.supports_mpeg2video),
    ]);
    let mkv_a = enabled_csv(&[
        ("eac3", audio.supports_eac3),
        ("ac3", audio.supports_ac3),
        ("truehd", audio.supports_truehd),
        ("dts", audio.supports_dts),
        ("dca", audio.supports_dts),
        ("aac", audio.supports_aac),
        ("opus", audio.supports_opus),
        ("mp3", audio.supports_mp3),
        ("flac", audio.supports_flac),
        ("vorbis", audio.supports_opus || audio.supports_aac),
        ("pcm_s16le", audio.supports_pcm),
    ]);
    let mp4_a = enabled_csv(&[
        ("eac3", audio.supports_eac3),
        ("ac3", audio.supports_ac3),
        ("aac", audio.supports_aac),
        ("opus", audio.supports_opus),
        ("mp3", audio.supports_mp3),
        ("flac", audio.supports_flac),
    ]);
    let ts_a = enabled_csv(&[
        ("eac3", audio.supports_eac3),
        ("ac3", audio.supports_ac3),
        ("dts", audio.supports_dts),
        ("aac", audio.supports_aac),
        ("mp3", audio.supports_mp3),
    ]);

    let filter_containers = |wanted: &[&str]| -> String {
        wanted
            .iter()
            .copied()
            .filter(|w| {
                codecs
                    .direct_play_containers
                    .iter()
                    .any(|c| c.eq_ignore_ascii_case(w))
            })
            .collect::<Vec<_>>()
            .join(",")
    };

    let mut direct_play_profiles = Vec::new();
    for (containers, v_codecs, a_codecs) in [
        (filter_containers(&["mkv", "webm"]), &primary_v, &mkv_a),
        (
            filter_containers(&["mp4", "m4v", "mov"]),
            &primary_v,
            &mp4_a,
        ),
        (filter_containers(&["ts", "mpegts"]), &ts_v, &ts_a),
    ] {
        if !containers.is_empty() && !v_codecs.is_empty() && !a_codecs.is_empty() {
            direct_play_profiles.push(DirectPlayProfile {
                media_type: "Video".to_string(),
                container: containers,
                video_codec: v_codecs.clone(),
                audio_codec: a_codecs.clone(),
            });
        }
    }

    let hls_container = if settings.prefer_fmp4_hls {
        "mp4"
    } else {
        "ts"
    };
    let hls_video = if settings.prefer_fmp4_hls && codecs.supports_hevc {
        if codecs.supports_h264 {
            "hevc,h264"
        } else {
            "hevc"
        }
    } else {
        "h264"
    };
    let hls_audio = {
        let joined = enabled_csv(&[
            ("eac3", audio.supports_eac3),
            ("ac3", audio.supports_ac3),
            ("aac", audio.supports_aac),
        ]);
        if joined.is_empty() {
            "aac".to_string()
        } else {
            joined
        }
    };

    DeviceProfile {
        name: codecs.profile_name.clone(),
        max_streaming_bitrate: max_bitrate,
        max_static_bitrate: max_bitrate,
        music_streaming_transcoding_bitrate: DEFAULT_MUSIC_TRANSCODE_BITRATE_BPS,
        direct_play_profiles,
        transcoding_profiles: vec![TranscodingProfile {
            media_type: "Video".to_string(),
            context: "Streaming".to_string(),
            protocol: "hls".to_string(),
            container: hls_container.to_string(),
            video_codec: hls_video.to_string(),
            audio_codec: hls_audio,
            max_audio_channels: max_channels.to_string(),
            min_segments: 2,
            segment_length: 4,
            break_on_non_key_frames: false,
            enable_subtitles_in_manifest: false,
        }],
        codec_profiles: build_codec_profiles(codecs, audio, max_channels, allow_av1),
        subtitle_profiles: build_subtitle_profiles(codecs, settings),
    }
}

fn build_codec_profiles(
    codecs: &CodecCapabilities,
    audio: &AudioCapabilities,
    max_channels: u8,
    allow_av1: bool,
) -> Vec<CodecProfile> {
    let mut out = Vec::new();
    if codecs.supports_h264 {
        let prof = if codecs.h264_max_bit_depth >= 10 {
            "high|main|baseline|constrained baseline|high 10"
        } else {
            "high|main|baseline|constrained baseline"
        };
        out.push(CodecProfile {
            kind: "Video".to_string(),
            codec: "h264".to_string(),
            conditions: vec![
                ProfileCondition::lte("Width", codecs.max_width),
                ProfileCondition::lte("Height", codecs.max_height),
                ProfileCondition::lte("VideoBitDepth", codecs.h264_max_bit_depth),
                ProfileCondition::lte("VideoLevel", codecs.h264_max_level),
                ProfileCondition::equals_any("VideoProfile", prof, false),
            ],
        });
    }
    if codecs.supports_hevc {
        let mut ranges = vec!["SDR"];
        if codecs.hdr.hdr10 {
            ranges.push("HDR10");
        }
        if codecs.hdr.hdr10_plus {
            ranges.push("HDR10Plus");
        }
        if codecs.hdr.hlg {
            ranges.push("HLG");
        }
        if codecs.hdr.dolby_vision_with_fallback {
            ranges.extend_from_slice(&[
                "DOVIWithHDR10",
                "DOVIWithHDR10Plus",
                "DOVIWithHLG",
                "DOVIWithSDR",
            ]);
        }
        // DoVi Profile 5 ("DOVI") lacks an HDR10/SDR fallback base layer.
        if codecs.hdr.dolby_vision_profile5 {
            ranges.push("DOVI");
        }
        out.push(CodecProfile {
            kind: "Video".to_string(),
            codec: "hevc".to_string(),
            conditions: vec![
                ProfileCondition::lte("Width", codecs.max_width),
                ProfileCondition::lte("Height", codecs.max_height),
                ProfileCondition::lte("VideoBitDepth", codecs.hevc_max_bit_depth),
                ProfileCondition::lte("VideoLevel", codecs.hevc_max_level),
                ProfileCondition::equals_any("VideoRangeType", ranges.join("|"), true),
            ],
        });
    }
    if codecs.supports_vp9 {
        let mut conds = vec![
            ProfileCondition::lte("Width", codecs.max_width),
            ProfileCondition::lte("Height", codecs.max_height),
        ];
        if let Some(cap) = codecs.vp9_max_bitrate_bps {
            conds.push(ProfileCondition::lte("VideoBitrate", cap));
        }
        out.push(CodecProfile {
            kind: "Video".to_string(),
            codec: "vp9".to_string(),
            conditions: conds,
        });
    }
    if allow_av1 {
        let mut conds = vec![
            ProfileCondition::lte("Width", codecs.max_width),
            ProfileCondition::lte("Height", codecs.max_height),
            ProfileCondition::lte("VideoBitDepth", codecs.av1_max_bit_depth),
        ];
        if let Some(cap) = codecs.av1_max_bitrate_bps {
            conds.push(ProfileCondition::lte("VideoBitrate", cap));
        }
        out.push(CodecProfile {
            kind: "Video".to_string(),
            codec: "av1".to_string(),
            conditions: conds,
        });
    }
    if audio.supports_eac3 {
        out.push(CodecProfile {
            kind: "VideoAudio".to_string(),
            codec: "eac3".to_string(),
            conditions: vec![ProfileCondition::lte("AudioChannels", max_channels.min(8))],
        });
    }
    let six_ch: Vec<&str> = [
        ("ac3", audio.supports_ac3),
        ("aac", audio.supports_aac),
        ("opus", audio.supports_opus),
    ]
    .into_iter()
    .filter_map(|(n, ok)| ok.then_some(n))
    .collect();
    if !six_ch.is_empty() {
        out.push(CodecProfile {
            kind: "VideoAudio".to_string(),
            codec: six_ch.join(","),
            conditions: vec![ProfileCondition::lte("AudioChannels", max_channels.min(6))],
        });
    }
    let pcm: Vec<&str> = [
        ("flac", audio.supports_flac),
        ("mp3", audio.supports_mp3),
        ("pcm_s16le", audio.supports_pcm),
    ]
    .into_iter()
    .filter_map(|(n, ok)| ok.then_some(n))
    .collect();
    if !pcm.is_empty() {
        let ch = if codecs.supports_native_complex_subtitles {
            max_channels.min(8)
        } else {
            max_channels.min(2)
        };
        out.push(CodecProfile {
            kind: "VideoAudio".to_string(),
            codec: pcm.join(","),
            conditions: vec![ProfileCondition::lte("AudioChannels", ch)],
        });
    }
    out
}

fn build_subtitle_profiles(
    codecs: &CodecCapabilities,
    settings: &UserSettings,
) -> Vec<SubtitleProfile> {
    const FORMATS: &[&str] = &[
        "srt", "subrip", "vtt", "webvtt", "ass", "ssa", "pgssub", "dvdsub", "dvbsub",
    ];
    let mut profiles = Vec::with_capacity(FORMATS.len() + 5);
    for &fmt in FORMATS {
        match classify_subtitle_strategy(fmt, codecs, settings) {
            SubtitleStrategy::ExternalText => profiles.push(SubtitleProfile {
                format: fmt.to_string(),
                method: "External".to_string(),
            }),
            SubtitleStrategy::ServerBurnIn => profiles.push(SubtitleProfile {
                format: fmt.to_string(),
                method: "Encode".to_string(),
            }),
            SubtitleStrategy::NativeEmbedAndExternal => {
                profiles.push(SubtitleProfile {
                    format: fmt.to_string(),
                    method: "Embed".to_string(),
                });
                profiles.push(SubtitleProfile {
                    format: fmt.to_string(),
                    method: "External".to_string(),
                });
            }
        }
    }
    profiles
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SubtitleSelection {
    #[default]
    Auto,
    /// Sends `SubtitleStreamIndex = -1` on the wire.
    Off,
    Track(u32),
}

impl From<Option<Option<u32>>> for SubtitleSelection {
    fn from(value: Option<Option<u32>>) -> Self {
        match value {
            None => Self::Auto,
            Some(None) => Self::Off,
            Some(Some(index)) => Self::Track(index),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlaybackRequest {
    pub item_id: String,
    pub user_id: Option<String>,
    pub item_title: Option<String>,
    pub series_title: Option<String>,
    pub episode_code: Option<String>,
    pub chapters: Vec<ChapterInfo>,
    pub media_source_id: Option<String>,
    pub start_position_ms: Option<u64>,
    pub audio_stream_index: Option<u32>,
    pub subtitle_selection: SubtitleSelection,
    pub enable_direct_play: bool,
    pub enable_direct_stream: bool,
    pub enable_transcoding: bool,
}

impl PlaybackRequest {
    pub fn new(item_id: impl Into<String>) -> Self {
        Self {
            item_id: item_id.into(),
            enable_direct_play: true,
            enable_direct_stream: true,
            enable_transcoding: true,
            ..Default::default()
        }
    }

    pub fn from_item(item: &MediaItem) -> Self {
        Self {
            item_id: item.id.clone(),
            item_title: Some(item.name.clone()),
            series_title: item.series_name.clone(),
            episode_code: item.episode_code(),
            chapters: item.chapters.clone(),
            start_position_ms: item.is_resumable().then(|| item.resume_position_ms()),
            enable_direct_play: true,
            enable_direct_stream: true,
            enable_transcoding: true,
            ..Default::default()
        }
    }

    pub fn with_user_id(mut self, user_id: impl Into<String>) -> Self {
        self.user_id = non_empty(user_id.into());
        self
    }

    pub fn with_media_source_id(mut self, media_source_id: impl Into<String>) -> Self {
        self.media_source_id = non_empty(media_source_id.into());
        self
    }

    pub fn with_start_position_ms(mut self, position_ms: u64) -> Self {
        self.start_position_ms = Some(position_ms);
        self
    }

    pub fn with_audio_stream(mut self, index: u32) -> Self {
        self.audio_stream_index = Some(index);
        self
    }

    pub fn with_subtitle_selection(mut self, selection: SubtitleSelection) -> Self {
        self.subtitle_selection = selection;
        self
    }
}

#[derive(Clone, Debug)]
pub struct PlaybackApi {
    http: JellyfinHttpClient,
    user_id: Option<String>,
}

impl PlaybackApi {
    pub fn new(http: JellyfinHttpClient) -> Self {
        Self {
            http,
            user_id: None,
        }
    }

    pub fn with_user_id(mut self, user_id: impl Into<String>) -> Self {
        self.user_id = non_empty(user_id.into());
        self
    }

    #[inline]
    pub const fn http(&self) -> &JellyfinHttpClient {
        &self.http
    }

    pub fn negotiate_playback(
        &self,
        request: &PlaybackRequest,
        codecs: &CodecCapabilities,
        audio: &AudioCapabilities,
        settings: &UserSettings,
    ) -> PlaybackResult<PlaybackPlan> {
        let mut plan = self.post_playback_info(request, codecs, audio, settings)?;
        if let Ok(segments) = self.get_media_segments(&plan.item_id) {
            plan.segments = segments;
        }
        Ok(plan)
    }

    pub fn post_playback_info(
        &self,
        request: &PlaybackRequest,
        codecs: &CodecCapabilities,
        audio: &AudioCapabilities,
        settings: &UserSettings,
    ) -> PlaybackResult<PlaybackPlan> {
        let item_id = request.item_id.trim();
        let _ = encode_playback_segment("item_id", item_id)?;

        let initial_wire_sub = match request.subtitle_selection {
            SubtitleSelection::Auto => None,
            SubtitleSelection::Off => Some(-1),
            SubtitleSelection::Track(idx) => Some(idx as i32),
        };
        let mut resp = self.send_playback_info(
            item_id,
            request,
            codecs,
            audio,
            settings,
            request.media_source_id.as_deref(),
            request.audio_stream_index,
            initial_wire_sub,
            request.enable_direct_play,
            request.enable_direct_stream,
            true,
            None,
        )?;
        let mut source = pick_source(&resp.media_sources, request.media_source_id.as_deref())
            .ok_or_else(|| PlaybackError::NoCompatibleStream {
                item_id: item_id.to_string(),
            })?;

        let h264_fps_blocked = exceeds_h264_4k_fps(&source.info, codecs);
        let chosen_audio = select_audio_track(&source.info, request.audio_stream_index, settings);
        let chosen_sub = select_subtitle_track(
            &source.info,
            request.subtitle_selection,
            chosen_audio,
            settings,
        );
        let desired_wire_sub = chosen_sub.map(|idx| idx as i32).or(Some(-1));

        let needs_burn_in = chosen_sub
            .and_then(|idx| find_stream(&source.info, idx))
            .is_some_and(|sub| {
                classify_subtitle_strategy(&sub.codec, codecs, settings)
                    == SubtitleStrategy::ServerBurnIn
            });

        let server_audio = extract_server_audio_index(&source.info, request.audio_stream_index);
        let server_sub = extract_server_subtitle_index(&source.info, initial_wire_sub);
        let force_transcode = h264_fps_blocked || (needs_burn_in && request.enable_transcoding);
        let will_direct_play = source.info.supports_direct_play
            && !h264_fps_blocked
            && !needs_burn_in
            && server_audio.is_none_or(|sa| Some(sa) == chosen_audio);

        let transcode_missing_burn = needs_burn_in
            && source
                .info
                .transcoding_url
                .as_deref()
                .and_then(|u| extract_query_param(u, "SubtitleMethod"))
                .is_some_and(|m| !m.eq_ignore_ascii_case("Encode"));

        // Jellyfin ignores track/burn-in overrides on an initial DirectPlay probe; re-POST
        // with explicit stream indices when track selection or burn-in disagrees.
        let needs_forced_transcode_repost = force_transcode
            && request.enable_transcoding
            && (source.info.supports_direct_play
                || source.info.supports_direct_stream
                || source.info.transcoding_url.is_none()
                || transcode_missing_burn);

        let tracks_disagree =
            !will_direct_play && (chosen_audio != server_audio || chosen_sub != server_sub);

        if needs_forced_transcode_repost || tracks_disagree {
            let allow_direct_play = if force_transcode {
                false
            } else {
                request.enable_direct_play
            };
            let allow_direct_stream = if force_transcode {
                false
            } else {
                request.enable_direct_stream
            };
            let allow_video_copy = !force_transcode;
            let h264_fps_cap = if h264_fps_blocked {
                codecs.h264_above_1080p_max_fps
            } else {
                None
            };
            let target_ms_id =
                non_empty_str(source.info.id.as_str()).or(request.media_source_id.as_deref());

            resp = self.send_playback_info(
                item_id,
                request,
                codecs,
                audio,
                settings,
                target_ms_id,
                chosen_audio,
                desired_wire_sub,
                allow_direct_play,
                allow_direct_stream,
                allow_video_copy,
                h264_fps_cap,
            )?;
            source = pick_source(&resp.media_sources, target_ms_id).ok_or_else(|| {
                PlaybackError::NoCompatibleStream {
                    item_id: item_id.to_string(),
                }
            })?;
        }

        self.build_plan_from_source(
            item_id,
            request,
            &resp.play_session_id,
            source,
            chosen_audio,
            chosen_sub,
            h264_fps_blocked,
            codecs,
            settings,
        )
    }

    pub fn get_media_segments(&self, item_id: &str) -> PlaybackResult<Vec<MediaSegment>> {
        let clean_id = item_id.trim();
        let encoded_id = encode_playback_segment("item_id", clean_id)?;
        let path = format!("/MediaSegments/{encoded_id}");
        // Older Jellyfin servers without MediaSegments return 404.
        let raw: MediaSegmentsEnvelope = match self
            .http
            .get_json_query(&path, &[("includeSegmentTypes", SEGMENT_TYPES_QUERY)])
        {
            Ok(payload) => payload,
            Err(err) if err.is_not_found() => return Ok(Vec::new()),
            Err(err) => return Err(PlaybackError::Http(err)),
        };

        let mut segments: Vec<MediaSegment> = raw
            .into_items()
            .into_iter()
            .filter(|d| d.end_ticks > d.start_ticks)
            .map(|d| {
                let owner = if d.item_id.trim().is_empty() {
                    clean_id.to_string()
                } else {
                    d.item_id
                };
                MediaSegment::from_ticks(d.id, owner, d.kind, d.start_ticks, d.end_ticks)
            })
            .collect();
        segments.sort_by_key(|seg| seg.start_ms);
        Ok(segments)
    }

    pub fn report_playing(&self, report: &PlaybackProgressReport) -> PlaybackResult<()> {
        self.http
            .post_json_no_content("/Sessions/Playing", &PlaybackStartDto::from_report(report))?;
        Ok(())
    }

    pub fn report_progress(&self, report: &PlaybackProgressReport) -> PlaybackResult<()> {
        self.http.post_json_no_content(
            "/Sessions/Playing/Progress",
            &PlaybackProgressDto::from_report(report),
        )?;
        Ok(())
    }

    pub fn report_stopped(
        &self,
        item_id: &str,
        media_source_id: &str,
        play_session_id: &str,
        position_ticks: u64,
    ) -> PlaybackResult<()> {
        self.report_stopped_with_status(
            item_id,
            media_source_id,
            play_session_id,
            position_ticks,
            false,
        )
    }

    pub fn report_stopped_with_status(
        &self,
        item_id: &str,
        media_source_id: &str,
        play_session_id: &str,
        position_ticks: u64,
        failed: bool,
    ) -> PlaybackResult<()> {
        let body = PlaybackStopDto {
            item_id,
            media_source_id,
            play_session_id,
            position_ticks,
            failed,
        };
        self.http
            .post_json_no_content("/Sessions/Playing/Stopped", &body)?;
        Ok(())
    }

    pub fn report_stopped_report(&self, report: &PlaybackProgressReport) -> PlaybackResult<()> {
        self.report_stopped_with_status(
            &report.item_id,
            &report.media_source_id,
            &report.play_session_id,
            report.position_ticks,
            report.failed,
        )
    }

    pub fn stop_active_encodings(&self, play_session_id: &str) -> PlaybackResult<()> {
        let device_id = self.http.identity().device_id;
        let clean_session = play_session_id.trim();
        let mut query = vec![("deviceId", device_id.as_str())];
        if !clean_session.is_empty() {
            query.push(("playSessionId", clean_session));
        }
        match self
            .http
            .delete_query_no_content("/Videos/ActiveEncodings", &query)
        {
            Ok(()) => Ok(()),
            Err(err) if err.is_not_found() => Ok(()),
            Err(err) => Err(PlaybackError::Http(err)),
        }
    }

    pub fn stop_playback_session(
        &self,
        plan: &PlaybackPlan,
        position_ms: u64,
    ) -> PlaybackResult<()> {
        self.stop_playback_session_with_status(plan, position_ms, false)
    }

    /// Reports `/Sessions/Playing/Stopped` and still reaps `/Videos/ActiveEncodings` if Stopped fails.
    pub fn stop_playback_session_with_status(
        &self,
        plan: &PlaybackPlan,
        position_ms: u64,
        failed: bool,
    ) -> PlaybackResult<()> {
        let stop_res = self.report_stopped_with_status(
            &plan.item_id,
            &plan.media_source_id,
            &plan.play_session_id,
            ms_to_ticks(position_ms),
            failed,
        );
        let cleanup_res = if plan.requires_active_encoding_cleanup() {
            self.stop_active_encodings(&plan.play_session_id)
        } else {
            Ok(())
        };
        stop_res.and(cleanup_res)
    }

    pub fn subtitle_stream_url(
        &self,
        item_id: &str,
        media_source_id: &str,
        stream: &MediaStream,
    ) -> PlaybackResult<String> {
        let base_url = self.http.base_url();
        let token = self.http.access_token();
        if let Some(rel) = stream
            .delivery_url
            .as_deref()
            .filter(|s| !s.trim().is_empty())
        {
            let resolved = self.http.endpoint_url(rel)?;
            return Ok(append_api_key_if_same_origin(
                &base_url,
                &resolved,
                token.as_deref(),
            ));
        }
        let ext = normalized_text_subtitle_ext(&stream.codec);
        let path = format!(
            "/Videos/{}/{}/Subtitles/{}/Stream.{}",
            encode_playback_segment("item_id", item_id)?,
            encode_playback_segment("media_source_id", media_source_id)?,
            stream.index,
            ext,
        );
        let resolved = self.http.endpoint_url(&path)?;
        Ok(append_api_key_if_same_origin(
            &base_url,
            &resolved,
            token.as_deref(),
        ))
    }

    #[allow(clippy::too_many_arguments)]
    fn send_playback_info(
        &self,
        item_id: &str,
        request: &PlaybackRequest,
        codecs: &CodecCapabilities,
        audio: &AudioCapabilities,
        settings: &UserSettings,
        media_source_id: Option<&str>,
        audio_stream_index: Option<u32>,
        subtitle_stream_index: Option<i32>,
        enable_direct_play: bool,
        enable_direct_stream: bool,
        allow_video_stream_copy: bool,
        h264_fps_cap: Option<u32>,
    ) -> PlaybackResult<PlaybackInfoResponseDto> {
        let mut profile = build_device_profile(codecs, audio, settings);
        // Cap >1080p H.264 framerate via CodecProfile rather than dropping h264 from TranscodingProfiles.
        if let (Some(max_fps), Some(h264_prof)) = (
            h264_fps_cap,
            profile
                .codec_profiles
                .iter_mut()
                .find(|p| p.kind == "Video" && p.codec == "h264"),
        ) {
            h264_prof
                .conditions
                .push(ProfileCondition::lte("VideoFramerate", max_fps));
        }
        let resolved_user = request
            .user_id
            .as_deref()
            .or(self.user_id.as_deref())
            .filter(|s| !s.trim().is_empty());
        let dto = PlaybackInfoRequestDto {
            user_id: resolved_user,
            max_streaming_bitrate: profile.max_streaming_bitrate,
            start_time_ticks: request.start_position_ms.map(ms_to_ticks),
            audio_stream_index,
            subtitle_stream_index,
            media_source_id,
            enable_direct_play,
            enable_direct_stream,
            enable_transcoding: request.enable_transcoding,
            allow_video_stream_copy,
            allow_audio_stream_copy: true,
            always_burn_in_subtitle_when_transcoding: settings
                .always_burn_in_subtitle_when_transcoding,
            auto_open_live_stream: true,
            device_profile: profile,
        };
        let encoded_id = encode_playback_segment("item_id", item_id)?;
        let path = format!("/Items/{encoded_id}/PlaybackInfo");
        let query: Vec<(&str, &str)> = resolved_user
            .map(|uid| vec![("UserId", uid)])
            .unwrap_or_default();
        let mut raw: serde_json::Value = self.http.post_json_query(&path, &query, &dto)?;
        normalize_playback_info_value(&mut raw);
        let resp: PlaybackInfoResponseDto = serde_json::from_value(raw).map_err(|err| {
            let url = self
                .http
                .endpoint_url_with_query(&path, &query)
                .unwrap_or_else(|_| path.clone());
            PlaybackError::Http(HttpError::Json {
                url,
                message: err.to_string(),
            })
        })?;
        if let Some(code) = resp
            .error_code
            .as_deref()
            .filter(|c| !c.is_empty() && !c.eq_ignore_ascii_case("None"))
        {
            return Err(PlaybackError::ServerErrorCode {
                code: code.to_string(),
            });
        }
        Ok(resp)
    }

    #[allow(clippy::too_many_arguments)]
    fn build_plan_from_source(
        &self,
        item_id: &str,
        request: &PlaybackRequest,
        play_session_id: &str,
        source: PlaybackMediaSourceDto,
        selected_audio: Option<u32>,
        selected_subtitle: Option<u32>,
        h264_fps_blocked: bool,
        codecs: &CodecCapabilities,
        settings: &UserSettings,
    ) -> PlaybackResult<PlaybackPlan> {
        let max_bitrate = effective_max_bitrate(codecs, settings);
        let base_url = self.http.base_url();
        let token = self.http.access_token();
        let device_id = self.http.identity().device_id;
        let ms = source.info;
        let reasons = if source.transcode_reasons.is_empty() {
            ms.transcoding_url
                .as_deref()
                .map(extract_reasons_from_url)
                .unwrap_or_default()
        } else {
            source.transcode_reasons
        };

        let selected_sub_stream = selected_subtitle.and_then(|idx| find_stream(&ms, idx));
        let strategy_burn_in = selected_sub_stream.is_some_and(|sub| {
            classify_subtitle_strategy(&sub.codec, codecs, settings)
                == SubtitleStrategy::ServerBurnIn
        });
        let url_subtitle_encode = ms
            .transcoding_url
            .as_deref()
            .and_then(|u| extract_query_param(u, "SubtitleMethod"))
            .is_some_and(|m| m.eq_ignore_ascii_case("Encode"));
        let force_video_transcode = strategy_burn_in || url_subtitle_encode || h264_fps_blocked;

        let (play_method, transport, stream_url) =
            if ms.supports_direct_play && !force_video_transcode {
                let dp_url = self.build_direct_play_url(
                    item_id,
                    &ms,
                    play_session_id,
                    &device_id,
                    token.as_deref(),
                )?;
                let dp_proto = if dp_url
                    .split('?')
                    .next()
                    .unwrap_or(&dp_url)
                    .ends_with(".m3u8")
                {
                    MediaTransportProtocol::Fmp4Hls
                } else {
                    MediaTransportProtocol::HttpProgressive
                };
                (PlayMethod::DirectPlay, dp_proto, dp_url)
            } else if let Some(rel) = ms
                .transcoding_url
                .as_deref()
                .filter(|s| !s.trim().is_empty())
            {
                let full_url = append_api_key_if_same_origin(
                    &base_url,
                    &self.http.endpoint_url(rel)?,
                    token.as_deref(),
                );
                let is_hls = ms
                    .transcoding_sub_protocol
                    .as_deref()
                    .is_some_and(|p| p.eq_ignore_ascii_case("hls"))
                    || full_url.contains(".m3u8");
                let method = if !force_video_transcode
                    && ms.supports_direct_stream
                    && !has_video_transcode_reason(&reasons)
                {
                    PlayMethod::DirectStream
                } else {
                    PlayMethod::Transcode
                };
                let proto = if is_hls {
                    MediaTransportProtocol::Fmp4Hls
                } else {
                    MediaTransportProtocol::HttpProgressive
                };
                (method, proto, full_url)
            } else if let Some(rel) = ms
                .direct_stream_url
                .as_deref()
                .filter(|s| !force_video_transcode && !s.trim().is_empty())
            {
                (
                    PlayMethod::DirectStream,
                    MediaTransportProtocol::HttpProgressive,
                    append_api_key_if_same_origin(
                        &base_url,
                        &self.http.endpoint_url(rel)?,
                        token.as_deref(),
                    ),
                )
            } else {
                return Err(PlaybackError::NoCompatibleStream {
                    item_id: item_id.to_string(),
                });
            };

        let subtitle_delivery = match selected_sub_stream {
            None => SubtitleDelivery::None,
            Some(sub)
                if strategy_burn_in
                    || url_subtitle_encode
                    || (play_method == PlayMethod::Transcode
                        && settings.always_burn_in_subtitle_when_transcoding) =>
            {
                SubtitleDelivery::ServerBurnIn {
                    stream_index: sub.index,
                    format: sub.codec.to_ascii_lowercase(),
                }
            }
            Some(sub) => match classify_subtitle_strategy(&sub.codec, codecs, settings) {
                SubtitleStrategy::ServerBurnIn => SubtitleDelivery::ServerBurnIn {
                    stream_index: sub.index,
                    format: sub.codec.to_ascii_lowercase(),
                },
                SubtitleStrategy::ExternalText => SubtitleDelivery::ExternalText {
                    stream_index: sub.index,
                    url: self.subtitle_stream_url(item_id, &ms.id, sub)?,
                    format: normalized_text_subtitle_ext(&sub.codec).to_string(),
                },
                SubtitleStrategy::NativeEmbedAndExternal => {
                    let external_url = if sub.is_external || sub.delivery_url.is_some() {
                        Some(self.subtitle_stream_url(item_id, &ms.id, sub)?)
                    } else {
                        None
                    };
                    SubtitleDelivery::Embedded {
                        stream_index: sub.index,
                        codec: sub.codec.to_ascii_lowercase(),
                        external_url,
                    }
                }
            },
        };

        let video_codec = ms
            .video_stream()
            .map(|v| v.codec.to_ascii_lowercase())
            .filter(|c| !c.is_empty());
        let width = ms.video_stream().and_then(|v| v.width);
        let height = ms.video_stream().and_then(|v| v.height);
        let video_range_type = ms.video_stream().and_then(|v| v.video_range_type.clone());
        let audio_codec = selected_audio
            .and_then(|idx| find_stream(&ms, idx))
            .or_else(|| ms.audio_streams().into_iter().next())
            .map(|a| a.codec.to_ascii_lowercase())
            .filter(|c| !c.is_empty());

        let audio_tracks: Vec<MediaStream> = ms.audio_streams().into_iter().cloned().collect();
        let subtitle_tracks: Vec<MediaStream> = ms
            .subtitle_streams()
            .into_iter()
            .map(|s| {
                let mut cloned = s.clone();
                if cloned.is_plain_text_subtitle()
                    || cloned.supports_external_stream
                    || cloned.is_external
                {
                    if let Ok(url) = self.subtitle_stream_url(item_id, &ms.id, &cloned) {
                        cloned.delivery_url = Some(url);
                    }
                }
                cloned
            })
            .collect();

        let mut http_headers: BTreeMap<String, String> = if is_same_origin(&base_url, &stream_url) {
            self.http.media_stream_headers()
        } else {
            BTreeMap::new()
        };
        for (k, v) in &ms.required_http_headers {
            http_headers.insert(k.clone(), v.clone());
        }

        let allow_av1_fallback = play_method == PlayMethod::DirectPlay
            && video_codec.as_deref() == Some("av1")
            && codecs.supports_av1
            && settings.allow_av1_direct_play;

        Ok(PlaybackPlan {
            item_id: item_id.to_string(),
            item_title: request
                .item_title
                .clone()
                .filter(|t| !t.trim().is_empty())
                .unwrap_or_else(|| ms.name.clone()),
            series_title: request.series_title.clone(),
            episode_code: request.episode_code.clone(),
            media_source_id: ms.id.clone(),
            play_session_id: play_session_id.to_string(),
            stream_url,
            play_method,
            transport,
            container: if play_method == PlayMethod::DirectPlay {
                ms.container
                    .as_deref()
                    .map(primary_container_ext)
                    .map(str::to_string)
            } else {
                ms.transcoding_container.clone()
            },
            video_codec,
            audio_codec,
            width,
            height,
            video_range_type,
            max_bitrate_bps: max_bitrate,
            start_position_ms: request.start_position_ms.unwrap_or(0),
            duration_ms: ms.run_time_ticks.map(ticks_to_ms),
            selected_audio_stream_index: selected_audio,
            selected_subtitle_stream_index: selected_subtitle,
            subtitle_delivery,
            audio_tracks,
            subtitle_tracks,
            chapters: request.chapters.clone(),
            segments: Vec::new(),
            http_headers,
            transcode_reasons: reasons,
            allow_av1_fallback,
        })
    }

    fn build_direct_play_url(
        &self,
        item_id: &str,
        ms: &MediaSourceInfo,
        play_session_id: &str,
        device_id: &str,
        token: Option<&str>,
    ) -> PlaybackResult<String> {
        if ms.protocol == MediaProtocol::Http {
            if let Some(ext_url) = ms.direct_stream_url.as_deref().filter(|s| !s.is_empty()) {
                return Ok(self.http.endpoint_url(ext_url)?);
            }
        }
        let ext = ms
            .container
            .as_deref()
            .map(primary_container_ext)
            .unwrap_or("");
        let seg = if ext.is_empty() {
            "stream".to_string()
        } else {
            format!("stream.{ext}")
        };
        let encoded_id = encode_playback_segment("item_id", item_id)?;
        let path = format!("/Videos/{encoded_id}/{seg}");
        let mut params = vec![("Static", "true")];
        if !ms.id.is_empty() {
            params.push(("MediaSourceId", ms.id.as_str()));
        }
        if !play_session_id.is_empty() {
            params.push(("PlaySessionId", play_session_id));
        }
        if !device_id.is_empty() {
            params.push(("DeviceId", device_id));
        }
        if let Some(tok) = token.filter(|t| !t.is_empty()) {
            params.push(("api_key", tok));
        }
        Ok(self.http.endpoint_url_with_query(&path, &params)?)
    }
}

pub fn build_progress_report(
    plan: &PlaybackPlan,
    position_ms: u64,
    is_paused: bool,
    volume_level: u8,
    is_muted: bool,
    event_name: PlaybackReportEvent,
) -> PlaybackProgressReport {
    PlaybackProgressReport {
        item_id: plan.item_id.clone(),
        media_source_id: plan.media_source_id.clone(),
        play_session_id: plan.play_session_id.clone(),
        play_method: plan.play_method,
        position_ticks: ms_to_ticks(position_ms),
        is_paused,
        is_muted,
        volume_level: volume_level.min(100),
        audio_stream_index: plan.selected_audio_stream_index,
        subtitle_stream_index: plan.selected_subtitle_stream_index,
        can_seek: true,
        event_name,
        failed: false,
    }
}

fn non_empty(raw: String) -> Option<String> {
    let trimmed = raw.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

fn non_empty_str(raw: &str) -> Option<&str> {
    let trimmed = raw.trim();
    (!trimmed.is_empty()).then_some(trimmed)
}

fn encode_playback_segment(name: &str, raw: &str) -> PlaybackResult<String> {
    encode_path_segment(raw).map_err(|_| PlaybackError::InvalidRequest {
        reason: format!("invalid {name}"),
    })
}

// Jellyfin serializes unset stream indices/sizes as -1 and emits null entries in arrays/maps.
fn normalize_playback_info_value(val: &mut serde_json::Value) {
    match val {
        serde_json::Value::Object(map) => {
            map.retain(|_, v| {
                !v.is_null()
                    && !v.as_i64().is_some_and(|n| n < 0)
                    && !v.as_f64().is_some_and(|n| !n.is_finite() || n < 0.0)
            });
            for child in map.values_mut() {
                normalize_playback_info_value(child);
            }
        }
        serde_json::Value::Array(arr) => {
            arr.retain(|v| !v.is_null());
            for child in arr.iter_mut() {
                normalize_playback_info_value(child);
            }
        }
        _ => {}
    }
}

fn extract_query_param<'a>(url: &'a str, target_key: &str) -> Option<&'a str> {
    let without_frag = url.split('#').next().unwrap_or(url);
    let (_, query) = without_frag.split_once('?')?;
    for (k, v) in query.split('&').filter_map(|p| p.split_once('=')) {
        if k.eq_ignore_ascii_case(target_key) {
            return Some(v);
        }
    }
    None
}

fn extract_query_i32(url: &str, target_key: &str) -> Option<i32> {
    extract_query_param(url, target_key)?
        .trim()
        .parse::<i32>()
        .ok()
}

fn extract_server_audio_index(ms: &MediaSourceInfo, sent_audio: Option<u32>) -> Option<u32> {
    if sent_audio.is_some() {
        return sent_audio;
    }
    if let Some(idx) = ms
        .transcoding_url
        .as_deref()
        .and_then(|url| extract_query_i32(url, "AudioStreamIndex"))
    {
        return u32::try_from(idx).ok();
    }
    ms.default_audio_stream_index
}

fn extract_server_subtitle_index(ms: &MediaSourceInfo, sent_sub: Option<i32>) -> Option<u32> {
    if let Some(raw) = sent_sub {
        return u32::try_from(raw).ok();
    }
    if let Some(idx) = ms
        .transcoding_url
        .as_deref()
        .and_then(|url| extract_query_i32(url, "SubtitleStreamIndex"))
    {
        return u32::try_from(idx).ok();
    }
    ms.default_subtitle_stream_index
}

fn pick_source(
    sources: &[PlaybackMediaSourceDto],
    requested_id: Option<&str>,
) -> Option<PlaybackMediaSourceDto> {
    if let Some(target) = requested_id.filter(|s| !s.trim().is_empty()) {
        if let Some(found) = sources.iter().find(|s| s.info.id == target) {
            return Some(found.clone());
        }
    }
    sources
        .iter()
        .find(|s| s.info.supports_direct_play)
        .or_else(|| sources.iter().find(|s| s.info.supports_direct_stream))
        .or_else(|| sources.first())
        .cloned()
}

// webOS SoCs reject >1080p H.264 above 30fps (`h264_above_1080p_max_fps`).
fn exceeds_h264_4k_fps(ms: &MediaSourceInfo, codecs: &CodecCapabilities) -> bool {
    let (Some(max_fps), Some(v)) = (codecs.h264_above_1080p_max_fps, ms.video_stream()) else {
        return false;
    };
    v.codec.eq_ignore_ascii_case("h264")
        && (v.width.unwrap_or(0) > 1920 || v.height.unwrap_or(0) > 1080)
        && v.frame_rate().unwrap_or(0.0) > (max_fps as f32 + 0.5)
}

fn find_stream(ms: &MediaSourceInfo, index: u32) -> Option<&MediaStream> {
    ms.media_streams.iter().find(|s| s.index == index)
}

fn select_audio_track(
    ms: &MediaSourceInfo,
    requested: Option<u32>,
    settings: &UserSettings,
) -> Option<u32> {
    let audios = ms.audio_streams();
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
    ms.default_audio_stream_index
        .filter(|&i| audios.iter().any(|s| s.index == i))
        .or_else(|| audios.iter().find(|s| s.is_default).map(|s| s.index))
        .or_else(|| audios.first().map(|s| s.index))
}

fn select_subtitle_track(
    ms: &MediaSourceInfo,
    selection: SubtitleSelection,
    chosen_audio: Option<u32>,
    settings: &UserSettings,
) -> Option<u32> {
    let subs = ms.subtitle_streams();
    match selection {
        SubtitleSelection::Off => return None,
        SubtitleSelection::Track(idx) => return subs.iter().any(|s| s.index == idx).then_some(idx),
        SubtitleSelection::Auto => {}
    }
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
            .or(ms.default_subtitle_stream_index)
            .or_else(|| subs.iter().find(|s| s.is_default).map(|s| s.index)),
        SubtitleSelectionMode::Smart => {
            let audio_lang = chosen_audio
                .and_then(|idx| find_stream(ms, idx))
                .and_then(|s| s.language.as_deref());
            let want_audio = settings.preferred_audio_language.as_deref().or(pref);
            if want_audio.is_some_and(|w| !languages_match(audio_lang, w)) {
                pref.and_then(|l| {
                    subs.iter()
                        .find(|s| languages_match(s.language.as_deref(), l))
                        .map(|s| s.index)
                })
                .or(ms.default_subtitle_stream_index)
            } else {
                subs.iter()
                    .find(|s| s.is_forced && matches_pref(s))
                    .map(|s| s.index)
            }
        }
        SubtitleSelectionMode::Default => ms
            .default_subtitle_stream_index
            .filter(|&i| subs.iter().any(|s| s.index == i))
            .or_else(|| {
                subs.iter()
                    .find(|s| (s.is_default || s.is_forced) && matches_pref(s))
                    .map(|s| s.index)
            })
            .or_else(|| subs.iter().find(|s| s.is_default).map(|s| s.index)),
    }
}

fn languages_match(stream_lang: Option<&str>, target: &str) -> bool {
    stream_lang.is_some_and(|actual| canonical_lang(actual) == canonical_lang(target))
}

fn canonical_lang(code: &str) -> &str {
    match code.trim().to_ascii_lowercase().as_str() {
        "en" | "eng" => "eng",
        "ja" | "jpn" => "jpn",
        "de" | "deu" | "ger" => "deu",
        "fr" | "fra" | "fre" => "fra",
        "es" | "spa" => "spa",
        "it" | "ita" => "ita",
        "pt" | "por" => "por",
        "zh" | "zho" | "chi" => "zho",
        "ko" | "kor" => "kor",
        "ru" | "rus" => "rus",
        _ => code.trim(),
    }
}

fn normalized_text_subtitle_ext(codec: &str) -> &'static str {
    if matches!(codec.to_ascii_lowercase().as_str(), "vtt" | "webvtt") {
        "vtt"
    } else {
        "srt"
    }
}

fn primary_container_ext(container: &str) -> &str {
    let parts: Vec<&str> = container
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    if parts
        .iter()
        .any(|p| p.eq_ignore_ascii_case("mkv") || p.eq_ignore_ascii_case("matroska"))
    {
        "mkv"
    } else if parts.iter().any(|p| p.eq_ignore_ascii_case("mp4")) {
        "mp4"
    } else if parts.iter().any(|p| p.eq_ignore_ascii_case("webm")) {
        "webm"
    } else {
        parts.first().copied().unwrap_or("")
    }
}

fn extract_reasons_from_url(url: &str) -> Vec<String> {
    let Some(v) = extract_query_param(url, "TranscodeReasons") else {
        return Vec::new();
    };
    v.replace("%2C", ",")
        .replace("%2c", ",")
        .split([',', '|'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

fn has_video_transcode_reason(reasons: &[String]) -> bool {
    reasons.iter().any(|r| {
        let lower = r.to_ascii_lowercase();
        lower.contains("video")
            || lower.contains("subtitle")
            || lower.contains("bitrate")
            || lower.contains("anamorphic")
            || lower.contains("interlaced")
    })
}

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct PlaybackInfoRequestDto<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    user_id: Option<&'a str>,
    max_streaming_bitrate: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    start_time_ticks: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    audio_stream_index: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    subtitle_stream_index: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    media_source_id: Option<&'a str>,
    enable_direct_play: bool,
    enable_direct_stream: bool,
    enable_transcoding: bool,
    allow_video_stream_copy: bool,
    allow_audio_stream_copy: bool,
    always_burn_in_subtitle_when_transcoding: bool,
    auto_open_live_stream: bool,
    device_profile: DeviceProfile,
}

#[derive(Clone, Debug, Default, Deserialize)]
struct PlaybackInfoResponseDto {
    #[serde(default, deserialize_with = "null_to_default", alias = "MediaSources")]
    media_sources: Vec<PlaybackMediaSourceDto>,
    #[serde(default, deserialize_with = "null_to_default", alias = "PlaySessionId")]
    play_session_id: String,
    #[serde(default, alias = "ErrorCode")]
    error_code: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
struct PlaybackMediaSourceDto {
    #[serde(flatten)]
    info: MediaSourceInfo,
    #[serde(
        default,
        alias = "TranscodeReasons",
        deserialize_with = "deserialize_transcode_reasons"
    )]
    transcode_reasons: Vec<String>,
}

fn deserialize_transcode_reasons<'de, D>(deserializer: D) -> Result<Vec<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum WireReasons {
        List(Vec<Option<String>>),
        Csv(String),
    }
    match Option::<WireReasons>::deserialize(deserializer)? {
        None => Ok(Vec::new()),
        Some(WireReasons::List(list)) => Ok(list
            .into_iter()
            .flatten()
            .filter(|s| !s.trim().is_empty())
            .collect()),
        Some(WireReasons::Csv(csv)) => Ok(csv
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect()),
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
enum MediaSegmentsEnvelope {
    Paged {
        #[serde(default, deserialize_with = "null_to_default", alias = "Items")]
        items: Vec<MediaSegmentDto>,
    },
    List(Vec<MediaSegmentDto>),
}

impl MediaSegmentsEnvelope {
    fn into_items(self) -> Vec<MediaSegmentDto> {
        match self {
            Self::Paged { items } | Self::List(items) => items,
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
struct MediaSegmentDto {
    #[serde(default, deserialize_with = "null_to_default", alias = "Id")]
    id: String,
    #[serde(default, deserialize_with = "null_to_default", alias = "ItemId")]
    item_id: String,
    #[serde(default, deserialize_with = "null_to_default", alias = "Type")]
    kind: MediaSegmentType,
    #[serde(
        default,
        deserialize_with = "deserialize_non_negative_u64",
        alias = "StartTicks"
    )]
    start_ticks: u64,
    #[serde(
        default,
        deserialize_with = "deserialize_non_negative_u64",
        alias = "EndTicks"
    )]
    end_ticks: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct PlaybackStartDto<'a> {
    item_id: &'a str,
    media_source_id: &'a str,
    play_session_id: &'a str,
    play_method: &'static str,
    position_ticks: u64,
    can_seek: bool,
    is_paused: bool,
    is_muted: bool,
    volume_level: u8,
    #[serde(skip_serializing_if = "Option::is_none")]
    audio_stream_index: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    subtitle_stream_index: Option<u32>,
}

impl<'a> PlaybackStartDto<'a> {
    fn from_report(r: &'a PlaybackProgressReport) -> Self {
        Self {
            item_id: &r.item_id,
            media_source_id: &r.media_source_id,
            play_session_id: &r.play_session_id,
            play_method: r.play_method.as_jellyfin_str(),
            position_ticks: r.position_ticks,
            can_seek: r.can_seek,
            is_paused: r.is_paused,
            is_muted: r.is_muted,
            volume_level: r.volume_level,
            audio_stream_index: r.audio_stream_index,
            subtitle_stream_index: r.subtitle_stream_index,
        }
    }
}

#[derive(Serialize)]
struct PlaybackProgressDto<'a> {
    #[serde(flatten)]
    base: PlaybackStartDto<'a>,
    #[serde(rename = "EventName")]
    event_name: &'static str,
}

impl<'a> PlaybackProgressDto<'a> {
    fn from_report(r: &'a PlaybackProgressReport) -> Self {
        Self {
            base: PlaybackStartDto::from_report(r),
            event_name: r.event_name.as_jellyfin_str(),
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct PlaybackStopDto<'a> {
    item_id: &'a str,
    media_source_id: &'a str,
    play_session_id: &'a str,
    position_ticks: u64,
    failed: bool,
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    use std::thread;

    use beroe_models::{DEFAULT_DESKTOP_MAX_BITRATE_BPS, DEFAULT_TV_MAX_BITRATE_BPS};

    use super::*;
    use crate::http::ClientIdentity;

    fn accept_http(listener: &TcpListener, status: &str, reply_body: &str) -> (String, String) {
        let (mut stream, _) = listener.accept().expect("accept");
        let mut reader = BufReader::new(stream.try_clone().expect("clone"));
        let mut request_line = String::new();
        reader.read_line(&mut request_line).expect("request line");
        let mut content_length = 0usize;
        loop {
            let mut line = String::new();
            let n = reader.read_line(&mut line).expect("header");
            if n == 0 || line == "\r\n" {
                break;
            }
            if let Some((k, v)) = line.split_once(':') {
                if k.eq_ignore_ascii_case("content-length") {
                    content_length = v.trim().parse().unwrap_or(0);
                }
            }
        }
        let mut body = vec![0u8; content_length];
        if content_length > 0 {
            reader.read_exact(&mut body).expect("body");
        }
        let payload = format!(
            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply_body}",
            reply_body.len()
        );
        stream.write_all(payload.as_bytes()).expect("write");
        (
            request_line.trim().to_string(),
            String::from_utf8_lossy(&body).into_owned(),
        )
    }

    #[test]
    fn device_profile_respects_earc_channels_dovi_guard_and_subtitle_modes() {
        let tv_codecs = CodecCapabilities::webos_tv();
        let earc_audio = AudioCapabilities::webos_earc_passthrough();
        let tv_settings = UserSettings::default_tv();

        let profile = build_device_profile(&tv_codecs, &earc_audio, &tv_settings);
        let serialized = serde_json::to_value(&profile).expect("device profile json");
        assert_eq!(
            serialized["MaxStreamingBitrate"],
            DEFAULT_TV_MAX_BITRATE_BPS
        );
        assert_eq!(serialized["TranscodingProfiles"][0]["Container"], "mp4");
        assert_eq!(
            serialized["TranscodingProfiles"][0]["MaxAudioChannels"],
            "8"
        );
        assert!(profile.direct_play_profiles[0].video_codec.contains("av1"));

        let hevc = profile
            .codec_profiles
            .iter()
            .find(|p| p.codec == "hevc")
            .expect("hevc profile");
        let range_cond = hevc
            .conditions
            .iter()
            .find(|c| c.property == "VideoRangeType")
            .expect("range condition");
        assert!(range_cond.value.contains("DOVIWithHDR10"));
        assert!(!range_cond.value.split('|').any(|v| v == "DOVI"));

        let find_sub = |fmt: &str| {
            profile
                .subtitle_profiles
                .iter()
                .find(|s| s.format == fmt)
                .map(|s| s.method.as_str())
        };
        for (fmt, method) in [
            ("srt", "External"),
            ("vtt", "External"),
            ("ass", "Encode"),
            ("pgssub", "Encode"),
            ("dvbsub", "Encode"),
        ] {
            assert_eq!(find_sub(fmt), Some(method));
        }

        let speaker_profile = build_device_profile(
            &tv_codecs,
            &AudioCapabilities::webos_tv_speaker(),
            &tv_settings,
        );
        assert_eq!(
            speaker_profile.transcoding_profiles[0].max_audio_channels,
            "2"
        );

        let desktop_profile = build_device_profile(
            &CodecCapabilities::desktop_mpv(),
            &AudioCapabilities::desktop_default(),
            &UserSettings::default_desktop(),
        );
        assert_eq!(
            desktop_profile.max_streaming_bitrate,
            DEFAULT_DESKTOP_MAX_BITRATE_BPS
        );
        let ass_methods: Vec<&str> = desktop_profile
            .subtitle_profiles
            .iter()
            .filter(|s| s.format == "ass")
            .map(|s| s.method.as_str())
            .collect();
        assert_eq!(ass_methods, vec!["Embed", "External"]);
    }

    #[test]
    fn playback_info_resolves_direct_play_srt_fmp4_hls_and_session_lifecycle() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock");
        let addr = listener.local_addr().expect("addr");

        let server = thread::spawn(move || {
            let (req1, body1) = accept_http(
                &listener,
                "200 OK",
                r#"{"PlaySessionId":"sess-dp","MediaSources":[{"Id":"ms-1","Name":"Sample Film","Container":"matroska,webm","RunTimeTicks":600000000,"SupportsDirectPlay":true,"SupportsDirectStream":true,"SupportsTranscoding":true,"DefaultAudioStreamIndex":1,"DefaultSubtitleStreamIndex":2,"MediaStreams":[{"Index":0,"Type":"Video","Codec":"av1","Width":3840,"Height":2160,"VideoRangeType":"HDR10"},{"Index":1,"Type":"Audio","Codec":"eac3","Channels":6,"IsDefault":true},{"Index":2,"Type":"Subtitle","Codec":"subrip","Language":"eng","IsDefault":true}]}]}"#,
            );
            assert!(req1.starts_with("POST /Items/movie-1/PlaybackInfo?UserId=usr-1 "));
            assert!(body1.contains("\"MaxStreamingBitrate\":80000000"));

            let (req2, _) = accept_http(
                &listener,
                "200 OK",
                r#"{"Items":[{"Id":"seg-intro","ItemId":"movie-1","Type":"Intro","StartTicks":100000000,"EndTicks":400000000}]}"#,
            );
            assert!(req2.starts_with("GET /MediaSegments/movie-1?includeSegmentTypes="));

            let _ = accept_http(
                &listener,
                "200 OK",
                r#"{"PlaySessionId":"sess-hls","MediaSources":[{"Id":"ms-anime","Name":"Episode 01","Container":"mkv","SupportsDirectPlay":false,"SupportsDirectStream":false,"SupportsTranscoding":true,"TranscodingUrl":"/Videos/ep-1/master.m3u8?MediaSourceId=ms-anime&TranscodeReasons=SubtitleCodecNotSupported","TranscodingSubProtocol":"hls","TranscodingContainer":"mp4","DefaultAudioStreamIndex":1,"DefaultSubtitleStreamIndex":2,"MediaStreams":[{"Index":0,"Type":"Video","Codec":"hevc","Width":1920,"Height":1080},{"Index":1,"Type":"Audio","Codec":"aac","Language":"jpn","IsDefault": true},{"Index":2,"Type":"Subtitle","Codec":"ass","Language":"eng","IsDefault":true}]}]}"#,
            );
            let _ = accept_http(&listener, "404 Not Found", r#"{"Message":"Not Found"}"#);

            for expected_path in [
                "POST /Sessions/Playing ",
                "POST /Sessions/Playing/Progress ",
                "POST /Sessions/Playing/Stopped ",
                "DELETE /Videos/ActiveEncodings?deviceId=dev-tv-1&playSessionId=sess-hls ",
            ] {
                let (line, body) = accept_http(&listener, "204 No Content", "");
                assert!(line.starts_with(expected_path), "unexpected line: {line}");
                if line.starts_with("POST ") {
                    assert!(body.contains("\"PlaySessionId\":\"sess-hls\""));
                }
            }
        });

        let client = JellyfinHttpClient::new(
            format!("http://{addr}"),
            ClientIdentity::new("Test TV", "dev-tv-1"),
        )
        .expect("http client")
        .with_access_token("tok-test");
        let api = PlaybackApi::new(client).with_user_id("usr-1");

        let tv_codecs = CodecCapabilities::webos_tv();
        let earc = AudioCapabilities::webos_earc_passthrough();
        let settings = UserSettings::default_tv();

        let dp_plan = api
            .negotiate_playback(
                &PlaybackRequest::new("movie-1"),
                &tv_codecs,
                &earc,
                &settings,
            )
            .expect("direct play plan");
        assert_eq!(dp_plan.play_method, PlayMethod::DirectPlay);
        assert_eq!(dp_plan.transport, MediaTransportProtocol::HttpProgressive);
        assert!(dp_plan.allow_av1_fallback);
        assert!(dp_plan
            .stream_url
            .contains("/Videos/movie-1/stream.mkv?Static=true"));
        assert!(dp_plan.stream_url.contains("api_key=tok-test"));
        assert!(dp_plan.http_headers.contains_key("Authorization"));
        assert_eq!(dp_plan.segments.len(), 1);
        assert_eq!(dp_plan.segments[0].start_ms, 10_000);
        assert_eq!(dp_plan.segments[0].end_ms, 40_000);
        match &dp_plan.subtitle_delivery {
            SubtitleDelivery::ExternalText { format, url, .. } => {
                assert_eq!(format, "srt");
                assert!(url.contains("/Videos/movie-1/ms-1/Subtitles/2/Stream.srt"));
            }
            other => panic!("expected ExternalText subtitle delivery, got {other:?}"),
        }

        let hls_plan = api
            .negotiate_playback(&PlaybackRequest::new("ep-1"), &tv_codecs, &earc, &settings)
            .expect("hls plan");
        assert_eq!(hls_plan.play_method, PlayMethod::Transcode);
        assert_eq!(hls_plan.transport, MediaTransportProtocol::Fmp4Hls);
        assert!(hls_plan.stream_url.contains("/Videos/ep-1/master.m3u8"));
        assert!(hls_plan.segments.is_empty());
        assert_eq!(
            hls_plan.subtitle_delivery,
            SubtitleDelivery::ServerBurnIn {
                stream_index: 2,
                format: "ass".to_string(),
            }
        );

        let report = build_progress_report(
            &hls_plan,
            15_000,
            false,
            100,
            false,
            PlaybackReportEvent::TimeUpdate,
        );
        api.report_playing(&report).expect("report playing");
        api.report_progress(&report).expect("report progress");
        api.stop_playback_session(&hls_plan, 30_000)
            .expect("stop hls and active encodings");

        server.join().expect("join mock server");
    }

    #[test]
    fn playback_info_normalizes_negative_indices_and_explicit_null_fields() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock");
        let addr = listener.local_addr().expect("addr");

        let server = thread::spawn(move || {
            let (_, body1) = accept_http(
                &listener,
                "200 OK",
                r#"{"PlaySessionId":null,"ErrorCode":null,"MediaSources":[null,{"Id":"ms-nulls","Name":null,"Container":"mkv","Protocol":null,"Size":-1,"Bitrate":-1,"RunTimeTicks":1200000000,"SupportsDirectPlay":true,"SupportsDirectStream":null,"SupportsTranscoding":true,"DefaultAudioStreamIndex":-1,"DefaultSubtitleStreamIndex":-1,"RequiredHttpHeaders":{"X-Valid":"ok","X-Null":null},"TranscodeReasons":[null,"AudioCodecNotSupported"],"MediaStreams":[null,{"Index":-1,"Type":"Video","Codec":"hevc","Level":-99,"BitDepth":-1,"Width":1920,"Height":1080},{"Index":1,"Type":"Audio","Codec":"eac3","Language":"eng","Channels":-1,"IsDefault":null},{"Index":2,"Type":"EmbeddedImage","Codec":null}]}]}"#,
            );
            let req_json: serde_json::Value = serde_json::from_str(&body1).expect("req json");
            assert_eq!(req_json["SubtitleStreamIndex"], -1);
        });

        let client = JellyfinHttpClient::new(
            format!("http://{addr}"),
            ClientIdentity::new("Test TV", "dev-null-1"),
        )
        .expect("http client")
        .with_access_token("tok-null");
        let api = PlaybackApi::new(client).with_user_id("usr-1");

        let mut null_req =
            PlaybackRequest::new("movie-nulls").with_subtitle_selection(SubtitleSelection::Off);
        null_req.item_title = Some("Fallback".to_string());
        let plan = api
            .post_playback_info(
                &null_req,
                &CodecCapabilities::webos_tv(),
                &AudioCapabilities::webos_earc_passthrough(),
                &UserSettings::default_tv(),
            )
            .expect("normalized PlaybackInfo succeeds");

        assert_eq!(plan.play_method, PlayMethod::DirectPlay);
        assert_eq!(plan.selected_audio_stream_index, Some(1));
        assert_eq!(plan.selected_subtitle_stream_index, None);
        assert_eq!(plan.subtitle_delivery, SubtitleDelivery::None);
        assert_eq!(plan.duration_ms, Some(120_000));
        assert_eq!(
            plan.http_headers.get("X-Valid").map(String::as_str),
            Some("ok")
        );
        assert!(!plan.http_headers.contains_key("X-Null"));
        assert!(api
            .post_playback_info(
                &PlaybackRequest::new(".."),
                &CodecCapabilities::webos_tv(),
                &AudioCapabilities::webos_earc_passthrough(),
                &UserSettings::default_tv(),
            )
            .is_err());

        server.join().expect("join mock server");
    }

    #[test]
    fn stop_session_cleans_up_active_encodings_even_when_stopped_report_fails() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock");
        let addr = listener.local_addr().expect("addr");

        let server = thread::spawn(move || {
            let (line1, body1) = accept_http(&listener, "204 No Content", "");
            assert!(line1.starts_with("POST /Sessions/Playing/Progress "));
            assert!(body1.contains("\"EventName\":\"StateChange\""));

            let (line2, body2) = accept_http(
                &listener,
                "500 Internal Server Error",
                r#"{"Message":"boom"}"#,
            );
            assert!(line2.starts_with("POST /Sessions/Playing/Stopped "));
            assert!(body2.contains("\"Failed\":true"));

            let (line3, _) = accept_http(&listener, "204 No Content", "");
            assert!(line3.starts_with(
                "DELETE /Videos/ActiveEncodings?deviceId=dev-cleanup&playSessionId=ps-orphan "
            ));
        });

        let client = JellyfinHttpClient::new(
            format!("http://{addr}"),
            ClientIdentity::new("Test TV", "dev-cleanup"),
        )
        .expect("http client")
        .with_access_token("tok-cleanup");
        let api = PlaybackApi::new(client);

        let plan = PlaybackPlan {
            item_id: "ep-orphan".to_string(),
            media_source_id: "ms-orphan".to_string(),
            play_session_id: "ps-orphan".to_string(),
            play_method: PlayMethod::Transcode,
            transport: MediaTransportProtocol::Fmp4Hls,
            ..Default::default()
        };

        let progress = build_progress_report(
            &plan,
            12_000,
            true,
            80,
            false,
            PlaybackReportEvent::StateChange,
        );
        api.report_progress(&progress).expect("state change report");
        assert!(api
            .stop_playback_session_with_status(&plan, 12_000, true)
            .is_err());

        server.join().expect("join mock server");
    }
}
