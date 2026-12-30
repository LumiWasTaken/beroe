use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::fs::{self, File};
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::UNIX_EPOCH;

use beroe_backend::PlatformServices;
use beroe_models::{
    DecodedImageBitmap, DecodedImageFormat, ImageType, UserSettings, DEFAULT_IMAGE_CACHE_MAX_BYTES,
};
use image::{ImageFormat, ImageReader, Limits};

use crate::http::{encode_path_segment, HttpError, HttpResult, JellyfinHttpClient};

pub const DEFAULT_CACHE_MAX_BYTES: usize = DEFAULT_IMAGE_CACHE_MAX_BYTES;
pub const DEFAULT_DISK_CACHE_MAX_BYTES: usize = 48 * 1024 * 1024;
pub const DEFAULT_CARD_MAX_WIDTH: u32 = 360;
pub const DEFAULT_CARD_QUALITY: u8 = 85;
pub const DEFAULT_BACKDROP_MAX_WIDTH: u32 = 1280;
pub const DEFAULT_BACKDROP_QUALITY: u8 = 75;
pub const DEFAULT_MAX_DECODE_DIMENSION: u32 = 1920;

const MAX_DECODER_ALLOC_BYTES: u64 = 32 * 1024 * 1024;
static DISK_TEMP_COUNTER: AtomicU64 = AtomicU64::new(1);

pub type CacheResult<T> = Result<T, CacheError>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CacheError {
    InvalidKey {
        reason: String,
    },
    EntryTooLarge {
        cache_key: String,
        entry_bytes: usize,
        max_bytes: usize,
    },
    Decode {
        cache_key: String,
        message: String,
    },
    Io {
        path: PathBuf,
        operation: &'static str,
        message: String,
    },
    Http(HttpError),
}

impl fmt::Display for CacheError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidKey { reason } => write!(f, "invalid cache key: {reason}"),
            Self::EntryTooLarge {
                cache_key,
                entry_bytes,
                max_bytes,
            } => write!(
                f,
                "image '{cache_key}' ({entry_bytes}B) exceeds cache limit ({max_bytes}B)"
            ),
            Self::Decode { cache_key, message } => write!(f, "decode '{cache_key}': {message}"),
            Self::Io {
                path,
                operation,
                message,
            } => write!(f, "disk cache {operation} '{}': {message}", path.display()),
            Self::Http(err) => write!(f, "{err}"),
        }
    }
}

impl std::error::Error for CacheError {}

