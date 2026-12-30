//! Bounded GPU texture LRU cache with throttled per-frame uploads.

use std::collections::{HashMap, VecDeque};

use beroe_models::{DecodedImageBitmap, DecodedImageFormat, DEFAULT_TEXTURE_CACHE_MAX_BYTES};

use crate::render::gl_api::{
    GLint, GLuint, GlApi, GlError, GL_RGB, GL_RGBA, GL_UNSIGNED_BYTE, GL_UNSIGNED_SHORT_5_6_5,
};
use crate::theme::{cubic_ease_out, POSTER_FADE_IN_DURATION_SECS};

pub const MAX_TEXTURE_UPLOADS_PER_FRAME: usize = 2;
pub const TV_TEXTURE_VRAM_BUDGET_BYTES: usize = DEFAULT_TEXTURE_CACHE_MAX_BYTES;
pub const PLAYBACK_TEXTURE_FLOOR_BYTES: usize = 4 * 1024 * 1024;

const MAX_PENDING_UPLOAD_QUEUE: usize = 24;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextureHandle {
    pub texture_id: GLuint,
    pub width: u32,
    pub height: u32,
    pub format: DecodedImageFormat,
    pub alpha: f32,
    pub vram_bytes: usize,
}

#[derive(Debug)]
struct ResidentTexture {
    texture_id: GLuint,
    width: u32,
    height: u32,
    format: DecodedImageFormat,
    vram_bytes: usize,
    last_used_tick: u64,
    fade_elapsed: f32,
    fade_duration: f32,
    pinned: bool,
}

impl ResidentTexture {
    #[inline]
    fn current_alpha(&self) -> f32 {
        if self.fade_duration <= 0.0 || self.fade_elapsed >= self.fade_duration {
            1.0
        } else {
            cubic_ease_out(self.fade_elapsed / self.fade_duration)
        }
    }

    #[inline]
    fn is_fading(&self) -> bool {
        self.fade_duration > 0.0 && self.fade_elapsed < self.fade_duration
    }
}

#[derive(Debug)]
struct PendingUpload {
    bitmap: DecodedImageBitmap,
    priority_tick: u64,
}

#[derive(Debug)]
pub struct TextureCache {
    max_vram_bytes: usize,
    used_vram_bytes: usize,
    max_uploads_per_frame: usize,
    scrolling: bool,
    fade_duration_secs: f32,
    access_clock: u64,
    entries: HashMap<String, ResidentTexture>,
    pending_queue: VecDeque<PendingUpload>,
    evicted_count: u64,
}

impl Default for TextureCache {
    fn default() -> Self {
        Self::new_tv_default()
    }
}

impl TextureCache {
    pub fn new_tv_default() -> Self {
        Self::new(TV_TEXTURE_VRAM_BUDGET_BYTES)
    }

    pub fn new(max_vram_bytes: usize) -> Self {
        Self {
            max_vram_bytes: max_vram_bytes.max(64 * 1024),
            used_vram_bytes: 0,
            max_uploads_per_frame: MAX_TEXTURE_UPLOADS_PER_FRAME,
            scrolling: false,
            fade_duration_secs: POSTER_FADE_IN_DURATION_SECS,
            access_clock: 1,
            entries: HashMap::with_capacity(64),
            pending_queue: VecDeque::with_capacity(MAX_PENDING_UPLOAD_QUEUE),
            evicted_count: 0,
        }
    }

    #[inline]
    pub const fn max_vram_bytes(&self) -> usize {
        self.max_vram_bytes
    }

    #[inline]
    pub const fn used_vram_bytes(&self) -> usize {
        self.used_vram_bytes
    }

    #[inline]
    pub const fn max_uploads_per_frame(&self) -> usize {
        self.max_uploads_per_frame
    }

    pub fn set_max_uploads_per_frame(&mut self, limit: usize) {
        self.max_uploads_per_frame = limit.min(MAX_TEXTURE_UPLOADS_PER_FRAME);
    }

