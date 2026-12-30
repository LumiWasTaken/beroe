pub mod batch;
pub mod gl_api;
pub mod shaders;
pub mod text;
pub mod textures;

pub mod brand_mark {
    use std::sync::OnceLock;

    pub const BRAND_MARK_SIZE: u32 = 64;
    pub const BRAND_MARK_CACHE_KEY: &str = "__beroe_brand_mark_64";

    static BRAND_MARK_RGBA64: OnceLock<[u8; 64 * 64 * 4]> = OnceLock::new();

    pub fn brand_mark_rgba64() -> &'static [u8; 64 * 64 * 4] {
        BRAND_MARK_RGBA64.get_or_init(rasterize_brand_mark_rgba64)
    }

    fn rasterize_brand_mark_rgba64() -> [u8; 64 * 64 * 4] {
        let mut out = [0u8; 64 * 64 * 4];
        let inv_size = 1.0 / f64::from(BRAND_MARK_SIZE);
        let px_uv = 2.0 * inv_size;

        for py in 0..BRAND_MARK_SIZE {
            for px in 0..BRAND_MARK_SIZE {
                let cu = (f64::from(px) + 0.5) * inv_size * 2.0 - 1.0;
                let cv = (f64::from(py) + 0.5) * inv_size * 2.0 - 1.0;
                let d_center = sd_beroe_mark(cu, cv);
                let cov = if d_center >= 1.35 * px_uv {
                    0.0
                } else if d_center <= -1.35 * px_uv {
                    1.0
                } else {
                    let mut inside = 0u32;
                    for sy in 0..8 {
                        let oy = (-7.0 + 2.0 * f64::from(sy)) / 16.0;
                        let v = (f64::from(py) + 0.5 + oy) * inv_size * 2.0 - 1.0;
                        for sx in 0..8 {
                            let ox = (-7.0 + 2.0 * f64::from(sx)) / 16.0;
                            let u = (f64::from(px) + 0.5 + ox) * inv_size * 2.0 - 1.0;
                            if sd_beroe_mark(u, v) <= 0.0 {
                                inside += 1;
                            }
                        }
                    }
                    f64::from(inside) / 64.0
                };

                // Extrude straight RGB across A == 0 texels to prevent GL_LINEAR dark fringes.
                let [r, g, b] = beroe_gradient_rgb(cu, cv);
                let idx = ((py * BRAND_MARK_SIZE + px) * 4) as usize;
                out[idx] = r;
                out[idx + 1] = g;
                out[idx + 2] = b;
                out[idx + 3] = (cov * 255.0).round().clamp(0.0, 255.0) as u8;
            }
        }
        out
    }

    fn sd_beroe_mark(u: f64, v: f64) -> f64 {
        let (dist, t) =
            sd_quad_bezier_dist_t(u.abs(), v, (0.0, -0.56), (0.62, -0.56), (0.44, 0.48));
        let wall_r = 0.105 - 0.039 * t * t;
        let d_bell = dist - wall_r;
        let d_play = sd_triangle((u, v), (-0.135, -0.145), (-0.135, 0.225), (0.195, 0.040)) - 0.048;
        d_bell.min(d_play)
    }

    fn sd_quad_bezier_dist_t(
        qx: f64,
        qy: f64,
        p0: (f64, f64),
        p1: (f64, f64),
        p2: (f64, f64),
    ) -> (f64, f64) {
        let ax = p1.0 - p0.0;
        let ay = p1.1 - p0.1;
        let bx = p0.0 - 2.0 * p1.0 + p2.0;
        let by = p0.1 - 2.0 * p1.1 + p2.1;
        let dx = p0.0 - qx;
        let dy = p0.1 - qy;

        let bb = bx * bx + by * by;
        let mut best_t = 0.0f64;
        let mut best_d2 = dx * dx + dy * dy;

        let mut check = |cand: f64| {
            let t = cand.clamp(0.0, 1.0);
            let rx = dx + (2.0 * ax + bx * t) * t;
            let ry = dy + (2.0 * ay + by * t) * t;
            let d2 = rx * rx + ry * ry;
            if d2 < best_d2 {
                best_d2 = d2;
                best_t = t;
            }
        };
        check(1.0);

        if bb > 1e-12 {
            let kk = 1.0 / bb;
            let kx = kk * (ax * bx + ay * by);
            let ky = kk * (2.0 * (ax * ax + ay * ay) + dx * bx + dy * by) / 3.0;
            let kz = kk * (dx * ax + dy * ay);
            let p = ky - kx * kx;
            let p3 = p * p * p;
            let q = kx * (2.0 * kx * kx - 3.0 * ky) + kz;
            let h = q * q + 4.0 * p3;

            if h >= 0.0 {
                let sh = h.sqrt();
                let u = 0.5 * (-q + sh);
                let v = 0.5 * (-q - sh);
                let uv = u.signum() * u.abs().cbrt() + v.signum() * v.abs().cbrt();
                check(uv - kx);
            } else {
                let z = (-p).max(0.0).sqrt();
                let cos_arg = (q / (p * z * 2.0)).clamp(-1.0, 1.0);
                let m = cos_arg.acos() / 3.0;
                let n = m.sin() * 1.732_050_807_568_877_2;
                let c = m.cos();
                check((c + c) * z - kx);
                check((-n - c) * z - kx);
                check((n - c) * z - kx);
            }
        }

        for _ in 0..2 {
            let rx = dx + (2.0 * ax + bx * best_t) * best_t;
            let ry = dy + (2.0 * ay + by * best_t) * best_t;
            let d1x = 2.0 * (ax + bx * best_t);
            let d1y = 2.0 * (ay + by * best_t);
            let f = rx * d1x + ry * d1y;
            let df = d1x * d1x + d1y * d1y + 2.0 * (rx * bx + ry * by);
            if df.abs() > 1e-12 {
                best_t = (best_t - f / df).clamp(0.0, 1.0);
            }
        }
        let rx = dx + (2.0 * ax + bx * best_t) * best_t;
        let ry = dy + (2.0 * ay + by * best_t) * best_t;
        ((rx * rx + ry * ry).sqrt(), best_t)
    }

    fn sd_triangle(p: (f64, f64), p0: (f64, f64), p1: (f64, f64), p2: (f64, f64)) -> f64 {
        let e0 = (p1.0 - p0.0, p1.1 - p0.1);
        let e1 = (p2.0 - p1.0, p2.1 - p1.1);
        let e2 = (p0.0 - p2.0, p0.1 - p2.1);
        let v0 = (p.0 - p0.0, p.1 - p0.1);
        let v1 = (p.0 - p1.0, p.1 - p1.1);
        let v2 = (p.0 - p2.0, p.1 - p2.1);

        let edge_step = |v: (f64, f64), e: (f64, f64), s: f64| -> (f64, f64) {
            let h = ((v.0 * e.0 + v.1 * e.1) / (e.0 * e.0 + e.1 * e.1)).clamp(0.0, 1.0);
            let dx = v.0 - e.0 * h;
            let dy = v.1 - e.1 * h;
            (dx * dx + dy * dy, s * (v.0 * e.1 - v.1 * e.0))
        };
        let s = (e0.0 * e2.1 - e0.1 * e2.0).signum();
        let (d0, c0) = edge_step(v0, e0, s);
        let (d1, c1) = edge_step(v1, e1, s);
        let (d2, c2) = edge_step(v2, e2, s);
        let min_d2 = d0.min(d1).min(d2);
        let min_c = c0.min(c1).min(c2);
        -min_d2.sqrt() * min_c.signum()
    }

    fn beroe_gradient_rgb(u: f64, v: f64) -> [u8; 3] {
        let t = ((u * 0.64 + v * 0.78) * 0.5 + 0.5).clamp(0.0, 1.0);
        let (mut r, mut g, mut b) = if t < 0.52 {
            let k = t / 0.52;
            (
                170.0 + (34.0 - 170.0) * k,
                92.0 + (158.0 - 92.0) * k,
                195.0 + (217.0 - 195.0) * k,
            )
        } else {
            let k = (t - 0.52) / 0.48;
            (
                34.0 * (1.0 - k),
                158.0 + (164.0 - 158.0) * k,
                217.0 + (220.0 - 217.0) * k,
            )
        };
        let crest = (-((v + 0.52) * 5.0).powi(2) - (u * 2.2).powi(2)).exp() * 0.14;
        r += (68.0 - r) * crest;
        g += (186.0 - g) * crest;
        b += (225.0 - b) * crest;
        [
            r.round().clamp(0.0, 255.0) as u8,
            g.round().clamp(0.0, 255.0) as u8,
            b.round().clamp(0.0, 255.0) as u8,
        ]
    }
}

