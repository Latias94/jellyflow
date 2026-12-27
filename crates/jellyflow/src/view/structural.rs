use std::sync::{Arc, RwLock};

use super::{CanvasView, LiveNodeRects, LiveStructuralRoutes};
use crate::{
    BranchAttachment, BranchLayoutMode, BranchSide, CanvasPoint, CanvasRect, EdgeKind, EdgePath,
    EdgePosition, EdgeRoute, FlattenedEdgePath, HandlePosition, InteractionPresentation, NodeId,
    StructuralConnectorMode, ViewEdgeId, handle_anchor_position,
};
use rustc_hash::{FxHashMap, FxHashSet};

#[derive(Debug, Default)]
pub(super) struct SummaryBoundsCache {
    revision: u64,
    braces: RwLock<FxHashMap<NodeId, Brace>>,
    brackets: FxHashMap<NodeId, (EdgePath, Arc<FlattenedEdgePath>)>,
    traversal: RwLock<SummaryTraversal>,
    resting: RwLock<Option<Arc<SummaryBounds>>>,
    preview: RwLock<Option<Arc<SummaryBounds>>>,
}

#[derive(Debug, Default)]
struct SummaryTraversal {
    revision: Option<u64>,
    stack: Vec<(NodeId, bool)>,
    members: FxHashSet<NodeId>,
    order: Vec<NodeId>,
    relevant: LiveNodeRects,
}

// Only discard the interrupted computation. Clear poison while holding the guard.
fn cache_write<T: Default>(lock: &RwLock<T>) -> std::sync::RwLockWriteGuard<'_, T> {
    lock.write().unwrap_or_else(|err| {
        let mut entry = err.into_inner();
        *entry = T::default();
        lock.clear_poison();
        entry
    })
}

#[derive(Debug)]
struct Brace {
    shape: crate::SummaryBracketShape,
    bounds: CanvasRect,
    side: crate::HandlePosition,
    apex: CanvasPoint,
    path: EdgePath,
}
impl SummaryBoundsCache {
    pub(super) fn invalidate(&mut self) {
        self.revision = self.revision.wrapping_add(1);
        self.brackets.clear();
        cache_write(&self.braces).clear();
    }
}

impl Clone for SummaryBoundsCache {
    fn clone(&self) -> Self {
        Self {
            revision: self.revision,
            braces: Default::default(),
            brackets: Default::default(),
            traversal: Default::default(),
            resting: RwLock::new(cache_write(&self.resting).clone()),
            preview: RwLock::default(),
        }
    }
}

#[derive(Debug, Clone, Default)]
struct SummaryBounds {
    revision: u64,
    live: LiveNodeRects,
    subtrees: FxHashMap<NodeId, CanvasRect>,
}

#[derive(Debug, Clone, Copy, Default)]
pub(super) struct BranchContext {
    depth: u16,
    route: Option<EdgeRoute>,
    attachment: Option<BranchAttachment>,
    first: Option<NodeId>,
    layout: Option<BranchLayoutMode>,
    wing_anchor: Option<NodeId>,
}

/// Independent geometry for the parent link of a visible child. The optional shared
/// stem is deliberately excluded from the flattened hit and slicing geometry.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct CachedStructuralRoute {
    pub(crate) underline_end: Option<CanvasPoint>,
    pub parent: NodeId,
    pub child: NodeId,
    pub endpoints: EdgePosition,
    pub path: EdgePath,
    pub flattened: FlattenedEdgePath,
    pub(crate) curves: crate::routing::QueryCurves,
    pub bounds: CanvasRect,
    pub trunk_segment: Option<crate::SharedTrunkPart>,
}

/// Canonical endpoints determine trunk membership before either side is spread.
pub(super) struct BranchGeometry {
    parent: NodeId,
    rects: [CanvasRect; 2],
    endpoints: EdgePosition,
    pub(super) centered: [Option<HandlePosition>; 2],
    route: EdgeRoute,
    rail: bool,
    underline_end: Option<CanvasPoint>,
}

impl CanvasView {
    /// Only an exact authored parent -> child mirror participates in branch editing.
    pub(crate) fn explicit_branch(&self, edge: &crate::EdgeFacts<'_>) -> Option<NodeId> {
        (self.detach_structural_edges
            && edge.kind == EdgeKind::Structural
            && self
                .nodes
                .get(&edge.target)
                .is_some_and(|n| n.branch_parent == Some(edge.source)))
        .then_some(edge.target)
    }

    pub(crate) fn suppresses(&self, kind: EdgeKind) -> bool {
        kind == EdgeKind::Structural && self.derived_route().is_some()
    }

    pub(crate) fn derived_route(&self) -> Option<EdgeRoute> {
        match self.structural_connectors {
            StructuralConnectorMode::ExplicitEdges => None,
            StructuralConnectorMode::DerivedFromBranchHierarchy { route, .. } => Some(route),
        }
    }

    #[must_use]
    pub const fn structural_connectors(&self) -> StructuralConnectorMode {
        self.structural_connectors
    }

    pub fn set_structural_connectors(&mut self, mode: StructuralConnectorMode) {
        self.configure_connectors(mode, self.orientation);
    }

