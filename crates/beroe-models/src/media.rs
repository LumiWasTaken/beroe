use std::collections::BTreeMap;

use serde::{Deserialize, Deserializer, Serialize};

use crate::playback::ticks_to_ms;
use crate::serde_helpers::{
    deserialize_critic_rating, deserialize_non_negative_opt_u16, deserialize_non_negative_opt_u32,
    deserialize_non_negative_opt_u64, deserialize_non_negative_opt_u8,
    deserialize_non_negative_u32, deserialize_non_negative_u64, deserialize_string_map,
    deserialize_string_vec, deserialize_studios, deserialize_u16_vec, null_to_default,
};

type RawImageTagMap = BTreeMap<String, Option<String>>;
type RawBlurHashMap = BTreeMap<String, Option<BTreeMap<String, Option<String>>>>;

fn non_empty_trimmed(val: Option<&str>) -> Option<&str> {
    val.filter(|s| !s.trim().is_empty())
}

fn lookup_ci_tag(tags: &RawImageTagMap, key: &str) -> Option<String> {
    tags.iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(key))
        .and_then(|(_, v)| v.as_deref())
        .filter(|s| !s.trim().is_empty())
        .map(str::to_owned)
}

fn lookup_blurhash(
    hashes: &RawBlurHashMap,
    slot: &str,
    preferred_tag: Option<&str>,
) -> Option<String> {
    let slot_map = hashes
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(slot))
        .and_then(|(_, v)| v.as_ref())?;
    if let Some(tag) = preferred_tag.filter(|s| !s.trim().is_empty()) {
        if let Some(found) = slot_map.get(tag).and_then(|v| v.as_deref()) {
            if !found.trim().is_empty() {
                return Some(found.to_owned());
            }
        }
    }
    slot_map
        .values()
        .find_map(|v| v.as_deref().filter(|s| !s.trim().is_empty()))
        .map(str::to_owned)
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum CollectionType {
    #[serde(alias = "movies")]
    Movies,
    #[serde(alias = "tvshows", alias = "TVShows")]
    TvShows,
    #[serde(alias = "music")]
    Music,
    #[serde(alias = "musicvideos")]
    MusicVideos,
    #[serde(alias = "boxsets")]
    BoxSets,
    #[serde(alias = "playlists")]
    Playlists,
    #[serde(alias = "homevideos")]
    HomeVideos,
    #[serde(alias = "photos")]
    Photos,
    #[serde(alias = "trailers")]
    Trailers,
    #[serde(alias = "books")]
    Books,
    #[serde(alias = "livetv", alias = "LiveTV")]
    LiveTv,
    #[serde(alias = "folders")]
    Folders,
    #[default]
    #[serde(alias = "mixed")]
    Mixed,
    #[serde(untagged)]
    Other(String),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum CardAspect {
    #[default]
    Poster2x3,
    Thumb16x9,
    Square1x1,
}

impl CardAspect {
    pub const fn width_over_height(&self) -> f32 {
        match self {
            Self::Poster2x3 => 2.0 / 3.0,
            Self::Thumb16x9 => 16.0 / 9.0,
            Self::Square1x1 => 1.0,
        }
    }

    pub const fn tv_grid_columns(&self) -> usize {
        match self {
            Self::Poster2x3 => 6,
            Self::Thumb16x9 => 4,
            Self::Square1x1 => 6,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct LibraryView {
    pub id: String,
    pub name: String,
    pub collection_type: CollectionType,
    pub primary_image_tag: Option<String>,
    pub backdrop_image_tags: Vec<String>,
    pub primary_blurhash: Option<String>,
    pub child_count: Option<u32>,
}

impl<'de> Deserialize<'de> for LibraryView {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        #[derive(Deserialize)]
        struct RawLibraryView {
            #[serde(default, deserialize_with = "null_to_default", alias = "Id")]
            id: String,
            #[serde(default, deserialize_with = "null_to_default", alias = "Name")]
            name: String,
            #[serde(
                default,
                deserialize_with = "null_to_default",
                alias = "CollectionType"
            )]
            collection_type: CollectionType,
            #[serde(default, alias = "PrimaryImageTag")]
            primary_image_tag: Option<String>,
            #[serde(
                default,
                deserialize_with = "deserialize_string_vec",
                alias = "BackdropImageTags"
            )]
            backdrop_image_tags: Vec<String>,
            #[serde(default)]
            primary_blurhash: Option<String>,
            #[serde(
                default,
                deserialize_with = "deserialize_non_negative_opt_u32",
                alias = "ChildCount"
            )]
            child_count: Option<u32>,
            #[serde(default, rename = "ImageTags")]
            image_tags: Option<RawImageTagMap>,
            #[serde(default, rename = "ImageBlurHashes")]
            image_blur_hashes: Option<RawBlurHashMap>,
        }

        let raw = RawLibraryView::deserialize(deserializer)?;
        let primary_image_tag = raw
            .primary_image_tag
            .filter(|s| !s.trim().is_empty())
            .or_else(|| {
                raw.image_tags
                    .as_ref()
                    .and_then(|t| lookup_ci_tag(t, "Primary"))
            });
        let primary_blurhash = raw
            .primary_blurhash
            .filter(|s| !s.trim().is_empty())
            .or_else(|| {
                raw.image_blur_hashes
                    .as_ref()
                    .and_then(|h| lookup_blurhash(h, "Primary", primary_image_tag.as_deref()))
            });

        Ok(Self {
            id: raw.id,
            name: raw.name,
            collection_type: raw.collection_type,
            primary_image_tag,
            backdrop_image_tags: raw.backdrop_image_tags,
            primary_blurhash,
            child_count: raw.child_count,
        })
    }
}

