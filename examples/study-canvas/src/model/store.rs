use std::collections::{BTreeMap, BTreeSet};

use jellyflow::{
    ApplyOutcome, CanvasPoint, CanvasSize, CommitError, DropCommitOutcome, DropIntent, DropRequest,
    EdgeId, EdgeMarkerKind, EdgeRoute, GraphChange, GraphSource, GraphStore, MergeSelfLoopPolicy,
    MergeTopologyOptions, Node, NodeId, PasteOutcome,
};
use jellyflow_layout::LayoutScratch;
use jellyflow_mindmap::{
    BranchPaletteCache, MindmapCommand, MindmapCommitTarget, MindmapError, MindmapPlan,
    MindmapTheme, handle_mindmap_drop, plan_mindmap_command, root_drop_position,
};
use std::cell::RefCell;

use super::{
    AccentColor, EdgeAttachment, PendingExcerpt, StudyCard, StudyEdgeData, StudyGraph, StudyLayout,
};

/// The typed Study document, participating in the same command and undo path as the canvas.
pub struct StudyStore {
    document: GraphStore<StudyCard, StudyEdgeData, ()>,
    root: Option<NodeId>,
    pub(crate) palette: RefCell<BranchPaletteCache>,
    staged_nodes: BTreeMap<NodeId, Node<StudyCard>>,
}

impl StudyStore {
    pub fn new(mut graph: StudyGraph) -> Self {
        // Delete, cut and merge all consult the document's deletion policy.
        let root = graph.nodes.values_mut().find_map(|node| {
            let state = node.data.presentation.as_ref()?;
            if state.root != node.id {
                return None;
            }
            node.deletable = Some(false);
            Some(node.id)
        });
        let mut store = Self {
            palette: Default::default(),
            root,
            document: GraphStore::new(graph)
                .with_edge_defaults(EdgeRoute::reference_link(), EdgeMarkerKind::ArrowClosed),
            staged_nodes: BTreeMap::new(),
        };
        store.sync_edge_default();
        store
    }

    pub fn stage_mindmap_node(&mut self, node: Node<StudyCard>) {
        self.staged_nodes.insert(node.id, node);
    }

    pub fn clear_staged_mindmap_nodes(&mut self) {
        self.staged_nodes.clear();
    }

    pub fn presentation(&self) -> Option<&super::StudyPresentation> {
        self.graph()
            .nodes
            .get(&self.root?)?
            .data
            .presentation
            .as_deref()
    }

    pub fn routing_enabled(&self) -> bool {
        self.presentation().is_some_and(|p| !p.routes.is_empty())
    }

    fn sync_edge_default(&mut self) {
        let route = if self.routing_enabled() {
            EdgeRoute::orthogonal()
        } else {
            EdgeRoute::reference_link()
        };
        self.document.set_default_edge_route(Some(route));
    }

    pub fn apply_presentation(
        &mut self,
        changes: &[GraphChange],
        layout: Option<&StudyLayout>,
    ) -> Result<ApplyOutcome, CommitError> {
        let mut next = self
            .presentation()
            .ok_or_else(|| CommitError::Validation("Study root unavailable".into()))?
            .clone();
        if let Some(layout) = layout {
            next.mode = layout.mode;
            next.preset = layout.preset.slug;
        } else if next.routes.is_empty() {
            for (&id, e) in &self.graph().edges {
                if e.kind == jellyflow::EdgeKind::Reference {
                    next.routes.insert(id, (e.route, e.waypoints.clone()));
                }
            }
        } else {
            next.routes.clear();
        }
        let root = next.root;
        let update = Some(&next) != self.presentation();
        let result = self
            .document
            .try_transaction_receipt_eq::<CommitError>(|tx| {
                let delta = tx.apply_changes(changes)?;
                if let Some(layout) = layout {
                    // Hide the redundant chapter links in the graph so their labels,
                    // hit regions and minimap strokes disappear together. Preserve IDs
                    // and attachments in the same undo step as the preset change.
                    let hidden = layout.preset.theme.skeleton.branch.color_mode
                        != jellyflow_mindmap::BranchColorMode::ByDepth;
                    let chapters: Vec<_> = tx
                        .graph()
                        .edges
                        .values()
                        .filter(|edge| edge.data.chapter_link && edge.hidden != hidden)
                        .map(|edge| edge.id)
                        .collect();
                    for id in chapters {
                        let mut edge = tx.disconnect(id)?;
                        edge.hidden = hidden;
                        tx.add_edge(edge)?;
                    }
                }
                if update && (layout.is_some() || !delta.dirty_edges.is_empty()) {
                    tx.update_node_data(root, |card| card.presentation = Some(Box::new(next)))?;
                }
                Ok(())
            })?;
        self.sync_edge_default();
        Ok(result)
    }

