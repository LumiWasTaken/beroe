use std::borrow::Cow;

use beroe_backend::{InputEvent, KeyCode, PointerButton};
use beroe_models::{
    AppAction, AuthSession, CardAspect, ChapterInfo, CoreEvent, ImageType, ItemDetailBundle,
    MediaItem, MediaItemKind, MediaSourceInfo, MediaStream, MediaStreamType, PersonCredit,
    PersonRoleKind, UserSettings,
};

use crate::theme::{CardMetrics, TypographyScale};

use super::header::{
    current_24h_clock_hm, HeaderEvent, HeaderTabId, HeaderTabItem, TopHeaderBar, HEADER_HEIGHT,
    HEADER_SIDE_PADDING,
};
use super::keyboard::{
    compute_safe_zone_scroll_x, ease_out_cubic, exp_smooth, paint_checkmark_glyph,
    paint_media_card_layer, step_focus_progress, FontWeight, MediaCardLayer, MediaCardSpec,
    QuadStyle, RequestedImageTracker, ScreenCanvas, TextAlign, TextStyle, TvColors, UiColor,
    UiRect, LOGICAL_HEIGHT, LOGICAL_WIDTH,
};

const HERO_TOP_Y: f32 = HEADER_HEIGHT + 18.0;
const HERO_POSTER_X: f32 = 96.0;
const HERO_POSTER_W: f32 = 336.0;
const HERO_POSTER_H: f32 = 504.0;
const HERO_RIGHT_X: f32 = 484.0;
const HERO_RIGHT_W: f32 = 1340.0;
const HERO_MIN_SECTION_H: f32 = 532.0;

const PILL_LABEL_COL_W: f32 = 82.0;
const PILL_H: f32 = 34.0;
const PILL_GAP_X: f32 = 10.0;
const PILL_GAP_Y: f32 = 10.0;

const SECTION_GAP_Y: f32 = 48.0;
const SEASON_BAR_H: f32 = 104.0;
const EPISODE_ROW_H: f32 = 184.0;
const EPISODE_ROW_GAP: f32 = 14.0;
const EPISODE_THUMB_W: f32 = 288.0;
const EPISODE_THUMB_H: f32 = 162.0;

const SHELF_CARD_W: f32 = CardMetrics::TV_1080P.portrait_carousel_width_px;
const SHELF_CARD_H: f32 = 450.0;
const THUMB_SHELF_CARD_W: f32 = CardMetrics::TV_1080P.thumb_carousel_width_px;
const THUMB_SHELF_CARD_H: f32 = 254.0;
const SHELF_GAP_X: f32 = 18.0;
const SHELF_SCALE_PAD_Y: f32 = CardMetrics::TV_1080P.row_scale_padding_px;
const SHELF_FOOTER_H: f32 = 58.0;
const SHELF_TOTAL_H: f32 = 42.0 + SHELF_SCALE_PAD_Y * 2.0 + SHELF_CARD_H + SHELF_FOOTER_H + 16.0;
const THUMB_SHELF_TOTAL_H: f32 =
    42.0 + SHELF_SCALE_PAD_Y * 2.0 + THUMB_SHELF_CARD_H + SHELF_FOOTER_H + 16.0;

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
    PlayTrailer,
    SelectVersion,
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
    Genres,
    Tags,
    Chapters,
    SeasonTabs,
    Episodes,
    Extras,
    Cast,
    Similar,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DetailFocusSnapshot {
    pub item_id: String,
    pub zone: DetailFocusZone,
    pub action_index: usize,
    pub genre_index: usize,
    pub tag_index: usize,
    pub selected_media_source: usize,
    pub selected_season: usize,
    pub focused_season_tab: usize,
    pub focused_episode: usize,
    pub chapters_state: (usize, f32),
    pub extras_state: (usize, f32),
    pub cast_state: (usize, f32),
    pub similar_state: (usize, f32),
    pub scroll_y: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TrackModal {
    Version {
        focused_row: usize,
        scroll_row: usize,
    },
    Audio {
        focused_row: usize,
        scroll_row: usize,
    },
    Subtitles {
        focused_row: usize,
        scroll_row: usize,
    },
}

#[derive(Clone, Copy, Debug, Default)]
struct SectionOffsets {
    chapters_y: Option<f32>,
    seasons_y: Option<f32>,
    episodes_y: Option<f32>,
    extras_y: Option<f32>,
    cast_y: Option<f32>,
    similar_y: Option<f32>,
    total_h: f32,
}

#[derive(Clone, Debug)]
struct HeroLayout {
    crumb_y: Option<f32>,
    title_y: f32,
    logo_box: (f32, f32),
    original_title_y: Option<f32>,
    facts_y: Option<f32>,
    badges_y: Option<f32>,
    action_rects: Vec<(DetailActionKind, UiRect)>,
    tagline_y: Option<f32>,
    overview_y: Option<f32>,
    overview_max_lines: usize,
    credits_y: Option<f32>,
    genres_label_y: Option<f32>,
    genre_rects: Vec<UiRect>,
    tags_label_y: Option<f32>,
    tag_rects: Vec<UiRect>,
    hero_height: f32,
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
        self.step_card_shelf_sized(dir, len, SHELF_CARD_W);
    }

    fn step_card_shelf_sized(&mut self, dir: isize, len: usize, card_w: f32) {
        if len == 0 {
            return;
        }
        self.focused = (self.focused as isize + dir).clamp(0, len as isize - 1) as usize;
        let left = HEADER_SIDE_PADDING + (self.focused as f32) * (card_w + SHELF_GAP_X);
        let total = HEADER_SIDE_PADDING * 2.0
            + (len as f32) * card_w
            + (len.saturating_sub(1) as f32) * SHELF_GAP_X;
        self.target_x = compute_safe_zone_scroll_x(
            self.target_x,
            left,
            card_w,
            total,
            LOGICAL_WIDTH,
            self.focused == 0,
        );
    }
}

type ResolvedArtwork = (String, String, ImageType, String);

#[derive(Clone, Debug)]
pub struct DetailScreen {
    item_id: String,
    bundle: ItemDetailBundle,
    is_loading: bool,
    header: TopHeaderBar,
    zone: DetailFocusZone,
    actions: StripFocus,
    genres: StripFocus,
    tags: StripFocus,
    selected_media_source: usize,
    selected_audio_stream: Option<u32>,
    selected_subtitle_stream: Option<u32>,
    audio_overridden: bool,
    subtitle_overridden: bool,
    modal: Option<TrackModal>,
    chapters: StripFocus,
    selected_season: usize,
    seasons: StripFocus,
    episodes: StripFocus,
    extras: StripFocus,
    cast: StripFocus,
    similar: StripFocus,
    scroll_y: f32,
    target_scroll_y: f32,
    enable_backdrops: bool,
    settings: UserSettings,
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
        let default_settings = UserSettings {
            enable_backdrops: true,
            ..UserSettings::default_tv()
        };
        Self {
            item_id: item_id.into(),
            bundle: ItemDetailBundle::default(),
            is_loading: true,
            header,
            zone: DetailFocusZone::Actions,
            actions,
            genres: StripFocus::default(),
            tags: StripFocus::default(),
            selected_media_source: 0,
            selected_audio_stream: None,
            selected_subtitle_stream: None,
            audio_overridden: false,
            subtitle_overridden: false,
            modal: None,
            chapters: StripFocus::default(),
            selected_season: 0,
            seasons: StripFocus::default(),
            episodes: StripFocus::default(),
            extras: StripFocus::default(),
            cast: StripFocus::default(),
            similar: StripFocus::default(),
            scroll_y: 0.0,
            target_scroll_y: 0.0,
            enable_backdrops: true,
            settings: default_settings,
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
            settings: self.settings.clone(),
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

    pub const fn selected_media_source_index(&self) -> usize {
        self.selected_media_source
    }

    pub fn selected_media_source_id(&self) -> Option<&str> {
        let t = self.playback_target_item();
        self.selected_source(t)
            .map(|m| m.id.as_str())
            .filter(|s| !s.is_empty())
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
        self.settings = settings.clone();
        if !self.bundle.item.id.is_empty() && (!self.audio_overridden || !self.subtitle_overridden)
        {
            self.sync_unoverridden_tracks();
        }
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
            || self.chapters.is_scrolling()
            || self.seasons.is_scrolling()
            || self.episodes.is_scrolling()
            || self.extras.is_scrolling()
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
            || self.genres.is_animating(
                ok && self.zone == DetailFocusZone::Genres,
                self.bundle.item.genres.len(),
            )
            || self.tags.is_animating(
                ok && self.zone == DetailFocusZone::Tags,
                self.bundle.item.tags.len(),
            )
            || self.chapters.is_animating(
                ok && self.zone == DetailFocusZone::Chapters,
                self.active_chapters().len(),
            )
            || self.seasons.is_animating(
                ok && self.zone == DetailFocusZone::SeasonTabs,
                self.bundle.seasons.len(),
            )
            || self.episodes.is_animating(
                ok && self.zone == DetailFocusZone::Episodes,
                self.bundle.episodes.len(),
            )
            || self.extras.is_animating(
                ok && self.zone == DetailFocusZone::Extras,
                self.combined_extras().len(),
            )
            || self.cast.is_animating(
                ok && self.zone == DetailFocusZone::Cast,
                self.bundle.item.people.len(),
            )
            || self.similar.is_animating(
                ok && self.zone == DetailFocusZone::Similar,
                self.similar_shelf_items().len(),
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
            genre_index: self.genres.focused,
            tag_index: self.tags.focused,
            selected_media_source: self.selected_media_source,
            selected_season: self.selected_season,
            focused_season_tab: self.seasons.focused,
            focused_episode: self.episodes.focused,
            chapters_state: (self.chapters.focused, self.chapters.target_x),
            extras_state: (self.extras.focused, self.extras.target_x),
            cast_state: (self.cast.focused, self.cast.target_x),
            similar_state: (self.similar.focused, self.similar.target_x),
            scroll_y: self.target_scroll_y,
        }
    }

    pub fn restore_snapshot(&mut self, snap: &DetailFocusSnapshot) {
        if snap.item_id != self.item_id {
            return;
        }
        let max_src = self
            .playback_target_item()
            .media_sources
            .len()
            .saturating_sub(1);
        if self.selected_media_source != snap.selected_media_source.min(max_src) {
            self.selected_media_source = snap.selected_media_source.min(max_src);
            self.sync_default_tracks();
        }
        self.zone = snap.zone;
        self.actions.focused = snap
            .action_index
            .min(self.action_buttons().len().saturating_sub(1));
        self.genres.focused = snap
            .genre_index
            .min(self.bundle.item.genres.len().saturating_sub(1));
        self.tags.focused = snap
            .tag_index
            .min(self.bundle.item.tags.len().saturating_sub(1));
        self.selected_season = snap
            .selected_season
            .min(self.bundle.seasons.len().saturating_sub(1));
        self.seasons.focused = snap
            .focused_season_tab
            .min(self.bundle.seasons.len().saturating_sub(1));
        self.episodes.focused = snap
            .focused_episode
            .min(self.bundle.episodes.len().saturating_sub(1));
        self.chapters.focused = snap
            .chapters_state
            .0
            .min(self.active_chapters().len().saturating_sub(1));
        self.chapters.scroll_x = snap.chapters_state.1;
        self.chapters.target_x = snap.chapters_state.1;
        self.extras.focused = snap
            .extras_state
            .0
            .min(self.combined_extras().len().saturating_sub(1));
        self.extras.scroll_x = snap.extras_state.1;
        self.extras.target_x = snap.extras_state.1;
        self.cast.focused = snap
            .cast_state
            .0
            .min(self.bundle.item.people.len().saturating_sub(1));
        self.cast.scroll_x = snap.cast_state.1;
        self.cast.target_x = snap.cast_state.1;
        self.similar.focused = snap
            .similar_state
            .0
            .min(self.similar_shelf_items().len().saturating_sub(1));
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
        self.selected_media_source = 0;
        self.selected_season = init_sea;
        self.genres.reset(self.bundle.item.genres.len(), 0);
        self.tags.reset(self.bundle.item.tags.len(), 0);
        self.chapters.reset(self.active_chapters().len(), 0);
        self.seasons.reset(self.bundle.seasons.len(), init_sea);
        self.episodes.reset(self.bundle.episodes.len(), 0);
        self.extras.reset(self.combined_extras().len(), 0);
        self.cast.reset(self.bundle.item.people.len(), 0);
        self.similar.reset(self.similar_shelf_items().len(), 0);
        self.sync_default_tracks();
        let btn_len = self.action_buttons().len();
        self.actions.reset(btn_len, 0);
        if let Some(first) = self.actions.anim.first_mut() {
            *first = 1.0;
        }
        if btn_len > 0 {
            self.zone = DetailFocusZone::Actions;
        } else if let Some(&z) = self.active_zones().get(1) {
            self.zone = z;
        }
    }

    fn sync_default_tracks(&mut self) {
        self.audio_overridden = false;
        self.subtitle_overridden = false;
        self.sync_unoverridden_tracks();
    }

    fn sync_unoverridden_tracks(&mut self) {
        let src_count = self.playback_target_item().media_sources.len();
        self.selected_media_source = self.selected_media_source.min(src_count.saturating_sub(1));
        let (audio_idx, sub_idx) = {
            let t = self.playback_target_item();
            let src = self.selected_source(t);
            let audio = Self::streams_of_type_for_source(
                t,
                self.selected_media_source,
                MediaStreamType::Audio,
            );
            let subs = Self::streams_of_type_for_source(
                t,
                self.selected_media_source,
                MediaStreamType::Subtitle,
            );
            let a = if self.audio_overridden {
                self.selected_audio_stream
            } else {
                beroe_models::select_preferred_audio_stream(
                    &audio,
                    src.and_then(|s| s.default_audio_stream_index),
                    None,
                    &self.settings,
                )
            };
            let s = if self.subtitle_overridden {
                self.selected_subtitle_stream
            } else {
                let audio_lang = a
                    .and_then(|idx| audio.iter().find(|st| st.index == idx))
                    .and_then(|st| st.language.as_deref());
                beroe_models::select_preferred_subtitle_stream(
                    &subs,
                    src.and_then(|s| s.default_subtitle_stream_index),
                    audio_lang,
                    &self.settings,
                )
            };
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
                for ex in &mut self.bundle.extras {
                    patch_item(ex, item_id, *played, *favorite);
                }
                for tr in &mut self.bundle.local_trailers {
                    patch_item(tr, item_id, *played, *favorite);
                }
                for cr in &mut self.bundle.person_credits {
                    patch_item(cr, item_id, *played, *favorite);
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
        self.genres.anim.resize(self.bundle.item.genres.len(), 0.0);
        self.genres
            .tick(ok && self.zone == DetailFocusZone::Genres, dt);
        self.tags.anim.resize(self.bundle.item.tags.len(), 0.0);
        self.tags.tick(ok && self.zone == DetailFocusZone::Tags, dt);
        self.chapters.anim.resize(self.active_chapters().len(), 0.0);
        self.chapters
            .tick(ok && self.zone == DetailFocusZone::Chapters, dt);
        self.seasons
            .tick(ok && self.zone == DetailFocusZone::SeasonTabs, dt);
        self.episodes
            .tick(ok && self.zone == DetailFocusZone::Episodes, dt);
        self.extras.anim.resize(self.combined_extras().len(), 0.0);
        self.extras
            .tick(ok && self.zone == DetailFocusZone::Extras, dt);
        self.cast.tick(ok && self.zone == DetailFocusZone::Cast, dt);
        self.similar
            .anim
            .resize(self.similar_shelf_items().len(), 0.0);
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

    fn active_chapters(&self) -> &[ChapterInfo] {
        if self.bundle.item.is_playable() {
            &self.bundle.item.chapters
        } else {
            &[]
        }
    }

    fn combined_extras(&self) -> Vec<&MediaItem> {
        let mut out: Vec<&MediaItem> =
            Vec::with_capacity(self.bundle.local_trailers.len() + self.bundle.extras.len());
        for item in self
            .bundle
            .local_trailers
            .iter()
            .chain(self.bundle.extras.iter())
        {
            if !item.id.is_empty() && out.iter().any(|e| e.id == item.id) {
                continue;
            }
            out.push(item);
        }
        out
    }

    fn similar_shelf_items(&self) -> &[MediaItem] {
        if self.bundle.item.kind == MediaItemKind::Person {
            self.bundle.person_appears_in()
        } else {
            &self.bundle.similar
        }
    }

    fn similar_shelf_heading(&self) -> &'static str {
        match self.bundle.item.kind {
            MediaItemKind::Person => "Appears In",
            MediaItemKind::BoxSet => "In This Collection",
            MediaItemKind::Folder | MediaItemKind::CollectionFolder => "Items",
            _ => "More Like This",
        }
    }

    fn extras_shelf_heading(&self) -> &'static str {
        if self.bundle.local_trailers.is_empty() {
            "Special Features"
        } else if self.bundle.extras.is_empty() {
            "Trailers"
        } else {
            "Trailers & Special Features"
        }
    }

    fn selected_source<'a>(&self, item: &'a MediaItem) -> Option<&'a MediaSourceInfo> {
        if item.id == self.playback_target_item().id {
            item.media_sources
                .get(self.selected_media_source)
                .or_else(|| item.media_sources.first())
        } else {
            item.media_sources.first()
        }
    }