impl LibraryView {
    pub fn content_card_aspect(&self) -> CardAspect {
        match self.collection_type {
            CollectionType::Music | CollectionType::Playlists => CardAspect::Square1x1,
            CollectionType::HomeVideos
            | CollectionType::LiveTv
            | CollectionType::MusicVideos
            | CollectionType::Photos
            | CollectionType::Trailers => CardAspect::Thumb16x9,
            _ => CardAspect::Poster2x3,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum MediaItemKind {
    Movie,
    Series,
    Season,
    Episode,
    BoxSet,
    Playlist,
    MusicAlbum,
    MusicArtist,
    Audio,
    MusicVideo,
    Video,
    Trailer,
    Photo,
    #[serde(alias = "LiveTvChannel")]
    TvChannel,
    #[serde(alias = "LiveTvProgram")]
    Program,
    Recording,
    Person,
    Folder,
    CollectionFolder,
    UserView,
    #[default]
    #[serde(other)]
    Unknown,
}

impl MediaItemKind {
    // Jellyfin 10.9+ rejects "BaseItem" in IncludeItemTypes with HTTP 400.
    pub const fn as_jellyfin_str(&self) -> Option<&'static str> {
        match self {
            Self::Movie => Some("Movie"),
            Self::Series => Some("Series"),
            Self::Season => Some("Season"),
            Self::Episode => Some("Episode"),
            Self::BoxSet => Some("BoxSet"),
            Self::Playlist => Some("Playlist"),
            Self::MusicAlbum => Some("MusicAlbum"),
            Self::MusicArtist => Some("MusicArtist"),
            Self::Audio => Some("Audio"),
            Self::MusicVideo => Some("MusicVideo"),
            Self::Video => Some("Video"),
            Self::Trailer => Some("Trailer"),
            Self::Photo => Some("Photo"),
            Self::TvChannel => Some("TvChannel"),
            Self::Program => Some("Program"),
            Self::Recording => Some("Recording"),
            Self::Person => Some("Person"),
            Self::Folder => Some("Folder"),
            Self::CollectionFolder => Some("CollectionFolder"),
            Self::UserView => Some("UserView"),
            Self::Unknown => None,
        }
    }

    pub const fn preferred_card_aspect(&self) -> CardAspect {
        match self {
            Self::Episode
            | Self::MusicVideo
            | Self::Video
            | Self::Trailer
            | Self::Photo
            | Self::TvChannel
            | Self::Program
            | Self::Recording
            | Self::CollectionFolder
            | Self::UserView => CardAspect::Thumb16x9,
            Self::MusicAlbum | Self::MusicArtist | Self::Audio | Self::Playlist => {
                CardAspect::Square1x1
            }
            _ => CardAspect::Poster2x3,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ImageType {
    #[default]
    Primary,
    Backdrop,
    Thumb,
    Logo,
    Banner,
    Chapter(u32),
}

impl ImageType {
    pub const fn as_path_segment(&self) -> &'static str {
        match self {
            Self::Primary => "Primary",
            Self::Backdrop => "Backdrop",
            Self::Thumb => "Thumb",
            Self::Logo => "Logo",
            Self::Banner => "Banner",
            Self::Chapter(_) => "Chapter",
        }
    }

    pub const fn chapter_index(&self) -> Option<u32> {
        match self {
            Self::Chapter(idx) => Some(*idx),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct UserItemData {
    #[serde(
        default,
        deserialize_with = "deserialize_non_negative_u64",
        alias = "PlaybackPositionTicks"
    )]
    pub playback_position_ticks: u64,
    #[serde(
        default,
        deserialize_with = "deserialize_non_negative_u32",
        alias = "PlayCount"
    )]
    pub play_count: u32,
    #[serde(default, deserialize_with = "null_to_default", alias = "IsFavorite")]
    pub is_favorite: bool,
    #[serde(default, deserialize_with = "null_to_default", alias = "Played")]
    pub played: bool,
    #[serde(default, alias = "PlayedPercentage")]
    pub played_percentage: Option<f32>,
    #[serde(
        default,
        deserialize_with = "deserialize_non_negative_opt_u32",
        alias = "UnplayedItemCount"
    )]
    pub unplayed_item_count: Option<u32>,
    #[serde(default, alias = "LastPlayedDate")]
    pub last_played_date: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChapterInfo {
    #[serde(default, deserialize_with = "deserialize_non_negative_u32")]
    pub index: u32,
    #[serde(default, deserialize_with = "null_to_default", alias = "Name")]
    pub name: String,
    #[serde(
        default,
        deserialize_with = "deserialize_non_negative_u64",
        alias = "StartPositionTicks"
    )]
    pub start_position_ticks: u64,
    #[serde(default, alias = "ImageTag")]
    pub image_tag: Option<String>,
    #[serde(default)]
    pub blurhash: Option<String>,
}

impl ChapterInfo {
    #[inline]
    pub const fn start_ms(&self) -> u64 {
        ticks_to_ms(self.start_position_ticks)
    }

    #[inline]
    pub const fn image_type(&self) -> ImageType {
        ImageType::Chapter(self.index)
    }

    pub fn formatted_timestamp(&self) -> String {
        let total_secs = self.start_ms() / 1_000;
        let hours = total_secs / 3_600;
        let minutes = (total_secs % 3_600) / 60;
        let seconds = total_secs % 60;
        if hours > 0 {
            format!("{hours}:{minutes:02}:{seconds:02}")
        } else {
            format!("{minutes:02}:{seconds:02}")
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PersonRoleKind {
    #[default]
    Actor,
    Director,
    Writer,
    Producer,
    Creator,
    GuestStar,
    Composer,
    #[serde(untagged)]
    Other(String),
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct PersonCredit {
    pub id: String,
    pub name: String,
    pub role: Option<String>,
    pub kind: PersonRoleKind,
    pub primary_image_tag: Option<String>,
    pub primary_blurhash: Option<String>,
}

impl<'de> Deserialize<'de> for PersonCredit {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        #[derive(Deserialize)]
        struct RawPersonCredit {
            #[serde(default, deserialize_with = "null_to_default", alias = "Id")]
            id: String,
            #[serde(default, deserialize_with = "null_to_default", alias = "Name")]
            name: String,
            #[serde(default, alias = "Role")]
            role: Option<String>,
            #[serde(default, deserialize_with = "null_to_default", alias = "Type")]
            kind: PersonRoleKind,
            #[serde(default, alias = "PrimaryImageTag")]
            primary_image_tag: Option<String>,
            #[serde(default)]
            primary_blurhash: Option<String>,
            #[serde(default, rename = "ImageBlurHashes")]
            image_blur_hashes: Option<RawBlurHashMap>,
        }

        let raw = RawPersonCredit::deserialize(deserializer)?;
        let primary_image_tag = raw.primary_image_tag.filter(|s| !s.trim().is_empty());
        let primary_blurhash = raw
            .primary_blurhash
            .filter(|s| !s.trim().is_empty())
            .or_else(|| {
                raw.image_blur_hashes
                    .as_ref()
                    .and_then(|h| lookup_blurhash(h, "Primary", primary_image_tag.as_deref()))
            });

        Ok(Self {
            id: raw.id,
            name: raw.name,
            role: raw.role,
            kind: raw.kind,
            primary_image_tag,
            primary_blurhash,
        })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum MediaStreamType {
    #[default]
    Video,
    Audio,
    Subtitle,
    EmbeddedImage,
    Lyric,
    #[serde(other)]
    Data,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct MediaStream {
    #[serde(
        default,
        deserialize_with = "deserialize_non_negative_u32",
        alias = "Index"
    )]
    pub index: u32,
    #[serde(default, deserialize_with = "null_to_default", alias = "Type")]
    pub stream_type: MediaStreamType,
    #[serde(default, deserialize_with = "null_to_default", alias = "Codec")]
    pub codec: String,
    #[serde(default, alias = "Profile")]
    pub profile: Option<String>,
    #[serde(default, alias = "Level")]
    pub level: Option<f32>,
    #[serde(default, alias = "Language")]
    pub language: Option<String>,
    #[serde(default, alias = "Title")]
    pub title: Option<String>,
    #[serde(default, alias = "DisplayTitle")]
    pub display_title: Option<String>,
    #[serde(default, deserialize_with = "null_to_default", alias = "IsDefault")]
    pub is_default: bool,
    #[serde(default, deserialize_with = "null_to_default", alias = "IsForced")]
    pub is_forced: bool,
    #[serde(default, deserialize_with = "null_to_default", alias = "IsExternal")]
    pub is_external: bool,
    #[serde(
        default,
        deserialize_with = "null_to_default",
        alias = "IsTextSubtitleStream"
    )]
    pub is_text_subtitle_stream: bool,
    #[serde(
        default,
        deserialize_with = "null_to_default",
        alias = "SupportsExternalStream"
    )]
    pub supports_external_stream: bool,
    #[serde(default, alias = "DeliveryUrl")]
    pub delivery_url: Option<String>,
    #[serde(
        default,
        deserialize_with = "deserialize_non_negative_opt_u32",
        alias = "Width"
    )]
    pub width: Option<u32>,
    #[serde(
        default,
        deserialize_with = "deserialize_non_negative_opt_u32",
        alias = "Height"
    )]
    pub height: Option<u32>,
    #[serde(
        default,
        deserialize_with = "deserialize_non_negative_opt_u64",
        alias = "BitRate"
    )]
    pub bit_rate: Option<u64>,
    #[serde(
        default,
        deserialize_with = "deserialize_non_negative_opt_u8",
        alias = "BitDepth"
    )]
    pub bit_depth: Option<u8>,
    #[serde(default, alias = "AverageFrameRate")]
    pub average_frame_rate: Option<f32>,
    #[serde(default, alias = "RealFrameRate")]
    pub real_frame_rate: Option<f32>,
    #[serde(default, alias = "VideoRange")]
    pub video_range: Option<String>,
    #[serde(default, alias = "VideoRangeType")]
    pub video_range_type: Option<String>,
    #[serde(default, alias = "ColorTransfer")]
    pub color_transfer: Option<String>,
    #[serde(
        default,
        deserialize_with = "deserialize_non_negative_opt_u8",
        alias = "DvProfile"
    )]
    pub dv_profile: Option<u8>,
    #[serde(default, alias = "VideoDoViTitle")]
    pub video_dovi_title: Option<String>,
    #[serde(default, alias = "AudioSpatialFormat")]
    pub audio_spatial_format: Option<String>,
    #[serde(
        default,
        deserialize_with = "deserialize_non_negative_opt_u8",
        alias = "Channels"
    )]
    pub channels: Option<u8>,
    #[serde(default, alias = "ChannelLayout")]
    pub channel_layout: Option<String>,
    #[serde(
        default,
        deserialize_with = "deserialize_non_negative_opt_u32",
        alias = "SampleRate"
    )]
    pub sample_rate: Option<u32>,
}