impl From<HttpError> for CacheError {
    fn from(err: HttpError) -> Self {
        Self::Http(err)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EncodedImageFormat {
    Jpeg,
    Png,
    WebP,
    RawRgba8,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CachedImage {
    pub cache_key: String,
    pub width: u32,
    pub height: u32,
    pub source_format: EncodedImageFormat,
    pub rgba8: Vec<u8>,
    pub compressed: Vec<u8>,
}

impl CachedImage {
    #[inline]
    pub fn rgba8_bytes(&self) -> usize {
        self.rgba8.len()
    }

    #[inline]
    pub fn compressed_bytes(&self) -> usize {
        self.compressed.len()
    }

    #[inline]
    pub fn byte_size(&self) -> usize {
        self.rgba8.len().saturating_add(self.compressed.len())
    }

    pub fn to_bitmap(&self, format: DecodedImageFormat) -> DecodedImageBitmap {
        let pixels = match format {
            DecodedImageFormat::Rgba8 => self.rgba8.clone(),
            DecodedImageFormat::Rgb565 => rgba8_to_rgb565(&self.rgba8),
        };
        DecodedImageBitmap {
            cache_key: self.cache_key.clone(),
            width: self.width,
            height: self.height,
            format,
            pixels,
        }
    }
}

pub fn rgba8_to_rgb565(rgba8: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity((rgba8.len() / 4).saturating_mul(2));
    for px in rgba8.chunks_exact(4) {
        let packed =
            (u16::from(px[0] >> 3) << 11) | (u16::from(px[1] >> 2) << 5) | u16::from(px[2] >> 3);
        out.extend_from_slice(&packed.to_le_bytes());
    }
    out
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArtworkRequest {
    pub server_scope: Option<String>,
    pub item_id: String,
    pub image_type: ImageType,
    pub image_index: Option<u32>,
    pub tag: Option<String>,
    pub max_width: u32,
    pub max_height: Option<u32>,
    pub quality: u8,
    pub format: String,
}

fn normalize_optional_token(raw: Option<&str>) -> Option<String> {
    raw.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
}

fn normalize_format_token(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        "webp".to_string()
    } else {
        trimmed.to_ascii_lowercase()
    }
}

impl ArtworkRequest {
    pub fn card(item_id: impl Into<String>, image_type: ImageType, tag: Option<String>) -> Self {
        Self {
            server_scope: None,
            item_id: item_id.into(),
            image_index: image_type.chapter_index(),
            image_type,
            tag: normalize_optional_token(tag.as_deref()),
            max_width: DEFAULT_CARD_MAX_WIDTH,
            max_height: None,
            quality: DEFAULT_CARD_QUALITY,
            format: "webp".to_string(),
        }
    }

    pub fn chapter(item_id: impl Into<String>, chapter_index: u32, tag: Option<String>) -> Self {
        Self {
            server_scope: None,
            item_id: item_id.into(),
            image_type: ImageType::Chapter(chapter_index),
            image_index: Some(chapter_index),
            tag: normalize_optional_token(tag.as_deref()),
            max_width: 480,
            max_height: None,
            quality: DEFAULT_CARD_QUALITY,
            format: "webp".to_string(),
        }
    }

    pub fn backdrop(item_id: impl Into<String>, tag: Option<String>) -> Self {
        Self {
            server_scope: None,
            item_id: item_id.into(),
            image_type: ImageType::Backdrop,
            image_index: None,
            tag: normalize_optional_token(tag.as_deref()),
            max_width: DEFAULT_BACKDROP_MAX_WIDTH,
            max_height: None,
            quality: DEFAULT_BACKDROP_QUALITY,
            format: "webp".to_string(),
        }
    }

    pub fn with_server_scope(mut self, server_scope: impl Into<String>) -> Self {
        let raw = server_scope.into();
        let clean = raw.trim().trim_end_matches('/');
        self.server_scope = (!clean.is_empty()).then(|| clean.to_string());
        self
    }

    pub const fn with_image_index(mut self, image_index: u32) -> Self {
        self.image_index = Some(image_index);
        self
    }

    pub fn canonical_cache_key(&self) -> String {
        let scope_part = self
            .server_scope
            .as_deref()
            .map(|s| s.trim().trim_end_matches('/'))
            .filter(|s| !s.is_empty())
            .unwrap_or("local");
        let item_part = self.item_id.trim();
        let idx_part = self
            .image_index
            .or_else(|| self.image_type.chapter_index())
            .unwrap_or(0);
        let tag_part = self
            .tag
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("notag");
        let w_part = self.max_width.max(1);
        let h_part = self
            .max_height
            .filter(|&h| h > 0)
            .map_or_else(|| "auto".to_string(), |h| h.to_string());
        let q_part = self.quality.clamp(1, 100);
        let fmt_part = normalize_format_token(&self.format);
        format!(
            "{scope_part}|{item_part}:{}:{idx_part}:{tag_part}:{w_part}x{h_part}:q{q_part}:{fmt_part}",
            self.image_type.as_path_segment(),
        )
    }

    pub fn endpoint_path(&self) -> HttpResult<String> {
        let encoded_id = encode_path_segment(&self.item_id)?;
        let seg = self.image_type.as_path_segment();
        let effective_idx = self.image_index.or_else(|| self.image_type.chapter_index());
        Ok(match effective_idx {
            Some(idx) => format!("/Items/{encoded_id}/Images/{seg}/{idx}"),
            None => format!("/Items/{encoded_id}/Images/{seg}"),
        })
    }

    pub fn query_params(&self) -> Vec<(&'static str, String)> {
        let mut params = Vec::with_capacity(5);
        if self.max_width > 0 {
            params.push(("maxWidth", self.max_width.to_string()));
        }
        if let Some(max_h) = self.max_height.filter(|&h| h > 0) {
            params.push(("maxHeight", max_h.to_string()));
        }
        params.push(("quality", self.quality.clamp(1, 100).to_string()));
        params.push(("format", normalize_format_token(&self.format)));
        if let Some(tag) = self.tag.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            params.push(("tag", tag.to_string()));
        }
        params
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImageCacheConfig {
    pub max_bytes: usize,
    pub retain_compressed_in_ram: bool,
    pub disk_dir: Option<PathBuf>,
    pub disk_max_bytes: usize,
    pub max_decode_dimension: u32,
}

impl Default for ImageCacheConfig {
    fn default() -> Self {
        Self {
            max_bytes: DEFAULT_CACHE_MAX_BYTES,
            retain_compressed_in_ram: false,
            disk_dir: None,
            disk_max_bytes: DEFAULT_DISK_CACHE_MAX_BYTES,
            max_decode_dimension: DEFAULT_MAX_DECODE_DIMENSION,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CacheStats {
    pub used_bytes: usize,
    pub rgba8_bytes: usize,
    pub compressed_bytes: usize,
    pub max_bytes: usize,
    pub entry_count: usize,
    pub ram_hits: u64,
    pub disk_hits: u64,
    pub misses: u64,
    pub evictions: u64,
    pub disk_used_bytes: usize,
    pub disk_entry_count: usize,
}

struct LruSlot<V> {
    tick: u64,
    bytes: usize,
    value: V,
}

struct LruTable<V> {
    clock: u64,
    entries: HashMap<String, LruSlot<V>>,
    order: BTreeMap<u64, String>,
    used_bytes: usize,
}

impl<V> Default for LruTable<V> {
    fn default() -> Self {
        Self {
            clock: 0,
            entries: HashMap::new(),
            order: BTreeMap::new(),
            used_bytes: 0,
        }
    }
}

impl<V: Clone> LruTable<V> {
    fn touch(&mut self, key: &str) -> Option<V> {
        self.clock = self.clock.saturating_add(1);
        let new_tick = self.clock;
        let slot = self.entries.get_mut(key)?;
        let old_tick = slot.tick;
        slot.tick = new_tick;
        let val = slot.value.clone();
        self.order.remove(&old_tick);
        self.order.insert(new_tick, key.to_string());
        Some(val)
    }

    fn remove(&mut self, key: &str) -> Option<V> {
        let removed = self.entries.remove(key)?;
        self.order.remove(&removed.tick);
        self.used_bytes = self.used_bytes.saturating_sub(removed.bytes);
        Some(removed.value)
    }

    fn pop_lru(&mut self) -> Option<(String, V)> {
        let (_, oldest_key) = self.order.pop_first()?;
        let removed = self.entries.remove(&oldest_key)?;
        self.used_bytes = self.used_bytes.saturating_sub(removed.bytes);
        Some((oldest_key, removed.value))
    }

    fn put(&mut self, key: String, bytes: usize, value: V) {
        let _ = self.remove(&key);
        self.clock = self.clock.saturating_add(1);
        let tick = self.clock;
        self.used_bytes = self.used_bytes.saturating_add(bytes);
        self.entries
            .insert(key.clone(), LruSlot { tick, bytes, value });
        self.order.insert(tick, key);
    }

    fn clear(&mut self) {
        self.entries.clear();
        self.order.clear();
        self.used_bytes = 0;
    }
}

struct CacheInner {
    config: ImageCacheConfig,
    ram: LruTable<Arc<CachedImage>>,
    rgba8_bytes: usize,
    compressed_bytes: usize,
    disk: LruTable<()>,
    ram_hits: u64,
    disk_hits: u64,
    misses: u64,
    evictions: u64,
}

fn seed_disk_index_unlocked(config: &ImageCacheConfig) -> LruTable<()> {
    let mut disk = LruTable::default();
    let Some(dir) = config.disk_dir.as_ref() else {
        return disk;
    };
    if fs::create_dir_all(dir).is_err() {
        return disk;
    }
    let Ok(read_dir) = fs::read_dir(dir) else {
        return disk;
    };
    let mut files: Vec<(u128, String, usize)> = Vec::new();
    for entry in read_dir.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if name.ends_with(".tmp") {
            let _ = fs::remove_file(&path);
        } else if name.ends_with(".img") {
            if let Ok(meta) = entry.metadata() {
                if meta.is_file() {
                    let mtime = meta
                        .modified()
                        .ok()
                        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                        .map_or(0, |d| d.as_nanos());
                    files.push((
                        mtime,
                        name.to_string(),
                        usize::try_from(meta.len()).unwrap_or(usize::MAX),
                    ));
                }
            }
        }
    }
    files.sort_by_key(|(mtime, _, _)| *mtime);
    for (_, name, size) in files {
        if size == 0 || size > config.disk_max_bytes {
            let _ = fs::remove_file(dir.join(&name));
            continue;
        }
        while !disk.order.is_empty() && disk.used_bytes.saturating_add(size) > config.disk_max_bytes
        {
            if let Some((old_name, ())) = disk.pop_lru() {
                let _ = fs::remove_file(dir.join(old_name));
            }
        }
        disk.put(name, size, ());
    }
    disk
}

impl CacheInner {
    fn new(config: ImageCacheConfig) -> Self {
        let disk = seed_disk_index_unlocked(&config);
        Self {
            config,
            ram: LruTable::default(),
            rgba8_bytes: 0,
            compressed_bytes: 0,
            disk,
            ram_hits: 0,
            disk_hits: 0,
            misses: 0,
            evictions: 0,
        }
    }

    fn evict_ram_to(&mut self, needed: usize, ceiling: usize) {
        while !self.ram.order.is_empty() && self.ram.used_bytes.saturating_add(needed) > ceiling {
            if let Some((_, evicted)) = self.ram.pop_lru() {
                self.rgba8_bytes = self.rgba8_bytes.saturating_sub(evicted.rgba8_bytes());
                self.compressed_bytes = self
                    .compressed_bytes
                    .saturating_sub(evicted.compressed_bytes());
                self.evictions = self.evictions.saturating_add(1);
            }
        }
    }

    fn remove_ram(&mut self, key: &str) -> Option<Arc<CachedImage>> {
        let removed = self.ram.remove(key)?;
        self.rgba8_bytes = self.rgba8_bytes.saturating_sub(removed.rgba8_bytes());
        self.compressed_bytes = self
            .compressed_bytes
            .saturating_sub(removed.compressed_bytes());
        Some(removed)
    }

    fn insert_ram(&mut self, image: Arc<CachedImage>) -> CacheResult<()> {
        let entry_bytes = image.byte_size();
        if entry_bytes > self.config.max_bytes {
            return Err(CacheError::EntryTooLarge {
                cache_key: image.cache_key.clone(),
                entry_bytes,
                max_bytes: self.config.max_bytes,
            });
        }
        let _ = self.remove_ram(&image.cache_key);
        self.evict_ram_to(entry_bytes, self.config.max_bytes);
        self.rgba8_bytes = self.rgba8_bytes.saturating_add(image.rgba8_bytes());
        self.compressed_bytes = self
            .compressed_bytes
            .saturating_add(image.compressed_bytes());
        self.ram.put(image.cache_key.clone(), entry_bytes, image);
        Ok(())
    }
}

struct InFlightSlot {
    result: Mutex<Option<CacheResult<Arc<CachedImage>>>>,
    ready: Condvar,
}

impl InFlightSlot {
    fn new() -> Self {
        Self {
            result: Mutex::new(None),
            ready: Condvar::new(),
        }
    }

    fn wait(&self) -> CacheResult<Arc<CachedImage>> {
        let mut guard = self
            .result
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        while guard.is_none() {
            guard = self
                .ready
                .wait(guard)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
        }
        guard.clone().expect("populated before wake")
    }

    fn complete(&self, value: CacheResult<Arc<CachedImage>>) {
        let mut guard = self
            .result
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *guard = Some(value);
        drop(guard);
        self.ready.notify_all();
    }
}

struct SingleflightLeaderGuard<'a> {
    inflight: &'a Mutex<HashMap<String, Arc<InFlightSlot>>>,
    key: String,
    slot: Arc<InFlightSlot>,
    result: Option<CacheResult<Arc<CachedImage>>>,
}

impl SingleflightLeaderGuard<'_> {
    fn finish(mut self, result: &CacheResult<Arc<CachedImage>>) {
        self.result = Some(result.clone());
    }
}

impl Drop for SingleflightLeaderGuard<'_> {
    fn drop(&mut self) {
        self.inflight
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&self.key);
        let outcome = self.result.take().unwrap_or_else(|| {
            Err(CacheError::Decode {
                cache_key: self.key.clone(),
                message: "image worker aborted".to_string(),
            })
        });
        self.slot.complete(outcome);
    }
}

#[derive(Clone)]
pub struct ImageCache {
    inner: Arc<Mutex<CacheInner>>,
    inflight: Arc<Mutex<HashMap<String, Arc<InFlightSlot>>>>,
}

impl fmt::Debug for ImageCache {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ImageCache")
            .field("stats", &self.stats())
            .finish()
    }
}

impl Default for ImageCache {
    fn default() -> Self {
        Self::default_tv()
    }
}

impl ImageCache {
    pub fn new(max_bytes: usize) -> Self {
        Self::with_config(ImageCacheConfig {
            max_bytes,
            ..ImageCacheConfig::default()
        })
    }