    pub fn set_scrolling(&mut self, scrolling: bool) {
        self.scrolling = scrolling;
    }

    #[inline]
    pub const fn is_scrolling(&self) -> bool {
        self.scrolling
    }

    pub fn set_fade_duration_secs(&mut self, secs: f32) {
        self.fade_duration_secs = secs.max(0.0);
    }

    #[inline]
    pub fn resident_count(&self) -> usize {
        self.entries.len()
    }

    #[inline]
    pub fn pending_upload_count(&self) -> usize {
        self.pending_queue.len()
    }

    #[inline]
    pub const fn evicted_count(&self) -> u64 {
        self.evicted_count
    }

    pub fn needs_redraw(&self) -> bool {
        !self.pending_queue.is_empty() || self.entries.values().any(ResidentTexture::is_fading)
    }

    pub fn contains_or_pending(&self, cache_key: &str) -> bool {
        self.entries.contains_key(cache_key)
            || self
                .pending_queue
                .iter()
                .any(|item| item.bitmap.cache_key == cache_key)
    }

    pub fn compute_vram_bytes(
        width: u32,
        height: u32,
        format: DecodedImageFormat,
    ) -> Option<usize> {
        let bpp = match format {
            DecodedImageFormat::Rgba8 => 4usize,
            DecodedImageFormat::Rgb565 => 2usize,
        };
        (width as usize)
            .checked_mul(height as usize)
            .and_then(|px| px.checked_mul(bpp))
    }

    pub fn enqueue_decoded(&mut self, bitmap: DecodedImageBitmap) -> bool {
        if bitmap.width == 0 || bitmap.height == 0 || bitmap.cache_key.is_empty() {
            return false;
        }
        let Some(needed_bytes) =
            Self::compute_vram_bytes(bitmap.width, bitmap.height, bitmap.format)
        else {
            return false;
        };
        if bitmap.pixels.len() < needed_bytes || needed_bytes > self.max_vram_bytes {
            return false;
        }

        let tick = self.next_tick();
        if let Some(existing) = self
            .pending_queue
            .iter_mut()
            .find(|p| p.bitmap.cache_key == bitmap.cache_key)
        {
            existing.bitmap = bitmap;
            existing.priority_tick = tick;
            return true;
        }

        if self.pending_queue.len() >= MAX_PENDING_UPLOAD_QUEUE {
            if let Some((drop_idx, _)) = self
                .pending_queue
                .iter()
                .enumerate()
                .min_by_key(|(_, p)| p.priority_tick)
            {
                let _ = self.pending_queue.remove(drop_idx);
            }
        }

        self.pending_queue.push_back(PendingUpload {
            bitmap,
            priority_tick: tick,
        });
        true
    }

    /// Marks `cache_key` as MRU if resident, or boosts its pending upload priority.
    pub fn get(&mut self, cache_key: &str) -> Option<TextureHandle> {
        let tick = self.next_tick();
        if let Some(entry) = self.entries.get_mut(cache_key) {
            entry.last_used_tick = tick;
            return Some(TextureHandle {
                texture_id: entry.texture_id,
                width: entry.width,
                height: entry.height,
                format: entry.format,
                alpha: entry.current_alpha(),
                vram_bytes: entry.vram_bytes,
            });
        }

        if let Some(pending) = self
            .pending_queue
            .iter_mut()
            .find(|p| p.bitmap.cache_key == cache_key)
        {
            pending.priority_tick = tick;
        }
        None
    }

    pub fn peek(&self, cache_key: &str) -> Option<TextureHandle> {
        let entry = self.entries.get(cache_key)?;
        Some(TextureHandle {
            texture_id: entry.texture_id,
            width: entry.width,
            height: entry.height,
            format: entry.format,
            alpha: entry.current_alpha(),
            vram_bytes: entry.vram_bytes,
        })
    }

