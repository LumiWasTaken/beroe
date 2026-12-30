use std::env;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr, CString};
use std::ptr;

use beroe_backend::{BackendError, BackendResult, GlFboTarget, InputEvent};
use sdl2::event::Event;
use sdl2::sys::{SDL_GLattr, SDL_GLprofile};
use sdl2::video::{FullscreenType, GLContext, SwapInterval, Window};
use sdl2::{EventPump, GameControllerSubsystem, Sdl, VideoSubsystem};

use crate::input::DesktopInputTranslator;

const GL_COLOR_BUFFER_BIT: c_uint = 0x0000_4000;
const GL_SCISSOR_TEST: c_uint = 0x0C11;
const GL_VERSION: c_uint = 0x1F02;
const GL_RENDERER: c_uint = 0x1F01;
const GL_FRAMEBUFFER: c_uint = 0x8D40;
const GL_COLOR_ATTACHMENT0: c_uint = 0x8CE0;
const GL_FRAMEBUFFER_COMPLETE: c_uint = 0x8CD5;
const GL_TEXTURE_2D: c_uint = 0x0DE1;
const GL_TEXTURE_MIN_FILTER: c_uint = 0x2801;
const GL_TEXTURE_MAG_FILTER: c_uint = 0x2800;
const GL_TEXTURE_WRAP_S: c_uint = 0x2802;
const GL_TEXTURE_WRAP_T: c_uint = 0x2803;
const GL_LINEAR: c_int = 0x2601;
const GL_CLAMP_TO_EDGE: c_int = 0x812F;
const GL_RGBA: c_uint = 0x1908;
const GL_RGBA8: c_uint = 0x8058;
const GL_UNSIGNED_BYTE: c_uint = 0x1401;

const DESKTOP_WM_CLASS: &str = "org.beroe.app";

// WGL returns 1, 2, 3, or -1 (usize::MAX) as error sentinels instead of NULL.
#[inline]
pub(crate) fn sanitize_gl_proc_ptr(ptr: *const c_void) -> *const c_void {
    if matches!(ptr as usize, 0 | 1 | 2 | 3 | usize::MAX) {
        ptr::null()
    } else {
        ptr
    }
}