    pub(crate) fn validated_connectors(
        &self,
        mode: StructuralConnectorMode,
    ) -> StructuralConnectorMode {
        match mode {
            StructuralConnectorMode::DerivedFromBranchHierarchy { attachment, .. }
                if !attachment.is_valid() =>
            {
                self.structural_connectors
            }
            _ => mode,
        }
    }

    pub(crate) fn configure_connectors(
        &mut self,
        mode: StructuralConnectorMode,
        orientation: BranchLayoutMode,
    ) {
        let mode = self.validated_connectors(mode);
        if self.structural_connectors == mode && self.orientation == orientation {
            return;
        }
        self.invalidate_emphasis();
        let was_derived = self.derived_route().is_some();
        let selection_size = self.selection_size();
        self.structural_connectors = mode;
        self.orientation = orientation;
        self.fan_out.invalidate_branch_peers(
            self.structural_routes
                .values()
                .flat_map(|r| [r.parent, r.child]),
        );
        self.structural_routes.clear();
        self.structural_index.clear();
        self.touch_scene();
        self.queue_all_structural();
        if was_derived != self.derived_route().is_some() {
            self.reproject_structural_edges();
        } else {
            self.index_dirty_edges();
        }
        self.prune_edge_selection();
        if self.selection_size() != selection_size {
            self.advance_selection();
        }
    }

    pub(super) fn update_branch_context(&mut self, id: NodeId) {
        let Some(node) = self.nodes.get(&id) else {
            return;
        };
        let mut branch = BranchContext::default();
        if self.outline_cycle_roots.binary_search(&id).is_err()
            && let Some(parent) = node.hierarchy_parent().and_then(|p| self.nodes.get(&p))
        {
            branch.depth = parent.branch.depth.saturating_add(1);
            branch.first = parent.branch.first.or(Some(id));
            branch.layout = parent.branch.layout;
            branch.route = parent.branch.route;
            branch.attachment = parent.branch.attachment;
            branch.wing_anchor = parent.branch.wing_anchor.or(Some(id));
        }
        if let Some(style) = node.branch_connector {
            branch.route = style.route.or(branch.route);
            branch.attachment = style.attachment.or(branch.attachment);
        }
        if let Some(layout) = node.branch_layout.filter(|mode| !mode.is_radial()) {
            branch.layout = Some(layout);
            branch.wing_anchor = None;
        }
        self.nodes.get_mut(&id).unwrap().branch = branch;
    }

    /// Document depth and first branch below the root, independent of the focus root.
    /// Standalone nodes have depth zero. Unknown nodes return None.
    #[must_use]
    pub fn branch_metadata(&self, id: NodeId) -> Option<(u16, Option<NodeId>)> {
        self.nodes
            .get(&id)
            .map(|n| (n.branch.depth, n.branch.first))
    }

    pub(crate) fn hierarchy_metadata(&self, id: NodeId) -> (Option<u16>, bool, Option<NodeId>) {
        let Some(node) = self.nodes.get(&id) else {
            return Default::default();
        };
        let in_tree = node.hierarchy_parent().is_some() || self.has_branch_children(id);
        (
            in_tree.then_some(node.branch.depth),
            node.branch_summary.is_some(),
            node.branch.first,
        )
    }

    pub(crate) fn orientation_for(
        &self,
        id: NodeId,
        fallback: BranchLayoutMode,
    ) -> BranchLayoutMode {
        if fallback.is_radial() {
            return fallback;
        }
        self.nodes
            .get(&id)
            .and_then(|n| n.branch.layout)
            .unwrap_or(fallback)
    }

    pub(crate) fn child_wing(
        &self,
        parent: NodeId,
        child: Option<NodeId>,
        live: Option<&LiveNodeRects>,
    ) -> Option<BranchSide> {
        self.child_wing_at(parent, child, |id| self.rect_at(id, live))
    }

    pub(super) fn rect_at(&self, id: NodeId, live: Option<&LiveNodeRects>) -> Option<CanvasRect> {
        live.and_then(|nodes| nodes.get(&id))
            .copied()
            .unwrap_or_else(|| self.nodes.get(&id).map(|n| n.rect))
    }

    fn child_wing_at(
        &self,
        parent: NodeId,
        child: Option<NodeId>,
        rect: impl Fn(NodeId) -> Option<CanvasRect>,
    ) -> Option<BranchSide> {
        let anchor = self.nodes.get(&parent)?.branch.wing_anchor.or(child)?;
        let node = self.nodes.get(&anchor)?;
        if node.branch_side != BranchSide::Auto {
            return Some(node.branch_side);
        }
        let center = |id| rect(id)?.center();
        Some(if center(anchor)?.x < center(node.hierarchy_parent()?)?.x {
            BranchSide::Left
        } else {
            BranchSide::Right
        })
    }

    #[must_use]
    pub fn structural_route(&self, child: NodeId) -> Option<&CachedStructuralRoute> {
        self.structural_routes.get(&child).map(AsRef::as_ref)
    }

    /// Returns `true` when `node` currently receives a structural bottom-underline connector.
    #[must_use]
    pub fn has_structural_underline(&self, node: NodeId) -> bool {
        self.structural_routes
            .get(&node)
            .is_some_and(|route| route.underline_end.is_some())
    }

    pub(crate) fn prune_structural_selection(&mut self) {
        self.selection
            .structural_branches
            .retain(|id| self.structural_routes.contains_key(id));
    }

