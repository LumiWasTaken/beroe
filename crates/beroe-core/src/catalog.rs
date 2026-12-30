use beroe_models::{
    CollectionType, HomeFeed, ImageType, ItemDetailBundle, ItemFilter, LatestLibraryRow,
    LibraryFilters, LibraryQuery, LibraryView, MediaItem, MediaItemKind, PaginatedItems,
    SearchResults,
};
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};

use crate::http::{encode_path_segment, HttpError, HttpResult, JellyfinHttpClient};

pub const DEFAULT_RESUME_LIMIT: u32 = 20;
pub const DEFAULT_NEXT_UP_LIMIT: u32 = 24;
pub const DEFAULT_LATEST_LIMIT: u32 = 16;
pub const DEFAULT_SIMILAR_LIMIT: u32 = 16;
pub const DEFAULT_PERSON_ITEMS_LIMIT: u32 = 40;
pub const DEFAULT_SEARCH_CATEGORY_LIMIT: u32 = 20;
pub const DEFAULT_IMAGE_QUALITY: u8 = 85;
pub const DEFAULT_BACKDROP_QUALITY: u8 = 75;
pub const DEFAULT_CARD_MAX_WIDTH: u32 = 360;
pub const DEFAULT_BACKDROP_MAX_WIDTH: u32 = 1280;

const RESUME_FIELDS: &str = "PrimaryImageAspectRatio,SeriesPrimaryImageTag,ParentThumbImageTag,ParentBackdropImageTags,ParentLogoImageTag,BasicSyncInfo,MediaSources,Overview,Chapters";
const NEXT_UP_FIELDS: &str = "PrimaryImageAspectRatio,SeriesPrimaryImageTag,ParentThumbImageTag,ParentBackdropImageTags,ParentLogoImageTag,MediaSources,Overview,Chapters";
const LATEST_FIELDS: &str = "PrimaryImageAspectRatio,SeriesPrimaryImageTag,ParentThumbImageTag,ParentBackdropImageTags,ParentLogoImageTag,Overview,ChildCount,RecursiveItemCount";
const LIBRARY_FIELDS: &str =
    "PrimaryImageAspectRatio,SeriesPrimaryImageTag,ParentThumbImageTag,ParentBackdropImageTags,ParentLogoImageTag,SortName,Overview,Genres,Tags,CommunityRating,OfficialRating,ChildCount,RecursiveItemCount";
pub const DETAIL_FIELDS: &str =
    "PrimaryImageAspectRatio,SeriesPrimaryImageTag,ParentThumbImageTag,ParentBackdropImageTags,ParentLogoImageTag,Tags,Genres,Studios,People,Chapters,Taglines,OriginalTitle,Status,PremiereDate,EndDate,OfficialRating,CommunityRating,CriticRating,ProductionLocations,MediaSources,MediaStreams,AirDays,AirTime,LocalTrailerCount,SpecialFeatureCount,Overview,ChildCount,RecursiveItemCount";
const SEASON_FIELDS: &str = "PrimaryImageAspectRatio,SeriesPrimaryImageTag,ParentThumbImageTag,ParentBackdropImageTags,ParentLogoImageTag,Overview,ChildCount,RecursiveItemCount";
const EPISODE_FIELDS: &str = "PrimaryImageAspectRatio,SeriesPrimaryImageTag,ParentThumbImageTag,ParentBackdropImageTags,ParentLogoImageTag,Overview,MediaSources,Chapters";
const SIMILAR_FIELDS: &str =
    "PrimaryImageAspectRatio,SeriesPrimaryImageTag,ParentThumbImageTag,ParentBackdropImageTags,ParentLogoImageTag,OriginalTitle,Overview,CommunityRating,OfficialRating,ProductionYear";
const PERSON_FIELDS: &str = "PrimaryImageAspectRatio,OriginalTitle";
const IMAGE_TYPES_ALL: &str = "Primary,Backdrop,Thumb,Logo";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ImageFormat {
    #[default]
    Webp,
    Jpg,
}

