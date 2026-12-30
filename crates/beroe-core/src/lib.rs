#![forbid(unsafe_code)]

use std::fmt;
use std::sync::{Arc, RwLock};
use std::time::Duration;

pub use beroe_backend as backend;
pub use beroe_models as models;
pub use beroe_models::*;

use beroe_backend::{AudioCapabilities, CodecCapabilities, PlatformServices};

pub mod auth;
pub mod cache;
pub mod catalog;
pub mod discovery;
pub mod http;
pub mod playback;
pub mod runtime;
pub mod store;
pub mod subtitles;

pub use auth::{
    authenticate_by_name, authenticate_with_quick_connect, fetch_public_users, logout_session,
    quick_connect_connect, quick_connect_enabled, quick_connect_initiate, validate_session,
    AuthError, AuthResult, JellyfinAuthClient, QuickConnectStateMachine,
    DEFAULT_QUICK_CONNECT_POLL_INTERVAL_MS,
};
pub use cache::{
    decode_compressed_to_rgba8, rgba8_to_rgb565, ArtworkRequest, CacheError, CacheResult,
    CacheStats, CachedImage, EncodedImageFormat, ImageCache, ImageCacheConfig,
    DEFAULT_CACHE_MAX_BYTES, DEFAULT_DISK_CACHE_MAX_BYTES, DEFAULT_MAX_DECODE_DIMENSION,
};
pub use catalog::{
    CatalogApi, ImageFormat, ImageUrlParams, DEFAULT_BACKDROP_MAX_WIDTH, DEFAULT_BACKDROP_QUALITY,
    DEFAULT_CARD_MAX_WIDTH, DEFAULT_IMAGE_QUALITY, DEFAULT_LATEST_LIMIT, DEFAULT_NEXT_UP_LIMIT,
    DEFAULT_PERSON_ITEMS_LIMIT, DEFAULT_RESUME_LIMIT, DEFAULT_SEARCH_CATEGORY_LIMIT,
    DEFAULT_SIMILAR_LIMIT, DETAIL_FIELDS,
};
pub use discovery::{
    candidate_server_urls, connect_and_verify_server, discover_lan_servers, discover_servers_at,
    normalize_server_url, probe_public_server_info, verify_discovered_server, verify_server_url,
    verify_server_with_client, DiscoveryError, DiscoveryResult, UdpDiscoveryProbe,
    DEFAULT_DISCOVERY_TIMEOUT, DEFAULT_JELLYFIN_HTTPS_PORT, DEFAULT_JELLYFIN_HTTP_PORT,
    JELLYFIN_DISCOVERY_PORT, JELLYFIN_DISCOVERY_QUERY,
};
pub use http::{
    append_api_key_if_same_origin, append_query_params, encode_path_segment,
    encode_query_component, has_api_key_query_param, is_same_origin, join_api_route,
    resolve_endpoint_url, ClientIdentity, HttpClientConfig, HttpError, HttpResult,
    JellyfinHttpClient, DEFAULT_CLIENT_NAME, DEFAULT_CLIENT_VERSION, DEFAULT_CONNECT_TIMEOUT,
    DEFAULT_MAX_BINARY_BYTES, DEFAULT_MAX_JSON_BYTES, DEFAULT_READ_TIMEOUT, DEFAULT_TOTAL_TIMEOUT,
    DEFAULT_WRITE_TIMEOUT,
};
pub use playback::{
    build_device_profile, build_progress_report, subtitle_stream_prefers_native_embed,
    subtitle_stream_requires_burn_in, subtitle_switch_requires_renegotiation, CodecProfile,
    DeviceProfile, DirectPlayProfile, PlaybackApi, PlaybackError, PlaybackRequest, PlaybackResult,
    ProfileCondition, SubtitleProfile, SubtitleSelection, TranscodingProfile,
};
pub use runtime::{
    CoreRuntime, RuntimeConfig, RuntimeStep, DEFAULT_PLAYBACK_HEARTBEAT_INTERVAL,
    TV_PLAYBACK_RAM_CACHE_FLOOR_BYTES,
};
pub use store::{
    atomic_write_json, generate_device_id, read_optional_json, ConfigStore, StoreError,
    StoreResult, SERVERS_FILE_NAME, SETTINGS_FILE_NAME,
};
pub use subtitles::{
    decode_subtitle_bytes, external_subtitle_stream_path, fetch_subtitle_cues,
    fetch_subtitle_track_data, parse_srt, parse_subtitles, parse_timestamp_ms, parse_vtt,
    sanitize_cue_text, CueSettings, CueTextAlign, SubtitleError, SubtitleFormat, SubtitleResult,
    SubtitleTrackCues, DEFAULT_MAX_SUBTITLE_BYTES,
};