impl MediaStream {
    pub fn frame_rate(&self) -> Option<f32> {
        self.average_frame_rate.or(self.real_frame_rate)
    }

    pub fn is_plain_text_subtitle(&self) -> bool {
        matches!(
            self.codec.to_ascii_lowercase().as_str(),
            "srt" | "subrip" | "vtt" | "webvtt" | "text"
        )
    }

    pub fn is_image_subtitle(&self) -> bool {
        matches!(
            self.codec.to_ascii_lowercase().as_str(),
            "pgssub"
                | "pgs"
                | "hdmv_pgs_subtitle"
                | "dvdsub"
                | "dvd_subtitle"
                | "dvbsub"
                | "vobsub"
        )
    }

    pub fn is_complex_subtitle(&self) -> bool {
        matches!(self.codec.to_ascii_lowercase().as_str(), "ass" | "ssa")
            || self.is_image_subtitle()
    }

    pub fn is_dolby_vision_without_fallback(&self) -> bool {
        if let Some(vrt) = non_empty_trimmed(self.video_range_type.as_deref()) {
            return match vrt {
                "DOVI" | "DOVIInvalid" => true,
                "DOVIWithHDR10" | "DOVIWithHDR10Plus" | "DOVIWithHLG" | "DOVIWithSDR" | "HDR10"
                | "HDR10Plus" | "HLG" | "SDR" => false,
                _ => self.dv_profile == Some(5),
            };
        }
        if self.dv_profile == Some(5) {
            return true;
        }
        if let Some(dovi_title) = non_empty_trimmed(self.video_dovi_title.as_deref()) {
            let lower = dovi_title.to_ascii_lowercase();
            let is_p5 = lower.contains("profile 5")
                || lower.contains("dvhe.05")
                || lower.contains("dvh1.05");
            let has_bl = lower.contains("hdr10") || lower.contains("hlg") || lower.contains("sdr");
            if is_p5 && !has_bl {
                return true;
            }
        }
        false
    }

    pub fn is_hi10p_h264(&self) -> bool {
        if !self.codec.eq_ignore_ascii_case("h264") && !self.codec.eq_ignore_ascii_case("avc") {
            return false;
        }
        if self.bit_depth.is_some_and(|d| d > 8) {
            return true;
        }
        self.profile.as_deref().is_some_and(|prof| {
            let lower = prof.trim().to_ascii_lowercase();
            lower == "high 10"
                || lower.starts_with("high 10 ")
                || lower == "high 4:2:2"
                || lower.starts_with("high 4:4:4")
        })
    }

    pub fn is_dolby_atmos(&self) -> bool {
        if let Some(spatial) = non_empty_trimmed(self.audio_spatial_format.as_deref()) {
            if spatial.eq_ignore_ascii_case("DolbyAtmos") {
                return true;
            }
        }
        self.profile
            .as_deref()
            .is_some_and(|p| p.to_ascii_lowercase().contains("atmos"))
            || self
                .display_title
                .as_deref()
                .is_some_and(|t| t.to_ascii_lowercase().contains("atmos"))
    }

    pub fn resolution_badge(&self) -> Option<&'static str> {
        let w = self.width?;
        let h = self.height.unwrap_or(0);
        if w >= 3800 || h >= 2100 {
            Some("4K")
        } else if w >= 2500 || h >= 1400 {
            Some("1440p")
        } else if w >= 1900 || h >= 1000 {
            Some("1080p")
        } else if w >= 1200 || h >= 700 {
            Some("720p")
        } else {
            Some("SD")
        }
    }

    pub fn hdr_badge(&self) -> Option<&'static str> {
        if let Some(vrt) = non_empty_trimmed(self.video_range_type.as_deref()) {
            match vrt {
                "DOVI" | "DOVIWithHDR10" | "DOVIWithHDR10Plus" | "DOVIWithHLG" | "DOVIWithSDR" => {
                    return Some("DV");
                }
                "HDR10Plus" => return Some("HDR10+"),
                "HDR10" => return Some("HDR10"),
                "HLG" => return Some("HLG"),
                "SDR" => return None,
                _ => {}
            }
        }

        if self.dv_profile.is_some()
            || non_empty_trimmed(self.video_dovi_title.as_deref()).is_some()
        {
            return Some("DV");
        }

        if let Some(ct) = non_empty_trimmed(self.color_transfer.as_deref()) {
            if ct.eq_ignore_ascii_case("arib-std-b67") {
                return Some("HLG");
            }
            if ct.eq_ignore_ascii_case("smpte2084") {
                return Some("HDR10");
            }
        }

        if let Some(vr) = non_empty_trimmed(self.video_range.as_deref()) {
            if vr.eq_ignore_ascii_case("HDR") || vr.eq_ignore_ascii_case("HDR10") {
                return Some("HDR10");
            }
            if vr.eq_ignore_ascii_case("HLG") {
                return Some("HLG");
            }
            let upper = vr.to_ascii_uppercase();
            if upper.contains("DOVI") || upper.contains("DOLBY") {
                return Some("DV");
            }
        }

        None
    }

    pub fn label(&self) -> String {
        if let Some(display) = self.display_title.as_deref().filter(|s| !s.is_empty()) {
            return display.to_string();
        }
        let mut parts = Vec::new();
        if let Some(title) = self.title.as_deref().filter(|s| !s.is_empty()) {
            parts.push(title.to_string());
        }
        if let Some(lang) = self.language.as_deref().filter(|s| !s.is_empty()) {
            parts.push(lang.to_ascii_uppercase());
        }
        if !self.codec.is_empty() {
            parts.push(self.codec.to_ascii_uppercase());
        }
        if parts.is_empty() {
            format!("Track {}", self.index.saturating_add(1))
        } else {
            parts.join(" - ")
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum MediaProtocol {
    #[default]
    File,
    Http,
    Rtmp,
    Rtsp,
    Udp,
    Rtp,
    #[serde(other)]
    Other,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct MediaSourceInfo {
    #[serde(default, deserialize_with = "null_to_default", alias = "Id")]
    pub id: String,
    #[serde(default, deserialize_with = "null_to_default", alias = "Name")]
    pub name: String,
    #[serde(default, alias = "Container")]
    pub container: Option<String>,
    #[serde(default, deserialize_with = "null_to_default", alias = "Protocol")]
    pub protocol: MediaProtocol,
    #[serde(
        default,
        deserialize_with = "deserialize_non_negative_opt_u64",
        alias = "Size"
    )]
    pub size_bytes: Option<u64>,
    #[serde(
        default,
        deserialize_with = "deserialize_non_negative_opt_u64",
        alias = "Bitrate"
    )]
    pub bitrate: Option<u64>,
    #[serde(
        default,
        deserialize_with = "deserialize_non_negative_opt_u64",
        alias = "RunTimeTicks"
    )]
    pub run_time_ticks: Option<u64>,
    #[serde(
        default,
        deserialize_with = "null_to_default",
        alias = "SupportsDirectPlay"
    )]
    pub supports_direct_play: bool,
    #[serde(
        default,
        deserialize_with = "null_to_default",
        alias = "SupportsDirectStream"
    )]
    pub supports_direct_stream: bool,
    #[serde(
        default,
        deserialize_with = "null_to_default",
        alias = "SupportsTranscoding"
    )]
    pub supports_transcoding: bool,
    #[serde(default, alias = "DirectStreamUrl")]
    pub direct_stream_url: Option<String>,
    #[serde(default, alias = "TranscodingUrl")]
    pub transcoding_url: Option<String>,
    #[serde(default, alias = "TranscodingSubProtocol")]
    pub transcoding_sub_protocol: Option<String>,
    #[serde(default, alias = "TranscodingContainer")]
    pub transcoding_container: Option<String>,
    #[serde(
        default,
        deserialize_with = "deserialize_non_negative_opt_u32",
        alias = "DefaultAudioStreamIndex"
    )]
    pub default_audio_stream_index: Option<u32>,
    #[serde(
        default,
        deserialize_with = "deserialize_non_negative_opt_u32",
        alias = "DefaultSubtitleStreamIndex"
    )]
    pub default_subtitle_stream_index: Option<u32>,
    #[serde(default, deserialize_with = "null_to_default", alias = "MediaStreams")]
    pub media_streams: Vec<MediaStream>,
    #[serde(
        default,
        deserialize_with = "deserialize_string_map",
        alias = "RequiredHttpHeaders"
    )]
    pub required_http_headers: BTreeMap<String, String>,
}