    pub(super) fn queue_all_structural(&mut self) {
        self.fan_out.reset_branches();
        if self.derived_route().is_some() {
            self.fan_out
                .branches
                .extend(self.structural_routes.keys().copied());
            self.fan_out.branches.extend(
                self.nodes
                    .iter()
                    .filter_map(|(&id, n)| n.branch_parent.map(|_| id)),
            );
        }
    }

    pub(super) fn queue_structural_nodes(&mut self, ids: impl IntoIterator<Item = NodeId>) {
        let mut ids = ids.into_iter().peekable();
        if ids.peek().is_none() {
            return;
        }
        self.summary_bounds_cache.invalidate();
        if self.derived_route().is_none() {
            return;
        }
        let mut pending = std::mem::take(&mut self.fan_out.branches);
        self.live_scratch.with(|scratch| {
            self.collect_incident(ids, scratch);
            pending.extend(scratch.affected.drain());
        });
        self.fan_out.branches = pending;
    }

    pub(super) fn collect_incident(
        &self,
        ids: impl IntoIterator<Item = NodeId>,
        scratch: &mut super::LiveGeometryScratch,
    ) {
        let super::LiveGeometryScratch {
            affected,
            wings,
            visited,
            ..
        } = scratch;
        affected.clear();
        wings.clear();
        visited.clear();
        for id in ids {
            affected.insert(id);
            affected.extend(self.hierarchy_children(id).copied());
            // Auto wings are inferred from the first card and its parent's centers.
            // Their descendants share that decision, including during live motion.
            let Some(node) = self.nodes.get(&id) else {
                continue;
            };
            if self.orientation_for(id, self.orientation) != BranchLayoutMode::Bilateral {
                continue;
            }
            if node.branch.wing_anchor == Some(id) && node.branch_side == BranchSide::Auto {
                wings.push(id);
            } else if node.branch.wing_anchor.is_none() {
                wings.extend(self.hierarchy_children(id).copied().filter(|child| {
                    self.nodes
                        .get(child)
                        .is_some_and(|n| n.branch_side == BranchSide::Auto)
                }));
            }
        }
        while let Some(parent) = wings.pop() {
            if visited.insert(parent) {
                for &child in self.hierarchy_children(parent) {
                    affected.insert(child);
                    if self
                        .nodes
                        .get(&child)
                        .is_some_and(|n| n.branch_layout.is_none_or(BranchLayoutMode::is_radial))
                    {
                        wings.push(child);
                    }
                }
            }
        }
    }

    pub(super) fn refresh_structural(&mut self, child: NodeId) {
        if let Some(route) = self.compute_structural_in(
            child,
            None,
            None,
            None,
            || None,
            self.fan_ratios(ViewEdgeId::Structural(child)),
        ) {
            let bounds = route.bounds.expand(1.0).unwrap_or(route.bounds);
            self.structural_index.upsert(child, bounds);
            self.structural_routes.insert(child, route.into());
        } else {
            self.structural_routes.remove(&child);
            self.structural_index.remove(child);
            self.selection.structural_branches.remove(&child);
        }
    }

