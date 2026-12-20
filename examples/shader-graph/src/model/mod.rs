//! Shader Graph domain model, strict port typing, deterministic slot ordering,
//! non-crossing procedural PBR graph, real-time CPU material sphere evaluator,
//! and topological WGSL fragment shader generator with cycle diagnostics.

mod eval;
mod seed;
#[cfg(test)]
mod tests;
mod types;
mod wgsl;
mod wiring;

pub use eval::{evaluate_pbr_preview_sphere, rgb_to_hsla, sample_color_ramp_rgb};
pub use seed::build_initial_shader_graph;
pub use types::*;
#[cfg(test)]
pub use wgsl::generate_wgsl;
pub use wgsl::generate_wgsl_with_diagnostics;