    pub fn set_pinned(&mut self, cache_key: &str, pinned: bool) {
        if let Some(entry) = self.entries.get_mut(cache_key) {
            entry.pinned = pinned;
        }
    }

    pub fn process_frame(&mut self, gl: &GlApi, dt_secs: f32) -> usize {
        let budget = if self.scrolling {
            0
        } else {
            self.max_uploads_per_frame
        };
        self.process_frame_with_budget(gl, dt_secs, budget)
    }

    pub fn process_frame_with_budget(
        &mut self,
        gl: &GlApi,
        dt_secs: f32,
        upload_budget: usize,
    ) -> usize {
        let dt = dt_secs.max(0.0);
        if dt > 0.0 {
            for entry in self.entries.values_mut() {
                if entry.fade_elapsed < entry.fade_duration {
                    entry.fade_elapsed = (entry.fade_elapsed + dt).min(entry.fade_duration);
                }
            }
        }

        let budget = upload_budget.min(MAX_TEXTURE_UPLOADS_PER_FRAME);
        let mut uploaded_this_frame = 0;
        while uploaded_this_frame < budget && !self.pending_queue.is_empty() {
            let Some((best_idx, _)) = self
                .pending_queue
                .iter()
                .enumerate()
                .max_by_key(|(_, p)| p.priority_tick)
            else {
                break;
            };
            let pending = self.pending_queue.remove(best_idx).unwrap();

            if self.upload_one(gl, pending.bitmap).is_ok() {
                uploaded_this_frame += 1;
            }
        }

        uploaded_this_frame
    }

    pub fn set_max_vram_bytes(&mut self, gl: &GlApi, max_bytes: usize) {
        self.max_vram_bytes = max_bytes.max(64 * 1024);
        self.evict_until_within(gl, self.max_vram_bytes);
    }

    pub fn trim_to_bytes(&mut self, gl: &GlApi, target_bytes: usize) -> usize {
        self.evict_until_within(gl, target_bytes)
    }

    pub fn remove(&mut self, gl: &GlApi, cache_key: &str) -> bool {
        self.pending_queue
            .retain(|p| p.bitmap.cache_key != cache_key);
        if let Some(old) = self.entries.remove(cache_key) {
            gl.delete_texture(old.texture_id);
            self.used_vram_bytes = self.used_vram_bytes.saturating_sub(old.vram_bytes);
            true
        } else {
            false
        }
    }

    pub fn clear(&mut self, gl: &GlApi) {
        for (_, entry) in self.entries.drain() {
            gl.delete_texture(entry.texture_id);
        }
        self.pending_queue.clear();
        self.used_vram_bytes = 0;
    }

    fn upload_one(&mut self, gl: &GlApi, bitmap: DecodedImageBitmap) -> Result<(), GlError> {
        let needed_bytes = Self::compute_vram_bytes(bitmap.width, bitmap.height, bitmap.format)
            .ok_or_else(|| GlError::InvalidTextureUpload("vram size overflow".to_string()))?;

        if needed_bytes > self.max_vram_bytes {
            return Err(GlError::InvalidTextureUpload(
                "bitmap exceeds vram budget".to_string(),
            ));
        }

        let was_resident = if let Some(prev) = self.entries.remove(&bitmap.cache_key) {
            gl.delete_texture(prev.texture_id);
            self.used_vram_bytes = self.used_vram_bytes.saturating_sub(prev.vram_bytes);
            true
        } else {
            false
        };

        let target_before_insert = self.max_vram_bytes.saturating_sub(needed_bytes);
        self.evict_until_within(gl, target_before_insert);

        if self.used_vram_bytes + needed_bytes > self.max_vram_bytes {
            return Err(GlError::InvalidTextureUpload(
                "insufficient unpinned vram".to_string(),
            ));
        }

        let tex_id = gl.create_texture();
        gl.active_texture_unit(0);
        gl.bind_texture_2d(tex_id);
        gl.set_texture_2d_linear_clamp();

        // GLES 2.0 requires internalformat == format.
        let (internal_fmt, fmt, ty) = match bitmap.format {
            DecodedImageFormat::Rgba8 => (GL_RGBA as GLint, GL_RGBA, GL_UNSIGNED_BYTE),
            DecodedImageFormat::Rgb565 => (GL_RGB as GLint, GL_RGB, GL_UNSIGNED_SHORT_5_6_5),
        };

        if let Err(err) = gl.tex_image_2d(
            internal_fmt,
            bitmap.width,
            bitmap.height,
            fmt,
            ty,
            Some(&bitmap.pixels),
        ) {
            gl.bind_texture_2d(0);
            gl.delete_texture(tex_id);
            return Err(err);
        }

        let tick = self.next_tick();
        self.used_vram_bytes += needed_bytes;
        self.entries.insert(
            bitmap.cache_key,
            ResidentTexture {
                texture_id: tex_id,
                width: bitmap.width,
                height: bitmap.height,
                format: bitmap.format,
                vram_bytes: needed_bytes,
                last_used_tick: tick,
                fade_elapsed: if was_resident {
                    self.fade_duration_secs
                } else {
                    0.0
                },
                fade_duration: self.fade_duration_secs,
                pinned: false,
            },
        );

        Ok(())
    }

