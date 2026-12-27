use std::borrow::Cow;

use rustc_hash::FxHashSet;

use crate::model::{EdgeKind, EdgeMarkerKind};
use crate::profile::EdgeLodPolicy;
use crate::view::{LiveGeometry, NodeEmphasis, has_visual_override, shared_edge_translation};
use crate::{
    CachedEdgeRoute, CanvasPoint, CanvasRect, CanvasView, EdgeFacts, EdgeId, GraphSource,
    HandlePosition, InteractionPresentation, PathCommand, PortId, SharedTrunkPart, ViewEdgeId,
    ViewPoint, ViewRect, ViewSize,
};

use super::items::ArenaSpan;
use super::{
    EdgePaintItem, EdgePaintPlan, EdgePathRef, SharedTrunkPaintItem, TrunkFamily,
    TrunkGeometryKind, TrunkGroupKey,
};

const PAINT_MARGIN: f32 =
    (crate::stroke::MAX_STROKE_WIDTH_PX + crate::stroke::MAX_HALO_WIDTH_PX) * 0.5 + 32.;
#[derive(Debug, Clone, Default)]
struct CrossingWork {
    #[cfg(test)]
    scanned_segments: usize,
    pairs: usize,
    segments: usize,
}
impl CrossingWork {
    fn new(limit: usize) -> Self {
        Self {
            #[cfg(test)]
            scanned_segments: 0,
            pairs: limit.saturating_mul(4096).min(65536),
            segments: limit.saturating_mul(16384).min(262144),
        }
    }
    fn charge(left: &mut usize) -> bool {
        if *left == 0 {
            return false;
        }
        *left -= 1;
        true
    }
}

#[derive(Debug, Clone, Copy)]
struct Arms {
    start: CanvasPoint,
    junction: CanvasPoint,
    ends: [Option<CanvasPoint>; 2],
}
#[derive(Debug, Default, Clone)]
struct Trunks {
    indices: rustc_hash::FxHashMap<TrunkGroupKey, usize>,
    arms: Vec<Arms>,
}
impl SharedTrunkPart {
    pub(super) fn group_geometry(
        self,
        parent: crate::NodeId,
        side: HandlePosition,
        port: Option<PortId>,
    ) -> (
        TrunkGroupKey,
        CanvasPoint,
        CanvasPoint,
        Option<CanvasPoint>,
        f32,
    ) {
        let (family, start, junction, end, offset) = match self {
            SharedTrunkPart::OrganicStem {
                start,
                junction,
                stem_offset,
            } => (
                TrunkFamily::OrganicTrunk,
                start,
                junction,
                None,
                stem_offset,
            ),
            SharedTrunkPart::OutlineRail { top, bottom } => {
                (TrunkFamily::OutlineRail, top, top, Some(bottom), 0.)
            }
            SharedTrunkPart::ForkStemAndSpine {
                stem,
                junction,
                spine_end,
            } => (
                TrunkFamily::ForkSpine,
                stem.map_or(junction, |s| s.0),
                junction,
                spine_end,
                0.,
            ),
        };
        let group = TrunkGroupKey {
            parent,
            side,
            family,
            source_port: port,
            quantized_anchor: [start.x, start.y].map(|x| (f64::from(x) * 1024.).round() as i64),
            geometry: [start.x, start.y, junction.x, junction.y, offset]
                .map(|x| if x == 0. { 0 } else { x.to_bits() }),
        };
        (group, start, junction, end, offset)
    }
}
impl Trunks {
    fn clear(&mut self) {
        self.indices.clear();
        self.arms.clear();
    }
    fn add(
        &mut self,
        view: &CanvasView,
        plan: &mut EdgePaintPlan,
        item: &mut EdgePaintItem,
        port: Option<PortId>,
        part: Option<SharedTrunkPart>,
    ) {
        let Some(part) = part else { return };
        let (group, start, junction, end, offset) =
            part.group_geometry(item.effective_source, item.source_side, port);
        let family = group.family;
        let ratio = (offset / (offset + 96.)).min(0.45);
        let index = *self.indices.entry(group).or_insert_with(|| {
            let i = self.arms.len();
            self.arms.push(Arms {
                start,
                junction,
                ends: [None; 2],
            });
            let (parent_branch_depth, parent_is_summary, root_branch) =
                view.hierarchy_metadata(group.parent);
            plan.shared_trunks.push(SharedTrunkPaintItem {
                parent_branch_depth,
                parent_is_summary,
                root_branch,
                group,
                geometry: if family == TrunkFamily::ForkSpine {
                    TrunkGeometryKind::OrthogonalFork { junction }
                } else {
                    TrunkGeometryKind::ContinuousPath
                },
                kind: item.kind,
                stem_taper_ratio: ratio,
                member_count: 0,
                all_dimmed: true,
                all_simplified: true,
                stem_length: start.distance_to(junction),
                hide_markers: true,
                lod_opacity: 0.,
                source_marker: EdgeMarkerKind::None,
                source_marker_backoff_px: 0.,
                generation: plan.generation,
                commands: Default::default(),
                crossing_gaps: Default::default(),
            });
            i
        });
        let trunk = &mut plan.shared_trunks[index];
        if let Some(p) = end {
            let slot =
                &mut self.arms[index].ends[usize::from(p.x < junction.x || p.y < junction.y)];
            if slot.is_none_or(|q| junction.distance_to(q) < junction.distance_to(p)) {
                *slot = Some(p);
            }
        }
        trunk.member_count += 1;
        trunk.all_simplified &= item.simplified_lod;
        trunk.all_dimmed &= item.emphasis == NodeEmphasis::Dimmed;
        trunk.lod_opacity = trunk.lod_opacity.max(item.lod_opacity);
        trunk.hide_markers &= item.hide_markers;
        if trunk.source_marker == EdgeMarkerKind::None {
            trunk.source_marker = item.source_marker;
            trunk.source_marker_backoff_px = item.source_marker_backoff_px;
        }
        item.trunk_group = Some(group);
        item.trunk_taper_ratio = ratio;
        item.source_marker = EdgeMarkerKind::None;
        item.source_marker_backoff_px = 0.;
    }
    fn finish(&self, plan: &mut EdgePaintPlan) {
        for (arm, item) in self.arms.iter().zip(&mut plan.shared_trunks) {
            let mut line = |a, b| {
                item.commands
                    .push(&mut plan.trunk_commands, PathCommand::MoveTo(a));
                item.commands
                    .push(&mut plan.trunk_commands, PathCommand::LineTo(b));
            };
            if arm.start != arm.junction {
                line(arm.start, arm.junction);
            }
            for &end in arm.ends.iter().flatten() {
                line(arm.junction, end);
            }
        }
    }
}
impl EdgePaintPlan {
    /// Stable within this generation, in bottom-layer painter order.
    pub fn trunk_index(&self, key: TrunkGroupKey) -> Option<usize> {
        self.scratch
            .trunks
            .indices
            .get(&key)
            .copied()
            .filter(|&i| self.shared_trunks.get(i).is_some_and(|t| t.group == key))
    }
}
#[derive(Debug, Default, Clone)]
pub(super) struct EdgePaintScratch {
    trunks: Trunks,
    ids: Vec<crate::NodeId>,
    authored: Vec<(i32, EdgeId)>,
    crossings: CrossingScratch,
}
#[derive(Debug, Clone)]
struct VisiblePath {
    paint: super::items::ArenaSpan,
    segments: std::ops::Range<usize>,
    total: f64,
}
#[derive(Debug, Default, Clone)]
struct CrossingScratch {
    fine: Vec<Segment>,
    visible_segments: Vec<(usize, f64, f64)>,
    visible_ranges: Vec<VisiblePath>,
    items: Vec<(usize, CanvasRect)>,
    sweep: Vec<usize>,
    max_right: Vec<f32>,
    candidates: Vec<usize>,
    work: CrossingWork,
    distances: rustc_hash::FxHashMap<u64, f64>,
}
// A negative live result must mask the indexed resting route, even if that
// route crosses the viewport. Only ReuseResting permits a cache lookup.
#[allow(clippy::large_enum_variant)]
enum LiveRoute {
    ReuseResting,
    CulledOffscreen,
    Solved(CachedEdgeRoute),
}

