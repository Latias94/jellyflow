use jellyflow::{
    CanvasPoint, CanvasSize, DropCommitOutcome, DropIntent, DropRequest, GraphSource,
    GraphTransaction, MergeTopologyOptions, NodeSizing,
};
use jellyflow_layout::{LayoutGeometry, LayoutScratch};
use jellyflow_mindmap::{MindmapError, MindmapPolicy, handle_mindmap_drop};

use super::{StudyCard, StudyStore};

pub(super) const EXCERPT: &str = "study-card";

pub(super) fn commit_drop(
    store: &mut StudyStore,
    policy: &MindmapPolicy,
    geometry: &LayoutGeometry,
    mut request: DropRequest,
    note_number: u32,
    note_size: CanvasSize,
) -> DropCommitOutcome {
    if let Some(payload) = &request.external_payload_id {
        if payload != EXCERPT {
            return DropCommitOutcome::Unhandled;
        }
        if let DropIntent::Canvas { pos } = &mut request.preview.intent {
            *pos = *pos - CanvasPoint::new(note_size.width * 0.5, note_size.height * 0.5);
        }
    }
    let frame_pos = if request.external_payload_id.is_some()
        && let DropIntent::InsideContainer { container } = request.preview.intent
    {
        let mut last = None;
        store.for_each_container_child(container, &mut |id| {
            let node = &store.graph().nodes[&id];
            let width = node
                .sizing
                .width
                .fixed_value()
                .or_else(|| geometry.node_sizes.get(&id).map(|size| size.width))
                .unwrap_or(policy.default_card_size.width);
            let next = CanvasPoint::new(node.pos.x + width + 24.0, node.pos.y);
            if last.is_none_or(|p: CanvasPoint| p.x < next.x) {
                last = Some(next);
            }
        });
        last.or_else(|| {
            store
                .node(container)
                .map(|frame| frame.pos + CanvasPoint::new(24.0, 42.0))
        })
    } else {
        None
    };
    handle_mindmap_drop(
        store,
        policy,
        geometry,
        &mut LayoutScratch::default(),
        request,
        |tx, request| merge_card(tx, request, note_number),
        |_| {
            let mut node = StudyCard::excerpt(note_number);
            if let Some(pos) = frame_pos {
                node.pos = pos;
                node.sizing = NodeSizing::fixed_width(215.0);
            }
            Some(node)
        },
    )
}

fn merge_card(
    tx: &mut GraphTransaction<'_, StudyCard, String, ()>,
    request: &DropRequest,
    note_number: u32,
) -> Result<(), MindmapError> {
    let DropIntent::MergeInto { target } = request.preview.intent else {
        return Err(MindmapError::Invalid("Expected a merge target."));
    };
    let card = |id| {
        tx.graph()
            .nodes
            .get(&id)
            .filter(|node| !node.is_container && !node.data.is_frame)
            .ok_or(MindmapError::Invalid("Merge requires study cards."))
    };
    card(target)?;
    let incoming = if request.external_payload_id.is_some() {
        StudyCard::excerpt(note_number).data
    } else {
        let [source] = request.drag_roots.as_slice() else {
            return Err(MindmapError::Invalid("Select one card to merge."));
        };
        let data = card(*source)?.data.clone();
        tx.merge_node_topology(*source, target, MergeTopologyOptions::default())?;
        data
    };
    tx.update_node_data(target, |merged| {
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
    })?;
    Ok(())
}