pub type CoreResult<T> = Result<T, CoreError>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CoreError {
    Unauthenticated,
    Http(HttpError),
    Discovery(DiscoveryError),
    Auth(AuthError),
    Store(StoreError),
    Cache(CacheError),
    Playback(PlaybackError),
    Subtitle(SubtitleError),
}

impl fmt::Display for CoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unauthenticated => write!(f, "not authenticated"),
            Self::Http(err) => write!(f, "{err}"),
            Self::Discovery(err) => write!(f, "{err}"),
            Self::Auth(err) => write!(f, "{err}"),
            Self::Store(err) => write!(f, "{err}"),
            Self::Cache(err) => write!(f, "{err}"),
            Self::Playback(err) => write!(f, "{err}"),
            Self::Subtitle(err) => write!(f, "{err}"),
        }
    }
}

impl std::error::Error for CoreError {}

macro_rules! impl_from_core_error {
    ($($err:ty => $variant:ident),+ $(,)?) => {
        $(
            impl From<$err> for CoreError {
                fn from(err: $err) -> Self {
                    Self::$variant(err)
                }
            }
        )+
    };
}

impl_from_core_error! {
    HttpError => Http,
    DiscoveryError => Discovery,
    AuthError => Auth,
    StoreError => Store,
    CacheError => Cache,
    PlaybackError => Playback,
    SubtitleError => Subtitle,
}

pub fn artwork_request_from_params(
    item_id: impl Into<String>,
    image_type: ImageType,
    params: &ImageUrlParams,
) -> ArtworkRequest {
    let default_width = match image_type {
        ImageType::Backdrop => DEFAULT_BACKDROP_MAX_WIDTH,
        ImageType::Chapter(_) => 480,
        _ => DEFAULT_CARD_MAX_WIDTH,
    };
    let clean_tag = params
        .tag
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);
    ArtworkRequest {
        server_scope: None,
        item_id: item_id.into(),
        image_type,
        image_index: params.image_index.or_else(|| image_type.chapter_index()),
        tag: clean_tag,
        max_width: params.max_width.filter(|&w| w > 0).unwrap_or(default_width),
        max_height: params.max_height.filter(|&h| h > 0),
        quality: params.quality.clamp(1, 100),
        format: params.format.as_query_str().to_string(),
    }
}

#[derive(Clone, Debug)]
pub struct JellyfinClient {
    http: JellyfinHttpClient,
    cache: ImageCache,
    store: Option<ConfigStore>,
    session: Arc<RwLock<Option<AuthSession>>>,
}

impl JellyfinClient {
    pub fn new(base_url: impl Into<String>, identity: ClientIdentity) -> CoreResult<Self> {
        Self::with_cache(base_url, identity, ImageCache::default_tv())
    }

    pub fn with_cache(
        base_url: impl Into<String>,
        identity: ClientIdentity,
        cache: ImageCache,
    ) -> CoreResult<Self> {
        Ok(Self {
            http: JellyfinHttpClient::new(base_url, identity)?,
            cache,
            store: None,
            session: Arc::new(RwLock::new(None)),
        })
    }

    pub fn from_http(http: JellyfinHttpClient) -> Self {
        Self {
            http,
            cache: ImageCache::default_tv(),
            store: None,
            session: Arc::new(RwLock::new(None)),
        }
    }

    pub fn from_session(session: AuthSession, identity: ClientIdentity) -> CoreResult<Self> {
        let http = JellyfinHttpClient::from_session(&session, identity)?;
        Ok(Self {
            http,
            cache: ImageCache::default_tv(),
            store: None,
            session: Arc::new(RwLock::new(Some(session))),
        })
    }

    pub fn from_platform(
        platform: &dyn PlatformServices,
        base_url: impl Into<String>,
    ) -> CoreResult<Self> {
        let store = ConfigStore::from_platform(platform);
        let device_id = store.device_id()?;
        let settings = store.load_settings()?;
        let identity = ClientIdentity::from_platform(platform, device_id);
        let cache = ImageCache::from_platform(platform, &settings);
        Ok(Self::with_cache(base_url, identity, cache)?.with_store(store))
    }