    pub(super) fn branch_geometry(
        &self,
        child: NodeId,
        rect: impl Fn(NodeId) -> Option<CanvasRect>,
        dragging_parent: Option<CanvasPoint>,
    ) -> Option<BranchGeometry> {
        let StructuralConnectorMode::DerivedFromBranchHierarchy { route, attachment } =
            self.structural_connectors
        else {
            return None;
        };
        let record = self.nodes.get(&child)?;
        let parent = record.branch_parent?;
        if self.navigate_parent(child)? != parent {
            return None;
        }
        let parent_context = self.nodes[&parent].branch;
        let mut route = parent_context.route.unwrap_or(route);
        if !self.is_node_effectively_visible(child) || parent == child || !route.is_valid() {
            return None;
        }
        let layout_mode = self.orientation_for(parent, self.orientation);
        let axes = layout_mode.resolve_axes(self.child_wing_at(parent, Some(child), &rect));
        let parent_rect = rect(parent)?;
        let child_rect = rect(child)?;
        let (from, to) = if layout_mode.is_radial() {
            let floating = BranchAttachment::Floating(crate::FloatingStrategy::RectIntersection);
            (floating, floating)
        } else {
            (
                parent_context.attachment.unwrap_or(attachment),
                record.branch.attachment.unwrap_or(attachment),
            )
        };
        if !from.is_valid() || !to.is_valid() {
            return None;
        }
        let vertical = axes.sibling_axis == crate::BranchAxis::Vertical;
        let underline = to.applies_underline_at(record.branch.depth as usize, vertical);
        if (underline || layout_mode.is_radial())
            && let EdgeRoute::MindmapBranch { underline, .. }
            | EdgeRoute::OrganicTrunk { underline, .. } = &mut route
        {
            *underline = false;
        }
        let outline_rail = if layout_mode == BranchLayoutMode::IndentOutline
            && dragging_parent.is_none()
            && child_rect.left() > parent_rect.left()
        {
            let target_y = if underline {
                to.underline_y(child_rect)
            } else {
                child_rect.origin.y + child_rect.size.height * 0.5
            };
            let min_rail = parent_rect.left() + 4.0;
            let max_rail = (parent_rect.right() - 4.0).min(child_rect.left() - 4.0);
            if target_y >= parent_rect.bottom() && min_rail <= max_rail {
                let desired = parent_rect.left()
                    + ((child_rect.left() - parent_rect.left()) * 0.45).clamp(8.0, 20.0);
                let rail_x = desired.clamp(min_rail, max_rail);
                Some((rail_x, target_y))
            } else {
                None
            }
        } else {
            None
        };
        let (source, target, centered) = if let Some((rail_x, target_y)) = outline_rail {
            let source = crate::EdgeEndpointPosition {
                point: CanvasPoint::new(rail_x, parent_rect.bottom()),
                position: crate::HandlePosition::Bottom,
            };
            let target = crate::EdgeEndpointPosition {
                point: CanvasPoint::new(child_rect.left(), target_y),
                position: crate::HandlePosition::Left,
            };
            (
                source,
                target,
                [None, (!underline).then_some(HandlePosition::Left)],
            )
        } else {
            let mut source = crate::routing::branch_endpoint(
                parent_rect,
                child_rect,
                axes.growth_handle,
                from,
                parent_context.depth,
            )?;
            let opposing =
                dragging_parent.map_or(parent_rect, |pos| CanvasRect::new(pos, Default::default()));
            let target = crate::routing::branch_endpoint(
                child_rect,
                opposing,
                axes.incoming_handle,
                to,
                record.branch.depth,
            )?;
            if let Some(pos) = dragging_parent {
                source.point = pos;
            }
            let mut centered = [
                from.centered_cardinal_side(
                    parent_rect,
                    child_rect.center()?,
                    axes.growth_handle,
                    parent_context.depth as usize,
                    vertical,
                ),
                to.centered_cardinal_side(
                    child_rect,
                    opposing.center()?,
                    axes.incoming_handle,
                    record.branch.depth as usize,
                    vertical,
                ),
            ];
            if layout_mode.is_radial() && dragging_parent.is_none() {
                route = match route {
                    EdgeRoute::MindmapBranch { curvature, .. } => EdgeRoute::MindmapBranch {
                        curvature: curvature.min(0.35),
                        underline: false,
                    },
                    EdgeRoute::OrganicTrunk { .. }
                    | EdgeRoute::Straight
                    | EdgeRoute::Arc { .. }
                    | EdgeRoute::Bezier { .. } => route,
                    EdgeRoute::ForkSpine { .. }
                    | EdgeRoute::Orthogonal { .. }
                    | EdgeRoute::SmoothStep { .. }
                    | EdgeRoute::Polyline { .. } => EdgeRoute::MindmapBranch {
                        curvature: 0.35,
                        underline: false,
                    },
                };
            }
            if let EdgeRoute::OrganicTrunk {
                stem_offset,
                curvature,
                underline,
                ..
            } = route
            {
                if dragging_parent.is_some()
                    || matches!(
                        from,
                        BranchAttachment::Floating(crate::FloatingStrategy::RectIntersection)
                    )
                    || !crate::routing::organic_eligible(source, target, stem_offset)
                {
                    route = EdgeRoute::MindmapBranch {
                        curvature,
                        underline,
                    };
                } else {
                    centered[0] = None;
                }
            }
            if let EdgeRoute::ForkSpine { spine_offset, .. } = route {
                if dragging_parent.is_some()
                    || matches!(
                        from,
                        BranchAttachment::Floating(crate::FloatingStrategy::RectIntersection)
                    )
                    || matches!(
                        to,
                        BranchAttachment::Floating(crate::FloatingStrategy::RectIntersection)
                    )
                    || !crate::routing::fork_endpoints_compatible(source, target, spine_offset)
                {
                    route = EdgeRoute::mindmap_branch();
                } else {
                    centered[0] = None;
                }
            }
            if dragging_parent.is_some() {
                centered[0] = None;
            }
            (source, target, centered)
        };
        let underline_end = if underline {
            let far = handle_anchor_position(child_rect, None, axes.growth_handle)?.point;
            Some(CanvasPoint::new(far.x, target.point.y))
        } else {
            None
        };
        Some(BranchGeometry {
            parent,
            rects: [parent_rect, child_rect],
            endpoints: EdgePosition { source, target },
            centered,
            route,
            rail: outline_rail.is_some(),
            underline_end,
        })
    }

