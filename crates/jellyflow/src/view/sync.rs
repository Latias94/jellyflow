use rustc_hash::FxHashSet;

use crate::ids::{EdgeId, GraphId, NodeId};
use crate::model::normalized_origin;
use crate::routing::DEFAULT_EDGE_INTERACTION_WIDTH;
use crate::store::{GraphDelta, GraphSource, NodeFacts};

use super::geometry::{MEASURE_GEOMETRY_EPSILON, node_rect_from_facts, sizes_close};
use super::routes::edge_query_width;
use super::{CanvasView, EmphasisMode, InternalNode};

impl CanvasView {
    /// Synchronizes view caches, hierarchy projections, draw order, and selection with `source`.
    ///
    /// - `O(1)` no-op when `source.revisions()` returns `Some(revs)` whose `(topology, geometry)`
    ///   key and `source.source_id()` match the last sync — content-only text edits cost zero!
    /// - Document swaps with matching revision numbers (e.g. both at `0`) always trigger a full
    ///   resync because `source_id()` differs.
    /// - Cold sync runs in `O(V + E)` even on unindexed custom `GraphSource` implementations.
    pub fn sync_graph<S: GraphSource + ?Sized>(&mut self, source: &S) {
        let source_id = source.source_id();
        let spatial_key = source.revisions().map(|r| r.spatial_key());
        if spatial_key.is_some() && self.last_sync == Some((source_id, spatial_key)) {
            return;
        }
        self.sync_full(source, source_id, spatial_key);
    }

    pub(crate) fn resync_graph<S: GraphSource + ?Sized>(&mut self, source: &S) {
        self.sync_full(
            source,
            source.source_id(),
            source.revisions().map(|rev| rev.spatial_key()),
        );
    }

