mod clipboard;
mod desktop;
mod doc;
mod editor;
mod fonts;
mod format;
mod hidden;
mod history;
mod icons;
mod images;
mod ipc;
mod markdown;
mod panel;
mod request;
mod session;
mod store;
mod theme;
mod ui;
mod watch;

use desktop::DesktopNote;
use desktop::DesktopState;
use ipc::Command;
use panel::Drag;
use panel::Panel;
use request::Request;
use smithay_client_toolkit::shell::WaylandSurface;
use smithay_client_toolkit::shell::wlr_layer::KeyboardInteractivity;
use smithay_client_toolkit::shell::wlr_layer::Layer;
use smithay_client_toolkit::shell::wlr_layer::LayerSurface;
use smithay_client_toolkit::seat::pointer::PointerEventKind;
use ui::NotesApp;
// The shared backend keeps its old module name here.
use egui_wayland as wayland;
use egui_wayland::snapshot;
use wayland::Application;
use wayland::DispatchToken;
use wayland::EguiSurfaceState;
use wayland::WaylandEvent;
use wayland_client::protocol::wl_output::WlOutput;

/// Layer-shell namespace of the panel.
const NAMESPACE: &str = "stickynotes";
/// Longest wait for the monitors' names before showing desktop notes.
const WAIT_FOR_OUTPUTS: std::time::Duration = std::time::Duration::from_millis(1500);

const USAGE: &str = "Usage:
  stickynotes                opens the notes panel
  stickynotes toggle         opens it, or closes it if it is open
  stickynotes new            creates a note and opens it
  stickynotes open <id>      opens note <id>
  stickynotes desktop        shows the desktop notes, without the panel
                             (for login)
  stickynotes quit           closes the panel and the desktop notes
  stickynotes list --json    lists the notes (id, title, modified, whether
                             it is on the desktop) and exits
  stickynotes --version      prints the version

If stickynotes is already open, the command goes to that instance.";

/// What wakes the main loop.
enum LoopEvent {
    Wayland(DispatchToken),
    Command(Command),
}

fn list_json() -> Result<String, String> {
    let store = store::Store::open().map_err(|e| e.to_string())?;
    let notes = store.list().map_err(|e| e.to_string())?;
    let desktop = DesktopState::load();
    let entries: Vec<_> = notes
        .iter()
        .map(|n| {
            serde_json::json!({
                "id": n.id,
                "title": n.title,
                "modified": n.modified
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_secs())
                    .unwrap_or(0),
                "desktop": desktop.get(&n.id).is_some(),
            })
        })
        .collect();
    serde_json::to_string(&entries).map_err(|e| e.to_string())
}

/// What a surface shows: the panel or a desktop note.
trait Content {
    fn ui(&mut self, ui: &mut egui::Ui);
    fn panel_drag(&self) -> Option<Drag>;
    fn take_panel_drag_ended(&mut self) -> bool;
}

impl Content for NotesApp {
    fn ui(&mut self, ui: &mut egui::Ui) {
        NotesApp::ui(self, ui)
    }
    fn panel_drag(&self) -> Option<Drag> {
        NotesApp::panel_drag(self)
    }
    fn take_panel_drag_ended(&mut self) -> bool {
        NotesApp::take_panel_drag_ended(self)
    }
}

impl Content for DesktopNote {
    fn ui(&mut self, ui: &mut egui::Ui) {
        DesktopNote::ui(self, ui)
    }
    fn panel_drag(&self) -> Option<Drag> {
        DesktopNote::panel_drag(self)
    }
    fn take_panel_drag_ended(&mut self) -> bool {
        DesktopNote::take_panel_drag_ended(self)
    }
}

/// A layer-shell surface: how it is drawn, where it is, what it shows.
struct View<C> {
    /// First, so the GPU surface goes before the Wayland surface.
    surface: EguiSurfaceState<LayerSurface>,
    place: Panel,
    content: C,
    /// A desktop note shown on another monitor than its own, which is
    /// unplugged: it moves back when that one returns.
    fallback: bool,
    /// Desktop notes take the keyboard only while the pointer is on them or
    /// they are being typed in: Hyprland gives the keyboard to any layer
    /// that may take it as soon as it appears, and a note showing up at
    /// login must not steal it from the windows.
    pointer_inside: bool,
    keyboard: bool,
    interactive: bool,
}

