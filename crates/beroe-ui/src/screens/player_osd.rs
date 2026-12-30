use beroe_backend::{
    InputEvent, KeyCode, PlayerEvent, PointerButton, PointerIdleTracker, RenderMode, VideoRect,
};
use beroe_models::{
    AppAction, CoreEvent, MediaSegment, PlayMethod, PlaybackPlan, SegmentSkipAction, SubtitleCue,
    SubtitleDelivery, SubtitleTrackData, UserSettings,
};

use crate::render::FrameConfig;
use crate::theme::TypographyScale;

use super::header::current_24h_clock_hm;
use super::keyboard::{
    ease_out_cubic, paint_checkmark_glyph, step_focus_progress, FontWeight, QuadStyle,
    ScreenCanvas, TextAlign, TextStyle, TvColors, UiColor, UiRect, LOGICAL_HEIGHT, LOGICAL_WIDTH,
};

pub const OSD_IDLE_TIMEOUT_SEC: f32 = 4.0;
pub const OSD_TOP_BAR_HEIGHT: f32 = 135.0;
pub const OSD_BOTTOM_BAR_HEIGHT: f32 = 236.0;
pub const OSD_SIDE_PADDING: f32 = 64.0;

const MODAL_VISIBLE_ROWS: usize = 7;
const SCRUB_STEP_MS: i64 = 10_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlayerNavSignal {
    NavigateBack,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlayerInputResult {
    pub actions: Vec<AppAction>,
    pub signal: Option<PlayerNavSignal>,
}

#[repr(usize)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransportButton {
    Rewind = 0,
    PlayPause = 1,
    FastForward = 2,
    Chapters = 3,
    AudioTrack = 4,
    SubtitleTrack = 5,
    PlaybackInfo = 6,
}