    fn evict_until_within(&mut self, gl: &GlApi, max_allowed_bytes: usize) -> usize {
        let mut evicted_now = 0;
        while self.used_vram_bytes > max_allowed_bytes {
            let victim_key = self
                .entries
                .iter()
                .filter(|(_, e)| !e.pinned)
                .min_by_key(|(_, e)| e.last_used_tick)
                .map(|(k, _)| k.clone());

            let Some(key) = victim_key else {
                break;
            };
            if let Some(victim) = self.entries.remove(&key) {
                gl.delete_texture(victim.texture_id);
                self.used_vram_bytes = self.used_vram_bytes.saturating_sub(victim.vram_bytes);
                self.evicted_count += 1;
                evicted_now += 1;
            }
        }
        evicted_now
    }

    #[inline]
    fn next_tick(&mut self) -> u64 {
        let t = self.access_clock;
        self.access_clock = self.access_clock.wrapping_add(1);
        t
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::gl_api::GlFlavor;

    fn make_bitmap(key: &str, w: u32, h: u32, format: DecodedImageFormat) -> DecodedImageBitmap {
        let len = TextureCache::compute_vram_bytes(w, h, format).unwrap();
        DecodedImageBitmap {
            cache_key: key.to_string(),
            width: w,
            height: h,
            format,
            pixels: vec![0xAB; len],
        }
    }

    #[test]
    fn caps_uploads_at_two_per_frame_and_advances_fade() {
        let (gl, _) = GlApi::headless_mock(GlFlavor::Gles2);
        let mut cache = TextureCache::new_tv_default();
        assert_eq!(cache.max_vram_bytes(), 32 * 1024 * 1024);

        for i in 0..5 {
            assert!(cache.enqueue_decoded(make_bitmap(
                &format!("poster-{i}"),
                64,
                96,
                DecodedImageFormat::Rgba8
            )));
        }
        assert_eq!(cache.pending_upload_count(), 5);

        let up1 = cache.process_frame(&gl, 1.0 / 60.0);
        assert_eq!(up1, 2);
        assert_eq!(cache.resident_count(), 2);
        assert_eq!(cache.pending_upload_count(), 3);

        let h0 = cache.get("poster-4").unwrap();
        assert!(h0.alpha < 0.01);

        let up2 = cache.process_frame(&gl, 0.090);
        assert_eq!(up2, 2);
        let h_mid = cache.get("poster-4").unwrap();
        assert!(h_mid.alpha > 0.80 && h_mid.alpha < 0.95);

        let up3 = cache.process_frame(&gl, 0.100);
        assert_eq!(up3, 1);
        assert_eq!(cache.pending_upload_count(), 0);
        let h_done = cache.get("poster-4").unwrap();
        assert!((h_done.alpha - 1.0).abs() < 1e-5);

        cache.clear(&gl);
    }

    #[test]
    fn enforces_strict_lru_eviction_and_rgb565_backdrop_accounting() {
        let (gl, state) = GlApi::headless_mock(GlFlavor::Gles2);
        let mut cache = TextureCache::new(300 * 1024);

        for i in 0..4 {
            let key = format!("bg-{i}");
            cache.enqueue_decoded(make_bitmap(&key, 128, 256, DecodedImageFormat::Rgb565));
            cache.process_frame(&gl, 0.016);
        }
        assert_eq!(cache.resident_count(), 4);
        assert_eq!(cache.used_vram_bytes(), 4 * 65_536);

        assert!(cache.get("bg-0").is_some());

        cache.enqueue_decoded(make_bitmap("bg-4", 128, 256, DecodedImageFormat::Rgb565));
        cache.process_frame(&gl, 0.016);

        assert!(cache.used_vram_bytes() <= cache.max_vram_bytes());
        assert_eq!(cache.resident_count(), 4);
        assert!(cache.peek("bg-0").is_some());
        assert!(cache.peek("bg-1").is_none());
        assert!(cache.peek("bg-4").is_some());
        assert_eq!(cache.evicted_count(), 1);
        assert_eq!(state.lock().unwrap().live_textures.len(), 4);

        cache.clear(&gl);
        assert_eq!(state.lock().unwrap().live_textures.len(), 0);
    }

    #[test]
    fn out_of_memory_upload_deletes_incomplete_texture_without_recording_resident() {
        let (gl, state) = GlApi::headless_mock(GlFlavor::Gles2);
        state.lock().unwrap().simulate_oom = true;

        let mut cache = TextureCache::new_tv_default();
        assert!(cache.enqueue_decoded(make_bitmap(
            "oom-poster",
            64,
            96,
            DecodedImageFormat::Rgba8
        )));
        let uploaded = cache.process_frame(&gl, 0.016);

        assert_eq!(uploaded, 0);
        assert_eq!(cache.resident_count(), 0);
        assert_eq!(cache.used_vram_bytes(), 0);
        assert!(state.lock().unwrap().live_textures.is_empty());
    }

    #[test]
    fn zero_upload_budget_defers_uploads_while_advancing_resident_fades() {
        let (gl, state) = GlApi::headless_mock(GlFlavor::Gles2);
        let mut cache = TextureCache::new_tv_default();
        cache.set_max_uploads_per_frame(1);
        assert_eq!(cache.max_uploads_per_frame(), 1);

        assert!(cache.enqueue_decoded(make_bitmap("p-0", 64, 96, DecodedImageFormat::Rgb565)));
        assert!(cache.enqueue_decoded(make_bitmap("p-1", 64, 96, DecodedImageFormat::Rgb565)));

        assert_eq!(cache.process_frame(&gl, 0.016), 1);
        assert_eq!(cache.resident_count(), 1);
        assert_eq!(cache.pending_upload_count(), 1);
        assert!(cache.peek("p-1").unwrap().alpha < 0.01);

        assert_eq!(cache.process_frame_with_budget(&gl, 0.25, 0), 0);
        assert_eq!(cache.resident_count(), 1);
        assert_eq!(cache.pending_upload_count(), 1);
        assert_eq!(state.lock().unwrap().tex_image_uploads, 1);
        assert!((cache.peek("p-1").unwrap().alpha - 1.0).abs() < 1e-5);
        assert!(cache.needs_redraw());

        cache.set_max_uploads_per_frame(0);
        assert_eq!(cache.process_frame(&gl, 0.016), 0);

        assert_eq!(cache.process_frame_with_budget(&gl, 0.016, 1), 1);
        assert_eq!(cache.resident_count(), 2);
        assert_eq!(cache.pending_upload_count(), 0);
        cache.clear(&gl);
    }
}
