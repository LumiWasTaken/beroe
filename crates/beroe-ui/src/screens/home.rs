use std::collections::HashMap;

use beroe_backend::{InputEvent, KeyCode, PointerButton};
use beroe_models::{
    AppAction, AuthSession, CardAspect, CoreEvent, HomeFeed, ImageType, LibraryView, MediaItem,
    MediaItemKind, SearchResults, UserSettings,
};

use super::header::{HeaderEvent, HeaderTabId, TopHeaderBar, HEADER_HEIGHT, HEADER_SIDE_PADDING};
use super::keyboard::{
    compute_safe_zone_scroll_x, ease_out_cubic, exp_smooth, paint_media_card_labels_with_residency,
    paint_media_card_pass, paint_media_card_poster, step_focus_progress, CardPass, FontWeight,
    MediaCardSpec, QuadStyle, RequestedImageTracker, ScreenCanvas, TextAlign, TextStyle, TvColors,
    UiColor, UiRect, LOGICAL_HEIGHT, LOGICAL_WIDTH,
};

pub const THUMB_CARD_WIDTH: f32 = 451.0;
pub const THUMB_CARD_HEIGHT: f32 = 254.0;
pub const POSTER_CARD_WIDTH: f32 = 300.0;
pub const POSTER_CARD_HEIGHT: f32 = 450.0;
pub const SQUARE_CARD_HEIGHT: f32 = 300.0;
pub const SHELF_CARD_GAP_X: f32 = 18.0;
/// Vertical padding reserved above/below cards so 1.07x focused scale does not clip.
pub const SHELF_SCALE_PAD_Y: f32 = 27.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HomeNavSignal {
    OpenSearch,
    OpenSettings,
    OpenUserMenu,
    RequestExitPrompt,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct HomeInputResult {
    pub actions: Vec<AppAction>,
    pub signal: Option<HomeNavSignal>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct HomeFocusSnapshot {
    pub in_header: bool,
    pub active_tab: HeaderTabId,
    pub shelf_index: usize,
    pub shelf_positions: Vec<(usize, f32)>,
    pub scroll_y: f32,
}

#[derive(Clone, Debug)]
enum ShelfEntry {
    LibraryTile(LibraryView),
    Media(Box<MediaItem>),
}

#[derive(Clone, Debug)]
struct HomeShelf {
    id: String,
    title: String,
    aspect: CardAspect,
    overlay_center_label: bool,
    linked_library: Option<LibraryView>,
    entries: Vec<ShelfEntry>,
    focused_col: usize,
    scroll_x: f32,
    target_scroll_x: f32,
    card_focus_progress: Vec<f32>,
}

impl HomeShelf {
    fn card_dimensions(&self) -> (f32, f32) {
        match self.aspect {
            CardAspect::Thumb16x9 => (THUMB_CARD_WIDTH, THUMB_CARD_HEIGHT),
            CardAspect::Poster2x3 => (POSTER_CARD_WIDTH, POSTER_CARD_HEIGHT),
            CardAspect::Square1x1 => (POSTER_CARD_WIDTH, SQUARE_CARD_HEIGHT),
        }
    }

    fn footer_height(&self) -> f32 {
        if self.overlay_center_label {
            10.0
        } else {
            58.0
        }
    }

    fn total_row_height(&self) -> f32 {
        let (_, card_h) = self.card_dimensions();
        42.0 + SHELF_SCALE_PAD_Y * 2.0 + card_h + self.footer_height() + 20.0
    }

    fn card_x(&self, col: usize) -> f32 {
        let (card_w, _) = self.card_dimensions();
        HEADER_SIDE_PADDING + (col as f32) * (card_w + SHELF_CARD_GAP_X)
    }

    fn total_content_width(&self) -> f32 {
        if self.entries.is_empty() {
            return LOGICAL_WIDTH;
        }
        let (card_w, _) = self.card_dimensions();
        let n = self.entries.len() as f32;
        HEADER_SIDE_PADDING * 2.0 + n * card_w + (n - 1.0) * SHELF_CARD_GAP_X
    }

    fn sync_horizontal_safe_zone(&mut self) {
        if self.entries.is_empty() {
            self.focused_col = 0;
            self.target_scroll_x = 0.0;
            return;
        }
        self.focused_col = self.focused_col.min(self.entries.len() - 1);
        let (card_w, _) = self.card_dimensions();
        let left = self.card_x(self.focused_col);
        let content_w = self.total_content_width();
        self.target_scroll_x = compute_safe_zone_scroll_x(
            self.target_scroll_x,
            left,
            card_w,
            content_w,
            LOGICAL_WIDTH,
            self.focused_col == 0,
        );
    }
}

#[derive(Clone, Debug)]
pub struct HomeScreen {
    header: TopHeaderBar,
    focus_in_header: bool,
    header_focus_anim: f32,
    feed: HomeFeed,
    favorites: SearchResults,
    favorites_loaded: bool,

    shelves: Vec<HomeShelf>,
    focused_shelf: usize,
    scroll_y: f32,
    target_scroll_y: f32,

    enable_backdrops: bool,
    pending_backdrop: Option<(String, String, String)>,
    active_backdrop_source: Option<(String, String, String)>,
    backdrop_dwell_sec: f32,
    prev_backdrop_key: Option<String>,
    active_backdrop_key: Option<String>,
    backdrop_fade: f32,

    requested_images: RequestedImageTracker,
    is_loading: bool,
}

impl Default for HomeScreen {
    fn default() -> Self {
        Self::new()
    }
}

impl HomeScreen {
    pub fn new() -> Self {
        Self {
            header: TopHeaderBar::new_home(),
            focus_in_header: false,
            header_focus_anim: 0.0,
            feed: HomeFeed::default(),
            favorites: SearchResults::default(),
            favorites_loaded: false,
            shelves: Vec::new(),
            focused_shelf: 0,
            scroll_y: 0.0,
            target_scroll_y: 0.0,
            enable_backdrops: true,
            pending_backdrop: None,
            active_backdrop_source: None,
            backdrop_dwell_sec: 0.0,
            prev_backdrop_key: None,
            active_backdrop_key: None,
            backdrop_fade: 1.0,
            requested_images: RequestedImageTracker::with_capacity(512),
            is_loading: true,
        }
    }

    pub fn header(&self) -> &TopHeaderBar {
        &self.header
    }

    pub fn header_mut(&mut self) -> &mut TopHeaderBar {
        &mut self.header
    }

    pub fn set_session(&mut self, session: Option<&AuthSession>) {
        self.header.set_session(session);
    }

    pub fn apply_settings(&mut self, settings: &UserSettings) {
        self.enable_backdrops = settings.enable_backdrops;
        if !self.enable_backdrops {
            self.pending_backdrop = None;
            self.active_backdrop_source = None;
            self.prev_backdrop_key = None;
            self.active_backdrop_key = None;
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

    pub fn capture_snapshot(&self) -> HomeFocusSnapshot {
        HomeFocusSnapshot {
            in_header: self.focus_in_header,
            active_tab: self.header.active_tab().clone(),
            shelf_index: self.focused_shelf,
            shelf_positions: self
                .shelves
                .iter()
                .map(|s| (s.focused_col, s.target_scroll_x))
                .collect(),
            scroll_y: self.target_scroll_y,
        }
    }

    pub fn restore_snapshot(&mut self, snapshot: &HomeFocusSnapshot) {
        if self.header.active_tab() != &snapshot.active_tab {
            self.header.set_active_tab(snapshot.active_tab.clone());
            self.rebuild_shelves();
        }
        self.focus_in_header = snapshot.in_header;
        self.header_focus_anim = if snapshot.in_header { 1.0 } else { 0.0 };
        if !self.shelves.is_empty() {
            self.focused_shelf = snapshot.shelf_index.min(self.shelves.len() - 1);
        }
        for (shelf, (col, sx)) in self.shelves.iter_mut().zip(snapshot.shelf_positions.iter()) {
            if !shelf.entries.is_empty() {
                shelf.focused_col = (*col).min(shelf.entries.len() - 1);
            }
            shelf.target_scroll_x = *sx;
            shelf.scroll_x = *sx;
        }
        self.target_scroll_y = snapshot.scroll_y;
        self.scroll_y = snapshot.scroll_y;
        self.queue_backdrop_for_focused_card();
    }

    pub fn shelf_count(&self) -> usize {
        self.shelves.len()
    }

    pub fn focused_card_coords(&self) -> Option<(usize, usize)> {
        if self.focus_in_header {
            return None;
        }
        let shelf = self.shelves.get(self.focused_shelf)?;
        if shelf.entries.is_empty() {
            None
        } else {
            Some((self.focused_shelf, shelf.focused_col))
        }
    }

    pub fn is_scrolling(&self) -> bool {
        (self.scroll_y - self.target_scroll_y).abs() > 0.2
            || self
                .shelves
                .iter()
                .any(|s| (s.scroll_x - s.target_scroll_x).abs() > 0.2)
    }

    pub fn is_animating(&self) -> bool {
        let header_tgt = if self.focus_in_header { 1.0 } else { 0.0 };
        self.is_scrolling()
            || (self.header_focus_anim - header_tgt).abs() > 0.005
            || self.pending_backdrop.is_some()
            || self.backdrop_fade < 1.0
            || self.shelves.iter().enumerate().any(|(si, s)| {
                let sf = !self.focus_in_header && si == self.focused_shelf;
                if sf && s.card_focus_progress.len() <= s.focused_col && !s.entries.is_empty() {
                    return true;
                }
                s.card_focus_progress.iter().enumerate().any(|(ci, &p)| {
                    let tgt = if sf && ci == s.focused_col { 1.0 } else { 0.0 };
                    (p - tgt).abs() > 0.005
                })
            })
    }

    pub fn has_visual_activity(&self) -> bool {
        self.is_animating()
    }

    pub fn apply_event(&mut self, event: &CoreEvent) -> Vec<AppAction> {
        match event {
            CoreEvent::HomeLoaded { feed } => {
                self.is_loading = false;
                self.feed = feed.clone();
                if self.header.active_tab() != &HeaderTabId::Favorites {
                    self.rebuild_shelves();
                }
            }
            CoreEvent::FavoritesLoaded { favorites } => {
                self.is_loading = false;
                self.favorites = favorites.clone();
                self.favorites_loaded = true;
                if self.header.active_tab() == &HeaderTabId::Favorites {
                    self.rebuild_shelves();
                }
            }
            CoreEvent::ItemUserDataUpdated {
                item_id,
                played,
                favorite,
            } => {
                Self::patch_item_flags(&mut self.feed.resume, item_id, *played, *favorite);
                Self::patch_item_flags(&mut self.feed.next_up, item_id, *played, *favorite);
                for row in &mut self.feed.latest_rows {
                    Self::patch_item_flags(&mut row.items, item_id, *played, *favorite);
                }
                for shelf in &mut self.shelves {
                    for entry in &mut shelf.entries {
                        if let ShelfEntry::Media(item) = entry {
                            if item.id == *item_id {
                                if let Some(p) = *played {
                                    item.user_data.played = p;
                                }
                                if let Some(f) = *favorite {
                                    item.user_data.is_favorite = f;
                                }
                            }
                        }
                    }
                }
            }
            CoreEvent::Error { .. } => {
                self.is_loading = false;
            }
            _ => {}
        }
        self.collect_visible_image_requests()
    }

    fn patch_item_flags(
        items: &mut [MediaItem],
        item_id: &str,
        played: Option<bool>,
        favorite: Option<bool>,
    ) {
        for item in items {
            if item.id == item_id {
                if let Some(p) = played {
                    item.user_data.played = p;
                }
                if let Some(f) = favorite {
                    item.user_data.is_favorite = f;
                }
            }
        }
    }

    fn make_shelf(
        id: impl Into<String>,
        title: impl Into<String>,
        aspect: CardAspect,
        overlay_center_label: bool,
        linked_library: Option<LibraryView>,
        entries: Vec<ShelfEntry>,
    ) -> HomeShelf {
        let len = entries.len();
        HomeShelf {
            id: id.into(),
            title: title.into(),
            aspect,
            overlay_center_label,
            linked_library,
            entries,
            focused_col: 0,
            scroll_x: 0.0,
            target_scroll_x: 0.0,
            card_focus_progress: vec![0.0; len],
        }
    }

    fn media_entries(items: &[MediaItem]) -> Vec<ShelfEntry> {
        items
            .iter()
            .cloned()
            .map(|m| ShelfEntry::Media(Box::new(m)))
            .collect()
    }

    fn rebuild_shelves(&mut self) {
        let mut previous_positions = HashMap::with_capacity(self.shelves.len());
        for s in &self.shelves {
            previous_positions.insert(s.id.clone(), (s.focused_col, s.scroll_x, s.target_scroll_x));
        }

        let mut next_shelves = Vec::new();
        if self.header.active_tab() == &HeaderTabId::Favorites {
            let fav_groups: [(&str, &str, CardAspect, &[MediaItem]); 5] = [
                (
                    "fav:movies",
                    "Favorite Movies",
                    CardAspect::Poster2x3,
                    &self.favorites.movies,
                ),
                (
                    "fav:series",
                    "Favorite Shows",
                    CardAspect::Poster2x3,
                    &self.favorites.series,
                ),
                (
                    "fav:episodes",
                    "Favorite Episodes",
                    CardAspect::Thumb16x9,
                    &self.favorites.episodes,
                ),
                (
                    "fav:people",
                    "Favorite People",
                    CardAspect::Poster2x3,
                    &self.favorites.people,
                ),
                (
                    "fav:collections",
                    "Favorite Collections",
                    CardAspect::Poster2x3,
                    &self.favorites.collections,
                ),
            ];
            for (id, title, aspect, slice) in fav_groups {
                if !slice.is_empty() {
                    next_shelves.push(Self::make_shelf(
                        id,
                        title,
                        aspect,
                        false,
                        None,
                        Self::media_entries(slice),
                    ));
                }
            }
        } else {
            if !self.feed.views.is_empty() {
                let entries = self
                    .feed
                    .views
                    .iter()
                    .cloned()
                    .map(ShelfEntry::LibraryTile)
                    .collect();
                next_shelves.push(Self::make_shelf(
                    "home:views",
                    "My Media",
                    CardAspect::Thumb16x9,
                    true,
                    None,
                    entries,
                ));
            }
            if !self.feed.resume.is_empty() {
                next_shelves.push(Self::make_shelf(
                    "home:resume",
                    "Continue Watching",
                    CardAspect::Thumb16x9,
                    false,
                    None,
                    Self::media_entries(&self.feed.resume),
                ));
            }
            if !self.feed.next_up.is_empty() {
                next_shelves.push(Self::make_shelf(
                    "home:next_up",
                    "Next Up",
                    CardAspect::Thumb16x9,
                    false,
                    None,
                    Self::media_entries(&self.feed.next_up),
                ));
            }
            for row in &self.feed.latest_rows {
                if !row.items.is_empty() {
                    next_shelves.push(Self::make_shelf(
                        format!("home:latest:{}", row.view.id),
                        format!("Latest in {}", row.view.name),
                        row.view.content_card_aspect(),
                        false,
                        Some(row.view.clone()),
                        Self::media_entries(&row.items),
                    ));
                }
            }
        }

        for shelf in &mut next_shelves {
            if let Some((col, sx, tsx)) = previous_positions.get(&shelf.id).copied() {
                if !shelf.entries.is_empty() {
                    shelf.focused_col = col.min(shelf.entries.len() - 1);
                }
                shelf.scroll_x = sx;
                shelf.target_scroll_x = tsx;
                shelf.sync_horizontal_safe_zone();
            }
        }

        let was_empty = self.shelves.is_empty();
        self.shelves = next_shelves;
        if self.shelves.is_empty() {
            self.focused_shelf = 0;
            self.focus_in_header = true;
            self.target_scroll_y = 0.0;
        } else {
            if was_empty {
                self.focus_in_header = false;
            }
            self.focused_shelf = self.focused_shelf.min(self.shelves.len() - 1);
            self.sync_vertical_scroll();
        }
        self.queue_backdrop_for_focused_card();
    }

    fn shelf_top_y(&self, shelf_idx: usize) -> f32 {
        let mut y = HEADER_HEIGHT + 18.0;
        for s in self.shelves.iter().take(shelf_idx) {
            y += s.total_row_height();
        }
        y
    }

    fn total_content_height(&self) -> f32 {
        let sum: f32 = self.shelves.iter().map(HomeShelf::total_row_height).sum();
        HEADER_HEIGHT + 18.0 + sum + 64.0
    }

    fn sync_vertical_scroll(&mut self) {
        if self.focus_in_header || self.shelves.is_empty() || self.focused_shelf == 0 {
            self.target_scroll_y = 0.0;
            return;
        }
        let top = self.shelf_top_y(self.focused_shelf);
        let row_h = self.shelves[self.focused_shelf].total_row_height();
        let bottom = top + row_h;
        let max_scroll = (self.total_content_height() - LOGICAL_HEIGHT).max(0.0);

        let safe_top = 84.0;
        let safe_bottom = LOGICAL_HEIGHT - 56.0;
        let vis_top = top - self.target_scroll_y;
        let vis_bottom = bottom - self.target_scroll_y;

        if vis_top < safe_top {
            self.target_scroll_y = (top - safe_top).clamp(0.0, max_scroll);
        } else if vis_bottom > safe_bottom {
            self.target_scroll_y = (bottom - safe_bottom).clamp(0.0, max_scroll);
        }
    }

    fn queue_backdrop_for_focused_card(&mut self) {
        if !self.enable_backdrops || self.focus_in_header {
            return;
        }
        let Some(shelf) = self.shelves.get(self.focused_shelf) else {
            return;
        };
        let Some(entry) = shelf.entries.get(shelf.focused_col) else {
            return;
        };

        let resolved: Option<(String, String)> = match entry {
            ShelfEntry::Media(item) => item
                .best_backdrop_source()
                .map(|(id, tag)| (id.to_string(), tag.to_string())),
            ShelfEntry::LibraryTile(view) => view
                .backdrop_image_tags
                .first()
                .map(|tag| (view.id.clone(), tag.clone())),
        };

        if let Some((item_id, tag)) = resolved {
            let key = format!("backdrop:{item_id}:{tag}:w1280");
            if self.active_backdrop_key.as_deref() != Some(key.as_str()) {
                self.pending_backdrop = Some((key, item_id, tag));
                self.backdrop_dwell_sec = 0.0;
            } else {
                self.pending_backdrop = None;
            }
        }
    }

    fn entry_card_artwork(
        entry: &ShelfEntry,
        aspect: CardAspect,
    ) -> Option<(String, String, ImageType, String, u32)> {
        match entry {
            ShelfEntry::LibraryTile(view) => {
                let tag = view.primary_image_tag.as_ref().filter(|t| !t.is_empty())?;
                let key = format!("view:{}:Primary:{tag}:w480", view.id);
                Some((key, view.id.clone(), ImageType::Primary, tag.clone(), 480))
            }
            ShelfEntry::Media(item) => match aspect {
                CardAspect::Thumb16x9 => {
                    let (id, img_type, tag) = item.best_prefer_thumb_source()?;
                    if tag.is_empty() {
                        return None;
                    }
                    let key = format!("item:{id}:{}:{tag}:w480", img_type.as_path_segment());
                    Some((key, id.to_string(), img_type, tag.to_string(), 480))
                }
                CardAspect::Poster2x3 => {
                    let (id, img_type, tag) = item.best_poster_source()?;
                    let key = format!("item:{id}:{}:{tag}:w360", img_type.as_path_segment());
                    Some((key, id.to_string(), img_type, tag.to_string(), 360))
                }
                CardAspect::Square1x1 => {
                    let resolved = item
                        .primary_image_tag
                        .as_deref()
                        .filter(|t| !t.trim().is_empty())
                        .and_then(|t| {
                            (!item.id.trim().is_empty()).then_some((
                                item.id.as_str(),
                                ImageType::Primary,
                                t,
                            ))
                        })
                        .or_else(|| {
                            item.album_id
                                .as_deref()
                                .filter(|id| !id.trim().is_empty())
                                .zip(
                                    item.album_primary_image_tag
                                        .as_deref()
                                        .filter(|t| !t.trim().is_empty()),
                                )
                                .map(|(id, t)| (id, ImageType::Primary, t))
                        })
                        .or_else(|| item.best_poster_source())?;
                    let (id, img_type, tag) = resolved;
                    let key = format!("item:{id}:{}:{tag}:w360", img_type.as_path_segment());
                    Some((key, id.to_string(), img_type, tag.to_string(), 360))
                }
            },
        }
    }

    fn collect_visible_image_requests(&mut self) -> Vec<AppAction> {
        let mut actions = self.header.take_pending_image_requests();
        let max_new_per_pass = 24usize;

        if self.enable_backdrops {
            if let Some((ref key, ref item_id, ref tag)) = self.active_backdrop_source {
                if self.requested_images.mark_if_new(key) {
                    actions.push(AppAction::RequestImage {
                        cache_key: key.clone(),
                        item_id: item_id.clone(),
                        image_type: ImageType::Backdrop,
                        tag: Some(tag.clone()),
                        max_width: 1280,
                        max_height: Some(720),
                    });
                }
            }
        }

        let min_sy = self.scroll_y.min(self.target_scroll_y);
        let max_sy = self.scroll_y.max(self.target_scroll_y);

        // Pass 0 queues strictly onscreen cards across all visible shelves before overscan preload.
        for preload in [false, true] {
            let (pad_top, pad_bot, pad_left, pad_right) = if preload {
                (180.0, 240.0, 200.0, 600.0)
            } else {
                (0.0, 0.0, 0.0, 0.0)
            };
            for (s_idx, shelf) in self.shelves.iter().enumerate() {
                let abs_top = self.shelf_top_y(s_idx);
                let abs_bot = abs_top + shelf.total_row_height();
                if abs_bot < min_sy - pad_top || abs_top > max_sy + LOGICAL_HEIGHT + pad_bot {
                    continue;
                }
                let min_sx = shelf.scroll_x.min(shelf.target_scroll_x);
                let max_sx = shelf.scroll_x.max(shelf.target_scroll_x);
                let (card_w, _) = shelf.card_dimensions();
                for (c_idx, entry) in shelf.entries.iter().enumerate() {
                    let abs_left = shelf.card_x(c_idx);
                    if abs_left + card_w < min_sx - pad_left
                        || abs_left > max_sx + LOGICAL_WIDTH + pad_right
                    {
                        continue;
                    }
                    if let Some((cache_key, item_id, image_type, tag, max_width)) =
                        Self::entry_card_artwork(entry, shelf.aspect)
                    {
                        if self.requested_images.mark_if_new(&cache_key) {
                            actions.push(AppAction::RequestImage {
                                cache_key,
                                item_id,
                                image_type,
                                tag: Some(tag),
                                max_width,
                                max_height: None,
                            });
                            if actions.len() >= max_new_per_pass {
                                return actions;
                            }
                        }
                    }
                }
            }
        }
        actions
    }

    pub fn tick(&mut self, dt_sec: f32) -> Vec<AppAction> {
        let mut actions = Vec::new();
        if dt_sec <= 0.0 {
            return actions;
        }

        self.header.tick(dt_sec, self.focus_in_header);
        self.header_focus_anim =
            step_focus_progress(self.header_focus_anim, self.focus_in_header, dt_sec);
        self.scroll_y = exp_smooth(self.scroll_y, self.target_scroll_y, 16.0, dt_sec);

        for (s_idx, shelf) in self.shelves.iter_mut().enumerate() {
            shelf.scroll_x = exp_smooth(shelf.scroll_x, shelf.target_scroll_x, 16.0, dt_sec);
            let shelf_focused = !self.focus_in_header && s_idx == self.focused_shelf;
            if shelf.card_focus_progress.len() != shelf.entries.len() {
                shelf.card_focus_progress.resize(shelf.entries.len(), 0.0);
            }
            for (c_idx, prog) in shelf.card_focus_progress.iter_mut().enumerate() {
                let is_card_focused = shelf_focused && c_idx == shelf.focused_col;
                *prog = step_focus_progress(*prog, is_card_focused, dt_sec);
            }
        }

        if let Some((key, item_id, tag)) = self.pending_backdrop.clone() {
            self.backdrop_dwell_sec += dt_sec;
            if self.backdrop_dwell_sec >= 0.18 {
                self.pending_backdrop = None;
                self.prev_backdrop_key = self.active_backdrop_key.take();
                self.active_backdrop_key = Some(key.clone());
                self.active_backdrop_source = Some((key.clone(), item_id.clone(), tag.clone()));
                self.backdrop_fade = 0.0;
                if self.requested_images.mark_if_new(&key) {
                    actions.push(AppAction::RequestImage {
                        cache_key: key,
                        item_id,
                        image_type: ImageType::Backdrop,
                        tag: Some(tag),
                        max_width: 1280,
                        max_height: Some(720),
                    });
                }
            }
        }
        if self.backdrop_fade < 1.0 {
            self.backdrop_fade = (self.backdrop_fade + dt_sec / 0.35).min(1.0);
            if self.backdrop_fade >= 1.0 {
                self.prev_backdrop_key = None;
            }
        }

        actions.extend(self.collect_visible_image_requests());
        actions
    }

    fn move_shelf_vertical(&mut self, delta: isize) {
        if self.shelves.is_empty() {
            self.focus_in_header = true;
            self.target_scroll_y = 0.0;
            return;
        }
        let target_idx = (self.focused_shelf as isize) + delta;
        if target_idx < 0 {
            self.focus_in_header = true;
            self.target_scroll_y = 0.0;
            return;
        }
        if target_idx >= (self.shelves.len() as isize) {
            return;
        }

        // Match visual X-center across shelves with different card widths.
        let current_visual_cx = {
            let cur = &self.shelves[self.focused_shelf];
            let (cw, _) = cur.card_dimensions();
            cur.card_x(cur.focused_col) - cur.scroll_x + cw * 0.5
        };

        let next_idx = target_idx as usize;
        let next_shelf = &mut self.shelves[next_idx];
        let (nw, _) = next_shelf.card_dimensions();
        if !next_shelf.entries.is_empty() {
            let mut best_col = 0usize;
            let mut best_dist = f32::MAX;
            for c in 0..next_shelf.entries.len() {
                let cx = next_shelf.card_x(c) - next_shelf.scroll_x + nw * 0.5;
                let dist = (cx - current_visual_cx).abs();
                if dist < best_dist {
                    best_dist = dist;
                    best_col = c;
                }
            }
            next_shelf.focused_col = best_col;
            next_shelf.sync_horizontal_safe_zone();
        }
        self.focused_shelf = next_idx;
        self.sync_vertical_scroll();
        self.queue_backdrop_for_focused_card();
    }

    fn activate_focused_entry(&mut self, play_immediately: bool) -> Vec<AppAction> {
        let Some(shelf) = self.shelves.get(self.focused_shelf) else {
            return Vec::new();
        };
        let Some(entry) = shelf.entries.get(shelf.focused_col) else {
            return Vec::new();
        };
        match entry {
            ShelfEntry::LibraryTile(view) => vec![AppAction::OpenLibrary { view: view.clone() }],
            ShelfEntry::Media(item) => {
                if play_immediately
                    && matches!(
                        item.kind,
                        MediaItemKind::Movie
                            | MediaItemKind::Episode
                            | MediaItemKind::Video
                            | MediaItemKind::MusicVideo
                            | MediaItemKind::Trailer
                            | MediaItemKind::Recording
                    )
                {
                    let resume_ms = if item.is_resumable() {
                        Some(item.resume_position_ms())
                    } else {
                        Some(0)
                    };
                    vec![AppAction::StartPlayback {
                        item_id: item.id.clone(),
                        media_source_id: None,
                        start_position_ms: resume_ms,
                        audio_stream_index: None,
                        subtitle_stream_index: None,
                    }]
                } else {
                    vec![AppAction::OpenItemDetail {
                        item_id: item.id.clone(),
                    }]
                }
            }
        }
    }

    fn handle_header_outcome(&mut self, outcome: HeaderEvent) -> HomeInputResult {
        let mut res = HomeInputResult::default();
        match outcome {
            HeaderEvent::Ignored | HeaderEvent::Consumed => {}
            HeaderEvent::NavigateBack => {
                if !self.shelves.is_empty() {
                    self.focus_in_header = false;
                    self.sync_vertical_scroll();
                    self.queue_backdrop_for_focused_card();
                    res.actions.extend(self.collect_visible_image_requests());
                } else {
                    res.signal = Some(HomeNavSignal::RequestExitPrompt);
                }
            }
            HeaderEvent::SelectTab(tab) => match tab {
                HeaderTabId::Home => {
                    self.rebuild_shelves();
                    res.actions.extend(self.collect_visible_image_requests());
                }
                HeaderTabId::Favorites => {
                    self.rebuild_shelves();
                    if !self.favorites_loaded {
                        self.is_loading = true;
                        res.actions.push(AppAction::LoadFavorites);
                    }
                    res.actions.extend(self.collect_visible_image_requests());
                }
                HeaderTabId::Library => {
                    let showing_favs = self
                        .shelves
                        .first()
                        .is_some_and(|s| s.id.starts_with("fav:"));
                    let fallback_tab = if showing_favs {
                        HeaderTabId::Favorites
                    } else {
                        HeaderTabId::Home
                    };
                    self.header.set_active_tab(fallback_tab);
                    if let Some(first_view) = self.feed.views.first().cloned() {
                        res.actions
                            .push(AppAction::OpenLibrary { view: first_view });
                    }
                }
                HeaderTabId::Custom(_) => {}
            },
            HeaderEvent::OpenSearch => res.signal = Some(HomeNavSignal::OpenSearch),
            HeaderEvent::OpenSettings => res.signal = Some(HomeNavSignal::OpenSettings),
            HeaderEvent::OpenUserMenu => res.signal = Some(HomeNavSignal::OpenUserMenu),
            HeaderEvent::FocusContentBelow => {
                if !self.shelves.is_empty() {
                    self.focus_in_header = false;
                    self.sync_vertical_scroll();
                    self.queue_backdrop_for_focused_card();
                    res.actions.extend(self.collect_visible_image_requests());
                }
            }
        }
        res
    }

    pub fn handle_input(&mut self, event: &InputEvent) -> HomeInputResult {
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
        let header_y = -self.scroll_y;

        match event {
            InputEvent::PointerMove { x, y, .. } => {
                if self.header.hit_test(*x, *y, header_y).is_some() {
                    self.focus_in_header = true;
                    self.header_focus_anim = 0.35;
                    let _ = self.header.handle_input(event, header_y);
                    return HomeInputResult::default();
                }
                if let Some((s_idx, c_idx)) = self.hit_test_card(*x, *y) {
                    self.focus_in_header = false;
                    self.focused_shelf = s_idx;
                    if self.shelves[s_idx].focused_col != c_idx {
                        self.shelves[s_idx].focused_col = c_idx;
                        self.queue_backdrop_for_focused_card();
                    }
                }
                return HomeInputResult::default();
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
                if let Some(view) = self.hit_test_section_header(*x, *y) {
                    return HomeInputResult {
                        actions: vec![AppAction::OpenLibrary { view }],
                        signal: None,
                    };
                }
                if let Some((s_idx, c_idx)) = self.hit_test_card(*x, *y) {
                    self.focus_in_header = false;
                    self.focused_shelf = s_idx;
                    self.shelves[s_idx].focused_col = c_idx;
                    return HomeInputResult {
                        actions: self.activate_focused_entry(false),
                        signal: None,
                    };
                }
                return HomeInputResult::default();
            }
            InputEvent::PointerWheel {
                y,
                delta_x,
                delta_y,
                ..
            } => {
                if delta_x.abs() > delta_y.abs() {
                    if let Some(s_idx) = self.hit_test_shelf_band(*y) {
                        let shelf = &mut self.shelves[s_idx];
                        let max_sx = (shelf.total_content_width() - LOGICAL_WIDTH).max(0.0);
                        shelf.target_scroll_x =
                            (shelf.target_scroll_x + delta_x * 120.0).clamp(0.0, max_sx);
                    }
                } else if delta_y.abs() > 0.01 {
                    let max_sy = (self.total_content_height() - LOGICAL_HEIGHT).max(0.0);
                    self.target_scroll_y =
                        (self.target_scroll_y - delta_y * 140.0).clamp(0.0, max_sy);
                }
                return HomeInputResult {
                    actions: self.collect_visible_image_requests(),
                    signal: None,
                };
            }
            _ => {}
        }

        if self.focus_in_header {
            let outcome = self.header.handle_input(event, header_y);
            if outcome != HeaderEvent::Ignored {
                if matches!(
                    event,
                    InputEvent::KeyDown {
                        key: KeyCode::Left | KeyCode::Right,
                        ..
                    }
                ) {
                    self.header_focus_anim = 0.35;
                }
                return self.handle_header_outcome(outcome);
            }
        }

        let mut result = HomeInputResult::default();
        if let InputEvent::KeyDown { key, .. } = event {
            match key {
                KeyCode::Search => {
                    result.signal = Some(HomeNavSignal::OpenSearch);
                }
                KeyCode::Home => {
                    self.header.set_active_tab(HeaderTabId::Home);
                    self.focus_in_header = false;
                    self.focused_shelf = 0;
                    self.target_scroll_y = 0.0;
                    self.rebuild_shelves();
                    result.actions.extend(self.collect_visible_image_requests());
                }
                KeyCode::Back => {
                    if self.focus_in_header && !self.shelves.is_empty() {
                        self.focus_in_header = false;
                        self.sync_vertical_scroll();
                        self.queue_backdrop_for_focused_card();
                        result.actions.extend(self.collect_visible_image_requests());
                    } else if self.header.active_tab() != &HeaderTabId::Home {
                        self.header.set_active_tab(HeaderTabId::Home);
                        self.rebuild_shelves();
                        result.actions.extend(self.collect_visible_image_requests());
                    } else if self.focused_shelf > 0 {
                        self.focused_shelf = 0;
                        self.shelves[0].focused_col = 0;
                        self.shelves[0].sync_horizontal_safe_zone();
                        self.sync_vertical_scroll();
                        self.queue_backdrop_for_focused_card();
                        result.actions.extend(self.collect_visible_image_requests());
                    } else {
                        result.signal = Some(HomeNavSignal::RequestExitPrompt);
                    }
                }
                KeyCode::Left => {
                    if let Some(shelf) = self.shelves.get_mut(self.focused_shelf) {
                        if shelf.focused_col > 0 {
                            shelf.focused_col -= 1;
                            shelf.sync_horizontal_safe_zone();
                            self.queue_backdrop_for_focused_card();
                            result.actions.extend(self.collect_visible_image_requests());
                        }
                    }
                }
                KeyCode::Right => {
                    if let Some(shelf) = self.shelves.get_mut(self.focused_shelf) {
                        if shelf.focused_col + 1 < shelf.entries.len() {
                            shelf.focused_col += 1;
                            shelf.sync_horizontal_safe_zone();
                            self.queue_backdrop_for_focused_card();
                            result.actions.extend(self.collect_visible_image_requests());
                        }
                    }
                }
                KeyCode::Up => {
                    self.move_shelf_vertical(-1);
                    result.actions.extend(self.collect_visible_image_requests());
                }
                KeyCode::Down => {
                    self.move_shelf_vertical(1);
                    result.actions.extend(self.collect_visible_image_requests());
                }
                KeyCode::Ok => {
                    result.actions = self.activate_focused_entry(false);
                }
                KeyCode::Play | KeyCode::PlayPause => {
                    result.actions = self.activate_focused_entry(true);
                }
                _ => {}
            }
        }
        result
    }

    fn hit_test_shelf_band(&self, y: f32) -> Option<usize> {
        for idx in 0..self.shelves.len() {
            let top = self.shelf_top_y(idx) - self.scroll_y;
            let h = self.shelves[idx].total_row_height();
            if y >= top && y < top + h {
                return Some(idx);
            }
        }
        None
    }

    fn hit_test_section_header(&self, x: f32, y: f32) -> Option<LibraryView> {
        for (idx, shelf) in self.shelves.iter().enumerate() {
            let Some(view) = &shelf.linked_library else {
                continue;
            };
            let top = self.shelf_top_y(idx) - self.scroll_y;
            let title_rect = UiRect::new(HEADER_SIDE_PADDING, top, 460.0, 40.0);
            if title_rect.contains(x, y) {
                return Some(view.clone());
            }
        }
        None
    }

    fn hit_test_card(&self, x: f32, y: f32) -> Option<(usize, usize)> {
        for (s_idx, shelf) in self.shelves.iter().enumerate() {
            let top = self.shelf_top_y(s_idx) - self.scroll_y;
            let row_h = shelf.total_row_height();
            if y < top || y > top + row_h {
                continue;
            }
            let (card_w, card_h) = shelf.card_dimensions();
            let card_y = top + 42.0 + SHELF_SCALE_PAD_Y;
            for c_idx in 0..shelf.entries.len() {
                let card_x = shelf.card_x(c_idx) - shelf.scroll_x;
                let hit_rect = UiRect::new(card_x, card_y, card_w, card_h + shelf.footer_height());
                if hit_rect.contains(x, y) {
                    return Some((s_idx, c_idx));
                }
            }
        }
        None
    }

    fn secondary_label_for_item(shelf_id: &str, item: &MediaItem) -> Option<String> {
        if item.kind == MediaItemKind::Episode {
            let ep_code = item.episode_code();
            let ep_title = item.name.trim();
            let has_series = item
                .series_name
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty());
            let is_latest = shelf_id.starts_with("home:latest");
            return match (ep_code, ep_title) {
                (Some(code), name) if !name.is_empty() && !is_latest => {
                    Some(format!("{code} - {name}"))
                }
                (Some(code), _) => Some(code),
                (None, name) if has_series && !name.is_empty() => Some(name.to_string()),
                _ => item.production_year.map(|y| y.to_string()),
            };
        }
        if item.kind == MediaItemKind::Season
            && item
                .series_name
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty())
            && !item.name.trim().is_empty()
        {
            return Some(item.name.clone());
        }
        if item.kind == MediaItemKind::Series {
            if let Some(y) = item.production_year {
                return if item.status.as_deref() == Some("Continuing") {
                    Some(format!("{y} - Present"))
                } else {
                    Some(y.to_string())
                };
            }
        }
        match (item.production_year, item.formatted_runtime()) {
            (Some(y), Some(rt)) if shelf_id == "home:resume" => Some(format!("{y}  {rt}")),
            (Some(y), _) => Some(y.to_string()),
            (None, Some(rt)) => Some(rt),
            _ => None,
        }
    }

    fn primary_label_for_item(item: &MediaItem) -> &str {
        if matches!(item.kind, MediaItemKind::Episode | MediaItemKind::Season) {
            if let Some(series) = item.series_name.as_deref().filter(|s| !s.trim().is_empty()) {
                return series;
            }
        }
        &item.name
    }

    pub fn render(&self, canvas: &mut dyn ScreenCanvas) {
        let full_screen = UiRect::new(0.0, 0.0, LOGICAL_WIDTH, LOGICAL_HEIGHT);
        canvas.draw_quad(full_screen, QuadStyle::solid(TvColors::BG_CANVAS, 0.0));

        if self.enable_backdrops {
            let scrim_keep = 1.0 - f32::from(TvColors::BACKDROP_SCRIM.a) / 255.0;
            let mut any_drawn = false;
            if self.prev_backdrop_key.is_none() && self.backdrop_fade >= 0.999 {
                if let Some(curr) = &self.active_backdrop_key {
                    any_drawn |= canvas.draw_image_tinted(
                        full_screen,
                        curr,
                        0.0,
                        UiColor::rgba(38, 38, 38, 255),
                    );
                }
            } else {
                if let Some(prev) = &self.prev_backdrop_key {
                    any_drawn |= canvas.draw_image(
                        full_screen,
                        prev,
                        0.0,
                        (1.0 - self.backdrop_fade) * scrim_keep,
                    );
                }
                if let Some(curr) = &self.active_backdrop_key {
                    let eased_fade = ease_out_cubic(self.backdrop_fade);
                    any_drawn |= canvas.draw_image(full_screen, curr, 0.0, eased_fade * scrim_keep);
                }
            }
            if any_drawn {
                canvas.draw_gradient(
                    UiRect::new(
                        0.0,
                        LOGICAL_HEIGHT * 0.55,
                        LOGICAL_WIDTH,
                        LOGICAL_HEIGHT * 0.45,
                    ),
                    UiColor::TRANSPARENT,
                    TvColors::BG_CANVAS,
                    true,
                    0.0,
                );
            }
        }

        struct PreparedCard<'a> {
            shelf: &'a HomeShelf,
            entry: &'a ShelfEntry,
            image_rect: UiRect,
            artwork_key: Option<String>,
            secondary: Option<String>,
            focus_progress: f32,
            image_resident: bool,
        }

        impl<'a> PreparedCard<'a> {
            fn new(
                shelf: &'a HomeShelf,
                entry: &'a ShelfEntry,
                image_rect: UiRect,
                focus_progress: f32,
            ) -> Self {
                let artwork_key =
                    HomeScreen::entry_card_artwork(entry, shelf.aspect).map(|(k, _, _, _, _)| k);
                let secondary = match entry {
                    ShelfEntry::LibraryTile(_) => None,
                    ShelfEntry::Media(item) => {
                        HomeScreen::secondary_label_for_item(&shelf.id, item)
                    }
                };
                Self {
                    shelf,
                    entry,
                    image_rect,
                    artwork_key,
                    secondary,
                    focus_progress,
                    image_resident: false,
                }
            }

            fn to_spec(&self) -> MediaCardSpec<'_> {
                match self.entry {
                    ShelfEntry::LibraryTile(view) => MediaCardSpec {
                        image_rect: self.image_rect,
                        aspect: self.shelf.aspect,
                        image_cache_key: self.artwork_key.as_deref(),
                        fallback_seed: &view.id,
                        primary_text: &view.name,
                        secondary_text: None,
                        progress_ratio: 0.0,
                        played: false,
                        unplayed_count: None,
                        focus_progress: self.focus_progress,
                        overlay_center_label: true,
                    },
                    ShelfEntry::Media(item) => {
                        let unplayed =
                            if matches!(item.kind, MediaItemKind::Series | MediaItemKind::Season) {
                                item.user_data.unplayed_item_count
                            } else {
                                None
                            };
                        MediaCardSpec {
                            image_rect: self.image_rect,
                            aspect: self.shelf.aspect,
                            image_cache_key: self.artwork_key.as_deref(),
                            fallback_seed: &item.id,
                            primary_text: HomeScreen::primary_label_for_item(item),
                            secondary_text: self.secondary.as_deref(),
                            progress_ratio: item.progress_ratio(),
                            played: item.user_data.played,
                            unplayed_count: unplayed,
                            focus_progress: self.focus_progress,
                            overlay_center_label: false,
                        }
                    }
                }
            }
        }

        let mut headings: Vec<((f32, f32), String)> = Vec::with_capacity(self.shelves.len());
        let mut cards: Vec<PreparedCard<'_>> = Vec::with_capacity(24);

        for (s_idx, shelf) in self.shelves.iter().enumerate() {
            let row_top = self.shelf_top_y(s_idx) - self.scroll_y;
            let row_h = shelf.total_row_height();
            if row_top + row_h < -40.0 || row_top > LOGICAL_HEIGHT + 40.0 {
                continue;
            }

            let heading = if shelf.linked_library.is_some() {
                format!("{}  >", shelf.title)
            } else {
                shelf.title.clone()
            };
            headings.push(((HEADER_SIDE_PADDING, row_top + 6.0), heading));

            let (card_w, card_h) = shelf.card_dimensions();
            let cards_y = row_top + 42.0 + SHELF_SCALE_PAD_Y;

            let mut deferred_focused = None;
            for (c_idx, entry) in shelf.entries.iter().enumerate() {
                let card_x = shelf.card_x(c_idx) - shelf.scroll_x;
                if card_x + card_w < -60.0 || card_x > LOGICAL_WIDTH + 60.0 {
                    continue;
                }
                let f_prog = shelf.card_focus_progress.get(c_idx).copied().unwrap_or(0.0);
                if f_prog > 0.01
                    && !self.focus_in_header
                    && s_idx == self.focused_shelf
                    && c_idx == shelf.focused_col
                {
                    deferred_focused = Some((c_idx, card_x, f_prog));
                    continue;
                }
                cards.push(PreparedCard::new(
                    shelf,
                    entry,
                    UiRect::new(card_x, cards_y, card_w, card_h),
                    f_prog,
                ));
            }

            if let Some((f_col, card_x, f_prog)) = deferred_focused {
                cards.push(PreparedCard::new(
                    shelf,
                    &shelf.entries[f_col],
                    UiRect::new(card_x, cards_y, card_w, card_h),
                    f_prog,
                ));
            }
        }

        // Pass 1A: card backing/fallback surfaces coalesce into 1 SDF draw call.
        for card in &cards {
            let spec = card.to_spec();
            paint_media_card_pass(canvas, &spec, CardPass::FallbackSurface);
        }

        // Pass 1B: resident poster textures draw back-to-back without shader switching.
        for card in &mut cards {
            let resident = {
                let spec = card.to_spec();
                paint_media_card_poster(canvas, &spec)
            };
            card.image_resident = resident;
        }

        // Pass 2: progress bars, unplayed/played badges, and focus rings coalesce into 1 SDF draw.
        for card in &cards {
            let spec = card.to_spec();
            paint_media_card_pass(canvas, &spec, CardPass::Overlay);
        }

        // Pass 3: empty state, shelf headings, and all card labels coalesce into 1 glyph-atlas draw.
        if self.shelves.is_empty() {
            let msg = if self.is_loading {
                "Loading library shelves..."
            } else if self.header.active_tab() == &HeaderTabId::Favorites {
                "No favorite items marked yet."
            } else {
                "Your Jellyfin libraries are empty."
            };
            canvas.draw_text(
                (LOGICAL_WIDTH * 0.5, LOGICAL_HEIGHT * 0.5 - 14.0),
                msg,
                TextStyle::new(22.0, TvColors::TEXT_SECONDARY, FontWeight::Regular)
                    .with_align(TextAlign::Center),
            );
        }

        for (pos, heading) in &headings {
            canvas.draw_text(
                *pos,
                heading,
                TextStyle::new(26.0, TvColors::TEXT_PRIMARY, FontWeight::Bold),
            );
        }

        for card in &cards {
            let spec = card.to_spec();
            paint_media_card_labels_with_residency(canvas, &spec, card.image_resident);
        }

        self.header
            .render(canvas, -self.scroll_y, self.focus_in_header);
    }
}