fn set_gl_attr(attr: SDL_GLattr, value: c_int) -> Result<(), String> {
    let rc = unsafe { sdl2::sys::SDL_GL_SetAttribute(attr, value) };
    if rc == 0 {
        Ok(())
    } else {
        Err(sdl2::get_error())
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GlContextProfile {
    #[default]
    Auto,
    OpenGl33Core,
    OpenGlEs20,
}

impl GlContextProfile {
    pub fn parse_str(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "auto" => Some(Self::Auto),
            "gl33" | "opengl" | "core" | "3.3" => Some(Self::OpenGl33Core),
            "gles2" | "gles" | "es2" | "2.0" => Some(Self::OpenGlEs20),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActiveGlInfo {
    pub profile: GlContextProfile,
    pub version_string: String,
    pub renderer_string: String,
}

#[derive(Clone, Debug)]
pub struct DesktopWindowConfig {
    pub title: String,
    pub width: u32,
    pub height: u32,
    pub min_width: u32,
    pub min_height: u32,
    pub fullscreen: bool,
    pub allow_highdpi: bool,
    pub vsync: bool,
    pub gl_profile: GlContextProfile,
}

impl Default for DesktopWindowConfig {
    fn default() -> Self {
        let gl_profile = env::var("BEROE_GL_PROFILE")
            .ok()
            .and_then(|raw| GlContextProfile::parse_str(&raw))
            .unwrap_or(GlContextProfile::Auto);

        Self {
            title: "Beroe".to_string(),
            width: 1280,
            height: 720,
            min_width: 640,
            min_height: 360,
            fullscreen: false,
            allow_highdpi: true,
            vsync: true,
            gl_profile,
        }
    }
}

pub struct GlFunctions {
    viewport: unsafe extern "system" fn(c_int, c_int, c_int, c_int),
    disable: unsafe extern "system" fn(c_uint),
    color_mask: unsafe extern "system" fn(u8, u8, u8, u8),
    clear_color: unsafe extern "system" fn(f32, f32, f32, f32),
    clear: unsafe extern "system" fn(c_uint),
    get_string: unsafe extern "system" fn(c_uint) -> *const u8,
    gen_framebuffers: Option<unsafe extern "system" fn(c_int, *mut c_uint)>,
    bind_framebuffer: Option<unsafe extern "system" fn(c_uint, c_uint)>,
    delete_framebuffers: Option<unsafe extern "system" fn(c_int, *const c_uint)>,
    framebuffer_texture_2d:
        Option<unsafe extern "system" fn(c_uint, c_uint, c_uint, c_uint, c_int)>,
    check_framebuffer_status: Option<unsafe extern "system" fn(c_uint) -> c_uint>,
    gen_textures: unsafe extern "system" fn(c_int, *mut c_uint),
    bind_texture: unsafe extern "system" fn(c_uint, c_uint),
    delete_textures: unsafe extern "system" fn(c_int, *const c_uint),
    tex_image_2d: unsafe extern "system" fn(
        c_uint,
        c_int,
        c_int,
        c_int,
        c_int,
        c_int,
        c_uint,
        c_uint,
        *const c_void,
    ),
    tex_parameter_i: unsafe extern "system" fn(c_uint, c_uint, c_int),
}

impl std::fmt::Debug for GlFunctions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GlFunctions")
            .field("has_fbo", &self.gen_framebuffers.is_some())
            .finish()
    }
}

impl GlFunctions {
    fn load(video: &VideoSubsystem) -> BackendResult<Self> {
        Self::load_with(|name| DesktopWindow::resolve_gl_proc_address(video, name))
    }

    fn load_with<F>(mut get_proc: F) -> BackendResult<Self>
    where
        F: FnMut(&str) -> *const c_void,
    {
        macro_rules! req_gl {
            ($name:literal, $ty:ty) => {{
                let ptr = sanitize_gl_proc_ptr(get_proc($name));
                if ptr.is_null() {
                    return Err(BackendError::LibraryUnavailable {
                        library: "OpenGL".to_string(),
                        reason: format!("missing GL symbol '{}'", $name),
                    });
                }
                unsafe { std::mem::transmute::<*const c_void, $ty>(ptr) }
            }};
        }

        macro_rules! opt_gl {
            ($primary:literal, $fallback:literal, $ty:ty) => {{
                let mut ptr = sanitize_gl_proc_ptr(get_proc($primary));
                if ptr.is_null() {
                    ptr = sanitize_gl_proc_ptr(get_proc($fallback));
                }
                if ptr.is_null() {
                    None
                } else {
                    Some(unsafe { std::mem::transmute::<*const c_void, $ty>(ptr) })
                }
            }};
        }

        Ok(Self {
            viewport: req_gl!(
                "glViewport",
                unsafe extern "system" fn(c_int, c_int, c_int, c_int)
            ),
            disable: req_gl!("glDisable", unsafe extern "system" fn(c_uint)),
            color_mask: req_gl!("glColorMask", unsafe extern "system" fn(u8, u8, u8, u8)),
            clear_color: req_gl!(
                "glClearColor",
                unsafe extern "system" fn(f32, f32, f32, f32)
            ),
            clear: req_gl!("glClear", unsafe extern "system" fn(c_uint)),
            get_string: req_gl!(
                "glGetString",
                unsafe extern "system" fn(c_uint) -> *const u8
            ),
            gen_framebuffers: opt_gl!(
                "glGenFramebuffers",
                "glGenFramebuffersEXT",
                unsafe extern "system" fn(c_int, *mut c_uint)
            ),
            bind_framebuffer: opt_gl!(
                "glBindFramebuffer",
                "glBindFramebufferEXT",
                unsafe extern "system" fn(c_uint, c_uint)
            ),
            delete_framebuffers: opt_gl!(
                "glDeleteFramebuffers",
                "glDeleteFramebuffersEXT",
                unsafe extern "system" fn(c_int, *const c_uint)
            ),
            framebuffer_texture_2d: opt_gl!(
                "glFramebufferTexture2D",
                "glFramebufferTexture2DEXT",
                unsafe extern "system" fn(c_uint, c_uint, c_uint, c_uint, c_int)
            ),
            check_framebuffer_status: opt_gl!(
                "glCheckFramebufferStatus",
                "glCheckFramebufferStatusEXT",
                unsafe extern "system" fn(c_uint) -> c_uint
            ),
            gen_textures: req_gl!(
                "glGenTextures",
                unsafe extern "system" fn(c_int, *mut c_uint)
            ),
            bind_texture: req_gl!("glBindTexture", unsafe extern "system" fn(c_uint, c_uint)),
            delete_textures: req_gl!(
                "glDeleteTextures",
                unsafe extern "system" fn(c_int, *const c_uint)
            ),
            tex_image_2d: req_gl!(
                "glTexImage2D",
                unsafe extern "system" fn(
                    c_uint,
                    c_int,
                    c_int,
                    c_int,
                    c_int,
                    c_int,
                    c_uint,
                    c_uint,
                    *const c_void,
                )
            ),
            tex_parameter_i: req_gl!(
                "glTexParameteri",
                unsafe extern "system" fn(c_uint, c_uint, c_int)
            ),
        })
    }

    fn query_string(&self, name: c_uint) -> String {
        unsafe {
            let ptr = (self.get_string)(name);
            if ptr.is_null() {
                "unknown".to_string()
            } else {
                CStr::from_ptr(ptr.cast::<c_char>())
                    .to_string_lossy()
                    .into_owned()
            }
        }
    }
}

#[must_use = "owns GL FBO and texture handles"]
pub struct OffscreenGlFbo {
    fbo_id: u32,
    texture_id: u32,
    width: i32,
    height: i32,
    internal_format: u32,
    delete_framebuffers: Option<unsafe extern "system" fn(c_int, *const c_uint)>,
    delete_textures: Option<unsafe extern "system" fn(c_int, *const c_uint)>,
}

impl std::fmt::Debug for OffscreenGlFbo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OffscreenGlFbo")
            .field("fbo_id", &self.fbo_id)
            .field("texture_id", &self.texture_id)
            .field("width", &self.width)
            .field("height", &self.height)
            .field("internal_format", &self.internal_format)
            .finish()
    }
}

