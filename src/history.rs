//! Undo and redo for a whole note: text, images and formatting.
//!
//! The history keeps whole copies of the note's blocks (notes are small).
//! Typing in one text block is grouped: keystrokes less than a second apart
//! are one step, so Ctrl+Z takes back a burst of typing, not one letter.

use crate::doc::Block;
use std::time::Duration;
use std::time::Instant;

/// Most steps kept.
const LIMIT: usize = 300;
/// Edits to the same block closer than this are one step.
const GROUP: Duration = Duration::from_millis(1000);

/// Where the cursor was: a text block, and the selection in it (anchor and
/// cursor, in characters).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Caret {
    pub uid: u64,
    pub anchor: usize,
    pub at: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Snapshot {
    pub blocks: Vec<Block>,
    pub caret: Option<Caret>,
    pub selected_image: Option<u64>,
}

/// A step back or forward: the note to show, and whether the change between
/// it and the current one came from outside the app (the file changed on
/// disk), not from the editor.
type Step = (Snapshot, bool);

pub struct History {
    undo: Vec<Step>,
    redo: Vec<Step>,
    /// The note as it is now, with the cursor as of the last frame.
    current: Snapshot,
    /// The block (or image) the last edit was in, and when: the next edit
    /// there joins the same step.
    last_group: Option<(u64, Instant)>,
}

impl History {
    pub fn new(current: Snapshot) -> Self {
        Self { undo: Vec::new(), redo: Vec::new(), current, last_group: None }
    }

    /// The note after an edit. `group` names what was edited when the edit
    /// is one of a series (typing in a block, dragging an image's size), so
    /// the series is one step; `None` makes a step of its own.
    pub fn record(&mut self, now: Snapshot, group: Option<u64>) {
        self.record_change(now, group, false);
    }

    /// The note as it was reloaded from disk: a step of its own, undone
    /// like any other, but known to have come from outside.
    pub fn record_external(&mut self, now: Snapshot) {
        self.record_change(now, None, true);
    }

    fn record_change(&mut self, now: Snapshot, group: Option<u64>, external: bool) {
        if now.blocks == self.current.blocks {
            self.moved(now.caret, now.selected_image);
            return;
        }
        let joins = match (group, self.last_group) {
            (Some(target), Some((last, at))) => target == last && at.elapsed() < GROUP,
            _ => false,
        };
        let before = std::mem::replace(&mut self.current, now);
        if !joins {
            self.undo.push((before, external));
            if self.undo.len() > LIMIT {
                self.undo.remove(0);
            }
        }
        self.redo.clear();
        self.last_group = group.map(|g| (g, Instant::now()));
    }

    /// The cursor moved without editing.
    pub fn moved(&mut self, caret: Option<Caret>, selected_image: Option<u64>) {
        self.current.caret = caret;
        self.current.selected_image = selected_image;
    }

    /// Goes one step back; returns the note to show, and whether that takes
    /// back a change made outside the app.
    pub fn undo(&mut self) -> Option<(&Snapshot, bool)> {
        let (previous, external) = self.undo.pop()?;
        let current = std::mem::replace(&mut self.current, previous);
        self.redo.push((current, external));
        self.last_group = None;
        Some((&self.current, external))
    }

    /// Goes one step forward again; returns the note to show, and whether
    /// that brings back a change made outside the app.
    pub fn redo(&mut self) -> Option<(&Snapshot, bool)> {
        let (next, external) = self.redo.pop()?;
        let current = std::mem::replace(&mut self.current, next);
        self.undo.push((current, external));
        self.last_group = None;
        Some((&self.current, external))
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snap(text: &str) -> Snapshot {
        Snapshot {
            blocks: vec![Block::Text { uid: 1, text: text.into(), implicit: false }],
            caret: None,
            selected_image: None,
        }
    }

    fn text(s: Option<(&Snapshot, bool)>) -> String {
        match s.map(|(s, _)| &s.blocks[0]) {
            Some(Block::Text { text, .. }) => text.clone(),
            _ => "<none>".into(),
        }
    }

    #[test]
    fn typing_is_grouped_and_structural_edits_are_not() {
        let mut h = History::new(snap(""));
        h.record(snap("h"), Some(1));
        h.record(snap("ho"), Some(1));
        h.record(snap("hola"), Some(1));
        h.record(snap("hola!"), None);
        assert_eq!(text(h.undo()), "hola");
        assert_eq!(text(h.undo()), "");
        assert!(h.undo().is_none());
        assert_eq!(text(h.redo()), "hola");
        assert_eq!(text(h.redo()), "hola!");
        assert!(h.redo().is_none());
    }

    #[test]
    fn a_new_edit_drops_the_redo_steps() {
        let mut h = History::new(snap("a"));
        h.record(snap("ab"), None);
        h.undo();
        h.record(snap("ac"), None);
        assert!(!h.can_redo());
        assert_eq!(text(h.undo()), "a");
    }
}
