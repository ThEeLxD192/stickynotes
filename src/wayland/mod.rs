//! Wayland backend: egui drawn on xdg windows and wlr-layer-shell surfaces,
//! through smithay-client-toolkit and wgpu, without winit.
//!
//! Adapted from wayapp 0.4.1 (https://github.com/Ciantic/wayapp), MIT licensed:
//! see third_party/wayapp-LICENSE.txt.

// Vendored API: not every helper is used by the app yet.
#![allow(dead_code)]

mod application;
mod egui_input_handler;
mod egui_surface_state;
mod egui_wgpu_renderer;
mod frame_scheduler;
mod kind;

pub use application::*;
pub use egui_input_handler::*;
pub use egui_surface_state::*;
pub use egui_wgpu_renderer::*;
pub(crate) use frame_scheduler::*;
pub use kind::*;