    pub fn graph(&self) -> &StudyGraph {
        self.document.graph()
    }

    pub fn document(&self) -> &GraphStore<StudyCard, StudyEdgeData, ()> {
        &self.document
    }

    pub fn document_mut(&mut self) -> &mut GraphStore<StudyCard, StudyEdgeData, ()> {
        &mut self.document
    }

    pub fn card(&self, id: NodeId) -> Result<&Node<StudyCard>, CommitError> {
        study_card(self.graph(), id)
    }

    pub fn connector_command(
        &self,
        nodes: &[NodeId],
        theme: &MindmapTheme,
    ) -> Result<MindmapCommand, MindmapError> {
        let &[node] = nodes else {
            return Err(MindmapError::Invalid(
                "Select one branch to change its connector.",
            ));
        };
        self.card(node)?;
        let connector = theme.cycle_branch_connector_style(self, node);
        Ok(MindmapCommand::SetBranchConnector { node, connector })
    }

    pub fn handle_drop(
        &mut self,
        request: DropRequest,
        layout: &StudyLayout,
        pending: Option<PendingExcerpt>,
        measure: impl FnOnce(&Node<StudyCard>) -> CanvasSize,
    ) -> DropCommitOutcome {
        if let Err(error) = request.default_batch.validate(self) {
            return DropCommitOutcome::Rejected(error);
        }
        if let DropIntent::AttachToEdge {
            edge,
            label_slot,
            position,
            progress,
        } = request.preview.intent
        {
            return self.attach_to_edge(request, edge, label_slot, position, progress, pending);
        }
        let mut geometry = layout.geometry();
        let mut external = if let Some(id) = &request.external_payload_id {
            let Some(mut excerpt) =
                pending.filter(|p| p.node.data.passage_ids().any(|pid| pid == id))
            else {
                return DropCommitOutcome::Unhandled;
            };
            let PendingExcerpt { node, spec } = &mut excerpt;
            node.sizing = spec.sizing;
            geometry.node_sizes.insert(spec.id, spec.size_hint);
            if let DropIntent::InsideContainer { container } = request.preview.intent {
                let Some(frame) = self
                    .graph()
                    .nodes
                    .get(&container)
                    .filter(|n| n.is_container && !n.hidden)
                else {
                    return DropCommitOutcome::Rejected(CommitError::Validation(
                        "Unavailable frame".into(),
                    ));
                };
                // Frame intents carry a frame ID. Append below its current members.
                let mut y = frame.pos.y + 60.0;
                self.for_each_container_child(container, &mut |id| {
                    let member = &self.graph().nodes[&id];
                    let size = member
                        .sizing
                        .resolve(layout.sizes.get(&id).copied(), CanvasSize::new(256., 120.));
                    y = y.max(member.pos.y + size.height + 16.);
                });
                node.pos = CanvasPoint::new(frame.pos.x + 24., y);
                node.expand_container = true;
            }
            Some(excerpt)
        } else {
            None
        };

        let merged = if let DropIntent::MergeInto { target } = request.preview.intent {
            let mut card = match self.card(target) {
                Ok(card) => card.clone(),
                Err(error) => return DropCommitOutcome::Rejected(error),
            };
            if let Some(excerpt) = external.take() {
                card.data.merge_source_card(&excerpt.into_merge_data());
            } else {
                if let Err(error) = validate_merge(self, target, &request.drag_roots) {
                    return DropCommitOutcome::Rejected(error);
                }
                for source in &request.drag_roots {
                    card.data
                        .merge_source_card(&self.graph().nodes[source].data);
                }
            }
            geometry.node_sizes.insert(target, measure(&card));
            Some((target, card.data))
        } else {
            if let Some(PendingExcerpt { node, .. }) = &mut external {
                let size = geometry.node_sizes[&node.id];
                let policy = layout.mode.policy();
                if let Some(pos) = root_drop_position(
                    self,
                    &request.preview,
                    &geometry,
                    policy.default_card_size,
                    size,
                    policy.spacing.nodesep,
                ) {
                    node.pos = pos;
                }
            }
            None
        };

        let external = external.map(|excerpt| excerpt.node);

        // A branch drop can also change frame membership. The mindmap planner
        // owns branch placement, while the canvas owns the frame hit test.
        if merged.is_none() && external.is_none() {
            if request
                .drag_roots
                .iter()
                .any(|id| self.graph().nodes.get(id).is_some_and(|n| n.is_container))
            {
                return DropCommitOutcome::Unhandled;
            }
            let memberships: Vec<_> = request
                .default_batch
                .changes
                .iter()
                .filter(|change| matches!(change, GraphChange::SetContainer { .. }))
                .cloned()
                .collect();
            if !memberships.is_empty() {
                return self.drop_across_frame(request, layout, &memberships);
            }
        }

        handle_mindmap_drop(
            &mut self.document,
            &layout.mode.policy(),
            &geometry,
            &mut LayoutScratch::default(),
            request,
            |tx, request| {
                let Some((target, data)) = merged else {
                    return Err(CommitError::Validation("Missing merged card".into()).into());
                };
                tx.update_node_data(target, |card| *card = data)?;
                for &source in &request.drag_roots {
                    tx.merge_node_topology(
                        source,
                        target,
                        MergeTopologyOptions {
                            preserve_source_ports: true,
                            self_loop_policy: MergeSelfLoopPolicy::Keep,
                        },
                    )?;
                }
                Ok(())
            },
            |_| external,
        )
    }

