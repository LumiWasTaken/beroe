use beroe_backend::{InputEvent, KeyCode, PointerButton, PointerIdleTracker};
use beroe_ui::{LOGICAL_CANVAS_HEIGHT, LOGICAL_CANVAS_WIDTH};

pub const SDLK_SCANCODE_MASK: i32 = 1 << 30;

const SDL_SCANCODE_1: i32 = 30;
const SDL_SCANCODE_2: i32 = 31;
const SDL_SCANCODE_3: i32 = 32;
const SDL_SCANCODE_4: i32 = 33;
const SDL_SCANCODE_5: i32 = 34;
const SDL_SCANCODE_6: i32 = 35;
const SDL_SCANCODE_7: i32 = 36;
const SDL_SCANCODE_8: i32 = 37;
const SDL_SCANCODE_9: i32 = 38;
const SDL_SCANCODE_0: i32 = 39;
const SDL_SCANCODE_RETURN: i32 = 40;
const SDL_SCANCODE_ESCAPE: i32 = 41;
const SDL_SCANCODE_BACKSPACE: i32 = 42;
const SDL_SCANCODE_TAB: i32 = 43;
const SDL_SCANCODE_SPACE: i32 = 44;
const SDL_SCANCODE_F11: i32 = 68;
const SDL_SCANCODE_PAUSE: i32 = 72;
const SDL_SCANCODE_HOME: i32 = 74;
const SDL_SCANCODE_PAGEUP: i32 = 75;
const SDL_SCANCODE_DELETE: i32 = 76;
const SDL_SCANCODE_PAGEDOWN: i32 = 78;
const SDL_SCANCODE_RIGHT: i32 = 79;
const SDL_SCANCODE_LEFT: i32 = 80;
const SDL_SCANCODE_DOWN: i32 = 81;
const SDL_SCANCODE_UP: i32 = 82;
const SDL_SCANCODE_KP_ENTER: i32 = 88;
const SDL_SCANCODE_KP_1: i32 = 89;
const SDL_SCANCODE_KP_2: i32 = 90;
const SDL_SCANCODE_KP_3: i32 = 91;
const SDL_SCANCODE_KP_4: i32 = 92;
const SDL_SCANCODE_KP_5: i32 = 93;
const SDL_SCANCODE_KP_6: i32 = 94;
const SDL_SCANCODE_KP_7: i32 = 95;
const SDL_SCANCODE_KP_8: i32 = 96;
const SDL_SCANCODE_KP_9: i32 = 97;
const SDL_SCANCODE_KP_0: i32 = 98;
const SDL_SCANCODE_APPLICATION: i32 = 101;
const SDL_SCANCODE_MENU: i32 = 118;
const SDL_SCANCODE_SELECT: i32 = 119;
const SDL_SCANCODE_STOP: i32 = 120;
const SDL_SCANCODE_RETURN2: i32 = 158;
const SDL_SCANCODE_AUDIONEXT: i32 = 258;
const SDL_SCANCODE_AUDIOPREV: i32 = 259;
const SDL_SCANCODE_AUDIOSTOP: i32 = 260;
const SDL_SCANCODE_AUDIOPLAY: i32 = 261;
const SDL_SCANCODE_AC_SEARCH: i32 = 268;
const SDL_SCANCODE_AC_HOME: i32 = 269;
const SDL_SCANCODE_AC_BACK: i32 = 270;
const SDL_SCANCODE_AUDIOREWIND: i32 = 285;
const SDL_SCANCODE_AUDIOFASTFORWARD: i32 = 286;

