use std::collections::BTreeSet;
use std::ops::Range;

use beroe_backend::{InputEvent, KeyCode, PointerButton};
use beroe_models::{
    AppAction, AuthSession, CardAspect, CollectionType, CoreEvent, ImageType, ItemFilter,
    LibraryQuery, LibraryView, MediaItem, MediaItemKind, PaginatedItems, SortField, SortOrder,
};

use super::header::{HeaderEvent, HeaderTabId, TopHeaderBar, HEADER_HEIGHT, HEADER_SIDE_PADDING};
use super::keyboard::{
    ease_out_cubic, exp_smooth, paint_checkmark_glyph, paint_media_card, paint_tv_button,
    step_focus_progress, FontWeight, MediaCardSpec, QuadStyle, RequestedImageTracker, ScreenCanvas,
    TextAlign, TextStyle, TvColors, UiColor, UiRect, LOGICAL_HEIGHT, LOGICAL_WIDTH,
};

const SPARSE_CHUNK_SIZE: usize = 64;

pub const DEFAULT_LIBRARY_PAGE_SIZE: u32 = 60;

pub const ALPHA_RAIL_SYMBOLS: [&str; 27] = [
    "#", "A", "B", "C", "D", "E", "F", "G", "H", "I", "J", "K", "L", "M", "N", "O", "P", "Q", "R",
    "S", "T", "U", "V", "W", "X", "Y", "Z",
];

const SORT_OPTIONS: [(SortField, &str); 8] = [
    (SortField::SortName, "Name"),
    (SortField::DateCreated, "Date Added"),
    (SortField::PremiereDate, "Release Date"),
    (SortField::CommunityRating, "Community Rating"),
    (SortField::CriticRating, "Critic Rating"),
    (SortField::Runtime, "Runtime"),
    (SortField::PlayCount, "Play Count"),
    (SortField::Random, "Random"),
];

