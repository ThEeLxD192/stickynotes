// use crate::wayland::LayerSurfaceContainer;
// use crate::wayland::PopupContainer;
// use crate::wayland::SubsurfaceContainer;
// use crate::wayland::WindowContainer;
use log::trace;
use smithay_client_toolkit::compositor::CompositorHandler;
use smithay_client_toolkit::compositor::CompositorState;
use smithay_client_toolkit::data_device_manager::DataDeviceManagerState;
use smithay_client_toolkit::data_device_manager::WritePipe;
use smithay_client_toolkit::data_device_manager::data_device::DataDevice;
use smithay_client_toolkit::data_device_manager::data_source::CopyPasteSource;
use smithay_client_toolkit::data_device_manager::data_device::DataDeviceHandler;
use smithay_client_toolkit::data_device_manager::data_offer::DataOfferHandler;
use smithay_client_toolkit::data_device_manager::data_offer::DragOffer;
use smithay_client_toolkit::data_device_manager::data_source::DataSourceHandler;
use smithay_client_toolkit::delegate_registry;
use smithay_client_toolkit::dispatch2::Dispatch2;
use smithay_client_toolkit::output::OutputHandler;
use smithay_client_toolkit::output::OutputState;
use smithay_client_toolkit::registry::ProvidesRegistryState;
use smithay_client_toolkit::registry::RegistryState;
use smithay_client_toolkit::registry::SimpleGlobal;
use smithay_client_toolkit::registry_handlers;
use smithay_client_toolkit::seat::Capability;
use smithay_client_toolkit::seat::SeatHandler;
use smithay_client_toolkit::seat::SeatState;
use smithay_client_toolkit::seat::keyboard::KeyEvent;
use smithay_client_toolkit::seat::keyboard::KeyboardHandler;
use smithay_client_toolkit::seat::keyboard::Keysym;
use smithay_client_toolkit::seat::pointer::PointerEvent;
use smithay_client_toolkit::seat::pointer::PointerEventKind;
use smithay_client_toolkit::seat::pointer::PointerHandler;
use smithay_client_toolkit::seat::pointer::cursor_shape::CursorShapeManager;
use smithay_client_toolkit::seat::relative_pointer::RelativeMotionEvent;
use smithay_client_toolkit::seat::relative_pointer::RelativePointerHandler;
use smithay_client_toolkit::seat::relative_pointer::RelativePointerState;
use wayland_protocols::wp::relative_pointer::zv1::client::zwp_relative_pointer_v1::ZwpRelativePointerV1;
use smithay_client_toolkit::shell::WaylandSurface;
use smithay_client_toolkit::shell::wlr_layer::LayerShell;
use smithay_client_toolkit::shell::wlr_layer::LayerShellHandler;
use smithay_client_toolkit::shell::wlr_layer::LayerSurface;
use smithay_client_toolkit::shell::wlr_layer::LayerSurfaceConfigure;
use smithay_client_toolkit::shell::xdg::XdgShell;
use smithay_client_toolkit::shell::xdg::popup::Popup;
use smithay_client_toolkit::shell::xdg::popup::PopupConfigure;
use smithay_client_toolkit::shell::xdg::popup::PopupHandler;
use smithay_client_toolkit::shell::xdg::window::Window;
use smithay_client_toolkit::shell::xdg::window::WindowConfigure;
use smithay_client_toolkit::shell::xdg::window::WindowHandler;
use smithay_client_toolkit::shm::Shm;
use smithay_client_toolkit::shm::ShmHandler;
use smithay_client_toolkit::subcompositor::SubcompositorState;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;
use std::thread::JoinHandle;
use wayland_backend::client::ObjectId;
use wayland_backend::client::WaylandError;
use wayland_client::Connection;
use wayland_client::Dispatch;
use wayland_client::EventQueue;
use wayland_client::Proxy;
use wayland_client::QueueHandle;
use wayland_client::globals::registry_queue_init;
use wayland_client::protocol::wl_data_device::WlDataDevice;
use wayland_client::protocol::wl_data_device_manager::DndAction;
use wayland_client::protocol::wl_data_source::WlDataSource;
use wayland_client::protocol::wl_keyboard::WlKeyboard;
use wayland_client::protocol::wl_output;
use wayland_client::protocol::wl_output::WlOutput;
use wayland_client::protocol::wl_pointer::WlPointer;
use wayland_client::protocol::wl_region::WlRegion;
use wayland_client::protocol::wl_seat;
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_protocols::wp::cursor_shape::v1::client::wp_cursor_shape_device_v1::Shape;
use wayland_protocols::wp::cursor_shape::v1::client::wp_cursor_shape_device_v1::WpCursorShapeDeviceV1;
use wayland_protocols::wp::text_input::zv3::client::zwp_text_input_manager_v3::ZwpTextInputManagerV3;
use wayland_protocols::wp::text_input::zv3::client::zwp_text_input_v3;
use wayland_protocols::wp::text_input::zv3::client::zwp_text_input_v3::ZwpTextInputV3;
use wayland_protocols::wp::viewporter::client::wp_viewport::WpViewport;
use wayland_protocols::wp::viewporter::client::wp_viewport::{self};
use wayland_protocols::wp::viewporter::client::wp_viewporter;
use wayland_protocols::wp::viewporter::client::wp_viewporter::WpViewporter;

