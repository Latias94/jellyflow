use serde::{Deserialize, Serialize};

use crate::geometry::{CanvasPoint, CanvasRect};
use crate::model::{EdgeAnchor, FloatingStrategy, HandlePosition};

/// Handle bounds relative to the owning node's top-left corner.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct HandleBounds {
    pub rect: CanvasRect,
    pub position: HandlePosition,
}

/// Resolved endpoint anchor in canvas space.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EdgeEndpointPosition {
    pub point: CanvasPoint,
    pub position: HandlePosition,
}

/// Resolved source and target endpoint anchors for an edge.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EdgePosition {
    pub source: EdgeEndpointPosition,
    pub target: EdgeEndpointPosition,
}

/// Computes the canvas-space attachment point for a handle (or node fallback side).
#[must_use]
pub fn handle_anchor_position(
    node_rect: CanvasRect,
    handle: Option<HandleBounds>,
    fallback_position: HandlePosition,
) -> Option<EdgeEndpointPosition> {
    if !node_rect.is_positive_finite() {
        return None;
    }
    let (rect, position) = match handle {
        Some(handle) if handle.rect.is_positive_finite() => {
            let abs = CanvasRect::new(
                CanvasPoint::new(
                    node_rect.origin.x + handle.rect.origin.x,
                    node_rect.origin.y + handle.rect.origin.y,
                ),
                handle.rect.size,
            );
            if !abs.is_positive_finite() {
                return None;
            }
            (abs, handle.position)
        }
        Some(_) => return None,
        None => (node_rect, fallback_position),
    };
    let point = rect.side_anchor(position, 0.5)?;
    point
        .is_finite()
        .then_some(EdgeEndpointPosition { point, position })
}

/// Resolves one [`EdgeAnchor`] on `node_rect` relative to an opposing `other_rect` and optional
/// measured port anchor.
#[must_use]
pub fn resolve_anchor_position(
    node_rect: CanvasRect,
    anchor: EdgeAnchor,
    other_rect: CanvasRect,
    port_anchor: Option<EdgeEndpointPosition>,
    fallback_side: HandlePosition,
) -> Option<EdgeEndpointPosition> {
    if !node_rect.is_positive_finite() {
        return None;
    }
    match anchor {
        EdgeAnchor::Port(_) => {
            port_anchor.or_else(|| handle_anchor_position(node_rect, None, fallback_side))
        }
        EdgeAnchor::NodeSide { side, ratio } => {
            let point = node_rect.side_anchor(side, ratio)?;
            Some(EdgeEndpointPosition {
                point,
                position: side,
            })
        }
        EdgeAnchor::Floating(strategy) => {
            resolve_floating_anchor(node_rect, other_rect, strategy, fallback_side)
        }
    }
}

/// Resolves a dynamic perimeter attachment point on `node_rect` facing `other_rect`.
#[must_use]
pub fn resolve_floating_anchor(
    node_rect: CanvasRect,
    other_rect: CanvasRect,
    strategy: FloatingStrategy,
    fallback_side: HandlePosition,
) -> Option<EdgeEndpointPosition> {
    if !node_rect.is_positive_finite() {
        return None;
    }
    let Some(other_center) = other_rect.center() else {
        return handle_anchor_position(node_rect, None, fallback_side);
    };
    if let Some(side) = strategy.resolved_cardinal_side(node_rect, other_center, fallback_side) {
        return handle_anchor_position(node_rect, None, side);
    }
    node_rect
        .ray_intersection(other_center)
        .map(|(point, position)| EdgeEndpointPosition { point, position })
        .or_else(|| handle_anchor_position(node_rect, None, fallback_side))
}

impl FloatingStrategy {
    /// Resolves a side-center strategy. Ray intersections retain their exact perimeter point.
    #[must_use]
    pub fn resolved_cardinal_side(
        self,
        bounds: CanvasRect,
        other_center: CanvasPoint,
        fallback: HandlePosition,
    ) -> Option<HandlePosition> {
        use HandlePosition::*;
        match self {
            Self::NearestSide => Some(bounds.facing_side(other_center).unwrap_or(fallback)),
            Self::HorizontalAuto => Some(bounds.center().map_or(fallback, |center| {
                if other_center.x >= center.x {
                    Right
                } else {
                    Left
                }
            })),
            Self::VerticalAuto => Some(bounds.center().map_or(fallback, |center| {
                if other_center.y >= center.y {
                    Bottom
                } else {
                    Top
                }
            })),
            Self::RectIntersection => None,
        }
    }
}

impl EdgeAnchor {
    /// Returns the side available for peer spacing before any fan-out is applied.
    #[must_use]
    pub fn centered_cardinal_side(
        self,
        bounds: CanvasRect,
        other_center: CanvasPoint,
        fallback: HandlePosition,
    ) -> Option<HandlePosition> {
        match self {
            Self::NodeSide { side, ratio } => ((ratio - 0.5).abs() <= 1e-5).then_some(side),
            Self::Floating(strategy) => {
                strategy.resolved_cardinal_side(bounds, other_center, fallback)
            }
            Self::Port(_) => None,
        }
    }
}

impl crate::BranchAttachment {
    /// Active underlines pin the endpoint to the baseline of the card.
    #[must_use]
    pub fn centered_cardinal_side(
        self,
        bounds: CanvasRect,
        other_center: CanvasPoint,
        axis_side: HandlePosition,
        depth: usize,
        sibling_axis_is_vertical: bool,
    ) -> Option<HandlePosition> {
        match self {
            Self::SideCenter => Some(axis_side),
            Self::BottomUnderline { .. } => {
                (!self.applies_underline_at(depth, sibling_axis_is_vertical)).then_some(axis_side)
            }
            Self::Floating(strategy) => {
                strategy.resolved_cardinal_side(bounds, other_center, axis_side)
            }
        }
    }
}

pub(crate) fn branch_endpoint(
    rect: CanvasRect,
    other: CanvasRect,
    side: HandlePosition,
    attachment: crate::BranchAttachment,
    depth: u16,
) -> Option<EdgeEndpointPosition> {
    let mut endpoint = handle_anchor_position(rect, None, side)?;
    match attachment {
        crate::BranchAttachment::Floating(strategy) => {
            return resolve_floating_anchor(rect, other, strategy, side);
        }
        crate::BranchAttachment::BottomUnderline { inset_px, .. }
            if attachment.applies_underline_at(
                depth as usize,
                matches!(side, HandlePosition::Left | HandlePosition::Right),
            ) =>
        {
            endpoint.point.y = rect.bottom() - inset_px.clamp(0.0, rect.size.height);
        }
        _ => {}
    }
    Some(endpoint)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Axis {
    X,
    Y,
}

impl Axis {
    pub(super) fn for_handle(position: HandlePosition) -> Self {
        match position {
            HandlePosition::Left | HandlePosition::Right => Self::X,
            HandlePosition::Top | HandlePosition::Bottom => Self::Y,
        }
    }

    pub(super) fn opposite(self) -> Self {
        match self {
            Self::X => Self::Y,
            Self::Y => Self::X,
        }
    }
}

pub(super) fn handle_dir(position: HandlePosition) -> CanvasPoint {
    match position {
        HandlePosition::Top => CanvasPoint::new(0.0, -1.0),
        HandlePosition::Right => CanvasPoint::new(1.0, 0.0),
        HandlePosition::Bottom => CanvasPoint::new(0.0, 1.0),
        HandlePosition::Left => CanvasPoint::new(-1.0, 0.0),
    }
}