impl MediaSourceInfo {
    pub fn video_stream(&self) -> Option<&MediaStream> {
        self.media_streams
            .iter()
            .find(|s| s.stream_type == MediaStreamType::Video)
    }

    pub fn audio_streams(&self) -> Vec<&MediaStream> {
        self.media_streams
            .iter()
            .filter(|s| s.stream_type == MediaStreamType::Audio)
            .collect()
    }

    pub fn subtitle_streams(&self) -> Vec<&MediaStream> {
        self.media_streams
            .iter()
            .filter(|s| s.stream_type == MediaStreamType::Subtitle)
            .collect()
    }

    pub fn display_label(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        let trimmed_name = self.name.trim();
        if !trimmed_name.is_empty() {
            parts.push(trimmed_name.to_string());
        }
        let contains_ci = |parts: &[String], needle: &str| {
            parts.iter().any(|p| {
                p.to_ascii_lowercase()
                    .contains(&needle.to_ascii_lowercase())
            })
        };
        if let Some(vs) = self.video_stream() {
            if let Some(res) = vs.resolution_badge() {
                if !contains_ci(&parts, res) {
                    parts.push(res.to_string());
                }
            }
            if let Some(hdr) = vs.hdr_badge() {
                if !contains_ci(&parts, hdr) {
                    parts.push(hdr.to_string());
                }
            }
            let codec = vs.codec.trim().to_ascii_uppercase();
            if !codec.is_empty() && !contains_ci(&parts, &codec) {
                parts.push(codec);
            }
        }
        if let Some(cont) = self
            .container
            .as_deref()
            .and_then(|c| c.split(',').next())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let upper = if cont.eq_ignore_ascii_case("matroska") {
                "MKV".to_string()
            } else {
                cont.to_ascii_uppercase()
            };
            if !contains_ci(&parts, &upper) {
                parts.push(upper);
            }
        }
        if parts.is_empty() {
            if self.id.trim().is_empty() {
                "Default Version".to_string()
            } else {
                self.id.clone()
            }
        } else {
            parts.join(" - ")
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct MediaItem {
    pub id: String,
    pub name: String,
    pub original_title: Option<String>,
    pub sort_name: Option<String>,
    pub kind: MediaItemKind,
    pub server_id: Option<String>,
    pub parent_id: Option<String>,
    pub overview: Option<String>,
    pub taglines: Vec<String>,
    pub production_year: Option<u16>,
    pub premiere_date: Option<String>,
    pub end_date: Option<String>,
    pub status: Option<String>,
    pub official_rating: Option<String>,
    pub community_rating: Option<f32>,
    pub critic_rating: Option<u8>,
    pub run_time_ticks: Option<u64>,
    pub genres: Vec<String>,
    pub studios: Vec<String>,
    pub tags: Vec<String>,
    pub production_locations: Vec<String>,
    pub air_days: Vec<String>,
    pub air_time: Option<String>,
    pub local_trailer_count: Option<u32>,
    pub special_feature_count: Option<u32>,

    pub series_id: Option<String>,
    pub series_name: Option<String>,
    pub season_id: Option<String>,
    pub season_name: Option<String>,
    pub parent_index_number: Option<u32>,
    pub index_number: Option<u32>,
    pub index_number_end: Option<u32>,
    pub child_count: Option<u32>,
    pub recursive_item_count: Option<u32>,

    pub primary_image_tag: Option<String>,
    pub primary_image_aspect_ratio: Option<f32>,
    pub parent_primary_image_item_id: Option<String>,
    pub parent_primary_image_tag: Option<String>,
    pub album_id: Option<String>,
    pub album_primary_image_tag: Option<String>,
    pub backdrop_image_tags: Vec<String>,
    pub parent_backdrop_item_id: Option<String>,
    pub parent_backdrop_image_tags: Vec<String>,
    pub thumb_image_tag: Option<String>,
    pub series_thumb_image_tag: Option<String>,
    pub parent_thumb_item_id: Option<String>,
    pub parent_thumb_image_tag: Option<String>,
    pub logo_image_tag: Option<String>,
    pub parent_logo_item_id: Option<String>,
    pub parent_logo_image_tag: Option<String>,
    pub banner_image_tag: Option<String>,
    pub series_primary_image_tag: Option<String>,

    pub primary_blurhash: Option<String>,
    pub backdrop_blurhash: Option<String>,
    pub thumb_blurhash: Option<String>,
    pub logo_blurhash: Option<String>,
    pub banner_blurhash: Option<String>,

    pub user_data: UserItemData,
    pub media_sources: Vec<MediaSourceInfo>,
    pub media_streams: Vec<MediaStream>,
    pub chapters: Vec<ChapterInfo>,
    pub people: Vec<PersonCredit>,
}

impl<'de> Deserialize<'de> for MediaItem {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        #[derive(Deserialize)]
        struct RawMediaItem {
            #[serde(default, deserialize_with = "null_to_default", alias = "Id")]
            id: String,
            #[serde(default, deserialize_with = "null_to_default", alias = "Name")]
            name: String,
            #[serde(default, alias = "OriginalTitle")]
            original_title: Option<String>,
            #[serde(default, alias = "SortName")]
            sort_name: Option<String>,
            #[serde(default, deserialize_with = "null_to_default", alias = "Type")]
            kind: MediaItemKind,
            #[serde(default, alias = "ServerId")]
            server_id: Option<String>,
            #[serde(default, alias = "ParentId")]
            parent_id: Option<String>,
            #[serde(default, alias = "Overview")]
            overview: Option<String>,
            #[serde(
                default,
                deserialize_with = "deserialize_string_vec",
                alias = "Taglines"
            )]
            taglines: Vec<String>,
            #[serde(
                default,
                deserialize_with = "deserialize_non_negative_opt_u16",
                alias = "ProductionYear"
            )]
            production_year: Option<u16>,
            #[serde(default, alias = "PremiereDate")]
            premiere_date: Option<String>,
            #[serde(default, alias = "EndDate")]
            end_date: Option<String>,
            #[serde(default, alias = "Status")]
            status: Option<String>,
            #[serde(default, alias = "OfficialRating")]
            official_rating: Option<String>,
            #[serde(default, alias = "CommunityRating")]
            community_rating: Option<f32>,
            #[serde(
                default,
                deserialize_with = "deserialize_critic_rating",
                alias = "CriticRating"
            )]
            critic_rating: Option<u8>,
            #[serde(
                default,
                deserialize_with = "deserialize_non_negative_opt_u64",
                alias = "RunTimeTicks"
            )]
            run_time_ticks: Option<u64>,
            #[serde(default, deserialize_with = "deserialize_string_vec", alias = "Genres")]
            genres: Vec<String>,
            #[serde(default, deserialize_with = "deserialize_studios", alias = "Studios")]
            studios: Vec<String>,
            #[serde(default, deserialize_with = "deserialize_string_vec", alias = "Tags")]
            tags: Vec<String>,
            #[serde(
                default,
                deserialize_with = "deserialize_string_vec",
                alias = "ProductionLocations"
            )]
            production_locations: Vec<String>,
            #[serde(
                default,
                deserialize_with = "deserialize_string_vec",
                alias = "AirDays"
            )]
            air_days: Vec<String>,
            #[serde(default, alias = "AirTime")]
            air_time: Option<String>,
            #[serde(
                default,
                deserialize_with = "deserialize_non_negative_opt_u32",
                alias = "LocalTrailerCount"
            )]
            local_trailer_count: Option<u32>,
            #[serde(
                default,
                deserialize_with = "deserialize_non_negative_opt_u32",
                alias = "SpecialFeatureCount"
            )]
            special_feature_count: Option<u32>,

            #[serde(default, alias = "SeriesId")]
            series_id: Option<String>,
            #[serde(default, alias = "SeriesName")]
            series_name: Option<String>,
            #[serde(default, alias = "SeasonId")]
            season_id: Option<String>,
            #[serde(default, alias = "SeasonName")]
            season_name: Option<String>,
            #[serde(
                default,
                deserialize_with = "deserialize_non_negative_opt_u32",
                alias = "ParentIndexNumber"
            )]
            parent_index_number: Option<u32>,
            #[serde(
                default,
                deserialize_with = "deserialize_non_negative_opt_u32",
                alias = "IndexNumber"
            )]
            index_number: Option<u32>,
            #[serde(
                default,
                deserialize_with = "deserialize_non_negative_opt_u32",
                alias = "IndexNumberEnd"
            )]
            index_number_end: Option<u32>,
            #[serde(
                default,
                deserialize_with = "deserialize_non_negative_opt_u32",
                alias = "ChildCount"
            )]
            child_count: Option<u32>,
            #[serde(
                default,
                deserialize_with = "deserialize_non_negative_opt_u32",
                alias = "RecursiveItemCount"
            )]
            recursive_item_count: Option<u32>,

            #[serde(default, alias = "PrimaryImageTag")]
            primary_image_tag: Option<String>,
            #[serde(default, alias = "PrimaryImageAspectRatio")]
            primary_image_aspect_ratio: Option<f32>,
            #[serde(
                default,
                deserialize_with = "deserialize_string_vec",
                alias = "BackdropImageTags"
            )]
            backdrop_image_tags: Vec<String>,
            #[serde(default, alias = "ParentBackdropItemId")]
            parent_backdrop_item_id: Option<String>,
            #[serde(
                default,
                deserialize_with = "deserialize_string_vec",
                alias = "ParentBackdropImageTags"
            )]
            parent_backdrop_image_tags: Vec<String>,
            #[serde(default, alias = "ThumbImageTag")]
            thumb_image_tag: Option<String>,
            #[serde(default, alias = "SeriesThumbImageTag")]
            series_thumb_image_tag: Option<String>,
            #[serde(default, alias = "ParentThumbItemId")]
            parent_thumb_item_id: Option<String>,
            #[serde(default, alias = "ParentThumbImageTag")]
            parent_thumb_image_tag: Option<String>,
            #[serde(default, alias = "LogoImageTag")]
            logo_image_tag: Option<String>,
            #[serde(default, alias = "ParentLogoItemId")]
            parent_logo_item_id: Option<String>,
            #[serde(default, alias = "ParentLogoImageTag")]
            parent_logo_image_tag: Option<String>,
            #[serde(default, alias = "BannerImageTag")]
            banner_image_tag: Option<String>,
            #[serde(default, alias = "SeriesPrimaryImageTag")]
            series_primary_image_tag: Option<String>,
            #[serde(default, alias = "ParentPrimaryImageItemId")]
            parent_primary_image_item_id: Option<String>,
            #[serde(default, alias = "ParentPrimaryImageTag")]
            parent_primary_image_tag: Option<String>,
            #[serde(default, alias = "AlbumId")]
            album_id: Option<String>,
            #[serde(default, alias = "AlbumPrimaryImageTag")]
            album_primary_image_tag: Option<String>,

            #[serde(default)]
            primary_blurhash: Option<String>,
            #[serde(default)]
            backdrop_blurhash: Option<String>,
            #[serde(default)]
            thumb_blurhash: Option<String>,
            #[serde(default)]
            logo_blurhash: Option<String>,
            #[serde(default)]
            banner_blurhash: Option<String>,

            #[serde(default, rename = "ImageTags")]
            image_tags: Option<RawImageTagMap>,
            #[serde(default, rename = "ImageBlurHashes")]
            image_blur_hashes: Option<RawBlurHashMap>,

            #[serde(default, deserialize_with = "null_to_default", alias = "UserData")]
            user_data: UserItemData,
            #[serde(default, deserialize_with = "null_to_default", alias = "MediaSources")]
            media_sources: Vec<MediaSourceInfo>,
            #[serde(default, deserialize_with = "null_to_default", alias = "MediaStreams")]
            media_streams: Vec<MediaStream>,
            #[serde(default, deserialize_with = "null_to_default", alias = "Chapters")]
            chapters: Vec<ChapterInfo>,
            #[serde(default, deserialize_with = "null_to_default", alias = "People")]
            people: Vec<PersonCredit>,
        }

        let mut raw = RawMediaItem::deserialize(deserializer)?;
        let resolve_tag = |own: Option<String>, slot: &str| {
            own.filter(|s| !s.trim().is_empty())
                .or_else(|| raw.image_tags.as_ref().and_then(|t| lookup_ci_tag(t, slot)))
        };

        let primary_image_tag = resolve_tag(raw.primary_image_tag, "Primary");
        let thumb_image_tag = resolve_tag(raw.thumb_image_tag, "Thumb");
        let logo_image_tag = resolve_tag(raw.logo_image_tag, "Logo");
        let banner_image_tag = resolve_tag(raw.banner_image_tag, "Banner");

        let resolve_hash = |own: Option<String>, slot: &str, pref: Option<&str>| {
            own.filter(|s| !s.trim().is_empty()).or_else(|| {
                raw.image_blur_hashes
                    .as_ref()
                    .and_then(|h| lookup_blurhash(h, slot, pref))
            })
        };

        let bg_tag = raw
            .backdrop_image_tags
            .iter()
            .find(|s| !s.trim().is_empty())
            .or_else(|| {
                raw.parent_backdrop_image_tags
                    .iter()
                    .find(|s| !s.trim().is_empty())
            })
            .map(String::as_str);
        let p_tag = primary_image_tag
            .as_deref()
            .or_else(|| non_empty_trimmed(raw.series_primary_image_tag.as_deref()))
            .or_else(|| non_empty_trimmed(raw.parent_primary_image_tag.as_deref()))
            .or_else(|| non_empty_trimmed(raw.album_primary_image_tag.as_deref()));
        let t_tag = thumb_image_tag
            .as_deref()
            .or_else(|| non_empty_trimmed(raw.series_thumb_image_tag.as_deref()))
            .or_else(|| non_empty_trimmed(raw.parent_thumb_image_tag.as_deref()));
        let l_tag = logo_image_tag
            .as_deref()
            .or_else(|| non_empty_trimmed(raw.parent_logo_image_tag.as_deref()));

        let primary_blurhash = resolve_hash(raw.primary_blurhash, "Primary", p_tag);
        let backdrop_blurhash = resolve_hash(raw.backdrop_blurhash, "Backdrop", bg_tag);
        let thumb_blurhash = resolve_hash(raw.thumb_blurhash, "Thumb", t_tag);
        let logo_blurhash = resolve_hash(raw.logo_blurhash, "Logo", l_tag);
        let banner_blurhash =
            resolve_hash(raw.banner_blurhash, "Banner", banner_image_tag.as_deref());

        // Jellyfin omits ChapterInfo.Index on BaseItemDto; synthesize sequential indices.
        if raw.chapters.len() > 1 && raw.chapters.iter().all(|ch| ch.index == 0) {
            for (idx, ch) in raw.chapters.iter_mut().enumerate() {
                ch.index = idx as u32;
            }
        }

        Ok(Self {
            id: raw.id,
            name: raw.name,
            original_title: raw.original_title,
            sort_name: raw.sort_name,
            kind: raw.kind,
            server_id: raw.server_id,
            parent_id: raw.parent_id,
            overview: raw.overview,
            taglines: raw.taglines,
            production_year: raw.production_year,
            premiere_date: raw.premiere_date,
            end_date: raw.end_date,
            status: raw.status,
            official_rating: raw.official_rating,
            community_rating: raw.community_rating.filter(|v| v.is_finite() && *v >= 0.0),
            critic_rating: raw.critic_rating,
            run_time_ticks: raw.run_time_ticks,
            genres: raw.genres,
            studios: raw.studios,
            tags: raw.tags,
            production_locations: raw.production_locations,
            air_days: raw.air_days,
            air_time: raw.air_time.filter(|s| !s.trim().is_empty()),
            local_trailer_count: raw.local_trailer_count,
            special_feature_count: raw.special_feature_count,
            series_id: raw.series_id,
            series_name: raw.series_name,
            season_id: raw.season_id,
            season_name: raw.season_name,
            parent_index_number: raw.parent_index_number,
            index_number: raw.index_number,
            index_number_end: raw.index_number_end,
            child_count: raw.child_count,
            recursive_item_count: raw.recursive_item_count,
            primary_image_tag,
            primary_image_aspect_ratio: raw
                .primary_image_aspect_ratio
                .filter(|v| v.is_finite() && *v > 0.0),
            parent_primary_image_item_id: raw.parent_primary_image_item_id,
            parent_primary_image_tag: raw.parent_primary_image_tag,
            album_id: raw.album_id,
            album_primary_image_tag: raw.album_primary_image_tag,
            backdrop_image_tags: raw.backdrop_image_tags,
            parent_backdrop_item_id: raw.parent_backdrop_item_id,
            parent_backdrop_image_tags: raw.parent_backdrop_image_tags,
            thumb_image_tag,
            series_thumb_image_tag: raw.series_thumb_image_tag,
            parent_thumb_item_id: raw.parent_thumb_item_id,
            parent_thumb_image_tag: raw.parent_thumb_image_tag,
            logo_image_tag,
            parent_logo_item_id: raw.parent_logo_item_id,
            parent_logo_image_tag: raw.parent_logo_image_tag,
            banner_image_tag,
            series_primary_image_tag: raw.series_primary_image_tag,
            primary_blurhash,
            backdrop_blurhash,
            thumb_blurhash,
            logo_blurhash,
            banner_blurhash,
            user_data: raw.user_data,
            media_sources: raw.media_sources,
            media_streams: raw.media_streams,
            chapters: raw.chapters,
            people: raw.people,
        })
    }
}