impl LiveRoute {
    fn record(self, edges: &mut crate::view::LiveEdgeRoutes, id: EdgeId) {
        let route = match self {
            Self::ReuseResting => return,
            Self::CulledOffscreen => {
                edges.culled.insert(id);
                return;
            }
            Self::Solved(route) => Some(route),
        };
        edges.ready.insert(id, route);
    }
}

impl CanvasView {
    /// Resolves paths and layer membership from post-flush measurements.
    pub fn build_edge_paint_plan<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        viewport_size: ViewSize,
        presentation: &InteractionPresentation,
    ) -> EdgePaintPlan {
        self.build_edge_paint_plan_with_options(
            source,
            viewport_size,
            presentation,
            EdgeLodPolicy::Full,
            crate::EdgeCrossingPolicy::Off,
        )
    }

    /// Resolve visible paths with explicit level-of-detail and crossing policies.
    pub fn build_edge_paint_plan_with_options<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        viewport_size: ViewSize,
        presentation: &InteractionPresentation,
        lod_policy: EdgeLodPolicy,
        crossings: crate::EdgeCrossingPolicy,
    ) -> EdgePaintPlan {
        let view_rect = ViewRect::new(ViewPoint::default(), viewport_size);
        let mut budget = crate::view::FrameRouteBudget::default();
        budget.paint_margin = PAINT_MARGIN;
        let (scene_edges, _, live) = self.scene_edges_reusing(
            source,
            view_rect,
            presentation,
            false,
            Default::default(),
            &mut FxHashSet::default(),
            &mut budget,
        );
        let mut plan = EdgePaintPlan::default();
        self.paint_edges(
            &live,
            source,
            presentation,
            &scene_edges,
            view_rect.to_canvas_rect(self.viewport),
            lod_policy,
            crossings,
            &mut plan,
        );
        plan
    }

    /// Resolves paths and layer membership from post-flush measurements using a precomputed
    /// visible-edge candidate set from Phase A ([`RenderLayoutPlan::visible_edges`](crate::scene::RenderLayoutPlan::visible_edges)).
    pub fn build_edge_paint_plan_for_edges<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        presentation: &InteractionPresentation,
        edges: &[EdgeId],
    ) -> EdgePaintPlan {
        self.build_filtered_edge_plan(
            source,
            presentation,
            edges,
            crate::EdgeCrossingPolicy::Off,
            |_, _| true,
        )
    }

    pub(crate) fn build_filtered_edge_plan<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        presentation: &InteractionPresentation,
        edges: &[EdgeId],
        crossings: crate::EdgeCrossingPolicy,
        include: impl Fn(&CanvasView, &EdgePaintItem) -> bool,
    ) -> EdgePaintPlan {
        self.resolve_dirty_edge_ids(source, edges.iter().copied());
        let mut live = LiveGeometry::default();
        self.live_geometry_in_into(
            source,
            presentation,
            None,
            &mut live,
            &mut Default::default(),
            &mut Default::default(),
        );
        let mut plan = EdgePaintPlan::default();
        self.paint_filtered_edges(
            &live,
            source,
            presentation,
            edges,
            None,
            EdgeLodPolicy::Full,
            crossings,
            include,
            &mut plan,
        );
        plan
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn paint_edges<S: GraphSource + ?Sized>(
        &self,
        live: &LiveGeometry,
        source: &S,
        presentation: &InteractionPresentation,
        edges: &[EdgeId],
        bounds: Option<CanvasRect>,
        lod_policy: EdgeLodPolicy,
        crossings: crate::EdgeCrossingPolicy,
        plan: &mut EdgePaintPlan,
    ) {
        self.paint_filtered_edges(
            live,
            source,
            presentation,
            edges,
            bounds,
            lod_policy,
            crossings,
            |_, _| true,
            plan,
        );
    }
    #[allow(clippy::too_many_arguments)]
    fn paint_filtered_edges<S: GraphSource + ?Sized>(
        &self,
        live: &LiveGeometry,
        source: &S,
        presentation: &InteractionPresentation,
        edges: &[EdgeId],
        bounds: Option<CanvasRect>,
        lod_policy: EdgeLodPolicy,
        crossings: crate::EdgeCrossingPolicy,
        include: impl Fn(&CanvasView, &EdgePaintItem) -> bool,
        plan: &mut EdgePaintPlan,
    ) {
        let emphasis_reach = self.cached_emphasis(source);
        plan.clear();
        plan.edge_crossings = crossings;
        let mut scratch = std::mem::take(&mut plan.scratch);
        let EdgePaintScratch {
            trunks,
            ids,
            authored,
            ..
        } = &mut scratch;
        trunks.clear();
        ids.clear();
        authored.clear();
        authored.extend(edges.iter().map(|&id| {
            (
                source.edge(id).and_then(|e| e.z_index).unwrap_or_default(),
                id,
            )
        }));
        authored.sort_unstable();
        for &(_, edge) in authored.iter() {
            let Some(facts) = source.edge(edge) else {
                continue;
            };
            let Some(route) = live
                .edges
                .get(&edge)
                .map_or_else(|| self.edge_route(edge), Option::as_ref)
            else {
                continue;
            };
            let proxied = route.proxied;
            let effective_source = route.effective_source;
            let effective_target = route.effective_target;
            let source_side = route.endpoints.source.position;
            let (branch_depth, root_branch) =
                self.branch_metadata(facts.target).unwrap_or_default();
            let path = if live.edges.contains_key(&edge) {
                plan.dynamic(&route.path, &route.flattened.segments)
            } else {
                EdgePathRef::Cached(edge)
            };
            let selected = self.selection.edges.contains(&edge);
            let hovered = presentation.hovered_edge == Some(edge);
            let (simplified_lod, hide_markers, lod_opacity) = edge_lod(
                lod_policy,
                self.viewport.zoom,
                selected || hovered || keeps_edge_detail(presentation, edge),
            );
            let emphasis = emphasis_reach
                .as_ref()
                .map_or(NodeEmphasis::Normal, |r| r.edge_emphasis(edge));
            let elevated = selected || hovered || emphasis == NodeEmphasis::Highlighted;
            let target_backoff = if effective_target != facts.target {
                0.0
            } else {
                facts
                    .target_anchor
                    .port_id()
                    .map_or(0.0, |pid| self.port_border_backoff_px(pid, presentation))
            };
            let mut item = EdgePaintItem {
                hover_progress: f32::from(hovered),
                emphasis_dim: f32::from(emphasis == NodeEmphasis::Dimmed),
                generation: plan.generation,
                crossing_gaps: Default::default(),
                paint: super::items::EdgePaintGeometry {
                    target_side: route.endpoints.target.position,
                    has_underline_segment: false,
                    segments: Default::default(),
                },
                trunk_group: None,
                trunk_taper_ratio: 0.,
                view_edge: crate::ViewEdgeId::Authored(edge),
                source: facts.source,
                target: facts.target,
                effective_source,
                effective_target,
                branch_depth,
                root_branch,
                source_side,
                kind: facts.kind,
                proxied,
                selected,
                hovered,
                simplified_lod,
                hide_markers,
                lod_opacity,
                emphasis,
                source_marker: facts.source_marker,
                target_marker: facts.target_marker,
                source_marker_backoff_px: if effective_source == facts.source {
                    facts
                        .source_anchor
                        .port_id()
                        .map_or(0., |pid| self.port_border_backoff_px(pid, presentation))
                } else {
                    0.
                },
                target_marker_backoff_px: target_backoff,
                path,
            };
            if !include(self, &item) {
                continue;
            }
            item.protect_interaction(presentation);
            trunks.add(
                self,
                plan,
                &mut item,
                facts.source_anchor.port_id(),
                route.trunk_segment,
            );
            if elevated {
                plan.elevated_edges.push(item);
            } else {
                plan.resting_edges.push(item);
            }
        }
        self.summary_brackets(&live.nodes, bounds, plan);
        for item in &mut plan.summary_brackets {
            item.hovered = presentation.hovered_node == Some(item.summary_node);
            item.emphasis = emphasis_reach
                .as_ref()
                .map_or(NodeEmphasis::Normal, |reach| {
                    reach.node_emphasis(item.summary_node)
                });
        }
        if self.derived_route().is_some() {
            let live = &live.structural;
            if let Some(bounds) = bounds {
                self.visit_structural_candidates(
                    bounds
                        .expand(PAINT_MARGIN / self.viewport.zoom)
                        .unwrap_or(bounds),
                    Some(live),
                    |id| ids.push(id),
                );
            } else {
                ids.extend_from_slice(&self.draw_order)
            }
            for &child in ids.iter() {
                let Some(route) = live
                    .get(&child)
                    .map_or_else(|| self.structural_route(child), Option::as_ref)
                else {
                    continue;
                };
                let parent = route.parent;
                let (branch_depth, root_branch) = self.branch_metadata(child).unwrap_or_default();
                let selected = self.selection.structural_branches.contains(&child);
                let hovered = presentation.hovered_structural_branch == Some(child);
                let (simplified_lod, hide_markers, lod_opacity) =
                    edge_lod(lod_policy, self.viewport.zoom, selected || hovered);
                let emphasis = emphasis_reach.as_ref().map_or(NodeEmphasis::Normal, |r| {
                    r.structural_emphasis(self.emphasis_mode(), parent, child)
                });
                let mut item = EdgePaintItem {
                    hover_progress: f32::from(hovered),
                    emphasis_dim: f32::from(emphasis == NodeEmphasis::Dimmed),
                    generation: plan.generation,
                    crossing_gaps: Default::default(),
                    paint: super::items::EdgePaintGeometry {
                        target_side: route.endpoints.target.position,
                        has_underline_segment: route.underline_end.is_some(),
                        segments: Default::default(),
                    },
                    trunk_group: None,
                    trunk_taper_ratio: 0.,
                    view_edge: crate::ViewEdgeId::Structural(child),
                    source_side: route.endpoints.source.position,
                    kind: EdgeKind::Structural,
                    source: parent,
                    target: child,
                    effective_source: parent,
                    effective_target: child,
                    branch_depth,
                    root_branch,
                    selected,
                    hovered,
                    simplified_lod,
                    hide_markers,
                    lod_opacity,
                    emphasis,
                    proxied: false,
                    source_marker: EdgeMarkerKind::None,
                    target_marker: EdgeMarkerKind::None,
                    source_marker_backoff_px: 0.,
                    target_marker_backoff_px: 0.0,
                    path: if live.contains_key(&child) {
                        plan.dynamic(&route.path, &route.flattened.segments)
                    } else {
                        EdgePathRef::Structural(child)
                    },
                };
                if !include(self, &item) {
                    continue;
                }
                item.protect_interaction(presentation);
                trunks.add(self, plan, &mut item, None, route.trunk_segment);
                if selected || hovered || emphasis == NodeEmphasis::Highlighted {
                    plan.elevated_edges.push(item);
                } else {
                    plan.resting_edges.push(item);
                }
            }
        }
        trunks.finish(plan);
        if let Some((width_px, max_crossings)) = crossings.limits()
            && width_px.is_finite()
            && width_px > 0.0
            && max_crossings > 0
        {
            self.add_crossings(
                live,
                plan,
                bounds,
                width_px,
                max_crossings,
                &mut scratch.crossings,
            );
        }
        // Complete the paint arena even when crossings are disabled or the budget ran out.
        for index in 0..plan.resting_edges.len() + plan.elevated_edges.len() {
            plan.ensure_paint(self, index, &mut scratch.crossings.fine);
        }
        plan.scratch = scratch;
    }
    fn add_crossings(
        &self,
        live: &LiveGeometry,
        plan: &mut EdgePaintPlan,
        viewport: Option<CanvasRect>,
        width_px: f32,
        mut remaining: usize,
        scratch: &mut CrossingScratch,
    ) {
        use crate::ViewEdgeId;
        let visible = viewport.map(|r| r.expand(width_px * 0.5 / self.viewport.zoom).unwrap_or(r));
        let bounds_for = |id| {
            Some(match id {
                ViewEdgeId::Authored(id) => {
                    live.edges
                        .get(&id)
                        .map_or_else(|| self.edge_route(id), Option::as_ref)?
                        .bounds
                }
                ViewEdgeId::Structural(id) => {
                    live.structural
                        .get(&id)
                        .map_or_else(|| self.structural_route(id), Option::as_ref)?
                        .bounds
                }
            })
        };
        let CrossingScratch {
            items,
            visible_segments,
            visible_ranges,
            sweep,
            max_right,
            candidates,
            fine,
            work,
            distances,
        } = scratch;
        *work = CrossingWork::new(remaining);
        items.clear();
        sweep.clear();
        max_right.clear();
        // Prefix painter order with the non-interactive groups. Their segments use
        // the same sweep, viewport clipping and global work budgets as ordinary legs.
        let ntrunks = plan.shared_trunks.len();
        for (i, t) in plan.shared_trunks.iter().enumerate() {
            if !t.all_simplified
                && !t.hide_markers
                && let Some(bounds) = plan
                    .trunk_commands(t)
                    .and_then(crate::routing::commands_conservative_bounds)
            {
                items.push((i, bounds));
            }
        }
        for (i, item) in plan
            .resting_edges
            .iter()
            .chain(&plan.elevated_edges)
            .enumerate()
        {
            if !item.simplified_lod
                && !item.hide_markers
                && let Some(bounds) = bounds_for(item.view_edge)
            {
                items.push((ntrunks + i, bounds))
            }
        }
        visible_segments.clear();
        visible_ranges.clear();
        for &(index, _) in items.iter() {
            let span = if index < ntrunks {
                let commands = plan.trunk_commands(&plan.shared_trunks[index]).unwrap();
                fine.clear();
                if crate::flatten_commands_into(commands, Default::default(), fine).is_err() {
                    fine.clear();
                }
                ArenaSpan::append(&mut plan.dynamic_paint_segments, fine)
            } else {
                plan.ensure_paint(self, index - ntrunks, fine)
            };
            let path = CrossingPath::from_span(span, &plan.dynamic_paint_segments);
            let start = visible_segments.len();
            let mut total = 0.0;
            for (segment_index, segment) in path.iter().enumerate() {
                #[cfg(test)]
                {
                    work.scanned_segments += 1;
                }
                let len = (f64::from(segment.to.x) - f64::from(segment.from.x))
                    .hypot(f64::from(segment.to.y) - f64::from(segment.from.y));
                if visible.is_none_or(|r| {
                    crate::stroke::clip_axes([
                        (segment.from.x, segment.to.x, r.origin.x, r.size.width),
                        (segment.from.y, segment.to.y, r.origin.y, r.size.height),
                    ])
                    .is_some()
                }) {
                    visible_segments.push((segment_index, total, len));
                }
                total += len;
            }
            visible_ranges.push(VisiblePath {
                paint: span,
                segments: start..visible_segments.len(),
                total,
            });
        }
        sweep.extend(0..items.len());
        sweep.sort_unstable_by(|&a, &b| {
            items[a]
                .1
                .left()
                .total_cmp(&items[b].1.left())
                .then(a.cmp(&b))
        });
        // Index the maximum right edge reached by each sweep prefix. Each lower
        // edge can then skip expired prefixes and stop at the first later start.
        // Buffer just one row of painter-order candidates, even on dense graphs.
        let mut right = f32::NEG_INFINITY;
        max_right.extend(sweep.iter().map(|&i| {
            right = right.max(items[i].1.right());
            right
        }));
        for lower in 0..items.len() {
            if work.pairs == 0 {
                return;
            }
            distances.clear();
            let (index, bounds) = items[lower];
            let at = |i: usize| {
                if i < ntrunks {
                    let key = plan.shared_trunks[i].group;
                    return ([key.parent; 2], Some(key));
                }
                let i = i - ntrunks;
                let e = if i < plan.resting_edges.len() {
                    plan.resting_edges[i]
                } else {
                    plan.elevated_edges[i - plan.resting_edges.len()]
                };
                ([e.effective_source, e.effective_target], e.trunk_group)
            };
            let first = at(index);
            let start = max_right.partition_point(|&x| x < bounds.left());
            candidates.clear();
            for &upper in &sweep[start..] {
                if !CrossingWork::charge(&mut work.pairs) {
                    break;
                }
                let (idx, other) = items[upper];
                let second = at(idx);
                if other.left() > bounds.right() {
                    break;
                }
                if upper <= lower
                    || other.right() < bounds.left()
                    || other.top() > bounds.bottom()
                    || other.bottom() < bounds.top()
                {
                    continue;
                }
                // Structural fork siblings share the effective source (their parent).
                if first.0.iter().any(|id| second.0.contains(id))
                    || (first.1.is_some() && first.1 == second.1)
                {
                    continue;
                }
                candidates.push(upper);
            }
            if candidates.is_empty() {
                continue;
            }
            candidates.sort_unstable();
            let lower = &visible_ranges[lower];
            let total = lower.total;
            if total == 0.0 || lower.segments.is_empty() {
                continue;
            }
            let lower_path = CrossingPath::from_span(lower.paint, &plan.dynamic_paint_segments);
            for &upper in candidates.iter() {
                let upper = &visible_ranges[upper];
                if upper.segments.is_empty() {
                    continue;
                }
                let upper_path = CrossingPath::from_span(upper.paint, &plan.dynamic_paint_segments);
                let n = plan.resting_edges.len();
                let (span, gaps) = if index < ntrunks {
                    (
                        &mut plan.shared_trunks[index].crossing_gaps,
                        &mut plan.trunk_crossings,
                    )
                } else {
                    let i = index - ntrunks;
                    let item = if i < n {
                        &mut plan.resting_edges[i]
                    } else {
                        &mut plan.elevated_edges[i - n]
                    };
                    (&mut item.crossing_gaps, &mut plan.crossing_gaps)
                };
                for &(i, base, len) in &visible_segments[lower.segments.clone()] {
                    let a = &lower_path.segments[i];
                    for &(j, _, _) in &visible_segments[upper.segments.clone()] {
                        if !CrossingWork::charge(&mut work.segments) {
                            return;
                        }
                        let b = &upper_path.segments[j];
                        if a.from.x.max(a.to.x) < b.from.x.min(b.to.x)
                            || b.from.x.max(b.to.x) < a.from.x.min(a.to.x)
                            || a.from.y.max(a.to.y) < b.from.y.min(b.to.y)
                            || b.from.y.max(b.to.y) < a.from.y.min(a.to.y)
                        {
                            continue;
                        }
                        let lookahead = std::cell::Cell::from_mut(&mut work.segments);
                        if let Some((point, t)) = transverse_crossing(
                            a,
                            b,
                            || lower_path.next(i, lookahead),
                            || upper_path.next(j, lookahead),
                        ) && visible.is_none_or(|r| r.contains_point(point))
                        {
                            let distance = base + t * len;
                            let epsilon = 1e-3 / f64::from(self.viewport.zoom);
                            // One accepted distance per cell. Adjacent cells may
                            // also contain the same vertex after rounding.
                            let cell = (distance / epsilon).floor();
                            if [cell - 1., cell, cell + 1.].into_iter().any(|key| {
                                distances
                                    .get(&key.to_bits())
                                    .is_some_and(|&d| (d - distance).abs() <= epsilon)
                            }) {
                                continue;
                            }
                            distances.insert(cell.to_bits(), distance);
                            span.push(
                                gaps,
                                super::EdgeCrossingGap::at_distance(
                                    point, distance, total, width_px,
                                ),
                            );
                            remaining -= 1;
                            if remaining == 0 {
                                return;
                            }
                        }
                    }
                }
            }
        }
    }

    pub(super) fn scene_edges<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        viewport: ViewRect,
        presentation: &InteractionPresentation,
        include_empty: bool,
        paint_margin: f32,
    ) -> (Vec<EdgeId>, Vec<EdgeId>, LiveGeometry) {
        let mut budget = crate::view::FrameRouteBudget::default();
        budget.paint_margin = paint_margin;
        self.scene_edges_reusing(
            source,
            viewport,
            presentation,
            include_empty,
            Default::default(),
            &mut FxHashSet::default(),
            &mut budget,
        )
    }
    #[allow(clippy::too_many_arguments)]
    pub(super) fn scene_edges_reusing<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        viewport: ViewRect,
        presentation: &InteractionPresentation,
        include_empty: bool,
        buffers: (Vec<EdgeId>, Vec<EdgeId>, LiveGeometry),
        active: &mut FxHashSet<EdgeId>,
        budget: &mut crate::view::FrameRouteBudget,
    ) -> (Vec<EdgeId>, Vec<EdgeId>, LiveGeometry) {
        let (mut visible, mut extra, mut live) = buffers;
        let bounds = viewport.to_canvas_rect(self.viewport);
        let labels =
            super::chrome::edge_label_view_rect(viewport.size).to_canvas_rect(self.viewport);
        self.index_dirty_edges();
        budget.deferred = false;
        let Some(bounds) = bounds.filter(|_| viewport.is_positive_finite()) else {
            self.live_geometry_in_into(
                source,
                presentation,
                labels,
                &mut live,
                active,
                &mut Default::default(),
            );
            visible.clear();
            extra.clear();
            return (visible, extra, live);
        };
        self.live_geometry_in_into(source, presentation, labels, &mut live, active, budget);
        let radius = budget
            .paint_margin
            .max(32.)
            .max(self.max_interaction_width() * 0.5);
        let line = bounds.expand(radius / self.viewport.zoom).unwrap_or(bounds);
        let dragged_label = presentation
            .dragging_edge_label
            .map(|drag| drag.edge)
            .filter(|&id| reconnecting_edge(presentation) != Some(id));
        let (visible, extra) = self.frame_edge_query(
            source,
            line,
            labels.unwrap_or(line),
            include_empty,
            dragged_label,
            &mut live.edges,
            (visible, extra),
            budget,
        );
        (visible, extra, live)
    }

    fn live_translation<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        presentation: &InteractionPresentation,
        nid: crate::NodeId,
    ) -> Option<CanvasPoint> {
        if let Some(rect) = presentation
            .group_resize
            .as_ref()
            .and_then(|group| group.nodes.get(&nid))
        {
            let old = self.node_rect(source, nid)?;
            return (old.size == rect.size).then_some(rect.origin - old.origin);
        }
        if presentation.resizing_node.is_some_and(|r| r.node == nid)
            || presentation.node_size_overrides.contains_key(&nid)
        {
            None
        } else if let Some(&anim_pos) = presentation.node_visual_overrides.get(&nid) {
            self.view_resting_pos(nid).map(|rest| anim_pos - rest)
        } else if presentation.dragging_nodes.contains(&nid) {
            Some(presentation.drag_delta)
        } else {
            None
        }
    }

    /// Gestures can cover arbitrary canvas coordinates. Defer shaft solves
    /// until the query is known. Published label hits may occur independently
    /// of the shaft and need their progress available immediately.
    pub(crate) fn gesture_geometry<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        presentation: InteractionPresentation,
    ) -> LiveGeometry {
        use crate::view::{DeferredEdge, DeferredEdges, LiveEdgeRoutes};
        let nodes = self.live_node_overrides(&presentation);
        let mut active = self.incident_route_ids(nodes.keys().copied());
        let mut edges = LiveEdgeRoutes::default();
        let labels: FxHashSet<_> = self
            .drop_label_hits(source)
            .into_iter()
            .flat_map(crate::FrameHits::label_edges)
            .collect();
        let mut candidates = rustc_hash::FxHashMap::default();
        let structural = self.with_live_fan(
            &mut active,
            &nodes,
            &presentation,
            |active, branches, fan| {
                for id in active.drain() {
                    if !labels.contains(&id)
                        && let Some(bounds) = self.live_route_envelope(id, &nodes, |node| {
                            self.live_translation(source, &presentation, node)
                        })
                    {
                        candidates.insert(
                            id,
                            DeferredEdge {
                                fan: fan.get(&ViewEdgeId::Authored(id)).copied(),
                                bounds,
                                route: Default::default(),
                            },
                        );
                    } else if let Some(facts) = source.edge(id) {
                        self.live_route(
                            source,
                            &facts,
                            &presentation,
                            fan.get(&ViewEdgeId::Authored(id)).copied(),
                            None,
                            &mut Vec::new(),
                        )
                        .record(&mut edges, id);
                    }
                }
                self.gesture_branches(&nodes, branches, fan)
            },
        );
        if !candidates.is_empty() {
            edges.deferred = Some(Box::new(DeferredEdges {
                presentation,
                candidates,
            }));
        }
        LiveGeometry {
            hulls: self.frame_hulls(&nodes),
            structural,
            nodes,
            edges,
        }
    }

    pub(super) fn live_geometry_in_into<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        presentation: &InteractionPresentation,
        query: Option<CanvasRect>,
        live: &mut LiveGeometry,
        active_edges: &mut FxHashSet<EdgeId>,
        budget: &mut crate::view::FrameRouteBudget,
    ) {
        let nodes = &mut live.nodes;
        nodes.clear();
        nodes.extend(
            crate::view::visual_node_ids(presentation)
                .map(|id| (id, self.effective_node_rect(id, presentation))),
        );
        let radius = self
            .max_interaction_width()
            .max(PAINT_MARGIN)
            .max(budget.paint_margin);
        let query = query.and_then(|r| r.expand(radius / self.viewport.zoom));
        active_edges.clear();
        self.incident_route_ids_into(nodes.keys().copied(), active_edges);
        self.with_live_fan(
            active_edges,
            nodes,
            presentation,
            |active_edges, branches, fan| {
                self.live_structural_into(
                    presentation,
                    nodes,
                    query,
                    branches,
                    fan,
                    &mut live.structural,
                );
                let edges = &mut live.edges;
                edges.ready.retain(|id, route| {
                    if active_edges.contains(id) {
                        return true;
                    }
                    if let Some(old) = route.take() {
                        budget.spare.push(old);
                    }
                    false
                });
                edges.culled.clear();
                edges.deferred = None;
                for id in active_edges.drain() {
                    let old = edges.ready.remove(&id).flatten();
                    if let Some(query) = query
                        && presentation.bending_edge.is_none_or(|bend| bend.edge != id)
                        && presentation
                            .dragging_edge_label
                            .is_none_or(|label| label.edge != id)
                        && self
                            .live_route_envelope(id, nodes, |node| {
                                self.live_translation(source, presentation, node)
                            })
                            .is_some_and(|bounds| !bounds.intersects(query))
                    {
                        if let Some(old) = old {
                            budget.spare.push(old);
                        }
                        LiveRoute::CulledOffscreen.record(edges, id);
                        continue;
                    }
                    let Some(facts) = source.edge(id) else {
                        if let Some(old) = old {
                            budget.spare.push(old);
                        }
                        LiveRoute::CulledOffscreen.record(edges, id);
                        continue;
                    };
                    if budget.remaining.is_some()
                        && self.route_is_dirty(id)
                        && !budget.claim_live(id)
                    {
                        let route = self.straight_preview(
                            source,
                            &facts,
                            |nid| self.effective_node_rect(nid, presentation),
                            fan.get(&ViewEdgeId::Authored(id)).copied(),
                            old.or_else(|| budget.spare.pop()),
                        );
                        edges.ready.insert(id, route);
                        continue;
                    }
                    self.live_route(
                        source,
                        &facts,
                        presentation,
                        fan.get(&ViewEdgeId::Authored(id)).copied(),
                        old,
                        &mut budget.spare,
                    )
                    .record(edges, id);
                }
                if let Some(hidden) = reconnecting_edge(presentation) {
                    edges.ready.insert(hidden, None);
                }
            },
        );
        self.frame_hulls_into(nodes, &mut live.hulls);
    }

    pub(crate) fn scene_edge_route<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        edge: &EdgeFacts<'_>,
        presentation: &InteractionPresentation,
    ) -> Option<Cow<'_, CachedEdgeRoute>> {
        let fan = self.edge_fan_delta(
            edge.id,
            |id| self.effective_node_rect(id, presentation),
            presentation
                .bending_edge
                .filter(|b| b.edge == edge.id)
                .map(|b| b.route),
        );
        self.scene_edge_route_with_fan(source, edge, presentation, fan)
    }

    pub(crate) fn scene_edge_route_with_fan<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        edge: &EdgeFacts<'_>,
        presentation: &InteractionPresentation,
        fan: Option<[f32; 2]>,
    ) -> Option<Cow<'_, CachedEdgeRoute>> {
        match self.live_route(source, edge, presentation, fan, None, &mut Vec::new()) {
            LiveRoute::ReuseResting => self.edge_route(edge.id).map(Cow::Borrowed),
            LiveRoute::Solved(route) => Some(Cow::Owned(route)),
            LiveRoute::CulledOffscreen => None,
        }
    }

    fn live_route<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        edge: &EdgeFacts<'_>,
        presentation: &InteractionPresentation,
        fan: Option<[f32; 2]>,
        old: Option<CachedEdgeRoute>,
        spare: &mut Vec<CachedEdgeRoute>,
    ) -> LiveRoute {
        let Some((eff_src, eff_dst)) = self.scene_endpoints(edge) else {
            spare.extend(old);
            return LiveRoute::CulledOffscreen;
        };
        let bend = presentation.bending_edge.filter(|b| b.edge == edge.id);
        let translation = |nid| self.live_translation(source, presentation, nid);
        let delta = shared_edge_translation(edge, translation);
        if !has_visual_override(presentation, eff_src)
            && !has_visual_override(presentation, eff_dst)
            && fan.is_none()
            && bend.is_none()
            && delta.is_none()
        {
            spare.extend(old);
            return LiveRoute::ReuseResting;
        }
        self.resolve_edge_at(
            source,
            edge,
            (eff_src, eff_dst),
            bend.map(|b| b.route),
            if bend.is_none() {
                crate::view::RouteMode::AllowDerived
            } else {
                crate::view::RouteMode::Authored
            },
            |nid| self.effective_node_rect(nid, presentation),
            translation,
            fan.unwrap_or_else(|| self.fan_ratios(ViewEdgeId::Authored(edge.id))),
            old.or_else(|| spare.pop()),
        )
        .map_or(LiveRoute::CulledOffscreen, LiveRoute::Solved)
    }

    fn port_border_backoff_px(&self, port: PortId, presentation: &InteractionPresentation) -> f32 {
        let Some(geom) = self.port_geometry(port) else {
            return 0.0;
        };
        let Some(node) = self.effective_node_rect(geom.node, presentation) else {
            return 0.0;
        };
        let Some(geom) = self.port_geometry_for_rect(port, geom.node, node) else {
            return 0.0;
        };
        let r = geom.rect_in_node;
        let inset = match geom.anchor.position {
            HandlePosition::Left => r.origin.x,
            HandlePosition::Right => node.size.width - (r.origin.x + r.size.width),
            HandlePosition::Top => r.origin.y,
            HandlePosition::Bottom => node.size.height - (r.origin.y + r.size.height),
        };
        if inset > 0.5 {
            inset * self.viewport.zoom + 1.5
        } else {
            0.0
        }
    }
}

