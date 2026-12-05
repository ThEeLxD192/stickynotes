//! EGUI view manager implementation
//!
//! This module provides a ViewManager-based approach to handling EGUI surfaces
//! following the pattern from single_color.rs

use egui::Event;
use egui::ImeEvent;
use egui::Key;
use egui::Modifiers as EguiModifiers;
use egui::PointerButton;
use egui::Pos2;
use egui::RawInput;
use log::trace;
use smithay_client_toolkit::seat::keyboard::KeyEvent;
use smithay_client_toolkit::seat::keyboard::Keysym;
use smithay_client_toolkit::seat::keyboard::Modifiers as WaylandModifiers;
use smithay_client_toolkit::seat::pointer::AxisScroll;
use smithay_client_toolkit::seat::pointer::PointerEvent;
use smithay_client_toolkit::seat::pointer::PointerEventKind;
use std::time::Instant;
use wayland_client::protocol::wl_pointer::AxisSource;
use wayland_protocols::wp::cursor_shape::v1::client::wp_cursor_shape_device_v1::Shape;

/// Handles input events from Wayland and converts them to EGUI RawInput
pub struct WaylandToEguiInput {
    modifiers: EguiModifiers,
    pointer_pos: Pos2,
    events: Vec<Event>,
    screen_width: u32,
    screen_height: u32,
    start_time: Instant,
    /// The monitor's refresh rate: egui steps animations by its frame time.
    refresh: f32,
    /// Ctrl+V (`false`) or Ctrl+Shift+V (`true`, as plain text) was
    /// pressed: the clipboard must be read.
    paste_requested: Option<bool>,
    /// Text egui asked to copy.
    copied_text: Option<String>,
    last_key_utf8: Option<String>,
    has_keyboard_focus: bool,
    /// Files being dragged over the surface.
    hovered_files: Vec<egui::HoveredFile>,
}

impl WaylandToEguiInput {
    pub fn new() -> Self {
        Self {
            modifiers: EguiModifiers::default(),
            pointer_pos: Pos2::ZERO,
            events: Vec::new(),
            screen_width: 256,
            screen_height: 256,
            start_time: Instant::now(),
            refresh: 60.0,
            paste_requested: None,
            copied_text: None,
            last_key_utf8: None,
            has_keyboard_focus: false,
            hovered_files: Vec::new(),
        }
    }

    pub fn set_screen_size(&mut self, width: u32, height: u32) {
        self.screen_width = width;
        self.screen_height = height;
    }

    pub fn handle_pointer_event(&mut self, event: &PointerEvent) {
        match &event.kind {
            PointerEventKind::Enter { .. } => {}
            PointerEventKind::Leave { .. } => {
                self.events.push(Event::PointerGone);
            }
            PointerEventKind::Motion { .. } => {
                let (x, y) = event.position;
                self.pointer_pos = Pos2::new(x as f32, y as f32);
                self.events.push(Event::PointerMoved(self.pointer_pos));
            }
            PointerEventKind::Press { button, .. } => {
                if let Some(egui_button) = wayland_button_to_egui(*button) {
                    self.events.push(Event::PointerButton {
                        pos: self.pointer_pos,
                        button: egui_button,
                        pressed: true,
                        modifiers: self.modifiers,
                    });
                }
            }
            PointerEventKind::Release { button, .. } => {
                if let Some(egui_button) = wayland_button_to_egui(*button) {
                    self.events.push(Event::PointerButton {
                        pos: self.pointer_pos,
                        button: egui_button,
                        pressed: false,
                        modifiers: self.modifiers,
                    });
                }
            }
            PointerEventKind::Axis {
                horizontal,
                vertical,
                source,
                ..
            } => {
                if let Some(event) =
                    wayland_mouse_wheel_to_egui(horizontal, vertical, *source, self.modifiers)
                {
                    self.events.push(event);
                }
            }
        }
    }