// Extended scancodes in LG webOS libSDL2-2.0.so.0 (300..=505).
pub const SDL_SCANCODE_WEBOS_CHANNEL_UP: i32 = 300;
pub const SDL_SCANCODE_WEBOS_CHANNEL_DOWN: i32 = 301;
pub const SDL_SCANCODE_WEBOS_OK: i32 = 388;
pub const SDL_SCANCODE_WEBOS_PLAY: i32 = 450;
pub const SDL_SCANCODE_WEBOS_FAST_FORWARD: i32 = 451;
pub const SDL_SCANCODE_WEBOS_REWIND: i32 = 452;
pub const SDL_SCANCODE_WEBOS_IR_CH_UP: i32 = 480;
pub const SDL_SCANCODE_WEBOS_IR_CH_DOWN: i32 = 481;
pub const SDL_SCANCODE_WEBOS_BACK: i32 = 482;
pub const SDL_SCANCODE_WEBOS_RED: i32 = 486;
pub const SDL_SCANCODE_WEBOS_GREEN: i32 = 487;
pub const SDL_SCANCODE_WEBOS_YELLOW: i32 = 488;
pub const SDL_SCANCODE_WEBOS_BLUE: i32 = 489;
pub const SDL_SCANCODE_WEBOS_EXIT: i32 = 505;

const XF86XK_AUDIO_PLAY: i32 = 0x1008_FF14;
const XF86XK_AUDIO_STOP: i32 = 0x1008_FF15;
const XF86XK_AUDIO_PREV: i32 = 0x1008_FF16;
const XF86XK_AUDIO_NEXT: i32 = 0x1008_FF17;
const XF86XK_HOME_PAGE: i32 = 0x1008_FF18;
const XF86XK_SEARCH: i32 = 0x1008_FF1B;
const XF86XK_BACK: i32 = 0x1008_FF26;
const XF86XK_AUDIO_PAUSE: i32 = 0x1008_FF31;
const XF86XK_AUDIO_REWIND: i32 = 0x1008_FF3E;
const XF86XK_AUDIO_FORWARD: i32 = 0x1008_FF97;
const XF86XK_SUBTITLE: i32 = 0x1008_FF9A;
const XF86XK_RED: i32 = 0x1008_FFA3;
const XF86XK_GREEN: i32 = 0x1008_FFA4;
const XF86XK_YELLOW: i32 = 0x1008_FFA5;
const XF86XK_BLUE: i32 = 0x1008_FFA6;
const XKB_KEY_BACKSPACE: i32 = 0xFF08;
const XKB_KEY_TAB: i32 = 0xFF09;
const XKB_KEY_RETURN: i32 = 0xFF0D;
const XKB_KEY_PAUSE: i32 = 0xFF13;
const XKB_KEY_ESCAPE: i32 = 0xFF1B;
const XKB_KEY_HOME: i32 = 0xFF50;
const XKB_KEY_LEFT: i32 = 0xFF51;
const XKB_KEY_UP: i32 = 0xFF52;
const XKB_KEY_RIGHT: i32 = 0xFF53;
const XKB_KEY_DOWN: i32 = 0xFF54;
const XKB_KEY_PAGE_UP: i32 = 0xFF55;
const XKB_KEY_PAGE_DOWN: i32 = 0xFF56;
const XKB_KEY_SELECT: i32 = 0xFF60;
const XKB_KEY_MENU: i32 = 0xFF67;
const XKB_KEY_DELETE: i32 = 0xFFFF;

pub const fn translate_sdl_key(scancode: i32, sym: i32) -> Option<KeyCode> {
    if let Some(mapped) = translate_sdl_keycode(sym) {
        return Some(mapped);
    }
    translate_sdl_scancode(scancode)
}

