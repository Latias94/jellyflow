//! Framework-neutral two-phase scene planning, split at the adapter's geometry flush.

mod a11y;
mod debug;
pub use debug::{DebugHitCircle, DebugLodBadge, DebugOverlayScene};
mod chrome;
mod edge_paint;
mod frame;
mod hit;
pub use frame::{NodeMeasurementRef, PortMeasurementRef, place_offscreen_indicators};
pub(crate) use hit::{ChromeScratch, HitGeometry};
mod items;
mod labels;
mod placement;
pub use placement::*;
mod lod;
mod minimap;
mod node_layout;

use crate::{InteractionPresentation, ViewPoint, ViewRect, ViewSize};

use chrome::{push_resize_handles, shows_resize_handles};

use edge_paint::reconnecting_edge;

pub use frame::{
    FramePlan, FrameStats, MeasurementDelta, MountPlan, NodeMeasurement, PortMeasurement,
    resolve_minimap_panel_rect,
};
pub(crate) use frame::{InputGeometryScratch, Measurement, minimap_panel};
pub use hit::{
    AdornmentPlacement, AdornmentRole, CanvasPart, FrameHits, HitDetail, HitPlan, HitTarget,
    HostPartId, IndicatorOverride, NodeConnectHandleItem, OverlayId, OverlayOwner, clip_hit_rect,
};
pub(crate) use hit::{HandleClip, connect_handles, nearest_connect_handle_side, project_rect};
pub use items::{
    BendHandleItem, CanvasHitTarget, CanvasPaintLayer, DynamicPath, EdgeLabelItem, EdgePaintItem,
    EdgePaintPlan, EdgePathRef, EdgePathView, ExitGhostReason, ExitingEdgeItem, ExitingNodeItem,
    ExitingTrunkItem, NodeLayer, NodeLayoutItem, ReconnectKnobItem, RenderLayoutPlan,
    ResizeHandleItem, SharedTrunkPaintItem, SummaryBracketPaintItem, TrunkFamily,
    TrunkGeometryKind, TrunkGroupKey,
};
pub use labels::{EdgeLabelCandidate, resolve_edge_label_rect, resolve_edge_label_rects};
pub use lod::{NodeLod, RenderLayoutOptions, ZoomMeasurementPolicy};
pub use minimap::{
    MiniMapNodeRect, MiniMapOptions, MiniMapPlacement, MiniMapProjection, MiniMapScene,
    build_minimap_scene, build_minimap_scene_into, minimap_accent_bar_rect,
    minimap_node_display_rect, minimap_top_rim_rect,
};

/// Read interaction fields such as `hovered_part` directly from the frame's presentation.
impl std::ops::Deref for FramePlan {
    type Target = InteractionPresentation;

    fn deref(&self) -> &Self::Target {
        &self.presentation
    }
}

fn viewport_rect(size: ViewSize) -> ViewRect {
    ViewRect::new(ViewPoint::default(), size)
}

pub use a11y::{CanvasA11yElement, CanvasA11yFormatter, default_a11y_label};
pub use items::{EdgeCrossingGap, OffscreenIndicatorItem};
