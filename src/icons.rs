//! Small line icons, painted: they don't depend on what symbols the system
//! fonts happen to have.

use egui::Color32;
use egui::Pos2;
use egui::Rect;
use egui::Stroke;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    Undo,
    Redo,
    Sort,
    List,
    Task,
    Quote,
    Link,
    Trash,
    Pin,
    Close,
    /// A box with an arrow out of it: open elsewhere.
    Open,
    /// Three dots: more buttons than fit.
    More,
    /// An arrow to the left: go back.
    Back,
}

/// Size of the drawing inside its rect.
const SIDE: f32 = 15.0;

pub fn paint(painter: &egui::Painter, rect: Rect, icon: Icon, color: Color32) {
    let origin = rect.center() - egui::vec2(SIDE, SIDE) / 2.0;
    let p = |x: f32, y: f32| Pos2::new(origin.x + x * SIDE, origin.y + y * SIDE);
    let stroke = Stroke::new(1.5, color);
    let line = |points: Vec<Pos2>| painter.add(egui::Shape::line(points, stroke));
    let arc = |cx: f32, cy: f32, r: f32, from: f32, to: f32| -> Vec<Pos2> {
        (0..=12)
            .map(|i| {
                let a = from + (to - from) * i as f32 / 12.0;
                p(cx + r * a.cos(), cy + r * a.sin())
            })
            .collect()
    };
    use std::f32::consts::FRAC_PI_2;
    match icon {
        Icon::Undo | Icon::Redo => {
            // Drawn as undo; redo is its mirror image.
            let flip = |pts: Vec<Pos2>| -> Vec<Pos2> {
                if icon == Icon::Redo {
                    pts.into_iter().map(|q| Pos2::new(2.0 * rect.center().x - q.x, q.y)).collect()
                } else {
                    pts
                }
            };
            line(flip(vec![p(0.36, 0.16), p(0.12, 0.38), p(0.36, 0.6)]));
            let mut path = vec![p(0.13, 0.38)];
            path.extend(arc(0.6, 0.6, 0.22, -FRAC_PI_2, FRAC_PI_2));
            path.push(p(0.32, 0.82));
            line(flip(path));
        }
        Icon::Sort => {
            line(vec![p(0.32, 0.86), p(0.32, 0.14)]);
            line(vec![p(0.14, 0.32), p(0.32, 0.14), p(0.5, 0.32)]);
            line(vec![p(0.68, 0.14), p(0.68, 0.86)]);
            line(vec![p(0.5, 0.68), p(0.68, 0.86), p(0.86, 0.68)]);
        }
        Icon::List => {
            for y in [0.24, 0.5, 0.76] {
                painter.circle_filled(p(0.16, y), 1.6, color);
                line(vec![p(0.36, y), p(0.9, y)]);
            }
        }
        Icon::Task => {
            painter.rect_stroke(
                Rect::from_min_max(p(0.12, 0.12), p(0.88, 0.88)),
                3.0,
                stroke,
                egui::StrokeKind::Middle,
            );
            line(vec![p(0.3, 0.52), p(0.45, 0.67), p(0.72, 0.36)]);
        }
        Icon::Quote => {
            painter.rect_filled(Rect::from_min_max(p(0.12, 0.16), p(0.24, 0.84)), 1.0, color);
            line(vec![p(0.38, 0.3), p(0.88, 0.3)]);
            line(vec![p(0.38, 0.5), p(0.88, 0.5)]);
            line(vec![p(0.38, 0.7), p(0.72, 0.7)]);
        }
        Icon::Link => {
            for (x0, x1) in [(0.06, 0.58), (0.42, 0.94)] {
                painter.rect_stroke(
                    Rect::from_min_max(p(x0, 0.32), p(x1, 0.68)),
                    0.18 * SIDE,
                    stroke,
                    egui::StrokeKind::Middle,
                );
            }
        }
        Icon::Trash => {
            line(vec![p(0.12, 0.24), p(0.88, 0.24)]);
            line(vec![p(0.38, 0.24), p(0.38, 0.12), p(0.62, 0.12), p(0.62, 0.24)]);
            line(vec![p(0.22, 0.24), p(0.28, 0.88), p(0.72, 0.88), p(0.78, 0.24)]);
            line(vec![p(0.43, 0.4), p(0.43, 0.74)]);
            line(vec![p(0.57, 0.4), p(0.57, 0.74)]);
        }
        Icon::Pin => {
            // A push pin: round head, a collar, the needle.
            painter.circle_filled(p(0.5, 0.26), 0.2 * SIDE, color);
            line(vec![p(0.22, 0.56), p(0.78, 0.56)]);
            line(vec![p(0.5, 0.56), p(0.5, 0.96)]);
        }
        Icon::Close => {
            line(vec![p(0.22, 0.22), p(0.78, 0.78)]);
            line(vec![p(0.78, 0.22), p(0.22, 0.78)]);
        }
        Icon::More => {
            for x in [0.2, 0.5, 0.8] {
                painter.circle_filled(p(x, 0.5), 1.6, color);
            }
        }
        Icon::Back => {
            line(vec![p(0.84, 0.5), p(0.16, 0.5)]);
            line(vec![p(0.42, 0.24), p(0.16, 0.5), p(0.42, 0.76)]);
        }
        Icon::Open => {
            line(vec![p(0.48, 0.18), p(0.16, 0.18), p(0.16, 0.84), p(0.82, 0.84), p(0.82, 0.52)]);
            line(vec![p(0.46, 0.54), p(0.86, 0.14)]);
            line(vec![p(0.58, 0.14), p(0.86, 0.14), p(0.86, 0.42)]);
        }
    }
}

/// A flat button for an icon.
fn plain_button<'a>() -> egui::Button<'a> {
    egui::Button::new("").frame(false).min_size(egui::vec2(26.0, 24.0))
}

/// The icon's color in a widget's state.
fn tint(ui: &egui::Ui, response: &egui::Response) -> Color32 {
    ui.style().interact(response).fg_stroke.color
}

/// A flat button showing `icon`.
pub fn button(ui: &mut egui::Ui, icon: Icon, tip: &str, enabled: bool) -> egui::Response {
    let response = ui.add_enabled(enabled, plain_button()).on_hover_text(tip);
    let color = if enabled { tint(ui, &response) } else { ui.visuals().widgets.noninteractive.fg_stroke.color.gamma_multiply(0.4) };
    paint(ui.painter(), response.rect, icon, color);
    response
}

/// A flat button showing `icon` that opens a menu.
pub fn menu(ui: &mut egui::Ui, icon: Icon, tip: &str, content: impl FnOnce(&mut egui::Ui)) -> egui::Response {
    let (response, _) = egui::containers::menu::MenuButton::from_button(plain_button()).ui(ui, content);
    paint(ui.painter(), response.rect, icon, tint(ui, &response));
    response.on_hover_text(tip)
}

/// A flat button with text that opens a menu.
pub fn text_menu(
    ui: &mut egui::Ui,
    text: impl Into<egui::WidgetText>,
    tip: &str,
    content: impl FnOnce(&mut egui::Ui),
) -> egui::Response {
    let button = egui::Button::new(text.into()).frame(false).min_size(egui::vec2(26.0, 24.0));
    let (response, _) = egui::containers::menu::MenuButton::from_button(button).ui(ui, content);
    response.on_hover_text(tip)
}
