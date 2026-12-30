//! Indexed 2D quad batcher for SDF rounded rects, textures, and glyph atlases.

use beroe_backend::{RenderMode, VideoRect};

use crate::render::brand_mark::{brand_mark_rgba64, BRAND_MARK_SIZE};
use crate::render::gl_api::{
    GLint, GLuint, GlApi, GlError, GlFlavor, GL_ARRAY_BUFFER, GL_BLEND, GL_COLOR_BUFFER_BIT,
    GL_DYNAMIC_DRAW, GL_ELEMENT_ARRAY_BUFFER, GL_RGBA, GL_SCISSOR_TEST, GL_STATIC_DRAW,
    GL_UNSIGNED_BYTE,
};
use crate::render::shaders::ShaderSuite;
use crate::theme::{palette, CardMetrics, Color, LinearGradient, Rect};
use crate::{LOGICAL_CANVAS_HEIGHT, LOGICAL_CANVAS_WIDTH};

// 4096 * 4 = 16,384 vertices, fitting within GLES 2.0 u16 element indices.
pub const MAX_QUADS_PER_BATCH: usize = 4096;

// Rotating VBO ring avoids mid-frame glBufferData TA pipeline flushes on PowerVR TBDR GPUs.
const VBO_RING_COUNT: usize = 4;
const VBO_RING_CAPACITY_FLOATS: usize = 262_144; // 1 MiB per ring slot

const SDF_FLOATS_PER_VERTEX: usize = 30;
const TEX_FLOATS_PER_VERTEX: usize = 14;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct UvRect {
    pub u0: f32,
    pub v0: f32,
    pub u1: f32,
    pub v1: f32,
}

impl UvRect {
    pub const FULL: Self = Self {
        u0: 0.0,
        v0: 0.0,
        u1: 1.0,
        v1: 1.0,
    };

    pub const fn new(u0: f32, v0: f32, u1: f32, v1: f32) -> Self {
        Self { u0, v0, u1, v1 }
    }
}

