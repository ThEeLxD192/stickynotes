//! EGUI view manager implementation
//!
//! This module provides a ViewManager-based approach to handling EGUI surfaces
//! following the pattern from single_color.rs

use crate::wayland::Application;
use crate::wayland::EguiWgpuRenderer;
use crate::wayland::FrameScheduler;
use crate::wayland::Kind;
use crate::wayland::WaylandEvent;
use crate::wayland::WaylandToEguiInput;
use crate::wayland::egui_to_cursor_shape;
use egui::Context;
use log::trace;
use smithay_client_toolkit::compositor::FrameCallbackData;
use smithay_client_toolkit::reexports::csd_frame::WindowState;
use smithay_client_toolkit::seat::keyboard::KeyEvent;
use smithay_client_toolkit::seat::keyboard::Modifiers as WaylandModifiers;
use smithay_client_toolkit::seat::pointer::PointerEvent;
use smithay_client_toolkit::seat::pointer::PointerEventKind;
use std::num::NonZero;
use std::ops::Deref;
use std::ops::DerefMut;
use std::time::Duration;
use std::time::Instant;
use wayland_client::Proxy;
use wayland_client::protocol::wl_output::WlOutput;
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_protocols::wp::viewporter::client::wp_viewport::WpViewport;

/// Frame rate until the monitor is known, or if it reports none.
const DEFAULT_REFRESH: f32 = 60.0;
const MIN_REFRESH: f32 = 20.0;
const MAX_REFRESH: f32 = 500.0;

/// Surface-specific EGUI state
pub struct EguiSurfaceState<T: Into<Kind> + Clone> {
    viewport: Option<WpViewport>,
    t: T,
    kind: Kind,
    // renderer: EguiWgpuRendererThread, // for async rendering thread
    renderer: EguiWgpuRenderer, // surface can be suspended via renderer.suspend()
    input_state: WaylandToEguiInput,
    init_width: u32,
    init_height: u32,
    width: u32,  // WGPU Surface width in logical pixels
    height: u32, // WGPU Surface height in logical pixels
    scale_factor: i32,
    suspended: bool,
    last_fulloutput: Option<egui::FullOutput>,
    last_ime_output: Option<egui::output::IMEOutput>,
    frame_timings: Option<(Instant, Instant)>,
    has_keyboard_focus: bool,
    /// The pointer is over this surface: only then is its cursor ours to set.
    pointer_inside: bool,
    /// The cursor last set while the pointer is inside (`None`: set it again).
    cursor_sent: Option<egui::CursorIcon>,
    /// Monitors the surface is on: it draws at the fastest one's refresh
    /// rate (a fixed 60 looks choppy on a 144 or 240 Hz monitor).
    outputs: Vec<WlOutput>,
    egui_context: Context,
    frame_scheduler: FrameScheduler,
}

impl<T: Into<Kind> + Clone> EguiSurfaceState<T> {
    pub fn new(app: &Application, t: T, width: u32, height: u32) -> Self {
        let kind = t.clone().into();
        let wl_surface = kind.get_wl_surface();
        let egui_context = Context::default();
        let renderer = EguiWgpuRenderer::new(&egui_context, wl_surface, &app.conn, &app.gpu);
        let input_state = WaylandToEguiInput::new();
        let emitter = app.get_event_emitter();
        let wl_surface_clone = wl_surface.clone();
        let frame_scheduler = FrameScheduler::new(move || {
            // Note: Using wl_surface.frame(), wl_surface.commit(), conn.flush()
            // caused crashes with WGPU handling, so I created a way to emit Frame
            // event without Wayland dispatching.
            emitter.emit_events(vec![crate::wayland::WaylandEvent::Frame(
                wl_surface_clone.clone(),
                0,
            )]);
        });
        let frame_scheduler_fn = frame_scheduler.create_scheduler();
        egui_context.set_request_repaint_callback(move |i| {
            frame_scheduler_fn(i.delay);
        });

        Self {
            viewport: None,
            t,
            kind,
            renderer,
            input_state,
            init_height: height,
            init_width: width,
            width,
            height,
            scale_factor: 1,
            suspended: false,
            last_fulloutput: None,
            last_ime_output: None,
            frame_timings: None,
            has_keyboard_focus: false,
            pointer_inside: false,
            cursor_sent: None,
            outputs: Vec::new(),
            egui_context,
            frame_scheduler,
        }
    }