/// Enum representing different Wayland events
///
/// This is not same as smithay_client_toolkit events, this is an
/// application-level event enum.
#[derive(Debug, Clone)]
pub enum WaylandEvent {
    /// WlSurface and the timestamp
    Frame(WlSurface, u32),
    ScaleFactorChanged(WlSurface, i32),
    TransformChanged(WlSurface),
    SurfaceEnteredOutput(WlSurface, WlOutput),
    SurfaceLeftOutput(WlSurface, WlOutput),
    LayerShellClosed(LayerSurface),
    LayerShellConfigure(LayerSurface, LayerSurfaceConfigure),
    PopupConfigure(Popup, PopupConfigure),
    PopupDone(Popup),
    WindowRequestClose(Window),
    WindowConfigure(Window, WindowConfigure),
    OutputCreated(WlOutput),
    OutputUpdated(WlOutput),
    OutputDestroyed(WlOutput),
    KeyboardEnter(WlSurface, Vec<u32>, Vec<Keysym>),
    KeyboardLeave(WlSurface),
    KeyPress(KeyEvent),
    KeyRelease(KeyEvent),
    KeyRepeat(KeyEvent),
    PointerEvent((WlSurface, (f64, f64), PointerEventKind)),
    ModifiersChanged(smithay_client_toolkit::seat::keyboard::Modifiers),
    ImeEnter(WlSurface),
    ImeLeave(WlSurface),
    /// The text to commit to the input field. `None` clears any pending
    /// preedit.
    ImeCommitString(Option<String>),
    /// Preedit (in-progress composition) text, cursor byte offset from the
    /// start of the preedit string to the beginning and end of the cursor
    /// selection (`cursor_begin`, `cursor_end`). Both are `-1` when there
    /// is no cursor.
    ImePreeditString(Option<String>, i32, i32),
    /// Number of bytes to delete before (`before_length`) and after
    /// (`after_length`) the current cursor position.
    ImeDeleteSurroundingText(u32, u32),
    /// Signals that a complete set of IME events has been sent for this serial.
    ImeDone(u32),
    /// A drag carrying files entered the surface, at this position.
    DndEnter(WlSurface, f64, f64),
    DndMotion(WlSurface, f64, f64),
    DndLeave(WlSurface),
    /// Files dropped on the surface, as a `text/uri-list`.
    DndDrop(WlSurface, String),
    /// Pointer motion, in logical pixels, independent of where the surfaces
    /// are (it keeps working while a surface moves under the pointer).
    RelativeMotion(f64, f64),
    /// What a paste requested with [`Application::request_paste`] brings.
    PasteText(WlSurface, Pasted),
}

/// A paste, read off the main thread: the text, and what else the
/// clipboard holds, for the editor to tell images from text.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Pasted {
    /// Empty when the clipboard holds no text.
    pub text: String,
    /// The clipboard's MIME types, as the program that copied offers them.
    pub types: Vec<String>,
    /// Its `text/uri-list` (files copied in a file manager), if it has one.
    pub uri_list: Option<String>,
    /// Ctrl+Shift+V: as plain text, never as an image.
    pub plain: bool,
}

/// Text MIME types, most preferred first.
const TEXT_MIME_TYPES: &[&str] = &["text/plain;charset=utf-8", "text/plain", "UTF8_STRING", "TEXT", "STRING"];

/// The only drag-and-drop payload accepted: files.
const URI_LIST: &str = "text/uri-list";

impl WaylandEvent {
    pub fn get_wl_surface(&self) -> Option<&WlSurface> {
        match self {
            WaylandEvent::Frame(s, _) => Some(s),
            WaylandEvent::ScaleFactorChanged(s, _) => Some(s),
            WaylandEvent::TransformChanged(s) => Some(s),
            WaylandEvent::SurfaceEnteredOutput(s, _) => Some(s),
            WaylandEvent::SurfaceLeftOutput(s, _) => Some(s),
            WaylandEvent::WindowConfigure(w, _) => Some(w.wl_surface()),
            WaylandEvent::LayerShellConfigure(layer, _) => Some(layer.wl_surface()),
            WaylandEvent::LayerShellClosed(layer) => Some(layer.wl_surface()),
            WaylandEvent::PopupConfigure(popup, _) => Some(popup.wl_surface()),
            WaylandEvent::PopupDone(popup) => Some(popup.wl_surface()),
            WaylandEvent::KeyboardEnter(s, _, _) => Some(s),
            WaylandEvent::KeyboardLeave(s) => Some(s),
            WaylandEvent::PointerEvent((s, _, _)) => Some(s),
            WaylandEvent::ImeEnter(s) => Some(s),
            WaylandEvent::ImeLeave(s) => Some(s),
            WaylandEvent::DndEnter(s, _, _) => Some(s),
            WaylandEvent::DndMotion(s, _, _) => Some(s),
            WaylandEvent::DndLeave(s) => Some(s),
            WaylandEvent::DndDrop(s, _) => Some(s),
            WaylandEvent::PasteText(s, _) => Some(s),
            _ => None,
        }
    }
}

/// External dispatcher for emitting Wayland events from outside the application
#[derive(Clone)]
pub struct WaylandEventEmitter {
    dispatch_fn: Arc<dyn Fn(DispatchToken) + Send + Sync + 'static>,
    events: Arc<Mutex<Vec<WaylandEvent>>>,
}

impl WaylandEventEmitter {
    /// Emit events to the application
    pub fn emit_events(&self, events: Vec<WaylandEvent>) {
        self.events.lock().unwrap().extend(events);
        (self.dispatch_fn)(DispatchToken::external());
    }
}

pub struct Application {
    wayland_events: Arc<Mutex<Vec<WaylandEvent>>>,
    pub conn: Connection,
    event_queue: Option<EventQueue<Self>>,
    pub qh: QueueHandle<Self>,
    pub registry_state: RegistryState,
    pub seat_state: SeatState,
    pub output_state: OutputState,
    pub shm_state: Shm,
    pub compositor_state: CompositorState,
    pub subcompositor_state: SubcompositorState,
    pub xdg_shell: XdgShell,
    pub layer_shell: LayerShell,
    pub viewporter: SimpleGlobal<WpViewporter, 1>,
    pub text_input_manager: Option<SimpleGlobal<ZwpTextInputManagerV3, 1>>,
    pub text_input: Option<ZwpTextInputV3>,
    /// Shared by every egui surface; created with the first one.
    pub gpu: std::sync::OnceLock<Arc<crate::wayland::Gpu>>,