pub(super) fn reconnecting_edge(presentation: &InteractionPresentation) -> Option<EdgeId> {
    presentation
        .connection_preview
        .as_ref()
        .and_then(|preview| preview.reconnecting_edge)
}

pub(super) fn keeps_edge_detail(presentation: &InteractionPresentation, edge: EdgeId) -> bool {
    use crate::DropIntent;
    presentation.drop_preview.is_some_and(|preview| {
        matches!(preview.intent,
            DropIntent::SpliceEdge { edge: target, .. } | DropIntent::AttachToEdge { edge: target, .. }
            if target == edge)
    }) || presentation.bending_edge.is_some_and(|bend| bend.edge == edge)
        || presentation.dragging_edge_label.is_some_and(|label| label.edge == edge)
}

fn edge_lod(policy: EdgeLodPolicy, zoom: f32, full_detail: bool) -> (bool, bool, f32) {
    match policy {
        EdgeLodPolicy::SimplifyBelow {
            simplify_zoom,
            hide_markers_below,
            fade_non_selected_below,
            ..
        } if !full_detail => (
            zoom < simplify_zoom,
            zoom < hide_markers_below,
            if zoom < fade_non_selected_below {
                0.45
            } else {
                1.0
            },
        ),
        _ => (false, false, 1.0),
    }
}