pub const fn translate_sdl_scancode(scancode: i32) -> Option<KeyCode> {
    match scancode {
        SDL_SCANCODE_UP => Some(KeyCode::Up),
        SDL_SCANCODE_DOWN => Some(KeyCode::Down),
        SDL_SCANCODE_LEFT => Some(KeyCode::Left),
        SDL_SCANCODE_RIGHT => Some(KeyCode::Right),

        SDL_SCANCODE_RETURN
        | SDL_SCANCODE_KP_ENTER
        | SDL_SCANCODE_RETURN2
        | SDL_SCANCODE_SELECT
        | SDL_SCANCODE_WEBOS_OK => Some(KeyCode::Ok),

        SDL_SCANCODE_ESCAPE
        | SDL_SCANCODE_AC_BACK
        | SDL_SCANCODE_WEBOS_BACK
        | SDL_SCANCODE_WEBOS_EXIT => Some(KeyCode::Back),

        SDL_SCANCODE_HOME | SDL_SCANCODE_AC_HOME => Some(KeyCode::Home),
        SDL_SCANCODE_MENU | SDL_SCANCODE_APPLICATION => Some(KeyCode::Menu),
        SDL_SCANCODE_AC_SEARCH => Some(KeyCode::Search),

        SDL_SCANCODE_WEBOS_PLAY => Some(KeyCode::Play),
        SDL_SCANCODE_PAUSE => Some(KeyCode::Pause),
        SDL_SCANCODE_AUDIOPLAY => Some(KeyCode::PlayPause),
        SDL_SCANCODE_AUDIOSTOP | SDL_SCANCODE_STOP => Some(KeyCode::Stop),
        SDL_SCANCODE_AUDIOREWIND | SDL_SCANCODE_WEBOS_REWIND => Some(KeyCode::Rewind),
        SDL_SCANCODE_AUDIOFASTFORWARD | SDL_SCANCODE_WEBOS_FAST_FORWARD => {
            Some(KeyCode::FastForward)
        }
        SDL_SCANCODE_AUDIONEXT => Some(KeyCode::NextTrack),
        SDL_SCANCODE_AUDIOPREV => Some(KeyCode::PreviousTrack),

        SDL_SCANCODE_WEBOS_RED => Some(KeyCode::Red),
        SDL_SCANCODE_WEBOS_GREEN => Some(KeyCode::Green),
        SDL_SCANCODE_WEBOS_YELLOW => Some(KeyCode::Yellow),
        SDL_SCANCODE_WEBOS_BLUE => Some(KeyCode::Blue),

        SDL_SCANCODE_PAGEUP => Some(KeyCode::PageUp),
        SDL_SCANCODE_PAGEDOWN => Some(KeyCode::PageDown),
        SDL_SCANCODE_WEBOS_CHANNEL_UP | SDL_SCANCODE_WEBOS_IR_CH_UP => Some(KeyCode::ChannelUp),
        SDL_SCANCODE_WEBOS_CHANNEL_DOWN | SDL_SCANCODE_WEBOS_IR_CH_DOWN => {
            Some(KeyCode::ChannelDown)
        }

        SDL_SCANCODE_0 | SDL_SCANCODE_KP_0 => Some(KeyCode::Digit0),
        SDL_SCANCODE_1 | SDL_SCANCODE_KP_1 => Some(KeyCode::Digit1),
        SDL_SCANCODE_2 | SDL_SCANCODE_KP_2 => Some(KeyCode::Digit2),
        SDL_SCANCODE_3 | SDL_SCANCODE_KP_3 => Some(KeyCode::Digit3),
        SDL_SCANCODE_4 | SDL_SCANCODE_KP_4 => Some(KeyCode::Digit4),
        SDL_SCANCODE_5 | SDL_SCANCODE_KP_5 => Some(KeyCode::Digit5),
        SDL_SCANCODE_6 | SDL_SCANCODE_KP_6 => Some(KeyCode::Digit6),
        SDL_SCANCODE_7 | SDL_SCANCODE_KP_7 => Some(KeyCode::Digit7),
        SDL_SCANCODE_8 | SDL_SCANCODE_KP_8 => Some(KeyCode::Digit8),
        SDL_SCANCODE_9 | SDL_SCANCODE_KP_9 => Some(KeyCode::Digit9),

        SDL_SCANCODE_BACKSPACE => Some(KeyCode::Backspace),
        SDL_SCANCODE_DELETE => Some(KeyCode::Delete),
        SDL_SCANCODE_TAB => Some(KeyCode::Tab),
        SDL_SCANCODE_SPACE => Some(KeyCode::Space),
        SDL_SCANCODE_F11 => Some(KeyCode::ToggleFullscreen),
        _ => None,
    }
}

