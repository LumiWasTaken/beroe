//! Shelf-packed `1024x1024` `fontdue` glyph atlas.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use beroe_models::SubtitleAppearance;
use fontdue::{Font, FontSettings};

use crate::render::batch::{BatchRenderer, UvRect};
use crate::render::gl_api::{
    GLint, GLuint, GlApi, GlError, GL_ALPHA, GL_R8, GL_RED, GL_UNSIGNED_BYTE,
};
use crate::theme::{Color, Rect, TypographyScale};

pub static EMBEDDED_NOTO_SANS_REGULAR: &[u8] =
    include_bytes!("../../../../assets/fonts/NotoSans-Regular.ttf");

pub static EMBEDDED_NOTO_SANS_MEDIUM: &[u8] =
    include_bytes!("../../../../assets/fonts/NotoSans-Medium.ttf");

pub static EMBEDDED_NOTO_SANS_BOLD: &[u8] =
    include_bytes!("../../../../assets/fonts/NotoSans-Bold.ttf");

pub const GLYPH_ATLAS_SIZE: u32 = 1024;

// Cap system font files at 4 MiB so large .ttc bundles stay within the 50 MiB TV RSS ceiling.
const MAX_SYSTEM_FONT_BYTES: u64 = 4 * 1024 * 1024;