    pub fn get_content(&self) -> &T {
        &self.t
    }

    /// The egui context drawing this surface.
    pub fn context(&self) -> &Context {
        &self.egui_context
    }

    /// Whether the surface is (partly) on `output`.
    pub fn is_on(&self, output: &WlOutput) -> bool {
        self.outputs.contains(output)
    }

    /// Whether `surface` is the one this state draws.
    pub fn is_surface(&self, surface: &WlSurface) -> bool {
        surface.id() == self.wl_surface().id()
    }

    fn wl_surface(&self) -> &WlSurface {
        self.kind.get_wl_surface()
    }

    // pub fn get_kind(&self) -> &Kind {
    //     &self.kind
    // }

    // pub fn contains<V: Into<Kind>>(&self, other: V) -> bool {
    //     self.kind == other.into()
    // }

    fn configure(
        &mut self,
        app: &Application,
        width: u32,
        height: u32,
        window_state: Option<WindowState>,
    ) {
        let was_suspended = self.suspended;
        log::trace!("configure {:?}: {width}x{height}", self.wl_surface().id());
        self.resize_viewport(app, width, height);
        self.width = width.max(1);
        self.height = height.max(1);
        self.input_state.set_screen_size(self.width, self.height);
        self.suspended = window_state.is_some_and(|state| state.contains(WindowState::SUSPENDED));

        if self.suspended && !was_suspended {
            // Surface just got suspended — destroy the WGPU surface to free GPU
            // resources. Device, queue, and egui renderer are kept to preserve
            // texture state (EGUI doesn't handle renderer recreate well).
            trace!(
                "[EGUI] Suspending renderer for surface {:?}",
                self.wl_surface().id()
            );
            self.renderer.suspend();
        } else if !self.suspended && was_suspended {
            // Surface just got resumed — recreate the WGPU surface
            trace!(
                "[EGUI] Resuming renderer for surface {:?}",
                self.wl_surface().id()
            );
            self.renderer.resume();
        }

        self.update_refresh(app);
    }

    /// Paces frames to the refresh rate of the monitors the surface is on.
    fn update_refresh(&mut self, app: &Application) {
        let refresh = self
            .outputs
            .iter()
            .filter_map(|output| app.output_state.info(output))
            .filter_map(|info| info.modes.iter().find(|m| m.current).map(|m| m.refresh_rate))
            .max()
            // In mHz; a broken value falls back to the default.
            .map(|mhz| mhz as f32 / 1000.0)
            .filter(|hz| (MIN_REFRESH..=MAX_REFRESH).contains(hz))
            .unwrap_or(DEFAULT_REFRESH);
        self.input_state.set_refresh(refresh);
        self.frame_scheduler.set_fps_target(if self.suspended { 0.05 } else { refresh });
    }

    fn resize_viewport(&mut self, app: &Application, width: u32, height: u32) {
        let wl_surface = self.wl_surface().clone();
        let viewport = self.viewport.get_or_insert_with(|| {
            trace!("[EGUI] Creating viewport for surface {:?}", wl_surface.id());
            app.viewporter
                .get()
                .expect("wp_viewporter not available")
                .get_viewport(&wl_surface, &app.qh, ())
        });

        viewport.set_destination(width as i32, height as i32);
    }

    fn handle_pointer_event(&mut self, event: &PointerEvent) {
        self.input_state.handle_pointer_event(event);
    }

    fn handle_keyboard_enter(&mut self) {
        self.input_state.handle_keyboard_enter();
    }

    fn handle_keyboard_leave(&mut self) {
        self.input_state.handle_keyboard_leave();
    }

    fn handle_keyboard_event(&mut self, event: &KeyEvent, pressed: bool, repeat: bool) {
        self.input_state
            .handle_keyboard_event(event, pressed, repeat);
    }

