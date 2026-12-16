use std::cell::Cell;
use std::collections::BTreeSet;

use jellyflow::{
    ApplyOutcome, CanvasEvent, CanvasPoint, ChangeBatch, ChangeReceipt, CommitError,
    ConnectionEndpoint, DropIntent, EdgeAnchor, EdgeEndpoint, EdgeFacts, EdgeId, EdgeKind,
    EdgeRoute, GraphChange, GraphCommandTarget, GraphDelta, GraphId, GraphPolicy, GraphRevisions,
    GraphSource, GraphTransaction, NodeFacts, NodeId, PasteOutcome, PortFacts, PortId, StoreError,
};
use jellyflow_layout::LayoutGeometry;

use super::{StudyCard, StudyGraph, StudyLayoutMode, StudyStore, branch_layout_changes};

type StudyTransaction<'a> = GraphTransaction<'a, StudyCard, String, ()>;

#[derive(Clone, Copy)]
enum StudyDrop {
    Branch,
    Merge { source: NodeId, target: NodeId },
}

/// Adds Study's payload edits to the engine's topology and geometry batch in one undo entry.
pub(super) struct StudyCanvasTarget<'a> {
    store: &'a mut StudyStore,
    drop: Cell<Option<StudyDrop>>,
    layout_mode: StudyLayoutMode,
    geometry: Option<LayoutGeometry>,
}

impl<'a> StudyCanvasTarget<'a> {
    pub(super) fn new(
        store: &'a mut StudyStore,
        layout_mode: StudyLayoutMode,
        geometry: Option<LayoutGeometry>,
    ) -> Self {
        Self {
            store,
            drop: Cell::new(None),
            layout_mode,
            geometry,
        }
    }

    pub(super) fn graph(&self) -> &StudyGraph {
        self.store.graph()
    }
}

pub(super) fn prepare_drop(
    canvas: &StudyCanvasTarget<'_>,
    event: &CanvasEvent,
    batch: &mut ChangeBatch,
) -> Result<(), CommitError> {
    let CanvasEvent::DropRequested {
        preview,
        drag_roots,
        external_payload_id: None,
        ..
    } = event
    else {
        return Ok(());
    };
    match preview.intent {
        DropIntent::AsChild { .. } | DropIntent::InsertSibling { .. } if !batch.is_empty() => {
            canvas.drop.set(Some(StudyDrop::Branch));
        }
        DropIntent::MergeInto { target } => {
            let [source] = drag_roots.as_slice() else {
                return Err(CommitError::Validation("Select one card to merge.".into()));
            };
            let source = *source;
            let graph = canvas.graph();
            if source == target
                || [source, target].iter().any(|id| {
                    graph
                        .nodes
                        .get(id)
                        .is_none_or(|node| node.is_container || node.data.is_frame)
                })
            {
                return Err(CommitError::Validation(
                    "Merge requires two study cards.".into(),
                ));
            }
            if !canvas
                .node(source)
                .is_some_and(|node| canvas.policy().node_deletable(&node))
            {
                return Err(CommitError::NotDeletable(source));
            }
            let mut ancestor = Some(target);
            while let Some(node) = ancestor {
                if node == source {
                    return Err(CommitError::Validation(
                        "A card cannot merge into its own descendant.".into(),
                    ));
                }
                ancestor = graph.nodes.get(&node).and_then(|node| node.branch_parent);
            }
            batch.changes.push(GraphChange::Delete {
                nodes: vec![source],
                edges: Vec::new(),
            });
            canvas.drop.set(Some(StudyDrop::Merge { source, target }));
        }
        _ => {}
    }
    Ok(())
}