#[cfg(test)]
mod tests {
    use beroe_models::{CollectionType, LatestLibraryRow, UserItemData, TICKS_PER_SECOND};

    use super::super::keyboard::DrawCommandList;
    use super::*;

    const fn key_down(key: KeyCode) -> InputEvent {
        InputEvent::KeyDown { key, repeat: false }
    }

    fn sample_home_feed() -> HomeFeed {
        let movies_view = LibraryView {
            id: "lib-movies".to_string(),
            name: "Movies".to_string(),
            collection_type: CollectionType::Movies,
            primary_image_tag: Some("vtag1".to_string()),
            ..Default::default()
        };
        let resume_ep = MediaItem {
            id: "ep-10".to_string(),
            name: "First Contact".to_string(),
            series_name: Some("Starlight".to_string()),
            kind: MediaItemKind::Episode,
            parent_index_number: Some(1),
            index_number: Some(4),
            run_time_ticks: Some(2400 * TICKS_PER_SECOND),
            backdrop_image_tags: vec!["bg-ep10".to_string()],
            user_data: UserItemData {
                playback_position_ticks: 600 * TICKS_PER_SECOND,
                ..Default::default()
            },
            ..Default::default()
        };
        let latest_series = MediaItem {
            id: "ser-1".to_string(),
            name: "Cyberia".to_string(),
            kind: MediaItemKind::Series,
            primary_image_tag: Some("ptag1".to_string()),
            user_data: UserItemData {
                unplayed_item_count: Some(8),
                ..Default::default()
            },
            ..Default::default()
        };
        HomeFeed {
            views: vec![movies_view.clone()],
            resume: vec![resume_ep],
            next_up: Vec::new(),
            latest_rows: vec![LatestLibraryRow {
                view: movies_view,
                items: vec![latest_series],
            }],
        }
    }

