use std::collections::BTreeSet;
use std::ops::Range;

use beroe_backend::{InputEvent, KeyCode, PointerButton};
use beroe_models::{
    AppAction, AuthSession, CardAspect, CollectionType, CoreEvent, ImageType, ItemFilter,
    LibraryFilters, LibraryQuery, LibraryView, MediaItem, MediaItemKind, PaginatedItems, SortField,
    SortOrder,
};

use super::header::{HeaderEvent, HeaderTabId, TopHeaderBar, HEADER_HEIGHT, HEADER_SIDE_PADDING};
use super::keyboard::{
    ease_out_cubic, exp_smooth, paint_checkmark_glyph, paint_media_card_layer,
    paint_media_card_pass, step_focus_progress, CardPass, FontWeight, MediaCardLayer,
    MediaCardSpec, QuadStyle, RequestedImageTracker, ScreenCanvas, TextAlign, TextStyle, TvColors,
    UiColor, UiRect, LOGICAL_HEIGHT, LOGICAL_WIDTH,
};

const SPARSE_CHUNK_SIZE: usize = 64;
const MAX_MODAL_VISIBLE_ROWS: usize = 8;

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

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CardContextAction {
    Play,
    PlayFromBeginning,
    Open,
    GoToSeries { series_id: String },
    TogglePlayed { next_played: bool },
    ToggleFavorite { next_favorite: bool },
}

impl CardContextAction {
    pub fn for_item(item: &MediaItem) -> Vec<Self> {
        let mut out = Vec::with_capacity(6);
        if item.is_playable() || item.is_playable_container() {
            out.push(Self::Play);
            out.push(Self::PlayFromBeginning);
        }
        out.push(Self::Open);
        if let Some(sid) = non_empty_tag(item.series_id.as_deref()) {
            out.push(Self::GoToSeries {
                series_id: sid.to_string(),
            });
        }
        if !matches!(
            item.kind,
            MediaItemKind::Person
                | MediaItemKind::Folder
                | MediaItemKind::CollectionFolder
                | MediaItemKind::UserView
        ) {
            out.push(Self::TogglePlayed {
                next_played: !item.user_data.played,
            });
        }
        if !item.id.trim().is_empty() {
            out.push(Self::ToggleFavorite {
                next_favorite: !item.user_data.is_favorite,
            });
        }
        out
    }

    pub fn label_and_checked(&self, kind: &MediaItemKind) -> (&'static str, bool) {
        match self {
            Self::Play => ("Play", false),
            Self::PlayFromBeginning => ("Play from Beginning", false),
            Self::Open => match kind {
                MediaItemKind::BoxSet => ("Open Collection", false),
                MediaItemKind::Folder
                | MediaItemKind::CollectionFolder
                | MediaItemKind::UserView => ("Open Folder", false),
                _ => ("Open Details", false),
            },
            Self::GoToSeries { .. } => ("Go to Series", false),
            Self::TogglePlayed { next_played } => {
                if *next_played {
                    ("Mark Played", false)
                } else {
                    ("Mark Unplayed", true)
                }
            }
            Self::ToggleFavorite { next_favorite } => {
                if *next_favorite {
                    ("Add to Favorites", false)
                } else {
                    ("Remove from Favorites", true)
                }
            }
        }
    }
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
    ClearFilter,
    PlayAll,
    Shuffle,
    SortBy,
    SortDirection,
    Filter,
}

