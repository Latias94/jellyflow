use std::sync::{Arc, RwLock};

use super::{CanvasView, LiveNodeRects, LiveStructuralRoutes, visual_node_ids};
use crate::{
    BranchAttachment, BranchLayoutMode, BranchSide, CanvasPoint, CanvasRect, EdgeKind, EdgePath,
    EdgePosition, EdgeRoute, FlattenedEdgePath, InteractionPresentation, NodeId,
    StructuralConnectorMode, handle_anchor_position, resolve_edge_path,
};
use rustc_hash::{FxHashMap, FxHashSet};

#[derive(Debug, Default)]
pub(super) struct SummaryBoundsCache {
    revision: u64,
    braces: RwLock<FxHashMap<NodeId, Brace>>,
    brackets: FxHashMap<NodeId, (EdgePath, Arc<FlattenedEdgePath>)>,
    resting: RwLock<Option<Arc<SummaryBounds>>>,
    preview: RwLock<Option<Arc<SummaryBounds>>>,
}

#[derive(Debug)]
struct Brace {
    bounds: CanvasRect,
    side: crate::HandlePosition,
    apex: CanvasPoint,
    path: EdgePath,
}
impl SummaryBoundsCache {
    pub(super) fn invalidate(&mut self) {
        self.revision = self.revision.wrapping_add(1);
        self.brackets.clear();
        self.braces.get_mut().unwrap().clear();
    }
}

impl Clone for SummaryBoundsCache {
    fn clone(&self) -> Self {
        Self {
            revision: self.revision,
            braces: Default::default(),
            brackets: Default::default(),
            resting: RwLock::new(self.resting.read().ok().and_then(|entry| entry.clone())),
            preview: RwLock::default(),
        }
    }
}