    #[test]
    fn home_builds_shelves_navigates_2d_crossfades_backdrop_and_restores_snapshots() {
        let mut home = HomeScreen::new();
        let initial_imgs = home.apply_event(&CoreEvent::HomeLoaded {
            feed: sample_home_feed(),
        });
        assert!(!initial_imgs.is_empty());
        assert_eq!(home.shelf_count(), 3);
        assert_eq!(home.focused_card_coords(), Some((0, 0)));

        let _ = home.handle_input(&key_down(KeyCode::Down));
        assert_eq!(home.focused_card_coords(), Some((1, 0)));
        let tick_actions = home.tick(0.20);
        assert!(tick_actions.iter().any(|a| matches!(
            a,
            AppAction::RequestImage {
                image_type: ImageType::Backdrop,
                max_width: 1280,
                ..
            }
        )));

        let play_res = home.handle_input(&key_down(KeyCode::Play));
        assert_eq!(
            play_res.actions,
            vec![AppAction::StartPlayback {
                item_id: "ep-10".to_string(),
                media_source_id: None,
                start_position_ms: Some(600_000),
                audio_stream_index: None,
                subtitle_stream_index: None,
            }]
        );

        let snap = home.capture_snapshot();
        let _ = home.handle_input(&key_down(KeyCode::Up));
        let _ = home.handle_input(&key_down(KeyCode::Up));
        assert!(home.focused_card_coords().is_none());

        home.restore_snapshot(&snap);
        assert_eq!(home.focused_card_coords(), Some((1, 0)));

        let mut canvas = DrawCommandList::new();
        home.render(&mut canvas);
        assert!(!canvas.commands().is_empty());
    }