impl<C: Content> View<C> {
    fn new(surface: EguiSurfaceState<LayerSurface>, place: Panel, content: C, fallback: bool, interactive: bool) -> Self {
        Self { surface, place, content, fallback, pointer_inside: false, keyboard: false, interactive }
    }

    fn is(&self, layer: &LayerSurface) -> bool {
        self.surface.is_surface(layer.wl_surface())
    }

    /// Lets the surface take the keyboard on click, or not.
    fn set_interactive(&mut self, interactive: bool) {
        if self.interactive == interactive {
            return;
        }
        self.interactive = interactive;
        let mode = if interactive { KeyboardInteractivity::OnDemand } else { KeyboardInteractivity::None };
        self.surface.set_keyboard_interactivity(mode);
        self.surface.wl_surface().commit();
    }

    /// Follows the pointer and keyboard in and out of a desktop note.
    fn track_focus(&mut self, events: &[WaylandEvent]) {
        for e in events {
            match e {
                WaylandEvent::PointerEvent((s, _, kind)) if self.surface.is_surface(s) => match kind {
                    PointerEventKind::Enter { .. } => self.pointer_inside = true,
                    PointerEventKind::Leave { .. } => self.pointer_inside = false,
                    _ => {}
                },
                WaylandEvent::KeyboardEnter(s, ..) if self.surface.is_surface(s) => self.keyboard = true,
                WaylandEvent::KeyboardLeave(s) if self.surface.is_surface(s) => self.keyboard = false,
                _ => {}
            }
        }
        self.set_interactive(self.pointer_inside || self.keyboard);
    }

    /// Handles Wayland events for this surface; returns where it ended up
    /// if a move or resize just ended.
    fn handle(&mut self, app: &mut Application, events: &[WaylandEvent]) -> Option<panel::Geometry> {
        // Moving or resizing: follow the pointer.
        if let Some(drag) = self.content.panel_drag() {
            for e in events {
                if let WaylandEvent::RelativeMotion(dx, dy) = e {
                    self.place.drag(drag, *dx, *dy);
                }
            }
        }
        let content = &mut self.content;
        self.surface.handle_events(app, events, &mut |ui| content.ui(ui));
        self.content.take_panel_drag_ended().then(|| self.place.drag_ended())
    }
}

/// Who sent a request: the panel, or the desktop note of a note id.
#[derive(Clone, PartialEq, Eq)]
enum Origin {
    Panel,
    Note(String),
}

/// Every surface of the app, and the notes on the desktop.
struct Shell {
    app: Application,
    panel: Option<View<NotesApp>>,
    notes: Vec<View<DesktopNote>>,
    desktop: DesktopState,
    /// The desktop notes were put up (once the monitors are known).
    desktop_shown: bool,
    started: std::time::Instant,
    quit: bool,
}

impl Shell {
    /// Keeps running while something is on screen, or desktop notes wait
    /// for their monitor.
    fn alive(&self) -> bool {
        !self.quit && (self.panel.is_some() || !self.desktop.notes.is_empty())
    }

    fn open_panel(&mut self) {
        if self.panel.is_some() {
            return;
        }
        // A layer-shell panel rather than a window: it floats over the
        // windows of the focused monitor with no compositor rules, and moves
        // and resizes itself (see panel.rs). It takes the keyboard when
        // clicked, so the other windows stay usable.
        let layer = self.app.layer_shell.create_layer_surface(
            &self.app.qh,
            self.app.compositor_state.create_surface(&self.app.qh),
            Layer::Top,
            Some(NAMESPACE),
            None,
        );
        layer.set_keyboard_interactivity(KeyboardInteractivity::OnDemand);
        let place = Panel::main(layer.clone());
        let (width, height) = panel::DEFAULT_SIZE;
        let surface = EguiSurfaceState::new(&self.app, layer, width as u32, height as u32);
        let mut content = NotesApp::new();
        content.set_desktop(self.desktop.ids());
        self.panel = Some(View::new(surface, place, content, false, true));
    }