    fn sync_full<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        source_id: GraphId,
        spatial_key: Option<(u64, u64)>,
    ) {
        let switching_document = self
            .last_sync
            .is_some_and(|(prev_id, _)| prev_id != source_id);
        if switching_document {
            self.reset_document_caches();
        }
        let mut live_nodes = FxHashSet::default();
        let mut moved_or_changed_nodes = FxHashSet::default();
        let mut hierarchy_dirty = switching_document || self.last_sync.is_none();
        self.last_sync = Some((source_id, spatial_key));
        let mut bounds_dirty = switching_document;
        let mut scene_dirty = hierarchy_dirty;

        source.for_each_node(&mut |node| {
            live_nodes.insert(node.id);
            if let Some(existing) = self.nodes.get(&node.id) {
                hierarchy_dirty |= existing.hierarchy_differs(&node);
                scene_dirty |=
                    existing.z_index != node.z_index || existing.is_container != node.is_container;
                if self.update_synced_node(&node) {
                    bounds_dirty = true;
                    moved_or_changed_nodes.insert(node.id);
                }
            } else {
                hierarchy_dirty = true;
                bounds_dirty = true;
                moved_or_changed_nodes.insert(node.id);
                let expected_size = node.sizing.resolve(None, self.default_node_size);
                let rect = node_rect_from_facts(&node, expected_size);
                self.nodes.insert(
                    node.id,
                    InternalNode {
                        pos: node.pos,
                        rect,
                        canonical_size: None,
                        sizing: node.sizing,
                        origin: normalized_origin(node.origin),
                        z_index: node.z_index,
                        draw_rank: u64::MAX,
                        branch_parent: node.branch_parent,
                        sibling_order: node.sibling_order,
                        branch_side: node.branch_side,
                        doc_collapsed: node.collapsed,
                        container: node.container,
                        is_container: node.is_container,
                        doc_hidden: node.hidden,
                        in_focus_scope: true,
                        effectively_visible: !node.hidden,
                        collapsed_descendant_count: 0,
                        visible_ancestor_proxy: None,
                    },
                );
            }
        });

        // Prune removed nodes.
        let dead_nodes: Vec<NodeId> = self
            .nodes
            .keys()
            .copied()
            .filter(|id| !live_nodes.contains(id))
            .collect();
        if !dead_nodes.is_empty() {
            hierarchy_dirty = true;
            bounds_dirty = true;
            for id in dead_nodes {
                self.nodes.remove(&id);
                self.fold_overrides.remove(&id);
                if self.focus_root == Some(id) {
                    self.focus_root = None;
                }
                self.node_index.remove(id);
                self.invalidate_node_ports(id);
            }
        }

        self.sync_draw_order();

        // Rebuild branch/container hierarchy & visibility if anything structural changed.
        if hierarchy_dirty {
            self.rebuild_hierarchy_and_visibility(&mut moved_or_changed_nodes);
            bounds_dirty = true;
        }
        if bounds_dirty {
            self.cached_content_bounds = None;
        }

        let nodes = &self.nodes;
        self.selection
            .nodes
            .retain(|id| nodes.get(id).is_some_and(|n| n.effectively_visible));

        // Prune stale measured ports.
        let mut invalidated_ports = FxHashSet::default();
        self.port_geometry.retain(|&id, cached| {
            if source.port(id).is_some_and(|port| {
                live_nodes.contains(&port.node)
                    && cached.geometry.node == port.node
                    && cached.graph_side_at_measurement == (port.side, port.resolved_side())
            }) {
                return true;
            }
            invalidated_ports.insert(id);
            false
        });
        self.node_ports.retain(|_, ports| {
            ports.retain(|pid| self.port_geometry.contains_key(pid));
            !ports.is_empty()
        });
        scene_dirty |= !invalidated_ports.is_empty();

        // Single-pass O(E) edge diff & dirty marking (never O(V * E)!).
        let mut live_edges = FxHashSet::default();
        let mut max_width = DEFAULT_EDGE_INTERACTION_WIDTH;
        let mut pair_members_changed = FxHashSet::default();

        source.for_each_edge(&mut |edge| {
            live_edges.insert(edge.id);
            max_width = max_width.max(edge_query_width(edge.interaction_width));
            let fp = self.edge_fingerprint(source, &edge);
            let (eff_src, eff_dst, hidden) = (fp.effective_source, fp.effective_target, fp.hidden);

            self.update_edge_projection(&edge, eff_src.zip(eff_dst), &mut pair_members_changed);
            let fp_changed = self.edge_fingerprints.get(&edge.id) != Some(&fp);
            if fp_changed {
                scene_dirty = true;
                self.edge_fingerprints.insert(edge.id, fp);
            }

            let endpoint_moved = moved_or_changed_nodes.contains(&edge.source)
                || moved_or_changed_nodes.contains(&edge.target)
                || eff_src.is_some_and(|s| moved_or_changed_nodes.contains(&s))
                || eff_dst.is_some_and(|t| moved_or_changed_nodes.contains(&t));
            let port_invalidated = edge
                .source_anchor
                .port_id()
                .is_some_and(|p| invalidated_ports.contains(&p))
                || edge
                    .target_anchor
                    .port_id()
                    .is_some_and(|p| invalidated_ports.contains(&p));

            if fp_changed
                || endpoint_moved
                || port_invalidated
                || (!hidden && !self.routes.contains_key(&edge.id))
            {
                self.dirty_edges.insert(edge.id);
            }
        });
        self.max_edge_interaction_width = max_width;

        // Prune removed edges.
        let dead_edges: Vec<EdgeId> = self
            .edge_fingerprints
            .keys()
            .copied()
            .filter(|id| !live_edges.contains(id))
            .collect();
        for id in dead_edges {
            self.remove_synced_edge(id, &mut pair_members_changed);
        }

        // Parallel siblings need fresh offsets whenever group cardinality changes.
        self.invalidate_parallel_routes(pair_members_changed);

        self.prune_edge_selection();
        if scene_dirty || bounds_dirty || hierarchy_dirty {
            self.touch_scene();
        }
    }

    fn update_synced_node(&mut self, node: &NodeFacts<'_>) -> bool {
        let Some(existing) = self.nodes.get_mut(&node.id) else {
            return false;
        };
        // When fixed axes become automatic, wait for new measurements on those axes.
        let width_unfixed =
            existing.sizing.explicit_width().is_some() && node.sizing.explicit_width().is_none();
        let height_unfixed =
            existing.sizing.explicit_height().is_some() && node.sizing.explicit_height().is_none();
        if width_unfixed && height_unfixed {
            existing.canonical_size = None;
        } else if let Some(size) = existing.canonical_size.as_mut() {
            if width_unfixed {
                size.width = self.default_node_size.width;
            }
            if height_unfixed {
                size.height = self.default_node_size.height;
            }
        }

        let expected_size = node
            .sizing
            .resolve(existing.canonical_size, self.default_node_size);
        let rect = node_rect_from_facts(node, expected_size);
        let prev_rect = existing.rect;
        existing.rect = rect;
        existing.pos = node.pos;
        existing.sizing = node.sizing;
        existing.origin = normalized_origin(node.origin);
        existing.z_index = node.z_index;
        existing.branch_parent = node.branch_parent;
        existing.sibling_order = node.sibling_order;
        existing.branch_side = node.branch_side;
        existing.doc_collapsed = node.collapsed;
        existing.container = node.container;
        existing.is_container = node.is_container;
        existing.doc_hidden = node.hidden;

        if prev_rect == rect {
            return false;
        }
        if existing.effectively_visible {
            self.node_index.upsert(node.id, rect);
        }
        if !sizes_close(prev_rect.size, rect.size, MEASURE_GEOMETRY_EPSILON) {
            self.invalidate_node_ports(node.id);
        } else {
            self.reproject_node_ports(node.id, rect);
        }
        true
    }

    /// Fast `O(dirty)` view sync for controlled or incremental callers that know exactly which
    /// nodes and edges changed. Include edges whose port attachments changed. Falls back to a full
    /// sync on document switches, structural node changes, or untracked measured-port changes.
    /// An empty delta on an already synced, versionless document means there are no changes.
    pub fn sync_delta<S: GraphSource + ?Sized>(&mut self, source: &S, delta: &GraphDelta) {
        let source_id = source.source_id();
        let spatial_key = source.revisions().map(|r| r.spatial_key());
        if delta.is_empty() {
            if self.last_sync != Some((source_id, spatial_key)) {
                self.sync_full(source, source_id, spatial_key);
            }
            return;
        }
        let previous_topology = self.last_sync.and_then(|(_, key)| key.map(|key| key.0));
        let ports_may_have_changed = !self.port_geometry.is_empty()
            && (spatial_key.is_none() || spatial_key.map(|key| key.0) != previous_topology);
        if delta.hierarchy_changed
            || !delta.added_nodes.is_empty()
            || !delta.removed_nodes.is_empty()
            || ports_may_have_changed
            || self
                .last_sync
                .is_none_or(|(prev_id, _)| prev_id != source_id)
        {
            self.sync_full(source, source_id, spatial_key);
            return;
        }
        // Check the entire node delta before mutating caches. A new or changed hierarchy member
        // needs the full projection, including draw ranks and edges affected by folding or hoist.
        let mut dirty_nodes = Vec::with_capacity(delta.dirty_nodes.len());
        for &id in &delta.dirty_nodes {
            let Some(node) = source.node(id).filter(|node| {
                self.nodes
                    .get(&id)
                    .is_some_and(|existing| !existing.hierarchy_differs(node))
            }) else {
                self.sync_full(source, source_id, spatial_key);
                return;
            };
            dirty_nodes.push(node);
        }
        self.last_sync = Some((source_id, spatial_key));
        self.touch_scene();

        for node in dirty_nodes {
            if self.update_synced_node(&node) {
                self.cached_content_bounds = None;
                self.dirty_edges.extend(
                    self.node_route_edges
                        .get(&node.id)
                        .into_iter()
                        .flatten()
                        .copied(),
                );
            }
        }

        let mut pair_changed = FxHashSet::default();
        let previous_max_width = self.max_edge_interaction_width;
        let mut width_may_shrink = false;
        for &id in delta
            .dirty_edges
            .iter()
            .chain(&delta.added_edges)
            .chain(&delta.removed_edges)
        {
            let prev_width = self
                .edge_fingerprints
                .get(&id)
                .and_then(|fp| fp.interaction_width);
            let edge = source.edge(id);
            let width = edge_query_width(edge.as_ref().and_then(|edge| edge.interaction_width));
            width_may_shrink |=
                prev_width == Some(previous_max_width) && width < previous_max_width;
            self.max_edge_interaction_width = self.max_edge_interaction_width.max(width);
            if let Some(edge) = edge {
                let fp = self.edge_fingerprint(source, &edge);
                if fp.hidden {
                    self.selection.edges.remove(&id);
                }
                self.update_edge_projection(
                    &edge,
                    fp.effective_source.zip(fp.effective_target),
                    &mut pair_changed,
                );
                self.edge_fingerprints.insert(id, fp);
                self.dirty_edges.insert(id);
            } else {
                self.remove_synced_edge(id, &mut pair_changed);
            }
        }
        if width_may_shrink && self.max_edge_interaction_width == previous_max_width {
            self.max_edge_interaction_width = self
                .edge_fingerprints
                .values()
                .map(|fp| edge_query_width(fp.interaction_width))
                .fold(DEFAULT_EDGE_INTERACTION_WIDTH, f32::max);
        }
        self.invalidate_parallel_routes(pair_changed);
    }

    fn reset_document_caches(&mut self) {
        self.nodes.clear();
        self.effectively_visible_nodes = 0;
        self.branch_children.clear();
        self.outline_cycle_roots.clear();
        self.container_children.clear();
        self.fold_overrides.clear();
        self.focus_root = None;
        self.bookmarks.clear();
        self.draw_order.clear();
        self.selection.clear();
        if matches!(self.emphasis_mode, EmphasisMode::Custom { .. }) {
            self.emphasis_mode = EmphasisMode::None;
        }
        self.node_ports.clear();
        self.port_geometry.clear();
        self.routes.clear();
        self.edge_fingerprints.clear();
        self.edge_pairs.clear();
        self.edge_pair_of.clear();
        self.node_route_edges.clear();
        self.node_index.clear();
        self.edge_index.clear();
        self.dirty_edges.clear();
        self.cached_content_bounds = None;
        self.max_edge_interaction_width = DEFAULT_EDGE_INTERACTION_WIDTH;
    }
}

impl InternalNode {
    fn hierarchy_differs(&self, node: &NodeFacts<'_>) -> bool {
        self.draw_rank == u64::MAX
            || self.branch_parent != node.branch_parent
            || self.sibling_order != node.sibling_order
            || self.branch_side != node.branch_side
            || self.doc_collapsed != node.collapsed
            || self.container != node.container
            || self.doc_hidden != node.hidden
    }
}