impl MediaItem {
    pub fn duration_ms(&self) -> Option<u64> {
        self.run_time_ticks.map(ticks_to_ms)
    }

    pub const fn resume_position_ms(&self) -> u64 {
        ticks_to_ms(self.user_data.playback_position_ticks)
    }

    pub const fn is_resumable(&self) -> bool {
        self.user_data.playback_position_ticks > 0 && !self.user_data.played
    }

    pub const fn is_playable(&self) -> bool {
        matches!(
            self.kind,
            MediaItemKind::Movie
                | MediaItemKind::Episode
                | MediaItemKind::Video
                | MediaItemKind::MusicVideo
                | MediaItemKind::Trailer
                | MediaItemKind::TvChannel
                | MediaItemKind::Program
                | MediaItemKind::Recording
                | MediaItemKind::Audio
        )
    }

    pub const fn is_playable_container(&self) -> bool {
        matches!(
            self.kind,
            MediaItemKind::Series | MediaItemKind::Season | MediaItemKind::BoxSet
        )
    }

    pub const fn is_browsable_container(&self) -> bool {
        matches!(
            self.kind,
            MediaItemKind::BoxSet
                | MediaItemKind::Folder
                | MediaItemKind::CollectionFolder
                | MediaItemKind::UserView
        )
    }