impl ImageFormat {
    #[inline]
    pub const fn as_query_str(&self) -> &'static str {
        match self {
            Self::Webp => "webp",
            Self::Jpg => "jpg",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImageUrlParams {
    pub tag: Option<String>,
    pub max_width: Option<u32>,
    pub max_height: Option<u32>,
    pub quality: u8,
    pub format: ImageFormat,
    pub image_index: Option<u32>,
}

impl Default for ImageUrlParams {
    fn default() -> Self {
        Self {
            tag: None,
            max_width: None,
            max_height: None,
            quality: DEFAULT_IMAGE_QUALITY,
            format: ImageFormat::Webp,
            image_index: None,
        }
    }
}

impl ImageUrlParams {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn card_preset(tag: Option<&str>) -> Self {
        Self {
            tag: clean_opt_str(tag),
            max_width: Some(DEFAULT_CARD_MAX_WIDTH),
            ..Self::default()
        }
    }

    pub fn backdrop_preset(tag: Option<&str>) -> Self {
        Self {
            tag: clean_opt_str(tag),
            max_width: Some(DEFAULT_BACKDROP_MAX_WIDTH),
            quality: DEFAULT_BACKDROP_QUALITY,
            ..Self::default()
        }
    }

    pub fn chapter_preset(chapter_index: u32, tag: Option<&str>) -> Self {
        Self {
            tag: clean_opt_str(tag),
            max_width: Some(480),
            image_index: Some(chapter_index),
            ..Self::default()
        }
    }

    pub fn with_tag(mut self, tag: impl Into<String>) -> Self {
        self.tag = clean_opt_str(Some(&tag.into()));
        self
    }

    pub const fn with_max_width(mut self, max_width: u32) -> Self {
        self.max_width = Some(max_width);
        self
    }

    pub const fn with_max_height(mut self, max_height: u32) -> Self {
        self.max_height = Some(max_height);
        self
    }

    pub fn with_quality(mut self, quality: u8) -> Self {
        self.quality = quality.clamp(1, 100);
        self
    }

    pub const fn with_format(mut self, format: ImageFormat) -> Self {
        self.format = format;
        self
    }

    pub const fn with_image_index(mut self, index: u32) -> Self {
        self.image_index = Some(index);
        self
    }

    fn to_query_pairs(&self) -> Vec<(&'static str, String)> {
        let mut pairs = Vec::with_capacity(5);
        if let Some(w) = self.max_width.filter(|&w| w > 0) {
            pairs.push(("maxWidth", w.to_string()));
        }
        if let Some(h) = self.max_height.filter(|&h| h > 0) {
            pairs.push(("maxHeight", h.to_string()));
        }
        pairs.push(("quality", self.quality.clamp(1, 100).to_string()));
        pairs.push(("format", self.format.as_query_str().to_string()));
        if let Some(tag) = self.tag.as_deref().filter(|s| !s.is_empty()) {
            pairs.push(("tag", tag.to_string()));
        }
        pairs
    }
}

#[derive(Clone, Debug)]
pub struct CatalogApi {
    client: JellyfinHttpClient,
}

impl CatalogApi {
    pub const fn new(client: JellyfinHttpClient) -> Self {
        Self { client }
    }

    #[inline]
    pub const fn client(&self) -> &JellyfinHttpClient {
        &self.client
    }

    #[inline]
    pub fn into_client(self) -> JellyfinHttpClient {
        self.client
    }

    pub fn get_user_views(&self, user_id: &str) -> HttpResult<Vec<LibraryView>> {
        let uid = encode_path_segment(user_id)?;
        self.fetch_item_list(&format!("/Users/{uid}/Views"), &[])
    }

    pub fn get_resume_items(
        &self,
        user_id: &str,
        limit: Option<u32>,
    ) -> HttpResult<Vec<MediaItem>> {
        let uid = encode_path_segment(user_id)?;
        let limit_str = limit.unwrap_or(DEFAULT_RESUME_LIMIT).max(1).to_string();
        let query = [
            ("Limit", limit_str.as_str()),
            ("Recursive", "true"),
            ("MediaTypes", "Video"),
            ("Fields", RESUME_FIELDS),
            ("EnableImageTypes", IMAGE_TYPES_ALL),
            ("ImageTypeLimit", "1"),
        ];
        self.fetch_item_list(&format!("/Users/{uid}/Items/Resume"), &query)
    }

    pub fn get_next_up(
        &self,
        user_id: &str,
        series_id: Option<&str>,
        limit: Option<u32>,
    ) -> HttpResult<Vec<MediaItem>> {
        let uid = require_raw_param("user_id", user_id)?;
        let enable_resumable = if series_id.is_some() { "true" } else { "false" };
        let mut owned = vec![
            ("UserId", uid.to_string()),
            (
                "Limit",
                limit.unwrap_or(DEFAULT_NEXT_UP_LIMIT).max(1).to_string(),
            ),
            ("EnableResumable", enable_resumable.to_string()),
            ("Fields", NEXT_UP_FIELDS.to_string()),
            ("EnableImageTypes", IMAGE_TYPES_ALL.to_string()),
            ("ImageTypeLimit", "1".to_string()),
        ];
        if let Some(sid) = clean_opt_str(series_id) {
            owned.push(("SeriesId", sid));
        }
        self.fetch_item_list("/Shows/NextUp", &as_query_refs(&owned))
    }

    pub fn get_latest_media(
        &self,
        user_id: &str,
        parent_id: Option<&str>,
        limit: Option<u32>,
    ) -> HttpResult<Vec<MediaItem>> {
        let uid = encode_path_segment(user_id)?;
        let mut owned = vec![
            (
                "Limit",
                limit.unwrap_or(DEFAULT_LATEST_LIMIT).max(1).to_string(),
            ),
            ("Fields", LATEST_FIELDS.to_string()),
            ("EnableImageTypes", IMAGE_TYPES_ALL.to_string()),
            ("ImageTypeLimit", "1".to_string()),
        ];
        if let Some(pid) = clean_opt_str(parent_id) {
            owned.push(("ParentId", pid));
        }
        self.fetch_item_list(
            &format!("/Users/{uid}/Items/Latest"),
            &as_query_refs(&owned),
        )
    }

    pub fn get_home_feed(&self, user_id: &str) -> HttpResult<HomeFeed> {
        let views = self.get_user_views(user_id)?;
        let resume = self.get_resume_items(user_id, Some(DEFAULT_RESUME_LIMIT))?;
        let next_up = self.get_next_up(user_id, None, Some(DEFAULT_NEXT_UP_LIMIT))?;
        let mut latest_rows = Vec::new();
        for view in &views {
            if matches!(
                view.collection_type,
                CollectionType::Playlists
                    | CollectionType::LiveTv
                    | CollectionType::BoxSets
                    | CollectionType::Folders
            ) {
                continue;
            }
            let items =
                self.get_latest_media(user_id, Some(&view.id), Some(DEFAULT_LATEST_LIMIT))?;
            if !items.is_empty() {
                latest_rows.push(LatestLibraryRow {
                    view: view.clone(),
                    items,
                });
            }
        }
        Ok(HomeFeed {
            views,
            resume,
            next_up,
            latest_rows,
        })
    }

    pub fn get_library_items(
        &self,
        user_id: &str,
        query: &LibraryQuery,
    ) -> HttpResult<PaginatedItems<MediaItem>> {
        let uid = encode_path_segment(user_id)?;
        let path = format!("/Users/{uid}/Items");
        let mut owned = Vec::with_capacity(14);

        if let Some(pid) = clean_opt_str(query.parent_id.as_deref()) {
            owned.push(("ParentId", pid));
        }
        if let Some(kinds_csv) = query.include_item_types_csv() {
            owned.push(("IncludeItemTypes", kinds_csv));
        }
        let sort_by = if query.folder_first && query.sort_by != beroe_models::SortField::Random {
            format!("IsFolder,{}", query.sort_by.as_jellyfin_str())
        } else {
            query.sort_by.as_jellyfin_str().to_string()
        };
        owned.push(("SortBy", sort_by));
        owned.push(("SortOrder", query.sort_order.as_jellyfin_str().to_string()));
        if !query.filters.is_empty() {
            let flt: Vec<&str> = query
                .filters
                .iter()
                .map(ItemFilter::as_jellyfin_str)
                .collect();
            owned.push(("Filters", flt.join(",")));
        }
        let genres: Vec<&str> = query
            .genres
            .iter()
            .map(|g| g.trim())
            .filter(|g| !g.is_empty())
            .collect();
        if !genres.is_empty() {
            owned.push(("Genres", genres.join("|")));
        }
        let tags: Vec<&str> = query
            .tags
            .iter()
            .map(|t| t.trim())
            .filter(|t| !t.is_empty())
            .collect();
        if !tags.is_empty() {
            owned.push(("Tags", tags.join("|")));
        }
        if !query.years.is_empty() {
            let years: Vec<String> = query.years.iter().map(u16::to_string).collect();
            owned.push(("Years", years.join(",")));
        }
        // Jellyfin's '#' bucket for leading digits/punctuation uses `NameLessThan=A`.
        if let Some(alpha) = clean_opt_str(query.name_starts_with.as_deref()) {
            owned.push(if alpha == "#" {
                ("NameLessThan", "A".to_string())
            } else {
                ("NameStartsWith", alpha)
            });
        }
        if let Some(term) = clean_opt_str(query.search_term.as_deref()) {
            owned.push(("SearchTerm", term));
        }
        owned.push((
            "Recursive",
            if query.recursive { "true" } else { "false" }.to_string(),
        ));
        owned.push(("StartIndex", query.start_index.to_string()));
        if query.limit > 0 {
            owned.push(("Limit", query.limit.to_string()));
        }
        owned.push(("Fields", LIBRARY_FIELDS.to_string()));
        owned.push(("EnableImageTypes", IMAGE_TYPES_ALL.to_string()));
        owned.push(("ImageTypeLimit", "1".to_string()));

        let refs = as_query_refs(&owned);
        let val: Value = self.client.get_json_query(&path, &refs)?;
        let url = self.client.endpoint_url_with_query(&path, &refs)?;
        let (raw_items, total_opt, start_opt) = unpack_envelope(val, &url)?;
        let items: Vec<MediaItem> = decode_normalized_vec(raw_items, &url)?;
        let total_record_count = total_opt.unwrap_or(items.len() as u32);
        Ok(PaginatedItems {
            items,
            total_record_count,
            start_index: start_opt.unwrap_or(query.start_index),
        })
    }

    pub fn get_library_filters(
        &self,
        user_id: &str,
        parent_id: Option<&str>,
        include_item_types: &[MediaItemKind],
    ) -> HttpResult<LibraryFilters> {
        let uid = require_raw_param("user_id", user_id)?;
        let mut owned = vec![
            ("UserId", uid.to_string()),
            ("Recursive", "true".to_string()),
        ];
        if let Some(pid) = clean_opt_str(parent_id) {
            owned.push(("ParentId", pid));
        }
        let kinds: Vec<&str> = include_item_types
            .iter()
            .filter_map(MediaItemKind::as_jellyfin_str)
            .collect();
        if !kinds.is_empty() {
            owned.push(("IncludeItemTypes", kinds.join(",")));
        }
        let refs = as_query_refs(&owned);
        let mut val: Value = self.client.get_json_query("/Items/Filters2", &refs)?;
        prune_null_and_negative(&mut val);
        let url = self
            .client
            .endpoint_url_with_query("/Items/Filters2", &refs)?;
        serde_json::from_value(val).map_err(|err| HttpError::Json {
            url,
            message: err.to_string(),
        })
    }

    pub fn get_genres(
        &self,
        user_id: &str,
        parent_id: Option<&str>,
        include_item_types: &[MediaItemKind],
    ) -> HttpResult<Vec<String>> {
        let uid = require_raw_param("user_id", user_id)?;
        let mut owned = vec![
            ("UserId", uid.to_string()),
            ("Recursive", "true".to_string()),
            ("SortBy", "SortName".to_string()),
            ("SortOrder", "Ascending".to_string()),
        ];
        if let Some(pid) = clean_opt_str(parent_id) {
            owned.push(("ParentId", pid));
        }
        let kinds: Vec<&str> = include_item_types
            .iter()
            .filter_map(MediaItemKind::as_jellyfin_str)
            .collect();
        if !kinds.is_empty() {
            owned.push(("IncludeItemTypes", kinds.join(",")));
        }
        let items: Vec<MediaItem> = self.fetch_item_list("/Genres", &as_query_refs(&owned))?;
        Ok(items
            .into_iter()
            .map(|item| item.name)
            .filter(|name| !name.trim().is_empty())
            .collect())
    }

    pub fn get_item_detail(&self, user_id: &str, item_id: &str) -> HttpResult<MediaItem> {
        let path = format!(
            "/Users/{}/Items/{}",
            encode_path_segment(user_id)?,
            encode_path_segment(item_id)?,
        );
        let query = [("Fields", DETAIL_FIELDS)];
        let mut val: Value = self.client.get_json_query(&path, &query)?;
        normalize_item_value(&mut val);
        let url = self.client.endpoint_url_with_query(&path, &query)?;
        serde_json::from_value(val).map_err(|err| HttpError::Json {
            url,
            message: err.to_string(),
        })
    }

    pub fn get_special_features(&self, user_id: &str, item_id: &str) -> HttpResult<Vec<MediaItem>> {
        let path = format!(
            "/Users/{}/Items/{}/SpecialFeatures",
            encode_path_segment(user_id)?,
            encode_path_segment(item_id)?,
        );
        let query = [
            ("Fields", EPISODE_FIELDS),
            ("EnableImageTypes", IMAGE_TYPES_ALL),
            ("ImageTypeLimit", "1"),
        ];
        self.fetch_item_list(&path, &query)
    }

    pub fn get_local_trailers(&self, user_id: &str, item_id: &str) -> HttpResult<Vec<MediaItem>> {
        let path = format!(
            "/Users/{}/Items/{}/LocalTrailers",
            encode_path_segment(user_id)?,
            encode_path_segment(item_id)?,
        );
        let query = [
            ("Fields", EPISODE_FIELDS),
            ("EnableImageTypes", IMAGE_TYPES_ALL),
            ("ImageTypeLimit", "1"),
        ];
        self.fetch_item_list(&path, &query)
    }

    pub fn get_item_detail_bundle(
        &self,
        user_id: &str,
        item_id: &str,
    ) -> HttpResult<ItemDetailBundle> {
        let item = self.get_item_detail(user_id, item_id)?;
        let mut next_up = None;
        let mut seasons = Vec::new();
        let mut episodes = Vec::new();
        match item.kind {
            MediaItemKind::Series => {
                next_up = self
                    .get_next_up(user_id, Some(&item.id), Some(1))?
                    .into_iter()
                    .next();
                seasons = self.get_seasons(user_id, &item.id)?;
                let initial_season = next_up
                    .as_ref()
                    .and_then(|ep| ep.season_id.as_deref())
                    .and_then(|sid| seasons.iter().find(|s| s.id == sid))
                    .or_else(|| seasons.iter().find(|s| s.index_number != Some(0)))
                    .or_else(|| seasons.first());
                if let Some(season) = initial_season {
                    episodes = self.get_episodes(user_id, &item.id, Some(&season.id))?;
                }
            }
            MediaItemKind::Season => {
                if let Some(series_id) = item.series_id.as_deref() {
                    episodes = self.get_episodes(user_id, series_id, Some(&item.id))?;
                }
            }
            _ => {}
        }

        let local_trailers = if item.local_trailer_count.unwrap_or(0) > 0 {
            self.get_local_trailers(user_id, &item.id)
                .unwrap_or_default()
        } else {
            Vec::new()
        };

        let extras = if matches!(
            item.kind,
            MediaItemKind::Movie | MediaItemKind::Series | MediaItemKind::Season
        ) && item.special_feature_count != Some(0)
        {
            self.get_special_features(user_id, &item.id)
                .unwrap_or_default()
        } else {
            Vec::new()
        };

        let (person_credits, similar) = match item.kind {
            MediaItemKind::Person => {
                let credits = self
                    .get_person_items(user_id, &item.id, Some(DEFAULT_PERSON_ITEMS_LIMIT))
                    .unwrap_or_default();
                (credits.clone(), credits)
            }
            MediaItemKind::BoxSet | MediaItemKind::Folder | MediaItemKind::CollectionFolder => {
                let children = self
                    .get_library_items(
                        user_id,
                        &LibraryQuery {
                            parent_id: Some(item.id.clone()),
                            recursive: false,
                            folder_first: item.kind != MediaItemKind::BoxSet,
                            ..LibraryQuery::default()
                        },
                    )
                    .map(|p| p.items)
                    .unwrap_or_default();
                (Vec::new(), children)
            }
            _ => (
                Vec::new(),
                self.get_similar_items(user_id, &item.id, Some(DEFAULT_SIMILAR_LIMIT))
                    .unwrap_or_default(),
            ),
        };

        Ok(ItemDetailBundle {
            item,
            next_up,
            seasons,
            episodes,
            similar,
            extras,
            local_trailers,
            person_credits,
        })
    }

    pub fn get_seasons(&self, user_id: &str, series_id: &str) -> HttpResult<Vec<MediaItem>> {
        let uid = require_raw_param("user_id", user_id)?;
        let sid = encode_path_segment(series_id)?;
        let query = [
            ("UserId", uid),
            ("Fields", SEASON_FIELDS),
            ("EnableImageTypes", IMAGE_TYPES_ALL),
            ("ImageTypeLimit", "1"),
        ];
        self.fetch_item_list(&format!("/Shows/{sid}/Seasons"), &query)
    }

    pub fn get_episodes(
        &self,
        user_id: &str,
        series_id: &str,
        season_id: Option<&str>,
    ) -> HttpResult<Vec<MediaItem>> {
        let uid = require_raw_param("user_id", user_id)?;
        let sid = encode_path_segment(series_id)?;
        let mut owned = vec![
            ("UserId", uid.to_string()),
            ("Fields", EPISODE_FIELDS.to_string()),
            ("EnableImageTypes", IMAGE_TYPES_ALL.to_string()),
            ("ImageTypeLimit", "1".to_string()),
        ];
        if let Some(season) = clean_opt_str(season_id) {
            owned.push(("SeasonId", season));
        }
        self.fetch_item_list(&format!("/Shows/{sid}/Episodes"), &as_query_refs(&owned))
    }

    pub fn get_similar_items(
        &self,
        user_id: &str,
        item_id: &str,
        limit: Option<u32>,
    ) -> HttpResult<Vec<MediaItem>> {
        let uid = require_raw_param("user_id", user_id)?;
        let iid = encode_path_segment(item_id)?;
        let limit_str = limit.unwrap_or(DEFAULT_SIMILAR_LIMIT).max(1).to_string();
        let query = [
            ("UserId", uid),
            ("Limit", limit_str.as_str()),
            ("Fields", SIMILAR_FIELDS),
            ("EnableImageTypes", IMAGE_TYPES_ALL),
            ("ImageTypeLimit", "1"),
        ];
        self.fetch_item_list(&format!("/Items/{iid}/Similar"), &query)
    }

    pub fn get_person_items(
        &self,
        user_id: &str,
        person_id: &str,
        limit: Option<u32>,
    ) -> HttpResult<Vec<MediaItem>> {
        let uid = encode_path_segment(user_id)?;
        let pid = require_raw_param("person_id", person_id)?;
        let limit_str = limit.unwrap_or(DEFAULT_SIMILAR_LIMIT).max(1).to_string();
        let query = [
            ("PersonIds", pid),
            ("Recursive", "true"),
            ("IncludeItemTypes", "Movie,Series"),
            ("SortBy", "PremiereDate,SortName"),
            ("SortOrder", "Descending"),
            ("Limit", limit_str.as_str()),
            ("Fields", SIMILAR_FIELDS),
            ("EnableImageTypes", IMAGE_TYPES_ALL),
            ("ImageTypeLimit", "1"),
        ];
        self.fetch_item_list(&format!("/Users/{uid}/Items"), &query)
    }

    pub fn search_items(
        &self,
        user_id: &str,
        search_term: &str,
        limit_per_category: Option<u32>,
    ) -> HttpResult<SearchResults> {
        let uid_seg = encode_path_segment(user_id)?;
        let uid_raw = require_raw_param("user_id", user_id)?;
        let trimmed = search_term.trim();
        if trimmed.is_empty() {
            return Ok(SearchResults::default());
        }
        let per_cat = limit_per_category
            .unwrap_or(DEFAULT_SEARCH_CATEGORY_LIMIT)
            .max(1);
        let primary_limit = per_cat.saturating_mul(3).to_string();
        let category_limit = per_cat.to_string();
        let items_path = format!("/Users/{uid_seg}/Items");

        // Collections, episodes, and people are queried separately so Movie/Series hits
        // cannot crowd out BoxSet or Episode results under a shared `Limit`.
        let primary_query = [
            ("SearchTerm", trimmed),
            ("Recursive", "true"),
            ("IncludeItemTypes", "Movie,Series"),
            ("Limit", primary_limit.as_str()),
            ("Fields", SIMILAR_FIELDS),
            ("EnableImageTypes", IMAGE_TYPES_ALL),
            ("ImageTypeLimit", "1"),
        ];
        let mut results = bucket_items(self.fetch_item_list(&items_path, &primary_query)?, per_cat);

        let collections_query = [
            ("SearchTerm", trimmed),
            ("Recursive", "true"),
            ("IncludeItemTypes", "BoxSet"),
            ("Limit", category_limit.as_str()),
            ("Fields", SIMILAR_FIELDS),
            ("EnableImageTypes", IMAGE_TYPES_ALL),
            ("ImageTypeLimit", "1"),
        ];
        if let Ok(collections) = self.fetch_item_list(&items_path, &collections_query) {
            push_typed_items(
                &mut results.collections,
                collections,
                MediaItemKind::BoxSet,
                per_cat,
                true,
            );
        }

        let episodes_query = [
            ("SearchTerm", trimmed),
            ("Recursive", "true"),
            ("IncludeItemTypes", "Episode"),
            ("Limit", category_limit.as_str()),
            ("Fields", SIMILAR_FIELDS),
            ("EnableImageTypes", IMAGE_TYPES_ALL),
            ("ImageTypeLimit", "1"),
        ];
        push_typed_items(
            &mut results.episodes,
            self.fetch_item_list(&items_path, &episodes_query)?,
            MediaItemKind::Episode,
            per_cat,
            true,
        );

        let persons_query = [
            ("UserId", uid_raw),
            ("SearchTerm", trimmed),
            ("Limit", category_limit.as_str()),
            ("Fields", PERSON_FIELDS),
            ("EnableImageTypes", "Primary"),
            ("ImageTypeLimit", "1"),
        ];
        if let Ok(people) = self.fetch_item_list("/Persons", &persons_query) {
            push_typed_items(
                &mut results.people,
                people,
                MediaItemKind::Person,
                per_cat,
                false,
            );
        }
        Ok(results)
    }

    pub fn get_favorites(
        &self,
        user_id: &str,
        limit_per_category: Option<u32>,
    ) -> HttpResult<SearchResults> {
        let uid_seg = encode_path_segment(user_id)?;
        let uid_raw = require_raw_param("user_id", user_id)?;
        let per_cat = limit_per_category
            .unwrap_or(DEFAULT_SEARCH_CATEGORY_LIMIT)
            .max(1);
        let primary_limit = per_cat.saturating_mul(3).to_string();
        let category_limit = per_cat.to_string();
        let items_path = format!("/Users/{uid_seg}/Items");

        let primary_query = [
            ("Filters", "IsFavorite"),
            ("Recursive", "true"),
            ("IncludeItemTypes", "Movie,Series"),
            ("SortBy", "SortName"),
            ("SortOrder", "Ascending"),
            ("Limit", primary_limit.as_str()),
            ("Fields", SIMILAR_FIELDS),
            ("EnableImageTypes", IMAGE_TYPES_ALL),
            ("ImageTypeLimit", "1"),
        ];
        let mut results = bucket_items(self.fetch_item_list(&items_path, &primary_query)?, per_cat);

        let collections_query = [
            ("Filters", "IsFavorite"),
            ("Recursive", "true"),
            ("IncludeItemTypes", "BoxSet"),
            ("SortBy", "SortName"),
            ("SortOrder", "Ascending"),
            ("Limit", category_limit.as_str()),
            ("Fields", SIMILAR_FIELDS),
            ("EnableImageTypes", IMAGE_TYPES_ALL),
            ("ImageTypeLimit", "1"),
        ];
        if let Ok(collections) = self.fetch_item_list(&items_path, &collections_query) {
            push_typed_items(
                &mut results.collections,
                collections,
                MediaItemKind::BoxSet,
                per_cat,
                true,
            );
        }

        let episodes_query = [
            ("Filters", "IsFavorite"),
            ("Recursive", "true"),
            ("IncludeItemTypes", "Episode"),
            ("SortBy", "SortName"),
            ("SortOrder", "Ascending"),
            ("Limit", category_limit.as_str()),
            ("Fields", SIMILAR_FIELDS),
            ("EnableImageTypes", IMAGE_TYPES_ALL),
            ("ImageTypeLimit", "1"),
        ];
        push_typed_items(
            &mut results.episodes,
            self.fetch_item_list(&items_path, &episodes_query)?,
            MediaItemKind::Episode,
            per_cat,
            true,
        );

        let persons_query = [
            ("UserId", uid_raw),
            ("IsFavorite", "true"),
            ("Limit", category_limit.as_str()),
            ("Fields", PERSON_FIELDS),
            ("EnableImageTypes", "Primary"),
            ("ImageTypeLimit", "1"),
        ];
        if let Ok(people) = self.fetch_item_list("/Persons", &persons_query) {
            push_typed_items(
                &mut results.people,
                people,
                MediaItemKind::Person,
                per_cat,
                false,
            );
        }
        Ok(results)
    }

    pub fn set_played(&self, user_id: &str, item_id: &str, played: bool) -> HttpResult<()> {
        self.set_user_item_flag(user_id, "PlayedItems", item_id, played)
    }

    pub fn set_favorite(&self, user_id: &str, item_id: &str, favorite: bool) -> HttpResult<()> {
        self.set_user_item_flag(user_id, "FavoriteItems", item_id, favorite)
    }

    pub fn item_image_url(
        &self,
        item_id: &str,
        image_type: ImageType,
        params: &ImageUrlParams,
    ) -> HttpResult<String> {
        let path = item_image_path(item_id, image_type, params.image_index)?;
        let owned = params.to_query_pairs();
        self.client
            .endpoint_url_with_query(&path, &as_query_refs(&owned))
    }

    pub fn user_avatar_url(&self, user_id: &str, params: &ImageUrlParams) -> HttpResult<String> {
        let uid = encode_path_segment(user_id)?;
        let owned = params.to_query_pairs();
        self.client.endpoint_url_with_query(
            &format!("/Users/{uid}/Images/Primary"),
            &as_query_refs(&owned),
        )
    }

    pub fn fetch_item_image_bytes(
        &self,
        item_id: &str,
        image_type: ImageType,
        params: &ImageUrlParams,
    ) -> HttpResult<Vec<u8>> {
        let path = item_image_path(item_id, image_type, params.image_index)?;
        let owned = params.to_query_pairs();
        self.client.get_bytes_query(&path, &as_query_refs(&owned))
    }

    fn set_user_item_flag(
        &self,
        user_id: &str,
        collection: &str,
        item_id: &str,
        enabled: bool,
    ) -> HttpResult<()> {
        let path = format!(
            "/Users/{}/{collection}/{}",
            encode_path_segment(user_id)?,
            encode_path_segment(item_id)?,
        );
        if enabled {
            self.client.post_empty_no_content(&path)
        } else {
            self.client.delete_no_content(&path)
        }
    }

    fn fetch_item_list<T: DeserializeOwned>(
        &self,
        path: &str,
        query: &[(&str, &str)],
    ) -> HttpResult<Vec<T>> {
        let val: Value = self.client.get_json_query(path, query)?;
        let url = self.client.endpoint_url_with_query(path, query)?;
        let (raw_items, _, _) = unpack_envelope(val, &url)?;
        decode_normalized_vec(raw_items, &url)
    }
}

fn as_query_refs<'a>(owned: &'a [(&'a str, String)]) -> Vec<(&'a str, &'a str)> {
    owned.iter().map(|(k, v)| (*k, v.as_str())).collect()
}

fn item_image_path(item_id: &str, image_type: ImageType, index: Option<u32>) -> HttpResult<String> {
    let iid = encode_path_segment(item_id)?;
    let seg = image_type.as_path_segment();
    let effective_idx = index.or_else(|| image_type.chapter_index());
    Ok(match effective_idx {
        Some(idx) => format!("/Items/{iid}/Images/{seg}/{idx}"),
        None => format!("/Items/{iid}/Images/{seg}"),
    })
}

fn require_raw_param<'a>(name: &str, value: &'a str) -> HttpResult<&'a str> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(HttpError::InvalidUrl {
            url: value.to_string(),
            reason: format!("empty {name}"),
        });
    }
    Ok(trimmed)
}

