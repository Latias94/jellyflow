use jellyflow::{
    CanvasPoint, CanvasSize, ChangeBatch, CommitError, DropCommitOutcome, DropIntent, DropRequest,
    GraphSource, MergeTopologyOptions, Node, NodeId, NodeSizing,
};
use jellyflow_layout::{LayoutGeometry, LayoutScratch};
use jellyflow_mindmap::{
    MindmapCommand, MindmapError, MindmapPolicy, handle_mindmap_drop, plan_mindmap_command,
};

use super::{StudyCard, StudyStore};

pub(super) const EXCERPT: &str = "study-card";

pub(super) fn commit_drop(
    store: &mut StudyStore,
    policy: &MindmapPolicy,
    geometry: &LayoutGeometry,
    mut request: DropRequest,
    note_number: u32,
    note_size: CanvasSize,
    measure: impl FnOnce(&StudyStore, &Node<StudyCard>) -> CanvasSize,
) -> DropCommitOutcome {
    if let Some(payload) = &request.external_payload_id {
        if payload != EXCERPT {
            return DropCommitOutcome::Unhandled;
        }
        if let DropIntent::Canvas { pos } = &mut request.preview.intent {
            *pos = *pos - CanvasPoint::new(note_size.width * 0.5, note_size.height * 0.5);
        }
    }
    if let Err(error) = request.default_batch.validate(store) {
        return DropCommitOutcome::Rejected(error);
    }
    if request.external_payload_id.is_some()
        && let DropIntent::InsideContainer { container } = request.preview.intent
    {
        return append_excerpt_to_frame(store, policy, geometry, request, container, note_number);
    }
    if let DropIntent::AttachToEdge {
        edge,
        label_slot,
        position,
        ..
    } = request.preview.intent
    {
        let reject = || {
            DropCommitOutcome::Rejected(CommitError::Validation(
                "Choose one card and a live relation.".into(),
            ))
        };
        let Some(relation) = store.edge(edge) else {
            return reject();
        };
        if label_slot.is_some_and(|slot| {
            relation
                .label_at(slot)
                .is_none_or(|(text, _)| text.trim().is_empty())
        }) {
            return reject();
        }
        let (card, title) = if request.external_payload_id.is_some() {
            (None, StudyCard::excerpt(note_number).data.title)
        } else if let [id] = request.drag_roots.as_slice()
            && let Some(n) = store.graph().nodes.get(id)
            && !n.is_container
            && !n.data.is_frame
        {
            (Some(*id), n.data.title.clone())
        } else {
            return reject();
        };
        let attachment = super::Attachment {
            slot: label_slot,
            position,
            card,
            title,
        };
        return match store.try_transaction_receipt::<jellyflow::StoreError>(|tx| {
            tx.update_edge_data(edge, |data| data.attachments.push(attachment))?;
            Ok(())
        }) {
            Ok(outcome) => DropCommitOutcome::from_apply(outcome, true),
            Err(error) => DropCommitOutcome::Rejected(error.into()),
        };
    }
    let mut measured;
    let mut merged = None;
    let geometry = if let DropIntent::MergeInto { target } = request.preview.intent {
        let card = |id| {
            store
                .graph()
                .nodes
                .get(&id)
                .filter(|n| !n.is_container && !n.data.is_frame)
        };
        let incoming = if request.external_payload_id.is_some() {
            Some(StudyCard::excerpt(note_number).data)
        } else if let [source] = request.drag_roots.as_slice() {
            card(*source).map(|n| n.data.clone())
        } else {
            None
        };
        let (Some(mut node), Some(incoming)) = (card(target).cloned(), incoming) else {
            return DropCommitOutcome::Rejected(CommitError::Validation(
                "Select one study card to merge into another.".into(),
            ));
        };
        let topic = node.kind == "topic";
        if topic {
            node.data.title.push_str(" · ");
            node.data.title.push_str(&incoming.title);
        } else {
            merge_card(&mut node.data, incoming);
        }
        let size = measure(store, &node);
        measured = geometry.clone();
        measured.node_sizes.insert(target, size);
        merged = Some((target, node.data, topic.then_some(size)));
        &measured
    } else {
        geometry
    };
    let root_pos = if request.external_payload_id.is_some() {
        jellyflow_mindmap::root_drop_position(
            store,
            &request.preview,
            geometry,
            policy.default_card_size,
            note_size,
            policy.spacing.nodesep,
        )
    } else {
        None
    };
    handle_mindmap_drop(
        store,
        policy,
        geometry,
        &mut LayoutScratch::default(),
        request,
        |tx, request| {
            let (target, data, resize) =
                merged.ok_or(MindmapError::Invalid("Expected a merge target."))?;
            if request.external_payload_id.is_none() {
                tx.merge_node_topology(
                    request.drag_roots[0],
                    target,
                    MergeTopologyOptions::default(),
                )?;
            }
            if let Some(size) = resize {
                tx.resize_node(target, NodeSizing::fixed_size(size))?;
            }
            tx.update_node_data(target, |card| *card = data)?;
            Ok(())
        },
        |_| {
            let mut node = StudyCard::excerpt(note_number);
            if let Some(pos) = root_pos {
                node.pos = pos;
            }
            Some(node)
        },
    )
}