    fn streams_of_type_for_source(
        item: &MediaItem,
        source_idx: usize,
        kind: MediaStreamType,
    ) -> Vec<MediaStream> {
        item.media_sources
            .get(source_idx)
            .or_else(|| item.media_sources.first())
            .filter(|m| !m.media_streams.is_empty())
            .map(|m| m.media_streams.as_slice())
            .unwrap_or(&item.media_streams)
            .iter()
            .filter(|s| s.stream_type == kind)
            .cloned()
            .collect()
    }

    fn target_streams_of_type(&self, kind: MediaStreamType) -> Vec<MediaStream> {
        Self::streams_of_type_for_source(
            self.playback_target_item(),
            self.selected_media_source,
            kind,
        )
    }

    pub fn action_buttons(&self) -> Vec<DetailActionKind> {
        let item = &self.bundle.item;
        if item.kind == MediaItemKind::Person
            || (!item.is_playable() && !item.is_playable_container())
        {
            return vec![DetailActionKind::ToggleFavorite];
        }
        let t = self.playback_target_item();
        let mut out = vec![DetailActionKind::PlayOrResume];
        if t.is_resumable() {
            out.push(DetailActionKind::PlayFromBeginning);
        }
        if !self.bundle.local_trailers.is_empty() {
            out.push(DetailActionKind::PlayTrailer);
        }
        if t.media_sources.len() > 1 {
            out.push(DetailActionKind::SelectVersion);
        }
        if !self
            .target_streams_of_type(MediaStreamType::Audio)
            .is_empty()
        {
            out.push(DetailActionKind::SelectAudio);
        }
        if !self
            .target_streams_of_type(MediaStreamType::Subtitle)
            .is_empty()
        {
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
            DetailActionKind::PlayTrailer => "Trailer".to_string(),
            DetailActionKind::SelectVersion => self
                .selected_source(t)
                .map(|ms| format!("Version: {}", compact_version_label(ms)))
                .unwrap_or_else(|| "Version".to_string()),
            DetailActionKind::SelectAudio => self
                .target_streams_of_type(MediaStreamType::Audio)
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
            DetailActionKind::SelectSubtitles => self
                .target_streams_of_type(MediaStreamType::Subtitle)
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
                .unwrap_or_else(|| "Subtitles: Off".to_string()),
            DetailActionKind::TogglePlayed => if self.bundle.item.user_data.played {
                "Played"
            } else {
                "Mark Played"
            }
            .to_string(),
            DetailActionKind::ToggleFavorite => "Favorite".to_string(),
        }
    }