    fn compute_structural_in(
        &self,
        child: NodeId,
        live: Option<&LiveNodeRects>,
        dragging_parent: Option<CanvasPoint>,
        query: Option<CanvasRect>,
        reusable: impl FnOnce() -> Option<CachedStructuralRoute>,
        ratios: [f32; 2],
    ) -> Option<CachedStructuralRoute> {
        let BranchGeometry {
            parent,
            rects,
            mut endpoints,
            centered,
            route,
            rail,
            underline_end,
        } = self.branch_geometry(child, |id| self.rect_at(id, live), dragging_parent)?;
        for (i, ep) in [&mut endpoints.source, &mut endpoints.target]
            .into_iter()
            .enumerate()
        {
            if ratios[i] != 0.5
                && let Some(side) = centered[i]
            {
                ep.point = rects[i].side_anchor(side, ratios[i])?;
            }
        }
        let EdgePosition { source, target } = endpoints;
        if let Some(query) = query
            && (rail || route.center().is_none())
            && let Some(span) = CanvasRect::from_points(source.point, target.point)
            && let Some(envelope) = span.union(rects[1]).and_then(|r| {
                r.expand(if rail {
                    0.
                } else {
                    super::routes::route_bounding_margin(route, false, span, 0.)
                })
            })
            && !query.intersects(envelope)
        {
            return None;
        }
        // Non-branch nodes and culled candidates must not consume a spare route.
        let (old_path, flat, curves) = reusable()
            .map(|old| (old.path, old.flattened, old.curves))
            .unwrap_or_else(|| (EdgePath::empty(), Default::default(), Default::default()));
        let (mut path, trunk_segment) = if rail {
            indent_outline_rail_path(source.point, target.point, old_path.commands)?
        } else if matches!(route, EdgeRoute::OrganicTrunk { .. }) {
            let mut path = old_path;
            let part = crate::routing::refill_organic(&mut path, route, endpoints, 0.)?;
            (path, Some(part))
        } else if let EdgeRoute::ForkSpine {
            spine_offset,
            border_radius,
        } = route
        {
            let split =
                crate::routing::refill_fork(source, target, spine_offset, border_radius, old_path)?;
            (split.branch_path, split.trunk_segment)
        } else {
            (
                super::live_path::refill_path(old_path, route, endpoints)?,
                None,
            )
        };
        if let Some(end) = underline_end {
            path.commands.push(crate::PathCommand::LineTo(end));
        }
        let mut bounds = path.conservative_bounds()?;
        if let Some(stem) = trunk_segment.and_then(crate::SharedTrunkPart::bounds) {
            bounds = bounds.union(stem).unwrap_or(bounds);
        }
        if query.is_some_and(|q| !q.intersects(bounds)) {
            return None;
        }
        // Underlines are paint-only.
        let commands = &path.commands[..path.commands.len() - usize::from(underline_end.is_some())];
        let (flattened, curves) =
            crate::routing::refill_flattened_into(commands, Default::default(), flat, curves)
                .ok()?;
        Some(CachedStructuralRoute {
            underline_end,
            parent,
            child,
            endpoints,
            path,
            flattened,
            curves,
            bounds,
            trunk_segment,
        })
    }

    fn summary_bounds(&self, live: &LiveNodeRects) -> Arc<SummaryBounds> {
        let cache = &self.summary_bounds_cache;
        let mut traversal = cache_write(&cache.traversal);
        let SummaryTraversal {
            revision,
            stack,
            members,
            order,
            relevant,
        } = &mut *traversal;
        if *revision != Some(cache.revision) {
            members.clear();
            order.clear();
            stack.clear();
            stack.extend(self.summaries_by_target.keys().map(|&id| (id, false)));
            while let Some((id, expanded)) = stack.pop() {
                if expanded {
                    order.push(id);
                } else if members.insert(id) {
                    stack.push((id, true));
                    stack.extend(self.hierarchy_children(id).map(|&child| (child, false)));
                }
            }
            *revision = Some(cache.revision);
        }
        relevant.clear();
        for (&id, &rect) in live {
            if members.contains(&id) {
                relevant.insert(id, rect);
            }
        }
        let mut entry = cache_write(if relevant.is_empty() {
            &cache.resting
        } else {
            &cache.preview
        });
        if let Some(bounds) = entry.as_ref()
            && bounds.revision == cache.revision
            && bounds.live == *relevant
        {
            return Arc::clone(bounds);
        }
        let slot = entry.get_or_insert_with(Arc::default);
        let bounds = Arc::make_mut(slot);
        bounds.revision = cache.revision;
        bounds.live.clone_from(relevant);
        let subtrees = &mut bounds.subtrees;
        subtrees.clear();
        for &id in order.iter() {
            let own = self
                .is_node_effectively_visible(id)
                .then(|| self.summary_node_rect(live, id))
                .flatten();
            let bounds = own
                .into_iter()
                .chain(
                    self.hierarchy_children(id)
                        .filter_map(|child| subtrees.get(child).copied()),
                )
                .reduce(|a, b| a.union(b).unwrap_or(a));
            if let Some(bounds) = bounds {
                subtrees.insert(id, bounds);
            }
        }
        Arc::clone(slot)
    }

    fn summary_node_rect(&self, live: &LiveNodeRects, id: NodeId) -> Option<CanvasRect> {
        live.get(&id)
            .copied()
            .unwrap_or_else(|| self.nodes.get(&id).map(|node| node.rect))
    }

    pub(crate) fn flattened_bracket(
        &mut self,
        id: NodeId,
        path: crate::EdgePathView<'_>,
    ) -> Option<Arc<FlattenedEdgePath>> {
        let cache = &mut self.summary_bounds_cache.brackets;
        // A preview can move a target without changing resting geometry.
        if let Some((old, flat)) = cache.get(&id)
            && old.commands == path.commands
            && old.label == path.label
        {
            return Some(Arc::clone(flat));
        }
        let path = path.to_owned();
        let flat = Arc::new(crate::flatten_edge_path(&path, Default::default()).ok()?);
        cache.insert(id, (path, Arc::clone(&flat)));
        Some(flat)
    }