    cursor_shape_manager: CursorShapeManager,
    last_pointer_enter_serial: Option<u32>,
    last_pointer: Option<WlPointer>,
    pointer_shape_devices: HashMap<ObjectId, WpCursorShapeDeviceV1>,
    keyboard_focused_surface: Option<ObjectId>,
    data_device_manager: Option<DataDeviceManagerState>,
    data_device: Option<DataDevice>,
    dnd_surface: Option<WlSurface>,
    relative_pointer_state: RelativePointerState,
    relative_pointer: Option<ZwpRelativePointerV1>,
    /// The text we put in the clipboard, while we still own it.
    selection: Option<(CopyPasteSource, String)>,
    /// Serial of the latest key or button press: setting the clipboard needs it.
    last_input_serial: u32,
    dispatcher: Option<InternalDispatcherThread>,
    dispatch_fn: Arc<dyn Fn(DispatchToken) + Send + Sync + 'static>,
    /// The connection to the compositor is gone (it quit or crashed).
    disconnected: Arc<AtomicBool>,
}

impl Application {
    /// Create a new Application, initializing all Wayland globals and state.
    pub fn new<T: Fn(DispatchToken) + Send + Sync + 'static>(dispatch_fn: T) -> Self {
        let conn = Connection::connect_to_env().expect("Failed to connect to Wayland");
        let (globals, event_queue) =
            registry_queue_init::<Self>(&conn).expect("Failed to init registry");
        let qh: QueueHandle<Self> = event_queue.handle();

        // Bind required globals
        let compositor_state =
            CompositorState::bind(&globals, &qh).expect("wl_compositor not available");
        let subcompositor_state =
            SubcompositorState::bind(compositor_state.wl_compositor().clone(), &globals, &qh)
                .expect("wl_subcompositor not available");
        let xdg_shell = XdgShell::bind(&globals, &qh).expect("xdg shell not available");
        let shm_state = Shm::bind(&globals, &qh).expect("wl_shm not available");
        let layer_shell = LayerShell::bind(&globals, &qh).expect("layer shell not available");
        let cursor_shape_manager =
            CursorShapeManager::bind(&globals, &qh).expect("cursor shape manager not available");
        let viewporter = SimpleGlobal::<WpViewporter, 1>::bind(&globals, &qh)
            .expect("wp_viewporter not available");

        // TODO: Enable IME support in future
        // let text_input_manager = SimpleGlobal::<ZwpTextInputManagerV3,
        // 1>::bind(&globals, &qh) .expect("zwp_text_input_manager_v3 not
        // available");

        // One data device serves both the clipboard and drag and drop: the
        // compositor delivers a drag to only one data device per client.
        // Optional: without it there is no clipboard nor dropping files.
        let data_device_manager = DataDeviceManagerState::bind(&globals, &qh).ok();
        // Optional: without it, moving a layer surface by dragging is jumpy.
        let relative_pointer_state = RelativePointerState::bind(&globals, &qh);

