use serde::{Deserialize, Serialize};

pub const WEBOS_KEY_OK: u32 = 13;
pub const WEBOS_KEY_PAUSE: u32 = 19;
pub const WEBOS_KEY_CHANNEL_UP: u32 = 33;
pub const WEBOS_KEY_CHANNEL_DOWN: u32 = 34;
pub const WEBOS_KEY_END: u32 = 35;
pub const WEBOS_KEY_LEFT: u32 = 37;
pub const WEBOS_KEY_UP: u32 = 38;
pub const WEBOS_KEY_RIGHT: u32 = 39;
pub const WEBOS_KEY_DOWN: u32 = 40;
pub const WEBOS_KEY_RED: u32 = 403;
pub const WEBOS_KEY_GREEN: u32 = 404;
pub const WEBOS_KEY_YELLOW: u32 = 405;
pub const WEBOS_KEY_BLUE: u32 = 406;
pub const WEBOS_KEY_REWIND: u32 = 412;
pub const WEBOS_KEY_STOP: u32 = 413;
pub const WEBOS_KEY_PLAY: u32 = 415;
pub const WEBOS_KEY_FAST_FORWARD: u32 = 417;
pub const WEBOS_KEY_TV_CHANNEL_UP: u32 = 427;
pub const WEBOS_KEY_TV_CHANNEL_DOWN: u32 = 428;
pub const WEBOS_KEY_INFO: u32 = 457;
pub const WEBOS_KEY_GUIDE: u32 = 458;
pub const WEBOS_KEY_SUBTITLES: u32 = 460;
// Requires SDL_WEBOS_ACCESS_POLICY_KEYS_BACK=true on webOS.
pub const WEBOS_KEY_BACK: u32 = 461;
pub const WEBOS_KEY_PLAY_PAUSE: u32 = 10252;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum KeyCode {
    Up,
    Down,
    Left,
    Right,

    Ok,
    Back,
    Home,
    End,
    Menu,
    Info,
    Guide,
    Subtitles,
    Search,

    Play,
    Pause,
    PlayPause,
    Stop,
    Rewind,
    FastForward,
    NextTrack,
    PreviousTrack,

    Mute,
    VolumeUp,
    VolumeDown,

    Red,
    Green,
    Yellow,
    Blue,

    PageUp,
    PageDown,
    ChannelUp,
    ChannelDown,

    Digit0,
    Digit1,
    Digit2,
    Digit3,
    Digit4,
    Digit5,
    Digit6,
    Digit7,
    Digit8,
    Digit9,

    Backspace,
    Delete,
    Tab,
    Space,
    ToggleFullscreen,
}

impl KeyCode {
    pub const fn from_webos_keycode(code: u32) -> Option<Self> {
        match code {
            WEBOS_KEY_OK => Some(Self::Ok),
            WEBOS_KEY_PAUSE => Some(Self::Pause),
            27 | WEBOS_KEY_BACK => Some(Self::Back),
            32 => Some(Self::Space),
            WEBOS_KEY_CHANNEL_UP => Some(Self::PageUp),
            WEBOS_KEY_CHANNEL_DOWN => Some(Self::PageDown),
            WEBOS_KEY_END => Some(Self::End),
            36 => Some(Self::Home),
            WEBOS_KEY_LEFT => Some(Self::Left),
            WEBOS_KEY_UP => Some(Self::Up),
            WEBOS_KEY_RIGHT => Some(Self::Right),
            WEBOS_KEY_DOWN => Some(Self::Down),
            8 => Some(Self::Backspace),
            9 => Some(Self::Tab),
            46 => Some(Self::Delete),
            48 => Some(Self::Digit0),
            49 => Some(Self::Digit1),
            50 => Some(Self::Digit2),
            51 => Some(Self::Digit3),
            52 => Some(Self::Digit4),
            53 => Some(Self::Digit5),
            54 => Some(Self::Digit6),
            55 => Some(Self::Digit7),
            56 => Some(Self::Digit8),
            57 => Some(Self::Digit9),
            173 => Some(Self::Mute),
            174 | 448 => Some(Self::VolumeDown),
            175 | 447 => Some(Self::VolumeUp),
            179 | WEBOS_KEY_PLAY_PAUSE => Some(Self::PlayPause),
            WEBOS_KEY_RED => Some(Self::Red),
            WEBOS_KEY_GREEN => Some(Self::Green),
            WEBOS_KEY_YELLOW => Some(Self::Yellow),
            WEBOS_KEY_BLUE => Some(Self::Blue),
            WEBOS_KEY_REWIND => Some(Self::Rewind),
            WEBOS_KEY_STOP => Some(Self::Stop),
            WEBOS_KEY_PLAY => Some(Self::Play),
            WEBOS_KEY_FAST_FORWARD => Some(Self::FastForward),
            WEBOS_KEY_TV_CHANNEL_UP => Some(Self::ChannelUp),
            WEBOS_KEY_TV_CHANNEL_DOWN => Some(Self::ChannelDown),
            WEBOS_KEY_INFO => Some(Self::Info),
            WEBOS_KEY_GUIDE => Some(Self::Guide),
            WEBOS_KEY_SUBTITLES => Some(Self::Subtitles),
            _ => None,
        }
    }

