use crate::{
    MindmapCommand, MindmapError, MindmapPlan, MindmapPolicy, PendingNodeSpec, plan_mindmap_command,
};
use jellyflow::{
    ApplyOutcome, CanvasPoint, CommitError, DropCommitOutcome, DropIntent, DropRequest,
    GraphSource, GraphStore, GraphTransaction, Node, node_bounds_checked,
};
use jellyflow_layout::{LayoutGeometry, LayoutScratch};

/// Commit one command and one undo entry. The factory supplies the kind and payload.
/// Validation of revision stamps happens against the store before opening its unversioned view.
pub fn apply_mindmap_command<N: Clone, E: Clone + Default, P: Clone, FNode>(
    store: &mut GraphStore<N, E, P>,
    policy: &MindmapPolicy,
    geometry: &LayoutGeometry,
    scratch: &mut LayoutScratch,
    command: &MindmapCommand,
    make_node: FNode,
) -> Result<ApplyOutcome, MindmapError>
where
    FNode: FnMut(&PendingNodeSpec) -> Node<N>,
{
    apply_mindmap_command_with_plan(store, policy, geometry, scratch, command, make_node)
        .map(|(_, outcome)| outcome)
}

/// Plan once and return the exact edit committed with its selection and editing hints.
pub fn apply_mindmap_command_with_plan<N: Clone, E: Clone + Default, P: Clone, FNode>(
    store: &mut GraphStore<N, E, P>,
    policy: &MindmapPolicy,
    geometry: &LayoutGeometry,
    scratch: &mut LayoutScratch,
    command: &MindmapCommand,
    make_node: FNode,
) -> Result<(MindmapPlan, ApplyOutcome), MindmapError>
where
    FNode: FnMut(&PendingNodeSpec) -> Node<N>,
{
    let (plan, nodes) =
        crate::planner::plan_with_factory(store, policy, geometry, scratch, command, make_node)?;
    let outcome = store.try_transaction_receipt(|tx| -> Result<(), MindmapError> {
        for (p, mut node) in plan.create_nodes.iter().zip(nodes) {
            node.id = p.spec.id;
            node.hidden = false;
            node.collapsed = p.spec.collapsed;
            node.extent = p.spec.extent;
            node.expand_container = p.spec.expand_container;
            node.is_container = false;
            node.origin = p.spec.origin;
            node.sizing = p.spec.sizing;
            node.container = p.spec.container;
            node.pos = p.pos;
            node.branch_parent = p.branch_parent;
            node.branch_connector = p.branch_connector;
            node.branch_summary.clone_from(&p.branch_summary);
            node.sibling_order = p.sibling_order;
            node.branch_side = p.branch_side;
            node.branch_side_locked = p.branch_side_locked;
            node.branch_layout = None;
            node.branch_offset = CanvasPoint::default();
            tx.add_node_with_ports(node, [])?;
        }
        tx.apply_changes(&plan.changes)?;
        Ok(())
    })?;
    Ok((plan, outcome))
}