    // Store structured citation provenance on the relation edge alongside its visible pill.
    // The original card and wire stay in place, and bare-wire drops track the wire via AlongPath.
    fn attach_to_edge(
        &mut self,
        request: DropRequest,
        edge: EdgeId,
        slot: Option<usize>,
        position: CanvasPoint,
        progress: f32,
        pending: Option<PendingExcerpt>,
    ) -> DropCommitOutcome {
        use jellyflow::{EdgeKind, EdgeLabel, EdgeLabelPlacement as Placement};
        let reject =
            |message: &str| DropCommitOutcome::Rejected(CommitError::Validation(message.into()));
        let Some(relation) = self
            .edge(edge)
            .filter(|e| e.kind == EdgeKind::Reference && !e.hidden)
        else {
            return reject("Choose an authored reference link.");
        };
        if !position.is_finite() {
            return reject("Invalid attachment position.");
        }
        let mut labels = relation.extra_labels.to_vec();
        let anchor = match slot {
            Some(i) => match relation.label_at(i) {
                Some((text, placement)) if !text.trim().is_empty() => placement,
                _ => return reject("The targeted label is unavailable."),
            },
            None => Placement::along_path(if progress.is_finite() {
                progress.clamp(0.0, 1.0)
            } else {
                0.5
            }),
        };
        let mut append = |text: String| {
            let gap = 32. * (labels.len() + 1) as f32;
            let placement = match anchor {
                Placement::CanvasPoint(p) => Placement::CanvasPoint(p + CanvasPoint::new(0., gap)),
                Placement::AlongPath { normal_offset, .. } => {
                    anchor.with_normal_offset(normal_offset + gap)
                }
                _ => Placement::along_path(0.5).with_normal_offset(gap),
            };
            labels.push(EdgeLabel::new(text).with_placement(placement));
        };
        let mut new_attachments = Vec::new();
        if let Some(id) = &request.external_payload_id {
            let Some(excerpt) = pending.filter(|p| p.node.data.passage_ids().any(|pid| pid == id))
            else {
                return reject("The excerpt is unavailable.");
            };
            let data = excerpt.node.data;
            let citation = data.citation_label().unwrap_or_else(|| id.clone());
            append(format!("{citation} · {}", data.title));
            new_attachments.push(EdgeAttachment {
                passage_ids: vec![id.clone()],
                source_card: None,
                label_slot: slot,
                citation,
                title: data.title,
            });
        } else {
            if request.drag_roots.is_empty() {
                return DropCommitOutcome::Noop;
            }
            for &id in &request.drag_roots {
                if id == relation.source || id == relation.target {
                    return reject("Choose a card outside the relation.");
                }
                let Ok(card) = self.card(id) else {
                    return reject("The dragged card is unavailable.");
                };
                append(format!("↗ {}", card.data.title));
                new_attachments.push(EdgeAttachment {
                    passage_ids: card.data.passage_ids().map(str::to_owned).collect(),
                    source_card: Some(id),
                    label_slot: slot,
                    citation: card.data.citation_label().unwrap_or_default(),
                    title: card.data.title.clone(),
                });
            }
        }
        // Commit the visible edge label and typed provenance atomically in one undo step.
        let result = self.document.try_transaction_receipt::<CommitError>(|tx| {
            tx.apply_changes(&[GraphChange::SetEdgeExtraLabels { edge, labels }])?;
            tx.update_edge_data(edge, |data| data.attachments.extend(new_attachments))?;
            Ok(())
        });
        match result {
            Ok(ApplyOutcome::Applied(receipt)) => DropCommitOutcome::Committed {
                receipt,
                semantic_completed: true,
            },
            Err(error) | Ok(ApplyOutcome::Rejected(error)) => DropCommitOutcome::Rejected(error),
            _ => DropCommitOutcome::Noop,
        }
    }

