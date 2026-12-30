use std::collections::HashMap;
use std::time::{Duration, Instant};

use beroe_backend::{InputEvent, KeyCode, PointerButton, PointerIdleTracker};
use sdl2::controller::{Axis, Button, GameController};
use sdl2::event::{Event, WindowEvent};
use sdl2::keyboard::{Keycode, Mod};
use sdl2::mouse::MouseButton;
use sdl2::GameControllerSubsystem;

pub const LOGICAL_CANVAS_WIDTH_F32: f32 = beroe_ui::LOGICAL_CANVAS_WIDTH as f32;
pub const LOGICAL_CANVAS_HEIGHT_F32: f32 = beroe_ui::LOGICAL_CANVAS_HEIGHT as f32;

const STICK_PRESS_THRESHOLD: i16 = 16_000;
const STICK_RELEASE_THRESHOLD: i16 = 10_000;
const TRIGGER_PRESS_THRESHOLD: i16 = 18_000;
const TRIGGER_RELEASE_THRESHOLD: i16 = 10_000;

const ANALOG_REPEAT_INITIAL_DELAY: Duration = Duration::from_millis(400);
const ANALOG_REPEAT_INTERVAL: Duration = Duration::from_millis(110);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct HeldAnalogKey {
    which: u32,
    key: KeyCode,
    next_repeat_at: Instant,
}

pub struct DesktopInputTranslator {
    pointer_tracker: PointerIdleTracker,
    cursor_visible: bool,
    text_input_active: bool,
    window_logical_size: (u32, u32),
    window_drawable_size: (u32, u32),
    controllers: HashMap<u32, GameController>,
    stick_x_held: Option<HeldAnalogKey>,
    stick_y_held: Option<HeldAnalogKey>,
    trigger_left_held: Option<u32>,
    trigger_right_held: Option<u32>,
}

impl Default for DesktopInputTranslator {
    fn default() -> Self {
        Self::new((1280, 720), (1280, 720))
    }
}

impl std::fmt::Debug for DesktopInputTranslator {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DesktopInputTranslator")
            .field("cursor_visible", &self.cursor_visible)
            .field("text_input_active", &self.text_input_active)
            .field("window_logical_size", &self.window_logical_size)
            .field("window_drawable_size", &self.window_drawable_size)
            .field("connected_controllers", &self.controllers.len())
            .finish()
    }
}

impl DesktopInputTranslator {
    pub fn new(window_logical_size: (u32, u32), window_drawable_size: (u32, u32)) -> Self {
        Self {
            pointer_tracker: PointerIdleTracker::default(),
            cursor_visible: false,
            text_input_active: false,
            window_logical_size: (window_logical_size.0.max(1), window_logical_size.1.max(1)),
            window_drawable_size: (window_drawable_size.0.max(1), window_drawable_size.1.max(1)),
            controllers: HashMap::new(),
            stick_x_held: None,
            stick_y_held: None,
            trigger_left_held: None,
            trigger_right_held: None,
        }
    }

    pub fn open_initial_controllers(&mut self, controller_subsys: &GameControllerSubsystem) {
        if let Ok(count) = controller_subsys.num_joysticks() {
            for idx in 0..count {
                if controller_subsys.is_game_controller(idx) {
                    if let Ok(ctrl) = controller_subsys.open(idx) {
                        self.controllers.insert(ctrl.instance_id(), ctrl);
                    }
                }
            }
        }
    }

    pub fn set_window_metrics(&mut self, logical_size: (u32, u32), drawable_size: (u32, u32)) {
        self.window_logical_size = (logical_size.0.max(1), logical_size.1.max(1));
        self.window_drawable_size = (drawable_size.0.max(1), drawable_size.1.max(1));
    }

    pub fn set_text_input_active(&mut self, active: bool) {
        self.text_input_active = active;
    }

    pub const fn is_text_input_active(&self) -> bool {
        self.text_input_active
    }

    pub const fn is_cursor_visible(&self) -> bool {
        self.cursor_visible
    }

    pub fn connected_controller_count(&self) -> usize {
        self.controllers.len()
    }

