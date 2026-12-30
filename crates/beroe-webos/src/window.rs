use std::ffi::c_void;

#[cfg(not(target_os = "linux"))]
use beroe_backend::BackendError;
use beroe_backend::{BackendResult, InputEvent, RenderMode, VideoRect};
use beroe_ui::{LOGICAL_CANVAS_HEIGHT, LOGICAL_CANVAS_WIDTH};

#[cfg(target_os = "linux")]
use crate::app_id::SDL_HINT_WEBOS_ACCESS_POLICY_KEYS_BACK;
use crate::input::WebOsInputTranslator;

pub const SDL2_LIBRARY_CANDIDATES: &[&str] = &[
    "libSDL2-2.0.so.0",
    "libSDL2.so",
    "/usr/lib/libSDL2-2.0.so.0",
];

pub const SDL_WEBOS_EXPORTED_TYPE_VIDEO: i32 = 0;

#[derive(Clone, Debug)]
pub struct WebOsWindowConfig {
    pub title: String,
    pub width: u32,
    pub height: u32,
    pub fullscreen: bool,
    pub vsync: bool,
    /// Disabled by default because `NDL_MediaInit` creates its own `wl_webos_exported` window on `SDL_GL_GetCurrentWindow()`.
    pub create_exported_window: bool,
}

impl Default for WebOsWindowConfig {
    fn default() -> Self {
        Self {
            title: "Beroe".to_string(),
            width: LOGICAL_CANVAS_WIDTH,
            height: LOGICAL_CANVAS_HEIGHT,
            fullscreen: false,
            vsync: true,
            create_exported_window: false,
        }
    }
}

#[cfg(any(target_os = "linux", test))]
const SDL_QUIT: u32 = 0x100;
#[cfg(any(target_os = "linux", test))]
const SDL_APP_TERMINATING: u32 = 0x101;
#[cfg(any(target_os = "linux", test))]
const SDL_APP_WILLENTERBACKGROUND: u32 = 0x103;
#[cfg(any(target_os = "linux", test))]
const SDL_APP_DIDENTERBACKGROUND: u32 = 0x104;
#[cfg(any(target_os = "linux", test))]
const SDL_APP_WILLENTERFOREGROUND: u32 = 0x105;
#[cfg(any(target_os = "linux", test))]
const SDL_APP_DIDENTERFOREGROUND: u32 = 0x106;
#[cfg(any(target_os = "linux", test))]
const SDL_WINDOWEVENT: u32 = 0x200;
#[cfg(any(target_os = "linux", test))]
const SDL_KEYDOWN: u32 = 0x300;
#[cfg(any(target_os = "linux", test))]
const SDL_KEYUP: u32 = 0x301;
#[cfg(any(target_os = "linux", test))]
const SDL_TEXTINPUT: u32 = 0x303;
#[cfg(any(target_os = "linux", test))]
const SDL_MOUSEMOTION: u32 = 0x400;
#[cfg(any(target_os = "linux", test))]
const SDL_MOUSEBUTTONDOWN: u32 = 0x401;
#[cfg(any(target_os = "linux", test))]
const SDL_MOUSEBUTTONUP: u32 = 0x402;
#[cfg(any(target_os = "linux", test))]
const SDL_MOUSEWHEEL: u32 = 0x403;

#[cfg(any(target_os = "linux", test))]
const SDL_WINDOWEVENT_SHOWN: u8 = 1;
#[cfg(any(target_os = "linux", test))]
const SDL_WINDOWEVENT_HIDDEN: u8 = 2;
#[cfg(any(target_os = "linux", test))]
const SDL_WINDOWEVENT_RESIZED: u8 = 5;
#[cfg(any(target_os = "linux", test))]
const SDL_WINDOWEVENT_SIZE_CHANGED: u8 = 6;
#[cfg(any(target_os = "linux", test))]
const SDL_WINDOWEVENT_MINIMIZED: u8 = 7;
#[cfg(any(target_os = "linux", test))]
const SDL_WINDOWEVENT_RESTORED: u8 = 9;
#[cfg(any(target_os = "linux", test))]
const SDL_WINDOWEVENT_LEAVE: u8 = 11;
#[cfg(any(target_os = "linux", test))]
const SDL_WINDOWEVENT_FOCUS_GAINED: u8 = 12;
#[cfg(any(target_os = "linux", test))]
const SDL_WINDOWEVENT_FOCUS_LOST: u8 = 13;
#[cfg(any(target_os = "linux", test))]
const SDL_WINDOWEVENT_CLOSE: u8 = 14;

#[cfg(any(target_os = "linux", test))]
const SDL_MOUSEWHEEL_FLIPPED: u32 = 1;

#[cfg(any(target_os = "linux", test))]
#[derive(Debug, PartialEq)]
enum DecodedSdlAction {
    None,
    Event(InputEvent),
    Resized { width: u32, height: u32 },
}

#[cfg(any(target_os = "linux", test))]
#[inline]
fn read_i32(buf: &[u8], offset: usize) -> i32 {
    i32::from_ne_bytes([
        buf[offset],
        buf[offset + 1],
        buf[offset + 2],
        buf[offset + 3],
    ])
}

#[cfg(any(target_os = "linux", test))]
#[inline]
fn read_u32(buf: &[u8], offset: usize) -> u32 {
    u32::from_ne_bytes([
        buf[offset],
        buf[offset + 1],
        buf[offset + 2],
        buf[offset + 3],
    ])
}