    pub fn connect(
        raw_url: &str,
        identity: ClientIdentity,
        expected_server_id: Option<&str>,
    ) -> CoreResult<(Self, ServerEndpoint, PublicServerInfo)> {
        let (endpoint, info) = connect_and_verify_server(raw_url, &identity, expected_server_id)?;
        let client = Self::new(endpoint.base_url.clone(), identity)?;
        Ok((client, endpoint, info))
    }

    pub fn with_store(mut self, store: ConfigStore) -> Self {
        self.store = Some(store);
        self
    }

    pub fn with_image_cache(mut self, cache: ImageCache) -> Self {
        self.cache = cache;
        self
    }

    #[inline]
    pub const fn http(&self) -> &JellyfinHttpClient {
        &self.http
    }

    #[inline]
    pub const fn cache(&self) -> &ImageCache {
        &self.cache
    }

    #[inline]
    pub const fn store(&self) -> Option<&ConfigStore> {
        self.store.as_ref()
    }

    pub fn auth(&self) -> JellyfinAuthClient {
        let auth_client = JellyfinAuthClient::new(self.http.clone());
        match self
            .session()
            .map(|s| s.server_name)
            .filter(|n| !n.trim().is_empty())
        {
            Some(name) => auth_client.with_server_name(name),
            None => auth_client,
        }
    }

    #[inline]
    pub fn catalog(&self) -> CatalogApi {
        CatalogApi::new(self.http.clone())
    }

    pub fn playback(&self) -> PlaybackApi {
        let api = PlaybackApi::new(self.http.clone());
        match self.user_id() {
            Some(uid) => api.with_user_id(uid),
            None => api,
        }
    }

    pub fn session(&self) -> Option<AuthSession> {
        self.read_session().clone()
    }

    pub fn user_id(&self) -> Option<String> {
        self.read_session()
            .as_ref()
            .map(|s| s.user_id.trim().to_string())
            .filter(|id| !id.is_empty())
    }

    pub fn require_user_id(&self) -> CoreResult<String> {
        self.user_id().ok_or(CoreError::Unauthenticated)
    }

    pub fn is_authenticated(&self) -> bool {
        self.user_id().is_some() && self.http.access_token().is_some()
    }

    pub fn set_session(&self, session: Option<AuthSession>) -> CoreResult<()> {
        if let Some(ref sess) = session {
            if !sess.server_url.trim().is_empty() {
                self.http.set_base_url(&sess.server_url)?;
            }
            if !sess.device_id.trim().is_empty() {
                self.http.set_device_id(&sess.device_id);
            }
            self.http.set_access_token(Some(sess.access_token.clone()));
        } else {
            self.http.set_access_token(None);
        }
        *self.write_session() = session;
        Ok(())
    }

    pub fn discover_lan(timeout: Duration) -> DiscoveryResult<Vec<DiscoveredServer>> {
        discover_lan_servers(timeout)
    }

    pub fn verify_server(
        &self,
        expected_server_id: Option<&str>,
    ) -> DiscoveryResult<(ServerEndpoint, PublicServerInfo)> {
        verify_server_with_client(&self.http, expected_server_id)
    }

    pub fn public_users(&self) -> AuthResult<Vec<PublicUser>> {
        fetch_public_users(&self.http)
    }

    pub fn authenticate_by_name(
        &self,
        username: &str,
        password: &str,
        server_name: Option<&str>,
        remember_me: bool,
    ) -> CoreResult<AuthSession> {
        let session = authenticate_by_name(&self.http, username, password, server_name)?;
        self.activate_session(session, remember_me)
    }

    pub fn resume_session(&self, saved: &AuthSession) -> CoreResult<AuthSession> {
        let verified = validate_session(&self.http, saved)?;
        self.activate_session(verified, true)
    }

    pub fn authenticate_with_quick_connect(
        &self,
        secret: &str,
        server_name: Option<&str>,
        remember_me: bool,
    ) -> CoreResult<AuthSession> {
        let session = authenticate_with_quick_connect(&self.http, secret, server_name)?;
        self.activate_session(session, remember_me)
    }

