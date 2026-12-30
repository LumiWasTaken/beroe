use std::collections::HashMap;

use beroe_backend::{InputEvent, KeyCode, PointerButton};
use beroe_models::{
    AppAction, AuthSession, CardAspect, CollectionType, CoreEvent, HomeFeed, ImageType, MediaItem,
    MediaItemKind, SearchResults, UserSettings,
};

use super::header::{
    HeaderEvent, HeaderFocusSlot, HeaderTabId, HeaderTabItem, TopHeaderBar, HEADER_HEIGHT,
    HEADER_SIDE_PADDING,
};
use super::keyboard::{
    compute_safe_zone_scroll_x, ease_out_cubic, exp_smooth, paint_media_card_layer,
    paint_media_card_pass, step_focus_progress, CardPass, FontWeight, KeyboardEvent,
    KeyboardPurpose, MediaCardLayer, MediaCardSpec, OnScreenKeyboard, QuadStyle,
    RequestedImageTracker, ScreenCanvas, TextAlign, TextStyle, TvColors, UiColor, UiRect,
    LOGICAL_HEIGHT, LOGICAL_WIDTH,
};

pub const SEARCH_DEBOUNCE_SEC: f32 = 0.30;
pub const SEARCH_THUMB_WIDTH: f32 = 451.0;
pub const SEARCH_THUMB_HEIGHT: f32 = 254.0;
pub const SEARCH_POSTER_WIDTH: f32 = 300.0;
pub const SEARCH_POSTER_HEIGHT: f32 = 450.0;
pub const SEARCH_SHELF_GAP_X: f32 = 18.0;
pub const SEARCH_SCALE_PAD_Y: f32 = 27.0;

const QUERY_BAR_Y: f32 = HEADER_HEIGHT + 12.0;
const QUERY_BAR_HEIGHT: f32 = 64.0;
const KEYBOARD_WIDTH: f32 = 1360.0;
const KEYBOARD_X: f32 = (LOGICAL_WIDTH - KEYBOARD_WIDTH) * 0.5;
const KEYBOARD_Y: f32 = QUERY_BAR_Y + QUERY_BAR_HEIGHT + 16.0;
const KEYBOARD_HEIGHT: f32 = 340.0;
const RESULTS_TOP_Y: f32 = KEYBOARD_Y + KEYBOARD_HEIGHT + 24.0;
const MAX_SUGGESTIONS: usize = 6;
const SEARCH_HINT: &str = "Search movies, shows, episodes, people, and collections...";

