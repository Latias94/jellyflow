use super::*;
impl StudyScene {
    pub(crate) fn sync_topic_profile(&mut self) {
        let mut profile = *self.canvas.engine.profile();
        self.layout_mode.policy().sync_profile(&mut profile);
        profile.scene.compact_zoom = Some(COMPACT_ZOOM);
        profile.scene.overview_zoom = Some(if self.topics { 0.18 } else { OVERVIEW_ZOOM });
        self.canvas.engine.set_profile(profile);
    }

    pub(crate) fn policy(&self) -> MindmapPolicy {
        let mut policy = self.layout_mode.policy();
        if self.topics {
            match &mut policy.layout {
                MindmapLayout::Radial(options) => {
                    // Place the long summary branch on the wide axis of the viewport.
                    options.direction = jellyflow_layout::LayoutDirection::BottomToTop;
                    policy.spacing.nodesep = 6.0;
                    policy.spacing.ranksep = 10.0;
                }
                _ if self.layout_mode == StudyLayoutMode::TopDown => {
                    policy.spacing.nodesep = 12.0;
                }
                _ if self.layout_mode == StudyLayoutMode::Bilateral => {
                    policy.spacing.nodesep = 42.0;
                    policy.spacing.ranksep = 48.0;
                }
                _ => {}
            }
        }
        policy
    }

    pub(crate) fn apply_layout(&mut self, mode: StudyLayoutMode) {
        let switching_theme = std::mem::take(&mut self.theme_layout_pending);
        if !switching_theme {
            self.record();
        }
        let before = self.canvas.capture_layout_rect_snapshot(&self.store);
        let changed =
            match apply_mindmap_layout(&mut self.store, Some(self.canvas.engine.view()), mode) {
                Ok(changed) => changed,
                Err(error) => {
                    if switching_theme {
                        self.restore_presentation(self.previous);
                    }
                    self.status = error.to_string();
                    return;
                }
            };
        self.reveal_return.clear();
        self.layout_mode = mode;
        self.sync_topic_profile();
        self.record();
        if changed {
            self.reflow_from_snapshot(&before);
        } else {
            self.refresh_fold_layout();
        }
        let transition = if switching_theme {
            ViewportTransition::SPRING
        } else {
            ViewportTransition::millis(220)
        };
        self.fit_layout(46.0, Some(transition));
        self.status = if changed {
            format!("Applied {mode:?} layout.")
        } else {
            format!("{mode:?} layout already up to date.")
        };
    }

    pub(crate) fn reflow_from_snapshot(&mut self, before: &LayoutSnapshot) {
        // Keep the authored DAG positions in Shoal mode.
        if self.layout_mode == StudyLayoutMode::Shoal {
            self.canvas.engine.clear_view_layout_overrides(None, false);
            self.canvas
                .animate_layout_from_rect_snapshot(before, &self.store);
            return;
        }
        let policy = self.policy();
        self.canvas
            .engine
            .set_reduce_motion(self.canvas.reduce_motion);
        if let Err(error) = jellyflow_mindmap::sync_and_animate_from_snapshot(
            &self.store,
            &mut self.canvas.engine,
            &policy,
            &mut self.layout_scratch,
            before,
            false,
        ) {
            self.status = error.to_string();
        }
    }

    pub(super) fn fit_layout(&mut self, padding: f32, transition: Option<ViewportTransition>) {
        self.reveal_return.clear();
        if !self.canvas.engine.is_layout_animating() {
            self.canvas
                .fit_content_avoiding_minimap(&self.store, padding, transition);
            return;
        }
        // Frame the destination while the cards are still moving from their old rectangles.
        let Some(metrics) = self.canvas.viewport_metrics() else {
            return;
        };
        let panel = self.canvas.minimap_bounds();
        self.canvas.with_engine_mut(&self.store, |engine, store| {
            if let Some(bounds) = engine.view().content_bounds(store, false) {
                engine.fit_bounds_avoiding_panel(
                    bounds,
                    metrics.viewport_size,
                    panel,
                    padding,
                    transition,
                );
            }
        });
    }

    pub(crate) fn fit_topics(&mut self, transition: Option<ViewportTransition>) {
        let padding = (self.viewport_size.width * 0.035).min(32.0);
        self.fit_layout(padding, transition);
    }
}
pub(super) fn branch_roots(graph: &StudyGraph) -> Vec<NodeId> {
    let parents: BTreeSet<_> = graph
        .nodes
        .values()
        .filter_map(Node::hierarchy_parent)
        .collect();
    parents
        .into_iter()
        .filter(|id| {
            graph
                .nodes
                .get(id)
                .is_some_and(|node| node.hierarchy_parent().is_none())
        })
        .collect()
}

