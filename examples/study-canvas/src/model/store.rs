use std::collections::BTreeSet;

use jellyflow::{
    ApplyOutcome, BranchAttachment, BranchConnectorStyle, CanvasPoint, CanvasSize, ChangeBatch,
    CommitError, ConnectionEndpoint, DropCommitOutcome, DropIntent, DropRequest, EdgeFacts, EdgeId,
    EdgeKind, EdgeMarkerKind, EdgeRoute, Graph, GraphChange, GraphCommandTarget, GraphId,
    GraphIndexCapabilities, GraphPolicy, GraphRevisions, GraphSource, GraphStore,
    MergeSelfLoopPolicy, MergeTopologyOptions, Node, NodeFacts, NodeId, PasteOutcome, PortFacts,
    PortId,
};
use jellyflow_layout::LayoutScratch;
use jellyflow_mindmap::{
    MindmapCommand, MindmapError, MindmapTheme, PendingNodeSpec, handle_mindmap_drop,
    plan_mindmap_command,
};

use super::{ReaderPassage, StudyCard, StudyLayout};

/// The typed Study document, participating in the same command and undo path as the canvas.
pub struct StudyStore {
    document: GraphStore<StudyCard>,
}

impl StudyStore {
    pub fn new(graph: Graph<StudyCard>) -> Self {
        Self {
            document: GraphStore::new(graph)
                .with_edge_defaults(EdgeRoute::reference_link(), EdgeMarkerKind::ArrowClosed),
        }
    }

    pub fn graph(&self) -> &Graph<StudyCard> {
        self.document.graph()
    }

    pub fn document(&self) -> &GraphStore<StudyCard> {
        &self.document
    }

    pub fn document_mut(&mut self) -> &mut GraphStore<StudyCard> {
        &mut self.document
    }

    pub fn card(&self, id: NodeId) -> Result<&Node<StudyCard>, CommitError> {
        study_card(self.graph(), id)
    }

    pub fn summary_command(
        &self,
        mut targets: Vec<NodeId>,
        node: PendingNodeSpec,
    ) -> Result<MindmapCommand, MindmapError> {
        let Some(&first) = targets.first() else {
            return Err(MindmapError::Invalid(
                "Select one or more adjacent siblings.",
            ));
        };
        let Some(parent) = self.card(first)?.branch_parent else {
            return Err(MindmapError::Invalid("Select a branch below a parent."));
        };
        for &target in &targets {
            if self.card(target)?.branch_parent != Some(parent) {
                return Err(MindmapError::Invalid(
                    "Select siblings under the same parent.",
                ));
            }
        }
        // The planner validates contiguity on the effective wing, including hidden siblings.
        targets.sort_by_key(|id| (self.graph().nodes[id].sibling_order, *id));
        Ok(MindmapCommand::AddSummary {
            parent,
            targets,
            node,
        })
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
        let card = self.card(node)?;
        let mut parent = card.hierarchy_parent();
        let mut inherited = theme.skeleton.branch.route;
        while let Some(ancestor) = parent.and_then(|id| self.graph().nodes.get(&id)) {
            if let Some(route) = ancestor.branch_connector.and_then(|style| style.route) {
                inherited = route;
                break;
            }
            parent = ancestor.hierarchy_parent();
        }
        let underline = BranchConnectorStyle::new()
            .with_route(EdgeRoute::mindmap_branch())
            .with_attachment(BranchAttachment::bottom_underline(1));
        let fork = BranchConnectorStyle::new()
            .with_route(EdgeRoute::fork_spine())
            .with_attachment(BranchAttachment::SideCenter);
        let (first, second) = if matches!(inherited, EdgeRoute::ForkSpine { .. }) {
            (underline, fork)
        } else {
            (fork, underline)
        };
        let connector = match card.branch_connector {
            None => Some(first),
            Some(style) if style == first => Some(second),
            _ => None,
        };
        Ok(MindmapCommand::SetBranchConnector { node, connector })
    }

