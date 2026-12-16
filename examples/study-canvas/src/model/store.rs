use std::cell::RefCell;
use std::collections::BTreeSet;

use jellyflow::{
    ApplyOutcome, CanvasEvent, CanvasPoint, CanvasSize, ChangeBatch, ChangeReceipt, CommitError,
    ConnectionEndpoint, DropIntent, EdgeFacts, EdgeId, EdgeKind, EdgeMarkerKind, EdgeRoute, Graph,
    GraphCommandTarget, GraphDelta, GraphId, GraphPolicy, GraphRevisions, GraphSource, GraphStore,
    Node, NodeFacts, NodeId, PasteOutcome, PortFacts, PortId,
};
use rustc_hash::FxHashMap;

use super::{StudyCard, StudyLayout, make_structural_edge, next_child_sibling_order};

/// The typed Study document, participating in the same command and undo path as the canvas.
pub struct StudyStore {
    document: GraphStore<StudyCard>,
    // The hook borrows the source immutably. Transfer its validated replacement to the
    // immediately following apply, bound to that exact batch and the full document revision.
    prepared_drop: RefCell<Option<PreparedDrop>>,
}

struct PreparedDrop {
    batch: ChangeBatch,
    revisions: GraphRevisions,
    graph: Graph<StudyCard>,
}

