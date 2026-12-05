//! Where a surface (the panel, a note on the desktop) is and how big: a
//! layer-shell surface can't be moved or resized by the compositor, so the
//! app does it, anchoring it to the top-left corner of the monitor's free
//! area and changing its margins.
//!
//! The free area (the monitor minus the bar) is measured once at startup:
//! the panel first asks to fill it, and the compositor's answer is its size.
//! Nothing is drawn with that size; the panel is resized right away.
//!
//! The panel's position and size are kept in
//! `$XDG_STATE_HOME/stickynotes/panel.json`; desktop notes keep theirs in
//! `desktop.json` (see desktop.rs).

use serde::Deserialize;
use serde::Serialize;
use smithay_client_toolkit::shell::WaylandSurface;
use smithay_client_toolkit::shell::wlr_layer::Anchor;
use smithay_client_toolkit::shell::wlr_layer::LayerSurface;

pub const DEFAULT_SIZE: (i32, i32) = (960, 640);
pub const MIN_SIZE: (i32, i32) = (520, 360);

/// Where a surface goes the first time, with no saved place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Placement {
    Centered,
    /// Near the top-right corner, `n` steps down and left (so new notes
    /// don't cover each other).
    Cascade(i32),
}

/// How big a surface starts and how small it can get.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sizes {
    pub default: (i32, i32),
    pub min: (i32, i32),
}

pub const PANEL_SIZES: Sizes = Sizes { default: DEFAULT_SIZE, min: MIN_SIZE };

