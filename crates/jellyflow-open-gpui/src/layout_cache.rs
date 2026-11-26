use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use jellyflow::{
    CanvasPoint, CanvasRect, CanvasSize, CanvasView, GraphSource, HandlePosition, MeasuredPort,
    NodeId, PortId, ViewPoint, ViewSize, ViewportTransform, model::normalized_origin,
};
use open_gpui::{Bounds, Pixels, Point};

/// Per-frame layout measurements collected during Open GPUI's `prepaint` pass and flushed
/// immediately before `paint` renders the underlying edge layer (zero-lag same-frame wires!).
#[derive(Debug, Default)]
struct FrameGeometryState {
    scene_bounds: Option<Bounds<Pixels>>,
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
    ports: Vec<(PortId, Bounds<Pixels>, HandlePosition)>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct SceneGeometryBridge {
    inner: Rc<RefCell<FrameGeometryState>>,
}

impl SceneGeometryBridge {
    pub fn begin_frame(&self, viewport: ViewportTransform) {
        let mut state = self.inner.borrow_mut();
        state.viewport = viewport;
        state.nodes.clear();
    }

    pub fn set_scene_bounds(&self, bounds: Bounds<Pixels>) {
        self.inner.borrow_mut().scene_bounds = Some(bounds);
    }

    pub fn scene_origin(&self) -> Point<Pixels> {
        self.inner
            .borrow()
            .scene_bounds
            .map_or_else(Point::default, |b| b.origin)
    }

    pub fn viewport_size(&self) -> ViewSize {
        self.inner
            .borrow()
            .scene_bounds
            .map_or(ViewSize::new(0.0, 0.0), |b| {
                ViewSize::new(b.size.width.as_f32(), b.size.height.as_f32())
            })
    }

    pub fn to_view_point(&self, window_pos: Point<Pixels>) -> ViewPoint {
        let origin = self.scene_origin();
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
    ) {
        let mut state = self.inner.borrow_mut();
        let entry = state.nodes.entry(node).or_insert(PendingNodeMeasurement {
            canonical_pos,
            origin,
            layout_bounds,
            ports: Vec::new(),
        });
        entry.canonical_pos = canonical_pos;
        entry.origin = origin;
        entry.layout_bounds = layout_bounds;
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
    /// `view`. Returns `true` if any measured geometry changed.
    pub fn flush_into_view(&self, source: &dyn GraphSource, view: &mut CanvasView) -> bool {
        let state = self.inner.borrow();
        let mut any_changed = false;
        for (&node_id, entry) in &state.nodes {
            let width = entry.layout_bounds.size.width.as_f32();
            let height = entry.layout_bounds.size.height.as_f32();
            if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
                continue;
            }
            let size = CanvasSize::new(width, height);
            let orig = normalized_origin(entry.origin);
            let node_rect = CanvasRect::new(
                CanvasPoint::new(
                    entry.canonical_pos.x - size.width * orig.0,
                    entry.canonical_pos.y - size.height * orig.1,
                ),
                size,
            );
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
            if view.set_node_geometry(source, node_id, node_rect, &ports) {
                any_changed = true;
            }
        }
        any_changed
    }
}