// Zero-fill in 32 KiB strips via glTexSubImage2D to avoid a transient 1 MiB heap allocation.
const ATLAS_ZERO_CHUNK_BYTES: usize = 32 * 1024;
static ATLAS_ZERO_CHUNK: [u8; ATLAS_ZERO_CHUNK_BYTES] = [0u8; ATLAS_ZERO_CHUNK_BYTES];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum FontWeight {
    #[default]
    Regular,
    Medium,
    Bold,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TextAlign {
    #[default]
    Left,
    Center,
    Right,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FontSource {
    SystemFile(PathBuf),
    EmbeddedFallback,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TextMetrics {
    pub width: f32,
    pub height: f32,
    pub ascent: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LaidOutLine {
    pub text: String,
    pub width: f32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct MultilineLayout {
    pub lines: Vec<LaidOutLine>,
    pub max_line_width: f32,
    pub total_height: f32,
    pub line_height: f32,
    pub truncated: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct GlyphCacheKey {
    face_slot: u8,
    quantized_px: u16,
    ch: char,
}

#[derive(Clone, Copy, Debug)]
struct CachedGlyph {
    uv: UvRect,
    width: f32,
    height: f32,
    xmin: f32,
    ymin: f32,
    advance_width: f32,
    has_bitmap: bool,
}

struct LoadedFace {
    font: Arc<Font>,
    source: FontSource,
}

#[derive(Clone, Debug)]
struct EllipsizeCacheEntry {
    weight: FontWeight,
    quantized_px: u16,
    max_width_q: u32,
    source: Box<str>,
    fitted: Arc<str>,
    width: f32,
}

#[derive(Clone, Copy, Debug)]
struct ShapedGlyphQuad {
    dx: f32,
    dy: f32,
    width: f32,
    height: f32,
    uv: UvRect,
}

#[derive(Clone, Debug)]
struct ShapedLine {
    weight: FontWeight,
    quantized_px: u16,
    text: Box<str>,
    quads: Box<[ShapedGlyphQuad]>,
    advance: f32,
}

#[inline]
fn hash_ellipsize_lookup(weight: FontWeight, q_px: u16, max_width_q: u32, text: &str) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    weight.hash(&mut h);
    q_px.hash(&mut h);
    max_width_q.hash(&mut h);
    text.hash(&mut h);
    h.finish()
}

#[inline]
fn hash_shaped_lookup(weight: FontWeight, q_px: u16, text: &str) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    weight.hash(&mut h);
    q_px.hash(&mut h);
    text.hash(&mut h);
    h.finish()
}

pub struct TextRenderer {
    // Slots 0..3: primary faces; slots 3..6: embedded NotoSans fallbacks for missing glyphs.
    faces: [LoadedFace; 6],
    atlas_tex: GLuint,
    atlas_size: u32,
    shelf_x: u32,
    shelf_y: u32,
    shelf_height: u32,
    atlas_resets: usize,
    glyph_cache: HashMap<GlyphCacheKey, CachedGlyph>,
    advance_cache: std::sync::Mutex<HashMap<GlyphCacheKey, f32>>,
    ellipsize_cache: std::sync::Mutex<HashMap<u64, EllipsizeCacheEntry>>,
    shaped_cache: HashMap<u64, ShapedLine>,
}

impl std::fmt::Debug for TextRenderer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TextRenderer")
            .field("atlas_tex", &self.atlas_tex)
            .field("atlas_size", &self.atlas_size)
            .field("cached_glyphs", &self.glyph_cache.len())
            .field("regular_source", &self.faces[0].source)
            .field("medium_source", &self.faces[1].source)
            .field("bold_source", &self.faces[2].source)
            .finish()
    }
}

impl TextRenderer {
    pub fn new(gl: &GlApi) -> Result<Self, GlError> {
        let emb_reg = parse_embedded_font(EMBEDDED_NOTO_SANS_REGULAR);
        let emb_med = parse_embedded_font(EMBEDDED_NOTO_SANS_MEDIUM);
        let emb_bold = parse_embedded_font(EMBEDDED_NOTO_SANS_BOLD);

        let regular_sys = load_first_system_font(
            system_font_candidates(FontWeight::Regular),
            EMBEDDED_NOTO_SANS_REGULAR,
        );
        let medium_sys = load_first_system_font(
            system_font_candidates(FontWeight::Medium),
            EMBEDDED_NOTO_SANS_MEDIUM,
        );
        let bold_sys = load_first_system_font(
            system_font_candidates(FontWeight::Bold),
            EMBEDDED_NOTO_SANS_BOLD,
        );

        let faces = [
            regular_sys.unwrap_or_else(|| LoadedFace {
                font: Arc::clone(&emb_reg),
                source: FontSource::EmbeddedFallback,
            }),
            medium_sys.unwrap_or_else(|| LoadedFace {
                font: Arc::clone(&emb_med),
                source: FontSource::EmbeddedFallback,
            }),
            bold_sys.unwrap_or_else(|| LoadedFace {
                font: Arc::clone(&emb_bold),
                source: FontSource::EmbeddedFallback,
            }),
            LoadedFace {
                font: emb_reg,
                source: FontSource::EmbeddedFallback,
            },
            LoadedFace {
                font: emb_med,
                source: FontSource::EmbeddedFallback,
            },
            LoadedFace {
                font: emb_bold,
                source: FontSource::EmbeddedFallback,
            },
        ];

        Self::with_faces(gl, faces)
    }

    pub fn from_embedded_only(gl: &GlApi) -> Result<Self, GlError> {
        let emb_reg = parse_embedded_font(EMBEDDED_NOTO_SANS_REGULAR);
        let emb_med = parse_embedded_font(EMBEDDED_NOTO_SANS_MEDIUM);
        let emb_bold = parse_embedded_font(EMBEDDED_NOTO_SANS_BOLD);

        let faces = [
            LoadedFace {
                font: Arc::clone(&emb_reg),
                source: FontSource::EmbeddedFallback,
            },
            LoadedFace {
                font: Arc::clone(&emb_med),
                source: FontSource::EmbeddedFallback,
            },
            LoadedFace {
                font: Arc::clone(&emb_bold),
                source: FontSource::EmbeddedFallback,
            },
            LoadedFace {
                font: emb_reg,
                source: FontSource::EmbeddedFallback,
            },
            LoadedFace {
                font: emb_med,
                source: FontSource::EmbeddedFallback,
            },
            LoadedFace {
                font: emb_bold,
                source: FontSource::EmbeddedFallback,
            },
        ];
        Self::with_faces(gl, faces)
    }

    fn with_faces(gl: &GlApi, faces: [LoadedFace; 6]) -> Result<Self, GlError> {
        let atlas_size = GLYPH_ATLAS_SIZE.min(gl.max_texture_size());
        let atlas_tex = gl.create_texture();
        gl.active_texture_unit(0);
        gl.bind_texture_2d(atlas_tex);
        gl.set_texture_2d_linear_clamp();

        let (internal_fmt, pixel_fmt) = atlas_gl_formats(gl);
        if let Err(err) = gl.tex_image_2d(
            internal_fmt,
            atlas_size,
            atlas_size,
            pixel_fmt,
            GL_UNSIGNED_BYTE,
            None,
        ) {
            gl.bind_texture_2d(0);
            gl.delete_texture(atlas_tex);
            return Err(err);
        }
        if let Err(err) = zero_fill_bound_atlas(gl, atlas_size, pixel_fmt) {
            gl.bind_texture_2d(0);
            gl.delete_texture(atlas_tex);
            return Err(err);
        }
        gl.bind_texture_2d(0);

        Ok(Self {
            faces,
            atlas_tex,
            atlas_size,
            shelf_x: 1,
            shelf_y: 1,
            shelf_height: 0,
            atlas_resets: 0,
            glyph_cache: HashMap::with_capacity(512),
            advance_cache: std::sync::Mutex::new(HashMap::with_capacity(512)),
            ellipsize_cache: std::sync::Mutex::new(HashMap::with_capacity(256)),
            shaped_cache: HashMap::with_capacity(256),
        })
    }

    pub fn font_source(&self, weight: FontWeight) -> &FontSource {
        &self.faces[primary_slot(weight)].source
    }

    #[inline]
    pub const fn atlas_texture_id(&self) -> GLuint {
        self.atlas_tex
    }

    #[inline]
    pub const fn vram_bytes(&self) -> usize {
        (self.atlas_size as usize) * (self.atlas_size as usize)
    }

    #[inline]
    pub fn cached_glyph_count(&self) -> usize {
        self.glyph_cache.len()
    }

    #[inline]
    pub const fn atlas_reset_count(&self) -> usize {
        self.atlas_resets
    }

    #[inline]
    fn advance_with_guard<'a>(
        &'a self,
        adv_guard: &mut Option<std::sync::MutexGuard<'a, HashMap<GlyphCacheKey, f32>>>,
        slot: usize,
        q_key_px: u16,
        px: f32,
        ch: char,
    ) -> f32 {
        let key = GlyphCacheKey {
            face_slot: slot as u8,
            quantized_px: q_key_px,
            ch,
        };
        if let Some(g) = self.glyph_cache.get(&key) {
            return g.advance_width;
        }
        if adv_guard.is_none() {
            *adv_guard = self.advance_cache.lock().ok();
        }
        if let Some(guard) = adv_guard.as_ref() {
            if let Some(&adv) = guard.get(&key) {
                return adv;
            }
        }
        let adv = self.faces[slot].font.metrics(ch, px).advance_width;
        if let Some(guard) = adv_guard.as_mut() {
            guard.insert(key, adv);
        }
        adv
    }

    pub fn measure_line(&self, text: &str, weight: FontWeight, size_px: f32) -> TextMetrics {
        let (q_key_px, px) = quantize_px_with_key(size_px);
        let (ascent, line_h) = self.vertical_metrics(weight, px);
        let mut width = 0.0f32;
        let mut prev: Option<(usize, char)> = None;
        let mut adv_guard = None;

        for ch in text.chars() {
            if ch == '\n' || ch == '\r' {
                continue;
            }
            let (slot, resolved_ch) = self.resolve_face_and_char(weight, ch);
            let font = &self.faces[slot].font;
            if let Some((prev_slot, prev_ch)) = prev {
                if prev_slot == slot {
                    if let Some(kern) = font.horizontal_kern(prev_ch, resolved_ch, px) {
                        width += kern;
                    }
                }
            }
            width += self.advance_with_guard(&mut adv_guard, slot, q_key_px, px, resolved_ch);
            prev = Some((slot, resolved_ch));
        }
        drop(adv_guard);

        TextMetrics {
            width: width.max(0.0),
            height: line_h,
            ascent,
        }
    }

    fn truncate_single_line_arc(
        &self,
        text: &str,
        weight: FontWeight,
        size_px: f32,
        max_width: f32,
    ) -> (Arc<str>, f32) {
        if max_width <= 0.0 || text.is_empty() {
            return (Arc::from(""), 0.0);
        }
        let has_newlines = text.bytes().any(|b| b == b'\n' || b == b'\r');
        let owned_clean: String;
        let trimmed = if has_newlines {
            owned_clean = text
                .chars()
                .map(|c| if c == '\n' || c == '\r' { ' ' } else { c })
                .collect();
            owned_clean.trim_end()
        } else {
            text.trim_end()
        };
        if trimmed.is_empty() {
            return (Arc::from(""), 0.0);
        }

        let (q_key_px, px) = quantize_px_with_key(size_px);
        let max_width_q = (max_width * 4.0).round().max(0.0) as u32;
        let hash_key = hash_ellipsize_lookup(weight, q_key_px, max_width_q, trimmed);
        if let Ok(guard) = self.ellipsize_cache.lock() {
            if let Some(hit) = guard.get(&hash_key) {
                if hit.weight == weight
                    && hit.quantized_px == q_key_px
                    && hit.max_width_q == max_width_q
                    && hit.source.as_ref() == trimmed
                {
                    return (Arc::clone(&hit.fitted), hit.width);
                }
            }
        }

        let ellipsis = self.preferred_ellipsis_str(weight);
        let ellipsis_w = self.measure_line(ellipsis, weight, px).width;
        let target_w = max_width - ellipsis_w;

        let mut total_w = 0.0f32;
        let mut prev: Option<(usize, char)> = None;
        let mut cut_byte = 0usize;
        let mut cut_w = 0.0f32;
        let mut overflowed = false;
        let mut adv_guard = None;

        for (byte_idx, ch) in trimmed.char_indices() {
            let (slot, resolved_ch) = self.resolve_face_and_char(weight, ch);
            let mut step_w =
                self.advance_with_guard(&mut adv_guard, slot, q_key_px, px, resolved_ch);
            if let Some((prev_slot, prev_ch)) = prev {
                if prev_slot == slot {
                    if let Some(kern) =
                        self.faces[slot]
                            .font
                            .horizontal_kern(prev_ch, resolved_ch, px)
                    {
                        step_w += kern;
                    }
                }
            }
            let next_w = total_w + step_w;
            if next_w <= target_w {
                cut_byte = byte_idx + ch.len_utf8();
                cut_w = next_w;
            }
            if next_w > max_width {
                overflowed = true;
                break;
            }
            total_w = next_w;
            prev = Some((slot, resolved_ch));
        }
        drop(adv_guard);

        if !overflowed {
            let fitted: Arc<str> = Arc::from(trimmed);
            let final_w = total_w.max(0.0);
            if let Ok(mut guard) = self.ellipsize_cache.lock() {
                if guard.len() >= 512 {
                    guard.clear();
                }
                guard.insert(
                    hash_key,
                    EllipsizeCacheEntry {
                        weight,
                        quantized_px: q_key_px,
                        max_width_q,
                        source: trimmed.into(),
                        fitted: Arc::clone(&fitted),
                        width: final_w,
                    },
                );
            }
            return (fitted, final_w);
        }
        if ellipsis_w > max_width {
            return (Arc::from(""), 0.0);
        }
        let prefix = trimmed[..cut_byte].trim_end();
        let mut result = String::with_capacity(prefix.len() + ellipsis.len());
        result.push_str(prefix);
        result.push_str(ellipsis);
        let final_w = if prefix.len() == cut_byte {
            (cut_w + ellipsis_w).max(0.0)
        } else {
            self.measure_line(&result, weight, px).width
        };
        let fitted: Arc<str> = Arc::from(result);
        if let Ok(mut guard) = self.ellipsize_cache.lock() {
            if guard.len() >= 512 {
                guard.clear();
            }
            guard.insert(
                hash_key,
                EllipsizeCacheEntry {
                    weight,
                    quantized_px: q_key_px,
                    max_width_q,
                    source: trimmed.into(),
                    fitted: Arc::clone(&fitted),
                    width: final_w,
                },
            );
        }
        (fitted, final_w)
    }

    pub fn truncate_single_line_ellipsis(
        &self,
        text: &str,
        weight: FontWeight,
        size_px: f32,
        max_width: f32,
    ) -> String {
        self.truncate_single_line_arc(text, weight, size_px, max_width)
            .0
            .to_string()
    }

    pub fn layout_multiline(
        &self,
        text: &str,
        weight: FontWeight,
        size_px: f32,
        line_height_multiplier: f32,
        max_width: f32,
        max_lines: Option<usize>,
    ) -> MultilineLayout {
        let px = quantize_px(size_px);
        let line_height = (px * line_height_multiplier.max(1.0)).ceil();
        if max_width <= 1.0 || text.is_empty() || max_lines == Some(0) {
            return MultilineLayout {
                lines: Vec::new(),
                max_line_width: 0.0,
                total_height: 0.0,
                line_height,
                truncated: !text.is_empty() && max_lines == Some(0),
            };
        }

        let mut raw_lines: Vec<String> = Vec::new();
        for paragraph in text.split('\n') {
            let clean_para = paragraph.trim_end_matches('\r');
            if clean_para.trim().is_empty() {
                raw_lines.push(String::new());
                continue;
            }

            let mut current = String::new();
            for word in clean_para.split_whitespace() {
                let candidate = if current.is_empty() {
                    word.to_string()
                } else {
                    format!("{current} {word}")
                };

                if self.measure_line(&candidate, weight, px).width <= max_width {
                    current = candidate;
                } else {
                    if !current.is_empty() {
                        raw_lines.push(std::mem::take(&mut current));
                    }
                    if self.measure_line(word, weight, px).width <= max_width {
                        current = word.to_string();
                    } else {
                        for ch in word.chars() {
                            current.push(ch);
                            if self.measure_line(&current, weight, px).width > max_width
                                && current.chars().count() > 1
                            {
                                current.pop();
                                raw_lines.push(std::mem::take(&mut current));
                                current.push(ch);
                            }
                        }
                    }
                }
            }
            if !current.is_empty() {
                raw_lines.push(current);
            }
        }

        let mut truncated = false;
        if let Some(limit) = max_lines {
            if raw_lines.len() > limit {
                truncated = true;
                let overflow_tail = raw_lines[limit - 1..].join(" ");
                raw_lines.truncate(limit - 1);
                let ellipsized =
                    self.truncate_single_line_ellipsis(&overflow_tail, weight, px, max_width);
                raw_lines.push(ellipsized);
            }
        }

        let mut max_line_width = 0.0f32;
        let lines: Vec<LaidOutLine> = raw_lines
            .into_iter()
            .map(|line_str| {
                let w = self.measure_line(&line_str, weight, px).width;
                max_line_width = max_line_width.max(w);
                LaidOutLine {
                    text: line_str,
                    width: w,
                }
            })
            .collect();

        let total_height = lines.len() as f32 * line_height;
        MultilineLayout {
            lines,
            max_line_width,
            total_height,
            line_height,
            truncated,
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw_text_line(
        &mut self,
        gl: &GlApi,
        batch: &mut BatchRenderer,
        text: &str,
        pos: (f32, f32),
        weight: FontWeight,
        size_px: f32,
        color: Color,
    ) -> f32 {
        if text.is_empty() || color.a <= 0.001 {
            return 0.0;
        }
        let (q_key_px, px) = quantize_px_with_key(size_px);
        let base_x = pos.0.round();
        let base_y = pos.1.round();

        let s_hash = hash_shaped_lookup(weight, q_key_px, text);
        let tex = self.atlas_tex;
        if let Some(shaped) = self.shaped_cache.get(&s_hash) {
            if shaped.weight == weight
                && shaped.quantized_px == q_key_px
                && shaped.text.as_ref() == text
            {
                let adv = shaped.advance;
                for q in shaped.quads.iter() {
                    batch.draw_glyph_quad(
                        gl,
                        Rect::new(base_x + q.dx, base_y + q.dy, q.width, q.height),
                        q.uv,
                        tex,
                        color,
                    );
                }
                return adv;
            }
        }

        let (ascent, _) = self.vertical_metrics(weight, px);
        let mut pen_x = 0.0f32;
        let baseline_rel_y = ascent.round();
        let resets_before = self.atlas_resets;
        let mut prev: Option<(u8, char)> = None;
        let mut quads = Vec::with_capacity(text.len());

        for ch in text.chars() {
            if ch == '\n' || ch == '\r' {
                continue;
            }
            let (slot, resolved_ch) = self.resolve_face_and_char(weight, ch);
            let slot_u8 = slot as u8;
            if let Some((prev_slot, prev_ch)) = prev {
                if prev_slot == slot_u8 {
                    if let Some(kern) =
                        self.faces[slot]
                            .font
                            .horizontal_kern(prev_ch, resolved_ch, px)
                    {
                        pen_x += kern;
                    }
                }
            }

            let glyph = self.get_or_rasterize_glyph(gl, batch, slot_u8, q_key_px, px, resolved_ch);
            if glyph.has_bitmap {
                let dx = (pen_x + glyph.xmin).round();
                let dy = (baseline_rel_y - glyph.height - glyph.ymin).round();
                quads.push(ShapedGlyphQuad {
                    dx,
                    dy,
                    width: glyph.width,
                    height: glyph.height,
                    uv: glyph.uv,
                });
                batch.draw_glyph_quad(
                    gl,
                    Rect::new(base_x + dx, base_y + dy, glyph.width, glyph.height),
                    glyph.uv,
                    self.atlas_tex,
                    color,
                );
            }
            pen_x += glyph.advance_width;
            prev = Some((slot_u8, resolved_ch));
        }

        if self.atlas_resets == resets_before {
            if self.shaped_cache.len() >= 512 {
                self.shaped_cache.clear();
            }
            self.shaped_cache.insert(
                s_hash,
                ShapedLine {
                    weight,
                    quantized_px: q_key_px,
                    text: text.into(),
                    quads: quads.into_boxed_slice(),
                    advance: pen_x,
                },
            );
        }

        pen_x
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw_text_ellipsis(
        &mut self,
        gl: &GlApi,
        batch: &mut BatchRenderer,
        text: &str,
        bounds: Rect,
        weight: FontWeight,
        size_px: f32,
        color: Color,
        align: TextAlign,
    ) -> f32 {
        if bounds.width <= 0.0 || text.is_empty() || color.a <= 0.001 {
            return 0.0;
        }
        let (fitted, fitted_w) = self.truncate_single_line_arc(text, weight, size_px, bounds.width);
        if fitted.is_empty() {
            return 0.0;
        }
        let x = aligned_x(bounds, fitted_w, align);
        self.draw_text_line(gl, batch, &fitted, (x, bounds.y), weight, size_px, color)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw_text_multiline(
        &mut self,
        gl: &GlApi,
        batch: &mut BatchRenderer,
        text: &str,
        bounds: Rect,
        weight: FontWeight,
        size_px: f32,
        line_height_multiplier: f32,
        color: Color,
        align: TextAlign,
        max_lines: Option<usize>,
    ) -> MultilineLayout {
        let auto_max_lines = if bounds.height > 0.0 {
            let lh = (quantize_px(size_px) * line_height_multiplier.max(1.0)).ceil();
            let fit_lines = (bounds.height / lh).floor().max(1.0) as usize;
            Some(max_lines.map_or(fit_lines, |m| m.min(fit_lines)))
        } else {
            max_lines
        };

        let layout = self.layout_multiline(
            text,
            weight,
            size_px,
            line_height_multiplier,
            bounds.width,
            auto_max_lines,
        );

        for (idx, line) in layout.lines.iter().enumerate() {
            let y = bounds.y + idx as f32 * layout.line_height;
            let x = aligned_x(bounds, line.width, align);
            self.draw_text_line(gl, batch, &line.text, (x, y), weight, size_px, color);
        }

        layout
    }

    pub fn draw_osd_subtitle_cue(
        &mut self,
        gl: &GlApi,
        batch: &mut BatchRenderer,
        cue_text: &str,
        canvas_width: f32,
        canvas_height: f32,
        appearance: &SubtitleAppearance,
    ) {
        if cue_text.trim().is_empty() {
            return;
        }
        let size_px = (TypographyScale::TV_1080P.subtitle_osd_px
            * appearance.font_scale.clamp(0.5, 2.5))
        .round();
        let max_w = canvas_width * 0.82;
        let layout = self.layout_multiline(
            cue_text,
            FontWeight::Medium,
            size_px,
            TypographyScale::TV_1080P.line_height_multiplier,
            max_w,
            Some(4),
        );
        if layout.lines.is_empty() {
            return;
        }

        let block_x = (canvas_width - max_w) * 0.5;
        let block_y = (canvas_height - appearance.bottom_margin_px - layout.total_height).max(24.0);

        if appearance.background_opacity > 0.01 {
            let box_pad_x = 18.0;
            let box_pad_y = 8.0;
            let bg_rect = Rect::new(
                (canvas_width - layout.max_line_width) * 0.5 - box_pad_x,
                block_y - box_pad_y,
                layout.max_line_width + box_pad_x * 2.0,
                layout.total_height + box_pad_y * 2.0,
            );
            batch.draw_solid_rect(
                gl,
                bg_rect,
                Color::new(0.0, 0.0, 0.0, appearance.background_opacity.clamp(0.0, 1.0)),
                6.0,
            );
        }

        let fg = Color::from_rgba_array(appearance.text_color_rgba);
        let bounds = Rect::new(block_x, block_y, max_w, layout.total_height + 4.0);

        for (idx, line) in layout.lines.iter().enumerate() {
            let y = bounds.y + idx as f32 * layout.line_height;
            let x = aligned_x(bounds, line.width, TextAlign::Center);
            if appearance.drop_shadow {
                let shadow = Color::new(0.0, 0.0, 0.0, 0.90 * fg.a);
                self.draw_text_line(
                    gl,
                    batch,
                    &line.text,
                    (x + 2.0, y + 2.0),
                    FontWeight::Medium,
                    size_px,
                    shadow,
                );
            }
            self.draw_text_line(
                gl,
                batch,
                &line.text,
                (x, y),
                FontWeight::Medium,
                size_px,
                fg,
            );
        }
    }

    pub fn destroy(&mut self, gl: &GlApi) {
        gl.delete_texture(self.atlas_tex);
        self.atlas_tex = 0;
        self.glyph_cache.clear();
        self.shaped_cache.clear();
    }

    fn get_or_rasterize_glyph(
        &mut self,
        gl: &GlApi,
        batch: &mut BatchRenderer,
        face_slot: u8,
        quantized_px: u16,
        px: f32,
        ch: char,
    ) -> CachedGlyph {
        let key = GlyphCacheKey {
            face_slot,
            quantized_px,
            ch,
        };
        if let Some(&cached) = self.glyph_cache.get(&key) {
            return cached;
        }

        let (metrics, bitmap) = self.faces[face_slot as usize].font.rasterize(ch, px);
        let bw = metrics.width as u32;
        let bh = metrics.height as u32;

        if bw == 0
            || bh == 0
            || bitmap.is_empty()
            || bw + 2 > self.atlas_size
            || bh + 2 > self.atlas_size
        {
            let empty = CachedGlyph {
                uv: UvRect::FULL,
                width: 0.0,
                height: 0.0,
                xmin: metrics.xmin as f32,
                ymin: metrics.ymin as f32,
                advance_width: metrics.advance_width,
                has_bitmap: false,
            };
            if bw == 0 || bh == 0 || bitmap.is_empty() {
                self.glyph_cache.insert(key, empty);
            }
            return empty;
        }

        if self.shelf_x + bw + 1 > self.atlas_size {
            self.shelf_x = 1;
            self.shelf_y += self.shelf_height + 1;
            self.shelf_height = 0;
        }
        if self.shelf_y + bh + 1 > self.atlas_size {
            self.reset_atlas(gl, batch);
        }

        let gx = self.shelf_x;
        let gy = self.shelf_y;
        self.shelf_x += bw + 1;
        self.shelf_height = self.shelf_height.max(bh);

        let (_, pixel_fmt) = atlas_gl_formats(gl);
        gl.active_texture_unit(0);
        gl.bind_texture_2d(self.atlas_tex);
        let _ = gl.tex_sub_image_2d(gx, gy, bw, bh, pixel_fmt, GL_UNSIGNED_BYTE, &bitmap);

        let inv = 1.0 / (self.atlas_size as f32);
        let entry = CachedGlyph {
            uv: UvRect::new(
                gx as f32 * inv,
                gy as f32 * inv,
                (gx + bw) as f32 * inv,
                (gy + bh) as f32 * inv,
            ),
            width: bw as f32,
            height: bh as f32,
            xmin: metrics.xmin as f32,
            ymin: metrics.ymin as f32,
            advance_width: metrics.advance_width,
            has_bitmap: true,
        };
        self.glyph_cache.insert(key, entry);
        if let Ok(mut guard) = self.advance_cache.lock() {
            guard.insert(key, metrics.advance_width);
        }
        entry
    }

    fn reset_atlas(&mut self, gl: &GlApi, batch: &mut BatchRenderer) {
        batch.flush(gl);
        self.glyph_cache.clear();
        self.shaped_cache.clear();
        self.shelf_x = 1;
        self.shelf_y = 1;
        self.shelf_height = 0;
        self.atlas_resets += 1;

        let (_, pixel_fmt) = atlas_gl_formats(gl);
        gl.active_texture_unit(0);
        gl.bind_texture_2d(self.atlas_tex);
        let _ = zero_fill_bound_atlas(gl, self.atlas_size, pixel_fmt);
    }

    fn resolve_face_and_char(&self, weight: FontWeight, ch: char) -> (usize, char) {
        let primary = primary_slot(weight);
        if self.faces[primary].font.lookup_glyph_index(ch) != 0 {
            return (primary, ch);
        }
        let embedded = primary + 3;
        if !Arc::ptr_eq(&self.faces[primary].font, &self.faces[embedded].font)
            && self.faces[embedded].font.lookup_glyph_index(ch) != 0
        {
            return (embedded, ch);
        }
        if !Arc::ptr_eq(&self.faces[primary].font, &self.faces[3].font)
            && self.faces[3].font.lookup_glyph_index(ch) != 0
        {
            return (3, ch);
        }
        if self.faces[3].font.lookup_glyph_index('\u{FFFD}') != 0 {
            (3, '\u{FFFD}')
        } else {
            (3, '?')
        }
    }

    fn preferred_ellipsis_str(&self, weight: FontWeight) -> &'static str {
        let slot = primary_slot(weight);
        if self.faces[slot].font.lookup_glyph_index('\u{2026}') != 0
            || (!Arc::ptr_eq(&self.faces[slot].font, &self.faces[slot + 3].font)
                && self.faces[slot + 3].font.lookup_glyph_index('\u{2026}') != 0)
        {
            "\u{2026}"
        } else {
            "..."
        }
    }

    fn vertical_metrics(&self, weight: FontWeight, px: f32) -> (f32, f32) {
        let slot = primary_slot(weight);
        if let Some(lm) = self.faces[slot].font.horizontal_line_metrics(px) {
            let line_h = (lm.ascent - lm.descent + lm.line_gap).max(px);
            (lm.ascent, line_h)
        } else {
            (
                px * 0.80,
                px * TypographyScale::TV_1080P.line_height_multiplier,
            )
        }
    }
}

#[inline]
const fn primary_slot(weight: FontWeight) -> usize {
    match weight {
        FontWeight::Regular => 0,
        FontWeight::Medium => 1,
        FontWeight::Bold => 2,
    }
}

#[inline]
fn quantize_px_with_key(size_px: f32) -> (u16, f32) {
    let clamped = size_px.clamp(6.0, 256.0);
    let q = (clamped * 4.0).round() as u16;
    (q, f32::from(q) * 0.25)
}

#[inline]
fn quantize_px(size_px: f32) -> f32 {
    quantize_px_with_key(size_px).1
}

#[inline]
fn aligned_x(bounds: Rect, line_width: f32, align: TextAlign) -> f32 {
    match align {
        TextAlign::Left => bounds.x,
        TextAlign::Center => bounds.x + ((bounds.width - line_width) * 0.5).max(0.0),
        TextAlign::Right => bounds.x + (bounds.width - line_width).max(0.0),
    }
}

// Desktop GL 3.2+ Core Profile removed GL_ALPHA; use GL_R8/GL_RED there.
#[inline]
fn atlas_gl_formats(gl: &GlApi) -> (GLint, u32) {
    if gl.glyph_atlas_uses_red_channel() {
        (GL_R8 as GLint, GL_RED)
    } else {
        (GL_ALPHA as GLint, GL_ALPHA)
    }
}

fn zero_fill_bound_atlas(gl: &GlApi, atlas_size: u32, pixel_fmt: u32) -> Result<(), GlError> {
    if atlas_size == 0 {
        return Ok(());
    }
    let rows_per_chunk = ((ATLAS_ZERO_CHUNK.len() as u32) / atlas_size).max(1);
    let mut y = 0;
    while y < atlas_size {
        let h = rows_per_chunk.min(atlas_size - y);
        let byte_len = (atlas_size * h) as usize;
        gl.tex_sub_image_2d(
            0,
            y,
            atlas_size,
            h,
            pixel_fmt,
            GL_UNSIGNED_BYTE,
            &ATLAS_ZERO_CHUNK[..byte_len],
        )?;
        y += h;
    }
    Ok(())
}

fn parse_embedded_font(bytes: &[u8]) -> Arc<Font> {
    Arc::new(Font::from_bytes(bytes, FontSettings::default()).expect("invalid embedded font"))
}

fn load_first_system_font(candidates: Vec<PathBuf>, embedded_bytes: &[u8]) -> Option<LoadedFace> {
    for path in candidates {
        let Ok(meta) = std::fs::metadata(&path) else {
            continue;
        };
        if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_SYSTEM_FONT_BYTES {
            continue;
        }
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        // Skip files identical to the compiled-in subset so a fuller system font can win.
        if bytes.as_slice() == embedded_bytes {
            continue;
        }
        if let Ok(font) = Font::from_bytes(bytes, FontSettings::default()) {
            return Some(LoadedFace {
                font: Arc::new(font),
                source: FontSource::SystemFile(path),
            });
        }
    }
    None
}

fn system_font_candidates(weight: FontWeight) -> Vec<PathBuf> {
    let mut paths = Vec::with_capacity(20);

    let (noto_name, dejavu_name, liberation_name) = match weight {
        FontWeight::Regular => (
            "NotoSans-Regular.ttf",
            "DejaVuSans.ttf",
            "LiberationSans-Regular.ttf",
        ),
        FontWeight::Medium => (
            "NotoSans-Medium.ttf",
            "DejaVuSans.ttf",
            "LiberationSans-Regular.ttf",
        ),
        FontWeight::Bold => (
            "NotoSans-Bold.ttf",
            "DejaVuSans-Bold.ttf",
            "LiberationSans-Bold.ttf",
        ),
    };

    if let Ok(exe) = std::env::current_exe() {
        if let Some(bin_dir) = exe.parent() {
            paths.push(bin_dir.join("../assets/fonts").join(noto_name));
            paths.push(bin_dir.join("assets/fonts").join(noto_name));
        }
    }
    paths.push(Path::new("assets/fonts").join(noto_name));

    for dir in [
        "/usr/share/fonts/google-noto",
        "/usr/share/fonts/truetype/noto",
        "/usr/share/fonts/noto",
        "/usr/share/fonts",
    ] {
        paths.push(Path::new(dir).join(noto_name));
        if weight == FontWeight::Medium {
            paths.push(Path::new(dir).join("NotoSans-SemiBold.ttf"));
        }
    }

    for dir in [
        "/usr/share/fonts/dejavu",
        "/usr/share/fonts/dejavu-sans-fonts",
        "/usr/share/fonts/truetype/dejavu",
    ] {
        paths.push(Path::new(dir).join(dejavu_name));
    }
    for dir in [
        "/usr/share/fonts/liberation-sans-fonts",
        "/usr/share/fonts/truetype/liberation",
    ] {
        paths.push(Path::new(dir).join(liberation_name));
    }

    #[cfg(target_os = "macos")]
    {
        let mac_font = match weight {
            FontWeight::Bold => "/System/Library/Fonts/Supplemental/Arial Bold.ttf",
            _ => "/System/Library/Fonts/Supplemental/Arial.ttf",
        };
        paths.push(PathBuf::from(mac_font));
    }
    #[cfg(target_os = "windows")]
    {
        let win_font = match weight {
            FontWeight::Regular => r"C:\Windows\Fonts\segoeui.ttf",
            FontWeight::Medium => r"C:\Windows\Fonts\seguisb.ttf",
            FontWeight::Bold => r"C:\Windows\Fonts\segoeuib.ttf",
        };
        paths.push(PathBuf::from(win_font));
    }

    paths
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::batch::FrameConfig;
    use crate::render::gl_api::GlFlavor;
    use crate::theme::palette;

    #[test]
    fn embedded_fallback_renders_all_three_weights_without_host_fonts() {
        let (gl, state) = GlApi::headless_mock(GlFlavor::Gles2);
        let mut batch = BatchRenderer::new(&gl).unwrap();
        let mut text = TextRenderer::from_embedded_only(&gl).unwrap();

        assert_eq!(
            text.font_source(FontWeight::Regular),
            &FontSource::EmbeddedFallback
        );
        assert!(Arc::ptr_eq(&text.faces[0].font, &text.faces[3].font));
        assert!(Arc::ptr_eq(&text.faces[1].font, &text.faces[4].font));
        assert!(Arc::ptr_eq(&text.faces[2].font, &text.faces[5].font));
        assert_eq!(text.vram_bytes(), 1024 * 1024);

        batch.begin_frame(&gl, FrameConfig::default());
        let w_reg = text.draw_text_line(
            &gl,
            &mut batch,
            "Continue Watching",
            (64.0, 120.0),
            FontWeight::Regular,
            18.0,
            palette::TEXT_PRIMARY,
        );
        let w_med = text.draw_text_line(
            &gl,
            &mut batch,
            "Continue Watching",
            (64.0, 160.0),
            FontWeight::Medium,
            18.0,
            palette::TEXT_PRIMARY,
        );
        let w_bold = text.draw_text_line(
            &gl,
            &mut batch,
            "Continue Watching",
            (64.0, 200.0),
            FontWeight::Bold,
            26.0,
            palette::TEXT_PRIMARY,
        );
        let stats = batch.end_frame(&gl);

        assert!(w_reg > 80.0);
        assert!(w_med > 80.0);
        assert!(w_bold > w_reg);
        assert_eq!(stats.draw_calls, 1);
        assert!(state.lock().unwrap().tex_sub_image_uploads >= 10);

        text.destroy(&gl);
        batch.destroy(&gl);
    }

    #[test]
    fn single_line_ellipsis_and_multiline_overview_wrap_cleanly() {
        let (gl, _) = GlApi::headless_mock(GlFlavor::Gles2);
        let mut text = TextRenderer::from_embedded_only(&gl).unwrap();

        let long_title =
            "Neon Genesis Evangelion: The End of Evangelion Remastered Collector Edition";
        let truncated =
            text.truncate_single_line_ellipsis(long_title, FontWeight::Medium, 18.0, 220.0);
        assert!(truncated.ends_with('\u{2026}') || truncated.ends_with("..."));
        assert!(
            text.measure_line(&truncated, FontWeight::Medium, 18.0)
                .width
                <= 220.0
        );

        let synopsis = "After the Second Impact, teenager Shinji Ikari is summoned to Tokyo-3 by his estranged father to pilot Evangelion Unit-01 against mysterious beings known as Angels.";
        let wrapped =
            text.layout_multiline(synopsis, FontWeight::Regular, 18.0, 1.35, 340.0, Some(3));
        assert_eq!(wrapped.lines.len(), 3);
        assert!(wrapped.truncated);
        assert!(wrapped.max_line_width <= 340.0);

        text.destroy(&gl);
    }
}