/// What a drag on the panel's edges or toolbar does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Drag {
    Move,
    /// Which sides grow: right edge, bottom edge, or both (the corner).
    Resize { width: bool, height: bool },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Geometry {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl Geometry {
    /// Kept inside `area`, no smaller than `min` when it fits.
    fn clamped(self, area: (i32, i32), min: (i32, i32)) -> Geometry {
        let width = self.width.max(min.0).min(area.0);
        let height = self.height.max(min.1).min(area.1);
        Geometry {
            x: self.x.clamp(0, area.0 - width),
            y: self.y.clamp(0, area.1 - height),
            width,
            height,
        }
    }

    fn placed(area: (i32, i32), sizes: Sizes, placement: Placement) -> Geometry {
        let (width, height) = sizes.default;
        let g = match placement {
            Placement::Centered => Geometry { x: (area.0 - width) / 2, y: (area.1 - height) / 2, width, height },
            Placement::Cascade(n) => {
                let step = 32 * (n % 8);
                Geometry { x: area.0 - width - 40 - step, y: 40 + step, width, height }
            }
        };
        g.clamped(area, sizes.min)
    }
}

pub struct Panel {
    layer: LayerSurface,
    /// Free area of the monitor; None until the compositor tells.
    area: Option<(i32, i32)>,
    geometry: Geometry,
    /// Sub-pixel motion not applied yet.
    remainder: (f64, f64),
    /// Where it was put (read at start, or the last move or resize): each
    /// measure of the screen fits this, not the place a smaller screen
    /// pushed it to.
    saved: Option<Geometry>,
    sizes: Sizes,
    placement: Placement,
}

impl Panel {
    /// Asks to fill the free area, to learn its size (see the module docs).
    /// Once known, the surface goes to `saved`, or to `placement`.
    pub fn new(layer: LayerSurface, saved: Option<Geometry>, sizes: Sizes, placement: Placement) -> Self {
        layer.set_anchor(Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT);
        layer.set_size(0, 0);
        layer.commit();
        let (width, height) = sizes.default;
        Panel {
            layer,
            area: None,
            geometry: Geometry { x: 0, y: 0, width, height },
            remainder: (0.0, 0.0),
            saved,
            sizes,
            placement,
        }
    }

    /// The panel, at its saved place.
    pub fn main(layer: LayerSurface) -> Self {
        Self::new(layer, load(), PANEL_SIZES, Placement::Centered)
    }



    /// The first configure gives the free area; it is not for drawing.
    /// Returns true if `size` was that one.
    pub fn take_area(&mut self, size: (u32, u32)) -> bool {
        if self.area.is_some() {
            log::trace!("configure {size:?} (area already known)");
            return false;
        }
        let area = (size.0.max(1) as i32, size.1.max(1) as i32);
        self.area = Some(area);
        self.geometry = match self.saved {
            Some(saved) => saved.clamped(area, self.sizes.min),
            None => Geometry::placed(area, self.sizes, self.placement),
        };
        log::debug!("free area {area:?}: placing at {:?}", self.geometry);
        self.layer.set_anchor(Anchor::TOP | Anchor::LEFT);
        self.apply();
        true
    }

    /// Moves or resizes by a pointer motion, in logical pixels.
    pub fn drag(&mut self, drag: Drag, dx: f64, dy: f64) {
        let Some(area) = self.area else { return };
        let (rx, ry) = (self.remainder.0 + dx, self.remainder.1 + dy);
        let (dx, dy) = (rx.trunc() as i32, ry.trunc() as i32);
        self.remainder = (rx.fract(), ry.fract());
        if dx == 0 && dy == 0 {
            return;
        }
        let mut g = self.geometry;
        match drag {
            Drag::Move => {
                g.x += dx;
                g.y += dy;
            }
            Drag::Resize { width, height } => {
                if width {
                    g.width = (g.width + dx).min(area.0 - g.x);
                }
                if height {
                    g.height = (g.height + dy).min(area.1 - g.y);
                }
            }
        }
        let g = g.clamped(area, self.sizes.min);
        if g != self.geometry {
            self.geometry = g;
            self.apply();
        }
    }

    /// A move or resize ended; returns where the surface is now, to keep.
    /// The monitor changed (resolution, scale, reserved bars): measures its
    /// free area again, as on the first configure. The panel goes where it
    /// was last put, as far as it fits: shrinking the screen and growing it
    /// back leaves it where it started, not where the small screen pushed it.
    pub fn remeasure(&mut self) {
        if self.area.is_none() {
            // Not measured yet: the first configure will.
            return;
        }
        self.area = None;
        self.layer.set_anchor(Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT);
        self.layer.set_margin(0, 0, 0, 0);
        self.layer.set_size(0, 0);
        self.layer.commit();
    }

    pub fn drag_ended(&mut self) -> Geometry {
        self.remainder = (0.0, 0.0);
        // Where it was put: what a change of screen goes back to.
        self.saved = Some(self.geometry);
        self.geometry
    }

    fn apply(&self) {
        let g = self.geometry;
        self.layer.set_size(g.width as u32, g.height as u32);
        self.layer.set_margin(g.y, 0, 0, g.x);
        self.layer.commit();
    }
}

fn load() -> Option<Geometry> {
    serde_json::from_slice(&std::fs::read(crate::store::state_file("panel.json")?).ok()?).ok()
}

/// Keeps the panel's place for next time.
pub fn save(geometry: Geometry) {
    crate::store::write_state("panel.json", &serde_json::to_vec(&geometry).unwrap_or_default());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn geometry_stays_on_screen() {
        let area = (1920, 1040);
        let g = Geometry { x: 1500, y: -20, width: 960, height: 200 }.clamped(area, MIN_SIZE);
        assert_eq!(g, Geometry { x: 960, y: 0, width: 960, height: 360 });
        let g = Geometry::placed((800, 600), PANEL_SIZES, Placement::Centered);
        assert_eq!(g, Geometry { x: 0, y: 0, width: 800, height: 600 });
        let note = Sizes { default: (300, 260), min: (200, 140) };
        let g = Geometry::placed(area, note, Placement::Cascade(1));
        assert_eq!(g, Geometry { x: 1920 - 300 - 40 - 32, y: 72, width: 300, height: 260 });
    }
}
