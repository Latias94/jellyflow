//! Storage-independent placement for create-and-connect gestures.
use crate::{
    CanvasPoint, CanvasRect, CanvasSize, CanvasView, EdgeAnchor, EdgeKind, GraphSource,
    HandlePosition, NodeId, PortId, WireDrop, resolve_anchor_position,
};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WireDropPlanOptions {
    pub node_size: CanvasSize,
    /// Normalized node anchor, as in Node::with_origin.
    pub origin: (f32, f32),
    /// Gap from the released pointer in logical screen pixels.
    pub clearance_px: f32,
    pub avoid_overlap: bool,
}

impl Default for WireDropPlanOptions {
    fn default() -> Self {
        Self {
            node_size: CanvasSize::new(160., 80.),
            origin: (0., 0.),
            clearance_px: 12.,
            avoid_overlap: true,
        }
    }
}

/// The host supplies the new ID and commits the node and directed edge together.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WireDropPlan {
    /// Anchor position in canvas coordinates, including the requested origin.
    pub position: CanvasPoint,
    pub origin: (f32, f32),
    pub size: CanvasSize,
    pub edge_kind: EdgeKind,
    pub anchor_on_existing: EdgeAnchor,
    pub anchor_on_new: EdgeAnchor,
    pub existing_is_source: bool,
    pub existing_node: NodeId,
    pub existing_port: Option<PortId>,
}

/// Extend the drag ray to the near face of a new card. Skip hidden cards and backdrop
/// containers during overlap avoidance. Invalid geometry or stale endpoints return None.
///
/// Hosts that only want to create new cards on brand-new wires (cancelling or disconnecting when
/// an existing edge endpoint is dragged to empty space) should inspect `drop.reconnecting_edge`
/// before calling this helper.
#[must_use]
pub fn plan_wire_drop_creation<S: GraphSource + ?Sized>(
    source: &S,
    view: &CanvasView,
    drop: &WireDrop,
    options: WireDropPlanOptions,
) -> Option<WireDropPlan> {
    use HandlePosition::*;
    let WireDropPlanOptions {
        node_size: size,
        origin,
        clearance_px,
        avoid_overlap,
    } = options;
    let existing_node = drop.from.node;
    let anchor = drop.from.anchor;
    let existing_port = anchor.port_id();
    if !size.is_positive_finite()
        || !drop.canvas_pos.is_finite()
        || !anchor.is_valid()
        || !clearance_px.is_finite()
        || clearance_px < 0.
        || !(0.0..=1.0).contains(&origin.0)
        || !(0.0..=1.0).contains(&origin.1)
        || (source.revisions().is_some() && !view.is_spatially_synced_with(source))
        || source.node(existing_node).is_none()
        || !view.is_node_effectively_visible(existing_node)
    {
        return None;
    }
    let start = if let Some(port) = existing_port {
        let facts = source.port(port)?;
        if facts.node != existing_node || Some(facts.direction) != drop.from_direction {
            return None;
        }
        view.port_anchor(source, port)?
    } else {
        resolve_anchor_position(
            view.node_rect(source, existing_node)?,
            anchor,
            CanvasRect::new(drop.canvas_pos, CanvasSize::default()),
            None,
            Right,
        )?
    };
    let delta = drop.canvas_pos - start.point;
    let distance = delta.length();
    if !distance.is_finite() {
        return None;
    }
    let direction = if distance > f32::EPSILON {
        delta.scale(distance.recip())
    } else {
        match start.position {
            Left => CanvasPoint::new(-1., 0.),
            Right => CanvasPoint::new(1., 0.),
            Top => CanvasPoint::new(0., -1.),
            Bottom => CanvasPoint::new(0., 1.),
        }
    };
    let side = if direction.x.abs() >= direction.y.abs() {
        if direction.x >= 0. { Left } else { Right }
    } else if direction.y >= 0. {
        Top
    } else {
        Bottom
    };
    let gap = clearance_px / view.viewport().zoom;
    let near = drop.canvas_pos + direction.scale(gap);
    let offset = CanvasRect::new(CanvasPoint::default(), size).side_anchor(side, 0.5)?;
    let mut rect = CanvasRect::new(near - offset, size);
    if avoid_overlap {
        // Each push clears at least one obstacle permanently along the travel axis.
        for _ in 0..view.draw_order().len() {
            let mut push = 0.0_f32;
            view.visit_overlapping_cards(rect, |other| {
                let distance = match side {
                    Left => other.right() - rect.left(),
                    Right => rect.right() - other.left(),
                    Top => other.bottom() - rect.top(),
                    Bottom => rect.bottom() - other.top(),
                };
                push = push.max(distance + gap);
            });
            if push <= 0. {
                break;
            }
            match side {
                Left => rect.origin.x += push,
                Right => rect.origin.x -= push,
                Top => rect.origin.y += push,
                Bottom => rect.origin.y -= push,
            }
        }
    }
    let position = rect.origin + CanvasPoint::new(size.width * origin.0, size.height * origin.1);
    (rect.is_positive_finite() && position.is_finite()).then_some(WireDropPlan {
        position,
        origin,
        size,
        edge_kind: drop.kind,
        anchor_on_existing: anchor,
        anchor_on_new: drop.new_anchor_mode.resolve(side, drop.kind),
        existing_is_source: drop.existing_is_source,
        existing_node,
        existing_port,
    })
}