fn clean_opt_str(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
}

fn bucket_items(items: Vec<MediaItem>, per_cat: u32) -> SearchResults {
    let cap = per_cat as usize;
    let mut out = SearchResults::default();
    for item in items {
        match item.kind {
            MediaItemKind::Movie if out.movies.len() < cap => out.movies.push(item),
            MediaItemKind::Series if out.series.len() < cap => out.series.push(item),
            MediaItemKind::Episode if out.episodes.len() < cap => out.episodes.push(item),
            MediaItemKind::Person if out.people.len() < cap => out.people.push(item),
            MediaItemKind::BoxSet if out.collections.len() < cap => out.collections.push(item),
            _ => {}
        }
    }
    out
}

fn push_typed_items(
    dest: &mut Vec<MediaItem>,
    items: Vec<MediaItem>,
    fallback_kind: MediaItemKind,
    cap: u32,
    strict_kind: bool,
) {
    let cap = cap as usize;
    for mut item in items {
        if dest.len() >= cap {
            break;
        }
        // `/Persons` frequently omits `Type` on wire items.
        if item.kind == MediaItemKind::Unknown {
            item.kind = fallback_kind.clone();
        }
        if !strict_kind || item.kind == fallback_kind {
            dest.push(item);
        }
    }
}

fn unpack_envelope(val: Value, url: &str) -> HttpResult<(Vec<Value>, Option<u32>, Option<u32>)> {
    match val {
        Value::Array(arr) => Ok((arr, None, None)),
        Value::Object(mut map) => {
            let total = map
                .get("TotalRecordCount")
                .or_else(|| map.get("total_record_count"))
                .and_then(Value::as_u64)
                .and_then(|n| u32::try_from(n).ok());
            let start = map
                .get("StartIndex")
                .or_else(|| map.get("start_index"))
                .and_then(Value::as_u64)
                .and_then(|n| u32::try_from(n).ok());
            match map.remove("Items").or_else(|| map.remove("items")) {
                Some(Value::Array(arr)) => Ok((arr, total, start)),
                None => Ok((Vec::new(), total, start)),
                Some(_) => Err(HttpError::Json {
                    url: url.to_string(),
                    message: "Items is not a JSON array".to_string(),
                }),
            }
        }
        _ => Err(HttpError::Json {
            url: url.to_string(),
            message: "expected QueryResult object or JSON array".to_string(),
        }),
    }
}