impl OffscreenGlFbo {
    pub const fn fbo_id(&self) -> u32 {
        self.fbo_id
    }

    pub const fn texture_id(&self) -> u32 {
        self.texture_id
    }

    pub const fn width(&self) -> i32 {
        self.width
    }

    pub const fn height(&self) -> i32 {
        self.height
    }

    pub const fn as_target(&self, flip_y: bool) -> GlFboTarget {
        GlFboTarget {
            fbo_id: self.fbo_id,
            width: self.width,
            height: self.height,
            internal_format: self.internal_format,
            flip_y,
        }
    }

    pub const fn as_top_down_target(&self) -> GlFboTarget {
        self.as_target(false)
    }

    fn release_gl_resources(&mut self) {
        if self.fbo_id == 0 && self.texture_id == 0 {
            return;
        }
        unsafe {
            if !sdl2::sys::SDL_GL_GetCurrentContext().is_null() {
                if let Some(del_fbo) = self.delete_framebuffers.filter(|_| self.fbo_id != 0) {
                    del_fbo(1, &self.fbo_id);
                }
                if let Some(del_tex) = self.delete_textures.filter(|_| self.texture_id != 0) {
                    del_tex(1, &self.texture_id);
                }
            }
        }
        self.fbo_id = 0;
        self.texture_id = 0;
    }
}

impl Drop for OffscreenGlFbo {
    fn drop(&mut self) {
        self.release_gl_resources();
    }
}

pub struct DesktopWindow {
    sdl: Sdl,
    video: VideoSubsystem,
    controller_subsys: Option<GameControllerSubsystem>,
    event_pump: EventPump,
    // Drop `gl_context` before `window`.
    gl_context: GLContext,
    window: Window,
    gl: GlFunctions,
    gl_info: ActiveGlInfo,
    last_drawable_size: (u32, u32),
    is_fullscreen: bool,
    cursor_shown: bool,
    text_input_enabled: bool,
    screensaver_enabled: bool,
}

