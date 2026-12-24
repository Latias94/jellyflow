use std::collections::BTreeMap;

use crate::model::{AxisSize, NodeExtent, normalized_origin};

use crate::{
    CanvasEffects, CanvasPoint, CanvasRect, CanvasSize, CanvasView, GestureSettings, GraphChange,
    GraphPolicy, GraphSource, GroupResizePreview, InteractionPresentation, NodeId, PointerSample,
    ResizeHandle, ViewRect,
};

use super::container_fit::position_in_rect;
use super::snap::{UniformResize, resize_extent, scaled_rect, snap_resize_bounds};
use super::{CanvasController, InteractionMode};

#[derive(Debug, Clone, Copy)]
pub(crate) struct ResizeMember {
    pub node: NodeId,
    pub rect: CanvasRect,
    pub resizable: bool,
    pub(super) movable: bool,
}

impl ResizeMember {
    fn permitted(
        &self,
        view: &CanvasView,
        policy: &GraphPolicy,
        facts: &crate::NodeFacts<'_>,
    ) -> bool {
        view.is_node_effectively_visible(self.node)
            && !view.locks_node_coordinates(self.node)
            && if self.resizable {
                !view.is_container_collapsed(self.node) && view.can_resize_node(policy, facts)
            } else {
                !self.movable || view.can_drag_node(policy, facts)
            }
    }
}

pub(crate) fn group_resize_bounds_and_anchor<S: GraphSource + ?Sized>(
    source: &S,
    view: &CanvasView,
    presentation: &InteractionPresentation,
    viewport: ViewRect,
    policy: &GraphPolicy,
) -> Option<(CanvasRect, NodeId)> {
    if view.selection().nodes.len() < 2
        || policy.is_read_only()
        || view.selection_has_locked_coordinates()
    {
        return None;
    }
    let visible = viewport.to_canvas_rect(view.viewport())?;
    let mut bounds: Option<CanvasRect> = None;
    let mut resizable_count = 0;
    let mut anchor = None;
    for &node in &view.selection().nodes {
        let Some(rect) = view.effective_node_rect(node, presentation) else {
            continue;
        };
        let Some(facts) = source.node(node) else {
            continue;
        };
        let resizable = !view.is_container_collapsed(node) && view.can_resize_node(policy, &facts);
        if resizable {
            anchor.get_or_insert(node);
            if rect.intersection(visible).is_some() {
                resizable_count += 1;
            }
        }
        bounds = Some(bounds.map_or(Some(rect), |bounds| bounds.union(rect))?);
    }
    (resizable_count >= 2).then_some((bounds?, anchor?))
}

