pub mod batch;
pub mod gl_api;
pub mod shaders;
pub mod text;
pub mod textures;

pub use batch::{
    BatchRenderer, CardDrawParams, FrameConfig, FrameStats, SdfRectSpec, UvRect,
    MAX_QUADS_PER_BATCH,
};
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

    pub fn end_frame(&mut self) -> FrameStats {
        self.batch.end_frame(&self.gl)
    }

    pub fn destroy(&mut self) {
        self.textures.clear(&self.gl);
        self.text.destroy(&self.gl);
        self.batch.destroy(&self.gl);
    }
}