    fn has_hero_facts(&self) -> bool {
        let item = &self.bundle.item;
        if item.year_range_label().is_some() {
            return true;
        }
        if item.kind == MediaItemKind::Person {
            return item
                .production_locations
                .iter()
                .any(|loc| !loc.trim().is_empty());
        }
        item.status.as_deref().is_some_and(|s| !s.trim().is_empty())
            || item
                .official_rating
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty())
            || item.community_rating.is_some_and(|r| r > 0.0)
            || item.critic_rating.is_some()
            || self
                .playback_target_item()
                .formatted_runtime()
                .or_else(|| item.formatted_runtime())
                .is_some()
            || item.air_schedule_label().is_some()
    }

    fn compute_hero_layout(&self) -> HeroLayout {
        let item = &self.bundle.item;
        let mut cy = HERO_TOP_Y + 4.0;
        let crumb_y = if item
            .series_name
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty())
        {
            let y = cy;
            cy += 28.0;
            Some(y)
        } else {
            None
        };
        let (logo_w, logo_h, logo_step) = if crumb_y.is_some() {
            (520.0, 64.0, 68.0)
        } else {
            (560.0, 84.0, 92.0)
        };
        let title_y = cy;
        cy += if logo_key(item).is_some() {
            logo_step
        } else {
            48.0
        };

        let original_title_y = if original_title_display(item).is_some() {
            let y = cy;
            cy += 30.0;
            Some(y)
        } else {
            None
        };

        let facts_y = if self.has_hero_facts() {
            let y = cy;
            cy += 38.0;
            Some(y)
        } else {
            None
        };

        let badges_y = if item.kind != MediaItemKind::Person && !self.media_badges().is_empty() {
            let y = cy;
            cy += 38.0;
            Some(y)
        } else {
            None
        };

        let actions_y = if item.kind != MediaItemKind::Person
            && original_title_y.is_none()
            && badges_y.is_some()
        {
            cy.max(HERO_TOP_Y + 176.0)
        } else {
            cy + 6.0
        };

        let mut bx = HERO_RIGHT_X;
        let mut by = actions_y;
        let max_btn_right = HERO_RIGHT_X + HERO_RIGHT_W;
        let action_rects: Vec<(DetailActionKind, UiRect)> = self
            .action_buttons()
            .into_iter()
            .map(|kind| {
                let lbl = self.action_button_label(kind);
                let w = match kind {
                    DetailActionKind::PlayOrResume => {
                        (lbl.chars().count() as f32 * 10.6 + 62.0).max(148.0)
                    }
                    DetailActionKind::ToggleFavorite => 148.0,
                    DetailActionKind::TogglePlayed => 164.0,
                    _ => (lbl.chars().count() as f32 * 10.2 + 44.0).max(132.0),
                };
                if bx > HERO_RIGHT_X && bx + w > max_btn_right {
                    bx = HERO_RIGHT_X;
                    by += 62.0;
                }
                let r = UiRect::new(bx, by, w, 50.0);
                bx += w + 14.0;
                (kind, r)
            })
            .collect();

        cy = action_rects
            .last()
            .map_or(actions_y, |(_, r)| r.bottom() + 20.0);

        let tagline_y = if item.taglines.first().is_some_and(|t| !t.trim().is_empty()) {
            let y = cy;
            cy += 28.0;
            Some(y)
        } else {
            None
        };

        let overview_max_lines = if item.kind == MediaItemKind::Person {
            8
        } else {
            5
        };
        let overview_y = if let Some(ov) = item
            .overview
            .as_deref()
            .map(str::trim)
            .filter(|o| !o.is_empty())
        {
            let lines = estimate_wrapped_lines(ov, 88, overview_max_lines);
            let y = cy;
            cy += (lines as f32) * 25.0 + 14.0;
            Some(y)
        } else {
            None
        };

        let credits_y = if !hero_credit_parts(item).is_empty() {
            let y = cy;
            cy += 28.0;
            Some(y)
        } else {
            None
        };

        let (genres_label_y, genre_rects) = if !item.genres.is_empty() {
            cy += 4.0;
            let ly = cy;
            let (rects, bot) = layout_wrapped_pills(
                &item.genres,
                HERO_RIGHT_X + PILL_LABEL_COL_W,
                HERO_RIGHT_X + HERO_RIGHT_W,
                ly,
            );
            cy = bot + 12.0;
            (Some(ly), rects)
        } else {
            (None, Vec::new())
        };

        let (tags_label_y, tag_rects) = if !item.tags.is_empty() {
            if genres_label_y.is_none() {
                cy += 4.0;
            }
            let ly = cy;
            let (rects, bot) = layout_wrapped_pills(
                &item.tags,
                HERO_RIGHT_X + PILL_LABEL_COL_W,
                HERO_RIGHT_X + HERO_RIGHT_W,
                ly,
            );
            cy = bot + 12.0;
            (Some(ly), rects)
        } else {
            (None, Vec::new())
        };

        let hero_height = (cy - HERO_TOP_Y + 8.0).max(HERO_MIN_SECTION_H);

        HeroLayout {
            crumb_y,
            title_y,
            logo_box: (logo_w, logo_h),
            original_title_y,
            facts_y,
            badges_y,
            action_rects,
            tagline_y,
            overview_y,
            overview_max_lines,
            credits_y,
            genres_label_y,
            genre_rects,
            tags_label_y,
            tag_rects,
            hero_height,
        }
    }

    #[cfg(test)]
    fn action_button_rects(&self) -> Vec<(DetailActionKind, UiRect)> {
        self.compute_hero_layout().action_rects
    }

    fn active_zones(&self) -> Vec<DetailFocusZone> {
        let mut z = vec![DetailFocusZone::Header];
        if !self.action_buttons().is_empty() {
            z.push(DetailFocusZone::Actions);
        }
        if !self.bundle.item.genres.is_empty() {
            z.push(DetailFocusZone::Genres);
        }
        if !self.bundle.item.tags.is_empty() {
            z.push(DetailFocusZone::Tags);
        }
        if !self.active_chapters().is_empty() {
            z.push(DetailFocusZone::Chapters);
        }
        if !self.bundle.seasons.is_empty() {
            z.push(DetailFocusZone::SeasonTabs);
        }
        if !self.bundle.episodes.is_empty() {
            z.push(DetailFocusZone::Episodes);
        }
        if !self.combined_extras().is_empty() {
            z.push(DetailFocusZone::Extras);
        }
        if !self.bundle.item.people.is_empty() {
            z.push(DetailFocusZone::Cast);
        }
        if !self.similar_shelf_items().is_empty() {
            z.push(DetailFocusZone::Similar);
        }
        z
    }

    fn section_offsets(&self) -> SectionOffsets {
        let hero_h = self.compute_hero_layout().hero_height;
        let mut y = HERO_TOP_Y + hero_h + SECTION_GAP_Y;
        let chapters_y = (!self.active_chapters().is_empty()).then(|| {
            let t = y;
            y += THUMB_SHELF_TOTAL_H + SECTION_GAP_Y * 0.5;
            t
        });
        let seasons_y = (!self.bundle.seasons.is_empty()).then(|| {
            let t = y;
            y += SEASON_BAR_H + 18.0;
            t
        });
        let episodes_y = (!self.bundle.episodes.is_empty()).then(|| {
            let t = y;
            let n = self.bundle.episodes.len() as f32;
            y += 46.0 + n * EPISODE_ROW_H + (n - 1.0).max(0.0) * EPISODE_ROW_GAP + SECTION_GAP_Y;
            t
        });
        let extras_y = (!self.combined_extras().is_empty()).then(|| {
            let t = y;
            y += THUMB_SHELF_TOTAL_H + SECTION_GAP_Y * 0.5;
            t
        });
        let cast_y = (!self.bundle.item.people.is_empty()).then(|| {
            let t = y;
            y += SHELF_TOTAL_H + SECTION_GAP_Y * 0.5;
            t
        });
        let similar_y = (!self.similar_shelf_items().is_empty()).then(|| {
            let t = y;
            y += SHELF_TOTAL_H + SECTION_GAP_Y * 0.5;
            t
        });
        SectionOffsets {
            chapters_y,
            seasons_y,
            episodes_y,
            extras_y,
            cast_y,
            similar_y,
            total_h: y + 48.0,
        }
    }

    fn sync_vertical_scroll(&mut self) {
        let hero = self.compute_hero_layout();
        let offs = self.section_offsets();
        let max_s = (offs.total_h - LOGICAL_HEIGHT).max(0.0);
        let band = match self.zone {
            DetailFocusZone::Header | DetailFocusZone::Actions => {
                self.target_scroll_y = 0.0;
                return;
            }
            DetailFocusZone::Genres => hero
                .genre_rects
                .get(self.genres.focused)
                .map(|r| (r.y - 16.0, r.bottom() + 20.0)),
            DetailFocusZone::Tags => hero
                .tag_rects
                .get(self.tags.focused)
                .map(|r| (r.y - 16.0, r.bottom() + 20.0)),
            DetailFocusZone::Chapters => offs.chapters_y.map(|y| (y, y + THUMB_SHELF_TOTAL_H)),
            DetailFocusZone::SeasonTabs => offs.seasons_y.map(|y| (y, y + SEASON_BAR_H)),
            DetailFocusZone::Episodes => offs.episodes_y.map(|y| {
                let top =
                    y + 46.0 + (self.episodes.focused as f32) * (EPISODE_ROW_H + EPISODE_ROW_GAP);
                (top, top + EPISODE_ROW_H)
            }),
            DetailFocusZone::Extras => offs.extras_y.map(|y| (y, y + THUMB_SHELF_TOTAL_H)),
            DetailFocusZone::Cast => offs.cast_y.map(|y| (y, y + SHELF_TOTAL_H)),
            DetailFocusZone::Similar => offs.similar_y.map(|y| (y, y + SHELF_TOTAL_H)),
        };
        if let Some((top, bot)) = band {
            if matches!(self.zone, DetailFocusZone::Genres | DetailFocusZone::Tags)
                && bot <= LOGICAL_HEIGHT - 56.0
            {
                self.target_scroll_y = 0.0;
            } else if top - self.target_scroll_y < 88.0 {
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

    fn start_playback_at(
        &self,
        item: &MediaItem,
        start_position_ms: Option<u64>,
    ) -> Option<AppAction> {
        if item.id.is_empty() || (!item.is_playable() && !item.is_playable_container()) {
            return None;
        }
        let is_main = item.id == self.playback_target_item().id;
        let source_id = self
            .selected_source(item)
            .map(|m| m.id.clone())
            .filter(|s| !s.is_empty());
        Some(AppAction::StartPlayback {
            item_id: item.id.clone(),
            media_source_id: source_id,
            start_position_ms,
            audio_stream_index: is_main.then_some(self.selected_audio_stream).flatten(),
            subtitle_stream_index: is_main.then_some(self.selected_subtitle_stream),
        })
    }

    fn start_playback_for(&self, item: &MediaItem, from_start: bool) -> Option<AppAction> {
        if item.id.is_empty() || (!item.is_playable() && !item.is_playable_container()) {
            return None;
        }
        let start_position_ms = if item.is_playable() {
            Some(if from_start || !item.is_resumable() {
                0
            } else {
                item.resume_position_ms()
            })
        } else if from_start {
            Some(0)
        } else {
            None
        };
        self.start_playback_at(item, start_position_ms)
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
            DetailActionKind::PlayTrailer => self
                .bundle
                .local_trailers
                .first()
                .cloned()
                .and_then(|tr| self.start_playback_at(&tr, Some(0)))
                .into_iter()
                .collect(),
            DetailActionKind::SelectVersion => {
                let count = target.media_sources.len();
                if count > 1 {
                    let row = self.selected_media_source.min(count - 1);
                    let (focused_row, scroll_row) = sync_modal_window(row, 0, count, 9);
                    self.modal = Some(TrackModal::Version {
                        focused_row,
                        scroll_row,
                    });
                }
                Vec::new()
            }
            DetailActionKind::SelectAudio => {
                let audio = self.target_streams_of_type(MediaStreamType::Audio);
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
                let subs = self.target_streams_of_type(MediaStreamType::Subtitle);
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
            DetailActionKind::TogglePlayed
                if !self.bundle.item.id.is_empty()
                    && self.bundle.item.kind != MediaItemKind::Person =>
            {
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
            DetailFocusZone::Genres => self
                .bundle
                .item
                .genres
                .get(self.genres.focused)
                .map(|g| g.trim())
                .filter(|g| !g.is_empty())
                .map(|g| AppAction::OpenFilteredLibrary {
                    parent_id: None,
                    title: g.to_string(),
                    genre: Some(g.to_string()),
                    tag: None,
                    include_item_types: vec![MediaItemKind::Movie, MediaItemKind::Series],
                })
                .into_iter()
                .collect(),
            DetailFocusZone::Tags => self
                .bundle
                .item
                .tags
                .get(self.tags.focused)
                .map(|t| t.trim())
                .filter(|t| !t.is_empty())
                .map(|t| AppAction::OpenFilteredLibrary {
                    parent_id: None,
                    title: t.to_string(),
                    genre: None,
                    tag: Some(t.to_string()),
                    include_item_types: vec![MediaItemKind::Movie, MediaItemKind::Series],
                })
                .into_iter()
                .collect(),
            DetailFocusZone::Chapters => {
                let Some(start_ms) = self
                    .active_chapters()
                    .get(self.chapters.focused)
                    .map(ChapterInfo::start_ms)
                else {
                    return Vec::new();
                };
                let target = self.playback_target_item().clone();
                self.start_playback_at(&target, Some(start_ms))
                    .into_iter()
                    .collect()
            }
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
            DetailFocusZone::Extras => {
                let extra = self
                    .combined_extras()
                    .get(self.extras.focused)
                    .copied()
                    .cloned();
                extra
                    .and_then(|ex| self.start_playback_at(&ex, Some(0)))
                    .into_iter()
                    .collect()
            }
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
                .similar_shelf_items()
                .get(self.similar.focused)
                .filter(|s| !s.id.is_empty())
                .map(|s| {
                    if s.is_browsable_container() {
                        AppAction::OpenLibrary {
                            view: s.to_library_view(),
                        }
                    } else {
                        AppAction::OpenItemDetail {
                            item_id: s.id.clone(),
                        }
                    }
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
                KeyCode::Play | KeyCode::PlayPause => match self.zone {
                    DetailFocusZone::Chapters => {
                        if let Some(start_ms) = self
                            .active_chapters()
                            .get(self.chapters.focused)
                            .map(ChapterInfo::start_ms)
                        {
                            let target = self.playback_target_item().clone();
                            res.actions
                                .extend(self.start_playback_at(&target, Some(start_ms)));
                        }
                    }
                    DetailFocusZone::Extras => {
                        if let Some(extra) = self
                            .combined_extras()
                            .get(self.extras.focused)
                            .copied()
                            .cloned()
                        {
                            res.actions.extend(self.start_playback_at(&extra, Some(0)));
                        }
                    }
                    DetailFocusZone::Episodes => {
                        if let Some(ep) = self.bundle.episodes.get(self.episodes.focused).cloned() {
                            res.actions.extend(self.start_playback_for(&ep, false));
                        }
                    }
                    DetailFocusZone::Similar => {
                        if let Some(sim) = self
                            .similar_shelf_items()
                            .get(self.similar.focused)
                            .cloned()
                        {
                            res.actions.extend(self.start_playback_for(&sim, false));
                        }
                    }
                    _ => {
                        let target = self.playback_target_item().clone();
                        res.actions.extend(self.start_playback_for(&target, false));
                    }
                },
                KeyCode::Blue => {
                    let kind = if self.playback_target_item().media_sources.len() > 1 {
                        DetailActionKind::SelectVersion
                    } else {
                        DetailActionKind::SelectAudio
                    };
                    res.actions = self.activate_action_button(kind);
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
                    let h = self.section_offsets().total_h;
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
                let h = self.section_offsets().total_h;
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
            DetailFocusZone::Genres => {
                let n = self.bundle.item.genres.len();
                if n > 0 {
                    self.genres.focused =
                        (self.genres.focused as isize + dir).clamp(0, n as isize - 1) as usize;
                    self.sync_vertical_scroll();
                }
            }
            DetailFocusZone::Tags => {
                let n = self.bundle.item.tags.len();
                if n > 0 {
                    self.tags.focused =
                        (self.tags.focused as isize + dir).clamp(0, n as isize - 1) as usize;
                    self.sync_vertical_scroll();
                }
            }
            DetailFocusZone::Chapters => self.chapters.step_card_shelf_sized(
                dir,
                self.active_chapters().len(),
                THUMB_SHELF_CARD_W,
            ),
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
            DetailFocusZone::Extras => self.extras.step_card_shelf_sized(
                dir,
                self.combined_extras().len(),
                THUMB_SHELF_CARD_W,
            ),
            DetailFocusZone::Cast => self
                .cast
                .step_card_shelf(dir, self.bundle.item.people.len()),
            DetailFocusZone::Similar => self
                .similar
                .step_card_shelf(dir, self.similar_shelf_items().len()),
            DetailFocusZone::Header | DetailFocusZone::Episodes => {}
        }
    }

    fn move_vertical(&mut self, dir: isize) {
        if self.zone == DetailFocusZone::Genres {
            let rects = self.compute_hero_layout().genre_rects;
            if let Some(next_idx) = step_wrapped_pills_vertical(&rects, self.genres.focused, dir) {
                self.genres.focused = next_idx;
                self.sync_vertical_scroll();
                return;
            }
        } else if self.zone == DetailFocusZone::Tags {
            let rects = self.compute_hero_layout().tag_rects;
            if let Some(next_idx) = step_wrapped_pills_vertical(&rects, self.tags.focused, dir) {
                self.tags.focused = next_idx;
                self.sync_vertical_scroll();
                return;
            }
        } else if self.zone == DetailFocusZone::Episodes {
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
            if next_zone != self.zone {
                match next_zone {
                    DetailFocusZone::Genres => {
                        let rects = self.compute_hero_layout().genre_rects;
                        self.genres.focused = entry_pill_for_direction(&rects, dir);
                    }
                    DetailFocusZone::Tags => {
                        let rects = self.compute_hero_layout().tag_rects;
                        self.tags.focused = entry_pill_for_direction(&rects, dir);
                    }
                    DetailFocusZone::Episodes => {
                        self.episodes.focused = if dir > 0 {
                            0
                        } else {
                            self.bundle.episodes.len().saturating_sub(1)
                        };
                    }
                    _ => {}
                }
            }
            self.zone = next_zone;
            self.sync_vertical_scroll();
        }
    }

    fn hover_at(&mut self, x: f32, y: f32) -> bool {
        let wy = y + self.scroll_y;
        let hero = self.compute_hero_layout();
        if let Some(i) = hero
            .action_rects
            .into_iter()
            .position(|(_, r)| r.contains(x, wy))
        {
            self.zone = DetailFocusZone::Actions;
            self.actions.focused = i;
            return true;
        }
        if let Some(i) = hero.genre_rects.into_iter().position(|r| r.contains(x, wy)) {
            self.zone = DetailFocusZone::Genres;
            self.genres.focused = i;
            return true;
        }
        if let Some(i) = hero.tag_rects.into_iter().position(|r| r.contains(x, wy)) {
            self.zone = DetailFocusZone::Tags;
            self.tags.focused = i;
            return true;
        }
        let offs = self.section_offsets();
        if let Some(hit) = hit_shelf_sized(
            offs.chapters_y,
            self.active_chapters().len(),
            self.chapters.scroll_x,
            (THUMB_SHELF_CARD_W, THUMB_SHELF_CARD_H),
            (x, wy),
        ) {
            self.zone = DetailFocusZone::Chapters;
            self.chapters.focused = hit;
            return true;
        }
        if let Some(sy) = offs.seasons_y {
            if let Some(i) = self.season_tab_rects(sy).0.into_iter().position(|r| {
                UiRect::new(r.x - self.seasons.scroll_x, r.y, r.w, r.h).contains(x, wy)
            }) {
                self.zone = DetailFocusZone::SeasonTabs;
                self.seasons.focused = i;
                return true;
            }
        }
        if let Some(ey) = offs.episodes_y {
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
        if let Some(hit) = hit_shelf_sized(
            offs.extras_y,
            self.combined_extras().len(),
            self.extras.scroll_x,
            (THUMB_SHELF_CARD_W, THUMB_SHELF_CARD_H),
            (x, wy),
        ) {
            self.zone = DetailFocusZone::Extras;
            self.extras.focused = hit;
            return true;
        }
        if let Some(hit) = hit_shelf(
            offs.cast_y,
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
            offs.similar_y,
            self.similar_shelf_items().len(),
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
            TrackModal::Version {
                focused_row,
                scroll_row,
            } => (target.media_sources.len(), focused_row, scroll_row),
            TrackModal::Audio {
                focused_row,
                scroll_row,
            } => (
                self.target_streams_of_type(MediaStreamType::Audio).len(),
                focused_row,
                scroll_row,
            ),
            TrackModal::Subtitles {
                focused_row,
                scroll_row,
            } => (
                self.target_streams_of_type(MediaStreamType::Subtitle).len() + 1,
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
            TrackModal::Version { .. } => {
                if row < target.media_sources.len() && self.selected_media_source != row {
                    self.selected_media_source = row;
                    self.sync_default_tracks();
                    self.clamp_action_focus();
                }
                Vec::new()
            }
            TrackModal::Audio { .. } => Self::streams_of_type_for_source(
                target,
                self.selected_media_source,
                MediaStreamType::Audio,
            )
            .get(row)
            .map(|s| {
                self.selected_audio_stream = Some(s.index);
                self.audio_overridden = true;
                if !self.subtitle_overridden
                    && self.settings.subtitle_mode == beroe_models::SubtitleSelectionMode::Smart
                {
                    self.sync_unoverridden_tracks();
                }
                AppAction::SelectAudioTrack {
                    stream_index: s.index,
                }
            })
            .into_iter()
            .collect(),
            TrackModal::Subtitles { .. } if row == 0 => {
                self.selected_subtitle_stream = None;
                self.subtitle_overridden = true;
                vec![AppAction::SelectSubtitleTrack { stream_index: None }]
            }
            TrackModal::Subtitles { .. } => Self::streams_of_type_for_source(
                target,
                self.selected_media_source,
                MediaStreamType::Subtitle,
            )
            .get(row - 1)
            .map(|s| {
                self.selected_subtitle_stream = Some(s.index);
                self.subtitle_overridden = true;
                AppAction::SelectSubtitleTrack {
                    stream_index: Some(s.index),
                }
            })
            .into_iter()
            .collect(),
        }
    }

    fn set_modal_row(&mut self, modal: TrackModal, focused_row: usize, scroll_row: usize) {
        self.modal = Some(match modal {
            TrackModal::Version { .. } => TrackModal::Version {
                focused_row,
                scroll_row,
            },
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
        let offs = self.section_offsets();

        if let Some(chy) = offs.chapters_y {
            if chy <= max_sy + LOGICAL_HEIGHT + 180.0 && chy + THUMB_SHELF_TOTAL_H >= min_sy - 120.0
            {
                let min_sx = self.chapters.scroll_x.min(self.chapters.target_x);
                let max_sx = self.chapters.scroll_x.max(self.chapters.target_x);
                let item_id = self.bundle.item.id.clone();
                let chapters: Vec<ChapterInfo> = self.active_chapters().to_vec();
                for (i, ch) in chapters.iter().enumerate() {
                    if out.len() >= max_new {
                        break;
                    }
                    let abs_x =
                        HEADER_SIDE_PADDING + (i as f32) * (THUMB_SHELF_CARD_W + SHELF_GAP_X);
                    if abs_x + THUMB_SHELF_CARD_W >= min_sx - 120.0
                        && abs_x <= max_sx + LOGICAL_WIDTH + 240.0
                    {
                        if let Some((key, img_type, tag)) = chapter_artwork(&item_id, ch) {
                            push_img(
                                &mut self.requested_images,
                                &mut out,
                                key,
                                &item_id,
                                img_type,
                                tag,
                                480,
                                None,
                            );
                        }
                    }
                }
            }
        }
        if let Some(ey) = offs.episodes_y {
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
        if let Some(exy) = offs.extras_y {
            if exy <= max_sy + LOGICAL_HEIGHT + 180.0 && exy + THUMB_SHELF_TOTAL_H >= min_sy - 120.0
            {
                let min_sx = self.extras.scroll_x.min(self.extras.target_x);
                let max_sx = self.extras.scroll_x.max(self.extras.target_x);
                let extra_arts: Vec<(usize, Option<ResolvedArtwork>)> = self
                    .combined_extras()
                    .into_iter()
                    .enumerate()
                    .map(|(i, ex)| (i, episode_artwork(ex)))
                    .collect();
                for (i, art) in extra_arts {
                    if out.len() >= max_new {
                        break;
                    }
                    let abs_x =
                        HEADER_SIDE_PADDING + (i as f32) * (THUMB_SHELF_CARD_W + SHELF_GAP_X);
                    if abs_x + THUMB_SHELF_CARD_W >= min_sx - 120.0
                        && abs_x <= max_sx + LOGICAL_WIDTH + 240.0
                    {
                        if let Some((key, id, kind, tag)) = art {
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
        }
        if let Some(cy) = offs.cast_y {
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
        if let Some(sy) = offs.similar_y {
            if sy <= max_sy + LOGICAL_HEIGHT + 180.0 && sy + SHELF_TOTAL_H >= min_sy - 120.0 {
                let min_sx = self.similar.scroll_x.min(self.similar.target_x);
                let max_sx = self.similar.scroll_x.max(self.similar.target_x);
                let sim_arts: Vec<(usize, Option<ResolvedArtwork>)> = self
                    .similar_shelf_items()
                    .iter()
                    .enumerate()
                    .map(|(i, sim)| (i, poster_artwork(sim)))
                    .collect();
                for (i, art) in sim_arts {
                    if out.len() >= max_new {
                        break;
                    }
                    let abs_x = HEADER_SIDE_PADDING + (i as f32) * (SHELF_CARD_W + SHELF_GAP_X);
                    if abs_x + SHELF_CARD_W >= min_sx - 120.0
                        && abs_x <= max_sx + LOGICAL_WIDTH + 240.0
                    {
                        if let Some((key, id, kind, tag)) = art {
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
        if self.bundle.item.kind == MediaItemKind::Person {
            return Vec::new();
        }
        let t = self.playback_target_item();
        let src_id = self.selected_source(t).map(|s| s.id.as_str());
        let mut out = Vec::new();
        if let Some(v) = t.video_stream_for_source(src_id) {
            out.extend(v.resolution_badge().map(str::to_string));
            out.extend(v.hdr_badge().map(str::to_string));
            if !v.codec.is_empty() {
                out.push(v.codec.to_ascii_uppercase());
            }
        }
        if let Some(a) = self
            .target_streams_of_type(MediaStreamType::Audio)
            .into_iter()
            .find(|a| Some(a.index) == self.selected_audio_stream)
            .or_else(|| {
                self.target_streams_of_type(MediaStreamType::Audio)
                    .into_iter()
                    .next()
            })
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
        if let Some(s) = self
            .target_streams_of_type(MediaStreamType::Subtitle)
            .into_iter()
            .find(|s| Some(s.index) == self.selected_subtitle_stream)
            .or_else(|| {
                self.target_streams_of_type(MediaStreamType::Subtitle)
                    .into_iter()
                    .next()
            })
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
        let offs = self.section_offsets();
        if let Some(sy) = offs.seasons_y {
            self.render_seasons(canvas, typo, sy - self.scroll_y);
        }
        if let Some(ey) = offs.episodes_y {
            self.render_episodes(canvas, typo, ey - self.scroll_y);
        }
        self.render_shelves(canvas, typo, &offs);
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
        let layout = self.compute_hero_layout();
        let top = HERO_TOP_Y - self.scroll_y;
        if top + layout.hero_height < -40.0 {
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
        if item.kind != MediaItemKind::Person {
            draw_overlay_progress_and_badge(canvas, poster, item);
        }

        let (logo_w, logo_h) = layout.logo_box;
        let vis_title_y = layout.title_y - self.scroll_y;
        let logo_drawn = logo_key(item).is_some_and(|key| {
            canvas.draw_image(
                UiRect::new(HERO_RIGHT_X, vis_title_y, logo_w, logo_h),
                &key,
                0.0,
                1.0,
            )
        });

        struct StarBadge {
            glyph_pos: (f32, f32),
            text_pos: (f32, f32),
            label: String,
        }

        struct CriticBadge {
            dot: UiRect,
            text_pos: (f32, f32),
            label: String,
            fresh: bool,
        }

        struct FactPlacement {
            year_pos: Option<((f32, f32), String)>,
            status_pill: Option<(UiRect, String, bool)>,
            rating_pill: Option<(UiRect, String)>,
            star_item: Option<StarBadge>,
            critic_item: Option<CriticBadge>,
            runtime_pos: Option<((f32, f32), String)>,
            schedule_pos: Option<((f32, f32), String)>,
        }

        let facts = layout.facts_y.map(|raw_fy| {
            let fy = raw_fy - self.scroll_y;
            let mut px = HERO_RIGHT_X;
            let max_rx = HERO_RIGHT_X + HERO_RIGHT_W;

            let year_pos = item.year_range_label().map(|y_txt| {
                let pos = (px, fy + 4.0);
                px += canvas.measure_text(&y_txt, typo.body_px, FontWeight::Medium) + 18.0;
                (pos, y_txt)
            });

            let status_pill = if item.kind != MediaItemKind::Person {
                item.status
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(|st| {
                        let is_continuing = st.eq_ignore_ascii_case("Continuing");
                        let sw = canvas.measure_text(st, typo.badge_px, FontWeight::Bold) + 20.0;
                        let sr = UiRect::new(px, fy + 1.0, sw, 28.0);
                        px += sw + 14.0;
                        (sr, st.to_string(), is_continuing)
                    })
            } else {
                None
            };

            let rating_pill = if item.kind != MediaItemKind::Person {
                item.official_rating
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(|off| {
                        let pw = canvas.measure_text(off, typo.badge_px, FontWeight::Bold) + 20.0;
                        let pr = UiRect::new(px, fy + 1.0, pw, 28.0);
                        px += pw + 16.0;
                        (pr, off.to_string())
                    })
            } else {
                None
            };

            let star_item = if item.kind != MediaItemKind::Person {
                item.community_rating.filter(|r| *r > 0.0).map(|stars| {
                    let label = format!("{stars:.1}");
                    let glyph_pos = (px + 9.0, fy + 15.0);
                    let text_pos = (px + 22.0, fy + 4.0);
                    px += 24.0 + canvas.measure_text(&label, typo.body_px, FontWeight::Bold) + 18.0;
                    StarBadge {
                        glyph_pos,
                        text_pos,
                        label,
                    }
                })
            } else {
                None
            };

            let critic_item = if item.kind != MediaItemKind::Person {
                item.critic_rating.map(|critic| {
                    let fresh = critic >= 60;
                    let label = format!("{critic}%");
                    let dot = UiRect::new(px, fy + 9.0, 12.0, 12.0);
                    let text_pos = (px + 18.0, fy + 4.0);
                    px += 20.0 + canvas.measure_text(&label, typo.body_px, FontWeight::Bold) + 18.0;
                    CriticBadge {
                        dot,
                        text_pos,
                        label,
                        fresh,
                    }
                })
            } else {
                None
            };

            let runtime_pos = if item.kind == MediaItemKind::Person {
                item.production_locations
                    .iter()
                    .map(String::as_str)
                    .map(str::trim)
                    .find(|s| !s.is_empty())
                    .map(|loc| {
                        let pos = (px, fy + 4.0);
                        px += canvas.measure_text(loc, typo.body_px, FontWeight::Regular) + 18.0;
                        (pos, loc.to_string())
                    })
            } else {
                self.playback_target_item()
                    .formatted_runtime()
                    .or_else(|| item.formatted_runtime())
                    .map(|rt| {
                        let line = self
                            .formatted_ends_at()
                            .map(|e| format!("{rt}   Ends at {e}"))
                            .unwrap_or(rt);
                        let pos = (px, fy + 4.0);
                        px += canvas.measure_text(&line, typo.body_px, FontWeight::Regular) + 18.0;
                        (pos, line)
                    })
            };

            let schedule_pos = if item.kind != MediaItemKind::Person {
                item.air_schedule_label().and_then(|sched| {
                    let w = canvas.measure_text(&sched, typo.card_secondary_px, FontWeight::Medium);
                    (px + w <= max_rx).then_some(((px, fy + 6.0), sched))
                })
            } else {
                None
            };

            FactPlacement {
                year_pos,
                status_pill,
                rating_pill,
                star_item,
                critic_item,
                runtime_pos,
                schedule_pos,
            }
        });

        let badge_boxes: Vec<(UiRect, String)> = if let Some(raw_by) = layout.badges_y {
            let by = raw_by - self.scroll_y;
            let mut bx = HERO_RIGHT_X;
            self.media_badges()
                .into_iter()
                .map(|badge| {
                    let bw = canvas.measure_text(&badge, typo.badge_px, FontWeight::Bold) + 18.0;
                    let br = UiRect::new(bx, by + 2.0, bw, 26.0);
                    bx += bw + 10.0;
                    (br, badge)
                })
                .collect()
        } else {
            Vec::new()
        };

        // Pass 1: all right-column quads (badges, buttons, icons, genre pills, tag pills).
        if let Some(f) = &facts {
            if let Some((sr, _, is_continuing)) = &f.status_pill {
                let (bg, border) = if *is_continuing {
                    (
                        TvColors::ACCENT_DARK.with_alpha(0.45),
                        TvColors::ACCENT.with_alpha(0.75),
                    )
                } else {
                    (TvColors::BG_PAPER, TvColors::DIVIDER)
                };
                canvas.draw_quad(*sr, QuadStyle::solid(bg, 5.0).with_border(1.2, border));
            }
            if let Some((pr, _)) = &f.rating_pill {
                canvas.draw_quad(
                    *pr,
                    QuadStyle::solid(TvColors::BG_PAPER, 5.0).with_border(1.2, TvColors::DIVIDER),
                );
            }
            if let Some(star) = &f.star_item {
                paint_star_glyph(canvas, star.glyph_pos, TvColors::STAR_RATING);
            }
            if let Some(critic) = &f.critic_item {
                let c_col = if critic.fresh {
                    UiColor::rgb(0x43, 0xA0, 0x47)
                } else {
                    TvColors::FAVORITE_TINT
                };
                canvas.draw_quad(critic.dot, QuadStyle::solid(c_col, 6.0));
            }
        }

        for (br, _) in &badge_boxes {
            canvas.draw_quad(
                *br,
                QuadStyle::solid(TvColors::BG_SURFACE, 4.0).with_border(1.0, TvColors::DIVIDER),
            );
        }

        for (i, &(kind, raw)) in layout.action_rects.iter().enumerate() {
            let rect = UiRect::new(raw.x, raw.y - self.scroll_y, raw.w, raw.h);
            let prog = self.actions.anim.get(i).copied().unwrap_or(0.0);
            let eased = ease_out_cubic(prog);
            let is_primary = kind == DetailActionKind::PlayOrResume;
            let draw_rect = rect.scaled_from_center(1.0 + 0.03 * eased);
            let base_bg = if is_primary {
                TvColors::BG_RAISED_BUTTON.lerp(TvColors::ACCENT_DARK, 0.35)
            } else {
                TvColors::BG_RAISED_BUTTON
            };
            let fill = base_bg.lerp(TvColors::ACCENT, eased);
            let fg = TvColors::TEXT_PRIMARY.lerp(TvColors::ACCENT_CONTRAST, eased);
            canvas.draw_quad(
                draw_rect,
                QuadStyle::solid(fill, 6.0)
                    .with_shadow(6.0 * eased, TvColors::ACCENT.with_alpha(0.25)),
            );
            match kind {
                DetailActionKind::PlayOrResume => {
                    paint_play_triangle(canvas, (rect.x + 26.0, rect.center().1), fg);
                }
                DetailActionKind::ToggleFavorite => {
                    paint_heart_glyph(
                        canvas,
                        (rect.x + 26.0, rect.center().1),
                        if item.user_data.is_favorite {
                            TvColors::FAVORITE_TINT
                        } else {
                            fg
                        },
                    );
                }
                DetailActionKind::TogglePlayed => {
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
                }
                _ => {}
            }
        }

        for (i, raw) in layout.genre_rects.iter().enumerate() {
            let vis = UiRect::new(raw.x, raw.y - self.scroll_y, raw.w, raw.h);
            if vis.bottom() < -20.0 || vis.y > LOGICAL_HEIGHT + 20.0 {
                continue;
            }
            let eased = ease_out_cubic(self.genres.anim.get(i).copied().unwrap_or(0.0));
            let fill = TvColors::BG_PAPER.lerp(TvColors::ACCENT, eased);
            let border = if eased > 0.2 {
                TvColors::ACCENT
            } else {
                TvColors::DIVIDER
            };
            canvas.draw_quad(
                vis.scaled_from_center(1.0 + 0.04 * eased),
                QuadStyle::solid(fill, PILL_H * 0.5).with_border(1.2, border),
            );
        }

        for (i, raw) in layout.tag_rects.iter().enumerate() {
            let vis = UiRect::new(raw.x, raw.y - self.scroll_y, raw.w, raw.h);
            if vis.bottom() < -20.0 || vis.y > LOGICAL_HEIGHT + 20.0 {
                continue;
            }
            let eased = ease_out_cubic(self.tags.anim.get(i).copied().unwrap_or(0.0));
            let fill = TvColors::BG_SURFACE.lerp(TvColors::ACCENT, eased);
            let border = if eased > 0.2 {
                TvColors::ACCENT
            } else {
                TvColors::DIVIDER
            };
            canvas.draw_quad(
                vis.scaled_from_center(1.0 + 0.04 * eased),
                QuadStyle::solid(fill, PILL_H * 0.5).with_border(1.0, border),
            );
        }

        // Pass 2: all right-column texts.
        if let Some(raw_cy) = layout.crumb_y {
            if let Some(series) = item.series_name.as_deref().filter(|s| !s.trim().is_empty()) {
                let crumb = item
                    .episode_code()
                    .map(|c| format!("{series}  -  {c}"))
                    .unwrap_or_else(|| series.to_string());
                canvas.draw_text(
                    (HERO_RIGHT_X, raw_cy - self.scroll_y),
                    &crumb,
                    TextStyle::new(19.0, TvColors::ACCENT, FontWeight::Bold)
                        .with_max_width(HERO_RIGHT_W),
                );
            }
        }

        if !logo_drawn {
            canvas.draw_text(
                (HERO_RIGHT_X, vis_title_y),
                &item.name,
                TextStyle::new(typo.hero_title_px, TvColors::TEXT_PRIMARY, FontWeight::Bold)
                    .with_max_width(HERO_RIGHT_W),
            );
        }

        if let (Some(raw_oy), Some(orig)) = (layout.original_title_y, original_title_display(item))
        {
            canvas.draw_text(
                (HERO_RIGHT_X, raw_oy - self.scroll_y),
                orig,
                TextStyle::new(20.0, TvColors::TEXT_SECONDARY, FontWeight::Medium)
                    .with_max_width(HERO_RIGHT_W),
            );
        }

        if let Some(f) = &facts {
            if let Some((pos, y_txt)) = &f.year_pos {
                canvas.draw_text(
                    *pos,
                    y_txt,
                    TextStyle::new(typo.body_px, TvColors::TEXT_SECONDARY, FontWeight::Medium),
                );
            }
            if let Some((sr, st, is_continuing)) = &f.status_pill {
                canvas.draw_text(
                    (sr.center().0, sr.y + 5.5),
                    st,
                    TextStyle::new(
                        typo.badge_px,
                        if *is_continuing {
                            TvColors::TEXT_PRIMARY
                        } else {
                            TvColors::TEXT_SECONDARY
                        },
                        FontWeight::Bold,
                    )
                    .with_align(TextAlign::Center),
                );
            }
            if let Some((pr, off)) = &f.rating_pill {
                canvas.draw_text(
                    (pr.center().0, pr.y + 5.5),
                    off,
                    TextStyle::new(typo.badge_px, TvColors::TEXT_PRIMARY, FontWeight::Bold)
                        .with_align(TextAlign::Center),
                );
            }
            if let Some(star) = &f.star_item {
                canvas.draw_text(
                    star.text_pos,
                    &star.label,
                    TextStyle::new(typo.body_px, TvColors::TEXT_PRIMARY, FontWeight::Bold),
                );
            }
            if let Some(critic) = &f.critic_item {
                canvas.draw_text(
                    critic.text_pos,
                    &critic.label,
                    TextStyle::new(typo.body_px, TvColors::TEXT_PRIMARY, FontWeight::Bold),
                );
            }
            if let Some((pos, rt_line)) = &f.runtime_pos {
                canvas.draw_text(
                    *pos,
                    rt_line,
                    TextStyle::new(typo.body_px, TvColors::TEXT_SECONDARY, FontWeight::Regular),
                );
            }
            if let Some((pos, sched)) = &f.schedule_pos {
                canvas.draw_text(
                    *pos,
                    sched,
                    TextStyle::new(
                        typo.card_secondary_px,
                        TvColors::TEXT_MUTED,
                        FontWeight::Medium,
                    ),
                );
            }
        }

        for (br, badge) in &badge_boxes {
            canvas.draw_text(
                (br.center().0, br.y + 5.0),
                badge,
                TextStyle::new(typo.badge_px, TvColors::TEXT_SECONDARY, FontWeight::Bold)
                    .with_align(TextAlign::Center),
            );
        }

        for (i, &(kind, raw)) in layout.action_rects.iter().enumerate() {
            let rect = UiRect::new(raw.x, raw.y - self.scroll_y, raw.w, raw.h);
            let prog = self.actions.anim.get(i).copied().unwrap_or(0.0);
            let eased = ease_out_cubic(prog);
            let fg = TvColors::TEXT_PRIMARY.lerp(TvColors::ACCENT_CONTRAST, eased);
            let lbl = self.action_button_label(kind);
            match kind {
                DetailActionKind::PlayOrResume => {
                    canvas.draw_text(
                        (rect.x + 44.0, rect.center().1 - 10.5),
                        &lbl,
                        TextStyle::new(17.5, fg, FontWeight::Bold).with_max_width(rect.w - 54.0),
                    );
                }
                DetailActionKind::ToggleFavorite => {
                    canvas.draw_text(
                        (rect.x + 44.0, rect.center().1 - 10.0),
                        &lbl,
                        TextStyle::new(16.5, fg, FontWeight::Medium),
                    );
                }
                DetailActionKind::TogglePlayed => {
                    canvas.draw_text(
                        (rect.x + 40.0, rect.center().1 - 10.0),
                        &lbl,
                        TextStyle::new(16.5, fg, FontWeight::Medium),
                    );
                }
                _ => {
                    let draw_rect = rect.scaled_from_center(1.0 + 0.03 * eased);
                    canvas.draw_text(
                        (draw_rect.center().0, draw_rect.center().1 - 11.5),
                        &lbl,
                        TextStyle::new(
                            18.0,
                            fg,
                            if eased > 0.4 {
                                FontWeight::Bold
                            } else {
                                FontWeight::Medium
                            },
                        )
                        .with_align(TextAlign::Center)
                        .with_max_width((draw_rect.w - 24.0).max(24.0)),
                    );
                }
            }
        }

        if let (Some(raw_ty), Some(tag)) = (
            layout.tagline_y,
            item.taglines
                .first()
                .map(String::as_str)
                .map(str::trim)
                .filter(|t| !t.is_empty()),
        ) {
            canvas.draw_text(
                (HERO_RIGHT_X, raw_ty - self.scroll_y),
                tag,
                TextStyle::new(typo.body_px, TvColors::TEXT_PRIMARY, FontWeight::Bold)
                    .with_max_width(HERO_RIGHT_W),
            );
        }

        if let (Some(raw_oy), Some(ov)) = (
            layout.overview_y,
            item.overview
                .as_deref()
                .map(str::trim)
                .filter(|o| !o.is_empty()),
        ) {
            canvas.draw_text(
                (HERO_RIGHT_X, raw_oy - self.scroll_y),
                ov,
                TextStyle::new(typo.body_px, TvColors::TEXT_SECONDARY, FontWeight::Regular)
                    .with_max_width(HERO_RIGHT_W - 40.0)
                    .with_max_lines(layout.overview_max_lines),
            );
        }

        if let Some(raw_cy) = layout.credits_y {
            let credits = hero_credit_parts(item);
            if !credits.is_empty() {
                canvas.draw_text(
                    (HERO_RIGHT_X, raw_cy - self.scroll_y),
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

        if let Some(raw_gy) = layout.genres_label_y {
            let vis_gy = raw_gy - self.scroll_y;
            if vis_gy > -40.0 && vis_gy < LOGICAL_HEIGHT + 40.0 {
                canvas.draw_text(
                    (HERO_RIGHT_X, vis_gy + 7.0),
                    "Genres",
                    TextStyle::new(
                        typo.card_secondary_px,
                        TvColors::TEXT_MUTED,
                        FontWeight::Medium,
                    ),
                );
            }
            for (i, (genre, raw)) in item
                .genres
                .iter()
                .zip(layout.genre_rects.iter())
                .enumerate()
            {
                let vis = UiRect::new(raw.x, raw.y - self.scroll_y, raw.w, raw.h);
                if vis.bottom() < -20.0 || vis.y > LOGICAL_HEIGHT + 20.0 {
                    continue;
                }
                let eased = ease_out_cubic(self.genres.anim.get(i).copied().unwrap_or(0.0));
                let fg = if eased > 0.5 {
                    TvColors::ACCENT_CONTRAST
                } else {
                    TvColors::TEXT_PRIMARY
                };
                canvas.draw_text(
                    (vis.center().0, vis.y + 7.5),
                    genre.trim(),
                    TextStyle::new(
                        15.5,
                        fg,
                        if eased > 0.4 {
                            FontWeight::Bold
                        } else {
                            FontWeight::Medium
                        },
                    )
                    .with_align(TextAlign::Center)
                    .with_max_width((vis.w - 18.0).max(24.0)),
                );
            }
        }

        if let Some(raw_ty) = layout.tags_label_y {
            let vis_ty = raw_ty - self.scroll_y;
            if vis_ty > -40.0 && vis_ty < LOGICAL_HEIGHT + 40.0 {
                canvas.draw_text(
                    (HERO_RIGHT_X, vis_ty + 7.0),
                    "Tags",
                    TextStyle::new(
                        typo.card_secondary_px,
                        TvColors::TEXT_MUTED,
                        FontWeight::Medium,
                    ),
                );
            }
            for (i, (tag, raw)) in item.tags.iter().zip(layout.tag_rects.iter()).enumerate() {
                let vis = UiRect::new(raw.x, raw.y - self.scroll_y, raw.w, raw.h);
                if vis.bottom() < -20.0 || vis.y > LOGICAL_HEIGHT + 20.0 {
                    continue;
                }
                let eased = ease_out_cubic(self.tags.anim.get(i).copied().unwrap_or(0.0));
                let fg = if eased > 0.5 {
                    TvColors::ACCENT_CONTRAST
                } else {
                    TvColors::TEXT_SECONDARY
                };
                canvas.draw_text(
                    (vis.center().0, vis.y + 7.5),
                    tag.trim(),
                    TextStyle::new(
                        15.0,
                        fg,
                        if eased > 0.4 {
                            FontWeight::Bold
                        } else {
                            FontWeight::Regular
                        },
                    )
                    .with_align(TextAlign::Center)
                    .with_max_width((vis.w - 18.0).max(24.0)),
                );
            }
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
        offs: &SectionOffsets,
    ) {
        struct PreparedShelfCard<'a> {
            image_rect: UiRect,
            aspect: CardAspect,
            artwork_key: Option<String>,
            fallback_seed: Cow<'a, str>,
            primary_text: Cow<'a, str>,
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
                    aspect: self.aspect,
                    image_cache_key: self.artwork_key.as_deref(),
                    fallback_seed: &self.fallback_seed,
                    primary_text: &self.primary_text,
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
        let mut headings: Vec<(f32, &'static str)> = Vec::with_capacity(4);
        let mut cards: Vec<PreparedShelfCard<'_>> = Vec::with_capacity(24);

        if let Some(chy) = offs.chapters_y {
            let vis_y = chy - self.scroll_y;
            if vis_y + THUMB_SHELF_TOTAL_H >= -40.0 && vis_y <= LOGICAL_HEIGHT + 40.0 {
                headings.push((vis_y, "Chapters"));
                let cards_y = vis_y + 42.0 + SHELF_SCALE_PAD_Y;
                let active = ok && self.zone == DetailFocusZone::Chapters;
                let mut deferred: Option<PreparedShelfCard<'_>> = None;

                for (i, ch) in self.active_chapters().iter().enumerate() {
                    let x = HEADER_SIDE_PADDING + (i as f32) * (THUMB_SHELF_CARD_W + SHELF_GAP_X)
                        - self.chapters.scroll_x;
                    if x + THUMB_SHELF_CARD_W < -60.0 || x > LOGICAL_WIDTH + 60.0 {
                        continue;
                    }
                    let prog = self.chapters.anim.get(i).copied().unwrap_or(0.0);
                    let title_txt = if !ch.name.trim().is_empty() {
                        Cow::Borrowed(ch.name.trim())
                    } else {
                        Cow::Owned(format!("Chapter {}", ch.index + 1))
                    };
                    let entry = PreparedShelfCard {
                        image_rect: UiRect::new(x, cards_y, THUMB_SHELF_CARD_W, THUMB_SHELF_CARD_H),
                        aspect: CardAspect::Thumb16x9,
                        artwork_key: chapter_artwork(&self.bundle.item.id, ch).map(|(k, _, _)| k),
                        fallback_seed: Cow::Owned(format!(
                            "{}:ch:{}",
                            self.bundle.item.id, ch.index
                        )),
                        primary_text: title_txt,
                        secondary_text: Some(Cow::Owned(ch.formatted_timestamp())),
                        progress_ratio: 0.0,
                        played: false,
                        unplayed_count: None,
                        focus_progress: prog,
                    };
                    if prog > 0.01 && active && i == self.chapters.focused {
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

        let extras_list = self.combined_extras();
        if let Some(exy) = offs.extras_y {
            let vis_y = exy - self.scroll_y;
            if vis_y + THUMB_SHELF_TOTAL_H >= -40.0 && vis_y <= LOGICAL_HEIGHT + 40.0 {
                headings.push((vis_y, self.extras_shelf_heading()));
                let cards_y = vis_y + 42.0 + SHELF_SCALE_PAD_Y;
                let active = ok && self.zone == DetailFocusZone::Extras;
                let mut deferred: Option<PreparedShelfCard<'_>> = None;

                for (i, ex) in extras_list.iter().copied().enumerate() {
                    let x = HEADER_SIDE_PADDING + (i as f32) * (THUMB_SHELF_CARD_W + SHELF_GAP_X)
                        - self.extras.scroll_x;
                    if x + THUMB_SHELF_CARD_W < -60.0 || x > LOGICAL_WIDTH + 60.0 {
                        continue;
                    }
                    let prog = self.extras.anim.get(i).copied().unwrap_or(0.0);
                    let entry = PreparedShelfCard {
                        image_rect: UiRect::new(x, cards_y, THUMB_SHELF_CARD_W, THUMB_SHELF_CARD_H),
                        aspect: CardAspect::Thumb16x9,
                        artwork_key: episode_artwork(ex).map(|(k, _, _, _)| k),
                        fallback_seed: Cow::Borrowed(if ex.id.is_empty() {
                            &ex.name
                        } else {
                            &ex.id
                        }),
                        primary_text: Cow::Borrowed(&ex.name),
                        secondary_text: extra_secondary_label(ex),
                        progress_ratio: ex.progress_ratio(),
                        played: ex.user_data.played,
                        unplayed_count: None,
                        focus_progress: prog,
                    };
                    if prog > 0.01 && active && i == self.extras.focused {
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

        if let Some(cy) = offs.cast_y {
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
                        .map(str::trim)
                        .filter(|r| !r.is_empty())
                        .unwrap_or_else(|| person_role_label(&p.kind));
                    let entry = PreparedShelfCard {
                        image_rect: UiRect::new(x, cards_y, SHELF_CARD_W, SHELF_CARD_H),
                        aspect: CardAspect::Poster2x3,
                        artwork_key: person_artwork(p).map(|(k, _, _)| k),
                        fallback_seed: Cow::Borrowed(if p.id.is_empty() { &p.name } else { &p.id }),
                        primary_text: Cow::Borrowed(&p.name),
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

        if let Some(sy) = offs.similar_y {
            let vis_y = sy - self.scroll_y;
            if vis_y + SHELF_TOTAL_H >= -40.0 && vis_y <= LOGICAL_HEIGHT + 40.0 {
                headings.push((vis_y, self.similar_shelf_heading()));
                let cards_y = vis_y + 42.0 + SHELF_SCALE_PAD_Y;
                let active = ok && self.zone == DetailFocusZone::Similar;
                let mut deferred: Option<PreparedShelfCard<'_>> = None;

                for (i, sim) in self.similar_shelf_items().iter().enumerate() {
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
                        aspect: CardAspect::Poster2x3,
                        artwork_key: poster_artwork(sim).map(|(k, _, _, _)| k),
                        fallback_seed: Cow::Borrowed(if sim.id.is_empty() {
                            &sim.name
                        } else {
                            &sim.id
                        }),
                        primary_text: Cow::Borrowed(primary),
                        secondary_text: sim.year_range_label().map(Cow::Owned),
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
            TrackModal::Version {
                focused_row,
                scroll_row,
            } => (
                "Select Version",
                target
                    .media_sources
                    .iter()
                    .enumerate()
                    .map(|(idx, ms)| (ms.display_label(), idx == self.selected_media_source))
                    .collect(),
                focused_row,
                scroll_row,
            ),
            TrackModal::Audio {
                focused_row,
                scroll_row,
            } => (
                "Select Audio Track",
                self.target_streams_of_type(MediaStreamType::Audio)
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
                    self.target_streams_of_type(MediaStreamType::Subtitle)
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
        for (vi, rect) in rects.iter().enumerate() {
            let Some((_, active)) = entries.get(base + vi) else {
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
        }
    }
}

fn original_title_display(item: &MediaItem) -> Option<&str> {
    let orig = item.original_title.as_deref()?.trim();
    if orig.is_empty() || orig.eq_ignore_ascii_case(item.name.trim()) {
        None
    } else {
        Some(orig)
    }
}

fn compact_version_label(ms: &MediaSourceInfo) -> String {
    if let Some(vs) = ms.video_stream() {
        let mut parts = Vec::with_capacity(2);
        if let Some(res) = vs.resolution_badge() {
            parts.push(res.to_string());
        }
        if let Some(hdr) = vs.hdr_badge() {
            parts.push(hdr.to_string());
        } else if !vs.codec.trim().is_empty() {
            parts.push(vs.codec.trim().to_ascii_uppercase());
        }
        if !parts.is_empty() {
            return parts.join(" ");
        }
    }
    let full = ms.display_label();
    if full.chars().count() <= 18 {
        full
    } else {
        let mut s: String = full.chars().take(16).collect();
        s.push_str("...");
        s
    }
}

fn estimate_wrapped_lines(text: &str, chars_per_line: usize, max_lines: usize) -> usize {
    let cpl = chars_per_line.max(20);
    let mut lines = 0usize;
    for para in text.lines() {
        let len = para.trim().chars().count();
        lines += if len == 0 { 1 } else { len.div_ceil(cpl) };
        if lines >= max_lines {
            return max_lines;
        }
    }
    lines.clamp(1, max_lines)
}

fn hero_credit_parts(item: &MediaItem) -> Vec<String> {
    if item.kind == MediaItemKind::Person {
        return Vec::new();
    }
    let mut credits = Vec::new();
    let dirs: Vec<&str> = item
        .directors()
        .into_iter()
        .map(|d| d.name.trim())
        .filter(|s| !s.is_empty())
        .take(3)
        .collect();
    if !dirs.is_empty() {
        credits.push(format!("Director: {}", dirs.join(", ")));
    }
    let writers: Vec<&str> = item
        .writers()
        .into_iter()
        .map(|w| w.name.trim())
        .filter(|s| !s.is_empty() && !dirs.contains(s))
        .take(3)
        .collect();
    if !writers.is_empty() {
        credits.push(format!("Writers: {}", writers.join(", ")));
    } else {
        let creators: Vec<&str> = item
            .creators()
            .into_iter()
            .map(|c| c.name.trim())
            .filter(|s| !s.is_empty() && !dirs.contains(s))
            .take(2)
            .collect();
        if !creators.is_empty() {
            credits.push(format!("Creator: {}", creators.join(", ")));
        }
    }
    let studios: Vec<&str> = item
        .studios
        .iter()
        .map(String::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .take(3)
        .collect();
    if !studios.is_empty() {
        let prefix = if studios.len() > 1 {
            "Studios"
        } else {
            "Studio"
        };
        credits.push(format!("{prefix}: {}", studios.join(", ")));
    }
    credits
}

fn estimate_pill_width(label: &str, max_w: f32) -> f32 {
    let px: f32 = label
        .trim()
        .chars()
        .map(|ch| {
            if ch == ' ' {
                4.8
            } else if u32::from(ch) > 0x2E80 {
                15.5
            } else if matches!(ch, 'i' | 'l' | 'I' | '1' | ':' | '.' | ',' | '\'' | '-') {
                4.8
            } else if matches!(ch, 'm' | 'w' | 'M' | 'W') {
                12.6
            } else if ch.is_uppercase() {
                10.4
            } else {
                8.8
            }
        })
        .sum();
    (px + 34.0).clamp(68.0, max_w.max(120.0))
}

fn layout_wrapped_pills(
    labels: &[String],
    start_x: f32,
    max_right: f32,
    start_y: f32,
) -> (Vec<UiRect>, f32) {
    let max_row_w = (max_right - start_x).max(160.0);
    let mut rects = Vec::with_capacity(labels.len());
    let mut x = start_x;
    let mut y = start_y;
    for label in labels {
        let w = estimate_pill_width(label, max_row_w);
        if x > start_x && x + w > max_right {
            x = start_x;
            y += PILL_H + PILL_GAP_Y;
        }
        rects.push(UiRect::new(x, y, w, PILL_H));
        x += w + PILL_GAP_X;
    }
    let bottom = rects.last().map_or(start_y, UiRect::bottom);
    (rects, bottom)
}

fn step_wrapped_pills_vertical(rects: &[UiRect], current: usize, dir: isize) -> Option<usize> {
    let cur = *rects.get(current)?;
    let (cx, _) = cur.center();
    let target_row_y = if dir > 0 {
        rects
            .iter()
            .filter(|r| r.y > cur.y + 4.0)
            .map(|r| r.y)
            .reduce(f32::min)?
    } else {
        rects
            .iter()
            .filter(|r| r.y < cur.y - 4.0)
            .map(|r| r.y)
            .reduce(f32::max)?
    };
    rects
        .iter()
        .enumerate()
        .filter(|(_, r)| (r.y - target_row_y).abs() <= 4.0)
        .min_by(|(_, a), (_, b)| {
            (a.center().0 - cx)
                .abs()
                .total_cmp(&(b.center().0 - cx).abs())
        })
        .map(|(idx, _)| idx)
}

fn entry_pill_for_direction(rects: &[UiRect], dir: isize) -> usize {
    if dir >= 0 || rects.is_empty() {
        return 0;
    }
    let last_y = rects.last().map_or(0.0, |r| r.y);
    rects
        .iter()
        .position(|r| (r.y - last_y).abs() <= 4.0)
        .unwrap_or(0)
}

fn extra_secondary_label(item: &MediaItem) -> Option<Cow<'_, str>> {
    let rt = item.formatted_runtime();
    if item.kind == MediaItemKind::Trailer {
        Some(match rt {
            Some(r) => Cow::Owned(format!("Trailer - {r}")),
            None => Cow::Borrowed("Trailer"),
        })
    } else {
        rt.map(Cow::Owned)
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
    hit_shelf_sized(top_y, len, scroll_x, (SHELF_CARD_W, SHELF_CARD_H), (x, wy))
}

fn hit_shelf_sized(
    top_y: Option<f32>,
    len: usize,
    scroll_x: f32,
    (card_w, card_h): (f32, f32),
    (x, wy): (f32, f32),
) -> Option<usize> {
    let cy = top_y? + 42.0 + SHELF_SCALE_PAD_Y;
    (0..len).find(|&i| {
        UiRect::new(
            HEADER_SIDE_PADDING + (i as f32) * (card_w + SHELF_GAP_X) - scroll_x,
            cy,
            card_w,
            card_h + SHELF_FOOTER_H,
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

fn chapter_artwork<'a>(item_id: &str, ch: &'a ChapterInfo) -> Option<(String, ImageType, &'a str)> {
    let id = item_id.trim();
    let tag = ch.image_tag.as_deref()?.trim();
    if id.is_empty() || tag.is_empty() {
        return None;
    }
    Some((
        format!("item:{id}:Chapter:{}:{tag}:w480", ch.index),
        ch.image_type(),
        tag,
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
            ..Default::default()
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
        let offs = screen.section_offsets();
        if let Some(ey) = offs.episodes_y {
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

    #[test]
    fn detail_metadata_original_title_status_critic_and_genre_tag_filtering() {
        let tags: Vec<String> = (1..=16).map(|n| format!("Anime Tag {n:02}")).collect();
        let bundle = ItemDetailBundle {
            item: MediaItem {
                id: "ser-cyber".to_string(),
                name: "Ghost Shell".to_string(),
                original_title: Some("Koukaku Kidoutai".to_string()),
                kind: MediaItemKind::Series,
                production_year: Some(2015),
                premiere_date: Some("2015-04-05T00:00:00Z".to_string()),
                end_date: Some("2016-09-25T00:00:00Z".to_string()),
                status: Some("Ended".to_string()),
                official_rating: Some("TV-MA".to_string()),
                community_rating: Some(8.6),
                critic_rating: Some(94),
                air_days: vec!["Sunday".to_string()],
                air_time: Some("23:00".to_string()),
                taglines: vec!["The net is vast and infinite.".to_string()],
                overview: Some("Public Security Section 9 investigates cybercrime.".to_string()),
                genres: vec!["Sci-Fi".to_string(), "Cyberpunk".to_string()],
                tags,
                studios: vec!["Production I.G".to_string(), "Bandai Visual".to_string()],
                people: vec![
                    PersonCredit {
                        id: "dir-1".to_string(),
                        name: "Kenji Kamiyama".to_string(),
                        kind: PersonRoleKind::Director,
                        ..Default::default()
                    },
                    PersonCredit {
                        id: "wri-1".to_string(),
                        name: "Shotaro Suga".to_string(),
                        kind: PersonRoleKind::Writer,
                        ..Default::default()
                    },
                ],
                ..Default::default()
            },
            ..Default::default()
        };

        let mut screen = DetailScreen::from_bundle(bundle);
        let mut canvas = DrawCommandList::new();
        screen.render(&mut canvas);

        for expected in [
            "Ghost Shell",
            "Koukaku Kidoutai",
            "2015 - 2016",
            "Ended",
            "TV-MA",
            "8.6",
            "94%",
            "Sunday 23:00",
            "The net is vast and infinite.",
            "Genres",
            "Sci-Fi",
            "Cyberpunk",
            "Tags",
            "Anime Tag 01",
            "Anime Tag 16",
        ] {
            assert!(
                canvas
                    .commands()
                    .iter()
                    .any(|c| matches!(c, DrawCommand::Text { text, .. } if text == expected)),
                "missing hero text: {expected}"
            );
        }
        assert!(canvas.commands().iter().any(|c| matches!(
            c,
            DrawCommand::Text { text, .. }
                if text.contains("Director: Kenji Kamiyama")
                    && text.contains("Writers: Shotaro Suga")
                    && text.contains("Studios: Production I.G, Bandai Visual")
        )));

        // Step down into Genres, move Right to "Cyberpunk", and activate.
        let _ = screen.handle_input(&key_down(KeyCode::Down));
        assert_eq!(screen.focused_zone(), DetailFocusZone::Genres);
        let _ = screen.handle_input(&key_down(KeyCode::Right));
        let genre_res = screen.handle_input(&key_down(KeyCode::Ok));
        assert_eq!(
            genre_res.actions,
            vec![AppAction::OpenFilteredLibrary {
                parent_id: None,
                title: "Cyberpunk".to_string(),
                genre: Some("Cyberpunk".to_string()),
                tag: None,
                include_item_types: vec![MediaItemKind::Movie, MediaItemKind::Series],
            }]
        );

        // Step down into multi-row Tags, step down to row 2, and activate.
        let _ = screen.handle_input(&key_down(KeyCode::Down));
        assert_eq!(screen.focused_zone(), DetailFocusZone::Tags);
        let _ = screen.handle_input(&key_down(KeyCode::Down));
        assert_eq!(screen.focused_zone(), DetailFocusZone::Tags);
        assert!(screen.tags.focused > 0);
        let expected_tag = format!("Anime Tag {:02}", screen.tags.focused + 1);
        let tag_res = screen.handle_input(&key_down(KeyCode::Ok));
        assert_eq!(
            tag_res.actions,
            vec![AppAction::OpenFilteredLibrary {
                parent_id: None,
                title: expected_tag.clone(),
                genre: None,
                tag: Some(expected_tag),
                include_item_types: vec![MediaItemKind::Movie, MediaItemKind::Series],
            }]
        );
    }

    #[test]
    fn detail_multi_version_selector_chapters_and_extras_playback() {
        let ms_4k = MediaSourceInfo {
            id: "ms-4k".to_string(),
            name: "Director Cut 4K".to_string(),
            container: Some("mkv".to_string()),
            default_audio_stream_index: Some(1),
            default_subtitle_stream_index: Some(2),
            media_streams: vec![
                MediaStream {
                    index: 0,
                    stream_type: MediaStreamType::Video,
                    codec: "hevc".to_string(),
                    width: Some(3840),
                    height: Some(2160),
                    video_range_type: Some("DV".to_string()),
                    ..Default::default()
                },
                MediaStream {
                    index: 1,
                    stream_type: MediaStreamType::Audio,
                    codec: "truehd".to_string(),
                    language: Some("jpn".to_string()),
                    channels: Some(8),
                    is_default: true,
                    ..Default::default()
                },
                MediaStream {
                    index: 2,
                    stream_type: MediaStreamType::Subtitle,
                    codec: "ass".to_string(),
                    language: Some("eng".to_string()),
                    is_default: true,
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let ms_1080p = MediaSourceInfo {
            id: "ms-1080p".to_string(),
            name: "Theatrical 1080p".to_string(),
            container: Some("mp4".to_string()),
            default_audio_stream_index: Some(11),
            default_subtitle_stream_index: None,
            media_streams: vec![
                MediaStream {
                    index: 10,
                    stream_type: MediaStreamType::Video,
                    codec: "h264".to_string(),
                    width: Some(1920),
                    height: Some(1080),
                    ..Default::default()
                },
                MediaStream {
                    index: 11,
                    stream_type: MediaStreamType::Audio,
                    codec: "aac".to_string(),
                    language: Some("eng".to_string()),
                    channels: Some(2),
                    is_default: true,
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let bundle = ItemDetailBundle {
            item: MediaItem {
                id: "mov-akira".to_string(),
                name: "Neo Tokyo".to_string(),
                kind: MediaItemKind::Movie,
                run_time_ticks: Some(124 * 60 * TICKS_PER_SECOND),
                media_sources: vec![ms_4k, ms_1080p],
                chapters: vec![
                    ChapterInfo {
                        index: 0,
                        name: "Prologue".to_string(),
                        start_position_ticks: 0,
                        image_tag: Some("ch0-tag".to_string()),
                        blurhash: None,
                    },
                    ChapterInfo {
                        index: 1,
                        name: "Highway Chase".to_string(),
                        start_position_ticks: 270 * TICKS_PER_SECOND,
                        image_tag: None,
                        blurhash: None,
                    },
                ],
                ..Default::default()
            },
            local_trailers: vec![MediaItem {
                id: "tr-1".to_string(),
                name: "Official Trailer".to_string(),
                kind: MediaItemKind::Trailer,
                run_time_ticks: Some(120 * TICKS_PER_SECOND),
                primary_image_tag: Some("tr-tag".to_string()),
                ..Default::default()
            }],
            extras: vec![MediaItem {
                id: "ex-1".to_string(),
                name: "Making of Neo Tokyo".to_string(),
                kind: MediaItemKind::Video,
                run_time_ticks: Some(900 * TICKS_PER_SECOND),
                thumb_image_tag: Some("ex-tag".to_string()),
                ..Default::default()
            }],
            ..Default::default()
        };

        let mut screen = DetailScreen::new("mov-akira");
        let img_reqs = screen.apply_event(&CoreEvent::ItemDetailLoaded {
            detail: Box::new(bundle),
        });
        assert!(img_reqs.iter().any(|a| matches!(
            a,
            AppAction::RequestImage {
                cache_key,
                item_id,
                image_type: ImageType::Chapter(0),
                tag: Some(tag),
                max_width: 480,
                ..
            } if cache_key == "item:mov-akira:Chapter:0:ch0-tag:w480"
                && item_id == "mov-akira"
                && tag == "ch0-tag"
        )));
        assert!(screen
            .action_buttons()
            .contains(&DetailActionKind::PlayTrailer));
        assert!(screen
            .action_buttons()
            .contains(&DetailActionKind::SelectVersion));
        assert_eq!(screen.selected_media_source_id(), Some("ms-4k"));

        // Open Trailer via action button (index 1: Play, Trailer, Version, ...).
        let _ = screen.handle_input(&key_down(KeyCode::Right));
        let trailer_res = screen.handle_input(&key_down(KeyCode::Ok));
        assert!(matches!(
            trailer_res.actions.as_slice(),
            [AppAction::StartPlayback {
                item_id,
                start_position_ms: Some(0),
                ..
            }] if item_id == "tr-1"
        ));

        // Switch Version to 1080p via SelectVersion modal.
        let _ = screen.handle_input(&key_down(KeyCode::Right));
        let _ = screen.handle_input(&key_down(KeyCode::Ok));
        let mut modal_canvas = DrawCommandList::new();
        screen.render(&mut modal_canvas);
        assert!(modal_canvas
            .commands()
            .iter()
            .any(|c| matches!(c, DrawCommand::Text { text, .. } if text == "Select Version")));
        let _ = screen.handle_input(&key_down(KeyCode::Down));
        let _ = screen.handle_input(&key_down(KeyCode::Ok));
        assert_eq!(screen.selected_media_source_index(), 1);
        assert_eq!(screen.selected_media_source_id(), Some("ms-1080p"));
        assert_eq!(screen.selected_audio_stream_index(), Some(11));
        assert_eq!(screen.selected_subtitle_stream_index(), None);

        // Navigate down to Chapters, select Chapter 2 ("Highway Chase" at 04:30), and start playback.
        let _ = screen.handle_input(&key_down(KeyCode::Down));
        assert_eq!(screen.focused_zone(), DetailFocusZone::Chapters);
        let _ = screen.handle_input(&key_down(KeyCode::Right));
        let ch_res = screen.handle_input(&key_down(KeyCode::Ok));
        assert_eq!(
            ch_res.actions,
            vec![AppAction::StartPlayback {
                item_id: "mov-akira".to_string(),
                media_source_id: Some("ms-1080p".to_string()),
                start_position_ms: Some(270_000),
                audio_stream_index: Some(11),
                subtitle_stream_index: Some(None),
            }]
        );

        // Navigate down to Extras ("Trailers & Special Features"), select "Making of Neo Tokyo", and play.
        let _ = screen.handle_input(&key_down(KeyCode::Down));
        assert_eq!(screen.focused_zone(), DetailFocusZone::Extras);
        let _ = screen.tick(0.5);
        let mut shelf_canvas = DrawCommandList::new();
        screen.render(&mut shelf_canvas);
        for expected in [
            "Chapters",
            "04:30",
            "Trailers & Special Features",
            "Making of Neo Tokyo",
        ] {
            assert!(
                shelf_canvas
                    .commands()
                    .iter()
                    .any(|c| matches!(c, DrawCommand::Text { text, .. } if text == expected)),
                "missing shelf text: {expected}"
            );
        }
        let _ = screen.handle_input(&key_down(KeyCode::Right));
        let ex_res = screen.handle_input(&key_down(KeyCode::Ok));
        assert!(matches!(
            ex_res.actions.as_slice(),
            [AppAction::StartPlayback {
                item_id,
                start_position_ms: Some(0),
                ..
            }] if item_id == "ex-1"
        ));
    }

    #[test]
    fn detail_person_bio_filmography_cast_click_and_boxset_drilldown() {
        // 1. Clicking a Cast / Voice Actor card opens Person detail.
        let mut series_screen = DetailScreen::from_bundle(sample_series_bundle());
        for _ in 0..4 {
            let _ = series_screen.handle_input(&key_down(KeyCode::Down));
        }
        assert_eq!(series_screen.focused_zone(), DetailFocusZone::Cast);
        let cast_click = series_screen.handle_input(&key_down(KeyCode::Ok));
        assert_eq!(
            cast_click.actions,
            vec![AppAction::OpenItemDetail {
                item_id: "person-1".to_string(),
            }]
        );

        // 2. Person Bio & Filmography mode hides media buttons and renders "Appears In".
        let person_bundle = ItemDetailBundle {
            item: MediaItem {
                id: "va-1".to_string(),
                name: "Koichi Yamadera".to_string(),
                original_title: Some("Yamadera Koichi".to_string()),
                kind: MediaItemKind::Person,
                premiere_date: Some("1961-06-17T00:00:00Z".to_string()),
                production_locations: vec!["Miyagi, Japan".to_string()],
                overview: Some("Veteran voice actor known for iconic sci-fi roles.".to_string()),
                primary_image_tag: Some("va-photo".to_string()),
                ..Default::default()
            },
            person_credits: vec![
                MediaItem {
                    id: "ser-bebop".to_string(),
                    name: "Cowboy Bebop".to_string(),
                    kind: MediaItemKind::Series,
                    production_year: Some(1998),
                    ..Default::default()
                },
                MediaItem {
                    id: "box-sci-fi".to_string(),
                    name: "Sci-Fi Classics Collection".to_string(),
                    kind: MediaItemKind::BoxSet,
                    ..Default::default()
                },
            ],
            ..Default::default()
        };

        let mut person_screen = DetailScreen::from_bundle(person_bundle);
        assert_eq!(
            person_screen.action_buttons(),
            vec![DetailActionKind::ToggleFavorite]
        );
        // Pressing Play on the Person hero itself must not dispatch StartPlayback.
        let play_noop = person_screen.handle_input(&key_down(KeyCode::Play));
        assert!(play_noop.actions.is_empty());

        let mut canvas = DrawCommandList::new();
        person_screen.render(&mut canvas);
        for expected in [
            "Koichi Yamadera",
            "Yamadera Koichi",
            "1961",
            "Miyagi, Japan",
            "Favorite",
            "Veteran voice actor known for iconic sci-fi roles.",
            "Appears In",
            "Cowboy Bebop",
        ] {
            assert!(
                canvas
                    .commands()
                    .iter()
                    .any(|c| matches!(c, DrawCommand::Text { text, .. } if text == expected)),
                "missing person detail text: {expected}"
            );
        }
        for forbidden in ["Play", "Mark Played", "Audio", "Subtitles: Off"] {
            assert!(
                !canvas
                    .commands()
                    .iter()
                    .any(|c| matches!(c, DrawCommand::Text { text, .. } if text == forbidden)),
                "unexpected media button on person page: {forbidden}"
            );
        }

        // Navigate down to "Appears In", step to BoxSet card, and verify OpenLibrary drill-down.
        let _ = person_screen.handle_input(&key_down(KeyCode::Down));
        assert_eq!(person_screen.focused_zone(), DetailFocusZone::Similar);
        let _ = person_screen.handle_input(&key_down(KeyCode::Right));
        let box_res = person_screen.handle_input(&key_down(KeyCode::Ok));
        assert!(matches!(
            box_res.actions.as_slice(),
            [AppAction::OpenLibrary { view }] if view.id == "box-sci-fi"
        ));
    }

    #[test]
    fn detail_respects_smart_subtitle_mode_and_updates_on_audio_switch() {
        let bundle = ItemDetailBundle {
            item: MediaItem {
                id: "mov-anime".to_string(),
                name: "Sky Crawlers".to_string(),
                kind: MediaItemKind::Movie,
                media_sources: vec![MediaSourceInfo {
                    id: "ms-dual".to_string(),
                    default_audio_stream_index: Some(1),
                    default_subtitle_stream_index: Some(3),
                    media_streams: vec![
                        MediaStream {
                            index: 1,
                            stream_type: MediaStreamType::Audio,
                            codec: "eac3".to_string(),
                            language: Some("eng".to_string()),
                            is_default: true,
                            ..Default::default()
                        },
                        MediaStream {
                            index: 2,
                            stream_type: MediaStreamType::Audio,
                            codec: "flac".to_string(),
                            language: Some("jpn".to_string()),
                            ..Default::default()
                        },
                        MediaStream {
                            index: 3,
                            stream_type: MediaStreamType::Subtitle,
                            codec: "subrip".to_string(),
                            language: Some("eng".to_string()),
                            is_forced: true,
                            is_default: true,
                            ..Default::default()
                        },
                        MediaStream {
                            index: 4,
                            stream_type: MediaStreamType::Subtitle,
                            codec: "subrip".to_string(),
                            language: Some("eng".to_string()),
                            ..Default::default()
                        },
                    ],
                    ..Default::default()
                }],
                ..Default::default()
            },
            ..Default::default()
        };

        let mut screen = DetailScreen::from_bundle(bundle);
        let mut settings = UserSettings::default_tv();
        settings.preferred_audio_language = Some("jpn".to_string());
        settings.preferred_subtitle_language = Some("eng".to_string());
        settings.subtitle_mode = beroe_models::SubtitleSelectionMode::Smart;
        screen.apply_settings(&settings);

        // Foreign audio (jpn) vs preferred subs (eng) -> full English track (4).
        assert_eq!(screen.selected_audio_stream_index(), Some(2));
        assert_eq!(screen.selected_subtitle_stream_index(), Some(4));

        // Switching audio to English (row 0 -> index 1) updates Smart subtitles to Forced (3).
        let _ = screen.handle_input(&key_down(KeyCode::Right));
        let _ = screen.handle_input(&key_down(KeyCode::Ok));
        let _ = screen.handle_input(&key_down(KeyCode::Up));
        let _ = screen.handle_input(&key_down(KeyCode::Ok));
        assert_eq!(screen.selected_audio_stream_index(), Some(1));
        assert_eq!(screen.selected_subtitle_stream_index(), Some(3));
    }
}