impl std::fmt::Debug for DesktopWindow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DesktopWindow")
            .field("logical_size", &self.logical_size())
            .field("drawable_size", &self.drawable_size())
            .field("hidpi_scale", &self.hidpi_scale_factor())
            .field("is_fullscreen", &self.is_fullscreen)
            .field("text_input_enabled", &self.text_input_enabled)
            .field("screensaver_enabled", &self.screensaver_enabled)
            .field("gl_info", &self.gl_info)
            .finish()
    }
}

impl DesktopWindow {
    pub fn new(config: &DesktopWindowConfig) -> BackendResult<Self> {
        let _ = sdl2::hint::set("SDL_VIDEO_WAYLAND_WMCLASS", DESKTOP_WM_CLASS);
        let _ = sdl2::hint::set("SDL_VIDEO_X11_WMCLASS", DESKTOP_WM_CLASS);
        if config.allow_highdpi {
            let _ = sdl2::hint::set("SDL_VIDEO_HIGHDPI_DISABLED", "0");
            let _ = sdl2::hint::set("SDL_WINDOWS_DPI_SCALING", "1");
        } else {
            let _ = sdl2::hint::set("SDL_VIDEO_HIGHDPI_DISABLED", "1");
            let _ = sdl2::hint::set("SDL_WINDOWS_DPI_SCALING", "0");
        }
        let _ = sdl2::hint::set("SDL_VIDEO_MINIMIZE_ON_FOCUS_LOSS", "0");

        let sdl = sdl2::init().map_err(|err| BackendError::NativeCallFailed {
            operation: "SDL_Init",
            code: None,
            message: err,
        })?;

        let video = sdl.video().map_err(|err| BackendError::NativeCallFailed {
            operation: "SDL_InitSubSystem(VIDEO)",
            code: None,
            message: err,
        })?;

        // SDL2 disables the OS screensaver by default on init; re-enable until active playback.
        video.enable_screen_saver();

        let controller_subsys = sdl.game_controller().ok();
        let event_pump = sdl
            .event_pump()
            .map_err(|err| BackendError::NativeCallFailed {
                operation: "SDL_EventPump",
                code: None,
                message: err,
            })?;

        let (mut window, gl_context, negotiated_profile) =
            Self::create_window_with_gl(&video, config)?;

        let _ = window.set_minimum_size(config.min_width, config.min_height);

        let mut is_fullscreen = false;
        if config.fullscreen && window.set_fullscreen(FullscreenType::Desktop).is_ok() {
            is_fullscreen = true;
        }

        if config.vsync {
            if video.gl_set_swap_interval(SwapInterval::VSync).is_err() {
                let _ = video.gl_set_swap_interval(SwapInterval::Immediate);
            }
        } else {
            let _ = video.gl_set_swap_interval(SwapInterval::Immediate);
        }

        video.text_input().stop();

        let gl = GlFunctions::load(&video)?;
        let gl_info = ActiveGlInfo {
            profile: negotiated_profile,
            version_string: gl.query_string(GL_VERSION),
            renderer_string: gl.query_string(GL_RENDERER),
        };

        let (dw, dh) = window.drawable_size();
        let initial_drawable = (dw.max(1), dh.max(1));
        unsafe {
            (gl.viewport)(
                0,
                0,
                initial_drawable.0 as c_int,
                initial_drawable.1 as c_int,
            );
        }

        Ok(Self {
            sdl,
            video,
            controller_subsys,
            event_pump,
            gl_context,
            window,
            gl,
            gl_info,
            last_drawable_size: initial_drawable,
            is_fullscreen,
            cursor_shown: true,
            text_input_enabled: false,
            screensaver_enabled: true,
        })
    }

