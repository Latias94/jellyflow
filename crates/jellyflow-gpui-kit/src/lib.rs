//! Retained Jellyflow canvas adapter for `gpui-kit`.

#![forbid(unsafe_code)]

mod backend;
mod kit_ext;
mod shared;

pub use gpui_kit;
pub use jellyflow;
pub use jellyflow::{RevealOptions, RevealPlan, RevealRestore, RevealTarget, RevealZoomPolicy};
pub use shared::*;