    pub fn to_library_view(&self) -> LibraryView {
        let collection_type = match self.kind {
            MediaItemKind::BoxSet => CollectionType::Other("boxset".to_string()),
            MediaItemKind::Folder | MediaItemKind::CollectionFolder => CollectionType::Folders,
            _ => CollectionType::Mixed,
        };
        LibraryView {
            id: self.id.clone(),
            name: self.name.clone(),
            collection_type,
            primary_image_tag: self.primary_image_tag.clone(),
            backdrop_image_tags: self.backdrop_image_tags.clone(),
            primary_blurhash: self.primary_blurhash.clone(),
            child_count: self.child_count.or(self.recursive_item_count),
        }
    }

    pub fn year_range_label(&self) -> Option<String> {
        let parse_iso_year = |iso: Option<&str>| -> Option<u16> {
            let y = iso?.trim().get(..4)?.parse::<u16>().ok()?;
            (y >= 1800).then_some(y)
        };
        let start = self
            .production_year
            .filter(|&y| y >= 1800)
            .or_else(|| parse_iso_year(self.premiere_date.as_deref()))?;
        if self
            .status
            .as_deref()
            .is_some_and(|st| st.trim().eq_ignore_ascii_case("Continuing"))
        {
            return Some(format!("{start} - Present"));
        }
        if let Some(end) = parse_iso_year(self.end_date.as_deref()).filter(|&e| e > start) {
            return Some(format!("{start} - {end}"));
        }
        Some(start.to_string())
    }

    pub fn air_schedule_label(&self) -> Option<String> {
        let days: Vec<&str> = self
            .air_days
            .iter()
            .map(String::as_str)
            .map(str::trim)
            .filter(|d| !d.is_empty())
            .collect();
        let time = non_empty_trimmed(self.air_time.as_deref());
        match (days.is_empty(), time) {
            (true, None) => None,
            (false, None) => Some(days.join(", ")),
            (true, Some(t)) => Some(t.to_string()),
            (false, Some(t)) => Some(format!("{} {t}", days.join(", "))),
        }
    }