    fn create_window_with_gl(
        video: &VideoSubsystem,
        config: &DesktopWindowConfig,
    ) -> BackendResult<(Window, GLContext, GlContextProfile)> {
        if cfg!(target_os = "macos") && config.gl_profile == GlContextProfile::OpenGlEs20 {
            return Err(BackendError::Unsupported {
                feature: "GLES 2.0 on macOS",
            });
        }

        let attempts: &[GlContextProfile] = match config.gl_profile {
            GlContextProfile::Auto if cfg!(target_os = "macos") => {
                &[GlContextProfile::OpenGl33Core]
            }
            GlContextProfile::Auto => {
                &[GlContextProfile::OpenGl33Core, GlContextProfile::OpenGlEs20]
            }
            GlContextProfile::OpenGl33Core => &[GlContextProfile::OpenGl33Core],
            GlContextProfile::OpenGlEs20 => &[GlContextProfile::OpenGlEs20],
        };

        let mut last_error = String::new();
        for (attempt_idx, &attempt) in attempts.iter().enumerate() {
            if attempt_idx > 0 {
                video.gl_unload_library();
            }
            unsafe {
                sdl2::sys::SDL_GL_ResetAttributes();
            }

            let attr_res = (|| -> Result<(), String> {
                set_gl_attr(SDL_GLattr::SDL_GL_RED_SIZE, 8)?;
                set_gl_attr(SDL_GLattr::SDL_GL_GREEN_SIZE, 8)?;
                set_gl_attr(SDL_GLattr::SDL_GL_BLUE_SIZE, 8)?;
                // Wayland compositors blend sub-1.0 alpha if the backbuffer has an alpha channel.
                set_gl_attr(SDL_GLattr::SDL_GL_ALPHA_SIZE, 0)?;
                set_gl_attr(SDL_GLattr::SDL_GL_STENCIL_SIZE, 8)?;
                set_gl_attr(SDL_GLattr::SDL_GL_DOUBLEBUFFER, 1)?;
                match attempt {
                    GlContextProfile::OpenGl33Core | GlContextProfile::Auto => {
                        set_gl_attr(
                            SDL_GLattr::SDL_GL_CONTEXT_PROFILE_MASK,
                            SDL_GLprofile::SDL_GL_CONTEXT_PROFILE_CORE as c_int,
                        )?;
                        set_gl_attr(SDL_GLattr::SDL_GL_CONTEXT_MAJOR_VERSION, 3)?;
                        set_gl_attr(SDL_GLattr::SDL_GL_CONTEXT_MINOR_VERSION, 3)?;
                        #[cfg(target_os = "macos")]
                        {
                            set_gl_attr(
                                SDL_GLattr::SDL_GL_CONTEXT_FLAGS,
                                sdl2::sys::SDL_GLcontextFlag::SDL_GL_CONTEXT_FORWARD_COMPATIBLE_FLAG
                                    as c_int,
                            )?;
                        }
                    }
                    GlContextProfile::OpenGlEs20 => {
                        set_gl_attr(
                            SDL_GLattr::SDL_GL_CONTEXT_PROFILE_MASK,
                            SDL_GLprofile::SDL_GL_CONTEXT_PROFILE_ES as c_int,
                        )?;
                        set_gl_attr(SDL_GLattr::SDL_GL_CONTEXT_MAJOR_VERSION, 2)?;
                        set_gl_attr(SDL_GLattr::SDL_GL_CONTEXT_MINOR_VERSION, 0)?;
                    }
                }
                Ok(())
            })();

            if let Err(err) = attr_res {
                last_error = err;
                video.gl_unload_library();
                continue;
            }

            let mut builder = video.window(&config.title, config.width, config.height);
            builder.position_centered().resizable().opengl();
            if config.allow_highdpi {
                builder.allow_highdpi();
            }

            match builder.build() {
                Ok(win) => match win.gl_create_context() {
                    Ok(ctx) => {
                        if let Err(err) = win.gl_make_current(&ctx) {
                            last_error = err;
                            drop(ctx);
                            drop(win);
                            video.gl_unload_library();
                            continue;
                        }
                        return Ok((win, ctx, attempt));
                    }
                    Err(err) => {
                        last_error = err;
                        drop(win);
                        video.gl_unload_library();
                    }
                },
                Err(err) => {
                    last_error = err.to_string();
                    video.gl_unload_library();
                }
            }
        }

        Err(BackendError::NativeCallFailed {
            operation: "SDL_GL_CreateContext",
            code: None,
            message: last_error,
        })
    }

