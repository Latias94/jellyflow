//! Idiomatic native Open GPUI node-graph canvas adapter for [`jellyflow`].
//!
//! Renders real retained Open GPUI views as graph nodes over any strongly typed
//! [`CanvasDataSource`] (including `GraphStore<N, E, P>` or custom external domain models),
//! measures canonical node and port rectangles during `prepaint`, flushes geometry before `paint`
//! for zero-lag same-frame edges, and scales nodes smoothly via `SubtreeTransform`.

#![deny(unsafe_code)]

pub mod canvas;
pub mod controls;
pub mod edge;
mod grid;
mod layout_cache;
pub mod minimap;
pub mod node;
pub mod port;
mod scene;
pub mod theme;

pub use canvas::{
    CanvasContextMenuEvent, CanvasDataSource, CanvasOverlayContext, CanvasOverlayRenderer,
    ConnectionStyleResolver, ContextMenuCallback, ContextMenuTarget, EdgeLabelContext,
    EdgeLabelRenderer, EdgeStyleResolver, GraphCanvas, NodeToolbarContext, NodeToolbarRenderer,
    ToolbarPlacement, WireDropCallback,
};
pub use controls::{CanvasControls, CanvasControlsConfig};
pub use edge::{EdgeMarker, EdgeStrokePattern, EdgeVisualStyle};
pub use jellyflow::ViewportTransition;
pub use minimap::{HudCorner, MiniMap, MiniMapConfig};
pub use node::{GroupFrame, NodeCard, NodeContext, NodeDef, NodeRegistry, PortDef};
pub use port::{PortHandle, PortShape, PortVisualState};
pub use theme::{
    BackgroundVariant, GraphTheme, InputBindings, InputPreset, ThemeProvider, WheelMode,
};