    pub(crate) fn summary_brackets(
        &self,
        live: &LiveNodeRects,
        viewport: Option<CanvasRect>,
        plan: &mut crate::EdgePaintPlan,
    ) {
        if self.summaries_by_parent.is_empty() {
            return;
        }
        let viewport = viewport.and_then(|r| r.expand(128.0 / self.viewport.zoom));
        let cached = self.summary_bounds(live);
        let mut braces = cache_write(&self.summary_bounds_cache.braces);
        for &id in self.summaries_by_parent.values().flatten() {
            if self.focus_root == Some(id) || !self.is_node_effectively_visible(id) {
                continue;
            }
            let Some(node) = self.nodes.get(&id) else {
                continue;
            };
            let Some(summary) = &node.branch_summary else {
                continue;
            };
            let parent = summary.parent;
            let mut targets = summary
                .targets
                .iter()
                .copied()
                .filter(|&target| self.is_node_effectively_visible(target))
                .peekable();
            let Some(&first) = targets.peek() else {
                continue;
            };
            let layout_mode = self.orientation_for(parent, self.orientation);
            let axes = layout_mode.resolve_axes(self.child_wing(parent, Some(first), Some(live)));
            let bounds = targets
                .filter_map(|target| cached.subtrees.get(&target).copied())
                .reduce(|left, right| left.union(right).unwrap_or(left));
            let Some(bounds) = bounds else {
                continue;
            };
            let Some(card) = self.summary_node_rect(live, id) else {
                continue;
            };
            let branch = node.branch;
            let attachment = if layout_mode.is_radial() {
                BranchAttachment::SideCenter
            } else {
                branch
                    .attachment
                    .unwrap_or(match self.structural_connectors {
                        StructuralConnectorMode::DerivedFromBranchHierarchy {
                            attachment, ..
                        } => attachment,
                        _ => BranchAttachment::SideCenter,
                    })
            };
            // In a radial layout the summary may sit on any side of its range.
            // Pick the facing side so the brace never crosses the covered cards.
            let axes = if layout_mode.is_radial() {
                let (Some(cc), Some(bc)) = (card.center(), bounds.center()) else {
                    continue;
                };
                let gaps = [
                    (card.left() - bounds.right(), BranchLayoutMode::Right),
                    (bounds.left() - card.right(), BranchLayoutMode::Left),
                    (bounds.top() - card.bottom(), BranchLayoutMode::BottomUp),
                    (card.top() - bounds.bottom(), BranchLayoutMode::TopDown),
                ];
                let best_gap = gaps
                    .into_iter()
                    .filter(|(gap, _)| *gap >= 0.0)
                    .max_by(|(a, _), (b, _)| a.total_cmp(b));
                if let Some((_, mode)) = best_gap {
                    mode.resolve_axes(None)
                } else {
                    let dx = cc.x - bc.x;
                    let dy = cc.y - bc.y;
                    if dx.abs() >= dy.abs() {
                        if dx >= 0.0 {
                            BranchLayoutMode::Right.resolve_axes(None)
                        } else {
                            BranchLayoutMode::Left.resolve_axes(None)
                        }
                    } else if dy >= 0.0 {
                        BranchLayoutMode::TopDown.resolve_axes(None)
                    } else {
                        BranchLayoutMode::BottomUp.resolve_axes(None)
                    }
                }
            } else if axes.sibling_axis == crate::BranchAxis::Vertical
                && card.left() < bounds.right()
                && card.right() > bounds.left()
                && (card.bottom() < bounds.top() || card.top() > bounds.bottom())
                && let Some(center) = bounds.center()
            {
                let flipped = if card.bottom() < bounds.top() {
                    BranchLayoutMode::BottomUp.resolve_axes(None)
                } else {
                    BranchLayoutMode::TopDown.resolve_axes(None)
                };
                // Keep active underlines pinned. A floating anchor may resolve a different
                // normal from the proposed flip, so use its actual side for the brace.
                if let Some(side) = attachment.centered_cardinal_side(
                    card,
                    center,
                    flipped.incoming_handle,
                    branch.depth as usize,
                    true,
                ) {
                    crate::BranchAxes {
                        incoming_handle: side,
                        growth_handle: side.opposite(),
                        ..flipped
                    }
                } else {
                    axes
                }
            } else {
                axes
            };
            let Some(anchor) = crate::routing::branch_endpoint(
                card,
                bounds,
                axes.incoming_handle,
                attachment,
                branch.depth,
            ) else {
                continue;
            };
            let side = axes.growth_handle;
            let apex = anchor.point;
            let shape = summary.shape.unwrap_or(self.summary_bracket_shape);
            let build = || Brace {
                shape,
                bounds,
                side,
                apex,
                path: crate::routing::summary_brace(bounds, side, apex, shape),
            };
            let brace = braces.entry(id).or_insert_with(build);
            if brace.shape != shape
                || (brace.bounds, brace.side, brace.apex) != (bounds, side, apex)
            {
                *brace = build()
            }
            let path = &brace.path;
            let Some(bounds) = path.conservative_bounds() else {
                continue;
            };
            if !path.is_finite() || viewport.is_some_and(|r| !r.intersects(bounds)) {
                continue;
            }
            let item = plan.push_bracket(id, parent, axes.growth_handle, path);
            item.shape = shape;
            (item.branch_depth, item.root_branch) = self.branch_metadata(id).unwrap_or_default();
            item.selected = self.selection.nodes.contains(&id);
        }
        plan.summary_brackets
            .sort_unstable_by_key(|item| item.summary_node);
    }