    pub fn gl_info(&self) -> &ActiveGlInfo {
        &self.gl_info
    }

    pub fn logical_size(&self) -> (u32, u32) {
        self.window.size()
    }

    pub fn drawable_size(&self) -> (u32, u32) {
        self.window.drawable_size()
    }

    pub fn hidpi_scale_factor(&self) -> (f32, f32) {
        let (lw, lh) = self.logical_size();
        let (dw, dh) = self.drawable_size();
        (
            (dw.max(1) as f32) / (lw.max(1) as f32),
            (dh.max(1) as f32) / (lh.max(1) as f32),
        )
    }

    pub const fn is_fullscreen(&self) -> bool {
        self.is_fullscreen
    }

    pub fn toggle_fullscreen(&mut self) -> BackendResult<bool> {
        self.set_fullscreen(!self.is_fullscreen)?;
        Ok(self.is_fullscreen)
    }

    pub fn set_fullscreen(&mut self, enable: bool) -> BackendResult<()> {
        let target = if enable {
            FullscreenType::Desktop
        } else {
            FullscreenType::Off
        };
        self.window
            .set_fullscreen(target)
            .map_err(|err| BackendError::NativeCallFailed {
                operation: "SDL_SetWindowFullscreen",
                code: None,
                message: err,
            })?;
        self.is_fullscreen = enable;
        self.sync_viewport();
        Ok(())
    }

    pub fn make_gl_current(&self) -> BackendResult<()> {
        self.window
            .gl_make_current(&self.gl_context)
            .map_err(|err| BackendError::NativeCallFailed {
                operation: "SDL_GL_MakeCurrent",
                code: None,
                message: err,
            })
    }

    fn resolve_gl_proc_address(video: &VideoSubsystem, name: &str) -> *const c_void {
        sanitize_gl_proc_ptr(video.gl_get_proc_address(name).cast::<c_void>())
    }

    pub fn gl_proc_address(name: &str) -> *const c_void {
        let Ok(c_name) = CString::new(name) else {
            return ptr::null();
        };
        let raw = unsafe { sdl2::sys::SDL_GL_GetProcAddress(c_name.as_ptr()) as *const c_void };
        sanitize_gl_proc_ptr(raw)
    }

    pub fn get_gl_proc_address(&self, name: &str) -> *const c_void {
        Self::resolve_gl_proc_address(&self.video, name)
    }

    pub fn set_text_input_enabled(&mut self, enabled: bool) {
        if self.text_input_enabled != enabled {
            let ti = self.video.text_input();
            if enabled {
                ti.start();
            } else {
                ti.stop();
            }
            self.text_input_enabled = enabled;
        }
    }

    pub const fn is_text_input_enabled(&self) -> bool {
        self.text_input_enabled
    }

    pub fn set_screensaver_enabled(&mut self, enabled: bool) {
        if self.screensaver_enabled != enabled {
            if enabled {
                self.video.enable_screen_saver();
            } else {
                self.video.disable_screen_saver();
            }
            self.screensaver_enabled = enabled;
        }
    }

    pub const fn is_screensaver_enabled(&self) -> bool {
        self.screensaver_enabled
    }

    pub fn controller_subsystem(&self) -> Option<&GameControllerSubsystem> {
        self.controller_subsys.as_ref()
    }

    pub fn default_fbo_target(&self) -> GlFboTarget {
        let (dw, dh) = self.drawable_size();
        GlFboTarget {
            fbo_id: 0,
            width: dw.max(1) as i32,
            height: dh.max(1) as i32,
            internal_format: 0,
            flip_y: true,
        }
    }