    pub fn tick(&mut self, dt: Duration, out: &mut Vec<InputEvent>) {
        if self.pointer_tracker.tick(dt.as_secs_f32()) && self.cursor_visible {
            self.cursor_visible = false;
            out.push(InputEvent::PointerHidden);
        }

        let now = Instant::now();
        for slot in [&mut self.stick_x_held, &mut self.stick_y_held] {
            if let Some(held) = slot.as_mut() {
                if now >= held.next_repeat_at {
                    held.next_repeat_at = now + ANALOG_REPEAT_INTERVAL;
                    out.push(InputEvent::KeyDown {
                        key: held.key,
                        repeat: true,
                    });
                }
            }
        }
    }

    pub fn translate_event(
        &mut self,
        event: &Event,
        controller_subsys: Option<&GameControllerSubsystem>,
        drawable_size_override: Option<(u32, u32)>,
        out: &mut Vec<InputEvent>,
    ) {
        let prev_drawable = self.window_drawable_size;
        if let Some(ds) = drawable_size_override {
            self.window_drawable_size = (ds.0.max(1), ds.1.max(1));
        }

        match event {
            Event::Quit { .. } | Event::AppTerminating { .. } => {
                out.push(InputEvent::QuitRequested);
            }
            Event::AppWillEnterBackground { .. } | Event::AppDidEnterBackground { .. } => {
                self.release_held_analog_keys(out);
                out.push(InputEvent::AppVisibilityChanged { visible: false });
            }
            Event::AppWillEnterForeground { .. } | Event::AppDidEnterForeground { .. } => {
                out.push(InputEvent::AppVisibilityChanged { visible: true });
            }
            Event::Window { win_event, .. } => match *win_event {
                WindowEvent::Resized(w, h) | WindowEvent::SizeChanged(w, h) => {
                    if w > 0 && h > 0 {
                        self.window_logical_size = (w as u32, h as u32);
                    }
                    let (dw, dh) = drawable_size_override.unwrap_or(self.window_drawable_size);
                    self.window_drawable_size = (dw.max(1), dh.max(1));
                    out.push(InputEvent::WindowResized {
                        width: self.window_drawable_size.0,
                        height: self.window_drawable_size.1,
                    });
                }
                WindowEvent::DisplayChanged(_) | WindowEvent::Moved(_, _) => {
                    if self.window_drawable_size != prev_drawable {
                        out.push(InputEvent::WindowResized {
                            width: self.window_drawable_size.0,
                            height: self.window_drawable_size.1,
                        });
                    }
                }
                WindowEvent::FocusGained => {
                    out.push(InputEvent::FocusChanged { focused: true });
                }
                WindowEvent::FocusLost => {
                    self.release_held_analog_keys(out);
                    out.push(InputEvent::FocusChanged { focused: false });
                }
                WindowEvent::Shown | WindowEvent::Restored => {
                    out.push(InputEvent::AppVisibilityChanged { visible: true });
                }
                WindowEvent::Hidden | WindowEvent::Minimized => {
                    self.release_held_analog_keys(out);
                    out.push(InputEvent::AppVisibilityChanged { visible: false });
                }
                WindowEvent::Leave => {
                    self.pointer_tracker.set_idle();
                    if self.cursor_visible {
                        self.cursor_visible = false;
                        out.push(InputEvent::PointerHidden);
                    }
                }
                _ => {}
            },
            Event::KeyDown {
                keycode: Some(kc),
                keymod,
                repeat,
                ..
            } => {
                if let Some(logical_key) =
                    translate_keyboard_key(*kc, *keymod, self.text_input_active)
                {
                    self.on_logical_key_down(logical_key, *repeat, out);
                }
            }
            Event::KeyUp {
                keycode: Some(kc),
                keymod,
                ..
            } => {
                if let Some(logical_key) =
                    translate_keyboard_key(*kc, *keymod, self.text_input_active)
                {
                    out.push(InputEvent::KeyUp { key: logical_key });
                }
            }
            Event::TextInput { text, .. } => {
                if self.text_input_active {
                    let sanitized: String = text.chars().filter(|c| !c.is_control()).collect();
                    if !sanitized.is_empty() {
                        out.push(InputEvent::TextInput { text: sanitized });
                    }
                }
            }
            Event::MouseMotion {
                x, y, xrel, yrel, ..
            } => {
                let (cx, cy) = scale_window_point_to_canvas(*x, *y, self.window_logical_size);
                let (dx, dy) = scale_window_delta_to_canvas(*xrel, *yrel, self.window_logical_size);
                if self.pointer_tracker.on_pointer_move(cx, cy) {
                    self.cursor_visible = true;
                    out.push(InputEvent::PointerMove {
                        x: cx,
                        y: cy,
                        dx,
                        dy,
                    });
                }
            }
            Event::MouseButtonDown {
                mouse_btn, x, y, ..
            } => {
                if let Some(button) = translate_mouse_button(*mouse_btn) {
                    let (cx, cy) = scale_window_point_to_canvas(*x, *y, self.window_logical_size);
                    self.pointer_tracker.record_activity();
                    self.cursor_visible = true;
                    out.push(InputEvent::PointerDown {
                        x: cx,
                        y: cy,
                        button,
                    });
                }
            }
            Event::MouseButtonUp {
                mouse_btn, x, y, ..
            } => {
                if let Some(button) = translate_mouse_button(*mouse_btn) {
                    let (cx, cy) = scale_window_point_to_canvas(*x, *y, self.window_logical_size);
                    if self.cursor_visible {
                        self.pointer_tracker.record_activity();
                    }
                    out.push(InputEvent::PointerUp {
                        x: cx,
                        y: cy,
                        button,
                    });
                }
            }
            Event::MouseWheel {
                x,
                y,
                precise_x,
                precise_y,
                mouse_x,
                mouse_y,
                ..
            } => {
                let has_precise = precise_x.is_finite()
                    && precise_y.is_finite()
                    && (*precise_x != 0.0 || *precise_y != 0.0);
                let raw_dx = if has_precise { *precise_x } else { *x as f32 };
                let raw_dy = if has_precise { *precise_y } else { *y as f32 };
                // SDL2 already negates y/precise_y for natural scrolling; MouseWheelDirection::Flipped is informational.
                let (cx, cy) =
                    scale_window_point_to_canvas(*mouse_x, *mouse_y, self.window_logical_size);
                self.pointer_tracker.record_activity();
                self.cursor_visible = true;
                out.push(InputEvent::PointerWheel {
                    x: cx,
                    y: cy,
                    delta_x: raw_dx,
                    delta_y: raw_dy,
                });
            }
            Event::ControllerDeviceAdded { which, .. } => {
                if let Some(subsys) = controller_subsys.filter(|s| s.is_game_controller(*which)) {
                    if let Ok(ctrl) = subsys.open(*which) {
                        self.controllers.insert(ctrl.instance_id(), ctrl);
                    }
                }
            }
            Event::ControllerDeviceRemoved { which, .. } => {
                self.controllers.remove(which);
                self.release_held_analog_keys_for(*which, out);
            }
            Event::ControllerButtonDown { button, .. } => {
                if let Some(key) = translate_controller_button(*button) {
                    self.on_logical_key_down(key, false, out);
                }
            }
            Event::ControllerButtonUp { button, .. } => {
                if let Some(key) = translate_controller_button(*button) {
                    out.push(InputEvent::KeyUp { key });
                }
            }
            Event::ControllerAxisMotion {
                which, axis, value, ..
            } => {
                self.handle_controller_axis(*which, *axis, *value, out);
            }
            _ => {}
        }
    }

