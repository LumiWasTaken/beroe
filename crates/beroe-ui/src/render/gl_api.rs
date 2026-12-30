//! OpenGL ES 2.0 / OpenGL 2.1+ loader (`libGLESv2.so.2`, EGL, desktop GL) and headless test mock.

use std::ffi::{c_char, c_void, CStr, CString};
use std::fmt;
use std::sync::{Arc, Mutex};

pub type GLenum = u32;
pub type GLboolean = u8;
pub type GLbitfield = u32;
pub type GLint = i32;
pub type GLuint = u32;
pub type GLsizei = i32;
pub type GLsizeiptr = isize;
pub type GLintptr = isize;
pub type GLfloat = f32;

pub const GL_FALSE: GLboolean = 0;
pub const GL_TRUE: GLboolean = 1;
pub const GL_NO_ERROR: GLenum = 0;
pub const GL_OUT_OF_MEMORY: GLenum = 0x0505;

pub const GL_COLOR_BUFFER_BIT: GLbitfield = 0x0000_4000;
pub const GL_TRIANGLES: GLenum = 0x0004;

pub const GL_DEPTH_TEST: GLenum = 0x0B71;
pub const GL_STENCIL_TEST: GLenum = 0x0B90;
pub const GL_CULL_FACE: GLenum = 0x0B44;
pub const GL_BLEND: GLenum = 0x0BE2;
pub const GL_SCISSOR_TEST: GLenum = 0x0C11;

pub const GL_ZERO: GLenum = 0;
pub const GL_ONE: GLenum = 1;
pub const GL_SRC_ALPHA: GLenum = 0x0302;
pub const GL_ONE_MINUS_SRC_ALPHA: GLenum = 0x0303;
pub const GL_FUNC_ADD: GLenum = 0x8006;

pub const GL_UNPACK_ALIGNMENT: GLenum = 0x0CF5;
pub const GL_MAX_TEXTURE_SIZE: GLenum = 0x0D33;

pub const GL_UNSIGNED_BYTE: GLenum = 0x1401;
// Unextended GLES 2.0 DrawElements accepts only u8 and u16 indices.
pub const GL_UNSIGNED_SHORT: GLenum = 0x1403;
pub const GL_FLOAT: GLenum = 0x1406;
pub const GL_UNSIGNED_SHORT_5_6_5: GLenum = 0x8363;

// Desktop GL 3.2+ Core Profile removed GL_ALPHA; use GL_R8 / GL_RED there.
pub const GL_RED: GLenum = 0x1903;
pub const GL_ALPHA: GLenum = 0x1906;
pub const GL_RGB: GLenum = 0x1907;
pub const GL_RGBA: GLenum = 0x1908;
pub const GL_R8: GLenum = 0x8229;

pub const GL_VENDOR: GLenum = 0x1F00;
pub const GL_RENDERER: GLenum = 0x1F01;
pub const GL_VERSION: GLenum = 0x1F02;
pub const GL_EXTENSIONS: GLenum = 0x1F03;
pub const GL_SHADING_LANGUAGE_VERSION: GLenum = 0x8B8C;
pub const GL_CONTEXT_PROFILE_MASK: GLenum = 0x9126;
pub const GL_CONTEXT_CORE_PROFILE_BIT: GLint = 0x0000_0001;

pub const GL_TEXTURE_2D: GLenum = 0x0DE1;
pub const GL_TEXTURE0: GLenum = 0x84C0;
pub const GL_TEXTURE_MAG_FILTER: GLenum = 0x2800;
pub const GL_TEXTURE_MIN_FILTER: GLenum = 0x2801;
pub const GL_TEXTURE_WRAP_S: GLenum = 0x2802;
pub const GL_TEXTURE_WRAP_T: GLenum = 0x2803;
pub const GL_NEAREST: GLenum = 0x2600;
pub const GL_LINEAR: GLenum = 0x2601;
// GLES 2.0 requires GL_CLAMP_TO_EDGE on NPOT textures.
pub const GL_CLAMP_TO_EDGE: GLenum = 0x812F;

pub const GL_ARRAY_BUFFER: GLenum = 0x8892;
pub const GL_ELEMENT_ARRAY_BUFFER: GLenum = 0x8893;
pub const GL_STREAM_DRAW: GLenum = 0x88E0;
pub const GL_STATIC_DRAW: GLenum = 0x88E4;
pub const GL_DYNAMIC_DRAW: GLenum = 0x88E8;

pub const GL_FRAMEBUFFER: GLenum = 0x8D40;

pub const GL_FRAGMENT_SHADER: GLenum = 0x8B30;
pub const GL_VERTEX_SHADER: GLenum = 0x8B31;
pub const GL_COMPILE_STATUS: GLenum = 0x8B81;
pub const GL_LINK_STATUS: GLenum = 0x8B82;
pub const GL_INFO_LOG_LENGTH: GLenum = 0x8B84;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GlFlavor {
    Gles2,
    DesktopGl21,
    DesktopGlCore,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GlError {
    MissingEntryPoint(&'static str),
    ShaderCompile { stage: &'static str, log: String },
    ProgramLink(String),
    InvalidTextureUpload(String),
    OutOfMemory,
}

impl fmt::Display for GlError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingEntryPoint(sym) => write!(f, "missing gl symbol: {sym}"),
            Self::ShaderCompile { stage, log } => write!(f, "{stage} shader compile failed: {log}"),
            Self::ProgramLink(log) => write!(f, "program link failed: {log}"),
            Self::InvalidTextureUpload(msg) => write!(f, "invalid texture upload: {msg}"),
            Self::OutOfMemory => write!(f, "gl out of memory"),
        }
    }
}

impl std::error::Error for GlError {}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RecordedClear {
    pub color: [f32; 4],
    pub scissor: Option<[i32; 4]>,
}

#[derive(Clone, Debug, Default)]
pub struct HeadlessGlState {
    pub next_id: u32,
    pub clear_color: [f32; 4],
    pub color_mask: [bool; 4],
    pub blend_enabled: bool,
    pub scissor_enabled: bool,
    pub scissor_box: [i32; 4],
    pub viewport: [i32; 4],
    pub clears: Vec<RecordedClear>,
    pub live_textures: Vec<u32>,
    pub live_buffers: Vec<u32>,
    pub live_vaos: Vec<u32>,
    pub bound_vao: u32,
    pub bound_array_buffer: u32,
    pub bound_element_array_buffer: u32,
    pub active_program: u32,
    pub deleted_buffer_while_vao_bound: bool,
    pub simulate_oom: bool,
    pub tex_image_uploads: usize,
    pub tex_sub_image_uploads: usize,
    pub draw_elements_calls: usize,
    pub opaque_draw_calls: usize,
    pub indices_drawn: usize,
    pub compiled_shaders: Vec<String>,
    pub max_texture_size: i32,
}

