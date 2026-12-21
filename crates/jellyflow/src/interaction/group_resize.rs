use std::collections::BTreeMap;

use crate::model::{AxisSize, normalized_origin};
use crate::{
    AlignmentAxis, CanvasEffects, CanvasPoint, CanvasRect, CanvasSize, CanvasView, GestureSettings,
    GraphChange, GraphPolicy, GraphSource, GroupResizePreview, InteractionPresentation, NodeId,
    PointerSample, ResizeHandle, ViewRect,
};

use super::container_fit::position_in_rect;
use super::snap::{min_resize_size, snap_resize_bounds};
use super::{CanvasController, InteractionMode};

#[derive(Debug, Clone, Copy)]
pub(crate) struct ResizeMember {
    pub node: NodeId,
    pub rect: CanvasRect,
    pub resizable: bool,
    movable: bool,
}

pub(crate) fn group_resize_selection<S: GraphSource + ?Sized>(
    source: &S,
    view: &CanvasView,
    presentation: &InteractionPresentation,
    viewport: ViewRect,
    policy: &GraphPolicy,
) -> Option<(CanvasRect, Vec<ResizeMember>)> {
    if view.selection().nodes.len() < 2 || policy.is_read_only() {
        return None;
    }
    let visible = viewport.to_canvas_rect(view.viewport())?;
    let mut bounds: Option<CanvasRect> = None;
    let mut resizable_count = 0;
    let members = view
        .selection()
        .nodes
        .iter()
        .filter_map(|&node| {
            let rect = view.effective_node_rect(node, presentation)?;
            let facts = source.node(node)?;
            let resizable = !view.is_container_collapsed(node) && policy.node_resizable(&facts);
            if resizable && rect.intersection(visible).is_some() {
                resizable_count += 1;
            }
            bounds = Some(bounds.map_or(Some(rect), |bounds| bounds.union(rect))?);
            Some(ResizeMember {
                node,
                rect,
                resizable,
                movable: resizable || policy.node_draggable(&facts),
            })
        })
        .collect();
    (resizable_count >= 2).then_some((bounds?, members))
}

#[derive(Debug, Clone)]
pub(super) struct GroupResizeState {
    start_canvas: CanvasPoint,
    bounds: CanvasRect,
    members: BTreeMap<NodeId, ResizeMember>,
    /// Hidden members follow the translation of their nearest selected collapsed container.
    followers: BTreeMap<NodeId, (NodeId, CanvasRect)>,
    pub preview: GroupResizePreview,
}

impl CanvasController {
    pub(crate) fn on_group_resize_down<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        view: &CanvasView,
        presentation: &InteractionPresentation,
        handle: ResizeHandle,
        sample: PointerSample,
        policy: &GraphPolicy,
    ) -> CanvasEffects {
        if !self.profile.scene.show_resize_handles {
            return self.idle_output();
        }
        let viewport = ViewRect::new(Default::default(), sample.viewport_size);
        let Some((bounds, members)) =
            group_resize_selection(source, view, presentation, viewport, policy)
        else {
            return self.idle_output();
        };
        let Some(start_canvas) = sample.view_pos.to_canvas_point(view.viewport()) else {
            return self.idle_output();
        };
        let members: BTreeMap<_, _> = members.into_iter().map(|node| (node.node, node)).collect();
        let mut followers = BTreeMap::new();
        for (&container, member) in &members {
            if !member.movable || !view.is_container_collapsed(container) {
                continue;
            }
            for node in view.container_descendants(container) {
                if !view.is_node_effectively_visible(node)
                    && !followers.contains_key(&node)
                    && let Some(rect) = view.node_rect(source, node)
                    && let Some(owner) = view
                        .container_ancestors(node)
                        .into_iter()
                        .find(|owner| members.contains_key(owner))
                {
                    followers.insert(node, (owner, rect));
                }
            }
        }
        self.clear_hover();
        self.mode = InteractionMode::PendingGroupResize {
            start_view: sample.view_pos,
            state: Box::new(GroupResizeState {
                start_canvas,
                bounds,
                members,
                followers,
                preview: GroupResizePreview::new(handle, bounds, BTreeMap::new(), Vec::new()),
            }),
        };
        self.track_pointer(sample, view);
        CanvasEffects {
            redraw: true,
            ..self.idle_output()
        }
    }
}