        Self {
            wayland_events: Arc::new(Mutex::new(Vec::new())),
            event_queue: Some(event_queue),
            conn,
            qh: qh.clone(),
            subcompositor_state,
            registry_state: RegistryState::new(&globals),
            seat_state: SeatState::new(&globals, &qh),
            output_state: OutputState::new(&globals, &qh),
            shm_state,
            compositor_state,
            xdg_shell,
            layer_shell,
            viewporter,
            text_input_manager: None,
            text_input: None,
            gpu: std::sync::OnceLock::new(),
            cursor_shape_manager,
            last_pointer_enter_serial: None,
            last_pointer: None,
            pointer_shape_devices: HashMap::new(),
            keyboard_focused_surface: None,
            data_device_manager,
            data_device: None,
            dnd_surface: None,
            relative_pointer_state,
            relative_pointer: None,
            selection: None,
            last_input_serial: 0,
            dispatcher: None,
            dispatch_fn: Arc::new(dispatch_fn),
            disconnected: Arc::new(AtomicBool::new(false)),
        }
    }

    /// The compositor is gone: nothing can be shown any more, and the
    /// Wayland objects must not be used.
    pub fn is_disconnected(&self) -> bool {
        self.disconnected.load(Ordering::Acquire)
    }

    pub fn take_wayland_events(&mut self) -> Vec<WaylandEvent> {
        let mut events = self.wayland_events.lock().unwrap();
        events.drain(..).collect()
    }

    pub fn get_event_emitter(&self) -> WaylandEventEmitter {
        WaylandEventEmitter {
            dispatch_fn: self.dispatch_fn.clone(),
            events: self.wayland_events.clone(),
        }
    }

    fn push_wayland_event(&self, event: WaylandEvent) {
        self.wayland_events.lock().unwrap().push(event);
    }

    pub fn set_cursor(&mut self, shape: Shape) {
        if let Some(serial) = self.last_pointer_enter_serial
            && let Some(pointer) = &self.last_pointer
        {
            let pointer_id = pointer.id();
            let device = self
                .pointer_shape_devices
                .entry(pointer_id)
                .or_insert_with(|| {
                    trace!(
                        "[COMMON] Creating new cursor shape device for pointer id {}",
                        pointer.id()
                    );
                    self.cursor_shape_manager
                        .get_shape_device(pointer, &self.qh)
                });
            device.set_shape(serial, shape);
        }
    }

    /// Asynchronous way to run the Wayland event loop
    ///
    /// Connection reading happens blockingly in separate thread, but
    /// dispatching is done by the user via `AsyncDispatcher::dispatch_pending`
    ///
    /// See egui_tokio_async.rs example for usage.
    ///
    /// This may panic if the event queue has already been taken.
    pub fn run_dispatcher(&mut self) {
        let event_queue = self.event_queue.take().expect("Event queue already used");
        let dispatch_fn = self.dispatch_fn.clone();
        let mut dispatcher = InternalDispatcherThread::new(
            self.conn.clone(),
            event_queue,
            dispatch_fn,
            self.disconnected.clone(),
        );
        dispatcher.start_thread();
        self.dispatcher = Some(dispatcher);
    }

    /// Dispatch pending events, and return collected Wayland events
    ///
    /// Used with `run_dispatcher` method, when dispatch_fn is signaled
    pub fn dispatch_pending(&mut self, token: DispatchToken) -> Vec<WaylandEvent> {
        // Two types of WaylandEvent sources:
        // 1. External events emitted via WaylandEventEmitter (they don't need to
        //    trigger dispatching)
        // 2. Events coming from Wayland connection
        if !token.is_from_wayland() || self.is_disconnected() {
            self.wayland_events.lock().unwrap().drain(..).collect()
        } else {
            if let Some(mut dispatcher) = self.dispatcher.take() {
                let res = dispatcher.dispatch_pending(self);
                self.dispatcher = Some(dispatcher);
                res
            } else {
                panic!("Dispatcher not running, call run_dispatcher first");
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub struct DispatchToken(bool);

impl DispatchToken {
    /// Create a token indicating dispatch from Wayland connection
    pub(crate) fn wayland() -> Self {
        DispatchToken(true)
    }

    /// Create a token indicating external dispatch
    pub(crate) fn external() -> Self {
        DispatchToken(false)
    }

    /// Check if the dispatch is from Wayland connection
    fn is_from_wayland(&self) -> bool {
        self.0
    }
}

enum InternalDispatcherError {
    RecvError(std::sync::mpsc::RecvError),
    WaylandError(WaylandError),
}
impl From<std::sync::mpsc::RecvError> for InternalDispatcherError {
    fn from(e: std::sync::mpsc::RecvError) -> Self {
        InternalDispatcherError::RecvError(e)
    }
}
impl From<WaylandError> for InternalDispatcherError {
    fn from(e: WaylandError) -> Self {
        InternalDispatcherError::WaylandError(e)
    }
}

fn ignore_would_block(result: Result<(), WaylandError>) -> Result<(), WaylandError> {
    match result {
        Err(WaylandError::Io(e)) if e.kind() == std::io::ErrorKind::WouldBlock => Ok(()),
        other => other,
    }
}

/// Blocks until the Wayland socket has data to read (or is closed).
fn wait_readable(fd: std::os::fd::BorrowedFd<'_>) -> Result<(), WaylandError> {
    use rustix::event::{PollFd, PollFlags, poll};
    let mut fds = [PollFd::new(&fd, PollFlags::IN | PollFlags::ERR)];
    loop {
        match poll(&mut fds, None) {
            Ok(_) => return Ok(()),
            Err(rustix::io::Errno::INTR) => continue,
            Err(e) => return Err(WaylandError::Io(e.into())),
        }
    }
}

struct InternalDispatcherThread {
    conn: Option<Connection>,
    event_queue: EventQueue<Application>,
    count_reader: Option<std::sync::mpsc::Receiver<Option<usize>>>,
    count_sender: std::sync::mpsc::Sender<Option<usize>>,
    dispatch_fn: Option<Arc<dyn Fn(DispatchToken) + Sync + Send + 'static>>,
    disconnected: Arc<AtomicBool>,
    #[allow(dead_code)]
    reader_thread: Option<JoinHandle<()>>,
}

impl InternalDispatcherThread {
    fn new(
        conn: Connection,
        event_queue: EventQueue<Application>,
        dispatch_fn: Arc<dyn Fn(DispatchToken) + Sync + Send + 'static>,
        disconnected: Arc<AtomicBool>,
    ) -> Self {
        let (count_sender, count_reader) = std::sync::mpsc::channel::<Option<usize>>();
        InternalDispatcherThread {
            conn: Some(conn),
            event_queue,
            count_sender,
            count_reader: Some(count_reader),
            dispatch_fn: Some(dispatch_fn),
            disconnected,
            reader_thread: None,
        }
    }

    /// Start the blocking reading thread
    pub(crate) fn start_thread(&mut self) {
        let count_reader = self.count_reader.take().expect("Count reader missing");
        let dispatch_fn = self.dispatch_fn.take().expect("Dispatch function missing");
        let conn = self.conn.take().expect("Connection missing");
        let disconnected = self.disconnected.clone();

        self.reader_thread = Some(std::thread::spawn(move || {
            // Initial trigger dispatching
            (dispatch_fn)(DispatchToken::wayland());

            loop {
                match InternalDispatcherThread::read_blocking(&conn, &dispatch_fn, &count_reader) {
                    Ok(cont) => {
                        if !cont {
                            break;
                        }
                    }
                    Err(InternalDispatcherError::RecvError(_)) => {
                        // Sender dropped, exit thread
                        break;
                    }
                    Err(InternalDispatcherError::WaylandError(e)) => {
                        // The compositor quit or crashed. Tell the main loop,
                        // or it would wait forever and keep the
                        // single-instance socket of a dead app.
                        log::error!("conexión con Wayland perdida: {e:?}");
                        disconnected.store(true, Ordering::Release);
                        (dispatch_fn)(DispatchToken::external());
                        break;
                    }
                }
            }
        }));
    }

    /// Reads the wayland connection blockingly, and calls the user defined
    /// dispatch function
    #[inline]
    fn read_blocking(
        conn: &Connection,
        dispatch_fn: &Arc<dyn Fn(DispatchToken) + Sync + Send + 'static>,
        count_reader: &std::sync::mpsc::Receiver<Option<usize>>,
    ) -> Result<bool, InternalDispatcherError> {
        // Implementation follows `EventQueue::blocking_dispatch` logic
        match count_reader.recv()? {
            Some(count) => {
                if count > 0 {
                    (dispatch_fn)(DispatchToken::wayland());
                    return Ok(true);
                }
            }
            None => return Ok(false),
        }

        // A full socket buffer is not fatal: the rest goes out on the next flush.
        ignore_would_block(conn.flush())?;

        if let Some(guard) = conn.prepare_read() {
            // `read_without_dispatch` does not wait: with nothing on the
            // socket it returns at once. Wait here until the compositor
            // sends something, or the loop spins at full speed between this
            // thread and the main one.
            wait_readable(guard.connection_fd())?;
            // Another reader (the GPU driver's own queue) may have taken the
            // data first; that is not an error, just nothing for us.
            ignore_would_block(guard.read_without_dispatch())?;
        } else {
            // Goal is that this branch is never or very seldomly hit
            log::trace!("[DISPATCH] prepare_read failed, events were already queued");
        }

        (dispatch_fn)(DispatchToken::wayland());
        Ok(true) // Continue
    }

    /// Dispatch pending events, and return collected Wayland events
    pub(crate) fn dispatch_pending(&mut self, app: &mut Application) -> Vec<WaylandEvent> {
        match self.event_queue.dispatch_pending(app) {
            Ok(count) => {
                let _ = self.count_sender.send(Some(count));
            }
            Err(e) => {
                // A protocol error ends the connection: leave saving
                // instead of panicking with unsaved notes.
                log::error!("error de Wayland: {e:?}");
                self.disconnected.store(true, Ordering::Release);
                let _ = self.count_sender.send(None);
            }
        }
        app.take_wayland_events()
    }
}

// This doesn't work properly because it is
// more likely that the locking thread is stuck at prepare_read or
// read_without_dispatch, then the signaling here won't be received until those
// calls return.
// impl Drop for AsyncDispatcher {
//     fn drop(&mut self) {
//         // Terminate the lock thread
//         self.count_sender.send(None).unwrap();
//         if let Some(thread) = self.lock_thread.take() {
//             let _ = thread.join();
//         }
//     }
// }

impl CompositorHandler for Application {
    fn scale_factor_changed(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        surface: &WlSurface,
        new_factor: i32,
    ) {
        self.push_wayland_event(WaylandEvent::ScaleFactorChanged(
            surface.clone(),
            new_factor,
        ));
    }

    fn transform_changed(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        surface: &WlSurface,
        _new_transform: wl_output::Transform,
    ) {
        self.push_wayland_event(WaylandEvent::TransformChanged(surface.clone()));
    }

    fn frame(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        surface: &WlSurface,
        time: u32,
    ) {
        self.push_wayland_event(WaylandEvent::Frame(surface.clone(), time));
    }

    fn surface_enter(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        surface: &WlSurface,
        output: &WlOutput,
    ) {
        self.push_wayland_event(WaylandEvent::SurfaceEnteredOutput(
            surface.clone(),
            output.clone(),
        ));
    }

    fn surface_leave(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        surface: &WlSurface,
        output: &WlOutput,
    ) {
        self.push_wayland_event(WaylandEvent::SurfaceLeftOutput(
            surface.clone(),
            output.clone(),
        ));
    }
}

impl OutputHandler for Application {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output_state
    }

    fn new_output(&mut self, _conn: &Connection, _qh: &QueueHandle<Self>, output: WlOutput) {
        self.push_wayland_event(WaylandEvent::OutputCreated(output));
    }

    fn update_output(&mut self, _conn: &Connection, _qh: &QueueHandle<Self>, output: WlOutput) {
        self.push_wayland_event(WaylandEvent::OutputUpdated(output));
    }

    fn output_destroyed(&mut self, _conn: &Connection, _qh: &QueueHandle<Self>, output: WlOutput) {
        self.push_wayland_event(WaylandEvent::OutputDestroyed(output));
    }
}

impl LayerShellHandler for Application {
    fn closed(&mut self, _conn: &Connection, _qh: &QueueHandle<Self>, target_layer: &LayerSurface) {
        self.push_wayland_event(WaylandEvent::LayerShellClosed(target_layer.clone()));
    }

    fn configure(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        target_layer: &LayerSurface,
        configure: LayerSurfaceConfigure,
        _serial: u32,
    ) {
        self.push_wayland_event(WaylandEvent::LayerShellConfigure(
            target_layer.clone(),
            configure.clone(),
        ));
    }
}

impl PopupHandler for Application {
    fn configure(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        target_popup: &Popup,
        config: PopupConfigure,
    ) {
        self.push_wayland_event(WaylandEvent::PopupConfigure(
            target_popup.clone(),
            config.clone(),
        ));

        trace!("[COMMON] XDG popup configure");
    }

    fn done(&mut self, _conn: &Connection, _qh: &QueueHandle<Self>, target_popup: &Popup) {
        self.push_wayland_event(WaylandEvent::PopupDone(target_popup.clone()));

        trace!("[COMMON] XDG popup done");
    }
}

impl WindowHandler for Application {
    fn request_close(&mut self, _: &Connection, _: &QueueHandle<Self>, target_window: &Window) {
        trace!("[COMMON] XDG window close requested");
        self.push_wayland_event(WaylandEvent::WindowRequestClose(target_window.clone()));
    }

    fn configure(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        target_window: &Window,
        configure: WindowConfigure,
        _serial: u32,
    ) {
        self.push_wayland_event(WaylandEvent::WindowConfigure(
            target_window.clone(),
            configure.clone(),
        ));

        trace!("[COMMON] XDG window configure");
    }
}

impl PointerHandler for Application {
    fn pointer_frame(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        pointer: &WlPointer,
        events: &[PointerEvent],
    ) {
        for event in events {
            match event.kind {
                // Changing cursor shape requires last enter serial number, we are storing it here
                PointerEventKind::Enter { serial } => {
                    self.last_pointer_enter_serial = Some(serial);
                    self.last_pointer = Some(pointer.clone());
                }
                PointerEventKind::Press { serial, .. } => self.last_input_serial = serial,
                _ => {}
            }

            self.push_wayland_event(WaylandEvent::PointerEvent((
                event.surface.clone(),
                event.position,
                event.kind.clone(),
            )));
        }
    }
}

impl KeyboardHandler for Application {
    fn enter(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _keyboard: &WlKeyboard,
        surface: &WlSurface,
        _serial: u32,
        _raw: &[u32],
        _keysyms: &[Keysym],
    ) {
        trace!("[MAIN] Keyboard focus gained on surface {:?}", surface.id());
        self.push_wayland_event(WaylandEvent::KeyboardEnter(
            surface.clone(),
            _raw.to_vec(),
            _keysyms.to_vec(),
        ));

        self.keyboard_focused_surface = Some(surface.id());
    }

    fn leave(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _keyboard: &WlKeyboard,
        surface: &WlSurface,
        _serial: u32,
    ) {
        trace!("[MAIN] Keyboard focus lost");
        self.push_wayland_event(WaylandEvent::KeyboardLeave(surface.clone()));
    }

    fn press_key(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _keyboard: &WlKeyboard,
        serial: u32,
        event: KeyEvent,
    ) {
        self.last_input_serial = serial;
        trace!("[MAIN] Key pressed: keycode={}", event.raw_code);
        self.push_wayland_event(WaylandEvent::KeyPress(event.clone()));
    }

    fn release_key(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _keyboard: &WlKeyboard,
        _serial: u32,
        event: KeyEvent,
    ) {
        trace!("[MAIN] Key released: keycode={}", event.raw_code);
        self.push_wayland_event(WaylandEvent::KeyRelease(event.clone()));
    }

    fn update_modifiers(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _keyboard: &WlKeyboard,
        _serial: u32,
        modifiers: smithay_client_toolkit::seat::keyboard::Modifiers,
        _raw_modifiers: smithay_client_toolkit::seat::keyboard::RawModifiers,
        _layout: u32,
    ) {
        self.push_wayland_event(WaylandEvent::ModifiersChanged(modifiers));
    }

    fn repeat_key(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _keyboard: &WlKeyboard,
        _serial: u32,
        event: KeyEvent,
    ) {
        trace!("[MAIN] Key repeated: keycode={}", event.raw_code);
        self.push_wayland_event(WaylandEvent::KeyRepeat(event.clone()));
    }
}

impl SeatHandler for Application {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seat_state
    }

    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}

    fn new_capability(
        &mut self,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
        seat: wl_seat::WlSeat,
        capability: Capability,
    ) {
        trace!("[MAIN] New seat capability: {:?}", capability);
        if capability == Capability::Keyboard {
            trace!("[MAIN] Creating wl_keyboard");
            match self.seat_state.get_keyboard(qh, &seat, None) {
                Ok(_wl_keyboard) => {
                    trace!("[MAIN] wl_keyboard created successfully");
                }
                Err(e) => {
                    trace!("[MAIN] Failed to create wl_keyboard: {:?}", e);
                }
            }
            if self.text_input.is_none()
                && let Some(manager) = self.text_input_manager.as_ref()
                    && let Ok(manager) = manager.get() {
                        self.text_input = Some(manager.get_text_input(&seat, qh, ()));
                        trace!("[MAIN] Created zwp_text_input_v3");
                    }
        }
        if capability == Capability::Pointer {
            let pointer = self.seat_state.get_pointer(qh, &seat);
            trace!("[MAIN] Creating themed pointer");
            if self.relative_pointer.is_none()
                && let Ok(pointer) = &pointer
            {
                self.relative_pointer = self.relative_pointer_state.get_relative_pointer(pointer, qh).ok();
            }
            if self.data_device.is_none()
                && let Some(manager) = &self.data_device_manager
            {
                self.data_device = Some(manager.get_data_device(qh, &seat));
            }
        }
    }

    fn remove_capability(
        &mut self,
        _conn: &Connection,
        _: &QueueHandle<Self>,
        _: wl_seat::WlSeat,
        _capability: Capability,
    ) {
    }

    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
}