    pub(crate) fn gesture_branches(
        &self,
        nodes: &LiveNodeRects,
        affected: &FxHashSet<NodeId>,
        fan: &FxHashMap<ViewEdgeId, [f32; 2]>,
    ) -> LiveStructuralRoutes {
        if affected.is_empty() {
            return Default::default();
        }
        let candidates = affected
            .iter()
            .map(|&id| {
                let key = ViewEdgeId::Structural(id);
                let ratios = fan
                    .get(&key)
                    .copied()
                    .unwrap_or_else(|| self.fan_ratios(key));
                (
                    id,
                    super::DeferredBranch {
                        ratios,
                        route: Default::default(),
                    },
                )
            })
            .collect();
        LiveStructuralRoutes {
            deferred: Some(Box::new(super::DeferredBranches {
                nodes: nodes.clone(),
                candidates,
            })),
            ..Default::default()
        }
    }

    pub(crate) fn live_structural_into(
        &self,
        presentation: &InteractionPresentation,
        nodes: &LiveNodeRects,
        query: Option<CanvasRect>,
        affected: &mut FxHashSet<NodeId>,
        fan: &FxHashMap<ViewEdgeId, [f32; 2]>,
        routes: &mut LiveStructuralRoutes,
    ) {
        routes.culled.clear();
        routes.deferred = None;
        routes.ready.retain(|id, route| {
            if affected.contains(id) {
                return true;
            }
            routes.spare.extend(route.take());
            false
        });
        for id in affected.drain() {
            let mut old = routes.ready.remove(&id).flatten();
            let reuse = || old.take().or_else(|| routes.spare.pop());
            let drag = presentation
                .branch_reconnect
                .filter(|&(child, _)| child == id)
                .map(|(_, p)| p);
            let key = ViewEdgeId::Structural(id);
            let ratios = fan
                .get(&key)
                .copied()
                .unwrap_or_else(|| self.fan_ratios(key));
            if let Some(route) =
                self.compute_structural_in(id, Some(nodes), drag, query, reuse, ratios)
            {
                routes.ready.insert(id, Some(route));
            } else {
                routes.spare.extend(old);
                routes.culled.insert(id);
            }
        }
    }

    pub(crate) fn structural_candidates(
        &self,
        bounds: CanvasRect,
        live: Option<&LiveStructuralRoutes>,
    ) -> Vec<NodeId> {
        let mut out = Vec::new();
        self.visit_structural_candidates(bounds, live, |id| out.push(id));
        out
    }
    pub(crate) fn visit_structural_candidates(
        &self,
        bounds: CanvasRect,
        live: Option<&LiveStructuralRoutes>,
        mut visit: impl FnMut(NodeId),
    ) {
        self.node_query.with(|scratch| {
            self.structural_index
                .query_rect_into_with_scratch(bounds, scratch);
            let ids = &mut scratch.keys;
            if let Some(live) = live {
                ids.retain(|id| !live.contains_key(id));
                ids.extend(
                    live.ready
                        .iter()
                        .filter_map(|(&id, r)| r.is_some().then_some(id)),
                );
                if let Some(deferred) = &live.deferred {
                    for (&id, candidate) in &deferred.candidates {
                        let slot = &candidate.route;
                        if slot.get().is_none()
                            && let Some(route) = self.compute_structural_in(
                                id,
                                Some(&deferred.nodes),
                                None,
                                Some(bounds),
                                || None,
                                candidate.ratios,
                            )
                        {
                            let _ = slot.set(Box::new(Some(route)));
                        }
                        if slot.get().is_some() {
                            ids.push(id);
                        }
                    }
                }
            }
            ids.sort_unstable();
            ids.dedup();
            ids.iter().copied().for_each(&mut visit);
        });
    }
}

#[cfg(test)]
#[path = "../../tests/v015/wave23_summary_private.rs"]
mod wave23_summary_private;