#[allow(non_snake_case)]
struct NativeGlFns {
    GetError: unsafe extern "system" fn() -> GLenum,
    GetString: unsafe extern "system" fn(name: GLenum) -> *const u8,
    GetIntegerv: unsafe extern "system" fn(pname: GLenum, data: *mut GLint),
    Viewport: unsafe extern "system" fn(x: GLint, y: GLint, width: GLsizei, height: GLsizei),
    Scissor: unsafe extern "system" fn(x: GLint, y: GLint, width: GLsizei, height: GLsizei),
    Enable: unsafe extern "system" fn(cap: GLenum),
    Disable: unsafe extern "system" fn(cap: GLenum),
    BlendFuncSeparate: unsafe extern "system" fn(
        src_rgb: GLenum,
        dst_rgb: GLenum,
        src_alpha: GLenum,
        dst_alpha: GLenum,
    ),
    BlendEquation: unsafe extern "system" fn(mode: GLenum),
    ClearColor:
        unsafe extern "system" fn(red: GLfloat, green: GLfloat, blue: GLfloat, alpha: GLfloat),
    Clear: unsafe extern "system" fn(mask: GLbitfield),
    ColorMask: unsafe extern "system" fn(
        red: GLboolean,
        green: GLboolean,
        blue: GLboolean,
        alpha: GLboolean,
    ),
    PixelStorei: unsafe extern "system" fn(pname: GLenum, param: GLint),
    ActiveTexture: unsafe extern "system" fn(texture: GLenum),
    GenTextures: unsafe extern "system" fn(n: GLsizei, textures: *mut GLuint),
    DeleteTextures: unsafe extern "system" fn(n: GLsizei, textures: *const GLuint),
    BindTexture: unsafe extern "system" fn(target: GLenum, texture: GLuint),
    TexParameteri: unsafe extern "system" fn(target: GLenum, pname: GLenum, param: GLint),
    TexImage2D: unsafe extern "system" fn(
        target: GLenum,
        level: GLint,
        internalformat: GLint,
        width: GLsizei,
        height: GLsizei,
        border: GLint,
        format: GLenum,
        ty: GLenum,
        pixels: *const c_void,
    ),
    TexSubImage2D: unsafe extern "system" fn(
        target: GLenum,
        level: GLint,
        xoffset: GLint,
        yoffset: GLint,
        width: GLsizei,
        height: GLsizei,
        format: GLenum,
        ty: GLenum,
        pixels: *const c_void,
    ),
    GenBuffers: unsafe extern "system" fn(n: GLsizei, buffers: *mut GLuint),
    DeleteBuffers: unsafe extern "system" fn(n: GLsizei, buffers: *const GLuint),
    BindBuffer: unsafe extern "system" fn(target: GLenum, buffer: GLuint),
    BufferData: unsafe extern "system" fn(
        target: GLenum,
        size: GLsizeiptr,
        data: *const c_void,
        usage: GLenum,
    ),
    BufferSubData: unsafe extern "system" fn(
        target: GLenum,
        offset: GLintptr,
        size: GLsizeiptr,
        data: *const c_void,
    ),
    BindFramebuffer: Option<unsafe extern "system" fn(target: GLenum, framebuffer: GLuint)>,
    CreateShader: unsafe extern "system" fn(ty: GLenum) -> GLuint,
    DeleteShader: unsafe extern "system" fn(shader: GLuint),
    ShaderSource: unsafe extern "system" fn(
        shader: GLuint,
        count: GLsizei,
        string: *const *const c_char,
        length: *const GLint,
    ),
    CompileShader: unsafe extern "system" fn(shader: GLuint),
    GetShaderiv: unsafe extern "system" fn(shader: GLuint, pname: GLenum, params: *mut GLint),
    GetShaderInfoLog: unsafe extern "system" fn(
        shader: GLuint,
        buf_size: GLsizei,
        length: *mut GLsizei,
        info_log: *mut c_char,
    ),
    CreateProgram: unsafe extern "system" fn() -> GLuint,
    DeleteProgram: unsafe extern "system" fn(program: GLuint),
    AttachShader: unsafe extern "system" fn(program: GLuint, shader: GLuint),
    BindAttribLocation:
        unsafe extern "system" fn(program: GLuint, index: GLuint, name: *const c_char),
    LinkProgram: unsafe extern "system" fn(program: GLuint),
    GetProgramiv: unsafe extern "system" fn(program: GLuint, pname: GLenum, params: *mut GLint),
    GetProgramInfoLog: unsafe extern "system" fn(
        program: GLuint,
        buf_size: GLsizei,
        length: *mut GLsizei,
        info_log: *mut c_char,
    ),
    UseProgram: unsafe extern "system" fn(program: GLuint),
    GetUniformLocation: unsafe extern "system" fn(program: GLuint, name: *const c_char) -> GLint,
    Uniform1i: unsafe extern "system" fn(location: GLint, v0: GLint),
    Uniform1f: unsafe extern "system" fn(location: GLint, v0: f32),
    Uniform2f: unsafe extern "system" fn(location: GLint, v0: f32, v1: f32),
    Uniform4f: unsafe extern "system" fn(location: GLint, v0: f32, v1: f32, v2: f32, v3: f32),
    EnableVertexAttribArray: unsafe extern "system" fn(index: GLuint),
    DisableVertexAttribArray: unsafe extern "system" fn(index: GLuint),
    VertexAttribPointer: unsafe extern "system" fn(
        index: GLuint,
        size: GLint,
        ty: GLenum,
        normalized: GLboolean,
        stride: GLsizei,
        pointer: *const c_void,
    ),
    DrawElements:
        unsafe extern "system" fn(mode: GLenum, count: GLsizei, ty: GLenum, indices: *const c_void),
    GenVertexArrays: Option<unsafe extern "system" fn(n: GLsizei, arrays: *mut GLuint)>,
    DeleteVertexArrays: Option<unsafe extern "system" fn(n: GLsizei, arrays: *const GLuint)>,
    BindVertexArray: Option<unsafe extern "system" fn(array: GLuint)>,
}

enum Backend {
    Native(Box<NativeGlFns>),
    Headless(Arc<Mutex<HeadlessGlState>>),
}

pub struct GlApi {
    backend: Backend,
    flavor: GlFlavor,
    version_string: String,
    glsl_version_string: String,
    renderer_string: String,
    max_texture_size: i32,
}

impl fmt::Debug for GlApi {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GlApi")
            .field("flavor", &self.flavor)
            .field("version", &self.version_string)
            .field("glsl_version", &self.glsl_version_string)
            .field("renderer", &self.renderer_string)
            .field("max_texture_size", &self.max_texture_size)
            .finish()
    }
}

// wglGetProcAddress can return 1, 2, 3, or -1 on failure in addition to NULL.
#[inline]
fn is_valid_proc_ptr(ptr: *const c_void) -> bool {
    let addr = ptr as usize;
    !matches!(addr, 0..=3 | usize::MAX)
}