const FILTER_OPTIONS: [(ItemFilter, &str); 4] = [
    (ItemFilter::IsUnplayed, "Unplayed"),
    (ItemFilter::IsPlayed, "Played"),
    (ItemFilter::IsResumable, "Continue Watching (Resumable)"),
    (ItemFilter::IsFavorite, "Favorites"),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LibraryNavSignal {
    NavigateBack,
    JumpToHome { favorites_tab: bool },
    OpenSearch,
    OpenSettings,
    OpenUserMenu,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct LibraryInputResult {
    pub actions: Vec<AppAction>,
    pub signal: Option<LibraryNavSignal>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LibraryFocusSnapshot {
    pub focused_item_index: u32,
    /// Scroll offset quantized as `(scroll_y * 10.0).round()` for `Eq`.
    pub scroll_y_tenths: i32,
    pub query: LibraryQuery,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LibraryFocusZone {
    Header,
    Toolbar(ToolbarButton),
    Grid,
    AlphaRail(usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ToolbarButton {
    PlayAll,
    Shuffle,
    SortBy,
    SortDirection,
    Filter,
}

impl ToolbarButton {
    const ALL: [Self; 5] = [
        Self::PlayAll,
        Self::Shuffle,
        Self::SortBy,
        Self::SortDirection,
        Self::Filter,
    ];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ActiveLibraryModal {
    SortPicker { focused_row: usize },
    FilterPicker { focused_row: usize },
}

type CatalogChunk = Box<[Option<Box<MediaItem>>; SPARSE_CHUNK_SIZE]>;

#[derive(Clone, Debug, Default)]
struct SparseCatalogStore {
    chunks: Vec<Option<CatalogChunk>>,
    total_count: u32,
}

impl SparseCatalogStore {
    fn clear(&mut self) {
        self.chunks.clear();
        self.total_count = 0;
    }

    #[inline]
    fn len(&self) -> u32 {
        self.total_count
    }

    #[inline]
    fn get(&self, index: u32) -> Option<&MediaItem> {
        if index >= self.total_count {
            return None;
        }
        let chunk_idx = (index as usize) / SPARSE_CHUNK_SIZE;
        let slot_idx = (index as usize) % SPARSE_CHUNK_SIZE;
        self.chunks.get(chunk_idx)?.as_ref()?[slot_idx].as_deref()
    }

    #[inline]
    fn get_mut_by_id(&mut self, item_id: &str) -> Option<&mut MediaItem> {
        for chunk in self.chunks.iter_mut().flatten() {
            for item in chunk.iter_mut().flatten() {
                if item.id == item_id {
                    return Some(item.as_mut());
                }
            }
        }
        None
    }

    fn insert_page(&mut self, page: &PaginatedItems<MediaItem>) {
        let inferred_end = page.start_index.saturating_add(page.items.len() as u32);
        self.total_count = page.total_record_count.max(inferred_end);
        let needed_chunks = (self.total_count as usize).div_ceil(SPARSE_CHUNK_SIZE);
        if self.chunks.len() < needed_chunks {
            self.chunks.resize_with(needed_chunks, || None);
        }

        for (offset, item) in page.items.iter().enumerate() {
            let abs_idx = (page.start_index as usize) + offset;
            let chunk_idx = abs_idx / SPARSE_CHUNK_SIZE;
            let slot_idx = abs_idx % SPARSE_CHUNK_SIZE;
            if chunk_idx >= self.chunks.len() {
                self.chunks.resize_with(chunk_idx + 1, || None);
            }
            let chunk = self.chunks[chunk_idx]
                .get_or_insert_with(|| Box::new(std::array::from_fn(|_| None)));
            chunk[slot_idx] = Some(Box::new(item.clone()));
        }
    }

    fn set_all(&mut self, items: Vec<MediaItem>) {
        self.clear();
        self.total_count = items.len() as u32;
        let needed_chunks = items.len().div_ceil(SPARSE_CHUNK_SIZE);
        self.chunks.resize_with(needed_chunks, || None);
        for (abs_idx, item) in items.into_iter().enumerate() {
            let chunk_idx = abs_idx / SPARSE_CHUNK_SIZE;
            let slot_idx = abs_idx % SPARSE_CHUNK_SIZE;
            let chunk = self.chunks[chunk_idx]
                .get_or_insert_with(|| Box::new(std::array::from_fn(|_| None)));
            chunk[slot_idx] = Some(Box::new(item));
        }
    }
}

#[allow(clippy::manual_is_multiple_of)]
pub fn format_count(n: u32) -> String {
    let raw = n.to_string();
    let bytes = raw.as_bytes();
    let mut out = String::with_capacity(raw.len() + raw.len() / 3);
    for (i, &b) in bytes.iter().enumerate() {
        if i > 0 && (bytes.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(char::from(b));
    }
    out
}

#[derive(Clone, Debug)]
pub struct LibraryScreen {
    view: LibraryView,
    aspect: CardAspect,
    header: TopHeaderBar,
    query: LibraryQuery,
    store: SparseCatalogStore,
    in_flight_pages: BTreeSet<u32>,
    is_loading: bool,
    zone: LibraryFocusZone,
    focused_index: u32,
    focused_card_anim: f32,
    control_focus_anim: f32,
    scroll_y: f32,
    target_scroll_y: f32,
    modal: Option<ActiveLibraryModal>,
    requested_images: RequestedImageTracker,
}

impl LibraryScreen {
    pub fn new(view: LibraryView) -> Self {
        let aspect = view.content_card_aspect();
        let include_types = match view.collection_type {
            CollectionType::Movies => vec![MediaItemKind::Movie],
            CollectionType::TvShows => vec![MediaItemKind::Series],
            CollectionType::BoxSets => vec![MediaItemKind::BoxSet],
            CollectionType::Music => vec![MediaItemKind::MusicAlbum],
            CollectionType::Playlists => vec![MediaItemKind::Playlist],
            CollectionType::MusicVideos => vec![MediaItemKind::MusicVideo],
            CollectionType::Photos => vec![MediaItemKind::Photo],
            CollectionType::Trailers => vec![MediaItemKind::Trailer],
            _ => Vec::new(),
        };
        let query = LibraryQuery {
            parent_id: Some(view.id.clone()),
            include_item_types: include_types,
            sort_by: SortField::SortName,
            sort_order: SortOrder::Ascending,
            filters: Vec::new(),
            genres: Vec::new(),
            years: Vec::new(),
            name_starts_with: None,
            search_term: None,
            recursive: true,
            start_index: 0,
            limit: DEFAULT_LIBRARY_PAGE_SIZE,
        };
        let header = TopHeaderBar::new_library(&view.name);

        Self {
            view,
            aspect,
            header,
            query,
            store: SparseCatalogStore::default(),
            in_flight_pages: BTreeSet::new(),
            is_loading: true,
            zone: LibraryFocusZone::Grid,
            focused_index: 0,
            focused_card_anim: 1.0,
            control_focus_anim: 1.0,
            scroll_y: 0.0,
            target_scroll_y: 0.0,
            modal: None,
            requested_images: RequestedImageTracker::with_capacity(512),
        }
    }

    pub fn initial_load_actions(&mut self) -> Vec<AppAction> {
        self.in_flight_pages.clear();
        self.in_flight_pages.insert(0);
        self.is_loading = true;
        let mut q = self.query.clone();
        q.start_index = 0;
        vec![AppAction::QueryLibraryItems { query: q }]
    }

    pub fn view(&self) -> &LibraryView {
        &self.view
    }

    pub fn query(&self) -> &LibraryQuery {
        &self.query
    }

    pub fn set_session(&mut self, session: Option<&AuthSession>) {
        self.header.set_session(session);
    }

    pub fn clear_requested_images(&mut self) {
        self.requested_images.clear();
        self.header.clear_requested_images();
    }

    pub fn sync_resident_images<F: FnMut(&str) -> bool>(&mut self, mut keep: F) {
        self.requested_images.retain(&mut keep);
        self.header.sync_resident_images(keep);
    }

    pub fn set_all_items(&mut self, items: Vec<MediaItem>) {
        self.is_loading = false;
        self.in_flight_pages.clear();
        self.store.set_all(items);
        if self.store.len() == 0 {
            self.focused_index = 0;
            self.zone = LibraryFocusZone::Toolbar(ToolbarButton::SortBy);
        } else {
            self.focused_index = self.focused_index.min(self.store.len() - 1);
            self.zone = LibraryFocusZone::Grid;
        }
        self.sync_scroll_to_focused_item();
    }

    pub fn total_item_count(&self) -> u32 {
        self.store.len()
    }

    pub const fn focused_item_index(&self) -> u32 {
        self.focused_index
    }

    pub fn capture_snapshot(&self) -> LibraryFocusSnapshot {
        LibraryFocusSnapshot {
            focused_item_index: self.focused_index,
            scroll_y_tenths: (self.target_scroll_y * 10.0).round() as i32,
            query: self.query.clone(),
        }
    }

    pub fn restore_snapshot(&mut self, snapshot: &LibraryFocusSnapshot) {
        self.query = snapshot.query.clone();
        self.focused_index = if self.store.len() > 0 {
            snapshot.focused_item_index.min(self.store.len() - 1)
        } else {
            snapshot.focused_item_index
        };
        self.target_scroll_y = ((snapshot.scroll_y_tenths as f32) / 10.0).max(0.0);
        self.scroll_y = self.target_scroll_y;
        self.zone = if self.store.len() > 0 {
            LibraryFocusZone::Grid
        } else {
            LibraryFocusZone::Toolbar(ToolbarButton::SortBy)
        };
    }

    #[inline]
    pub const fn columns(&self) -> usize {
        self.aspect.tv_grid_columns()
    }

    #[inline]
    pub fn total_rows(&self) -> usize {
        (self.store.len() as usize).div_ceil(self.columns())
    }

    #[inline]
    pub const fn grid_origin_y() -> f32 {
        HEADER_HEIGHT + 74.0 + 18.0
    }

    /// Returns `(card_w, card_h, gap_x, row_stride_y)`.
    pub fn grid_metrics(&self) -> (f32, f32, f32, f32) {
        let cols = self.columns() as f32;
        let right_margin = 78.0; // Clearance for the right-edge A-Z rail at 1.07x card scale.
        let usable_w = LOGICAL_WIDTH - HEADER_SIDE_PADDING - right_margin;
        let gap_x = 22.0;
        let card_w = (usable_w - gap_x * (cols - 1.0)) / cols;
        let card_h = card_w / self.aspect.width_over_height();
        let row_stride_y = card_h + 58.0 + 26.0;
        (card_w, card_h, gap_x, row_stride_y)
    }

    pub fn card_image_rect(&self, item_index: u32) -> UiRect {
        let cols = self.columns();
        let row = (item_index as usize) / cols;
        let col = (item_index as usize) % cols;
        let (card_w, card_h, gap_x, row_stride_y) = self.grid_metrics();
        let x = HEADER_SIDE_PADDING + (col as f32) * (card_w + gap_x);
        let y = Self::grid_origin_y() + (row as f32) * row_stride_y - self.scroll_y;
        UiRect::new(x, y, card_w, card_h)
    }

    /// Visible `[start_row..end_row)` range including a 1-row overscan margin on each edge.
    pub fn visible_row_range(&self) -> Range<usize> {
        let total = self.total_rows();
        if total == 0 {
            return 0..0;
        }
        let (_, _, _, row_stride_y) = self.grid_metrics();
        let grid_top = Self::grid_origin_y();
        let local_top = (self.scroll_y - grid_top - row_stride_y).max(0.0);
        let local_bottom = (self.scroll_y + LOGICAL_HEIGHT - grid_top + row_stride_y).max(0.0);

        let first = ((local_top / row_stride_y).floor() as usize).min(total);
        let last_excl = (((local_bottom / row_stride_y).ceil() as usize) + 1).min(total);
        first..last_excl.max(first)
    }

    pub fn visible_card_count(&self) -> usize {
        let range = self.visible_row_range();
        if range.is_empty() {
            return 0;
        }
        let cols = self.columns();
        let start_idx = range.start * cols;
        let end_idx = (range.end * cols).min(self.store.len() as usize);
        end_idx.saturating_sub(start_idx)
    }

    fn total_document_height(&self) -> f32 {
        let (_, _, _, row_stride_y) = self.grid_metrics();
        Self::grid_origin_y() + (self.total_rows() as f32) * row_stride_y + 72.0
    }

    fn sync_scroll_to_focused_item(&mut self) {
        if self.store.len() == 0 {
            self.target_scroll_y = 0.0;
            return;
        }
        let row = (self.focused_index as usize) / self.columns();
        if row == 0 {
            self.target_scroll_y = 0.0;
            return;
        }
        let (_, card_h, _, row_stride_y) = self.grid_metrics();
        let item_top = Self::grid_origin_y() + (row as f32) * row_stride_y;
        let item_bottom = item_top + card_h + 58.0;
        let max_scroll = (self.total_document_height() - LOGICAL_HEIGHT).max(0.0);

        let safe_top = 110.0;
        let safe_bottom = LOGICAL_HEIGHT - 64.0;
        let vis_top = item_top - self.target_scroll_y;
        let vis_bottom = item_bottom - self.target_scroll_y;

        if vis_top < safe_top {
            self.target_scroll_y = (item_top - safe_top).clamp(0.0, max_scroll);
        } else if vis_bottom > safe_bottom {
            self.target_scroll_y = (item_bottom - safe_bottom).clamp(0.0, max_scroll);
        }
    }

    fn clamp_focused_index_to_target_viewport(&mut self) {
        let total = self.store.len();
        let cols = self.columns();
        let total_rows = self.total_rows();
        if total == 0 || cols == 0 || total_rows == 0 {
            return;
        }
        let cur_row = (self.focused_index as usize) / cols;
        let cur_col = (self.focused_index as usize) % cols;
        let (_, card_h, _, row_stride_y) = self.grid_metrics();
        let safe_top = 110.0;
        let safe_bottom = LOGICAL_HEIGHT - 64.0;
        let min_row = if self.target_scroll_y <= 1.0 {
            0
        } else {
            (((self.target_scroll_y + safe_top - Self::grid_origin_y()) / row_stride_y)
                .ceil()
                .max(0.0) as usize)
                .min(total_rows - 1)
        };
        let max_row =
            (((self.target_scroll_y + safe_bottom - Self::grid_origin_y() - (card_h + 58.0))
                / row_stride_y)
                .floor()
                .max(0.0) as usize)
                .max(min_row)
                .min(total_rows - 1);
        let clamped_row = cur_row.clamp(min_row, max_row);
        if clamped_row != cur_row {
            self.focused_index = ((clamped_row * cols + cur_col) as u32).min(total - 1);
        }
    }

    pub fn apply_event(&mut self, event: &CoreEvent) -> Vec<AppAction> {
        match event {
            CoreEvent::LibraryPageLoaded { parent_id, page } => {
                if self.view.id == *parent_id
                    || self.query.parent_id.as_deref() == Some(parent_id.as_str())
                {
                    self.is_loading = false;
                    let page_size = self.query.limit.max(1);
                    self.in_flight_pages.remove(&page.start_index);
                    self.in_flight_pages
                        .remove(&((page.start_index / page_size) * page_size));
                    self.store.insert_page(page);

                    if self.store.len() == 0 {
                        self.focused_index = 0;
                        if self.zone == LibraryFocusZone::Grid {
                            self.zone = LibraryFocusZone::Toolbar(ToolbarButton::Filter);
                        }
                    } else {
                        self.focused_index = self.focused_index.min(self.store.len() - 1);
                    }
                    return self.collect_visible_work();
                }
            }
            CoreEvent::ItemUserDataUpdated {
                item_id,
                played,
                favorite,
            } => {
                if let Some(item) = self.store.get_mut_by_id(item_id) {
                    if let Some(p) = *played {
                        item.user_data.played = p;
                    }
                    if let Some(f) = *favorite {
                        item.user_data.is_favorite = f;
                    }
                }
            }
            CoreEvent::Error { .. } => {
                self.is_loading = false;
                self.in_flight_pages.clear();
            }
            _ => {}
        }
        Vec::new()
    }

    fn reload_query_from_top(&mut self) -> Vec<AppAction> {
        self.store.clear();
        self.in_flight_pages.clear();
        self.focused_index = 0;
        self.scroll_y = 0.0;
        self.target_scroll_y = 0.0;
        self.is_loading = true;

        let mut q = self.query.clone();
        q.start_index = 0;
        self.in_flight_pages.insert(0);
        vec![AppAction::QueryLibraryItems { query: q }]
    }

    fn item_artwork(
        item: &MediaItem,
        aspect: CardAspect,
    ) -> Option<(String, String, ImageType, String, u32)> {
        match aspect {
            CardAspect::Thumb16x9 => {
                let (id, img_type, tag) = item.best_landscape_source()?;
                if tag.is_empty() {
                    return None;
                }
                let key = format!("item:{id}:{}:{tag}:w480", img_type.as_path_segment());
                Some((key, id.to_string(), img_type, tag.to_string(), 480))
            }
            CardAspect::Poster2x3 | CardAspect::Square1x1 => {
                let tag = item
                    .primary_image_tag
                    .as_deref()
                    .filter(|t| !t.is_empty())?;
                let key = format!("item:{}:Primary:{tag}:w360", item.id);
                Some((
                    key,
                    item.id.clone(),
                    ImageType::Primary,
                    tag.to_string(),
                    360,
                ))
            }
        }
    }

    fn collect_visible_work(&mut self) -> Vec<AppAction> {
        let mut actions = self.header.take_pending_image_requests();
        let rows = self.visible_row_range();
        if rows.is_empty() {
            return actions;
        }

        let cols = self.columns();
        let start_idx = (rows.start * cols) as u32;
        let end_idx = ((rows.end * cols) as u32).min(self.store.len());
        let page_size = self.query.limit.max(1);
        let mut new_img_count = 0usize;

        for idx in start_idx..end_idx {
            if let Some(item) = self.store.get(idx) {
                if new_img_count < 8 {
                    if let Some((cache_key, item_id, image_type, tag, max_width)) =
                        Self::item_artwork(item, self.aspect)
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
                            new_img_count += 1;
                        }
                    }
                }
            } else {
                let page_start = (idx / page_size) * page_size;
                if self.in_flight_pages.insert(page_start) {
                    let mut q = self.query.clone();
                    q.start_index = page_start;
                    actions.push(AppAction::QueryLibraryItems { query: q });
                }
            }
        }
        actions
    }

    pub fn tick(&mut self, dt_sec: f32) -> Vec<AppAction> {
        if dt_sec <= 0.0 {
            return Vec::new();
        }
        self.header.tick(
            dt_sec,
            self.zone == LibraryFocusZone::Header && self.modal.is_none(),
        );
        self.scroll_y = exp_smooth(self.scroll_y, self.target_scroll_y, 16.5, dt_sec);
        self.focused_card_anim = step_focus_progress(
            self.focused_card_anim,
            self.zone == LibraryFocusZone::Grid && self.modal.is_none(),
            dt_sec,
        );
        self.control_focus_anim = step_focus_progress(self.control_focus_anim, true, dt_sec);
        self.collect_visible_work()
    }

    fn toolbar_rects(&self) -> [(ToolbarButton, String, UiRect); 5] {
        let y = HEADER_HEIGHT + 14.0 - self.scroll_y;
        let sort_name = SORT_OPTIONS
            .iter()
            .find(|(f, _)| *f == self.query.sort_by)
            .map(|(_, l)| *l)
            .unwrap_or("Name");
        let sort_label = format!("Sort: {sort_name}");
        let order_label = match self.query.sort_order {
            SortOrder::Ascending => "Order: Asc".to_string(),
            SortOrder::Descending => "Order: Desc".to_string(),
        };
        let filter_count =
            self.query.filters.len() + usize::from(self.query.name_starts_with.is_some());
        let filter_label = if filter_count > 0 {
            format!("Filter ({filter_count})")
        } else {
            "Filter".to_string()
        };

        let specs: [(ToolbarButton, String, f32); 5] = [
            (ToolbarButton::PlayAll, "Play All".to_string(), 144.0),
            (ToolbarButton::Shuffle, "Shuffle".to_string(), 140.0),
            (ToolbarButton::SortBy, sort_label, 256.0),
            (ToolbarButton::SortDirection, order_label, 162.0),
            (ToolbarButton::Filter, filter_label, 158.0),
        ];
        let gap = 14.0;
        let total_w: f32 = specs.iter().map(|s| s.2).sum::<f32>() + gap * 4.0;
        let mut x = LOGICAL_WIDTH - 84.0 - total_w;
        std::array::from_fn(|i| {
            let (btn, ref lbl, w) = specs[i];
            let r = UiRect::new(x, y, w, 46.0);
            x += w + gap;
            (btn, lbl.clone(), r)
        })
    }

    fn alpha_rail_rects(&self) -> [UiRect; 27] {
        let rail_x = LOGICAL_WIDTH - 48.0;
        let rail_top = 132.0;
        let rail_bottom = LOGICAL_HEIGHT - 24.0;
        let step_h = (rail_bottom - rail_top) / (ALPHA_RAIL_SYMBOLS.len() as f32);
        std::array::from_fn(|i| UiRect::new(rail_x, rail_top + (i as f32) * step_h, 30.0, step_h))
    }

    pub fn item_index_at_point(&self, x: f32, y: f32) -> Option<u32> {
        let rows = self.visible_row_range();
        if rows.is_empty() {
            return None;
        }
        let cols = self.columns();
        let start = (rows.start * cols) as u32;
        let end = ((rows.end * cols) as u32).min(self.store.len());
        (start..end).find(|&idx| {
            let r = self.card_image_rect(idx);
            UiRect::new(r.x, r.y, r.w, r.h + 56.0).contains(x, y)
        })
    }

    fn handle_modal_input(
        &mut self,
        modal: ActiveLibraryModal,
        event: &InputEvent,
    ) -> Vec<AppAction> {
        let (is_sort, mut focused_row, total_rows) = match modal {
            ActiveLibraryModal::SortPicker { focused_row } => {
                (true, focused_row, SORT_OPTIONS.len())
            }
            ActiveLibraryModal::FilterPicker { focused_row } => {
                (false, focused_row, FILTER_OPTIONS.len() + 2)
            }
        };
        let rebuild = |row: usize| {
            if is_sort {
                ActiveLibraryModal::SortPicker { focused_row: row }
            } else {
                ActiveLibraryModal::FilterPicker { focused_row: row }
            }
        };
        let row_rects = Self::modal_row_rects(total_rows);

        match event {
            InputEvent::KeyDown { key, .. } => match key {
                KeyCode::Back => {
                    self.modal = None;
                    Vec::new()
                }
                KeyCode::Up => {
                    self.modal = Some(rebuild(focused_row.saturating_sub(1)));
                    Vec::new()
                }
                KeyCode::Down => {
                    self.modal = Some(rebuild((focused_row + 1).min(total_rows - 1)));
                    Vec::new()
                }
                KeyCode::Ok => self.activate_modal_row(is_sort, focused_row),
                _ => {
                    self.modal = Some(rebuild(focused_row));
                    Vec::new()
                }
            },
            InputEvent::PointerMove { x, y, .. } => {
                if let Some(i) = row_rects.iter().position(|r| r.contains(*x, *y)) {
                    focused_row = i;
                }
                self.modal = Some(rebuild(focused_row));
                Vec::new()
            }
            InputEvent::PointerDown {
                x,
                y,
                button: PointerButton::Primary,
            } => {
                if let Some(i) = row_rects.iter().position(|r| r.contains(*x, *y)) {
                    self.activate_modal_row(is_sort, i)
                } else {
                    self.modal = None;
                    Vec::new()
                }
            }
            _ => {
                self.modal = Some(rebuild(focused_row));
                Vec::new()
            }
        }
    }

    fn activate_modal_row(&mut self, is_sort: bool, row: usize) -> Vec<AppAction> {
        if is_sort {
            let selected = SORT_OPTIONS[row].0;
            self.modal = None;
            return if self.query.sort_by != selected {
                self.query.sort_by = selected;
                self.reload_query_from_top()
            } else {
                Vec::new()
            };
        }

        if row < FILTER_OPTIONS.len() {
            let f = FILTER_OPTIONS[row].0;
            if let Some(pos) = self.query.filters.iter().position(|x| *x == f) {
                self.query.filters.remove(pos);
            } else {
                if f == ItemFilter::IsPlayed {
                    self.query.filters.retain(|x| *x != ItemFilter::IsUnplayed);
                } else if f == ItemFilter::IsUnplayed {
                    self.query.filters.retain(|x| *x != ItemFilter::IsPlayed);
                }
                self.query.filters.push(f);
            }
            self.modal = Some(ActiveLibraryModal::FilterPicker { focused_row: row });
            self.reload_query_from_top()
        } else if row == FILTER_OPTIONS.len() {
            let changed = !self.query.filters.is_empty() || self.query.name_starts_with.is_some();
            self.query.filters.clear();
            self.query.name_starts_with = None;
            self.modal = None;
            if changed {
                self.reload_query_from_top()
            } else {
                Vec::new()
            }
        } else {
            self.modal = None;
            Vec::new()
        }
    }

    fn activate_toolbar_button(&mut self, btn: ToolbarButton) -> Vec<AppAction> {
        match btn {
            ToolbarButton::PlayAll => self
                .store
                .get(0)
                .map(|first| {
                    vec![AppAction::StartPlayback {
                        item_id: first.id.clone(),
                        media_source_id: None,
                        start_position_ms: Some(0),
                        audio_stream_index: None,
                        subtitle_stream_index: None,
                    }]
                })
                .unwrap_or_default(),
            ToolbarButton::Shuffle => {
                self.query.sort_by = SortField::Random;
                self.reload_query_from_top()
            }
            ToolbarButton::SortBy => {
                let current_idx = SORT_OPTIONS
                    .iter()
                    .position(|(f, _)| *f == self.query.sort_by)
                    .unwrap_or(0);
                self.modal = Some(ActiveLibraryModal::SortPicker {
                    focused_row: current_idx,
                });
                Vec::new()
            }
            ToolbarButton::SortDirection => {
                self.query.sort_order = match self.query.sort_order {
                    SortOrder::Ascending => SortOrder::Descending,
                    SortOrder::Descending => SortOrder::Ascending,
                };
                self.reload_query_from_top()
            }
            ToolbarButton::Filter => {
                self.modal = Some(ActiveLibraryModal::FilterPicker { focused_row: 0 });
                Vec::new()
            }
        }
    }

    fn activate_alpha_symbol(&mut self, rail_idx: usize) -> Vec<AppAction> {
        let sym = ALPHA_RAIL_SYMBOLS[rail_idx.min(ALPHA_RAIL_SYMBOLS.len() - 1)];
        if self.query.name_starts_with.as_deref() == Some(sym) {
            self.query.name_starts_with = None;
        } else {
            self.query.name_starts_with = Some(sym.to_string());
        }
        self.reload_query_from_top()
    }

    fn activate_grid_item(&mut self, play_immediately: bool) -> Vec<AppAction> {
        let Some(item) = self.store.get(self.focused_index).cloned() else {
            return Vec::new();
        };
        if play_immediately
            && matches!(
                item.kind,
                MediaItemKind::Movie | MediaItemKind::Episode | MediaItemKind::Video
            )
        {
            vec![AppAction::StartPlayback {
                item_id: item.id.clone(),
                media_source_id: None,
                start_position_ms: Some(if item.is_resumable() {
                    item.resume_position_ms()
                } else {
                    0
                }),
                audio_stream_index: None,
                subtitle_stream_index: None,
            }]
        } else {
            vec![AppAction::OpenItemDetail { item_id: item.id }]
        }
    }

    pub fn handle_input(&mut self, event: &InputEvent) -> LibraryInputResult {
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
        if let Some(active_modal) = self.modal.take() {
            return LibraryInputResult {
                actions: self.handle_modal_input(active_modal, event),
                signal: None,
            };
        }

        let header_y = -self.scroll_y;
        let toolbar = self.toolbar_rects();
        let alpha_rects = self.alpha_rail_rects();

        match event {
            InputEvent::PointerMove { x, y, .. } => {
                if self.header.hit_test(*x, *y, header_y).is_some() {
                    self.zone = LibraryFocusZone::Header;
                    let _ = self.header.handle_input(event, header_y);
                    return LibraryInputResult::default();
                }
                if let Some(i) = alpha_rects.iter().position(|r| r.contains(*x, *y)) {
                    self.zone = LibraryFocusZone::AlphaRail(i);
                    return LibraryInputResult::default();
                }
                if let Some((btn, _, _)) = toolbar.iter().find(|(_, _, r)| r.contains(*x, *y)) {
                    self.zone = LibraryFocusZone::Toolbar(*btn);
                    return LibraryInputResult::default();
                }
                if let Some(idx) = self.item_index_at_point(*x, *y) {
                    self.zone = LibraryFocusZone::Grid;
                    if self.focused_index != idx {
                        self.focused_index = idx;
                        self.focused_card_anim = 0.35;
                    }
                }
                return LibraryInputResult::default();
            }
            InputEvent::PointerDown {
                x,
                y,
                button: PointerButton::Primary,
            } => {
                let h_out = self.header.handle_input(event, header_y);
                if h_out != HeaderEvent::Ignored {
                    self.zone = LibraryFocusZone::Header;
                    return self.map_header_event(h_out);
                }
                if let Some(i) = alpha_rects.iter().position(|r| r.contains(*x, *y)) {
                    self.zone = LibraryFocusZone::AlphaRail(i);
                    return LibraryInputResult {
                        actions: self.activate_alpha_symbol(i),
                        signal: None,
                    };
                }
                if let Some((btn, _, _)) = toolbar.iter().find(|(_, _, r)| r.contains(*x, *y)) {
                    self.zone = LibraryFocusZone::Toolbar(*btn);
                    return LibraryInputResult {
                        actions: self.activate_toolbar_button(*btn),
                        signal: None,
                    };
                }
                if let Some(idx) = self.item_index_at_point(*x, *y) {
                    self.zone = LibraryFocusZone::Grid;
                    self.focused_index = idx;
                    return LibraryInputResult {
                        actions: self.activate_grid_item(false),
                        signal: None,
                    };
                }
                return LibraryInputResult::default();
            }
            InputEvent::PointerWheel { delta_y, .. } => {
                if delta_y.abs() > 0.01 {
                    let max_sy = (self.total_document_height() - LOGICAL_HEIGHT).max(0.0);
                    self.target_scroll_y =
                        (self.target_scroll_y - delta_y * 160.0).clamp(0.0, max_sy);
                    self.clamp_focused_index_to_target_viewport();
                    return LibraryInputResult {
                        actions: self.collect_visible_work(),
                        signal: None,
                    };
                }
                return LibraryInputResult::default();
            }
            _ => {}
        }

        if self.zone == LibraryFocusZone::Header {
            let h_out = self.header.handle_input(event, header_y);
            if h_out != HeaderEvent::Ignored {
                return self.map_header_event(h_out);
            }
        }

        let mut res = LibraryInputResult::default();
        let InputEvent::KeyDown { key, .. } = event else {
            return res;
        };

        match key {
            KeyCode::Back => {
                res.signal = Some(LibraryNavSignal::NavigateBack);
                return res;
            }
            KeyCode::Search => {
                res.signal = Some(LibraryNavSignal::OpenSearch);
                return res;
            }
            KeyCode::Home => {
                res.signal = Some(LibraryNavSignal::JumpToHome {
                    favorites_tab: false,
                });
                return res;
            }
            _ => {}
        }

        match self.zone {
            LibraryFocusZone::Header => {}
            LibraryFocusZone::Toolbar(cur_btn) => {
                let pos = ToolbarButton::ALL
                    .iter()
                    .position(|b| *b == cur_btn)
                    .unwrap_or(0);
                match key {
                    KeyCode::Left if pos > 0 => {
                        self.zone = LibraryFocusZone::Toolbar(ToolbarButton::ALL[pos - 1]);
                        self.control_focus_anim = 0.3;
                    }
                    KeyCode::Right => {
                        self.zone = if pos + 1 < ToolbarButton::ALL.len() {
                            LibraryFocusZone::Toolbar(ToolbarButton::ALL[pos + 1])
                        } else {
                            LibraryFocusZone::AlphaRail(self.active_or_default_alpha_idx())
                        };
                        self.control_focus_anim = 0.3;
                    }
                    KeyCode::Up => {
                        self.zone = LibraryFocusZone::Header;
                        self.target_scroll_y = 0.0;
                    }
                    KeyCode::Down if self.store.len() > 0 => {
                        self.zone = LibraryFocusZone::Grid;
                        self.focused_card_anim = 0.3;
                        self.sync_scroll_to_focused_item();
                    }
                    KeyCode::Ok => res.actions = self.activate_toolbar_button(cur_btn),
                    _ => {}
                }
            }
            LibraryFocusZone::AlphaRail(idx) => match key {
                KeyCode::Up => {
                    if idx > 0 {
                        self.zone = LibraryFocusZone::AlphaRail(idx - 1);
                    } else {
                        self.zone = LibraryFocusZone::Header;
                        self.target_scroll_y = 0.0;
                    }
                }
                KeyCode::Down if idx + 1 < ALPHA_RAIL_SYMBOLS.len() => {
                    self.zone = LibraryFocusZone::AlphaRail(idx + 1);
                }
                KeyCode::Left => {
                    if self.store.len() > 0 {
                        self.zone = LibraryFocusZone::Grid;
                        let cols = self.columns() as u32;
                        let cur_row = self.focused_index / cols;
                        self.focused_index = ((cur_row + 1) * cols - 1).min(self.store.len() - 1);
                        self.focused_card_anim = 0.3;
                        self.sync_scroll_to_focused_item();
                    } else {
                        self.zone = LibraryFocusZone::Toolbar(ToolbarButton::Filter);
                    }
                }
                KeyCode::Ok => res.actions = self.activate_alpha_symbol(idx),
                _ => {}
            },
            LibraryFocusZone::Grid => {
                let total = self.store.len();
                let cols = self.columns() as u32;
                let col = self.focused_index.checked_rem(cols).unwrap_or(0);
                let row = self.focused_index.checked_div(cols).unwrap_or(0);

                match key {
                    KeyCode::Left if col > 0 && self.focused_index > 0 => {
                        self.focused_index -= 1;
                        self.focused_card_anim = 0.25;
                        self.sync_scroll_to_focused_item();
                        res.actions = self.collect_visible_work();
                    }
                    KeyCode::Right => {
                        if col + 1 >= cols || self.focused_index + 1 >= total {
                            self.zone =
                                LibraryFocusZone::AlphaRail(self.active_or_default_alpha_idx());
                        } else {
                            self.focused_index += 1;
                            self.focused_card_anim = 0.25;
                            self.sync_scroll_to_focused_item();
                            res.actions = self.collect_visible_work();
                        }
                    }
                    KeyCode::Up => {
                        if row == 0 {
                            self.zone = LibraryFocusZone::Toolbar(ToolbarButton::SortBy);
                            self.target_scroll_y = 0.0;
                        } else {
                            self.focused_index = self.focused_index.saturating_sub(cols);
                            self.focused_card_anim = 0.25;
                            self.sync_scroll_to_focused_item();
                            res.actions = self.collect_visible_work();
                        }
                    }
                    KeyCode::Down if total > 0 && (row + 1) * cols < total => {
                        self.focused_index = (self.focused_index + cols).min(total - 1);
                        self.focused_card_anim = 0.25;
                        self.sync_scroll_to_focused_item();
                        res.actions = self.collect_visible_work();
                    }
                    KeyCode::PageDown | KeyCode::ChannelDown if total > 0 => {
                        self.focused_index =
                            self.focused_index.saturating_add(cols * 4).min(total - 1);
                        self.focused_card_anim = 0.25;
                        self.sync_scroll_to_focused_item();
                        res.actions = self.collect_visible_work();
                    }
                    KeyCode::PageUp | KeyCode::ChannelUp => {
                        if self.focused_index >= cols {
                            self.focused_index = self.focused_index.saturating_sub(cols * 4);
                            self.focused_card_anim = 0.25;
                            self.sync_scroll_to_focused_item();
                            res.actions = self.collect_visible_work();
                        } else {
                            self.zone = LibraryFocusZone::Toolbar(ToolbarButton::SortBy);
                            self.target_scroll_y = 0.0;
                        }
                    }
                    KeyCode::Ok => res.actions = self.activate_grid_item(false),
                    KeyCode::Play | KeyCode::PlayPause => {
                        res.actions = self.activate_grid_item(true);
                    }
                    _ => {}
                }
            }
        }
        res
    }

    fn active_or_default_alpha_idx(&self) -> usize {
        self.query
            .name_starts_with
            .as_deref()
            .and_then(|sym| ALPHA_RAIL_SYMBOLS.iter().position(|s| *s == sym))
            .unwrap_or(1)
    }

    fn map_header_event(&mut self, event: HeaderEvent) -> LibraryInputResult {
        let mut res = LibraryInputResult::default();
        match event {
            HeaderEvent::NavigateBack => res.signal = Some(LibraryNavSignal::NavigateBack),
            HeaderEvent::SelectTab(HeaderTabId::Home) => {
                res.signal = Some(LibraryNavSignal::JumpToHome {
                    favorites_tab: false,
                });
            }
            HeaderEvent::SelectTab(HeaderTabId::Favorites) => {
                res.signal = Some(LibraryNavSignal::JumpToHome {
                    favorites_tab: true,
                });
            }
            HeaderEvent::OpenSearch => res.signal = Some(LibraryNavSignal::OpenSearch),
            HeaderEvent::OpenSettings => res.signal = Some(LibraryNavSignal::OpenSettings),
            HeaderEvent::OpenUserMenu => res.signal = Some(LibraryNavSignal::OpenUserMenu),
            HeaderEvent::FocusContentBelow => {
                self.zone = LibraryFocusZone::Toolbar(ToolbarButton::SortBy);
            }
            HeaderEvent::Ignored | HeaderEvent::Consumed | HeaderEvent::SelectTab(_) => {}
        }
        res
    }

    pub fn render(&self, canvas: &mut dyn ScreenCanvas) {
        let full = UiRect::new(0.0, 0.0, LOGICAL_WIDTH, LOGICAL_HEIGHT);
        canvas.draw_quad(full, QuadStyle::solid(TvColors::BG_CANVAS, 0.0));

        let toolbar_y = HEADER_HEIGHT + 14.0 - self.scroll_y;
        if toolbar_y > -60.0 {
            let total = self.store.len();
            let range_str = if total == 0 {
                if self.is_loading {
                    "Loading items...".to_string()
                } else {
                    "0 items".to_string()
                }
            } else {
                let vis_rows = self.visible_row_range();
                let cols = self.columns() as u32;
                let first_one_based = ((vis_rows.start as u32) * cols + 1).min(total);
                let last_one_based = ((vis_rows.end as u32) * cols)
                    .min(total)
                    .max(first_one_based);
                format!(
                    "{}-{} of {}",
                    format_count(first_one_based),
                    format_count(last_one_based),
                    format_count(total)
                )
            };
            canvas.draw_text(
                (HEADER_SIDE_PADDING, toolbar_y + 11.0),
                &range_str,
                TextStyle::new(18.5, TvColors::TEXT_SECONDARY, FontWeight::Medium),
            );

            for (btn, label, rect) in self.toolbar_rects() {
                let focused = self.modal.is_none() && self.zone == LibraryFocusZone::Toolbar(btn);
                let f_prog = if focused {
                    self.control_focus_anim
                } else {
                    0.0
                };
                let has_active_badge = btn == ToolbarButton::Filter
                    && (!self.query.filters.is_empty() || self.query.name_starts_with.is_some());
                paint_tv_button(canvas, rect, &label, f_prog, has_active_badge, 23.0);
            }
        }

        let vis_rows = self.visible_row_range();
        if vis_rows.is_empty() && !self.is_loading {
            canvas.draw_text(
                (LOGICAL_WIDTH * 0.5, LOGICAL_HEIGHT * 0.5 - 16.0),
                "No items match the active filter.",
                TextStyle::new(22.0, TvColors::TEXT_SECONDARY, FontWeight::Regular)
                    .with_align(TextAlign::Center),
            );
        } else {
            let cols = self.columns();
            let start_idx = (vis_rows.start * cols) as u32;
            let end_idx = ((vis_rows.end * cols) as u32).min(self.store.len());

            let mut deferred_focused: Option<u32> = None;
            for idx in start_idx..end_idx {
                if self.modal.is_none()
                    && self.zone == LibraryFocusZone::Grid
                    && idx == self.focused_index
                {
                    deferred_focused = Some(idx);
                    continue;
                }
                self.render_grid_slot(canvas, idx, 0.0);
            }
            if let Some(f_idx) = deferred_focused {
                self.render_grid_slot(canvas, f_idx, self.focused_card_anim);
            }
        }

        self.render_alpha_rail(canvas);
        self.header.render(
            canvas,
            -self.scroll_y,
            self.modal.is_none() && self.zone == LibraryFocusZone::Header,
        );
        if let Some(modal) = self.modal {
            self.render_modal(canvas, modal);
        }
    }

    fn render_grid_slot(&self, canvas: &mut dyn ScreenCanvas, idx: u32, focus_progress: f32) {
        let img_rect = self.card_image_rect(idx);
        if let Some(item) = self.store.get(idx) {
            let art = Self::item_artwork(item, self.aspect).map(|(k, _, _, _, _)| k);
            let secondary = item
                .production_year
                .map(|y| y.to_string())
                .or_else(|| item.episode_code());
            let unplayed = matches!(item.kind, MediaItemKind::Series | MediaItemKind::Season)
                .then_some(item.user_data.unplayed_item_count)
                .flatten();
            paint_media_card(
                canvas,
                &MediaCardSpec {
                    image_rect: img_rect,
                    aspect: self.aspect,
                    image_cache_key: art.as_deref(),
                    fallback_seed: &item.id,
                    primary_text: &item.name,
                    secondary_text: secondary.as_deref(),
                    progress_ratio: item.progress_ratio(),
                    played: item.user_data.played,
                    unplayed_count: unplayed,
                    focus_progress,
                    overlay_center_label: false,
                },
            );
        } else {
            let draw_rect =
                img_rect.scaled_from_center(1.0 + 0.05 * ease_out_cubic(focus_progress));
            if focus_progress > 0.01 {
                canvas.draw_quad(
                    draw_rect.expand(5.0, 5.0),
                    QuadStyle::solid(UiColor::TRANSPARENT, 12.0)
                        .with_border(3.5, TvColors::ACCENT.with_alpha(focus_progress)),
                );
            }
            canvas.draw_quad(draw_rect, QuadStyle::solid(TvColors::BG_CARD, 4.0));
            canvas.draw_quad(
                UiRect::new(
                    img_rect.x,
                    draw_rect.bottom() + 10.0,
                    img_rect.w * 0.72,
                    14.0,
                ),
                QuadStyle::solid(TvColors::BG_PAPER, 4.0),
            );
        }
    }

    fn render_alpha_rail(&self, canvas: &mut dyn ScreenCanvas) {
        let rects = self.alpha_rail_rects();
        let active_sym = self.query.name_starts_with.as_deref();

        for (i, (sym, rect)) in ALPHA_RAIL_SYMBOLS.iter().zip(rects.iter()).enumerate() {
            let is_focused = self.modal.is_none() && self.zone == LibraryFocusZone::AlphaRail(i);
            let is_active = active_sym == Some(*sym);

            if is_focused {
                canvas.draw_quad(
                    rect.inset(1.0, 1.0),
                    QuadStyle::solid(TvColors::ACCENT, 14.0)
                        .with_shadow(6.0, TvColors::ACCENT.with_alpha(0.35)),
                );
            } else if is_active {
                canvas.draw_quad(
                    rect.inset(2.0, 2.0),
                    QuadStyle::solid(TvColors::ICON_HALO, 12.0),
                );
            }

            let color = if is_focused {
                TvColors::ACCENT_CONTRAST
            } else if is_active {
                TvColors::ACCENT
            } else {
                TvColors::TEXT_SECONDARY
            };
            let weight = if is_focused || is_active {
                FontWeight::Bold
            } else {
                FontWeight::Regular
            };
            let (cx, cy) = rect.center();
            canvas.draw_text(
                (cx, cy - 9.5),
                sym,
                TextStyle::new(15.5, color, weight).with_align(TextAlign::Center),
            );
        }
    }

    fn modal_row_rects(row_count: usize) -> Vec<UiRect> {
        let row_h = 54.0;
        let gap = 8.0;
        let total_h = 94.0 + (row_count as f32) * (row_h + gap) + 24.0;
        let top = (LOGICAL_HEIGHT - total_h) * 0.5;
        let left = (LOGICAL_WIDTH - 560.0) * 0.5 + 28.0;
        (0..row_count)
            .map(|i| UiRect::new(left, top + 84.0 + (i as f32) * (row_h + gap), 504.0, row_h))
            .collect()
    }

    fn render_modal(&self, canvas: &mut dyn ScreenCanvas, modal: ActiveLibraryModal) {
        match modal {
            ActiveLibraryModal::SortPicker { focused_row } => {
                Self::render_picker_sheet(
                    canvas,
                    "Sort By",
                    SORT_OPTIONS.len(),
                    focused_row,
                    |i| {
                        let (field, label) = SORT_OPTIONS[i];
                        (label, field == self.query.sort_by)
                    },
                );
            }
            ActiveLibraryModal::FilterPicker { focused_row } => {
                Self::render_picker_sheet(
                    canvas,
                    "Filters",
                    FILTER_OPTIONS.len() + 2,
                    focused_row,
                    |i| {
                        if i < FILTER_OPTIONS.len() {
                            let (flt, lbl) = FILTER_OPTIONS[i];
                            (lbl, self.query.filters.contains(&flt))
                        } else if i == FILTER_OPTIONS.len() {
                            ("Clear All Filters", false)
                        } else {
                            ("Done", false)
                        }
                    },
                );
            }
        }
    }

    fn render_picker_sheet<'a>(
        canvas: &mut dyn ScreenCanvas,
        title: &str,
        row_count: usize,
        focused_row: usize,
        row_spec: impl Fn(usize) -> (&'a str, bool),
    ) {
        canvas.draw_quad(
            UiRect::new(0.0, 0.0, LOGICAL_WIDTH, LOGICAL_HEIGHT),
            QuadStyle::solid(TvColors::BACKDROP_SCRIM, 0.0),
        );
        let row_rects = Self::modal_row_rects(row_count);
        let sheet_h = 94.0 + (row_count as f32) * 62.0 + 24.0;
        let sheet = UiRect::new(
            (LOGICAL_WIDTH - 560.0) * 0.5,
            (LOGICAL_HEIGHT - sheet_h) * 0.5,
            560.0,
            sheet_h,
        );
        canvas.draw_quad(
            sheet,
            QuadStyle::solid(TvColors::BG_PAPER, 10.0)
                .with_border(1.5, TvColors::DIVIDER)
                .with_shadow(24.0, TvColors::CARD_SHADOW),
        );
        canvas.draw_text(
            (sheet.x + 32.0, sheet.y + 28.0),
            title,
            TextStyle::new(26.0, TvColors::TEXT_PRIMARY, FontWeight::Bold),
        );

        for (i, rect) in row_rects.iter().enumerate() {
            let is_focused = i == focused_row;
            let (label, checked) = row_spec(i);
            canvas.draw_quad(
                *rect,
                QuadStyle::solid(
                    if is_focused {
                        TvColors::ACCENT
                    } else {
                        TvColors::ACTION_HOVER
                    },
                    6.0,
                ),
            );
            let fg = if is_focused {
                TvColors::ACCENT_CONTRAST
            } else {
                TvColors::TEXT_PRIMARY
            };
            canvas.draw_text(
                (rect.x + 20.0, rect.y + 15.0),
                label,
                TextStyle::new(
                    18.5,
                    fg,
                    if is_focused || checked {
                        FontWeight::Bold
                    } else {
                        FontWeight::Regular
                    },
                ),
            );
            if checked {
                paint_checkmark_glyph(
                    canvas,
                    rect.right() - 28.0,
                    rect.center().1,
                    14.0,
                    if is_focused {
                        TvColors::ACCENT_CONTRAST
                    } else {
                        TvColors::ACCENT
                    },
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::keyboard::DrawCommandList;
    use super::*;

    fn key_down(key: KeyCode) -> InputEvent {
        InputEvent::KeyDown { key, repeat: false }
    }

    fn make_items(prefix: &str, kind: MediaItemKind, count: usize) -> Vec<MediaItem> {
        (0..count)
            .map(|i| MediaItem {
                id: format!("{prefix}-{i}"),
                name: format!("Item {i}"),
                kind: kind.clone(),
                production_year: Some(2024),
                ..Default::default()
            })
            .collect()
    }

    #[test]
    fn virtualized_grid_renders_only_visible_rows_for_10000_items() {
        let mut screen = LibraryScreen::new(LibraryView {
            id: "lib-10k".to_string(),
            name: "Movies".to_string(),
            collection_type: CollectionType::Movies,
            ..Default::default()
        });
        assert_eq!(screen.columns(), 6);

        screen.set_all_items(make_items("mov", MediaItemKind::Movie, 10_500));
        assert_eq!(screen.total_item_count(), 10_500);
        assert_eq!(screen.total_rows(), 1_750);

        let vis_at_top = screen.visible_card_count();
        assert!(vis_at_top > 0 && vis_at_top <= 30, "got {vis_at_top}");

        let mut recorder = DrawCommandList::new();
        screen.render(&mut recorder);
        assert!(recorder.commands().len() < 350);

        for _ in 0..20 {
            let _ = screen.handle_input(&key_down(KeyCode::PageDown));
            let _ = screen.tick(0.05);
        }
        assert!(screen.focused_item_index() > 400);
        let vis_mid = screen.visible_card_count();
        assert!(vis_mid > 0 && vis_mid <= 36, "got {vis_mid}");
    }

    #[test]
    fn alpha_rail_and_sort_modal_emit_updated_library_queries() {
        let mut screen = LibraryScreen::new(LibraryView {
            id: "lib-anime".to_string(),
            name: "Anime".to_string(),
            collection_type: CollectionType::TvShows,
            ..Default::default()
        });
        let _ = screen.apply_event(&CoreEvent::LibraryPageLoaded {
            parent_id: "lib-anime".to_string(),
            page: PaginatedItems {
                items: make_items("ser", MediaItemKind::Series, 6),
                total_record_count: 6,
                start_index: 0,
            },
        });

        for _ in 0..6 {
            let _ = screen.handle_input(&key_down(KeyCode::Right));
        }
        let _ = screen.handle_input(&key_down(KeyCode::Down));
        let alpha_res = screen.handle_input(&key_down(KeyCode::Ok));
        assert_eq!(screen.query().name_starts_with.as_deref(), Some("B"));
        assert!(matches!(
            alpha_res.actions.as_slice(),
            [AppAction::QueryLibraryItems { query }] if query.name_starts_with.as_deref() == Some("B")
        ));
    }

    #[test]
    fn wheel_scroll_clamps_focused_index_and_pointer_back_navigates_cleanly() {
        let mut screen = LibraryScreen::new(LibraryView {
            id: "lib-wheel".to_string(),
            name: "Movies".to_string(),
            collection_type: CollectionType::Movies,
            ..Default::default()
        });
        screen.set_all_items(make_items("m", MediaItemKind::Movie, 300));
        assert_eq!(screen.focused_item_index(), 0);

        for _ in 0..8 {
            let _ = screen.handle_input(&InputEvent::PointerWheel {
                x: 960.0,
                y: 540.0,
                delta_x: 0.0,
                delta_y: -6.0,
            });
            let _ = screen.tick(0.05);
        }
        let scrolled_idx = screen.focused_item_index();
        assert!(scrolled_idx >= 6, "got {scrolled_idx}");

        let _ = screen.handle_input(&key_down(KeyCode::Right));
        assert_eq!(screen.focused_item_index(), scrolled_idx + 1);

        let back = screen.handle_input(&InputEvent::PointerDown {
            x: 32.0,
            y: 32.0,
            button: PointerButton::Back,
        });
        assert_eq!(back.signal, Some(LibraryNavSignal::NavigateBack));
    }
}
