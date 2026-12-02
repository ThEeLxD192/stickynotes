mod clipboard;
mod doc;
mod editor;
mod fonts;
mod images;
mod markdown;
mod store;
mod theme;
mod ui;
mod wayland;

use smithay_client_toolkit::shell::WaylandSurface;
use smithay_client_toolkit::shell::xdg::window::WindowDecorations;
use wayland::Application;
use wayland::DispatchToken;
use wayland::EguiSurfaceState;
use wayland::WaylandEvent;

/// Hyprland window rules can match this.
const APP_ID: &str = "stickynotes";

fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();

    let mut view = ui::View::Notes;
    for arg in std::env::args().skip(1) {
        match arg.as_str() {
            "--font-lab" => view = ui::View::FontLab,
            "-h" | "--help" => {
                println!("Uso: stickynotes [--font-lab]");
                return;
            }
            other => {
                eprintln!("stickynotes: opción desconocida '{other}' (prueba --help)");
                std::process::exit(2);
            }
        }
    }

    let (tx, rx) = std::sync::mpsc::channel::<DispatchToken>();
    let mut app = Application::new(move |token| {
        let _ = tx.send(token);
    });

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

    app.run_dispatcher();

    while let Ok(token) = rx.recv() {
        let events = app.dispatch_pending(token);
        surface.handle_events(&mut app, &events, &mut |ui| notes.ui(ui));
        if events
            .iter()
            .any(|e| matches!(e, WaylandEvent::WindowRequestClose(_)))
        {
            break;
        }
    }

    notes.save_now();
    // The Wayland reader thread is blocked in a read; leave without joining it.
    std::process::exit(0);
}