impl GlApi {
    #[allow(clippy::missing_transmute_annotations)]
    pub fn load_with<F>(mut loader: F) -> Result<Self, GlError>
    where
        F: FnMut(&str) -> *const c_void,
    {
        macro_rules! req {
            ($sym:literal) => {{
                let raw = loader($sym);
                if !is_valid_proc_ptr(raw) {
                    return Err(GlError::MissingEntryPoint($sym));
                }
                unsafe { std::mem::transmute(raw) }
            }};
        }

        macro_rules! opt {
            ($primary:literal, $fallback:literal) => {{
                let raw = loader($primary);
                let chosen = if is_valid_proc_ptr(raw) {
                    Some(raw)
                } else {
                    let alt = loader($fallback);
                    is_valid_proc_ptr(alt).then_some(alt)
                };
                chosen.map(|p| unsafe { std::mem::transmute(p) })
            }};
        }

        let mut fns = Box::new(NativeGlFns {
            GetError: req!("glGetError"),
            GetString: req!("glGetString"),
            GetIntegerv: req!("glGetIntegerv"),
            Viewport: req!("glViewport"),
            Scissor: req!("glScissor"),
            Enable: req!("glEnable"),
            Disable: req!("glDisable"),
            BlendFuncSeparate: req!("glBlendFuncSeparate"),
            BlendEquation: req!("glBlendEquation"),
            ClearColor: req!("glClearColor"),
            Clear: req!("glClear"),
            ColorMask: req!("glColorMask"),
            PixelStorei: req!("glPixelStorei"),
            ActiveTexture: req!("glActiveTexture"),
            GenTextures: req!("glGenTextures"),
            DeleteTextures: req!("glDeleteTextures"),
            BindTexture: req!("glBindTexture"),
            TexParameteri: req!("glTexParameteri"),
            TexImage2D: req!("glTexImage2D"),
            TexSubImage2D: req!("glTexSubImage2D"),
            GenBuffers: req!("glGenBuffers"),
            DeleteBuffers: req!("glDeleteBuffers"),
            BindBuffer: req!("glBindBuffer"),
            BufferData: req!("glBufferData"),
            BufferSubData: req!("glBufferSubData"),
            BindFramebuffer: opt!("glBindFramebuffer", "glBindFramebufferEXT"),
            CreateShader: req!("glCreateShader"),
            DeleteShader: req!("glDeleteShader"),
            ShaderSource: req!("glShaderSource"),
            CompileShader: req!("glCompileShader"),
            GetShaderiv: req!("glGetShaderiv"),
            GetShaderInfoLog: req!("glGetShaderInfoLog"),
            CreateProgram: req!("glCreateProgram"),
            DeleteProgram: req!("glDeleteProgram"),
            AttachShader: req!("glAttachShader"),
            BindAttribLocation: req!("glBindAttribLocation"),
            LinkProgram: req!("glLinkProgram"),
            GetProgramiv: req!("glGetProgramiv"),
            GetProgramInfoLog: req!("glGetProgramInfoLog"),
            UseProgram: req!("glUseProgram"),
            GetUniformLocation: req!("glGetUniformLocation"),
            Uniform1i: req!("glUniform1i"),
            Uniform1f: req!("glUniform1f"),
            Uniform2f: req!("glUniform2f"),
            Uniform4f: req!("glUniform4f"),
            EnableVertexAttribArray: req!("glEnableVertexAttribArray"),
            DisableVertexAttribArray: req!("glDisableVertexAttribArray"),
            VertexAttribPointer: req!("glVertexAttribPointer"),
            DrawElements: req!("glDrawElements"),
            GenVertexArrays: None,
            DeleteVertexArrays: None,
            BindVertexArray: None,
        });

        let version_string = read_gl_string(&fns, GL_VERSION);
        let glsl_version_string = read_gl_string(&fns, GL_SHADING_LANGUAGE_VERSION);
        let renderer_string = read_gl_string(&fns, GL_RENDERER);

        let flavor = detect_flavor(&fns, &version_string);
        // Resolve VAOs only on Desktop Core Profile; eglGetProcAddress on webOS may return
        // non-null dispatch stubs for unsupported GL 3.0 symbols that crash when called.
        if flavor == GlFlavor::DesktopGlCore {
            let gen_raw = loader("glGenVertexArrays");
            let del_raw = loader("glDeleteVertexArrays");
            let bind_raw = loader("glBindVertexArray");
            if is_valid_proc_ptr(gen_raw)
                && is_valid_proc_ptr(del_raw)
                && is_valid_proc_ptr(bind_raw)
            {
                unsafe {
                    fns.GenVertexArrays = Some(std::mem::transmute(gen_raw));
                    fns.DeleteVertexArrays = Some(std::mem::transmute(del_raw));
                    fns.BindVertexArray = Some(std::mem::transmute(bind_raw));
                }
            }
        }

        let mut max_tex: GLint = 2048;
        unsafe {
            (fns.GetIntegerv)(GL_MAX_TEXTURE_SIZE, &mut max_tex);
            let _ = (fns.GetError)();
        }

        Ok(Self {
            backend: Backend::Native(fns),
            flavor,
            version_string,
            glsl_version_string,
            renderer_string,
            max_texture_size: max_tex.max(1024),
        })
    }

    pub fn headless_mock(flavor: GlFlavor) -> (Self, Arc<Mutex<HeadlessGlState>>) {
        let state = Arc::new(Mutex::new(HeadlessGlState {
            next_id: 1,
            color_mask: [true, true, true, true],
            max_texture_size: 4096,
            ..HeadlessGlState::default()
        }));
        let (ver, glsl) = match flavor {
            GlFlavor::Gles2 => ("OpenGL ES 2.0 Headless Mock", "OpenGL ES GLSL ES 1.00"),
            GlFlavor::DesktopGl21 => ("2.1 Mesa Headless Mock", "1.20"),
            GlFlavor::DesktopGlCore => ("3.3 (Core Profile) Headless Mock", "3.30"),
        };
        let api = Self {
            backend: Backend::Headless(Arc::clone(&state)),
            flavor,
            version_string: ver.to_string(),
            glsl_version_string: glsl.to_string(),
            renderer_string: "Beroe Headless Mock GPU".to_string(),
            max_texture_size: 4096,
        };
        (api, state)
    }

    #[inline]
    pub const fn flavor(&self) -> GlFlavor {
        self.flavor
    }

    #[inline]
    pub fn version_string(&self) -> &str {
        &self.version_string
    }

    #[inline]
    pub fn glsl_version_string(&self) -> &str {
        &self.glsl_version_string
    }

    #[inline]
    pub fn renderer_string(&self) -> &str {
        &self.renderer_string
    }

    #[inline]
    pub const fn max_texture_size(&self) -> u32 {
        self.max_texture_size as u32
    }

