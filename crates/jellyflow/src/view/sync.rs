use super::hierarchy::VisibilityBlock;
use rustc_hash::{FxHashMap, FxHashSet};

use crate::ids::{EdgeId, NodeId};
use crate::model::normalized_origin;
use crate::routing::DEFAULT_EDGE_INTERACTION_WIDTH;
use crate::store::{GraphDelta, GraphSource, NodeFacts};

use super::geometry::{MEASURE_GEOMETRY_EPSILON, sizes_close};
use super::routes::edge_query_width;
use super::{CanvasView, EmphasisMode, InternalNode};

impl CanvasView {
    /// Synchronizes view caches, hierarchy projections, draw order, and selection with `source`.
    ///
    /// - `O(1)` no-op when `source.revisions()` returns `Some(revs)` whose `(topology, geometry)`
    ///   key and `source.document_key()` match the last sync — content-only text edits cost zero!
    /// - Document swaps with matching revision numbers (e.g. both at `0`) always trigger a full
    ///   resync when the document ID or runtime instance changes.
    /// - Cold sync runs in `O(V + E)` even on unindexed custom `GraphSource` implementations.
    pub fn sync_graph<S: GraphSource + ?Sized>(&mut self, source: &S) {
        let document = source.document_key();
        let spatial_key = source.revisions().map(|r| r.spatial_key());
        if spatial_key.is_some() && self.last_sync == Some((document, spatial_key)) {
            self.last_sync_kind = super::SyncKind::Noop;
            if self.has_any_derived_routes() {
                self.index_dirty_edges();
            }
            return;
        }
        self.sync_full(source, document, spatial_key);
    }

    // Seed only view-local inputs. The normal full sync builds indexes and
    // applies the same fixed-to-auto measurement invalidation as the live view.
    pub(crate) fn seed_projection<S: GraphSource + ?Sized>(&mut self, source: &S, previous: &Self) {
        self.fold_overrides.clone_from(&previous.fold_overrides);
        self.container_fold_overrides
            .clone_from(&previous.container_fold_overrides);
        self.collapsed_container_sizes
            .clone_from(&previous.collapsed_container_sizes);
        self.view_hidden_nodes
            .clone_from(&previous.view_hidden_nodes);
        self.focus_root = previous.focus_root;
        self.default_node_size = previous.default_node_size;
        for (&id, old) in &previous.nodes {
            if old.canonical_size.is_some()
                && let Some(node) = source.node(id)
            {
                self.insert_synced_node(&node);
                let seed = self.nodes.get_mut(&id).unwrap();
                seed.measured_axes = old.measured_axes;
                seed.canonical_size = old.canonical_size;
                seed.sizing = old.sizing;
            }
        }
    }