pub const fn translate_sdl_keycode(sym: i32) -> Option<KeyCode> {
    if sym <= 0 {
        return None;
    }

    if (sym & SDLK_SCANCODE_MASK) != 0 {
        let sc = sym & !SDLK_SCANCODE_MASK;
        if let Some(mapped) = translate_sdl_scancode(sc) {
            return Some(mapped);
        }
    }

    match sym {
        XF86XK_BACK => return Some(KeyCode::Back),
        XF86XK_AUDIO_PLAY => return Some(KeyCode::PlayPause),
        XF86XK_AUDIO_PAUSE | XKB_KEY_PAUSE => return Some(KeyCode::Pause),
        XF86XK_AUDIO_STOP => return Some(KeyCode::Stop),
        XF86XK_AUDIO_REWIND => return Some(KeyCode::Rewind),
        XF86XK_AUDIO_FORWARD => return Some(KeyCode::FastForward),
        XF86XK_AUDIO_NEXT => return Some(KeyCode::NextTrack),
        XF86XK_AUDIO_PREV => return Some(KeyCode::PreviousTrack),
        XF86XK_SUBTITLE => return Some(KeyCode::Subtitles),
        XF86XK_RED => return Some(KeyCode::Red),
        XF86XK_GREEN => return Some(KeyCode::Green),
        XF86XK_YELLOW => return Some(KeyCode::Yellow),
        XF86XK_BLUE => return Some(KeyCode::Blue),
        XF86XK_HOME_PAGE | XKB_KEY_HOME => return Some(KeyCode::Home),
        XF86XK_SEARCH => return Some(KeyCode::Search),
        XKB_KEY_RETURN | XKB_KEY_SELECT => return Some(KeyCode::Ok),
        XKB_KEY_ESCAPE => return Some(KeyCode::Back),
        XKB_KEY_BACKSPACE => return Some(KeyCode::Backspace),
        XKB_KEY_TAB => return Some(KeyCode::Tab),
        XKB_KEY_DELETE | 127 => return Some(KeyCode::Delete),
        XKB_KEY_LEFT => return Some(KeyCode::Left),
        XKB_KEY_UP => return Some(KeyCode::Up),
        XKB_KEY_RIGHT => return Some(KeyCode::Right),
        XKB_KEY_DOWN => return Some(KeyCode::Down),
        XKB_KEY_PAGE_UP => return Some(KeyCode::PageUp),
        XKB_KEY_PAGE_DOWN => return Some(KeyCode::PageDown),
        XKB_KEY_MENU => return Some(KeyCode::Menu),
        105 => return Some(KeyCode::Info),
        _ => {}
    }

    // webOS XKB keymaps encode raw TV keycodes as Unicode-offset keysyms (0x0100_0000 | code).
    if (sym & 0xFF00_0000u32 as i32) == 0x0100_0000 {
        let low = (sym & 0x00FF_FFFF) as u32;
        if let Some(k) = KeyCode::from_webos_keycode(low) {
            return Some(k);
        }
    }

    KeyCode::from_webos_keycode(sym as u32)
}

pub const fn translate_sdl_mouse_button(button: u8) -> PointerButton {
    match button {
        1 => PointerButton::Primary,
        2 => PointerButton::Middle,
        3 => PointerButton::Secondary,
        4 => PointerButton::Back,
        5 => PointerButton::Forward,
        _ => PointerButton::Primary,
    }
}

