use crate::ids::{EdgeId, NodeId, PortId};
use crate::interaction::{DropCommitOutcome, DropIntent, DropRequest};
use crate::model::{EdgeAnchor, PortDirection};
use crate::policy::{ConnectionDecision, ConnectionEndpoint, ConnectionMode, evaluate_connection};

use super::{ApplyOutcome, CommitError, GraphChange, GraphCommandTarget, GraphSource};

/// Resolves input and output ports for splicing a node into a typed port-to-port edge.
/// The compatibility callback receives an output port followed by an input port for each
/// proposed connection. The original edge is ignored when checking available capacity.
///
/// Chooses the lowest valid ID in each direction, independent of traversal order. The transaction
/// still validates the combined topology and custom connection rules at commit time.
#[must_use]
pub fn resolve_splice_ports<S: GraphSource + ?Sized>(
    source: &S,
    edge: EdgeId,
    node: NodeId,
    compatible: impl Fn(PortId, PortId) -> bool,
) -> Option<(PortId, PortId)> {
    let edge_facts = source.edge(edge)?;
    if edge_facts.source == node || edge_facts.target == node {
        return None;
    }
    source.node(node)?;
    let source_port = edge_facts.source_anchor.port_id()?;
    let target_port = edge_facts.target_anchor.port_id()?;
    let policy = source
        .policy()
        .with_connection_mode(ConnectionMode::Strict)
        .with_replace_on_single_capacity(false);

    let mut inputs = Vec::new();
    let mut outputs = Vec::new();
    source.for_each_node_port(node, &mut |port| {
        if port.node != node {
            return;
        }
        match port.direction {
            PortDirection::In => inputs.push(port.id),
            PortDirection::Out => outputs.push(port.id),
        }
    });
    inputs.sort_unstable();
    outputs.sort_unstable();

    let can_connect = |(from_node, out), (to_node, input)| {
        let from = ConnectionEndpoint::port(from_node, out);
        let to = ConnectionEndpoint::port(to_node, input);
        matches!(
            evaluate_connection(source, &policy, from, to, edge_facts.kind, Some(edge), None),
            ConnectionDecision::Allowed { source, target, .. } if source == from && target == to
        ) && compatible(out, input)
    };
    let input = inputs
        .into_iter()
        .find(|&input| can_connect((edge_facts.source, source_port), (node, input)))?;
    let output = outputs
        .into_iter()
        .find(|&output| can_connect((node, output), (edge_facts.target, target_port)))?;
    Some((input, output))
}

/// Builds a splice change for an existing node, with replacement of other edges disabled.
/// Append it to the stamped drop batch to apply the move and splice together.
#[must_use]
pub fn build_splice_changes<S: GraphSource + ?Sized>(
    source: &S,
    edge: EdgeId,
    node: NodeId,
    compatible: impl Fn(PortId, PortId) -> bool,
) -> Option<Vec<GraphChange>> {
    let (input, output) = resolve_splice_ports(source, edge, node, compatible)?;
    Some(vec![GraphChange::SpliceNodeOntoEdge {
        edge,
        node,
        in_anchor: EdgeAnchor::port(input),
        out_anchor: EdgeAnchor::port(output),
        allow_replace_existing: false,
    }])
}

/// Commits an internal node splice with the request's default changes as one atomic batch.
/// Returns unhandled for external payloads and other drop intents. The callback can read domain
/// port data from the target and receives the output and input ID of each proposed connection.
#[must_use]
pub fn commit_splice_drop<T: GraphCommandTarget + ?Sized>(
    target: &mut T,
    request: DropRequest,
    compatible: impl Fn(&T, PortId, PortId) -> bool,
) -> DropCommitOutcome {
    let (DropIntent::SpliceEdge { edge, .. }, None) =
        (request.preview.intent, request.external_payload_id)
    else {
        return DropCommitOutcome::Unhandled;
    };
    let mut batch = request.default_batch;
    if let Err(error) = batch.validate(target) {
        return DropCommitOutcome::Rejected(error);
    }
    let &[node] = request.drag_roots.as_slice() else {
        return rejected("splice commit requires exactly one dragged root");
    };
    let Some(changes) = build_splice_changes(target, edge, node, |output, input| {
        compatible(target, output, input)
    }) else {
        return rejected("no compatible splice ports are available");
    };
    let Some(GraphChange::SpliceNodeOntoEdge {
        in_anchor,
        out_anchor,
        ..
    }) = changes.first()
    else {
        return rejected("no splice change was generated");
    };
    let Some(original) = target.edge(edge) else {
        return rejected("splice edge is no longer available");
    };
    let first_endpoints = (original.source, original.source_anchor, node, *in_anchor);
    let second_endpoints = (node, *out_anchor, original.target, original.target_anchor);
    let key = target.document_key();
    batch.changes.extend(changes);
    let outcome = target.apply_change_batch(&batch);
    let completed = match &outcome {
        ApplyOutcome::Applied(receipt)
            if target.document_key() == key
                && receipt.document == key.source_id()
                && target.edge(edge).is_none()
                && (receipt.full_resync || receipt.delta.removed_edges.contains(&edge)) =>
        {
            let mut first_found = false;
            let mut second_found = false;
            target.for_each_node_edge(node, &mut |id| {
                if !receipt.full_resync && !receipt.delta.added_edges.contains(&id) {
                    return;
                }
                if let Some(half) = target.edge(id) {
                    let endpoints = (
                        half.source,
                        half.source_anchor,
                        half.target,
                        half.target_anchor,
                    );
                    first_found |= endpoints == first_endpoints;
                    second_found |= endpoints == second_endpoints;
                }
            });
            first_found && second_found
        }
        _ => false,
    };
    DropCommitOutcome::from_apply(outcome, completed)
}

fn rejected(message: &str) -> DropCommitOutcome {
    DropCommitOutcome::Rejected(CommitError::Validation(message.into()))
}
