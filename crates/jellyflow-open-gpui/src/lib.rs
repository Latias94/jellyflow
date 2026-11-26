//! Idiomatic native Open GPUI node-graph canvas adapter for [`jellyflow`].
//!
//! Renders real retained Open GPUI views as graph nodes, measures canonical node and port
//! rectangles during `prepaint`, paints zero-lag edges underneath nodes on the very same frame
//! using Open GPUI's native `PathBuilder`, and scales nodes smoothly via `SubtreeTransform`.

#![deny(unsafe_code)]

pub mod canvas;
pub mod edge;
mod layout_cache;
pub mod node;
pub mod port;
pub mod theme;

pub use canvas::{
    CanvasDataSource, ContextMenuCallback, EdgeStyleResolver, GraphCanvas, WireDropCallback,
};
pub use edge::{EdgeMarker, EdgeStrokePattern, EdgeVisualStyle};
pub use node::{NodeCard, NodeContext, NodeDef, NodeRegistry, PortDef};
pub use port::{PortHandle, PortShape, PortVisualState};
pub use theme::{GraphTheme, InputBindings, InputPreset, WheelMode};
