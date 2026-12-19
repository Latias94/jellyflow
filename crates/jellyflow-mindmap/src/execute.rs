use crate::{
    MindmapCommand, MindmapError, MindmapPlan, MindmapPolicy, PendingNodeSpec,
    planner::{document_sizes, finish, prepare},
};
use jellyflow::{
    ApplyOutcome, CanvasPoint, CommitError, DropCommitOutcome, DropIntent, DropRequest,
    GraphSource, GraphStore, GraphTransaction, Node,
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
    mut make_node: FNode,
) -> Result<ApplyOutcome, MindmapError>
where
    FNode: FnMut(&PendingNodeSpec) -> Node<N>,
{
    let (_, plan) = prepare(store, policy, geometry, scratch, command)?;
    store.try_transaction_receipt(|tx| {
        for p in &plan.create_nodes {
            let mut node = make_node(&p.spec);
            node.id = p.spec.id;
            node.hidden = false;
            node.is_container = false;
            node.origin = p.spec.origin;
            node.sizing = p.spec.sizing;
            node.container = p.spec.container;
            node.pos = p.pos;
            // The plan attaches new siblings after detaching affected ranges.
            node.branch_parent = None;
            node.branch_connector = p.branch_connector;
            node.branch_summary.clone_from(&p.branch_summary);
            node.sibling_order = p.sibling_order;
            node.branch_side = p.branch_side;
            node.branch_side_locked = p.branch_side_locked;
            node.branch_layout = None;
            node.branch_offset = CanvasPoint::default();
            tx.add_node_with_ports(node, [])?;
        }
        commit(tx, policy, geometry, scratch, command, plan)
    })
}

fn commit<N: Clone, E: Clone + Default, P: Clone>(
    tx: &mut GraphTransaction<'_, N, E, P>,
    policy: &MindmapPolicy,
    geometry: &LayoutGeometry,
    scratch: &mut LayoutScratch,
    command: &MindmapCommand,
    mut plan: MindmapPlan,
) -> Result<(), MindmapError> {
    tx.apply_changes(&plan.changes)?;
    plan.changes.clear();
    finish(
        &tx.as_source(),
        policy,
        document_sizes(geometry),
        scratch,
        command,
        &mut plan,
    )?;
    tx.apply_changes(&plan.changes)?;
    Ok(())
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
            let (_, plan) = prepare(&tx.as_source(), policy, geometry, scratch, &command)?;
            commit(tx, policy, geometry, scratch, &command, plan)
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
        request.drag_roots = vec![node.id];
        request.drag_delta = CanvasPoint::default();
        // The store already checked both stamps. The transaction has no
        // revisions, but still needs the container edits from the drop.
        request.default_batch.expected_topology_rev = None;
        request.default_batch.expected_geometry_rev = None;
        store.try_transaction_receipt(|tx| {
            tx.add_node_with_ports(node, [])?;
            let command = MindmapCommand::Drop(request);
            let (_, plan) = prepare(&tx.as_source(), policy, geometry, scratch, &command)?;
            commit(tx, policy, geometry, scratch, &command, plan)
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