    fn drop_across_frame(
        &mut self,
        request: DropRequest,
        layout: &StudyLayout,
        memberships: &[GraphChange],
    ) -> DropCommitOutcome {
        let mut policy = layout.mode.policy();
        policy.container_fit = None;
        let plan = match plan_mindmap_command(
            self,
            &policy,
            &layout.geometry(),
            &mut LayoutScratch::default(),
            &MindmapCommand::Drop(request),
        ) {
            Ok(plan) => plan,
            Err(error) => {
                return DropCommitOutcome::Rejected(CommitError::Validation(error.to_string()));
            }
        };
        let result = self.document.try_transaction_receipt::<CommitError>(|tx| {
            tx.apply_changes(memberships)?;
            tx.apply_changes(&plan.changes)?;
            tx.apply_changes(&layout.fit_changes(tx.graph(), None))?;
            Ok(())
        });
        match result {
            Ok(ApplyOutcome::Applied(receipt)) => DropCommitOutcome::Committed {
                receipt,
                semantic_completed: true,
            },
            Err(error) | Ok(ApplyOutcome::Rejected(error)) => DropCommitOutcome::Rejected(error),
            _ => DropCommitOutcome::Noop,
        }
    }
}

jellyflow::delegate_graph_source!(impl for StudyStore => |this| &this.document;);
jellyflow::delegate_graph_command_target!(
    impl for StudyStore => |this| &mut this.document;
    overrides {
        fn undo(&mut self) -> bool {
            let changed=self.document_mut().undo();
            self.sync_edge_default();
            changed
        }

        fn redo(&mut self) -> bool {
            let changed=self.document_mut().redo();
            self.sync_edge_default();
            changed
        }

        fn paste_clipboard(&mut self, step: CanvasPoint) -> PasteOutcome {
            self.document_mut().paste_clipboard(step)
        }

        fn duplicate_selection(
            &mut self,
            nodes: &[NodeId],
            offset: CanvasPoint,
        ) -> Option<(Vec<NodeId>, Vec<EdgeId>)> {
            self.document_mut().duplicate_selection(nodes, offset)
        }
    }
);