impl crate::SubgraphReach {
    pub(crate) fn structural_emphasis(
        &self,
        mode: &crate::EmphasisMode,
        parent: crate::NodeId,
        child: crate::NodeId,
    ) -> NodeEmphasis {
        if !matches!(
            mode,
            crate::EmphasisMode::Custom { edges, .. }
                | crate::EmphasisMode::CustomWithPrimary { edges, .. }
                if !edges.is_empty()
        ) && self.nodes.contains(&parent)
            && self.nodes.contains(&child)
        {
            NodeEmphasis::Highlighted
        } else {
            NodeEmphasis::Dimmed
        }
    }
}

use crate::routing::EdgePathSegment as Segment;

impl EdgePaintPlan {
    /// Memoize one canonical fine polyline per painted edge, including underlines.
    fn ensure_paint(
        &mut self,
        view: &CanvasView,
        index: usize,
        fine: &mut Vec<Segment>,
    ) -> super::items::ArenaSpan {
        let n = self.resting_edges.len();
        let item = if index < n {
            &self.resting_edges[index]
        } else {
            &self.elevated_edges[index - n]
        };
        if item.paint.segments != Default::default() {
            return item.paint.segments;
        }
        let Some(commands) = self.paint_commands(item, view) else {
            return Default::default();
        };
        let Some(options) = crate::EdgeFlattenOptions::new(0.1).for_zoom(view.viewport.zoom) else {
            return Default::default();
        };
        if crate::flatten_commands_into(commands, options, fine).is_err() {
            return Default::default();
        }
        let span = super::items::ArenaSpan::append(&mut self.dynamic_paint_segments, fine);
        let item = if index < n {
            &mut self.resting_edges[index]
        } else {
            &mut self.elevated_edges[index - n]
        };
        item.paint.segments = span;
        span
    }
}