fn indent_outline_rail_path(
    source: CanvasPoint,
    target: CanvasPoint,
    mut commands: Vec<crate::PathCommand>,
) -> Option<(EdgePath, Option<crate::SharedTrunkPart>)> {
    if !source.is_finite() || !target.is_finite() {
        return None;
    }
    // Fan-out may move a centered child above the parent after rail selection.
    if target.y <= source.y {
        let ends = EdgePosition {
            source: crate::EdgeEndpointPosition {
                point: source,
                position: HandlePosition::Bottom,
            },
            target: crate::EdgeEndpointPosition {
                point: target,
                position: HandlePosition::Left,
            },
        };
        let mut path = EdgePath::empty();
        path.commands = commands;
        return Some((
            crate::routing::refill_route(path, EdgeRoute::mindmap_branch(), ends, &[], None, 0.)?,
            None,
        ));
    }
    let dx = target.x - source.x;
    let dy = target.y - source.y;
    let r = dx.abs().min(dy.abs()).min(10.0);
    let corner = CanvasPoint::new(source.x, target.y);
    commands.clear();
    let bottom = CanvasPoint::new(source.x, target.y - if r > 0.5 { r } else { 0. });
    commands.push(crate::PathCommand::MoveTo(bottom));
    if r > 0.5 && dx.abs() > 0.5 && dy.abs() > 0.5 {
        let sy = dy.signum();
        let sx = dx.signum();
        let before = CanvasPoint::new(source.x, target.y - sy * r);
        let after = CanvasPoint::new(source.x + sx * r, target.y);
        // Quarter-circle cubic approximation (k = 0.5522847).
        let k = 0.552_284_7 * r;

        commands.push(crate::PathCommand::CubicTo {
            control1: CanvasPoint::new(source.x, before.y + sy * k),
            control2: CanvasPoint::new(after.x - sx * k, target.y),
            to: after,
        });
        if (target.x - after.x).abs() > 0.25 {
            commands.push(crate::PathCommand::LineTo(target));
        }
    } else {
        if target != corner {
            commands.push(crate::PathCommand::LineTo(target));
        }
    }
    let mid = CanvasPoint::new(source.x * 0.5 + target.x * 0.5, target.y);
    let path = EdgePath {
        commands,
        label: crate::EdgePathLabel {
            point: mid,
            offset_x: (mid.x - source.x).abs(),
            offset_y: (mid.y - source.y).abs(),
        },
    };
    path.is_finite().then_some((
        path,
        (bottom != source).then_some(crate::SharedTrunkPart::OutlineRail {
            top: source,
            bottom,
        }),
    ))
}
#[test]
fn poisoned_summary_entries_recover() {
    fn poison<T>(lock: &RwLock<T>) {
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _guard = lock.write().unwrap();
            panic!("interrupted refresh");
        }));
        assert!(lock.is_poisoned());
    }
    let mut view = CanvasView::default();
    let cache = &view.summary_bounds_cache;
    poison(&cache.braces);
    poison(&cache.resting);
    poison(&cache.preview);
    poison(&cache.traversal);
    view.summary_bounds_cache.invalidate();
    let original = view.summary_bounds(&Default::default());
    let mut live = LiveNodeRects::default();
    live.insert(NodeId::new(), None);
    assert!(Arc::ptr_eq(&original, &view.summary_bounds(&live)));
    let cache = &view.summary_bounds_cache;
    assert!(
        !cache.braces.is_poisoned()
            && !cache.resting.is_poisoned()
            && !cache.traversal.is_poisoned()
    );
    assert!(cache_write(&cache.preview).is_none());
    assert!(!cache.preview.is_poisoned());
}

#[test]
fn summary_only_tracks_target_descendants_and_culls_unrepresentable_braces() {
    use crate::*;
    let mut graph: Graph = Graph::new();
    let node = |x| {
        Node::new("card", CanvasPoint::new(x, 0.), ()).with_fixed_size(CanvasSize::new(60., 40.))
    };
    let root = graph.add_node(node(0.));
    let a = graph.add_node(node(150.).with_branch_parent(root, 0));
    let b = graph.add_node(node(200.).with_branch_parent(root, 1));
    let child = graph.add_node(node(250.).with_branch_parent(a, 0));
    let summary = graph.add_node(node(400.).with_branch_summary(BranchSummary::new(root, [a, b])));
    let other = graph.add_node(node(500.));
    let store = GraphStore::new(graph);
    let mut view = CanvasView::new();
    view.set_structural_connectors(StructuralConnectorMode::derived_with_attachment(
        EdgeRoute::fork_spine(),
        BranchAttachment::SideCenter,
    ));
    view.sync_graph(&store);
    let mut live = LiveNodeRects::default();
    let original = view.summary_bounds(&live);
    assert!(original.subtrees.contains_key(&child));
    live.insert(other, Some(view.node_rect(&store, other).unwrap()));
    assert!(Arc::ptr_eq(&original, &view.summary_bounds(&live)));
    live.insert(child, None);
    let preview = view.summary_bounds(&live);
    assert!(!Arc::ptr_eq(&preview, &original));
    live.insert(other, None);
    assert!(Arc::ptr_eq(&preview, &view.summary_bounds(&live)));
    let far = CanvasRect::new(CanvasPoint::new(-5000., -5000.), CanvasSize::new(50., 50.));
    assert!(
        view.compute_structural_in(a, None, None, Some(far), || None, [0.5; 2])
            .is_none()
    );
    for (id, x) in [(a, -2e38), (b, -2e38), (summary, 2e38)] {
        live.insert(
            id,
            Some(CanvasRect::new(
                CanvasPoint::new(x, 0.),
                CanvasSize::new(1e32, 60.),
            )),
        );
    }
    let mut plan = EdgePaintPlan::default();
    view.summary_brackets(&live, None, &mut plan);
    assert!(
        plan.summary_brackets.iter().all(|item| plan
            .bracket_path(item)
            .unwrap()
            .to_owned()
            .is_finite())
    );
    let bounds = CanvasRect::new(CanvasPoint::new(-2e38, 0.), CanvasSize::new(1e32, 60.));
    assert!(
        crate::routing::summary_brace(
            bounds,
            HandlePosition::Right,
            CanvasPoint::new(2e38, 25.),
            Default::default()
        )
        .is_finite()
    );
}