#[derive(Clone, Debug)]
pub struct WebOsInputTranslator {
    window_width: u32,
    window_height: u32,
    last_pointer_x: f32,
    last_pointer_y: f32,
    idle_tracker: PointerIdleTracker,
}

impl Default for WebOsInputTranslator {
    fn default() -> Self {
        Self::new(LOGICAL_CANVAS_WIDTH, LOGICAL_CANVAS_HEIGHT)
    }
}

impl WebOsInputTranslator {
    pub const fn new(window_width: u32, window_height: u32) -> Self {
        Self {
            window_width: if window_width == 0 {
                LOGICAL_CANVAS_WIDTH
            } else {
                window_width
            },
            window_height: if window_height == 0 {
                LOGICAL_CANVAS_HEIGHT
            } else {
                window_height
            },
            last_pointer_x: (LOGICAL_CANVAS_WIDTH / 2) as f32,
            last_pointer_y: (LOGICAL_CANVAS_HEIGHT / 2) as f32,
            idle_tracker: PointerIdleTracker::new(10.0, 3.0),
        }
    }

    pub const fn is_mouse_idle(&self) -> bool {
        self.idle_tracker.is_mouse_idle()
    }

    pub const fn pointer_position(&self) -> (f32, f32) {
        (self.last_pointer_x, self.last_pointer_y)
    }

    pub fn on_window_resized(&mut self, width: u32, height: u32) -> InputEvent {
        if width > 0 {
            self.window_width = width;
        }
        if height > 0 {
            self.window_height = height;
        }
        InputEvent::WindowResized {
            width: self.window_width,
            height: self.window_height,
        }
    }

    pub fn tick(&mut self, dt_sec: f32) -> Option<InputEvent> {
        if self.idle_tracker.tick(dt_sec) {
            Some(InputEvent::PointerHidden)
        } else {
            None
        }
    }

    pub fn on_sdl_key_down(&mut self, scancode: i32, sym: i32, repeat: bool) -> Option<InputEvent> {
        let key = translate_sdl_key(scancode, sym)?;
        self.idle_tracker.on_key_down(key);
        Some(InputEvent::KeyDown { key, repeat })
    }

    pub fn on_sdl_key_up(&mut self, scancode: i32, sym: i32) -> Option<InputEvent> {
        let key = translate_sdl_key(scancode, sym)?;
        Some(InputEvent::KeyUp { key })
    }

    pub fn on_sdl_mouse_motion(
        &mut self,
        win_x: i32,
        win_y: i32,
        win_xrel: i32,
        win_yrel: i32,
    ) -> Option<InputEvent> {
        let (x, y) = self.scale_to_canvas(win_x, win_y);
        let (dx, dy) = self.scale_delta_to_canvas(win_xrel, win_yrel);

        if self.idle_tracker.on_pointer_move(x, y) {
            self.last_pointer_x = x;
            self.last_pointer_y = y;
            Some(InputEvent::PointerMove { x, y, dx, dy })
        } else {
            None
        }
    }

    pub fn on_sdl_mouse_button_down(&mut self, button: u8, win_x: i32, win_y: i32) -> InputEvent {
        let (x, y) = self.scale_to_canvas(win_x, win_y);
        self.last_pointer_x = x;
        self.last_pointer_y = y;
        self.idle_tracker.record_activity();
        InputEvent::PointerDown {
            x,
            y,
            button: translate_sdl_mouse_button(button),
        }
    }

    pub fn on_sdl_mouse_button_up(&mut self, button: u8, win_x: i32, win_y: i32) -> InputEvent {
        let (x, y) = self.scale_to_canvas(win_x, win_y);
        self.last_pointer_x = x;
        self.last_pointer_y = y;
        InputEvent::PointerUp {
            x,
            y,
            button: translate_sdl_mouse_button(button),
        }
    }