    pub fn default_tv() -> Self {
        Self::with_config(ImageCacheConfig::default())
    }

    pub fn with_disk_cache(
        max_bytes: usize,
        disk_dir: impl Into<PathBuf>,
        disk_max_bytes: usize,
    ) -> Self {
        Self::with_config(ImageCacheConfig {
            max_bytes,
            disk_dir: Some(disk_dir.into()),
            disk_max_bytes,
            ..ImageCacheConfig::default()
        })
    }

    pub fn with_config(config: ImageCacheConfig) -> Self {
        Self {
            inner: Arc::new(Mutex::new(CacheInner::new(config))),
            inflight: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub fn from_platform(platform: &dyn PlatformServices, settings: &UserSettings) -> Self {
        let disk_max = if platform.is_low_memory_device() {
            DEFAULT_DISK_CACHE_MAX_BYTES
        } else {
            DEFAULT_DISK_CACHE_MAX_BYTES.saturating_mul(2)
        };
        Self::with_disk_cache(
            settings.image_cache_max_bytes,
            platform.cache_dir().join("images"),
            disk_max,
        )
    }

    pub fn max_bytes(&self) -> usize {
        self.lock_inner().config.max_bytes
    }

    pub fn set_max_bytes(&self, max_bytes: usize) {
        let mut guard = self.lock_inner();
        guard.config.max_bytes = max_bytes;
        guard.evict_ram_to(0, max_bytes);
    }

    pub fn shrink_to(&self, target_bytes: usize) {
        let mut guard = self.lock_inner();
        let cap = target_bytes.min(guard.config.max_bytes);
        guard.evict_ram_to(0, cap);
    }

    pub fn used_bytes(&self) -> usize {
        self.lock_inner().ram.used_bytes
    }

    pub fn len(&self) -> usize {
        self.lock_inner().ram.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn stats(&self) -> CacheStats {
        let guard = self.lock_inner();
        CacheStats {
            used_bytes: guard.ram.used_bytes,
            rgba8_bytes: guard.rgba8_bytes,
            compressed_bytes: guard.compressed_bytes,
            max_bytes: guard.config.max_bytes,
            entry_count: guard.ram.entries.len(),
            ram_hits: guard.ram_hits,
            disk_hits: guard.disk_hits,
            misses: guard.misses,
            evictions: guard.evictions,
            disk_used_bytes: guard.disk.used_bytes,
            disk_entry_count: guard.disk.entries.len(),
        }
    }

    pub fn get_ram_only(&self, cache_key: &str) -> Option<Arc<CachedImage>> {
        let mut guard = self.lock_inner();
        if let Some(hit) = guard.ram.touch(cache_key) {
            guard.ram_hits = guard.ram_hits.saturating_add(1);
            Some(hit)
        } else {
            guard.misses = guard.misses.saturating_add(1);
            None
        }
    }

    pub fn get(&self, cache_key: &str) -> Option<Arc<CachedImage>> {
        let (disk_path, file_name, max_dim, retain) = {
            let mut guard = self.lock_inner();
            if let Some(hit) = guard.ram.touch(cache_key) {
                guard.ram_hits = guard.ram_hits.saturating_add(1);
                return Some(hit);
            }
            let file_name = disk_file_name(cache_key);
            let candidate_path = match guard.config.disk_dir.as_ref() {
                Some(dir) if guard.disk.entries.contains_key(&file_name) => {
                    Some(dir.join(&file_name))
                }
                _ => None,
            };
            let Some(path) = candidate_path else {
                guard.misses = guard.misses.saturating_add(1);
                return None;
            };
            (
                path,
                file_name,
                guard.config.max_decode_dimension,
                guard.config.retain_compressed_in_ram,
            )
        };

        // Keep flash reads and CPU decode outside the mutex so render-thread RAM lookups never block.
        let raw_compressed = match fs::read(&disk_path) {
            Ok(bytes) if !bytes.is_empty() => bytes,
            Ok(_) => return self.drop_bad_disk_entry(&file_name, Some(&disk_path)),
            Err(_) => return self.drop_bad_disk_entry(&file_name, None),
        };

        let Ok((width, height, rgba8, source_format)) =
            decode_compressed_to_rgba8(cache_key, &raw_compressed, max_dim)
        else {
            return self.drop_bad_disk_entry(&file_name, Some(&disk_path));
        };

        let image = Arc::new(CachedImage {
            cache_key: cache_key.to_string(),
            width,
            height,
            source_format,
            rgba8,
            compressed: if retain { raw_compressed } else { Vec::new() },
        });

        let unlink_oversized = {
            let mut guard = self.lock_inner();
            match guard.insert_ram(Arc::clone(&image)) {
                Ok(()) => {
                    let _ = guard.disk.touch(&file_name);
                    guard.disk_hits = guard.disk_hits.saturating_add(1);
                    false
                }
                Err(CacheError::EntryTooLarge { .. }) => {
                    let _ = guard.disk.remove(&file_name);
                    guard.disk_hits = guard.disk_hits.saturating_add(1);
                    true
                }
                Err(_) => false,
            }
        };
        if unlink_oversized {
            let _ = fs::remove_file(&disk_path);
        }
        Some(image)
    }

    fn drop_bad_disk_entry(
        &self,
        file_name: &str,
        unlink_path: Option<&Path>,
    ) -> Option<Arc<CachedImage>> {
        if let Some(path) = unlink_path {
            let _ = fs::remove_file(path);
        }
        let mut guard = self.lock_inner();
        let _ = guard.disk.remove(file_name);
        guard.misses = guard.misses.saturating_add(1);
        None
    }

    pub fn insert_rgba8(
        &self,
        cache_key: impl Into<String>,
        width: u32,
        height: u32,
        rgba8: Vec<u8>,
    ) -> CacheResult<Arc<CachedImage>> {
        let key = validate_key(cache_key.into())?;
        let expected_len = (width as usize)
            .checked_mul(height as usize)
            .and_then(|px| px.checked_mul(4))
            .ok_or_else(|| CacheError::Decode {
                cache_key: key.clone(),
                message: "rgba8 size overflow".to_string(),
            })?;
        if width == 0 || height == 0 || rgba8.len() != expected_len {
            return Err(CacheError::Decode {
                cache_key: key,
                message: format!(
                    "expected {expected_len} rgba8 bytes for {width}x{height}, got {}",
                    rgba8.len()
                ),
            });
        }
        let entry = Arc::new(CachedImage {
            cache_key: key,
            width,
            height,
            source_format: EncodedImageFormat::RawRgba8,
            rgba8,
            compressed: Vec::new(),
        });
        self.lock_inner().insert_ram(Arc::clone(&entry))?;
        Ok(entry)
    }

    pub fn decode_and_insert(
        &self,
        cache_key: impl Into<String>,
        compressed_bytes: &[u8],
    ) -> CacheResult<Arc<CachedImage>> {
        let key = validate_key(cache_key.into())?;
        let (max_dim, retain) = {
            let guard = self.lock_inner();
            (
                guard.config.max_decode_dimension,
                guard.config.retain_compressed_in_ram,
            )
        };
        let (width, height, rgba8, source_format) =
            decode_compressed_to_rgba8(&key, compressed_bytes, max_dim)?;
        let entry = Arc::new(CachedImage {
            cache_key: key.clone(),
            width,
            height,
            source_format,
            rgba8,
            compressed: if retain {
                compressed_bytes.to_vec()
            } else {
                Vec::new()
            },
        });
        self.lock_inner().insert_ram(Arc::clone(&entry))?;
        let _ = self.persist_to_disk(&key, compressed_bytes);
        Ok(entry)
    }

    pub fn fetch_or_decode(
        &self,
        client: &JellyfinHttpClient,
        cache_key: &str,
        request: &ArtworkRequest,
    ) -> CacheResult<Arc<CachedImage>> {
        let endpoint_path = request.endpoint_path()?;
        let owned_query = request.query_params();
        self.fetch_custom_or_decode(client, cache_key, &endpoint_path, &owned_query)
    }

    pub fn fetch_custom_or_decode(
        &self,
        client: &JellyfinHttpClient,
        cache_key: &str,
        endpoint_path: &str,
        query_params: &[(&str, String)],
    ) -> CacheResult<Arc<CachedImage>> {
        let key = validate_key(cache_key.to_string())?;
        if let Some(cached) = self.get(&key) {
            return Ok(cached);
        }

        let leader_slot = {
            let mut map = self
                .inflight
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some(existing) = map.get(&key).cloned() {
                drop(map);
                return existing.wait();
            }
            let slot = Arc::new(InFlightSlot::new());
            map.insert(key.clone(), Arc::clone(&slot));
            slot
        };

        let guard = SingleflightLeaderGuard {
            inflight: &self.inflight,
            key: key.clone(),
            slot: leader_slot,
            result: None,
        };

        if let Some(hit) = self.peek_ram_hit(&key) {
            let ok = Ok(hit);
            guard.finish(&ok);
            return ok;
        }

        let res = self.fetch_decode_and_store_leader(client, &key, endpoint_path, query_params);
        guard.finish(&res);
        res
    }

    fn peek_ram_hit(&self, cache_key: &str) -> Option<Arc<CachedImage>> {
        let mut guard = self.lock_inner();
        let hit = guard.ram.touch(cache_key)?;
        guard.ram_hits = guard.ram_hits.saturating_add(1);
        Some(hit)
    }

    fn fetch_decode_and_store_leader(
        &self,
        client: &JellyfinHttpClient,
        key: &str,
        endpoint_path: &str,
        owned_query: &[(&str, String)],
    ) -> CacheResult<Arc<CachedImage>> {
        let query_refs: Vec<(&str, &str)> =
            owned_query.iter().map(|(k, v)| (*k, v.as_str())).collect();
        let compressed = client.get_bytes_query(endpoint_path, &query_refs)?;

        let (max_dim, retain) = {
            let guard = self.lock_inner();
            (
                guard.config.max_decode_dimension,
                guard.config.retain_compressed_in_ram,
            )
        };

        let (width, height, rgba8, source_format) =
            decode_compressed_to_rgba8(key, &compressed, max_dim)?;

        let entry = Arc::new(CachedImage {
            cache_key: key.to_string(),
            width,
            height,
            source_format,
            rgba8,
            compressed: if retain {
                compressed.clone()
            } else {
                Vec::new()
            },
        });

        let persist_disk = {
            let mut guard = self.lock_inner();
            match guard.insert_ram(Arc::clone(&entry)) {
                Ok(()) => true,
                Err(CacheError::EntryTooLarge { .. }) => {
                    if !entry.compressed.is_empty() && entry.rgba8.len() <= guard.config.max_bytes {
                        let slim = Arc::new(CachedImage {
                            cache_key: key.to_string(),
                            width: entry.width,
                            height: entry.height,
                            source_format: entry.source_format,
                            rgba8: entry.rgba8.clone(),
                            compressed: Vec::new(),
                        });
                        if guard.insert_ram(Arc::clone(&slim)).is_ok() {
                            drop(guard);
                            let _ = self.persist_to_disk(key, &compressed);
                            return Ok(slim);
                        }
                    }
                    false
                }
                Err(err) => return Err(err),
            }
        };

        if persist_disk {
            let _ = self.persist_to_disk(key, &compressed);
        }
        Ok(entry)
    }

    fn persist_to_disk(&self, key: &str, compressed: &[u8]) -> CacheResult<()> {
        let (dir, disk_max_bytes) = {
            let guard = self.lock_inner();
            let Some(dir) = guard.config.disk_dir.clone() else {
                return Ok(());
            };
            (dir, guard.config.disk_max_bytes)
        };
        if compressed.is_empty() || compressed.len() > disk_max_bytes {
            return Ok(());
        }

        fs::create_dir_all(&dir).map_err(|err| CacheError::Io {
            path: dir.clone(),
            operation: "mkdir",
            message: err.to_string(),
        })?;

        let file_name = disk_file_name(key);
        let seq = DISK_TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let tmp_path = dir.join(format!("{file_name}.{seq}.tmp"));
        let final_path = dir.join(&file_name);

        let mut file = File::create(&tmp_path).map_err(|err| CacheError::Io {
            path: tmp_path.clone(),
            operation: "write",
            message: err.to_string(),
        })?;
        if let Err(err) = file.write_all(compressed) {
            drop(file);
            let _ = fs::remove_file(&tmp_path);
            return Err(CacheError::Io {
                path: tmp_path,
                operation: "write",
                message: err.to_string(),
            });
        }
        drop(file);

        if let Err(err) = fs::rename(&tmp_path, &final_path) {
            let _ = fs::remove_file(&tmp_path);
            return Err(CacheError::Io {
                path: final_path,
                operation: "rename",
                message: err.to_string(),
            });
        }

        let mut evicted_paths = Vec::new();
        let mut remove_self = false;
        {
            let mut guard = self.lock_inner();
            let _ = guard.disk.remove(&file_name);
            if compressed.len() > guard.config.disk_max_bytes {
                remove_self = true;
            } else {
                while !guard.disk.order.is_empty()
                    && guard.disk.used_bytes.saturating_add(compressed.len())
                        > guard.config.disk_max_bytes
                {
                    if let Some((old_file, ())) = guard.disk.pop_lru() {
                        if old_file != file_name {
                            evicted_paths.push(dir.join(old_file));
                        }
                    }
                }
                guard.disk.put(file_name, compressed.len(), ());
            }
        }

        if remove_self {
            let _ = fs::remove_file(&final_path);
        }
        for old_path in evicted_paths {
            let _ = fs::remove_file(old_path);
        }
        Ok(())
    }

    pub fn fetch_bitmap(
        &self,
        client: &JellyfinHttpClient,
        cache_key: &str,
        request: &ArtworkRequest,
        output_format: DecodedImageFormat,
    ) -> CacheResult<DecodedImageBitmap> {
        Ok(self
            .fetch_or_decode(client, cache_key, request)?
            .to_bitmap(output_format))
    }

    pub fn fetch_custom_bitmap(
        &self,
        client: &JellyfinHttpClient,
        cache_key: &str,
        endpoint_path: &str,
        query_params: &[(&str, String)],
        output_format: DecodedImageFormat,
    ) -> CacheResult<DecodedImageBitmap> {
        Ok(self
            .fetch_custom_or_decode(client, cache_key, endpoint_path, query_params)?
            .to_bitmap(output_format))
    }

    pub fn remove(&self, cache_key: &str) -> bool {
        let (removed, unlink_path) = {
            let mut guard = self.lock_inner();
            let mut removed = guard.remove_ram(cache_key).is_some();
            let file_name = disk_file_name(cache_key);
            let unlink_path =
                if guard.config.disk_dir.is_some() && guard.disk.remove(&file_name).is_some() {
                    removed = true;
                    guard
                        .config
                        .disk_dir
                        .as_ref()
                        .map(|dir| dir.join(&file_name))
                } else {
                    None
                };
            (removed, unlink_path)
        };
        if let Some(path) = unlink_path {
            let _ = fs::remove_file(path);
        }
        removed
    }

    pub fn clear_ram(&self) {
        let mut guard = self.lock_inner();
        guard.ram.clear();
        guard.rgba8_bytes = 0;
        guard.compressed_bytes = 0;
    }

    pub fn clear(&self) {
        let paths_to_unlink = {
            let mut guard = self.lock_inner();
            guard.ram.clear();
            guard.rgba8_bytes = 0;
            guard.compressed_bytes = 0;
            let paths: Vec<PathBuf> = match guard.config.disk_dir.as_ref() {
                Some(dir) => guard
                    .disk
                    .entries
                    .keys()
                    .map(|name| dir.join(name))
                    .collect(),
                None => Vec::new(),
            };
            guard.disk.clear();
            paths
        };
        for path in paths_to_unlink {
            let _ = fs::remove_file(path);
        }
    }

    fn lock_inner(&self) -> std::sync::MutexGuard<'_, CacheInner> {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

pub fn decode_compressed_to_rgba8(
    cache_key: &str,
    compressed_bytes: &[u8],
    max_dimension: u32,
) -> CacheResult<(u32, u32, Vec<u8>, EncodedImageFormat)> {
    if compressed_bytes.is_empty() {
        return Err(CacheError::Decode {
            cache_key: cache_key.to_string(),
            message: "empty image payload".to_string(),
        });
    }
    let mut reader = ImageReader::new(Cursor::new(compressed_bytes))
        .with_guessed_format()
        .map_err(|err| CacheError::Decode {
            cache_key: cache_key.to_string(),
            message: err.to_string(),
        })?;
    let encoded_format = match reader.format() {
        Some(ImageFormat::Jpeg) => EncodedImageFormat::Jpeg,
        Some(ImageFormat::Png) => EncodedImageFormat::Png,
        Some(ImageFormat::WebP) => EncodedImageFormat::WebP,
        Some(other) => {
            return Err(CacheError::Decode {
                cache_key: cache_key.to_string(),
                message: format!("unsupported image format: {other:?}"),
            });
        }
        None => {
            return Err(CacheError::Decode {
                cache_key: cache_key.to_string(),
                message: "unknown image magic".to_string(),
            });
        }
    };

    let mut limits = Limits::default();
    limits.max_image_width = Some(max_dimension);
    limits.max_image_height = Some(max_dimension);
    limits.max_alloc = Some(MAX_DECODER_ALLOC_BYTES);
    reader.limits(limits);

    let rgba = reader
        .decode()
        .map_err(|err| CacheError::Decode {
            cache_key: cache_key.to_string(),
            message: err.to_string(),
        })?
        .into_rgba8();
    let (width, height) = rgba.dimensions();
    Ok((width, height, rgba.into_raw(), encoded_format))
}

fn validate_key(raw: String) -> CacheResult<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(CacheError::InvalidKey {
            reason: "empty key".to_string(),
        });
    }
    Ok(trimmed.to_string())
}

fn disk_file_name(cache_key: &str) -> String {
    let mut h1: u64 = 0xcbf2_9ce4_8422_2325;
    let mut h2: u64 = 0x8422_2325_cbf2_9ce4;
    for (idx, &byte) in cache_key.as_bytes().iter().enumerate() {
        h1 = (h1 ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
        h2 = (h2 ^ u64::from(byte).wrapping_add(idx as u64)).wrapping_mul(0x0100_0000_01b3);
    }
    format!("{h1:016x}{h2:016x}.img")
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader};
    use std::net::{TcpListener, TcpStream};
    use std::thread;

    use image::{DynamicImage, Rgba, RgbaImage};

    use super::*;
    use crate::http::ClientIdentity;

    fn encode_test_image(width: u32, height: u32, color: [u8; 4], fmt: ImageFormat) -> Vec<u8> {
        let img = RgbaImage::from_pixel(width, height, Rgba(color));
        let mut buf = Vec::new();
        DynamicImage::ImageRgba8(img)
            .write_to(&mut Cursor::new(&mut buf), fmt)
            .expect("encode test image");
        buf
    }

    fn serve_webp_once(stream: &mut TcpStream, webp: &[u8], delay_ms: u64) -> String {
        let mut reader = BufReader::new(stream.try_clone().expect("clone stream"));
        let mut req_line = String::new();
        reader.read_line(&mut req_line).expect("request line");
        loop {
            let mut line = String::new();
            if reader.read_line(&mut line).expect("header") == 0 || line == "\r\n" {
                break;
            }
        }
        if delay_ms > 0 {
            thread::sleep(std::time::Duration::from_millis(delay_ms));
        }
        let header = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: image/webp\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            webp.len()
        );
        stream.write_all(header.as_bytes()).expect("write header");
        stream.write_all(webp).expect("write webp");
        req_line
    }

    #[test]
    fn default_tv_budget_and_multi_format_decode_track_exact_bytes() {
        let cache = ImageCache::default_tv();
        assert_eq!(cache.max_bytes(), 24 * 1024 * 1024);
        assert_eq!(DEFAULT_MAX_DECODE_DIMENSION, 1920);
        assert!(!ImageCacheConfig::default().retain_compressed_in_ram);

        let png = encode_test_image(8, 6, [12, 164, 220, 255], ImageFormat::Png);
        let jpg = encode_test_image(8, 6, [200, 80, 40, 255], ImageFormat::Jpeg);
        let webp = encode_test_image(8, 6, [30, 210, 90, 255], ImageFormat::WebP);

        let e_png = cache.decode_and_insert("k-png", &png).expect("decode png");
        let e_jpg = cache.decode_and_insert("k-jpg", &jpg).expect("decode jpg");
        let e_webp = cache
            .decode_and_insert("k-webp", &webp)
            .expect("decode webp");

        assert_eq!(e_png.source_format, EncodedImageFormat::Png);
        assert_eq!(e_jpg.source_format, EncodedImageFormat::Jpeg);
        assert_eq!(e_webp.source_format, EncodedImageFormat::WebP);
        assert_eq!(e_png.rgba8_bytes(), 8 * 6 * 4);
        assert_eq!(e_png.compressed_bytes(), 0);
        assert_eq!(&e_png.rgba8[0..4], &[12, 164, 220, 255]);

        let expected_rgba = (8 * 6 * 4) * 3;
        let stats = cache.stats();
        assert_eq!(
            (stats.rgba8_bytes, stats.compressed_bytes, stats.used_bytes),
            (expected_rgba, 0, expected_rgba)
        );
        assert!(stats.used_bytes <= stats.max_bytes);

        let retaining = ImageCache::with_config(ImageCacheConfig {
            retain_compressed_in_ram: true,
            ..ImageCacheConfig::default()
        });
        retaining
            .decode_and_insert("k-png", &png)
            .expect("retain png");
        assert_eq!(retaining.stats().compressed_bytes, png.len());
    }

    #[test]
    fn byte_budget_lru_eviction_never_exceeds_max_bytes() {
        let png_a = encode_test_image(10, 10, [255, 0, 0, 255], ImageFormat::Png);
        let png_b = encode_test_image(10, 10, [0, 255, 0, 255], ImageFormat::Png);
        let png_c = encode_test_image(10, 10, [0, 0, 255, 255], ImageFormat::Png);
        let entry_size = 10 * 10 * 4;
        let max_bytes = entry_size * 2 + 16;
        let cache = ImageCache::new(max_bytes);

        cache.decode_and_insert("a", &png_a).expect("insert a");
        assert!(cache.used_bytes() <= max_bytes);
        cache.decode_and_insert("b", &png_b).expect("insert b");
        assert!(cache.used_bytes() <= max_bytes);

        assert!(cache.get("a").is_some());
        cache.decode_and_insert("c", &png_c).expect("insert c");
        assert!(cache.used_bytes() <= max_bytes);
        assert!(cache.get_ram_only("a").is_some());
        assert!(cache.get_ram_only("b").is_none());
        assert!(cache.get_ram_only("c").is_some());
        assert_eq!(cache.stats().evictions, 1);

        let huge_width = (max_bytes / 4) as u32 + 16;
        let huge = vec![255u8; (huge_width as usize) * 4];
        assert!(matches!(
            cache.insert_rgba8("oversized", huge_width, 1, huge),
            Err(CacheError::EntryTooLarge { .. })
        ));
        assert!(cache.used_bytes() <= max_bytes);

        cache.set_max_bytes(entry_size);
        assert!(cache.used_bytes() <= entry_size);
        assert_eq!(cache.len(), 1);
    }

    #[test]
    fn disk_cache_reloads_evicted_ram_entries_unlinks_corrupt_and_skips_oversized() {
        let dir = std::env::temp_dir().join(format!(
            "beroe-cache-test-{}",
            DISK_TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        let webp_1 = encode_test_image(6, 6, [10, 20, 30, 255], ImageFormat::WebP);
        let webp_2 = encode_test_image(6, 6, [40, 50, 60, 255], ImageFormat::WebP);
        let ram_one_entry = 6 * 6 * 4;
        let disk_cap = webp_1.len() + webp_2.len() + 256;

        let cache = ImageCache::with_disk_cache(ram_one_entry, &dir, disk_cap);
        cache.decode_and_insert("item-1", &webp_1).expect("item 1");
        cache.decode_and_insert("item-2", &webp_2).expect("item 2");

        assert!(cache.get_ram_only("item-1").is_none());
        assert!(cache.used_bytes() <= ram_one_entry);
        assert!(cache.stats().disk_used_bytes <= disk_cap);

        let reloaded = cache.get("item-1").expect("reload item-1 from disk");
        assert_eq!(reloaded.width, 6);
        assert_eq!(cache.stats().disk_hits, 1);
        assert!(cache.used_bytes() <= ram_one_entry);

        let too_big = encode_test_image(12, 12, [70, 80, 90, 255], ImageFormat::Png);
        assert!(matches!(
            cache.decode_and_insert("too-big", &too_big),
            Err(CacheError::EntryTooLarge { .. })
        ));
        assert!(!dir.join(disk_file_name("too-big")).exists());

        let item2_path = dir.join(disk_file_name("item-2"));
        assert!(item2_path.exists());
        fs::write(&item2_path, b"corrupt-bytes").expect("corrupt disk entry");
        let misses_before = cache.stats().misses;
        assert!(cache.get("item-2").is_none());
        assert_eq!(cache.stats().misses, misses_before + 1);
        assert!(!item2_path.exists());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn concurrent_threads_preserve_strict_byte_ceiling() {
        let sample = encode_test_image(8, 8, [90, 120, 150, 255], ImageFormat::Png);
        let max_bytes = ((8 * 8 * 4) + sample.len()) * 3;
        let cache = ImageCache::new(max_bytes);

        let handles: Vec<_> = (0..4u32)
            .map(|t| {
                let (c, payload) = (cache.clone(), sample.clone());
                thread::spawn(move || {
                    for i in 0..25u32 {
                        let key = format!("k-{}", (t * 7 + i) % 10);
                        c.decode_and_insert(&key, &payload).expect("decode insert");
                        assert!(c.used_bytes() <= max_bytes);
                        let _ = c.get(&key);
                        assert!(c.used_bytes() <= max_bytes);
                    }
                })
            })
            .collect();
        for h in handles {
            h.join().expect("worker join");
        }
        let stats = cache.stats();
        assert!(stats.used_bytes <= max_bytes);
        assert_eq!(stats.used_bytes, stats.rgba8_bytes + stats.compressed_bytes);
    }

    #[test]
    fn http_fetch_bitmap_caches_webp_and_packs_rgb565() {
        let webp = encode_test_image(4, 2, [255, 0, 0, 255], ImageFormat::WebP);
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock server");
        let addr = listener.local_addr().expect("local addr");

        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept once");
            let req_line = serve_webp_once(&mut stream, &webp, 0);
            assert!(req_line.contains("/Items/item-9/Images/Backdrop?"));
            assert!(req_line.contains("maxWidth=1280"));
            assert!(req_line.contains("format=webp"));
        });

        let client = JellyfinHttpClient::new(
            format!("http://{addr}"),
            ClientIdentity::new("Test TV", "dev-1"),
        )
        .expect("http client");
        let cache = ImageCache::default_tv();
        let req = ArtworkRequest::backdrop("item-9", Some("tag-1".to_string()));
        let key = req.canonical_cache_key();

        let bmp = cache
            .fetch_bitmap(&client, &key, &req, DecodedImageFormat::Rgb565)
            .expect("first fetch");
        assert_eq!(bmp.pixels.len(), 4 * 2 * 2);
        assert_eq!(u16::from_le_bytes([bmp.pixels[0], bmp.pixels[1]]), 0xF800);

        let bmp_cached = cache
            .fetch_bitmap(&client, &key, &req, DecodedImageFormat::Rgba8)
            .expect("cached fetch");
        assert_eq!(bmp_cached.pixels.len(), 4 * 2 * 4);
        assert_eq!(cache.stats().ram_hits, 1);
        server.join().expect("server join");
    }

    #[test]
    fn singleflight_deduplicates_concurrent_fetches_for_same_key() {
        let webp = encode_test_image(8, 8, [12, 200, 90, 255], ImageFormat::WebP);
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock server");
        let addr = listener.local_addr().expect("local addr");
        let barrier = Arc::new(std::sync::Barrier::new(6));

        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept single flight");
            let _ = serve_webp_once(&mut stream, &webp, 40);
            listener.set_nonblocking(true).expect("nonblocking");
            assert!(
                listener.accept().is_err(),
                "expected exactly one HTTP request under singleflight"
            );
        });

        let client = JellyfinHttpClient::new(
            format!("http://{addr}"),
            ClientIdentity::new("Test TV", "dev-sf"),
        )
        .expect("http client");
        let cache = ImageCache::default_tv();
        let req = ArtworkRequest::card("poster [1]", ImageType::Primary, Some("t1".to_string()))
            .with_server_scope("srv-1")
            .with_image_index(2);
        let key = req.canonical_cache_key();

        let workers: Vec<_> = (0..6)
            .map(|_| {
                let (c, http, r, k, b) = (
                    cache.clone(),
                    client.clone(),
                    req.clone(),
                    key.clone(),
                    Arc::clone(&barrier),
                );
                thread::spawn(move || {
                    b.wait();
                    c.fetch_or_decode(&http, &k, &r).expect("singleflight ok")
                })
            })
            .collect();

        for w in workers {
            let img = w.join().expect("join worker");
            assert_eq!((img.width, img.height), (8, 8));
        }
        server.join().expect("join server");
    }
}