    #[inline]
    pub const fn glyph_atlas_uses_red_channel(&self) -> bool {
        matches!(self.flavor, GlFlavor::DesktopGlCore)
    }

    pub fn setup_2d_pipeline_state(&self) {
        self.disable(GL_DEPTH_TEST);
        self.disable(GL_CULL_FACE);
        self.disable(GL_STENCIL_TEST);
        self.disable(GL_SCISSOR_TEST);
        self.color_mask(true, true, true, true);
        self.enable(GL_BLEND);
        // Premultiplied alpha blend preserves backbuffer alpha over Wayland punch-through planes.
        self.blend_func_separate(
            GL_ONE,
            GL_ONE_MINUS_SRC_ALPHA,
            GL_ONE,
            GL_ONE_MINUS_SRC_ALPHA,
        );
        self.blend_equation(GL_FUNC_ADD);
    }

    pub fn color_mask(&self, r: bool, g: bool, b: bool, a: bool) {
        match &self.backend {
            Backend::Native(gl) => {
                let flag = |v: bool| if v { GL_TRUE } else { GL_FALSE };
                unsafe { (gl.ColorMask)(flag(r), flag(g), flag(b), flag(a)) };
            }
            Backend::Headless(state) => {
                state.lock().unwrap().color_mask = [r, g, b, a];
            }
        }
    }

    pub fn viewport(&self, x: i32, y: i32, width: i32, height: i32) {
        match &self.backend {
            Backend::Native(gl) => {
                unsafe { (gl.Viewport)(x, y, width.max(0), height.max(0)) };
            }
            Backend::Headless(state) => {
                state.lock().unwrap().viewport = [x, y, width.max(0), height.max(0)];
            }
        }
    }

    pub fn scissor(&self, x: i32, y: i32, width: i32, height: i32) {
        match &self.backend {
            Backend::Native(gl) => {
                unsafe { (gl.Scissor)(x, y, width.max(0), height.max(0)) };
            }
            Backend::Headless(state) => {
                state.lock().unwrap().scissor_box = [x, y, width.max(0), height.max(0)];
            }
        }
    }

    pub fn enable(&self, cap: GLenum) {
        match &self.backend {
            Backend::Native(gl) => unsafe { (gl.Enable)(cap) },
            Backend::Headless(state) => {
                let mut st = state.lock().unwrap();
                if cap == GL_SCISSOR_TEST {
                    st.scissor_enabled = true;
                } else if cap == GL_BLEND {
                    st.blend_enabled = true;
                }
            }
        }
    }

    pub fn disable(&self, cap: GLenum) {
        match &self.backend {
            Backend::Native(gl) => unsafe { (gl.Disable)(cap) },
            Backend::Headless(state) => {
                let mut st = state.lock().unwrap();
                if cap == GL_SCISSOR_TEST {
                    st.scissor_enabled = false;
                } else if cap == GL_BLEND {
                    st.blend_enabled = false;
                }
            }
        }
    }

    pub fn blend_func_separate(
        &self,
        src_rgb: GLenum,
        dst_rgb: GLenum,
        src_alpha: GLenum,
        dst_alpha: GLenum,
    ) {
        if let Backend::Native(gl) = &self.backend {
            unsafe { (gl.BlendFuncSeparate)(src_rgb, dst_rgb, src_alpha, dst_alpha) };
        }
    }

    pub fn blend_equation(&self, mode: GLenum) {
        if let Backend::Native(gl) = &self.backend {
            unsafe { (gl.BlendEquation)(mode) };
        }
    }

    pub fn clear_color(&self, r: f32, g: f32, b: f32, a: f32) {
        match &self.backend {
            Backend::Native(gl) => unsafe { (gl.ClearColor)(r, g, b, a) },
            Backend::Headless(state) => {
                state.lock().unwrap().clear_color = [r, g, b, a];
            }
        }
    }

    pub fn clear(&self, mask: GLbitfield) {
        match &self.backend {
            Backend::Native(gl) => unsafe { (gl.Clear)(mask) },
            Backend::Headless(state) => {
                if (mask & GL_COLOR_BUFFER_BIT) != 0 {
                    let mut st = state.lock().unwrap();
                    let clear = RecordedClear {
                        color: st.clear_color,
                        scissor: st.scissor_enabled.then_some(st.scissor_box),
                    };
                    st.clears.push(clear);
                }
            }
        }
    }

    pub fn bind_framebuffer(&self, fbo_id: GLuint) {
        if let Backend::Native(gl) = &self.backend {
            if let Some(bind_fbo) = gl.BindFramebuffer {
                unsafe { bind_fbo(GL_FRAMEBUFFER, fbo_id) };
            }
        }
    }

    pub fn pixel_store_unpack_alignment(&self, alignment: i32) {
        debug_assert!(matches!(alignment, 1 | 2 | 4 | 8));
        if let Backend::Native(gl) = &self.backend {
            unsafe { (gl.PixelStorei)(GL_UNPACK_ALIGNMENT, alignment) };
        }
    }

    pub fn active_texture_unit(&self, unit: u32) {
        if let Backend::Native(gl) = &self.backend {
            unsafe { (gl.ActiveTexture)(GL_TEXTURE0 + unit) };
        }
    }

    pub fn create_texture(&self) -> GLuint {
        match &self.backend {
            Backend::Native(gl) => {
                let mut tex: GLuint = 0;
                unsafe { (gl.GenTextures)(1, &mut tex) };
                tex
            }
            Backend::Headless(state) => {
                let mut st = state.lock().unwrap();
                let id = st.next_id;
                st.next_id += 1;
                st.live_textures.push(id);
                id
            }
        }
    }

    pub fn delete_texture(&self, texture: GLuint) {
        if texture == 0 {
            return;
        }
        match &self.backend {
            Backend::Native(gl) => unsafe { (gl.DeleteTextures)(1, &texture) },
            Backend::Headless(state) => {
                state
                    .lock()
                    .unwrap()
                    .live_textures
                    .retain(|&id| id != texture);
            }
        }
    }

    pub fn bind_texture_2d(&self, texture: GLuint) {
        if let Backend::Native(gl) = &self.backend {
            unsafe { (gl.BindTexture)(GL_TEXTURE_2D, texture) };
        }
    }

    pub fn set_texture_2d_linear_clamp(&self) {
        if let Backend::Native(gl) = &self.backend {
            unsafe {
                (gl.TexParameteri)(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_LINEAR as GLint);
                (gl.TexParameteri)(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, GL_LINEAR as GLint);
                (gl.TexParameteri)(GL_TEXTURE_2D, GL_TEXTURE_WRAP_S, GL_CLAMP_TO_EDGE as GLint);
                (gl.TexParameteri)(GL_TEXTURE_2D, GL_TEXTURE_WRAP_T, GL_CLAMP_TO_EDGE as GLint);
            }
        }
    }