    pub fn on_sdl_mouse_wheel(
        &mut self,
        wheel_x: i32,
        wheel_y: i32,
        _flipped: bool,
    ) -> Option<InputEvent> {
        if wheel_x == 0 && wheel_y == 0 {
            return None;
        }
        self.idle_tracker.record_activity();
        // SDL2 already negates wheel values when direction == SDL_MOUSEWHEEL_FLIPPED.
        Some(InputEvent::PointerWheel {
            x: self.last_pointer_x,
            y: self.last_pointer_y,
            delta_x: wheel_x as f32,
            delta_y: wheel_y as f32,
        })
    }

    pub fn on_pointer_leave(&mut self) -> InputEvent {
        self.idle_tracker.set_idle();
        InputEvent::PointerHidden
    }

    fn scale_to_canvas(&self, win_x: i32, win_y: i32) -> (f32, f32) {
        let sx = (LOGICAL_CANVAS_WIDTH as f32) / (self.window_width.max(1) as f32);
        let sy = (LOGICAL_CANVAS_HEIGHT as f32) / (self.window_height.max(1) as f32);
        let x = ((win_x as f32) * sx).clamp(0.0, LOGICAL_CANVAS_WIDTH as f32);
        let y = ((win_y as f32) * sy).clamp(0.0, LOGICAL_CANVAS_HEIGHT as f32);
        (x, y)
    }

    fn scale_delta_to_canvas(&self, dx: i32, dy: i32) -> (f32, f32) {
        let sx = (LOGICAL_CANVAS_WIDTH as f32) / (self.window_width.max(1) as f32);
        let sy = (LOGICAL_CANVAS_HEIGHT as f32) / (self.window_height.max(1) as f32);
        ((dx as f32) * sx, (dy as f32) * sy)
    }
}

#[cfg(test)]
mod tests {
    use beroe_backend::{
        WEBOS_KEY_BACK, WEBOS_KEY_BLUE, WEBOS_KEY_FAST_FORWARD, WEBOS_KEY_GREEN, WEBOS_KEY_INFO,
        WEBOS_KEY_OK, WEBOS_KEY_PAUSE, WEBOS_KEY_PLAY, WEBOS_KEY_PLAY_PAUSE, WEBOS_KEY_RED,
        WEBOS_KEY_REWIND, WEBOS_KEY_STOP, WEBOS_KEY_SUBTITLES, WEBOS_KEY_TV_CHANNEL_DOWN,
        WEBOS_KEY_TV_CHANNEL_UP, WEBOS_KEY_YELLOW,
    };

    use super::*;

    #[test]
    fn maps_magic_remote_back_across_all_webos_sdl2_encodings() {
        for (sc, sym) in [
            (0, WEBOS_KEY_BACK as i32),
            (
                SDL_SCANCODE_AC_BACK,
                SDL_SCANCODE_AC_BACK | SDLK_SCANCODE_MASK,
            ),
            (SDL_SCANCODE_WEBOS_BACK, 0),
            (0, XF86XK_BACK),
            (0, 0x0100_01CD),
        ] {
            assert_eq!(translate_sdl_key(sc, sym), Some(KeyCode::Back));
        }
    }