// webOS SDL2 inserts a 4B `which` field at offset 12 in SDL_KeyboardEvent and SDL_TextInputEvent.
#[cfg(any(target_os = "linux", test))]
fn decode_sdl_event_bytes(
    bytes: &[u8; 64],
    is_webos_sdl: bool,
    translator: &mut WebOsInputTranslator,
) -> DecodedSdlAction {
    match read_u32(bytes, 0) {
        SDL_QUIT | SDL_APP_TERMINATING => DecodedSdlAction::Event(InputEvent::QuitRequested),
        SDL_APP_WILLENTERBACKGROUND | SDL_APP_DIDENTERBACKGROUND => {
            DecodedSdlAction::Event(InputEvent::AppVisibilityChanged { visible: false })
        }
        SDL_APP_WILLENTERFOREGROUND | SDL_APP_DIDENTERFOREGROUND => {
            DecodedSdlAction::Event(InputEvent::AppVisibilityChanged { visible: true })
        }
        SDL_WINDOWEVENT => {
            let data1 = read_i32(bytes, 16);
            let data2 = read_i32(bytes, 20);
            match bytes[12] {
                SDL_WINDOWEVENT_RESIZED | SDL_WINDOWEVENT_SIZE_CHANGED => {
                    DecodedSdlAction::Resized {
                        width: data1.max(1) as u32,
                        height: data2.max(1) as u32,
                    }
                }
                SDL_WINDOWEVENT_LEAVE => DecodedSdlAction::Event(translator.on_pointer_leave()),
                SDL_WINDOWEVENT_SHOWN | SDL_WINDOWEVENT_RESTORED => {
                    DecodedSdlAction::Event(InputEvent::AppVisibilityChanged { visible: true })
                }
                SDL_WINDOWEVENT_HIDDEN | SDL_WINDOWEVENT_MINIMIZED => {
                    DecodedSdlAction::Event(InputEvent::AppVisibilityChanged { visible: false })
                }
                SDL_WINDOWEVENT_FOCUS_GAINED => {
                    DecodedSdlAction::Event(InputEvent::FocusChanged { focused: true })
                }
                SDL_WINDOWEVENT_FOCUS_LOST => {
                    DecodedSdlAction::Event(InputEvent::FocusChanged { focused: false })
                }
                SDL_WINDOWEVENT_CLOSE => DecodedSdlAction::Event(InputEvent::QuitRequested),
                _ => DecodedSdlAction::None,
            }
        }
        SDL_KEYDOWN => {
            let (repeat, scancode, sym) = if is_webos_sdl {
                (bytes[17] != 0, read_i32(bytes, 20), read_i32(bytes, 24))
            } else {
                (bytes[13] != 0, read_i32(bytes, 16), read_i32(bytes, 20))
            };
            translator
                .on_sdl_key_down(scancode, sym, repeat)
                .map_or(DecodedSdlAction::None, DecodedSdlAction::Event)
        }
        SDL_KEYUP => {
            let (scancode, sym) = if is_webos_sdl {
                (read_i32(bytes, 20), read_i32(bytes, 24))
            } else {
                (read_i32(bytes, 16), read_i32(bytes, 20))
            };
            translator
                .on_sdl_key_up(scancode, sym)
                .map_or(DecodedSdlAction::None, DecodedSdlAction::Event)
        }
        SDL_TEXTINPUT => {
            let text_slice = if is_webos_sdl {
                &bytes[16..48]
            } else {
                &bytes[12..44]
            };
            let nul_pos = text_slice
                .iter()
                .position(|&b| b == 0)
                .unwrap_or(text_slice.len());
            if nul_pos > 0 {
                if let Ok(text) = std::str::from_utf8(&text_slice[..nul_pos]) {
                    if !text.is_empty() {
                        return DecodedSdlAction::Event(InputEvent::TextInput {
                            text: text.to_string(),
                        });
                    }
                }
            }
            DecodedSdlAction::None
        }
        SDL_MOUSEMOTION => {
            let x = read_i32(bytes, 20);
            let y = read_i32(bytes, 24);
            let xrel = read_i32(bytes, 28);
            let yrel = read_i32(bytes, 32);
            translator
                .on_sdl_mouse_motion(x, y, xrel, yrel)
                .map_or(DecodedSdlAction::None, DecodedSdlAction::Event)
        }
        SDL_MOUSEBUTTONDOWN => DecodedSdlAction::Event(translator.on_sdl_mouse_button_down(
            bytes[16],
            read_i32(bytes, 20),
            read_i32(bytes, 24),
        )),
        SDL_MOUSEBUTTONUP => DecodedSdlAction::Event(translator.on_sdl_mouse_button_up(
            bytes[16],
            read_i32(bytes, 20),
            read_i32(bytes, 24),
        )),
        SDL_MOUSEWHEEL => {
            let wx = read_i32(bytes, 16);
            let wy = read_i32(bytes, 20);
            let flipped = read_u32(bytes, 24) == SDL_MOUSEWHEEL_FLIPPED;
            translator
                .on_sdl_mouse_wheel(wx, wy, flipped)
                .map_or(DecodedSdlAction::None, DecodedSdlAction::Event)
        }
        _ => DecodedSdlAction::None,
    }
}

#[cfg(target_os = "linux")]
mod imp {
    use std::ffi::{c_void, CStr, CString};
    use std::os::raw::{c_char, c_int};
    use std::ptr;

    use beroe_backend::{BackendError, BackendResult, InputEvent, VideoRect};
    use libloading::Library;

    use super::{
        decode_sdl_event_bytes, DecodedSdlAction, WebOsInputTranslator, WebOsWindowConfig,
        SDL2_LIBRARY_CANDIDATES, SDL_HINT_WEBOS_ACCESS_POLICY_KEYS_BACK,
        SDL_WEBOS_EXPORTED_TYPE_VIDEO,
    };

    const SDL_INIT_VIDEO: u32 = 0x0000_0020;
    const SDL_INIT_EVENTS: u32 = 0x0000_4000;

    const SDL_WINDOWPOS_UNDEFINED: c_int = 0x1FFF_0000;
    const SDL_WINDOW_FULLSCREEN: u32 = 0x0000_0001;
    const SDL_WINDOW_OPENGL: u32 = 0x0000_0002;
    const SDL_WINDOW_SHOWN: u32 = 0x0000_0004;