    fn update_modifiers(&mut self, modifiers: &WaylandModifiers) {
        self.input_state.update_modifiers(modifiers);
    }

    fn scale_factor_changed(&mut self, new_factor: i32) {
        self.wl_surface().set_buffer_scale(new_factor);
        let factor = new_factor.max(1);
        if factor == self.scale_factor {
            return;
        }
        self.scale_factor = factor;
    }

    /// Request a frame via dispatching
    ///
    /// Strictly this wouldn't be necessary, as
    /// `egui_frame_scheduler.schedule_frame` could be used. However, this
    /// method can be used to break the FPS limit, and I wanted to break it
    /// for the window resizing events at least for now.
    fn request_dispatch_frame(&mut self, app: &mut Application) {
        self.wl_surface()
            .frame(&app.qh, FrameCallbackData(self.wl_surface().clone()));
        self.wl_surface().commit();
        // A full socket buffer goes out on the next flush; a lost connection
        // is noticed by the reader thread, which ends the app saving. A
        // panic here would end it without saving.
        if let Err(e) = app.conn.flush() {
            log::debug!("flush: {e}");
        }
    }

    /// Request a frame via Frame scheduler
    pub fn request_frame(&mut self) {
        self.frame_scheduler.schedule_frame(Duration::ZERO);
    }

    /// Process EGUI frame (layout, input) without GPU rendering
    /// This is cheap and can be called frequently
    fn process_egui_frame(&mut self, ui: &mut impl FnMut(&mut egui::Ui)) {
        let raw_input = self.input_state.take_raw_input();
        self.egui_context
            .set_pixels_per_point(self.physical_scale() as f32);
        let full_output = self.egui_context.run_ui(raw_input, ui);
        for command in &full_output.platform_output.commands {
            self.input_state.handle_output_command(command);
        }
        if let Some(last_fulloutput) = &mut self.last_fulloutput {
            last_fulloutput.append(full_output);
        } else {
            self.last_fulloutput = Some(full_output);
        }
    }

    /// Render the last processed EGUI frame to WGPU
    /// Only call this when necessary (e.g., on frame callback or when content
    /// changed)
    fn render_to_wgpu(&mut self, full_output: egui::FullOutput) {
        let width = self.width.saturating_mul(self.physical_scale());
        let height = self.height.saturating_mul(self.physical_scale());
        let pixels_per_point = self.physical_scale() as f32;

        self.renderer
            .render_to_wgpu(full_output, width, height, pixels_per_point);

        // Update frame timings
        let now = Instant::now();
        let old = self
            .frame_timings
            .as_ref()
            .map(|(_, end)| *end)
            .unwrap_or(now);
        self.frame_timings = Some((old, now));
    }

    /// Full render of EGUI frame (layout, input + GPU rendering)
    fn render(&mut self, ui: &mut impl FnMut(&mut egui::Ui)) {
        self.process_egui_frame(ui);
        self.present();
    }

    /// Draws the frames processed since the last one.
    fn present(&mut self) {
        if self.suspended {
            trace!(
                "[EGUI] Skipping rendering for suspended surface {:?}",
                self.wl_surface().id()
            );
            return;
        }

        if let Some(full_output) = self.last_fulloutput.take() {
            self.render_to_wgpu(full_output);
        }
    }

    /// Shows egui's cursor for the pointer, if it is over this surface and
    /// the cursor changed.
    fn update_cursor(&mut self, app: &mut Application) {
        if !self.pointer_inside {
            return;
        }
        let Some(icon) = self.last_fulloutput.as_ref().map(|o| o.platform_output.cursor_icon) else {
            return;
        };
        if self.cursor_sent != Some(icon) {
            self.cursor_sent = Some(icon);
            app.set_cursor(egui_to_cursor_shape(icon));
        }
    }

    fn physical_scale(&self) -> u32 {
        self.scale_factor.max(1) as u32
    }