    #[test]
    fn maps_dpad_ok_media_transport_and_color_buttons() {
        let cases = [
            (SDL_SCANCODE_UP, 0, KeyCode::Up),
            (SDL_SCANCODE_DOWN, 0, KeyCode::Down),
            (SDL_SCANCODE_LEFT, 0, KeyCode::Left),
            (SDL_SCANCODE_RIGHT, 0, KeyCode::Right),
            (SDL_SCANCODE_WEBOS_OK, WEBOS_KEY_OK as i32, KeyCode::Ok),
            (0, WEBOS_KEY_PLAY as i32, KeyCode::Play),
            (SDL_SCANCODE_WEBOS_PLAY, 0, KeyCode::Play),
            (0, WEBOS_KEY_PAUSE as i32, KeyCode::Pause),
            (0, WEBOS_KEY_PLAY_PAUSE as i32, KeyCode::PlayPause),
            (0, WEBOS_KEY_STOP as i32, KeyCode::Stop),
            (0, WEBOS_KEY_REWIND as i32, KeyCode::Rewind),
            (SDL_SCANCODE_WEBOS_REWIND, 0, KeyCode::Rewind),
            (0, WEBOS_KEY_FAST_FORWARD as i32, KeyCode::FastForward),
            (SDL_SCANCODE_WEBOS_FAST_FORWARD, 0, KeyCode::FastForward),
            (0, WEBOS_KEY_RED as i32, KeyCode::Red),
            (SDL_SCANCODE_WEBOS_RED, 0, KeyCode::Red),
            (0, WEBOS_KEY_GREEN as i32, KeyCode::Green),
            (SDL_SCANCODE_WEBOS_GREEN, 0, KeyCode::Green),
            (0, WEBOS_KEY_YELLOW as i32, KeyCode::Yellow),
            (SDL_SCANCODE_WEBOS_YELLOW, 0, KeyCode::Yellow),
            (0, WEBOS_KEY_BLUE as i32, KeyCode::Blue),
            (SDL_SCANCODE_WEBOS_BLUE, 0, KeyCode::Blue),
            (0, WEBOS_KEY_TV_CHANNEL_UP as i32, KeyCode::ChannelUp),
            (SDL_SCANCODE_WEBOS_CHANNEL_UP, 0, KeyCode::ChannelUp),
            (SDL_SCANCODE_WEBOS_IR_CH_UP, 0, KeyCode::ChannelUp),
            (0, WEBOS_KEY_TV_CHANNEL_DOWN as i32, KeyCode::ChannelDown),
            (SDL_SCANCODE_WEBOS_CHANNEL_DOWN, 0, KeyCode::ChannelDown),
            (SDL_SCANCODE_WEBOS_IR_CH_DOWN, 0, KeyCode::ChannelDown),
            (0, WEBOS_KEY_INFO as i32, KeyCode::Info),
            (0, 0x0100_0000 | (WEBOS_KEY_INFO as i32), KeyCode::Info),
            (0, WEBOS_KEY_SUBTITLES as i32, KeyCode::Subtitles),
            (
                0,
                0x0100_0000 | (WEBOS_KEY_SUBTITLES as i32),
                KeyCode::Subtitles,
            ),
            (0, XF86XK_SUBTITLE, KeyCode::Subtitles),
        ];
        for (sc, sym, expected) in cases {
            assert_eq!(translate_sdl_key(sc, sym), Some(expected));
        }
    }

    #[test]
    fn air_mouse_cursor_enforces_deadzone_scales_coordinates_and_handles_wheel() {
        let mut xlat = WebOsInputTranslator::new(1920, 1080);
        assert!(xlat.is_mouse_idle());

        assert_eq!(xlat.on_sdl_mouse_motion(400, 300, 2, 1), None);
        assert_eq!(xlat.on_sdl_mouse_motion(406, 305, 6, 5), None);

        let woke = xlat
            .on_sdl_mouse_motion(420, 305, 14, 0)
            .expect("pointer wakes");
        assert_eq!(
            woke,
            InputEvent::PointerMove {
                x: 420.0,
                y: 305.0,
                dx: 14.0,
                dy: 0.0
            }
        );
        assert!(!xlat.is_mouse_idle());

        assert_eq!(
            xlat.on_sdl_mouse_wheel(0, -1, true),
            Some(InputEvent::PointerWheel {
                x: 420.0,
                y: 305.0,
                delta_x: 0.0,
                delta_y: -1.0
            })
        );

        assert_eq!(
            xlat.on_sdl_key_down(0, WEBOS_KEY_BACK as i32, false),
            Some(InputEvent::KeyDown {
                key: KeyCode::Back,
                repeat: false
            })
        );
        assert!(xlat.is_mouse_idle());
    }
}