    /// A drag with files moved over the surface (or entered it).
    pub fn handle_dnd_motion(&mut self, x: f64, y: f64) {
        if self.hovered_files.is_empty() {
            self.hovered_files.push(egui::HoveredFile {
                path: None,
                mime: "text/uri-list".to_owned(),
            });
        }
        self.pointer_pos = Pos2::new(x as f32, y as f32);
        self.events.push(Event::PointerMoved(self.pointer_pos));
    }

    pub fn handle_dnd_leave(&mut self) {
        self.hovered_files.clear();
    }

    pub fn handle_keyboard_enter(&mut self) {
        self.has_keyboard_focus = true;
        self.events.push(Event::WindowFocused(true));
    }

    pub fn handle_keyboard_leave(&mut self) {
        self.has_keyboard_focus = false;
        self.events.push(Event::WindowFocused(false));
    }

    pub fn handle_keyboard_event(&mut self, event: &KeyEvent, pressed: bool, is_repeat: bool) {
        if pressed && !is_repeat && self.modifiers.ctrl {
            let shift = self.modifiers.shift;
            // Lowercased: with Caps Lock on, Ctrl+C gives `C`. Copy and
            // cut not with Shift: Ctrl+Shift+X is strikethrough.
            match lowercase(event.keysym) {
                Keysym::c if !shift => self.events.push(Event::Copy),
                Keysym::x if !shift => self.events.push(Event::Cut),
                // Ctrl+Shift+V: as plain text.
                Keysym::v => self.paste_requested = Some(shift),
                _ => (),
            }
        }

        if let Some(key) = keysym_to_egui_key(event.keysym) {
            self.events.push(Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: is_repeat,
                modifiers: self.modifiers,
            });
        } else {
            trace!(
                "[INPUT] No EGUI key mapping for keysym: {:?}",
                event.keysym.raw()
            );
        }

        if pressed || is_repeat {
            let mut text = event.utf8.clone();
            if is_repeat && text.is_none() {
                text = self.last_key_utf8.clone();
            }
            if let Some(text) = text
                && !text.chars().any(|c| c.is_control()) {
                    self.events.push(Event::Text(text.clone()));
                }
        }