    /// Send cursor position to Wayland
    fn sync_text_input_cursor(&mut self, app: &Application) {
        let new_ime = self
            .last_fulloutput
            .as_ref()
            .and_then(|o| o.platform_output.ime);

        if new_ime != self.last_ime_output {
            trace!(
                "[IME] IME output changed: {:?} -> {:?}",
                self.last_ime_output, new_ime
            );
            self.last_ime_output = new_ime;

            match new_ime {
                Some(ime) => {
                    if let Some(ti) = &app.text_input {
                        trace!(
                            "[IME] Activating Text Input with cursor rect: {:?}",
                            ime.cursor_rect
                        );
                        ti.enable();
                        ti.set_cursor_rectangle(
                            ime.cursor_rect.min.x as i32,
                            ime.cursor_rect.min.y as i32,
                            ime.cursor_rect.width() as i32,
                            ime.cursor_rect.height() as i32,
                        );
                        ti.commit();
                    }
                }
                None => {
                    if let Some(ti) = &app.text_input {
                        trace!("[IME] Deactivating Text Input");
                        ti.disable();
                        ti.commit();
                    }
                }
            }
        }
    }

    /// Get the last frame timings (previous frame time, current frame time)
    pub fn get_frame_timings(&self) -> Option<(Instant, Instant)> {
        self.frame_timings
    }

    /// Get FPS of last two frames
    ///
    /// EGUI is immediate mode GUI, this means it easier to show historical FPS,
    /// as most of the time it could be zero.
    pub fn get_fps(&self) -> f32 {
        if let Some((prev_frame, next_frame)) = &self.frame_timings {
            let frame_time = next_frame.duration_since(*prev_frame).as_secs_f32();
            if frame_time > 0.0 {
                return 1.0 / frame_time;
            }
        }
        0.0
    }