impl TransportButton {
    const ALL: [Self; 7] = [
        Self::Rewind,
        Self::PlayPause,
        Self::FastForward,
        Self::Chapters,
        Self::AudioTrack,
        Self::SubtitleTrack,
        Self::PlaybackInfo,
    ];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OsdFocusTarget {
    TopBack,
    SkipPill,
    Seekbar,
    Transport(TransportButton),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OsdModal {
    #[default]
    None,
    AudioPicker,
    SubtitlePicker,
    ChapterPicker,
}

pub fn format_hms(ms: u64) -> String {
    let s = ms / 1_000;
    format!("{:02}:{:02}:{:02}", s / 3_600, (s % 3_600) / 60, s % 60)
}

#[derive(Clone, Debug)]
pub struct PlayerOsd {
    plan: Option<PlaybackPlan>,
    external_subtitles: Option<SubtitleTrackData>,
    settings: UserSettings,
    position_ms: u64,
    duration_ms: Option<u64>,
    buffered_ratio: f32,
    is_paused: bool,
    is_buffering: bool,
    is_favorite: bool,
    osd_visible: bool,
    osd_alpha: f32,
    idle_sec: f32,
    focus: OsdFocusTarget,
    scrub_preview_ms: Option<u64>,
    active_modal: OsdModal,
    modal_index: usize,
    modal_scroll_row: usize,
    modal_anim: f32,
    show_nerd_stats: bool,
    skip_pill_alpha: f32,
    skip_pill_focus_anim: f32,
    last_skipped_segment_id: Option<String>,
    clock_hm: (u8, u8),
    clock_override: Option<(u8, u8)>,
    clock_refresh_sec: f32,
    pointer: PointerIdleTracker,
}

impl Default for PlayerOsd {
    fn default() -> Self {
        Self::new()
    }
}

impl PlayerOsd {
    pub fn new() -> Self {
        Self {
            plan: None,
            external_subtitles: None,
            settings: UserSettings::default_tv(),
            position_ms: 0,
            duration_ms: None,
            buffered_ratio: 0.0,
            is_paused: false,
            is_buffering: true,
            is_favorite: false,
            osd_visible: true,
            osd_alpha: 1.0,
            idle_sec: 0.0,
            focus: OsdFocusTarget::Transport(TransportButton::PlayPause),
            scrub_preview_ms: None,
            active_modal: OsdModal::None,
            modal_index: 0,
            modal_scroll_row: 0,
            modal_anim: 0.0,
            show_nerd_stats: false,
            skip_pill_alpha: 0.0,
            skip_pill_focus_anim: 0.0,
            last_skipped_segment_id: None,
            clock_hm: current_24h_clock_hm(),
            clock_override: None,
            clock_refresh_sec: 0.0,
            pointer: PointerIdleTracker::default(),
        }
    }

    pub fn from_plan(
        plan: PlaybackPlan,
        subs: Option<SubtitleTrackData>,
        settings: &UserSettings,
    ) -> Self {
        let mut osd = Self::new();
        osd.is_buffering = false;
        osd.apply_settings(settings);
        osd.set_plan(plan, subs);
        osd
    }

    pub fn set_plan(&mut self, plan: PlaybackPlan, external_subtitles: Option<SubtitleTrackData>) {
        self.position_ms = plan.start_position_ms;
        self.duration_ms = plan.duration_ms;
        self.plan = Some(plan);
        self.external_subtitles = external_subtitles;
        self.scrub_preview_ms = None;
        self.last_skipped_segment_id = None;
        self.wake_osd();
    }

    pub fn plan(&self) -> Option<&PlaybackPlan> {
        self.plan.as_ref()
    }

    pub fn apply_settings(&mut self, settings: &UserSettings) {
        self.settings = settings.clone();
    }

    pub fn set_external_subtitles(&mut self, track: Option<SubtitleTrackData>) {
        self.external_subtitles = track;
    }

    pub fn set_clock_override(&mut self, hm: Option<(u8, u8)>) {
        self.clock_override = hm;
    }

    pub const fn position_ms(&self) -> u64 {
        self.position_ms
    }

    pub const fn duration_ms(&self) -> Option<u64> {
        self.duration_ms
    }

    pub fn set_buffered_ratio(&mut self, ratio: f32) {
        self.buffered_ratio = ratio.clamp(0.0, 1.0);
    }

    pub const fn is_paused(&self) -> bool {
        self.is_paused
    }

    pub const fn is_buffering(&self) -> bool {
        self.is_buffering
    }

    pub fn set_buffering(&mut self, buffering: bool) {
        self.is_buffering = buffering;
    }

    pub const fn is_osd_visible(&self) -> bool {
        self.osd_visible
    }

    pub const fn osd_opacity(&self) -> f32 {
        self.osd_alpha
    }

    pub fn show_osd(&mut self) {
        self.wake_osd();
    }

    pub const fn active_modal(&self) -> OsdModal {
        self.active_modal
    }

    pub const fn is_nerd_stats_visible(&self) -> bool {
        self.show_nerd_stats
    }

    pub const fn focused_target(&self) -> OsdFocusTarget {
        self.focus
    }

    pub const fn is_scrolling(&self) -> bool {
        false
    }

    #[inline]
    pub fn is_animating(&self) -> bool {
        let osd_tgt = if self.osd_visible { 1.0 } else { 0.0 };
        let seg_tgt = if self.active_segment().is_some() {
            1.0
        } else {
            0.0
        };
        let modal_tgt = if self.active_modal != OsdModal::None {
            1.0
        } else {
            0.0
        };
        let pill_focus_tgt =
            if self.active_modal == OsdModal::None && self.focus == OsdFocusTarget::SkipPill {
                1.0
            } else {
                0.0
            };
        (self.osd_alpha - osd_tgt).abs() > 0.005
            || (self.skip_pill_alpha - seg_tgt).abs() > 0.005
            || (self.modal_anim - modal_tgt).abs() > 0.005
            || (self.skip_pill_focus_anim - pill_focus_tgt).abs() > 0.005
            || self.is_buffering
            || !self.is_paused
    }

    #[inline]
    pub fn has_visual_activity(&self) -> bool {
        self.is_animating()
    }

    pub fn set_position_ms(&mut self, position_ms: u64) {
        let clamped = self
            .duration_ms
            .filter(|d| *d > 0)
            .map_or(position_ms, |d| position_ms.min(d));
        if self.last_skipped_segment_id.as_ref().is_some_and(|id| {
            !self
                .plan
                .as_ref()
                .and_then(|p| p.segments.iter().find(|s| &s.id == id))
                .is_some_and(|s| s.contains_ms(clamped))
        }) {
            self.last_skipped_segment_id = None;
        }
        self.position_ms = clamped;
    }

    pub fn hide_osd(&mut self) {
        self.osd_visible = false;
        self.scrub_preview_ms = None;
        if matches!(
            self.focus,
            OsdFocusTarget::TopBack | OsdFocusTarget::Seekbar
        ) {
            self.focus = OsdFocusTarget::Transport(TransportButton::PlayPause);
        }
    }

    /// Configures frame clear/preserve flags for webOS hardware overlay punch-through vs FBO compositing.
    pub fn frame_config(
        &self,
        physical_width: u32,
        physical_height: u32,
        render_mode: RenderMode,
        video_rect: Option<VideoRect>,
    ) -> FrameConfig {
        FrameConfig {
            logical_width: LOGICAL_WIDTH,
            logical_height: LOGICAL_HEIGHT,
            physical_width,
            physical_height,
            render_mode,
            video_active: true,
            video_rect,
            preserve_fbo_video: render_mode == RenderMode::OpenGlFramebuffer,
        }
    }

    pub fn active_segment(&self) -> Option<&MediaSegment> {
        self.unskipped_segment()
            .filter(|(_, act)| *act == SegmentSkipAction::AskToSkip)
            .map(|(s, _)| s)
    }

    pub fn active_subtitle_cues(&self) -> Vec<&SubtitleCue> {
        if self.plan.as_ref().is_some_and(|p| {
            p.selected_subtitle_stream_index.is_none()
                || matches!(
                    p.subtitle_delivery,
                    SubtitleDelivery::None | SubtitleDelivery::ServerBurnIn { .. }
                )
        }) {
            return Vec::new();
        }
        self.external_subtitles.as_ref().map_or_else(Vec::new, |t| {
            t.active_cues_at(
                self.position_ms,
                self.settings.subtitle_appearance.offset_ms,
            )
        })
    }

    pub fn apply_event(&mut self, event: &CoreEvent) -> Vec<AppAction> {
        match event {
            CoreEvent::PlaybackPlanReady {
                plan,
                external_subtitles,
            } => {
                self.set_plan((**plan).clone(), external_subtitles.clone());
            }
            CoreEvent::ExternalSubtitlesLoaded { track } => {
                self.external_subtitles = Some(track.clone())
            }
            CoreEvent::ItemUserDataUpdated {
                item_id,
                favorite: Some(fav),
                ..
            } if self.plan.as_ref().is_some_and(|p| &p.item_id == item_id) => {
                self.is_favorite = *fav;
            }
            _ => {}
        }
        Vec::new()
    }

    pub fn apply_player_event(&mut self, event: &PlayerEvent) -> Vec<AppAction> {
        let mut actions = Vec::new();
        match event {
            PlayerEvent::Loaded { duration_ms } => {
                if duration_ms.is_some() {
                    self.duration_ms = *duration_ms;
                }
                self.is_buffering = false;
            }
            PlayerEvent::Playing => {
                self.is_paused = false;
                self.is_buffering = false;
            }
            PlayerEvent::Paused => self.is_paused = true,
            PlayerEvent::BufferingStarted => self.is_buffering = true,
            PlayerEvent::BufferingProgress { percent } => {
                self.buffered_ratio = (f32::from(*percent) / 100.0).clamp(0.0, 1.0);
            }
            PlayerEvent::BufferingEnded => self.is_buffering = false,
            PlayerEvent::PositionUpdated { position_ms }
            | PlayerEvent::SeekCompleted { position_ms } => {
                self.set_position_ms(*position_ms);
                if matches!(event, PlayerEvent::SeekCompleted { .. }) {
                    self.scrub_preview_ms = None;
                }
                if let Some(skip) = self.consume_segment(SegmentSkipAction::AutoSkip) {
                    actions.push(skip);
                }
            }
            PlayerEvent::EndOfStream => {
                self.is_buffering = true;
                actions.push(AppAction::PlaybackEnded);
            }
            PlayerEvent::DecodeError { message, .. } | PlayerEvent::Error { message } => {
                self.is_buffering = false;
                actions.push(AppAction::PlaybackFailed {
                    message: message.clone(),
                });
            }
            PlayerEvent::FrameReady => {}
        }
        actions
    }

    pub fn tick(&mut self, dt_sec: f32) -> Vec<AppAction> {
        let dt = dt_sec.max(0.0);
        let mut actions = Vec::new();
        let _ = self.pointer.tick(dt);
        self.clock_refresh_sec += dt;
        if self.clock_refresh_sec >= 5.0 {
            self.clock_refresh_sec = 0.0;
            self.clock_hm = current_24h_clock_hm();
        }
        if let Some(skip) = self.consume_segment(SegmentSkipAction::AutoSkip) {
            actions.push(skip);
        }
        if self.osd_visible
            && self.active_modal == OsdModal::None
            && self.scrub_preview_ms.is_none()
        {
            self.idle_sec += dt;
            if self.idle_sec >= OSD_IDLE_TIMEOUT_SEC {
                self.hide_osd();
            }
        }
        self.osd_alpha = step_focus_progress(self.osd_alpha, self.osd_visible, dt);
        self.modal_anim =
            step_focus_progress(self.modal_anim, self.active_modal != OsdModal::None, dt);
        let has_seg = self.active_segment().is_some();
        if !has_seg && self.focus == OsdFocusTarget::SkipPill {
            self.focus = OsdFocusTarget::Transport(TransportButton::PlayPause);
        }
        self.skip_pill_alpha = step_focus_progress(self.skip_pill_alpha, has_seg, dt);
        self.skip_pill_focus_anim = step_focus_progress(
            self.skip_pill_focus_anim,
            has_seg
                && self.active_modal == OsdModal::None
                && self.focus == OsdFocusTarget::SkipPill,
            dt,
        );
        actions
    }

    pub fn handle_input(&mut self, event: &InputEvent) -> PlayerInputResult {
        match event {
            InputEvent::KeyDown { key, .. } => {
                self.pointer.on_key_down(*key);
                self.handle_key_down(*key)
            }
            InputEvent::PointerMove { x, y, .. } => {
                if self.pointer.on_pointer_move(*x, *y) {
                    self.wake_osd();
                    if self.active_modal != OsdModal::None {
                        if let Some(row) = self.modal_row_at(*x, *y) {
                            self.modal_index = row;
                        }
                    } else if let Some(target) = self.hit_test_target(*x, *y) {
                        self.set_focus(target);
                    }
                }
                PlayerInputResult::default()
            }
            InputEvent::PointerDown {
                x,
                y,
                button: PointerButton::Primary,
            } => self.handle_pointer_click(*x, *y),
            InputEvent::PointerDown {
                button: PointerButton::Back,
                ..
            } => self.handle_key_down(KeyCode::Back),
            InputEvent::PointerWheel { delta_y, .. } => {
                let n = self.modal_entries().len();
                if self.active_modal != OsdModal::None && n > 0 {
                    if *delta_y < -0.1 {
                        self.modal_index = (self.modal_index + 1).min(n - 1);
                    } else if *delta_y > 0.1 {
                        self.modal_index = self.modal_index.saturating_sub(1);
                    }
                    self.sync_modal_scroll();
                } else {
                    self.wake_osd();
                }
                PlayerInputResult::default()
            }
            _ => PlayerInputResult::default(),
        }
    }

    fn handle_key_down(&mut self, key: KeyCode) -> PlayerInputResult {
        let mut out = PlayerInputResult::default();
        match key {
            KeyCode::Play => {
                self.is_paused = false;
                self.wake_osd();
                out.actions.push(AppAction::Play);
                return out;
            }
            KeyCode::Pause => {
                self.is_paused = true;
                self.wake_osd();
                out.actions.push(AppAction::Pause);
                return out;
            }
            KeyCode::PlayPause | KeyCode::Space if self.active_modal == OsdModal::None => {
                self.is_paused = !self.is_paused;
                self.wake_osd();
                out.actions.push(AppAction::TogglePlayPause);
                return out;
            }
            KeyCode::Stop => return self.stop_and_exit(),
            KeyCode::Rewind | KeyCode::FastForward => {
                self.wake_osd();
                out.actions
                    .push(self.seek_step_action(key == KeyCode::FastForward));
                return out;
            }
            KeyCode::Red | KeyCode::Subtitles => {
                self.open_modal(OsdModal::SubtitlePicker);
                return out;
            }
            KeyCode::Green => {
                self.open_modal(OsdModal::AudioPicker);
                return out;
            }
            KeyCode::Yellow => {
                if let Some(p) = &self.plan {
                    self.is_favorite = !self.is_favorite;
                    out.actions.push(AppAction::SetFavorite {
                        item_id: p.item_id.clone(),
                        favorite: self.is_favorite,
                    });
                }
                return out;
            }
            KeyCode::Info | KeyCode::Blue => {
                self.show_nerd_stats = !self.show_nerd_stats;
                return out;
            }
            KeyCode::NextTrack | KeyCode::PageUp | KeyCode::ChannelUp => {
                if let Some(skip) = self.consume_segment(SegmentSkipAction::AskToSkip) {
                    out.actions.push(skip);
                } else if let Some(ch) = self.chapter_jump_action(true) {
                    self.wake_osd();
                    out.actions.push(ch);
                }
                return out;
            }
            KeyCode::PreviousTrack | KeyCode::PageDown | KeyCode::ChannelDown => {
                if let Some(ch) = self.chapter_jump_action(false) {
                    self.wake_osd();
                    out.actions.push(ch);
                }
                return out;
            }
            _ => {}
        }
        if let Some((d, dur)) = key
            .digit_value()
            .filter(|_| self.active_modal == OsdModal::None)
            .zip(self.duration_ms.filter(|d| *d > 0))
        {
            let target_ms = (dur.saturating_mul(u64::from(d))) / 10;
            self.set_position_ms(target_ms);
            self.wake_osd();
            out.actions.push(AppAction::SeekToMs {
                position_ms: target_ms,
            });
            return out;
        }
        if self.active_modal != OsdModal::None {
            return self.handle_modal_key(key);
        }
        if !self.osd_visible {
            match key {
                KeyCode::Ok => {
                    if let Some(s) = self.consume_segment(SegmentSkipAction::AskToSkip) {
                        out.actions.push(s);
                    } else {
                        self.wake_osd();
                        self.set_focus(OsdFocusTarget::Transport(TransportButton::PlayPause));
                    }
                }
                KeyCode::Left | KeyCode::Right => {
                    self.wake_osd();
                    out.actions
                        .push(self.seek_step_action(key == KeyCode::Right));
                }
                KeyCode::Up | KeyCode::Down => {
                    self.wake_osd();
                    if self.active_segment().is_some() {
                        self.set_focus(OsdFocusTarget::SkipPill);
                    }
                }
                KeyCode::Menu => self.open_modal(OsdModal::SubtitlePicker),
                KeyCode::Back if self.show_nerd_stats => self.show_nerd_stats = false,
                KeyCode::Back => return self.stop_and_exit(),
                _ => {}
            }
            return out;
        }
        self.wake_osd();
        let has_seg = self.active_segment().is_some();
        match key {
            KeyCode::Back => {
                if self.scrub_preview_ms.is_some() {
                    self.scrub_preview_ms = None;
                } else if self.show_nerd_stats {
                    self.show_nerd_stats = false;
                } else {
                    self.hide_osd();
                }
            }
            KeyCode::Up => match self.focus {
                OsdFocusTarget::Transport(_) => self.set_focus(OsdFocusTarget::Seekbar),
                OsdFocusTarget::Seekbar => {
                    self.scrub_preview_ms = None;
                    self.set_focus(if has_seg {
                        OsdFocusTarget::SkipPill
                    } else {
                        OsdFocusTarget::TopBack
                    });
                }
                OsdFocusTarget::SkipPill | OsdFocusTarget::TopBack => {
                    self.set_focus(OsdFocusTarget::TopBack)
                }
            },
            KeyCode::Down => match self.focus {
                OsdFocusTarget::TopBack => {
                    self.set_focus(if has_seg {
                        OsdFocusTarget::SkipPill
                    } else {
                        OsdFocusTarget::Seekbar
                    });
                }
                OsdFocusTarget::SkipPill => self.set_focus(OsdFocusTarget::Seekbar),
                OsdFocusTarget::Seekbar => {
                    self.scrub_preview_ms = None;
                    self.set_focus(OsdFocusTarget::Transport(TransportButton::PlayPause));
                }
                OsdFocusTarget::Transport(_) => {}
            },
            KeyCode::Left => match self.focus {
                OsdFocusTarget::Seekbar => self.step_scrub(-SCRUB_STEP_MS),
                OsdFocusTarget::Transport(b) if (b as usize) > 0 => {
                    self.set_focus(OsdFocusTarget::Transport(
                        TransportButton::ALL[b as usize - 1],
                    ));
                }
                OsdFocusTarget::SkipPill => self.set_focus(OsdFocusTarget::TopBack),
                _ => {}
            },
            KeyCode::Right => match self.focus {
                OsdFocusTarget::Seekbar => self.step_scrub(SCRUB_STEP_MS),
                OsdFocusTarget::Transport(b) if (b as usize) + 1 < TransportButton::ALL.len() => {
                    self.set_focus(OsdFocusTarget::Transport(
                        TransportButton::ALL[b as usize + 1],
                    ));
                }
                OsdFocusTarget::TopBack if has_seg => self.set_focus(OsdFocusTarget::SkipPill),
                _ => {}
            },
            KeyCode::Ok => return self.activate_focused_target(),
            KeyCode::Menu => self.open_modal(OsdModal::SubtitlePicker),
            _ => {}
        }
        out
    }

    fn handle_modal_key(&mut self, key: KeyCode) -> PlayerInputResult {
        let mut out = PlayerInputResult::default();
        let n = self.modal_entries().len();
        match key {
            KeyCode::Back | KeyCode::Menu => {
                self.active_modal = OsdModal::None;
                self.wake_osd();
            }
            KeyCode::Up if n > 0 => {
                self.modal_index = self.modal_index.saturating_sub(1);
                self.sync_modal_scroll();
            }
            KeyCode::Down if n > 0 => {
                self.modal_index = (self.modal_index + 1).min(n - 1);
                self.sync_modal_scroll();
            }
            KeyCode::Ok => {
                if let Some(a) = self.confirm_modal_selection() {
                    out.actions.push(a);
                }
                self.active_modal = OsdModal::None;
                self.wake_osd();
            }
            _ => {}
        }
        out
    }

    fn activate_focused_target(&mut self) -> PlayerInputResult {
        let mut out = PlayerInputResult::default();
        match self.focus {
            OsdFocusTarget::TopBack => return self.stop_and_exit(),
            OsdFocusTarget::SkipPill => {
                if let Some(s) = self.consume_segment(SegmentSkipAction::AskToSkip) {
                    out.actions.push(s);
                }
            }
            OsdFocusTarget::Seekbar => {
                let t = self.scrub_preview_ms.take().unwrap_or(self.position_ms);
                self.set_position_ms(t);
                out.actions.push(AppAction::SeekToMs { position_ms: t });
            }
            OsdFocusTarget::Transport(TransportButton::Rewind) => {
                out.actions.push(self.seek_step_action(false))
            }
            OsdFocusTarget::Transport(TransportButton::PlayPause) => {
                self.is_paused = !self.is_paused;
                out.actions.push(AppAction::TogglePlayPause);
            }
            OsdFocusTarget::Transport(TransportButton::FastForward) => {
                out.actions.push(self.seek_step_action(true))
            }
            OsdFocusTarget::Transport(TransportButton::Chapters) => {
                self.open_modal(OsdModal::ChapterPicker)
            }
            OsdFocusTarget::Transport(TransportButton::AudioTrack) => {
                self.open_modal(OsdModal::AudioPicker)
            }
            OsdFocusTarget::Transport(TransportButton::SubtitleTrack) => {
                self.open_modal(OsdModal::SubtitlePicker)
            }
            OsdFocusTarget::Transport(TransportButton::PlaybackInfo) => {
                self.show_nerd_stats = !self.show_nerd_stats
            }
        }
        out
    }

    fn hit_test_target(&self, x: f32, y: f32) -> Option<OsdFocusTarget> {
        if self.active_segment().is_some() && self.skip_pill_rect().contains(x, y) {
            return Some(OsdFocusTarget::SkipPill);
        }
        if self.top_back_rect().contains(x, y) {
            return Some(OsdFocusTarget::TopBack);
        }
        if self.seekbar_track_rect().expand(0.0, 14.0).contains(x, y) {
            return Some(OsdFocusTarget::Seekbar);
        }
        TransportButton::ALL
            .into_iter()
            .find(|&b| self.transport_button_rect(b).contains(x, y))
            .map(OsdFocusTarget::Transport)
    }

    fn handle_pointer_click(&mut self, x: f32, y: f32) -> PlayerInputResult {
        let mut out = PlayerInputResult::default();
        if self.active_modal != OsdModal::None {
            if let Some(row) = self
                .modal_sheet_rect()
                .contains(x, y)
                .then(|| self.modal_row_at(x, y))
                .flatten()
            {
                self.modal_index = row;
                if let Some(a) = self.confirm_modal_selection() {
                    out.actions.push(a);
                }
            }
            self.active_modal = OsdModal::None;
            self.wake_osd();
            return out;
        }
        if self.active_segment().is_some() && self.skip_pill_rect().contains(x, y) {
            if let Some(s) = self.consume_segment(SegmentSkipAction::AskToSkip) {
                out.actions.push(s);
            }
            return out;
        }
        if !self.osd_visible {
            self.wake_osd();
            return out;
        }
        self.wake_osd();
        match self.hit_test_target(x, y) {
            Some(OsdFocusTarget::Seekbar) => {
                self.set_focus(OsdFocusTarget::Seekbar);
                if let Some(dur) = self.duration_ms.filter(|d| *d > 0) {
                    let track = self.seekbar_track_rect();
                    let target_ms = (dur as f64
                        * f64::from(((x - track.x) / track.w.max(1.0)).clamp(0.0, 1.0)))
                    .round() as u64;
                    self.scrub_preview_ms = None;
                    self.set_position_ms(target_ms);
                    out.actions.push(AppAction::SeekToMs {
                        position_ms: target_ms,
                    });
                }
                out
            }
            Some(target) => {
                self.set_focus(target);
                self.activate_focused_target()
            }
            None => {
                self.is_paused = !self.is_paused;
                out.actions.push(AppAction::TogglePlayPause);
                out
            }
        }
    }

    pub fn render(&self, canvas: &mut dyn ScreenCanvas) {
        self.render_subtitles(canvas);
        if self.osd_alpha > 0.005 {
            self.render_osd_bars(canvas, ease_out_cubic(self.osd_alpha));
        }
        if self.skip_pill_alpha > 0.005 {
            self.render_skip_pill(canvas, ease_out_cubic(self.skip_pill_alpha));
        }
        if self.show_nerd_stats {
            self.render_nerd_stats(canvas);
        }
        if self.active_modal != OsdModal::None {
            self.render_modal_picker(canvas);
        }
    }

    fn render_subtitles(&self, canvas: &mut dyn ScreenCanvas) {
        const MAX_SUBTITLE_LINES: usize = 4;

        let cues = self.active_subtitle_cues();
        if cues.is_empty() {
            return;
        }
        let app = &self.settings.subtitle_appearance;
        let size_px =
            (TypographyScale::TV_1080P.subtitle_osd_px * app.font_scale.clamp(0.5, 2.5)).round();
        let (line_h, max_w) = (
            (size_px * TypographyScale::TV_1080P.line_height_multiplier).ceil(),
            LOGICAL_WIDTH * 0.82,
        );
        let raw_lines: Vec<String> = cues
            .iter()
            .flat_map(|c| c.text.split('\n'))
            .map(strip_inline_subtitle_tags)
            .filter(|l| !l.is_empty())
            .collect();
        if raw_lines.is_empty() {
            return;
        }

        let mut wrapped_lines: Vec<String> = Vec::with_capacity(MAX_SUBTITLE_LINES);
        let mut widest = 0.0_f32;
        for line in &raw_lines {
            if wrapped_lines.len() >= MAX_SUBTITLE_LINES {
                break;
            }
            wrap_subtitle_line(
                canvas,
                line,
                size_px,
                max_w,
                MAX_SUBTITLE_LINES - wrapped_lines.len(),
                &mut wrapped_lines,
                &mut widest,
            );
        }
        let total_rows = wrapped_lines.len();
        if total_rows == 0 {
            return;
        }

        let bottom_margin = app
            .bottom_margin_px
            .max((OSD_BOTTOM_BAR_HEIGHT + 14.0) * ease_out_cubic(self.osd_alpha));
        let total_h = total_rows as f32 * line_h;
        let (cx, top_y) = (
            LOGICAL_WIDTH * 0.5,
            (LOGICAL_HEIGHT - bottom_margin - total_h).max(32.0),
        );
        if app.background_opacity > 0.01 {
            canvas.draw_quad(
                UiRect::new(
                    cx - widest * 0.5 - 18.0,
                    top_y - 8.0,
                    widest + 36.0,
                    total_h + 16.0,
                ),
                QuadStyle::solid(
                    UiColor::rgba(0, 0, 0, 255).with_alpha(app.background_opacity),
                    6.0,
                ),
            );
        }

        let [r, g, b, a] = app.text_color_rgba;
        let fg_a = f32::from(a) / 255.0;
        let base_style = TextStyle::new(size_px, UiColor::rgba(r, g, b, a), FontWeight::Medium)
            .with_align(TextAlign::Center)
            .with_max_width(max_w)
            .with_max_lines(MAX_SUBTITLE_LINES);

        if app.drop_shadow {
            let mut stroke = base_style;
            stroke.color = UiColor::rgba(0, 0, 0, 255).with_alpha(0.84 * fg_a);
            for (idx, line) in wrapped_lines.iter().enumerate() {
                let cursor_y = top_y + idx as f32 * line_h;
                for (ox, oy) in [(-1.6, 0.0), (1.6, 0.0), (0.0, -1.6), (0.0, 1.6)] {
                    canvas.draw_text((cx + ox, cursor_y + oy), line, stroke);
                }
            }
            stroke.color = UiColor::rgba(0, 0, 0, 255).with_alpha(0.92 * fg_a);
            for (idx, line) in wrapped_lines.iter().enumerate() {
                let cursor_y = top_y + idx as f32 * line_h;
                canvas.draw_text((cx + 2.2, cursor_y + 2.4), line, stroke);
            }
        }

        for (idx, line) in wrapped_lines.iter().enumerate() {
            let cursor_y = top_y + idx as f32 * line_h;
            canvas.draw_text((cx, cursor_y), line, base_style);
        }
    }

    fn render_osd_bars(&self, canvas: &mut dyn ScreenCanvas, alpha: f32) {
        let (peak, clear) = (
            UiColor::rgba(16, 16, 16, 191).scale_alpha(alpha),
            UiColor::rgba(16, 16, 16, 0),
        );
        // Pass 1: all SDF quads, gradients, progress track, and vector button icons.
        canvas.draw_gradient(
            UiRect::new(0.0, 0.0, LOGICAL_WIDTH, OSD_TOP_BAR_HEIGHT),
            peak,
            clear,
            true,
            0.0,
        );
        canvas.draw_gradient(
            UiRect::new(
                0.0,
                LOGICAL_HEIGHT - OSD_BOTTOM_BAR_HEIGHT,
                LOGICAL_WIDTH,
                OSD_BOTTOM_BAR_HEIGHT,
            ),
            clear,
            peak,
            true,
            0.0,
        );

        let (back_rect, back_focused) = (
            self.top_back_rect(),
            self.active_modal == OsdModal::None && self.focus == OsdFocusTarget::TopBack,
        );
        paint_icon_circle(canvas, back_rect, back_focused, false, alpha);
        paint_back_arrow(
            canvas,
            back_rect.center(),
            icon_fg(back_focused, false).scale_alpha(alpha),
        );

        let scrub_bubble = self.render_seekbar_quads(canvas, alpha);
        for btn in TransportButton::ALL {
            self.render_transport_button_quads(canvas, btn, alpha);
        }

        // Pass 2: all glyph-atlas text across top bar, seekbar, and transport buttons.
        canvas.draw_text(
            (back_rect.right() + 20.0, 44.0),
            &self.display_title(),
            TextStyle::new(
                26.0,
                TvColors::TEXT_PRIMARY.scale_alpha(alpha),
                FontWeight::Bold,
            )
            .with_max_width(LOGICAL_WIDTH - OSD_SIDE_PADDING * 2.0 - 220.0),
        );

        let (hh, mm) = self.clock_override.unwrap_or(self.clock_hm);
        canvas.draw_text(
            (LOGICAL_WIDTH - OSD_SIDE_PADDING, 46.0),
            &format!("{hh:02}:{mm:02}"),
            TextStyle::new(
                23.0,
                TvColors::TEXT_PRIMARY.scale_alpha(alpha),
                FontWeight::Medium,
            )
            .with_align(TextAlign::Right),
        );
        if let Some(ends_at) = self.ends_at_label() {
            canvas.draw_text(
                (LOGICAL_WIDTH - OSD_SIDE_PADDING, LOGICAL_HEIGHT - 176.0),
                &ends_at,
                TextStyle::new(
                    15.5,
                    TvColors::TEXT_SECONDARY.scale_alpha(alpha),
                    FontWeight::Regular,
                )
                .with_align(TextAlign::Right),
            );
        } else if self.is_buffering {
            canvas.draw_text(
                (LOGICAL_WIDTH - OSD_SIDE_PADDING, LOGICAL_HEIGHT - 176.0),
                "Buffering...",
                TextStyle::new(
                    15.5,
                    TvColors::ACCENT.scale_alpha(alpha),
                    FontWeight::Medium,
                )
                .with_align(TextAlign::Right),
            );
        }

        self.render_seekbar_text(canvas, alpha, scrub_bubble);
        for btn in TransportButton::ALL {
            self.render_transport_button_text(canvas, btn, alpha);
        }
    }

    fn render_seekbar_quads(
        &self,
        canvas: &mut dyn ScreenCanvas,
        alpha: f32,
    ) -> Option<(UiRect, String)> {
        let (shown_ms, dur_ms) = (
            self.scrub_preview_ms.unwrap_or(self.position_ms),
            self.duration_ms.unwrap_or(0),
        );
        let track = self.seekbar_track_rect();
        let seek_focused =
            self.active_modal == OsdModal::None && self.focus == OsdFocusTarget::Seekbar;
        let bar_h = if seek_focused { 8.0 } else { 6.0 };
        let bar_rect = UiRect::new(track.x, track.center().1 - bar_h * 0.5, track.w, bar_h);
        canvas.draw_quad(
            bar_rect,
            QuadStyle::solid(
                UiColor::rgba(255, 255, 255, 48).scale_alpha(alpha),
                bar_h * 0.5,
            ),
        );
        if self.buffered_ratio > 0.002 {
            canvas.draw_quad(
                UiRect::new(
                    bar_rect.x,
                    bar_rect.y,
                    (bar_rect.w * self.buffered_ratio.clamp(0.0, 1.0)).max(bar_h),
                    bar_h,
                ),
                QuadStyle::solid(
                    UiColor::rgba(255, 255, 255, 96).scale_alpha(alpha),
                    bar_h * 0.5,
                ),
            );
        }
        let ratio = if dur_ms > 0 {
            (shown_ms as f32 / dur_ms as f32).clamp(0.0, 1.0)
        } else {
            0.0
        };
        if ratio > 0.001 {
            canvas.draw_quad(
                UiRect::new(
                    bar_rect.x,
                    bar_rect.y,
                    (bar_rect.w * ratio).max(bar_h),
                    bar_h,
                ),
                QuadStyle::solid(TvColors::ACCENT.scale_alpha(alpha), bar_h * 0.5),
            );
        }
        if let Some(plan) = self.plan.as_ref().filter(|_| dur_ms > 0) {
            for ch in plan
                .chapters
                .iter()
                .filter(|c| c.start_ms() > 0 && c.start_ms() < dur_ms)
            {
                let col = if ch.start_ms() <= shown_ms {
                    TvColors::ACCENT
                } else {
                    UiColor::rgba(255, 255, 255, 77)
                };
                canvas.draw_quad(
                    UiRect::new(
                        bar_rect.x + bar_rect.w * (ch.start_ms() as f32 / dur_ms as f32) - 1.0,
                        bar_rect.center().1 - 6.0,
                        2.0,
                        12.0,
                    ),
                    QuadStyle::solid(col.scale_alpha(alpha), 1.0),
                );
            }
        }
        let (knob_x, knob_y) = (bar_rect.x + bar_rect.w * ratio, bar_rect.center().1);
        let mut out_bubble = None;
        if seek_focused {
            canvas.draw_quad(
                UiRect::new(knob_x - 16.0, knob_y - 16.0, 32.0, 32.0),
                QuadStyle::solid(TvColors::ICON_HALO.scale_alpha(alpha), 16.0),
            );
            let left_ts = format_hms(shown_ms);
            let label = self
                .chapter_name_at(shown_ms)
                .map_or_else(|| left_ts.clone(), |n| format!("{n}  ({left_ts})"));
            let bw = (canvas.measure_text(&label, 15.5, FontWeight::Bold) + 28.0).max(96.0);
            let bubble = UiRect::new(
                (knob_x - bw * 0.5).clamp(track.x, track.right() - bw),
                bar_rect.y - 44.0,
                bw,
                32.0,
            );
            canvas.draw_quad(
                bubble,
                QuadStyle::solid(TvColors::BG_BUBBLE.scale_alpha(alpha), 6.0)
                    .with_border(1.0, TvColors::DIVIDER.scale_alpha(alpha)),
            );
            out_bubble = Some((bubble, label));
        }
        let d = if seek_focused { 20.0 } else { 14.0 };
        canvas.draw_quad(
            UiRect::new(knob_x - d * 0.5, knob_y - d * 0.5, d, d),
            QuadStyle::solid(TvColors::ACCENT.scale_alpha(alpha), d * 0.5),
        );
        out_bubble
    }

    fn render_seekbar_text(
        &self,
        canvas: &mut dyn ScreenCanvas,
        alpha: f32,
        scrub_bubble: Option<(UiRect, String)>,
    ) {
        let (shown_ms, dur_ms) = (
            self.scrub_preview_ms.unwrap_or(self.position_ms),
            self.duration_ms.unwrap_or(0),
        );
        let track = self.seekbar_track_rect();
        canvas.draw_text(
            (OSD_SIDE_PADDING, track.y - 8.0),
            &format_hms(shown_ms),
            TextStyle::new(
                18.0,
                TvColors::TEXT_PRIMARY.scale_alpha(alpha),
                FontWeight::Medium,
            ),
        );
        canvas.draw_text(
            (LOGICAL_WIDTH - OSD_SIDE_PADDING, track.y - 8.0),
            &format_hms(dur_ms),
            TextStyle::new(
                18.0,
                TvColors::TEXT_SECONDARY.scale_alpha(alpha),
                FontWeight::Medium,
            )
            .with_align(TextAlign::Right),
        );
        if let Some((bubble, label)) = scrub_bubble {
            canvas.draw_text(
                (bubble.center().0, bubble.y + 6.0),
                &label,
                TextStyle::new(
                    15.5,
                    TvColors::TEXT_PRIMARY.scale_alpha(alpha),
                    FontWeight::Bold,
                )
                .with_align(TextAlign::Center)
                .with_max_width(bubble.w - 12.0),
            );
        }
    }

    fn render_transport_button_quads(
        &self,
        canvas: &mut dyn ScreenCanvas,
        btn: TransportButton,
        alpha: f32,
    ) {
        let rect = self.transport_button_rect(btn);
        let focused =
            self.active_modal == OsdModal::None && self.focus == OsdFocusTarget::Transport(btn);
        let toggled = matches!(btn, TransportButton::PlaybackInfo) && self.show_nerd_stats;
        paint_icon_circle(canvas, rect, focused, toggled, alpha);
        let (fg, (cx, cy)) = (icon_fg(focused, toggled).scale_alpha(alpha), rect.center());
        match btn {
            TransportButton::Rewind => paint_double_chevron(canvas, (cx, cy), false, fg),
            TransportButton::PlayPause if self.is_paused => {
                paint_play_triangle(canvas, (cx + 1.5, cy), fg)
            }
            TransportButton::PlayPause => paint_pause_bars(canvas, (cx, cy), fg),
            TransportButton::FastForward => paint_double_chevron(canvas, (cx, cy), true, fg),
            TransportButton::Chapters => {
                for dy in [-6.5_f32, 0.0, 6.5] {
                    canvas.draw_quad(
                        UiRect::new(cx - 11.0, cy + dy - 1.5, 3.4, 3.4),
                        QuadStyle::solid(fg, 1.7),
                    );
                    canvas.draw_quad(
                        UiRect::new(cx - 5.0, cy + dy - 1.3, 16.0, 2.6),
                        QuadStyle::solid(fg, 1.3),
                    );
                }
            }
            TransportButton::AudioTrack => {}
            TransportButton::SubtitleTrack => {
                canvas.draw_quad(
                    UiRect::new(cx - 15.0, cy - 11.0, 30.0, 22.0),
                    QuadStyle::solid(UiColor::TRANSPARENT, 4.0).with_border(2.0, fg),
                );
            }
            TransportButton::PlaybackInfo => {
                canvas.draw_quad(
                    UiRect::new(cx - 12.0, cy - 12.0, 24.0, 24.0),
                    QuadStyle::solid(UiColor::TRANSPARENT, 12.0).with_border(2.2, fg),
                );
            }
        }
    }

    fn render_transport_button_text(
        &self,
        canvas: &mut dyn ScreenCanvas,
        btn: TransportButton,
        alpha: f32,
    ) {
        let rect = self.transport_button_rect(btn);
        let focused =
            self.active_modal == OsdModal::None && self.focus == OsdFocusTarget::Transport(btn);
        let toggled = matches!(btn, TransportButton::PlaybackInfo) && self.show_nerd_stats;
        let (fg, (cx, cy)) = (icon_fg(focused, toggled).scale_alpha(alpha), rect.center());
        match btn {
            TransportButton::AudioTrack => {
                canvas.draw_text(
                    (cx, cy - 10.0),
                    "AUD",
                    TextStyle::new(14.5, fg, FontWeight::Bold).with_align(TextAlign::Center),
                );
            }
            TransportButton::SubtitleTrack => {
                canvas.draw_text(
                    (cx, cy - 9.0),
                    "CC",
                    TextStyle::new(13.0, fg, FontWeight::Bold).with_align(TextAlign::Center),
                );
            }
            TransportButton::PlaybackInfo => {
                canvas.draw_text(
                    (cx, cy - 10.0),
                    "i",
                    TextStyle::new(15.0, fg, FontWeight::Bold).with_align(TextAlign::Center),
                );
            }
            TransportButton::Rewind
            | TransportButton::PlayPause
            | TransportButton::FastForward
            | TransportButton::Chapters => {}
        }
    }

    fn render_skip_pill(&self, canvas: &mut dyn ScreenCanvas, pill_alpha: f32) {
        let (label, rect) = (
            self.active_segment()
                .map_or("Skip Intro", |s| s.kind.skip_button_label()),
            self.skip_pill_rect(),
        );
        let focused = self.active_modal == OsdModal::None && self.focus == OsdFocusTarget::SkipPill;
        let f_t = ease_out_cubic(self.skip_pill_focus_anim);
        let bg = UiColor::rgb(0x30, 0x30, 0x30)
            .lerp(TvColors::ACCENT, f_t)
            .scale_alpha(pill_alpha);
        let fg = UiColor::rgba(255, 255, 255, 222)
            .lerp(TvColors::ACCENT_CONTRAST, f_t)
            .scale_alpha(pill_alpha);
        let icon_col = TvColors::ACCENT
            .lerp(TvColors::ACCENT_CONTRAST, f_t)
            .scale_alpha(pill_alpha);
        let border = if focused {
            TvColors::TEXT_PRIMARY.with_alpha(0.35 * pill_alpha)
        } else {
            TvColors::ACCENT.scale_alpha(pill_alpha)
        };
        let draw_rect = rect.scaled_from_center(1.0 + 0.03 * f_t);
        canvas.draw_quad(
            draw_rect,
            QuadStyle::solid(bg, 4.0)
                .with_border(2.0, border)
                .with_shadow(
                    6.0 + 6.0 * f_t,
                    TvColors::ACCENT.with_alpha(0.32 * pill_alpha),
                ),
        );
        let (ix, iy) = (draw_rect.right() - 26.0, draw_rect.center().1);
        paint_double_chevron(canvas, (ix - 3.0, iy), true, icon_col);
        canvas.draw_quad(
            UiRect::new(ix + 5.0, iy - 7.0, 2.6, 14.0),
            QuadStyle::solid(icon_col, 1.2),
        );
        let sz = TypographyScale::TV_1080P.skip_pill_px;
        canvas.draw_text(
            (draw_rect.x + 20.0, draw_rect.center().1 - sz * 0.62),
            label,
            TextStyle::new(sz, fg, FontWeight::Bold),
        );
    }

    fn render_nerd_stats(&self, canvas: &mut dyn ScreenCanvas) {
        let panel = UiRect::new(OSD_SIDE_PADDING, 142.0, 560.0, 224.0);
        canvas.draw_quad(
            panel,
            QuadStyle::solid(UiColor::rgba(16, 16, 16, 222), 8.0)
                .with_border(1.5, TvColors::DIVIDER)
                .with_shadow(10.0, TvColors::CARD_SHADOW),
        );
        canvas.draw_quad(
            UiRect::new(panel.x, panel.y + 14.0, 4.0, panel.h - 28.0),
            QuadStyle::solid(TvColors::ACCENT, 2.0),
        );
        canvas.draw_text(
            (panel.x + 20.0, panel.y + 14.0),
            "Playback Info",
            TextStyle::new(19.0, TvColors::ACCENT, FontWeight::Bold),
        );
        for (i, (key, val)) in self.nerd_stats_rows().iter().enumerate() {
            let ry = panel.y + 50.0 + i as f32 * 32.0;
            canvas.draw_text(
                (panel.x + 20.0, ry),
                key,
                TextStyle::new(15.5, TvColors::TEXT_SECONDARY, FontWeight::Medium),
            );
            canvas.draw_text(
                (panel.x + 150.0, ry),
                val,
                TextStyle::new(15.5, TvColors::TEXT_PRIMARY, FontWeight::Regular)
                    .with_max_width(panel.w - 168.0),
            );
        }
    }

    fn render_modal_picker(&self, canvas: &mut dyn ScreenCanvas) {
        let fade = ease_out_cubic(self.modal_anim.max(0.18));
        canvas.draw_quad(
            UiRect::new(0.0, 0.0, LOGICAL_WIDTH, LOGICAL_HEIGHT),
            QuadStyle::solid(UiColor::rgba(16, 16, 16, 184).scale_alpha(fade), 0.0),
        );
        let sheet = self.modal_sheet_rect();
        canvas.draw_quad(
            sheet,
            QuadStyle::solid(TvColors::BG_PAPER, 10.0)
                .with_border(1.5, TvColors::DIVIDER)
                .with_shadow(18.0, TvColors::CARD_SHADOW),
        );
        canvas.draw_quad(
            UiRect::new(sheet.x, sheet.y + 66.0, sheet.w, 1.0),
            QuadStyle::solid(TvColors::DIVIDER, 0.0),
        );
        let heading = match self.active_modal {
            OsdModal::AudioPicker => "Audio Track",
            OsdModal::SubtitlePicker => "Subtitles",
            OsdModal::ChapterPicker => "Chapters",
            OsdModal::None => "",
        };
        let entries = self.modal_entries();
        if entries.is_empty() {
            canvas.draw_text(
                (sheet.x + 28.0, sheet.y + 22.0),
                heading,
                TextStyle::new(24.0, TvColors::TEXT_PRIMARY, FontWeight::Bold),
            );
            let empty_msg = match self.active_modal {
                OsdModal::ChapterPicker => "No chapters available",
                _ => "No tracks available",
            };
            canvas.draw_text(
                (sheet.center().0, sheet.y + 104.0),
                empty_msg,
                TextStyle::new(18.0, TvColors::TEXT_SECONDARY, FontWeight::Regular)
                    .with_align(TextAlign::Center),
            );
            return;
        }
        let end = (self.modal_scroll_row + MODAL_VISIBLE_ROWS).min(entries.len());
        for (vis_slot, idx) in (self.modal_scroll_row..end).enumerate() {
            let (_, is_sel) = entries[idx];
            let (is_foc, row) = (
                idx == self.modal_index,
                UiRect::new(
                    sheet.x + 16.0,
                    sheet.y + 78.0 + vis_slot as f32 * 56.0,
                    sheet.w - 32.0,
                    50.0,
                ),
            );
            if is_foc {
                canvas.draw_quad(row, QuadStyle::solid(TvColors::ACCENT, 6.0));
            } else if is_sel {
                canvas.draw_quad(row, QuadStyle::solid(TvColors::ACTION_HOVER, 6.0));
            }
            if is_sel {
                paint_checkmark_glyph(
                    canvas,
                    row.x + 24.0,
                    row.center().1,
                    14.0,
                    if is_foc {
                        TvColors::ACCENT_CONTRAST
                    } else {
                        TvColors::ACCENT
                    },
                );
            }
        }
        canvas.draw_text(
            (sheet.x + 28.0, sheet.y + 22.0),
            heading,
            TextStyle::new(24.0, TvColors::TEXT_PRIMARY, FontWeight::Bold),
        );
        for (vis_slot, idx) in (self.modal_scroll_row..end).enumerate() {
            let (ref label, is_sel) = entries[idx];
            let (is_foc, row) = (
                idx == self.modal_index,
                UiRect::new(
                    sheet.x + 16.0,
                    sheet.y + 78.0 + vis_slot as f32 * 56.0,
                    sheet.w - 32.0,
                    50.0,
                ),
            );
            let col = if is_foc {
                TvColors::ACCENT_CONTRAST
            } else {
                TvColors::TEXT_PRIMARY
            };
            canvas.draw_text(
                (row.x + 48.0, row.y + 13.0),
                label,
                TextStyle::new(
                    18.0,
                    col,
                    if is_foc || is_sel {
                        FontWeight::Bold
                    } else {
                        FontWeight::Regular
                    },
                )
                .with_max_width(row.w - 64.0),
            );
        }
    }

    fn wake_osd(&mut self) {
        self.osd_visible = true;
        self.idle_sec = 0.0;
    }

    fn set_focus(&mut self, next: OsdFocusTarget) {
        if self.focus != next {
            if self.focus == OsdFocusTarget::Seekbar {
                self.scrub_preview_ms = None;
            }
            self.focus = next;
        }
    }

    fn stop_and_exit(&self) -> PlayerInputResult {
        PlayerInputResult {
            actions: vec![AppAction::StopPlayback {
                position_ms: self.position_ms,
            }],
            signal: Some(PlayerNavSignal::NavigateBack),
        }
    }

    fn unskipped_segment(&self) -> Option<(&MediaSegment, SegmentSkipAction)> {
        let plan = self.plan.as_ref()?;
        if let Some((seg, act)) =
            plan.active_actionable_segment_at(self.position_ms, &self.settings.segment_actions)
        {
            if self.last_skipped_segment_id.as_deref() != Some(seg.id.as_str()) {
                return Some((seg, act));
            }
        }
        plan.segments
            .iter()
            .filter(|s| {
                s.contains_ms(self.position_ms)
                    && self.last_skipped_segment_id.as_deref() != Some(s.id.as_str())
            })
            .filter_map(|s| {
                let act = self.settings.segment_actions.action_for(&s.kind);
                (act != SegmentSkipAction::None).then_some((s, act))
            })
            .next()
    }

    fn consume_segment(&mut self, expected: SegmentSkipAction) -> Option<AppAction> {
        let (segment_id, target_ms) = self
            .unskipped_segment()
            .filter(|(_, act)| *act == expected)
            .map(|(s, _)| (s.id.clone(), s.end_ms))?;
        self.last_skipped_segment_id = Some(segment_id.clone());
        self.set_position_ms(target_ms);
        if self.focus == OsdFocusTarget::SkipPill {
            self.focus = OsdFocusTarget::Transport(TransportButton::PlayPause);
        }
        Some(AppAction::SkipSegment {
            segment_id,
            target_ms,
        })
    }

    fn seek_step_action(&mut self, forward: bool) -> AppAction {
        let delta_ms = if forward {
            i64::from(self.settings.skip_forward_seconds.max(1)) * 1_000
        } else {
            -(i64::from(self.settings.skip_back_seconds.max(1)) * 1_000)
        };
        self.set_position_ms(if delta_ms >= 0 {
            self.position_ms.saturating_add(delta_ms as u64)
        } else {
            self.position_ms.saturating_sub(delta_ms.unsigned_abs())
        });
        AppAction::SeekRelativeMs { delta_ms }
    }

    fn step_scrub(&mut self, delta_ms: i64) {
        let base = self.scrub_preview_ms.unwrap_or(self.position_ms);
        let raw = if delta_ms >= 0 {
            base.saturating_add(delta_ms as u64)
        } else {
            base.saturating_sub(delta_ms.unsigned_abs())
        };
        self.scrub_preview_ms = Some(
            self.duration_ms
                .filter(|d| *d > 0)
                .map_or(raw, |d| raw.min(d)),
        );
    }

    fn chapter_jump_action(&mut self, forward: bool) -> Option<AppAction> {
        let ch = &self.plan.as_ref()?.chapters;
        if ch.is_empty() {
            return None;
        }
        let position_ms = if forward {
            ch.iter()
                .map(|c| c.start_ms())
                .find(|&ms| ms > self.position_ms.saturating_add(1_000))?
        } else {
            ch.iter()
                .rev()
                .map(|c| c.start_ms())
                .find(|&ms| ms.saturating_add(3_000) < self.position_ms)
                .unwrap_or(0)
        };
        self.set_position_ms(position_ms);
        Some(AppAction::SeekToMs { position_ms })
    }

    fn chapter_name_at(&self, ms: u64) -> Option<&str> {
        self.plan
            .as_ref()?
            .chapters
            .iter()
            .rev()
            .find(|c| c.start_ms() <= ms && !c.name.is_empty())
            .map(|c| c.name.as_str())
    }

    fn open_modal(&mut self, modal: OsdModal) {
        self.active_modal = modal;
        self.modal_anim = 0.25;
        self.scrub_preview_ms = None;
        self.wake_osd();
        self.modal_index = self
            .modal_entries()
            .iter()
            .position(|(_, sel)| *sel)
            .unwrap_or(0);
        self.modal_scroll_row = 0;
        self.sync_modal_scroll();
    }

    fn sync_modal_scroll(&mut self) {
        if self.modal_index < self.modal_scroll_row {
            self.modal_scroll_row = self.modal_index;
        } else if self.modal_index >= self.modal_scroll_row + MODAL_VISIBLE_ROWS {
            self.modal_scroll_row = self.modal_index + 1 - MODAL_VISIBLE_ROWS;
        }
    }

    fn active_chapter_index(&self) -> Option<usize> {
        let chapters = &self.plan.as_ref()?.chapters;
        chapters
            .iter()
            .enumerate()
            .rev()
            .find(|(_, c)| c.start_ms() <= self.position_ms)
            .map(|(i, _)| i)
    }

    fn modal_entries(&self) -> Vec<(String, bool)> {
        match self.active_modal {
            OsdModal::None => Vec::new(),
            OsdModal::AudioPicker => self.plan.as_ref().map_or_else(Vec::new, |p| {
                p.audio_tracks
                    .iter()
                    .map(|s| (s.label(), p.selected_audio_stream_index == Some(s.index)))
                    .collect()
            }),
            OsdModal::SubtitlePicker => {
                let active = self
                    .plan
                    .as_ref()
                    .and_then(|p| p.selected_subtitle_stream_index);
                let mut rows = vec![("Off".to_string(), active.is_none())];
                if let Some(p) = &self.plan {
                    rows.extend(
                        p.subtitle_tracks
                            .iter()
                            .map(|s| (s.label(), active == Some(s.index))),
                    );
                }
                rows
            }
            OsdModal::ChapterPicker => {
                let active_idx = self.active_chapter_index();
                self.plan.as_ref().map_or_else(Vec::new, |p| {
                    p.chapters
                        .iter()
                        .enumerate()
                        .map(|(idx, ch)| {
                            let title = if ch.name.trim().is_empty() {
                                format!("Chapter {}", idx + 1)
                            } else {
                                ch.name.trim().to_string()
                            };
                            (
                                format!("{title}  ({})", format_hms(ch.start_ms())),
                                active_idx == Some(idx),
                            )
                        })
                        .collect()
                })
            }
        }
    }

    fn confirm_modal_selection(&mut self) -> Option<AppAction> {
        match self.active_modal {
            OsdModal::None => None,
            OsdModal::AudioPicker => {
                let plan = self.plan.as_mut()?;
                let i = plan.audio_tracks.get(self.modal_index)?.index;
                plan.selected_audio_stream_index = Some(i);
                Some(AppAction::SelectAudioTrack { stream_index: i })
            }
            OsdModal::SubtitlePicker if self.modal_index == 0 => {
                let plan = self.plan.as_mut()?;
                self.external_subtitles = None;
                plan.selected_subtitle_stream_index = None;
                plan.subtitle_delivery = SubtitleDelivery::None;
                Some(AppAction::SelectSubtitleTrack { stream_index: None })
            }
            OsdModal::SubtitlePicker => {
                let plan = self.plan.as_mut()?;
                let i = plan.subtitle_tracks.get(self.modal_index - 1)?.index;
                self.external_subtitles = None;
                plan.selected_subtitle_stream_index = Some(i);
                Some(AppAction::SelectSubtitleTrack {
                    stream_index: Some(i),
                })
            }
            OsdModal::ChapterPicker => {
                let position_ms = self
                    .plan
                    .as_ref()?
                    .chapters
                    .get(self.modal_index)?
                    .start_ms();
                self.set_position_ms(position_ms);
                Some(AppAction::SeekToMs { position_ms })
            }
        }
    }

    fn display_title(&self) -> String {
        let Some(p) = &self.plan else {
            return "Playing".to_string();
        };
        match (
            p.series_title.as_deref().filter(|s| !s.is_empty()),
            p.episode_code.as_deref().filter(|s| !s.is_empty()),
        ) {
            (Some(s), Some(c)) => format!("{s} - {c} - {}", p.item_title),
            (Some(s), None) => format!("{s} - {}", p.item_title),
            (None, Some(c)) => format!("{c} - {}", p.item_title),
            (None, None) => p.item_title.clone(),
        }
    }

    fn ends_at_label(&self) -> Option<String> {
        let dur = self.duration_ms.filter(|d| *d > self.position_ms)?;
        let (hh, mm) = self.clock_override.unwrap_or(self.clock_hm);
        let end = (u64::from(hh) * 60 + u64::from(mm) + (dur - self.position_ms) / 60_000) % 1_440;
        Some(format!("Ends at {:02}:{:02}", end / 60, end % 60))
    }

    fn nerd_stats_rows(&self) -> [(&'static str, String); 5] {
        let Some(p) = &self.plan else {
            return [
                ("Play Method", "Idle".into()),
                ("Video", "-".into()),
                ("Audio", "-".into()),
                ("Subtitles", "Off".into()),
                ("Bitrate", "-".into()),
            ];
        };
        let base_method = format!(
            "{} ({})",
            p.play_method.as_jellyfin_str(),
            p.transport.webos_transport_type()
        );
        let method = if p.play_method != PlayMethod::DirectPlay && !p.transcode_reasons.is_empty() {
            format!("{base_method} - {}", p.transcode_reasons.join(", "))
        } else {
            base_method
        };
        let res = match (p.width, p.height) {
            (Some(w), Some(h)) => format!("{w}x{h}"),
            _ => "Auto".to_string(),
        };
        let video = format!(
            "{}  |  {res}  |  {}",
            p.video_codec
                .as_deref()
                .unwrap_or("unknown")
                .to_ascii_uppercase(),
            p.video_range_type.as_deref().unwrap_or("SDR")
        );
        let ac = p
            .audio_codec
            .as_deref()
            .unwrap_or("none")
            .to_ascii_uppercase();
        let audio = p
            .selected_audio_stream_index
            .map_or_else(|| ac.clone(), |i| format!("{ac} (Stream #{i})"));
        let subs = match &p.subtitle_delivery {
            SubtitleDelivery::None => "Off".to_string(),
            SubtitleDelivery::ExternalText {
                stream_index,
                format,
                ..
            } => format!("External ({format}, #{stream_index})"),
            SubtitleDelivery::ServerBurnIn {
                stream_index,
                format,
            } => format!("Server Burn-In ({format}, #{stream_index})"),
            SubtitleDelivery::Embedded {
                stream_index,
                codec,
                ..
            } => format!("Embedded ({codec}, #{stream_index})"),
        };
        let bitrate = format!(
            "Cap {:.1} Mbps  |  Buffer {}%",
            p.max_bitrate_bps as f64 / 1_000_000.0,
            (self.buffered_ratio * 100.0).round() as u32
        );
        [
            ("Play Method", method),
            ("Video", video),
            ("Audio", audio),
            ("Subtitles", subs),
            ("Bitrate", bitrate),
        ]
    }

    fn top_back_rect(&self) -> UiRect {
        UiRect::new(OSD_SIDE_PADDING, 34.0, 52.0, 52.0)
    }

    fn seekbar_track_rect(&self) -> UiRect {
        let p = OSD_SIDE_PADDING + 112.0;
        UiRect::new(p, LOGICAL_HEIGHT - 142.0, LOGICAL_WIDTH - p * 2.0, 16.0)
    }

    fn transport_button_rect(&self, btn: TransportButton) -> UiRect {
        let y = LOGICAL_HEIGHT - 96.0;
        let x = match btn {
            TransportButton::Rewind => OSD_SIDE_PADDING,
            TransportButton::PlayPause => {
                return UiRect::new(OSD_SIDE_PADDING + 72.0, y, 64.0, 64.0)
            }
            TransportButton::FastForward => OSD_SIDE_PADDING + 152.0,
            TransportButton::Chapters => LOGICAL_WIDTH - OSD_SIDE_PADDING - 266.0,
            TransportButton::AudioTrack => LOGICAL_WIDTH - OSD_SIDE_PADDING - 196.0,
            TransportButton::SubtitleTrack => LOGICAL_WIDTH - OSD_SIDE_PADDING - 126.0,
            TransportButton::PlaybackInfo => LOGICAL_WIDTH - OSD_SIDE_PADDING - 56.0,
        };
        UiRect::new(x, y + 4.0, 56.0, 56.0)
    }

    fn skip_pill_rect(&self) -> UiRect {
        let (w, h, hy, vy) = (
            216.0,
            52.0,
            LOGICAL_HEIGHT - 196.0,
            LOGICAL_HEIGHT - OSD_BOTTOM_BAR_HEIGHT - 66.0,
        );
        UiRect::new(
            LOGICAL_WIDTH - 108.0 - w,
            hy + (vy - hy) * ease_out_cubic(self.osd_alpha),
            w,
            h,
        )
    }

    fn modal_sheet_rect(&self) -> UiRect {
        let h = 94.0 + self.modal_entries().len().clamp(1, MODAL_VISIBLE_ROWS) as f32 * 56.0;
        UiRect::new(
            (LOGICAL_WIDTH - 660.0) * 0.5,
            (LOGICAL_HEIGHT - h) * 0.5,
            660.0,
            h,
        )
    }

    fn modal_row_at(&self, x: f32, y: f32) -> Option<usize> {
        let (s, end) = (
            self.modal_sheet_rect(),
            (self.modal_scroll_row + MODAL_VISIBLE_ROWS).min(self.modal_entries().len()),
        );
        (self.modal_scroll_row..end)
            .enumerate()
            .find(|(slot, _)| {
                UiRect::new(
                    s.x + 16.0,
                    s.y + 78.0 + *slot as f32 * 56.0,
                    s.w - 32.0,
                    50.0,
                )
                .contains(x, y)
            })
            .map(|(_, i)| i)
    }
}

fn wrap_subtitle_line(
    canvas: &dyn ScreenCanvas,
    line: &str,
    size_px: f32,
    max_w: f32,
    max_rows: usize,
    out: &mut Vec<String>,
    widest: &mut f32,
) {
    if max_rows == 0 {
        return;
    }
    let full_w = canvas.measure_text(line, size_px, FontWeight::Medium);
    if full_w <= max_w || !line.contains(char::is_whitespace) {
        *widest = widest.max(full_w.min(max_w));
        out.push(line.to_string());
        return;
    }

    let mut cur = String::new();
    let mut cur_w = 0.0_f32;
    let mut words = line.split_whitespace().peekable();
    while let Some(word) = words.next() {
        let candidate = if cur.is_empty() {
            word.to_string()
        } else {
            format!("{cur} {word}")
        };
        let cand_w = canvas.measure_text(&candidate, size_px, FontWeight::Medium);
        if cand_w <= max_w || cur.is_empty() {
            cur = candidate;
            cur_w = cand_w;
        } else {
            *widest = widest.max(cur_w.min(max_w));
            out.push(cur);
            if out.len() + 1 >= max_rows && words.peek().is_some() {
                let mut rest = String::from(word);
                for rem in words {
                    rest.push(' ');
                    rest.push_str(rem);
                }
                let rw = canvas.measure_text(&rest, size_px, FontWeight::Medium);
                *widest = widest.max(rw.min(max_w));
                out.push(rest);
                return;
            }
            cur = word.to_string();
            cur_w = canvas.measure_text(&cur, size_px, FontWeight::Medium);
        }
    }
    if !cur.is_empty() && out.len() < max_rows {
        *widest = widest.max(cur_w.min(max_w));
        out.push(cur);
    }
}

fn strip_inline_subtitle_tags(raw: &str) -> String {
    let (mut out, mut ang, mut brc, mut chars) = (
        String::with_capacity(raw.len()),
        false,
        false,
        raw.trim().chars().peekable(),
    );
    while let Some(ch) = chars.next() {
        if ch == '<' {
            ang = true;
        } else if ang {
            ang = ch != '>';
        } else if ch == '{' && chars.peek() == Some(&'\\') {
            brc = true;
        } else if brc {
            brc = ch != '}';
        } else if ch != '\r' {
            out.push(ch);
        }
    }
    out
}

const fn icon_fg(focused: bool, toggled: bool) -> UiColor {
    if focused {
        TvColors::ACCENT_CONTRAST
    } else if toggled {
        TvColors::ACCENT
    } else {
        TvColors::TEXT_SECONDARY
    }
}

fn paint_icon_circle(
    canvas: &mut dyn ScreenCanvas,
    rect: UiRect,
    focused: bool,
    toggled: bool,
    alpha: f32,
) {
    let r = rect.h * 0.5;
    if focused {
        let halo = rect.expand(6.0, 6.0);
        canvas.draw_quad(
            halo,
            QuadStyle::solid(TvColors::ICON_HALO.scale_alpha(alpha), halo.h * 0.5),
        );
        canvas.draw_quad(
            rect,
            QuadStyle::solid(TvColors::ACCENT.scale_alpha(alpha), r),
        );
    } else if toggled {
        canvas.draw_quad(
            rect,
            QuadStyle::solid(TvColors::ICON_HALO.scale_alpha(alpha), r)
                .with_border(1.5, TvColors::ACCENT.scale_alpha(alpha)),
        );
    }
}

fn paint_back_arrow(canvas: &mut dyn ScreenCanvas, (cx, cy): (f32, f32), color: UiColor) {
    canvas.draw_quad(
        UiRect::new(cx - 8.0, cy - 1.5, 17.0, 3.0),
        QuadStyle::solid(color, 1.5),
    );
    for s in [0.0_f32, 2.2, 4.4, 6.6] {
        for dy in [-s, s] {
            canvas.draw_quad(
                UiRect::new(cx - 8.5 + s, cy - 1.5 + dy, 3.2, 3.2),
                QuadStyle::solid(color, 1.5),
            );
        }
    }
}

fn paint_play_triangle(canvas: &mut dyn ScreenCanvas, (cx, cy): (f32, f32), color: UiColor) {
    for col in 0..5 {
        let h = (18.0 - col as f32 * 3.6).max(3.2);
        canvas.draw_quad(
            UiRect::new(cx - 7.0 + col as f32 * 3.4, cy - h * 0.5, 3.6, h),
            QuadStyle::solid(color, 1.4),
        );
    }
}

fn paint_pause_bars(canvas: &mut dyn ScreenCanvas, (cx, cy): (f32, f32), color: UiColor) {
    for dx in [-7.0_f32, 2.0_f32] {
        canvas.draw_quad(
            UiRect::new(cx + dx, cy - 9.0, 5.0, 18.0),
            QuadStyle::solid(color, 1.8),
        );
    }
}

fn paint_double_chevron(
    canvas: &mut dyn ScreenCanvas,
    (cx0, cy): (f32, f32),
    right: bool,
    color: UiColor,
) {
    let dir = if right { 1.0 } else { -1.0 };
    for offset in [-4.5_f32, 4.5_f32] {
        for s in [0.0_f32, 1.9, 3.8, 5.7] {
            for dy in [-s, s] {
                canvas.draw_quad(
                    UiRect::new(
                        cx0 + offset + dir * (3.0 - s) - 1.4,
                        cy + dy - 1.4,
                        2.8,
                        2.8,
                    ),
                    QuadStyle::solid(color, 1.3),
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use beroe_models::{
        ChapterInfo, MediaSegmentType, MediaStream, MediaStreamType, MediaTransportProtocol,
        TICKS_PER_SECOND,
    };

    use super::super::keyboard::{DrawCommand, DrawCommandList};
    use super::*;

    fn key_down(key: KeyCode) -> InputEvent {
        InputEvent::KeyDown { key, repeat: false }
    }

    fn sample_plan() -> PlaybackPlan {
        PlaybackPlan {
            item_id: "ep-42".into(),
            item_title: "First Flight".into(),
            series_title: Some("Starlight".into()),
            episode_code: Some("S1:E4".into()),
            media_source_id: "ms-42".into(),
            play_session_id: "ps-99".into(),
            stream_url: "https://media.example.com/Videos/ep-42/stream.mkv".into(),
            play_method: PlayMethod::DirectPlay,
            transport: MediaTransportProtocol::HttpProgressive,
            video_codec: Some("hevc".into()),
            audio_codec: Some("eac3".into()),
            width: Some(3840),
            height: Some(2160),
            video_range_type: Some("HDR10".into()),
            max_bitrate_bps: 80_000_000,
            duration_ms: Some(1_440_000),
            selected_audio_stream_index: Some(1),
            selected_subtitle_stream_index: Some(2),
            subtitle_delivery: SubtitleDelivery::ExternalText {
                stream_index: 2,
                url: "https://media.example.com/2.srt".into(),
                format: "srt".into(),
            },
            audio_tracks: vec![
                MediaStream {
                    index: 1,
                    stream_type: MediaStreamType::Audio,
                    codec: "eac3".into(),
                    display_title: Some("Japanese - EAC3 5.1".into()),
                    ..Default::default()
                },
                MediaStream {
                    index: 4,
                    stream_type: MediaStreamType::Audio,
                    codec: "aac".into(),
                    display_title: Some("English - AAC Stereo".into()),
                    ..Default::default()
                },
            ],
            subtitle_tracks: vec![MediaStream {
                index: 2,
                stream_type: MediaStreamType::Subtitle,
                codec: "subrip".into(),
                display_title: Some("English - SRT".into()),
                ..Default::default()
            }],
            segments: vec![
                MediaSegment::from_ticks(
                    "seg-intro",
                    "ep-42",
                    MediaSegmentType::Intro,
                    15 * TICKS_PER_SECOND,
                    90 * TICKS_PER_SECOND,
                ),
                MediaSegment::from_ticks(
                    "seg-outro",
                    "ep-42",
                    MediaSegmentType::Outro,
                    1_320 * TICKS_PER_SECOND,
                    1_440 * TICKS_PER_SECOND,
                ),
            ],
            chapters: vec![
                ChapterInfo {
                    index: 0,
                    name: "Cold Open".into(),
                    start_position_ticks: 0,
                    image_tag: None,
                    blurhash: None,
                },
                ChapterInfo {
                    index: 1,
                    name: "Liftoff".into(),
                    start_position_ticks: 180 * TICKS_PER_SECOND,
                    image_tag: None,
                    blurhash: None,
                },
            ],
            ..Default::default()
        }
    }

    fn sample_subtitles() -> SubtitleTrackData {
        SubtitleTrackData {
            stream_index: 2,
            language: Some("eng".into()),
            format: "srt".into(),
            cues: vec![SubtitleCue {
                index: 0,
                start_ms: 20_000,
                end_ms: 35_000,
                text: "<i>All engines nominal.</i>\nPrepare for launch.".into(),
            }],
        }
    }

    #[test]
    fn punch_through_transparency_4s_auto_hide_and_always_on_subtitles() {
        let mut osd = PlayerOsd::from_plan(
            sample_plan(),
            Some(sample_subtitles()),
            &UserSettings::default_tv(),
        );
        osd.set_clock_override(Some((21, 35)));
        assert!(osd.is_osd_visible());
        assert_eq!(format_hms(3_723_000), "01:02:03");

        let _ = osd.tick(4.1);
        assert!(!osd.is_osd_visible());
        let _ = osd.tick(0.3);
        assert!(osd.osd_opacity() <= 0.001);

        osd.set_position_ms(5_000);
        let mut empty_canvas = DrawCommandList::new();
        osd.render(&mut empty_canvas);
        assert!(empty_canvas.commands().is_empty());

        osd.set_position_ms(25_000);
        let _ = osd.tick(0.25);
        let mut cue_canvas = DrawCommandList::new();
        osd.render(&mut cue_canvas);
        assert!(cue_canvas.commands().iter().any(
            |c| matches!(c, DrawCommand::Text { text, .. } if text == "All engines nominal.")
        ));
        assert!(cue_canvas
            .commands()
            .iter()
            .any(|c| matches!(c, DrawCommand::Text { text, .. } if text == "Skip Intro")));
        assert!(!cue_canvas
            .commands()
            .iter()
            .any(|c| matches!(c, DrawCommand::Quad { rect, .. } if rect.w >= LOGICAL_WIDTH && rect.h >= LOGICAL_HEIGHT)));

        let skip_res = osd.handle_input(&key_down(KeyCode::Ok));
        assert_eq!(
            skip_res.actions,
            vec![AppAction::SkipSegment {
                segment_id: "seg-intro".into(),
                target_ms: 90_000,
            }]
        );
    }

    #[test]
    fn live_track_pickers_seekbar_scrub_nerd_stats_and_skip_credits() {
        let mut osd = PlayerOsd::from_plan(
            sample_plan(),
            Some(sample_subtitles()),
            &UserSettings::default_tv(),
        );
        let _ = osd.handle_input(&key_down(KeyCode::Up));
        assert_eq!(osd.focused_target(), OsdFocusTarget::Seekbar);
        let _ = osd.handle_input(&key_down(KeyCode::Right));
        let scrub = osd.handle_input(&key_down(KeyCode::Ok));
        assert_eq!(
            scrub.actions,
            vec![AppAction::SeekToMs {
                position_ms: 10_000
            }]
        );

        let _ = osd.handle_input(&key_down(KeyCode::Green));
        let _ = osd.handle_input(&key_down(KeyCode::Down));
        let aud = osd.handle_input(&key_down(KeyCode::Ok));
        assert_eq!(
            aud.actions,
            vec![AppAction::SelectAudioTrack { stream_index: 4 }]
        );

        // Navigate PlayPause -> FastForward -> Chapters and jump to chapter 2.
        let _ = osd.handle_input(&key_down(KeyCode::Down));
        let _ = osd.handle_input(&key_down(KeyCode::Right));
        let _ = osd.handle_input(&key_down(KeyCode::Right));
        assert_eq!(
            osd.focused_target(),
            OsdFocusTarget::Transport(TransportButton::Chapters)
        );
        let _ = osd.handle_input(&key_down(KeyCode::Ok));
        assert_eq!(osd.active_modal(), OsdModal::ChapterPicker);
        let _ = osd.handle_input(&key_down(KeyCode::Down));
        let chap = osd.handle_input(&key_down(KeyCode::Ok));
        assert_eq!(
            chap.actions,
            vec![AppAction::SeekToMs {
                position_ms: 180_000
            }]
        );

        let _ = osd.handle_input(&key_down(KeyCode::Red));
        let _ = osd.handle_input(&key_down(KeyCode::Up));
        let sub = osd.handle_input(&key_down(KeyCode::Ok));
        assert_eq!(
            sub.actions,
            vec![AppAction::SelectSubtitleTrack { stream_index: None }]
        );
        assert!(osd.active_subtitle_cues().is_empty());

        let _ = osd.handle_input(&key_down(KeyCode::Info));
        osd.set_position_ms(1_350_000);
        let _ = osd.tick(0.25);
        let mut canvas = DrawCommandList::new();
        osd.render(&mut canvas);
        assert!(canvas
            .commands()
            .iter()
            .any(|c| matches!(c, DrawCommand::Text { text, .. } if text == "Skip Credits")));
        assert!(canvas
            .commands()
            .iter()
            .any(|c| matches!(c, DrawCommand::Text { text, .. } if text == "Playback Info")));
    }

    #[test]
    fn osd_renders_multiline_subtitles_and_skip_prompts() {
        let placeholder = PlayerOsd::new();
        assert!(placeholder.is_buffering());

        let mut osd = PlayerOsd::from_plan(
            sample_plan(),
            Some(sample_subtitles()),
            &UserSettings::default_tv(),
        );
        osd.set_position_ms(25_000);
        let _ = osd.tick(0.25);

        let mut canvas = DrawCommandList::new();
        osd.render(&mut canvas);
        assert!(canvas.commands().iter().any(|c| matches!(
            c,
            DrawCommand::Text { text, style, .. } if text == "All engines nominal." && style.max_lines >= 4
        )));

        let _ = osd.handle_input(&key_down(KeyCode::Up));
        let _ = osd.handle_input(&key_down(KeyCode::Up));
        assert_eq!(osd.focused_target(), OsdFocusTarget::SkipPill);
        let _ = osd.handle_input(&key_down(KeyCode::Left));
        assert_eq!(osd.focused_target(), OsdFocusTarget::TopBack);
        let _ = osd.handle_input(&key_down(KeyCode::Right));
        assert_eq!(osd.focused_target(), OsdFocusTarget::SkipPill);

        let _ = osd.handle_input(&key_down(KeyCode::Info));
        assert!(osd.is_nerd_stats_visible());
        let _ = osd.handle_input(&key_down(KeyCode::Back));
        assert!(!osd.is_nerd_stats_visible());
        assert!(osd.is_osd_visible());
        let _ = osd.handle_input(&key_down(KeyCode::Back));
        assert!(!osd.is_osd_visible());
        let _ = osd.handle_input(&key_down(KeyCode::Menu));
        assert_eq!(osd.active_modal(), OsdModal::SubtitlePicker);

        assert_eq!(
            osd.apply_player_event(&PlayerEvent::EndOfStream),
            vec![AppAction::PlaybackEnded]
        );
        assert_eq!(
            osd.apply_player_event(&PlayerEvent::DecodeError {
                message: "av1 profile unsupported".into(),
                recoverable: true,
            }),
            vec![AppAction::PlaybackFailed {
                message: "av1 profile unsupported".into(),
            }]
        );
    }
}