pub use batch::{
    BatchRenderer, CardDrawParams, FrameConfig, FrameStats, SdfRectSpec, UvRect,
    MAX_QUADS_PER_BATCH,
};
pub use brand_mark::{brand_mark_rgba64, BRAND_MARK_CACHE_KEY, BRAND_MARK_SIZE};
pub use gl_api::{GlApi, GlError, GlFlavor, HeadlessGlState, RecordedClear};
pub use shaders::{
    adapt_glsl_source, GlslTarget, SdfRectProgram, ShaderStage, ShaderSuite, TexturedQuadProgram,
};
pub use text::{
    FontSource, FontWeight, LaidOutLine, MultilineLayout, TextAlign, TextMetrics, TextRenderer,
    GLYPH_ATLAS_SIZE,
};
pub use textures::{
    TextureCache, TextureHandle, MAX_TEXTURE_UPLOADS_PER_FRAME, PLAYBACK_TEXTURE_FLOOR_BYTES,
    TV_TEXTURE_VRAM_BUDGET_BYTES,
};

#[derive(Debug)]
pub struct UiRenderer {
    pub gl: GlApi,
    pub batch: BatchRenderer,
    pub text: TextRenderer,
    pub textures: TextureCache,
}

impl UiRenderer {
    pub fn new(gl: GlApi, texture_vram_budget_bytes: usize) -> Result<Self, GlError> {
        let mut batch = BatchRenderer::new(&gl)?;
        let text = match TextRenderer::new(&gl) {
            Ok(t) => t,
            Err(err) => {
                batch.destroy(&gl);
                return Err(err);
            }
        };
        let textures = TextureCache::new(texture_vram_budget_bytes);
        Ok(Self {
            gl,
            batch,
            text,
            textures,
        })
    }

    pub fn load_with<F>(loader: F) -> Result<Self, GlError>
    where
        F: FnMut(&str) -> *const std::ffi::c_void,
    {
        let gl = GlApi::load_with(loader)?;
        Self::new(gl, TV_TEXTURE_VRAM_BUDGET_BYTES)
    }

    pub fn begin_frame(&mut self, config: FrameConfig, dt_secs: f32) -> usize {
        let uploaded = self.textures.process_frame(&self.gl, dt_secs);
        self.batch.begin_frame(&self.gl, config);
        uploaded
    }

    pub fn begin_frame_with_budget(
        &mut self,
        config: FrameConfig,
        dt_secs: f32,
        upload_budget: usize,
    ) -> usize {
        let uploaded = self
            .textures
            .process_frame_with_budget(&self.gl, dt_secs, upload_budget);
        self.batch.begin_frame(&self.gl, config);
        uploaded
    }

    pub fn end_frame(&mut self) -> FrameStats {
        self.batch.end_frame(&self.gl)
    }

    pub fn destroy(&mut self) {
        self.textures.clear(&self.gl);
        self.text.destroy(&self.gl);
        self.batch.destroy(&self.gl);
    }
}