    const SDL_GL_RED_SIZE: c_int = 0;
    const SDL_GL_GREEN_SIZE: c_int = 1;
    const SDL_GL_BLUE_SIZE: c_int = 2;
    const SDL_GL_ALPHA_SIZE: c_int = 3;
    const SDL_GL_DOUBLEBUFFER: c_int = 5;
    const SDL_GL_DEPTH_SIZE: c_int = 6;
    const SDL_GL_STENCIL_SIZE: c_int = 7;
    const SDL_GL_CONTEXT_MAJOR_VERSION: c_int = 17;
    const SDL_GL_CONTEXT_MINOR_VERSION: c_int = 18;
    const SDL_GL_CONTEXT_PROFILE_MASK: c_int = 21;
    const SDL_GL_CONTEXT_PROFILE_ES: c_int = 0x0004;

    const SDL_QUERY: c_int = -1;
    const GL_COLOR_BUFFER_BIT: u32 = 0x0000_4000;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct SdlRect {
        x: c_int,
        y: c_int,
        w: c_int,
        h: c_int,
    }

    #[repr(C, align(8))]
    struct RawSdlEvent {
        bytes: [u8; 64],
    }

    impl Default for RawSdlEvent {
        fn default() -> Self {
            Self { bytes: [0u8; 64] }
        }
    }

    type SdlSetHintFn = unsafe extern "C" fn(*const c_char, *const c_char) -> c_int;
    type SdlInitFn = unsafe extern "C" fn(u32) -> c_int;
    type SdlQuitFn = unsafe extern "C" fn();
    type SdlGetErrorFn = unsafe extern "C" fn() -> *const c_char;
    type SdlGlSetAttributeFn = unsafe extern "C" fn(c_int, c_int) -> c_int;
    type SdlGlGetAttributeFn = unsafe extern "C" fn(c_int, *mut c_int) -> c_int;
    type SdlCreateWindowFn =
        unsafe extern "C" fn(*const c_char, c_int, c_int, c_int, c_int, u32) -> *mut c_void;
    type SdlDestroyWindowFn = unsafe extern "C" fn(*mut c_void);
    type SdlGlCreateContextFn = unsafe extern "C" fn(*mut c_void) -> *mut c_void;
    type SdlGlMakeCurrentFn = unsafe extern "C" fn(*mut c_void, *mut c_void) -> c_int;
    type SdlGlSetSwapIntervalFn = unsafe extern "C" fn(c_int) -> c_int;
    type SdlGlSwapWindowFn = unsafe extern "C" fn(*mut c_void);
    type SdlGlDeleteContextFn = unsafe extern "C" fn(*mut c_void);
    type SdlGlGetProcAddressFn = unsafe extern "C" fn(*const c_char) -> *const c_void;
    type SdlGlGetDrawableSizeFn = unsafe extern "C" fn(*mut c_void, *mut c_int, *mut c_int);
    type SdlPollEventFn = unsafe extern "C" fn(*mut RawSdlEvent) -> c_int;
    type SdlShowCursorFn = unsafe extern "C" fn(c_int) -> c_int;
    type SdlStartTextInputFn = unsafe extern "C" fn();
    type SdlStopTextInputFn = unsafe extern "C" fn();

    type SdlWebOsCreateExportedWindowFn = unsafe extern "C" fn(c_int) -> *const c_char;
    type SdlWebOsSetExportedWindowFn =
        unsafe extern "C" fn(*const c_char, *const SdlRect, *const SdlRect) -> c_int;
    type SdlWebOsDestroyExportedWindowFn = unsafe extern "C" fn(*const c_char);
    type SdlWebOsCursorVisibilityFn = unsafe extern "C" fn(c_int) -> c_int;

    type GlClearColorFn = unsafe extern "C" fn(f32, f32, f32, f32);
    type GlClearFn = unsafe extern "C" fn(u32);
    type GlViewportFn = unsafe extern "C" fn(i32, i32, i32, i32);

    pub struct NativeSdlWindow {
        _lib: Library,
        window: *mut c_void,
        gl_context: *mut c_void,
        is_webos_sdl: bool,
        exported_window_id: Option<String>,
        exported_window_cstr: Option<CString>,
        back_hint_applied: bool,
        alpha_bits: i32,
        drawable_width: u32,
        drawable_height: u32,
        sdl_get_error: SdlGetErrorFn,
        sdl_gl_make_current: SdlGlMakeCurrentFn,
        sdl_gl_swap_window: SdlGlSwapWindowFn,
        sdl_gl_get_proc_address: SdlGlGetProcAddressFn,
        sdl_gl_get_drawable_size: Option<SdlGlGetDrawableSizeFn>,
        sdl_poll_event: SdlPollEventFn,
        sdl_show_cursor: Option<SdlShowCursorFn>,
        sdl_start_text_input: Option<SdlStartTextInputFn>,
        sdl_stop_text_input: Option<SdlStopTextInputFn>,
        sdl_destroy_window: SdlDestroyWindowFn,
        sdl_gl_delete_context: SdlGlDeleteContextFn,
        sdl_quit: SdlQuitFn,
        webos_set_exported_window: Option<SdlWebOsSetExportedWindowFn>,
        webos_destroy_exported_window: Option<SdlWebOsDestroyExportedWindowFn>,
        webos_cursor_visibility: Option<SdlWebOsCursorVisibilityFn>,
        gl_clear_color: Option<GlClearColorFn>,
        gl_clear: Option<GlClearFn>,
        gl_viewport: Option<GlViewportFn>,
    }