#[derive(Debug)]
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
    pub trunk_segment: Option<(CanvasPoint, CanvasPoint)>,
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

    pub(crate) fn configure_connectors(
        &mut self,
        mode: StructuralConnectorMode,
        orientation: BranchLayoutMode,
    ) {
        if self.structural_connectors == mode && self.orientation == orientation {
            return;
        }
        self.invalidate_emphasis();
        self.projection_dirty = true;
        let selection_size = self.selection_size();
        self.structural_connectors = mode;
        self.orientation = orientation;
        self.structural_routes.clear();
        self.structural_index.clear();
        self.dirty_edges
            .extend(self.edge_fingerprints.keys().copied());
        if let Some((_, key)) = &mut self.last_sync {
            *key = None;
        }
        self.touch_scene();
        self.refresh_all_structural();
        self.prune_structural_selection();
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
        if let Some(layout) = node.branch_layout {
            branch.layout = Some(layout);
            branch.wing_anchor = None;
        }
        self.nodes.get_mut(&id).unwrap().branch = branch;
    }

    pub(crate) fn branch_metadata(&self, id: NodeId) -> (u16, Option<NodeId>) {
        self.nodes
            .get(&id)
            .map_or((0, None), |n| (n.branch.depth, n.branch.first))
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
        let anchor = self.nodes.get(&parent)?.branch.wing_anchor.or(child)?;
        let node = self.nodes.get(&anchor)?;
        if node.branch_side != BranchSide::Auto {
            return Some(node.branch_side);
        }
        let center = |id| {
            live.and_then(|nodes| nodes.get(&id))
                .copied()
                .unwrap_or_else(|| self.nodes.get(&id).map(|n| n.rect))?
                .center()
        };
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

    pub(super) fn refresh_all_structural(&mut self) {
        if self.derived_route().is_none() {
            return;
        }
        self.structural_routes.clear();
        self.structural_index.clear();
        for id in self.nodes.keys().copied().collect::<Vec<_>>() {
            self.refresh_structural(id);
        }
    }

    pub(super) fn refresh_structural_nodes(&mut self, ids: impl IntoIterator<Item = NodeId>) {
        let mut ids = ids.into_iter().peekable();
        if ids.peek().is_none() {
            return;
        }
        // These nodes changed geometry, hierarchy membership, or visibility.
        self.summary_bounds_cache.invalidate();
        if self.derived_route().is_none() {
            return;
        }
        let affected = self.incident_branches(ids);
        for child in affected {
            self.refresh_structural(child);
        }
    }

    fn incident_branches(&self, ids: impl IntoIterator<Item = NodeId>) -> FxHashSet<NodeId> {
        let mut scratch = super::LiveGeometryScratch::default();
        self.collect_incident(ids, &mut scratch);
        scratch.affected
    }
    fn collect_incident(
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
                        .is_some_and(|n| n.branch_layout.is_none())
                    {
                        wings.push(child);
                    }
                }
            }
        }
    }

    fn refresh_structural(&mut self, child: NodeId) {
        if let Some(route) = self.compute_structural(child, None, None) {
            let bounds = route.bounds.expand(1.0).unwrap_or(route.bounds);
            self.structural_index.upsert(child, bounds);
            self.structural_routes.insert(child, route.into());
        } else {
            self.structural_routes.remove(&child);
            self.structural_index.remove(child);
            self.selection.structural_branches.remove(&child);
        }
    }

    fn compute_structural(
        &self,
        child: NodeId,
        live: Option<&LiveNodeRects>,
        dragging_parent: Option<CanvasPoint>,
    ) -> Option<CachedStructuralRoute> {
        self.compute_structural_in(child, live, dragging_parent, None, None)
    }

    fn compute_structural_in(
        &self,
        child: NodeId,
        live: Option<&LiveNodeRects>,
        dragging_parent: Option<CanvasPoint>,
        query: Option<CanvasRect>,
        reusable: Option<CachedStructuralRoute>,
    ) -> Option<CachedStructuralRoute> {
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
        let rect = |id| {
            live.and_then(|nodes| nodes.get(&id))
                .copied()
                .unwrap_or_else(|| self.nodes.get(&id).map(|n| n.rect))
        };
        let layout_mode = self.orientation_for(parent, self.orientation);
        let axes = layout_mode.resolve_axes(self.child_wing(parent, Some(child), live));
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
        let underline = !layout_mode.is_radial()
            && to.applies_underline_at(
                record.branch.depth as usize,
                axes.sibling_axis == crate::BranchAxis::Vertical,
            );
        if underline && let EdgeRoute::MindmapBranch { underline, .. } = &mut route {
            *underline = false;
        }
        let outline_rail = if layout_mode == BranchLayoutMode::IndentOutline
            && dragging_parent.is_none()
            && child_rect.left() > parent_rect.left()
        {
            let inset = match to {
                BranchAttachment::BottomUnderline { inset_px, .. } if underline => {
                    inset_px.clamp(0.0, child_rect.size.height)
                }
                _ => 0.0,
            };
            let target_y = if underline {
                child_rect.bottom() - inset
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
        let mut prepared = None;
        let (source, target, mut path, trunk_segment) = if let Some((rail_x, target_y)) =
            outline_rail
        {
            let source = crate::EdgeEndpointPosition {
                point: CanvasPoint::new(rail_x, parent_rect.bottom()),
                position: crate::HandlePosition::Bottom,
            };
            let target = crate::EdgeEndpointPosition {
                point: CanvasPoint::new(child_rect.left(), target_y),
                position: crate::HandlePosition::Left,
            };
            let path = indent_outline_rail_path(source.point, target.point)?;
            (source, target, path, None)
        } else {
            let mut source = crate::routing::branch_endpoint(
                parent_rect,
                child_rect,
                axes.growth_handle,
                from,
                parent_context.depth,
            )?;
            let target = crate::routing::branch_endpoint(
                child_rect,
                parent_rect,
                axes.incoming_handle,
                to,
                record.branch.depth,
            )?;
            if let Some(pos) = dragging_parent {
                source.point = pos;
            }
            let endpoints = EdgePosition { source, target };
            // A free endpoint or radial layout has no parent fork trunk to share.
            let route = if layout_mode.is_radial() {
                match route {
                    EdgeRoute::MindmapBranch { curvature, .. } => EdgeRoute::MindmapBranch {
                        curvature: curvature.min(0.35),
                        underline: false,
                    },
                    EdgeRoute::Straight | EdgeRoute::Arc { .. } | EdgeRoute::Bezier { .. } => route,
                    _ => EdgeRoute::MindmapBranch {
                        curvature: 0.35,
                        underline: false,
                    },
                }
            } else if dragging_parent.is_some()
                || (matches!(route, EdgeRoute::ForkSpine { .. })
                    && (matches!(from, BranchAttachment::Floating(_))
                        || matches!(to, BranchAttachment::Floating(_))))
            {
                EdgeRoute::mindmap_branch()
            } else {
                route
            };
            let (path, trunk_segment) = if let EdgeRoute::ForkSpine {
                spine_offset,
                border_radius,
            } = route
            {
                let split =
                    crate::routing::interactive_fork(source, target, spine_offset, border_radius)?;
                (split.branch_path, split.trunk_segment)
            } else {
                let recycled = reusable.and_then(|old| {
                    let path = super::live_path::refill_path(old.path, route, endpoints)?;
                    prepared = super::live_path::refill_query(&path, old.flattened)
                        .map(|flat| (flat, Default::default()));
                    Some(path)
                });
                (
                    recycled.or_else(|| resolve_edge_path(route, endpoints))?,
                    None,
                )
            };
            (source, target, path, trunk_segment)
        };
        let endpoints = EdgePosition { source, target };
        let mut underline_end = None;
        if underline {
            let far = handle_anchor_position(child_rect, None, axes.growth_handle)?.point;
            let end = CanvasPoint::new(far.x, target.point.y);
            path.commands.push(crate::PathCommand::LineTo(end));
            underline_end = Some(end);
        }
        let mut bounds = path.conservative_bounds()?;
        if let Some((a, b)) = trunk_segment
            && let Some(stem) = CanvasRect::from_points(a, b)
        {
            bounds = bounds.union(stem).unwrap_or(bounds);
        }
        if query.is_some_and(|q| !q.intersects(bounds)) {
            return None;
        }
        // Underlines are paint-only.
        let commands = &path.commands[..path.commands.len() - usize::from(underline_end.is_some())];
        let (flattened, curves) = prepared
            .or_else(|| crate::routing::flatten_for_queries(commands, Default::default()).ok())?;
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
        let cache = if live.is_empty() {
            &self.summary_bounds_cache.resting
        } else {
            &self.summary_bounds_cache.preview
        };
        if let Ok(entry) = cache.read()
            && let Some(bounds) = entry.as_ref()
            && bounds.revision == self.summary_bounds_cache.revision
            && bounds.live == *live
        {
            return Arc::clone(bounds);
        }
        // Accumulate bottom-up across the union of target subtrees.
        let mut stack: Vec<_> = self
            .summaries_by_target
            .keys()
            .copied()
            .map(|id| (id, false))
            .collect();
        let mut visited = FxHashSet::default();
        let mut subtrees = FxHashMap::default();
        while let Some((id, expanded)) = stack.pop() {
            if expanded {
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
            } else if visited.insert(id) {
                stack.push((id, true));
                stack.extend(self.hierarchy_children(id).map(|&child| (child, false)));
            }
        }
        let bounds = Arc::new(SummaryBounds {
            revision: self.summary_bounds_cache.revision,
            live: live.clone(),
            subtrees,
        });
        if let Ok(mut entry) = cache.write() {
            *entry = Some(Arc::clone(&bounds));
        }
        bounds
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
        let mut braces = self.summary_bounds_cache.braces.write().unwrap();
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
            } else if matches!(attachment, BranchAttachment::SideCenter)
                && axes.sibling_axis == crate::BranchAxis::Vertical
                && card.left() < bounds.right()
                && card.right() > bounds.left()
            {
                if card.bottom() < bounds.top() {
                    BranchLayoutMode::BottomUp.resolve_axes(None)
                } else if card.top() > bounds.bottom() {
                    BranchLayoutMode::TopDown.resolve_axes(None)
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
            let build = || Brace {
                bounds,
                side,
                apex,
                path: crate::routing::summary_brace(bounds, side, apex),
            };
            let brace = braces.entry(id).or_insert_with(build);
            if (brace.bounds, brace.side, brace.apex) != (bounds, side, apex) {
                *brace = build()
            }
            let path = &brace.path;
            if let Some(viewport) = viewport
                && path
                    .conservative_bounds()
                    .is_some_and(|r| !r.intersects(viewport))
            {
                continue;
            }
            let item = plan.push_bracket(id, parent, axes.growth_handle, path);
            (item.branch_depth, item.root_branch) = self.branch_metadata(id);
            item.selected = self.selection.nodes.contains(&id);
        }
        plan.summary_brackets
            .sort_unstable_by_key(|item| item.summary_node);
    }

    pub(crate) fn gesture_branches(&self, nodes: &LiveNodeRects) -> LiveStructuralRoutes {
        if self.derived_route().is_none() || nodes.is_empty() {
            return Default::default();
        }
        let candidates = self
            .incident_branches(nodes.keys().copied())
            .into_iter()
            .map(|id| (id, Default::default()))
            .collect();
        LiveStructuralRoutes {
            ready: Default::default(),
            culled: Default::default(),
            deferred: Some(Box::new(super::DeferredBranches {
                nodes: nodes.clone(),
                candidates,
            })),
        }
    }

    pub(crate) fn live_structural(
        &self,
        presentation: &InteractionPresentation,
        nodes: &LiveNodeRects,
        query: Option<CanvasRect>,
    ) -> LiveStructuralRoutes {
        let mut routes = LiveStructuralRoutes::default();
        self.live_structural_into(presentation, nodes, query, &mut routes);
        routes
    }
    pub(crate) fn live_structural_into(
        &self,
        presentation: &InteractionPresentation,
        nodes: &LiveNodeRects,
        query: Option<CanvasRect>,
        routes: &mut LiveStructuralRoutes,
    ) {
        routes.culled.clear();
        routes.deferred = None;
        if self.derived_route().is_none() {
            routes.ready.clear();
            return;
        }
        self.live_scratch.with(|scratch| {
            self.collect_incident(visual_node_ids(presentation), scratch);
            let affected = &mut scratch.affected;
            if let Some((child, _)) = presentation.branch_reconnect {
                affected.insert(child);
            }
            routes.ready.retain(|id, _| affected.contains(id));
            for id in affected.drain() {
                let old = routes.ready.remove(&id).flatten();
                let drag = presentation
                    .branch_reconnect
                    .filter(|&(child, _)| child == id)
                    .map(|(_, p)| p);
                // Store just the mask for rejected branches, never a full route-sized slot.
                if let Some(route) = self.compute_structural_in(id, Some(nodes), drag, query, old) {
                    routes.ready.insert(id, Some(route));
                } else {
                    routes.culled.insert(id);
                }
            }
        });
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
                    for (&id, slot) in &deferred.candidates {
                        if slot.get().is_none()
                            && let Some(route) = self.compute_structural_in(
                                id,
                                Some(&deferred.nodes),
                                None,
                                Some(bounds),
                                None,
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

fn indent_outline_rail_path(source: CanvasPoint, target: CanvasPoint) -> Option<EdgePath> {
    if !source.is_finite() || !target.is_finite() {
        return None;
    }
    let dx = target.x - source.x;
    let dy = target.y - source.y;
    let r = dx.abs().min(dy.abs()).min(10.0);
    let corner = CanvasPoint::new(source.x, target.y);
    let mut commands = Vec::with_capacity(4);
    commands.push(crate::PathCommand::MoveTo(source));
    if r > 0.5 && dx.abs() > 0.5 && dy.abs() > 0.5 {
        let sy = dy.signum();
        let sx = dx.signum();
        let before = CanvasPoint::new(source.x, target.y - sy * r);
        let after = CanvasPoint::new(source.x + sx * r, target.y);
        // Quarter-circle cubic approximation (k = 0.5522847).
        let k = 0.552_284_7 * r;
        if (before.y - source.y).abs() > 0.25 {
            commands.push(crate::PathCommand::LineTo(before));
        }
        commands.push(crate::PathCommand::CubicTo {
            control1: CanvasPoint::new(source.x, before.y + sy * k),
            control2: CanvasPoint::new(after.x - sx * k, target.y),
            to: after,
        });
        if (target.x - after.x).abs() > 0.25 {
            commands.push(crate::PathCommand::LineTo(target));
        }
    } else {
        if corner != source {
            commands.push(crate::PathCommand::LineTo(corner));
        }
        if target != corner {
            commands.push(crate::PathCommand::LineTo(target));
        }
    }
    let mid = CanvasPoint::new(source.x + dx * 0.5, target.y);
    let path = EdgePath {
        commands,
        label: crate::EdgePathLabel {
            point: mid,
            offset_x: (mid.x - source.x).abs(),
            offset_y: (mid.y - source.y).abs(),
        },
    };
    path.is_finite().then_some(path)
}