    #[test]
    fn home_header_back_returns_to_content_and_recovers_focus_after_preload_dpad() {
        let mut home = HomeScreen::new();
        let _ = home.handle_input(&key_down(KeyCode::Down));
        assert!(home.focused_card_coords().is_none());

        let _ = home.handle_input(&key_down(KeyCode::Right));
        let _ = home.handle_input(&key_down(KeyCode::Right));
        let _ = home.handle_input(&key_down(KeyCode::Ok));
        assert_eq!(home.header().active_tab(), &HeaderTabId::Home);

        let _ = home.apply_event(&CoreEvent::HomeLoaded {
            feed: sample_home_feed(),
        });
        assert_eq!(home.focused_card_coords(), Some((0, 0)));

        let _ = home.handle_input(&key_down(KeyCode::Up));
        assert!(home.focused_card_coords().is_none());
        let first_back = home.handle_input(&InputEvent::PointerDown {
            x: 20.0,
            y: 20.0,
            button: PointerButton::Back,
        });
        assert_eq!(first_back.signal, None);
        assert_eq!(home.focused_card_coords(), Some((0, 0)));

        let second_back = home.handle_input(&InputEvent::PointerDown {
            x: 20.0,
            y: 20.0,
            button: PointerButton::Back,
        });
        assert_eq!(second_back.signal, Some(HomeNavSignal::RequestExitPrompt));
    }