    pub fn create_offscreen_fbo(&self, width: i32, height: i32) -> BackendResult<OffscreenGlFbo> {
        if width <= 0 || height <= 0 {
            return Err(BackendError::InvalidParameter {
                detail: format!("invalid fbo size {width}x{height}"),
            });
        }

        let (Some(gen_fbo), Some(bind_fbo), Some(del_fbo), Some(fbo_tex2d), Some(check_fbo)) = (
            self.gl.gen_framebuffers,
            self.gl.bind_framebuffer,
            self.gl.delete_framebuffers,
            self.gl.framebuffer_texture_2d,
            self.gl.check_framebuffer_status,
        ) else {
            return Err(BackendError::Unsupported {
                feature: "OpenGL framebuffer objects",
            });
        };

        // GLES 2.0 requires internalformat == format (GL_RGBA).
        let internal_fmt = match self.gl_info.profile {
            GlContextProfile::OpenGlEs20 => GL_RGBA,
            GlContextProfile::OpenGl33Core | GlContextProfile::Auto => GL_RGBA8,
        };

        let mut tex_id: c_uint = 0;
        let mut fbo_id: c_uint = 0;
        unsafe {
            (self.gl.gen_textures)(1, &mut tex_id);
            (self.gl.bind_texture)(GL_TEXTURE_2D, tex_id);
            (self.gl.tex_parameter_i)(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_LINEAR);
            (self.gl.tex_parameter_i)(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, GL_LINEAR);
            (self.gl.tex_parameter_i)(GL_TEXTURE_2D, GL_TEXTURE_WRAP_S, GL_CLAMP_TO_EDGE);
            (self.gl.tex_parameter_i)(GL_TEXTURE_2D, GL_TEXTURE_WRAP_T, GL_CLAMP_TO_EDGE);
            (self.gl.tex_image_2d)(
                GL_TEXTURE_2D,
                0,
                internal_fmt as c_int,
                width,
                height,
                0,
                GL_RGBA,
                GL_UNSIGNED_BYTE,
                ptr::null(),
            );
            (self.gl.bind_texture)(GL_TEXTURE_2D, 0);

            gen_fbo(1, &mut fbo_id);
            bind_fbo(GL_FRAMEBUFFER, fbo_id);
            fbo_tex2d(
                GL_FRAMEBUFFER,
                GL_COLOR_ATTACHMENT0,
                GL_TEXTURE_2D,
                tex_id,
                0,
            );
            let status = check_fbo(GL_FRAMEBUFFER);
            bind_fbo(GL_FRAMEBUFFER, 0);

            if status != GL_FRAMEBUFFER_COMPLETE {
                del_fbo(1, &fbo_id);
                (self.gl.delete_textures)(1, &tex_id);
                return Err(BackendError::NativeCallFailed {
                    operation: "glCheckFramebufferStatus",
                    code: Some(status as i32),
                    message: format!("incomplete fbo (0x{status:04x})"),
                });
            }
        }

        Ok(OffscreenGlFbo {
            fbo_id,
            texture_id: tex_id,
            width,
            height,
            internal_format: internal_fmt,
            delete_framebuffers: Some(del_fbo),
            delete_textures: Some(self.gl.delete_textures),
        })
    }

    pub fn destroy_offscreen_fbo(&self, mut fbo: OffscreenGlFbo) {
        let _ = self.make_gl_current();
        fbo.release_gl_resources();
    }

    pub fn poll_input_events(
        &mut self,
        translator: &mut DesktopInputTranslator,
        out: &mut Vec<InputEvent>,
    ) {
        self.set_text_input_enabled(translator.is_text_input_active());

        let mut raw_events: Vec<Event> = self.event_pump.poll_iter().collect();
        let drawable = self.window.drawable_size();
        let logical = self.window.size();
        translator.set_window_metrics(logical, drawable);

        let batch_start = out.len();
        let mut resized = false;
        for raw in raw_events.drain(..) {
            let before_len = out.len();
            translator.translate_event(
                &raw,
                self.controller_subsys.as_ref(),
                Some(self.window.drawable_size()),
                out,
            );
            for emitted in &out[before_len..] {
                if matches!(emitted, InputEvent::WindowResized { .. }) {
                    resized = true;
                }
            }
        }

        // Fractional scaling on Wayland/Retina updates `drawable_size()` without changing `window.size()`.
        let (dw, dh) = self.window.drawable_size();
        let current_drawable = (dw.max(1), dh.max(1));
        translator.set_window_metrics(self.window.size(), current_drawable);
        if current_drawable != self.last_drawable_size {
            self.last_drawable_size = current_drawable;
            resized = true;
            let already_emitted = out[batch_start..].iter().any(|ev| {
                matches!(
                    ev,
                    InputEvent::WindowResized { width, height }
                        if *width == current_drawable.0 && *height == current_drawable.1
                )
            });
            if !already_emitted {
                out.push(InputEvent::WindowResized {
                    width: current_drawable.0,
                    height: current_drawable.1,
                });
            }
        }

        if resized {
            self.last_drawable_size = current_drawable;
            self.sync_viewport();
        }
        self.sync_cursor_visibility(translator.is_cursor_visible());
    }

