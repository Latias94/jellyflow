use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use jellyflow::{
    CanvasPoint, CanvasRect, CanvasSize, CanvasView, GraphSource, HandlePosition, MeasuredPort,
    NodeId, PortId, ViewPoint, ViewSize, ViewportTransform, model::normalized_origin,
};
use open_gpui::{Bounds, ElementGeometry, Pixels, Point};

const GEOMETRY_EPSILON: f32 = 0.25;

pub(crate) fn measured_size_changed(before: Option<CanvasSize>, after: Option<CanvasSize>) -> bool {
    match (before, after) {
        (Some(a), Some(b)) => {
            (a.width - b.width).abs() > GEOMETRY_EPSILON
                || (a.height - b.height).abs() > GEOMETRY_EPSILON
        }
        (None, None) => false,
        _ => true,
    }
}

/// Per-frame layout measurements collected during Open GPUI's `prepaint` pass and flushed
/// immediately at the end of `prepaint` (before `paint` begins) for zero-lag same-frame wires.
#[derive(Debug, Default)]
struct FrameGeometryState {
    scene_bounds: Option<Bounds<Pixels>>,
    scene_size_at_render: Option<ViewSize>,
    scene_geometry: Option<ElementGeometry>,
    viewport: ViewportTransform,
    nodes: BTreeMap<NodeId, PendingNodeMeasurement>,
}

#[derive(Debug, Clone)]
struct PendingNodeMeasurement {
    /// Canonical node position and origin (before any temporary drag delta).
    canonical_pos: CanvasPoint,
    origin: (f32, f32),
    /// Laid-out bounds in canonical 1:1 layout space (captured inside `SubtreeTransform`).
    layout_bounds: Bounds<Pixels>,
    /// True when rendered as a compact overview card without mounted `PortHandle` children.
    overview_mode: bool,
    ports: Vec<(PortId, Bounds<Pixels>, HandlePosition)>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct SceneGeometryBridge {
    inner: Rc<RefCell<FrameGeometryState>>,
}

impl SceneGeometryBridge {
    pub fn begin_frame(&self, viewport: ViewportTransform) -> ViewSize {
        let mut state = self.inner.borrow_mut();
        state.viewport = viewport;
        state.nodes.clear();
        state.scene_size_at_render = state.scene_bounds.map(scene_size);
        state.scene_size_at_render.unwrap_or_default()
    }

    pub fn set_scene_geometry(&self, bounds: Bounds<Pixels>, geometry: ElementGeometry) {
        let mut state = self.inner.borrow_mut();
        state.scene_bounds = Some(bounds);
        state.scene_geometry = Some(geometry);
    }

    pub fn scene_size_changed_since_render(&self) -> bool {
        let state = self.inner.borrow();
        state.scene_bounds.map(scene_size).is_some_and(|current| {
            state.scene_size_at_render.is_none_or(|previous| {
                (current.width - previous.width).abs() > GEOMETRY_EPSILON
                    || (current.height - previous.height).abs() > GEOMETRY_EPSILON
            })
        })
    }

    pub fn zoom(&self) -> f32 {
        self.inner.borrow().viewport.zoom
    }

    pub fn viewport_size(&self) -> ViewSize {
        self.inner
            .borrow()
            .scene_bounds
            .map(scene_size)
            .unwrap_or_default()
    }

    /// Converts window-space coordinates into canvas-local view coordinates using GPUI's
    /// `ElementGeometry::window_to_local_point` (accurate even inside transformed parent subtrees).
    pub fn to_view_point(&self, window_pos: Point<Pixels>) -> ViewPoint {
        let state = self.inner.borrow();
        if let Some(geom) = state.scene_geometry
            && let Ok(local) = geom.window_to_local_point(window_pos)
        {
            return ViewPoint::new(local.x.as_f32(), local.y.as_f32());
        }
        let origin = state.scene_bounds.map_or_else(Point::default, |b| b.origin);
        ViewPoint::new(
            (window_pos.x - origin.x).as_f32(),
            (window_pos.y - origin.y).as_f32(),
        )
    }

    pub fn record_node(
        &self,
        node: NodeId,
        canonical_pos: CanvasPoint,
        origin: (f32, f32),
        layout_bounds: Bounds<Pixels>,
        overview_mode: bool,
    ) {
        let mut state = self.inner.borrow_mut();
        let entry = state.nodes.entry(node).or_insert(PendingNodeMeasurement {
            canonical_pos,
            origin,
            layout_bounds,
            overview_mode,
            ports: Vec::new(),
        });
        entry.canonical_pos = canonical_pos;
        entry.origin = origin;
        entry.layout_bounds = layout_bounds;
        entry.overview_mode = overview_mode;
    }

    pub fn record_port(
        &self,
        node: NodeId,
        port: PortId,
        layout_bounds: Bounds<Pixels>,
        side: HandlePosition,
    ) {
        let mut state = self.inner.borrow_mut();
        if let Some(entry) = state.nodes.get_mut(&node) {
            entry.ports.push((port, layout_bounds, side));
        }
    }

    /// Flushes all node and port rectangles collected during this frame's `prepaint` pass into
    /// `view`. Returns `(any_changed, non_zero_origin_size_changed)`.
    pub fn flush_into_view<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        view: &mut CanvasView,
    ) -> (bool, bool) {
        let state = self.inner.borrow();
        let mut any_changed = false;
        let mut origin_size_changed = false;
        for (&node_id, entry) in &state.nodes {
            let width = entry.layout_bounds.size.width.as_f32();
            let height = entry.layout_bounds.size.height.as_f32();
            if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
                continue;
            }
            let size = CanvasSize::new(width, height);
            let orig = normalized_origin(entry.origin);
            let prev_size = view.node_size(node_id);
            let node_rect = CanvasRect::new(
                CanvasPoint::new(
                    entry.canonical_pos.x - size.width * orig.0,
                    entry.canonical_pos.y - size.height * orig.1,
                ),
                size,
            );
            let changed = if entry.overview_mode {
                // Preserve and reproject previously measured port anchors when overview cards omit
                // mounted `PortHandle` children!
                view.set_node_geometry(source, node_id, node_rect, None)
            } else {
                let ports: Vec<MeasuredPort> = entry
                    .ports
                    .iter()
                    .filter_map(|&(pid, pbounds, side)| {
                        let pw = pbounds.size.width.as_f32();
                        let ph = pbounds.size.height.as_f32();
                        if !pw.is_finite() || !ph.is_finite() || pw <= 0.0 || ph <= 0.0 {
                            return None;
                        }
                        let rx = (pbounds.origin.x - entry.layout_bounds.origin.x).as_f32();
                        let ry = (pbounds.origin.y - entry.layout_bounds.origin.y).as_f32();
                        Some(MeasuredPort {
                            id: pid,
                            rect_in_node: CanvasRect::new(
                                CanvasPoint::new(rx, ry),
                                CanvasSize::new(pw, ph),
                            ),
                            side,
                        })
                    })
                    .collect();
                view.set_node_geometry(source, node_id, node_rect, Some(&ports))
            };
            if changed {
                any_changed = true;
                if (orig.0 != 0.0 || orig.1 != 0.0) && measured_size_changed(prev_size, Some(size))
                {
                    origin_size_changed = true;
                }
            }
        }
        (any_changed, origin_size_changed)
    }
}

fn scene_size(bounds: Bounds<Pixels>) -> ViewSize {
    ViewSize::new(bounds.size.width.as_f32(), bounds.size.height.as_f32())
}