    pub const fn is_dpad(&self) -> bool {
        matches!(self, Self::Up | Self::Down | Self::Left | Self::Right)
    }

    pub const fn is_media_transport(&self) -> bool {
        matches!(
            self,
            Self::Play
                | Self::Pause
                | Self::PlayPause
                | Self::Stop
                | Self::Rewind
                | Self::FastForward
                | Self::NextTrack
                | Self::PreviousTrack
        )
    }

    pub const fn is_color_button(&self) -> bool {
        matches!(self, Self::Red | Self::Green | Self::Yellow | Self::Blue)
    }

    pub const fn digit_value(&self) -> Option<u8> {
        match self {
            Self::Digit0 => Some(0),
            Self::Digit1 => Some(1),
            Self::Digit2 => Some(2),
            Self::Digit3 => Some(3),
            Self::Digit4 => Some(4),
            Self::Digit5 => Some(5),
            Self::Digit6 => Some(6),
            Self::Digit7 => Some(7),
            Self::Digit8 => Some(8),
            Self::Digit9 => Some(9),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PointerButton {
    #[default]
    Primary,
    Secondary,
    Middle,
    Back,
    Forward,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum InputEvent {
    KeyDown {
        key: KeyCode,
        repeat: bool,
    },
    KeyUp {
        key: KeyCode,
    },
    PointerMove {
        x: f32,
        y: f32,
        dx: f32,
        dy: f32,
    },
    PointerDown {
        x: f32,
        y: f32,
        button: PointerButton,
    },
    PointerUp {
        x: f32,
        y: f32,
        button: PointerButton,
    },
    PointerWheel {
        x: f32,
        y: f32,
        delta_x: f32,
        delta_y: f32,
    },
    PointerHidden,
    TextInput {
        text: String,
    },
    WindowResized {
        width: u32,
        height: u32,
    },
    FocusChanged {
        focused: bool,
    },
    AppVisibilityChanged {
        visible: bool,
    },
    QuitRequested,
}

/// Suppresses Magic Remote air-mouse jitter within `deadzone_px` while D-pad focus is active.
#[derive(Clone, Debug, PartialEq)]
pub struct PointerIdleTracker {
    deadzone_px: f32,
    idle_timeout_sec: f32,
    mouse_idle: bool,
    idle_elapsed_sec: f32,
    anchor_x: Option<f32>,
    anchor_y: Option<f32>,
}

impl Default for PointerIdleTracker {
    fn default() -> Self {
        Self::new(10.0, 3.0)
    }
}

impl PointerIdleTracker {
    pub const fn new(deadzone_px: f32, idle_timeout_sec: f32) -> Self {
        Self {
            deadzone_px,
            idle_timeout_sec,
            mouse_idle: true,
            idle_elapsed_sec: 0.0,
            anchor_x: None,
            anchor_y: None,
        }
    }

    pub const fn is_mouse_idle(&self) -> bool {
        self.mouse_idle
    }

    pub fn set_idle(&mut self) {
        self.mouse_idle = true;
        self.idle_elapsed_sec = 0.0;
        self.anchor_x = None;
        self.anchor_y = None;
    }

    pub fn record_activity(&mut self) {
        self.mouse_idle = false;
        self.idle_elapsed_sec = 0.0;
    }

    pub fn on_key_down(&mut self, key: KeyCode) {
        if key.is_dpad() || matches!(key, KeyCode::Ok | KeyCode::Back) {
            self.set_idle();
        }
    }

    pub fn on_pointer_move(&mut self, x: f32, y: f32) -> bool {
        if !x.is_finite() || !y.is_finite() {
            return false;
        }

        if !self.mouse_idle {
            self.idle_elapsed_sec = 0.0;
            self.anchor_x = Some(x);
            self.anchor_y = Some(y);
            return true;
        }

        let deadzone = if self.deadzone_px.is_finite() && self.deadzone_px > 0.0 {
            self.deadzone_px
        } else {
            0.0
        };

        match (
            self.anchor_x.filter(|v| v.is_finite()),
            self.anchor_y.filter(|v| v.is_finite()),
        ) {
            (Some(ax), Some(ay)) => {
                if (x - ax).hypot(y - ay) >= deadzone {
                    self.mouse_idle = false;
                    self.idle_elapsed_sec = 0.0;
                    self.anchor_x = Some(x);
                    self.anchor_y = Some(y);
                    true
                } else {
                    false
                }
            }
            _ => {
                self.anchor_x = Some(x);
                self.anchor_y = Some(y);
                false
            }
        }
    }

    pub fn tick(&mut self, dt_sec: f32) -> bool {
        if !dt_sec.is_finite() || dt_sec <= 0.0 {
            return false;
        }
        if !self.mouse_idle {
            if !self.idle_elapsed_sec.is_finite() {
                self.idle_elapsed_sec = 0.0;
            }
            let timeout = if self.idle_timeout_sec.is_finite() && self.idle_timeout_sec > 0.0 {
                self.idle_timeout_sec
            } else {
                0.0
            };
            self.idle_elapsed_sec += dt_sec;
            if self.idle_elapsed_sec >= timeout {
                self.set_idle();
                return true;
            }
        }
        false
    }
}