    /// Copy view-local layout overrides, projected container frames, and container hulls
    /// into a freshly synced projection view without duplicating route caches.
    pub(crate) fn copy_projection_overrides<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        previous: &Self,
    ) {
        self.has_valid_custom_drop_regions = previous.has_valid_custom_drop_regions;
        self.custom_drop_regions.extend(
            previous
                .custom_drop_regions
                .iter()
                .copied()
                .filter(|r| r.rect.is_positive_finite()),
        );
        self.replace_fold_compaction(previous.fold_compaction.clone());
        self.replace_all_resting(previous.view_layout_overrides.clone());
        self.manual_container_rect_overrides = previous
            .manual_container_rect_overrides
            .iter()
            .filter(|(id, rect)| {
                self.nodes.get(id).is_some_and(|n| n.is_container) && rect.is_positive_finite()
            })
            .map(|(&id, &rect)| (id, rect))
            .collect();
        self.projected_scopes = previous
            .projected_scopes
            .iter()
            .filter_map(|(&root, scope)| {
                if !self.nodes.contains_key(&root) {
                    return None;
                }
                let container_rects: FxHashMap<_, _> = scope
                    .container_rects
                    .iter()
                    .filter(|(id, rect)| {
                        self.nodes.get(id).is_some_and(|n| n.is_container)
                            && rect.is_positive_finite()
                    })
                    .map(|(&id, &rect)| (id, rect))
                    .collect();
                let has_routes = scope
                    .derived_routes
                    .keys()
                    .any(|&edge| source.edge(edge).is_some());
                (!container_rects.is_empty() || has_routes).then_some((
                    root,
                    super::overrides::ProjectedScope {
                        container_rects,
                        derived_routes: FxHashMap::default(),
                    },
                ))
            })
            .collect();
        self.recompute_effective_container_rects();
        for (&id, &options) in &previous.hulls.options {
            self.set_container_hull(id, Some(options));
        }
        self.recompute_projected_hulls_from_scopes();
    }

    /// True only for a known, synchronized document and spatial revision pair.
    #[must_use]
    pub fn is_spatially_synced_with<S: GraphSource + ?Sized>(&self, source: &S) -> bool {
        self.synced_indexes
            && source.revisions().is_some_and(|rev| {
                self.last_sync == Some((source.document_key(), Some(rev.spatial_key())))
            })
    }

    pub(super) fn sync_if_cold_or_stale<S: GraphSource + ?Sized>(&mut self, source: &S) {
        if !self.synced_indexes
            || source.revisions().is_some()
            || self
                .last_sync
                .is_none_or(|(doc, _)| doc != source.document_key())
        {
            self.sync_graph(source);
        }
    }

    pub(crate) fn resync_graph<S: GraphSource + ?Sized>(&mut self, source: &S) {
        self.sync_full(
            source,
            source.document_key(),
            source.revisions().map(|rev| rev.spatial_key()),
        );
    }

    /// Check both directions of the full spatial diff, including removals. Content
    /// changes that leave the route fingerprint unchanged do not affect reveal.
    pub(crate) fn spatial_state_matches<S: GraphSource + ?Sized>(&self, source: &S) -> bool {
        if self
            .last_sync
            .is_none_or(|(key, _)| key != source.document_key())
            || self.projection_dirty
        {
            return false;
        }
        let mut current = true;
        let mut nodes = 0;
        source.for_each_node(&mut |node| {
            nodes += 1;
            current &= self.nodes.get(&node.id).is_some_and(|old| {
                !old.hierarchy_differs(&node)
                    && old.z_index == node.z_index
                    && old.is_container == node.is_container
                    && old.doc_pos == node.pos
                    && old.sizing == node.sizing
                    && old.origin == normalized_origin(node.origin)
                    && old.pos == self.resting_override(node.id).unwrap_or(node.pos)
                    && old.expanded_rect
                        == self
                            .container_rect_overrides
                            .get(&node.id)
                            .copied()
                            .unwrap_or_else(|| {
                                super::geometry::rect_at(
                                    old.pos,
                                    old.origin,
                                    node.sizing.resolve(
                                        old.resolved_measurement(self.default_node_size),
                                        self.default_node_size,
                                    ),
                                )
                            })
            });
        });
        if !current
            || nodes != self.nodes.len()
            || !self.port_geometry.iter().all(|(&id, cached)| {
                source.port(id).is_some_and(|port| {
                    cached.geometry.node == port.node
                        && cached.graph_side_at_measurement == (port.side, port.resolved_side())
                })
            })
        {
            return false;
        }
        let mut edges = 0;
        source.for_each_edge(&mut |edge| {
            edges += 1;
            current &=
                self.edge_fingerprints.get(&edge.id) == Some(&self.edge_fingerprint(source, &edge));
        });
        current && edges == self.edge_fingerprints.len()
    }

    /// Evaluate the branch walk for just one path. A hidden ancestor does not
    /// propagate its fold. Container blocks propagate independently of branches.
    #[must_use]
    pub fn is_node_visible_under_overrides<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        id: NodeId,
        unfolded_branches: &[NodeId],
        unfolded_containers: &[NodeId],
        clear_focus: bool,
    ) -> bool {
        if self
            .last_sync
            .is_none_or(|(key, _)| key != source.document_key())
        {
            return false;
        }
        let focus = self.focus_root.filter(|_| !clear_focus);
        let eligible = |id| {
            self.nodes.get(&id).is_some_and(|n| {
                !n.doc_hidden && !self.is_view_hidden(id) && (clear_focus || n.in_focus_scope)
            })
        };
        let unblocked = |id| {
            let mut owner = self.nodes.get(&id).and_then(|n| n.container);
            for _ in 0..self.nodes.len() {
                let Some(container) = owner else { return true };
                let Some(n) = self.nodes.get(&container) else {
                    return true;
                };
                if (clear_focus || n.in_focus_scope)
                    && !unfolded_containers.contains(&container)
                    && self.is_container_collapsed(container)
                {
                    return false;
                }
                owner = n.container;
            }
            owner.is_none()
        };
        if !eligible(id) || !unblocked(id) {
            return false;
        }
        let mut cursor = id;
        for _ in 0..self.nodes.len() {
            let Some(node) = self.nodes.get(&cursor) else {
                return focus.is_none();
            };
            if cursor != id
                && eligible(cursor)
                && !unfolded_branches.contains(&cursor)
                && self.is_collapsed(cursor)
            {
                return false;
            }
            if focus == Some(cursor) {
                return true;
            }
            if let Some(summary) = &node.branch_summary
                && Self::summary_range_hidden(summary, |target| {
                    eligible(target) && unblocked(target)
                })
            {
                return false;
            }
            let Some(parent) = node.hierarchy_parent() else {
                return focus.is_none();
            };
            cursor = parent;
        }
        false
    }

    fn sync_full<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        document: crate::DocumentKey,
        spatial_key: Option<(u64, u64)>,
    ) {
        let selection_size = self.selection_size();
        self.last_sync_kind = super::SyncKind::Full;
        self.projection_dirty = false;
        let switching_document = self.last_sync.is_some_and(|(prev, _)| prev != document);
        if switching_document {
            self.reset_document_caches();
        }
        let cold = self.nodes.is_empty() && self.last_sync.is_some();
        let mut live_nodes = std::mem::take(&mut self.sync_nodes);
        live_nodes.clear();
        let mut moved_or_changed_nodes = std::mem::take(&mut self.sync_moved);
        moved_or_changed_nodes.clear();
        let mut hierarchy_dirty = switching_document || self.last_sync.is_none();
        self.last_sync = Some((document, spatial_key));
        self.synced_indexes = true;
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
                self.insert_synced_node(&node);
            }
        });

        let previous_focus = self.focus_root;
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
            let mut lost_focus = false;
            for &id in &dead_nodes {
                self.hulls.mark(self.nodes[&id].container);
                self.hulls.remove(id);
                self.nodes.remove(&id);
                self.fold_overrides.remove(&id);
                self.container_fold_overrides.remove(&id);
                self.collapsed_container_sizes.remove(&id);
                self.view_hidden_nodes.remove(&id);
                if self.focus_root == Some(id) {
                    self.focus_root = None;
                    lost_focus = true;
                }
                self.node_index.remove(id);
                self.invalidate_node_ports(id);
            }
            self.forget_overrides(
                &dead_nodes,
                lost_focus && !self.is_projected_view(),
                &mut moved_or_changed_nodes,
            );
        }

        // A cold profile reset can retain IDs without any cached node to remove.
        if cold {
            let missing: Vec<_> = self
                .view_layout_overrides
                .keys()
                .chain(self.fold_compaction.keys())
                .chain(self.compacted_positions.keys())
                .chain(self.resting_roots.keys())
                .chain(self.inactive_layouts.keys())
                .chain(self.inactive_layouts.values().flat_map(|map| map.keys()))
                .chain(self.manual_container_rect_overrides.keys())
                .chain(self.container_rect_overrides.keys())
                .chain(self.projected_scopes.keys())
                .chain(
                    self.projected_scopes
                        .values()
                        .flat_map(|s| s.container_rects.keys()),
                )
                .filter(|id| !live_nodes.contains(id))
                .copied()
                .collect();
            self.forget_overrides(&missing, false, &mut moved_or_changed_nodes);
            let stale_hulls: Vec<_> = self
                .hulls
                .options
                .keys()
                .chain(self.hulls.projected_options.keys())
                .filter(|id| !self.nodes.get(id).is_some_and(|n| n.is_container))
                .copied()
                .collect();
            for id in stale_hulls {
                self.hulls.remove(id);
            }
            for (id, _, _) in self.recompute_effective_container_rects() {
                moved_or_changed_nodes.insert(id);
            }
            self.refresh_projected_hull_visibility();
        }
        self.fold_overrides.retain(|id, _| live_nodes.contains(id));
        self.container_fold_overrides
            .retain(|id, _| live_nodes.contains(id));
        self.collapsed_container_sizes
            .retain(|id, _| live_nodes.contains(id));
        self.view_hidden_nodes.retain(|id| live_nodes.contains(id));
        self.focus_root = self.focus_root.filter(|id| live_nodes.contains(id));
        self.node_lod_overrides
            .retain(|id, _| self.nodes.contains_key(id));
        self.sync_draw_order(false);

        // Rebuild branch/container hierarchy & visibility if anything structural changed.
        if hierarchy_dirty {
            self.rebuild_hierarchy_and_visibility(&mut moved_or_changed_nodes);
            bounds_dirty = true;
            if (cold || previous_focus != self.focus_root) && !self.projected_scopes.is_empty() {
                self.recompute_projected_hulls_from_scopes();
            }
        }
        if bounds_dirty {
            self.cached_content_bounds = None;
            self.summary_bounds_cache.invalidate();
        }

        self.prune_node_selection();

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
            self.port_index.remove(id);
            invalidated_ports.insert(id);
            false
        });
        self.node_ports.retain(|_, ports| {
            ports.retain(|pid| self.port_geometry.contains_key(pid));
            !ports.is_empty()
        });
        scene_dirty |= !invalidated_ports.is_empty();

        // Single-pass O(E) edge diff & dirty marking (never O(V * E)!).
        let mut live_edges = std::mem::take(&mut self.sync_edges);
        live_edges.clear();
        let mut max_width = DEFAULT_EDGE_INTERACTION_WIDTH;
        let mut pair_members_changed = FxHashSet::default();

        source.for_each_edge(&mut |edge| {
            live_edges.insert(edge.id);
            max_width = max_width.max(edge_query_width(edge.interaction_width));
            let fp = self.edge_fingerprint(source, &edge);
            let (eff_src, eff_dst) = (fp.effective_source, fp.effective_target);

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

            if fp_changed || endpoint_moved || port_invalidated {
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
        scene_dirty |= !dead_edges.is_empty();
        for id in dead_edges {
            self.remove_synced_edge(id, &mut pair_members_changed);
        }
        if cold && self.has_any_derived_routes() {
            let stale_edges: Vec<_> = self
                .derived_routes
                .keys()
                .chain(self.external_derived_routes.keys())
                .chain(
                    self.projected_scopes
                        .values()
                        .flat_map(|s| s.derived_routes.keys()),
                )
                .filter(|id| !live_edges.contains(id))
                .copied()
                .collect();
            for id in stale_edges {
                self.derived_routes.remove(&id);
                self.external_derived_routes.remove(&id);
                for scope in self.projected_scopes.values_mut() {
                    scope.derived_routes.remove(&id);
                }
            }
            self.projected_scopes
                .retain(|_, s| !s.container_rects.is_empty() || !s.derived_routes.is_empty());
        }

        // Parallel siblings need fresh offsets whenever group cardinality changes.
        scene_dirty |= self.prune_stale_derived_routes();
        self.invalidate_parallel_routes(pair_members_changed);

        if hierarchy_dirty || scene_dirty || !moved_or_changed_nodes.is_empty() {
            self.refresh_all_structural();
        }
        self.refresh_hulls(moved_or_changed_nodes.drain());
        self.sync_nodes = live_nodes;
        self.sync_edges = live_edges;
        self.sync_moved = moved_or_changed_nodes;
        self.prune_edge_selection();
        if self.selection_size() != selection_size {
            self.advance_selection();
        }
        if scene_dirty || hierarchy_dirty {
            self.invalidate_emphasis();
        }
        if scene_dirty || bounds_dirty || hierarchy_dirty {
            self.touch_scene();
        }
    }

    fn insert_synced_node(&mut self, node: &NodeFacts<'_>) {
        let expected_size = node.sizing.resolve(None, self.default_node_size);
        let pos = self.synced_position(node);
        let expanded_rect = self
            .container_rect_overrides
            .get(&node.id)
            .copied()
            .unwrap_or_else(|| {
                super::geometry::rect_at(pos, normalized_origin(node.origin), expected_size)
            });
        let rect = if self
            .container_fold_override(node.id)
            .unwrap_or(node.container_collapsed)
        {
            self.folded_rect(node.id, expanded_rect)
        } else {
            expanded_rect
        };
        self.nodes.insert(
            node.id,
            InternalNode {
                doc_pos: node.pos,
                branch: Default::default(),
                branch_layout: node.branch_layout,
                pos,
                rect,
                expanded_rect,
                measured_axes: [false; 2],
                canonical_size: None,
                sizing: node.sizing,
                origin: normalized_origin(node.origin),
                z_index: node.z_index,
                draw_rank: u64::MAX,
                branch_parent: node.branch_parent,
                branch_connector: node.branch_connector,
                branch_summary: node.branch_summary.cloned(),
                sibling_order: node.sibling_order,
                branch_side: node.branch_side,
                doc_collapsed: node.collapsed,
                doc_container_collapsed: node.container_collapsed,
                container_block: None,
                collapsed_member_count: 0,
                container: node.container,
                is_container: node.is_container,
                doc_hidden: node.hidden,
                in_focus_scope: true,
                effectively_visible: !node.hidden,
                collapsed_descendant_count: 0,
                visibility_block: None,
            },
        );
    }

    // Cold profile resets preserve overrides before the node cache is populated.
    fn synced_position(&mut self, node: &NodeFacts<'_>) -> crate::CanvasPoint {
        if !node.is_container {
            self.manual_container_rect_overrides.remove(&node.id);
            if self.container_rect_overrides.remove(&node.id).is_some() {
                self.bump_coordinate_lock_rev();
            }
            let mut pruned = false;
            for scope in self.projected_scopes.values_mut() {
                pruned |= scope.container_rects.remove(&node.id).is_some();
            }
            if pruned {
                self.projected_scopes
                    .retain(|_, s| !s.container_rects.is_empty() || !s.derived_routes.is_empty());
            }
        }
        self.resting_override_at(node.id, normalized_origin(node.origin))
            .unwrap_or(node.pos)
    }

    fn update_synced_node(&mut self, node: &NodeFacts<'_>) -> bool {
        let pos = self.synced_position(node);
        let folded = self
            .container_fold_override(node.id)
            .unwrap_or(node.container_collapsed);
        let Some(existing) = self.nodes.get_mut(&node.id) else {
            return false;
        };
        // When fixed axes become automatic, wait for new measurements on those axes.
        let width_unfixed =
            existing.sizing.explicit_width().is_some() && node.sizing.explicit_width().is_none();
        let height_unfixed =
            existing.sizing.explicit_height().is_some() && node.sizing.explicit_height().is_none();
        existing.measured_axes[0] &= !width_unfixed;
        existing.measured_axes[1] &= !height_unfixed;
        if existing.measured_axes == [false; 2] {
            existing.canonical_size = None;
        }

        let expected_size = node.sizing.resolve(
            existing.resolved_measurement(self.default_node_size),
            self.default_node_size,
        );
        let mut rect = super::geometry::rect_at(pos, normalized_origin(node.origin), expected_size);
        if !rect.is_positive_finite() {
            existing.canonical_size = None;
            existing.measured_axes = [false; 2];
            rect = super::geometry::rect_at(
                pos,
                normalized_origin(node.origin),
                node.sizing.resolve(None, self.default_node_size),
            );
        }
        if let Some(&projected) = self.container_rect_overrides.get(&node.id) {
            rect = projected;
        }
        let prev_rect = existing.rect;
        let layout_changed = existing.sizing != node.sizing
            || existing.origin != normalized_origin(node.origin)
            || existing.is_container != node.is_container;
        existing.expanded_rect = rect;
        existing.pos = pos;
        existing.doc_pos = node.pos;
        existing.branch_layout = node.branch_layout;
        existing.sizing = node.sizing;
        existing.origin = normalized_origin(node.origin);
        existing.z_index = node.z_index;
        existing.branch_parent = node.branch_parent;
        existing.branch_connector = node.branch_connector;
        existing.branch_summary = node.branch_summary.cloned();
        existing.sibling_order = node.sibling_order;
        existing.branch_side = node.branch_side;
        existing.doc_collapsed = node.collapsed;
        existing.doc_container_collapsed = node.container_collapsed;
        if existing.container != node.container {
            self.hulls.mark(existing.container);
            self.hulls.mark(node.container);
        }
        if !node.is_container {
            self.hulls.remove(node.id);
        }
        existing.container = node.container;
        existing.is_container = node.is_container;
        existing.doc_hidden = node.hidden;
        let visible = existing.effectively_visible;
        if folded {
            rect = self.folded_rect(node.id, rect);
        }
        self.nodes.get_mut(&node.id).unwrap().rect = rect;

        if prev_rect == rect && !layout_changed {
            return false;
        }
        if visible {
            self.node_index.upsert(node.id, rect);
        }
        if width_unfixed
            || height_unfixed
            || !sizes_close(prev_rect.size, rect.size, MEASURE_GEOMETRY_EPSILON)
        {
            self.invalidate_node_ports(node.id);
        } else {
            self.reproject_node_ports(node.id, rect);
        }
        true
    }

    /// Fast `O(dirty)` view sync for controlled or incremental callers that know exactly which
    /// nodes and edges changed. Include edges whose port attachments changed. Falls back to a full
    /// sync on document switches, cycles, focus root removal, or port mutations.
    /// An empty delta on an already synced, versionless document means there are no changes.
    pub fn sync_delta<S: GraphSource + ?Sized>(&mut self, source: &S, delta: &GraphDelta) {
        let document = source.document_key();
        let spatial_key = source.revisions().map(|r| r.spatial_key());
        self.last_sync_kind = super::SyncKind::Noop;
        if !self.synced_indexes || self.projection_dirty || delta.is_empty() {
            if !self.synced_indexes
                || self.projection_dirty
                || self.last_sync != Some((document, spatial_key))
            {
                self.sync_full(source, document, spatial_key);
            }
            return;
        }
        if delta.ports_changed
            && spatial_key.is_some()
            && self.last_sync == Some((document, spatial_key))
        {
            // Port payload changes are reported to hosts without invalidating anchors.
            return;
        }
        if delta.ports_changed
            || !self.outline_cycle_roots.is_empty()
            || self
                .focus_root
                .is_some_and(|root| delta.removed_nodes.contains(&root))
            || self.last_sync.is_none_or(|(id, _)| id != document)
        {
            self.sync_full(source, document, spatial_key);
            return;
        }
        let mut dirty_nodes = Vec::new();
        let mut sort_draw_order = false;
        let mut hierarchy = FxHashSet::default();
        for &id in delta.dirty_nodes.iter().chain(&delta.added_nodes) {
            let Some(node) = source.node(id) else {
                self.resync_graph(source);
                return;
            };
            if self
                .nodes
                .get(&id)
                .is_none_or(|old| old.hierarchy_differs(&node))
            {
                hierarchy.insert(id);
            }
            sort_draw_order |= self
                .nodes
                .get(&id)
                .is_none_or(|old| old.z_index != node.z_index);
            dirty_nodes.push(node);
        }
        hierarchy.extend(delta.removed_nodes.iter().copied());
        if !hierarchy.is_empty()
            && (!self.collapsed_containers.is_empty()
                || !self.view_hidden_nodes.is_empty()
                || dirty_nodes.iter().any(|node| node.container_collapsed))
        {
            self.sync_full(source, document, spatial_key);
            return;
        }
        let selection_size = self.selection_size();
        self.last_sync_kind = super::SyncKind::Delta;
        let previous_topology = self
            .last_sync
            .and_then(|(_, key)| key.map(|(topology, _)| topology));
        if !hierarchy.is_empty() || previous_topology != spatial_key.map(|(topology, _)| topology) {
            self.invalidate_emphasis();
        }
        self.last_sync = Some((document, spatial_key));
        self.synced_indexes = true;
        self.touch_scene();
        let mut changed = FxHashSet::default();
        let mut geometry = FxHashSet::default();
        // Collect both old and new owners, then patch each list exactly once.
        let mut summaries = FxHashMap::<_, Vec<NodeId>>::default();
        let mut targets = FxHashMap::<_, Vec<NodeId>>::default();
        let mut branches = FxHashMap::<_, Vec<NodeId>>::default();
        let mut containers = FxHashMap::<_, Vec<NodeId>>::default();
        for id in &hierarchy {
            if let Some(old) = self.nodes.get(id) {
                if let Some(summary) = &old.branch_summary {
                    summaries.entry(summary.parent).or_default();
                    for &target in &summary.targets {
                        targets.entry(target).or_default();
                    }
                } else {
                    branches.entry(old.branch_parent).or_default();
                }
                if let Some(owner) = old.container {
                    containers.entry(owner).or_default();
                }
            }
        }
        for &id in &delta.removed_nodes {
            self.node_lod_overrides.remove(&id);
            self.hulls.remove(id);
            if let Some(old) = self.nodes.remove(&id) {
                self.hulls.mark(old.container);
                self.effectively_visible_nodes -= usize::from(old.effectively_visible);
                self.decrement_proxy(old.visibility_block.and_then(VisibilityBlock::folded));
                self.node_index.remove(id);
                self.fold_overrides.remove(&id);
                self.container_fold_overrides.remove(&id);
                self.collapsed_container_sizes.remove(&id);
                self.view_hidden_nodes.remove(&id);
                self.invalidate_node_ports(id);
                self.selection.nodes.remove(&id);
                changed.insert(id);
            }
        }
        if !delta.removed_nodes.is_empty() {
            self.forget_overrides(&delta.removed_nodes, false, &mut geometry);
        }
        let mut added = Vec::new();
        for node in &dirty_nodes {
            if self.nodes.contains_key(&node.id) {
                if self.nodes[&node.id].doc_hidden != node.hidden {
                    changed.insert(node.id);
                }
                if self.update_synced_node(node) {
                    geometry.insert(node.id);
                }
            } else {
                self.insert_synced_node(node);
                added.push(node.id);
                self.nodes.get_mut(&node.id).unwrap().effectively_visible = false;
                changed.insert(node.id);
            }
        }
        if !delta.removed_nodes.is_empty() {
            self.draw_order.retain(|id| self.nodes.contains_key(id));
        }
        if !added.is_empty() {
            added.sort_unstable();
            for id in added {
                self.nodes.get_mut(&id).unwrap().draw_rank = self.next_draw_rank;
                self.next_draw_rank += 1;
                self.draw_order.push(id);
            }
        }
        if sort_draw_order {
            self.sort_draw_order();
        }
        let mut affected = FxHashSet::default();
        if !hierarchy.is_empty() {
            for node in dirty_nodes.iter().filter(|n| hierarchy.contains(&n.id)) {
                if node
                    .hierarchy_parent()
                    .is_some_and(|p| !self.nodes.contains_key(&p))
                {
                    self.rebuild_after_patch(source);
                    return;
                }
                if let Some(summary) = node.branch_summary {
                    summaries.entry(summary.parent).or_default().push(node.id);
                    for &target in &summary.targets {
                        targets.entry(target).or_default().push(node.id);
                    }
                } else {
                    branches
                        .entry(node.branch_parent)
                        .or_default()
                        .push(node.id);
                }
                if let Some(owner) = node
                    .container
                    .filter(|p| *p != node.id && self.nodes.contains_key(p))
                {
                    containers.entry(owner).or_default().push(node.id);
                }
            }
            let indexed = source.index_capabilities();
            patch_children(
                &mut self.summaries_by_parent,
                summaries,
                &hierarchy,
                |id| id,
                indexed.branch_summaries,
                |parent, visit| source.for_each_branch_summary_child(parent, visit),
            );
            patch_children(
                &mut self.summaries_by_target,
                targets,
                &hierarchy,
                |id| id,
                indexed.branch_summaries,
                |target, visit| source.for_each_summary_for_target(target, visit),
            );
            patch_children(
                &mut self.branch_children,
                branches,
                &hierarchy,
                |id| (self.nodes[&id].sibling_order, id),
                indexed.branch_children,
                |parent, visit| source.for_each_branch_child(parent, visit),
            );
            patch_children(
                &mut self.container_children,
                containers,
                &hierarchy,
                |id| id,
                indexed.container_children,
                |owner, visit| {
                    if self.nodes.contains_key(&owner) {
                        source.for_each_container_child(owner, &mut |id| {
                            if id != owner {
                                visit(id);
                            }
                        });
                    }
                },
            );
            for node in &dirty_nodes {
                if let Some(ids) = self.summaries_by_target.get(&node.id) {
                    hierarchy.extend(ids);
                }
            }
            if !self.update_subtrees(&hierarchy, &mut affected, &mut changed) {
                self.rebuild_after_patch(source);
                return;
            }
        }
        if !geometry.is_empty() || !hierarchy.is_empty() {
            self.cached_content_bounds = None;
        }
        for id in &geometry {
            self.dirty_edges
                .extend(self.node_route_edges.get(id).into_iter().flatten().copied());
        }
        if self.has_any_derived_routes() {
            let derived = &self.derived_routes;
            let external = &self.external_derived_routes;
            let scopes = &self.projected_scopes;
            let node_edges = &self.node_document_edges;
            self.dirty_edges.extend(geometry.iter().flat_map(|id| {
                node_edges
                    .get(id)
                    .into_iter()
                    .flatten()
                    .copied()
                    .filter(|edge| {
                        derived.contains_key(edge)
                            || external.contains_key(edge)
                            || scopes
                                .values()
                                .any(|scope| scope.derived_routes.contains_key(edge))
                    })
            }));
        }
        self.refresh_hulls(geometry.iter().chain(&changed).copied());
        self.refresh_structural_nodes(
            affected
                .into_iter()
                .chain(geometry)
                .chain(changed.iter().copied()),
        );
        let mut incident: FxHashSet<_> = changed
            .iter()
            .flat_map(|id| {
                self.node_document_edges
                    .get(id)
                    .into_iter()
                    .flatten()
                    .copied()
            })
            .collect();
        incident.extend(
            delta
                .dirty_edges
                .iter()
                .chain(&delta.added_edges)
                .chain(&delta.removed_edges)
                .copied(),
        );
        let mut pair_changed = FxHashSet::default();
        let previous_max_width = self.max_edge_interaction_width;
        let mut width_may_shrink = false;
        for id in incident {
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
        self.prune_stale_derived_routes();
        self.invalidate_parallel_routes(pair_changed);
        if self.selection_size() != selection_size {
            self.advance_selection();
        }
    }

    pub(super) fn selection_size(&self) -> usize {
        self.selection.nodes.len()
            + self.selection.edges.len()
            + self.selection.structural_branches.len()
    }

    fn rebuild_after_patch<S: GraphSource + ?Sized>(&mut self, source: &S) {
        // The full diff sees already-patched node positions. Invalidate routes before
        // rebuilding so a simultaneous move and cycle cannot reuse old geometry.
        self.last_sync = None;
        self.dirty_edges
            .extend(self.edge_fingerprints.keys().copied());
        self.resync_graph(source);
    }

    fn decrement_proxy(&mut self, proxy: Option<NodeId>) {
        if let Some(node) = proxy.and_then(|id| self.nodes.get_mut(&id)) {
            node.collapsed_descendant_count = node.collapsed_descendant_count.saturating_sub(1);
        }
    }

    /// Recompute only the highest changed subtrees. A cycle has no valid top-down order.
    pub(super) fn update_subtrees(
        &mut self,
        roots: &FxHashSet<NodeId>,
        affected: &mut FxHashSet<NodeId>,
        changed: &mut FxHashSet<NodeId>,
    ) -> bool {
        if let Some(root) = self.focus_root {
            for ancestor in self.ancestors(root).into_iter().rev() {
                self.update_branch_context(ancestor);
            }
        }
        let mut stack = Vec::new();
        // Resolve each shared trunk once. A cached None denotes a nested root.
        let mut contexts = FxHashMap::default();
        let mut path = Vec::new();
        for &id in roots {
            let Some(node) = self.nodes.get(&id) else {
                continue;
            };
            let mut parent = node.hierarchy_parent();
            let mut context = Some((self.focus_root.is_none(), None));
            while let Some(p) = parent {
                if roots.contains(&p) {
                    context = None;
                    break;
                }
                if let Some(&cached) = contexts.get(&p) {
                    context = cached;
                    break;
                }
                let Some(ancestor) = self.nodes.get(&p) else {
                    return false;
                };
                if path.len() >= self.nodes.len() {
                    return false;
                }
                path.push(p);
                parent = ancestor.hierarchy_parent();
            }
            while let Some(p) = path.pop() {
                context = context.map(|(scope, inherited)| {
                    let ancestor = &self.nodes[&p];
                    let block = ancestor.visibility_block.or_else(|| {
                        (ancestor.effectively_visible && self.is_collapsed(p))
                            .then_some(VisibilityBlock::Folded(p))
                    });
                    (scope || self.focus_root == Some(p), block.or(inherited))
                });
                contexts.insert(p, context);
            }
            if let Some((scope, proxy)) = context {
                stack.push((id, scope, proxy));
            }
        }
        while let Some((id, in_scope, mut proxy)) = stack.pop() {
            if !affected.insert(id) {
                return false;
            }
            self.update_branch_context(id);
            let in_scope = in_scope || Some(id) == self.focus_root;
            if !in_scope || Some(id) == self.focus_root {
                proxy = None;
            }
            let node = &self.nodes[&id];
            let old = (node.effectively_visible, node.visibility_block);
            let (visible, next_proxy, child_block) = self.branch_visibility(id, in_scope, proxy);
            if node.in_focus_scope != in_scope {
                changed.insert(id);
            }
            if old != (visible, next_proxy) {
                self.decrement_proxy(old.1.and_then(VisibilityBlock::folded));
                if let Some(parent) = next_proxy
                    .and_then(VisibilityBlock::folded)
                    .and_then(|p| self.nodes.get_mut(&p))
                {
                    parent.collapsed_descendant_count += 1;
                }
                self.effectively_visible_nodes =
                    self.effectively_visible_nodes + usize::from(visible) - usize::from(old.0);
                if visible {
                    self.node_index.upsert(id, self.nodes[&id].rect);
                } else {
                    self.node_index.remove(id);
                    self.selection.nodes.remove(&id);
                }
                changed.insert(id);
            }
            let node = self.nodes.get_mut(&id).unwrap();
            node.in_focus_scope = in_scope;
            node.effectively_visible = visible;
            node.visibility_block = next_proxy;
            stack.extend(
                self.hierarchy_children(id)
                    .map(|&child| (child, in_scope, child_block)),
            );
        }
        // A cycle consisting of multiple changed roots never entered the stack.
        roots
            .iter()
            .all(|id| !self.nodes.contains_key(id) || affected.contains(id))
    }

    fn reset_document_caches(&mut self) {
        self.nodes.clear();
        self.preview_geometry = Default::default();
        self.bump_coordinate_lock_rev();
        self.fold_compaction.clear();
        self.compacted_positions.clear();
        self.resting_roots.clear();
        self.inactive_layouts.clear();
        self.view_layout_overrides.clear();
        self.manual_container_rect_overrides.clear();
        self.container_rect_overrides.clear();
        self.projected_scopes.clear();
        self.drag_preview_overrides.clear();
        self.structural_routes.clear();
        self.structural_index.clear();
        self.node_document_edges.clear();
        self.effectively_visible_nodes = 0;
        self.branch_children.clear();
        self.summaries_by_parent.clear();
        self.summaries_by_target.clear();
        self.outline_cycle_roots.clear();
        self.container_children.clear();
        self.fold_overrides.clear();
        self.container_fold_overrides.clear();
        self.collapsed_container_sizes.clear();
        self.collapsed_containers.clear();
        self.view_hidden_nodes.clear();
        self.node_lod_overrides.clear();
        self.focus_root = None;
        self.bookmarks.clear();
        self.draw_order.clear();
        self.selection.clear();
        if matches!(
            self.emphasis_mode,
            EmphasisMode::Custom { .. } | EmphasisMode::CustomWithPrimary { .. }
        ) {
            self.emphasis_mode = EmphasisMode::None;
        }
        self.node_ports.clear();
        self.port_geometry.clear();
        self.routes.clear();
        self.external_derived_routes.clear();
        self.derived_routes.clear();
        self.edge_fingerprints.clear();
        self.fan_out.reset();
        self.lineage = None;
        self.edge_pairs.clear();
        self.parallel_ranks.clear();
        self.label_pairs.clear();
        self.auto_label_progress.clear();
        self.edge_pair_of.clear();
        self.node_route_edges.clear();
        self.hulls = Default::default();
        self.node_index.clear();
        self.edge_index.clear();
        self.dirty_edges = Default::default();
        self.unbounded_dirty_edges.clear();
        self.port_index.clear();
        self.cached_content_bounds = None;
        self.extra_content_bounds = None;
        self.max_edge_interaction_width = DEFAULT_EDGE_INTERACTION_WIDTH;
    }
}

impl InternalNode {
    pub(super) fn hierarchy_parent(&self) -> Option<NodeId> {
        self.branch_parent
            .or_else(|| self.branch_summary.as_ref().map(|summary| summary.parent))
    }

    fn hierarchy_differs(&self, node: &NodeFacts<'_>) -> bool {
        self.draw_rank == u64::MAX
            || self.branch_parent != node.branch_parent
            || self.branch_summary.as_ref() != node.branch_summary
            || self.branch_connector != node.branch_connector
            || self.sibling_order != node.sibling_order
            || self.branch_side != node.branch_side
            || self.branch_layout != node.branch_layout
            || self.doc_collapsed != node.collapsed
            || self.doc_container_collapsed != node.container_collapsed
            || self.is_container != node.is_container
            || self.container != node.container
            || self.doc_hidden != node.hidden
    }
}

/// Read each indexed list once. For an unindexed source avoid a document scan per
/// parent by sorting only the additions and merging with the untouched subsequence.
fn patch_children<K: Copy + Eq + std::hash::Hash, T: Ord>(
    lists: &mut FxHashMap<K, Vec<NodeId>>,
    groups: FxHashMap<K, Vec<NodeId>>,
    changed: &FxHashSet<NodeId>,
    key: impl Fn(NodeId) -> T,
    indexed: bool,
    visit: impl Fn(K, &mut dyn FnMut(NodeId)),
) {
    for (owner, mut additions) in groups {
        if indexed {
            let children = lists.entry(owner).or_default();
            children.clear();
            visit(owner, &mut |id| children.push(id));
            // Custom container indexes need not guarantee NodeId order.
            if children.is_empty() {
                lists.remove(&owner);
            } else if !children.is_sorted_by_key(|&id| key(id)) {
                children.sort_unstable_by_key(|&id| key(id));
            }
            continue;
        }
        additions.sort_unstable_by_key(|&id| key(id));
        let old = lists.remove(&owner).unwrap_or_default();
        let mut next = Vec::with_capacity(old.len() + additions.len());
        let mut pending = additions.into_iter().peekable();
        for id in old.into_iter().filter(|id| !changed.contains(id)) {
            while pending.peek().is_some_and(|&new| key(new) < key(id)) {
                next.push(pending.next().unwrap());
            }
            next.push(id);
        }
        next.extend(pending);
        if !next.is_empty() {
            lists.insert(owner, next);
        }
    }
}

#[test]
fn unchanged_unversioned_sync_keeps_structural_route_and_diff_capacity() {
    let mut g: crate::Graph = crate::Graph::new();
    let a = g.add_node(crate::Node::new("root", crate::CanvasPoint::default(), ()));
    let b = g.add_node(
        crate::Node::new("child", crate::CanvasPoint::new(300., 200.), ()).with_branch_parent(a, 0),
    );
    let mut view = crate::CanvasView::new();
    view.set_structural_connectors(crate::StructuralConnectorMode::derived(
        crate::EdgeRoute::Straight,
    ));
    view.sync_graph(&g);
    let route = view.structural_routes[&b].clone();
    let capacity = view.sync_nodes.capacity();
    view.sync_graph(&g);
    assert!(std::sync::Arc::ptr_eq(&route, &view.structural_routes[&b]));
    assert_eq!(view.sync_nodes.capacity(), capacity);
    assert!(capacity >= 2);
}