    impl NativeSdlWindow {
        pub fn open(config: &WebOsWindowConfig) -> BackendResult<Self> {
            let lib = load_sdl2_library()?;

            unsafe {
                let sdl_set_hint = *lib
                    .get::<SdlSetHintFn>(b"SDL_SetHint\0")
                    .map_err(|e| sym_err("SDL_SetHint", e))?;
                let sdl_init = *lib
                    .get::<SdlInitFn>(b"SDL_Init\0")
                    .map_err(|e| sym_err("SDL_Init", e))?;
                let sdl_quit = *lib
                    .get::<SdlQuitFn>(b"SDL_Quit\0")
                    .map_err(|e| sym_err("SDL_Quit", e))?;
                let sdl_get_error = *lib
                    .get::<SdlGetErrorFn>(b"SDL_GetError\0")
                    .map_err(|e| sym_err("SDL_GetError", e))?;
                let sdl_gl_set_attribute = *lib
                    .get::<SdlGlSetAttributeFn>(b"SDL_GL_SetAttribute\0")
                    .map_err(|e| sym_err("SDL_GL_SetAttribute", e))?;
                let sdl_gl_get_attribute = *lib
                    .get::<SdlGlGetAttributeFn>(b"SDL_GL_GetAttribute\0")
                    .map_err(|e| sym_err("SDL_GL_GetAttribute", e))?;
                let sdl_create_window = *lib
                    .get::<SdlCreateWindowFn>(b"SDL_CreateWindow\0")
                    .map_err(|e| sym_err("SDL_CreateWindow", e))?;
                let sdl_destroy_window = *lib
                    .get::<SdlDestroyWindowFn>(b"SDL_DestroyWindow\0")
                    .map_err(|e| sym_err("SDL_DestroyWindow", e))?;
                let sdl_gl_create_context = *lib
                    .get::<SdlGlCreateContextFn>(b"SDL_GL_CreateContext\0")
                    .map_err(|e| sym_err("SDL_GL_CreateContext", e))?;
                let sdl_gl_make_current = *lib
                    .get::<SdlGlMakeCurrentFn>(b"SDL_GL_MakeCurrent\0")
                    .map_err(|e| sym_err("SDL_GL_MakeCurrent", e))?;
                let sdl_gl_set_swap_interval = *lib
                    .get::<SdlGlSetSwapIntervalFn>(b"SDL_GL_SetSwapInterval\0")
                    .map_err(|e| sym_err("SDL_GL_SetSwapInterval", e))?;
                let sdl_gl_swap_window = *lib
                    .get::<SdlGlSwapWindowFn>(b"SDL_GL_SwapWindow\0")
                    .map_err(|e| sym_err("SDL_GL_SwapWindow", e))?;
                let sdl_gl_delete_context = *lib
                    .get::<SdlGlDeleteContextFn>(b"SDL_GL_DeleteContext\0")
                    .map_err(|e| sym_err("SDL_GL_DeleteContext", e))?;
                let sdl_gl_get_proc_address = *lib
                    .get::<SdlGlGetProcAddressFn>(b"SDL_GL_GetProcAddress\0")
                    .map_err(|e| sym_err("SDL_GL_GetProcAddress", e))?;
                let sdl_gl_get_drawable_size = lib
                    .get::<SdlGlGetDrawableSizeFn>(b"SDL_GL_GetDrawableSize\0")
                    .ok()
                    .map(|s| *s);
                let sdl_poll_event = *lib
                    .get::<SdlPollEventFn>(b"SDL_PollEvent\0")
                    .map_err(|e| sym_err("SDL_PollEvent", e))?;
                let sdl_show_cursor = lib
                    .get::<SdlShowCursorFn>(b"SDL_ShowCursor\0")
                    .ok()
                    .map(|s| *s);
                let sdl_start_text_input = lib
                    .get::<SdlStartTextInputFn>(b"SDL_StartTextInput\0")
                    .ok()
                    .map(|s| *s);
                let sdl_stop_text_input = lib
                    .get::<SdlStopTextInputFn>(b"SDL_StopTextInput\0")
                    .ok()
                    .map(|s| *s);

                let webos_create_exported_window = lib
                    .get::<SdlWebOsCreateExportedWindowFn>(b"SDL_webOSCreateExportedWindow\0")
                    .ok()
                    .map(|s| *s);
                let webos_set_exported_window = lib
                    .get::<SdlWebOsSetExportedWindowFn>(b"SDL_webOSSetExportedWindow\0")
                    .ok()
                    .map(|s| *s);
                let webos_destroy_exported_window = lib
                    .get::<SdlWebOsDestroyExportedWindowFn>(b"SDL_webOSDestroyExportedWindow\0")
                    .ok()
                    .map(|s| *s);
                let webos_cursor_visibility = lib
                    .get::<SdlWebOsCursorVisibilityFn>(b"SDL_webOSCursorVisibility\0")
                    .ok()
                    .map(|s| *s);

                let is_webos_sdl =
                    webos_create_exported_window.is_some() || webos_cursor_visibility.is_some();

                // Set SDL_WEBOS_ACCESS_POLICY_KEYS_BACK via SDL_SetHint before SDL_Init so LSM delivers Back (461).
                let hint_name =
                    CString::new(SDL_HINT_WEBOS_ACCESS_POLICY_KEYS_BACK).expect("static hint key");
                let back_hint_applied = sdl_set_hint(hint_name.as_ptr(), c"true".as_ptr()) != 0;

                let init_rc = sdl_init(SDL_INIT_VIDEO | SDL_INIT_EVENTS);
                if init_rc < 0 {
                    return Err(BackendError::NativeCallFailed {
                        operation: "SDL_Init",
                        code: Some(init_rc),
                        message: read_sdl_error(sdl_get_error),
                    });
                }

                for (attr, val) in [
                    (SDL_GL_CONTEXT_PROFILE_MASK, SDL_GL_CONTEXT_PROFILE_ES),
                    (SDL_GL_CONTEXT_MAJOR_VERSION, 2),
                    (SDL_GL_CONTEXT_MINOR_VERSION, 0),
                    (SDL_GL_RED_SIZE, 8),
                    (SDL_GL_GREEN_SIZE, 8),
                    (SDL_GL_BLUE_SIZE, 8),
                    (SDL_GL_ALPHA_SIZE, 8),
                    (SDL_GL_DOUBLEBUFFER, 1),
                    (SDL_GL_DEPTH_SIZE, 0),
                    (SDL_GL_STENCIL_SIZE, 0),
                ] {
                    let _ = sdl_gl_set_attribute(attr, val);
                }

                let title_c = CString::new(config.title.as_str())
                    .unwrap_or_else(|_| CString::new("Beroe").expect("ascii"));
                let mut win_flags = SDL_WINDOW_OPENGL | SDL_WINDOW_SHOWN;
                if config.fullscreen || is_webos_sdl {
                    win_flags |= SDL_WINDOW_FULLSCREEN;
                }

                let window = sdl_create_window(
                    title_c.as_ptr(),
                    SDL_WINDOWPOS_UNDEFINED,
                    SDL_WINDOWPOS_UNDEFINED,
                    config.width as c_int,
                    config.height as c_int,
                    win_flags,
                );
                if window.is_null() {
                    let err = read_sdl_error(sdl_get_error);
                    sdl_quit();
                    return Err(BackendError::NativeCallFailed {
                        operation: "SDL_CreateWindow",
                        code: None,
                        message: err,
                    });
                }

                let gl_context = sdl_gl_create_context(window);
                if gl_context.is_null() {
                    let err = read_sdl_error(sdl_get_error);
                    sdl_destroy_window(window);
                    sdl_quit();
                    return Err(BackendError::NativeCallFailed {
                        operation: "SDL_GL_CreateContext",
                        code: None,
                        message: err,
                    });
                }

                let make_rc = sdl_gl_make_current(window, gl_context);
                if make_rc < 0 {
                    let err = read_sdl_error(sdl_get_error);
                    sdl_gl_delete_context(gl_context);
                    sdl_destroy_window(window);
                    sdl_quit();
                    return Err(BackendError::NativeCallFailed {
                        operation: "SDL_GL_MakeCurrent",
                        code: Some(make_rc),
                        message: err,
                    });
                }

                if config.vsync {
                    let _ = sdl_gl_set_swap_interval(1);
                }

                // Require >= 8 alpha bits so RGBA(0, 0, 0, 0) punches through to hardware SMP video.
                let mut alpha_bits: c_int = 0;
                let attr_rc = sdl_gl_get_attribute(SDL_GL_ALPHA_SIZE, &mut alpha_bits);
                if attr_rc != 0 || alpha_bits < 8 {
                    let sdl_err = read_sdl_error(sdl_get_error);
                    sdl_gl_delete_context(gl_context);
                    sdl_destroy_window(window);
                    sdl_quit();
                    return Err(BackendError::NativeCallFailed {
                        operation: "SDL_GL_GetAttribute(SDL_GL_ALPHA_SIZE)",
                        code: Some(if attr_rc != 0 { attr_rc } else { alpha_bits }),
                        message: format!(
                            "egl alpha_bits={alpha_bits} (rc={attr_rc}, err={sdl_err}); >= 8 required"
                        ),
                    });
                }

                let mut draw_w = config.width as c_int;
                let mut draw_h = config.height as c_int;
                if let Some(get_drawable) = sdl_gl_get_drawable_size {
                    get_drawable(window, &mut draw_w, &mut draw_h);
                }

                let mut exported_window_id = None;
                let mut exported_window_cstr = None;
                if config.create_exported_window {
                    if let Some(create_exported) = webos_create_exported_window {
                        let id_ptr = create_exported(SDL_WEBOS_EXPORTED_TYPE_VIDEO);
                        if !id_ptr.is_null() {
                            let id_str = CStr::from_ptr(id_ptr).to_string_lossy().into_owned();
                            if !id_str.trim().is_empty() {
                                if let Ok(cstr) = CString::new(id_str.as_str()) {
                                    if let Some(set_exported) = webos_set_exported_window {
                                        let full_rect = SdlRect {
                                            x: 0,
                                            y: 0,
                                            w: config.width as c_int,
                                            h: config.height as c_int,
                                        };
                                        let _ = set_exported(cstr.as_ptr(), &full_rect, &full_rect);
                                    }
                                    exported_window_cstr = Some(cstr);
                                }
                                exported_window_id = Some(id_str);
                            }
                        }
                    }
                }

                let gl_clear_color =
                    resolve_gl_fn::<GlClearColorFn>(sdl_gl_get_proc_address, b"glClearColor\0");
                let gl_clear = resolve_gl_fn::<GlClearFn>(sdl_gl_get_proc_address, b"glClear\0");
                let gl_viewport =
                    resolve_gl_fn::<GlViewportFn>(sdl_gl_get_proc_address, b"glViewport\0");

                Ok(Self {
                    _lib: lib,
                    window,
                    gl_context,
                    is_webos_sdl,
                    exported_window_id,
                    exported_window_cstr,
                    back_hint_applied,
                    alpha_bits,
                    drawable_width: draw_w.max(1) as u32,
                    drawable_height: draw_h.max(1) as u32,
                    sdl_get_error,
                    sdl_gl_make_current,
                    sdl_gl_swap_window,
                    sdl_gl_get_proc_address,
                    sdl_gl_get_drawable_size,
                    sdl_poll_event,
                    sdl_show_cursor,
                    sdl_start_text_input,
                    sdl_stop_text_input,
                    sdl_destroy_window,
                    sdl_gl_delete_context,
                    sdl_quit,
                    webos_set_exported_window,
                    webos_destroy_exported_window,
                    webos_cursor_visibility,
                    gl_clear_color,
                    gl_clear,
                    gl_viewport,
                })
            }
        }