// Both sides of the crossing use the same segments as the paint pass.
#[derive(Clone, Copy)]
struct CrossingPath<'a> {
    segments: &'a [Segment],
}

impl<'a> CrossingPath<'a> {
    fn from_span(span: super::items::ArenaSpan, pool: &'a [Segment]) -> Self {
        Self {
            segments: span.get(pool).expect("current paint span"),
        }
    }

    fn iter(&self) -> impl Iterator<Item = &Segment> {
        self.segments.iter()
    }

    fn next(&self, i: usize, budget: &std::cell::Cell<usize>) -> Option<CanvasPoint> {
        let end = self.segments.get(i)?.to;
        for s in &self.segments[i + 1..] {
            if s.from != s.to {
                return (s.from == end).then_some(s.to);
            }
            // Repeated vertices must not evade the segment work limit.
            budget.set(budget.get().checked_sub(1)?);
        }
        None
    }
}

fn transverse_crossing(
    a: &Segment,
    b: &Segment,
    next_a: impl FnOnce() -> Option<CanvasPoint>,
    next_b: impl FnOnce() -> Option<CanvasPoint>,
) -> Option<(CanvasPoint, f64)> {
    let diff = |p: CanvasPoint, q: CanvasPoint| {
        (
            f64::from(p.x) - f64::from(q.x),
            f64::from(p.y) - f64::from(q.y),
        )
    };
    let cross = |(x, y): (f64, f64), (u, v): (f64, f64)| x * v - y * u;
    let r = diff(a.to, a.from);
    let s = diff(b.to, b.from);
    let determinant = cross(r, s);
    if determinant == 0.0 {
        return None;
    }
    // Direct orientation cross-products avoid division rounding near segment endpoints:
    // each segment strictly excludes its start (t == 0 / u == 0) and owns its end (t == 1 / u == 1).
    let o_a0 = cross(s, diff(a.from, b.from));
    let o_a1 = cross(s, diff(a.to, b.from));
    let o_b0 = cross(r, diff(b.from, a.from));
    let o_b1 = cross(r, diff(b.to, a.from));
    if o_a0 == 0.0 || o_b0 == 0.0 {
        return None;
    }
    let at_a_end = o_a1 == 0.0;
    let at_b_end = o_b1 == 0.0;
    if (!at_a_end && (o_a0 > 0.0) == (o_a1 > 0.0)) || (!at_b_end && (o_b0 > 0.0) == (o_b1 > 0.0)) {
        return None;
    }
    if at_a_end || at_b_end {
        let incoming = (-r.0, -r.1);
        let outgoing = if at_a_end { diff(next_a()?, a.to) } else { r };
        let before = (-s.0, -s.1);
        let after = if at_b_end { diff(next_b()?, b.to) } else { s };
        let turn = cross(incoming, outgoing);
        if turn == 0.0 && incoming.0 * outgoing.0 + incoming.1 * outgoing.1 >= 0.0 {
            return None;
        }
        let in_sector = |ray| {
            let left = cross(incoming, ray);
            let right = cross(ray, outgoing);
            if left == 0.0 || right == 0.0 {
                return None;
            }
            Some(if turn >= 0.0 {
                left > 0.0 && right > 0.0
            } else {
                left > 0.0 || right > 0.0
            })
        };
        if in_sector(before)? == in_sector(after)? {
            return None;
        }
    }
    if at_a_end {
        return Some((a.to, 1.0));
    }
    let t = (o_a0 / (o_a0 - o_a1)).clamp(0.0, 1.0);
    let point = if at_b_end {
        b.to
    } else {
        CanvasPoint::new(
            (f64::from(a.from.x) + t * r.0) as f32,
            (f64::from(a.from.y) + t * r.1) as f32,
        )
    };
    Some((point, t))
}