fn decode_normalized_vec<T: DeserializeOwned>(raw: Vec<Value>, url: &str) -> HttpResult<Vec<T>> {
    raw.into_iter()
        .map(|mut item| {
            normalize_item_value(&mut item);
            serde_json::from_value(item).map_err(|err| HttpError::Json {
                url: url.to_string(),
                message: err.to_string(),
            })
        })
        .collect()
}

// Jellyfin emits `-1` for unset indices, explicit `null` values, nested `ImageTags` /
// `ImageBlurHashes` maps, float `CriticRating`, and `{Name, Id}` studio objects.
fn normalize_item_value(val: &mut Value) {
    prune_null_and_negative(val);
    let Some(obj) = val.as_object_mut() else {
        return;
    };

    if let Some(Value::Object(tags)) = obj.get("ImageTags").cloned() {
        for (slot, dest) in [
            ("Primary", "PrimaryImageTag"),
            ("Thumb", "ThumbImageTag"),
            ("Logo", "LogoImageTag"),
            ("Banner", "BannerImageTag"),
        ] {
            insert_if_missing(obj, dest, tags.get(slot));
        }
    }

    if let Some(Value::Object(hashes)) = obj.get("ImageBlurHashes").cloned() {
        let p_tag = first_str(
            obj,
            &[
                "PrimaryImageTag",
                "SeriesPrimaryImageTag",
                "ParentPrimaryImageTag",
                "AlbumPrimaryImageTag",
            ],
        );
        let b_tag = first_array_str(obj, "BackdropImageTags")
            .or_else(|| first_array_str(obj, "ParentBackdropImageTags"))
            .map(str::to_owned);
        let t_tag = first_str(
            obj,
            &[
                "ThumbImageTag",
                "thumb_image_tag",
                "SeriesThumbImageTag",
                "ParentThumbImageTag",
            ],
        );
        let l_tag = first_str(
            obj,
            &["LogoImageTag", "logo_image_tag", "ParentLogoImageTag"],
        );
        let ban_tag = first_str(obj, &["BannerImageTag", "banner_image_tag"]);

        for (dest, slot, tag) in [
            ("primary_blurhash", "Primary", p_tag.as_deref()),
            ("backdrop_blurhash", "Backdrop", b_tag.as_deref()),
            ("thumb_blurhash", "Thumb", t_tag.as_deref()),
            ("logo_blurhash", "Logo", l_tag.as_deref()),
            ("banner_blurhash", "Banner", ban_tag.as_deref()),
        ] {
            set_blurhash(obj, dest, &hashes, slot, tag);
        }
    }

    if let Some(cr) = obj.get("CriticRating").and_then(Value::as_f64) {
        obj.insert(
            "CriticRating".to_string(),
            Value::from(cr.round().clamp(0.0, 100.0) as u64),
        );
    }

    if let Some(Value::Array(studios)) = obj.remove("Studios") {
        let names: Vec<Value> = studios
            .into_iter()
            .filter_map(|entry| match entry {
                Value::String(s) if !s.trim().is_empty() => Some(Value::String(s)),
                Value::Object(mut m) => match m.remove("Name").or_else(|| m.remove("name")) {
                    Some(Value::String(s)) if !s.trim().is_empty() => Some(Value::String(s)),
                    _ => None,
                },
                _ => None,
            })
            .collect();
        obj.entry("studios".to_string())
            .or_insert(Value::Array(names));
    }

    if let Some(Value::Array(chapters)) = obj.get_mut("Chapters") {
        for (idx, ch) in chapters.iter_mut().enumerate() {
            if let Value::Object(ch_map) = ch {
                ch_map
                    .entry("index".to_string())
                    .or_insert_with(|| Value::from(idx as u64));
            }
        }
    }

    if let Some(Value::Array(people)) = obj.get_mut("People") {
        for person in people.iter_mut() {
            if let Value::Object(p_map) = person {
                if let Some(Value::Object(p_hashes)) = p_map.get("ImageBlurHashes").cloned() {
                    let tag = first_str(p_map, &["PrimaryImageTag"]);
                    set_blurhash(
                        p_map,
                        "primary_blurhash",
                        &p_hashes,
                        "Primary",
                        tag.as_deref(),
                    );
                }
            }
        }
    }
}