        pub const fn is_webos_sdl(&self) -> bool {
            self.is_webos_sdl
        }

        pub fn exported_window_id(&self) -> Option<&str> {
            self.exported_window_id.as_deref()
        }

        pub const fn back_hint_applied(&self) -> bool {
            self.back_hint_applied
        }

        pub const fn alpha_bits(&self) -> i32 {
            self.alpha_bits
        }

        pub const fn drawable_size(&self) -> (u32, u32) {
            (self.drawable_width, self.drawable_height)
        }

        pub fn make_gl_current(&self) -> BackendResult<()> {
            let rc = unsafe { (self.sdl_gl_make_current)(self.window, self.gl_context) };
            if rc < 0 {
                return Err(BackendError::NativeCallFailed {
                    operation: "SDL_GL_MakeCurrent",
                    code: Some(rc),
                    message: unsafe { read_sdl_error(self.sdl_get_error) },
                });
            }
            Ok(())
        }

        pub fn set_exported_window_rect(
            &self,
            src: VideoRect,
            dst: VideoRect,
        ) -> BackendResult<()> {
            if let (Some(set_fn), Some(ref id_c)) =
                (self.webos_set_exported_window, &self.exported_window_cstr)
            {
                let src_r = SdlRect {
                    x: src.x,
                    y: src.y,
                    w: src.width as c_int,
                    h: src.height as c_int,
                };
                let dst_r = SdlRect {
                    x: dst.x,
                    y: dst.y,
                    w: dst.width as c_int,
                    h: dst.height as c_int,
                };
                let rc = unsafe { set_fn(id_c.as_ptr(), &src_r, &dst_r) };
                if rc < 0 {
                    return Err(BackendError::NativeCallFailed {
                        operation: "SDL_webOSSetExportedWindow",
                        code: Some(rc),
                        message: "invalid exported window rectangle".to_string(),
                    });
                }
            }
            Ok(())
        }

