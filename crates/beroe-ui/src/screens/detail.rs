use std::borrow::Cow;

use beroe_backend::{InputEvent, KeyCode, PointerButton};
use beroe_models::{
    AppAction, AuthSession, CardAspect, CoreEvent, ImageType, ItemDetailBundle, MediaItem,
    MediaItemKind, MediaStream, MediaStreamType, PersonCredit, PersonRoleKind, UserSettings,
};

use crate::theme::{CardMetrics, TypographyScale};

use super::header::{
    current_24h_clock_hm, HeaderEvent, HeaderTabId, HeaderTabItem, TopHeaderBar, HEADER_HEIGHT,
    HEADER_SIDE_PADDING,
};
use super::keyboard::{
    compute_safe_zone_scroll_x, ease_out_cubic, exp_smooth, paint_checkmark_glyph,
    paint_media_card_layer, paint_tv_button, step_focus_progress, FontWeight, MediaCardLayer,
    MediaCardSpec, QuadStyle, RequestedImageTracker, ScreenCanvas, TextAlign, TextStyle, TvColors,
    UiColor, UiRect, LOGICAL_HEIGHT, LOGICAL_WIDTH,
};

const HERO_TOP_Y: f32 = HEADER_HEIGHT + 18.0;
const HERO_POSTER_X: f32 = 96.0;
const HERO_POSTER_W: f32 = 336.0;
const HERO_POSTER_H: f32 = 504.0;
const HERO_RIGHT_X: f32 = 484.0;
const HERO_RIGHT_W: f32 = 1340.0;
const HERO_SECTION_H: f32 = 532.0;

const SECTION_GAP_Y: f32 = 48.0;
const SEASON_BAR_H: f32 = 104.0;
const EPISODE_ROW_H: f32 = 184.0;
const EPISODE_ROW_GAP: f32 = 14.0;
const EPISODE_THUMB_W: f32 = 288.0;
const EPISODE_THUMB_H: f32 = 162.0;