        if event.utf8.is_some() {
            self.last_key_utf8 = event.utf8.clone();
        }
    }

    pub fn update_modifiers(&mut self, wayland_mods: &WaylandModifiers) {
        self.modifiers = EguiModifiers {
            alt: wayland_mods.alt,
            ctrl: wayland_mods.ctrl,
            shift: wayland_mods.shift,
            mac_cmd: false,
            command: wayland_mods.ctrl,
        };
    }

    pub fn set_refresh(&mut self, hz: f32) {
        self.refresh = hz;
    }

    pub fn take_raw_input(&mut self) -> RawInput {
        let events = std::mem::take(&mut self.events);
        RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                Pos2::ZERO,
                egui::vec2(self.screen_width as f32, self.screen_height as f32),
            )),
            time: Some(self.start_time.elapsed().as_secs_f64()),
            predicted_dt: 1.0 / self.refresh,
            events,
            hovered_files: self.hovered_files.clone(),
            dropped_files: Vec::new(),
            focused: self.has_keyboard_focus,
            ..Default::default()
        }
    }

    pub fn handle_output_command(&mut self, output: &egui::OutputCommand) {
        match output {
            egui::OutputCommand::CopyText(text) => {
                self.copied_text = Some(text.clone());
            }
            egui::OutputCommand::CopyImage(_image) => {
                // Handle image copy if needed
                trace!("[INPUT] CopyImage command received (not implemented)");
                // TODO: Implement image copying to clipboard if required
            }
            egui::OutputCommand::TextSelectionSettled(str) => {
                trace!("[INPUT] TextSelectionSettled command received: {}", str);
            }
            egui::OutputCommand::OpenUrl(url) => {
                trace!("[INPUT] OpenUrl command received: {}", url.url);
            }
        }
    }

    pub fn take_paste_request(&mut self) -> Option<bool> {
        std::mem::take(&mut self.paste_requested)
    }

    pub fn take_copied_text(&mut self) -> Option<String> {
        self.copied_text.take()
    }

    pub fn handle_paste_text(&mut self, text: String) {
        self.events.push(Event::Paste(text));
    }

    pub fn handle_ime_enter(&mut self) {
        trace!("[INPUT] IME enabled");
        // ImeEvent::Enabled is deprecated and no longer used by egui
    }

    pub fn handle_ime_leave(&mut self) {
        trace!("[INPUT] IME disabled");
        // ImeEvent::Disabled is deprecated and no longer used by egui
    }

    pub fn handle_ime_commit(&mut self, text: &str) {
        trace!("[INPUT] Committing IME text: {}", text);
        self.events
            .push(Event::Ime(ImeEvent::Commit(text.to_string())));
    }

    pub fn handle_ime_preedit_string(&mut self, text: &str, _cursor_begin: i32, _cursor_end: i32) {
        trace!("[INPUT] IME preedit: {:?}", text);
        self.events.push(Event::Ime(ImeEvent::Preedit {
            text: text.to_string(),
            active_range_chars: None,
        }));
    }

    pub fn handle_ime_delete_surrounding_text(&mut self, before_length: u32, after_length: u32) {
        trace!(
            "[INPUT] IME delete surrounding text: before={} bytes, after={} bytes",
            before_length, after_length
        );
        // egui has no native DeleteSurroundingText event. Approximate with key
        // presses: divide byte counts by 3 (UTF-8 CJK chars are 3
        // bytes) to get character counts. (SLOP needs testing)

        // for _ in 0..before_length.div_ceil(3) {
        //     self.events.push(Event::Key {
        //         key: Key::Backspace,
        //         physical_key: None,
        //         pressed: true,
        //         repeat: false,
        //         modifiers: self.modifiers,
        //     });
        // }
        // for _ in 0..after_length.div_ceil(3) {
        //     self.events.push(Event::Key {
        //         key: Key::Delete,
        //         physical_key: None,
        //         pressed: true,
        //         repeat: false,
        //         modifiers: self.modifiers,
        //     });
        // }
    }
}

/// Converts a Wayland `wl_pointer.axis` event to an egui [`Event::MouseWheel`].
///
/// Returns `None` if the event contains no scroll delta and does not end a
/// gesture.
fn wayland_mouse_wheel_to_egui(
    horizontal: &AxisScroll,
    vertical: &AxisScroll,
    axis_source: Option<AxisSource>,
    modifiers: EguiModifiers,
) -> Option<Event> {
    // Wayland reports how the *view* moves (positive = down/right), while egui
    // reports how the *content* moves, so the sign is inverted.
    let (unit, delta) = if horizontal.value120 != 0 || vertical.value120 != 0 {
        // High-resolution wheel: 120 units per logical scroll step.
        (
            egui::MouseWheelUnit::Line,
            egui::vec2(
                horizontal.value120 as f32 / 120.0,
                vertical.value120 as f32 / 120.0,
            ),
        )
    } else if horizontal.discrete != 0 || vertical.discrete != 0 {
        // Deprecated discrete steps, still sent by older compositors.
        (
            egui::MouseWheelUnit::Line,
            egui::vec2(horizontal.discrete as f32, vertical.discrete as f32),
        )
    } else {
        // Continuous scrolling (touchpads), already in surface-local points.
        (
            egui::MouseWheelUnit::Point,
            egui::vec2(horizontal.absolute as f32, vertical.absolute as f32),
        )
    };
    let delta = -delta;

    let source = match (axis_source, unit) {
        (Some(AxisSource::Wheel | AxisSource::WheelTilt), _) => egui::MouseWheelSource::Wheel,
        (Some(AxisSource::Finger), _) => egui::MouseWheelSource::Trackpad,
        (_, egui::MouseWheelUnit::Line) => egui::MouseWheelSource::Wheel,
        _ => egui::MouseWheelSource::Unknown,
    };

    // `stop` ends a continuous scroll. Regular scroll events must use
    // `TouchPhase::Move`: egui discards the delta of a `TouchPhase::End`.
    let phase = if horizontal.stop || vertical.stop {
        egui::TouchPhase::End
    } else {
        egui::TouchPhase::Move
    };

    if delta == egui::Vec2::ZERO && phase != egui::TouchPhase::End {
        None
    } else {
        Some(Event::MouseWheel {
            unit,
            delta,
            phase,
            source,
            modifiers,
        })
    }
}