fn prune_null_and_negative(val: &mut Value) {
    match val {
        Value::Object(map) => {
            map.retain(|_, v| {
                !v.is_null()
                    && !v.as_i64().is_some_and(|n| n < 0)
                    && !v.as_f64().is_some_and(|n| !n.is_finite() || n < 0.0)
            });
            for child in map.values_mut() {
                prune_null_and_negative(child);
            }
        }
        Value::Array(arr) => {
            arr.retain(|v| !v.is_null());
            arr.iter_mut().for_each(prune_null_and_negative);
        }
        _ => {}
    }
}

fn first_str(obj: &Map<String, Value>, keys: &[&str]) -> Option<String> {
    keys.iter()
        .find_map(|&k| obj.get(k).and_then(Value::as_str))
        .map(str::to_owned)
}

fn insert_if_missing(obj: &mut Map<String, Value>, key: &str, candidate: Option<&Value>) {
    if !obj.contains_key(key) {
        if let Some(Value::String(s)) =
            candidate.filter(|v| v.as_str().is_some_and(|s| !s.is_empty()))
        {
            obj.insert(key.to_string(), Value::String(s.clone()));
        }
    }
}

fn first_array_str<'a>(obj: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    obj.get(key)?.as_array()?.first()?.as_str()
}

fn set_blurhash(
    obj: &mut Map<String, Value>,
    dest_key: &str,
    hashes: &Map<String, Value>,
    slot: &str,
    preferred_tag: Option<&str>,
) {
    if obj.contains_key(dest_key) {
        return;
    }
    let Some(Value::Object(slot_map)) = hashes.get(slot) else {
        return;
    };
    let chosen = preferred_tag
        .and_then(|t| slot_map.get(t))
        .or_else(|| slot_map.values().next())
        .and_then(Value::as_str);
    if let Some(hash) = chosen.filter(|s| !s.is_empty()) {
        obj.insert(dest_key.to_string(), Value::String(hash.to_string()));
    }
}

