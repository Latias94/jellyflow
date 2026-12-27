use jellyflow::{ApplyOutcome, CanvasSize, EdgeRoute, GraphSource as _, NodeId, NodeSizing};
use jellyflow_layout::LayoutGeometry;
use jellyflow_mindmap::{
    CollectorTarget, CompactionOptions, MindmapCommand, MindmapKeyIntent, PendingNodeSpec,
    apply_mindmap_command_to_engine, navigate_branch, sync_fold_compaction, toggle_fold_compacted,
};

use super::{StudyCard, StudyScene};

impl StudyScene {
    pub(super) fn note_size(&self) -> CanvasSize {
        if self.topics {
            return CanvasSize::new(132.0, 46.0);
        }
        let style = self.theme.resolve_node_style(0, None);
        let height = if style.shape == jellyflow_mindmap::NodeShape::Card {
            96.0
        } else {
            style.font_size_px * 1.25 + 2.0 * style.padding_y_px
        };
        CanvasSize::new(220.0, height)
    }

    fn pending_card(&self) -> PendingNodeSpec {
        let mut spec = PendingNodeSpec::new(NodeId::new(), self.note_size());
        spec.sizing = if self.topics {
            NodeSizing::fixed_size(spec.size_hint)
        } else {
            NodeSizing::fixed_width(spec.size_hint.width)
        };
        spec
    }

    pub(crate) fn toggle_fold(&mut self, node: NodeId) {
        if self.layout_mode == super::StudyLayoutMode::Shoal {
            self.canvas.toggle_view_collapsed(&self.store, node);
            return;
        }
        let policy = self.policy();
        self.canvas
            .engine
            .set_reduce_motion(self.canvas.reduce_motion);
        match toggle_fold_compacted(
            &self.store,
            &mut self.canvas.engine,
            &policy,
            &mut self.layout_scratch,
            node,
            CompactionOptions::new(!self.canvas.reduce_motion),
        ) {
            Ok(true) if self.topics => {
                self.changed_topic_folds.insert(node);
            }
            Err(error) => self.status = error.to_string(),
            _ => {}
        }
    }

    pub(crate) fn refresh_fold_layout(&mut self) {
        let policy = self.policy();
        let engine = &mut self.canvas.engine;
        if self.layout_mode == super::StudyLayoutMode::Shoal {
            engine.clear_view_layout_overrides(None, false);
            return;
        }
        if let Err(error) =
            sync_fold_compaction(&self.store, engine, &policy, &mut self.layout_scratch, true)
        {
            self.status = error.to_string();
        }
    }

    pub(super) fn spawn_quick_card(&mut self) {
        let graph = self.store.graph();
        let selected = self
            .canvas
            .engine
            .view()
            .selection()
            .nodes
            .iter()
            .copied()
            .find(|id| {
                self.canvas.engine.view().is_node_effectively_visible(*id)
                    && graph
                        .nodes
                        .get(id)
                        .is_some_and(|n| !n.data.is_frame && n.container.is_none())
            });
        let fallback = graph
            .nodes
            .values()
            .filter(|n| !n.data.is_frame && n.branch_parent.is_none() && n.container.is_none())
            .min_by_key(|n| (n.sibling_order, n.id))
            .map(|n| n.id);
        let fallback = self.canvas.engine.view().focus_root().or(fallback);
        let Some(parent) = selected.or(fallback) else {
            return;
        };
        // Selecting the last inserted note is feedback. Keep the collection cursor on its topic.
        let mut collector = self
            .collector
            .filter(|c| {
                self.canvas.engine.view().focus_root().is_none()
                    || self
                        .canvas
                        .engine
                        .view()
                        .is_node_effectively_visible(c.parent)
            })
            .filter(|c| c.after_sibling == selected || c.parent == parent)
            .unwrap_or_else(|| CollectorTarget::new(parent));
        collector.fallback_root = fallback;
        let spec = self.pending_card();
        let id = spec.id;
        let Some(command) = collector.next_command(&self.store, &self.policy(), spec) else {
            return;
        };
        if self.apply_edit(command) {
            collector.parent = self
                .store
                .node(id)
                .and_then(|node| node.branch_parent)
                .unwrap_or(parent);
            collector.after_sibling = Some(id);
            self.collector = Some(collector);
        }
    }

    pub(crate) fn wrap_selection(&mut self) {
        let view = self.canvas.engine.view();
        let selected = &view.selection().nodes;
        // The planner always creates a new document root for a wrap.
        if view.focus_root().is_some() {
            self.status = "Exit focus before wrapping branches.".into();
            return;
        }
        let Some(command) = MindmapCommand::wrap_selection(
            &self.store,
            selected.iter().copied(),
            self.pending_card(),
            None,
        ) else {
            self.status = "Select branches to wrap together.".into();
            return;
        };
        if self.apply_edit(command) {
            self.status = "Wrapped selection. Press F2 to rename the parent.".into();
        }
    }

    pub(crate) fn add_summary(&mut self) {
        let selection = &self.canvas.engine.view().selection().nodes;
        if self
            .canvas
            .engine
            .view()
            .focus_root()
            .is_some_and(|root| selection.contains(&root))
        {
            self.status = "Exit focus to summarize the focused branch.".into();
            return;
        }
        let Some(command) = MindmapCommand::add_summary_from_selection_with_spec(
            &self.store,
            selection.iter().copied(),
            self.pending_card(),
        ) else {
            self.status = "Select one branch or adjacent siblings under the same parent.".into();
            return;
        };
        if self.apply_edit(command) {
            self.status = "Added summary. Press F2 to rename it.".into();
        }
    }

