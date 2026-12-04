//! What a view (the panel, a note on the desktop) asks of the main loop,
//! which owns every surface.

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    /// Show this note on the desktop.
    PinToDesktop(String),
    /// Stop showing this note on the desktop.
    UnpinFromDesktop(String),
    /// Open this note in the panel (opening the panel if needed).
    OpenInPanel(String),
    /// This note's file was written: other views of it should reread it.
    Saved(String),
    /// This note went to the trash.
    Trashed(String),
}
