//! Unstyled, high-performance GPUI canvas adapter for [`jellyflow`] built over `gpui-kit`.
//!
//! `jellyflow-gpui` bridges Jellyflow's renderer-agnostic synchronous core (`CanvasEngine`,
//! `CanvasView`, `CanvasInputSession`, two-phase frame planning, semantic LOD, drop-zone
//! arbitration, and `LayoutAnimator`) onto GPUI's element lifecycle with zero 1-frame edge lag:
//!
//! - **Same-frame custom `Element` (`FlowCanvasViewport`)**: during `prepaint`, Phase A plans
//!   viewport-culled backdrop frames and foreground cards with semantic [`jellyflow::NodeLod`]
//!   (`Full`, `Compact`, `Overview`), measures every mounted card at canvas-space scale, flushes
//!   canonical measurements & tracked port bounds (`CanvasView::set_node_geometry`), and runs
//!   Phase B (`CanvasEngine::plan_edges_from_layout`) before any `paint` call executes.
//! - **Borrow-safe customization**: node, edge, and overlay callbacks run with the canvas engine
//!   available to the host. Selection, node hover, and edge hover overlays use the post-flush
//!   screen coordinates and handle left-button presses before the canvas.
//! - **Zero idle ticks**: interactive frame ticks run strictly while
//!   [`jellyflow::CanvasInputSession::needs_tick`] is `true`, and decorative marching-dash edge
//!   animations schedule a single next-frame wakeup strictly from active `paint` passes when an
//!   animated wire intersects the viewport and OS `reduce_motion` is off.

#![forbid(unsafe_code)]

#[cfg(not(any(feature = "gpui-pre", feature = "gpui-fast")))]
compile_error!(
    "jellyflow-gpui needs a GPUI engine: enable the `gpui-pre` feature (default) or `gpui-fast`"
);

mod canvas;
mod node;
mod paint;
mod source;

pub use canvas::{FlowCanvas, FlowCanvasEvent};
pub use gpui_kit;
pub use jellyflow;
pub use node::{
    EdgeHoverActionContext, EdgeHoverActionRenderer, EdgeLabelRenderContext, EdgeLabelRenderer,
    EdgeSpliceResolver, EdgeStyle, EdgeStyleResolver, EdgeStyleTarget, ExternalDragPayload,
    MiniMapNodeStyle, MiniMapNodeTarget, MiniMapStyleResolver, NodeHoverChromeContext,
    NodeHoverChromeRenderer, NodeRenderContext, NodeRenderer, NodeViewCache,
    SelectionOverlayContext, SelectionOverlayRenderer, edge_hover_action_renderer,
    edge_label_renderer, edge_splice_resolver, edge_style_resolver, minimap_style_resolver,
    node_hover_chrome_renderer, node_renderer, selection_overlay_renderer,
};
pub use source::{CanvasAppearance, CanvasDataSource, CanvasTheme, GridStyle, MiniMapPlacement};