    fn on_logical_key_down(&mut self, key: KeyCode, repeat: bool, out: &mut Vec<InputEvent>) {
        let was_idle = self.pointer_tracker.is_mouse_idle();
        self.pointer_tracker.on_key_down(key);
        if !was_idle && self.pointer_tracker.is_mouse_idle() && self.cursor_visible {
            self.cursor_visible = false;
            out.push(InputEvent::PointerHidden);
        }
        out.push(InputEvent::KeyDown { key, repeat });
    }

    fn handle_controller_axis(
        &mut self,
        which: u32,
        axis: Axis,
        value: i16,
        out: &mut Vec<InputEvent>,
    ) {
        match axis {
            Axis::LeftX => Self::update_bipolar_axis(
                &mut self.stick_x_held,
                which,
                value,
                KeyCode::Left,
                KeyCode::Right,
                &mut self.pointer_tracker,
                &mut self.cursor_visible,
                out,
            ),
            Axis::LeftY => Self::update_bipolar_axis(
                &mut self.stick_y_held,
                which,
                value,
                KeyCode::Up,
                KeyCode::Down,
                &mut self.pointer_tracker,
                &mut self.cursor_visible,
                out,
            ),
            Axis::TriggerLeft => Self::update_unipolar_trigger(
                &mut self.trigger_left_held,
                which,
                value,
                KeyCode::PageUp,
                out,
            ),
            Axis::TriggerRight => Self::update_unipolar_trigger(
                &mut self.trigger_right_held,
                which,
                value,
                KeyCode::PageDown,
                out,
            ),
            _ => {}
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn update_bipolar_axis(
        slot: &mut Option<HeldAnalogKey>,
        which: u32,
        value: i16,
        neg_key: KeyCode,
        pos_key: KeyCode,
        pointer_tracker: &mut PointerIdleTracker,
        cursor_visible: &mut bool,
        out: &mut Vec<InputEvent>,
    ) {
        let desired = if value <= -STICK_PRESS_THRESHOLD {
            Some(neg_key)
        } else if value >= STICK_PRESS_THRESHOLD {
            Some(pos_key)
        } else if value > -STICK_RELEASE_THRESHOLD && value < STICK_RELEASE_THRESHOLD {
            None
        } else {
            return;
        };

        let Some(next_key) = desired else {
            if let Some(prev) = slot.filter(|h| h.which == which) {
                *slot = None;
                out.push(InputEvent::KeyUp { key: prev.key });
            }
            return;
        };

        if slot.is_some_and(|h| h.which == which && h.key == next_key) {
            return;
        }

        if let Some(prev) = slot.take() {
            out.push(InputEvent::KeyUp { key: prev.key });
        }

        let was_idle = pointer_tracker.is_mouse_idle();
        pointer_tracker.on_key_down(next_key);
        if !was_idle && pointer_tracker.is_mouse_idle() && *cursor_visible {
            *cursor_visible = false;
            out.push(InputEvent::PointerHidden);
        }
        *slot = Some(HeldAnalogKey {
            which,
            key: next_key,
            next_repeat_at: Instant::now() + ANALOG_REPEAT_INITIAL_DELAY,
        });
        out.push(InputEvent::KeyDown {
            key: next_key,
            repeat: false,
        });
    }

    fn update_unipolar_trigger(
        held_by: &mut Option<u32>,
        which: u32,
        value: i16,
        key: KeyCode,
        out: &mut Vec<InputEvent>,
    ) {
        if held_by.is_none() && value >= TRIGGER_PRESS_THRESHOLD {
            *held_by = Some(which);
            out.push(InputEvent::KeyDown { key, repeat: false });
        } else if *held_by == Some(which) && value <= TRIGGER_RELEASE_THRESHOLD {
            *held_by = None;
            out.push(InputEvent::KeyUp { key });
        }
    }

    fn release_held_analog_keys_for(&mut self, which: u32, out: &mut Vec<InputEvent>) {
        for slot in [&mut self.stick_x_held, &mut self.stick_y_held] {
            if let Some(prev) = slot.filter(|h| h.which == which) {
                *slot = None;
                out.push(InputEvent::KeyUp { key: prev.key });
            }
        }
        if self.trigger_left_held == Some(which) {
            self.trigger_left_held = None;
            out.push(InputEvent::KeyUp {
                key: KeyCode::PageUp,
            });
        }
        if self.trigger_right_held == Some(which) {
            self.trigger_right_held = None;
            out.push(InputEvent::KeyUp {
                key: KeyCode::PageDown,
            });
        }
    }

    fn release_held_analog_keys(&mut self, out: &mut Vec<InputEvent>) {
        if let Some(prev) = self.stick_x_held.take() {
            out.push(InputEvent::KeyUp { key: prev.key });
        }
        if let Some(prev) = self.stick_y_held.take() {
            out.push(InputEvent::KeyUp { key: prev.key });
        }
        if self.trigger_left_held.take().is_some() {
            out.push(InputEvent::KeyUp {
                key: KeyCode::PageUp,
            });
        }
        if self.trigger_right_held.take().is_some() {
            out.push(InputEvent::KeyUp {
                key: KeyCode::PageDown,
            });
        }
    }
}

pub fn translate_keyboard_key(
    keycode: Keycode,
    keymod: Mod,
    text_input_active: bool,
) -> Option<KeyCode> {
    let alt = keymod.intersects(Mod::LALTMOD | Mod::RALTMOD);
    let ctrl_or_gui =
        keymod.intersects(Mod::LCTRLMOD | Mod::RCTRLMOD | Mod::LGUIMOD | Mod::RGUIMOD);

    if alt && matches!(keycode, Keycode::Return | Keycode::KpEnter) {
        return Some(KeyCode::ToggleFullscreen);
    }
    if alt && keycode == Keycode::Left {
        return Some(KeyCode::Back);
    }
    if ctrl_or_gui && keycode == Keycode::F {
        return Some(KeyCode::Search);
    }

    match keycode {
        Keycode::F11 => Some(KeyCode::ToggleFullscreen),
        Keycode::Up => Some(KeyCode::Up),
        Keycode::Down => Some(KeyCode::Down),
        Keycode::Left => Some(KeyCode::Left),
        Keycode::Right => Some(KeyCode::Right),
        Keycode::Return | Keycode::KpEnter | Keycode::Select => Some(KeyCode::Ok),
        Keycode::Escape | Keycode::AcBack => Some(KeyCode::Back),
        kc if matches!(kc.into_i32(), 461 | 0x0100_01CD) => Some(KeyCode::Back),
        Keycode::Home | Keycode::AcHome => Some(KeyCode::Home),
        Keycode::End => Some(KeyCode::End),
        Keycode::Menu | Keycode::Application => Some(KeyCode::Menu),
        Keycode::AcSearch => Some(KeyCode::Search),
        Keycode::PageUp => Some(KeyCode::PageUp),
        Keycode::PageDown => Some(KeyCode::PageDown),
        Keycode::Backspace => Some(KeyCode::Backspace),
        Keycode::Delete => Some(KeyCode::Delete),
        Keycode::Tab => Some(KeyCode::Tab),
        Keycode::Pause => Some(KeyCode::Pause),

        Keycode::AudioPlay => Some(KeyCode::PlayPause),
        Keycode::AudioStop | Keycode::Stop => Some(KeyCode::Stop),
        Keycode::AudioNext => Some(KeyCode::NextTrack),
        Keycode::AudioPrev => Some(KeyCode::PreviousTrack),
        Keycode::AudioMute | Keycode::Mute => Some(KeyCode::Mute),
        Keycode::VolumeUp => Some(KeyCode::VolumeUp),
        Keycode::VolumeDown => Some(KeyCode::VolumeDown),
        // Raw SDLK_AUDIOREWIND / SDLK_AUDIOFASTFORWARD / XF86Subtitle keycodes.
        kc if kc.into_i32() == ((1 << 30) | 285) => Some(KeyCode::Rewind),
        kc if kc.into_i32() == ((1 << 30) | 286) => Some(KeyCode::FastForward),
        kc if matches!(kc.into_i32(), 460 | 0x0100_01CC | 0x1008_FF9A) => Some(KeyCode::Subtitles),

        Keycode::F1 => Some(KeyCode::Red),
        Keycode::F2 => Some(KeyCode::Green),
        Keycode::F3 => Some(KeyCode::Yellow),
        Keycode::F4 => Some(KeyCode::Blue),
        Keycode::F5 => Some(KeyCode::Play),
        Keycode::F6 => Some(KeyCode::Stop),
        Keycode::F7 => Some(KeyCode::Subtitles),
        Keycode::F8 => Some(KeyCode::Info),
        Keycode::F9 => Some(KeyCode::ChannelDown),
        Keycode::F10 => Some(KeyCode::ChannelUp),

        _ if !text_input_active && !ctrl_or_gui && !alt => match keycode {
            Keycode::Space => Some(KeyCode::Space),
            Keycode::K | Keycode::P => Some(KeyCode::PlayPause),
            Keycode::J => Some(KeyCode::Rewind),
            Keycode::L => Some(KeyCode::FastForward),
            Keycode::N => Some(KeyCode::NextTrack),
            Keycode::B => Some(KeyCode::PreviousTrack),
            Keycode::M => Some(KeyCode::Mute),
            Keycode::S => Some(KeyCode::Subtitles),
            Keycode::I => Some(KeyCode::Info),
            Keycode::C => Some(KeyCode::Menu),
            Keycode::Slash => Some(KeyCode::Search),
            Keycode::Num0 | Keycode::Kp0 => Some(KeyCode::Digit0),
            Keycode::Num1 | Keycode::Kp1 => Some(KeyCode::Digit1),
            Keycode::Num2 | Keycode::Kp2 => Some(KeyCode::Digit2),
            Keycode::Num3 | Keycode::Kp3 => Some(KeyCode::Digit3),
            Keycode::Num4 | Keycode::Kp4 => Some(KeyCode::Digit4),
            Keycode::Num5 | Keycode::Kp5 => Some(KeyCode::Digit5),
            Keycode::Num6 | Keycode::Kp6 => Some(KeyCode::Digit6),
            Keycode::Num7 | Keycode::Kp7 => Some(KeyCode::Digit7),
            Keycode::Num8 | Keycode::Kp8 => Some(KeyCode::Digit8),
            Keycode::Num9 | Keycode::Kp9 => Some(KeyCode::Digit9),
            _ => None,
        },
        _ => None,
    }
}

pub const fn translate_mouse_button(button: MouseButton) -> Option<PointerButton> {
    match button {
        MouseButton::Left => Some(PointerButton::Primary),
        MouseButton::Right => Some(PointerButton::Secondary),
        MouseButton::Middle => Some(PointerButton::Middle),
        MouseButton::X1 => Some(PointerButton::Back),
        MouseButton::X2 => Some(PointerButton::Forward),
        MouseButton::Unknown => None,
    }
}

pub const fn translate_controller_button(button: Button) -> Option<KeyCode> {
    match button {
        Button::DPadUp => Some(KeyCode::Up),
        Button::DPadDown => Some(KeyCode::Down),
        Button::DPadLeft => Some(KeyCode::Left),
        Button::DPadRight => Some(KeyCode::Right),
        Button::A => Some(KeyCode::Ok),
        Button::B => Some(KeyCode::Back),
        Button::X => Some(KeyCode::PlayPause),
        Button::Y => Some(KeyCode::Search),
        Button::Start => Some(KeyCode::Menu),
        Button::Back => Some(KeyCode::Info),
        Button::Guide => Some(KeyCode::Home),
        Button::LeftShoulder => Some(KeyCode::Rewind),
        Button::RightShoulder => Some(KeyCode::FastForward),
        Button::LeftStick => Some(KeyCode::Red),
        Button::RightStick => Some(KeyCode::Green),
        _ => None,
    }
}

pub fn scale_window_point_to_canvas(x: i32, y: i32, window_size: (u32, u32)) -> (f32, f32) {
    let w = (window_size.0.max(1)) as f32;
    let h = (window_size.1.max(1)) as f32;
    let cx = ((x as f32) / w * LOGICAL_CANVAS_WIDTH_F32).clamp(0.0, LOGICAL_CANVAS_WIDTH_F32);
    let cy = ((y as f32) / h * LOGICAL_CANVAS_HEIGHT_F32).clamp(0.0, LOGICAL_CANVAS_HEIGHT_F32);
    (cx, cy)
}

pub fn scale_window_delta_to_canvas(dx: i32, dy: i32, window_size: (u32, u32)) -> (f32, f32) {
    let w = (window_size.0.max(1)) as f32;
    let h = (window_size.1.max(1)) as f32;
    (
        (dx as f32) / w * LOGICAL_CANVAS_WIDTH_F32,
        (dy as f32) / h * LOGICAL_CANVAS_HEIGHT_F32,
    )
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use beroe_backend::{InputEvent, KeyCode, PointerButton};
    use sdl2::controller::{Axis, Button};
    use sdl2::event::{Event, WindowEvent};
    use sdl2::keyboard::{Keycode, Mod};
    use sdl2::mouse::{MouseButton, MouseWheelDirection};

    use super::{
        scale_window_point_to_canvas, translate_controller_button, translate_keyboard_key,
        translate_mouse_button, DesktopInputTranslator,
    };

    #[test]
    fn keyboard_mapping_respects_fullscreen_modifiers_and_text_input_mode() {
        let cases = [
            (
                Keycode::F11,
                Mod::NOMOD,
                false,
                Some(KeyCode::ToggleFullscreen),
            ),
            (
                Keycode::Return,
                Mod::LALTMOD,
                true,
                Some(KeyCode::ToggleFullscreen),
            ),
            (Keycode::Left, Mod::LALTMOD, false, Some(KeyCode::Back)),
            (Keycode::F, Mod::LCTRLMOD, true, Some(KeyCode::Search)),
            (Keycode::End, Mod::NOMOD, false, Some(KeyCode::End)),
            (Keycode::AudioMute, Mod::NOMOD, true, Some(KeyCode::Mute)),
            (
                Keycode::VolumeUp,
                Mod::NOMOD,
                false,
                Some(KeyCode::VolumeUp),
            ),
            (Keycode::K, Mod::NOMOD, false, Some(KeyCode::PlayPause)),
            (Keycode::K, Mod::NOMOD, true, None),
            (Keycode::Num5, Mod::NOMOD, false, Some(KeyCode::Digit5)),
            (Keycode::F1, Mod::NOMOD, true, Some(KeyCode::Red)),
            (Keycode::F2, Mod::NOMOD, true, Some(KeyCode::Green)),
            (Keycode::F3, Mod::NOMOD, true, Some(KeyCode::Yellow)),
            (Keycode::F4, Mod::NOMOD, true, Some(KeyCode::Blue)),
            (Keycode::F5, Mod::NOMOD, true, Some(KeyCode::Play)),
            (Keycode::Pause, Mod::NOMOD, true, Some(KeyCode::Pause)),
            (Keycode::F6, Mod::NOMOD, true, Some(KeyCode::Stop)),
            (Keycode::J, Mod::NOMOD, false, Some(KeyCode::Rewind)),
            (Keycode::L, Mod::NOMOD, false, Some(KeyCode::FastForward)),
            (Keycode::F7, Mod::NOMOD, true, Some(KeyCode::Subtitles)),
            (Keycode::F8, Mod::NOMOD, true, Some(KeyCode::Info)),
            (Keycode::F9, Mod::NOMOD, true, Some(KeyCode::ChannelDown)),
            (Keycode::F10, Mod::NOMOD, true, Some(KeyCode::ChannelUp)),
        ];
        for (kc, m, text, expected) in cases {
            assert_eq!(translate_keyboard_key(kc, m, text), expected);
        }
    }

    #[test]
    fn mouse_and_controller_mappings_cover_all_tv_actions() {
        assert_eq!(
            translate_mouse_button(MouseButton::Left),
            Some(PointerButton::Primary)
        );
        assert_eq!(
            translate_mouse_button(MouseButton::X1),
            Some(PointerButton::Back)
        );
        assert_eq!(translate_controller_button(Button::A), Some(KeyCode::Ok));
        assert_eq!(translate_controller_button(Button::B), Some(KeyCode::Back));
        assert_eq!(
            translate_controller_button(Button::DPadRight),
            Some(KeyCode::Right)
        );
    }

    #[test]
    fn canvas_scaling_maps_720p_window_center_to_1080p_center() {
        let (cx, cy) = scale_window_point_to_canvas(640, 360, (1280, 720));
        assert!((cx - 960.0).abs() < 1e-3);
        assert!((cy - 540.0).abs() < 1e-3);
    }

    #[test]
    fn multi_gamepad_stick_tracking_isolates_controllers_and_cleans_up_on_unplug() {
        let mut translator = DesktopInputTranslator::new((1280, 720), (2560, 1440));
        let mut events = Vec::new();

        for (ts, which, value) in [(1, 1, 24_000), (2, 2, 150), (3, 1, 12_500)] {
            translator.translate_event(
                &Event::ControllerAxisMotion {
                    timestamp: ts,
                    which,
                    axis: Axis::LeftX,
                    value,
                },
                None,
                None,
                &mut events,
            );
        }
        translator.translate_event(
            &Event::ControllerDeviceRemoved {
                timestamp: 4,
                which: 1,
            },
            None,
            None,
            &mut events,
        );
        translator.tick(Duration::from_secs(1), &mut events);

        assert_eq!(
            events,
            vec![
                InputEvent::KeyDown {
                    key: KeyCode::Right,
                    repeat: false,
                },
                InputEvent::KeyUp {
                    key: KeyCode::Right,
                },
            ]
        );
    }

    #[test]
    fn click_and_wheel_wake_cursor_idle_timer_and_preserve_natural_scroll_sign() {
        let mut translator = DesktopInputTranslator::new((1280, 720), (1280, 720));
        let mut events = Vec::new();

        translator.translate_event(
            &Event::MouseButtonDown {
                timestamp: 1,
                window_id: 1,
                which: 0,
                mouse_btn: MouseButton::Left,
                clicks: 1,
                x: 320,
                y: 180,
            },
            None,
            None,
            &mut events,
        );
        assert!(translator.is_cursor_visible());
        translator.tick(Duration::from_millis(3100), &mut events);
        assert!(!translator.is_cursor_visible());
        assert!(events.contains(&InputEvent::PointerHidden));

        events.clear();
        translator.translate_event(
            &Event::MouseWheel {
                timestamp: 2,
                window_id: 1,
                which: 0,
                x: 0,
                y: -1,
                direction: MouseWheelDirection::Flipped,
                precise_x: 0.0,
                precise_y: -1.5,
                mouse_x: 640,
                mouse_y: 360,
            },
            None,
            None,
            &mut events,
        );
        assert!(translator.is_cursor_visible());
        assert_eq!(
            events,
            vec![InputEvent::PointerWheel {
                x: 960.0,
                y: 540.0,
                delta_x: 0.0,
                delta_y: -1.5,
            }]
        );
    }

    #[test]
    fn window_focus_is_separated_from_app_visibility_and_text_input_is_gated() {
        let mut translator = DesktopInputTranslator::new((1280, 720), (1280, 720));
        let mut events = Vec::new();

        for ev in [
            Event::Window {
                timestamp: 1,
                window_id: 1,
                win_event: WindowEvent::FocusLost,
            },
            Event::Window {
                timestamp: 2,
                window_id: 1,
                win_event: WindowEvent::Hidden,
            },
            Event::TextInput {
                timestamp: 3,
                window_id: 1,
                text: "/".to_string(),
            },
        ] {
            translator.translate_event(&ev, None, None, &mut events);
        }
        translator.set_text_input_active(true);
        translator.translate_event(
            &Event::TextInput {
                timestamp: 4,
                window_id: 1,
                text: "lain".to_string(),
            },
            None,
            None,
            &mut events,
        );

        assert_eq!(
            events,
            vec![
                InputEvent::FocusChanged { focused: false },
                InputEvent::AppVisibilityChanged { visible: false },
                InputEvent::TextInput {
                    text: "lain".to_string(),
                },
            ]
        );
    }
}