/// Adapter callback. A merge handler owns its domain mutation inside the same transaction.
/// Return None from the external factory to let the host handle an unknown payload.
pub fn handle_mindmap_drop<N: Clone, E: Clone + Default, P: Clone, FMerge, FExternal>(
    store: &mut GraphStore<N, E, P>,
    policy: &MindmapPolicy,
    geometry: &LayoutGeometry,
    scratch: &mut LayoutScratch,
    mut request: DropRequest,
    merge: FMerge,
    external: FExternal,
) -> DropCommitOutcome
where
    FMerge: FnOnce(&mut GraphTransaction<'_, N, E, P>, &DropRequest) -> Result<(), MindmapError>,
    FExternal: FnOnce(&DropRequest) -> Option<Node<N>>,
{
    if matches!(request.preview.intent, DropIntent::AttachToEdge { .. }) {
        return DropCommitOutcome::Unhandled;
    }
    if let Err(error) = request.default_batch.validate(store) {
        return DropCommitOutcome::Rejected(error);
    }
    let outcome = if let DropIntent::MergeInto { target } = request.preview.intent {
        store.try_transaction_receipt(|tx| {
            let mut changed_nodes = vec![target];
            for &id in &request.drag_roots {
                if let Some(parent) = tx.as_source().node(id).and_then(|n| n.hierarchy_parent()) {
                    changed_nodes.push(parent);
                }
            }
            merge(tx, &request)?;
            changed_nodes.retain(|&id| id == target || tx.as_source().node(id).is_some());
            let command = MindmapCommand::ReflowOnSizeChange {
                changed_nodes,
                anchor: None,
            };
            let plan = plan_mindmap_command(&tx.as_source(), policy, geometry, scratch, &command)?;
            tx.apply_changes(&plan.changes)?;
            Ok::<_, MindmapError>(())
        })
    } else if matches!(request.preview.intent, DropIntent::SpliceEdge { .. }) {
        return DropCommitOutcome::Unhandled;
    } else if request.external_payload_id.is_some() {
        let Some(mut node) = external(&request) else {
            return DropCommitOutcome::Unhandled;
        };
        if let DropIntent::Canvas { pos } | DropIntent::DetachBranch { pos } =
            request.preview.intent
        {
            node.pos = pos;
        }
        if let DropIntent::InsideContainer { container } = request.preview.intent
            && let Some(frame) = store.node(container)
        {
            let size = frame.sizing.resolve(
                geometry.node_sizes.get(&container).copied(),
                policy.default_card_size,
            );
            let Some(rect) = (!geometry.is_container_collapsed(&frame))
                .then_some(request.preview.target_rect)
                .flatten()
                .filter(|r| r.is_positive_finite())
                .or_else(|| node_bounds_checked(frame.pos, size, frame.origin))
            else {
                return DropCommitOutcome::Rejected(jellyflow::StoreError::InvalidGeometry.into());
            };
            let card = node.sizing.resolve(
                geometry.node_sizes.get(&node.id).copied(),
                policy.default_card_size,
            );
            if !card.is_positive_finite() {
                return DropCommitOutcome::Rejected(jellyflow::StoreError::InvalidGeometry.into());
            }
            let (origin_x, origin_y) = jellyflow::model::normalized_origin(node.origin);
            let release = request
                .drop_canvas_pos
                .filter(|&pos| rect.contains_point(pos));
            node.pos = CanvasPoint::new(
                clamped_drop_axis(
                    rect.left(),
                    rect.size.width,
                    card.width,
                    origin_x,
                    release.map(|p| p.x),
                ),
                clamped_drop_axis(
                    rect.top(),
                    rect.size.height,
                    card.height,
                    origin_y,
                    release.map(|p| p.y),
                ),
            );
        }
        request.drag_roots = vec![node.id];
        request.drag_delta = CanvasPoint::default();
        // The store already validated all revision stamps. The transaction has no
        // revisions, but still needs the container edits from the drop.
        request.default_batch.expected_topology_rev = None;
        request.default_batch.expected_geometry_rev = None;
        request.default_batch.expected_content_rev = None;
        store.try_transaction_receipt(|tx| {
            tx.add_node_with_ports(node, [])?;
            let command = MindmapCommand::Drop(request);
            let plan = plan_mindmap_command(&tx.as_source(), policy, geometry, scratch, &command)?;
            tx.apply_changes(&plan.changes)?;
            Ok::<_, MindmapError>(())
        })
    } else {
        apply_mindmap_command(
            store,
            policy,
            geometry,
            scratch,
            &MindmapCommand::Drop(request),
            |_| unreachable!(),
        )
    };
    match outcome {
        Ok(ApplyOutcome::Applied(receipt)) => DropCommitOutcome::Committed {
            receipt,
            semantic_completed: true,
        },
        Ok(ApplyOutcome::Rejected(e)) | Err(MindmapError::Commit(e)) => {
            DropCommitOutcome::Rejected(e)
        }
        Err(MindmapError::Store(e)) => DropCommitOutcome::Rejected(e.into()),
        Err(e) => DropCommitOutcome::Rejected(CommitError::Validation(e.to_string())),
        _ => DropCommitOutcome::Noop,
    }
}

fn clamped_drop_axis(start: f32, span: f32, size: f32, origin: f32, release: Option<f32>) -> f32 {
    let card = f64::from(size.min(span));
    let min = f64::from(start) + card * f64::from(origin);
    let max = min + (f64::from(span) - card);
    let anchor = release.map_or(min.midpoint(max), |pos| f64::from(pos).clamp(min, max));
    let rounded = anchor as f32;
    // At a clamped edge, round into the available band when it contains a
    // representable anchor. The final rectangle check runs after frame fitting.
    let inward = if f64::from(rounded) < min {
        rounded.next_up()
    } else if f64::from(rounded) > max {
        rounded.next_down()
    } else {
        rounded
    };
    if (min..=max).contains(&f64::from(inward)) {
        inward
    } else {
        rounded
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jellyflow::{CanvasRect, CanvasSize, ChangeBatch, DropPreview, Graph};

    #[test]
    fn external_drop_onto_collapsed_container_clamps_to_expanded_bounds() {
        let mut graph: Graph = Graph::new();
        let frame = graph.add_node(
            Node::container_frame(
                "frame",
                CanvasRect::new(
                    CanvasPoint::new(100.0, 100.0),
                    CanvasSize::new(300.0, 220.0),
                ),
                (),
            )
            .with_container_collapsed(true),
        );
        let mut store = GraphStore::new(graph);
        let policy = MindmapPolicy::default();
        let mut geometry = LayoutGeometry::default()
            .with_collapsed_containers([(frame, CanvasSize::new(140.0, 36.0))]);
        geometry.default_node_size = CanvasSize::new(120.0, 60.0);
        let mut scratch = LayoutScratch::default();
        let preview = DropPreview::new(
            DropIntent::InsideContainer { container: frame },
            Some(frame),
            Some(CanvasRect::new(
                CanvasPoint::new(100.0, 100.0),
                CanvasSize::new(140.0, 36.0),
            )),
        );
        let mut request = DropRequest::new(
            preview,
            Vec::new(),
            Vec::new(),
            CanvasPoint::default(),
            CanvasPoint::default(),
            Some("clip-1".into()),
            ChangeBatch::default(),
        );
        request.drop_canvas_pos = Some(CanvasPoint::new(120.0, 118.0));

        let outcome = handle_mindmap_drop(
            &mut store,
            &policy,
            &geometry,
            &mut scratch,
            request,
            |_, _| Ok(()),
            |_| {
                Some(
                    Node::new("dropped", CanvasPoint::default(), ())
                        .with_fixed_size(CanvasSize::new(100.0, 80.0))
                        .with_origin((0.5, 0.5)),
                )
            },
        );
        assert!(
            matches!(
                outcome,
                DropCommitOutcome::Committed {
                    semantic_completed: true,
                    ..
                }
            ),
            "{outcome:?}"
        );
        let dropped = store
            .graph()
            .nodes
            .values()
            .find(|node| node.id != frame)
            .unwrap();
        assert_eq!(dropped.container, Some(frame));
        let bounds =
            node_bounds_checked(dropped.pos, CanvasSize::new(100.0, 80.0), dropped.origin).unwrap();
        let expanded = CanvasRect::new(
            CanvasPoint::new(100.0, 100.0),
            CanvasSize::new(300.0, 220.0),
        );
        assert!(
            expanded.contains_rect(bounds),
            "{bounds:?} outside {expanded:?}"
        );
    }
}
