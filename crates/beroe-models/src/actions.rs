use std::fmt;

use serde::{Deserialize, Serialize};

use crate::auth::{AuthSession, PublicUser, QuickConnectStage, SavedAccountsState};
use crate::media::{
    HomeFeed, ImageType, ItemDetailBundle, LibraryFilters, LibraryQuery, LibraryView, MediaItem,
    MediaItemKind, PaginatedItems, SearchResults,
};
use crate::playback::{PlaybackPlan, PlaybackReportEvent, SubtitleTrackData};
use crate::server::{DiscoveredServer, ServerEndpoint};
use crate::settings::UserSettings;

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub enum AppAction {
    DiscoverServers,
    ConnectToServer {
        url: String,
    },
    SelectServer {
        server: ServerEndpoint,
    },
    RemoveServer {
        server_id: String,
    },
    LoadPublicUsers {
        server_url: String,
    },
    AuthenticateByName {
        server_url: String,
        username: String,
        password: String,
        remember_me: bool,
    },
    StartQuickConnect {
        server_url: String,
    },
    PollQuickConnect {
        server_url: String,
        secret: String,
    },
    CancelQuickConnect,
    ResumeSession {
        session: AuthSession,
    },
    SwitchUser,
    SwitchServer,
    SignOut,

    LoadHome,
    LoadFavorites,
    OpenLibrary {
        view: LibraryView,
    },
    OpenFilteredLibrary {
        parent_id: Option<String>,
        title: String,
        genre: Option<String>,
        tag: Option<String>,
        include_item_types: Vec<MediaItemKind>,
    },
    LoadLibraryFilters {
        parent_id: Option<String>,
        include_item_types: Vec<MediaItemKind>,
    },
    QueryLibraryItems {
        query: LibraryQuery,
    },
    OpenItemDetail {
        item_id: String,
    },
    LoadSeasons {
        series_id: String,
    },
    LoadSeasonEpisodes {
        series_id: String,
        season_id: String,
    },
    Search {
        query: String,
    },
    RequestImage {
        cache_key: String,
        item_id: String,
        image_type: ImageType,
        tag: Option<String>,
        max_width: u32,
        max_height: Option<u32>,
    },

    SetPlayed {
        item_id: String,
        played: bool,
    },
    SetFavorite {
        item_id: String,
        favorite: bool,
    },

    StartPlayback {
        item_id: String,
        media_source_id: Option<String>,
        /// `Some(0)` forces playback from the start rather than resuming.
        start_position_ms: Option<u64>,
        audio_stream_index: Option<u32>,
        subtitle_stream_index: Option<Option<u32>>,
    },
    PlayContainer {
        item_id: String,
    },
    TogglePlayPause,
    Play,
    Pause,
    SeekToMs {
        position_ms: u64,
    },
    SeekRelativeMs {
        delta_ms: i64,
    },
    SkipSegment {
        segment_id: String,
        target_ms: u64,
    },
    SelectAudioTrack {
        stream_index: u32,
    },
    SelectSubtitleTrack {
        stream_index: Option<u32>,
    },
    SetPlaybackRate {
        rate: f32,
    },
    SetSubtitleOffsetMs {
        offset_ms: i64,
    },
    SetVolume {
        volume_percent: u8,
    },
    ReportPlaybackProgress {
        event: PlaybackReportEvent,
        position_ms: u64,
        is_paused: bool,
    },
    PlaybackEnded,
    PlaybackFailed {
        message: String,
    },
    StopPlayback {
        position_ms: u64,
    },

    SaveSettings {
        settings: UserSettings,
    },
    ClearImageCache,
    RequestPlatformTextInput {
        initial_text: String,
        hint: String,
        secret: bool,
    },
    ExitApp,
}