        pub fn gl_get_proc_address(&self, name: &str) -> *const c_void {
            let Ok(cstr) = CString::new(name) else {
                return ptr::null();
            };
            let ptr = unsafe { (self.sdl_gl_get_proc_address)(cstr.as_ptr()) };
            if is_invalid_proc_ptr(ptr) {
                ptr::null()
            } else {
                ptr
            }
        }

        pub fn clear_rgba(&self, r: f32, g: f32, b: f32, a: f32) {
            unsafe {
                if let Some(vp) = self.gl_viewport {
                    vp(
                        0,
                        0,
                        self.drawable_width as i32,
                        self.drawable_height as i32,
                    );
                }
                if let (Some(clear_color), Some(clear)) = (self.gl_clear_color, self.gl_clear) {
                    clear_color(r, g, b, a);
                    clear(GL_COLOR_BUFFER_BIT);
                }
            }
        }

        pub fn swap_buffers(&self) {
            unsafe { (self.sdl_gl_swap_window)(self.window) };
        }

        pub fn set_text_input_active(&self, active: bool) {
            unsafe {
                if active {
                    if let Some(start) = self.sdl_start_text_input {
                        start();
                    }
                } else if let Some(stop) = self.sdl_stop_text_input {
                    stop();
                }
            }
        }

        pub fn set_webos_cursor_visibility(&self, visible: bool) -> bool {
            let toggle = c_int::from(visible);
            if let Some(set_vis) = self.webos_cursor_visibility {
                return unsafe { set_vis(toggle) != 0 };
            }
            if let Some(show_cursor) = self.sdl_show_cursor {
                return unsafe { show_cursor(toggle) >= 0 };
            }
            false
        }

        pub fn is_cursor_visible(&self) -> Option<bool> {
            let show_cursor = self.sdl_show_cursor?;
            let rc = unsafe { show_cursor(SDL_QUERY) };
            (rc >= 0).then_some(rc != 0)
        }

        pub fn poll_events(
            &mut self,
            translator: &mut WebOsInputTranslator,
            out: &mut Vec<InputEvent>,
        ) {
            let mut raw = RawSdlEvent::default();
            let mut latest_pointer_move: Option<InputEvent> = None;
            while unsafe { (self.sdl_poll_event)(&mut raw) } != 0 {
                match decode_sdl_event_bytes(&raw.bytes, self.is_webos_sdl, translator) {
                    DecodedSdlAction::None => {}
                    DecodedSdlAction::Event(ev @ InputEvent::PointerMove { .. }) => {
                        latest_pointer_move = Some(ev);
                    }
                    DecodedSdlAction::Event(ev) => {
                        if let Some(pm) = latest_pointer_move.take() {
                            out.push(pm);
                        }
                        out.push(ev);
                    }
                    DecodedSdlAction::Resized {
                        width: mut w,
                        height: mut h,
                    } => {
                        if let Some(pm) = latest_pointer_move.take() {
                            out.push(pm);
                        }
                        if let Some(get_drawable) = self.sdl_gl_get_drawable_size {
                            let mut dw = w as c_int;
                            let mut dh = h as c_int;
                            unsafe { get_drawable(self.window, &mut dw, &mut dh) };
                            if dw > 0 && dh > 0 {
                                w = dw as u32;
                                h = dh as u32;
                            }
                        }
                        self.drawable_width = w;
                        self.drawable_height = h;
                        out.push(translator.on_window_resized(w, h));
                    }
                }
            }
            if let Some(pm) = latest_pointer_move {
                out.push(pm);
            }
        }
    }

    impl Drop for NativeSdlWindow {
        fn drop(&mut self) {
            unsafe {
                if let (Some(destroy_exported), Some(ref id_c)) = (
                    self.webos_destroy_exported_window,
                    &self.exported_window_cstr,
                ) {
                    destroy_exported(id_c.as_ptr());
                }
                if !self.gl_context.is_null() {
                    (self.sdl_gl_delete_context)(self.gl_context);
                    self.gl_context = ptr::null_mut();
                }
                if !self.window.is_null() {
                    (self.sdl_destroy_window)(self.window);
                    self.window = ptr::null_mut();
                }
                (self.sdl_quit)();
            }
        }
    }

    #[inline]
    fn is_invalid_proc_ptr(ptr: *const c_void) -> bool {
        matches!(ptr as usize, 0 | 1 | 2 | 3 | usize::MAX)
    }