impl crate::EdgePaintItem {
    pub(crate) fn protect_interaction(&mut self, presentation: &InteractionPresentation) {
        if self.selected || self.hovered || presentation.is_edge_marked_for_cut(self.view_edge) {
            self.emphasis_dim = 0.0;
        }
    }
}

#[cfg(test)]
mod crossing_tests {
    use super::{Segment, transverse_crossing};
    use crate::CanvasPoint;

    #[test]
    fn transverse_crossing_handles_exact_vertex_and_rejects_endpoint_graze() {
        // Exact shared vertex crossing: polyline A=(0,0)->(1,1)->(2,2) vs B=(0,2)->(1,1)->(2,0).
        let a1 = Segment {
            from: CanvasPoint::new(0.0, 0.0),
            to: CanvasPoint::new(1.0, 1.0),
        };
        let b1 = Segment {
            from: CanvasPoint::new(0.0, 2.0),
            to: CanvasPoint::new(1.0, 1.0),
        };
        let hit = transverse_crossing(
            &a1,
            &b1,
            || Some(CanvasPoint::new(2.0, 2.0)),
            || Some(CanvasPoint::new(2.0, 0.0)),
        );
        assert_eq!(hit, Some((CanvasPoint::new(1.0, 1.0), 1.0)));

        // Non-power-of-two exact vertex on A crossing the interior of vertical segment B (x == 0.3 exact).
        let p = CanvasPoint::new(0.3, 0.7);
        let a_exact = Segment {
            from: CanvasPoint::new(-0.7, -0.3),
            to: p,
        };
        let b_mid = Segment {
            from: CanvasPoint::new(0.3, -1.0),
            to: CanvasPoint::new(0.3, 2.0),
        };
        let exact_hit = transverse_crossing(
            &a_exact,
            &b_mid,
            || Some(CanvasPoint::new(1.3, 1.7)),
            || None,
        );
        assert_eq!(exact_hit, Some((p, 1.0)));

        // Endpoint graze / V-bounce: A touches B at (1, 1) and bounces back to the same side.
        let bounce = transverse_crossing(
            &a1,
            &Segment {
                from: CanvasPoint::new(0.0, 1.0),
                to: CanvasPoint::new(2.0, 1.0),
            },
            || Some(CanvasPoint::new(2.0, 0.0)),
            || None,
        );
        assert_eq!(bounce, None);

        // Near-graze where B stops strictly before reaching A (no false positive from division rounding).
        let a_horiz = Segment {
            from: CanvasPoint::new(0.0, 0.0),
            to: CanvasPoint::new(1000.0, 0.0),
        };
        let b_short = Segment {
            from: CanvasPoint::new(500.0, 100.0),
            to: CanvasPoint::new(500.0, f32::from_bits(1)),
        };
        assert_eq!(
            transverse_crossing(&a_horiz, &b_short, || None, || None),
            None
        );
    }
}