pub(crate) fn group_resize_selection<S: GraphSource + ?Sized>(
    source: &S,
    view: &CanvasView,
    presentation: &InteractionPresentation,
    viewport: ViewRect,
    policy: &GraphPolicy,
) -> Option<(CanvasRect, Vec<ResizeMember>)> {
    if view.selection().nodes.len() < 2
        || policy.is_read_only()
        || view.selection_has_locked_coordinates()
    {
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
            let resizable =
                !view.is_container_collapsed(node) && view.can_resize_node(policy, &facts);
            if resizable && rect.intersection(visible).is_some() {
                resizable_count += 1;
            }
            bounds = Some(bounds.map_or(Some(rect), |bounds| bounds.union(rect))?);
            Some(ResizeMember {
                node,
                rect,
                resizable,
                movable: resizable || view.can_drag_node(policy, &facts),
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
    snap_candidates: Vec<NodeId>,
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
        let followers = collapsed_followers(source, view, &members);
        self.clear_hover();
        self.mode = InteractionMode::PendingGroupResize {
            start_view: sample.view_pos,
            state: Box::new(GroupResizeState {
                start_canvas,
                bounds,
                members,
                followers,
                preview: GroupResizePreview::new(handle, bounds, BTreeMap::new(), Vec::new()),
                snap_candidates: Vec::new(),
            }),
        };
        self.track_pointer(sample, view);
        CanvasEffects {
            redraw: true,
            ..self.idle_output()
        }
    }
}

fn collapsed_followers<S: GraphSource + ?Sized>(
    source: &S,
    view: &CanvasView,
    members: &BTreeMap<NodeId, ResizeMember>,
) -> BTreeMap<NodeId, (NodeId, CanvasRect)> {
    let mut followers = BTreeMap::new();
    for (&container, member) in members {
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
    followers
}

impl GroupResizeState {
    pub(super) fn member_ids(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.members.keys().copied()
    }

    /// Keep the original pointer anchor and reapply the gesture to the latest document bounds.
    pub(super) fn group_resize_after_remote<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        view: &CanvasView,
        sample: Option<PointerSample>,
        settings: GestureSettings,
    ) -> Option<()> {
        let policy = source.policy();
        let mut bounds: Option<CanvasRect> = None;
        for member in self.members.values_mut() {
            let facts = source.node(member.node)?;
            if !member.permitted(view, &policy, &facts) {
                return None;
            }
            member.rect = view.node_rect(source, member.node)?;
            bounds = Some(match bounds {
                Some(b) => b.union(member.rect)?,
                None => member.rect,
            });
        }
        self.bounds = bounds?;
        self.followers = collapsed_followers(source, view, &self.members);
        self.preview = GroupResizePreview::new(
            self.preview.handle,
            self.bounds,
            BTreeMap::new(),
            Vec::new(),
        );
        if let Some(sample) = sample {
            self.update(
                source,
                view,
                sample,
                sample.view_pos.to_canvas_point(view.viewport())?,
                settings,
            );
            if self.preview.nodes.is_empty() {
                return None;
            }
        }
        Some(())
    }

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
        if sample.modifiers.alt {
            settings.alignment_snap_px = None;
            settings.grid_snap = None;
        }
        let (bounds, guides, uniform) =
            if (!moves_x || delta.x == 0.0) && (!moves_y || delta.y == 0.0) {
                (initial, [None, None], None)
            } else {
                let mut resize =
                    UniformResize::new(initial, handle, delta, settings, sample.modifiers.alt);
                for member in self.members.values().filter(|member| member.resizable) {
                    let Some(facts) = source.node(member.node) else {
                        return;
                    };
                    let extent = resize_extent(source, view, &facts, Some(&self.members));
                    resize.constrain(member.rect, facts.sizing, extent);
                }
                let fixed = self
                    .members
                    .values()
                    .filter(|m| m.movable && !m.resizable)
                    .map(|m| (m.node, m.node, m.rect));
                let followers = self
                    .followers
                    .iter()
                    .map(|(&id, &(owner, rect))| (id, owner, rect));
                for (id, owner, rect) in fixed.chain(followers) {
                    let Some(facts) = source.node(id) else { return };
                    let (bounds, parent) = match facts.extent {
                        NodeExtent::Unbounded => continue,
                        NodeExtent::Rect(bounds) => (bounds, None),
                        NodeExtent::Container => {
                            let Some(parent) = facts.container else {
                                continue;
                            };
                            // Descendants translate rigidly with their collapsed owner.
                            if parent == owner || self.followers.contains_key(&parent) {
                                continue;
                            }
                            let Some(bounds) = view.expanded_node_rect(parent) else {
                                continue;
                            };
                            (bounds, self.members.get(&parent))
                        }
                    };
                    let owner = self.members[&owner].rect;
                    resize.constrain_translation(
                        rect,
                        owner.center().unwrap_or(owner.origin),
                        bounds,
                        parent,
                    );
                }
                if sample.modifiers.shift {
                    let (anchor, scale) = resize.scale();
                    (
                        scaled_rect(initial, anchor, scale),
                        [None, None],
                        Some((anchor, scale)),
                    )
                } else {
                    let (bounds, guides) = snap_resize_bounds(
                        settings,
                        source,
                        view,
                        sample.viewport_size,
                        |id| self.members.contains_key(&id),
                        initial,
                        handle,
                        delta,
                        resize,
                        &self.preview.guides,
                        &mut self.snap_candidates,
                    );
                    (bounds, guides, None)
                }
            };
        if !bounds.is_positive_finite() {
            return;
        }
        let factor = CanvasPoint::new(
            bounds.size.width / initial.size.width,
            bounds.size.height / initial.size.height,
        );
        let transformed = |point: CanvasPoint| {
            let d = point - initial.origin;
            bounds.origin + CanvasPoint::new(d.x * factor.x, d.y * factor.y)
        };
        let member_rect = |member: &ResizeMember| {
            let old = member.rect;
            if bounds == initial || !member.movable {
                old
            } else if member.resizable
                && let Some((anchor, scale)) = uniform
            {
                scaled_rect(old, anchor, scale)
            } else if member.resizable {
                CanvasRect::new(
                    transformed(old.origin),
                    CanvasSize::new(old.size.width * factor.x, old.size.height * factor.y),
                )
            } else {
                let center = old.center().unwrap_or(old.origin);
                let center = if let Some((anchor, scale)) = uniform {
                    anchor + (center - anchor).scale(scale)
                } else {
                    transformed(center)
                };
                CanvasRect::new(
                    center - CanvasPoint::new(old.size.width * 0.5, old.size.height * 0.5),
                    old.size,
                )
            }
        };
        for member in self.members.values() {
            if !member_rect(member).is_positive_finite() {
                return;
            }
        }
        for &(owner, rect) in self.followers.values() {
            let owner_member = &self.members[&owner];
            let delta = member_rect(owner_member).origin - owner_member.rect.origin;
            if rect.translated(delta).is_none() {
                return;
            }
        }
        self.preview.handle = handle;
        self.preview.bounds = bounds;
        self.preview.guides.clear();
        self.preview.guides.extend(guides.into_iter().flatten());
        self.preview
            .nodes
            .retain(|id, _| self.members.contains_key(id) || self.followers.contains_key(id));
        for (&id, member) in &self.members {
            let rect = member_rect(member);
            if let Some(slot) = self.preview.nodes.get_mut(&id) {
                *slot = rect;
            } else {
                self.preview.nodes.insert(id, rect);
            }
        }
        for (&node, &(owner, rect)) in &self.followers {
            let delta = self.preview.nodes[&owner].origin - self.members[&owner].rect.origin;
            let rect = rect.translated(delta).expect("validated follower rect");
            if let Some(slot) = self.preview.nodes.get_mut(&node) {
                *slot = rect;
            } else {
                self.preview.nodes.insert(node, rect);
            }
        }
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
                if !member.permitted(view, policy, &facts) {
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