fn append_excerpt_to_frame(
    store: &mut StudyStore,
    policy: &MindmapPolicy,
    geometry: &LayoutGeometry,
    mut request: DropRequest,
    container: NodeId,
    note_number: u32,
) -> DropCommitOutcome {
    let Some(frame) = store.node(container).filter(|node| node.is_container) else {
        return DropCommitOutcome::Rejected(CommitError::Validation("Choose a live frame.".into()));
    };
    let mut next_slot = None;
    store.for_each_container_child(container, &mut |id| {
        let Some(node) = store.node(id) else {
            return;
        };
        let width = node
            .sizing
            .resolve(
                geometry.node_sizes.get(&id).copied(),
                policy.default_card_size,
            )
            .width;
        let next = CanvasPoint::new(node.pos.x + width + 24.0, node.pos.y);
        if next_slot.is_none_or(|slot: CanvasPoint| slot.x < next.x) {
            next_slot = Some(next);
        }
    });
    let mut node = StudyCard::excerpt(note_number).with_sizing(NodeSizing::fixed_width(215.0));
    node.pos = next_slot.unwrap_or_else(|| frame.pos + CanvasPoint::new(24.0, 42.0));
    request.drag_roots = vec![node.id];
    request.drag_delta = CanvasPoint::default();
    // The caller validated the stamps. The transaction applies the remaining edits with the frame fit.
    request.default_batch = ChangeBatch::new(request.default_batch.changes);
    let result = store.try_transaction_receipt(|tx| {
        tx.add_node_with_ports(node, [])?;
        let plan = plan_mindmap_command(
            &tx.as_source(),
            policy,
            geometry,
            &mut LayoutScratch::default(),
            &MindmapCommand::Drop(request),
        )?;
        tx.apply_changes(&plan.changes)?;
        Ok::<_, MindmapError>(())
    });
    match result {
        Ok(outcome) => DropCommitOutcome::from_apply(outcome, true),
        Err(MindmapError::Commit(error)) => DropCommitOutcome::Rejected(error),
        Err(MindmapError::Store(error)) => DropCommitOutcome::Rejected(error.into()),
        Err(error) => DropCommitOutcome::Rejected(CommitError::Validation(error.to_string())),
    }
}

fn merge_card(merged: &mut StudyCard, incoming: StudyCard) {
    if !merged.excerpt.is_empty() {
        merged.excerpt.push_str("\n\n");
    }
    merged.excerpt.push_str(&incoming.title);
    for text in [&incoming.citation, &incoming.excerpt] {
        if !text.is_empty() {
            merged.excerpt.push('\n');
            merged.excerpt.push_str(text);
        }
    }
    for tag in incoming.tags {
        if !merged.tags.contains(&tag) {
            merged.tags.push(tag);
        }
    }
}