#[cfg(test)]
mod audit_crossings {
    use super::*;
    use crate::{
        CanvasSize, Edge, EdgeAnchor, EdgeCrossingPolicy, EdgeLabelDragPreview, EdgeLabelPlacement,
        EdgeRoute, Graph, GraphStore, Node, NodeId,
    };
    fn card(x: f32, y: f32) -> Node {
        Node::new("node", CanvasPoint::new(x, y), ()).with_fixed_size(CanvasSize::new(16., 16.))
    }
    fn wire(a: NodeId, b: NodeId) -> Edge {
        Edge::with_anchors(
            a,
            EdgeAnchor::side(HandlePosition::Right),
            b,
            EdgeAnchor::side(HandlePosition::Left),
            (),
        )
        .with_route(EdgeRoute::Straight)
    }
    fn paint(graph: Graph, ids: &[EdgeId], limit: usize) -> EdgePaintPlan {
        let store = GraphStore::new(graph);
        let mut view = CanvasView::new();
        view.sync_graph(&store);
        view.resolve_dirty_edge_ids(&store, ids.iter().copied());
        let mut plan = EdgePaintPlan::default();
        view.paint_edges(
            &Default::default(),
            &store,
            &Default::default(),
            ids,
            None,
            EdgeLodPolicy::Full,
            EdgeCrossingPolicy::Gap {
                width_px: 6.,
                max_crossings: limit,
            },
            &mut plan,
        );
        assert_eq!(plan.resting_edges.len(), ids.len());
        plan
    }
    #[test]
    fn repeated_vertex_lookahead_charges_the_segment_budget() {
        let a = CanvasPoint::new(0., 0.);
        let b = CanvasPoint::new(10., 10.);
        let mut segments = [Segment { from: a, to: a }; 65];
        segments[64].to = b;
        let path = CrossingPath {
            segments: &segments,
        };
        let budget = std::cell::Cell::new(8);
        assert_eq!(path.next(0, &budget), None);
        assert_eq!(budget.get(), 0);
        assert_eq!(path.next(63, &budget), Some(b));
    }
    #[test]
    fn dense_oblique_misses_exhaust_only_pair_work() {
        let mut graph = Graph::new();
        let mut ids = Vec::new();
        for i in 0..1000 {
            let y = i as f32;
            let a = graph.add_node(card(-16., y));
            let b = graph.add_node(card(2048., 2048. + y));
            ids.push(graph.add_edge(wire(a, b)));
        }
        let plan = paint(graph, &ids, 1);
        let work = &plan.scratch.crossings.work;
        assert!(plan.crossing_gaps.is_empty());
        assert_eq!(work.pairs, 0);
        assert!(work.segments >= 12288);
    }
    #[test]
    fn parallel_twenty_thousand_leg_zigzags_stop_at_segment_limit() {
        let mut graph = Graph::new();
        let ids = [0., 1.].map(|y| {
            let a = graph.add_node(card(-16., y - 8.));
            let b = graph.add_node(card(20000., y - 8.));
            let points = (1..20000)
                .map(|x| CanvasPoint::new(x as f32, y + (x % 2) as f32 * 12.))
                .collect();
            graph.add_edge(
                wire(a, b)
                    .with_waypoints(points)
                    .with_route(EdgeRoute::polyline()),
            )
        });
        let plan = paint(graph, &ids, 1);
        assert!(plan.crossing_gaps.is_empty());
        assert_eq!(plan.scratch.crossings.work.segments, 0);
        assert_eq!(plan.dynamic_paint_segments.len(), 40000);
    }
    #[test]
    fn shared_upper_polyline_is_clipped_once_for_all_lower_candidates() {
        let mut graph: Graph = Graph::new();
        for i in 1..=128 {
            let y = 16. + 4. * i as f32;
            let a = graph.add_node(card(-16., y - 8.));
            let b = graph.add_node(card(400., y - 8.));
            graph.add_edge(wire(a, b).with_id(EdgeId::from_u64(i)));
        }
        let a = graph.add_node(card(-20026., -8.));
        let b = graph.add_node(card(380., 532.));
        let points = (1..=20000)
            .map(|i| CanvasPoint::new(-20010. + i as f32, 0.))
            .collect();
        graph.add_edge(
            wire(a, b)
                .with_id(EdgeId::from_u64(129))
                .with_waypoints(points)
                .with_route(EdgeRoute::polyline()),
        );
        let mut profile = crate::CanvasProfile::default();
        profile.scene.edge_crossings = EdgeCrossingPolicy::Gap {
            width_px: 4.,
            max_crossings: 128,
        };
        let mut engine = crate::CanvasEngine::new(profile);
        let mount = engine.begin_frame(&graph, ViewSize::new(420., 560.));
        let plan = engine.finish_frame(&graph, mount, []).edge_plan;
        assert_eq!(plan.crossing_gaps.len(), 128);
        let scanned = plan.scratch.crossings.work.scanned_segments;
        assert!(scanned >= 20000);
        assert_eq!(scanned, plan.dynamic_paint_segments.len());
    }

