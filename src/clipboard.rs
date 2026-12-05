//! Images in the clipboard, through wl-clipboard (`wl-paste`, `wl-copy`).
//! Text paste goes through the Wayland backend; this only covers images.

use std::io;
use std::path::Path;
use std::path::PathBuf;
use std::process::Command;
use std::process::Stdio;

/// What a paste would bring in, when it is not plain text.
pub enum ImagePaste {
    /// Image data, with its MIME type (`image/png`, ...).
    Data(String),
    /// Image files copied in a file manager.
    Files(Vec<PathBuf>),
}

const IMAGE_EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "webp", "gif", "bmp"];

pub fn is_image_file(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| IMAGE_EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
}

fn list_types() -> Vec<String> {
    Command::new("wl-paste")
        .arg("--list-types")
        .stderr(Stdio::null())
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).lines().map(str::to_owned).collect())
        .unwrap_or_default()
}

/// `file:///a%20b.png` → `/a b.png`.
fn file_uri_to_path(uri: &str) -> Option<PathBuf> {
    let rest = uri.trim().strip_prefix("file://")?;
    let rest = rest.strip_prefix("localhost").unwrap_or(rest);
    let bytes = rest.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && let Some(hex) = rest.get(i + 1..i + 3)
            && let Ok(b) = u8::from_str_radix(hex, 16)
        {
            out.push(b);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    Some(PathBuf::from(String::from_utf8(out).ok()?))
}

/// Image files in a `text/uri-list` payload.
pub fn image_files_in_uri_list(list: &str) -> Vec<PathBuf> {
    list.lines()
        .filter(|l| !l.starts_with('#'))
        .filter_map(file_uri_to_path)
        .filter(|p| is_image_file(p) && p.is_file())
        .collect()
}

/// Checks the clipboard for an image. `None` means: paste as text.
pub fn image_paste() -> Option<ImagePaste> {
    let types = list_types();
    let preferred = ["image/png", "image/jpeg", "image/webp", "image/gif", "image/bmp"];
    if let Some(mime) = preferred
        .iter()
        .find(|m| types.iter().any(|t| t == *m))
        .map(|m| m.to_string())
        .or_else(|| types.iter().find(|t| t.starts_with("image/")).cloned())
    {
        return Some(ImagePaste::Data(mime));
    }
    if types.iter().any(|t| t == "text/uri-list") {
        let out = Command::new("wl-paste")
            .args(["--no-newline", "--type", "text/uri-list"])
            .stderr(Stdio::null())
            .output()
            .ok()?;
        let files = image_files_in_uri_list(&String::from_utf8_lossy(&out.stdout));
        if !files.is_empty() {
            return Some(ImagePaste::Files(files));
        }
    }
    None
}

/// The clipboard's data of type `mime`.
pub fn read(mime: &str) -> io::Result<Vec<u8>> {
    let out = Command::new("wl-paste")
        .args(["--no-newline", "--type", mime])
        .stderr(Stdio::null())
        .output()?;
    if !out.status.success() || out.stdout.is_empty() {
        return Err(io::Error::other(format!("el portapapeles no tiene {mime}")));
    }
    Ok(out.stdout)
}

pub fn extension_for(mime: &str) -> &'static str {
    match mime {
        "image/jpeg" => "jpg",
        "image/webp" => "webp",
        "image/gif" => "gif",
        "image/bmp" => "bmp",
        _ => "png",
    }
}

fn mime_for(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).as_deref() {
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("webp") => "image/webp",
        Some("gif") => "image/gif",
        Some("bmp") => "image/bmp",
        _ => "image/png",
    }
}

/// Puts an image file in the clipboard. wl-copy stays in the background to
/// serve it, as it does from a terminal.
pub fn copy_image(path: &Path) -> io::Result<()> {
    let file = std::fs::File::open(path)?;
    spawn_reaped(
        Command::new("wl-copy")
            .args(["--type", mime_for(path)])
            .stdin(file),
    )
}

/// Hands text this app copied to `wl-copy`, which keeps serving it after
/// the app quits: on Wayland the clipboard is served by whoever copied, and
/// it would be gone with us.
pub fn hand_over_text(text: &str) -> io::Result<()> {
    use std::io::Write;
    let mut child = Command::new("wl-copy")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    child.stdin.take().expect("piped stdin").write_all(text.as_bytes())?;
    // wl-copy reads its input, then goes to the background and exits here:
    // once it has, the clipboard is in its hands.
    child.wait()?;
    Ok(())
}

/// Starts a helper and reaps it when it exits, so it never lingers as a
/// zombie.
fn spawn_reaped(cmd: &mut Command) -> io::Result<()> {
    let mut child = cmd.stdout(Stdio::null()).stderr(Stdio::null()).spawn()?;
    std::thread::spawn(move || child.wait());
    Ok(())
}

/// Opens a file with the default application.
pub fn open_externally(path: &Path) -> io::Result<()> {
    spawn_reaped(Command::new("xdg-open").arg(path))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uri_list_decodes_paths() {
        assert_eq!(file_uri_to_path("file:///home/u/mis%20fotos/a.png"), Some("/home/u/mis fotos/a.png".into()));
        assert_eq!(file_uri_to_path("https://x/a.png"), None);
        assert!(is_image_file(Path::new("/x/A.JPG")));
        assert!(!is_image_file(Path::new("/x/a.txt")));
    }
}
