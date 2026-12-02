mod clipboard;
mod doc;
mod editor;
mod fonts;
mod images;
mod ipc;
mod markdown;
mod store;
mod theme;
mod ui;
mod wayland;

use ipc::Command;
use smithay_client_toolkit::shell::WaylandSurface;
use smithay_client_toolkit::shell::xdg::window::WindowDecorations;
use wayland::Application;
use wayland::DispatchToken;
use wayland::EguiSurfaceState;
use wayland::WaylandEvent;

/// Hyprland window rules can match this.
const APP_ID: &str = "stickynotes";

const USAGE: &str = "Uso:
  stickynotes                abre la ventana de notas
  stickynotes new            crea una nota y la abre
  stickynotes open <id>      abre la nota <id>
  stickynotes list --json    lista las notas (id, título, modificada) y sale
  stickynotes --font-lab     abre la prueba de fuentes

Si ya hay una ventana abierta, el comando va a esa ventana.";

/// What wakes the main loop.
enum LoopEvent {
    Wayland(DispatchToken),
    Command(Command),
}

fn list_json() -> Result<String, String> {
    let store = store::Store::open().map_err(|e| e.to_string())?;
    let notes = store.list().map_err(|e| e.to_string())?;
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
            })
        })
        .collect();
    serde_json::to_string(&entries).map_err(|e| e.to_string())
}

fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();

    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let mut view = ui::View::Notes;
    let command = match args.as_slice() {
        [] => Command::Show,
        ["new"] => Command::New,
        ["open", id] => Command::Open((*id).to_owned()),
        ["--font-lab"] => {
            view = ui::View::FontLab;
            Command::Show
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
        _ => {
            eprintln!("stickynotes: argumentos no válidos\n\n{USAGE}");
            std::process::exit(2);
        }
    };

    // Already running: hand it the command.
    if view == ui::View::Notes && ipc::send(&command) {
        return;
    }

    let (tx, rx) = std::sync::mpsc::channel::<LoopEvent>();
    let wayland_tx = tx.clone();
    let mut app = Application::new(move |token| {
        let _ = wayland_tx.send(LoopEvent::Wayland(token));
    });
    let server = match ipc::serve(move |command| {
        let _ = tx.send(LoopEvent::Command(command));
    }) {
        Ok(server) => Some(server),
        Err(e) => {
            log::warn!("no single-instance socket: {e}");
            None
        }
    };

    let window = app.xdg_shell.create_window(
        app.compositor_state.create_surface(&app.qh),
        WindowDecorations::ServerDefault,
        &app.qh,
    );
    window.set_title("Notas");
    window.set_app_id(APP_ID);
    window.set_min_size(Some((520, 360)));
    window.commit();

    let mut surface = EguiSurfaceState::new(&app, &window, 960, 640);
    let mut notes = ui::NotesApp::new(view);
    notes.apply(command);

    app.run_dispatcher();

    while let Ok(event) = rx.recv() {
        match event {
            LoopEvent::Wayland(token) => {
                let events = app.dispatch_pending(token);
                surface.handle_events(&mut app, &events, &mut |ui| notes.ui(ui));
                if events
                    .iter()
                    .any(|e| matches!(e, WaylandEvent::WindowRequestClose(_)))
                {
                    break;
                }
            }
            LoopEvent::Command(command) => {
                notes.apply(command);
                surface.request_frame();
            }
        }
    }

    notes.save_now();
    drop(server);
    // The Wayland reader thread is blocked in a read; leave without joining it.
    std::process::exit(0);
}