impl ToolbarButton {
    const BASE: [Self; 5] = [
        Self::PlayAll,
        Self::Shuffle,
        Self::SortBy,
        Self::SortDirection,
        Self::Filter,
    ];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ActiveLibraryModal {
    SortPicker {
        focused_row: usize,
    },
    FilterPicker {
        focused_row: usize,
    },
    GenrePicker {
        focused_row: usize,
        scroll_row: usize,
    },
    TagPicker {
        focused_row: usize,
        scroll_row: usize,
    },
    CardContext {
        item_index: u32,
        focused_row: usize,
    },
}

#[derive(Clone, Debug)]
enum FilterModalRow {
    ToggleItemFilter(ItemFilter, &'static str, bool),
    OpenGenres(String, bool),
    OpenTags(String, bool),
    ClearAlpha(String),
    ClearAll,
    Done,
}

#[derive(Clone, Debug)]
enum FacetModalRow {
    BackToFilters,
    ClearFacet(&'static str),
    ToggleValue { value: String, selected: bool },
    Placeholder(&'static str),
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

    fn iter(&self) -> impl Iterator<Item = &MediaItem> {
        self.chunks
            .iter()
            .flatten()
            .flat_map(|c| c.iter().filter_map(Option::as_deref))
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

fn non_empty_tag(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|s| !s.is_empty())
}

fn is_boxset_drilldown(collection_type: &CollectionType) -> bool {
    matches!(
        collection_type,
        CollectionType::Other(s) if s.eq_ignore_ascii_case("boxset")
    )
}

#[derive(Clone, Debug)]
pub struct LibraryScreen {
    view: LibraryView,
    aspect: CardAspect,
    header: TopHeaderBar,
    query: LibraryQuery,
    available_filters: LibraryFilters,
    filters_loaded: bool,
    filters_loading: bool,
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
        let is_folder = matches!(view.collection_type, CollectionType::Folders);
        let is_boxset_children = is_boxset_drilldown(&view.collection_type);
        let mut preset_genres = Vec::new();
        let mut preset_tags = Vec::new();
        if let CollectionType::Other(ref raw) = view.collection_type {
            if let Some(g) = raw
                .strip_prefix("genre:")
                .and_then(|s| non_empty_tag(Some(s)))
            {
                preset_genres.push(g.to_string());
            } else if let Some(t) = raw
                .strip_prefix("tag:")
                .and_then(|s| non_empty_tag(Some(s)))
            {
                preset_tags.push(t.to_string());
            }
        }
        let include_types = match view.collection_type {
            CollectionType::Folders => Vec::new(),
            CollectionType::Movies => vec![MediaItemKind::Movie],
            CollectionType::TvShows => vec![MediaItemKind::Series],
            CollectionType::BoxSets => vec![MediaItemKind::BoxSet],
            CollectionType::Music => vec![MediaItemKind::MusicAlbum],
            CollectionType::Playlists => vec![MediaItemKind::Playlist],
            CollectionType::MusicVideos => vec![MediaItemKind::MusicVideo],
            CollectionType::Photos => vec![MediaItemKind::Photo],
            CollectionType::Trailers => vec![MediaItemKind::Trailer],
            CollectionType::HomeVideos => vec![MediaItemKind::Video, MediaItemKind::Photo],
            CollectionType::LiveTv => vec![MediaItemKind::TvChannel],
            CollectionType::Mixed => vec![
                MediaItemKind::Movie,
                MediaItemKind::Series,
                MediaItemKind::Video,
            ],
            _ if is_boxset_children => Vec::new(),
            _ if !preset_genres.is_empty() || !preset_tags.is_empty() => {
                vec![MediaItemKind::Movie, MediaItemKind::Series]
            }
            _ => Vec::new(),
        };
        let parent_id = (!view.id.trim().is_empty()).then(|| view.id.clone());
        let query = LibraryQuery {
            parent_id,
            include_item_types: include_types,
            sort_by: SortField::SortName,
            sort_order: SortOrder::Ascending,
            filters: Vec::new(),
            genres: preset_genres,
            tags: preset_tags,
            years: Vec::new(),
            name_starts_with: None,
            search_term: None,
            recursive: !(is_folder || is_boxset_children),
            folder_first: is_folder,
            start_index: 0,
            limit: DEFAULT_LIBRARY_PAGE_SIZE,
        };
        Self::with_query(view, query)
    }

    pub fn with_query(view: LibraryView, mut query: LibraryQuery) -> Self {
        let aspect = if !query.include_item_types.is_empty()
            && query
                .include_item_types
                .iter()
                .all(|k| k.preferred_card_aspect() == CardAspect::Thumb16x9)
        {
            CardAspect::Thumb16x9
        } else {
            view.content_card_aspect()
        };
        if query.limit == 0 {
            query.limit = DEFAULT_LIBRARY_PAGE_SIZE;
        }
        let header = TopHeaderBar::new_library(&view.name);

        Self {
            view,
            aspect,
            header,
            query,
            available_filters: LibraryFilters::default(),
            filters_loaded: false,
            filters_loading: false,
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

    pub fn new_filtered(
        parent_id: Option<String>,
        title: impl Into<String>,
        genre: Option<String>,
        tag: Option<String>,
        include_item_types: Vec<MediaItemKind>,
    ) -> Self {
        let title = title.into();
        let clean_parent = parent_id.filter(|s| !s.trim().is_empty());
        let collection_type = match include_item_types.as_slice() {
            [MediaItemKind::Movie] => CollectionType::Movies,
            [MediaItemKind::Series] => CollectionType::TvShows,
            [MediaItemKind::BoxSet] => CollectionType::BoxSets,
            _ => CollectionType::Mixed,
        };
        let view = LibraryView {
            id: clean_parent.clone().unwrap_or_default(),
            name: title,
            collection_type,
            ..Default::default()
        };
        let query = LibraryQuery {
            parent_id: clean_parent,
            include_item_types,
            genres: genre
                .and_then(|g| non_empty_tag(Some(&g)).map(str::to_string))
                .into_iter()
                .collect(),
            tags: tag
                .and_then(|t| non_empty_tag(Some(&t)).map(str::to_string))
                .into_iter()
                .collect(),
            recursive: true,
            limit: DEFAULT_LIBRARY_PAGE_SIZE,
            ..LibraryQuery::default()
        };
        Self::with_query(view, query)
    }

    pub fn with_genre(mut self, genre: impl Into<String>) -> Self {
        let raw = genre.into();
        if let Some(g) = non_empty_tag(Some(&raw)) {
            if !self.query.genres.iter().any(|x| x.eq_ignore_ascii_case(g)) {
                self.query.genres.push(g.to_string());
            }
        }
        self
    }

    pub fn with_tag(mut self, tag: impl Into<String>) -> Self {
        let raw = tag.into();
        if let Some(t) = non_empty_tag(Some(&raw)) {
            if !self.query.tags.iter().any(|x| x.eq_ignore_ascii_case(t)) {
                self.query.tags.push(t.to_string());
            }
        }
        self
    }

    pub fn set_query(&mut self, query: LibraryQuery) {
        self.query = query;
        self.sanitize_toolbar_focus();
    }

    pub fn query_mut(&mut self) -> &mut LibraryQuery {
        &mut self.query
    }

    pub fn active_filter_count(&self) -> usize {
        self.query.filters.len()
            + self.query.genres.len()
            + self.query.tags.len()
            + self.query.years.len()
            + usize::from(self.query.name_starts_with.is_some())
    }

    pub fn has_active_filters(&self) -> bool {
        self.active_filter_count() > 0
    }

    pub fn active_filter_pill_label(&self) -> Option<String> {
        let total = self.active_filter_count();
        if total == 0 {
            return None;
        }
        if let Some(first) = self.query.genres.first() {
            return Some(if total == 1 {
                format!("Genre: {first}  x")
            } else {
                format!("Genre: {first} (+{})  x", total - 1)
            });
        }
        if let Some(first) = self.query.tags.first() {
            return Some(if total == 1 {
                format!("Tag: {first}  x")
            } else {
                format!("Tag: {first} (+{})  x", total - 1)
            });
        }
        if let Some(ref sym) = self.query.name_starts_with {
            return Some(if total == 1 {
                format!("Starts: {sym}  x")
            } else {
                format!("Starts: {sym} (+{})  x", total - 1)
            });
        }
        if self.query.filters.len() == 1 && self.query.years.is_empty() {
            let lbl = FILTER_OPTIONS
                .iter()
                .find(|(f, _)| *f == self.query.filters[0])
                .map(|(_, l)| *l)
                .unwrap_or("Filtered");
            let short = if lbl == "Continue Watching (Resumable)" {
                "Resumable"
            } else {
                lbl
            };
            return Some(format!("{short}  x"));
        }
        Some(format!("Clear Filters ({total})  x"))
    }

    pub fn clear_all_filters(&mut self) -> Vec<AppAction> {
        let changed = self.has_active_filters();
        self.query.filters.clear();
        self.query.genres.clear();
        self.query.tags.clear();
        self.query.years.clear();
        self.query.name_starts_with = None;
        self.sanitize_toolbar_focus();
        if changed {
            self.reload_query_from_top()
        } else {
            Vec::new()
        }
    }

    pub fn is_context_menu_open(&self) -> bool {
        matches!(self.modal, Some(ActiveLibraryModal::CardContext { .. }))
    }

    pub fn context_menu_actions(&self) -> Option<Vec<CardContextAction>> {
        match self.modal {
            Some(ActiveLibraryModal::CardContext { item_index, .. }) => {
                self.store.get(item_index).map(CardContextAction::for_item)
            }
            _ => None,
        }
    }

    fn sanitize_toolbar_focus(&mut self) {
        if self.zone == LibraryFocusZone::Toolbar(ToolbarButton::ClearFilter)
            && !self.has_active_filters()
        {
            self.zone = LibraryFocusZone::Toolbar(ToolbarButton::Filter);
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
        self.sanitize_toolbar_focus();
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

    fn prefetch_row_range(&self) -> Range<usize> {
        let total = self.total_rows();
        let cols = self.columns();
        if total == 0 || cols == 0 {
            return 0..0;
        }
        let (_, _, _, row_stride_y) = self.grid_metrics();
        let grid_top = Self::grid_origin_y();
        let min_sy = self.scroll_y.min(self.target_scroll_y);
        let max_sy = self.scroll_y.max(self.target_scroll_y);
        let local_top = (min_sy - grid_top - row_stride_y * 2.0).max(0.0);
        let local_bottom = (max_sy + LOGICAL_HEIGHT - grid_top + row_stride_y * 4.5).max(0.0);

        let focused_row = (self.focused_index as usize) / cols;
        let first = ((local_top / row_stride_y).floor() as usize)
            .min(focused_row.saturating_sub(1))
            .min(total);
        let last_excl = (((local_bottom / row_stride_y).ceil() as usize) + 1)
            .max((focused_row + 5).min(total))
            .min(total);
        first..last_excl.max(first)
    }

    #[inline]
    pub fn is_scrolling(&self) -> bool {
        (self.scroll_y - self.target_scroll_y).abs() > 0.25
    }

    #[inline]
    pub fn is_animating(&self) -> bool {
        let grid_tgt = if self.zone == LibraryFocusZone::Grid && self.modal.is_none() {
            1.0
        } else {
            0.0
        };
        self.is_scrolling()
            || (self.focused_card_anim - grid_tgt).abs() > 0.005
            || (self.control_focus_anim - 1.0).abs() > 0.005
            || self
                .header
                .is_animating(self.zone == LibraryFocusZone::Header && self.modal.is_none())
    }

    #[inline]
    pub fn has_visual_activity(&self) -> bool {
        self.is_animating()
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
                    || self.query.parent_id.as_deref().unwrap_or("") == parent_id.as_str()
                {
                    let page_size = self.query.limit.max(1);
                    let aligned_start = (page.start_index / page_size) * page_size;
                    if page.start_index > 0
                        && self.is_loading
                        && self.store.len() == 0
                        && self.in_flight_pages.contains(&0)
                        && !self.in_flight_pages.contains(&page.start_index)
                        && !self.in_flight_pages.contains(&aligned_start)
                    {
                        return Vec::new();
                    }

                    self.is_loading = false;
                    self.in_flight_pages.remove(&page.start_index);
                    self.in_flight_pages.remove(&aligned_start);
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
            CoreEvent::LibraryFiltersLoaded { parent_id, filters } => {
                if parent_id.as_deref().unwrap_or("")
                    == self.query.parent_id.as_deref().unwrap_or("")
                    || parent_id.as_deref() == Some(self.view.id.as_str())
                {
                    self.available_filters = filters.clone();
                    self.filters_loaded = true;
                    self.filters_loading = false;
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
                self.filters_loading = false;
                self.in_flight_pages.clear();
                if self.store.len() == 0 && self.zone == LibraryFocusZone::Grid {
                    self.zone = LibraryFocusZone::Toolbar(ToolbarButton::SortBy);
                }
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
                let key = format!("item:{id}:{}:{tag}:w480", img_type.as_path_segment());
                Some((key, id.to_string(), img_type, tag.to_string(), 480))
            }
            CardAspect::Poster2x3 => {
                let (id, img_type, tag) = item.best_poster_source()?;
                let key = format!("item:{id}:{}:{tag}:w360", img_type.as_path_segment());
                Some((key, id.to_string(), img_type, tag.to_string(), 360))
            }
            CardAspect::Square1x1 => {
                let (id, img_type, tag) = item
                    .best_poster_source()
                    .or_else(|| item.best_landscape_source())?;
                let key = format!("item:{id}:{}:{tag}:w360", img_type.as_path_segment());
                Some((key, id.to_string(), img_type, tag.to_string(), 360))
            }
        }
    }

    fn collect_visible_work(&mut self) -> Vec<AppAction> {
        let mut actions = self.header.take_pending_image_requests();
        let cols = self.columns();
        let total = self.store.len();
        if cols == 0 || total == 0 {
            return actions;
        }

        let vis_rows = self.visible_row_range();
        let vis_start = (vis_rows.start * cols) as u32;
        let vis_end = ((vis_rows.end * cols) as u32).min(total);
        let max_new_imgs = if self.is_scrolling() { 8usize } else { 24usize };
        let mut new_img_count = 0usize;

        for idx in vis_start..vis_end {
            if new_img_count >= max_new_imgs {
                break;
            }
            if let Some(item) = self.store.get(idx) {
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
        }

        let prefetch_rows = self.prefetch_row_range();
        let pre_start = (prefetch_rows.start * cols) as u32;
        let pre_end = ((prefetch_rows.end * cols) as u32).min(total);
        let page_size = self.query.limit.max(1);

        for idx in pre_start..pre_end {
            if self.store.get(idx).is_none() {
                let page_start = (idx / page_size) * page_size;
                if self.in_flight_pages.insert(page_start) {
                    let mut q = self.query.clone();
                    q.start_index = page_start;
                    actions.push(AppAction::QueryLibraryItems { query: q });
                }
            } else if new_img_count < max_new_imgs && (idx < vis_start || idx >= vis_end) {
                if let Some(item) = self.store.get(idx) {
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
            }
        }
        actions
    }

    pub fn tick(&mut self, dt_sec: f32) -> Vec<AppAction> {
        if dt_sec <= 0.0 {
            return Vec::new();
        }
        let header_focused = self.zone == LibraryFocusZone::Header && self.modal.is_none();
        self.header.tick(dt_sec, header_focused);
        self.scroll_y = exp_smooth(self.scroll_y, self.target_scroll_y, 16.5, dt_sec);
        self.focused_card_anim = step_focus_progress(
            self.focused_card_anim,
            self.zone == LibraryFocusZone::Grid && self.modal.is_none(),
            dt_sec,
        );
        self.control_focus_anim = step_focus_progress(self.control_focus_anim, true, dt_sec);
        self.collect_visible_work()
    }

    fn active_toolbar_buttons(&self) -> Vec<ToolbarButton> {
        let mut btns = Vec::with_capacity(6);
        if self.has_active_filters() {
            btns.push(ToolbarButton::ClearFilter);
        }
        btns.extend_from_slice(&ToolbarButton::BASE);
        btns
    }

    fn toolbar_rects(&self) -> Vec<(ToolbarButton, String, UiRect)> {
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
        let filter_count = self.active_filter_count();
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
        let base_start_x = LOGICAL_WIDTH - 84.0 - total_w;

        let mut out = Vec::with_capacity(6);
        if let Some(pill_label) = self.active_filter_pill_label() {
            let pill_w = (pill_label.chars().count() as f32 * 10.2 + 36.0).clamp(172.0, 340.0);
            let pill_x = (base_start_x - gap - pill_w).max(HEADER_SIDE_PADDING + 190.0);
            out.push((
                ToolbarButton::ClearFilter,
                pill_label,
                UiRect::new(pill_x, y, pill_w, 46.0),
            ));
        }

        let mut x = base_start_x;
        for (btn, lbl, w) in specs {
            let r = UiRect::new(x, y, w, 46.0);
            x += w + gap;
            out.push((btn, lbl, r));
        }
        out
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

    fn effective_facet_values(&self, is_tags: bool) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        let mut push_unique = |raw: &str| {
            let Some(val) = non_empty_tag(Some(raw)) else {
                return;
            };
            if !out.iter().any(|x| x.eq_ignore_ascii_case(val)) {
                out.push(val.to_string());
            }
        };

        let (server_facets, active_facets) = if is_tags {
            (&self.available_filters.tags, &self.query.tags)
        } else {
            (&self.available_filters.genres, &self.query.genres)
        };
        for val in active_facets.iter().chain(server_facets.iter()) {
            push_unique(val);
        }
        if server_facets.is_empty() {
            for item in self.store.iter() {
                let item_vals = if is_tags { &item.tags } else { &item.genres };
                for val in item_vals {
                    push_unique(val);
                }
            }
        }
        out.sort_by_key(|v| v.to_lowercase());
        out
    }

    fn build_filter_modal_rows(&self) -> Vec<FilterModalRow> {
        let mut rows = Vec::with_capacity(FILTER_OPTIONS.len() + 5);
        for (flt, lbl) in FILTER_OPTIONS {
            rows.push(FilterModalRow::ToggleItemFilter(
                flt,
                lbl,
                self.query.filters.contains(&flt),
            ));
        }
        let genre_lbl = if self.query.genres.is_empty() {
            "Genres...".to_string()
        } else {
            format!("Genres ({})...", self.query.genres.len())
        };
        rows.push(FilterModalRow::OpenGenres(
            genre_lbl,
            !self.query.genres.is_empty(),
        ));

        let tag_lbl = if self.query.tags.is_empty() {
            "Tags...".to_string()
        } else {
            format!("Tags ({})...", self.query.tags.len())
        };
        rows.push(FilterModalRow::OpenTags(
            tag_lbl,
            !self.query.tags.is_empty(),
        ));

        if let Some(sym) = self.query.name_starts_with.as_deref() {
            rows.push(FilterModalRow::ClearAlpha(format!("Starts with '{sym}'")));
        }
        rows.push(FilterModalRow::ClearAll);
        rows.push(FilterModalRow::Done);
        rows
    }

    fn build_facet_modal_rows(&self, is_tags: bool) -> Vec<FacetModalRow> {
        let active_vals = if is_tags {
            &self.query.tags
        } else {
            &self.query.genres
        };
        let available = self.effective_facet_values(is_tags);
        let mut rows = Vec::with_capacity(available.len() + 2);
        rows.push(FacetModalRow::BackToFilters);
        if !active_vals.is_empty() {
            rows.push(FacetModalRow::ClearFacet(if is_tags {
                "Clear Selected Tags"
            } else {
                "Clear Selected Genres"
            }));
        }
        if available.is_empty() {
            rows.push(FacetModalRow::Placeholder(if self.filters_loading {
                "Loading..."
            } else if is_tags {
                "No tags available"
            } else {
                "No genres available"
            }));
        } else {
            for value in available {
                let selected = active_vals.iter().any(|x| x.eq_ignore_ascii_case(&value));
                rows.push(FacetModalRow::ToggleValue { value, selected });
            }
        }
        rows
    }

    fn ensure_filters_loaded(&mut self) -> Vec<AppAction> {
        if self.filters_loaded || self.filters_loading {
            return Vec::new();
        }
        self.filters_loading = true;
        vec![AppAction::LoadLibraryFilters {
            parent_id: self.query.parent_id.clone(),
            include_item_types: self.query.include_item_types.clone(),
        }]
    }

    fn handle_modal_input(
        &mut self,
        modal: ActiveLibraryModal,
        event: &InputEvent,
    ) -> Vec<AppAction> {
        let total_rows = match modal {
            ActiveLibraryModal::SortPicker { .. } => SORT_OPTIONS.len(),
            ActiveLibraryModal::FilterPicker { .. } => self.build_filter_modal_rows().len(),
            ActiveLibraryModal::GenrePicker { .. } => self.build_facet_modal_rows(false).len(),
            ActiveLibraryModal::TagPicker { .. } => self.build_facet_modal_rows(true).len(),
            ActiveLibraryModal::CardContext { item_index, .. } => self
                .store
                .get(item_index)
                .map_or(0, |it| CardContextAction::for_item(it).len()),
        };
        if total_rows == 0 {
            self.modal = None;
            return Vec::new();
        }

        let (focused_row, scroll_row) = match modal {
            ActiveLibraryModal::SortPicker { focused_row }
            | ActiveLibraryModal::FilterPicker { focused_row }
            | ActiveLibraryModal::CardContext { focused_row, .. } => {
                sync_modal_window(focused_row, 0, total_rows, MAX_MODAL_VISIBLE_ROWS)
            }
            ActiveLibraryModal::GenrePicker {
                focused_row,
                scroll_row,
            }
            | ActiveLibraryModal::TagPicker {
                focused_row,
                scroll_row,
            } => sync_modal_window(focused_row, scroll_row, total_rows, MAX_MODAL_VISIBLE_ROWS),
        };
        let visible_rows = (total_rows - scroll_row).min(MAX_MODAL_VISIBLE_ROWS);
        let row_rects = Self::modal_row_rects(visible_rows);

        let rebuild = |row: usize, base: usize| {
            let (r, b) = sync_modal_window(row, base, total_rows, MAX_MODAL_VISIBLE_ROWS);
            match modal {
                ActiveLibraryModal::SortPicker { .. } => {
                    ActiveLibraryModal::SortPicker { focused_row: r }
                }
                ActiveLibraryModal::FilterPicker { .. } => {
                    ActiveLibraryModal::FilterPicker { focused_row: r }
                }
                ActiveLibraryModal::GenrePicker { .. } => ActiveLibraryModal::GenrePicker {
                    focused_row: r,
                    scroll_row: b,
                },
                ActiveLibraryModal::TagPicker { .. } => ActiveLibraryModal::TagPicker {
                    focused_row: r,
                    scroll_row: b,
                },
                ActiveLibraryModal::CardContext { item_index, .. } => {
                    ActiveLibraryModal::CardContext {
                        item_index,
                        focused_row: r,
                    }
                }
            }
        };

        match event {
            InputEvent::KeyDown { key, .. } => match key {
                KeyCode::Back => {
                    self.modal = match modal {
                        ActiveLibraryModal::GenrePicker { .. } => {
                            Some(ActiveLibraryModal::FilterPicker {
                                focused_row: FILTER_OPTIONS.len(),
                            })
                        }
                        ActiveLibraryModal::TagPicker { .. } => {
                            Some(ActiveLibraryModal::FilterPicker {
                                focused_row: FILTER_OPTIONS.len() + 1,
                            })
                        }
                        _ => None,
                    };
                    Vec::new()
                }
                KeyCode::Menu if matches!(modal, ActiveLibraryModal::CardContext { .. }) => {
                    self.modal = None;
                    Vec::new()
                }
                KeyCode::Up => {
                    self.modal = Some(rebuild(focused_row.saturating_sub(1), scroll_row));
                    Vec::new()
                }
                KeyCode::Down => {
                    self.modal = Some(rebuild((focused_row + 1).min(total_rows - 1), scroll_row));
                    Vec::new()
                }
                KeyCode::PageUp | KeyCode::ChannelUp => {
                    self.modal = Some(rebuild(
                        focused_row.saturating_sub(MAX_MODAL_VISIBLE_ROWS),
                        scroll_row,
                    ));
                    Vec::new()
                }
                KeyCode::PageDown | KeyCode::ChannelDown => {
                    self.modal = Some(rebuild(
                        (focused_row + MAX_MODAL_VISIBLE_ROWS).min(total_rows - 1),
                        scroll_row,
                    ));
                    Vec::new()
                }
                KeyCode::Ok => self.activate_modal_row(modal, focused_row, scroll_row),
                _ => {
                    self.modal = Some(rebuild(focused_row, scroll_row));
                    Vec::new()
                }
            },
            InputEvent::PointerMove { x, y, .. } => {
                let next_row = row_rects
                    .iter()
                    .position(|r| r.contains(*x, *y))
                    .map_or(focused_row, |i| scroll_row + i);
                self.modal = Some(rebuild(next_row, scroll_row));
                Vec::new()
            }
            InputEvent::PointerWheel { delta_y, .. } if total_rows > MAX_MODAL_VISIBLE_ROWS => {
                let max_scroll = total_rows - MAX_MODAL_VISIBLE_ROWS;
                let step = if *delta_y < -0.01 {
                    1isize
                } else if *delta_y > 0.01 {
                    -1isize
                } else {
                    0isize
                };
                let next_base =
                    ((scroll_row as isize) + step).clamp(0, max_scroll as isize) as usize;
                let next_focus = focused_row.clamp(
                    next_base,
                    (next_base + MAX_MODAL_VISIBLE_ROWS - 1).min(total_rows - 1),
                );
                self.modal = Some(rebuild(next_focus, next_base));
                Vec::new()
            }
            InputEvent::PointerDown {
                x,
                y,
                button: PointerButton::Primary,
            } => {
                if let Some(i) = row_rects.iter().position(|r| r.contains(*x, *y)) {
                    self.activate_modal_row(modal, scroll_row + i, scroll_row)
                } else {
                    self.modal = None;
                    Vec::new()
                }
            }
            InputEvent::PointerDown {
                button: PointerButton::Secondary,
                ..
            } => {
                self.modal = None;
                Vec::new()
            }
            _ => {
                self.modal = Some(rebuild(focused_row, scroll_row));
                Vec::new()
            }
        }
    }

    fn activate_modal_row(
        &mut self,
        modal: ActiveLibraryModal,
        row: usize,
        scroll_row: usize,
    ) -> Vec<AppAction> {
        match modal {
            ActiveLibraryModal::SortPicker { .. } => {
                let selected = SORT_OPTIONS[row.min(SORT_OPTIONS.len() - 1)].0;
                self.modal = None;
                if selected == SortField::Random {
                    self.query.sort_by = SortField::Random;
                    return self.reload_query_from_top();
                }
                if self.query.sort_by != selected {
                    self.query.sort_by = selected;
                    self.query.sort_order = match selected {
                        SortField::DateCreated
                        | SortField::PremiereDate
                        | SortField::CommunityRating
                        | SortField::CriticRating
                        | SortField::PlayCount => SortOrder::Descending,
                        SortField::SortName | SortField::Runtime | SortField::Random => {
                            SortOrder::Ascending
                        }
                    };
                    self.reload_query_from_top()
                } else {
                    Vec::new()
                }
            }
            ActiveLibraryModal::FilterPicker { .. } => {
                let rows = self.build_filter_modal_rows();
                let Some(chosen) = rows.get(row) else {
                    self.modal = None;
                    return Vec::new();
                };
                match chosen {
                    FilterModalRow::ToggleItemFilter(f, _, _) => {
                        if let Some(pos) = self.query.filters.iter().position(|x| x == f) {
                            self.query.filters.remove(pos);
                        } else {
                            if *f == ItemFilter::IsPlayed {
                                self.query.filters.retain(|x| *x != ItemFilter::IsUnplayed);
                            } else if *f == ItemFilter::IsUnplayed {
                                self.query.filters.retain(|x| *x != ItemFilter::IsPlayed);
                            }
                            self.query.filters.push(*f);
                        }
                        self.sanitize_toolbar_focus();
                        self.modal = Some(ActiveLibraryModal::FilterPicker { focused_row: row });
                        self.reload_query_from_top()
                    }
                    FilterModalRow::OpenGenres(_, _) => {
                        self.modal = Some(ActiveLibraryModal::GenrePicker {
                            focused_row: 0,
                            scroll_row: 0,
                        });
                        self.ensure_filters_loaded()
                    }
                    FilterModalRow::OpenTags(_, _) => {
                        self.modal = Some(ActiveLibraryModal::TagPicker {
                            focused_row: 0,
                            scroll_row: 0,
                        });
                        self.ensure_filters_loaded()
                    }
                    FilterModalRow::ClearAlpha(_) => {
                        self.query.name_starts_with = None;
                        self.sanitize_toolbar_focus();
                        let next_len = self.build_filter_modal_rows().len();
                        self.modal = Some(ActiveLibraryModal::FilterPicker {
                            focused_row: row.min(next_len.saturating_sub(1)),
                        });
                        self.reload_query_from_top()
                    }
                    FilterModalRow::ClearAll => {
                        self.modal = None;
                        self.clear_all_filters()
                    }
                    FilterModalRow::Done => {
                        self.modal = None;
                        Vec::new()
                    }
                }
            }
            ActiveLibraryModal::GenrePicker { .. } | ActiveLibraryModal::TagPicker { .. } => {
                let is_tags = matches!(modal, ActiveLibraryModal::TagPicker { .. });
                let rows = self.build_facet_modal_rows(is_tags);
                let Some(chosen) = rows.get(row) else {
                    self.modal = None;
                    return Vec::new();
                };
                match chosen {
                    FacetModalRow::BackToFilters => {
                        self.modal = Some(ActiveLibraryModal::FilterPicker {
                            focused_row: FILTER_OPTIONS.len() + usize::from(is_tags),
                        });
                        Vec::new()
                    }
                    FacetModalRow::ClearFacet(_) => {
                        if is_tags {
                            self.query.tags.clear();
                        } else {
                            self.query.genres.clear();
                        }
                        self.sanitize_toolbar_focus();
                        self.modal = Some(if is_tags {
                            ActiveLibraryModal::TagPicker {
                                focused_row: 0,
                                scroll_row: 0,
                            }
                        } else {
                            ActiveLibraryModal::GenrePicker {
                                focused_row: 0,
                                scroll_row: 0,
                            }
                        });
                        self.reload_query_from_top()
                    }
                    FacetModalRow::ToggleValue { value, .. } => {
                        let target_vec = if is_tags {
                            &mut self.query.tags
                        } else {
                            &mut self.query.genres
                        };
                        if let Some(pos) = target_vec
                            .iter()
                            .position(|x| x.eq_ignore_ascii_case(value))
                        {
                            target_vec.remove(pos);
                        } else {
                            target_vec.push(value.clone());
                        }
                        self.sanitize_toolbar_focus();
                        let next_total = self.build_facet_modal_rows(is_tags).len();
                        let (r, b) =
                            sync_modal_window(row, scroll_row, next_total, MAX_MODAL_VISIBLE_ROWS);
                        self.modal = Some(if is_tags {
                            ActiveLibraryModal::TagPicker {
                                focused_row: r,
                                scroll_row: b,
                            }
                        } else {
                            ActiveLibraryModal::GenrePicker {
                                focused_row: r,
                                scroll_row: b,
                            }
                        });
                        self.reload_query_from_top()
                    }
                    FacetModalRow::Placeholder(_) => {
                        self.modal = Some(modal);
                        Vec::new()
                    }
                }
            }
            ActiveLibraryModal::CardContext { item_index, .. } => {
                self.modal = None;
                self.execute_card_context_row(item_index, row)
            }
        }
    }

    fn execute_card_context_row(&mut self, item_index: u32, row: usize) -> Vec<AppAction> {
        let Some(item) = self.store.get(item_index).cloned() else {
            return Vec::new();
        };
        let actions = CardContextAction::for_item(&item);
        let Some(chosen) = actions.get(row) else {
            return Vec::new();
        };
        match chosen {
            CardContextAction::Play => {
                if item.is_playable() {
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
                } else if item.is_playable_container() {
                    vec![AppAction::StartPlayback {
                        item_id: item.id,
                        media_source_id: None,
                        start_position_ms: None,
                        audio_stream_index: None,
                        subtitle_stream_index: None,
                    }]
                } else if item.is_browsable_container() {
                    vec![AppAction::OpenLibrary {
                        view: item.to_library_view(),
                    }]
                } else {
                    vec![AppAction::OpenItemDetail { item_id: item.id }]
                }
            }
            CardContextAction::PlayFromBeginning => vec![AppAction::StartPlayback {
                item_id: item.id,
                media_source_id: None,
                start_position_ms: Some(0),
                audio_stream_index: None,
                subtitle_stream_index: None,
            }],
            CardContextAction::Open => {
                if item.is_browsable_container() {
                    vec![AppAction::OpenLibrary {
                        view: item.to_library_view(),
                    }]
                } else {
                    vec![AppAction::OpenItemDetail { item_id: item.id }]
                }
            }
            CardContextAction::GoToSeries { series_id } => vec![AppAction::OpenItemDetail {
                item_id: series_id.clone(),
            }],
            CardContextAction::TogglePlayed { next_played } => {
                let next = *next_played;
                if let Some(slot) = self.store.get_mut_by_id(&item.id) {
                    slot.user_data.played = next;
                }
                vec![AppAction::SetPlayed {
                    item_id: item.id,
                    played: next,
                }]
            }
            CardContextAction::ToggleFavorite { next_favorite } => {
                let next = *next_favorite;
                if let Some(slot) = self.store.get_mut_by_id(&item.id) {
                    slot.user_data.is_favorite = next;
                }
                vec![AppAction::SetFavorite {
                    item_id: item.id,
                    favorite: next,
                }]
            }
        }
    }

    fn activate_toolbar_button(&mut self, btn: ToolbarButton) -> Vec<AppAction> {
        match btn {
            ToolbarButton::ClearFilter => self.clear_all_filters(),
            ToolbarButton::PlayAll => self
                .store
                .get(0)
                .map(|first| {
                    if first.is_playable() {
                        vec![AppAction::StartPlayback {
                            item_id: first.id.clone(),
                            media_source_id: None,
                            start_position_ms: Some(0),
                            audio_stream_index: None,
                            subtitle_stream_index: None,
                        }]
                    } else if first.is_playable_container() {
                        vec![AppAction::StartPlayback {
                            item_id: first.id.clone(),
                            media_source_id: None,
                            start_position_ms: None,
                            audio_stream_index: None,
                            subtitle_stream_index: None,
                        }]
                    } else if first.is_browsable_container() {
                        vec![AppAction::OpenLibrary {
                            view: first.to_library_view(),
                        }]
                    } else {
                        vec![AppAction::OpenItemDetail {
                            item_id: first.id.clone(),
                        }]
                    }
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
                self.ensure_filters_loaded()
            }
        }
    }

    fn activate_alpha_symbol(&mut self, rail_idx: usize) -> Vec<AppAction> {
        let sym = ALPHA_RAIL_SYMBOLS[rail_idx.min(ALPHA_RAIL_SYMBOLS.len() - 1)];
        if self.query.name_starts_with.as_deref() == Some(sym) {
            self.query.name_starts_with = None;
        } else {
            self.query.name_starts_with = Some(sym.to_string());
            if self.query.sort_by == SortField::Random {
                self.query.sort_by = SortField::SortName;
                self.query.sort_order = SortOrder::Ascending;
            }
        }
        self.sanitize_toolbar_focus();
        self.reload_query_from_top()
    }

    fn activate_grid_item(&mut self, play_immediately: bool) -> Vec<AppAction> {
        let Some(item) = self.store.get(self.focused_index).cloned() else {
            return Vec::new();
        };
        if play_immediately {
            if item.is_playable() {
                return vec![AppAction::StartPlayback {
                    item_id: item.id.clone(),
                    media_source_id: None,
                    start_position_ms: Some(if item.is_resumable() {
                        item.resume_position_ms()
                    } else {
                        0
                    }),
                    audio_stream_index: None,
                    subtitle_stream_index: None,
                }];
            }
            if item.is_playable_container() {
                return vec![AppAction::StartPlayback {
                    item_id: item.id,
                    media_source_id: None,
                    start_position_ms: None,
                    audio_stream_index: None,
                    subtitle_stream_index: None,
                }];
            }
        }
        if item.is_browsable_container() {
            vec![AppAction::OpenLibrary {
                view: item.to_library_view(),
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
            InputEvent::PointerDown {
                x,
                y,
                button: PointerButton::Secondary,
            } => {
                if let Some(idx) = self.item_index_at_point(*x, *y) {
                    self.zone = LibraryFocusZone::Grid;
                    self.focused_index = idx;
                    if self.store.get(idx).is_some() {
                        self.modal = Some(ActiveLibraryModal::CardContext {
                            item_index: idx,
                            focused_row: 0,
                        });
                    }
                }
                return LibraryInputResult::default();
            }
            InputEvent::PointerWheel { delta_y, .. } => {
                if delta_y.abs() > 0.01 {
                    let max_sy = (self.total_document_height() - LOGICAL_HEIGHT).max(0.0);
                    self.target_scroll_y =
                        (self.target_scroll_y - delta_y * 160.0).clamp(0.0, max_sy);
                    if self.target_scroll_y > HEADER_HEIGHT + 60.0
                        && self.store.len() > 0
                        && matches!(
                            self.zone,
                            LibraryFocusZone::Header | LibraryFocusZone::Toolbar(_)
                        )
                    {
                        self.zone = LibraryFocusZone::Grid;
                    }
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
                if self.query.name_starts_with.is_some() {
                    self.query.name_starts_with = None;
                    self.sanitize_toolbar_focus();
                    res.actions = self.reload_query_from_top();
                } else {
                    res.signal = Some(LibraryNavSignal::NavigateBack);
                }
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
                let buttons = self.active_toolbar_buttons();
                let pos = buttons.iter().position(|b| *b == cur_btn).unwrap_or(0);
                match key {
                    KeyCode::Left if pos > 0 => {
                        self.zone = LibraryFocusZone::Toolbar(buttons[pos - 1]);
                        self.control_focus_anim = 0.3;
                    }
                    KeyCode::Right => {
                        self.zone = if pos + 1 < buttons.len() {
                            LibraryFocusZone::Toolbar(buttons[pos + 1])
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
                        self.control_focus_anim = 0.35;
                    } else {
                        self.zone = LibraryFocusZone::Header;
                        self.target_scroll_y = 0.0;
                    }
                }
                KeyCode::Down if idx + 1 < ALPHA_RAIL_SYMBOLS.len() => {
                    self.zone = LibraryFocusZone::AlphaRail(idx + 1);
                    self.control_focus_anim = 0.35;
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
                    KeyCode::Menu | KeyCode::Red | KeyCode::Blue | KeyCode::Info
                        if self.store.get(self.focused_index).is_some() =>
                    {
                        self.modal = Some(ActiveLibraryModal::CardContext {
                            item_index: self.focused_index,
                            focused_row: 0,
                        });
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

    fn grid_primary_label(item: &MediaItem) -> &str {
        if matches!(item.kind, MediaItemKind::Episode | MediaItemKind::Season) {
            if let Some(series) = non_empty_tag(item.series_name.as_deref()) {
                return series;
            }
        }
        &item.name
    }

    fn grid_secondary_label(item: &MediaItem) -> Option<String> {
        if item.kind == MediaItemKind::Episode {
            let ep_code = item.episode_code();
            let ep_title = item.name.trim();
            let has_series = non_empty_tag(item.series_name.as_deref()).is_some();
            return match (ep_code, ep_title) {
                (Some(code), name) if !name.is_empty() => Some(format!("{code} - {name}")),
                (Some(code), _) => Some(code),
                (None, name) if has_series && !name.is_empty() => Some(name.to_string()),
                _ => item.production_year.map(|y| y.to_string()),
            };
        }
        if item.kind == MediaItemKind::Series {
            if let Some(lbl) = item.year_range_label() {
                return Some(lbl);
            }
        }
        if item.is_browsable_container() {
            if let Some(count) = item
                .child_count
                .or(item.recursive_item_count)
                .filter(|&n| n > 0)
            {
                return Some(if count == 1 {
                    "1 item".to_string()
                } else {
                    format!("{count} items")
                });
            }
        }
        item.production_year
            .map(|y| y.to_string())
            .or_else(|| item.episode_code())
    }

    pub fn render(&self, canvas: &mut dyn ScreenCanvas) {
        let full = UiRect::new(0.0, 0.0, LOGICAL_WIDTH, LOGICAL_HEIGHT);
        canvas.draw_quad(full, QuadStyle::solid(TvColors::BG_CANVAS, 0.0));

        let scrolling = self.is_scrolling();
        let vis_rows = self.visible_row_range();
        let total = self.store.len();
        let range_str = if total == 0 {
            if self.is_loading {
                "Loading items...".to_string()
            } else {
                "0 items".to_string()
            }
        } else {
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

        let toolbar_y = HEADER_HEIGHT + 14.0 - self.scroll_y;
        if toolbar_y > -60.0 {
            let toolbar = self.toolbar_rects();
            for (btn, _, rect) in &toolbar {
                let focused = self.modal.is_none() && self.zone == LibraryFocusZone::Toolbar(*btn);
                let f_prog = if focused {
                    self.control_focus_anim
                } else {
                    0.0
                };
                let eased = ease_out_cubic(f_prog);
                let draw_rect = rect.scaled_from_center(1.0 + 0.03 * eased);
                let is_clear_pill = *btn == ToolbarButton::ClearFilter;
                let has_active_badge = *btn == ToolbarButton::Filter && self.has_active_filters();
                let base_bg = if is_clear_pill {
                    TvColors::ACCENT_DARK.with_alpha(0.55)
                } else if has_active_badge {
                    TvColors::BG_RAISED_BUTTON.lerp(TvColors::ACCENT_DARK, 0.35)
                } else {
                    TvColors::BG_RAISED_BUTTON
                };
                let fill = base_bg.lerp(TvColors::ACCENT, eased);
                let mut style = QuadStyle::solid(fill, 23.0);
                if is_clear_pill && eased <= 0.01 {
                    style = style.with_border(1.5, TvColors::ACCENT.with_alpha(0.75));
                }
                if !scrolling && eased > 0.01 {
                    style = style.with_shadow(6.0 * eased, TvColors::ACCENT.with_alpha(0.25));
                }
                canvas.draw_quad(draw_rect, style);
            }

            canvas.draw_text(
                (HEADER_SIDE_PADDING, toolbar_y + 11.0),
                &range_str,
                TextStyle::new(18.5, TvColors::TEXT_SECONDARY, FontWeight::Medium),
            );
            for (btn, label, rect) in &toolbar {
                let focused = self.modal.is_none() && self.zone == LibraryFocusZone::Toolbar(*btn);
                let eased = ease_out_cubic(if focused {
                    self.control_focus_anim
                } else {
                    0.0
                });
                let draw_rect = rect.scaled_from_center(1.0 + 0.03 * eased);
                let fg = TvColors::TEXT_PRIMARY.lerp(TvColors::ACCENT_CONTRAST, eased);
                let (cx, cy) = draw_rect.center();
                canvas.draw_text(
                    (cx, cy - 11.5),
                    label,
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

        if vis_rows.is_empty() {
            if self.is_loading {
                let skeleton_count = (self.columns() * 2) as u32;
                for idx in 0..skeleton_count {
                    let img_rect = self.card_image_rect(idx);
                    if img_rect.y > LOGICAL_HEIGHT {
                        break;
                    }
                    canvas.draw_quad(img_rect, QuadStyle::solid(TvColors::BG_CARD, 4.0));
                    canvas.draw_quad(
                        UiRect::new(
                            img_rect.x,
                            img_rect.bottom() + 10.0,
                            img_rect.w * 0.72,
                            14.0,
                        ),
                        QuadStyle::solid(TvColors::BG_PAPER, 4.0),
                    );
                }
                self.render_alpha_rail_backgrounds(canvas, scrolling);
                self.render_alpha_rail_labels(canvas);
            } else {
                self.render_alpha_rail_backgrounds(canvas, scrolling);
                let empty_msg = if self.has_active_filters() {
                    "No items match the active filter."
                } else {
                    "This library is empty."
                };
                canvas.draw_text(
                    (LOGICAL_WIDTH * 0.5, LOGICAL_HEIGHT * 0.5 - 16.0),
                    empty_msg,
                    TextStyle::new(22.0, TvColors::TEXT_SECONDARY, FontWeight::Regular)
                        .with_align(TextAlign::Center),
                );
                self.render_alpha_rail_labels(canvas);
            }
        } else {
            let cols = self.columns();
            let start_idx = (vis_rows.start * cols) as u32;
            let end_idx = ((vis_rows.end * cols) as u32).min(total);

            let mut ordered_slots: Vec<(u32, f32)> =
                Vec::with_capacity((end_idx.saturating_sub(start_idx)) as usize);
            let mut deferred_focused: Option<(u32, f32)> = None;
            for idx in start_idx..end_idx {
                if self.modal.is_none()
                    && self.zone == LibraryFocusZone::Grid
                    && idx == self.focused_index
                {
                    deferred_focused = Some((idx, self.focused_card_anim));
                } else {
                    ordered_slots.push((idx, 0.0));
                }
            }
            if let Some(focused_slot) = deferred_focused {
                ordered_slots.push(focused_slot);
            }

            let artworks: Vec<Option<String>> = ordered_slots
                .iter()
                .map(|&(idx, _)| {
                    self.store
                        .get(idx)
                        .and_then(|item| Self::item_artwork(item, self.aspect))
                        .map(|(k, _, _, _, _)| k)
                })
                .collect();
            let secondaries: Vec<Option<String>> = ordered_slots
                .iter()
                .map(|&(idx, _)| self.store.get(idx).and_then(Self::grid_secondary_label))
                .collect();

            // Pass 1A: SDF card backing surfaces and unloaded skeleton placeholders.
            for (slot_pos, &(idx, f_prog)) in ordered_slots.iter().enumerate() {
                let img_rect = self.card_image_rect(idx);
                if let Some(item) = self.store.get(idx) {
                    let spec = MediaCardSpec {
                        image_rect: img_rect,
                        aspect: self.aspect,
                        image_cache_key: artworks[slot_pos].as_deref(),
                        fallback_seed: &item.id,
                        primary_text: Self::grid_primary_label(item),
                        secondary_text: secondaries[slot_pos].as_deref(),
                        progress_ratio: item.progress_ratio(),
                        played: item.user_data.played,
                        unplayed_count: matches!(
                            item.kind,
                            MediaItemKind::Series | MediaItemKind::Season
                        )
                        .then_some(item.user_data.unplayed_item_count)
                        .flatten(),
                        focus_progress: f_prog,
                        overlay_center_label: false,
                    };
                    paint_media_card_pass(canvas, &spec, CardPass::FallbackSurface);
                } else {
                    let draw_rect =
                        img_rect.scaled_from_center(1.0 + 0.05 * ease_out_cubic(f_prog));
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

            // Pass 1B: Resident poster textures without shader ping-pong.
            for (slot_pos, &(idx, f_prog)) in ordered_slots.iter().enumerate() {
                let Some(item) = self.store.get(idx) else {
                    continue;
                };
                if artworks[slot_pos].is_none() {
                    continue;
                }
                let spec = MediaCardSpec {
                    image_rect: self.card_image_rect(idx),
                    aspect: self.aspect,
                    image_cache_key: artworks[slot_pos].as_deref(),
                    fallback_seed: &item.id,
                    primary_text: Self::grid_primary_label(item),
                    secondary_text: secondaries[slot_pos].as_deref(),
                    progress_ratio: 0.0,
                    played: false,
                    unplayed_count: None,
                    focus_progress: f_prog,
                    overlay_center_label: false,
                };
                paint_media_card_pass(canvas, &spec, CardPass::Poster);
            }

            // Pass 2: All SDF overlays, focus rings, sticky counter pill, and AlphaRail pills.
            for (slot_pos, &(idx, f_prog)) in ordered_slots.iter().enumerate() {
                let img_rect = self.card_image_rect(idx);
                if let Some(item) = self.store.get(idx) {
                    let spec = MediaCardSpec {
                        image_rect: img_rect,
                        aspect: self.aspect,
                        image_cache_key: artworks[slot_pos].as_deref(),
                        fallback_seed: &item.id,
                        primary_text: Self::grid_primary_label(item),
                        secondary_text: secondaries[slot_pos].as_deref(),
                        progress_ratio: item.progress_ratio(),
                        played: item.user_data.played,
                        unplayed_count: matches!(
                            item.kind,
                            MediaItemKind::Series | MediaItemKind::Season
                        )
                        .then_some(item.user_data.unplayed_item_count)
                        .flatten(),
                        focus_progress: f_prog,
                        overlay_center_label: false,
                    };
                    paint_media_card_layer(canvas, &spec, MediaCardLayer::ChromeAndBadges);
                } else if f_prog > 0.01 {
                    let draw_rect =
                        img_rect.scaled_from_center(1.0 + 0.05 * ease_out_cubic(f_prog));
                    canvas.draw_quad(
                        draw_rect.expand(5.0, 5.0),
                        QuadStyle::solid(UiColor::TRANSPARENT, 12.0)
                            .with_border(3.5, TvColors::ACCENT.with_alpha(f_prog)),
                    );
                }
            }
            let floating_counter = if toolbar_y <= -60.0 && total > 0 {
                let text_w = canvas.measure_text(&range_str, 16.5, FontWeight::Medium);
                let pill = UiRect::new(
                    LOGICAL_WIDTH - 64.0 - text_w - 28.0,
                    20.0,
                    text_w + 28.0,
                    34.0,
                );
                canvas.draw_quad(
                    pill,
                    QuadStyle::solid(TvColors::BG_SURFACE.with_alpha(0.88), 17.0)
                        .with_border(1.0, TvColors::DIVIDER),
                );
                Some(pill)
            } else {
                None
            };
            self.render_alpha_rail_backgrounds(canvas, scrolling);

            // Pass 3: Single glyph-atlas batch for all card labels, badges, and AlphaRail A-Z.
            for (slot_pos, &(idx, f_prog)) in ordered_slots.iter().enumerate() {
                let Some(item) = self.store.get(idx) else {
                    continue;
                };
                let spec = MediaCardSpec {
                    image_rect: self.card_image_rect(idx),
                    aspect: self.aspect,
                    image_cache_key: artworks[slot_pos].as_deref(),
                    fallback_seed: &item.id,
                    primary_text: Self::grid_primary_label(item),
                    secondary_text: secondaries[slot_pos].as_deref(),
                    progress_ratio: item.progress_ratio(),
                    played: item.user_data.played,
                    unplayed_count: matches!(
                        item.kind,
                        MediaItemKind::Series | MediaItemKind::Season
                    )
                    .then_some(item.user_data.unplayed_item_count)
                    .flatten(),
                    focus_progress: f_prog,
                    overlay_center_label: false,
                };
                paint_media_card_layer(canvas, &spec, MediaCardLayer::Labels);
            }
            if let Some(pill) = floating_counter {
                let (cx, cy) = pill.center();
                canvas.draw_text(
                    (cx, cy - 10.0),
                    &range_str,
                    TextStyle::new(16.5, TvColors::TEXT_SECONDARY, FontWeight::Medium)
                        .with_align(TextAlign::Center),
                );
            }
            self.render_alpha_rail_labels(canvas);
        }

        self.header.render(
            canvas,
            -self.scroll_y,
            self.modal.is_none() && self.zone == LibraryFocusZone::Header,
        );
        if let Some(modal) = self.modal {
            self.render_modal(canvas, modal);
        }
    }

    fn render_alpha_rail_backgrounds(&self, canvas: &mut dyn ScreenCanvas, suppress_shadow: bool) {
        let rects = self.alpha_rail_rects();
        let active_sym = self.query.name_starts_with.as_deref();

        for (i, (sym, rect)) in ALPHA_RAIL_SYMBOLS.iter().zip(rects.iter()).enumerate() {
            let is_focused = self.modal.is_none() && self.zone == LibraryFocusZone::AlphaRail(i);
            let is_active = active_sym == Some(*sym);

            if is_focused {
                let mut style = QuadStyle::solid(TvColors::ACCENT, 14.0);
                if !suppress_shadow {
                    style = style.with_shadow(6.0, TvColors::ACCENT.with_alpha(0.35));
                }
                canvas.draw_quad(rect.inset(1.0, 1.0), style);
            } else if is_active {
                canvas.draw_quad(
                    rect.inset(2.0, 2.0),
                    QuadStyle::solid(TvColors::ICON_HALO, 12.0),
                );
            }
        }
    }

    fn render_alpha_rail_labels(&self, canvas: &mut dyn ScreenCanvas) {
        let rects = self.alpha_rail_rects();
        let active_sym = self.query.name_starts_with.as_deref();

        for (i, (sym, rect)) in ALPHA_RAIL_SYMBOLS.iter().zip(rects.iter()).enumerate() {
            let is_focused = self.modal.is_none() && self.zone == LibraryFocusZone::AlphaRail(i);
            let is_active = active_sym == Some(*sym);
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
                let rows: Vec<(&str, bool)> = SORT_OPTIONS
                    .iter()
                    .map(|&(field, label)| (label, field == self.query.sort_by))
                    .collect();
                let f_row = focused_row.min(rows.len().saturating_sub(1));
                Self::render_picker_sheet(canvas, "Sort By", &rows, f_row, None);
            }
            ActiveLibraryModal::FilterPicker { focused_row } => {
                let model_rows = self.build_filter_modal_rows();
                let rows: Vec<(&str, bool)> = model_rows
                    .iter()
                    .map(|r| match r {
                        FilterModalRow::ToggleItemFilter(_, lbl, on) => (*lbl, *on),
                        FilterModalRow::OpenGenres(lbl, on) | FilterModalRow::OpenTags(lbl, on) => {
                            (lbl.as_str(), *on)
                        }
                        FilterModalRow::ClearAlpha(lbl) => (lbl.as_str(), true),
                        FilterModalRow::ClearAll => ("Clear All Filters", false),
                        FilterModalRow::Done => ("Done", false),
                    })
                    .collect();
                let (f_row, s_row) =
                    sync_modal_window(focused_row, 0, rows.len(), MAX_MODAL_VISIBLE_ROWS);
                let end = (s_row + MAX_MODAL_VISIBLE_ROWS).min(rows.len());
                let scroll_meta =
                    (rows.len() > MAX_MODAL_VISIBLE_ROWS).then_some((s_row, rows.len()));
                Self::render_picker_sheet(
                    canvas,
                    "Filters",
                    &rows[s_row..end],
                    f_row.saturating_sub(s_row),
                    scroll_meta,
                );
            }
            ActiveLibraryModal::GenrePicker {
                focused_row,
                scroll_row,
            }
            | ActiveLibraryModal::TagPicker {
                focused_row,
                scroll_row,
            } => {
                let is_tags = matches!(modal, ActiveLibraryModal::TagPicker { .. });
                let model_rows = self.build_facet_modal_rows(is_tags);
                let rows: Vec<(&str, bool)> = model_rows
                    .iter()
                    .map(|r| match r {
                        FacetModalRow::BackToFilters => ("Back to Filters", false),
                        FacetModalRow::ClearFacet(lbl) => (*lbl, false),
                        FacetModalRow::ToggleValue { value, selected } => {
                            (value.as_str(), *selected)
                        }
                        FacetModalRow::Placeholder(lbl) => (*lbl, false),
                    })
                    .collect();
                let (f_row, s_row) =
                    sync_modal_window(focused_row, scroll_row, rows.len(), MAX_MODAL_VISIBLE_ROWS);
                let end = (s_row + MAX_MODAL_VISIBLE_ROWS).min(rows.len());
                let scroll_meta =
                    (rows.len() > MAX_MODAL_VISIBLE_ROWS).then_some((s_row, rows.len()));
                let title = if is_tags {
                    "Filter by Tag"
                } else {
                    "Filter by Genre"
                };
                Self::render_picker_sheet(
                    canvas,
                    title,
                    &rows[s_row..end],
                    f_row.saturating_sub(s_row),
                    scroll_meta,
                );
            }
            ActiveLibraryModal::CardContext {
                item_index,
                focused_row,
            } => {
                if let Some(item) = self.store.get(item_index) {
                    let actions = CardContextAction::for_item(item);
                    let rows: Vec<(&str, bool)> = actions
                        .iter()
                        .map(|a| a.label_and_checked(&item.kind))
                        .collect();
                    let f_row = focused_row.min(rows.len().saturating_sub(1));
                    Self::render_picker_sheet(canvas, &item.name, &rows, f_row, None);
                }
            }
        }
    }

    fn render_picker_sheet(
        canvas: &mut dyn ScreenCanvas,
        title: &str,
        rows_data: &[(&str, bool)],
        focused_row: usize,
        scroll_meta: Option<(usize, usize)>,
    ) {
        let row_count = rows_data.len();
        if row_count == 0 {
            return;
        }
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

        for (i, rect) in row_rects.iter().enumerate() {
            let is_focused = i == focused_row;
            let (_, checked) = rows_data[i];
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

        if let Some((scroll_row, total_rows)) = scroll_meta {
            let track_y = row_rects[0].y;
            let track_h = row_rects[row_count - 1].bottom() - track_y;
            let track_x = sheet.right() - 14.0;
            canvas.draw_quad(
                UiRect::new(track_x, track_y, 4.0, track_h),
                QuadStyle::solid(TvColors::DIVIDER, 2.0),
            );
            let thumb_h = ((row_count as f32 / total_rows.max(1) as f32) * track_h).max(28.0);
            let max_scroll = total_rows.saturating_sub(row_count).max(1) as f32;
            let thumb_y = track_y + (scroll_row as f32 / max_scroll) * (track_h - thumb_h);
            canvas.draw_quad(
                UiRect::new(track_x, thumb_y, 4.0, thumb_h),
                QuadStyle::solid(TvColors::ACCENT, 2.0),
            );
        }

        canvas.draw_text(
            (sheet.x + 32.0, sheet.y + 28.0),
            title,
            TextStyle::new(26.0, TvColors::TEXT_PRIMARY, FontWeight::Bold)
                .with_max_width(sheet.w - 64.0),
        );
        for (i, rect) in row_rects.iter().enumerate() {
            let is_focused = i == focused_row;
            let (label, checked) = rows_data[i];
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
                )
                .with_max_width(rect.w - 56.0),
            );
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

    #[test]
    fn library_batches_grid_into_three_layers_and_tracks_scroll_animation() {
        use super::super::keyboard::DrawCommand;

        let mut screen = LibraryScreen::new(LibraryView {
            id: "lib-batch".to_string(),
            name: "Shows".to_string(),
            collection_type: CollectionType::TvShows,
            ..Default::default()
        });
        let items: Vec<MediaItem> = (0..24)
            .map(|i| MediaItem {
                id: format!("ser-{i}"),
                name: format!("Show {i}"),
                kind: MediaItemKind::Series,
                production_year: Some(2025),
                primary_image_tag: Some(format!("pt-{i}")),
                ..Default::default()
            })
            .collect();
        screen.set_all_items(items);

        let mut recorder = DrawCommandList::new();
        for i in 0..24 {
            recorder.mark_texture_resident(format!("item:ser-{i}:Primary:pt-{i}:w360"));
        }
        screen.render(&mut recorder);

        let mut text_runs = 0usize;
        let mut prev_text = false;
        for cmd in recorder.commands() {
            let is_text = matches!(cmd, DrawCommand::Text { .. });
            if is_text && !prev_text {
                text_runs += 1;
            }
            prev_text = is_text;
        }
        // Toolbar text run + (Grid + AlphaRail) text run + Header text run <= 3 total glyph runs.
        assert!(text_runs <= 3, "expected <= 3 text runs, got {text_runs}");

        let mut ep_item = MediaItem {
            id: "ep-wide".to_string(),
            name: "Pilot".to_string(),
            kind: MediaItemKind::Episode,
            series_id: Some("ser-parent".to_string()),
            series_primary_image_tag: Some("ser-poster".to_string()),
            primary_image_tag: Some("ep-still-16x9".to_string()),
            primary_image_aspect_ratio: Some(1.78),
            ..Default::default()
        };
        let art = LibraryScreen::item_artwork(&ep_item, CardAspect::Poster2x3).expect("poster");
        assert_eq!(art.0, "item:ser-parent:Primary:ser-poster:w360");
        ep_item.series_primary_image_tag = None;
        let fallback =
            LibraryScreen::item_artwork(&ep_item, CardAspect::Poster2x3).expect("fallback");
        assert_eq!(fallback.0, "item:ep-wide:Primary:ep-still-16x9:w360");

        let _ = screen.handle_input(&InputEvent::PointerWheel {
            x: 960.0,
            y: 540.0,
            delta_x: 0.0,
            delta_y: -4.0,
        });
        assert!(screen.is_scrolling());
        assert!(screen.is_animating());
        assert!(screen.has_visual_activity());
        for _ in 0..30 {
            let _ = screen.tick(0.05);
        }
        assert!(!screen.is_scrolling());
        assert!(!screen.is_animating());
    }

    #[test]
    fn filtered_library_shows_active_pill_clears_in_one_click_and_supports_facet_pickers() {
        use super::super::keyboard::DrawCommand;

        let mut screen = LibraryScreen::new_filtered(
            None,
            "Cyberpunk Anime",
            Some("Sci-Fi".to_string()),
            Some("Cyberpunk".to_string()),
            vec![MediaItemKind::Series],
        );
        assert_eq!(screen.active_filter_count(), 2);
        assert!(screen.has_active_filters());
        assert_eq!(
            screen.active_filter_pill_label().as_deref(),
            Some("Genre: Sci-Fi (+1)  x")
        );

        let init = screen.initial_load_actions();
        assert!(matches!(
            init.as_slice(),
            [AppAction::QueryLibraryItems { query }]
                if query.parent_id.is_none()
                    && query.genres == vec!["Sci-Fi".to_string()]
                    && query.tags == vec!["Cyberpunk".to_string()]
        ));

        let _ = screen.apply_event(&CoreEvent::LibraryPageLoaded {
            parent_id: String::new(),
            page: PaginatedItems {
                items: make_items("ser", MediaItemKind::Series, 4),
                total_record_count: 4,
                start_index: 0,
            },
        });
        assert_eq!(screen.total_item_count(), 4);

        let mut recorder = DrawCommandList::new();
        screen.render(&mut recorder);
        assert!(recorder.commands().iter().any(|c| matches!(
            c,
            DrawCommand::Text { text, .. } if text == "Genre: Sci-Fi (+1)  x"
        )));
        assert!(recorder
            .commands()
            .iter()
            .any(|c| matches!(c, DrawCommand::Text { text, .. } if text == "Filter (2)")));

        let (_, _, clear_rect) = screen
            .toolbar_rects()
            .into_iter()
            .find(|(btn, _, _)| *btn == ToolbarButton::ClearFilter)
            .expect("clear filter pill");
        let (cx, cy) = clear_rect.center();
        let clear_res = screen.handle_input(&InputEvent::PointerDown {
            x: cx,
            y: cy,
            button: PointerButton::Primary,
        });
        assert!(!screen.has_active_filters());
        assert!(screen.active_filter_pill_label().is_none());
        assert!(matches!(
            clear_res.actions.as_slice(),
            [AppAction::QueryLibraryItems { query }]
                if query.genres.is_empty() && query.tags.is_empty()
        ));

        let (_, _, filter_rect) = screen
            .toolbar_rects()
            .into_iter()
            .find(|(btn, _, _)| *btn == ToolbarButton::Filter)
            .expect("filter button");
        let (fx, fy) = filter_rect.center();
        let open_flt = screen.handle_input(&InputEvent::PointerDown {
            x: fx,
            y: fy,
            button: PointerButton::Primary,
        });
        assert!(open_flt
            .actions
            .iter()
            .any(|a| matches!(a, AppAction::LoadLibraryFilters { .. })));

        let _ = screen.apply_event(&CoreEvent::LibraryFiltersLoaded {
            parent_id: None,
            filters: LibraryFilters {
                genres: vec!["Action".to_string(), "Mecha".to_string()],
                tags: vec!["Space".to_string()],
                ..Default::default()
            },
        });

        for _ in 0..4 {
            let _ = screen.handle_input(&key_down(KeyCode::Down));
        }
        let _ = screen.handle_input(&key_down(KeyCode::Ok));
        let _ = screen.handle_input(&key_down(KeyCode::Down));
        let pick_genre = screen.handle_input(&key_down(KeyCode::Ok));
        assert_eq!(screen.query().genres, vec!["Action".to_string()]);
        assert!(matches!(
            pick_genre.actions.as_slice(),
            [AppAction::QueryLibraryItems { query }] if query.genres == vec!["Action".to_string()]
        ));
    }

    #[test]
    fn boxset_and_folder_drilldown_and_card_context_menu_and_series_play() {
        use beroe_models::{UserItemData, TICKS_PER_SECOND};

        let mut screen = LibraryScreen::new(LibraryView {
            id: "lib-folders".to_string(),
            name: "Media Folders".to_string(),
            collection_type: CollectionType::Folders,
            ..Default::default()
        });
        assert!(!screen.query().recursive);
        assert!(screen.query().folder_first);

        let items = vec![
            MediaItem {
                id: "box-1".to_string(),
                name: "Sci-Fi Anthology".to_string(),
                kind: MediaItemKind::BoxSet,
                child_count: Some(3),
                ..Default::default()
            },
            MediaItem {
                id: "fld-1".to_string(),
                name: "Subfolder".to_string(),
                kind: MediaItemKind::Folder,
                child_count: Some(12),
                ..Default::default()
            },
            MediaItem {
                id: "ser-1".to_string(),
                name: "Galactic Legends".to_string(),
                kind: MediaItemKind::Series,
                production_year: Some(2020),
                end_date: Some("2023-09-01T00:00:00Z".to_string()),
                ..Default::default()
            },
            MediaItem {
                id: "ep-1".to_string(),
                name: "Episode One".to_string(),
                series_id: Some("ser-1".to_string()),
                series_name: Some("Galactic Legends".to_string()),
                kind: MediaItemKind::Episode,
                user_data: UserItemData {
                    playback_position_ticks: 300 * TICKS_PER_SECOND,
                    ..Default::default()
                },
                ..Default::default()
            },
        ];
        screen.set_all_items(items);

        let drill_boxset = screen.handle_input(&key_down(KeyCode::Ok));
        assert!(matches!(
            drill_boxset.actions.as_slice(),
            [AppAction::OpenLibrary { view }]
                if view.id == "box-1"
                    && matches!(&view.collection_type, CollectionType::Other(s) if s == "boxset")
        ));
        let boxset_screen = LibraryScreen::new(LibraryView {
            id: "box-1".to_string(),
            name: "Sci-Fi Anthology".to_string(),
            collection_type: CollectionType::Other("boxset".to_string()),
            ..Default::default()
        });
        assert_eq!(boxset_screen.query().parent_id.as_deref(), Some("box-1"));
        assert!(!boxset_screen.query().recursive);
        assert!(!boxset_screen.query().folder_first);

        let _ = screen.handle_input(&key_down(KeyCode::Right));
        let drill_folder = screen.handle_input(&key_down(KeyCode::Ok));
        assert!(matches!(
            drill_folder.actions.as_slice(),
            [AppAction::OpenLibrary { view }]
                if view.id == "fld-1" && view.collection_type == CollectionType::Folders
        ));

        let _ = screen.handle_input(&key_down(KeyCode::Right));
        let direct_play_series = screen.handle_input(&key_down(KeyCode::Play));
        assert_eq!(
            direct_play_series.actions,
            vec![AppAction::StartPlayback {
                item_id: "ser-1".to_string(),
                media_source_id: None,
                start_position_ms: None,
                audio_stream_index: None,
                subtitle_stream_index: None,
            }]
        );

        let _ = screen.handle_input(&key_down(KeyCode::Right));
        let _ = screen.handle_input(&key_down(KeyCode::Menu));
        assert!(screen.is_context_menu_open());
        let ctx_actions = screen.context_menu_actions().expect("context actions");
        assert_eq!(
            ctx_actions,
            vec![
                CardContextAction::Play,
                CardContextAction::PlayFromBeginning,
                CardContextAction::Open,
                CardContextAction::GoToSeries {
                    series_id: "ser-1".to_string(),
                },
                CardContextAction::TogglePlayed { next_played: true },
                CardContextAction::ToggleFavorite {
                    next_favorite: true
                },
            ]
        );

        for _ in 0..3 {
            let _ = screen.handle_input(&key_down(KeyCode::Down));
        }
        let go_series = screen.handle_input(&key_down(KeyCode::Ok));
        assert!(!screen.is_context_menu_open());
        assert_eq!(
            go_series.actions,
            vec![AppAction::OpenItemDetail {
                item_id: "ser-1".to_string(),
            }]
        );

        let _ = screen.handle_input(&key_down(KeyCode::Red));
        assert!(screen.is_context_menu_open());
        for _ in 0..4 {
            let _ = screen.handle_input(&key_down(KeyCode::Down));
        }
        let toggle_played = screen.handle_input(&key_down(KeyCode::Ok));
        assert_eq!(
            toggle_played.actions,
            vec![AppAction::SetPlayed {
                item_id: "ep-1".to_string(),
                played: true,
            }]
        );

        let _ = screen.handle_input(&key_down(KeyCode::Blue));
        assert!(screen.is_context_menu_open());
        for _ in 0..5 {
            let _ = screen.handle_input(&key_down(KeyCode::Down));
        }
        let toggle_fav = screen.handle_input(&key_down(KeyCode::Ok));
        assert_eq!(
            toggle_fav.actions,
            vec![AppAction::SetFavorite {
                item_id: "ep-1".to_string(),
                favorite: true,
            }]
        );
    }
}
