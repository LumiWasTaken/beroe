use beroe_models::{null_to_default, DEFAULT_DESKTOP_MAX_BITRATE_BPS, DEFAULT_TV_MAX_BITRATE_BPS};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum AudioOutputKind {
    TvSpeaker,
    ExternalArc,
    ExternalEarc,
    Optical,
    Headphones,
    #[default]
    SystemDefault,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioCapabilities {
    #[serde(deserialize_with = "null_to_default")]
    pub output_kind: AudioOutputKind,
    pub max_channels: u8,
    pub earc_active: bool,
    pub supports_ac3: bool,
    pub supports_eac3: bool,
    pub supports_eac3_atmos: bool,
    pub supports_truehd: bool,
    pub supports_dts: bool,
    pub supports_aac: bool,
    pub supports_opus: bool,
    pub supports_flac: bool,
    pub supports_mp3: bool,
    pub supports_pcm: bool,
}

impl Default for AudioCapabilities {
    fn default() -> Self {
        Self::desktop_default()
    }
}

impl AudioCapabilities {
    pub const fn webos_tv_speaker() -> Self {
        Self {
            output_kind: AudioOutputKind::TvSpeaker,
            max_channels: 2,
            earc_active: false,
            supports_ac3: true,
            supports_eac3: true,
            supports_eac3_atmos: false,
            supports_truehd: false,
            supports_dts: false,
            supports_aac: true,
            supports_opus: true,
            supports_flac: true,
            supports_mp3: true,
            supports_pcm: true,
        }
    }

    pub const fn webos_optical() -> Self {
        // IEC 60958 S/PDIF 1.5 Mbps ceiling precludes EAC3 passthrough.
        Self {
            output_kind: AudioOutputKind::Optical,
            max_channels: 6,
            earc_active: false,
            supports_ac3: true,
            supports_eac3: false,
            supports_eac3_atmos: false,
            supports_truehd: false,
            supports_dts: false,
            supports_aac: true,
            supports_opus: true,
            supports_flac: true,
            supports_mp3: true,
            supports_pcm: true,
        }
    }

    pub const fn webos_arc() -> Self {
        Self {
            output_kind: AudioOutputKind::ExternalArc,
            max_channels: 6,
            earc_active: false,
            supports_ac3: true,
            supports_eac3: true,
            supports_eac3_atmos: false,
            supports_truehd: false,
            supports_dts: false,
            supports_aac: true,
            supports_opus: true,
            supports_flac: true,
            supports_mp3: true,
            supports_pcm: true,
        }
    }

    pub const fn webos_earc_passthrough() -> Self {
        // webOS internal apps cannot bitstream TrueHD/DTS; server remuxes to EAC3.
        Self {
            output_kind: AudioOutputKind::ExternalEarc,
            max_channels: 8,
            earc_active: true,
            supports_ac3: true,
            supports_eac3: true,
            supports_eac3_atmos: true,
            supports_truehd: false,
            supports_dts: false,
            supports_aac: true,
            supports_opus: true,
            supports_flac: true,
            supports_mp3: true,
            supports_pcm: true,
        }
    }

    pub const fn desktop_default() -> Self {
        Self {
            output_kind: AudioOutputKind::SystemDefault,
            max_channels: 8,
            earc_active: false,
            supports_ac3: true,
            supports_eac3: true,
            supports_eac3_atmos: true,
            supports_truehd: true,
            supports_dts: true,
            supports_aac: true,
            supports_opus: true,
            supports_flac: true,
            supports_mp3: true,
            supports_pcm: true,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HdrCapabilities {
    pub hdr10: bool,
    pub hdr10_plus: bool,
    pub hlg: bool,
    pub dolby_vision_with_fallback: bool,
    pub dolby_vision_profile5: bool,
}

impl Default for HdrCapabilities {
    fn default() -> Self {
        Self {
            hdr10: true,
            hdr10_plus: false,
            hlg: true,
            dolby_vision_with_fallback: true,
            dolby_vision_profile5: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CodecCapabilities {
    #[serde(deserialize_with = "null_to_default")]
    pub profile_name: String,
    pub max_width: u32,
    pub max_height: u32,
    pub default_max_bitrate_bps: u64,
    pub supports_h264: bool,
    pub h264_max_bit_depth: u8,
    pub h264_max_level: u8,
    pub h264_above_1080p_max_fps: Option<u32>,
    pub supports_hevc: bool,
    pub hevc_max_bit_depth: u8,
    pub hevc_max_level: u8,
    pub supports_vp9: bool,
    pub vp9_max_bitrate_bps: Option<u64>,
    pub supports_av1: bool,
    pub av1_max_bit_depth: u8,
    pub av1_max_bitrate_bps: Option<u64>,
    pub supports_mpeg2video: bool,
    pub supports_native_complex_subtitles: bool,
    #[serde(deserialize_with = "null_to_default")]
    pub hdr: HdrCapabilities,
    #[serde(deserialize_with = "null_to_default")]
    pub direct_play_containers: Vec<String>,
}

impl Default for CodecCapabilities {
    fn default() -> Self {
        Self::desktop_mpv()
    }
}

impl CodecCapabilities {
    pub fn webos_tv() -> Self {
        // webOS hardware VDEC rejects 10-bit H.264 (Hi10P) and caps >1080p H.264 at 30 fps.
        Self {
            profile_name: "Beroe webOS TV".to_string(),
            max_width: 3840,
            max_height: 2160,
            default_max_bitrate_bps: DEFAULT_TV_MAX_BITRATE_BPS,
            supports_h264: true,
            h264_max_bit_depth: 8,
            h264_max_level: 51,
            h264_above_1080p_max_fps: Some(30),
            supports_hevc: true,
            hevc_max_bit_depth: 10,
            hevc_max_level: 153,
            supports_vp9: true,
            vp9_max_bitrate_bps: Some(50_000_000),
            supports_av1: true,
            av1_max_bit_depth: 10,
            av1_max_bitrate_bps: Some(50_000_000),
            supports_mpeg2video: true,
            supports_native_complex_subtitles: false,
            hdr: HdrCapabilities {
                hdr10: true,
                hdr10_plus: false,
                hlg: true,
                dolby_vision_with_fallback: true,
                dolby_vision_profile5: false,
            },
            direct_play_containers: vec![
                "mkv".to_string(),
                "webm".to_string(),
                "mp4".to_string(),
                "m4v".to_string(),
                "mov".to_string(),
                "ts".to_string(),
                "mpegts".to_string(),
            ],
        }
    }

    pub fn desktop_mpv() -> Self {
        // mpv ra_gl into an 8-bit SDR FBO does not apply libplacebo IPTPQc2 reshaping for DV Profile 5.
        Self {
            profile_name: "Beroe Desktop (libmpv)".to_string(),
            max_width: 7680,
            max_height: 4320,
            default_max_bitrate_bps: DEFAULT_DESKTOP_MAX_BITRATE_BPS,
            supports_h264: true,
            h264_max_bit_depth: 10,
            h264_max_level: 62,
            h264_above_1080p_max_fps: None,
            supports_hevc: true,
            hevc_max_bit_depth: 12,
            hevc_max_level: 186,
            supports_vp9: true,
            vp9_max_bitrate_bps: None,
            supports_av1: true,
            av1_max_bit_depth: 12,
            av1_max_bitrate_bps: None,
            supports_mpeg2video: true,
            supports_native_complex_subtitles: true,
            hdr: HdrCapabilities {
                hdr10: true,
                hdr10_plus: true,
                hlg: true,
                dolby_vision_with_fallback: true,
                dolby_vision_profile5: false,
            },
            direct_play_containers: vec![
                "mkv".to_string(),
                "webm".to_string(),
                "mp4".to_string(),
                "m4v".to_string(),
                "mov".to_string(),
                "ts".to_string(),
                "mpegts".to_string(),
                "avi".to_string(),
            ],
        }
    }

    pub fn without_av1(&self) -> Self {
        let mut copy = self.clone();
        copy.supports_av1 = false;
        copy
    }
}