fn wayland_button_to_egui(button: u32) -> Option<PointerButton> {
    // Linux button codes (from linux/input-event-codes.h)
    match button {
        0x110 => Some(PointerButton::Primary),
        0x111 => Some(PointerButton::Secondary),
        0x112 => Some(PointerButton::Middle),
        _ => None,
    }
}

/// With Shift held or Caps Lock on the keysym is the uppercase letter
/// (Ctrl+Shift+Z gives `Z`); keys and shortcuts are case-less.
fn lowercase(keysym: Keysym) -> Keysym {
    match keysym.raw() {
        upper @ 0x41..=0x5a => Keysym::from(upper + 0x20),
        _ => keysym,
    }
}

fn keysym_to_egui_key(keysym: Keysym) -> Option<Key> {
    let keysym = lowercase(keysym);
    Some(match keysym {
        Keysym::ISO_Left_Tab => Key::Tab,
        // Commands:
        // The keypad's keys too (with Num Lock off they are arrows, Home...;
        // its Enter always is Enter): their text is a control character or
        // none, so without a key they would do nothing.
        Keysym::downarrow | Keysym::Down | Keysym::KP_Down => Key::ArrowDown,
        Keysym::leftarrow | Keysym::Left | Keysym::KP_Left => Key::ArrowLeft,
        Keysym::rightarrow | Keysym::Right | Keysym::KP_Right => Key::ArrowRight,
        Keysym::uparrow | Keysym::Up | Keysym::KP_Up => Key::ArrowUp,
        Keysym::Escape => Key::Escape,
        Keysym::Tab | Keysym::KP_Tab => Key::Tab,
        Keysym::BackSpace => Key::Backspace,
        Keysym::Return | Keysym::KP_Enter => Key::Enter,
        Keysym::Insert | Keysym::KP_Insert => Key::Insert,
        Keysym::Delete | Keysym::KP_Delete => Key::Delete,
        Keysym::Home | Keysym::KP_Home => Key::Home,
        Keysym::End | Keysym::KP_End => Key::End,
        Keysym::Prior | Keysym::KP_Prior => Key::PageUp,
        Keysym::Next | Keysym::KP_Next => Key::PageDown,
        // Punctuation:
        Keysym::space => Key::Space,
        Keysym::colon => Key::Colon,
        Keysym::comma => Key::Comma,
        Keysym::minus => Key::Minus,
        Keysym::period => Key::Period,
        Keysym::plus => Key::Plus,
        Keysym::equal => Key::Equals,
        Keysym::semicolon => Key::Semicolon,
        Keysym::bracketleft => Key::OpenBracket,
        Keysym::bracketright => Key::CloseBracket,
        Keysym::braceleft => Key::OpenCurlyBracket,
        Keysym::braceright => Key::CloseCurlyBracket,
        Keysym::grave => Key::Backtick,
        Keysym::backslash => Key::Backslash,
        Keysym::slash => Key::Slash,
        Keysym::bar => Key::Pipe,
        Keysym::question => Key::Questionmark,
        Keysym::exclam => Key::Exclamationmark,
        Keysym::apostrophe => Key::Quote,
        // Digits:
        Keysym::_0 => Key::Num0,
        Keysym::_1 => Key::Num1,
        Keysym::_2 => Key::Num2,
        Keysym::_3 => Key::Num3,
        Keysym::_4 => Key::Num4,
        Keysym::_5 => Key::Num5,
        Keysym::_6 => Key::Num6,
        Keysym::_7 => Key::Num7,
        Keysym::_8 => Key::Num8,
        Keysym::_9 => Key::Num9,
        // Letters:
        Keysym::a => Key::A,
        Keysym::b => Key::B,
        Keysym::c => Key::C,
        Keysym::d => Key::D,
        Keysym::e => Key::E,
        Keysym::f => Key::F,
        Keysym::g => Key::G,
        Keysym::h => Key::H,
        Keysym::i => Key::I,
        Keysym::j => Key::J,
        Keysym::k => Key::K,
        Keysym::l => Key::L,
        Keysym::m => Key::M,
        Keysym::n => Key::N,
        Keysym::o => Key::O,
        Keysym::p => Key::P,
        Keysym::q => Key::Q,
        Keysym::r => Key::R,
        Keysym::s => Key::S,
        Keysym::t => Key::T,
        Keysym::u => Key::U,
        Keysym::v => Key::V,
        Keysym::w => Key::W,
        Keysym::x => Key::X,
        Keysym::y => Key::Y,
        Keysym::z => Key::Z,
        // Function keys:
        Keysym::F1 => Key::F1,
        Keysym::F2 => Key::F2,
        Keysym::F3 => Key::F3,
        Keysym::F4 => Key::F4,
        Keysym::F5 => Key::F5,
        Keysym::F6 => Key::F6,
        Keysym::F7 => Key::F7,
        Keysym::F8 => Key::F8,
        Keysym::F9 => Key::F9,
        Keysym::F10 => Key::F10,
        Keysym::F11 => Key::F11,
        Keysym::F12 => Key::F12,
        Keysym::F13 => Key::F13,
        Keysym::F14 => Key::F14,
        Keysym::F15 => Key::F15,
        Keysym::F16 => Key::F16,
        Keysym::F17 => Key::F17,
        Keysym::F18 => Key::F18,
        Keysym::F19 => Key::F19,
        Keysym::F20 => Key::F20,
        Keysym::F21 => Key::F21,
        Keysym::F22 => Key::F22,
        Keysym::F23 => Key::F23,
        Keysym::F24 => Key::F24,
        Keysym::F25 => Key::F25,
        Keysym::F26 => Key::F26,
        Keysym::F27 => Key::F27,
        Keysym::F28 => Key::F28,
        Keysym::F29 => Key::F29,
        Keysym::F30 => Key::F30,
        Keysym::F31 => Key::F31,
        Keysym::F32 => Key::F32,
        Keysym::F33 => Key::F33,
        Keysym::F34 => Key::F34,
        Keysym::F35 => Key::F35,
        // Navigation keys:
        // Keysym::BrowserBack => Key::BrowserBack,
        _ => return None,
    })
}