    pub fn progress_ratio(&self) -> f32 {
        if self.user_data.played {
            return 0.0;
        }
        if let Some(pct) = self
            .user_data
            .played_percentage
            .filter(|v| v.is_finite() && *v > 0.0)
        {
            return (pct / 100.0).clamp(0.0, 1.0);
        }
        match self.run_time_ticks {
            Some(total) if total > 0 && self.user_data.playback_position_ticks > 0 => {
                (self.user_data.playback_position_ticks as f64 / total as f64).clamp(0.0, 1.0)
                    as f32
            }
            _ => 0.0,
        }
    }

    pub fn episode_code(&self) -> Option<String> {
        if self.kind != MediaItemKind::Episode {
            return None;
        }
        match (
            self.parent_index_number,
            self.index_number,
            self.index_number_end,
        ) {
            (Some(s), Some(e1), Some(e2)) if e2 > e1 => Some(format!("S{s}:E{e1}-E{e2}")),
            (Some(s), Some(e), _) => Some(format!("S{s}:E{e}")),
            (None, Some(e), _) => Some(format!("E{e}")),
            _ => None,
        }
    }

    pub fn formatted_runtime(&self) -> Option<String> {
        let ticks = self.run_time_ticks?;
        if ticks == 0 {
            return None;
        }
        let ms = ticks_to_ms(ticks);
        let total_minutes = ms.saturating_add(30_000) / 60_000;
        if total_minutes == 0 {
            return Some("<1m".to_string());
        }
        let hours = total_minutes / 60;
        let minutes = total_minutes % 60;
        if hours > 0 && minutes > 0 {
            Some(format!("{hours}h {minutes}m"))
        } else if hours > 0 {
            Some(format!("{hours}h"))
        } else {
            Some(format!("{minutes}m"))
        }
    }

    pub fn best_backdrop_source(&self) -> Option<(&str, &str)> {
        if let Some(own_id) = non_empty_trimmed(Some(self.id.as_str())) {
            if let Some(tag) = self
                .backdrop_image_tags
                .iter()
                .find_map(|t| non_empty_trimmed(Some(t.as_str())))
            {
                return Some((own_id, tag));
            }
        }
        let parent_id = non_empty_trimmed(self.parent_backdrop_item_id.as_deref())?;
        let tag = self
            .parent_backdrop_image_tags
            .iter()
            .find_map(|t| non_empty_trimmed(Some(t.as_str())))?;
        Some((parent_id, tag))
    }

    pub fn best_logo_source(&self) -> Option<(&str, &str)> {
        if let Some(own_id) = non_empty_trimmed(Some(self.id.as_str())) {
            if let Some(tag) = non_empty_trimmed(self.logo_image_tag.as_deref()) {
                return Some((own_id, tag));
            }
        }
        let parent_id = non_empty_trimmed(self.parent_logo_item_id.as_deref())?;
        let tag = non_empty_trimmed(self.parent_logo_image_tag.as_deref())?;
        Some((parent_id, tag))
    }

    pub fn best_poster_source(&self) -> Option<(&str, ImageType, &str)> {
        let own_id = non_empty_trimmed(Some(self.id.as_str()));
        let series_poster = non_empty_trimmed(self.series_id.as_deref())
            .zip(non_empty_trimmed(self.series_primary_image_tag.as_deref()))
            .map(|(id, tag)| (id, ImageType::Primary, tag));
        let parent_poster = non_empty_trimmed(self.parent_primary_image_item_id.as_deref())
            .zip(non_empty_trimmed(self.parent_primary_image_tag.as_deref()))
            .map(|(id, tag)| (id, ImageType::Primary, tag));
        let own_primary = own_id
            .zip(non_empty_trimmed(self.primary_image_tag.as_deref()))
            .map(|(id, tag)| (id, ImageType::Primary, tag));
        let album_poster = non_empty_trimmed(self.album_id.as_deref())
            .zip(non_empty_trimmed(self.album_primary_image_tag.as_deref()))
            .map(|(id, tag)| (id, ImageType::Primary, tag));

        if self.kind == MediaItemKind::Episode
            || self.primary_image_aspect_ratio.is_some_and(|ar| ar > 1.05)
        {
            series_poster
                .or(parent_poster)
                .or(own_primary)
                .or(album_poster)
        } else {
            own_primary
                .or(series_poster)
                .or(parent_poster)
                .or(album_poster)
        }
    }

    pub fn best_prefer_thumb_source(&self) -> Option<(&str, ImageType, &str)> {
        let own_id = non_empty_trimmed(Some(self.id.as_str()));
        if let (Some(id), Some(tag)) = (own_id, non_empty_trimmed(self.thumb_image_tag.as_deref()))
        {
            return Some((id, ImageType::Thumb, tag));
        }
        if let (Some(sid), Some(tag)) = (
            non_empty_trimmed(self.series_id.as_deref()),
            non_empty_trimmed(self.series_thumb_image_tag.as_deref()),
        ) {
            return Some((sid, ImageType::Thumb, tag));
        }
        if let (Some(pid), Some(tag)) = (
            non_empty_trimmed(self.parent_thumb_item_id.as_deref()),
            non_empty_trimmed(self.parent_thumb_image_tag.as_deref()),
        ) {
            return Some((pid, ImageType::Thumb, tag));
        }
        if let Some((bid, tag)) = self.best_backdrop_source() {
            return Some((bid, ImageType::Backdrop, tag));
        }
        if let (Some(id), Some(tag)) =
            (own_id, non_empty_trimmed(self.primary_image_tag.as_deref()))
        {
            return Some((id, ImageType::Primary, tag));
        }
        if let (Some(pid), Some(tag)) = (
            non_empty_trimmed(self.parent_primary_image_item_id.as_deref()),
            non_empty_trimmed(self.parent_primary_image_tag.as_deref()),
        ) {
            return Some((pid, ImageType::Primary, tag));
        }
        if let (Some(sid), Some(tag)) = (
            non_empty_trimmed(self.series_id.as_deref()),
            non_empty_trimmed(self.series_primary_image_tag.as_deref()),
        ) {
            return Some((sid, ImageType::Primary, tag));
        }
        non_empty_trimmed(self.album_id.as_deref())
            .zip(non_empty_trimmed(self.album_primary_image_tag.as_deref()))
            .map(|(aid, tag)| (aid, ImageType::Primary, tag))
    }

    pub fn best_landscape_source(&self) -> Option<(&str, ImageType, &str)> {
        if self.kind == MediaItemKind::Episode
            && self.primary_image_aspect_ratio.is_none_or(|ar| ar >= 1.0)
        {
            if let (Some(id), Some(tag)) = (
                non_empty_trimmed(Some(self.id.as_str())),
                non_empty_trimmed(self.primary_image_tag.as_deref()),
            ) {
                return Some((id, ImageType::Primary, tag));
            }
        }
        self.best_prefer_thumb_source()
    }

    pub fn primary_video_stream(&self) -> Option<&MediaStream> {
        self.media_streams
            .iter()
            .find(|s| s.stream_type == MediaStreamType::Video)
            .or_else(|| self.media_sources.first().and_then(|ms| ms.video_stream()))
    }

    pub fn video_stream_for_source(&self, source_id: Option<&str>) -> Option<&MediaStream> {
        if let Some(id) = non_empty_trimmed(source_id) {
            if let Some(vs) = self
                .media_sources
                .iter()
                .find(|ms| ms.id == id)
                .and_then(MediaSourceInfo::video_stream)
            {
                return Some(vs);
            }
        }
        self.primary_video_stream()
    }

    pub fn directors(&self) -> Vec<&PersonCredit> {
        self.people
            .iter()
            .filter(|p| p.kind == PersonRoleKind::Director)
            .collect()
    }

    pub fn writers(&self) -> Vec<&PersonCredit> {
        self.people
            .iter()
            .filter(|p| p.kind == PersonRoleKind::Writer)
            .collect()
    }

