use beroe_models::PlaybackPlan;
use serde::{Deserialize, Serialize};

use crate::error::{BackendError, BackendResult};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum RenderMode {
    // webOS wl_webos_foreign hardware plane below UI; clear video rect with RGBA(0, 0, 0, 0).
    HardwareOverlayPunchThrough,
    OpenGlFramebuffer,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct VideoRect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GlFboTarget {
    pub fbo_id: u32,
    pub width: i32,
    pub height: i32,
    // 0 lets libmpv pick a valid format on GLES 2.0 (where GL_RGBA8 0x8058 is invalid).
    pub internal_format: u32,
    pub flip_y: bool,
}

impl Default for GlFboTarget {
    fn default() -> Self {
        Self {
            fbo_id: 0,
            width: 1280,
            height: 720,
            internal_format: 0,
            flip_y: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PlayerEvent {
    Loaded { duration_ms: Option<u64> },
    Playing,
    Paused,
    BufferingStarted,
    BufferingProgress { percent: u8 },
    BufferingEnded,
    PositionUpdated { position_ms: u64 },
    SeekCompleted { position_ms: u64 },
    EndOfStream,
    FrameReady,
    DecodeError { message: String, recoverable: bool },
    Error { message: String },
}

/// Implementations wrap thread-bound GL/Wayland handles (`!Send`) and must run on the render thread.
pub trait VideoPlayerBackend {
    fn render_mode(&self) -> RenderMode;
    fn load(&mut self, plan: &PlaybackPlan) -> BackendResult<()>;
    fn play(&mut self) -> BackendResult<()>;
    fn pause(&mut self) -> BackendResult<()>;
    fn seek_ms(&mut self, position_ms: u64) -> BackendResult<()>;
    fn position_ms(&self) -> u64;
    fn duration_ms(&self) -> Option<u64>;
    fn is_paused(&self) -> bool;
    fn set_volume(&mut self, volume_percent: u8) -> BackendResult<()>;

    fn set_muted(&mut self, _muted: bool) -> BackendResult<()> {
        Err(BackendError::Unsupported {
            feature: "set_muted",
        })
    }

    fn is_muted(&self) -> bool {
        false
    }

    fn is_seekable(&self) -> bool {
        true
    }

    fn stop(&mut self) -> BackendResult<()>;
    fn poll_event(&mut self) -> Option<PlayerEvent>;

    fn render_gl_frame(&mut self, _target: GlFboTarget) -> BackendResult<bool> {
        Ok(false)
    }

    fn report_gl_swap(&mut self) {}

    fn set_display_rect(&mut self, _rect: VideoRect) -> BackendResult<()> {
        Ok(())
    }

    fn select_audio_track(&mut self, _stream_index: u32) -> BackendResult<()> {
        Err(BackendError::Unsupported {
            feature: "select_audio_track",
        })
    }

    fn select_subtitle_track(&mut self, _stream_index: Option<u32>) -> BackendResult<()> {
        Err(BackendError::Unsupported {
            feature: "select_subtitle_track",
        })
    }

    fn set_playback_rate(&mut self, _rate: f32) -> BackendResult<()> {
        Err(BackendError::Unsupported {
            feature: "set_playback_rate",
        })
    }

    fn exported_window_id(&self) -> Option<&str> {
        None
    }
}

#[derive(Clone, Debug)]
pub struct NullVideoPlayerBackend {
    render_mode: RenderMode,
    loaded_url: Option<String>,
    position_ms: u64,
    duration_ms: Option<u64>,
    paused: bool,
    muted: bool,
    volume_percent: u8,
    events: std::collections::VecDeque<PlayerEvent>,
}

impl Default for NullVideoPlayerBackend {
    fn default() -> Self {
        Self::new(RenderMode::OpenGlFramebuffer)
    }
}

impl NullVideoPlayerBackend {
    pub fn new(render_mode: RenderMode) -> Self {
        Self {
            render_mode,
            loaded_url: None,
            position_ms: 0,
            duration_ms: None,
            paused: true,
            muted: false,
            volume_percent: 100,
            events: std::collections::VecDeque::new(),
        }
    }

    pub fn loaded_url(&self) -> Option<&str> {
        self.loaded_url.as_deref()
    }

    pub const fn volume_percent(&self) -> u8 {
        self.volume_percent
    }
}

impl VideoPlayerBackend for NullVideoPlayerBackend {
    fn render_mode(&self) -> RenderMode {
        self.render_mode
    }

    fn load(&mut self, plan: &PlaybackPlan) -> BackendResult<()> {
        self.events.clear();
        self.loaded_url = Some(plan.stream_url.clone());
        self.position_ms = plan.start_position_ms;
        self.duration_ms = plan.duration_ms;
        self.paused = false;
        self.events.push_back(PlayerEvent::Loaded {
            duration_ms: plan.duration_ms,
        });
        self.events.push_back(PlayerEvent::Playing);
        Ok(())
    }

    fn play(&mut self) -> BackendResult<()> {
        self.paused = false;
        self.events.push_back(PlayerEvent::Playing);
        Ok(())
    }

    fn pause(&mut self) -> BackendResult<()> {
        self.paused = true;
        self.events.push_back(PlayerEvent::Paused);
        Ok(())
    }

    fn seek_ms(&mut self, position_ms: u64) -> BackendResult<()> {
        self.position_ms = position_ms;
        self.events
            .push_back(PlayerEvent::SeekCompleted { position_ms });
        Ok(())
    }

    fn position_ms(&self) -> u64 {
        self.position_ms
    }

    fn duration_ms(&self) -> Option<u64> {
        self.duration_ms
    }

    fn is_paused(&self) -> bool {
        self.paused
    }

    fn set_volume(&mut self, volume_percent: u8) -> BackendResult<()> {
        self.volume_percent = volume_percent.min(100);
        Ok(())
    }

    fn set_muted(&mut self, muted: bool) -> BackendResult<()> {
        self.muted = muted;
        Ok(())
    }

    fn is_muted(&self) -> bool {
        self.muted
    }

    fn is_seekable(&self) -> bool {
        self.loaded_url.is_some()
    }

    fn stop(&mut self) -> BackendResult<()> {
        self.events.clear();
        self.loaded_url = None;
        self.position_ms = 0;
        self.duration_ms = None;
        self.paused = true;
        Ok(())
    }

    fn poll_event(&mut self) -> Option<PlayerEvent> {
        self.events.pop_front()
    }
}