    /// Handle Wayland events and update surfaces accordingly
    /// Returns an optional cursor shape change
    pub fn handle_events(
        &mut self,
        app: &mut Application,
        events: &[WaylandEvent],
        ui: &mut impl FnMut(&mut egui::Ui),
    ) {
        for event in events {
            if let Some(surface) = event.get_wl_surface()
                && surface.id() != self.wl_surface().id() {
                    continue;
                }
            match event {
                WaylandEvent::WindowConfigure(_, configure) => {
                    let width = configure
                        .new_size
                        .0
                        .unwrap_or_else(|| NonZero::new(self.init_width).unwrap())
                        .get();
                    let height = configure
                        .new_size
                        .1
                        .unwrap_or_else(|| NonZero::new(self.init_height).unwrap())
                        .get();

                    self.configure(app, width, height, Some(configure.state));
                    self.render(ui);
                    self.request_dispatch_frame(app);
                }
                WaylandEvent::LayerShellConfigure(_, config) => {
                    let width = config.new_size.0;
                    let height = config.new_size.1;

                    self.configure(app, width, height, None);
                    self.render(ui);
                    self.request_dispatch_frame(app);
                }
                WaylandEvent::PopupConfigure(_, config) => {
                    let width = config.width as u32;
                    let height = config.height as u32;

                    self.configure(app, width, height, None);
                    self.render(ui);
                    self.request_dispatch_frame(app);
                }
                WaylandEvent::SurfaceEnteredOutput(_, output) => {
                    if !self.outputs.contains(output) {
                        self.outputs.push(output.clone());
                    }
                    self.update_refresh(app);
                }
                WaylandEvent::SurfaceLeftOutput(_, output) => {
                    self.outputs.retain(|o| o != output);
                    self.update_refresh(app);
                }
                // A monitor changed mode (its refresh rate may be new).
                WaylandEvent::OutputUpdated(_) => self.update_refresh(app),
                WaylandEvent::Frame(_, _) => {
                    self.process_egui_frame(ui);
                    self.update_cursor(app);
                    self.sync_text_input_cursor(app);
                    self.present();
                }
                WaylandEvent::ScaleFactorChanged(_, factor) => {
                    self.scale_factor_changed(*factor);
                    self.process_egui_frame(ui);
                    self.sync_text_input_cursor(app);
                    self.request_frame();
                }
                WaylandEvent::PointerEvent((surface, position, event_kind)) => {
                    self.handle_pointer_event(&PointerEvent {
                        surface: surface.clone(),
                        position: *position,
                        kind: event_kind.clone(),
                    });
                    match event_kind {
                        PointerEventKind::Enter { .. } => {
                            self.pointer_inside = true;
                            // Entering resets the cursor: set it again.
                            self.cursor_sent = None;
                        }
                        PointerEventKind::Leave { .. } => self.pointer_inside = false,
                        _ => {}
                    }
                    if matches!(event_kind, PointerEventKind::Motion { .. } | PointerEventKind::Axis { .. }) {
                        // These come by the hundred per second (as fast as
                        // the mouse reports): egui sees them all in the next
                        // frame instead of running once for each.
                        self.request_frame();
                    } else {
                        self.process_egui_frame(ui);
                        self.update_cursor(app);
                        self.sync_text_input_cursor(app);
                    }
                }
                WaylandEvent::KeyboardEnter(_, _serials, _keysyms) => {
                    self.handle_keyboard_enter();
                    self.has_keyboard_focus = true;
                    self.process_egui_frame(ui);
                    self.sync_text_input_cursor(app);
                }
                WaylandEvent::KeyboardLeave(_) => {
                    self.handle_keyboard_leave();
                    self.has_keyboard_focus = false;
                    self.process_egui_frame(ui);
                    self.sync_text_input_cursor(app);
                }
                WaylandEvent::KeyPress(key_event) => {
                    if self.has_keyboard_focus {
                        self.handle_keyboard_event(key_event, true, false);
                        self.process_egui_frame(ui);
                        self.sync_text_input_cursor(app);
                    }
                }
                WaylandEvent::KeyRelease(key_event) => {
                    if self.has_keyboard_focus {
                        self.handle_keyboard_event(key_event, false, false);
                        self.process_egui_frame(ui);
                        self.sync_text_input_cursor(app);
                    }
                }
                WaylandEvent::KeyRepeat(key_event) => {
                    if self.has_keyboard_focus {
                        self.handle_keyboard_event(key_event, true, true);
                        self.process_egui_frame(ui);
                        self.sync_text_input_cursor(app);
                    }
                }
                WaylandEvent::ModifiersChanged(modifiers) => {
                    self.update_modifiers(modifiers);
                    self.process_egui_frame(ui);
                    self.sync_text_input_cursor(app);

                    // Note: EGUI Doesn't have Event::ModifiersChanged, so we need to
                    // request a frame manually here. There doesn't appear to be a way to determine
                    // when modifiers change, but rather if they are pressed or not.
                    //
                    // Same problem in winit implementation:
                    //
                    // https://github.com/emilk/egui/blob/fa78d25564a5dbcb546ff6db0a9e14cb603ba03b/crates/egui-winit/src/lib.rs#L443-L465
                    //
                    // It doesn't call on_keyboard_input, it just updates state of modifiers without
                    // emitting events.
                    self.request_frame();
                }
                WaylandEvent::ImeEnter(surface) => {
                    trace!("[IME] ImeEnter for surface {:?}", surface.id());
                    self.input_state.handle_ime_enter();
                    self.process_egui_frame(ui);
                }
                WaylandEvent::ImeLeave(surface) => {
                    trace!("[IME] ImeLeave for surface {:?}", surface.id());
                    self.input_state.handle_ime_leave();
                    self.process_egui_frame(ui);
                }
                WaylandEvent::ImeCommitString(text) => {
                    trace!("[IME] ImeCommitString buffered: {:?}", text);
                    self.input_state
                        .handle_ime_commit(text.as_ref().unwrap_or(&"".to_string()));
                    self.process_egui_frame(ui);
                    self.sync_text_input_cursor(app);
                }
                WaylandEvent::ImePreeditString(text, cursor_begin, cursor_end) => {
                    trace!("[IME] ImePreeditString buffered: {:?}", text);
                    self.input_state.handle_ime_preedit_string(
                        text.as_ref().unwrap_or(&"".to_string()),
                        *cursor_begin,
                        *cursor_end,
                    );
                    self.process_egui_frame(ui);
                    self.sync_text_input_cursor(app);
                }
                WaylandEvent::ImeDeleteSurroundingText(before_length, after_length) => {
                    trace!(
                        "[IME] ImeDeleteSurroundingText buffered: before={}, after={}",
                        before_length, after_length
                    );
                    // EGUI Really doesn't have this
                }
                WaylandEvent::ImeDone(_serial) => {
                    // It doesn't seem to need this?
                }
                WaylandEvent::DndEnter(_, x, y) | WaylandEvent::DndMotion(_, x, y) => {
                    self.input_state.handle_dnd_motion(*x, *y);
                    self.process_egui_frame(ui);
                    self.request_frame();
                }
                WaylandEvent::DndLeave(_) => {
                    self.input_state.handle_dnd_leave();
                    self.process_egui_frame(ui);
                    self.request_frame();
                }
                WaylandEvent::PasteText(_, pasted) => {
                    remember_pasted(&self.egui_context, pasted.clone());
                    self.input_state.handle_paste_text(pasted.text.clone());
                    self.process_egui_frame(ui);
                    self.request_frame();
                }
                WaylandEvent::DndDrop(_, uri_list) => {
                    self.egui_context
                        .data_mut(|d| d.insert_temp(dropped_uri_list_id(), uri_list.clone()));
                    self.process_egui_frame(ui);
                    self.request_frame();
                }
                _ => {}
            }
        }

        // Clipboard work the frames above asked for.
        if let Some(text) = self.input_state.take_copied_text() {
            app.set_clipboard_text(text);
        }
        if let Some(plain) = self.input_state.take_paste_request() {
            app.request_paste(self.wl_surface().clone(), plain);
        }
    }
}