    fn close_panel(&mut self) {
        if let Some(mut view) = self.panel.take() {
            view.content.close_now();
            let requests = view.content.take_requests();
            drop(view);
            self.handle_requests(Origin::Panel, requests);
        }
    }

    fn output_named(&self, name: &str) -> Option<WlOutput> {
        let outputs = &self.app.output_state;
        outputs.outputs().find(|o| outputs.info(o).and_then(|i| i.name).as_deref() == Some(name))
    }

    fn output_name(&self, output: &WlOutput) -> Option<String> {
        self.app.output_state.info(output).and_then(|i| i.name)
    }

    /// Puts a desktop note on screen: on its monitor if it is plugged in,
    /// else on the focused one for now.
    fn show_note(&mut self, id: &str) {
        let Some(entry) = self.desktop.get(id).cloned() else { return };
        log::debug!("showing desktop note {id} ({entry:?})");
        let wanted = entry.output.as_deref().map(|name| (name, self.output_named(name)));
        let fallback = matches!(wanted, Some((_, None)));
        let output = wanted.and_then(|(_, o)| o);
        let layer = self.app.layer_shell.create_layer_surface(
            &self.app.qh,
            self.app.compositor_state.create_surface(&self.app.qh),
            Layer::Bottom,
            Some(desktop::NAMESPACE),
            output.as_ref(),
        );
        layer.set_keyboard_interactivity(KeyboardInteractivity::None);
        let cascade = self.notes.len() as i32;
        let place = Panel::new(layer.clone(), entry.geometry, desktop::SIZES, panel::Placement::Cascade(cascade));
        let (width, height) = desktop::SIZES.default;
        let surface = EguiSurfaceState::new(&self.app, layer, width as u32, height as u32);
        let content = DesktopNote::new(id, entry.tint);
        self.notes.push(View::new(surface, place, content, fallback, false));
    }

    /// Takes a desktop note's surface down (the note stays in the state).
    fn hide_note(&mut self, id: &str, save: bool) {
        if let Some(index) = self.notes.iter().position(|v| v.content.id() == id) {
            log::debug!("hiding desktop note {id}");
            let mut view = self.notes.remove(index);
            if save {
                view.content.close_now();
            }
            let requests = view.content.take_requests();
            drop(view);
            self.handle_requests(Origin::Note(id.to_owned()), requests);
        }
    }

    /// Shows the desktop notes that have no surface.
    fn show_missing_notes(&mut self) {
        let missing: Vec<String> = self
            .desktop
            .notes
            .iter()
            .filter(|e| !self.notes.iter().any(|v| v.content.id() == e.id))
            .map(|e| e.id.clone())
            .collect();
        for id in missing {
            self.show_note(&id);
        }
    }

    fn desktop_changed(&mut self) {
        self.desktop.save();
        let ids = self.desktop.ids();
        if let Some(panel) = &mut self.panel {
            panel.content.set_desktop(ids);
            panel.surface.request_frame();
        }
    }

    fn handle_requests(&mut self, origin: Origin, requests: Vec<Request>) {
        for request in requests {
            match request {
                Request::PinToDesktop(id) => {
                    if self.desktop.add(&id) {
                        self.show_note(&id);
                        self.desktop_changed();
                    }
                }
                Request::UnpinFromDesktop(id) => {
                    self.hide_note(&id, true);
                    if self.desktop.remove(&id) {
                        self.desktop_changed();
                    }
                }
                Request::Trashed(id) => {
                    // The file is gone: nothing to save.
                    self.hide_note(&id, false);
                    if self.desktop.forget(&id) {
                        self.desktop_changed();
                    }
                }
                Request::OpenInPanel(id) => {
                    self.open_panel();
                    if let Some(panel) = &mut self.panel {
                        panel.content.open_by_id(&id);
                        panel.surface.request_frame();
                    }
                }
                Request::Saved(id) => {
                    if origin != Origin::Panel
                        && let Some(panel) = &mut self.panel
                    {
                        panel.content.note_saved_elsewhere(&id);
                        panel.surface.request_frame();
                    }
                    for view in &mut self.notes {
                        if origin != Origin::Note(view.content.id().to_owned()) && view.content.id() == id {
                            view.content.note_saved_elsewhere();
                            view.surface.request_frame();
                        }
                    }
                }
            }
        }
    }