impl fmt::Debug for AppAction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DiscoverServers => f.write_str("DiscoverServers"),
            Self::ConnectToServer { url } => {
                f.debug_struct("ConnectToServer").field("url", url).finish()
            }
            Self::SelectServer { server } => f
                .debug_struct("SelectServer")
                .field("server", server)
                .finish(),
            Self::RemoveServer { server_id } => f
                .debug_struct("RemoveServer")
                .field("server_id", server_id)
                .finish(),
            Self::LoadPublicUsers { server_url } => f
                .debug_struct("LoadPublicUsers")
                .field("server_url", server_url)
                .finish(),
            Self::AuthenticateByName {
                server_url,
                username,
                password: _,
                remember_me,
            } => f
                .debug_struct("AuthenticateByName")
                .field("server_url", server_url)
                .field("username", username)
                .field("password", &"[REDACTED]")
                .field("remember_me", remember_me)
                .finish(),
            Self::StartQuickConnect { server_url } => f
                .debug_struct("StartQuickConnect")
                .field("server_url", server_url)
                .finish(),
            Self::PollQuickConnect {
                server_url,
                secret: _,
            } => f
                .debug_struct("PollQuickConnect")
                .field("server_url", server_url)
                .field("secret", &"[REDACTED]")
                .finish(),
            Self::CancelQuickConnect => f.write_str("CancelQuickConnect"),
            Self::ResumeSession { session } => f
                .debug_struct("ResumeSession")
                .field("session", session)
                .finish(),
            Self::SwitchUser => f.write_str("SwitchUser"),
            Self::SwitchServer => f.write_str("SwitchServer"),
            Self::SignOut => f.write_str("SignOut"),
            Self::LoadHome => f.write_str("LoadHome"),
            Self::LoadFavorites => f.write_str("LoadFavorites"),
            Self::OpenLibrary { view } => {
                f.debug_struct("OpenLibrary").field("view", view).finish()
            }
            Self::OpenFilteredLibrary {
                parent_id,
                title,
                genre,
                tag,
                include_item_types,
            } => f
                .debug_struct("OpenFilteredLibrary")
                .field("parent_id", parent_id)
                .field("title", title)
                .field("genre", genre)
                .field("tag", tag)
                .field("include_item_types", include_item_types)
                .finish(),
            Self::LoadLibraryFilters {
                parent_id,
                include_item_types,
            } => f
                .debug_struct("LoadLibraryFilters")
                .field("parent_id", parent_id)
                .field("include_item_types", include_item_types)
                .finish(),
            Self::QueryLibraryItems { query } => f
                .debug_struct("QueryLibraryItems")
                .field("query", query)
                .finish(),
            Self::OpenItemDetail { item_id } => f
                .debug_struct("OpenItemDetail")
                .field("item_id", item_id)
                .finish(),
            Self::LoadSeasons { series_id } => f
                .debug_struct("LoadSeasons")
                .field("series_id", series_id)
                .finish(),
            Self::LoadSeasonEpisodes {
                series_id,
                season_id,
            } => f
                .debug_struct("LoadSeasonEpisodes")
                .field("series_id", series_id)
                .field("season_id", season_id)
                .finish(),
            Self::Search { query } => f.debug_struct("Search").field("query", query).finish(),
            Self::RequestImage {
                cache_key,
                item_id,
                image_type,
                tag,
                max_width,
                max_height,
            } => f
                .debug_struct("RequestImage")
                .field("cache_key", cache_key)
                .field("item_id", item_id)
                .field("image_type", image_type)
                .field("tag", tag)
                .field("max_width", max_width)
                .field("max_height", max_height)
                .finish(),
            Self::SetPlayed { item_id, played } => f
                .debug_struct("SetPlayed")
                .field("item_id", item_id)
                .field("played", played)
                .finish(),
            Self::SetFavorite { item_id, favorite } => f
                .debug_struct("SetFavorite")
                .field("item_id", item_id)
                .field("favorite", favorite)
                .finish(),
            Self::StartPlayback {
                item_id,
                media_source_id,
                start_position_ms,
                audio_stream_index,
                subtitle_stream_index,
            } => f
                .debug_struct("StartPlayback")
                .field("item_id", item_id)
                .field("media_source_id", media_source_id)
                .field("start_position_ms", start_position_ms)
                .field("audio_stream_index", audio_stream_index)
                .field("subtitle_stream_index", subtitle_stream_index)
                .finish(),
            Self::PlayContainer { item_id } => f
                .debug_struct("PlayContainer")
                .field("item_id", item_id)
                .finish(),
            Self::TogglePlayPause => f.write_str("TogglePlayPause"),
            Self::Play => f.write_str("Play"),
            Self::Pause => f.write_str("Pause"),
            Self::SeekToMs { position_ms } => f
                .debug_struct("SeekToMs")
                .field("position_ms", position_ms)
                .finish(),
            Self::SeekRelativeMs { delta_ms } => f
                .debug_struct("SeekRelativeMs")
                .field("delta_ms", delta_ms)
                .finish(),
            Self::SkipSegment {
                segment_id,
                target_ms,
            } => f
                .debug_struct("SkipSegment")
                .field("segment_id", segment_id)
                .field("target_ms", target_ms)
                .finish(),
            Self::SelectAudioTrack { stream_index } => f
                .debug_struct("SelectAudioTrack")
                .field("stream_index", stream_index)
                .finish(),
            Self::SelectSubtitleTrack { stream_index } => f
                .debug_struct("SelectSubtitleTrack")
                .field("stream_index", stream_index)
                .finish(),
            Self::SetPlaybackRate { rate } => f
                .debug_struct("SetPlaybackRate")
                .field("rate", rate)
                .finish(),
            Self::SetSubtitleOffsetMs { offset_ms } => f
                .debug_struct("SetSubtitleOffsetMs")
                .field("offset_ms", offset_ms)
                .finish(),
            Self::SetVolume { volume_percent } => f
                .debug_struct("SetVolume")
                .field("volume_percent", volume_percent)
                .finish(),
            Self::ReportPlaybackProgress {
                event,
                position_ms,
                is_paused,
            } => f
                .debug_struct("ReportPlaybackProgress")
                .field("event", event)
                .field("position_ms", position_ms)
                .field("is_paused", is_paused)
                .finish(),
            Self::PlaybackEnded => f.write_str("PlaybackEnded"),
            Self::PlaybackFailed { message } => f
                .debug_struct("PlaybackFailed")
                .field("message", message)
                .finish(),
            Self::StopPlayback { position_ms } => f
                .debug_struct("StopPlayback")
                .field("position_ms", position_ms)
                .finish(),
            Self::SaveSettings { settings } => f
                .debug_struct("SaveSettings")
                .field("settings", settings)
                .finish(),
            Self::ClearImageCache => f.write_str("ClearImageCache"),
            Self::RequestPlatformTextInput {
                initial_text,
                hint,
                secret,
            } => {
                let shown_text: &dyn fmt::Debug =
                    if *secret { &"[REDACTED]" } else { initial_text };
                f.debug_struct("RequestPlatformTextInput")
                    .field("initial_text", shown_text)
                    .field("hint", hint)
                    .field("secret", secret)
                    .finish()
            }
            Self::ExitApp => f.write_str("ExitApp"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum DecodedImageFormat {
    Rgba8,
    Rgb565,
}

impl DecodedImageFormat {
    #[inline]
    pub const fn bytes_per_pixel(self) -> usize {
        match self {
            Self::Rgba8 => 4,
            Self::Rgb565 => 2,
        }
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DecodedImageBitmap {
    pub cache_key: String,
    pub width: u32,
    pub height: u32,
    pub format: DecodedImageFormat,
    pub pixels: Vec<u8>,
}

impl DecodedImageBitmap {
    #[inline]
    pub fn expected_byte_len(&self) -> Option<usize> {
        (self.width as usize)
            .checked_mul(self.height as usize)?
            .checked_mul(self.format.bytes_per_pixel())
    }

    #[inline]
    pub fn is_valid(&self) -> bool {
        self.width > 0 && self.height > 0 && self.expected_byte_len() == Some(self.pixels.len())
    }
}

impl fmt::Debug for DecodedImageBitmap {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DecodedImageBitmap")
            .field("cache_key", &self.cache_key)
            .field("width", &self.width)
            .field("height", &self.height)
            .field("format", &self.format)
            .field("pixels_len", &self.pixels.len())
            .finish()
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum CoreEvent {
    ServersDiscovered {
        servers: Vec<DiscoveredServer>,
    },
    ServerConnected {
        server: ServerEndpoint,
    },
    PublicUsersLoaded {
        server_url: String,
        users: Vec<PublicUser>,
    },
    QuickConnectUpdated {
        stage: QuickConnectStage,
    },
    Authenticated {
        session: AuthSession,
    },
    AccountsUpdated {
        accounts: SavedAccountsState,
    },
    SignedOut,
    HomeLoaded {
        feed: HomeFeed,
    },
    FavoritesLoaded {
        favorites: SearchResults,
    },
    LibraryPageLoaded {
        parent_id: String,
        page: PaginatedItems<MediaItem>,
    },
    LibraryFiltersLoaded {
        parent_id: Option<String>,
        filters: LibraryFilters,
    },
    ItemDetailLoaded {
        detail: Box<ItemDetailBundle>,
    },
    SeasonsLoaded {
        series_id: String,
        seasons: Vec<MediaItem>,
    },
    SeasonEpisodesLoaded {
        series_id: String,
        season_id: String,
        episodes: Vec<MediaItem>,
    },
    SearchResultsLoaded {
        query: String,
        results: SearchResults,
    },
    ItemUserDataUpdated {
        item_id: String,
        played: Option<bool>,
        favorite: Option<bool>,
    },
    ImageDecoded {
        bitmap: DecodedImageBitmap,
    },
    PlaybackPlanReady {
        plan: Box<PlaybackPlan>,
        external_subtitles: Option<SubtitleTrackData>,
    },
    ExternalSubtitlesLoaded {
        track: SubtitleTrackData,
    },
    Error {
        context: String,
        message: String,
    },
}