    #[test]
    fn offscreen_prefixes_leave_segment_work_for_the_visible_crossing() {
        let mut graph: Graph = Graph::new();
        for (y, end_y) in [(50., 250.), (250., 50.)] {
            let a = graph.add_node(card(-1326., y - 8.));
            let b = graph.add_node(card(310., end_y - 8.));
            let points = (1..=130)
                .map(|i| CanvasPoint::new(-1310. + i as f32 * 10., y))
                .collect();
            graph.add_edge(
                wire(a, b)
                    .with_waypoints(points)
                    .with_route(EdgeRoute::polyline()),
            );
        }
        let mut profile = crate::CanvasProfile::default();
        profile.scene.edge_crossings = EdgeCrossingPolicy::Gap {
            width_px: 6.,
            max_crossings: 1,
        };
        let mut engine = crate::CanvasEngine::new(profile);
        let mount = engine.begin_frame(&graph, ViewSize::new(400., 300.));
        let plan = engine.finish_frame(&graph, mount, []).edge_plan;
        let gaps = plan.crossing_gaps(&plan.resting_edges[0]);
        assert_eq!(gaps.len(), 1);
        let tail = 320_f32.hypot(200.);
        let expected = (1300. + tail * 0.5) / (1300. + tail);
        assert!((gaps[0].arc_fraction - expected).abs() < 1e-6);
    }
    #[test]
    fn z_order_and_absolute_crossing_progress_survive_large_worlds() {
        let mut graph = Graph::new();
        let a = graph.add_node(card(-50_000_016., -8.));
        let b = graph.add_node(card(50_000_000., -8.));
        let lower = graph.add_edge(wire(a, b).with_id(EdgeId::from_u64(10)).with_z_index(-1));
        let [first, second] = [0, 1].map(|i| {
            let x = i as f32 * 24.;
            let c = graph.add_node(card(x - 16., -108.));
            let d = graph.add_node(card(x, 92.));
            graph.add_edge(wire(c, d).with_id(EdgeId::from_u64(i + 1)).with_z_index(1))
        });
        let plan = paint(graph, &[first, second, lower], 4);
        assert_eq!(plan.resting_edges[0].authored_edge(), Some(lower));
        let gaps = plan.crossing_gaps(&plan.resting_edges[0]);
        assert_eq!(gaps.len(), 2);
        let cuts = crate::resolve_crossing_arc_gaps(1e8, gaps);
        assert_eq!(cuts.len(), 2);
        assert!((cuts[1].start - cuts[0].start - 24.).abs() < 0.001);
    }
    #[test]
    fn offscreen_label_drag_uses_a_preview_under_zero_route_budget() {
        let mut graph: Graph = Graph::new();
        let a = graph.add_node(card(5000., 0.));
        let b = graph.add_node(card(5400., 0.));
        let id = graph.add_edge(wire(a, b).with_label("label"));
        let store = GraphStore::new(graph);
        let mut view = CanvasView::new();
        view.sync_graph(&store);
        let mut profile = crate::CanvasProfile::default();
        profile.frame_budget.max_dirty_routes_per_frame = Some(0);
        let mut mount = crate::MountPlan::default();
        mount.route_budget.remaining = profile.frame_budget.max_dirty_routes_per_frame;
        let center = CanvasPoint::new(150., 150.);
        mount.presentation.dragging_edge_label = Some(EdgeLabelDragPreview::new(
            id,
            0,
            EdgeLabelPlacement::Auto,
            center,
        ));
        let options =
            crate::RenderLayoutOptions::default().with_viewport_size(ViewSize::new(500., 500.));
        view.mount_plan(&store, &store.policy(), options, 1, &mut mount);
        assert!(mount.visible_edges.is_empty());
        let mut frame = crate::FramePlan::default();
        view.complete_frame(
            &store,
            &store.policy(),
            &profile,
            &mut mount,
            &mut frame,
            true,
            None,
            &Default::default(),
        );
        assert_eq!(frame.stats.dirty_edges_resolved, 0);
        assert!(view.route_is_dirty(id));
        assert!(matches!(
            view.preview_snapshot().1.edges.get(&id),
            Some(Some(_))
        ));
        assert_eq!(frame.edge_labels()[0].canvas_pos, center);
    }
    #[test]
    fn dragged_edge_respects_the_mount_paint_margin() {
        let mut graph: Graph = Graph::new();
        let a = graph.add_node(card(50., 42.));
        let b = graph.add_node(card(350., 42.));
        let id = graph.add_edge(wire(a, b));
        let store = GraphStore::new(graph);
        let mut view = CanvasView::new();
        view.sync_graph(&store);
        let mut mount = crate::MountPlan::default();
        mount.presentation.dragging_nodes.extend([a, b]);
        mount.presentation.drag_delta = CanvasPoint::new(0., -500.);
        let options =
            crate::RenderLayoutOptions::default().with_viewport_size(ViewSize::new(500., 500.));
        view.mount_plan(&store, &store.policy(), options, 1, &mut mount);
        assert!(mount.visible_edges.is_empty());
        mount.set_edge_paint_margin_px(600.);
        view.mount_plan(&store, &store.policy(), options, 2, &mut mount);
        assert_eq!(mount.visible_edges, [id]);
    }
    #[test]
    fn offscreen_motion_preserves_spare_and_dragged_label_candidate() {
        let mut graph: Graph = Graph::new();
        let a = graph.add_node(card(5000., 0.));
        let b = graph.add_node(card(5400., 0.));
        let id = graph.add_edge(wire(a, b).with_label("label"));
        let store = GraphStore::new(graph);
        let mut view = CanvasView::new();
        view.sync_graph(&store);
        let mut budget = crate::view::FrameRouteBudget::default();
        budget
            .spare
            .push(view.resolve_edge_route(&store, id).unwrap().clone());
        let mut presentation = InteractionPresentation::default();
        presentation
            .node_visual_overrides
            .insert(a, CanvasPoint::new(5100., 0.));
        let viewport = ViewRect::new(ViewPoint::default(), ViewSize::new(500., 500.));
        let (_, _, live) = view.scene_edges_reusing(
            &store,
            viewport,
            &presentation,
            false,
            Default::default(),
            &mut Default::default(),
            &mut budget,
        );
        assert!(live.edges.culled.contains(&id));
        assert_eq!(budget.spare.len(), 1);
        presentation.node_visual_overrides.clear();
        presentation.dragging_edge_label = Some(EdgeLabelDragPreview::new(
            id,
            0,
            EdgeLabelPlacement::Auto,
            CanvasPoint::new(150., 150.),
        ));
        let (visible, extra, _) = view.scene_edges(&store, viewport, &presentation, false, 0.);
        assert!(visible.is_empty());
        assert_eq!(extra, [id]);
        let options = crate::RenderLayoutOptions::default().with_viewport_size(viewport.size);
        let layout =
            view.build_render_layout_plan(&store, &presentation, &Default::default(), options);
        assert_eq!(layout.edge_labels.len(), 1);
        assert_eq!(
            layout.edge_labels[0].canvas_pos,
            CanvasPoint::new(150., 150.)
        );
    }
}
