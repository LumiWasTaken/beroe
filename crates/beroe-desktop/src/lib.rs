pub mod input;
pub mod mpv;
mod mpv_ffi;
pub mod services;
pub mod window;

pub use input::{
    scale_window_delta_to_canvas, scale_window_point_to_canvas, translate_controller_button,
    translate_keyboard_key, translate_mouse_button, DesktopInputTranslator,
    LOGICAL_CANVAS_HEIGHT_F32, LOGICAL_CANVAS_WIDTH_F32,
};
pub use mpv::{DesktopMpvBackend, DesktopVideoPlayer, MpvLibraryProbe};
pub use mpv_ffi::ensure_c_numeric_locale;
pub use services::DesktopPlatformServices;
pub use window::{
    ActiveGlInfo, DesktopWindow, DesktopWindowConfig, GlContextProfile, GlFunctions, OffscreenGlFbo,
};
