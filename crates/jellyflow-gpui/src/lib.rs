//! Retained Jellyflow canvas adapter for official Zed GPUI.
//!
//! Bind a [`FlowCanvas`] to a `GraphCommandTarget` entity and supply a [`NodeRenderer`].
//! The canvas consumes Jellyflow's frame plans, with native layout measurements flushed
//! before painting edges and interaction chrome in the same frame.

#![forbid(unsafe_code)]

mod backend;
mod shared;

pub use gpui;
pub use jellyflow;
pub use jellyflow::{RevealOptions, RevealPlan, RevealRestore, RevealTarget, RevealZoomPolicy};
pub use shared::*;