fn pasted_id() -> egui::Id {
    egui::Id::unique("wayland-pasted")
}

/// Keeps what a paste brings for the frame its text arrives in.
pub fn remember_pasted(ctx: &Context, pasted: crate::wayland::Pasted) {
    ctx.data_mut(|d| d.insert_temp(pasted_id(), pasted));
}

/// What the paste whose text is in this frame's input brings.
pub fn take_pasted(ctx: &Context) -> Option<crate::wayland::Pasted> {
    ctx.data_mut(|d| d.remove_temp(pasted_id()))
}

fn dropped_uri_list_id() -> egui::Id {
    egui::Id::unique("wayland-dropped-uri-list")
}

/// Files dropped on the surface since the last call, as a `text/uri-list`.
pub fn take_dropped_uri_list(ctx: &Context) -> Option<String> {
    ctx.data_mut(|d| d.remove_temp::<String>(dropped_uri_list_id()))
}

impl<T: Into<Kind> + Clone> Deref for EguiSurfaceState<T> {
    type Target = T;

    fn deref(&self) -> &Self::Target {
        &self.t
    }
}

impl<T: Into<Kind> + Clone> DerefMut for EguiSurfaceState<T> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.t
    }
}

/// Helper trait to allow calling `contains` on `Option<EguiSurfaceState<T>>`
pub trait OptionEguiSurfaceStateExt<T: Into<Kind> + Clone> {
    // fn contains<V: Into<Kind>>(&self, other: V) -> bool;

    fn handle_events(
        &mut self,
        app: &mut Application,
        events: &[WaylandEvent],
        ui: &mut impl FnMut(&mut egui::Ui),
    ) -> ();
}

impl<T: Into<Kind> + Clone> OptionEguiSurfaceStateExt<T> for Option<EguiSurfaceState<T>> {
    // fn contains<V: Into<Kind>>(&self, other: V) -> bool {
    //     self.as_ref().map_or(false, |s| s.contains(other))
    // }

    fn handle_events(
        &mut self,
        app: &mut Application,
        events: &[WaylandEvent],
        ui: &mut impl FnMut(&mut egui::Ui),
    ) {
        if let Some(surface_state) = self {
            surface_state.handle_events(app, events, ui);
        }
    }
}