    #[test]
    fn home_prefers_series_poster_on_latest_episodes_and_clean_thumbs_on_next_up() {
        let tv_view = LibraryView {
            id: "lib-anime".to_string(),
            name: "Anime".to_string(),
            collection_type: CollectionType::TvShows,
            primary_image_tag: Some("v-anime".to_string()),
            ..Default::default()
        };
        let resume_many: Vec<MediaItem> = (0..10)
            .map(|i| MediaItem {
                id: format!("res-{i}"),
                name: format!("Episode {i}"),
                series_name: Some(format!("Show {i}")),
                kind: MediaItemKind::Episode,
                parent_index_number: Some(1),
                index_number: Some(i + 1),
                primary_image_tag: Some(format!("raw-grab-{i}")),
                parent_thumb_item_id: Some(format!("ser-{i}")),
                parent_thumb_image_tag: Some(format!("clean-thumb-{i}")),
                ..Default::default()
            })
            .collect();
        let next_up_ep = MediaItem {
            id: "nu-5".to_string(),
            name: "Phantoms of the Dead".to_string(),
            series_id: Some("ser-frieren".to_string()),
            series_name: Some("Frieren".to_string()),
            kind: MediaItemKind::Episode,
            parent_index_number: Some(1),
            index_number: Some(5),
            primary_image_tag: Some("raw-sub-grab".to_string()),
            parent_backdrop_item_id: Some("ser-frieren".to_string()),
            parent_backdrop_image_tags: vec!["clean-bg-frieren".to_string()],
            ..Default::default()
        };
        let latest_ep = MediaItem {
            id: "lat-ep-12".to_string(),
            name: "Final Stage".to_string(),
            series_id: Some("ser-initial".to_string()),
            series_name: Some("Apex".to_string()),
            kind: MediaItemKind::Episode,
            parent_index_number: Some(2),
            index_number: Some(12),
            primary_image_tag: Some("ep12-16x9-still".to_string()),
            primary_image_aspect_ratio: Some(1.7777778),
            series_primary_image_tag: Some("ser-initial-poster".to_string()),
            ..Default::default()
        };

        let mut home = HomeScreen::new();
        let mut actions = home.apply_event(&CoreEvent::HomeLoaded {
            feed: HomeFeed {
                views: vec![tv_view.clone()],
                resume: resume_many,
                next_up: vec![next_up_ep],
                latest_rows: vec![LatestLibraryRow {
                    view: tv_view,
                    items: vec![latest_ep],
                }],
            },
        });
        assert!(actions.iter().any(|a| matches!(
            a,
            AppAction::RequestImage {
                item_id,
                image_type: ImageType::Thumb,
                tag: Some(tag),
                ..
            } if item_id == "ser-0" && tag == "clean-thumb-0"
        )));
        assert!(actions.iter().any(|a| matches!(
            a,
            AppAction::RequestImage {
                item_id,
                image_type: ImageType::Backdrop,
                tag: Some(tag),
                max_width: 480,
                ..
            } if item_id == "ser-frieren" && tag == "clean-bg-frieren"
        )));

        // Scroll down to expose Latest shelf and verify 2:3 series poster + labels + animation settle.
        for _ in 0..3 {
            let step = home.handle_input(&key_down(KeyCode::Down));
            actions.extend(step.actions);
        }
        assert!(home.is_scrolling());
        assert!(home.is_animating());
        assert!(actions.iter().any(|a| matches!(
            a,
            AppAction::RequestImage {
                item_id,
                image_type: ImageType::Primary,
                tag: Some(tag),
                max_width: 360,
                ..
            } if item_id == "ser-initial" && tag == "ser-initial-poster"
        )));

        for _ in 0..40 {
            let _ = home.tick(0.05);
        }
        assert!(!home.is_scrolling());
        assert!(!home.is_animating());

        let mut canvas = DrawCommandList::new();
        home.render(&mut canvas);
        let texts: Vec<&str> = canvas
            .commands()
            .iter()
            .filter_map(|c| match c {
                super::super::keyboard::DrawCommand::Text { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect();
        assert!(texts.contains(&"Frieren"));
        assert!(texts.contains(&"S1:E5 - Phantoms of the Dead"));
        assert!(texts.contains(&"Apex"));
        assert!(texts.contains(&"S2:E12"));
    }
}