impl ShmHandler for Application {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm_state
    }
}

impl ProvidesRegistryState for Application {
    registry_handlers![OutputState];

    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry_state
    }
}

impl AsMut<SimpleGlobal<WpViewporter, 1>> for Application {
    fn as_mut(&mut self) -> &mut SimpleGlobal<WpViewporter, 1> {
        &mut self.viewporter
    }
}

// impl AsMut<SimpleGlobal<ZwpTextInputManagerV3, 1>> for Application {
//     fn as_mut(&mut self) -> &mut SimpleGlobal<ZwpTextInputManagerV3, 1> {
//         self.text_input_manager.as_mut().unwrap()
//     }
// }

impl Dispatch<ZwpTextInputV3, ()> for Application {
    fn event(
        state: &mut Application,
        _ti: &ZwpTextInputV3,
        evt: zwp_text_input_v3::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match evt {
            zwp_text_input_v3::Event::Enter { surface } => {
                trace!(
                    "[COMMON] Text input enter event for surface {:?}",
                    surface.id()
                );
                state.push_wayland_event(WaylandEvent::ImeEnter(surface));
            }
            zwp_text_input_v3::Event::Leave { surface } => {
                trace!(
                    "[COMMON] Text input leave event for surface {:?}",
                    surface.id()
                );
                state.push_wayland_event(WaylandEvent::ImeLeave(surface));
            }
            zwp_text_input_v3::Event::CommitString { text } => {
                trace!("[COMMON] Received committed text input: {:?}", text);
                state.push_wayland_event(WaylandEvent::ImeCommitString(text));
            }
            zwp_text_input_v3::Event::PreeditString {
                text,
                cursor_begin,
                cursor_end,
            } => {
                trace!(
                    "[COMMON] Received preedit text input: text={:?}, cursor_begin={}, \
                     cursor_end={}",
                    text, cursor_begin, cursor_end
                );
                state.push_wayland_event(WaylandEvent::ImePreeditString(
                    text,
                    cursor_begin,
                    cursor_end,
                ));
            }
            zwp_text_input_v3::Event::DeleteSurroundingText {
                before_length,
                after_length,
            } => {
                trace!(
                    "[COMMON] Received delete surrounding text input: before_length={}, \
                     after_length={}",
                    before_length, after_length
                );
                state.push_wayland_event(WaylandEvent::ImeDeleteSurroundingText(
                    before_length,
                    after_length,
                ));
            }
            zwp_text_input_v3::Event::Done { serial } => {
                trace!(
                    "[COMMON] Received text input done event with serial {}",
                    serial
                );
                state.push_wayland_event(WaylandEvent::ImeDone(serial));
            }
            _ => {
                trace!("[COMMON] Received unhandled text input event: {:?}", evt);
            }
        }
    }
}