    /// Clears RAM artwork and persisted credentials even when `POST /Sessions/Logout` fails.
    pub fn logout(&self) -> CoreResult<()> {
        let prev = self.write_session().take();
        let logout_res = logout_session(&self.http);
        self.cache.clear_ram();
        if let (Some(ref store), Some(sess)) = (&self.store, prev) {
            let key = if sess.server_id.trim().is_empty() {
                sess.server_url.as_str()
            } else {
                sess.server_id.as_str()
            };
            store.remove_session(key, &sess.user_id)?;
        }
        logout_res?;
        Ok(())
    }

    pub fn user_views(&self) -> CoreResult<Vec<LibraryView>> {
        let uid = self.require_user_id()?;
        Ok(self.catalog().get_user_views(&uid)?)
    }

    pub fn home_feed(&self) -> CoreResult<HomeFeed> {
        let uid = self.require_user_id()?;
        Ok(self.catalog().get_home_feed(&uid)?)
    }

    pub fn library_items(&self, query: &LibraryQuery) -> CoreResult<PaginatedItems<MediaItem>> {
        let uid = self.require_user_id()?;
        Ok(self.catalog().get_library_items(&uid, query)?)
    }

    pub fn library_filters(
        &self,
        parent_id: Option<&str>,
        include_item_types: &[MediaItemKind],
    ) -> CoreResult<LibraryFilters> {
        let uid = self.require_user_id()?;
        Ok(self
            .catalog()
            .get_library_filters(&uid, parent_id, include_item_types)?)
    }

    pub fn genres(
        &self,
        parent_id: Option<&str>,
        include_item_types: &[MediaItemKind],
    ) -> CoreResult<Vec<String>> {
        let uid = self.require_user_id()?;
        Ok(self
            .catalog()
            .get_genres(&uid, parent_id, include_item_types)?)
    }

    pub fn special_features(&self, item_id: &str) -> CoreResult<Vec<MediaItem>> {
        let uid = self.require_user_id()?;
        Ok(self.catalog().get_special_features(&uid, item_id)?)
    }

    pub fn local_trailers(&self, item_id: &str) -> CoreResult<Vec<MediaItem>> {
        let uid = self.require_user_id()?;
        Ok(self.catalog().get_local_trailers(&uid, item_id)?)
    }

    pub fn item_detail(&self, item_id: &str) -> CoreResult<MediaItem> {
        let uid = self.require_user_id()?;
        Ok(self.catalog().get_item_detail(&uid, item_id)?)
    }

    pub fn item_detail_bundle(&self, item_id: &str) -> CoreResult<ItemDetailBundle> {
        let uid = self.require_user_id()?;
        Ok(self.catalog().get_item_detail_bundle(&uid, item_id)?)
    }

    pub fn search(
        &self,
        search_term: &str,
        limit_per_category: Option<u32>,
    ) -> CoreResult<SearchResults> {
        let uid = self.require_user_id()?;
        Ok(self
            .catalog()
            .search_items(&uid, search_term, limit_per_category)?)
    }

    pub fn favorites(&self, limit_per_category: Option<u32>) -> CoreResult<SearchResults> {
        let uid = self.require_user_id()?;
        Ok(self.catalog().get_favorites(&uid, limit_per_category)?)
    }

    pub fn set_played(&self, item_id: &str, played: bool) -> CoreResult<()> {
        let uid = self.require_user_id()?;
        Ok(self.catalog().set_played(&uid, item_id, played)?)
    }

    pub fn set_favorite(&self, item_id: &str, favorite: bool) -> CoreResult<()> {
        let uid = self.require_user_id()?;
        Ok(self.catalog().set_favorite(&uid, item_id, favorite)?)
    }

    pub fn item_image_url(
        &self,
        item_id: &str,
        image_type: ImageType,
        params: &ImageUrlParams,
    ) -> HttpResult<String> {
        self.catalog().item_image_url(item_id, image_type, params)
    }

    pub fn artwork_request(
        &self,
        item_id: impl Into<String>,
        image_type: ImageType,
        params: &ImageUrlParams,
    ) -> ArtworkRequest {
        let scope = self
            .read_session()
            .as_ref()
            .map(|s| s.server_id.trim().to_string())
            .filter(|id| !id.is_empty())
            .unwrap_or_else(|| self.http.base_url());
        artwork_request_from_params(item_id, image_type, params).with_server_scope(scope)
    }