    pub fn creators(&self) -> Vec<&PersonCredit> {
        self.people
            .iter()
            .filter(|p| p.kind == PersonRoleKind::Creator)
            .collect()
    }

    pub fn cast(&self) -> Vec<&PersonCredit> {
        self.people
            .iter()
            .filter(|p| matches!(p.kind, PersonRoleKind::Actor | PersonRoleKind::GuestStar))
            .collect()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SortField {
    #[default]
    SortName,
    DateCreated,
    PremiereDate,
    CommunityRating,
    CriticRating,
    Runtime,
    PlayCount,
    Random,
}

impl SortField {
    pub const fn as_jellyfin_str(&self) -> &'static str {
        match self {
            Self::SortName => "SortName",
            Self::DateCreated => "DateCreated",
            Self::PremiereDate => "PremiereDate",
            Self::CommunityRating => "CommunityRating",
            Self::CriticRating => "CriticRating",
            Self::Runtime => "Runtime",
            Self::PlayCount => "PlayCount",
            Self::Random => "Random",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SortOrder {
    #[default]
    Ascending,
    Descending,
}

impl SortOrder {
    pub const fn as_jellyfin_str(&self) -> &'static str {
        match self {
            Self::Ascending => "Ascending",
            Self::Descending => "Descending",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ItemFilter {
    IsPlayed,
    IsUnplayed,
    IsResumable,
    IsFavorite,
}

impl ItemFilter {
    pub const fn as_jellyfin_str(&self) -> &'static str {
        match self {
            Self::IsPlayed => "IsPlayed",
            Self::IsUnplayed => "IsUnplayed",
            Self::IsResumable => "IsResumable",
            Self::IsFavorite => "IsFavorite",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LibraryQuery {
    pub parent_id: Option<String>,
    #[serde(deserialize_with = "null_to_default")]
    pub include_item_types: Vec<MediaItemKind>,
    #[serde(deserialize_with = "null_to_default")]
    pub sort_by: SortField,
    #[serde(deserialize_with = "null_to_default")]
    pub sort_order: SortOrder,
    #[serde(deserialize_with = "null_to_default")]
    pub filters: Vec<ItemFilter>,
    #[serde(deserialize_with = "null_to_default")]
    pub genres: Vec<String>,
    #[serde(deserialize_with = "null_to_default")]
    pub tags: Vec<String>,
    #[serde(deserialize_with = "null_to_default")]
    pub years: Vec<u16>,
    pub name_starts_with: Option<String>,
    pub search_term: Option<String>,
    pub recursive: bool,
    pub folder_first: bool,
    pub start_index: u32,
    pub limit: u32,
}

impl Default for LibraryQuery {
    fn default() -> Self {
        Self {
            parent_id: None,
            include_item_types: Vec::new(),
            sort_by: SortField::SortName,
            sort_order: SortOrder::Ascending,
            filters: Vec::new(),
            genres: Vec::new(),
            tags: Vec::new(),
            years: Vec::new(),
            name_starts_with: None,
            search_term: None,
            recursive: true,
            folder_first: false,
            start_index: 0,
            limit: 60,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibraryFilters {
    #[serde(default, deserialize_with = "deserialize_studios", alias = "Genres")]
    pub genres: Vec<String>,
    #[serde(default, deserialize_with = "deserialize_studios", alias = "Tags")]
    pub tags: Vec<String>,
    #[serde(
        default,
        deserialize_with = "deserialize_string_vec",
        alias = "OfficialRatings"
    )]
    pub official_ratings: Vec<String>,
    #[serde(default, deserialize_with = "deserialize_u16_vec", alias = "Years")]
    pub years: Vec<u16>,
}

impl LibraryQuery {
    pub fn include_item_types_csv(&self) -> Option<String> {
        let valid: Vec<&str> = self
            .include_item_types
            .iter()
            .filter_map(MediaItemKind::as_jellyfin_str)
            .collect();
        (!valid.is_empty()).then(|| valid.join(","))
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PaginatedItems<T> {
    #[serde(
        default,
        deserialize_with = "null_to_default",
        bound(deserialize = "T: Deserialize<'de>"),
        alias = "Items"
    )]
    pub items: Vec<T>,
    #[serde(
        default,
        deserialize_with = "deserialize_non_negative_u32",
        alias = "TotalRecordCount"
    )]
    pub total_record_count: u32,
    #[serde(
        default,
        deserialize_with = "deserialize_non_negative_u32",
        alias = "StartIndex"
    )]
    pub start_index: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SearchResults {
    #[serde(default, deserialize_with = "null_to_default")]
    pub movies: Vec<MediaItem>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub series: Vec<MediaItem>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub episodes: Vec<MediaItem>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub people: Vec<MediaItem>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub collections: Vec<MediaItem>,
}

impl SearchResults {
    pub fn is_empty(&self) -> bool {
        self.movies.is_empty()
            && self.series.is_empty()
            && self.episodes.is_empty()
            && self.people.is_empty()
            && self.collections.is_empty()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct LatestLibraryRow {
    #[serde(default, deserialize_with = "null_to_default")]
    pub view: LibraryView,
    #[serde(default, deserialize_with = "null_to_default")]
    pub items: Vec<MediaItem>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct HomeFeed {
    #[serde(default, deserialize_with = "null_to_default")]
    pub views: Vec<LibraryView>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub resume: Vec<MediaItem>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub next_up: Vec<MediaItem>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub latest_rows: Vec<LatestLibraryRow>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ItemDetailBundle {
    #[serde(default, deserialize_with = "null_to_default")]
    pub item: MediaItem,
    #[serde(default)]
    pub next_up: Option<MediaItem>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub seasons: Vec<MediaItem>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub episodes: Vec<MediaItem>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub similar: Vec<MediaItem>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub extras: Vec<MediaItem>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub local_trailers: Vec<MediaItem>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub person_credits: Vec<MediaItem>,
}

impl ItemDetailBundle {
    pub fn person_appears_in(&self) -> &[MediaItem] {
        if !self.person_credits.is_empty() {
            &self.person_credits
        } else {
            &self.similar
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn poster_and_prefer_thumb_helpers_resolve_inherited_series_and_parent_art() {
        let raw = r#"{
            "Id": "ep-9",
            "Name": "Beyond the Clouds",
            "Type": "Episode",
            "SeriesId": "ser-42",
            "SeriesPrimaryImageTag": "ser-poster-tag",
            "SeriesThumbImageTag": "ser-thumb-tag",
            "PrimaryImageAspectRatio": 1.7777778,
            "ImageTags": {"Primary": "ep-frame-grab"},
            "ParentBackdropItemId": "ser-42",
            "ParentBackdropImageTags": ["ser-bg-tag"]
        }"#;
        let ep: MediaItem = serde_json::from_str(raw).unwrap();

        assert_eq!(
            ep.best_poster_source(),
            Some(("ser-42", ImageType::Primary, "ser-poster-tag"))
        );
        assert_eq!(
            ep.best_prefer_thumb_source(),
            Some(("ser-42", ImageType::Thumb, "ser-thumb-tag"))
        );
        assert_eq!(
            ep.best_landscape_source(),
            Some(("ep-9", ImageType::Primary, "ep-frame-grab"))
        );

        let poster_only_next_up = MediaItem {
            id: "ep-10".to_string(),
            kind: MediaItemKind::Episode,
            series_id: Some("ser-anime".to_string()),
            series_primary_image_tag: Some("anime-cover".to_string()),
            ..Default::default()
        };
        assert_eq!(
            poster_only_next_up.best_prefer_thumb_source(),
            Some(("ser-anime", ImageType::Primary, "anime-cover"))
        );
    }
}