impl Dispatch<WpViewport, ()> for Application {
    fn event(
        _: &mut Application,
        _: &WpViewport,
        _: wp_viewport::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        // No events expected from wp_viewport
    }
}

impl Dispatch<WlRegion, ()> for Application {
    fn event(
        _state: &mut Self,
        _proxy: &WlRegion,
        _event: <WlRegion as wayland_client::Proxy>::Event,
        _data: &(),
        _conn: &Connection,
        _qhandle: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch2<WpViewporter, Application> for () {
    fn event(
        &self,
        _: &mut Application,
        _: &WpViewporter,
        _: wp_viewporter::Event,
        _: &Connection,
        _: &QueueHandle<Application>,
    ) {
    }
}

// ----------------------------------------------------------------
// Drag and drop of files onto our surfaces
// ----------------------------------------------------------------

impl Application {
    fn drag_offer(&self) -> Option<DragOffer> {
        self.data_device.as_ref()?.data().drag_offer()
    }
}

impl DataDeviceHandler for Application {
    fn enter(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _data_device: &WlDataDevice,
        x: f64,
        y: f64,
        surface: &WlSurface,
    ) {
        let Some(offer) = self.drag_offer() else {
            return; // A drag from inside this app.
        };
        let has_files = offer.with_mime_types(|types| {
            log::debug!("[DND] enter, offered types: {types:?}");
            types.iter().any(|t| t == URI_LIST)
        });
        if has_files {
            offer.accept_mime_type(offer.serial, Some(URI_LIST.to_owned()));
            offer.set_actions(DndAction::Copy, DndAction::Copy);
            self.dnd_surface = Some(surface.clone());
            self.push_wayland_event(WaylandEvent::DndEnter(surface.clone(), x, y));
        } else {
            offer.accept_mime_type(offer.serial, None);
            offer.set_actions(DndAction::empty(), DndAction::empty());
        }
    }

    fn leave(&mut self, _conn: &Connection, _qh: &QueueHandle<Self>, _data_device: &WlDataDevice) {
        if let Some(surface) = self.dnd_surface.take() {
            self.push_wayland_event(WaylandEvent::DndLeave(surface));
        }
    }

    fn motion(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _data_device: &WlDataDevice,
        x: f64,
        y: f64,
    ) {
        if let Some(surface) = &self.dnd_surface {
            self.push_wayland_event(WaylandEvent::DndMotion(surface.clone(), x, y));
        }
    }

    fn selection(&mut self, _conn: &Connection, _qh: &QueueHandle<Self>, _data_device: &WlDataDevice) {
        // Read on demand, in `request_paste`.
    }

    fn drop_performed(&mut self, conn: &Connection, _qh: &QueueHandle<Self>, _data_device: &WlDataDevice) {
        log::debug!("[DND] drop (accepted: {})", self.dnd_surface.is_some());
        let Some(surface) = self.dnd_surface.take() else { return };
        let Some(offer) = self.drag_offer() else { return };
        self.push_wayland_event(WaylandEvent::DndLeave(surface.clone()));
        let pipe = match offer.receive(URI_LIST.to_owned()) {
            Ok(pipe) => pipe,
            Err(e) => {
                log::warn!("[DND] Could not receive the dropped files: {e}");
                offer.destroy();
                return;
            }
        };
        // The source only starts writing once it gets our request.
        let _ = conn.flush();
        let emitter = self.get_event_emitter();
        let conn = conn.clone();
        // Read off the main thread: the source may take a moment.
        std::thread::spawn(move || {
            use std::io::Read;
            let mut pipe = pipe;
            let mut uri_list = String::new();
            let read = pipe.read_to_string(&mut uri_list);
            log::debug!("[DND] read {} bytes, action {:?}", uri_list.len(), offer.selected_action);
            if let Err(e) = read {
                log::warn!("[DND] Reading the dropped files failed: {e}");
            }
            if offer.selected_action == DndAction::Copy {
                offer.finish();
            }
            offer.destroy();
            let _ = conn.flush();
            if !uri_list.is_empty() {
                emitter.emit_events(vec![WaylandEvent::DndDrop(surface, uri_list)]);
            }
        });
    }
}

impl DataOfferHandler for Application {
    fn source_actions(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        offer: &mut DragOffer,
        _actions: DndAction,
    ) {
        offer.set_actions(DndAction::Copy, DndAction::Copy);
    }

    fn selected_action(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _offer: &mut DragOffer,
        _actions: DndAction,
    ) {
    }
}

impl RelativePointerHandler for Application {
    fn relative_pointer_motion(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _relative_pointer: &ZwpRelativePointerV1,
        _pointer: &WlPointer,
        event: RelativeMotionEvent,
    ) {
        self.push_wayland_event(WaylandEvent::RelativeMotion(event.delta.0, event.delta.1));
    }
}

// ----------------------------------------------------------------
// Clipboard (text)
// ----------------------------------------------------------------

impl Application {
    /// The text this app put in the clipboard, while it is still there.
    pub fn clipboard_text(&self) -> Option<&str> {
        self.selection.as_ref().map(|(_, text)| text.as_str())
    }

    /// Puts text in the clipboard.
    pub fn set_clipboard_text(&mut self, text: String) {
        let (Some(manager), Some(device)) = (&self.data_device_manager, &self.data_device) else {
            return;
        };
        let source = manager.create_copy_paste_source(&self.qh, TEXT_MIME_TYPES.iter().copied());
        source.set_selection(device, self.last_input_serial);
        self.selection = Some((source, text));
        let _ = self.conn.flush();
    }

    /// Reads the clipboard for `surface` (`plain`: Ctrl+Shift+V, text
    /// only); it arrives as a [`WaylandEvent::PasteText`]. Nothing here
    /// waits on the program that copied: its data is read in a thread.
    pub fn request_paste(&mut self, surface: WlSurface, plain: bool) {
        let emitter = self.get_event_emitter();
        if let Some((_, text)) = &self.selection {
            // Our own text: reading it through a pipe would wait on ourselves.
            let types = TEXT_MIME_TYPES.iter().map(|t| t.to_string()).collect();
            let pasted = Pasted { text: text.clone(), types, uri_list: None, plain };
            emitter.emit_events(vec![WaylandEvent::PasteText(surface, pasted)]);
            return;
        }
        let Some(offer) = self.data_device.as_ref().and_then(|d| d.data().selection_offer()) else {
            let pasted = Pasted { plain, ..Pasted::default() };
            emitter.emit_events(vec![WaylandEvent::PasteText(surface, pasted)]);
            return;
        };
        let types: Vec<String> = offer.with_mime_types(|types| types.to_vec());
        let text_mime = TEXT_MIME_TYPES.iter().find(|m| types.iter().any(|t| t == **m));
        let text_pipe = text_mime.and_then(|mime| offer.receive(mime.to_string()).ok());
        // Files copied in a file manager: images among them are pasted as
        // images (an image's own data, if offered, is read by the editor).
        let wants_files = !plain && !types.iter().any(|t| t.starts_with("image/"));
        let uri_pipe = if wants_files && types.iter().any(|t| t == URI_LIST) {
            offer.receive(URI_LIST.to_owned()).ok()
        } else {
            None
        };
        let _ = self.conn.flush();
        std::thread::spawn(move || {
            let read = |pipe: Option<smithay_client_toolkit::data_device_manager::ReadPipe>| {
                use std::io::Read;
                let mut bytes = Vec::new();
                let _ = pipe.map(|mut pipe| pipe.read_to_end(&mut bytes));
                String::from_utf8_lossy(&bytes).into_owned()
            };
            let text = read(text_pipe);
            let uri_list = uri_pipe.is_some().then(|| read(uri_pipe));
            let pasted = Pasted { text, types, uri_list, plain };
            emitter.emit_events(vec![WaylandEvent::PasteText(surface, pasted)]);
        });
    }

    fn owns(&self, source: &WlDataSource) -> bool {
        self.selection.as_ref().is_some_and(|(s, _)| s.inner() == source)
    }
}

impl DataSourceHandler for Application {
    fn accept_mime(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource, _: Option<String>) {}

    fn send_request(&mut self, _: &Connection, _: &QueueHandle<Self>, source: &WlDataSource, _mime: String, pipe: WritePipe) {
        let Some((_, text)) = self.selection.as_ref().filter(|_| self.owns(source)) else {
            return;
        };
        let text = text.clone();
        // The reader may be slow; don't block the event loop on it.
        std::thread::spawn(move || {
            use std::io::Write;
            let mut pipe = pipe;
            let _ = pipe.write_all(text.as_bytes());
        });
    }

    fn cancelled(&mut self, _: &Connection, _: &QueueHandle<Self>, source: &WlDataSource) {
        // Someone else copied something: the clipboard is no longer ours.
        // Dropping the source destroys it.
        if self.owns(source) {
            self.selection = None;
        }
    }
    fn dnd_dropped(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource) {}
    fn dnd_finished(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource) {}
    fn action(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource, _: DndAction) {}
}

delegate_registry!(Application);
smithay_client_toolkit::delegate_dispatch2!(Application);

// ----------------------------------------------------------------
// Request frame helper
// ----------------------------------------------------------------
// pub trait RequestFrame {
//     fn request_frame(&self, qh: &QueueHandle<Application>);
// }

// impl RequestFrame for LayerSurface {
//     fn request_frame(&self, qh: &QueueHandle<Application>) {
//         let wl_surface = self.wl_surface();
//         wl_surface.frame(qh, wl_surface.clone());
//         wl_surface.commit();
//     }
// }

// impl RequestFrame for Window {
//     fn request_frame(&self, qh: &QueueHandle<Application>) {
//         let wl_surface = self.wl_surface();
//         wl_surface.frame(qh, wl_surface.clone());
//         wl_surface.commit();
//     }
// }

// impl RequestFrame for Popup {
//     fn request_frame(&self, qh: &QueueHandle<Application>) {
//         let wl_surface = self.wl_surface();
//         wl_surface.frame(qh, wl_surface.clone());
//         wl_surface.commit();
//     }
// }

// impl RequestFrame for WlSurface {
//     fn request_frame(&self, qh: &QueueHandle<Application>) {
//         self.frame(qh, self.clone());
//         self.commit();
//     }
// }