pub fn egui_to_cursor_shape(cursor: egui::CursorIcon) -> Shape {
    use Shape as C;
    use egui::CursorIcon::*;

    match cursor {
        Default => C::Default,
        None => C::Default,
        ContextMenu => C::ContextMenu,
        Help => C::Help,
        PointingHand => C::Pointer,
        Progress => C::Progress,
        Wait => C::Wait,
        Cell => C::Cell,
        Crosshair => C::Crosshair,
        Text => C::Text,
        VerticalText => C::VerticalText,
        Alias => C::Alias,
        Copy => C::Copy,
        Move => C::Move,
        NoDrop => C::NoDrop,
        NotAllowed => C::NotAllowed,
        Grab => C::Grab,
        Grabbing => C::Grabbing,
        AllScroll => C::AllScroll,
        ResizeHorizontal => C::EwResize,
        ResizeNeSw => C::NeswResize,
        ResizeNwSe => C::NwseResize,
        ResizeVertical => C::NsResize,
        ResizeEast => C::EResize,
        ResizeSouthEast => C::SeResize,
        ResizeSouth => C::SResize,
        ResizeSouthWest => C::SwResize,
        ResizeWest => C::WResize,
        ResizeNorthWest => C::NwResize,
        ResizeNorth => C::NResize,
        ResizeNorthEast => C::NeResize,
        ResizeColumn => C::ColResize,
        ResizeRow => C::RowResize,
        ZoomIn => C::ZoomIn,
        ZoomOut => C::ZoomOut,
    }
}