    unsafe fn resolve_gl_fn<F: Copy>(
        get_proc: SdlGlGetProcAddressFn,
        name_with_nul: &[u8],
    ) -> Option<F> {
        let ptr = unsafe { get_proc(name_with_nul.as_ptr() as *const c_char) };
        if is_invalid_proc_ptr(ptr) {
            None
        } else {
            Some(unsafe { std::mem::transmute_copy::<*const c_void, F>(&ptr) })
        }
    }

    unsafe fn read_sdl_error(get_err: SdlGetErrorFn) -> String {
        let ptr = unsafe { get_err() };
        if ptr.is_null() {
            "sdl2 error".to_string()
        } else {
            unsafe { CStr::from_ptr(ptr) }
                .to_string_lossy()
                .into_owned()
        }
    }

    fn load_sdl2_library() -> BackendResult<Library> {
        let mut last_err = String::new();
        for path in SDL2_LIBRARY_CANDIDATES {
            match unsafe { Library::new(path) } {
                Ok(lib) => return Ok(lib),
                Err(e) => last_err = e.to_string(),
            }
        }
        Err(BackendError::LibraryUnavailable {
            library: "libSDL2-2.0.so.0".to_string(),
            reason: last_err,
        })
    }

    fn sym_err(symbol: &str, err: libloading::Error) -> BackendError {
        BackendError::LibraryUnavailable {
            library: format!("libSDL2-2.0.so.0:{symbol}"),
            reason: err.to_string(),
        }
    }
}

pub struct WebOsSdlWindow {
    #[cfg(target_os = "linux")]
    inner: imp::NativeSdlWindow,
}

impl std::fmt::Debug for WebOsSdlWindow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WebOsSdlWindow")
            .field("render_mode", &self.render_mode())
            .field("is_webos_sdl", &self.is_webos_sdl())
            .field("drawable_size", &self.drawable_size())
            .field("alpha_bits", &self.alpha_bits())
            .field("exported_window_id", &self.exported_window_id())
            .finish()
    }
}

impl WebOsSdlWindow {
    pub fn open(config: &WebOsWindowConfig) -> BackendResult<Self> {
        #[cfg(target_os = "linux")]
        {
            Ok(Self {
                inner: imp::NativeSdlWindow::open(config)?,
            })
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = config;
            Err(BackendError::Unsupported {
                feature: "webOS SDL2 window requires Linux",
            })
        }
    }

    pub const fn render_mode(&self) -> RenderMode {
        RenderMode::HardwareOverlayPunchThrough
    }

    pub const fn is_webos_sdl(&self) -> bool {
        #[cfg(target_os = "linux")]
        {
            self.inner.is_webos_sdl()
        }
        #[cfg(not(target_os = "linux"))]
        {
            false
        }
    }

    pub fn exported_window_id(&self) -> Option<&str> {
        #[cfg(target_os = "linux")]
        {
            self.inner.exported_window_id()
        }
        #[cfg(not(target_os = "linux"))]
        {
            None
        }
    }

    pub const fn back_hint_applied(&self) -> bool {
        #[cfg(target_os = "linux")]
        {
            self.inner.back_hint_applied()
        }
        #[cfg(not(target_os = "linux"))]
        {
            false
        }
    }

    pub const fn alpha_bits(&self) -> i32 {
        #[cfg(target_os = "linux")]
        {
            self.inner.alpha_bits()
        }
        #[cfg(not(target_os = "linux"))]
        {
            0
        }
    }

    pub const fn drawable_size(&self) -> (u32, u32) {
        #[cfg(target_os = "linux")]
        {
            self.inner.drawable_size()
        }
        #[cfg(not(target_os = "linux"))]
        {
            (LOGICAL_CANVAS_WIDTH, LOGICAL_CANVAS_HEIGHT)
        }
    }

    pub fn make_gl_current(&self) -> BackendResult<()> {
        #[cfg(target_os = "linux")]
        {
            self.inner.make_gl_current()
        }
        #[cfg(not(target_os = "linux"))]
        {
            Err(BackendError::Unsupported {
                feature: "webOS SDL2 window requires Linux",
            })
        }
    }

    pub fn gl_get_proc_address(&self, symbol: &str) -> *const c_void {
        #[cfg(target_os = "linux")]
        {
            self.inner.gl_get_proc_address(symbol)
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = symbol;
            std::ptr::null()
        }
    }

    pub fn clear_transparent_punch_through(&self) {
        self.clear_rgba(0.0, 0.0, 0.0, 0.0);
    }

    pub fn clear_solid_canvas(&self) {
        let c = 0x10 as f32 / 255.0;
        self.clear_rgba(c, c, c, 1.0);
    }

    pub fn clear_rgba(&self, r: f32, g: f32, b: f32, a: f32) {
        #[cfg(target_os = "linux")]
        self.inner.clear_rgba(r, g, b, a);
        #[cfg(not(target_os = "linux"))]
        let _ = (r, g, b, a);
    }

    pub fn swap_buffers(&self) {
        #[cfg(target_os = "linux")]
        self.inner.swap_buffers();
    }

    pub fn set_exported_window_rect(&self, src: VideoRect, dst: VideoRect) -> BackendResult<()> {
        #[cfg(target_os = "linux")]
        {
            self.inner.set_exported_window_rect(src, dst)
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = (src, dst);
            Ok(())
        }
    }

    pub fn set_text_input_active(&self, active: bool) {
        #[cfg(target_os = "linux")]
        self.inner.set_text_input_active(active);
        #[cfg(not(target_os = "linux"))]
        let _ = active;
    }

    pub fn set_webos_cursor_visibility(&self, visible: bool) -> bool {
        #[cfg(target_os = "linux")]
        {
            self.inner.set_webos_cursor_visibility(visible)
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = visible;
            false
        }
    }

    pub fn is_cursor_visible(&self) -> Option<bool> {
        #[cfg(target_os = "linux")]
        {
            self.inner.is_cursor_visible()
        }
        #[cfg(not(target_os = "linux"))]
        {
            None
        }
    }