    pub fn sync_viewport(&self) {
        let (dw, dh) = self.drawable_size();
        unsafe {
            (self.gl.viewport)(0, 0, dw.max(1) as c_int, dh.max(1) as c_int);
        }
    }

    pub fn sync_cursor_visibility(&mut self, visible: bool) {
        if self.cursor_shown != visible {
            self.sdl.mouse().show_cursor(visible);
            self.cursor_shown = visible;
        }
    }

    pub fn clear(&self, r: f32, g: f32, b: f32, a: f32) {
        unsafe {
            if let Some(bind_fbo) = self.gl.bind_framebuffer {
                bind_fbo(GL_FRAMEBUFFER, 0);
            }
            (self.gl.disable)(GL_SCISSOR_TEST);
            (self.gl.color_mask)(1, 1, 1, 1);
            (self.gl.clear_color)(r, g, b, a);
            (self.gl.clear)(GL_COLOR_BUFFER_BIT);
        }
    }

    pub fn swap_buffers(&self) {
        self.window.gl_swap_window();
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::c_void;

    use beroe_backend::BackendError;

    use super::{
        sanitize_gl_proc_ptr, DesktopWindowConfig, GlContextProfile, GlFunctions, OffscreenGlFbo,
    };

    #[test]
    fn gl_profile_parser_handles_aliases() {
        assert_eq!(
            GlContextProfile::parse_str("auto"),
            Some(GlContextProfile::Auto)
        );
        assert_eq!(
            GlContextProfile::parse_str("gl33"),
            Some(GlContextProfile::OpenGl33Core)
        );
        assert_eq!(
            GlContextProfile::parse_str("GLES2"),
            Some(GlContextProfile::OpenGlEs20)
        );
        assert_eq!(GlContextProfile::parse_str("vulkan"), None);
    }

    #[test]
    fn default_window_config_is_720p_hidpi_vsync() {
        let cfg = DesktopWindowConfig::default();
        assert_eq!((cfg.width, cfg.height), (1280, 720));
        assert!(cfg.allow_highdpi && cfg.vsync && !cfg.fullscreen);
    }

    #[test]
    fn wgl_sentinel_pointers_are_filtered_in_proc_loader() {
        for sentinel in [0usize, 1, 2, 3, usize::MAX] {
            assert!(sanitize_gl_proc_ptr(sentinel as *const c_void).is_null());
        }
        let valid = 0x1000usize as *const c_void;
        assert_eq!(sanitize_gl_proc_ptr(valid), valid);

        let err = GlFunctions::load_with(|_| 1usize as *const c_void).unwrap_err();
        assert!(matches!(err, BackendError::LibraryUnavailable { .. }));
    }

    #[test]
    fn offscreen_fbo_top_down_target_disables_vertical_flip() {
        let fbo = OffscreenGlFbo {
            fbo_id: 7,
            texture_id: 11,
            width: 1920,
            height: 1080,
            internal_format: 0x8058,
            delete_framebuffers: None,
            delete_textures: None,
        };
        let top_down = fbo.as_top_down_target();
        assert_eq!(
            (
                top_down.fbo_id,
                top_down.width,
                top_down.height,
                top_down.flip_y
            ),
            (7, 1920, 1080, false)
        );
    }
}