#[inline]
fn unicode_case_eq(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

fn push_unique_suggestion(out: &mut Vec<String>, raw: &str) -> bool {
    let trimmed = raw.trim();
    if !trimmed.is_empty() && !out.iter().any(|s| unicode_case_eq(s, trimmed)) {
        out.push(trimmed.to_string());
    }
    out.len() >= MAX_SUGGESTIONS
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SearchShelfCategory {
    Movies,
    Series,
    Episodes,
    People,
    Collections,
}

impl SearchShelfCategory {
    pub const fn title(&self) -> &'static str {
        match self {
            Self::Movies => "Movies",
            Self::Series => "Shows",
            Self::Episodes => "Episodes",
            Self::People => "People",
            Self::Collections => "Collections",
        }
    }

    pub const fn aspect(&self) -> CardAspect {
        match self {
            Self::Episodes => CardAspect::Thumb16x9,
            Self::Movies | Self::Series | Self::People | Self::Collections => CardAspect::Poster2x3,
        }
    }
}

fn non_empty_tag(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|s| !s.is_empty())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchFocusZone {
    Header,
    QueryBar,
    Keyboard,
    Suggestions,
    Results,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchNavSignal {
    NavigateBack,
    JumpToHome { favorites_tab: bool },
    OpenSettings,
    OpenUserMenu,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SearchInputResult {
    pub actions: Vec<AppAction>,
    pub signal: Option<SearchNavSignal>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SearchFocusSnapshot {
    pub focus_zone: SearchFocusZone,
    pub query: String,
    pub keyboard_key: (usize, usize),
    pub suggestion_index: usize,
    pub shelf_index: usize,
    pub shelf_positions: Vec<(usize, f32)>,
    pub scroll_y: f32,
}

#[derive(Clone, Debug)]
struct SearchShelf {
    category: SearchShelfCategory,
    items: Vec<MediaItem>,
    focused_col: usize,
    scroll_x: f32,
    target_scroll_x: f32,
    card_focus_progress: Vec<f32>,
}

impl SearchShelf {
    fn new(category: SearchShelfCategory, items: Vec<MediaItem>) -> Self {
        let len = items.len();
        Self {
            category,
            items,
            focused_col: 0,
            scroll_x: 0.0,
            target_scroll_x: 0.0,
            card_focus_progress: vec![0.0; len],
        }
    }

    fn card_dimensions(&self) -> (f32, f32) {
        match self.category.aspect() {
            CardAspect::Thumb16x9 => (SEARCH_THUMB_WIDTH, SEARCH_THUMB_HEIGHT),
            CardAspect::Poster2x3 | CardAspect::Square1x1 => {
                (SEARCH_POSTER_WIDTH, SEARCH_POSTER_HEIGHT)
            }
        }
    }

    fn total_row_height(&self) -> f32 {
        42.0 + SEARCH_SCALE_PAD_Y * 2.0 + self.card_dimensions().1 + 78.0
    }

    fn card_x(&self, col: usize) -> f32 {
        HEADER_SIDE_PADDING + (col as f32) * (self.card_dimensions().0 + SEARCH_SHELF_GAP_X)
    }

    fn total_content_width(&self) -> f32 {
        if self.items.is_empty() {
            return LOGICAL_WIDTH;
        }
        let n = self.items.len() as f32;
        HEADER_SIDE_PADDING * 2.0 + n * self.card_dimensions().0 + (n - 1.0) * SEARCH_SHELF_GAP_X
    }

    fn sync_horizontal_safe_zone(&mut self) {
        if self.items.is_empty() {
            self.focused_col = 0;
            self.target_scroll_x = 0.0;
            return;
        }
        self.focused_col = self.focused_col.min(self.items.len() - 1);
        let (card_w, _) = self.card_dimensions();
        self.target_scroll_x = compute_safe_zone_scroll_x(
            self.target_scroll_x,
            self.card_x(self.focused_col),
            card_w,
            self.total_content_width(),
            LOGICAL_WIDTH,
            self.focused_col == 0,
        );
    }
}

#[derive(Clone, Debug)]
pub struct SearchScreen {
    header: TopHeaderBar,
    keyboard: OnScreenKeyboard,
    focus_zone: SearchFocusZone,
    query_bar_clear_focused: bool,
    query_bar_focus_anim: f32,
    clear_btn_focus_anim: f32,
    caret_blink_sec: f32,
    pending_debounce_sec: Option<f32>,
    last_dispatched_query: String,
    results_query: String,
    is_searching: bool,
    auto_focus_results_on_load: bool,
    suggestions: Vec<String>,
    custom_suggestions_pinned: bool,
    focused_suggestion: usize,
    suggestion_focus_progress: Vec<f32>,
    results: SearchResults,
    shelves: Vec<SearchShelf>,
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
}

impl Default for SearchScreen {
    fn default() -> Self {
        Self::new()
    }
}

impl SearchScreen {
    pub fn new() -> Self {
        let mut header = TopHeaderBar::new_home();
        header.set_title("Search");
        header.set_show_back_button(true);
        header.set_tabs(
            vec![
                HeaderTabItem::new(HeaderTabId::Home, "Home"),
                HeaderTabItem::new(HeaderTabId::Favorites, "Favorites"),
            ],
            HeaderTabId::Custom("Search".to_string()),
        );
        header.set_focused_slot(HeaderFocusSlot::BackButton);

        let mut keyboard = OnScreenKeyboard::new(
            KeyboardPurpose::Search,
            SEARCH_HINT,
            Self::keyboard_rect_at(0.0),
        );
        keyboard.set_show_preview_bar(false);
        keyboard.set_trap_vertical_focus(false);

        Self {
            header,
            keyboard,
            focus_zone: SearchFocusZone::Keyboard,
            query_bar_clear_focused: false,
            query_bar_focus_anim: 0.0,
            clear_btn_focus_anim: 0.0,
            caret_blink_sec: 0.0,
            pending_debounce_sec: None,
            last_dispatched_query: String::new(),
            results_query: String::new(),
            is_searching: false,
            auto_focus_results_on_load: false,
            suggestions: Vec::new(),
            custom_suggestions_pinned: false,
            focused_suggestion: 0,
            suggestion_focus_progress: Vec::new(),
            results: SearchResults::default(),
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
        }
    }

    const fn keyboard_rect_at(scroll_y: f32) -> UiRect {
        UiRect::new(
            KEYBOARD_X,
            KEYBOARD_Y - scroll_y,
            KEYBOARD_WIDTH,
            KEYBOARD_HEIGHT,
        )
    }

    const fn query_bar_rect_at(scroll_y: f32) -> UiRect {
        UiRect::new(
            HEADER_SIDE_PADDING,
            QUERY_BAR_Y - scroll_y,
            LOGICAL_WIDTH - HEADER_SIDE_PADDING * 2.0,
            QUERY_BAR_HEIGHT,
        )
    }

    const fn clear_button_rect_at(scroll_y: f32) -> UiRect {
        let bar = Self::query_bar_rect_at(scroll_y);
        UiRect::new(bar.right() - 116.0, bar.y + 11.0, 102.0, 42.0)
    }

    pub fn header(&self) -> &TopHeaderBar {
        &self.header
    }

    pub fn header_mut(&mut self) -> &mut TopHeaderBar {
        &mut self.header
    }

    pub fn keyboard(&self) -> &OnScreenKeyboard {
        &self.keyboard
    }

    pub fn set_session(&mut self, session: Option<&AuthSession>) {
        self.header.set_session(session);
    }

    pub fn suggestions(&self) -> &[String] {
        &self.suggestions
    }

    pub fn query(&self) -> &str {
        self.keyboard.text()
    }

    pub const fn focus_zone(&self) -> SearchFocusZone {
        self.focus_zone
    }

    pub const fn is_searching(&self) -> bool {
        self.is_searching || self.pending_debounce_sec.is_some()
    }

    pub fn shelf_count(&self) -> usize {
        self.shelves.len()
    }

    pub fn shelf_categories(&self) -> Vec<SearchShelfCategory> {
        self.shelves.iter().map(|s| s.category).collect()
    }

    pub const fn is_text_input_active(&self) -> bool {
        true
    }

    const fn is_caret_active(&self) -> bool {
        matches!(self.focus_zone, SearchFocusZone::Keyboard)
            || (matches!(self.focus_zone, SearchFocusZone::QueryBar)
                && !self.query_bar_clear_focused)
    }

    #[inline]
    pub fn is_scrolling(&self) -> bool {
        (self.scroll_y - self.target_scroll_y).abs() > 0.25
            || self
                .shelves
                .iter()
                .any(|s| (s.scroll_x - s.target_scroll_x).abs() > 0.25)
    }

    pub fn is_animating(&self) -> bool {
        let in_bar = self.focus_zone == SearchFocusZone::QueryBar;
        let qb_tgt = if in_bar && !self.query_bar_clear_focused {
            1.0
        } else {
            0.0
        };
        let clr_tgt = if in_bar && self.query_bar_clear_focused {
            1.0
        } else {
            0.0
        };

        self.is_scrolling()
            || self.pending_debounce_sec.is_some()
            || self.pending_backdrop.is_some()
            || self.backdrop_fade < 1.0
            || self.is_caret_active()
            || self
                .keyboard
                .is_animating(self.focus_zone == SearchFocusZone::Keyboard)
            || self
                .header
                .is_animating(self.focus_zone == SearchFocusZone::Header)
            || (self.query_bar_focus_anim - qb_tgt).abs() > 0.005
            || (self.clear_btn_focus_anim - clr_tgt).abs() > 0.005
            || self
                .suggestion_focus_progress
                .iter()
                .enumerate()
                .any(|(i, &p)| {
                    let tgt = if self.focus_zone == SearchFocusZone::Suggestions
                        && i == self.focused_suggestion
                    {
                        1.0
                    } else {
                        0.0
                    };
                    (p - tgt).abs() > 0.005
                })
            || self.shelves.iter().enumerate().any(|(si, s)| {
                let sf = self.focus_zone == SearchFocusZone::Results && si == self.focused_shelf;
                s.card_focus_progress.iter().enumerate().any(|(ci, &p)| {
                    let tgt = if sf && ci == s.focused_col { 1.0 } else { 0.0 };
                    (p - tgt).abs() > 0.005
                })
            })
    }

    #[inline]
    pub fn has_visual_activity(&self) -> bool {
        self.is_animating()
    }

    pub fn clear_requested_images(&mut self) {
        self.requested_images.clear();
        self.header.clear_requested_images();
    }

    pub fn sync_resident_images<F: FnMut(&str) -> bool>(&mut self, mut keep: F) {
        self.requested_images.retain(&mut keep);
        self.header.sync_resident_images(keep);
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

    pub fn set_query(&mut self, query: &str) {
        self.keyboard.set_text(query);
        self.on_query_edited();
    }

    pub fn set_suggestions(&mut self, suggestions: Vec<String>) {
        let mut deduped = Vec::new();
        for item in suggestions {
            if push_unique_suggestion(&mut deduped, &item) {
                break;
            }
        }
        self.custom_suggestions_pinned = true;
        self.suggestion_focus_progress = vec![0.0; deduped.len()];
        self.suggestions = deduped;
        self.focused_suggestion = self
            .focused_suggestion
            .min(self.suggestions.len().saturating_sub(1));
        if self.suggestions.is_empty() && self.focus_zone == SearchFocusZone::Suggestions {
            self.focus_zone = SearchFocusZone::Keyboard;
        }
    }

    pub fn focused_card_coords(&self) -> Option<(usize, usize)> {
        (self.focus_zone == SearchFocusZone::Results)
            .then(|| self.shelves.get(self.focused_shelf))
            .flatten()
            .filter(|s| !s.items.is_empty())
            .map(|s| (self.focused_shelf, s.focused_col))
    }

    pub fn focused_item(&self) -> Option<&MediaItem> {
        let (s_idx, c_idx) = self.focused_card_coords()?;
        self.shelves.get(s_idx)?.items.get(c_idx)
    }

    pub fn capture_snapshot(&self) -> SearchFocusSnapshot {
        SearchFocusSnapshot {
            focus_zone: self.focus_zone,
            query: self.keyboard.text().to_string(),
            keyboard_key: self.keyboard.focused_key(),
            suggestion_index: self.focused_suggestion,
            shelf_index: self.focused_shelf,
            shelf_positions: self
                .shelves
                .iter()
                .map(|s| (s.focused_col, s.target_scroll_x))
                .collect(),
            scroll_y: self.target_scroll_y,
        }
    }

    pub fn restore_snapshot(&mut self, snapshot: &SearchFocusSnapshot) {
        self.keyboard.set_text(&snapshot.query);
        self.target_scroll_y = snapshot.scroll_y;
        self.scroll_y = snapshot.scroll_y;
        self.keyboard
            .set_bounds(Self::keyboard_rect_at(self.scroll_y));
        self.focus_keyboard_coords(snapshot.keyboard_key.0, snapshot.keyboard_key.1);

        if !self.suggestions.is_empty() {
            self.focused_suggestion = snapshot.suggestion_index.min(self.suggestions.len() - 1);
        }
        if !self.shelves.is_empty() {
            self.focused_shelf = snapshot.shelf_index.min(self.shelves.len() - 1);
        }
        for (shelf, (col, sx)) in self.shelves.iter_mut().zip(snapshot.shelf_positions.iter()) {
            if !shelf.items.is_empty() {
                shelf.focused_col = (*col).min(shelf.items.len() - 1);
            }
            shelf.target_scroll_x = *sx;
            shelf.scroll_x = *sx;
        }
        self.focus_zone = match snapshot.focus_zone {
            SearchFocusZone::Results if self.shelves.is_empty() => SearchFocusZone::Keyboard,
            SearchFocusZone::Suggestions if !self.is_showing_suggestions() => {
                SearchFocusZone::Keyboard
            }
            other => other,
        };
        self.queue_backdrop_for_focused_card();
    }

    fn is_showing_suggestions(&self) -> bool {
        self.keyboard.text().trim().is_empty() && !self.suggestions.is_empty()
    }

    fn on_query_edited(&mut self) {
        self.caret_blink_sec = 0.0;
        self.auto_focus_results_on_load = false;
        let trimmed = self.keyboard.text().trim().to_string();
        if trimmed.is_empty() {
            self.query_bar_clear_focused = false;
            self.pending_debounce_sec = None;
            self.last_dispatched_query.clear();
            self.results_query.clear();
            self.is_searching = false;
            self.results = SearchResults::default();
            self.shelves.clear();
            self.focused_shelf = 0;
            self.target_scroll_y = 0.0;
            self.pending_backdrop = None;
            self.active_backdrop_source = None;
            if self.focus_zone == SearchFocusZone::Results {
                self.focus_zone = SearchFocusZone::Keyboard;
            }
        } else if trimmed == self.last_dispatched_query {
            self.pending_debounce_sec = None;
        } else {
            self.pending_debounce_sec = Some(SEARCH_DEBOUNCE_SEC);
        }
    }

    fn flush_search_now(&mut self) -> Option<AppAction> {
        self.pending_debounce_sec = None;
        let trimmed = self.keyboard.text().trim().to_string();
        if trimmed.is_empty() {
            self.is_searching = false;
            return None;
        }
        self.is_searching = true;
        self.last_dispatched_query = trimmed.clone();
        Some(AppAction::Search { query: trimmed })
    }

    fn populate_suggestions_from_feed(&mut self, feed: &HomeFeed) {
        if self.custom_suggestions_pinned {
            return;
        }
        let mut pool = Vec::new();
        for item in feed
            .resume
            .iter()
            .chain(feed.next_up.iter())
            .chain(feed.latest_rows.iter().flat_map(|r| r.items.iter()))
        {
            let candidate = if item.kind == MediaItemKind::Episode {
                item.series_name
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .unwrap_or(&item.name)
            } else {
                &item.name
            };
            if push_unique_suggestion(&mut pool, candidate) {
                break;
            }
        }
        self.suggestion_focus_progress = vec![0.0; pool.len()];
        self.suggestions = pool;
        self.focused_suggestion = self
            .focused_suggestion
            .min(self.suggestions.len().saturating_sub(1));
    }

    pub fn apply_event(&mut self, event: &CoreEvent) -> Vec<AppAction> {
        match event {
            CoreEvent::SearchResultsLoaded { query, results } => {
                let incoming = query.trim();
                if self.keyboard.text().trim().is_empty()
                    && self.last_dispatched_query.is_empty()
                    && self.pending_debounce_sec.is_none()
                    && !incoming.is_empty()
                {
                    self.keyboard.set_text(incoming);
                    self.last_dispatched_query = incoming.to_string();
                } else if !unicode_case_eq(incoming, self.keyboard.text().trim()) {
                    return Vec::new();
                }
                let preserve_positions = unicode_case_eq(&self.results_query, incoming);
                self.results_query = incoming.to_string();
                self.is_searching = false;
                self.results = results.clone();
                if !preserve_positions {
                    self.focused_shelf = 0;
                }
                self.rebuild_shelves(preserve_positions);
                if std::mem::take(&mut self.auto_focus_results_on_load) {
                    let _ = self.enter_results_from_keyboard();
                }
            }
            CoreEvent::HomeLoaded { feed } => self.populate_suggestions_from_feed(feed),
            CoreEvent::ItemUserDataUpdated {
                item_id,
                played,
                favorite,
            } => {
                let apply_update = |item: &mut MediaItem| {
                    if let Some(p) = *played {
                        item.user_data.played = p;
                    }
                    if let Some(f) = *favorite {
                        item.user_data.is_favorite = f;
                    }
                };
                for list in [
                    &mut self.results.movies,
                    &mut self.results.series,
                    &mut self.results.episodes,
                    &mut self.results.people,
                    &mut self.results.collections,
                ] {
                    list.iter_mut()
                        .filter(|i| i.id == *item_id)
                        .for_each(&apply_update);
                }
                for shelf in &mut self.shelves {
                    shelf
                        .items
                        .iter_mut()
                        .filter(|i| i.id == *item_id)
                        .for_each(&apply_update);
                }
            }
            CoreEvent::Error { .. } => {
                self.is_searching = false;
                self.auto_focus_results_on_load = false;
            }
            _ => {}
        }
        self.collect_visible_image_requests()
    }

    fn rebuild_shelves(&mut self, preserve_positions: bool) {
        let previous: HashMap<SearchShelfCategory, (usize, f32, f32)> = if preserve_positions {
            self.shelves
                .iter()
                .map(|s| (s.category, (s.focused_col, s.scroll_x, s.target_scroll_x)))
                .collect()
        } else {
            HashMap::new()
        };

        let groups: [(SearchShelfCategory, &[MediaItem]); 5] = [
            (SearchShelfCategory::Movies, &self.results.movies),
            (SearchShelfCategory::Series, &self.results.series),
            (SearchShelfCategory::Episodes, &self.results.episodes),
            (SearchShelfCategory::People, &self.results.people),
            (SearchShelfCategory::Collections, &self.results.collections),
        ];

        let mut next_shelves = Vec::new();
        for (cat, slice) in groups {
            if !slice.is_empty() {
                let mut shelf = SearchShelf::new(cat, slice.to_vec());
                if let Some((col, sx, tsx)) = previous.get(&cat).copied() {
                    shelf.focused_col = col.min(shelf.items.len() - 1);
                    shelf.scroll_x = sx;
                    shelf.target_scroll_x = tsx;
                    shelf.sync_horizontal_safe_zone();
                }
                next_shelves.push(shelf);
            }
        }

        self.shelves = next_shelves;
        if self.shelves.is_empty() {
            self.focused_shelf = 0;
            if self.focus_zone == SearchFocusZone::Results {
                self.focus_zone = SearchFocusZone::Keyboard;
            }
            self.target_scroll_y = 0.0;
        } else {
            self.focused_shelf = self.focused_shelf.min(self.shelves.len() - 1);
            if self.focus_zone == SearchFocusZone::Results {
                self.sync_vertical_scroll();
            }
        }
        self.queue_backdrop_for_focused_card();
    }

    fn shelf_top_y(&self, shelf_idx: usize) -> f32 {
        RESULTS_TOP_Y
            + self
                .shelves
                .iter()
                .take(shelf_idx)
                .map(SearchShelf::total_row_height)
                .sum::<f32>()
    }

    fn total_content_height(&self) -> f32 {
        RESULTS_TOP_Y
            + self
                .shelves
                .iter()
                .map(SearchShelf::total_row_height)
                .sum::<f32>()
            + 64.0
    }

    fn sync_vertical_scroll(&mut self) {
        if self.focus_zone != SearchFocusZone::Results || self.shelves.is_empty() {
            self.target_scroll_y = 0.0;
            return;
        }
        let top = self.shelf_top_y(self.focused_shelf);
        let bottom = top + self.shelves[self.focused_shelf].total_row_height();
        let max_scroll = (self.total_content_height() - LOGICAL_HEIGHT).max(0.0);
        if top - self.target_scroll_y < 84.0 {
            self.target_scroll_y = (top - 84.0).clamp(0.0, max_scroll);
        } else if bottom - self.target_scroll_y > LOGICAL_HEIGHT - 56.0 {
            self.target_scroll_y = (bottom - (LOGICAL_HEIGHT - 56.0)).clamp(0.0, max_scroll);
        }
    }

    fn focus_keyboard_coords(&mut self, row: usize, col: usize) {
        if let Some(k) = self
            .keyboard
            .layout_keys()
            .into_iter()
            .find(|k| k.row == row && k.col == col)
        {
            let (cx, cy) = k.rect.center();
            let _ = self.keyboard.handle_input(&InputEvent::PointerMove {
                x: cx,
                y: cy,
                dx: 0.0,
                dy: 0.0,
            });
        }
    }

    fn focus_keyboard_row_near_x(&mut self, row: usize, target_x: f32) {
        if let Some(best) = self
            .keyboard
            .layout_keys()
            .into_iter()
            .filter(|k| k.row == row)
            .min_by(|a, b| {
                (a.rect.center().0 - target_x)
                    .abs()
                    .partial_cmp(&(b.rect.center().0 - target_x).abs())
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
        {
            let (cx, cy) = best.rect.center();
            let _ = self.keyboard.handle_input(&InputEvent::PointerMove {
                x: cx,
                y: cy,
                dx: 0.0,
                dy: 0.0,
            });
        }
    }

    fn select_closest_shelf_col(shelf: &mut SearchShelf, target_cx: f32) {
        let (cw, _) = shelf.card_dimensions();
        if let Some(best_col) = (0..shelf.items.len()).min_by(|&a, &b| {
            let da = (shelf.card_x(a) - shelf.scroll_x + cw * 0.5 - target_cx).abs();
            let db = (shelf.card_x(b) - shelf.scroll_x + cw * 0.5 - target_cx).abs();
            da.partial_cmp(&db).unwrap_or(std::cmp::Ordering::Equal)
        }) {
            shelf.focused_col = best_col;
            shelf.sync_horizontal_safe_zone();
        }
    }

    fn enter_results_from_keyboard(&mut self) -> bool {
        if self.shelves.is_empty() {
            return false;
        }
        let (r, c) = self.keyboard.focused_key();
        let target_cx = self
            .keyboard
            .layout_keys()
            .into_iter()
            .find(|k| k.row == r && k.col == c)
            .map_or(LOGICAL_WIDTH * 0.5, |k| k.rect.center().0);
        self.focused_shelf = 0;
        Self::select_closest_shelf_col(&mut self.shelves[0], target_cx);
        self.focus_zone = SearchFocusZone::Results;
        self.sync_vertical_scroll();
        self.queue_backdrop_for_focused_card();
        true
    }

    fn move_shelf_vertical(&mut self, delta: isize) {
        if self.shelves.is_empty() {
            self.focus_zone = SearchFocusZone::Keyboard;
            self.target_scroll_y = 0.0;
            return;
        }
        let cur = &self.shelves[self.focused_shelf];
        let visual_cx = cur.card_x(cur.focused_col) - cur.scroll_x + cur.card_dimensions().0 * 0.5;
        let target_idx = (self.focused_shelf as isize) + delta;
        if target_idx < 0 {
            self.focus_zone = SearchFocusZone::Keyboard;
            self.target_scroll_y = 0.0;
            self.focus_keyboard_row_near_x(4, visual_cx);
        } else if (target_idx as usize) < self.shelves.len() {
            let next_idx = target_idx as usize;
            Self::select_closest_shelf_col(&mut self.shelves[next_idx], visual_cx);
            self.focused_shelf = next_idx;
            self.sync_vertical_scroll();
            self.queue_backdrop_for_focused_card();
        }
    }

    fn queue_backdrop_for_focused_card(&mut self) {
        if !self.enable_backdrops || self.focus_zone != SearchFocusZone::Results {
            return;
        }
        if let Some((id, tag)) = self
            .focused_item()
            .and_then(MediaItem::best_backdrop_source)
        {
            let key = format!("backdrop:{id}:{tag}:w1280");
            if self.active_backdrop_key.as_deref() != Some(key.as_str()) {
                self.pending_backdrop = Some((key, id.to_string(), tag.to_string()));
                self.backdrop_dwell_sec = 0.0;
            } else {
                self.pending_backdrop = None;
            }
        }
    }

    fn item_card_artwork(
        item: &MediaItem,
        category: SearchShelfCategory,
    ) -> Option<(String, String, ImageType, String, u32)> {
        match category {
            SearchShelfCategory::Episodes => {
                let (id, img_type, tag) = item.best_landscape_source()?;
                Some((
                    format!("item:{id}:{}:{tag}:w480", img_type.as_path_segment()),
                    id.to_string(),
                    img_type,
                    tag.to_string(),
                    480,
                ))
            }
            SearchShelfCategory::People => {
                let id = non_empty_tag(Some(item.id.as_str()))?;
                let tag = non_empty_tag(item.primary_image_tag.as_deref())?;
                Some((
                    format!("item:{id}:Primary:{tag}:w360"),
                    id.to_string(),
                    ImageType::Primary,
                    tag.to_string(),
                    360,
                ))
            }
            SearchShelfCategory::Movies
            | SearchShelfCategory::Series
            | SearchShelfCategory::Collections => {
                let (id, img_type, tag) = item.best_poster_source()?;
                Some((
                    format!("item:{id}:{}:{tag}:w360", img_type.as_path_segment()),
                    id.to_string(),
                    img_type,
                    tag.to_string(),
                    360,
                ))
            }
        }
    }

    fn collect_visible_image_requests(&mut self) -> Vec<AppAction> {
        let mut actions = self.header.take_pending_image_requests();
        let max_new = if self.is_scrolling() { 8usize } else { 24usize };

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
                for (c_idx, item) in shelf.items.iter().enumerate() {
                    let abs_left = shelf.card_x(c_idx);
                    if abs_left + card_w < min_sx - pad_left
                        || abs_left > max_sx + LOGICAL_WIDTH + pad_right
                    {
                        continue;
                    }
                    if let Some((cache_key, item_id, image_type, tag, max_width)) =
                        Self::item_card_artwork(item, shelf.category)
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
                            if actions.len() >= max_new {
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
        self.header
            .tick(dt_sec, self.focus_zone == SearchFocusZone::Header);
        self.scroll_y = exp_smooth(self.scroll_y, self.target_scroll_y, 16.0, dt_sec);
        self.keyboard
            .set_bounds(Self::keyboard_rect_at(self.scroll_y));
        self.keyboard.tick(dt_sec);
        self.caret_blink_sec = (self.caret_blink_sec + dt_sec) % 1.06;

        let in_bar = self.focus_zone == SearchFocusZone::QueryBar;
        self.query_bar_focus_anim = step_focus_progress(
            self.query_bar_focus_anim,
            in_bar && !self.query_bar_clear_focused,
            dt_sec,
        );
        self.clear_btn_focus_anim = step_focus_progress(
            self.clear_btn_focus_anim,
            in_bar && self.query_bar_clear_focused,
            dt_sec,
        );

        if let Some(rem) = self.pending_debounce_sec {
            if rem - dt_sec <= 0.0 {
                actions.extend(self.flush_search_now());
            } else {
                self.pending_debounce_sec = Some(rem - dt_sec);
            }
        }

        self.suggestion_focus_progress
            .resize(self.suggestions.len(), 0.0);
        for (i, prog) in self.suggestion_focus_progress.iter_mut().enumerate() {
            *prog = step_focus_progress(
                *prog,
                self.focus_zone == SearchFocusZone::Suggestions && i == self.focused_suggestion,
                dt_sec,
            );
        }

        for (s_idx, shelf) in self.shelves.iter_mut().enumerate() {
            shelf.scroll_x = exp_smooth(shelf.scroll_x, shelf.target_scroll_x, 16.0, dt_sec);
            let shelf_focused =
                self.focus_zone == SearchFocusZone::Results && s_idx == self.focused_shelf;
            shelf.card_focus_progress.resize(shelf.items.len(), 0.0);
            for (c_idx, prog) in shelf.card_focus_progress.iter_mut().enumerate() {
                *prog =
                    step_focus_progress(*prog, shelf_focused && c_idx == shelf.focused_col, dt_sec);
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

    fn activate_focused_result(&self, play_immediately: bool) -> Vec<AppAction> {
        let Some((s_idx, c_idx)) = self.focused_card_coords() else {
            return Vec::new();
        };
        let Some(shelf) = self.shelves.get(s_idx) else {
            return Vec::new();
        };
        let Some(item) = shelf.items.get(c_idx) else {
            return Vec::new();
        };
        let is_collection_card = shelf.category == SearchShelfCategory::Collections
            || item.kind == MediaItemKind::BoxSet;

        if play_immediately {
            if item.is_playable() {
                let start_position_ms = Some(if item.is_resumable() {
                    item.resume_position_ms()
                } else {
                    0
                });
                return vec![AppAction::StartPlayback {
                    item_id: item.id.clone(),
                    media_source_id: None,
                    start_position_ms,
                    audio_stream_index: None,
                    subtitle_stream_index: None,
                }];
            }
            if item.is_playable_container() || is_collection_card {
                return vec![AppAction::StartPlayback {
                    item_id: item.id.clone(),
                    media_source_id: None,
                    start_position_ms: None,
                    audio_stream_index: None,
                    subtitle_stream_index: None,
                }];
            }
        }

        if is_collection_card || item.is_browsable_container() {
            let mut view = item.to_library_view();
            if is_collection_card
                && !matches!(
                    &view.collection_type,
                    CollectionType::Other(s) if s.eq_ignore_ascii_case("boxset")
                )
            {
                view.collection_type = CollectionType::Other("boxset".to_string());
            }
            vec![AppAction::OpenLibrary { view }]
        } else {
            vec![AppAction::OpenItemDetail {
                item_id: item.id.clone(),
            }]
        }
    }

    fn handle_header_outcome(&mut self, outcome: HeaderEvent) -> SearchInputResult {
        let mut res = SearchInputResult::default();
        match outcome {
            HeaderEvent::NavigateBack => res.signal = Some(SearchNavSignal::NavigateBack),
            HeaderEvent::SelectTab(HeaderTabId::Home) => {
                res.signal = Some(SearchNavSignal::JumpToHome {
                    favorites_tab: false,
                });
            }
            HeaderEvent::SelectTab(HeaderTabId::Favorites) => {
                res.signal = Some(SearchNavSignal::JumpToHome {
                    favorites_tab: true,
                });
            }
            HeaderEvent::OpenSearch => {
                self.focus_zone = SearchFocusZone::Keyboard;
                self.target_scroll_y = 0.0;
            }
            HeaderEvent::OpenSettings => res.signal = Some(SearchNavSignal::OpenSettings),
            HeaderEvent::OpenUserMenu => res.signal = Some(SearchNavSignal::OpenUserMenu),
            HeaderEvent::FocusContentBelow => {
                self.focus_zone = SearchFocusZone::QueryBar;
                self.query_bar_clear_focused = false;
                self.target_scroll_y = 0.0;
            }
            HeaderEvent::Ignored | HeaderEvent::Consumed | HeaderEvent::SelectTab(_) => {}
        }
        res
    }

    fn suggestion_pill_rect(&self, idx: usize) -> UiRect {
        let approx_w = ((self.suggestions.get(idx).map_or(0, |s| s.chars().count()) as f32) * 11.5
            + 56.0)
            .clamp(180.0, 680.0);
        UiRect::new(
            (LOGICAL_WIDTH - approx_w) * 0.5,
            RESULTS_TOP_Y - self.scroll_y + 50.0 + (idx as f32) * 48.0,
            approx_w,
            40.0,
        )
    }

    fn hit_test_suggestion(&self, x: f32, y: f32) -> Option<usize> {
        self.is_showing_suggestions()
            .then(|| {
                (0..self.suggestions.len()).find(|&i| self.suggestion_pill_rect(i).contains(x, y))
            })
            .flatten()
    }

    fn hit_test_card(&self, x: f32, y: f32) -> Option<(usize, usize)> {
        for (s_idx, shelf) in self.shelves.iter().enumerate() {
            let top = self.shelf_top_y(s_idx) - self.scroll_y;
            if y < top || y > top + shelf.total_row_height() {
                continue;
            }
            let (card_w, card_h) = shelf.card_dimensions();
            let card_y = top + 42.0 + SEARCH_SCALE_PAD_Y;
            if let Some(c_idx) = (0..shelf.items.len()).find(|&c| {
                UiRect::new(
                    shelf.card_x(c) - shelf.scroll_x,
                    card_y,
                    card_w,
                    card_h + 58.0,
                )
                .contains(x, y)
            }) {
                return Some((s_idx, c_idx));
            }
        }
        None
    }

    fn handle_keyboard_outcome(&mut self, outcome: KeyboardEvent) -> SearchInputResult {
        let mut res = SearchInputResult::default();
        match outcome {
            KeyboardEvent::Ignored | KeyboardEvent::Consumed => {}
            KeyboardEvent::Changed(_) => self.on_query_edited(),
            KeyboardEvent::Submitted(_) => {
                let already_loaded = !self.is_searching
                    && self.pending_debounce_sec.is_none()
                    && unicode_case_eq(&self.last_dispatched_query, self.keyboard.text().trim())
                    && !self.shelves.is_empty();
                res.actions.extend(self.flush_search_now());
                if already_loaded {
                    self.auto_focus_results_on_load = false;
                    let _ = self.enter_results_from_keyboard();
                } else {
                    self.auto_focus_results_on_load = !self.keyboard.text().trim().is_empty();
                }
            }
            KeyboardEvent::RequestPlatformInput {
                initial_text,
                hint,
                secret,
            } => {
                res.actions.push(AppAction::RequestPlatformTextInput {
                    initial_text,
                    hint,
                    secret,
                });
            }
            KeyboardEvent::FocusExitedTop => {
                self.focus_zone = SearchFocusZone::QueryBar;
                self.query_bar_clear_focused = false;
                self.target_scroll_y = 0.0;
            }
            KeyboardEvent::FocusExitedBottom => {
                if !self.enter_results_from_keyboard() {
                    if self.is_showing_suggestions() {
                        self.focus_zone = SearchFocusZone::Suggestions;
                        self.focused_suggestion = 0;
                    } else if !self.keyboard.text().trim().is_empty() {
                        if self.pending_debounce_sec.is_some() {
                            res.actions.extend(self.flush_search_now());
                        }
                        if self.is_searching {
                            self.auto_focus_results_on_load = true;
                        }
                    }
                }
            }
            KeyboardEvent::Cancelled => res.signal = Some(SearchNavSignal::NavigateBack),
        }
        res
    }

    pub fn handle_input(&mut self, event: &InputEvent) -> SearchInputResult {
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
        self.keyboard
            .set_bounds(Self::keyboard_rect_at(self.scroll_y));

        if self.focus_zone != SearchFocusZone::Keyboard
            && matches!(event, InputEvent::TextInput { .. })
        {
            if self.focus_zone != SearchFocusZone::QueryBar {
                self.focus_zone = SearchFocusZone::Keyboard;
                self.target_scroll_y = 0.0;
            }
            let outcome = self.keyboard.handle_input(event);
            return self.handle_keyboard_outcome(outcome);
        }

        match event {
            InputEvent::PointerMove { x, y, .. } => {
                self.update_pointer_hover(*x, *y, header_y, event);
                return SearchInputResult::default();
            }
            InputEvent::PointerDown {
                x,
                y,
                button: PointerButton::Primary,
            } => {
                return self.activate_pointer_click(*x, *y, header_y, event);
            }
            InputEvent::PointerWheel {
                y,
                delta_x,
                delta_y,
                ..
            } => {
                if delta_x.abs() > delta_y.abs() {
                    if let Some(shelf) = (0..self.shelves.len())
                        .find(|&i| {
                            let t = self.shelf_top_y(i) - self.scroll_y;
                            *y >= t && *y < t + self.shelves[i].total_row_height()
                        })
                        .and_then(|i| self.shelves.get_mut(i))
                    {
                        let max_sx = (shelf.total_content_width() - LOGICAL_WIDTH).max(0.0);
                        shelf.target_scroll_x =
                            (shelf.target_scroll_x + delta_x * 120.0).clamp(0.0, max_sx);
                    }
                } else if delta_y.abs() > 0.01 && !self.shelves.is_empty() {
                    let max_sy = (self.total_content_height() - LOGICAL_HEIGHT).max(0.0);
                    self.target_scroll_y =
                        (self.target_scroll_y - delta_y * 140.0).clamp(0.0, max_sy);
                    if self.target_scroll_y > KEYBOARD_Y + KEYBOARD_HEIGHT * 0.6
                        && matches!(
                            self.focus_zone,
                            SearchFocusZone::Header
                                | SearchFocusZone::QueryBar
                                | SearchFocusZone::Keyboard
                        )
                    {
                        self.focus_zone = SearchFocusZone::Results;
                    }
                }
                return SearchInputResult {
                    actions: self.collect_visible_image_requests(),
                    signal: None,
                };
            }
            InputEvent::KeyDown {
                key: KeyCode::Home, ..
            } => {
                return SearchInputResult {
                    actions: Vec::new(),
                    signal: Some(SearchNavSignal::JumpToHome {
                        favorites_tab: false,
                    }),
                };
            }
            _ => {}
        }

        match self.focus_zone {
            SearchFocusZone::Header => {
                if matches!(
                    event,
                    InputEvent::KeyDown {
                        key: KeyCode::Backspace | KeyCode::Delete,
                        ..
                    }
                ) {
                    self.focus_zone = SearchFocusZone::Keyboard;
                    self.target_scroll_y = 0.0;
                    let out = self.keyboard.handle_input(event);
                    return self.handle_keyboard_outcome(out);
                }
                let out = self.header.handle_input(event, header_y);
                self.handle_header_outcome(out)
            }
            SearchFocusZone::Keyboard => {
                let out = self.keyboard.handle_input(event);
                self.handle_keyboard_outcome(out)
            }
            SearchFocusZone::QueryBar => self.handle_query_bar_input(event),
            SearchFocusZone::Suggestions => self.handle_suggestions_input(event),
            SearchFocusZone::Results => self.handle_results_input(event),
        }
    }

    fn update_pointer_hover(&mut self, x: f32, y: f32, header_y: f32, event: &InputEvent) {
        if self.header.hit_test(x, y, header_y).is_some() {
            self.focus_zone = SearchFocusZone::Header;
            let _ = self.header.handle_input(event, header_y);
        } else if !self.keyboard.text().is_empty()
            && Self::clear_button_rect_at(self.scroll_y).contains(x, y)
        {
            self.focus_zone = SearchFocusZone::QueryBar;
            self.query_bar_clear_focused = true;
        } else if Self::query_bar_rect_at(self.scroll_y).contains(x, y) {
            self.focus_zone = SearchFocusZone::QueryBar;
            self.query_bar_clear_focused = false;
        } else if self.keyboard.hit_test_key(x, y).is_some() {
            self.focus_zone = SearchFocusZone::Keyboard;
            let _ = self.keyboard.handle_input(event);
        } else if let Some(idx) = self.hit_test_suggestion(x, y) {
            self.focus_zone = SearchFocusZone::Suggestions;
            self.focused_suggestion = idx;
        } else if let Some((s_idx, c_idx)) = self.hit_test_card(x, y) {
            self.focus_zone = SearchFocusZone::Results;
            self.focused_shelf = s_idx;
            if self.shelves[s_idx].focused_col != c_idx {
                self.shelves[s_idx].focused_col = c_idx;
                self.queue_backdrop_for_focused_card();
            }
        }
    }

    fn activate_pointer_click(
        &mut self,
        x: f32,
        y: f32,
        header_y: f32,
        event: &InputEvent,
    ) -> SearchInputResult {
        let h_out = self.header.handle_input(event, header_y);
        if h_out != HeaderEvent::Ignored {
            self.focus_zone = SearchFocusZone::Header;
            return self.handle_header_outcome(h_out);
        }
        if !self.keyboard.text().is_empty()
            && Self::clear_button_rect_at(self.scroll_y).contains(x, y)
        {
            self.keyboard.clear();
            self.on_query_edited();
            self.focus_zone = SearchFocusZone::Keyboard;
            return SearchInputResult::default();
        }
        if Self::query_bar_rect_at(self.scroll_y).contains(x, y) {
            self.focus_zone = SearchFocusZone::QueryBar;
            self.query_bar_clear_focused = false;
            return SearchInputResult {
                actions: vec![AppAction::RequestPlatformTextInput {
                    initial_text: self.keyboard.text().to_string(),
                    hint: SEARCH_HINT.to_string(),
                    secret: false,
                }],
                signal: None,
            };
        }
        if self.keyboard.bounds().contains(x, y) {
            self.focus_zone = SearchFocusZone::Keyboard;
            let k_out = self.keyboard.handle_input(event);
            return self.handle_keyboard_outcome(k_out);
        }
        if let Some((idx, chosen)) = self
            .hit_test_suggestion(x, y)
            .and_then(|i| self.suggestions.get(i).cloned().map(|s| (i, s)))
        {
            self.focused_suggestion = idx;
            self.keyboard.set_text(&chosen);
            self.focus_zone = SearchFocusZone::Keyboard;
            return SearchInputResult {
                actions: self.flush_search_now().into_iter().collect(),
                signal: None,
            };
        }
        if let Some((s_idx, c_idx)) = self.hit_test_card(x, y) {
            self.focus_zone = SearchFocusZone::Results;
            self.focused_shelf = s_idx;
            self.shelves[s_idx].focused_col = c_idx;
            return SearchInputResult {
                actions: self.activate_focused_result(false),
                signal: None,
            };
        }
        SearchInputResult::default()
    }

    fn handle_query_bar_input(&mut self, event: &InputEvent) -> SearchInputResult {
        let mut res = SearchInputResult::default();
        if let InputEvent::KeyDown { key, .. } = event {
            if key.digit_value().is_some() || matches!(key, KeyCode::Backspace | KeyCode::Delete) {
                let out = self.keyboard.handle_input(event);
                return self.handle_keyboard_outcome(out);
            }
            match key {
                KeyCode::Back => res.signal = Some(SearchNavSignal::NavigateBack),
                KeyCode::Up => {
                    self.focus_zone = SearchFocusZone::Header;
                    self.target_scroll_y = 0.0;
                }
                KeyCode::Down => {
                    let target_x = if self.query_bar_clear_focused {
                        Self::clear_button_rect_at(self.scroll_y).center().0
                    } else {
                        LOGICAL_WIDTH * 0.5
                    };
                    self.query_bar_clear_focused = false;
                    self.focus_zone = SearchFocusZone::Keyboard;
                    self.target_scroll_y = 0.0;
                    self.focus_keyboard_row_near_x(0, target_x);
                }
                KeyCode::Right if !self.keyboard.text().is_empty() => {
                    self.query_bar_clear_focused = true;
                }
                KeyCode::Left => self.query_bar_clear_focused = false,
                KeyCode::Ok => {
                    if self.query_bar_clear_focused && !self.keyboard.text().is_empty() {
                        self.keyboard.clear();
                        self.on_query_edited();
                    } else {
                        res.actions.push(AppAction::RequestPlatformTextInput {
                            initial_text: self.keyboard.text().to_string(),
                            hint: SEARCH_HINT.to_string(),
                            secret: false,
                        });
                    }
                    self.focus_zone = SearchFocusZone::Keyboard;
                }
                _ => {}
            }
        }
        res
    }

    fn handle_suggestions_input(&mut self, event: &InputEvent) -> SearchInputResult {
        let mut res = SearchInputResult::default();
        if let InputEvent::KeyDown { key, .. } = event {
            if matches!(key, KeyCode::Backspace | KeyCode::Delete) || key.digit_value().is_some() {
                self.focus_zone = SearchFocusZone::Keyboard;
                self.target_scroll_y = 0.0;
                let out = self.keyboard.handle_input(event);
                return self.handle_keyboard_outcome(out);
            }
            match key {
                KeyCode::Back => res.signal = Some(SearchNavSignal::NavigateBack),
                KeyCode::Up if self.focused_suggestion > 0 => self.focused_suggestion -= 1,
                KeyCode::Up => {
                    self.focus_zone = SearchFocusZone::Keyboard;
                    self.target_scroll_y = 0.0;
                    self.focus_keyboard_row_near_x(4, LOGICAL_WIDTH * 0.5);
                }
                KeyCode::Down if self.focused_suggestion + 1 < self.suggestions.len() => {
                    self.focused_suggestion += 1;
                }
                KeyCode::Ok => {
                    if let Some(chosen) = self.suggestions.get(self.focused_suggestion).cloned() {
                        self.keyboard.set_text(&chosen);
                        self.focus_zone = SearchFocusZone::Keyboard;
                        res.actions.extend(self.flush_search_now());
                    }
                }
                _ => {}
            }
        }
        res
    }

    fn handle_results_input(&mut self, event: &InputEvent) -> SearchInputResult {
        let mut res = SearchInputResult::default();
        if let InputEvent::KeyDown { key, .. } = event {
            if matches!(key, KeyCode::Backspace | KeyCode::Delete) {
                self.focus_zone = SearchFocusZone::Keyboard;
                self.target_scroll_y = 0.0;
                let out = self.keyboard.handle_input(event);
                return self.handle_keyboard_outcome(out);
            }
            match key {
                KeyCode::Back | KeyCode::Search | KeyCode::PageUp => {
                    self.focus_zone = SearchFocusZone::Keyboard;
                    self.target_scroll_y = 0.0;
                }
                KeyCode::Left => {
                    if let Some(shelf) = self
                        .shelves
                        .get_mut(self.focused_shelf)
                        .filter(|s| s.focused_col > 0)
                    {
                        shelf.focused_col -= 1;
                        shelf.sync_horizontal_safe_zone();
                        self.queue_backdrop_for_focused_card();
                        res.actions.extend(self.collect_visible_image_requests());
                    }
                }
                KeyCode::Right => {
                    if let Some(shelf) = self
                        .shelves
                        .get_mut(self.focused_shelf)
                        .filter(|s| s.focused_col + 1 < s.items.len())
                    {
                        shelf.focused_col += 1;
                        shelf.sync_horizontal_safe_zone();
                        self.queue_backdrop_for_focused_card();
                        res.actions.extend(self.collect_visible_image_requests());
                    }
                }
                KeyCode::Up => {
                    self.move_shelf_vertical(-1);
                    res.actions.extend(self.collect_visible_image_requests());
                }
                KeyCode::Down => {
                    self.move_shelf_vertical(1);
                    res.actions.extend(self.collect_visible_image_requests());
                }
                KeyCode::PageDown if !self.shelves.is_empty() => {
                    self.focused_shelf = self.shelves.len() - 1;
                    self.sync_vertical_scroll();
                    self.queue_backdrop_for_focused_card();
                    res.actions.extend(self.collect_visible_image_requests());
                }
                KeyCode::Ok => res.actions = self.activate_focused_result(false),
                KeyCode::Play | KeyCode::PlayPause => {
                    res.actions = self.activate_focused_result(true);
                }
                _ => {}
            }
        }
        res
    }

    fn primary_label_for_item(category: SearchShelfCategory, item: &MediaItem) -> &str {
        if category == SearchShelfCategory::Episodes {
            if let Some(series) = non_empty_tag(item.series_name.as_deref()) {
                return series;
            }
        }
        &item.name
    }

    fn secondary_label_for_item(category: SearchShelfCategory, item: &MediaItem) -> Option<String> {
        match category {
            SearchShelfCategory::Episodes => {
                let ep_code = item.episode_code();
                let ep_title = item.name.trim();
                let has_series = non_empty_tag(item.series_name.as_deref()).is_some();
                match (ep_code, ep_title) {
                    (Some(code), name) if !name.is_empty() => Some(format!("{code} - {name}")),
                    (Some(code), _) => Some(code),
                    (None, name) if has_series && !name.is_empty() => Some(name.to_string()),
                    _ => item.production_year.map(|y| y.to_string()),
                }
            }
            SearchShelfCategory::Series => item.year_range_label(),
            SearchShelfCategory::People => item
                .original_title
                .as_deref()
                .map(str::trim)
                .filter(|t| !t.is_empty() && *t != item.name.trim())
                .map(str::to_string),
            SearchShelfCategory::Movies => item
                .production_year
                .map(|y| y.to_string())
                .or_else(|| item.formatted_runtime()),
            SearchShelfCategory::Collections => item
                .production_year
                .map(|y| y.to_string())
                .or_else(|| {
                    item.child_count
                        .or(item.recursive_item_count)
                        .filter(|&n| n > 0)
                        .map(|n| {
                            if n == 1 {
                                "1 item".to_string()
                            } else {
                                format!("{n} items")
                            }
                        })
                })
                .or_else(|| item.formatted_runtime()),
        }
    }

    fn visible_query_window<'a>(
        canvas: &dyn ScreenCanvas,
        query: &'a str,
        cursor_chars: usize,
        max_w: f32,
    ) -> (&'a str, f32) {
        if query.is_empty() {
            return ("", 0.0);
        }
        let full_w = canvas.measure_text(query, 22.0, FontWeight::Medium);
        let char_offsets: Vec<usize> = query
            .char_indices()
            .map(|(b, _)| b)
            .chain(std::iter::once(query.len()))
            .collect();
        let total_chars = char_offsets.len().saturating_sub(1);
        let cursor = cursor_chars.min(total_chars);

        if full_w <= max_w {
            let prefix = &query[..char_offsets[cursor]];
            let dx = canvas
                .measure_text(prefix, 22.0, FontWeight::Medium)
                .min(max_w);
            return (query, dx);
        }

        let mut start_c = cursor;
        while start_c > 0 {
            let candidate = &query[char_offsets[start_c - 1]..char_offsets[cursor]];
            if canvas.measure_text(candidate, 22.0, FontWeight::Medium) > max_w {
                break;
            }
            start_c -= 1;
        }
        let mut end_c = cursor;
        while end_c < total_chars {
            let candidate = &query[char_offsets[start_c]..char_offsets[end_c + 1]];
            if canvas.measure_text(candidate, 22.0, FontWeight::Medium) > max_w {
                break;
            }
            end_c += 1;
        }

        let slice = &query[char_offsets[start_c]..char_offsets[end_c]];
        let caret_prefix = &query[char_offsets[start_c]..char_offsets[cursor]];
        let caret_dx = canvas
            .measure_text(caret_prefix, 22.0, FontWeight::Medium)
            .min(max_w);
        (slice, caret_dx)
    }

    fn render_query_bar(&self, canvas: &mut dyn ScreenCanvas) {
        let bar = Self::query_bar_rect_at(self.scroll_y);
        if bar.bottom() < -20.0 || bar.y > LOGICAL_HEIGHT + 20.0 {
            return;
        }
        let bar_eased = ease_out_cubic(self.query_bar_focus_anim);
        let kb_active = self.focus_zone == SearchFocusZone::Keyboard;
        let border_col = if bar_eased > 0.02 {
            TvColors::DIVIDER.lerp(TvColors::ACCENT, bar_eased)
        } else if kb_active {
            TvColors::ACCENT.with_alpha(0.65)
        } else {
            TvColors::DIVIDER
        };
        canvas.draw_quad(
            bar,
            QuadStyle::solid(TvColors::BG_SURFACE, 8.0)
                .with_border(if bar_eased > 0.02 { 2.6 } else { 1.6 }, border_col)
                .with_shadow(
                    10.0 * bar_eased,
                    TvColors::ACCENT.with_alpha(0.28 * bar_eased),
                ),
        );

        let icon_col = if kb_active || bar_eased > 0.2 {
            TvColors::ACCENT
        } else {
            TvColors::TEXT_SECONDARY
        };
        let (icx, icy) = (bar.x + 30.0, bar.center().1);
        canvas.draw_quad(
            UiRect::new(icx - 9.5, icy - 9.5, 15.0, 15.0),
            QuadStyle::solid(UiColor::TRANSPARENT, 7.5).with_border(2.6, icon_col),
        );
        for step in 0..4 {
            let off = 3.5 + step as f32 * 2.0;
            canvas.draw_quad(
                UiRect::new(icx + off - 1.5, icy + off - 1.5, 3.2, 3.2),
                QuadStyle::solid(icon_col, 1.5),
            );
        }

        let query_str = self.keyboard.text();
        let text_x = bar.x + 60.0;
        let max_text_w =
            (bar.w - 60.0 - if query_str.is_empty() { 180.0 } else { 290.0 }).max(160.0);
        let (visible_query, caret_dx) = Self::visible_query_window(
            canvas,
            query_str,
            self.keyboard.cursor_char_index(),
            max_text_w,
        );

        if (kb_active
            || (self.focus_zone == SearchFocusZone::QueryBar && !self.query_bar_clear_focused))
            && self.caret_blink_sec < 0.58
        {
            canvas.draw_quad(
                UiRect::new(text_x + caret_dx + 1.5, bar.y + 15.0, 2.5, 34.0),
                QuadStyle::solid(TvColors::ACCENT, 1.2),
            );
        }

        let clear_btn_spec = if !query_str.is_empty() {
            let clear_rect = Self::clear_button_rect_at(self.scroll_y);
            let clear_eased = ease_out_cubic(self.clear_btn_focus_anim);
            let draw_rect = clear_rect.scaled_from_center(1.0 + 0.03 * clear_eased);
            let fill = TvColors::BG_RAISED_BUTTON.lerp(TvColors::ACCENT, clear_eased);
            canvas.draw_quad(
                draw_rect,
                QuadStyle::solid(fill, 6.0)
                    .with_shadow(6.0 * clear_eased, TvColors::ACCENT.with_alpha(0.25)),
            );
            Some((clear_rect, draw_rect, clear_eased))
        } else {
            None
        };

        if query_str.is_empty() {
            canvas.draw_text(
                (text_x, bar.y + 18.0),
                SEARCH_HINT,
                TextStyle::new(20.0, TvColors::TEXT_MUTED, FontWeight::Regular)
                    .with_max_width(max_text_w),
            );
        } else {
            canvas.draw_text(
                (text_x, bar.y + 18.0),
                visible_query,
                TextStyle::new(22.0, TvColors::TEXT_PRIMARY, FontWeight::Medium),
            );
        }

        let status_right_x = if let Some((clear_rect, draw_rect, clear_eased)) = clear_btn_spec {
            let fg = TvColors::TEXT_PRIMARY.lerp(TvColors::ACCENT_CONTRAST, clear_eased);
            let (cx, cy) = draw_rect.center();
            canvas.draw_text(
                (cx, cy - 11.5),
                "Clear",
                TextStyle::new(
                    18.0,
                    fg,
                    if clear_eased > 0.4 {
                        FontWeight::Bold
                    } else {
                        FontWeight::Medium
                    },
                )
                .with_align(TextAlign::Center)
                .with_max_width((draw_rect.w - 24.0).max(24.0)),
            );
            clear_rect.x - 18.0
        } else {
            bar.right() - 24.0
        };

        let total_hits: usize = self.shelves.iter().map(|s| s.items.len()).sum();
        if self.is_searching() {
            canvas.draw_text(
                (status_right_x, bar.y + 20.0),
                "Searching...",
                TextStyle::new(17.0, TvColors::ACCENT, FontWeight::Medium)
                    .with_align(TextAlign::Right),
            );
        } else if !query_str.trim().is_empty() && total_hits > 0 {
            let summary = if total_hits == 1 {
                "1 result".to_string()
            } else {
                format!("{total_hits} results")
            };
            canvas.draw_text(
                (status_right_x, bar.y + 20.0),
                &summary,
                TextStyle::new(17.0, TvColors::TEXT_SECONDARY, FontWeight::Regular)
                    .with_align(TextAlign::Right),
            );
        }
    }

    fn render_empty_or_suggestions(&self, canvas: &mut dyn ScreenCanvas) {
        let top_y = RESULTS_TOP_Y - self.scroll_y;
        if top_y > LOGICAL_HEIGHT {
            return;
        }
        let trimmed = self.keyboard.text().trim();
        if trimmed.is_empty() {
            if self.suggestions.is_empty() {
                canvas.draw_text(
                    (LOGICAL_WIDTH * 0.5, top_y + 44.0),
                    "Enter a title, actor, or director above to search your Jellyfin library.",
                    TextStyle::new(20.0, TvColors::TEXT_MUTED, FontWeight::Regular)
                        .with_align(TextAlign::Center),
                );
                return;
            }
            for idx in 0..self.suggestions.len() {
                let pill = self.suggestion_pill_rect(idx);
                if pill.y > LOGICAL_HEIGHT {
                    break;
                }
                let eased = ease_out_cubic(
                    self.suggestion_focus_progress
                        .get(idx)
                        .copied()
                        .unwrap_or(0.0),
                );
                if eased > 0.01 {
                    canvas.draw_quad(
                        pill.scaled_from_center(1.0 + 0.04 * eased),
                        QuadStyle::solid(TvColors::ACCENT.with_alpha(eased), 20.0)
                            .with_shadow(8.0 * eased, TvColors::ACCENT.with_alpha(0.30 * eased)),
                    );
                }
            }
            canvas.draw_text(
                (LOGICAL_WIDTH * 0.5, top_y + 6.0),
                "Search Suggestions",
                TextStyle::new(25.0, TvColors::TEXT_PRIMARY, FontWeight::Bold)
                    .with_align(TextAlign::Center),
            );
            for (idx, suggestion) in self.suggestions.iter().enumerate() {
                let pill = self.suggestion_pill_rect(idx);
                if pill.y > LOGICAL_HEIGHT {
                    break;
                }
                let eased = ease_out_cubic(
                    self.suggestion_focus_progress
                        .get(idx)
                        .copied()
                        .unwrap_or(0.0),
                );
                let (cx, cy) = pill.center();
                canvas.draw_text(
                    (cx, cy - 12.0),
                    suggestion,
                    TextStyle::new(
                        20.0,
                        TvColors::ACCENT.lerp(TvColors::ACCENT_CONTRAST, eased),
                        if eased > 0.4 {
                            FontWeight::Bold
                        } else {
                            FontWeight::Medium
                        },
                    )
                    .with_align(TextAlign::Center)
                    .with_max_width(pill.w - 28.0),
                );
            }
        } else {
            let msg = if self.is_searching() {
                "Searching...".to_string()
            } else {
                format!("No results found for \"{trimmed}\"")
            };
            canvas.draw_text(
                (LOGICAL_WIDTH * 0.5, top_y + 48.0),
                &msg,
                TextStyle::new(22.0, TvColors::TEXT_SECONDARY, FontWeight::Regular)
                    .with_align(TextAlign::Center)
                    .with_max_width(1200.0),
            );
        }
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
                    any_drawn |= canvas.draw_image(
                        full_screen,
                        curr,
                        0.0,
                        ease_out_cubic(self.backdrop_fade) * scrim_keep,
                    );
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

        self.render_query_bar(canvas);
        let kb_rect = Self::keyboard_rect_at(self.scroll_y);
        if kb_rect.bottom() > -20.0 && kb_rect.y < LOGICAL_HEIGHT + 20.0 {
            self.keyboard
                .render(canvas, self.focus_zone == SearchFocusZone::Keyboard);
        }

        if self.shelves.is_empty() {
            self.render_empty_or_suggestions(canvas);
        } else {
            let mut shelf_headings: Vec<(f32, &'static str)> =
                Vec::with_capacity(self.shelves.len());
            let mut visible_cards: Vec<(usize, usize, UiRect, f32)> = Vec::with_capacity(24);

            for (s_idx, shelf) in self.shelves.iter().enumerate() {
                let row_top = self.shelf_top_y(s_idx) - self.scroll_y;
                if row_top + shelf.total_row_height() < -40.0 || row_top > LOGICAL_HEIGHT + 40.0 {
                    continue;
                }
                shelf_headings.push((row_top, shelf.category.title()));
                let (card_w, card_h) = shelf.card_dimensions();
                let cards_y = row_top + 42.0 + SEARCH_SCALE_PAD_Y;

                let mut deferred_focused: Option<(usize, UiRect, f32)> = None;
                for c_idx in 0..shelf.items.len() {
                    let card_x = shelf.card_x(c_idx) - shelf.scroll_x;
                    if card_x + card_w < -60.0 || card_x > LOGICAL_WIDTH + 60.0 {
                        continue;
                    }
                    let rect = UiRect::new(card_x, cards_y, card_w, card_h);
                    let f_prog = shelf.card_focus_progress.get(c_idx).copied().unwrap_or(0.0);
                    if f_prog > 0.01
                        && self.focus_zone == SearchFocusZone::Results
                        && s_idx == self.focused_shelf
                        && c_idx == shelf.focused_col
                    {
                        deferred_focused = Some((c_idx, rect, f_prog));
                        continue;
                    }
                    visible_cards.push((s_idx, c_idx, rect, f_prog));
                }
                if let Some((f_col, rect, f_prog)) = deferred_focused {
                    visible_cards.push((s_idx, f_col, rect, f_prog));
                }
            }

            let artworks: Vec<Option<String>> = visible_cards
                .iter()
                .map(|&(s_idx, c_idx, _, _)| {
                    let shelf = &self.shelves[s_idx];
                    Self::item_card_artwork(&shelf.items[c_idx], shelf.category)
                        .map(|(k, _, _, _, _)| k)
                })
                .collect();
            let secondaries: Vec<Option<String>> = visible_cards
                .iter()
                .map(|&(s_idx, c_idx, _, _)| {
                    let shelf = &self.shelves[s_idx];
                    Self::secondary_label_for_item(shelf.category, &shelf.items[c_idx])
                })
                .collect();

            // Pass 1A: SDF card backing surfaces across all visible shelves.
            for (pos, &(s_idx, c_idx, rect, f_prog)) in visible_cards.iter().enumerate() {
                let shelf = &self.shelves[s_idx];
                let item = &shelf.items[c_idx];
                let spec = MediaCardSpec {
                    image_rect: rect,
                    aspect: shelf.category.aspect(),
                    image_cache_key: artworks[pos].as_deref(),
                    fallback_seed: &item.id,
                    primary_text: Self::primary_label_for_item(shelf.category, item),
                    secondary_text: secondaries[pos].as_deref(),
                    progress_ratio: item.progress_ratio(),
                    played: item.user_data.played && shelf.category != SearchShelfCategory::People,
                    unplayed_count: (shelf.category == SearchShelfCategory::Series)
                        .then_some(item.user_data.unplayed_item_count)
                        .flatten(),
                    focus_progress: f_prog,
                    overlay_center_label: false,
                };
                paint_media_card_pass(canvas, &spec, CardPass::FallbackSurface);
            }

            // Pass 1B: Resident poster and thumb quads across all visible shelves.
            for (pos, &(s_idx, c_idx, rect, f_prog)) in visible_cards.iter().enumerate() {
                if artworks[pos].is_none() {
                    continue;
                }
                let shelf = &self.shelves[s_idx];
                let item = &shelf.items[c_idx];
                let spec = MediaCardSpec {
                    image_rect: rect,
                    aspect: shelf.category.aspect(),
                    image_cache_key: artworks[pos].as_deref(),
                    fallback_seed: &item.id,
                    primary_text: Self::primary_label_for_item(shelf.category, item),
                    secondary_text: secondaries[pos].as_deref(),
                    progress_ratio: 0.0,
                    played: false,
                    unplayed_count: None,
                    focus_progress: f_prog,
                    overlay_center_label: false,
                };
                paint_media_card_pass(canvas, &spec, CardPass::Poster);
            }

            // Pass 2: All SDF overlays, People placeholder circles, and focus rings.
            for (pos, &(s_idx, c_idx, rect, f_prog)) in visible_cards.iter().enumerate() {
                let shelf = &self.shelves[s_idx];
                let item = &shelf.items[c_idx];
                let resident = artworks[pos]
                    .as_deref()
                    .is_some_and(|k| !k.is_empty() && canvas.is_image_resident(k));
                if shelf.category == SearchShelfCategory::People && !resident {
                    let scaled = rect.scaled_from_center(1.0 + 0.07 * ease_out_cubic(f_prog));
                    let (cx, cy) = scaled.center();
                    let avatar_rect = UiRect::new(cx - 42.0, cy - 118.0, 84.0, 84.0);
                    canvas.draw_quad(
                        avatar_rect,
                        QuadStyle::solid(TvColors::BG_CANVAS.with_alpha(0.45), 42.0)
                            .with_border(2.0, TvColors::TEXT_PRIMARY.with_alpha(0.35)),
                    );
                }
                let spec = MediaCardSpec {
                    image_rect: rect,
                    aspect: shelf.category.aspect(),
                    image_cache_key: artworks[pos].as_deref(),
                    fallback_seed: &item.id,
                    primary_text: Self::primary_label_for_item(shelf.category, item),
                    secondary_text: secondaries[pos].as_deref(),
                    progress_ratio: item.progress_ratio(),
                    played: item.user_data.played && shelf.category != SearchShelfCategory::People,
                    unplayed_count: (shelf.category == SearchShelfCategory::Series)
                        .then_some(item.user_data.unplayed_item_count)
                        .flatten(),
                    focus_progress: f_prog,
                    overlay_center_label: false,
                };
                paint_media_card_layer(canvas, &spec, MediaCardLayer::ChromeAndBadges);
            }

            // Pass 3: Single glyph-atlas batch for shelf headings, badges, initials, and labels.
            for &(row_top, heading) in &shelf_headings {
                canvas.draw_text(
                    (HEADER_SIDE_PADDING, row_top + 6.0),
                    heading,
                    TextStyle::new(26.0, TvColors::TEXT_PRIMARY, FontWeight::Bold),
                );
            }
            for (pos, &(s_idx, c_idx, rect, f_prog)) in visible_cards.iter().enumerate() {
                let shelf = &self.shelves[s_idx];
                let item = &shelf.items[c_idx];
                let resident = artworks[pos]
                    .as_deref()
                    .is_some_and(|k| !k.is_empty() && canvas.is_image_resident(k));
                let spec = MediaCardSpec {
                    image_rect: rect,
                    aspect: shelf.category.aspect(),
                    image_cache_key: artworks[pos].as_deref(),
                    fallback_seed: &item.id,
                    primary_text: Self::primary_label_for_item(shelf.category, item),
                    secondary_text: secondaries[pos].as_deref(),
                    progress_ratio: item.progress_ratio(),
                    played: item.user_data.played && shelf.category != SearchShelfCategory::People,
                    unplayed_count: (shelf.category == SearchShelfCategory::Series)
                        .then_some(item.user_data.unplayed_item_count)
                        .flatten(),
                    focus_progress: f_prog,
                    overlay_center_label: false,
                };
                paint_media_card_layer(canvas, &spec, MediaCardLayer::Labels);
                if shelf.category == SearchShelfCategory::People && !resident {
                    let scaled = rect.scaled_from_center(1.0 + 0.07 * ease_out_cubic(f_prog));
                    let (cx, cy) = scaled.center();
                    let avatar_cy = cy - 118.0 + 42.0;
                    let initials: String = item
                        .name
                        .split_whitespace()
                        .filter_map(|p| p.chars().next())
                        .take(2)
                        .flat_map(char::to_uppercase)
                        .collect();
                    let badge_txt = if initials.is_empty() { "?" } else { &initials };
                    canvas.draw_text(
                        (cx, avatar_cy - 15.0),
                        badge_txt,
                        TextStyle::new(26.0, TvColors::TEXT_PRIMARY, FontWeight::Bold)
                            .with_align(TextAlign::Center),
                    );
                }
            }
        }

        self.header.render(
            canvas,
            -self.scroll_y,
            self.focus_zone == SearchFocusZone::Header,
        );
    }
}

#[cfg(test)]
mod tests {
    use beroe_models::{UserItemData, TICKS_PER_SECOND};

    use super::super::keyboard::{DrawCommandList, KeyCapAction};
    use super::*;

    fn key_down(key: KeyCode) -> InputEvent {
        InputEvent::KeyDown { key, repeat: false }
    }

    fn press_key(screen: &mut SearchScreen, key: KeyCode, n: usize) {
        for _ in 0..n {
            let _ = screen.handle_input(&key_down(key));
        }
    }

    fn sample_search_results() -> SearchResults {
        SearchResults {
            movies: vec![MediaItem {
                id: "mov-1".to_string(),
                name: "Arrival".to_string(),
                kind: MediaItemKind::Movie,
                production_year: Some(2016),
                primary_image_tag: Some("mtag".to_string()),
                backdrop_image_tags: vec!["btag".to_string()],
                ..Default::default()
            }],
            series: vec![MediaItem {
                id: "ser-1".to_string(),
                name: "Severance".to_string(),
                kind: MediaItemKind::Series,
                production_year: Some(2022),
                status: Some("Continuing".to_string()),
                primary_image_tag: Some("stag".to_string()),
                user_data: UserItemData {
                    unplayed_item_count: Some(4),
                    ..Default::default()
                },
                ..Default::default()
            }],
            episodes: vec![MediaItem {
                id: "ep-1".to_string(),
                name: "Good News About Hell".to_string(),
                series_name: Some("Severance".to_string()),
                kind: MediaItemKind::Episode,
                parent_index_number: Some(1),
                index_number: Some(1),
                run_time_ticks: Some(3300 * TICKS_PER_SECOND),
                primary_image_tag: Some("etag".to_string()),
                user_data: UserItemData {
                    playback_position_ticks: 900 * TICKS_PER_SECOND,
                    ..Default::default()
                },
                ..Default::default()
            }],
            people: vec![MediaItem {
                id: "per-1".to_string(),
                name: "Denis Villeneuve".to_string(),
                kind: MediaItemKind::Person,
                ..Default::default()
            }],
            collections: vec![MediaItem {
                id: "box-1".to_string(),
                name: "Sci-Fi Collection".to_string(),
                kind: MediaItemKind::BoxSet,
                child_count: Some(3),
                primary_image_tag: Some("ctag".to_string()),
                ..Default::default()
            }],
        }
    }

    #[test]
    fn search_debounces_input_activates_suggestions_and_transitions_across_shelves() {
        let mut screen = SearchScreen::new();
        screen.set_suggestions(vec!["Arrival".to_string(), "Severance".to_string()]);
        assert_eq!(screen.focus_zone(), SearchFocusZone::Keyboard);

        press_key(&mut screen, KeyCode::Down, 4);
        assert_eq!(screen.focus_zone(), SearchFocusZone::Suggestions);
        press_key(&mut screen, KeyCode::Up, 1);
        assert_eq!(screen.focus_zone(), SearchFocusZone::Keyboard);

        let _ = screen.handle_input(&InputEvent::TextInput {
            text: "Arr".to_string(),
        });
        assert_eq!(screen.query(), "Arr");
        assert!(screen.is_searching());
        assert!(screen.tick(0.15).is_empty());
        assert_eq!(
            screen.tick(0.16),
            vec![AppAction::Search {
                query: "Arr".to_string()
            }]
        );

        let img_reqs = screen.apply_event(&CoreEvent::SearchResultsLoaded {
            query: "Arr".to_string(),
            results: sample_search_results(),
        });
        assert!(!img_reqs.is_empty());
        assert_eq!(
            screen.shelf_categories(),
            vec![
                SearchShelfCategory::Movies,
                SearchShelfCategory::Series,
                SearchShelfCategory::Episodes,
                SearchShelfCategory::People,
                SearchShelfCategory::Collections,
            ]
        );

        press_key(&mut screen, KeyCode::Down, 1);
        assert_eq!(screen.focus_zone(), SearchFocusZone::Results);
        assert_eq!(screen.focused_card_coords(), Some((0, 0)));

        press_key(&mut screen, KeyCode::Down, 2);
        assert_eq!(screen.focused_card_coords(), Some((2, 0)));

        let play_res = screen.handle_input(&key_down(KeyCode::Play));
        assert_eq!(
            play_res.actions,
            vec![AppAction::StartPlayback {
                item_id: "ep-1".to_string(),
                media_source_id: None,
                start_position_ms: Some(900_000),
                audio_stream_index: None,
                subtitle_stream_index: None,
            }]
        );

        let snap = screen.capture_snapshot();
        press_key(&mut screen, KeyCode::Up, 3);
        assert_eq!(screen.focus_zone(), SearchFocusZone::Keyboard);

        screen.restore_snapshot(&snap);
        assert_eq!(screen.focus_zone(), SearchFocusZone::Results);
        assert_eq!(screen.focused_card_coords(), Some((2, 0)));

        let mut canvas = DrawCommandList::new();
        screen.render(&mut canvas);
        assert!(!canvas.commands().is_empty());
    }

    #[test]
    fn search_query_bar_platform_input_clear_and_suggestion_activation() {
        let mut screen = SearchScreen::new();
        screen.set_suggestions(vec!["Blade Runner 2049".to_string()]);

        press_key(&mut screen, KeyCode::Down, 4);
        assert_eq!(screen.focus_zone(), SearchFocusZone::Suggestions);
        let sug_res = screen.handle_input(&key_down(KeyCode::Ok));
        assert_eq!(
            sug_res.actions,
            vec![AppAction::Search {
                query: "Blade Runner 2049".to_string(),
            }]
        );
        assert_eq!(screen.query(), "Blade Runner 2049");

        press_key(&mut screen, KeyCode::Up, 5);
        assert_eq!(screen.focus_zone(), SearchFocusZone::QueryBar);

        let ime_res = screen.handle_input(&key_down(KeyCode::Ok));
        assert!(ime_res
            .actions
            .iter()
            .any(|a| matches!(a, AppAction::RequestPlatformTextInput { secret: false, .. })));

        press_key(&mut screen, KeyCode::Up, 1);
        assert_eq!(screen.focus_zone(), SearchFocusZone::QueryBar);
        press_key(&mut screen, KeyCode::Right, 1);
        press_key(&mut screen, KeyCode::Ok, 1);
        assert!(screen.query().is_empty());
        assert_eq!(screen.shelf_count(), 0);
    }

    #[test]
    fn search_matches_unicode_case_folding_and_auto_focuses_results_after_submit() {
        let mut screen = SearchScreen::new();
        let _ = screen.handle_input(&InputEvent::TextInput {
            text: "Über".to_string(),
        });

        let submit_key = screen
            .keyboard()
            .layout_keys()
            .into_iter()
            .find(|k| matches!(k.action, KeyCapAction::Submit))
            .expect("submit key");
        let (sx, sy) = submit_key.rect.center();
        let sub_res = screen.handle_input(&InputEvent::PointerDown {
            x: sx,
            y: sy,
            button: PointerButton::Primary,
        });
        assert_eq!(
            sub_res.actions,
            vec![AppAction::Search {
                query: "Über".to_string(),
            }]
        );
        assert_eq!(screen.focus_zone(), SearchFocusZone::Keyboard);

        let _ = screen.apply_event(&CoreEvent::SearchResultsLoaded {
            query: "über".to_string(),
            results: sample_search_results(),
        });
        assert!(!screen.is_searching());
        assert_eq!(screen.focus_zone(), SearchFocusZone::Results);
        assert_eq!(screen.focused_card_coords(), Some((0, 0)));

        let b1 = screen.handle_input(&InputEvent::PointerDown {
            x: 10.0,
            y: 10.0,
            button: PointerButton::Back,
        });
        assert_eq!(b1.signal, None);
        assert_eq!(screen.focus_zone(), SearchFocusZone::Keyboard);
        let b2 = screen.handle_input(&InputEvent::PointerDown {
            x: 10.0,
            y: 10.0,
            button: PointerButton::Back,
        });
        assert_eq!(b2.signal, Some(SearchNavSignal::NavigateBack));
    }

    #[test]
    fn search_artwork_selection_shows_labels_and_batches_result_shelves() {
        use super::super::keyboard::DrawCommand;

        assert_eq!(SearchShelfCategory::Series.title(), "Shows");

        let ova = MediaItem {
            id: "ep-ova".to_string(),
            name: "Special OVA".to_string(),
            series_name: Some("Sci-Fi Saga".to_string()),
            kind: MediaItemKind::Episode,
            thumb_image_tag: Some("ep-thumb".to_string()),
            ..Default::default()
        };
        assert_eq!(
            SearchScreen::primary_label_for_item(SearchShelfCategory::Episodes, &ova),
            "Sci-Fi Saga"
        );
        assert_eq!(
            SearchScreen::secondary_label_for_item(SearchShelfCategory::Episodes, &ova).as_deref(),
            Some("Special OVA")
        );
        let ep_art =
            SearchScreen::item_card_artwork(&ova, SearchShelfCategory::Episodes).expect("ep art");
        assert_eq!(ep_art.0, "item:ep-ova:Thumb:ep-thumb:w480");

        let person = MediaItem {
            id: "per-42".to_string(),
            name: "Actor Name".to_string(),
            kind: MediaItemKind::Person,
            primary_image_tag: Some("photo-tag".to_string()),
            series_id: Some("ignored-series".to_string()),
            series_primary_image_tag: Some("ignored-tag".to_string()),
            ..Default::default()
        };
        let per_art =
            SearchScreen::item_card_artwork(&person, SearchShelfCategory::People).expect("photo");
        assert_eq!(per_art.0, "item:per-42:Primary:photo-tag:w360");

        let mut screen = SearchScreen::new();
        let _ = screen.handle_input(&InputEvent::TextInput {
            text: "Arr".to_string(),
        });
        assert!(screen.is_animating());
        let dpad_flush = screen.handle_input(&key_down(KeyCode::Down));
        let _ = screen.handle_input(&key_down(KeyCode::Down));
        let _ = screen.handle_input(&key_down(KeyCode::Down));
        let exit_bottom = screen.handle_input(&key_down(KeyCode::Down));
        assert!(dpad_flush
            .actions
            .iter()
            .chain(exit_bottom.actions.iter())
            .any(|a| matches!(a, AppAction::Search { query } if query == "Arr")));

        let _ = screen.apply_event(&CoreEvent::SearchResultsLoaded {
            query: "Arr".to_string(),
            results: sample_search_results(),
        });
        assert_eq!(screen.focus_zone(), SearchFocusZone::Results);

        for _ in 0..30 {
            let _ = screen.tick(0.05);
        }
        assert!(!screen.is_scrolling());

        let mut recorder = DrawCommandList::new();
        recorder.mark_texture_resident("item:mov-1:Primary:mtag:w360");
        recorder.mark_texture_resident("item:ser-1:Primary:stag:w360");
        recorder.mark_texture_resident("item:ep-1:Primary:etag:w480");
        screen.render(&mut recorder);
        assert!(recorder
            .commands()
            .iter()
            .any(|c| matches!(c, DrawCommand::Text { text, .. } if text == "Shows")));
    }

    #[test]
    fn search_collections_shelf_person_detail_and_boxset_library_routing() {
        use super::super::keyboard::DrawCommand;

        let mut screen = SearchScreen::new();
        assert!(screen.is_text_input_active());

        let _ = screen.handle_input(&InputEvent::TextInput {
            text: "Sci".to_string(),
        });
        let _ = screen.tick(0.35);
        let _ = screen.apply_event(&CoreEvent::SearchResultsLoaded {
            query: "Sci".to_string(),
            results: sample_search_results(),
        });

        press_key(&mut screen, KeyCode::Down, 4);
        assert_eq!(screen.focus_zone(), SearchFocusZone::Results);
        assert_eq!(screen.focused_card_coords(), Some((0, 0)));

        // Shelf 1: Shows -> KeyCode::Play direct-plays Series container.
        press_key(&mut screen, KeyCode::Down, 1);
        assert_eq!(screen.focused_card_coords(), Some((1, 0)));
        let series_play = screen.handle_input(&key_down(KeyCode::Play));
        assert_eq!(
            series_play.actions,
            vec![AppAction::StartPlayback {
                item_id: "ser-1".to_string(),
                media_source_id: None,
                start_position_ms: None,
                audio_stream_index: None,
                subtitle_stream_index: None,
            }]
        );

        // Shelf 3: People -> clicking or pressing Play opens Person DetailScreen.
        press_key(&mut screen, KeyCode::Down, 2);
        assert_eq!(screen.focused_card_coords(), Some((3, 0)));
        let person_ok = screen.handle_input(&key_down(KeyCode::Ok));
        assert_eq!(
            person_ok.actions,
            vec![AppAction::OpenItemDetail {
                item_id: "per-1".to_string(),
            }]
        );
        let person_play = screen.handle_input(&key_down(KeyCode::Play));
        assert_eq!(
            person_play.actions,
            vec![AppAction::OpenItemDetail {
                item_id: "per-1".to_string(),
            }]
        );

        // Shelf 4: Collections -> clicking opens BoxSet LibraryScreen; Play direct-plays container.
        press_key(&mut screen, KeyCode::Down, 1);
        assert_eq!(screen.focused_card_coords(), Some((4, 0)));
        for _ in 0..30 {
            let _ = screen.tick(0.05);
        }
        assert!(!screen.is_scrolling());
        assert!(!screen.is_animating());

        let mut recorder = DrawCommandList::new();
        recorder.mark_texture_resident("item:box-1:Primary:ctag:w360");
        screen.render(&mut recorder);
        assert!(recorder
            .commands()
            .iter()
            .any(|c| matches!(c, DrawCommand::Text { text, .. } if text == "Collections")));
        assert!(recorder
            .commands()
            .iter()
            .any(|c| matches!(c, DrawCommand::Text { text, .. } if text == "Sci-Fi Collection")));

        assert_eq!(
            SearchScreen::secondary_label_for_item(
                SearchShelfCategory::Collections,
                screen.focused_item().expect("focused boxset"),
            )
            .as_deref(),
            Some("3 items")
        );
        let boxset_ok = screen.handle_input(&key_down(KeyCode::Ok));
        assert!(matches!(
            boxset_ok.actions.as_slice(),
            [AppAction::OpenLibrary { view }]
                if view.id == "box-1"
                    && view.name == "Sci-Fi Collection"
                    && matches!(&view.collection_type, CollectionType::Other(s) if s == "boxset")
        ));
        let boxset_play = screen.handle_input(&key_down(KeyCode::Play));
        assert_eq!(
            boxset_play.actions,
            vec![AppAction::StartPlayback {
                item_id: "box-1".to_string(),
                media_source_id: None,
                start_position_ms: None,
                audio_stream_index: None,
                subtitle_stream_index: None,
            }]
        );

        // Backspace from Results edits query and jumps back to Keyboard.
        let _ = screen.handle_input(&key_down(KeyCode::Backspace));
        assert_eq!(screen.focus_zone(), SearchFocusZone::Keyboard);
        assert_eq!(screen.query(), "Sc");
    }
}