    fn on_wayland(&mut self, token: DispatchToken) {
        let mut events = self.app.dispatch_pending(token);

        // The first configure of each surface only measures its monitor: it
        // is taken out, the surface never draws at that size.
        events.retain(|e| match e {
            WaylandEvent::LayerShellConfigure(layer, config) => !self.takes_area(layer, config.new_size),
            _ => true,
        });

        let mut panel_requests = Vec::new();
        if let Some(view) = &mut self.panel {
            if let Some(geometry) = view.handle(&mut self.app, &events) {
                panel::save(geometry);
            }
            panel_requests = view.content.take_requests();
            // Esc, "Cerrar", or the compositor closed it (its monitor left).
            let closed = events
                .iter()
                .any(|e| matches!(e, WaylandEvent::LayerShellClosed(l) if view.is(l)));
            if view.content.close_requested() || closed {
                self.close_panel();
            }
        }
        self.handle_requests(Origin::Panel, panel_requests);

        let mut note_requests = Vec::new();
        let mut closed_notes = Vec::new();
        for view in &mut self.notes {
            let id = view.content.id().to_owned();
            view.track_focus(&events);
            if let Some(geometry) = view.handle(&mut self.app, &events)
                && let Some(entry) = self.desktop.get_mut(&id)
            {
                entry.geometry = Some(geometry);
                self.desktop.save();
            }
            if let Some(tint) = view.content.take_tint_change()
                && let Some(entry) = self.desktop.get_mut(&id)
            {
                entry.tint = tint;
                self.desktop.save();
            }
            note_requests.push((id.clone(), view.content.take_requests()));
            if events.iter().any(|e| matches!(e, WaylandEvent::LayerShellClosed(l) if view.is(l))) {
                closed_notes.push(id);
            }
        }
        for (id, requests) in note_requests {
            self.handle_requests(Origin::Note(id), requests);
        }

        // Monitors: remember where each note is, follow them when they come
        // and go.
        let mut show_again = false;
        for e in &events {
            match e {
                WaylandEvent::SurfaceEnteredOutput(surface, output) => {
                    let name = self.output_name(output);
                    if let Some(view) = self.notes.iter().find(|v| v.surface.is_surface(surface))
                        && !view.fallback
                        && let Some(entry) = self.desktop.get_mut(view.content.id())
                        && entry.output.is_none()
                        && name.is_some()
                    {
                        entry.output = name;
                        self.desktop.save();
                    }
                }
                WaylandEvent::OutputUpdated(output) => {
                    // Its size or scale may be new: what is on it measures
                    // the free area again (desktop notes about to go home
                    // are put up anew below anyway).
                    if let Some(panel) = &mut self.panel
                        && panel.surface.is_on(output)
                    {
                        panel.place.remeasure();
                    }
                    for view in &mut self.notes {
                        if view.surface.is_on(output) && !view.fallback {
                            view.place.remeasure();
                        }
                    }
                    self.move_notes_home(output, &mut show_again);
                }
                WaylandEvent::OutputCreated(output) => self.move_notes_home(output, &mut show_again),
                _ => {}
            }
        }
        for id in closed_notes {
            log::debug!("the compositor closed desktop note {id}");
            // Its monitor went away: it comes back on another one.
            self.hide_note(&id, true);
            show_again = true;
        }

        if show_again && self.desktop_shown {
            self.show_missing_notes();
        }
        self.show_desktop_when_ready();
    }

    /// Desktop notes shown elsewhere because `output` was gone: it is back
    /// (or got its name), so they go home.
    fn move_notes_home(&mut self, output: &WlOutput, show_again: &mut bool) {
        let Some(name) = self.output_name(output) else { return };
        let home: Vec<String> = self
            .notes
            .iter()
            .filter(|v| v.fallback)
            .filter(|v| self.desktop.get(v.content.id()).and_then(|e| e.output.as_deref()) == Some(name.as_str()))
            .map(|v| v.content.id().to_owned())
            .collect();
        for id in home {
            self.hide_note(&id, true);
            *show_again = true;
        }
    }