impl MindmapCommitTarget for StudyStore {
    fn commit_mindmap_plan(&mut self, plan: &MindmapPlan) -> ApplyOutcome {
        if let Err(error) = plan.validate_for(self) {
            return ApplyOutcome::Rejected(error);
        }
        let staged = &self.staged_nodes;
        let outcome = self.document.try_transaction_receipt::<MindmapError>(|tx| {
            for placement in &plan.create_nodes {
                let node = if let Some(template) = staged.get(&placement.spec.id) {
                    let mut node = placement.into_node(template.data.clone());
                    node.kind.clone_from(&template.kind);
                    node.deletable = template.deletable;
                    node.draggable = template.draggable;
                    node.selectable = template.selectable;
                    node.resizable = template.resizable;
                    node.z_index = template.z_index;
                    node
                } else {
                    let title = if placement.branch_summary.is_some() {
                        "Summary"
                    } else {
                        "New topic"
                    };
                    let mut node =
                        placement.into_node(StudyCard::topic(title, "", AccentColor::Indigo));
                    node.kind = "study.card".into();
                    node
                };
                tx.add_node_with_ports(node, [])?;
            }
            tx.apply_changes(&plan.changes)?;
            Ok(())
        });
        for placement in &plan.create_nodes {
            self.staged_nodes.remove(&placement.spec.id);
        }
        match outcome {
            Ok(outcome) => {
                self.sync_edge_default();
                outcome
            }
            Err(error) => ApplyOutcome::Rejected(match error {
                MindmapError::Commit(error) => error,
                MindmapError::Store(error) => error.into(),
                other => CommitError::Validation(other.to_string()),
            }),
        }
    }
}

pub fn study_card(graph: &StudyGraph, id: NodeId) -> Result<&Node<StudyCard>, CommitError> {
    graph
        .nodes
        .get(&id)
        .filter(|node| !node.is_container && !node.data.is_frame && !node.hidden)
        .ok_or_else(|| CommitError::Validation(format!("Card {id} is unavailable")))
}

fn validate_merge(
    store: &StudyStore,
    target: NodeId,
    sources: &[NodeId],
) -> Result<(), CommitError> {
    let target_card = store.card(target)?;
    let source_set: BTreeSet<_> = sources.iter().copied().collect();
    if sources.is_empty() || source_set.len() != sources.len() || source_set.contains(&target) {
        return Err(CommitError::Validation(
            "Select distinct cards to merge into another card".into(),
        ));
    }
    for &id in sources {
        store.card(id)?;
        let facts = store
            .node(id)
            .ok_or_else(|| CommitError::Validation(format!("Missing merge source {id}")))?;
        if !store.policy().node_deletable(&facts) {
            return Err(CommitError::NotDeletable(id));
        }
        if !store.policy().node_draggable(&facts) {
            return Err(CommitError::Validation(format!("Card {id} is locked")));
        }
    }
    let mut parent = target_card.branch_parent;
    while let Some(id) = parent {
        if source_set.contains(&id) {
            return Err(CommitError::Validation(
                "A card cannot merge into its own branch".into(),
            ));
        }
        parent = store
            .graph()
            .nodes
            .get(&id)
            .and_then(|node| node.branch_parent);
    }
    Ok(())
}
