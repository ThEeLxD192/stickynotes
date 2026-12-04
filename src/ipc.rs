//! Single instance: the first `stickynotes` listens on a Unix socket, and
//! later invocations (from the bar, a keybinding, a terminal) hand their
//! command to it instead of opening another window.

use std::io;
use std::io::BufRead;
use std::io::BufReader;
use std::io::Write;
use std::os::unix::net::UnixListener;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::time::Duration;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    /// Just bring up the window.
    Show,
    /// Create a note and open it.
    New,
    /// Open the note with this id.
    Open(String),
    /// Close the panel if it is open (a fresh start just shows it).
    Toggle,
    /// Show the notes pinned to the desktop, without the panel (at login).
    Desktop,
    /// Close the panel and the desktop notes, and exit.
    Quit,
}

impl Command {
    fn to_line(&self) -> String {
        match self {
            Command::Show => "show".to_owned(),
            Command::New => "new".to_owned(),
            Command::Open(id) => format!("open {id}"),
            Command::Toggle => "toggle".to_owned(),
            Command::Desktop => "desktop".to_owned(),
            Command::Quit => "quit".to_owned(),
        }
    }

    fn parse(line: &str) -> Option<Self> {
        let line = line.trim();
        match line.split_once(' ') {
            Some(("open", id)) if !id.trim().is_empty() => Some(Command::Open(id.trim().to_owned())),
            None if line == "show" => Some(Command::Show),
            None if line == "new" => Some(Command::New),
            None if line == "toggle" => Some(Command::Toggle),
            None if line == "desktop" => Some(Command::Desktop),
            None if line == "quit" => Some(Command::Quit),
            _ => None,
        }
    }
}

fn socket_path() -> PathBuf {
    // For tests next to a running instance.
    if let Some(path) = std::env::var_os("STICKYNOTES_SOCKET") {
        return PathBuf::from(path);
    }
    match std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).filter(|p| p.is_absolute()) {
        Some(dir) => dir.join("stickynotes.sock"),
        None => {
            use std::os::unix::fs::MetadataExt;
            let uid = std::fs::metadata("/proc/self").map(|m| m.uid()).unwrap_or(0);
            std::env::temp_dir().join(format!("stickynotes-{uid}.sock"))
        }
    }
}

/// Hands `command` to a running instance. `false` if there is none.
pub fn send(command: &Command) -> bool {
    let Ok(mut stream) = UnixStream::connect(socket_path()) else {
        return false;
    };
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    if writeln!(stream, "{}", command.to_line()).is_err() {
        return false;
    }
    let mut reply = String::new();
    BufReader::new(stream).read_line(&mut reply).is_ok() && reply.trim() == "ok"
}

/// Listens for commands while alive; removes the socket when dropped.
pub struct Server {
    path: PathBuf,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// Starts listening; `on_command` runs on the listener thread.
pub fn serve(on_command: impl Fn(Command) + Send + 'static) -> io::Result<Server> {
    let path = socket_path();
    // A socket file nobody answers on is left over from a crash.
    if path.exists() && UnixStream::connect(&path).is_err() {
        std::fs::remove_file(&path)?;
    }
    let listener = UnixListener::bind(&path)?;
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(stream) = stream else { continue };
            let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
            let mut line = String::new();
            let mut reader = BufReader::new(&stream);
            if reader.read_line(&mut line).is_err() {
                continue;
            }
            let reply = match Command::parse(&line) {
                Some(command) => {
                    on_command(command);
                    "ok"
                }
                None => "error: unknown command",
            };
            let _ = writeln!(&stream, "{reply}");
        }
    });
    Ok(Server { path })
}

#[cfg(test)]
mod tests {
    use super::Command;

    #[test]
    fn commands_round_trip() {
        for command in [
            Command::Show,
            Command::New,
            Command::Toggle,
            Command::Desktop,
            Command::Quit,
            Command::Open("2026-12-01_21-40-05".into()),
        ] {
            assert_eq!(Command::parse(&command.to_line()), Some(command));
        }
        assert_eq!(Command::parse("open "), None);
        assert_eq!(Command::parse("borrar todo"), None);
    }
}