    pub fn poll_events(
        &mut self,
        translator: &mut WebOsInputTranslator,
        out: &mut Vec<InputEvent>,
    ) {
        #[cfg(target_os = "linux")]
        self.inner.poll_events(translator, out);
        #[cfg(not(target_os = "linux"))]
        let _ = (translator, out);
    }
}

#[cfg(test)]
mod tests {
    use beroe_backend::{KeyCode, WEBOS_KEY_BACK};

    use super::*;
    use crate::app_id::SDL_HINT_WEBOS_ACCESS_POLICY_KEYS_BACK;

    #[test]
    fn default_webos_window_config_is_1080p_with_vsync_and_no_duplicate_exported_window() {
        let cfg = WebOsWindowConfig::default();
        assert_eq!(cfg.width, 1920);
        assert_eq!(cfg.height, 1080);
        assert!(cfg.vsync);
        assert!(!cfg.create_exported_window);
        assert_eq!(SDL2_LIBRARY_CANDIDATES[0], "libSDL2-2.0.so.0");
        assert_eq!(
            SDL_HINT_WEBOS_ACCESS_POLICY_KEYS_BACK,
            "SDL_WEBOS_ACCESS_POLICY_KEYS_BACK"
        );
    }

    #[test]
    fn decodes_webos_sdl2_shifted_keyboard_and_textinput_events() {
        let mut xlat = WebOsInputTranslator::new(1920, 1080);

        let mut raw_kd = [0u8; 64];
        raw_kd[0..4].copy_from_slice(&SDL_KEYDOWN.to_ne_bytes());
        raw_kd[16] = 1;
        raw_kd[17] = 1;
        raw_kd[20..24].copy_from_slice(&82i32.to_ne_bytes());
        assert_eq!(
            decode_sdl_event_bytes(&raw_kd, true, &mut xlat),
            DecodedSdlAction::Event(InputEvent::KeyDown {
                key: KeyCode::Up,
                repeat: true,
            })
        );

        let mut raw_back = [0u8; 64];
        raw_back[0..4].copy_from_slice(&SDL_KEYDOWN.to_ne_bytes());
        raw_back[16] = 1;
        raw_back[24..28].copy_from_slice(&(WEBOS_KEY_BACK as i32).to_ne_bytes());
        assert_eq!(
            decode_sdl_event_bytes(&raw_back, true, &mut xlat),
            DecodedSdlAction::Event(InputEvent::KeyDown {
                key: KeyCode::Back,
                repeat: false,
            })
        );

        raw_back[0..4].copy_from_slice(&SDL_KEYUP.to_ne_bytes());
        raw_back[16] = 0;
        assert_eq!(
            decode_sdl_event_bytes(&raw_back, true, &mut xlat),
            DecodedSdlAction::Event(InputEvent::KeyUp { key: KeyCode::Back })
        );

        let mut raw_ti = [0u8; 64];
        raw_ti[0..4].copy_from_slice(&SDL_TEXTINPUT.to_ne_bytes());
        let text = b"beroe\0";
        raw_ti[16..16 + text.len()].copy_from_slice(text);
        assert_eq!(
            decode_sdl_event_bytes(&raw_ti, true, &mut xlat),
            DecodedSdlAction::Event(InputEvent::TextInput {
                text: "beroe".to_string(),
            })
        );
    }

    #[test]
    fn decodes_desktop_sdl2_keyboard_textinput_and_lifecycle_events() {
        let mut xlat = WebOsInputTranslator::new(1920, 1080);

        let mut raw_kd = [0u8; 64];
        raw_kd[0..4].copy_from_slice(&SDL_KEYDOWN.to_ne_bytes());
        raw_kd[12] = 1;
        raw_kd[16..20].copy_from_slice(&81i32.to_ne_bytes());
        assert_eq!(
            decode_sdl_event_bytes(&raw_kd, false, &mut xlat),
            DecodedSdlAction::Event(InputEvent::KeyDown {
                key: KeyCode::Down,
                repeat: false,
            })
        );

        raw_kd[0..4].copy_from_slice(&SDL_KEYUP.to_ne_bytes());
        raw_kd[12] = 0;
        assert_eq!(
            decode_sdl_event_bytes(&raw_kd, false, &mut xlat),
            DecodedSdlAction::Event(InputEvent::KeyUp { key: KeyCode::Down })
        );

        let mut raw_ti = [0u8; 64];
        raw_ti[0..4].copy_from_slice(&SDL_TEXTINPUT.to_ne_bytes());
        let text = b"http://192.168.1.50:8096\0";
        raw_ti[12..12 + text.len()].copy_from_slice(text);
        assert_eq!(
            decode_sdl_event_bytes(&raw_ti, false, &mut xlat),
            DecodedSdlAction::Event(InputEvent::TextInput {
                text: "http://192.168.1.50:8096".to_string(),
            })
        );

        let mut raw_bg = [0u8; 64];
        raw_bg[0..4].copy_from_slice(&SDL_APP_WILLENTERBACKGROUND.to_ne_bytes());
        assert_eq!(
            decode_sdl_event_bytes(&raw_bg, true, &mut xlat),
            DecodedSdlAction::Event(InputEvent::AppVisibilityChanged { visible: false })
        );

        let mut raw_win = [0u8; 64];
        raw_win[0..4].copy_from_slice(&SDL_WINDOWEVENT.to_ne_bytes());
        raw_win[12] = SDL_WINDOWEVENT_HIDDEN;
        assert_eq!(
            decode_sdl_event_bytes(&raw_win, true, &mut xlat),
            DecodedSdlAction::Event(InputEvent::AppVisibilityChanged { visible: false })
        );

        raw_win[12] = SDL_WINDOWEVENT_FOCUS_LOST;
        assert_eq!(
            decode_sdl_event_bytes(&raw_win, true, &mut xlat),
            DecodedSdlAction::Event(InputEvent::FocusChanged { focused: false })
        );
    }
}