    pub fn handle_drop(
        &mut self,
        request: DropRequest,
        layout: &StudyLayout,
        passages: &[ReaderPassage],
        measure: impl FnOnce(&Node<StudyCard>) -> CanvasSize,
    ) -> DropCommitOutcome {
        if let Err(error) = request.default_batch.validate(self) {
            return DropCommitOutcome::Rejected(error);
        }
        let mut external = if let Some(id) = &request.external_payload_id {
            let Some(passage) = passages.iter().find(|p| p.id == *id) else {
                return DropCommitOutcome::Unhandled;
            };
            let mut node = passage.excerpt_node(CanvasPoint::default());
            match request.preview.intent {
                DropIntent::InsideContainer { container } => {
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
                DropIntent::InsertSibling {
                    parent: None,
                    indicator_start,
                    ..
                } => node.pos = indicator_start,
                _ => {}
            }
            Some(node)
        } else {
            None
        };

        let mut geometry = layout.geometry();
        let merged = if let DropIntent::MergeInto { target } = request.preview.intent {
            let mut card = match self.card(target) {
                Ok(card) => card.clone(),
                Err(error) => return DropCommitOutcome::Rejected(error),
            };
            if let Some(excerpt) = external.take() {
                card.data.merge_source_card(&excerpt.data);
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
            if let Some(node) = &mut external {
                node.data.note = "Excerpted via cross-pane drag".into();
                geometry.node_sizes.insert(node.id, measure(node));
            }
            None
        };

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
                let (target, data) = merged.expect("merge callback requires a merge intent");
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

impl GraphSource for StudyStore {
    fn index_capabilities(&self) -> GraphIndexCapabilities {
        self.document.index_capabilities()
    }

    fn source_id(&self) -> GraphId {
        self.document.source_id()
    }

    fn revisions(&self) -> Option<GraphRevisions> {
        Some(self.document.revisions())
    }

    fn policy(&self) -> GraphPolicy {
        self.document.policy()
    }

    fn node(&self, id: NodeId) -> Option<NodeFacts<'_>> {
        self.document.node(id)
    }

    fn for_each_node(&self, visit: &mut dyn FnMut(NodeFacts<'_>)) {
        self.document.for_each_node(visit);
    }

    fn port(&self, id: PortId) -> Option<PortFacts<'_>> {
        self.document.port(id)
    }

    fn for_each_node_port(&self, node: NodeId, visit: &mut dyn FnMut(PortFacts<'_>)) {
        self.document.for_each_node_port(node, visit);
    }

    fn edge(&self, id: EdgeId) -> Option<EdgeFacts<'_>> {
        self.document.edge(id)
    }

    fn for_each_edge(&self, visit: &mut dyn FnMut(EdgeFacts<'_>)) {
        self.document.for_each_edge(visit);
    }

    fn for_each_port_edge(&self, port: PortId, visit: &mut dyn FnMut(EdgeId)) {
        self.document.for_each_port_edge(port, visit);
    }

    fn for_each_node_edge(&self, node: NodeId, visit: &mut dyn FnMut(EdgeId)) {
        self.document.for_each_node_edge(node, visit);
    }

    fn for_each_branch_child(&self, parent: Option<NodeId>, visit: &mut dyn FnMut(NodeId)) {
        self.document.for_each_branch_child(parent, visit);
    }

    fn for_each_branch_summary_child(&self, parent: NodeId, visit: &mut dyn FnMut(NodeId)) {
        self.document.for_each_branch_summary_child(parent, visit);
    }

    fn for_each_summary_for_target(&self, target: NodeId, visit: &mut dyn FnMut(NodeId)) {
        self.document.for_each_summary_for_target(target, visit);
    }

    fn for_each_container_child(&self, container: NodeId, visit: &mut dyn FnMut(NodeId)) {
        self.document.for_each_container_child(container, visit);
    }
}

impl GraphCommandTarget for StudyStore {
    fn validate_custom_connection(
        &self,
        source: ConnectionEndpoint,
        target: ConnectionEndpoint,
        kind: EdgeKind,
    ) -> Result<(), String> {
        self.document
            .validate_custom_connection(source, target, kind)
    }

    fn apply_change_batch(&mut self, batch: &ChangeBatch) -> ApplyOutcome {
        self.document.apply_change_batch(batch)
    }

    fn undo(&mut self) -> bool {
        self.document_mut().undo()
    }

    fn redo(&mut self) -> bool {
        self.document_mut().redo()
    }

    fn copy_selection(&mut self, nodes: &[NodeId]) -> bool {
        self.document.copy_selection(nodes)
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

pub fn study_card(graph: &Graph<StudyCard>, id: NodeId) -> Result<&Node<StudyCard>, CommitError> {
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