    /// Decodes backdrops as `Rgb565` to halve VRAM/RAM bandwidth; all other slots stay `Rgba8`.
    pub fn fetch_artwork(
        &self,
        cache_key: &str,
        request: &ArtworkRequest,
    ) -> CacheResult<DecodedImageBitmap> {
        let format = match request.image_type {
            ImageType::Backdrop => DecodedImageFormat::Rgb565,
            _ => DecodedImageFormat::Rgba8,
        };
        self.cache
            .fetch_bitmap(&self.http, cache_key, request, format)
    }

    pub fn fetch_user_avatar(
        &self,
        cache_key: &str,
        user_id: &str,
        image_type: ImageType,
        params: &ImageUrlParams,
    ) -> CoreResult<DecodedImageBitmap> {
        let encoded_uid = encode_path_segment(user_id)?;
        let seg = image_type.as_path_segment();
        let endpoint = match params.image_index {
            Some(idx) => format!("/Users/{encoded_uid}/Images/{seg}/{idx}"),
            None => format!("/Users/{encoded_uid}/Images/{seg}"),
        };
        let query = self
            .artwork_request(user_id, image_type, params)
            .query_params();
        Ok(self.cache.fetch_custom_bitmap(
            &self.http,
            cache_key,
            &endpoint,
            &query,
            DecodedImageFormat::Rgba8,
        )?)
    }

    pub fn negotiate_playback(
        &self,
        request: &PlaybackRequest,
        codecs: &CodecCapabilities,
        audio: &AudioCapabilities,
        settings: &UserSettings,
    ) -> PlaybackResult<PlaybackPlan> {
        self.playback()
            .negotiate_playback(request, codecs, audio, settings)
    }

    pub fn prepare_playback(
        &self,
        request: &PlaybackRequest,
        codecs: &CodecCapabilities,
        audio: &AudioCapabilities,
        settings: &UserSettings,
    ) -> CoreResult<(PlaybackPlan, Option<SubtitleTrackData>)> {
        let plan = self
            .playback()
            .negotiate_playback(request, codecs, audio, settings)?;
        let external_subtitles = match &plan.subtitle_delivery {
            SubtitleDelivery::ExternalText {
                stream_index,
                url,
                format,
            } => {
                let language = plan
                    .subtitle_tracks
                    .iter()
                    .find(|s| s.index == *stream_index)
                    .and_then(|s| s.language.clone());
                Some(fetch_subtitle_track_data(
                    &self.http,
                    *stream_index,
                    language,
                    url,
                    Some(format.as_str()),
                )?)
            }
            _ => None,
        };
        Ok((plan, external_subtitles))
    }

    pub fn fetch_subtitle_track(
        &self,
        plan: &PlaybackPlan,
        stream_index: u32,
    ) -> CoreResult<SubtitleTrackData> {
        let stream = plan
            .subtitle_tracks
            .iter()
            .find(|s| s.index == stream_index)
            .ok_or_else(|| PlaybackError::InvalidRequest {
                reason: format!("unknown subtitle stream {stream_index}"),
            })?;
        let url =
            self.playback()
                .subtitle_stream_url(&plan.item_id, &plan.media_source_id, stream)?;
        let format_hint = if matches!(stream.codec.to_ascii_lowercase().as_str(), "vtt" | "webvtt")
        {
            "vtt"
        } else {
            "srt"
        };
        Ok(fetch_subtitle_track_data(
            &self.http,
            stream.index,
            stream.language.clone(),
            &url,
            Some(format_hint),
        )?)
    }

    pub fn stop_playback_session(
        &self,
        plan: &PlaybackPlan,
        position_ms: u64,
    ) -> PlaybackResult<()> {
        self.playback().stop_playback_session(plan, position_ms)
    }

    fn activate_session(&self, session: AuthSession, persist: bool) -> CoreResult<AuthSession> {
        *self.write_session() = Some(session.clone());
        if persist {
            if let Some(ref store) = self.store {
                store.save_session(session.clone())?;
            }
        }
        Ok(session)
    }

    fn read_session(&self) -> std::sync::RwLockReadGuard<'_, Option<AuthSession>> {
        self.session
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn write_session(&self) -> std::sync::RwLockWriteGuard<'_, Option<AuthSession>> {
        self.session
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}