impl Default for UvRect {
    fn default() -> Self {
        Self::FULL
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SdfRectSpec {
    pub rect: Rect,
    pub fill: LinearGradient,
    pub corner_radius: f32,
    pub border_width: f32,
    pub border_color: Color,
    pub glow_radius: f32,
    pub shadow_offset_y: f32,
    pub shadow_blur: f32,
    pub shadow_alpha: f32,
}

impl SdfRectSpec {
    pub const fn solid(rect: Rect, color: Color, corner_radius: f32) -> Self {
        Self {
            rect,
            fill: LinearGradient::solid(color),
            corner_radius,
            border_width: 0.0,
            border_color: palette::TRANSPARENT,
            glow_radius: 0.0,
            shadow_offset_y: 0.0,
            shadow_blur: 0.0,
            shadow_alpha: 0.0,
        }
    }

    pub const fn gradient(rect: Rect, fill: LinearGradient, corner_radius: f32) -> Self {
        Self {
            rect,
            fill,
            corner_radius,
            border_width: 0.0,
            border_color: palette::TRANSPARENT,
            glow_radius: 0.0,
            shadow_offset_y: 0.0,
            shadow_blur: 0.0,
            shadow_alpha: 0.0,
        }
    }

    pub fn card_surface(rect: Rect, surface_color: Color, metrics: &CardMetrics) -> Self {
        Self {
            rect,
            fill: LinearGradient::solid(surface_color),
            corner_radius: metrics.corner_radius_px,
            border_width: 0.0,
            border_color: palette::TRANSPARENT,
            glow_radius: 0.0,
            shadow_offset_y: metrics.shadow_offset_y_px,
            shadow_blur: metrics.shadow_blur_px,
            shadow_alpha: metrics.shadow_alpha,
        }
    }

    pub fn focus_ring(
        rect: Rect,
        corner_radius: f32,
        ring_alpha: f32,
        metrics: &CardMetrics,
    ) -> Self {
        let a = ring_alpha.clamp(0.0, 1.0);
        Self {
            rect,
            fill: LinearGradient::solid(palette::TRANSPARENT),
            corner_radius,
            border_width: metrics.focus_border_width_px,
            border_color: palette::ACCENT_PRIMARY.with_alpha(a),
            glow_radius: metrics.focus_glow_radius_px,
            shadow_offset_y: 0.0,
            shadow_blur: 0.0,
            shadow_alpha: 0.0,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct CardDrawParams {
    pub base_rect: Rect,
    pub surface_color: Color,
    pub poster_texture: Option<GLuint>,
    pub poster_alpha: f32,
    pub scale: f32,
    pub focus_alpha: f32,
    pub progress_ratio: Option<f32>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrameConfig {
    pub logical_width: f32,
    pub logical_height: f32,
    pub physical_width: u32,
    pub physical_height: u32,
    pub render_mode: RenderMode,
    pub video_active: bool,
    pub video_rect: Option<VideoRect>,
    /// Skip FBO clear in `OpenGlFramebuffer` mode so libmpv's rendered video frame stays beneath OSD.
    pub preserve_fbo_video: bool,
}

impl Default for FrameConfig {
    fn default() -> Self {
        Self {
            logical_width: LOGICAL_CANVAS_WIDTH as f32,
            logical_height: LOGICAL_CANVAS_HEIGHT as f32,
            physical_width: LOGICAL_CANVAS_WIDTH,
            physical_height: LOGICAL_CANVAS_HEIGHT,
            render_mode: RenderMode::OpenGlFramebuffer,
            video_active: false,
            video_rect: None,
            preserve_fbo_video: false,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FrameStats {
    pub draw_calls: usize,
    pub sdf_quads: usize,
    pub textured_quads: usize,
    pub vertices_submitted: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ActiveBatch {
    None,
    Sdf,
    Textured(GLuint),
}

#[derive(Debug)]
pub struct BatchRenderer {
    shaders: ShaderSuite,
    vao: Option<GLuint>,
    vbo_ring: [GLuint; VBO_RING_COUNT],
    vbo_ring_idx: usize,
    vbo_float_offset: usize,
    ibo: GLuint,
    white_tex: GLuint,
    brand_mark_tex: GLuint,
    sdf_vertices: Vec<f32>,
    tex_vertices: Vec<f32>,
    quad_count: usize,
    active_batch: ActiveBatch,
    bound_program: GLuint,
    enabled_attrib_count: u32,
    blend_enabled: bool,
    batch_opaque: bool,
    active_tex_unit_zero: bool,
    buffers_bound: bool,
    frame_config: FrameConfig,
    clip_stack: Vec<Rect>,
    stats: FrameStats,
}

impl BatchRenderer {
    pub fn new(gl: &GlApi) -> Result<Self, GlError> {
        let mut shaders = ShaderSuite::new(gl)?;
        let vao = if gl.flavor() == GlFlavor::DesktopGlCore {
            gl.create_vertex_array_if_supported()
        } else {
            None
        };
        if vao.is_some() {
            gl.bind_vertex_array(vao);
        }

        let mut vbo_ring = [0u32; VBO_RING_COUNT];
        for slot in &mut vbo_ring {
            *slot = gl.create_buffer();
            gl.bind_buffer(GL_ARRAY_BUFFER, *slot);
            gl.buffer_alloc_bytes(
                GL_ARRAY_BUFFER,
                VBO_RING_CAPACITY_FLOATS * std::mem::size_of::<f32>(),
                GL_DYNAMIC_DRAW,
            );
        }
        let ibo = gl.create_buffer();

        let mut indices = Vec::with_capacity(MAX_QUADS_PER_BATCH * 6);
        for q in 0..MAX_QUADS_PER_BATCH {
            let base = (q * 4) as u16;
            indices.extend_from_slice(&[base, base + 1, base + 2, base + 2, base + 3, base]);
        }
        gl.bind_buffer(GL_ELEMENT_ARRAY_BUFFER, ibo);
        gl.buffer_data_u16(GL_ELEMENT_ARRAY_BUFFER, &indices, GL_STATIC_DRAW);

        let white_tex = gl.create_texture();
        gl.active_texture_unit(0);
        gl.bind_texture_2d(white_tex);
        gl.set_texture_2d_linear_clamp();
        if let Err(err) = gl.tex_image_2d(
            GL_RGBA as GLint,
            1,
            1,
            GL_RGBA,
            GL_UNSIGNED_BYTE,
            Some(&[255, 255, 255, 255]),
        ) {
            gl.bind_texture_2d(0);
            gl.delete_texture(white_tex);
            if vao.is_some() {
                gl.unbind_vertex_array();
                gl.delete_vertex_array(vao);
            } else {
                gl.bind_buffer(GL_ELEMENT_ARRAY_BUFFER, 0);
            }
            gl.bind_buffer(GL_ARRAY_BUFFER, 0);
            for slot in vbo_ring {
                gl.delete_buffer(slot);
            }
            gl.delete_buffer(ibo);
            shaders.destroy(gl);
            return Err(err);
        }

        let brand_mark_tex = gl.create_texture();
        gl.bind_texture_2d(brand_mark_tex);
        gl.set_texture_2d_linear_clamp();
        if let Err(err) = gl.tex_image_2d(
            GL_RGBA as GLint,
            BRAND_MARK_SIZE,
            BRAND_MARK_SIZE,
            GL_RGBA,
            GL_UNSIGNED_BYTE,
            Some(brand_mark_rgba64()),
        ) {
            gl.bind_texture_2d(0);
            gl.delete_texture(brand_mark_tex);
            gl.delete_texture(white_tex);
            if vao.is_some() {
                gl.unbind_vertex_array();
                gl.delete_vertex_array(vao);
            } else {
                gl.bind_buffer(GL_ELEMENT_ARRAY_BUFFER, 0);
            }
            gl.bind_buffer(GL_ARRAY_BUFFER, 0);
            for slot in vbo_ring {
                gl.delete_buffer(slot);
            }
            gl.delete_buffer(ibo);
            shaders.destroy(gl);
            return Err(err);
        }

        gl.bind_texture_2d(0);
        gl.bind_buffer(GL_ELEMENT_ARRAY_BUFFER, 0);
        gl.bind_buffer(GL_ARRAY_BUFFER, 0);
        if vao.is_some() {
            gl.unbind_vertex_array();
        }

        Ok(Self {
            shaders,
            vao,
            vbo_ring,
            vbo_ring_idx: 0,
            vbo_float_offset: 0,
            ibo,
            white_tex,
            brand_mark_tex,
            sdf_vertices: Vec::with_capacity(1024 * SDF_FLOATS_PER_VERTEX),
            tex_vertices: Vec::with_capacity(2048 * TEX_FLOATS_PER_VERTEX),
            quad_count: 0,
            active_batch: ActiveBatch::None,
            bound_program: 0,
            enabled_attrib_count: 0,
            blend_enabled: true,
            batch_opaque: true,
            active_tex_unit_zero: false,
            buffers_bound: false,
            frame_config: FrameConfig::default(),
            clip_stack: Vec::with_capacity(8),
            stats: FrameStats::default(),
        })
    }

    #[inline]
    pub const fn shaders(&self) -> &ShaderSuite {
        &self.shaders
    }

    #[inline]
    pub const fn white_texture_id(&self) -> GLuint {
        self.white_tex
    }

    #[inline]
    pub const fn brand_mark_texture_id(&self) -> GLuint {
        self.brand_mark_tex
    }

    #[inline]
    pub const fn stats(&self) -> FrameStats {
        self.stats
    }

    #[inline]
    pub const fn is_video_active(&self) -> bool {
        self.frame_config.video_active
    }

    pub fn begin_frame(&mut self, gl: &GlApi, config: FrameConfig) {
        self.sdf_vertices.clear();
        self.tex_vertices.clear();
        self.quad_count = 0;
        self.active_batch = ActiveBatch::None;
        self.vbo_ring_idx = (self.vbo_ring_idx + 1) % VBO_RING_COUNT;
        self.vbo_float_offset = 0;
        self.bound_program = 0;
        self.enabled_attrib_count = 0;
        self.blend_enabled = true;
        self.batch_opaque = true;
        self.active_tex_unit_zero = false;
        self.buffers_bound = false;
        self.clip_stack.clear();
        self.stats = FrameStats::default();
        self.frame_config = FrameConfig {
            logical_width: config.logical_width.max(1.0),
            logical_height: config.logical_height.max(1.0),
            physical_width: config.physical_width.max(1),
            physical_height: config.physical_height.max(1),
            ..config
        };

        if self.vao.is_some() {
            gl.bind_vertex_array(self.vao);
        }
        gl.viewport(
            0,
            0,
            self.frame_config.physical_width as i32,
            self.frame_config.physical_height as i32,
        );
        gl.setup_2d_pipeline_state();

        let bg = palette::BG_CANVAS;
        if self.frame_config.video_active {
            match self.frame_config.render_mode {
                RenderMode::HardwareOverlayPunchThrough => {
                    let full_w = self.frame_config.physical_width;
                    let full_h = self.frame_config.physical_height;
                    match self.frame_config.video_rect {
                        Some(vr) if !is_fullscreen_video_rect(vr, full_w, full_h) => {
                            // Opaque black bars outside vr; transparent hole inside vr for the hardware plane.
                            gl.clear_color(0.0, 0.0, 0.0, 1.0);
                            gl.clear(GL_COLOR_BUFFER_BIT);
                            self.punch_through_video_rect(gl, vr);
                        }
                        _ => {
                            gl.clear_color(0.0, 0.0, 0.0, 0.0);
                            gl.clear(GL_COLOR_BUFFER_BIT);
                        }
                    }
                }
                RenderMode::OpenGlFramebuffer => {
                    if !self.frame_config.preserve_fbo_video {
                        gl.clear_color(0.0, 0.0, 0.0, 1.0);
                        gl.clear(GL_COLOR_BUFFER_BIT);
                    }
                }
            }
        } else {
            gl.clear_color(bg.r, bg.g, bg.b, bg.a);
            gl.clear(GL_COLOR_BUFFER_BIT);
        }
    }

    /// Clears `vr` (physical top-left px) to `RGBA(0,0,0,0)` for Wayland hardware video punch-through.
    pub fn punch_through_video_rect(&mut self, gl: &GlApi, vr: VideoRect) {
        if vr.width == 0 || vr.height == 0 {
            return;
        }
        let phys_w = self.frame_config.physical_width as i32;
        let phys_h = self.frame_config.physical_height as i32;
        let x0 = vr.x.clamp(0, phys_w);
        let y0 = vr.y.clamp(0, phys_h);
        let x1 = vr.x.saturating_add(vr.width as i32).clamp(0, phys_w);
        let y1 = vr.y.saturating_add(vr.height as i32).clamp(0, phys_h);
        let w = x1 - x0;
        let h = y1 - y0;
        if w <= 0 || h <= 0 {
            return;
        }
        self.flush(gl);
        if !self.blend_enabled {
            gl.enable(GL_BLEND);
            self.blend_enabled = true;
        }
        let gl_y = phys_h - y1;
        gl.enable(GL_SCISSOR_TEST);
        gl.scissor(x0, gl_y, w, h);
        gl.clear_color(0.0, 0.0, 0.0, 0.0);
        gl.clear(GL_COLOR_BUFFER_BIT);
        self.apply_current_clip_state(gl);
    }

    pub fn punch_through_logical_rect(&mut self, gl: &GlApi, rect: Rect) {
        if !rect.is_non_empty() {
            return;
        }
        let [sx, sy, sw, sh] = self.logical_to_gl_scissor(rect);
        if sw <= 0 || sh <= 0 {
            return;
        }
        self.flush(gl);
        if !self.blend_enabled {
            gl.enable(GL_BLEND);
            self.blend_enabled = true;
        }
        gl.enable(GL_SCISSOR_TEST);
        gl.scissor(sx, sy, sw, sh);
        gl.clear_color(0.0, 0.0, 0.0, 0.0);
        gl.clear(GL_COLOR_BUFFER_BIT);
        self.apply_current_clip_state(gl);
    }

    pub fn push_clip_rect(&mut self, gl: &GlApi, clip: Rect) {
        self.flush(gl);
        let effective = match self.clip_stack.last() {
            Some(parent) => parent.intersect(&clip),
            None => clip,
        };
        self.clip_stack.push(effective);
        self.apply_current_clip_state(gl);
    }

    pub fn pop_clip_rect(&mut self, gl: &GlApi) {
        self.flush(gl);
        let _ = self.clip_stack.pop();
        self.apply_current_clip_state(gl);
    }

    #[inline]
    pub fn draw_sdf_rect(&mut self, gl: &GlApi, spec: &SdfRectSpec) {
        self.draw_sdf_rect_with_glow(gl, spec, spec.border_color);
    }

    pub fn draw_sdf_rect_with_glow(&mut self, gl: &GlApi, spec: &SdfRectSpec, glow_color: Color) {
        if !spec.rect.is_non_empty() {
            return;
        }
        if self.active_batch != ActiveBatch::Sdf || self.quad_count >= MAX_QUADS_PER_BATCH {
            self.flush(gl);
            self.active_batch = ActiveBatch::Sdf;
        }

        let half_w = spec.rect.width * 0.5;
        let half_h = spec.rect.height * 0.5;
        let (cx, cy) = spec.rect.center();

        let shadow_reach = if spec.shadow_alpha > 0.001 {
            spec.shadow_blur * 1.5 + spec.shadow_offset_y.abs() + 2.0
        } else {
            0.0
        };
        let border_reach = if spec.border_width > 0.001 || spec.glow_radius > 0.01 {
            spec.border_width + spec.glow_radius + 2.0
        } else {
            0.0
        };
        let pad = shadow_reach
            .max(border_reach)
            .max(if spec.corner_radius > 0.05 { 1.0 } else { 0.0 });

        let lx0 = -half_w - pad;
        let ly0 = -half_h - pad;
        let lx1 = half_w + pad;
        let ly1 = half_h + pad;

        let corners = [
            (cx + lx0, cy + ly0, lx0, ly0),
            (cx + lx1, cy + ly0, lx1, ly0),
            (cx + lx1, cy + ly1, lx1, ly1),
            (cx + lx0, cy + ly1, lx0, ly1),
        ];

        let c_start = spec.fill.start_color.to_array();
        let c_end = spec.fill.end_color.to_array();
        let c_border = spec.border_color.to_array();
        let c_glow = glow_color.to_array();
        let [dx, dy] = spec.fill.direction;
        let dir_len_sq = dx * dx + dy * dy;
        let g_dir = if dir_len_sq > 1e-8 {
            if (dir_len_sq - 1.0).abs() <= 1e-5 {
                [dx, dy]
            } else {
                let inv = dir_len_sq.sqrt().recip();
                [dx * inv, dy * inv]
            }
        } else {
            [0.0, 0.0]
        };

        let quad_opaque = spec.corner_radius <= 0.05
            && spec.shadow_alpha <= 0.001
            && spec.glow_radius <= 0.01
            && spec.border_width <= 0.01
            && c_start[3] >= 0.999
            && c_end[3] >= 0.999;
        if self.quad_count == 0 {
            self.batch_opaque = quad_opaque;
        } else {
            self.batch_opaque &= quad_opaque;
        }

        for (sx, sy, lx, ly) in corners {
            self.sdf_vertices.extend_from_slice(&[
                sx,
                sy,
                lx,
                ly,
                half_w,
                half_h,
                spec.corner_radius,
                spec.border_width,
                spec.glow_radius,
                spec.shadow_blur,
                spec.shadow_offset_y,
                spec.shadow_alpha,
                c_start[0],
                c_start[1],
                c_start[2],
                c_start[3],
                c_end[0],
                c_end[1],
                c_end[2],
                c_end[3],
                c_border[0],
                c_border[1],
                c_border[2],
                c_border[3],
                g_dir[0],
                g_dir[1],
                c_glow[0],
                c_glow[1],
                c_glow[2],
                c_glow[3],
            ]);
        }

        self.quad_count += 1;
        self.stats.sdf_quads += 1;
    }

    #[inline]
    pub fn draw_solid_rect(&mut self, gl: &GlApi, rect: Rect, color: Color, corner_radius: f32) {
        self.draw_sdf_rect(gl, &SdfRectSpec::solid(rect, color, corner_radius));
    }

    #[inline]
    pub fn draw_linear_gradient(
        &mut self,
        gl: &GlApi,
        rect: Rect,
        gradient: LinearGradient,
        corner_radius: f32,
    ) {
        self.draw_sdf_rect(gl, &SdfRectSpec::gradient(rect, gradient, corner_radius));
    }

    pub fn draw_osd_top_scrim(&mut self, gl: &GlApi, height_px: f32, opacity: f32) {
        let a = opacity.clamp(0.0, 1.0);
        let grad = LinearGradient::top_to_bottom(
            palette::OSD_SCRIM_OPAQUE.scale_alpha(a),
            palette::OSD_SCRIM_CLEAR,
        );
        let rect = Rect::new(0.0, 0.0, self.frame_config.logical_width, height_px);
        self.draw_linear_gradient(gl, rect, grad, 0.0);
    }

    pub fn draw_osd_bottom_scrim(&mut self, gl: &GlApi, height_px: f32, opacity: f32) {
        let a = opacity.clamp(0.0, 1.0);
        let grad = LinearGradient::bottom_to_top(
            palette::OSD_SCRIM_OPAQUE.scale_alpha(a),
            palette::OSD_SCRIM_CLEAR,
        );
        let y = (self.frame_config.logical_height - height_px).max(0.0);
        let rect = Rect::new(0.0, y, self.frame_config.logical_width, height_px);
        self.draw_linear_gradient(gl, rect, grad, 0.0);
    }

    pub fn draw_backdrop_vignette(&mut self, gl: &GlApi, scrim_opacity: f32) {
        let w = self.frame_config.logical_width;
        let h = self.frame_config.logical_height;
        let top_scrim = palette::BG_CANVAS.with_alpha((0.78 * scrim_opacity).clamp(0.0, 1.0));
        let bottom_scrim = palette::BG_CANVAS.with_alpha((0.96 * scrim_opacity).clamp(0.0, 1.0));
        self.draw_linear_gradient(
            gl,
            Rect::new(0.0, 0.0, w, h),
            LinearGradient::top_to_bottom(top_scrim, bottom_scrim),
            0.0,
        );
    }

    pub fn draw_textured_quad(
        &mut self,
        gl: &GlApi,
        rect: Rect,
        uv: UvRect,
        texture_id: GLuint,
        tint: Color,
        corner_radius: f32,
    ) {
        self.draw_textured_quad_with_format(gl, rect, uv, texture_id, tint, corner_radius, false);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw_textured_quad_with_format(
        &mut self,
        gl: &GlApi,
        rect: Rect,
        uv: UvRect,
        texture_id: GLuint,
        tint: Color,
        corner_radius: f32,
        opaque_texels: bool,
    ) {
        let (tex, is_opaque_tex) = if texture_id == 0 {
            (self.white_tex, true)
        } else {
            (texture_id, opaque_texels)
        };
        self.push_textured_quad_internal(
            gl,
            rect,
            uv,
            tex,
            tint,
            corner_radius,
            0.0,
            is_opaque_tex,
        );
    }

    #[inline]
    pub fn draw_glyph_quad(
        &mut self,
        gl: &GlApi,
        rect: Rect,
        uv: UvRect,
        atlas_texture_id: GLuint,
        color: Color,
    ) {
        self.push_textured_quad_internal(gl, rect, uv, atlas_texture_id, color, 0.0, 1.0, false);
    }

    pub fn draw_jellyfin_card(
        &mut self,
        gl: &GlApi,
        params: &CardDrawParams,
        metrics: &CardMetrics,
    ) {
        let scaled = params.base_rect.scaled_from_center(params.scale);
        if !scaled.is_non_empty() {
            return;
        }

        let surface_spec = SdfRectSpec::card_surface(scaled, params.surface_color, metrics);
        self.draw_sdf_rect(gl, &surface_spec);

        if let Some(tex_id) = params.poster_texture {
            let alpha = params.poster_alpha.clamp(0.0, 1.0);
            if alpha > 0.001 {
                self.draw_textured_quad(
                    gl,
                    scaled,
                    UvRect::FULL,
                    tex_id,
                    Color::new(1.0, 1.0, 1.0, alpha),
                    metrics.corner_radius_px,
                );
            }
        }

        if let Some(ratio) = params.progress_ratio.filter(|&r| r > 0.005) {
            let clamped = ratio.clamp(0.0, 1.0);
            let bar_h = metrics.progress_bar_height_px;
            let track_rect = Rect::new(scaled.x, scaled.bottom() - bar_h, scaled.width, bar_h);
            self.draw_solid_rect(gl, track_rect, palette::PROGRESS_TRACK, 1.5);
            let fill_rect = Rect::new(
                track_rect.x,
                track_rect.y,
                track_rect.width * clamped,
                bar_h,
            );
            self.draw_solid_rect(gl, fill_rect, palette::ACCENT_PRIMARY, 1.5);
        }

        if params.focus_alpha > 0.002 {
            let ring_spec = SdfRectSpec::focus_ring(
                scaled,
                metrics.corner_radius_px,
                params.focus_alpha,
                metrics,
            );
            self.draw_sdf_rect(gl, &ring_spec);
        }
    }

    pub fn flush(&mut self, gl: &GlApi) {
        if self.quad_count == 0 {
            self.active_batch = ActiveBatch::None;
            self.batch_opaque = true;
            return;
        }

        let index_count = self.quad_count * 6;
        let vertex_count = self.quad_count * 4;
        if !self.buffers_bound {
            if self.vao.is_some() {
                gl.bind_vertex_array(self.vao);
            }
            let active_vbo = self.vbo_ring[self.vbo_ring_idx];
            gl.bind_buffer(GL_ARRAY_BUFFER, active_vbo);
            gl.bind_buffer(GL_ELEMENT_ARRAY_BUFFER, self.ibo);
            self.buffers_bound = true;
        }

        let need_blend = !self.batch_opaque;
        if self.blend_enabled != need_blend {
            if need_blend {
                gl.enable(GL_BLEND);
            } else {
                gl.disable(GL_BLEND);
            }
            self.blend_enabled = need_blend;
        }

        match self.active_batch {
            ActiveBatch::None => {}
            ActiveBatch::Sdf => {
                if self.bound_program != self.shaders.sdf.program {
                    gl.use_program(self.shaders.sdf.program);
                    gl.uniform_2f(
                        self.shaders.sdf.u_canvas_size,
                        self.frame_config.logical_width,
                        self.frame_config.logical_height,
                    );
                    self.bound_program = self.shaders.sdf.program;
                }
                let needed = self.sdf_vertices.len();
                let base_float = if self.vbo_float_offset + needed <= VBO_RING_CAPACITY_FLOATS {
                    let off = self.vbo_float_offset;
                    gl.buffer_sub_data_f32(
                        GL_ARRAY_BUFFER,
                        off * std::mem::size_of::<f32>(),
                        &self.sdf_vertices,
                    );
                    self.vbo_float_offset += needed;
                    off
                } else if needed <= VBO_RING_CAPACITY_FLOATS {
                    gl.buffer_alloc_bytes(
                        GL_ARRAY_BUFFER,
                        VBO_RING_CAPACITY_FLOATS * std::mem::size_of::<f32>(),
                        GL_DYNAMIC_DRAW,
                    );
                    gl.buffer_sub_data_f32(GL_ARRAY_BUFFER, 0, &self.sdf_vertices);
                    self.vbo_float_offset = needed;
                    0
                } else {
                    gl.buffer_data_f32(GL_ARRAY_BUFFER, &self.sdf_vertices, GL_DYNAMIC_DRAW);
                    self.vbo_float_offset = VBO_RING_CAPACITY_FLOATS;
                    0
                };

                self.set_enabled_attribs(gl, 8);
                gl.vertex_attrib_pointer_f32(0, 4, SDF_FLOATS_PER_VERTEX, base_float);
                gl.vertex_attrib_pointer_f32(1, 4, SDF_FLOATS_PER_VERTEX, base_float + 4);
                gl.vertex_attrib_pointer_f32(2, 4, SDF_FLOATS_PER_VERTEX, base_float + 8);
                gl.vertex_attrib_pointer_f32(3, 4, SDF_FLOATS_PER_VERTEX, base_float + 12);
                gl.vertex_attrib_pointer_f32(4, 4, SDF_FLOATS_PER_VERTEX, base_float + 16);
                gl.vertex_attrib_pointer_f32(5, 4, SDF_FLOATS_PER_VERTEX, base_float + 20);
                gl.vertex_attrib_pointer_f32(6, 2, SDF_FLOATS_PER_VERTEX, base_float + 24);
                gl.vertex_attrib_pointer_f32(7, 4, SDF_FLOATS_PER_VERTEX, base_float + 26);

                gl.draw_elements_triangles_u16(index_count);
                self.sdf_vertices.clear();
            }
            ActiveBatch::Textured(tex_id) => {
                if self.bound_program != self.shaders.textured.program {
                    gl.use_program(self.shaders.textured.program);
                    gl.uniform_2f(
                        self.shaders.textured.u_canvas_size,
                        self.frame_config.logical_width,
                        self.frame_config.logical_height,
                    );
                    gl.uniform_1i(self.shaders.textured.u_tex, 0);
                    gl.uniform_1f(
                        self.shaders.textured.u_glyph_red_channel,
                        if gl.glyph_atlas_uses_red_channel() {
                            1.0
                        } else {
                            0.0
                        },
                    );
                    self.bound_program = self.shaders.textured.program;
                }
                if !self.active_tex_unit_zero {
                    gl.active_texture_unit(0);
                    self.active_tex_unit_zero = true;
                }
                gl.bind_texture_2d(tex_id);

                let needed = self.tex_vertices.len();
                let base_float = if self.vbo_float_offset + needed <= VBO_RING_CAPACITY_FLOATS {
                    let off = self.vbo_float_offset;
                    gl.buffer_sub_data_f32(
                        GL_ARRAY_BUFFER,
                        off * std::mem::size_of::<f32>(),
                        &self.tex_vertices,
                    );
                    self.vbo_float_offset += needed;
                    off
                } else if needed <= VBO_RING_CAPACITY_FLOATS {
                    gl.buffer_alloc_bytes(
                        GL_ARRAY_BUFFER,
                        VBO_RING_CAPACITY_FLOATS * std::mem::size_of::<f32>(),
                        GL_DYNAMIC_DRAW,
                    );
                    gl.buffer_sub_data_f32(GL_ARRAY_BUFFER, 0, &self.tex_vertices);
                    self.vbo_float_offset = needed;
                    0
                } else {
                    gl.buffer_data_f32(GL_ARRAY_BUFFER, &self.tex_vertices, GL_DYNAMIC_DRAW);
                    self.vbo_float_offset = VBO_RING_CAPACITY_FLOATS;
                    0
                };

                self.set_enabled_attribs(gl, 4);
                gl.vertex_attrib_pointer_f32(0, 4, TEX_FLOATS_PER_VERTEX, base_float);
                gl.vertex_attrib_pointer_f32(1, 4, TEX_FLOATS_PER_VERTEX, base_float + 4);
                gl.vertex_attrib_pointer_f32(2, 4, TEX_FLOATS_PER_VERTEX, base_float + 8);
                gl.vertex_attrib_pointer_f32(3, 2, TEX_FLOATS_PER_VERTEX, base_float + 12);

                gl.draw_elements_triangles_u16(index_count);
                self.tex_vertices.clear();
            }
        }

        self.stats.draw_calls += 1;
        self.stats.vertices_submitted += vertex_count;
        self.quad_count = 0;
        self.active_batch = ActiveBatch::None;
        self.batch_opaque = true;
    }

    pub fn end_frame(&mut self, gl: &GlApi) -> FrameStats {
        self.flush(gl);
        self.clip_stack.clear();
        self.set_enabled_attribs(gl, 0);
        if !self.blend_enabled {
            gl.enable(GL_BLEND);
            self.blend_enabled = true;
        }
        self.bound_program = 0;
        self.active_tex_unit_zero = false;
        self.buffers_bound = false;
        // Reset GL state before handing the context back to libmpv.
        gl.disable(GL_SCISSOR_TEST);
        gl.use_program(0);
        gl.bind_buffer(GL_ARRAY_BUFFER, 0);
        if self.vao.is_some() {
            gl.bind_vertex_array(self.vao);
            gl.bind_buffer(GL_ELEMENT_ARRAY_BUFFER, 0);
            gl.unbind_vertex_array();
        } else {
            gl.bind_buffer(GL_ELEMENT_ARRAY_BUFFER, 0);
        }
        self.stats
    }

    pub fn destroy(&mut self, gl: &GlApi) {
        self.set_enabled_attribs(gl, 0);
        if !self.blend_enabled {
            gl.enable(GL_BLEND);
            self.blend_enabled = true;
        }
        self.bound_program = 0;
        self.active_tex_unit_zero = false;
        self.buffers_bound = false;
        gl.use_program(0);
        // Unbind VAO before deleting IBO so Core Profile drivers do not mutate a bound VAO.
        if self.vao.is_some() {
            gl.unbind_vertex_array();
            gl.delete_vertex_array(self.vao);
            self.vao = None;
        } else {
            gl.bind_buffer(GL_ELEMENT_ARRAY_BUFFER, 0);
        }
        gl.bind_buffer(GL_ARRAY_BUFFER, 0);
        self.shaders.destroy(gl);
        gl.delete_texture(self.brand_mark_tex);
        gl.delete_texture(self.white_tex);
        for slot in &mut self.vbo_ring {
            gl.delete_buffer(*slot);
            *slot = 0;
        }
        gl.delete_buffer(self.ibo);
        self.brand_mark_tex = 0;
        self.white_tex = 0;
        self.ibo = 0;
    }

    #[inline]
    fn set_enabled_attribs(&mut self, gl: &GlApi, target_count: u32) {
        while self.enabled_attrib_count < target_count {
            gl.enable_vertex_attrib(self.enabled_attrib_count);
            self.enabled_attrib_count += 1;
        }
        while self.enabled_attrib_count > target_count {
            self.enabled_attrib_count -= 1;
            gl.disable_vertex_attrib(self.enabled_attrib_count);
        }
    }

    #[inline]
    #[allow(clippy::too_many_arguments)]
    fn push_textured_quad_internal(
        &mut self,
        gl: &GlApi,
        rect: Rect,
        uv: UvRect,
        texture_id: GLuint,
        color: Color,
        corner_radius: f32,
        tex_mode: f32,
        opaque_texels: bool,
    ) {
        if !rect.is_non_empty() || color.a <= 0.0005 {
            return;
        }
        let desired = ActiveBatch::Textured(texture_id);
        if self.active_batch != desired || self.quad_count >= MAX_QUADS_PER_BATCH {
            self.flush(gl);
            self.active_batch = desired;
        }

        let quad_opaque =
            tex_mode < 0.5 && opaque_texels && color.a >= 0.999 && corner_radius <= 0.05;
        if self.quad_count == 0 {
            self.batch_opaque = quad_opaque;
        } else {
            self.batch_opaque &= quad_opaque;
        }

        let half_w = rect.width * 0.5;
        let half_h = rect.height * 0.5;
        let x0 = rect.x;
        let y0 = rect.y;
        let x1 = rect.right();
        let y1 = rect.bottom();
        let col = color.to_array();

        let verts = [
            (x0, y0, uv.u0, uv.v0, -half_w, -half_h),
            (x1, y0, uv.u1, uv.v0, half_w, -half_h),
            (x1, y1, uv.u1, uv.v1, half_w, half_h),
            (x0, y1, uv.u0, uv.v1, -half_w, half_h),
        ];

        for (sx, sy, u, v, lx, ly) in verts {
            self.tex_vertices.extend_from_slice(&[
                sx,
                sy,
                u,
                v,
                col[0],
                col[1],
                col[2],
                col[3],
                lx,
                ly,
                half_w,
                half_h,
                corner_radius,
                tex_mode,
            ]);
        }

        self.quad_count += 1;
        self.stats.textured_quads += 1;
    }

    fn apply_current_clip_state(&self, gl: &GlApi) {
        match self.clip_stack.last().copied() {
            Some(clip) => {
                let [sx, sy, sw, sh] = self.logical_to_gl_scissor(clip);
                gl.enable(GL_SCISSOR_TEST);
                gl.scissor(sx, sy, sw, sh);
            }
            None => gl.disable(GL_SCISSOR_TEST),
        }
    }

    fn logical_to_gl_scissor(&self, rect: Rect) -> [i32; 4] {
        let scale_x = self.frame_config.physical_width as f32 / self.frame_config.logical_width;
        let scale_y = self.frame_config.physical_height as f32 / self.frame_config.logical_height;

        let x0 = (rect.x * scale_x).floor() as i32;
        let x1 = (rect.right() * scale_x).ceil() as i32;
        let top_px = (rect.y * scale_y).floor() as i32;
        let bottom_px = (rect.bottom() * scale_y).ceil() as i32;

        let w = (x1 - x0).max(0);
        let h = (bottom_px - top_px).max(0);
        let gl_y = (self.frame_config.physical_height as i32) - bottom_px;
        [x0, gl_y, w, h]
    }
}

#[inline]
fn is_fullscreen_video_rect(vr: VideoRect, phys_w: u32, phys_h: u32) -> bool {
    vr.x <= 0 && vr.y <= 0 && vr.width >= phys_w && vr.height >= phys_h
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::gl_api::GlFlavor;

    #[test]
    fn coalesces_consecutive_sdf_and_same_texture_quads_into_minimal_draw_calls() {
        let (gl, _state) = GlApi::headless_mock(GlFlavor::Gles2);
        let mut batch = BatchRenderer::new(&gl).unwrap();

        batch.begin_frame(&gl, FrameConfig::default());
        for i in 0..25 {
            batch.draw_solid_rect(
                &gl,
                Rect::new(i as f32 * 40.0, 20.0, 32.0, 32.0),
                palette::BG_CARD_SURFACE,
                4.0,
            );
        }
        for i in 0..40 {
            batch.draw_glyph_quad(
                &gl,
                Rect::new(i as f32 * 12.0, 80.0, 10.0, 18.0),
                UvRect::FULL,
                99,
                palette::TEXT_PRIMARY,
            );
        }
        let stats = batch.end_frame(&gl);

        assert_eq!(stats.sdf_quads, 25);
        assert_eq!(stats.textured_quads, 40);
        assert_eq!(stats.draw_calls, 2);
        batch.destroy(&gl);
    }

    #[test]
    fn hardware_overlay_punch_through_clears_transparent_alpha_in_fullscreen_and_subrect() {
        let (gl, state) = GlApi::headless_mock(GlFlavor::Gles2);
        let mut batch = BatchRenderer::new(&gl).unwrap();

        batch.begin_frame(
            &gl,
            FrameConfig {
                render_mode: RenderMode::HardwareOverlayPunchThrough,
                video_active: true,
                video_rect: None,
                ..FrameConfig::default()
            },
        );
        batch.draw_osd_top_scrim(&gl, 135.0, 1.0);
        batch.end_frame(&gl);

        {
            let st = state.lock().unwrap();
            assert_eq!(st.clears.len(), 1);
            assert_eq!(st.clears[0].color, [0.0, 0.0, 0.0, 0.0]);
            assert_eq!(st.clears[0].scissor, None);
        }

        state.lock().unwrap().clears.clear();
        batch.begin_frame(
            &gl,
            FrameConfig {
                render_mode: RenderMode::HardwareOverlayPunchThrough,
                video_active: true,
                video_rect: Some(VideoRect {
                    x: 120,
                    y: 100,
                    width: 640,
                    height: 360,
                }),
                ..FrameConfig::default()
            },
        );
        batch.end_frame(&gl);

        {
            let st = state.lock().unwrap();
            assert_eq!(st.clears.len(), 2);
            assert_eq!(st.clears[0].color, [0.0, 0.0, 0.0, 1.0]);
            assert_eq!(st.clears[0].scissor, None);
            // glScissor uses bottom-left origin: 1080 - (100 + 360) = 620.
            assert_eq!(st.clears[1].color, [0.0, 0.0, 0.0, 0.0]);
            assert_eq!(st.clears[1].scissor, Some([120, 620, 640, 360]));
        }

        batch.destroy(&gl);
    }

    #[test]
    fn desktop_core_unbinds_state_on_end_frame_and_unbinds_vao_before_deleting_ibo() {
        let (gl, state) = GlApi::headless_mock(GlFlavor::DesktopGlCore);
        let mut batch = BatchRenderer::new(&gl).unwrap();

        batch.begin_frame(&gl, FrameConfig::default());
        let mut bordered_glow = SdfRectSpec::solid(
            Rect::new(100.0, 100.0, 180.0, 48.0),
            palette::BG_CARD_SURFACE,
            4.0,
        );
        bordered_glow.border_width = 2.0;
        bordered_glow.border_color = palette::TEXT_PRIMARY;
        bordered_glow.glow_radius = 12.0;
        batch.draw_sdf_rect_with_glow(&gl, &bordered_glow, palette::ACCENT_PRIMARY);
        let stats = batch.end_frame(&gl);
        assert_eq!(stats.sdf_quads, 1);
        assert_eq!(stats.draw_calls, 1);

        {
            let st = state.lock().unwrap();
            assert_eq!(st.bound_vao, 0);
            assert_eq!(st.bound_array_buffer, 0);
            assert_eq!(st.bound_element_array_buffer, 0);
            assert_eq!(st.active_program, 0);
            assert_eq!(st.live_vaos.len(), 1);
        }

        batch.begin_frame(&gl, FrameConfig::default());
        assert_ne!(state.lock().unwrap().bound_vao, 0);
        batch.destroy(&gl);

        let st = state.lock().unwrap();
        assert!(!st.deleted_buffer_while_vao_bound);
        assert!(st.live_vaos.is_empty());
        assert!(st.live_buffers.is_empty());
        assert!(st.live_textures.is_empty());
    }

    #[test]
    fn disables_gl_blend_for_opaque_unrounded_batches_and_reenables_for_translucent() {
        let (gl, state) = GlApi::headless_mock(GlFlavor::Gles2);
        let mut batch = BatchRenderer::new(&gl).unwrap();

        batch.begin_frame(&gl, FrameConfig::default());
        assert!(state.lock().unwrap().blend_enabled);

        // Opaque Rgb565 backdrop with corner_radius = 0.0 -> GL_BLEND disabled.
        batch.draw_textured_quad_with_format(
            &gl,
            Rect::new(0.0, 0.0, 1920.0, 1080.0),
            UvRect::FULL,
            42,
            Color::new(0.15, 0.15, 0.15, 1.0),
            0.0,
            true,
        );
        batch.flush(&gl);
        assert!(!state.lock().unwrap().blend_enabled);

        // Rounded Rgb565 poster -> GL_BLEND re-enabled for corner AA.
        batch.draw_textured_quad_with_format(
            &gl,
            Rect::new(96.0, 200.0, 300.0, 450.0),
            UvRect::FULL,
            43,
            Color::new(1.0, 1.0, 1.0, 1.0),
            4.0,
            true,
        );
        batch.flush(&gl);
        assert!(state.lock().unwrap().blend_enabled);

        // Opaque sharp SDF quad -> GL_BLEND disabled, then restored on end_frame.
        batch.draw_solid_rect(
            &gl,
            Rect::new(0.0, 0.0, 400.0, 60.0),
            palette::BG_CARD_SURFACE,
            0.0,
        );
        let stats = batch.end_frame(&gl);
        assert_eq!(stats.draw_calls, 3);
        {
            let st = state.lock().unwrap();
            assert_eq!(st.opaque_draw_calls, 2);
            assert!(st.blend_enabled);
        }

        batch.destroy(&gl);
    }
}