#[cfg(test)]
mod tests {
    use std::error::Error;
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    use std::thread;

    use beroe_models::{SortField, SortOrder};

    use crate::http::ClientIdentity;

    use super::*;

    type TestResult = Result<(), Box<dyn Error>>;

    fn accept_json(
        listener: &TcpListener,
        check: impl FnOnce(&str) -> bool,
        body: &str,
    ) -> Result<(), String> {
        let (mut stream, _) = listener.accept().map_err(|e| e.to_string())?;
        let mut reader = BufReader::new(stream.try_clone().map_err(|e| e.to_string())?);
        let mut first = String::new();
        reader.read_line(&mut first).map_err(|e| e.to_string())?;
        loop {
            let mut line = String::new();
            if reader.read_line(&mut line).map_err(|e| e.to_string())? == 0 || line == "\r\n" {
                break;
            }
        }
        if !check(&first) {
            return Err(format!("unexpected request line: {first}"));
        }
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len(),
        );
        stream.write_all(resp.as_bytes()).map_err(|e| e.to_string())
    }

    #[test]
    fn resized_image_url_builder_enforces_bounds_quality_and_format() -> TestResult {
        let client = JellyfinHttpClient::new(
            "https://media.example.com/jellyfin/",
            ClientIdentity::new("TV Client", "dev-img-1"),
        )?;
        let api = CatalogApi::new(client);

        let card_url = api.item_image_url(
            "movie-42",
            ImageType::Primary,
            &ImageUrlParams::card_preset(Some("tag-abc")),
        )?;
        assert_eq!(
            card_url,
            "https://media.example.com/jellyfin/Items/movie-42/Images/Primary?maxWidth=360&quality=85&format=webp&tag=tag-abc"
        );

        let custom = ImageUrlParams::new()
            .with_max_width(1280)
            .with_max_height(720)
            .with_quality(85)
            .with_format(ImageFormat::Jpg)
            .with_image_index(1)
            .with_tag("bg-01");
        let bg_url = api.item_image_url("series-9", ImageType::Backdrop, &custom)?;
        assert_eq!(
            bg_url,
            "https://media.example.com/jellyfin/Items/series-9/Images/Backdrop/1?maxWidth=1280&maxHeight=720&quality=85&format=jpg&tag=bg-01"
        );
        let avatar_url =
            api.user_avatar_url("u-7", &ImageUrlParams::backdrop_preset(Some("av1")))?;
        assert_eq!(
            avatar_url,
            "https://media.example.com/jellyfin/Users/u-7/Images/Primary?maxWidth=1280&quality=75&format=webp&tag=av1"
        );
        for bad in ["   ", ".", ".."] {
            assert!(api
                .item_image_url(bad, ImageType::Primary, &ImageUrlParams::default())
                .is_err());
        }
        assert!(api.get_user_views("..").is_err());
        let encoded_url = api.item_image_url(
            "id/with?special#chars [1]",
            ImageType::Primary,
            &ImageUrlParams::card_preset(None),
        )?;
        assert!(encoded_url
            .contains("/Items/id%2Fwith%3Fspecial%23chars%20%5B1%5D/Images/Primary?maxWidth=360"));
        Ok(())
    }

    #[test]
    fn catalog_endpoints_parse_jellyfin_dtos_search_detail_and_mutate_state() -> TestResult {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let addr = listener.local_addr()?;

        let handle = thread::spawn(move || -> Result<(), String> {
            accept_json(
                &listener,
                |r| r.starts_with("GET /Users/u-1/Views "),
                r#"{"Items":[{"Id":"v-1","Name":"Movies","CollectionType":"movies","ImageTags":{"Primary":"vt"},"ImageBlurHashes":{"Primary":{"vt":"BH1"}}}]}"#,
            )?;
            accept_json(
                &listener,
                |r| r.starts_with("GET /Users/u-1/Items/Resume?"),
                r#"{"Items":[{"Id":"ep-1","Name":"Pilot","Type":"Episode","UserData":{"PlaybackPositionTicks":600000000}}]}"#,
            )?;
            accept_json(
                &listener,
                |r| r.starts_with("GET /Shows/NextUp?"),
                r#"{"Items":[{"Id":"ep-2","Name":"Second","Type":"Episode"}]}"#,
            )?;
            accept_json(
                &listener,
                |r| r.contains("/Users/u-1/Items/Latest?"),
                r#"[{"Id":"m-9","Name":"Arrival","Type":"Movie"}]"#,
            )?;
            accept_json(
                &listener,
                |r| {
                    r.contains("ParentId=v-1")
                        && r.contains("NameLessThan=A")
                        && r.contains("IncludeItemTypes=Movie%2CSeries")
                        && r.contains("Filters=IsUnplayed")
                        && r.contains("Tags=Mecha%7CSeinen")
                },
                r#"{"Items":[{"Id":"m-1","Name":"2001","Type":"Movie","CriticRating":92.4,"DefaultSubtitleStreamIndex":-1,"Studios":[{"Name":"Metro"}],"ImageTags":{"Primary":"pt","Logo":"lt"},"Chapters":[{"Name":"Intro","StartPositionTicks":0}]}],"TotalRecordCount":99,"StartIndex":60}"#,
            )?;
            accept_json(
                &listener,
                |r| r.starts_with("GET /Users/u-1/Items/sr-1?Fields="),
                r#"{"Id":"sr-1","Name":"SciShow","Type":"Series"}"#,
            )?;
            accept_json(
                &listener,
                |r| r.contains("SeriesId=sr-1"),
                r#"{"Items":[{"Id":"ep-3","Name":"NextEp","Type":"Episode"}]}"#,
            )?;
            accept_json(
                &listener,
                |r| r.starts_with("GET /Shows/sr-1/Seasons?"),
                r#"{"Items":[{"Id":"sn-1","Name":"Season 1","Type":"Season"}]}"#,
            )?;
            accept_json(
                &listener,
                |r| r.contains("SeasonId=sn-1"),
                r#"{"Items":[{"Id":"ep-1","Name":"Ep 1","Type":"Episode"}]}"#,
            )?;
            accept_json(
                &listener,
                |r| r.starts_with("GET /Users/u-1/Items/sr-1/SpecialFeatures?"),
                r#"[{"Id":"sp-1","Name":"NCOP","Type":"Video"}]"#,
            )?;
            accept_json(
                &listener,
                |r| r.starts_with("GET /Items/sr-1/Similar?"),
                r#"{"Items":[{"Id":"sr-2","Name":"OtherShow","Type":"Series"}]}"#,
            )?;
            accept_json(
                &listener,
                |r| r.starts_with("GET /Users/u-1/Items/va-1?Fields="),
                r#"{"Id":"va-1","Name":"Voice Actor","Type":"Person"}"#,
            )?;
            accept_json(
                &listener,
                |r| {
                    r.contains("PersonIds=va-1")
                        && r.contains("IncludeItemTypes=Movie%2CSeries")
                        && r.contains("Limit=40")
                },
                r#"{"Items":[{"Id":"an-1","Name":"Code Geass","Type":"Series"}]}"#,
            )?;
            accept_json(
                &listener,
                |r| r.starts_with("GET /Items/Filters2?UserId=u-1"),
                r#"{"Genres":["Action",{"Name":"Sci-Fi"}],"Tags":["Mecha","Time Travel"],"Years":[2006,2024]}"#,
            )?;
            accept_json(
                &listener,
                |r| r.contains("SearchTerm=Star") && r.contains("IncludeItemTypes=Movie%2CSeries"),
                r#"{"Items":[{"Id":"m-2","Name":"Star Film","Type":"Movie"},{"Id":"sr-9","Name":"Star Trek","Type":"Series"}]}"#,
            )?;
            accept_json(
                &listener,
                |r| r.contains("SearchTerm=Star") && r.contains("IncludeItemTypes=BoxSet"),
                r#"{"Items":[{"Id":"bx-1","Name":"Star Saga","Type":"BoxSet"}]}"#,
            )?;
            accept_json(
                &listener,
                |r| r.contains("SearchTerm=Star") && r.contains("IncludeItemTypes=Episode"),
                r#"{"Items":[{"Id":"ep-99","Name":"Star Episode","Type":"Episode"}]}"#,
            )?;
            accept_json(
                &listener,
                |r| r.starts_with("GET /Persons?"),
                r#"{"Items":[{"Id":"p-1","Name":"Star Actor"}]}"#,
            )?;
            accept_json(
                &listener,
                |r| !r.contains("IncludeItemTypes") && !r.contains("BaseItem"),
                r#"{"Items":[],"TotalRecordCount":0}"#,
            )?;
            accept_json(
                &listener,
                |r| r.starts_with("POST /Users/u-1/PlayedItems/m-1 "),
                r#"{"Played":true}"#,
            )?;
            accept_json(
                &listener,
                |r| r.starts_with("DELETE /Users/u-1/FavoriteItems/m-1 "),
                r#"{"IsFavorite":false}"#,
            )?;
            Ok(())
        });

        let api = CatalogApi::new(
            JellyfinHttpClient::new(
                format!("http://{addr}"),
                ClientIdentity::new("Test TV", "dev-cat-1"),
            )?
            .with_access_token("tok-cat"),
        );

        let home = api.get_home_feed("u-1")?;
        assert_eq!(home.views[0].primary_blurhash.as_deref(), Some("BH1"));
        assert_eq!(home.resume.len(), 1);
        assert_eq!(home.next_up.len(), 1);
        assert_eq!(home.latest_rows.len(), 1);

        let page = api.get_library_items(
            "u-1",
            &LibraryQuery {
                parent_id: Some("v-1".to_string()),
                include_item_types: vec![MediaItemKind::Movie, MediaItemKind::Series],
                sort_by: SortField::DateCreated,
                sort_order: SortOrder::Descending,
                filters: vec![ItemFilter::IsUnplayed],
                tags: vec!["Mecha".to_string(), "Seinen".to_string()],
                name_starts_with: Some("#".to_string()),
                start_index: 60,
                limit: 30,
                ..LibraryQuery::default()
            },
        )?;
        assert_eq!(page.total_record_count, 99);
        assert_eq!(page.items[0].critic_rating, Some(92));
        assert_eq!(page.items[0].studios, vec!["Metro".to_string()]);
        assert_eq!(page.items[0].primary_image_tag.as_deref(), Some("pt"));
        assert_eq!(page.items[0].logo_image_tag.as_deref(), Some("lt"));
        assert_eq!(page.items[0].chapters.len(), 1);

        let bundle = api.get_item_detail_bundle("u-1", "sr-1")?;
        assert_eq!(bundle.next_up.as_ref().map(|i| i.id.as_str()), Some("ep-3"));
        assert_eq!(bundle.seasons.len(), 1);
        assert_eq!(bundle.episodes.len(), 1);
        assert_eq!(bundle.extras.len(), 1);
        assert_eq!(bundle.similar.len(), 1);

        let person_bundle = api.get_item_detail_bundle("u-1", "va-1")?;
        assert_eq!(person_bundle.person_credits.len(), 1);
        assert_eq!(person_bundle.person_appears_in()[0].id, "an-1");

        let filters = api.get_library_filters("u-1", Some("v-1"), &[MediaItemKind::Series])?;
        assert_eq!(
            filters.genres,
            vec!["Action".to_string(), "Sci-Fi".to_string()]
        );
        assert_eq!(
            filters.tags,
            vec!["Mecha".to_string(), "Time Travel".to_string()]
        );
        assert_eq!(filters.years, vec![2006, 2024]);

        let found = api.search_items("u-1", "Star", Some(5))?;
        assert_eq!(found.movies.len(), 1);
        assert_eq!(found.series.len(), 1);
        assert_eq!(found.collections.len(), 1);
        assert_eq!(found.episodes.len(), 1);
        assert_eq!(found.people[0].kind, MediaItemKind::Person);

        let ch_url = api.item_image_url(
            "ep-1",
            ImageType::Chapter(3),
            &ImageUrlParams::chapter_preset(3, Some("ch-tag")),
        )?;
        assert!(ch_url.contains("/Items/ep-1/Images/Chapter/3?maxWidth=480"));
        assert!(ch_url.contains("tag=ch-tag"));

        let unk_page = api.get_library_items(
            "u-1",
            &LibraryQuery {
                include_item_types: vec![MediaItemKind::Unknown],
                ..LibraryQuery::default()
            },
        )?;
        assert!(unk_page.items.is_empty());

        api.set_played("u-1", "m-1", true)?;
        api.set_favorite("u-1", "m-1", false)?;

        handle.join().map_err(|_| "mock server thread panicked")??;
        Ok(())
    }

    #[test]
    fn catalog_field_constants_include_inherited_artwork_metadata() {
        let required = [
            "PrimaryImageAspectRatio",
            "SeriesPrimaryImageTag",
            "ParentThumbImageTag",
            "ParentBackdropImageTags",
            "ParentLogoImageTag",
        ];
        for (name, fields) in [
            ("RESUME_FIELDS", RESUME_FIELDS),
            ("NEXT_UP_FIELDS", NEXT_UP_FIELDS),
            ("LATEST_FIELDS", LATEST_FIELDS),
            ("LIBRARY_FIELDS", LIBRARY_FIELDS),
            ("DETAIL_FIELDS", DETAIL_FIELDS),
        ] {
            let parts: Vec<&str> = fields.split(',').collect();
            for req in required {
                assert!(
                    parts.contains(&req),
                    "{name} missing required artwork field {req}"
                );
            }
        }
        let detail_parts: Vec<&str> = DETAIL_FIELDS.split(',').collect();
        for req in [
            "Tags",
            "Genres",
            "Studios",
            "People",
            "Chapters",
            "Taglines",
            "OriginalTitle",
            "Status",
            "PremiereDate",
            "EndDate",
            "OfficialRating",
            "CommunityRating",
            "CriticRating",
            "ProductionLocations",
            "MediaSources",
            "MediaStreams",
        ] {
            assert!(
                detail_parts.contains(&req),
                "DETAIL_FIELDS missing required field {req}"
            );
        }
    }
}