impl GroupResizeState {
    pub(super) fn update<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        view: &CanvasView,
        sample: PointerSample,
        canvas_pos: CanvasPoint,
        mut settings: GestureSettings,
    ) {
        let handle = self.preview.handle;
        let delta = canvas_pos - self.start_canvas;
        if !delta.is_finite() {
            return;
        }
        let moves_x = handle.moves_horizontal();
        let moves_y = handle.moves_vertical();
        let initial = self.bounds;
        let min = min_resize_size(settings);
        let mut minimum = CanvasSize::new(1.0, 1.0);
        for node in self.members.values().filter(|member| member.resizable) {
            minimum.width = minimum.width.max(
                min.width.min(node.rect.size.width) / node.rect.size.width * initial.size.width,
            );
            minimum.height = minimum.height.max(
                min.height.min(node.rect.size.height) / node.rect.size.height * initial.size.height,
            );
        }
        if sample.modifiers.alt {
            settings.alignment_snap_px = None;
            settings.grid_snap = None;
        }
        let (mut bounds, mut guides) =
            if (!moves_x || delta.x == 0.0) && (!moves_y || delta.y == 0.0) {
                (initial, Vec::new())
            } else {
                snap_resize_bounds(
                    settings,
                    source,
                    view,
                    sample.viewport_size,
                    |id| self.members.contains_key(&id),
                    initial,
                    handle,
                    delta,
                    minimum,
                )
            };
        let scale = |rect: CanvasRect| {
            CanvasPoint::new(
                rect.size.width / initial.size.width,
                rect.size.height / initial.size.height,
            )
        };
        if sample.modifiers.shift && bounds != initial {
            let factor = scale(bounds);
            let x_primary = moves_x
                && (!moves_y
                    || (delta.x / initial.size.width).abs()
                        >= (delta.y / initial.size.height).abs());
            let uniform = if x_primary { factor.x } else { factor.y };
            let uniform = uniform
                .max(minimum.width / initial.size.width)
                .max(minimum.height / initial.size.height);
            let ax = if !moves_x {
                0.5
            } else if grows_left(handle) {
                1.0
            } else {
                0.0
            };
            let ay = if !moves_y {
                0.5
            } else if grows_up(handle) {
                1.0
            } else {
                0.0
            };
            let size = CanvasSize::new(initial.size.width * uniform, initial.size.height * uniform);
            let anchor = position_in_rect(initial, (ax, ay));
            bounds = CanvasRect::new(
                anchor - CanvasPoint::new(size.width * ax, size.height * ay),
                size,
            );
            guides.retain(|guide| {
                let edge = match guide.axis {
                    AlignmentAxis::Vertical if moves_x && grows_left(handle) => bounds.left(),
                    AlignmentAxis::Vertical if moves_x => bounds.right(),
                    AlignmentAxis::Horizontal if moves_y && grows_up(handle) => bounds.top(),
                    AlignmentAxis::Horizontal if moves_y => bounds.bottom(),
                    _ => return false,
                };
                (edge - guide.coordinate).abs() < 0.01
            });
        }
        if !bounds.is_positive_finite() {
            return;
        }
        let factor = scale(bounds);
        let transformed = |point: CanvasPoint| {
            let d = point - initial.origin;
            bounds.origin + CanvasPoint::new(d.x * factor.x, d.y * factor.y)
        };
        let mut nodes = BTreeMap::new();
        for (&id, member) in &self.members {
            let old = member.rect;
            let rect = if bounds == initial || !member.movable {
                old
            } else if member.resizable {
                CanvasRect::new(
                    transformed(old.origin),
                    CanvasSize::new(old.size.width * factor.x, old.size.height * factor.y),
                )
            } else {
                let center = transformed(old.center().unwrap_or(old.origin));
                CanvasRect::new(
                    center - CanvasPoint::new(old.size.width * 0.5, old.size.height * 0.5),
                    old.size,
                )
            };
            if !rect.is_positive_finite() {
                return;
            }
            nodes.insert(id, rect);
        }
        for (&node, &(owner, rect)) in &self.followers {
            let delta = nodes[&owner].origin - self.members[&owner].rect.origin;
            let Some(rect) = rect.translated(delta) else {
                return;
            };
            nodes.insert(node, rect);
        }
        self.preview = GroupResizePreview::new(handle, bounds, nodes, guides);
    }

    pub(super) fn changes<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        view: &CanvasView,
        policy: &GraphPolicy,
    ) -> Vec<GraphChange> {
        let mut moves = Vec::new();
        let mut resizes = Vec::new();
        for (&id, &rect) in &self.preview.nodes {
            let Some(facts) = source.node(id) else {
                return Vec::new();
            };
            let (old, resizable) = if let Some(member) = self.members.get(&id) {
                if !view.is_node_effectively_visible(id)
                    || (member.resizable
                        && (view.is_container_collapsed(id) || !policy.node_resizable(&facts)))
                    || (!member.resizable && member.movable && !policy.node_draggable(&facts))
                {
                    return Vec::new();
                }
                (member.rect, member.resizable)
            } else {
                let (owner, old) = self.followers[&id];
                if !view.is_container_collapsed(owner) || view.is_node_effectively_visible(id) {
                    return Vec::new();
                }
                (old, false)
            };
            let origin = normalized_origin(facts.origin);
            let position =
                facts.pos + (position_in_rect(rect, origin) - position_in_rect(old, origin));
            if !position.is_finite() {
                return Vec::new();
            }
            if position != facts.pos {
                moves.push((id, position));
            }
            if resizable && old.size != rect.size {
                let mut sizing = facts.sizing;
                if old.size.width != rect.size.width {
                    sizing.width = AxisSize::fixed(rect.size.width);
                }
                if old.size.height != rect.size.height {
                    sizing.height = AxisSize::fixed(rect.size.height);
                }
                resizes.push(GraphChange::ResizeNode { node: id, sizing });
            }
        }
        let mut changes = Vec::new();
        if !moves.is_empty() {
            changes.push(GraphChange::MoveNodes(moves));
        }
        changes.extend(resizes);
        changes
    }
}

fn grows_left(handle: ResizeHandle) -> bool {
    matches!(
        handle,
        ResizeHandle::TopLeft | ResizeHandle::Left | ResizeHandle::BottomLeft
    )
}

fn grows_up(handle: ResizeHandle) -> bool {
    matches!(
        handle,
        ResizeHandle::TopLeft | ResizeHandle::Top | ResizeHandle::TopRight
    )
}