    /// Whether this configure of `layer` was the first one, which only
    /// measures the monitor's free area (see panel.rs).
    fn takes_area(&mut self, layer: &LayerSurface, size: (u32, u32)) -> bool {
        if let Some(view) = &mut self.panel
            && view.is(layer)
        {
            return view.place.take_area(size);
        }
        self.notes.iter_mut().find(|v| v.is(layer)).is_some_and(|v| v.place.take_area(size))
    }

    /// Puts the desktop notes up the first time, once the monitors' names
    /// are known (they arrive a few events after the monitors), so each note
    /// goes straight to its own monitor; or after a while without them.
    fn show_desktop_when_ready(&mut self) {
        if self.desktop_shown {
            return;
        }
        let outputs = &self.app.output_state;
        let named = outputs.outputs().next().is_some()
            && outputs.outputs().all(|o| outputs.info(&o).is_some_and(|i| i.name.is_some()));
        if named || self.started.elapsed() >= WAIT_FOR_OUTPUTS {
            self.desktop_shown = true;
            self.show_missing_notes();
        }
    }

    fn on_command(&mut self, command: Command) {
        match command {
            Command::Show => self.open_panel(),
            Command::Toggle => {
                if self.panel.is_some() {
                    self.close_panel();
                } else {
                    self.open_panel();
                }
            }
            Command::New | Command::Open(_) => {
                self.open_panel();
                if let Some(panel) = &mut self.panel {
                    panel.content.apply(command);
                }
            }
            Command::Desktop => {}
            Command::Quit => self.quit = true,
        }
        if let Some(panel) = &mut self.panel {
            panel.surface.request_frame();
        }
    }

    /// Saves every open note, before leaving.
    fn save_all(&mut self) {
        if let Some(panel) = &mut self.panel {
            panel.content.close_now();
        }
        for view in &mut self.notes {
            view.content.close_now();
        }
    }
}

/// SIGTERM (logout, shutdown, uwsm or systemd stopping the app), SIGINT
/// and SIGHUP end the app as `stickynotes quit` does: saving the notes
/// first. Without this the process dies on the spot, and whatever was typed
/// in the last moment (autosave waits for a pause) is lost.
///
/// The signals are blocked in this thread, and so in every thread started
/// after it, and one thread waits for them with `sigwait`: no handler runs
/// in the middle of other code. Child processes (wl-copy, xdg-open) start
/// with no signals blocked: `std::process::Command` resets the mask.
/// A second signal while saving exits at once.
fn quit_on_signals(on_signal: impl Fn() + Send + 'static) {
    // SAFETY: plain libc calls on a sigset_t owned here; `sigemptyset`
    // initializes it before any other use.
    let set = unsafe {
        let mut set: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut set);
        for signal in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
            libc::sigaddset(&mut set, signal);
        }
        if libc::pthread_sigmask(libc::SIG_BLOCK, &set, std::ptr::null_mut()) != 0 {
            log::warn!("cannot catch signals: the last edits are not saved at logout");
            return;
        }
        set
    };
    std::thread::spawn(move || {
        let mut received = 0;
        loop {
            let mut signal = 0;
            // SAFETY: `set` is initialized and outlives the call.
            if unsafe { libc::sigwait(&set, &mut signal) } != 0 {
                continue;
            }
            received += 1;
            if received > 1 {
                std::process::exit(128 + signal);
            }
            log::info!("signal {signal}: saving and quitting");
            on_signal();
        }
    });
}

fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();

    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let command = match args.as_slice() {
        [] => Command::Show,
        ["toggle"] => Command::Toggle,
        ["new"] => Command::New,
        ["open", id] => Command::Open((*id).to_owned()),
        ["desktop"] => Command::Desktop,
        ["quit"] => Command::Quit,
        // Undocumented: for checking the look without a window.
        ["--snapshot", file] => {
            let (w, h) = panel::DEFAULT_SIZE;
            let mut notes = NotesApp::new();
            let path = std::path::Path::new(file);
            if let Err(e) = snapshot::save(path, w as u32, h as u32, false, |ui| notes.ui(ui)) {
                eprintln!("stickynotes: {e}");
                std::process::exit(1);
            }
            return;
        }
        ["--snapshot-note", id, file, size @ ..] if size.len() <= 1 => {
            // Optional size: WIDTHxHEIGHT.
            let parsed = size.first().and_then(|s| s.split_once('x')).and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)));
            let (w, h): (i32, i32) = parsed.unwrap_or(desktop::SIZES.default);
            let tint = DesktopState::load().get(id).map(|e| e.tint).unwrap_or_default();
            let mut note = DesktopNote::new(id, tint);
            let path = std::path::Path::new(file);
            if let Err(e) = snapshot::save(path, w as u32, h as u32, true, |ui| note.ui(ui)) {
                eprintln!("stickynotes: {e}");
                std::process::exit(1);
            }
            return;
        }
        ["list", "--json"] => match list_json() {
            Ok(json) => {
                println!("{json}");
                return;
            }
            Err(e) => {
                eprintln!("stickynotes: {e}");
                std::process::exit(1);
            }
        },
        ["-h" | "--help"] => {
            println!("{USAGE}");
            return;
        }
        ["-V" | "--version"] => {
            println!("stickynotes {}", env!("CARGO_PKG_VERSION"));
            return;
        }
        _ => {
            eprintln!("stickynotes: invalid arguments\n\n{USAGE}");
            std::process::exit(2);
        }
    };

    // Already running: hand it the command.
    if ipc::send(&command) {
        return;
    }
    let desktop = DesktopState::load();
    match command {
        // Nothing running to close.
        Command::Quit => return,
        // Nothing to show.
        Command::Desktop if desktop.notes.is_empty() => return,
        _ => {}
    }

    let (tx, rx) = std::sync::mpsc::channel::<LoopEvent>();
    // Before any other thread starts: they inherit the blocked signals.
    let signal_tx = tx.clone();
    quit_on_signals(move || {
        let _ = signal_tx.send(LoopEvent::Command(Command::Quit));
    });
    let wayland_tx = tx.clone();
    // Before connecting to Wayland: if another instance started at the same
    // moment and got the socket first, the command goes to it.
    let server = match ipc::serve(move |command| {
        let _ = tx.send(LoopEvent::Command(command));
    }) {
        Ok(server) => Some(server),
        Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => {
            // Its socket is up; give it a moment to answer.
            for _ in 0..20 {
                if ipc::send(&command) {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            log::warn!("another instance holds the socket but does not answer: going on without it");
            None
        }
        Err(e) => {
            log::warn!("no single-instance socket: {e}");
            None
        }
    };
    let mut app = Application::new(move |token| {
        let _ = wayland_tx.send(LoopEvent::Wayland(token));
    });
    app.run_dispatcher();

    let mut shell = Shell {
        app,
        panel: None,
        notes: Vec::new(),
        desktop,
        desktop_shown: false,
        started: std::time::Instant::now(),
        quit: false,
    };
    // A fresh start has nothing to close: `toggle` opens.
    match command {
        Command::Toggle => shell.on_command(Command::Show),
        command => shell.on_command(command),
    }

    let mut disconnected = false;
    while shell.alive() {
        // Until the desktop notes are up, wake up now and then to check.
        let event = if shell.desktop_shown {
            rx.recv().ok()
        } else {
            match rx.recv_timeout(std::time::Duration::from_millis(100)) {
                Ok(event) => Some(event),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    shell.show_desktop_when_ready();
                    continue;
                }
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => None,
            }
        };
        let Some(event) = event else {
            // The Wayland reader thread ended: the connection is gone.
            disconnected = true;
            break;
        };
        if shell.app.is_disconnected() {
            // Hyprland quit or crashed: save and leave, so the next start
            // isn't handed to an instance that can't show anything.
            disconnected = true;
            break;
        }
        match event {
            LoopEvent::Wayland(token) => shell.on_wayland(token),
            LoopEvent::Command(command) => shell.on_command(command),
        }
    }

    shell.save_all();
    // Other instances may start now: they get no answer from this one.
    drop(server);
    // Text copied here would leave with the app: wl-copy keeps it. Not
    // when the compositor is gone (there is no clipboard then).
    if !disconnected
        && let Some(text) = shell.app.clipboard_text()
        && let Err(e) = clipboard::hand_over_text(text)
    {
        log::warn!("could not hand the copied text to wl-copy: {e}");
    }
    // The Wayland reader thread is blocked in a read; leave without joining it.
    std::process::exit(if disconnected { 1 } else { 0 });
}