impl GraphSource for StudyCanvasTarget<'_> {
    fn source_id(&self) -> GraphId {
        self.store.source_id()
    }
    fn revisions(&self) -> Option<GraphRevisions> {
        Some(self.store.revisions())
    }
    fn policy(&self) -> GraphPolicy {
        self.store.policy()
    }
    fn node(&self, id: NodeId) -> Option<NodeFacts<'_>> {
        self.store.node(id)
    }
    fn edge(&self, id: EdgeId) -> Option<EdgeFacts<'_>> {
        self.store.edge(id)
    }
    fn port(&self, id: PortId) -> Option<PortFacts<'_>> {
        self.store.port(id)
    }
    fn for_each_node(&self, visit: &mut dyn FnMut(NodeFacts<'_>)) {
        self.store.for_each_node(visit);
    }
    fn for_each_edge(&self, visit: &mut dyn FnMut(EdgeFacts<'_>)) {
        self.store.for_each_edge(visit);
    }
    fn for_each_node_port(&self, node: NodeId, visit: &mut dyn FnMut(PortFacts<'_>)) {
        self.store.for_each_node_port(node, visit);
    }
    fn for_each_node_edge(&self, node: NodeId, visit: &mut dyn FnMut(EdgeId)) {
        self.store.for_each_node_edge(node, visit);
    }
    fn for_each_port_edge(&self, port: PortId, visit: &mut dyn FnMut(EdgeId)) {
        self.store.for_each_port_edge(port, visit);
    }
    fn for_each_branch_child(&self, parent: Option<NodeId>, visit: &mut dyn FnMut(NodeId)) {
        self.store.for_each_branch_child(parent, visit);
    }
    fn for_each_container_child(&self, container: NodeId, visit: &mut dyn FnMut(NodeId)) {
        self.store.for_each_container_child(container, visit);
    }
}

impl GraphCommandTarget for StudyCanvasTarget<'_> {
    fn validate_custom_connection(
        &self,
        source: ConnectionEndpoint,
        target: ConnectionEndpoint,
        kind: EdgeKind,
    ) -> Result<(), String> {
        self.store.validate_custom_connection(source, target, kind)
    }

    fn apply_change_batch(&mut self, batch: &ChangeBatch) -> ApplyOutcome {
        let Some(drop) = self.drop.take() else {
            return self.store.apply_change_batch(batch);
        };
        if let Err(error) = batch.validate(self) {
            return ApplyOutcome::Rejected(error);
        }
        let before = self.store.revisions();
        let geometry = self.geometry.take().unwrap_or_default();
        let result = self.store.transaction(|tx| {
            match drop {
                StudyDrop::Branch => apply_layout_and_branch_changes(tx, &batch.changes)?,
                StudyDrop::Merge { source, target } => {
                    // The hook appended the delete. Migrate links and payload before removing the card.
                    let (delete, changes) = batch.changes.split_last().ok_or(StoreError::NotDeletable(source))?;
                    if !matches!(delete, GraphChange::Delete { nodes, edges } if nodes == &[source] && edges.is_empty()) {
                        return Err(StoreError::NotDeletable(source));
                    }
                    merge_card(tx, source, target)?;
                    apply_layout_and_branch_changes(tx, changes)?;
                    if !tx.delete([source], []).removed_nodes.contains(&source) {
                        return Err(StoreError::NotDeletable(source));
                    }
                }
            }
            sync_structural_edges(tx)?;
            let changes = branch_layout_changes(tx.graph(), geometry, self.layout_mode);
            apply_layout_and_branch_changes(tx, &changes)
        });
        match result {
            Err(error) => ApplyOutcome::Rejected(error.into()),
            Ok(()) if self.store.revisions() == before => ApplyOutcome::Noop,
            Ok(()) => ApplyOutcome::Applied(
                ChangeReceipt::new(
                    self.source_id(),
                    self.store.revisions(),
                    GraphDelta::default(),
                )
                .with_full_resync(true),
            ),
        }
    }

    fn undo(&mut self) -> bool {
        self.store.undo()
    }
    fn redo(&mut self) -> bool {
        self.store.redo()
    }
    fn copy_selection(&mut self, nodes: &[NodeId]) -> bool {
        self.store.copy_selection(nodes)
    }
    fn paste_clipboard(&mut self, step: CanvasPoint) -> PasteOutcome {
        self.store.paste_clipboard(step)
    }
    fn duplicate_selection(
        &mut self,
        nodes: &[NodeId],
        offset: CanvasPoint,
    ) -> Option<(Vec<NodeId>, Vec<EdgeId>)> {
        self.store.duplicate_selection(nodes, offset)
    }
}

/// Applies the geometry and branch commands carried by a Study drop within its payload edit.
pub(super) fn apply_layout_and_branch_changes(
    tx: &mut StudyTransaction<'_>,
    changes: &[GraphChange],
) -> Result<(), StoreError> {
    for change in changes {
        match change {
            GraphChange::MoveNodes(moves) => {
                tx.move_nodes(moves.iter().copied())?;
            }
            GraphChange::ResizeNode { node, sizing } => {
                tx.resize_node(*node, *sizing)?;
            }
            GraphChange::SetEdgeRoute {
                edge,
                route,
                waypoints,
            } => {
                tx.set_edge_route(*edge, *route, waypoints.clone())?;
            }
            GraphChange::SetContainer { node, container } => {
                tx.set_container(*node, *container)?;
            }
            GraphChange::ReparentBranch {
                node,
                parent,
                sibling_order,
                side,
            } => {
                tx.reparent_branch(*node, *parent, *sibling_order, *side)?;
            }
            GraphChange::ReorderSiblings {
                parent,
                ordered_nodes,
            } => {
                tx.reorder_siblings(*parent, ordered_nodes.clone())?;
            }
            _ => return Err(StoreError::InvalidGeometry),
        }
    }
    Ok(())
}

pub(super) fn sync_structural_edges(tx: &mut StudyTransaction<'_>) -> Result<(), StoreError> {
    let graph = tx.graph();
    let mut missing: BTreeSet<_> = graph
        .nodes
        .values()
        .filter_map(|node| Some((node.branch_parent?, node.id)))
        .collect();
    let obsolete: Vec<_> = graph
        .edges
        .values()
        .filter(|edge| edge.kind == EdgeKind::Structural)
        .filter_map(|edge| (!missing.remove(&(edge.source, edge.target))).then_some(edge.id))
        .collect();
    for edge in obsolete {
        tx.disconnect(edge)?;
    }
    for (parent, child) in missing {
        let (edge, _) = tx.connect_with_data(
            ConnectionEndpoint::floating(parent),
            ConnectionEndpoint::floating(child),
            EdgeKind::Structural,
            String::new(),
        )?;
        tx.set_edge_route(edge, EdgeRoute::mindmap_branch(), None)?;
    }
    Ok(())
}

fn merge_card(
    tx: &mut StudyTransaction<'_>,
    source: NodeId,
    target: NodeId,
) -> Result<(), StoreError> {
    let graph = tx.graph();
    let card = graph
        .nodes
        .get(&source)
        .ok_or(StoreError::MissingNode(source))?
        .data
        .clone();
    let mut next_order = graph
        .nodes
        .values()
        .filter(|node| node.branch_parent == Some(target))
        .map(|node| node.sibling_order)
        .max()
        .map_or(0, |order| order.saturating_add(1));
    let mut children: Vec<_> = graph
        .nodes
        .values()
        .filter(|node| node.branch_parent == Some(source))
        .map(|node| (node.sibling_order, node.id, node.branch_side))
        .collect();
    children.sort_by_key(|&(order, id, _)| (order, id));
    let links: Vec<_> = graph
        .edges
        .values()
        .filter(|edge| edge.kind != EdgeKind::Structural)
        .flat_map(|edge| {
            [
                (edge.source, edge.source_anchor, EdgeEndpoint::Source),
                (edge.target, edge.target_anchor, EdgeEndpoint::Target),
            ]
            .into_iter()
            .filter_map(|(node, anchor, endpoint)| {
                (node == source).then_some((edge.id, anchor, endpoint))
            })
        })
        .collect();
    for (_, child, side) in children {
        tx.reparent_branch(child, Some(target), next_order, Some(side))?;
        next_order = next_order.saturating_add(1);
    }
    for (edge, anchor, endpoint) in links {
        let anchor = if anchor.port_id().is_some() {
            EdgeAnchor::default()
        } else {
            anchor
        };
        let replaced = tx.reconnect(edge, endpoint, ConnectionEndpoint::new(target, anchor))?;
        if let Some(&existing_edge) = replaced.first() {
            return Err(StoreError::SpliceWouldReplaceEdge { existing_edge });
        }
    }
    tx.update_node_data(target, |merged| {
        if !merged.excerpt.is_empty() {
            merged.excerpt.push_str("\n\n");
        }
        merged.excerpt.push_str(&card.title);
        for text in [&card.citation, &card.excerpt] {
            if !text.is_empty() {
                merged.excerpt.push('\n');
                merged.excerpt.push_str(text);
            }
        }
        for tag in card.tags {
            if !merged.tags.contains(&tag) {
                merged.tags.push(tag);
            }
        }
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use egui::{Event, Modifiers, PointerButton, Pos2, RawInput, Rect, Sense, pos2, vec2};
    use jellyflow::{BranchSide, CanvasProfile, CanvasSize, DropMergeMode, Edge, Node};
    use jellyflow_egui::{
        FlowCanvasCallbacks, FlowCanvasResponse, FlowCanvasState, NodeRenderContext,
    };

    use super::*;
    use crate::study::{StudyAccent, study_geometry};

    #[test]
    fn internal_drops_commit_payload_and_structural_links_in_one_undo() {
        let card = |title: &str, x, y| {
            Node::new(
                "card",
                CanvasPoint::new(x, y),
                StudyCard {
                    title: title.to_owned(),
                    citation: String::new(),
                    excerpt: String::new(),
                    tags: Vec::new(),
                    accent: StudyAccent::Indigo,
                    is_frame: false,
                },
            )
            .with_fixed_size(CanvasSize::new(140.0, 100.0))
        };
        for (destination, mods) in [
            (pos2(413.0, 190.0), Modifiers::NONE),
            (pos2(650.0, 146.0), Modifiers::NONE),
            (pos2(320.0, 190.0), Modifiers::ALT),
        ] {
            let mut graph = StudyGraph::new();
            let root = graph.add_node(card("Root", 250.0, 140.0));
            let sibling = graph.add_node(
                card("Branch", 580.0, 140.0)
                    .with_branch_parent(root, 0)
                    .with_branch_side(BranchSide::Right),
            );
            let source_pos = CanvasPoint::new(85.0, 330.0);
            let source = graph.add_node(card("Title only", source_pos.x, source_pos.y));
            let child = graph.add_node(card("Child", 275.0, 330.0).with_branch_parent(source, 0));
            let free_pos = CanvasPoint::new(700.0, 365.0);
            let free = graph.add_node(card("Freeform", free_pos.x, free_pos.y));
            let root_edge =
                graph.add_edge(Edge::between_nodes(root, sibling).with_kind(EdgeKind::Structural));
            let source_edge =
                graph.add_edge(Edge::between_nodes(source, child).with_kind(EdgeKind::Structural));
            let mut reference = Edge::between_nodes(source, free).with_kind(EdgeKind::Reference);
            reference.data = "Citation link".to_owned();
            let reference = graph.add_edge(reference);

            let mut store = StudyStore::new(graph);
            let mut profile = CanvasProfile::spatial_hypertext();
            profile.drop.merge_mode = DropMergeMode::AltOnly;
            profile.drop.enable_sibling_reorder = true;
            let mut canvas = FlowCanvasState::new(profile);
            let ctx = egui::Context::default();
            let mut step = |time, events| {
                let mut response: Option<FlowCanvasResponse> = None;
                let raw = RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(950.0, 620.0))),
                    time: Some(time),
                    events,
                    ..RawInput::default()
                };
                let mut output = ctx.run_ui(raw, |ui| {
                    let geometry = study_geometry(store.graph(), Some(canvas.engine.view()));
                    let mut target =
                        StudyCanvasTarget::new(&mut store, StudyLayoutMode::Right, Some(geometry));
                    let mut mount =
                        |ui: &mut egui::Ui,
                         _: &StudyCanvasTarget<'_>,
                         node: &mut NodeRenderContext<'_>| {
                            ui.allocate_exact_size(node.rect.size(), Sense::hover());
                        };
                    let mut drop_hook = prepare_drop;
                    let mut callbacks = FlowCanvasCallbacks::new(&mut mount);
                    callbacks.before_drop = Some(&mut drop_hook);
                    response = Some(canvas.show(ui, &mut target, &mut callbacks));
                });
                output.textures_delta.clear();
                response.unwrap()
            };
            let button = |pos, pressed| Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: mods,
            };
            let start = pos2(150.0, 375.0);
            step(0.0, Vec::new());
            step(0.1, vec![Event::PointerMoved(start), button(start, true)]);
            step(0.2, vec![Event::PointerMoved(destination)]);
            let outcome = step(0.3, vec![button(destination, false)]);
            assert!(outcome.changed, "{:?}", outcome.events);
            let committed = outcome
                .events
                .iter()
                .find_map(|event| match event {
                    CanvasEvent::DropCommitted { preview, .. } => Some(preview.intent),
                    _ => None,
                })
                .expect("an internal drop should commit");
            let graph = store.graph();
            assert!(graph.edges.contains_key(&root_edge));
            assert_eq!(graph.nodes[&free].pos, free_pos);
            if mods.alt {
                assert_eq!(committed, DropIntent::MergeInto { target: root });
                assert!(!graph.nodes.contains_key(&source));
                assert_eq!(graph.nodes[&root].data.excerpt, "Title only");
                assert_eq!(graph.nodes[&child].branch_parent, Some(root));
                assert!(!graph.edges.contains_key(&source_edge));
                assert_eq!(graph.edges[&reference].source, root);
                assert!(graph.edges.values().any(|e| e.kind == EdgeKind::Structural
                    && e.source == root
                    && e.target == child));
            } else {
                if destination.x < 450.0 {
                    assert_eq!(
                        committed,
                        DropIntent::AsChild {
                            parent: root,
                            side: BranchSide::Right
                        }
                    );
                } else {
                    assert!(
                        matches!(committed, DropIntent::InsertSibling { parent: Some(parent), .. } if parent == root)
                    );
                    assert!(
                        graph.nodes[&source].sibling_order < graph.nodes[&sibling].sibling_order
                    );
                }
                assert_eq!(graph.nodes[&source].branch_parent, Some(root));
                assert!(graph.edges.values().any(|e| e.kind == EdgeKind::Structural
                    && e.source == root
                    && e.target == source));
                assert_eq!(graph.edges[&reference].source, source);
            }
            let link = &graph.edges[&reference];
            assert_eq!(
                (link.target, link.kind, link.data.as_str()),
                (free, EdgeKind::Reference, "Citation link")
            );
            assert!(store.undo());
            let original = store.graph();
            assert_eq!(original.edges.len(), 3);
            assert!(original.edges.contains_key(&source_edge));
            assert_eq!(original.edges[&reference].source, source);
            assert_eq!(original.nodes[&source].pos, source_pos);
            assert_eq!(original.nodes[&source].branch_parent, None);
            assert_eq!(original.nodes[&child].branch_parent, Some(source));
            assert_eq!(original.nodes[&root].data.excerpt, "");
            assert!(!store.undo());
        }
    }
}