const SHELF_CARD_W: f32 = CardMetrics::TV_1080P.portrait_carousel_width_px;
const SHELF_CARD_H: f32 = 450.0;
const SHELF_GAP_X: f32 = 18.0;
const SHELF_SCALE_PAD_Y: f32 = CardMetrics::TV_1080P.row_scale_padding_px;
const SHELF_FOOTER_H: f32 = 58.0;
const SHELF_TOTAL_H: f32 = 42.0 + SHELF_SCALE_PAD_Y * 2.0 + SHELF_CARD_H + SHELF_FOOTER_H + 16.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DetailNavSignal {
    NavigateBack,
    JumpToHome { favorites_tab: bool },
    OpenSearch,
    OpenSettings,
    OpenUserMenu,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct DetailInputResult {
    pub actions: Vec<AppAction>,
    pub signal: Option<DetailNavSignal>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DetailActionKind {
    PlayOrResume,
    PlayFromBeginning,
    SelectAudio,
    SelectSubtitles,
    TogglePlayed,
    ToggleFavorite,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DetailFocusZone {
    Header,
    #[default]
    Actions,
    SeasonTabs,
    Episodes,
    Cast,
    Similar,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DetailFocusSnapshot {
    pub item_id: String,
    pub zone: DetailFocusZone,
    pub action_index: usize,
    pub selected_season: usize,
    pub focused_season_tab: usize,
    pub focused_episode: usize,
    pub cast_state: (usize, f32),
    pub similar_state: (usize, f32),
    pub scroll_y: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TrackModal {
    Audio {
        focused_row: usize,
        scroll_row: usize,
    },
    Subtitles {
        focused_row: usize,
        scroll_row: usize,
    },
}

fn sync_modal_window(
    focused_row: usize,
    scroll_row: usize,
    count: usize,
    vis: usize,
) -> (usize, usize) {
    if count == 0 || vis == 0 {
        return (0, 0);
    }
    let row = focused_row.min(count - 1);
    let max_scroll = count.saturating_sub(vis);
    let mut base = scroll_row.min(max_scroll);
    if row < base {
        base = row;
    } else if row >= base + vis {
        base = row + 1 - vis;
    }
    (row, base)
}

#[derive(Clone, Debug, Default)]
struct StripFocus {
    focused: usize,
    scroll_x: f32,
    target_x: f32,
    anim: Vec<f32>,
}

impl StripFocus {
    fn reset(&mut self, len: usize, initial: usize) {
        self.focused = initial.min(len.saturating_sub(1));
        self.scroll_x = 0.0;
        self.target_x = 0.0;
        self.anim = vec![0.0; len];
    }

    #[inline]
    fn is_scrolling(&self) -> bool {
        (self.scroll_x - self.target_x).abs() > 0.25
    }

    fn is_animating(&self, active: bool, len: usize) -> bool {
        if self.is_scrolling() {
            return true;
        }
        if len == 0 {
            return false;
        }
        let focus = self.focused.min(len - 1);
        if active && self.anim.get(focus).copied().unwrap_or(0.0) < 1.0 - 0.005 {
            return true;
        }
        self.anim.iter().take(len).enumerate().any(|(i, &v)| {
            let tgt = if active && i == focus { 1.0 } else { 0.0 };
            (v - tgt).abs() > 0.005
        })
    }

    fn tick(&mut self, active: bool, dt: f32) {
        self.scroll_x = exp_smooth(self.scroll_x, self.target_x, 18.0, dt);
        if self.focused >= self.anim.len() && !self.anim.is_empty() {
            self.focused = self.anim.len() - 1;
        }
        for (i, v) in self.anim.iter_mut().enumerate() {
            *v = step_focus_progress(*v, active && i == self.focused, dt);
        }
    }

    fn step_card_shelf(&mut self, dir: isize, len: usize) {
        if len == 0 {
            return;
        }
        self.focused = (self.focused as isize + dir).clamp(0, len as isize - 1) as usize;
        let left = HEADER_SIDE_PADDING + (self.focused as f32) * (SHELF_CARD_W + SHELF_GAP_X);
        let total = HEADER_SIDE_PADDING * 2.0
            + (len as f32) * SHELF_CARD_W
            + (len.saturating_sub(1) as f32) * SHELF_GAP_X;
        self.target_x = compute_safe_zone_scroll_x(
            self.target_x,
            left,
            SHELF_CARD_W,
            total,
            LOGICAL_WIDTH,
            self.focused == 0,
        );
    }
}

#[derive(Clone, Debug)]
pub struct DetailScreen {
    item_id: String,
    bundle: ItemDetailBundle,
    is_loading: bool,
    header: TopHeaderBar,
    zone: DetailFocusZone,
    actions: StripFocus,
    selected_audio_stream: Option<u32>,
    selected_subtitle_stream: Option<u32>,
    modal: Option<TrackModal>,
    selected_season: usize,
    seasons: StripFocus,
    episodes: StripFocus,
    cast: StripFocus,
    similar: StripFocus,
    scroll_y: f32,
    target_scroll_y: f32,
    enable_backdrops: bool,
    backdrop_fade: f32,
    requested_images: RequestedImageTracker,
}

impl Default for DetailScreen {
    fn default() -> Self {
        Self::new(String::new())
    }
}

impl DetailScreen {
    pub fn new(item_id: impl Into<String>) -> Self {
        let mut header = TopHeaderBar::new_library("Details");
        header.set_tabs(
            vec![
                HeaderTabItem::new(HeaderTabId::Home, "Home"),
                HeaderTabItem::new(HeaderTabId::Favorites, "Favorites"),
            ],
            HeaderTabId::Custom("detail".to_string()),
        );
        let actions = StripFocus {
            anim: vec![1.0, 0.0, 0.0, 0.0, 0.0, 0.0],
            ..Default::default()
        };
        Self {
            item_id: item_id.into(),
            bundle: ItemDetailBundle::default(),
            is_loading: true,
            header,
            zone: DetailFocusZone::Actions,
            actions,
            selected_audio_stream: None,
            selected_subtitle_stream: None,
            modal: None,
            selected_season: 0,
            seasons: StripFocus::default(),
            episodes: StripFocus::default(),
            cast: StripFocus::default(),
            similar: StripFocus::default(),
            scroll_y: 0.0,
            target_scroll_y: 0.0,
            enable_backdrops: true,
            backdrop_fade: 0.0,
            requested_images: RequestedImageTracker::with_capacity(256),
        }
    }

    pub fn from_bundle(bundle: ItemDetailBundle) -> Self {
        let mut s = Self::new(bundle.item.id.clone());
        s.load_bundle(bundle);
        s
    }

    pub fn open_item(&mut self, item_id: impl Into<String>) -> Vec<AppAction> {
        let id = item_id.into();
        *self = Self {
            header: self.header.clone(),
            enable_backdrops: self.enable_backdrops,
            ..Self::new(id.clone())
        };
        vec![AppAction::OpenItemDetail { item_id: id }]
    }

    pub fn item_id(&self) -> &str {
        &self.item_id
    }

    pub fn item(&self) -> Option<&MediaItem> {
        (!self.bundle.item.id.is_empty()).then_some(&self.bundle.item)
    }

    pub const fn focused_zone(&self) -> DetailFocusZone {
        self.zone
    }

    pub fn header(&self) -> &TopHeaderBar {
        &self.header
    }

    pub fn header_mut(&mut self) -> &mut TopHeaderBar {
        &mut self.header
    }

    pub const fn selected_audio_stream_index(&self) -> Option<u32> {
        self.selected_audio_stream
    }

    pub const fn selected_subtitle_stream_index(&self) -> Option<u32> {
        self.selected_subtitle_stream
    }

    pub fn set_session(&mut self, session: Option<&AuthSession>) {
        self.header.set_session(session);
    }

    pub fn apply_settings(&mut self, settings: &UserSettings) {
        self.enable_backdrops = settings.enable_backdrops;
    }

    pub fn clear_requested_images(&mut self) {
        self.requested_images.clear();
        self.header.clear_requested_images();
    }

    pub fn sync_resident_images<F: FnMut(&str) -> bool>(&mut self, mut keep: F) {
        self.requested_images.retain(&mut keep);
        self.header.sync_resident_images(keep);
    }

    #[inline]
    pub fn is_scrolling(&self) -> bool {
        (self.scroll_y - self.target_scroll_y).abs() > 0.25
            || self.seasons.is_scrolling()
            || self.episodes.is_scrolling()
            || self.cast.is_scrolling()
            || self.similar.is_scrolling()
    }

    pub fn is_animating(&self) -> bool {
        let ok = self.modal.is_none();
        let backdrop_fading = self.enable_backdrops
            && !self.bundle.item.id.is_empty()
            && self.bundle.item.best_backdrop_source().is_some()
            && self.backdrop_fade < 1.0;
        self.is_scrolling()
            || backdrop_fading
            || self
                .header
                .is_animating(ok && self.zone == DetailFocusZone::Header)
            || self.actions.is_animating(
                ok && self.zone == DetailFocusZone::Actions,
                self.action_buttons().len(),
            )
            || self.seasons.is_animating(
                ok && self.zone == DetailFocusZone::SeasonTabs,
                self.bundle.seasons.len(),
            )
            || self.episodes.is_animating(
                ok && self.zone == DetailFocusZone::Episodes,
                self.bundle.episodes.len(),
            )
            || self.cast.is_animating(
                ok && self.zone == DetailFocusZone::Cast,
                self.bundle.item.people.len(),
            )
            || self.similar.is_animating(
                ok && self.zone == DetailFocusZone::Similar,
                self.bundle.similar.len(),
            )
    }

    #[inline]
    pub fn has_visual_activity(&self) -> bool {
        self.is_animating()
    }

    pub fn capture_snapshot(&self) -> DetailFocusSnapshot {
        DetailFocusSnapshot {
            item_id: self.item_id.clone(),
            zone: self.zone,
            action_index: self.actions.focused,
            selected_season: self.selected_season,
            focused_season_tab: self.seasons.focused,
            focused_episode: self.episodes.focused,
            cast_state: (self.cast.focused, self.cast.target_x),
            similar_state: (self.similar.focused, self.similar.target_x),
            scroll_y: self.target_scroll_y,
        }
    }

    pub fn restore_snapshot(&mut self, snap: &DetailFocusSnapshot) {
        if snap.item_id != self.item_id {
            return;
        }
        self.zone = snap.zone;
        self.actions.focused = snap
            .action_index
            .min(self.action_buttons().len().saturating_sub(1));
        self.selected_season = snap
            .selected_season
            .min(self.bundle.seasons.len().saturating_sub(1));
        self.seasons.focused = snap
            .focused_season_tab
            .min(self.bundle.seasons.len().saturating_sub(1));
        self.episodes.focused = snap
            .focused_episode
            .min(self.bundle.episodes.len().saturating_sub(1));
        self.cast.focused = snap
            .cast_state
            .0
            .min(self.bundle.item.people.len().saturating_sub(1));
        self.cast.scroll_x = snap.cast_state.1;
        self.cast.target_x = snap.cast_state.1;
        self.similar.focused = snap
            .similar_state
            .0
            .min(self.bundle.similar.len().saturating_sub(1));
        self.similar.scroll_x = snap.similar_state.1;
        self.similar.target_x = snap.similar_state.1;
        self.scroll_y = snap.scroll_y;
        self.target_scroll_y = snap.scroll_y;
    }

    fn load_bundle(&mut self, bundle: ItemDetailBundle) {
        self.is_loading = false;
        self.item_id = bundle.item.id.clone();
        let title = bundle
            .item
            .series_name
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or(&bundle.item.name);
        if !title.is_empty() {
            self.header.set_title(title.to_string());
        }
        let init_sea = bundle
            .episodes
            .first()
            .and_then(|e| e.season_id.as_deref())
            .and_then(|sid| bundle.seasons.iter().position(|s| s.id == sid))
            .unwrap_or(0);
        self.bundle = bundle;
        self.selected_season = init_sea;
        self.seasons.reset(self.bundle.seasons.len(), init_sea);
        self.episodes.reset(self.bundle.episodes.len(), 0);
        self.cast.reset(self.bundle.item.people.len(), 0);
        self.similar.reset(self.bundle.similar.len(), 0);
        self.sync_default_tracks();
        self.actions.reset(self.action_buttons().len(), 0);
        if let Some(first) = self.actions.anim.first_mut() {
            *first = 1.0;
        }
    }

    fn sync_default_tracks(&mut self) {
        let (audio_idx, sub_idx) = {
            let t = self.playback_target_item();
            let src = t.media_sources.first();
            let audio = Self::streams_of_type(t, MediaStreamType::Audio);
            let subs = Self::streams_of_type(t, MediaStreamType::Subtitle);
            let a = src
                .and_then(|s| s.default_audio_stream_index)
                .or_else(|| audio.iter().find(|s| s.is_default).map(|s| s.index))
                .or_else(|| audio.first().map(|s| s.index));
            let s = src
                .and_then(|s| s.default_subtitle_stream_index)
                .or_else(|| subs.iter().find(|s| s.is_default).map(|s| s.index));
            (a, s)
        };
        self.selected_audio_stream = audio_idx;
        self.selected_subtitle_stream = sub_idx;
    }

    pub fn apply_event(&mut self, event: &CoreEvent) -> Vec<AppAction> {
        match event {
            CoreEvent::ItemDetailLoaded { detail }
                if self.item_id.is_empty() || detail.item.id == self.item_id =>
            {
                self.load_bundle((**detail).clone());
            }
            CoreEvent::SeasonsLoaded { series_id, seasons }
                if *series_id == self.bundle.item.id =>
            {
                self.bundle.seasons = seasons.clone();
                self.selected_season = self.selected_season.min(seasons.len().saturating_sub(1));
                self.seasons.reset(seasons.len(), self.selected_season);
            }
            CoreEvent::SeasonEpisodesLoaded {
                series_id,
                season_id,
                episodes,
            } if *series_id == self.bundle.item.id
                || self.bundle.item.series_id.as_deref() == Some(series_id.as_str()) =>
            {
                if self
                    .bundle
                    .seasons
                    .get(self.selected_season)
                    .map(|s| s.id == *season_id)
                    .unwrap_or(true)
                {
                    self.bundle.episodes = episodes.clone();
                    self.episodes.reset(episodes.len(), 0);
                    self.sync_default_tracks();
                    self.clamp_action_focus();
                    if self.zone == DetailFocusZone::Episodes && episodes.is_empty() {
                        self.zone = if self.bundle.seasons.is_empty() {
                            DetailFocusZone::Actions
                        } else {
                            DetailFocusZone::SeasonTabs
                        };
                    }
                }
            }
            CoreEvent::ItemUserDataUpdated {
                item_id,
                played,
                favorite,
            } => {
                patch_item(&mut self.bundle.item, item_id, *played, *favorite);
                if let Some(nu) = &mut self.bundle.next_up {
                    patch_item(nu, item_id, *played, *favorite);
                }
                for sea in &mut self.bundle.seasons {
                    patch_item(sea, item_id, *played, *favorite);
                }
                for ep in &mut self.bundle.episodes {
                    patch_item(ep, item_id, *played, *favorite);
                }
                for sim in &mut self.bundle.similar {
                    patch_item(sim, item_id, *played, *favorite);
                }
                if *item_id == self.bundle.item.id {
                    if let Some(p) = *played {
                        self.sync_container_played_state(p);
                    }
                } else if self
                    .bundle
                    .next_up
                    .as_ref()
                    .is_some_and(|nu| nu.id == *item_id)
                    && *played == Some(true)
                {
                    self.bundle.next_up = self
                        .bundle
                        .episodes
                        .iter()
                        .find(|ep| !ep.user_data.played)
                        .cloned();
                    self.sync_default_tracks();
                    self.clamp_action_focus();
                } else {
                    self.clamp_action_focus();
                }
            }
            CoreEvent::Error { .. } => {
                self.is_loading = false;
                if self.bundle.item.id.is_empty() {
                    self.zone = DetailFocusZone::Header;
                    self.header
                        .set_focused_slot(super::header::HeaderFocusSlot::BackButton);
                }
            }
            _ => {}
        }
        self.collect_visible_image_requests()
    }

    fn clamp_action_focus(&mut self) {
        let len = self.action_buttons().len();
        self.actions.focused = self.actions.focused.min(len.saturating_sub(1));
        self.actions.anim.resize(len, 0.0);
    }

    fn sync_container_played_state(&mut self, played: bool) {
        if !matches!(
            self.bundle.item.kind,
            MediaItemKind::Series | MediaItemKind::Season
        ) {
            self.clamp_action_focus();
            return;
        }
        for ep in &mut self.bundle.episodes {
            ep.user_data.played = played;
            if played {
                ep.user_data.playback_position_ticks = 0;
            }
        }
        if played {
            self.bundle.item.user_data.unplayed_item_count = Some(0);
            if self.bundle.item.kind == MediaItemKind::Series {
                self.bundle.next_up = None;
                for sea in &mut self.bundle.seasons {
                    sea.user_data.played = true;
                    sea.user_data.unplayed_item_count = Some(0);
                }
            }
        } else {
            if let Some(nu) = &mut self.bundle.next_up {
                nu.user_data.played = false;
                nu.user_data.playback_position_ticks = 0;
            } else if self.bundle.item.kind == MediaItemKind::Series {
                self.bundle.next_up = self.bundle.episodes.first().cloned();
            }
            if !self.bundle.episodes.is_empty() {
                self.bundle.item.user_data.unplayed_item_count =
                    Some(self.bundle.episodes.len() as u32);
            }
        }
        self.sync_default_tracks();
        self.clamp_action_focus();
    }

    pub fn tick(&mut self, dt_sec: f32) -> Vec<AppAction> {
        let dt = dt_sec.max(0.0);
        let ok = self.modal.is_none();
        self.header
            .tick(dt, ok && self.zone == DetailFocusZone::Header);
        self.scroll_y = exp_smooth(self.scroll_y, self.target_scroll_y, 16.0, dt);
        if !self.bundle.item.id.is_empty() {
            self.backdrop_fade = (self.backdrop_fade + dt / 0.25).min(1.0);
        }
        self.actions.anim.resize(self.action_buttons().len(), 0.0);
        self.actions
            .tick(ok && self.zone == DetailFocusZone::Actions, dt);
        self.seasons
            .tick(ok && self.zone == DetailFocusZone::SeasonTabs, dt);
        self.episodes
            .tick(ok && self.zone == DetailFocusZone::Episodes, dt);
        self.cast.tick(ok && self.zone == DetailFocusZone::Cast, dt);
        self.similar
            .tick(ok && self.zone == DetailFocusZone::Similar, dt);
        self.collect_visible_image_requests()
    }

    fn playback_target_item(&self) -> &MediaItem {
        match self.bundle.item.kind {
            MediaItemKind::Series => self
                .bundle
                .next_up
                .as_ref()
                .or_else(|| self.bundle.episodes.first())
                .unwrap_or(&self.bundle.item),
            MediaItemKind::Season => self.bundle.episodes.first().unwrap_or(&self.bundle.item),
            _ => &self.bundle.item,
        }
    }

    fn streams_of_type(item: &MediaItem, kind: MediaStreamType) -> Vec<MediaStream> {
        item.media_sources
            .first()
            .filter(|m| !m.media_streams.is_empty())
            .map(|m| m.media_streams.as_slice())
            .unwrap_or(&item.media_streams)
            .iter()
            .filter(|s| s.stream_type == kind)
            .cloned()
            .collect()
    }

    pub fn action_buttons(&self) -> Vec<DetailActionKind> {
        let t = self.playback_target_item();
        let mut out = vec![DetailActionKind::PlayOrResume];
        if t.is_resumable() {
            out.push(DetailActionKind::PlayFromBeginning);
        }
        if !Self::streams_of_type(t, MediaStreamType::Audio).is_empty() {
            out.push(DetailActionKind::SelectAudio);
        }
        if !Self::streams_of_type(t, MediaStreamType::Subtitle).is_empty() {
            out.push(DetailActionKind::SelectSubtitles);
        }
        out.extend([
            DetailActionKind::TogglePlayed,
            DetailActionKind::ToggleFavorite,
        ]);
        out
    }

    fn action_button_label(&self, kind: DetailActionKind) -> String {
        let t = self.playback_target_item();
        match kind {
            DetailActionKind::PlayOrResume if t.is_resumable() => {
                format!("Resume from {}", format_hh_mm(t.resume_position_ms()))
            }
            DetailActionKind::PlayOrResume => "Play".to_string(),
            DetailActionKind::PlayFromBeginning => "Start Over".to_string(),
            DetailActionKind::SelectAudio => Self::streams_of_type(t, MediaStreamType::Audio)
                .into_iter()
                .find(|s| Some(s.index) == self.selected_audio_stream)
                .map(|s| {
                    format!(
                        "Audio: {}",
                        s.language
                            .as_deref()
                            .filter(|l| !l.is_empty())
                            .unwrap_or(&s.codec)
                            .to_ascii_uppercase()
                    )
                })
                .unwrap_or_else(|| "Audio".to_string()),
            DetailActionKind::SelectSubtitles => {
                Self::streams_of_type(t, MediaStreamType::Subtitle)
                    .into_iter()
                    .find(|s| Some(s.index) == self.selected_subtitle_stream)
                    .map(|s| {
                        format!(
                            "Subtitles: {}",
                            s.language
                                .as_deref()
                                .filter(|l| !l.is_empty())
                                .unwrap_or(&s.codec)
                                .to_ascii_uppercase()
                        )
                    })
                    .unwrap_or_else(|| "Subtitles: Off".to_string())
            }
            DetailActionKind::TogglePlayed => if self.bundle.item.user_data.played {
                "Played"
            } else {
                "Mark Played"
            }
            .to_string(),
            DetailActionKind::ToggleFavorite => "Favorite".to_string(),
        }
    }

    fn action_button_rects(&self) -> Vec<(DetailActionKind, UiRect)> {
        let mut x = HERO_RIGHT_X;
        self.action_buttons()
            .into_iter()
            .map(|kind| {
                let lbl = self.action_button_label(kind);
                let w = match kind {
                    DetailActionKind::PlayOrResume => {
                        (lbl.chars().count() as f32 * 10.6 + 62.0).max(148.0)
                    }
                    DetailActionKind::ToggleFavorite => 148.0,
                    DetailActionKind::TogglePlayed => 164.0,
                    _ => (lbl.chars().count() as f32 * 10.2 + 44.0).max(140.0),
                };
                let r = UiRect::new(x, HERO_TOP_Y + 176.0, w, 50.0);
                x += w + 14.0;
                (kind, r)
            })
            .collect()
    }

    fn active_zones(&self) -> Vec<DetailFocusZone> {
        let mut z = vec![DetailFocusZone::Header, DetailFocusZone::Actions];
        if !self.bundle.seasons.is_empty() {
            z.push(DetailFocusZone::SeasonTabs);
        }
        if !self.bundle.episodes.is_empty() {
            z.push(DetailFocusZone::Episodes);
        }
        if !self.bundle.item.people.is_empty() {
            z.push(DetailFocusZone::Cast);
        }
        if !self.bundle.similar.is_empty() {
            z.push(DetailFocusZone::Similar);
        }
        z
    }

    fn section_offsets(&self) -> (Option<f32>, Option<f32>, Option<f32>, Option<f32>, f32) {
        let mut y = HERO_TOP_Y + HERO_SECTION_H + SECTION_GAP_Y;
        let sea = (!self.bundle.seasons.is_empty()).then(|| {
            let t = y;
            y += SEASON_BAR_H + 18.0;
            t
        });
        let eps = (!self.bundle.episodes.is_empty()).then(|| {
            let t = y;
            let n = self.bundle.episodes.len() as f32;
            y += 46.0 + n * EPISODE_ROW_H + (n - 1.0).max(0.0) * EPISODE_ROW_GAP + SECTION_GAP_Y;
            t
        });
        let cast = (!self.bundle.item.people.is_empty()).then(|| {
            let t = y;
            y += SHELF_TOTAL_H + SECTION_GAP_Y * 0.5;
            t
        });
        let sim = (!self.bundle.similar.is_empty()).then(|| {
            let t = y;
            y += SHELF_TOTAL_H + SECTION_GAP_Y * 0.5;
            t
        });
        (sea, eps, cast, sim, y + 48.0)
    }

    fn sync_vertical_scroll(&mut self) {
        let (sea_y, eps_y, cast_y, sim_y, total_h) = self.section_offsets();
        let max_s = (total_h - LOGICAL_HEIGHT).max(0.0);
        let band = match self.zone {
            DetailFocusZone::Header | DetailFocusZone::Actions => {
                self.target_scroll_y = 0.0;
                return;
            }
            DetailFocusZone::SeasonTabs => sea_y.map(|y| (y, y + SEASON_BAR_H)),
            DetailFocusZone::Episodes => eps_y.map(|y| {
                let top =
                    y + 46.0 + (self.episodes.focused as f32) * (EPISODE_ROW_H + EPISODE_ROW_GAP);
                (top, top + EPISODE_ROW_H)
            }),
            DetailFocusZone::Cast => cast_y.map(|y| (y, y + SHELF_TOTAL_H)),
            DetailFocusZone::Similar => sim_y.map(|y| (y, y + SHELF_TOTAL_H)),
        };
        if let Some((top, bot)) = band {
            if top - self.target_scroll_y < 88.0 {
                self.target_scroll_y = (top - 88.0).clamp(0.0, max_s);
            } else if bot - self.target_scroll_y > LOGICAL_HEIGHT - 56.0 {
                self.target_scroll_y = (bot - (LOGICAL_HEIGHT - 56.0)).clamp(0.0, max_s);
            }
        }
    }

    fn season_tab_rects(&self, top_y: f32) -> (Vec<UiRect>, f32) {
        let mut x = HEADER_SIDE_PADDING;
        let out = self
            .bundle
            .seasons
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let extra = if s.user_data.unplayed_item_count.unwrap_or(0) > 0 {
                    38.0
                } else {
                    0.0
                };
                let w =
                    (season_label(s, i).chars().count() as f32 * 10.6 + 44.0 + extra).max(124.0);
                let r = UiRect::new(x, top_y + 46.0, w, 48.0);
                x += w + 14.0;
                r
            })
            .collect();
        (out, x + HEADER_SIDE_PADDING)
    }

    fn start_playback_for(&self, item: &MediaItem, from_start: bool) -> Option<AppAction> {
        if item.id.is_empty() {
            return None;
        }
        let start_ms = if from_start || !item.is_resumable() {
            0
        } else {
            item.resume_position_ms()
        };
        let is_main = item.id == self.playback_target_item().id;
        Some(AppAction::StartPlayback {
            item_id: item.id.clone(),
            media_source_id: item
                .media_sources
                .first()
                .map(|m| m.id.clone())
                .filter(|s| !s.is_empty()),
            start_position_ms: Some(start_ms),
            audio_stream_index: is_main.then_some(self.selected_audio_stream).flatten(),
            subtitle_stream_index: is_main.then_some(self.selected_subtitle_stream),
        })
    }

    fn activate_action_button(&mut self, kind: DetailActionKind) -> Vec<AppAction> {
        let target = self.playback_target_item().clone();
        match kind {
            DetailActionKind::PlayOrResume => self
                .start_playback_for(&target, false)
                .into_iter()
                .collect(),
            DetailActionKind::PlayFromBeginning => {
                self.start_playback_for(&target, true).into_iter().collect()
            }
            DetailActionKind::SelectAudio => {
                let audio = Self::streams_of_type(&target, MediaStreamType::Audio);
                if !audio.is_empty() {
                    let row = self
                        .selected_audio_stream
                        .and_then(|id| audio.iter().position(|s| s.index == id))
                        .unwrap_or(0);
                    let (focused_row, scroll_row) = sync_modal_window(row, 0, audio.len(), 9);
                    self.modal = Some(TrackModal::Audio {
                        focused_row,
                        scroll_row,
                    });
                }
                Vec::new()
            }
            DetailActionKind::SelectSubtitles => {
                let subs = Self::streams_of_type(&target, MediaStreamType::Subtitle);
                if !subs.is_empty() {
                    let row = self
                        .selected_subtitle_stream
                        .and_then(|id| subs.iter().position(|s| s.index == id).map(|p| p + 1))
                        .unwrap_or(0);
                    let (focused_row, scroll_row) = sync_modal_window(row, 0, subs.len() + 1, 9);
                    self.modal = Some(TrackModal::Subtitles {
                        focused_row,
                        scroll_row,
                    });
                }
                Vec::new()
            }
            DetailActionKind::TogglePlayed if !self.bundle.item.id.is_empty() => {
                let next = !self.bundle.item.user_data.played;
                self.bundle.item.user_data.played = next;
                if next {
                    self.bundle.item.user_data.playback_position_ticks = 0;
                }
                self.sync_container_played_state(next);
                vec![AppAction::SetPlayed {
                    item_id: self.bundle.item.id.clone(),
                    played: next,
                }]
            }
            DetailActionKind::ToggleFavorite if !self.bundle.item.id.is_empty() => {
                let next = !self.bundle.item.user_data.is_favorite;
                self.bundle.item.user_data.is_favorite = next;
                vec![AppAction::SetFavorite {
                    item_id: self.bundle.item.id.clone(),
                    favorite: next,
                }]
            }
            _ => Vec::new(),
        }
    }

    fn activate_focused_element(&mut self) -> Vec<AppAction> {
        match self.zone {
            DetailFocusZone::Header => Vec::new(),
            DetailFocusZone::Actions => self
                .action_buttons()
                .get(self.actions.focused)
                .copied()
                .map(|k| self.activate_action_button(k))
                .unwrap_or_default(),
            DetailFocusZone::SeasonTabs => {
                let Some(season) = self.bundle.seasons.get(self.seasons.focused) else {
                    return Vec::new();
                };
                self.selected_season = self.seasons.focused;
                let sid = if self.bundle.item.kind == MediaItemKind::Series {
                    self.bundle.item.id.clone()
                } else {
                    season
                        .series_id
                        .clone()
                        .unwrap_or_else(|| self.bundle.item.id.clone())
                };
                if sid.is_empty() || season.id.is_empty() {
                    Vec::new()
                } else {
                    vec![AppAction::LoadSeasonEpisodes {
                        series_id: sid,
                        season_id: season.id.clone(),
                    }]
                }
            }
            DetailFocusZone::Episodes => self
                .bundle
                .episodes
                .get(self.episodes.focused)
                .cloned()
                .and_then(|ep| self.start_playback_for(&ep, false))
                .into_iter()
                .collect(),
            DetailFocusZone::Cast => self
                .bundle
                .item
                .people
                .get(self.cast.focused)
                .and_then(|p| {
                    if !p.id.is_empty() {
                        Some(AppAction::OpenItemDetail {
                            item_id: p.id.clone(),
                        })
                    } else if !p.name.is_empty() {
                        Some(AppAction::Search {
                            query: p.name.clone(),
                        })
                    } else {
                        None
                    }
                })
                .into_iter()
                .collect(),
            DetailFocusZone::Similar => self
                .bundle
                .similar
                .get(self.similar.focused)
                .filter(|s| !s.id.is_empty())
                .map(|s| AppAction::OpenItemDetail {
                    item_id: s.id.clone(),
                })
                .into_iter()
                .collect(),
        }
    }

    pub fn handle_input(&mut self, event: &InputEvent) -> DetailInputResult {
        if let Some(modal) = self.modal {
            return DetailInputResult {
                actions: self.handle_modal_input(modal, event),
                signal: None,
            };
        }
        if self.zone == DetailFocusZone::Header
            || matches!(event, InputEvent::PointerMove { y, .. } | InputEvent::PointerDown { y, .. } if *y <= HEADER_HEIGHT - self.scroll_y)
        {
            match self.header.handle_input(event, -self.scroll_y) {
                HeaderEvent::NavigateBack => return signal_only(DetailNavSignal::NavigateBack),
                HeaderEvent::SelectTab(HeaderTabId::Home) => {
                    return signal_only(DetailNavSignal::JumpToHome {
                        favorites_tab: false,
                    });
                }
                HeaderEvent::SelectTab(HeaderTabId::Favorites) => {
                    return signal_only(DetailNavSignal::JumpToHome {
                        favorites_tab: true,
                    });
                }
                HeaderEvent::OpenSearch => return signal_only(DetailNavSignal::OpenSearch),
                HeaderEvent::OpenSettings => return signal_only(DetailNavSignal::OpenSettings),
                HeaderEvent::OpenUserMenu => return signal_only(DetailNavSignal::OpenUserMenu),
                HeaderEvent::FocusContentBelow => {
                    self.zone = DetailFocusZone::Actions;
                    self.sync_vertical_scroll();
                    return DetailInputResult::default();
                }
                HeaderEvent::Consumed => {
                    self.zone = DetailFocusZone::Header;
                    return DetailInputResult::default();
                }
                HeaderEvent::Ignored | HeaderEvent::SelectTab(_) => {}
            }
        }

        let mut res = DetailInputResult::default();
        match event {
            InputEvent::KeyDown { key, .. } => match key {
                KeyCode::Back => res.signal = Some(DetailNavSignal::NavigateBack),
                KeyCode::Home => {
                    res.signal = Some(DetailNavSignal::JumpToHome {
                        favorites_tab: false,
                    })
                }
                KeyCode::Search => res.signal = Some(DetailNavSignal::OpenSearch),
                KeyCode::Play | KeyCode::PlayPause => {
                    let item = match self.zone {
                        DetailFocusZone::Episodes => {
                            self.bundle.episodes.get(self.episodes.focused)
                        }
                        DetailFocusZone::Similar => self.bundle.similar.get(self.similar.focused),
                        _ => None,
                    }
                    .unwrap_or_else(|| self.playback_target_item())
                    .clone();
                    res.actions.extend(self.start_playback_for(&item, false));
                }
                KeyCode::Green => {
                    res.actions = self.activate_action_button(DetailActionKind::SelectAudio)
                }
                KeyCode::Red | KeyCode::Subtitles => {
                    res.actions = self.activate_action_button(DetailActionKind::SelectSubtitles);
                }
                KeyCode::Yellow => {
                    res.actions = self.activate_action_button(DetailActionKind::ToggleFavorite)
                }
                KeyCode::Ok => res.actions = self.activate_focused_element(),
                KeyCode::Left => self.move_horizontal(-1),
                KeyCode::Right => self.move_horizontal(1),
                KeyCode::Up => self.move_vertical(-1),
                KeyCode::Down => self.move_vertical(1),
                KeyCode::PageUp | KeyCode::ChannelUp => {
                    self.target_scroll_y = (self.target_scroll_y - 420.0).max(0.0);
                }
                KeyCode::PageDown | KeyCode::ChannelDown => {
                    let (_, _, _, _, h) = self.section_offsets();
                    self.target_scroll_y =
                        (self.target_scroll_y + 420.0).min((h - LOGICAL_HEIGHT).max(0.0));
                }
                _ => {}
            },
            InputEvent::PointerMove { x, y, .. } => {
                self.hover_at(*x, *y);
            }
            InputEvent::PointerDown {
                x,
                y,
                button: PointerButton::Primary,
            } => {
                if self.hover_at(*x, *y) {
                    res.actions = self.activate_focused_element();
                }
            }
            InputEvent::PointerDown {
                button: PointerButton::Back,
                ..
            } => {
                res.signal = Some(DetailNavSignal::NavigateBack);
            }
            InputEvent::PointerWheel { delta_y, .. } => {
                let (_, _, _, _, h) = self.section_offsets();
                self.target_scroll_y = (self.target_scroll_y - delta_y * 72.0)
                    .clamp(0.0, (h - LOGICAL_HEIGHT).max(0.0));
            }
            _ => {}
        }
        res
    }

    fn move_horizontal(&mut self, dir: isize) {
        match self.zone {
            DetailFocusZone::Actions => {
                let n = self.action_buttons().len();
                if n > 0 {
                    self.actions.focused =
                        (self.actions.focused as isize + dir).clamp(0, n as isize - 1) as usize;
                }
            }
            DetailFocusZone::SeasonTabs => {
                let n = self.bundle.seasons.len();
                if n > 0 {
                    self.seasons.focused =
                        (self.seasons.focused as isize + dir).clamp(0, n as isize - 1) as usize;
                    let (rects, total_w) = self.season_tab_rects(0.0);
                    if let Some(r) = rects.get(self.seasons.focused) {
                        self.seasons.target_x = compute_safe_zone_scroll_x(
                            self.seasons.target_x,
                            r.x,
                            r.w,
                            total_w,
                            LOGICAL_WIDTH,
                            self.seasons.focused == 0,
                        );
                    }
                }
            }
            DetailFocusZone::Cast => self
                .cast
                .step_card_shelf(dir, self.bundle.item.people.len()),
            DetailFocusZone::Similar => {
                self.similar.step_card_shelf(dir, self.bundle.similar.len())
            }
            DetailFocusZone::Header | DetailFocusZone::Episodes => {}
        }
    }

    fn move_vertical(&mut self, dir: isize) {
        if self.zone == DetailFocusZone::Episodes {
            let next = self.episodes.focused as isize + dir;
            if next >= 0 && (next as usize) < self.bundle.episodes.len() {
                self.episodes.focused = next as usize;
                self.sync_vertical_scroll();
                return;
            }
        }
        let zones = self.active_zones();
        let pos = zones.iter().position(|z| *z == self.zone).unwrap_or(1);
        if let Some(&next_zone) = zones
            .get((pos as isize + dir).clamp(0, zones.len().saturating_sub(1) as isize) as usize)
        {
            if next_zone == DetailFocusZone::Episodes && self.zone != DetailFocusZone::Episodes {
                self.episodes.focused = if dir > 0 {
                    0
                } else {
                    self.bundle.episodes.len().saturating_sub(1)
                };
            }
            self.zone = next_zone;
            self.sync_vertical_scroll();
        }
    }

    fn hover_at(&mut self, x: f32, y: f32) -> bool {
        let wy = y + self.scroll_y;
        if let Some(i) = self
            .action_button_rects()
            .into_iter()
            .position(|(_, r)| r.contains(x, wy))
        {
            self.zone = DetailFocusZone::Actions;
            self.actions.focused = i;
            return true;
        }
        let (sea_y, eps_y, cast_y, sim_y, _) = self.section_offsets();
        if let Some(sy) = sea_y {
            if let Some(i) = self.season_tab_rects(sy).0.into_iter().position(|r| {
                UiRect::new(r.x - self.seasons.scroll_x, r.y, r.w, r.h).contains(x, wy)
            }) {
                self.zone = DetailFocusZone::SeasonTabs;
                self.seasons.focused = i;
                return true;
            }
        }
        if let Some(ey) = eps_y {
            if let Some(i) = (0..self.bundle.episodes.len()).find(|&i| {
                UiRect::new(
                    HEADER_SIDE_PADDING,
                    ey + 46.0 + (i as f32) * (EPISODE_ROW_H + EPISODE_ROW_GAP),
                    LOGICAL_WIDTH - HEADER_SIDE_PADDING * 2.0,
                    EPISODE_ROW_H,
                )
                .contains(x, wy)
            }) {
                self.zone = DetailFocusZone::Episodes;
                self.episodes.focused = i;
                return true;
            }
        }
        if let Some(hit) = hit_shelf(
            cast_y,
            self.bundle.item.people.len(),
            self.cast.scroll_x,
            x,
            wy,
        ) {
            self.zone = DetailFocusZone::Cast;
            self.cast.focused = hit;
            return true;
        }
        if let Some(hit) = hit_shelf(
            sim_y,
            self.bundle.similar.len(),
            self.similar.scroll_x,
            x,
            wy,
        ) {
            self.zone = DetailFocusZone::Similar;
            self.similar.focused = hit;
            return true;
        }
        false
    }

    fn handle_modal_input(&mut self, modal: TrackModal, event: &InputEvent) -> Vec<AppAction> {
        let target = self.playback_target_item().clone();
        let (count, focused, scroll) = match modal {
            TrackModal::Audio {
                focused_row,
                scroll_row,
            } => (
                Self::streams_of_type(&target, MediaStreamType::Audio).len(),
                focused_row,
                scroll_row,
            ),
            TrackModal::Subtitles {
                focused_row,
                scroll_row,
            } => (
                Self::streams_of_type(&target, MediaStreamType::Subtitle).len() + 1,
                focused_row,
                scroll_row,
            ),
        };
        if count == 0 {
            self.modal = None;
            return Vec::new();
        }
        let (sheet, rects) = modal_row_rects(count);
        let vis = rects.len();
        let (row, base) = sync_modal_window(focused, scroll, count, vis);

        match event {
            InputEvent::KeyDown { key, .. } => match key {
                KeyCode::Back => self.modal = None,
                KeyCode::Up => {
                    let (next_row, next_base) =
                        sync_modal_window(row.saturating_sub(1), base, count, vis);
                    self.set_modal_row(modal, next_row, next_base);
                }
                KeyCode::Down => {
                    let (next_row, next_base) =
                        sync_modal_window((row + 1).min(count - 1), base, count, vis);
                    self.set_modal_row(modal, next_row, next_base);
                }
                KeyCode::Ok => return self.commit_modal_row(modal, &target, row),
                _ => {}
            },
            InputEvent::PointerMove { x, y, .. } => {
                if let Some(i) = rects.iter().position(|r| r.contains(*x, *y)) {
                    self.set_modal_row(modal, (base + i).min(count - 1), base);
                }
            }
            InputEvent::PointerDown {
                x,
                y,
                button: PointerButton::Primary,
            } => {
                if let Some(i) = rects.iter().position(|r| r.contains(*x, *y)) {
                    return self.commit_modal_row(modal, &target, (base + i).min(count - 1));
                }
                if !sheet.contains(*x, *y) {
                    self.modal = None;
                }
            }
            InputEvent::PointerDown {
                button: PointerButton::Back,
                ..
            } => self.modal = None,
            InputEvent::PointerWheel { delta_y, .. } => {
                let next_focus = if *delta_y < -0.1 {
                    (row + 1).min(count - 1)
                } else if *delta_y > 0.1 {
                    row.saturating_sub(1)
                } else {
                    row
                };
                let (next_row, next_base) = sync_modal_window(next_focus, base, count, vis);
                self.set_modal_row(modal, next_row, next_base);
            }
            _ => {}
        }
        Vec::new()
    }

    fn commit_modal_row(
        &mut self,
        modal: TrackModal,
        target: &MediaItem,
        row: usize,
    ) -> Vec<AppAction> {
        self.modal = None;
        match modal {
            TrackModal::Audio { .. } => Self::streams_of_type(target, MediaStreamType::Audio)
                .get(row)
                .map(|s| {
                    self.selected_audio_stream = Some(s.index);
                    AppAction::SelectAudioTrack {
                        stream_index: s.index,
                    }
                })
                .into_iter()
                .collect(),
            TrackModal::Subtitles { .. } if row == 0 => {
                self.selected_subtitle_stream = None;
                vec![AppAction::SelectSubtitleTrack { stream_index: None }]
            }
            TrackModal::Subtitles { .. } => {
                Self::streams_of_type(target, MediaStreamType::Subtitle)
                    .get(row - 1)
                    .map(|s| {
                        self.selected_subtitle_stream = Some(s.index);
                        AppAction::SelectSubtitleTrack {
                            stream_index: Some(s.index),
                        }
                    })
                    .into_iter()
                    .collect()
            }
        }
    }

    fn set_modal_row(&mut self, modal: TrackModal, focused_row: usize, scroll_row: usize) {
        self.modal = Some(match modal {
            TrackModal::Audio { .. } => TrackModal::Audio {
                focused_row,
                scroll_row,
            },
            TrackModal::Subtitles { .. } => TrackModal::Subtitles {
                focused_row,
                scroll_row,
            },
        });
    }

    fn collect_visible_image_requests(&mut self) -> Vec<AppAction> {
        let mut out = self.header.take_pending_image_requests();
        if self.bundle.item.id.is_empty() {
            return out;
        }
        let max_new = if self.is_scrolling() { 8usize } else { 24usize };

        if self.enable_backdrops {
            if let Some((bid, btag)) = self.bundle.item.best_backdrop_source() {
                push_img(
                    &mut self.requested_images,
                    &mut out,
                    format!("backdrop:{bid}:{btag}:w1280"),
                    bid,
                    ImageType::Backdrop,
                    btag,
                    1280,
                    Some(720),
                );
            }
        }
        if let Some((lid, ltag)) = self.bundle.item.best_logo_source() {
            push_img(
                &mut self.requested_images,
                &mut out,
                format!("logo:{lid}:{ltag}:w600"),
                lid,
                ImageType::Logo,
                ltag,
                600,
                None,
            );
        }
        if let Some((key, id, kind, tag)) = poster_artwork(&self.bundle.item) {
            push_img(
                &mut self.requested_images,
                &mut out,
                key,
                &id,
                kind,
                &tag,
                360,
                None,
            );
        }

        let min_sy = self.scroll_y.min(self.target_scroll_y);
        let max_sy = self.scroll_y.max(self.target_scroll_y);
        let (_, eps_y, cast_y, sim_y, _) = self.section_offsets();

        if let Some(ey) = eps_y {
            for (i, ep) in self.bundle.episodes.iter().enumerate() {
                if out.len() >= max_new {
                    break;
                }
                let abs_y = ey + 46.0 + (i as f32) * (EPISODE_ROW_H + EPISODE_ROW_GAP);
                if abs_y + EPISODE_ROW_H >= min_sy - 120.0
                    && abs_y <= max_sy + LOGICAL_HEIGHT + 180.0
                {
                    if let Some((key, id, kind, tag)) = episode_artwork(ep) {
                        push_img(
                            &mut self.requested_images,
                            &mut out,
                            key,
                            &id,
                            kind,
                            &tag,
                            480,
                            None,
                        );
                    }
                }
            }
        }
        if let Some(cy) = cast_y {
            if cy <= max_sy + LOGICAL_HEIGHT + 180.0 && cy + SHELF_TOTAL_H >= min_sy - 120.0 {
                let min_sx = self.cast.scroll_x.min(self.cast.target_x);
                let max_sx = self.cast.scroll_x.max(self.cast.target_x);
                for (i, p) in self.bundle.item.people.iter().enumerate() {
                    if out.len() >= max_new {
                        break;
                    }
                    let abs_x = HEADER_SIDE_PADDING + (i as f32) * (SHELF_CARD_W + SHELF_GAP_X);
                    if abs_x + SHELF_CARD_W >= min_sx - 120.0
                        && abs_x <= max_sx + LOGICAL_WIDTH + 240.0
                    {
                        if let Some((key, id, tag)) = person_artwork(p) {
                            push_img(
                                &mut self.requested_images,
                                &mut out,
                                key,
                                id,
                                ImageType::Primary,
                                tag,
                                360,
                                None,
                            );
                        }
                    }
                }
            }
        }
        if let Some(sy) = sim_y {
            if sy <= max_sy + LOGICAL_HEIGHT + 180.0 && sy + SHELF_TOTAL_H >= min_sy - 120.0 {
                let min_sx = self.similar.scroll_x.min(self.similar.target_x);
                let max_sx = self.similar.scroll_x.max(self.similar.target_x);
                for (i, sim) in self.bundle.similar.iter().enumerate() {
                    if out.len() >= max_new {
                        break;
                    }
                    let abs_x = HEADER_SIDE_PADDING + (i as f32) * (SHELF_CARD_W + SHELF_GAP_X);
                    if abs_x + SHELF_CARD_W >= min_sx - 120.0
                        && abs_x <= max_sx + LOGICAL_WIDTH + 240.0
                    {
                        if let Some((key, id, kind, tag)) = poster_artwork(sim) {
                            push_img(
                                &mut self.requested_images,
                                &mut out,
                                key,
                                &id,
                                kind,
                                &tag,
                                360,
                                None,
                            );
                        }
                    }
                }
            }
        }
        out
    }

    fn media_badges(&self) -> Vec<String> {
        let t = self.playback_target_item();
        let mut out = Vec::new();
        if let Some(v) = t.primary_video_stream() {
            out.extend(v.resolution_badge().map(str::to_string));
            out.extend(v.hdr_badge().map(str::to_string));
            if !v.codec.is_empty() {
                out.push(v.codec.to_ascii_uppercase());
            }
        }
        if let Some(a) = Self::streams_of_type(t, MediaStreamType::Audio)
            .first()
            .filter(|a| !a.codec.is_empty())
        {
            let ch = a
                .channel_layout
                .as_deref()
                .filter(|l| !l.is_empty())
                .map(str::to_ascii_uppercase)
                .or(match a.channels {
                    Some(8) => Some("7.1".to_string()),
                    Some(6) => Some("5.1".to_string()),
                    Some(2) => Some("2.0".to_string()),
                    _ => None,
                });
            out.push(
                ch.map(|c| format!("{} {c}", a.codec.to_ascii_uppercase()))
                    .unwrap_or_else(|| a.codec.to_ascii_uppercase()),
            );
        }
        if let Some(s) = Self::streams_of_type(t, MediaStreamType::Subtitle)
            .first()
            .filter(|s| !s.codec.is_empty())
        {
            out.push(s.codec.to_ascii_uppercase());
        }
        out
    }

    pub fn render(&self, canvas: &mut dyn ScreenCanvas) {
        let typo = TypographyScale::TV_1080P;
        let full = UiRect::new(0.0, 0.0, LOGICAL_WIDTH, LOGICAL_HEIGHT);
        canvas.draw_quad(full, QuadStyle::solid(TvColors::BG_CANVAS, 0.0));

        if self.enable_backdrops {
            if let Some((bid, btag)) = self.bundle.item.best_backdrop_source() {
                let scrim_keep = 1.0 - f32::from(TvColors::BACKDROP_SCRIM.a) / 255.0;
                if canvas.draw_image(
                    full,
                    &format!("backdrop:{bid}:{btag}:w1280"),
                    0.0,
                    ease_out_cubic(self.backdrop_fade.max(0.85)) * scrim_keep,
                ) {
                    canvas.draw_gradient(
                        UiRect::new(0.0, 0.0, LOGICAL_WIDTH * 0.55, LOGICAL_HEIGHT),
                        TvColors::BG_CANVAS.with_alpha(0.90),
                        UiColor::TRANSPARENT,
                        false,
                        0.0,
                    );
                    canvas.draw_gradient(
                        UiRect::new(
                            0.0,
                            LOGICAL_HEIGHT * 0.52,
                            LOGICAL_WIDTH,
                            LOGICAL_HEIGHT * 0.48,
                        ),
                        UiColor::TRANSPARENT,
                        TvColors::BG_CANVAS,
                        true,
                        0.0,
                    );
                }
            }
        }
        if self.bundle.item.id.is_empty() {
            canvas.draw_text(
                (LOGICAL_WIDTH * 0.5, LOGICAL_HEIGHT * 0.5 - 14.0),
                if self.is_loading {
                    "Loading details..."
                } else {
                    "Item unavailable."
                },
                TextStyle::new(22.0, TvColors::TEXT_SECONDARY, FontWeight::Regular)
                    .with_align(TextAlign::Center),
            );
            self.header.render(
                canvas,
                0.0,
                self.zone == DetailFocusZone::Header && self.modal.is_none(),
            );
            return;
        }

        self.render_hero(canvas, typo);
        let (sea_y, eps_y, cast_y, sim_y, _) = self.section_offsets();
        if let Some(sy) = sea_y {
            self.render_seasons(canvas, typo, sy - self.scroll_y);
        }
        if let Some(ey) = eps_y {
            self.render_episodes(canvas, typo, ey - self.scroll_y);
        }
        self.render_shelves(canvas, typo, cast_y, sim_y);
        self.header.render(
            canvas,
            -self.scroll_y,
            self.zone == DetailFocusZone::Header && self.modal.is_none(),
        );
        if let Some(modal) = self.modal {
            self.render_track_modal(canvas, modal);
        }
    }

    fn render_hero(&self, canvas: &mut dyn ScreenCanvas, typo: TypographyScale) {
        let item = &self.bundle.item;
        let top = HERO_TOP_Y - self.scroll_y;
        if top + HERO_SECTION_H < -40.0 {
            return;
        }

        let poster = UiRect::new(HERO_POSTER_X, top, HERO_POSTER_W, HERO_POSTER_H);
        let rad = CardMetrics::TV_1080P.corner_radius_px;
        let p_key = poster_artwork(item).map(|(k, _, _, _)| k);
        let fill = if p_key.is_some() {
            TvColors::BG_PAPER
        } else {
            TvColors::procedural_card_color(&item.id)
        };
        canvas.draw_quad(
            poster,
            QuadStyle::solid(fill, rad).with_shadow(6.0, TvColors::CARD_SHADOW),
        );
        if !p_key
            .as_deref()
            .map(|k| canvas.draw_image(poster, k, rad, 1.0))
            .unwrap_or(false)
        {
            canvas.draw_gradient(
                poster,
                TvColors::procedural_card_color(&item.id).with_alpha(0.85),
                TvColors::BG_SURFACE,
                true,
                rad,
            );
            canvas.draw_text(
                (poster.center().0, poster.center().1 - 12.0),
                &item.name,
                TextStyle::new(22.0, TvColors::TEXT_PRIMARY, FontWeight::Bold)
                    .with_align(TextAlign::Center)
                    .with_max_width(poster.w - 32.0),
            );
        }
        draw_overlay_progress_and_badge(canvas, poster, item);

        let mut cy = top + 4.0;
        let has_crumb = if let Some(series) = item.series_name.as_deref().filter(|s| !s.is_empty())
        {
            let crumb = item
                .episode_code()
                .map(|c| format!("{series}  -  {c}"))
                .unwrap_or_else(|| series.to_string());
            canvas.draw_text(
                (HERO_RIGHT_X, cy),
                &crumb,
                TextStyle::new(19.0, TvColors::ACCENT, FontWeight::Bold)
                    .with_max_width(HERO_RIGHT_W),
            );
            cy += 28.0;
            true
        } else {
            false
        };
        let (logo_w, logo_h, logo_step) = if has_crumb {
            (520.0, 64.0, 68.0)
        } else {
            (560.0, 84.0, 92.0)
        };
        let logo_drawn = logo_key(item).is_some_and(|key| {
            canvas.draw_image(
                UiRect::new(HERO_RIGHT_X, cy, logo_w, logo_h),
                &key,
                0.0,
                1.0,
            )
        });
        if logo_drawn {
            cy += logo_step;
        } else {
            canvas.draw_text(
                (HERO_RIGHT_X, cy),
                &item.name,
                TextStyle::new(typo.hero_title_px, TvColors::TEXT_PRIMARY, FontWeight::Bold)
                    .with_max_width(HERO_RIGHT_W),
            );
            cy += 48.0;
        }

        let mut px = HERO_RIGHT_X;
        if let Some(year) = item.production_year {
            let y_txt = if item.kind == MediaItemKind::Series
                && item.status.as_deref() == Some("Continuing")
            {
                format!("{year} - Present")
            } else {
                year.to_string()
            };
            canvas.draw_text(
                (px, cy + 4.0),
                &y_txt,
                TextStyle::new(typo.body_px, TvColors::TEXT_SECONDARY, FontWeight::Medium),
            );
            px += canvas.measure_text(&y_txt, typo.body_px, FontWeight::Medium) + 18.0;
        }
        if let Some(off) = item.official_rating.as_deref().filter(|s| !s.is_empty()) {
            let pw = canvas.measure_text(off, typo.badge_px, FontWeight::Bold) + 20.0;
            let pr = UiRect::new(px, cy + 1.0, pw, 28.0);
            canvas.draw_quad(
                pr,
                QuadStyle::solid(TvColors::BG_PAPER, 5.0).with_border(1.2, TvColors::DIVIDER),
            );
            canvas.draw_text(
                (pr.center().0, pr.y + 5.5),
                off,
                TextStyle::new(typo.badge_px, TvColors::TEXT_PRIMARY, FontWeight::Bold)
                    .with_align(TextAlign::Center),
            );
            px += pw + 16.0;
        }
        if let Some(stars) = item.community_rating.filter(|r| *r > 0.0) {
            paint_star_glyph(canvas, (px + 9.0, cy + 15.0), TvColors::STAR_RATING);
            let s_txt = format!("{stars:.1}");
            canvas.draw_text(
                (px + 22.0, cy + 4.0),
                &s_txt,
                TextStyle::new(typo.body_px, TvColors::TEXT_PRIMARY, FontWeight::Bold),
            );
            px += 24.0 + canvas.measure_text(&s_txt, typo.body_px, FontWeight::Bold) + 18.0;
        }
        if let Some(rt) = self
            .playback_target_item()
            .formatted_runtime()
            .or_else(|| item.formatted_runtime())
        {
            let line = self
                .formatted_ends_at()
                .map(|e| format!("{rt}   Ends at {e}"))
                .unwrap_or(rt);
            canvas.draw_text(
                (px, cy + 4.0),
                &line,
                TextStyle::new(typo.body_px, TvColors::TEXT_SECONDARY, FontWeight::Regular),
            );
        }

        let mut bx = HERO_RIGHT_X;
        for badge in self.media_badges() {
            let bw = canvas.measure_text(&badge, typo.badge_px, FontWeight::Bold) + 18.0;
            let br = UiRect::new(bx, cy + 38.0, bw, 26.0);
            canvas.draw_quad(
                br,
                QuadStyle::solid(TvColors::BG_SURFACE, 4.0).with_border(1.0, TvColors::DIVIDER),
            );
            canvas.draw_text(
                (br.center().0, br.y + 5.0),
                &badge,
                TextStyle::new(typo.badge_px, TvColors::TEXT_SECONDARY, FontWeight::Bold)
                    .with_align(TextAlign::Center),
            );
            bx += bw + 10.0;
        }

        for (i, (kind, raw)) in self.action_button_rects().into_iter().enumerate() {
            let rect = UiRect::new(raw.x, raw.y - self.scroll_y, raw.w, raw.h);
            let prog = self.actions.anim.get(i).copied().unwrap_or(0.0);
            let eased = ease_out_cubic(prog);
            let fg = TvColors::TEXT_PRIMARY.lerp(TvColors::ACCENT_CONTRAST, eased);
            let lbl = self.action_button_label(kind);
            match kind {
                DetailActionKind::PlayOrResume => {
                    paint_tv_button(canvas, rect, "", prog, true, 6.0);
                    paint_play_triangle(canvas, (rect.x + 26.0, rect.center().1), fg);
                    canvas.draw_text(
                        (rect.x + 44.0, rect.center().1 - 10.5),
                        &lbl,
                        TextStyle::new(17.5, fg, FontWeight::Bold).with_max_width(rect.w - 54.0),
                    );
                }
                DetailActionKind::ToggleFavorite => {
                    paint_tv_button(canvas, rect, "", prog, false, 6.0);
                    paint_heart_glyph(
                        canvas,
                        (rect.x + 26.0, rect.center().1),
                        if item.user_data.is_favorite {
                            TvColors::FAVORITE_TINT
                        } else {
                            fg
                        },
                    );
                    canvas.draw_text(
                        (rect.x + 44.0, rect.center().1 - 10.0),
                        &lbl,
                        TextStyle::new(16.5, fg, FontWeight::Medium),
                    );
                }
                DetailActionKind::TogglePlayed => {
                    paint_tv_button(canvas, rect, "", prog, false, 6.0);
                    paint_checkmark_glyph(
                        canvas,
                        rect.x + 24.0,
                        rect.center().1 + 0.5,
                        13.0,
                        if item.user_data.played && eased < 0.5 {
                            TvColors::ACCENT
                        } else {
                            fg
                        },
                    );
                    canvas.draw_text(
                        (rect.x + 40.0, rect.center().1 - 10.0),
                        &lbl,
                        TextStyle::new(16.5, fg, FontWeight::Medium),
                    );
                }
                _ => paint_tv_button(canvas, rect, &lbl, prog, false, 6.0),
            }
        }

        let mut ty = top + 246.0;
        if let Some(tag) = item.taglines.first().filter(|t| !t.is_empty()) {
            canvas.draw_text(
                (HERO_RIGHT_X, ty),
                tag,
                TextStyle::new(typo.body_px, TvColors::TEXT_PRIMARY, FontWeight::Bold)
                    .with_max_width(HERO_RIGHT_W),
            );
            ty += 28.0;
        }
        if let Some(ov) = item.overview.as_deref().filter(|o| !o.is_empty()) {
            canvas.draw_text(
                (HERO_RIGHT_X, ty),
                ov,
                TextStyle::new(typo.body_px, TvColors::TEXT_SECONDARY, FontWeight::Regular)
                    .with_max_width(HERO_RIGHT_W - 40.0)
                    .with_max_lines(5),
            );
            ty += 132.0;
        }
        let mut credits = Vec::new();
        if !item.genres.is_empty() {
            credits.push(format!(
                "Genres: {}",
                item.genres
                    .iter()
                    .take(4)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        let dirs: Vec<&str> = item
            .directors()
            .into_iter()
            .map(|d| d.name.as_str())
            .take(2)
            .collect();
        if !dirs.is_empty() {
            credits.push(format!("Director: {}", dirs.join(", ")));
        }
        if !item.studios.is_empty() {
            credits.push(format!("Studio: {}", item.studios[0]));
        }
        if !credits.is_empty() {
            canvas.draw_text(
                (HERO_RIGHT_X, ty),
                &credits.join("    "),
                TextStyle::new(
                    typo.card_secondary_px,
                    TvColors::TEXT_MUTED,
                    FontWeight::Regular,
                )
                .with_max_width(HERO_RIGHT_W),
            );
        }
    }

    fn formatted_ends_at(&self) -> Option<String> {
        let t = self.playback_target_item();
        let rem =
            ((t.duration_ms()?.saturating_sub(t.resume_position_ms()) + 30_000) / 60_000) as u32;
        if rem == 0 {
            return None;
        }
        let (h, m) = current_24h_clock_hm();
        let tot = u32::from(h) * 60 + u32::from(m) + rem;
        Some(format!("{:02}:{:02}", (tot / 60) % 24, tot % 60))
    }

    fn render_seasons(&self, canvas: &mut dyn ScreenCanvas, typo: TypographyScale, vis_y: f32) {
        if vis_y + SEASON_BAR_H < -40.0 || vis_y > LOGICAL_HEIGHT + 40.0 {
            return;
        }
        let raw_rects = self.season_tab_rects(vis_y).0;
        let mut visible: Vec<(usize, UiRect, f32, u32)> = Vec::with_capacity(raw_rects.len());
        for (i, (season, raw)) in self.bundle.seasons.iter().zip(raw_rects.iter()).enumerate() {
            let rect = UiRect::new(raw.x - self.seasons.scroll_x, raw.y, raw.w, raw.h);
            if rect.right() < -40.0 || rect.x > LOGICAL_WIDTH + 40.0 {
                continue;
            }
            let eased = ease_out_cubic(self.seasons.anim.get(i).copied().unwrap_or(0.0));
            let unplayed = season.user_data.unplayed_item_count.unwrap_or(0);
            visible.push((i, rect, eased, unplayed));
        }

        for &(i, rect, eased, unplayed) in &visible {
            let active = i == self.selected_season;
            let fill = (if active {
                TvColors::BG_CARD
            } else {
                TvColors::BG_PAPER
            })
            .lerp(TvColors::ACCENT, eased);
            canvas.draw_quad(
                rect.scaled_from_center(1.0 + 0.04 * eased),
                QuadStyle::solid(fill, 24.0).with_border(
                    if active { 2.0 } else { 1.0 },
                    if active && eased < 0.2 {
                        TvColors::ACCENT
                    } else {
                        TvColors::DIVIDER
                    },
                ),
            );
            if unplayed > 0 {
                let badge = UiRect::new(rect.right() - 38.0, rect.y + 11.0, 28.0, 26.0);
                canvas.draw_quad(
                    badge,
                    QuadStyle::solid(
                        if eased > 0.5 {
                            TvColors::BG_CANVAS
                        } else {
                            TvColors::ACCENT
                        },
                        13.0,
                    ),
                );
            }
        }

        canvas.draw_text(
            (HEADER_SIDE_PADDING, vis_y + 6.0),
            "Seasons",
            TextStyle::new(
                typo.section_title_px,
                TvColors::TEXT_PRIMARY,
                FontWeight::Bold,
            ),
        );
        for &(i, rect, eased, unplayed) in &visible {
            let season = &self.bundle.seasons[i];
            let active = i == self.selected_season;
            let fg = if eased > 0.5 {
                TvColors::ACCENT_CONTRAST
            } else if active {
                TvColors::TEXT_PRIMARY
            } else {
                TvColors::TEXT_SECONDARY
            };
            let (tx, align) = if unplayed > 0 {
                (rect.x + 20.0, TextAlign::Left)
            } else {
                (rect.center().0, TextAlign::Center)
            };
            canvas.draw_text(
                (tx, rect.y + 13.0),
                &season_label(season, i),
                TextStyle::new(
                    17.5,
                    fg,
                    if active || eased > 0.4 {
                        FontWeight::Bold
                    } else {
                        FontWeight::Medium
                    },
                )
                .with_align(align),
            );
            if unplayed > 0 {
                let badge = UiRect::new(rect.right() - 38.0, rect.y + 11.0, 28.0, 26.0);
                let txt = if unplayed > 99 {
                    Cow::Borrowed("99+")
                } else {
                    Cow::Owned(unplayed.to_string())
                };
                canvas.draw_text(
                    (badge.center().0, badge.y + 4.5),
                    &txt,
                    TextStyle::new(
                        13.0,
                        if eased > 0.5 {
                            TvColors::TEXT_PRIMARY
                        } else {
                            TvColors::ACCENT_CONTRAST
                        },
                        FontWeight::Bold,
                    )
                    .with_align(TextAlign::Center),
                );
            }
        }
    }

    fn render_episodes(&self, canvas: &mut dyn ScreenCanvas, typo: TypographyScale, vis_y: f32) {
        struct EpisodeRowEntry {
            idx: usize,
            row_rect: UiRect,
            thumb_rect: UiRect,
            eased: f32,
            art_key: Option<String>,
            thumb_resident: bool,
        }

        let count = self.bundle.episodes.len();
        if count == 0 {
            return;
        }
        let total_h =
            46.0 + (count as f32) * EPISODE_ROW_H + ((count - 1) as f32) * EPISODE_ROW_GAP;
        if vis_y + total_h < -40.0 || vis_y > LOGICAL_HEIGHT + 40.0 {
            return;
        }

        let row_w = LOGICAL_WIDTH - HEADER_SIDE_PADDING * 2.0;
        let mut visible = Vec::with_capacity(8);
        for (i, ep) in self.bundle.episodes.iter().enumerate() {
            let ry = vis_y + 46.0 + (i as f32) * (EPISODE_ROW_H + EPISODE_ROW_GAP);
            if ry + EPISODE_ROW_H < -40.0 || ry > LOGICAL_HEIGHT + 40.0 {
                continue;
            }
            let eased = ease_out_cubic(self.episodes.anim.get(i).copied().unwrap_or(0.0));
            let row_rect = UiRect::new(HEADER_SIDE_PADDING, ry, row_w, EPISODE_ROW_H);
            let thumb_rect = UiRect::new(
                row_rect.x + 14.0,
                row_rect.y + 11.0,
                EPISODE_THUMB_W,
                EPISODE_THUMB_H,
            );
            let art_key = episode_artwork(ep).map(|(k, _, _, _)| k);
            visible.push(EpisodeRowEntry {
                idx: i,
                row_rect,
                thumb_rect,
                eased,
                art_key,
                thumb_resident: false,
            });
        }

        for row in &visible {
            let ep = &self.bundle.episodes[row.idx];
            let mut style =
                QuadStyle::solid(TvColors::BG_SURFACE.lerp(TvColors::BG_CARD, row.eased), 8.0);
            if row.eased > 0.01 {
                style = style
                    .with_border(3.5, TvColors::ACCENT.with_alpha(row.eased))
                    .with_shadow(
                        10.0 * row.eased,
                        TvColors::ACCENT.with_alpha(0.26 * row.eased),
                    );
            }
            canvas.draw_quad(row.row_rect, style);
            canvas.draw_quad(
                row.thumb_rect,
                QuadStyle::solid(TvColors::procedural_card_color(&ep.id), 4.0),
            );
        }

        for row in &mut visible {
            if let Some(ref key) = row.art_key {
                row.thumb_resident = canvas.draw_image(row.thumb_rect, key, 4.0, 1.0);
            }
        }

        for row in &visible {
            let ep = &self.bundle.episodes[row.idx];
            draw_overlay_progress_and_badge_quads(canvas, row.thumb_rect, ep);
            let mut rx = row.row_rect.right() - 24.0;
            if let Some(rt) = ep.formatted_runtime() {
                rx -= canvas.measure_text(&rt, typo.card_secondary_px, FontWeight::Medium) + 20.0;
            }
            if let Some(stars) = ep.community_rating.filter(|r| *r > 0.0) {
                let st = format!("{stars:.1}");
                let sw = canvas.measure_text(&st, typo.card_secondary_px, FontWeight::Bold);
                paint_star_glyph(
                    canvas,
                    (rx - sw - 12.0, row.row_rect.y + 27.0),
                    TvColors::STAR_RATING,
                );
            }
        }

        canvas.draw_text(
            (HEADER_SIDE_PADDING, vis_y + 6.0),
            "Episodes",
            TextStyle::new(
                typo.section_title_px,
                TvColors::TEXT_PRIMARY,
                FontWeight::Bold,
            ),
        );

        for row in &visible {
            let ep = &self.bundle.episodes[row.idx];
            if !row.thumb_resident {
                canvas.draw_text(
                    (row.thumb_rect.center().0, row.thumb_rect.center().1 - 11.0),
                    &ep.episode_code()
                        .unwrap_or_else(|| format!("E{}", row.idx + 1)),
                    TextStyle::new(
                        20.0,
                        TvColors::TEXT_PRIMARY.with_alpha(0.88),
                        FontWeight::Bold,
                    )
                    .with_align(TextAlign::Center),
                );
            }
            draw_overlay_badge_label(canvas, row.thumb_rect, ep);

            let info_x = row.thumb_rect.right() + 24.0;
            let info_w = (row.row_rect.right() - info_x - 24.0).max(200.0);
            let heading = ep
                .index_number
                .map(|n| format!("{n}. {}", ep.name))
                .unwrap_or_else(|| ep.name.clone());
            canvas.draw_text(
                (info_x, row.row_rect.y + 16.0),
                &heading,
                TextStyle::new(
                    21.0,
                    if row.eased > 0.5 {
                        TvColors::ACCENT
                    } else {
                        TvColors::TEXT_PRIMARY
                    },
                    FontWeight::Bold,
                )
                .with_max_width(info_w - 180.0),
            );

            let mut rx = row.row_rect.right() - 24.0;
            if let Some(rt) = ep.formatted_runtime() {
                canvas.draw_text(
                    (rx, row.row_rect.y + 18.0),
                    &rt,
                    TextStyle::new(
                        typo.card_secondary_px,
                        TvColors::TEXT_SECONDARY,
                        FontWeight::Medium,
                    )
                    .with_align(TextAlign::Right),
                );
                rx -= canvas.measure_text(&rt, typo.card_secondary_px, FontWeight::Medium) + 20.0;
            }
            if let Some(stars) = ep.community_rating.filter(|r| *r > 0.0) {
                let st = format!("{stars:.1}");
                canvas.draw_text(
                    (rx, row.row_rect.y + 18.0),
                    &st,
                    TextStyle::new(
                        typo.card_secondary_px,
                        TvColors::TEXT_PRIMARY,
                        FontWeight::Bold,
                    )
                    .with_align(TextAlign::Right),
                );
            }
            if let Some(ov) = ep.overview.as_deref().filter(|s| !s.is_empty()) {
                canvas.draw_text(
                    (info_x, row.row_rect.y + 52.0),
                    ov,
                    TextStyle::new(16.5, TvColors::TEXT_SECONDARY, FontWeight::Regular)
                        .with_max_width(info_w)
                        .with_max_lines(4),
                );
            }
        }
    }

    fn render_shelves(
        &self,
        canvas: &mut dyn ScreenCanvas,
        typo: TypographyScale,
        cast_y: Option<f32>,
        sim_y: Option<f32>,
    ) {
        struct PreparedShelfCard<'a> {
            image_rect: UiRect,
            artwork_key: Option<String>,
            fallback_seed: &'a str,
            primary_text: &'a str,
            secondary_text: Option<Cow<'a, str>>,
            progress_ratio: f32,
            played: bool,
            unplayed_count: Option<u32>,
            focus_progress: f32,
        }

        impl PreparedShelfCard<'_> {
            fn as_spec(&self) -> MediaCardSpec<'_> {
                MediaCardSpec {
                    image_rect: self.image_rect,
                    aspect: CardAspect::Poster2x3,
                    image_cache_key: self.artwork_key.as_deref(),
                    fallback_seed: self.fallback_seed,
                    primary_text: self.primary_text,
                    secondary_text: self.secondary_text.as_deref(),
                    progress_ratio: self.progress_ratio,
                    played: self.played,
                    unplayed_count: self.unplayed_count,
                    focus_progress: self.focus_progress,
                    overlay_center_label: false,
                }
            }
        }

        let ok = self.modal.is_none();
        let mut headings: Vec<(f32, &'static str)> = Vec::with_capacity(2);
        let mut cards: Vec<PreparedShelfCard<'_>> = Vec::with_capacity(16);

        if let Some(cy) = cast_y {
            let vis_y = cy - self.scroll_y;
            if vis_y + SHELF_TOTAL_H >= -40.0 && vis_y <= LOGICAL_HEIGHT + 40.0 {
                headings.push((vis_y, "Cast & Crew"));
                let cards_y = vis_y + 42.0 + SHELF_SCALE_PAD_Y;
                let active = ok && self.zone == DetailFocusZone::Cast;
                let mut deferred: Option<PreparedShelfCard<'_>> = None;

                for (i, p) in self.bundle.item.people.iter().enumerate() {
                    let x = HEADER_SIDE_PADDING + (i as f32) * (SHELF_CARD_W + SHELF_GAP_X)
                        - self.cast.scroll_x;
                    if x + SHELF_CARD_W < -60.0 || x > LOGICAL_WIDTH + 60.0 {
                        continue;
                    }
                    let prog = self.cast.anim.get(i).copied().unwrap_or(0.0);
                    let sub = p
                        .role
                        .as_deref()
                        .filter(|r| !r.is_empty())
                        .unwrap_or_else(|| person_role_label(&p.kind));
                    let entry = PreparedShelfCard {
                        image_rect: UiRect::new(x, cards_y, SHELF_CARD_W, SHELF_CARD_H),
                        artwork_key: person_artwork(p).map(|(k, _, _)| k),
                        fallback_seed: if p.id.is_empty() { &p.name } else { &p.id },
                        primary_text: &p.name,
                        secondary_text: Some(Cow::Borrowed(sub)),
                        progress_ratio: 0.0,
                        played: false,
                        unplayed_count: None,
                        focus_progress: prog,
                    };
                    if prog > 0.01 && active && i == self.cast.focused {
                        deferred = Some(entry);
                    } else {
                        cards.push(entry);
                    }
                }
                if let Some(focused_card) = deferred {
                    cards.push(focused_card);
                }
            }
        }

        if let Some(sy) = sim_y {
            let vis_y = sy - self.scroll_y;
            if vis_y + SHELF_TOTAL_H >= -40.0 && vis_y <= LOGICAL_HEIGHT + 40.0 {
                headings.push((vis_y, "More Like This"));
                let cards_y = vis_y + 42.0 + SHELF_SCALE_PAD_Y;
                let active = ok && self.zone == DetailFocusZone::Similar;
                let mut deferred: Option<PreparedShelfCard<'_>> = None;

                for (i, sim) in self.bundle.similar.iter().enumerate() {
                    let x = HEADER_SIDE_PADDING + (i as f32) * (SHELF_CARD_W + SHELF_GAP_X)
                        - self.similar.scroll_x;
                    if x + SHELF_CARD_W < -60.0 || x > LOGICAL_WIDTH + 60.0 {
                        continue;
                    }
                    let prog = self.similar.anim.get(i).copied().unwrap_or(0.0);
                    let primary =
                        if matches!(sim.kind, MediaItemKind::Episode | MediaItemKind::Season) {
                            sim.series_name
                                .as_deref()
                                .filter(|s| !s.trim().is_empty())
                                .unwrap_or(&sim.name)
                        } else {
                            &sim.name
                        };
                    let unplayed =
                        matches!(sim.kind, MediaItemKind::Series | MediaItemKind::Season)
                            .then_some(sim.user_data.unplayed_item_count)
                            .flatten();
                    let entry = PreparedShelfCard {
                        image_rect: UiRect::new(x, cards_y, SHELF_CARD_W, SHELF_CARD_H),
                        artwork_key: poster_artwork(sim).map(|(k, _, _, _)| k),
                        fallback_seed: if sim.id.is_empty() {
                            &sim.name
                        } else {
                            &sim.id
                        },
                        primary_text: primary,
                        secondary_text: sim.production_year.map(|y| Cow::Owned(y.to_string())),
                        progress_ratio: sim.progress_ratio(),
                        played: sim.user_data.played,
                        unplayed_count: unplayed,
                        focus_progress: prog,
                    };
                    if prog > 0.01 && active && i == self.similar.focused {
                        deferred = Some(entry);
                    } else {
                        cards.push(entry);
                    }
                }
                if let Some(focused_card) = deferred {
                    cards.push(focused_card);
                }
            }
        }

        if headings.is_empty() {
            return;
        }

        for card in &cards {
            paint_media_card_layer(canvas, &card.as_spec(), MediaCardLayer::ArtworkAndSurface);
        }
        for card in &cards {
            paint_media_card_layer(canvas, &card.as_spec(), MediaCardLayer::ChromeAndBadges);
        }
        for &(vis_y, heading) in &headings {
            canvas.draw_text(
                (HEADER_SIDE_PADDING, vis_y + 6.0),
                heading,
                TextStyle::new(
                    typo.section_title_px,
                    TvColors::TEXT_PRIMARY,
                    FontWeight::Bold,
                ),
            );
        }
        for card in &cards {
            paint_media_card_layer(canvas, &card.as_spec(), MediaCardLayer::Labels);
        }
    }

    fn render_track_modal(&self, canvas: &mut dyn ScreenCanvas, modal: TrackModal) {
        canvas.draw_quad(
            UiRect::new(0.0, 0.0, LOGICAL_WIDTH, LOGICAL_HEIGHT),
            QuadStyle::solid(TvColors::BACKDROP_SCRIM, 0.0),
        );
        let target = self.playback_target_item();
        let (title, entries, row, scroll): (&str, Vec<(String, bool)>, usize, usize) = match modal {
            TrackModal::Audio {
                focused_row,
                scroll_row,
            } => (
                "Select Audio Track",
                Self::streams_of_type(target, MediaStreamType::Audio)
                    .into_iter()
                    .map(|s| (s.label(), self.selected_audio_stream == Some(s.index)))
                    .collect(),
                focused_row,
                scroll_row,
            ),
            TrackModal::Subtitles {
                focused_row,
                scroll_row,
            } => {
                let mut list = vec![("Off".to_string(), self.selected_subtitle_stream.is_none())];
                list.extend(
                    Self::streams_of_type(target, MediaStreamType::Subtitle)
                        .into_iter()
                        .map(|s| (s.label(), self.selected_subtitle_stream == Some(s.index))),
                );
                ("Select Subtitles", list, focused_row, scroll_row)
            }
        };
        if entries.is_empty() {
            return;
        }
        let (sheet, rects) = modal_row_rects(entries.len());
        let (clamped, base) = sync_modal_window(row, scroll, entries.len(), rects.len());
        canvas.draw_quad(
            sheet,
            QuadStyle::solid(TvColors::BG_PAPER, 10.0)
                .with_border(1.5, TvColors::DIVIDER)
                .with_shadow(24.0, TvColors::CARD_SHADOW),
        );
        canvas.draw_text(
            (sheet.x + 30.0, sheet.y + 26.0),
            title,
            TextStyle::new(26.0, TvColors::TEXT_PRIMARY, FontWeight::Bold),
        );
        for (vi, rect) in rects.iter().enumerate() {
            let Some((lbl, active)) = entries.get(base + vi) else {
                break;
            };
            let focused = base + vi == clamped;
            canvas.draw_quad(
                *rect,
                QuadStyle::solid(
                    if focused {
                        TvColors::ACCENT
                    } else {
                        TvColors::ACTION_HOVER
                    },
                    6.0,
                ),
            );
            let fg = if focused {
                TvColors::ACCENT_CONTRAST
            } else {
                TvColors::TEXT_PRIMARY
            };
            canvas.draw_text(
                (rect.x + 20.0, rect.y + 14.0),
                lbl,
                TextStyle::new(
                    18.5,
                    fg,
                    if focused || *active {
                        FontWeight::Bold
                    } else {
                        FontWeight::Regular
                    },
                )
                .with_max_width(rect.w - 64.0),
            );
            if *active {
                paint_checkmark_glyph(
                    canvas,
                    rect.right() - 28.0,
                    rect.center().1,
                    14.0,
                    if focused {
                        TvColors::ACCENT_CONTRAST
                    } else {
                        TvColors::ACCENT
                    },
                );
            }
        }
    }
}

fn patch_item(item: &mut MediaItem, id: &str, played: Option<bool>, fav: Option<bool>) {
    if item.id == id {
        if let Some(p) = played {
            item.user_data.played = p;
            if p {
                item.user_data.playback_position_ticks = 0;
            }
        }
        if let Some(f) = fav {
            item.user_data.is_favorite = f;
        }
    }
}

fn signal_only(signal: DetailNavSignal) -> DetailInputResult {
    DetailInputResult {
        actions: Vec::new(),
        signal: Some(signal),
    }
}

fn season_label(season: &MediaItem, idx: usize) -> String {
    if !season.name.is_empty() {
        season.name.clone()
    } else {
        format!("Season {}", season.index_number.unwrap_or((idx + 1) as u32))
    }
}

fn person_role_label(kind: &PersonRoleKind) -> &str {
    match kind {
        PersonRoleKind::Director => "Director",
        PersonRoleKind::Writer => "Writer",
        PersonRoleKind::Producer => "Producer",
        PersonRoleKind::Creator => "Creator",
        PersonRoleKind::GuestStar => "Guest Star",
        PersonRoleKind::Composer => "Composer",
        PersonRoleKind::Actor => "Cast",
        PersonRoleKind::Other(s) => s.as_str(),
    }
}

fn hit_shelf(top_y: Option<f32>, len: usize, scroll_x: f32, x: f32, wy: f32) -> Option<usize> {
    let cy = top_y? + 42.0 + SHELF_SCALE_PAD_Y;
    (0..len).find(|&i| {
        UiRect::new(
            HEADER_SIDE_PADDING + (i as f32) * (SHELF_CARD_W + SHELF_GAP_X) - scroll_x,
            cy,
            SHELF_CARD_W,
            SHELF_CARD_H + SHELF_FOOTER_H,
        )
        .contains(x, wy)
    })
}

fn modal_row_rects(count: usize) -> (UiRect, Vec<UiRect>) {
    let vis = count.min(9);
    let h = 92.0 + (vis as f32) * 60.0 + 22.0;
    let sheet = UiRect::new(
        (LOGICAL_WIDTH - 640.0) * 0.5,
        (LOGICAL_HEIGHT - h) * 0.5,
        640.0,
        h,
    );
    let rows = (0..vis)
        .map(|i| {
            UiRect::new(
                sheet.x + 28.0,
                sheet.y + 82.0 + (i as f32) * 60.0,
                584.0,
                52.0,
            )
        })
        .collect();
    (sheet, rows)
}

fn logo_key(item: &MediaItem) -> Option<String> {
    let (id, tag) = item.best_logo_source()?;
    Some(format!("logo:{id}:{tag}:w600"))
}

fn poster_artwork(item: &MediaItem) -> Option<(String, String, ImageType, String)> {
    let (id, kind, tag) = item.best_poster_source()?;
    Some((
        format!("item:{id}:{}:{tag}:w360", kind.as_path_segment()),
        id.to_string(),
        kind,
        tag.to_string(),
    ))
}

fn episode_artwork(item: &MediaItem) -> Option<(String, String, ImageType, String)> {
    let (id, kind, tag) = item.best_landscape_source()?;
    Some((
        format!("item:{id}:{}:{tag}:w480", kind.as_path_segment()),
        id.to_string(),
        kind,
        tag.to_string(),
    ))
}

fn person_artwork(person: &PersonCredit) -> Option<(String, &str, &str)> {
    let id = person.id.trim();
    let tag = person.primary_image_tag.as_deref()?.trim();
    if id.is_empty() || tag.is_empty() {
        return None;
    }
    Some((format!("item:{id}:Primary:{tag}:w360"), id, tag))
}

#[allow(clippy::too_many_arguments)]
fn push_img(
    tracker: &mut RequestedImageTracker,
    out: &mut Vec<AppAction>,
    cache_key: String,
    item_id: &str,
    image_type: ImageType,
    tag: &str,
    max_width: u32,
    max_height: Option<u32>,
) {
    if tracker.mark_if_new(&cache_key) {
        out.push(AppAction::RequestImage {
            cache_key,
            item_id: item_id.to_string(),
            image_type,
            tag: Some(tag.to_string()),
            max_width,
            max_height,
        });
    }
}

fn unplayed_badge_label(item: &MediaItem) -> Option<Cow<'static, str>> {
    let unplayed = matches!(item.kind, MediaItemKind::Series | MediaItemKind::Season)
        .then_some(item.user_data.unplayed_item_count)
        .flatten()
        .unwrap_or(0);
    if unplayed == 0 {
        None
    } else if unplayed > 99 {
        Some(Cow::Borrowed("99+"))
    } else {
        Some(Cow::Owned(unplayed.to_string()))
    }
}

fn draw_overlay_progress_and_badge_quads(
    canvas: &mut dyn ScreenCanvas,
    rect: UiRect,
    item: &MediaItem,
) {
    let ratio = item.progress_ratio();
    if ratio > 0.005 && !item.user_data.played {
        let tr = UiRect::new(rect.x, rect.bottom() - 5.0, rect.w, 5.0);
        canvas.draw_quad(tr, QuadStyle::solid(TvColors::PROGRESS_TRACK, 2.0));
        canvas.draw_quad(
            UiRect::new(tr.x, tr.y, (rect.w * ratio).clamp(4.0, rect.w), 5.0),
            QuadStyle::solid(TvColors::ACCENT, 2.0),
        );
    }
    if let Some(txt) = unplayed_badge_label(item) {
        let bw = (canvas.measure_text(&txt, 14.5, FontWeight::Bold) + 16.0).max(28.0);
        let br = UiRect::new(rect.right() - bw - 8.0, rect.y + 8.0, bw, 28.0);
        canvas.draw_quad(br, QuadStyle::solid(TvColors::ACCENT, 14.0));
    } else if item.user_data.played {
        let br = UiRect::new(rect.right() - 36.0, rect.y + 8.0, 28.0, 28.0);
        canvas.draw_quad(br, QuadStyle::solid(TvColors::ACCENT, 14.0));
        paint_checkmark_glyph(
            canvas,
            br.center().0 - 1.0,
            br.center().1 + 0.5,
            13.0,
            TvColors::ACCENT_CONTRAST,
        );
    }
}

fn draw_overlay_badge_label(canvas: &mut dyn ScreenCanvas, rect: UiRect, item: &MediaItem) {
    if let Some(txt) = unplayed_badge_label(item) {
        let bw = (canvas.measure_text(&txt, 14.5, FontWeight::Bold) + 16.0).max(28.0);
        let br = UiRect::new(rect.right() - bw - 8.0, rect.y + 8.0, bw, 28.0);
        canvas.draw_text(
            (br.center().0, br.y + 5.5),
            &txt,
            TextStyle::new(14.5, TvColors::ACCENT_CONTRAST, FontWeight::Bold)
                .with_align(TextAlign::Center),
        );
    }
}

fn draw_overlay_progress_and_badge(canvas: &mut dyn ScreenCanvas, rect: UiRect, item: &MediaItem) {
    draw_overlay_progress_and_badge_quads(canvas, rect, item);
    draw_overlay_badge_label(canvas, rect, item);
}

fn format_hh_mm(ms: u64) -> String {
    let secs = ms / 1_000;
    let h = secs / 3_600;
    let m = ((secs % 3_600) / 60).max(u64::from(h == 0 && secs > 0));
    format!("{h:02}:{m:02}")
}

fn paint_play_triangle(canvas: &mut dyn ScreenCanvas, (cx, cy): (f32, f32), color: UiColor) {
    for (step, h) in [(0, 16.0), (1, 12.0), (2, 8.0), (3, 4.0)] {
        canvas.draw_quad(
            UiRect::new(cx - 5.0 + (step as f32) * 3.0, cy - h * 0.5, 3.4, h),
            QuadStyle::solid(color, 1.4),
        );
    }
}

fn paint_star_glyph(canvas: &mut dyn ScreenCanvas, (cx, cy): (f32, f32), color: UiColor) {
    canvas.draw_quad(
        UiRect::new(cx - 2.0, cy - 7.5, 4.0, 15.0),
        QuadStyle::solid(color, 1.5),
    );
    canvas.draw_quad(
        UiRect::new(cx - 7.5, cy - 2.0, 15.0, 4.0),
        QuadStyle::solid(color, 1.5),
    );
    canvas.draw_quad(
        UiRect::new(cx - 5.0, cy - 5.0, 10.0, 10.0),
        QuadStyle::solid(color, 2.5),
    );
}

fn paint_heart_glyph(canvas: &mut dyn ScreenCanvas, (cx, cy): (f32, f32), color: UiColor) {
    canvas.draw_quad(
        UiRect::new(cx - 7.5, cy - 6.5, 7.5, 7.5),
        QuadStyle::solid(color, 3.7),
    );
    canvas.draw_quad(
        UiRect::new(cx, cy - 6.5, 7.5, 7.5),
        QuadStyle::solid(color, 3.7),
    );
    canvas.draw_quad(
        UiRect::new(cx - 6.0, cy - 2.0, 12.0, 6.0),
        QuadStyle::solid(color, 2.0),
    );
    canvas.draw_quad(
        UiRect::new(cx - 3.5, cy + 2.5, 7.0, 4.5),
        QuadStyle::solid(color, 1.8),
    );
    canvas.draw_quad(
        UiRect::new(cx - 1.6, cy + 5.5, 3.2, 3.0),
        QuadStyle::solid(color, 1.2),
    );
}

#[cfg(test)]
mod tests {
    use beroe_models::{MediaSourceInfo, UserItemData, TICKS_PER_SECOND};

    use super::super::keyboard::{DrawCommand, DrawCommandList};
    use super::*;

    fn key_down(key: KeyCode) -> InputEvent {
        InputEvent::KeyDown { key, repeat: false }
    }

    fn sample_series_bundle() -> ItemDetailBundle {
        let streams = vec![
            MediaStream {
                index: 0,
                stream_type: MediaStreamType::Video,
                codec: "hevc".to_string(),
                width: Some(3840),
                height: Some(2160),
                video_range_type: Some("HDR10".to_string()),
                ..Default::default()
            },
            MediaStream {
                index: 1,
                stream_type: MediaStreamType::Audio,
                codec: "eac3".to_string(),
                language: Some("jpn".to_string()),
                channels: Some(6),
                is_default: true,
                ..Default::default()
            },
            MediaStream {
                index: 2,
                stream_type: MediaStreamType::Audio,
                codec: "aac".to_string(),
                language: Some("eng".to_string()),
                channels: Some(2),
                ..Default::default()
            },
            MediaStream {
                index: 3,
                stream_type: MediaStreamType::Subtitle,
                codec: "ass".to_string(),
                language: Some("eng".to_string()),
                is_default: true,
                ..Default::default()
            },
        ];
        let ep1 = MediaItem {
            id: "ep-1".to_string(),
            name: "Asteroid Blues".to_string(),
            kind: MediaItemKind::Episode,
            season_id: Some("sea-1".to_string()),
            parent_index_number: Some(1),
            index_number: Some(1),
            run_time_ticks: Some(24 * 60 * TICKS_PER_SECOND),
            community_rating: Some(8.7),
            primary_image_tag: Some("ep-tag-1".to_string()),
            overview: Some("Spike and Jet pursue a smuggling syndicate.".to_string()),
            user_data: UserItemData {
                playback_position_ticks: 15 * 60 * TICKS_PER_SECOND,
                ..Default::default()
            },
            media_sources: vec![MediaSourceInfo {
                id: "ms-ep1".to_string(),
                default_audio_stream_index: Some(1),
                default_subtitle_stream_index: Some(3),
                media_streams: streams,
                ..Default::default()
            }],
            ..Default::default()
        };
        let ep2 = MediaItem {
            id: "ep-2".to_string(),
            name: "Stray Dog Strut".to_string(),
            kind: MediaItemKind::Episode,
            season_id: Some("sea-1".to_string()),
            parent_index_number: Some(1),
            index_number: Some(2),
            run_time_ticks: Some(24 * 60 * TICKS_PER_SECOND),
            ..Default::default()
        };
        ItemDetailBundle {
            item: MediaItem {
                id: "ser-bebop".to_string(),
                name: "Cowboy Bebop".to_string(),
                kind: MediaItemKind::Series,
                production_year: Some(1998),
                official_rating: Some("TV-14".to_string()),
                community_rating: Some(8.9),
                overview: Some(
                    "Bounty hunters travel the solar system aboard the Bebop.".to_string(),
                ),
                primary_image_tag: Some("poster-tag".to_string()),
                backdrop_image_tags: vec!["bg-tag".to_string()],
                people: vec![PersonCredit {
                    id: "person-1".to_string(),
                    name: "Shinichiro Watanabe".to_string(),
                    role: Some("Director".to_string()),
                    kind: PersonRoleKind::Director,
                    primary_image_tag: Some("cast-tag-1".to_string()),
                    ..Default::default()
                }],
                ..Default::default()
            },
            next_up: Some(ep1.clone()),
            seasons: vec![
                MediaItem {
                    id: "sea-1".to_string(),
                    name: "Season 1".to_string(),
                    kind: MediaItemKind::Season,
                    index_number: Some(1),
                    user_data: UserItemData {
                        unplayed_item_count: Some(5),
                        ..Default::default()
                    },
                    ..Default::default()
                },
                MediaItem {
                    id: "sea-2".to_string(),
                    name: "Specials".to_string(),
                    kind: MediaItemKind::Season,
                    index_number: Some(0),
                    ..Default::default()
                },
            ],
            episodes: vec![ep1, ep2],
            similar: vec![MediaItem {
                id: "ser-cham".to_string(),
                name: "Samurai Champloo".to_string(),
                kind: MediaItemKind::Series,
                production_year: Some(2004),
                primary_image_tag: Some("sim-tag".to_string()),
                ..Default::default()
            }],
        }
    }

    #[test]
    fn detail_keyboard_navigation_covers_tracks_seasons_and_cast() {
        let mut screen = DetailScreen::new("ser-bebop");
        let imgs = screen.apply_event(&CoreEvent::ItemDetailLoaded {
            detail: Box::new(sample_series_bundle()),
        });
        assert!(!imgs.is_empty());
        assert_eq!(screen.selected_audio_stream_index(), Some(1));
        assert_eq!(screen.selected_subtitle_stream_index(), Some(3));

        let _ = screen.tick(0.25);
        let mut canvas = DrawCommandList::new();
        canvas.mark_texture_resident("backdrop:ser-bebop:bg-tag:w1280");
        screen.render(&mut canvas);
        for expected in ["Resume from 00:15", "4K", "HDR10", "EAC3 5.1"] {
            assert!(canvas
                .commands()
                .iter()
                .any(|c| matches!(c, DrawCommand::Text { text, .. } if text == expected)));
        }
        assert!(canvas.commands().iter().any(|c| matches!(
            c,
            DrawCommand::Gradient {
                vertical: false,
                ..
            }
        )));
        assert!(canvas
            .commands()
            .iter()
            .any(|c| matches!(c, DrawCommand::Gradient { vertical: true, .. })));

        for k in [KeyCode::Right, KeyCode::Right, KeyCode::Ok, KeyCode::Down] {
            let _ = screen.handle_input(&key_down(k));
        }
        let a_res = screen.handle_input(&key_down(KeyCode::Ok));
        assert_eq!(
            a_res.actions,
            vec![AppAction::SelectAudioTrack { stream_index: 2 }]
        );

        for k in [KeyCode::Right, KeyCode::Ok, KeyCode::Up] {
            let _ = screen.handle_input(&key_down(k));
        }
        let s_res = screen.handle_input(&key_down(KeyCode::Ok));
        assert_eq!(
            s_res.actions,
            vec![AppAction::SelectSubtitleTrack { stream_index: None }]
        );
        assert_eq!(screen.selected_subtitle_stream_index(), None);

        let fav_res = screen.handle_input(&key_down(KeyCode::Yellow));
        assert_eq!(
            fav_res.actions,
            vec![AppAction::SetFavorite {
                item_id: "ser-bebop".to_string(),
                favorite: true,
            }]
        );
        for _ in 0..3 {
            let _ = screen.handle_input(&key_down(KeyCode::Left));
        }
        let play_res = screen.handle_input(&key_down(KeyCode::Ok));
        assert_eq!(
            play_res.actions,
            vec![AppAction::StartPlayback {
                item_id: "ep-1".to_string(),
                media_source_id: Some("ms-ep1".to_string()),
                start_position_ms: Some(900_000),
                audio_stream_index: Some(2),
                subtitle_stream_index: Some(None),
            }]
        );

        let _ = screen.handle_input(&key_down(KeyCode::Down));
        assert_eq!(screen.focused_zone(), DetailFocusZone::SeasonTabs);
        let _ = screen.handle_input(&key_down(KeyCode::Right));
        let sea_res = screen.handle_input(&key_down(KeyCode::Ok));
        assert_eq!(
            sea_res.actions,
            vec![AppAction::LoadSeasonEpisodes {
                series_id: "ser-bebop".to_string(),
                season_id: "sea-2".to_string(),
            }]
        );

        let _ = screen.handle_input(&key_down(KeyCode::Down));
        assert_eq!(screen.focused_zone(), DetailFocusZone::Episodes);
        let _ = screen.handle_input(&key_down(KeyCode::Down));
        let ep_play = screen.handle_input(&key_down(KeyCode::Play));
        assert!(
            matches!(ep_play.actions.as_slice(), [AppAction::StartPlayback { item_id, .. }] if item_id == "ep-2")
        );

        let _ = screen.handle_input(&key_down(KeyCode::Down));
        assert_eq!(screen.focused_zone(), DetailFocusZone::Cast);
        let snap = screen.capture_snapshot();
        let _ = screen.handle_input(&key_down(KeyCode::Down));
        assert_eq!(screen.focused_zone(), DetailFocusZone::Similar);
        let sim_res = screen.handle_input(&key_down(KeyCode::Ok));
        assert_eq!(
            sim_res.actions,
            vec![AppAction::OpenItemDetail {
                item_id: "ser-cham".to_string(),
            }]
        );

        screen.restore_snapshot(&snap);
        assert_eq!(screen.focused_zone(), DetailFocusZone::Cast);
        let back_res = screen.handle_input(&key_down(KeyCode::Back));
        assert_eq!(back_res.signal, Some(DetailNavSignal::NavigateBack));
    }

    #[test]
    fn pointer_hover_click_and_wheel_drive_actions_and_episodes() {
        let mut screen = DetailScreen::from_bundle(sample_series_bundle());
        let btns = screen.action_button_rects();
        let (_, rect) = btns
            .iter()
            .find(|(k, _)| *k == DetailActionKind::TogglePlayed)
            .expect("missing played button");
        let (cx, cy) = rect.center();
        let click_res = screen.handle_input(&InputEvent::PointerDown {
            x: cx,
            y: cy,
            button: PointerButton::Primary,
        });
        assert_eq!(
            click_res.actions,
            vec![AppAction::SetPlayed {
                item_id: "ser-bebop".to_string(),
                played: true,
            }]
        );

        let _ = screen.handle_input(&InputEvent::PointerWheel {
            x: 960.0,
            y: 540.0,
            delta_x: 0.0,
            delta_y: -5.0,
        });
        let _ = screen.tick(0.5);
        let (_, eps_y, _, _, _) = screen.section_offsets();
        if let Some(ey) = eps_y {
            let vis_ep1_y = ey + 46.0 + 40.0 - screen.scroll_y;
            let ep_click = screen.handle_input(&InputEvent::PointerDown {
                x: 400.0,
                y: vis_ep1_y,
                button: PointerButton::Primary,
            });
            assert!(matches!(
                ep_click.actions.as_slice(),
                [AppAction::StartPlayback { item_id, .. }] if item_id == "ep-1"
            ));
        }
    }

    #[test]
    fn detail_renders_errors_and_scrolls_long_track_list() {
        let mut loading_screen = DetailScreen::new("missing-id");
        let _ = loading_screen.apply_event(&CoreEvent::Error {
            context: "detail".into(),
            message: "404 Not Found".into(),
        });
        assert_eq!(loading_screen.focused_zone(), DetailFocusZone::Header);
        let mut err_canvas = DrawCommandList::new();
        loading_screen.render(&mut err_canvas);
        assert!(err_canvas
            .commands()
            .iter()
            .any(|c| matches!(c, DrawCommand::Text { text, .. } if text == "Item unavailable.")));

        let mut bundle = sample_series_bundle();
        if let Some(ms) = bundle
            .next_up
            .as_mut()
            .and_then(|e| e.media_sources.first_mut())
        {
            for idx in 10..24 {
                ms.media_streams.push(MediaStream {
                    index: idx,
                    stream_type: MediaStreamType::Subtitle,
                    codec: "subrip".into(),
                    display_title: Some(format!("Sub #{idx}")),
                    ..Default::default()
                });
            }
        }
        let mut screen = DetailScreen::from_bundle(bundle);

        let _ = screen.handle_input(&key_down(KeyCode::Subtitles));
        for _ in 0..11 {
            let _ = screen.handle_input(&key_down(KeyCode::Down));
        }
        let (_, rects) = modal_row_rects(16);
        let (r0x, r0y) = rects[0].center();
        let _ = screen.handle_input(&InputEvent::PointerMove {
            x: r0x,
            y: r0y,
            dx: 2.0,
            dy: 0.0,
        });
        let _ = screen.handle_input(&InputEvent::PointerMove {
            x: r0x + 4.0,
            y: r0y,
            dx: 4.0,
            dy: 0.0,
        });
        let pick = screen.handle_input(&key_down(KeyCode::Ok));
        assert!(matches!(
            pick.actions.as_slice(),
            [AppAction::SelectSubtitleTrack {
                stream_index: Some(_)
            }]
        ));

        let btns = screen.action_button_rects();
        let (_, played_rect) = btns
            .into_iter()
            .find(|(k, _)| *k == DetailActionKind::TogglePlayed)
            .expect("missing played button");
        let _ = screen.handle_input(&InputEvent::PointerDown {
            x: played_rect.center().0,
            y: played_rect.center().1,
            button: PointerButton::Primary,
        });
        let mut after_canvas = DrawCommandList::new();
        screen.render(&mut after_canvas);
        assert!(!after_canvas.commands().iter().any(
            |c| matches!(c, DrawCommand::Text { text, .. } if text.starts_with("Resume from"))
        ));
        assert!(after_canvas
            .commands()
            .iter()
            .any(|c| matches!(c, DrawCommand::Text { text, .. } if text == "Play")));
    }

    #[test]
    fn detail_clearlogo_artwork_sources_batched_shelves_and_activity_flags() {
        let mut bundle = sample_series_bundle();
        bundle.item.logo_image_tag = Some("bebop-logo".to_string());
        if let Some(sim) = bundle.similar.first_mut() {
            sim.kind = MediaItemKind::Episode;
            sim.series_id = Some("ser-cham".to_string());
            sim.series_name = Some("Samurai Champloo".to_string());
            sim.primary_image_tag = Some("cham-ep-grab".to_string());
            sim.primary_image_aspect_ratio = Some(1.7777778);
            sim.series_primary_image_tag = Some("cham-series-poster".to_string());
        }

        let mut screen = DetailScreen::new("ser-bebop");
        let actions = screen.apply_event(&CoreEvent::ItemDetailLoaded {
            detail: Box::new(bundle),
        });
        assert!(actions.iter().any(|a| matches!(
            a,
            AppAction::RequestImage {
                cache_key,
                item_id,
                image_type: ImageType::Logo,
                tag: Some(tag),
                max_width: 600,
                ..
            } if cache_key == "logo:ser-bebop:bebop-logo:w600"
                && item_id == "ser-bebop"
                && tag == "bebop-logo"
        )));
        assert!(actions.iter().any(|a| matches!(
            a,
            AppAction::RequestImage {
                cache_key,
                item_id,
                image_type: ImageType::Primary,
                tag: Some(tag),
                max_width: 360,
                ..
            } if cache_key == "item:ser-bebop:Primary:poster-tag:w360"
                && item_id == "ser-bebop"
                && tag == "poster-tag"
        )));
        assert!(actions.iter().any(|a| matches!(
            a,
            AppAction::RequestImage {
                cache_key,
                item_id,
                image_type: ImageType::Primary,
                tag: Some(tag),
                max_width: 480,
                ..
            } if cache_key == "item:ep-1:Primary:ep-tag-1:w480"
                && item_id == "ep-1"
                && tag == "ep-tag-1"
        )));

        let mut fallback_canvas = DrawCommandList::new();
        fallback_canvas.mark_texture_resident("item:ser-bebop:Primary:poster-tag:w360");
        screen.render(&mut fallback_canvas);
        assert!(fallback_canvas
            .commands()
            .iter()
            .any(|c| matches!(c, DrawCommand::Text { text, .. } if text == "Cowboy Bebop")));

        let mut logo_canvas = DrawCommandList::new();
        logo_canvas.mark_texture_resident("item:ser-bebop:Primary:poster-tag:w360");
        logo_canvas.mark_texture_resident("logo:ser-bebop:bebop-logo:w600");
        screen.render(&mut logo_canvas);
        assert!(logo_canvas.commands().iter().any(|c| matches!(
            c,
            DrawCommand::Image { cache_key, .. } if cache_key == "logo:ser-bebop:bebop-logo:w600"
        )));
        assert!(!logo_canvas.commands().iter().any(|c| matches!(
            c,
            DrawCommand::Text { text, style, .. }
                if text == "Cowboy Bebop" && (style.size_px - TypographyScale::TV_1080P.hero_title_px).abs() < 0.1
        )));

        // Navigate down to More Like This and verify scroll/animation tracking + shelf artwork requests.
        let mut scroll_actions = Vec::new();
        for _ in 0..5 {
            let _ = screen.handle_input(&key_down(KeyCode::Down));
        }
        assert_eq!(screen.focused_zone(), DetailFocusZone::Similar);
        assert!(screen.is_scrolling());
        assert!(screen.is_animating());

        for _ in 0..40 {
            scroll_actions.extend(screen.tick(0.05));
        }
        assert!(!screen.is_scrolling());
        assert!(!screen.is_animating());
        let all_actions: Vec<&AppAction> = actions.iter().chain(scroll_actions.iter()).collect();
        assert!(all_actions.iter().any(|a| matches!(
            a,
            AppAction::RequestImage {
                cache_key,
                item_id,
                image_type: ImageType::Primary,
                tag: Some(tag),
                max_width: 360,
                ..
            } if cache_key == "item:person-1:Primary:cast-tag-1:w360"
                && item_id == "person-1"
                && tag == "cast-tag-1"
        )));
        assert!(all_actions.iter().any(|a| matches!(
            a,
            AppAction::RequestImage {
                cache_key,
                item_id,
                image_type: ImageType::Primary,
                tag: Some(tag),
                max_width: 360,
                ..
            } if cache_key == "item:ser-cham:Primary:cham-series-poster:w360"
                && item_id == "ser-cham"
                && tag == "cham-series-poster"
        )));

        let mut shelf_canvas = DrawCommandList::new();
        shelf_canvas.mark_texture_resident("item:person-1:Primary:cast-tag-1:w360");
        shelf_canvas.mark_texture_resident("item:ser-cham:Primary:cham-series-poster:w360");
        screen.render(&mut shelf_canvas);
        let cast_img_pos = shelf_canvas
            .commands()
            .iter()
            .position(|c| matches!(c, DrawCommand::Image { cache_key, .. } if cache_key == "item:person-1:Primary:cast-tag-1:w360"))
            .expect("cast image drawn");
        let sim_img_pos = shelf_canvas
            .commands()
            .iter()
            .position(|c| matches!(c, DrawCommand::Image { cache_key, .. } if cache_key == "item:ser-cham:Primary:cham-series-poster:w360"))
            .expect("similar image drawn");
        let cast_lbl_pos = shelf_canvas
            .commands()
            .iter()
            .position(
                |c| matches!(c, DrawCommand::Text { text, .. } if text == "Shinichiro Watanabe"),
            )
            .expect("cast label drawn");
        assert!(sim_img_pos < cast_lbl_pos && cast_img_pos < cast_lbl_pos);
    }
}