impl StudyStore {
    pub fn new(graph: Graph<StudyCard>) -> Self {
        Self {
            document: GraphStore::new(graph)
                .with_edge_defaults(EdgeRoute::reference_link(), EdgeMarkerKind::ArrowClosed),
            prepared_drop: RefCell::new(None),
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

    pub fn edit_graph<R>(
        &mut self,
        edit: impl FnOnce(&mut Graph<StudyCard>) -> Result<R, CommitError>,
    ) -> Result<R, CommitError> {
        if self.policy().is_read_only() {
            return Err(CommitError::ReadOnly);
        }
        let mut graph = self.graph().clone();
        let result = edit(&mut graph)?;
        self.document_mut().mutate(|current| *current = graph)?;
        Ok(result)
    }

    pub fn prepare_drop(
        &self,
        event: &CanvasEvent,
        batch: &mut ChangeBatch,
        layout: &StudyLayout,
        measure: impl FnOnce(&Node<StudyCard>) -> CanvasSize,
    ) -> Result<Option<FxHashMap<NodeId, CanvasPoint>>, CommitError> {
        self.prepared_drop.borrow_mut().take();
        let CanvasEvent::DropRequested {
            preview,
            drag_roots,
            external_payload_id: None,
            ..
        } = event
        else {
            return Ok(None);
        };
        batch.validate(self)?;

        let merge_target = if let DropIntent::MergeInto { target } = preview.intent {
            validate_merge(self, target, drag_roots)?;
            Some(target)
        } else {
            None
        };
        if batch.is_empty() && merge_target.is_none() {
            return Ok(None);
        }

        // Reuse the core's command validation and extent handling on a private copy. The live
        // graph receives the resulting geometry, topology, and typed payload in one undo entry.
        let mut graph = if batch.is_empty() {
            self.graph().clone()
        } else {
            let mut staged = GraphStore::new(self.graph().clone())
                .with_policy(self.policy())
                .with_max_history(0);
            staged.apply_changes(&batch.changes)?;
            staged.graph().clone()
        };
        let new_size = merge_target
            .map(|target| {
                merge_cards(&mut graph, target, drag_roots)?;
                Ok::<_, CommitError>((target, measure(study_card(&graph, target)?)))
            })
            .transpose()?;
        let reflow = match preview.intent {
            DropIntent::AsChild { parent, .. } => Some(Some(parent)),
            DropIntent::InsertSibling { parent, .. } => Some(parent.or(preview.target_node)),
            DropIntent::MergeInto { target } => Some(Some(target)),
            _ => None,
        };
        let before = if let Some(anchor) = reflow {
            sync_structural_edges(&mut graph);
            let before = graph
                .nodes
                .iter()
                .map(|(&id, node)| (id, node.pos))
                .collect();
            layout
                .reflow_and_fit(&mut graph, anchor, new_size)
                .map_err(|error| CommitError::Validation(error.to_string()))?;
            Some(before)
        } else {
            let fits = layout.fit_changes(&graph, None);
            super::apply_geometry_changes(&mut graph, fits);
            None
        };

        if merge_target.is_some() {
            // Give the engine a non-empty batch for the typed merge. If the preparation is lost,
            // this empty deletion is harmless even when the batch is applied by itself.
            batch.changes.push(jellyflow::GraphChange::Delete {
                nodes: Vec::new(),
                edges: Vec::new(),
            });
        }
        self.prepared_drop.replace(Some(PreparedDrop {
            batch: batch.clone(),
            revisions: self.document.revisions(),
            graph,
        }));
        Ok(before)
    }

    fn apply_prepared_drop(&mut self, graph: Graph<StudyCard>) -> ApplyOutcome {
        let before = self.graph();
        if *before == graph {
            return ApplyOutcome::Noop;
        }
        let mut delta = GraphDelta::default();
        delta.added_edges = graph
            .edges
            .keys()
            .filter(|id| !before.edges.contains_key(id))
            .copied()
            .collect();
        delta.removed_edges = before
            .edges
            .keys()
            .filter(|id| !graph.edges.contains_key(id))
            .copied()
            .collect();
        delta.removed_nodes = before
            .nodes
            .keys()
            .filter(|id| !graph.nodes.contains_key(id))
            .copied()
            .collect();
        if let Err(error) = self.document.mutate(|current| *current = graph) {
            return ApplyOutcome::Rejected(error.into());
        }
        ApplyOutcome::Applied(
            ChangeReceipt::new(self.source_id(), self.document.revisions(), delta)
                .with_full_resync(true),
        )
    }
}

impl GraphSource for StudyStore {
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
        let prepared = self.prepared_drop.get_mut().take();
        if let Err(error) = batch.validate(self) {
            return ApplyOutcome::Rejected(error);
        }
        if let Some(prepared) = prepared {
            if prepared.batch != *batch || prepared.revisions != self.document.revisions() {
                return ApplyOutcome::Rejected(CommitError::Validation(
                    "The Study drop no longer matches its prepared document".into(),
                ));
            }
            return self.apply_prepared_drop(prepared.graph);
        }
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

fn merge_cards(
    graph: &mut Graph<StudyCard>,
    target: NodeId,
    sources: &[NodeId],
) -> Result<(), CommitError> {
    let mut merged = study_card(graph, target)?.data.clone();
    for &source in sources {
        merged.merge_source_card(&study_card(graph, source)?.data);
    }
    let sources: BTreeSet<_> = sources.iter().copied().collect();
    let mut children: Vec<_> = graph
        .nodes
        .values()
        .filter(|node| {
            !sources.contains(&node.id)
                && node.branch_parent.is_some_and(|id| sources.contains(&id))
        })
        .map(|node| (node.branch_parent, node.sibling_order, node.id))
        .collect();
    children.sort_unstable();
    let mut order = next_child_sibling_order(graph, Some(target));
    for (_, _, child) in children {
        if let Some(node) = graph.nodes.get_mut(&child) {
            node.branch_parent = Some(target);
            node.sibling_order = order;
            order = order.saturating_add(10);
        }
    }
    // Keep the target's frame membership. Transfer source ports and retarget links in place,
    // including references between consumed cards, which become references within the target.
    for port in graph
        .ports
        .values_mut()
        .filter(|port| sources.contains(&port.node))
    {
        port.node = target;
    }
    for edge in graph
        .edges
        .values_mut()
        .filter(|edge| edge.kind != EdgeKind::Structural)
    {
        if sources.contains(&edge.source) {
            edge.source = target;
        }
        if sources.contains(&edge.target) {
            edge.target = target;
        }
    }
    for source in sources {
        graph.remove_node(source);
    }
    if let Some(node) = graph.nodes.get_mut(&target) {
        node.data = merged;
    }
    Ok(())
}

pub fn sync_structural_edges(graph: &mut Graph<StudyCard>) {
    let mut missing: BTreeSet<_> = graph
        .nodes
        .values()
        .filter_map(|node| node.branch_parent.map(|parent| (parent, node.id)))
        .collect();
    graph.edges.retain(|_, edge| {
        edge.kind != EdgeKind::Structural || missing.remove(&(edge.source, edge.target))
    });
    for (parent, child) in missing {
        graph.add_edge(make_structural_edge(parent, child));
    }
}
