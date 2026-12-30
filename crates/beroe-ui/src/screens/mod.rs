pub mod detail;
pub mod header;
pub mod home;
pub mod keyboard;
pub mod library;
pub mod onboarding;
pub mod player_osd;
pub mod search;
pub mod settings;

pub use detail::{
    DetailActionKind, DetailFocusSnapshot, DetailFocusZone, DetailInputResult, DetailNavSignal,
    DetailScreen,
};
pub use header::{
    current_24h_clock_hm, local_24h_hm_at, paint_jellyfin_brand_mark, HeaderEvent, HeaderFocusSlot,
    HeaderTabId, HeaderTabItem, TopHeaderBar, HEADER_HEIGHT, HEADER_SIDE_PADDING,
};
pub use home::{
    HomeFocusSnapshot, HomeInputResult, HomeNavSignal, HomeScreen, POSTER_CARD_HEIGHT,
    POSTER_CARD_WIDTH, SHELF_CARD_GAP_X, SHELF_SCALE_PAD_Y, SQUARE_CARD_HEIGHT, THUMB_CARD_HEIGHT,
    THUMB_CARD_WIDTH,
};
pub use keyboard::{
    compute_safe_zone_scroll_x, ease_out_cubic, exp_smooth, paint_checkmark_glyph,
    paint_media_card, paint_tv_button, step_focus_progress, DrawCommand, DrawCommandList,
    KeyCapAction, KeyCapLayout, KeyboardEvent, KeyboardLayer, KeyboardPurpose, MediaCardSpec,
    OnScreenKeyboard, QuadStyle, RequestedImageTracker, ScreenCanvas, TextStyle, TvColors, UiColor,
    UiRect, CARD_CORNER_RADIUS, CARD_FOCUS_SCALE, FOCUS_RING_RADIUS, FOCUS_TRANSITION_SEC,
    LOGICAL_HEIGHT, LOGICAL_WIDTH,
};
pub use library::{
    format_count, LibraryFocusSnapshot, LibraryInputResult, LibraryNavSignal, LibraryScreen,
    ALPHA_RAIL_SYMBOLS, DEFAULT_LIBRARY_PAGE_SIZE,
};
pub use onboarding::{OnboardingScreen, OnboardingStep, ServerCardEntry};
pub use player_osd::{
    format_hms, OsdFocusTarget, OsdModal, PlayerInputResult, PlayerNavSignal, PlayerOsd,
    TransportButton, OSD_BOTTOM_BAR_HEIGHT, OSD_IDLE_TIMEOUT_SEC, OSD_SIDE_PADDING,
    OSD_TOP_BAR_HEIGHT,
};
pub use search::{
    SearchFocusSnapshot, SearchFocusZone, SearchInputResult, SearchNavSignal, SearchScreen,
    SearchShelfCategory, SEARCH_DEBOUNCE_SEC, SEARCH_POSTER_HEIGHT, SEARCH_POSTER_WIDTH,
    SEARCH_SCALE_PAD_Y, SEARCH_SHELF_GAP_X, SEARCH_THUMB_HEIGHT, SEARCH_THUMB_WIDTH,
};
pub use settings::{
    MaxBitratePreset, SettingsCategory, SettingsInputResult, SettingsNavSignal, SettingsRowId,
    SettingsScreen,
};