pub(super) fn shoal_changes(
    source: &impl jellyflow::GraphSource,
    geometry: LayoutGeometry,
    roots: Vec<NodeId>,
) -> Result<Vec<GraphChange>, jellyflow_layout::LayoutError> {
    let mut options = ShoalOptions::default().with_include_branch_hierarchy(true);
    options.spacing = LayoutSpacing {
        nodesep: 32.0,
        ranksep: 72.0,
        edgesep: 22.0,
    };
    let request = LayoutRequest::new(LayoutAlgorithm::Shoal(options))
        .with_geometry(geometry)
        .with_edge_routes(false)
        .with_scope(LayoutScope::Branches(roots));
    Ok(solve_layout(source, &request)?.into_changes(source, &LayoutApplyOptions::geometry()))
}

pub(super) fn apply_mindmap_layout(
    store: &mut StudyStore,
    view: Option<&CanvasView>,
    mode: StudyLayoutMode,
) -> Result<bool, jellyflow_mindmap::MindmapError> {
    layout_with_sizes(store, view, mode, mode.policy(), &[])
}

pub(crate) fn layout_with_sizes(
    store: &mut StudyStore,
    view: Option<&CanvasView>,
    mode: StudyLayoutMode,
    policy: MindmapPolicy,
    sizes: &[(NodeId, CanvasSize)],
) -> Result<bool, jellyflow_mindmap::MindmapError> {
    let geometry = view
        .map(LayoutGeometry::sizes_from_view)
        .unwrap_or_default()
        .with_default_node_size(policy.default_card_size);
    let roots = branch_roots(store.graph());
    let offsets: Vec<_> = store
        .graph()
        .nodes
        .values()
        .filter(|node| node.branch_offset != CanvasPoint::default())
        .map(|node| GraphChange::SetBranchOffset {
            node: node.id,
            offset: CanvasPoint::default(),
        })
        .collect();
    let result = store.try_transaction_receipt::<jellyflow_mindmap::MindmapError>(|tx| {
        for &(id, size) in sizes {
            tx.resize_node(id, NodeSizing::fixed_size(size))?;
        }
        tx.apply_changes(&offsets)?;
        let source = tx.as_source();
        let changes = if mode == StudyLayoutMode::Shoal {
            shoal_changes(&source, geometry.clone(), roots)?
        } else {
            // Radial packing translates components, so exclude loose cards and frame members.
            let command = if matches!(mode, StudyLayoutMode::Radial(_)) {
                MindmapCommand::ReflowOnSizeChange {
                    changed_nodes: roots,
                    anchor: None,
                }
            } else {
                MindmapCommand::TidyAllForest {
                    clear_manual_offsets: false,
                    rebalance_wings: false,
                }
            };
            plan_mindmap_command(
                &source,
                &policy,
                &geometry,
                &mut LayoutScratch::default(),
                &command,
            )?
            .changes
        };
        tx.apply_changes(&changes)?;
        // Keep the synthesis frame and its free notes above the outermost ring.
        let graph = tx.graph();
        if let Some(frame) = graph.nodes.values().find(|n| n.data.is_frame)
            && let Some(top) = graph
                .nodes
                .values()
                .filter(|n| !n.is_container && n.container.is_none())
                .map(|n| n.pos.y)
                .min_by(f32::total_cmp)
        {
            let size = frame.sizing.resolve(
                geometry.node_sizes.get(&frame.id).copied(),
                policy.default_card_size,
            );
            let dy = top - 48.0 - size.height - frame.pos.y;
            if dy.abs() > 0.5 {
                let moves = graph
                    .nodes
                    .values()
                    .filter(|n| {
                        n.id == frame.id
                            || (n.container == Some(frame.id) && n.hierarchy_parent().is_none())
                    })
                    .map(|n| (n.id, n.pos + CanvasPoint::new(0.0, dy)))
                    .collect();
                tx.apply_changes(&[GraphChange::MoveNodes(moves)])?;
            }
        }
        Ok(())
    });
    match result? {
        ApplyOutcome::Applied(_) => Ok(true),
        ApplyOutcome::Rejected(error) => Err(error.into()),
        _ => Ok(false),
    }
}