    pub fn tex_image_2d(
        &self,
        internal_format: GLint,
        width: u32,
        height: u32,
        format: GLenum,
        data_type: GLenum,
        pixels: Option<&[u8]>,
    ) -> Result<(), GlError> {
        if width == 0 || height == 0 {
            return Err(GlError::InvalidTextureUpload(
                "zero texture dimensions".to_string(),
            ));
        }
        if width > self.max_texture_size() || height > self.max_texture_size() {
            return Err(GlError::InvalidTextureUpload(format!(
                "texture {width}x{height} exceeds max size {}",
                self.max_texture_size()
            )));
        }

        let bpp = bytes_per_pixel(format, data_type)?;
        let expected_len = (width as usize)
            .checked_mul(height as usize)
            .and_then(|px| px.checked_mul(bpp))
            .ok_or_else(|| GlError::InvalidTextureUpload("texture size overflow".to_string()))?;

        if let Some(buf) = pixels {
            if buf.len() < expected_len {
                return Err(GlError::InvalidTextureUpload(format!(
                    "short pixel buffer ({} < {expected_len})",
                    buf.len()
                )));
            }
        }

        match &self.backend {
            Backend::Native(gl) => {
                let row_bytes = (width as usize) * bpp;
                let align = if row_bytes % 4 == 0 {
                    4
                } else if row_bytes % 2 == 0 {
                    2
                } else {
                    1
                };
                self.pixel_store_unpack_alignment(align);
                let ptr = pixels.map_or(std::ptr::null(), |b| b.as_ptr() as *const c_void);
                // Drain stale GL errors beforehand so GL_OUT_OF_MEMORY from glTexImage2D is isolated.
                unsafe {
                    for _ in 0..8 {
                        if (gl.GetError)() == GL_NO_ERROR {
                            break;
                        }
                    }
                    (gl.TexImage2D)(
                        GL_TEXTURE_2D,
                        0,
                        internal_format,
                        width as GLsizei,
                        height as GLsizei,
                        0,
                        format,
                        data_type,
                        ptr,
                    );
                    let mut saw_oom = false;
                    let mut first_err = GL_NO_ERROR;
                    for _ in 0..8 {
                        let err = (gl.GetError)();
                        if err == GL_NO_ERROR {
                            break;
                        }
                        if err == GL_OUT_OF_MEMORY {
                            saw_oom = true;
                        } else if first_err == GL_NO_ERROR {
                            first_err = err;
                        }
                    }
                    if saw_oom {
                        return Err(GlError::OutOfMemory);
                    }
                    if first_err != GL_NO_ERROR {
                        return Err(GlError::InvalidTextureUpload(format!(
                            "glTexImage2D error 0x{first_err:04x}"
                        )));
                    }
                }
            }
            Backend::Headless(state) => {
                let mut st = state.lock().unwrap();
                if st.simulate_oom {
                    return Err(GlError::OutOfMemory);
                }
                st.tex_image_uploads += 1;
            }
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn tex_sub_image_2d(
        &self,
        x_offset: u32,
        y_offset: u32,
        width: u32,
        height: u32,
        format: GLenum,
        data_type: GLenum,
        pixels: &[u8],
    ) -> Result<(), GlError> {
        if width == 0 || height == 0 {
            return Ok(());
        }
        let bpp = bytes_per_pixel(format, data_type)?;
        let expected_len = (width as usize)
            .checked_mul(height as usize)
            .and_then(|px| px.checked_mul(bpp))
            .ok_or_else(|| GlError::InvalidTextureUpload("sub-image size overflow".to_string()))?;
        if pixels.len() < expected_len {
            return Err(GlError::InvalidTextureUpload(format!(
                "short sub-image buffer ({} < {expected_len})",
                pixels.len()
            )));
        }

        match &self.backend {
            Backend::Native(gl) => {
                let row_bytes = (width as usize) * bpp;
                let align = if row_bytes % 4 == 0 {
                    4
                } else if row_bytes % 2 == 0 {
                    2
                } else {
                    1
                };
                self.pixel_store_unpack_alignment(align);
                unsafe {
                    (gl.TexSubImage2D)(
                        GL_TEXTURE_2D,
                        0,
                        x_offset as GLint,
                        y_offset as GLint,
                        width as GLsizei,
                        height as GLsizei,
                        format,
                        data_type,
                        pixels.as_ptr() as *const c_void,
                    );
                }
            }
            Backend::Headless(state) => {
                state.lock().unwrap().tex_sub_image_uploads += 1;
            }
        }
        Ok(())
    }

    pub fn create_buffer(&self) -> GLuint {
        match &self.backend {
            Backend::Native(gl) => {
                let mut buf: GLuint = 0;
                unsafe { (gl.GenBuffers)(1, &mut buf) };
                buf
            }
            Backend::Headless(state) => {
                let mut st = state.lock().unwrap();
                let id = st.next_id;
                st.next_id += 1;
                st.live_buffers.push(id);
                id
            }
        }
    }

    pub fn delete_buffer(&self, buffer: GLuint) {
        if buffer == 0 {
            return;
        }
        match &self.backend {
            Backend::Native(gl) => unsafe { (gl.DeleteBuffers)(1, &buffer) },
            Backend::Headless(state) => {
                let mut st = state.lock().unwrap();
                if st.bound_vao != 0 {
                    st.deleted_buffer_while_vao_bound = true;
                }
                st.live_buffers.retain(|&id| id != buffer);
                if st.bound_array_buffer == buffer {
                    st.bound_array_buffer = 0;
                }
                if st.bound_element_array_buffer == buffer {
                    st.bound_element_array_buffer = 0;
                }
            }
        }
    }

    pub fn bind_buffer(&self, target: GLenum, buffer: GLuint) {
        match &self.backend {
            Backend::Native(gl) => unsafe { (gl.BindBuffer)(target, buffer) },
            Backend::Headless(state) => {
                let mut st = state.lock().unwrap();
                if target == GL_ARRAY_BUFFER {
                    st.bound_array_buffer = buffer;
                } else if target == GL_ELEMENT_ARRAY_BUFFER {
                    st.bound_element_array_buffer = buffer;
                }
            }
        }
    }

    pub fn buffer_alloc_bytes(&self, target: GLenum, byte_len: usize, usage: GLenum) {
        if let Backend::Native(gl) = &self.backend {
            unsafe { (gl.BufferData)(target, byte_len as GLsizeiptr, std::ptr::null(), usage) };
        }
    }

    pub fn buffer_data_f32(&self, target: GLenum, floats: &[f32], usage: GLenum) {
        if let Backend::Native(gl) = &self.backend {
            let byte_len = std::mem::size_of_val(floats) as GLsizeiptr;
            let ptr = if floats.is_empty() {
                std::ptr::null()
            } else {
                floats.as_ptr() as *const c_void
            };
            unsafe { (gl.BufferData)(target, byte_len, ptr, usage) };
        }
    }

    pub fn buffer_sub_data_f32(&self, target: GLenum, byte_offset: usize, floats: &[f32]) {
        if floats.is_empty() {
            return;
        }
        if let Backend::Native(gl) = &self.backend {
            let byte_len = std::mem::size_of_val(floats) as GLsizeiptr;
            unsafe {
                (gl.BufferSubData)(
                    target,
                    byte_offset as GLintptr,
                    byte_len,
                    floats.as_ptr() as *const c_void,
                );
            }
        }
    }

    pub fn buffer_data_u16(&self, target: GLenum, indices: &[u16], usage: GLenum) {
        if let Backend::Native(gl) = &self.backend {
            let byte_len = std::mem::size_of_val(indices) as GLsizeiptr;
            let ptr = if indices.is_empty() {
                std::ptr::null()
            } else {
                indices.as_ptr() as *const c_void
            };
            unsafe { (gl.BufferData)(target, byte_len, ptr, usage) };
        }
    }

    pub fn create_vertex_array_if_supported(&self) -> Option<GLuint> {
        if self.flavor != GlFlavor::DesktopGlCore {
            return None;
        }
        match &self.backend {
            Backend::Native(gl) => {
                let (Some(gen_vao), Some(_), Some(_)) = (
                    gl.GenVertexArrays,
                    gl.BindVertexArray,
                    gl.DeleteVertexArrays,
                ) else {
                    return None;
                };
                let mut vao: GLuint = 0;
                unsafe { gen_vao(1, &mut vao) };
                (vao != 0).then_some(vao)
            }
            Backend::Headless(state) => {
                let mut st = state.lock().unwrap();
                let id = st.next_id;
                st.next_id += 1;
                st.live_vaos.push(id);
                Some(id)
            }
        }
    }

    pub fn bind_vertex_array(&self, vao: Option<GLuint>) {
        if self.flavor != GlFlavor::DesktopGlCore {
            return;
        }
        let Some(id) = vao else {
            return;
        };
        match &self.backend {
            Backend::Native(gl) => {
                if let (Some(_), Some(bind_vao), Some(_)) = (
                    gl.GenVertexArrays,
                    gl.BindVertexArray,
                    gl.DeleteVertexArrays,
                ) {
                    unsafe { bind_vao(id) };
                }
            }
            Backend::Headless(state) => {
                state.lock().unwrap().bound_vao = id;
            }
        }
    }

    #[inline]
    pub fn unbind_vertex_array(&self) {
        self.bind_vertex_array(Some(0));
    }

    pub fn delete_vertex_array(&self, vao: Option<GLuint>) {
        if self.flavor != GlFlavor::DesktopGlCore {
            return;
        }
        let Some(id) = vao.filter(|&id| id != 0) else {
            return;
        };
        match &self.backend {
            Backend::Native(gl) => {
                if let (Some(_), Some(_), Some(del_vao)) = (
                    gl.GenVertexArrays,
                    gl.BindVertexArray,
                    gl.DeleteVertexArrays,
                ) {
                    unsafe { del_vao(1, &id) };
                }
            }
            Backend::Headless(state) => {
                let mut st = state.lock().unwrap();
                st.live_vaos.retain(|&v| v != id);
                if st.bound_vao == id {
                    st.bound_vao = 0;
                }
            }
        }
    }

    pub fn compile_shader(
        &self,
        shader_type: GLenum,
        stage_label: &'static str,
        source: &str,
    ) -> Result<GLuint, GlError> {
        match &self.backend {
            Backend::Native(gl) => unsafe {
                let shader = (gl.CreateShader)(shader_type);
                let src_ptr = source.as_ptr() as *const c_char;
                let src_len = source.len() as GLint;
                (gl.ShaderSource)(shader, 1, &src_ptr, &src_len);
                (gl.CompileShader)(shader);

                let mut status: GLint = 0;
                (gl.GetShaderiv)(shader, GL_COMPILE_STATUS, &mut status);
                if status == GLint::from(GL_TRUE) {
                    return Ok(shader);
                }

                let mut log_len: GLint = 0;
                (gl.GetShaderiv)(shader, GL_INFO_LOG_LENGTH, &mut log_len);
                let log = if log_len > 1 {
                    let mut buf = vec![0u8; log_len as usize];
                    let mut written: GLsizei = 0;
                    (gl.GetShaderInfoLog)(
                        shader,
                        log_len,
                        &mut written,
                        buf.as_mut_ptr() as *mut c_char,
                    );
                    buf.truncate(written.max(0) as usize);
                    String::from_utf8_lossy(&buf).trim().to_string()
                } else {
                    "shader compile error".to_string()
                };
                (gl.DeleteShader)(shader);
                Err(GlError::ShaderCompile {
                    stage: stage_label,
                    log,
                })
            },
            Backend::Headless(state) => {
                let mut st = state.lock().unwrap();
                st.compiled_shaders.push(source.to_string());
                let id = st.next_id;
                st.next_id += 1;
                Ok(id)
            }
        }
    }

    pub fn delete_shader(&self, shader: GLuint) {
        if shader != 0 {
            if let Backend::Native(gl) = &self.backend {
                unsafe { (gl.DeleteShader)(shader) };
            }
        }
    }

    pub fn link_program(
        &self,
        vert_shader: GLuint,
        frag_shader: GLuint,
        attrib_bindings: &[(GLuint, &str)],
    ) -> Result<GLuint, GlError> {
        match &self.backend {
            Backend::Native(gl) => unsafe {
                let program = (gl.CreateProgram)();
                (gl.AttachShader)(program, vert_shader);
                (gl.AttachShader)(program, frag_shader);
                for &(index, name) in attrib_bindings {
                    if let Ok(c_name) = CString::new(name) {
                        (gl.BindAttribLocation)(program, index, c_name.as_ptr());
                    }
                }
                (gl.LinkProgram)(program);
                (gl.DeleteShader)(vert_shader);
                (gl.DeleteShader)(frag_shader);

                let mut status: GLint = 0;
                (gl.GetProgramiv)(program, GL_LINK_STATUS, &mut status);
                if status == GLint::from(GL_TRUE) {
                    return Ok(program);
                }

                let mut log_len: GLint = 0;
                (gl.GetProgramiv)(program, GL_INFO_LOG_LENGTH, &mut log_len);
                let log = if log_len > 1 {
                    let mut buf = vec![0u8; log_len as usize];
                    let mut written: GLsizei = 0;
                    (gl.GetProgramInfoLog)(
                        program,
                        log_len,
                        &mut written,
                        buf.as_mut_ptr() as *mut c_char,
                    );
                    buf.truncate(written.max(0) as usize);
                    String::from_utf8_lossy(&buf).trim().to_string()
                } else {
                    "program link error".to_string()
                };
                (gl.DeleteProgram)(program);
                Err(GlError::ProgramLink(log))
            },
            Backend::Headless(state) => {
                let mut st = state.lock().unwrap();
                let id = st.next_id;
                st.next_id += 1;
                Ok(id)
            }
        }
    }

    pub fn delete_program(&self, program: GLuint) {
        if program != 0 {
            if let Backend::Native(gl) = &self.backend {
                unsafe { (gl.DeleteProgram)(program) };
            }
        }
    }

    pub fn use_program(&self, program: GLuint) {
        match &self.backend {
            Backend::Native(gl) => unsafe { (gl.UseProgram)(program) },
            Backend::Headless(state) => {
                state.lock().unwrap().active_program = program;
            }
        }
    }

    pub fn get_uniform_location(&self, program: GLuint, name: &str) -> GLint {
        match &self.backend {
            Backend::Native(gl) => {
                let Ok(c_name) = CString::new(name) else {
                    return -1;
                };
                unsafe { (gl.GetUniformLocation)(program, c_name.as_ptr()) }
            }
            Backend::Headless(_) => 0,
        }
    }

    pub fn uniform_1i(&self, location: GLint, v0: i32) {
        if location >= 0 {
            if let Backend::Native(gl) = &self.backend {
                unsafe { (gl.Uniform1i)(location, v0) };
            }
        }
    }

    pub fn uniform_1f(&self, location: GLint, v0: f32) {
        if location >= 0 {
            if let Backend::Native(gl) = &self.backend {
                unsafe { (gl.Uniform1f)(location, v0) };
            }
        }
    }

    pub fn uniform_2f(&self, location: GLint, v0: f32, v1: f32) {
        if location >= 0 {
            if let Backend::Native(gl) = &self.backend {
                unsafe { (gl.Uniform2f)(location, v0, v1) };
            }
        }
    }

    pub fn uniform_4f(&self, location: GLint, v0: f32, v1: f32, v2: f32, v3: f32) {
        if location >= 0 {
            if let Backend::Native(gl) = &self.backend {
                unsafe { (gl.Uniform4f)(location, v0, v1, v2, v3) };
            }
        }
    }

    pub fn enable_vertex_attrib(&self, index: GLuint) {
        if let Backend::Native(gl) = &self.backend {
            unsafe { (gl.EnableVertexAttribArray)(index) };
        }
    }

    pub fn vertex_attrib_pointer_f32(
        &self,
        index: GLuint,
        components: i32,
        stride_floats: usize,
        offset_floats: usize,
    ) {
        debug_assert!((1..=4).contains(&components));
        if let Backend::Native(gl) = &self.backend {
            let stride_bytes = (stride_floats * std::mem::size_of::<f32>()) as GLsizei;
            let byte_offset = offset_floats * std::mem::size_of::<f32>();
            // With GL_ARRAY_BUFFER bound, pointer is an integer byte offset into the VBO.
            unsafe {
                (gl.VertexAttribPointer)(
                    index,
                    components,
                    GL_FLOAT,
                    GL_FALSE,
                    stride_bytes,
                    byte_offset as *const c_void,
                );
            }
        }
    }

    pub fn vertex_attrib_f32(
        &self,
        index: GLuint,
        components: i32,
        stride_floats: usize,
        offset_floats: usize,
    ) {
        self.enable_vertex_attrib(index);
        self.vertex_attrib_pointer_f32(index, components, stride_floats, offset_floats);
    }

    pub fn disable_vertex_attrib(&self, index: GLuint) {
        if let Backend::Native(gl) = &self.backend {
            unsafe { (gl.DisableVertexAttribArray)(index) };
        }
    }

    pub fn draw_elements_triangles_u16(&self, index_count: usize) {
        if index_count == 0 {
            return;
        }
        match &self.backend {
            Backend::Native(gl) => unsafe {
                (gl.DrawElements)(
                    GL_TRIANGLES,
                    index_count as GLsizei,
                    GL_UNSIGNED_SHORT,
                    std::ptr::null(),
                );
            },
            Backend::Headless(state) => {
                let mut st = state.lock().unwrap();
                st.draw_elements_calls += 1;
                if !st.blend_enabled {
                    st.opaque_draw_calls += 1;
                }
                st.indices_drawn += index_count;
            }
        }
    }
}

fn bytes_per_pixel(format: GLenum, data_type: GLenum) -> Result<usize, GlError> {
    match (format, data_type) {
        (GL_RGBA, GL_UNSIGNED_BYTE) => Ok(4),
        (GL_RGB, GL_UNSIGNED_SHORT_5_6_5) => Ok(2),
        (GL_RGB, GL_UNSIGNED_BYTE) => Ok(3),
        (GL_ALPHA, GL_UNSIGNED_BYTE) | (GL_RED, GL_UNSIGNED_BYTE) => Ok(1),
        _ => Err(GlError::InvalidTextureUpload(format!(
            "unsupported gl format 0x{format:04x} / type 0x{data_type:04x}"
        ))),
    }
}

fn read_gl_string(fns: &NativeGlFns, name: GLenum) -> String {
    unsafe {
        let ptr = (fns.GetString)(name);
        if ptr.is_null() {
            String::new()
        } else {
            CStr::from_ptr(ptr as *const c_char)
                .to_string_lossy()
                .into_owned()
        }
    }
}

fn detect_flavor(fns: &NativeGlFns, version: &str) -> GlFlavor {
    if version.contains("OpenGL ES") {
        return GlFlavor::Gles2;
    }
    let mut profile_mask: GLint = 0;
    // GL_CONTEXT_PROFILE_MASK raises GL_INVALID_ENUM on GL < 3.2; clear it immediately.
    unsafe {
        (fns.GetIntegerv)(GL_CONTEXT_PROFILE_MASK, &mut profile_mask);
        let err = (fns.GetError)();
        if err == GL_NO_ERROR && (profile_mask & GL_CONTEXT_CORE_PROFILE_BIT) != 0 {
            return GlFlavor::DesktopGlCore;
        }
    }
    if version.contains("Core Profile") {
        GlFlavor::DesktopGlCore
    } else {
        GlFlavor::DesktopGl21
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_proc_address_returns_clean_error() {
        let res = GlApi::load_with(|_| std::ptr::null());
        assert_eq!(res.unwrap_err(), GlError::MissingEntryPoint("glGetError"));
    }

    #[test]
    fn headless_mock_tracks_scissored_clears_and_textures() {
        let (gl, state) = GlApi::headless_mock(GlFlavor::Gles2);
        assert!(!gl.glyph_atlas_uses_red_channel());

        gl.clear_color(16.0 / 255.0, 16.0 / 255.0, 16.0 / 255.0, 1.0);
        gl.clear(GL_COLOR_BUFFER_BIT);

        gl.enable(GL_SCISSOR_TEST);
        gl.scissor(100, 200, 1280, 720);
        gl.clear_color(0.0, 0.0, 0.0, 0.0);
        gl.clear(GL_COLOR_BUFFER_BIT);

        let tex = gl.create_texture();
        gl.bind_texture_2d(tex);
        gl.tex_image_2d(
            GL_RGBA as GLint,
            2,
            2,
            GL_RGBA,
            GL_UNSIGNED_BYTE,
            Some(&[255; 16]),
        )
        .unwrap();
        gl.delete_texture(tex);

        let st = state.lock().unwrap();
        assert_eq!(st.clears.len(), 2);
        assert_eq!(st.clears[0].scissor, None);
        assert_eq!(st.clears[1].color, [0.0, 0.0, 0.0, 0.0]);
        assert_eq!(st.clears[1].scissor, Some([100, 200, 1280, 720]));
        assert_eq!(st.tex_image_uploads, 1);
        assert!(st.live_textures.is_empty());
    }

    #[test]
    fn gles2_skips_vao_allocation_unlike_desktop_core() {
        let (gl_es, st_es) = GlApi::headless_mock(GlFlavor::Gles2);
        assert_eq!(gl_es.create_vertex_array_if_supported(), None);
        gl_es.enable(GL_SCISSOR_TEST);
        gl_es.color_mask(true, true, true, false);
        gl_es.setup_2d_pipeline_state();
        {
            let st = st_es.lock().unwrap();
            assert!(!st.scissor_enabled);
            assert_eq!(st.color_mask, [true, true, true, true]);
            assert!(st.live_vaos.is_empty());
        }

        let (gl_core, st_core) = GlApi::headless_mock(GlFlavor::DesktopGlCore);
        let vao = gl_core.create_vertex_array_if_supported();
        assert!(vao.is_some());
        gl_core.bind_vertex_array(vao);
        assert_eq!(st_core.lock().unwrap().bound_vao, vao.unwrap_or(0));
        gl_core.unbind_vertex_array();
        assert_eq!(st_core.lock().unwrap().bound_vao, 0);
        gl_core.delete_vertex_array(vao);
        assert!(st_core.lock().unwrap().live_vaos.is_empty());
    }

    #[test]
    fn native_gles2_ignores_vao_stubs_and_tex_image_2d_detects_gl_out_of_memory() {
        use std::sync::atomic::{AtomicU32, Ordering};

        static NEXT_TEX_ERROR: AtomicU32 = AtomicU32::new(GL_NO_ERROR);
        static CURRENT_ERROR: AtomicU32 = AtomicU32::new(GL_NO_ERROR);

        unsafe extern "system" fn stub_get_error() -> GLenum {
            CURRENT_ERROR.swap(GL_NO_ERROR, Ordering::SeqCst)
        }
        unsafe extern "system" fn stub_get_string(name: GLenum) -> *const u8 {
            match name {
                GL_VERSION => c"OpenGL ES 2.0 PowerVR Rogue".as_ptr().cast(),
                GL_SHADING_LANGUAGE_VERSION => c"OpenGL ES GLSL ES 1.00".as_ptr().cast(),
                GL_RENDERER => c"PowerVR Rogue GE8300".as_ptr().cast(),
                _ => c"".as_ptr().cast(),
            }
        }
        #[allow(unsafe_op_in_unsafe_fn)]
        unsafe extern "system" fn stub_get_integerv(pname: GLenum, data: *mut GLint) {
            if pname == GL_MAX_TEXTURE_SIZE && !data.is_null() {
                *data = 4096;
            }
        }
        unsafe extern "system" fn stub_pixel_storei(_pname: GLenum, _param: GLint) {}
        unsafe extern "system" fn stub_tex_image_2d(
            _target: GLenum,
            _level: GLint,
            _internalformat: GLint,
            _width: GLsizei,
            _height: GLsizei,
            _border: GLint,
            _format: GLenum,
            _ty: GLenum,
            _pixels: *const c_void,
        ) {
            let injected = NEXT_TEX_ERROR.load(Ordering::SeqCst);
            if injected != GL_NO_ERROR {
                CURRENT_ERROR.store(injected, Ordering::SeqCst);
            }
        }
        unsafe extern "system" fn stub_uncalled() {}
        unsafe extern "system" fn trap_vao(_n: GLsizei, _p: *mut GLuint) {
            panic!("GLES 2.0 invoked VAO stub");
        }

        let get_error_ptr =
            (stub_get_error as unsafe extern "system" fn() -> GLenum) as *const c_void;
        let get_string_ptr =
            (stub_get_string as unsafe extern "system" fn(GLenum) -> *const u8) as *const c_void;
        let get_integerv_ptr =
            (stub_get_integerv as unsafe extern "system" fn(GLenum, *mut GLint)) as *const c_void;
        let pixel_storei_ptr =
            (stub_pixel_storei as unsafe extern "system" fn(GLenum, GLint)) as *const c_void;
        let tex_image_2d_ptr = (stub_tex_image_2d
            as unsafe extern "system" fn(
                GLenum,
                GLint,
                GLint,
                GLsizei,
                GLsizei,
                GLint,
                GLenum,
                GLenum,
                *const c_void,
            )) as *const c_void;
        let trap_vao_ptr =
            (trap_vao as unsafe extern "system" fn(GLsizei, *mut GLuint)) as *const c_void;
        let uncalled_ptr = (stub_uncalled as unsafe extern "system" fn()) as *const c_void;

        let gl = GlApi::load_with(|sym| match sym {
            "glGetError" => get_error_ptr,
            "glGetString" => get_string_ptr,
            "glGetIntegerv" => get_integerv_ptr,
            "glPixelStorei" => pixel_storei_ptr,
            "glTexImage2D" => tex_image_2d_ptr,
            "glGenVertexArrays"
            | "glGenVertexArraysOES"
            | "glDeleteVertexArrays"
            | "glDeleteVertexArraysOES"
            | "glBindVertexArray"
            | "glBindVertexArrayOES" => trap_vao_ptr,
            _ => uncalled_ptr,
        })
        .unwrap();

        assert_eq!(gl.flavor(), GlFlavor::Gles2);
        assert_eq!(gl.create_vertex_array_if_supported(), None);
        gl.bind_vertex_array(Some(1));
        gl.unbind_vertex_array();
        gl.delete_vertex_array(Some(1));

        CURRENT_ERROR.store(0x0500, Ordering::SeqCst);
        NEXT_TEX_ERROR.store(GL_OUT_OF_MEMORY, Ordering::SeqCst);
        let err = gl
            .tex_image_2d(
                GL_RGBA as GLint,
                2,
                2,
                GL_RGBA,
                GL_UNSIGNED_BYTE,
                Some(&[0u8; 16]),
            )
            .unwrap_err();
        assert_eq!(err, GlError::OutOfMemory);

        NEXT_TEX_ERROR.store(GL_NO_ERROR, Ordering::SeqCst);
        gl.tex_image_2d(
            GL_RGBA as GLint,
            2,
            2,
            GL_RGBA,
            GL_UNSIGNED_BYTE,
            Some(&[0u8; 16]),
        )
        .unwrap();
    }
}