    pub(crate) fn cycle_connector(&mut self) {
        let selection = &self.canvas.engine.view().selection().nodes;
        let Some(&node) = selection.first().filter(|&&id| {
            selection.len() == 1 && self.store.node(id).is_some_and(|n| !n.is_container)
        }) else {
            self.status = "Select one branch to change its connectors.".into();
            return;
        };
        let connector = self.theme.cycle_branch_connector_style(&self.store, node);
        let label = match connector.and_then(|style| style.route) {
            Some(EdgeRoute::ForkSpine { .. }) => "Fork spine",
            Some(EdgeRoute::OrganicTrunk { .. }) => "Organic trunk",
            Some(_) => "Curved underline",
            None => "Inherited connectors",
        };
        if self.apply_edit(MindmapCommand::SetBranchConnector { node, connector }) {
            self.status = label.into();
        }
    }

    fn apply_edit(&mut self, command: MindmapCommand) -> bool {
        let geometry = LayoutGeometry::sizes_from_view(self.canvas.engine.view());
        let policy = self.policy();
        let result = self.canvas.with_engine_effects(|engine| {
            let result = apply_mindmap_command_to_engine(
                engine,
                &mut self.store,
                &policy,
                &geometry,
                &mut self.layout_scratch,
                &command,
                |spec| {
                    if self.topics {
                        return StudyCard::topic(if spec.branch_summary.is_some() {
                            "Summary"
                        } else {
                            "New topic"
                        });
                    }
                    let mut node = StudyCard::excerpt(self.spawn_counter + 1);
                    if spec.branch_summary.is_some() {
                        node.data.title = "Summary".into();
                        node.data.citation.clear();
                        node.data.tags.clear();
                    }
                    node
                },
                true,
            );
            let mut report = match result {
                Ok(report) => report,
                Err(error) => return (Err(error), Default::default()),
            };
            if matches!(report.apply_outcome, ApplyOutcome::Applied(_))
                && let Some(id) = report.edit_target
            {
                // Studio keeps keyboard navigation active until an explicit rename.
                if engine.editing_node() == Some(id) {
                    report.effects.merge(engine.end_edit(
                        jellyflow::EditEndReason::Host,
                        jellyflow::EndEditFocusPolicy::Preserve,
                        false,
                    ));
                }
                // Receipt selection excludes descendants hidden by a pane-local fold.
                if !engine.view().is_node_effectively_visible(id) {
                    let focus = engine.focus_node_with(
                        &self.store,
                        id,
                        jellyflow::FocusOptions::default()
                            .with_allow_exit_focus_root(false)
                            .with_select(true),
                    );
                    // Key dispatch records history before the next frame delivers these events.
                    if self.topics {
                        for event in &focus.events {
                            if let jellyflow::CanvasEvent::NodeFoldToggled {
                                node,
                                view_local: true,
                                ..
                            } = event
                            {
                                self.changed_topic_folds.insert(*node);
                            }
                        }
                    }
                    report.effects.merge(focus);
                }
            }
            (
                Ok((report.apply_outcome, report.edit_target)),
                report.effects,
            )
        });
        match result {
            Ok((ApplyOutcome::Applied(_), created)) => {
                if let Some(id) = created {
                    self.spawn_counter += 1;
                    if self.topics {
                        self.reveal_node(id, false);
                    }
                }
                true
            }
            Ok((ApplyOutcome::Rejected(error), _)) => {
                self.status = error.to_string();
                false
            }
            Ok(_) => false,
            Err(error) => {
                self.status = error.to_string();
                false
            }
        }
    }

    pub(crate) fn apply_key(&mut self, intent: MindmapKeyIntent) {
        let view = self.canvas.engine.view();
        let Some(&node) = view.selection().nodes.first() else {
            return;
        };
        if let MindmapKeyIntent::Navigate(direction) = intent {
            if let Some(next) = navigate_branch(&self.store, view, &self.policy(), node, direction)
            {
                self.reveal_node(next, false);
                self.canvas.select_node(&self.store, Some(next));
            }
            return;
        }
        if self.store.node(node).is_none_or(|node| node.is_container) {
            return;
        }
        if let Some(root) = view.focus_root()
            && (!view.is_node_effectively_visible(node)
                || (root == node && !matches!(intent, MindmapKeyIntent::InsertChild))
                || (matches!(intent, MindmapKeyIntent::Outdent)
                    && view.selection().nodes.iter().any(|id| {
                        *id == root
                            || self
                                .store
                                .node(*id)
                                .and_then(|node| node.hierarchy_parent())
                                == Some(root)
                    })))
        {
            self.status = "Exit focus to edit outside this branch.".into();
            return;
        }
        let command = match intent {
            MindmapKeyIntent::InsertSibling(position) => MindmapCommand::InsertSibling {
                anchor: node,
                position,
                new_node: self.pending_card(),
                side: None,
            },
            MindmapKeyIntent::InsertChild => MindmapCommand::InsertChild {
                parent: node,
                new_node: self.pending_card(),
                side: None,
            },
            MindmapKeyIntent::Outdent => MindmapCommand::Outdent {
                nodes: view.selection().nodes.iter().copied().collect(),
            },
            MindmapKeyIntent::MoveSibling(direction) => {
                MindmapCommand::MoveSibling { node, direction }
            }
            _ => return,
        };
        self.apply_edit(command);
    }
}
