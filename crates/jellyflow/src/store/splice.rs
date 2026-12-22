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
    source.visit_node_ports(node, &mut |port| match port.direction {
        PortDirection::In => inputs.push(port.id),
        PortDirection::Out => outputs.push(port.id),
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
    let Some(original) = target.edge(edge) else {
        return DropCommitOutcome::Rejected(CommitError::MissingEdge(edge));
    };
    let Some((input, output)) = resolve_splice_ports(target, edge, node, |output, input| {
        compatible(target, output, input)
    }) else {
        return DropCommitOutcome::Rejected(CommitError::NoSplicePorts);
    };
    let in_anchor = EdgeAnchor::port(input);
    let out_anchor = EdgeAnchor::port(output);
    let expected = SpliceExpectation::new(
        target.document_key(),
        &original,
        node,
        in_anchor,
        out_anchor,
    );
    batch.changes.push(GraphChange::SpliceNodeOntoEdge {
        edge,
        node,
        in_anchor,
        out_anchor,
        allow_replace_existing: false,
    });
    let outcome = target.apply_change_batch(&batch);
    let completed = matches!(&outcome, ApplyOutcome::Applied(receipt) if verify_splice_commit(target, receipt, &expected));
    DropCommitOutcome::from_apply(outcome, completed)
}

/// Endpoints captured before a splice. Does not borrow the graph during the commit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpliceExpectation {
    document: crate::DocumentKey,
    edge: EdgeId,
    node: NodeId,
    first: (NodeId, EdgeAnchor, NodeId, EdgeAnchor),
    second: (NodeId, EdgeAnchor, NodeId, EdgeAnchor),
}

impl SpliceExpectation {
    /// Captures a planned splice before submitting a host batch.
    #[must_use]
    pub fn from_batch<S: GraphSource + ?Sized>(
        source: &S,
        batch: &super::ChangeBatch,
        original: EdgeId,
    ) -> Option<Self> {
        batch.changes.iter().find_map(|change| match *change {
            GraphChange::SpliceNodeOntoEdge {
                edge,
                node,
                in_anchor,
                out_anchor,
                ..
            } if edge == original => Some(Self::new(
                source.document_key(),
                &source.edge(edge)?,
                node,
                in_anchor,
                out_anchor,
            )),
            _ => None,
        })
    }

    #[must_use]
    pub fn new(
        document: crate::DocumentKey,
        original: &crate::EdgeFacts<'_>,
        node: NodeId,
        input: EdgeAnchor,
        output: EdgeAnchor,
    ) -> Self {
        Self {
            document,
            edge: original.id,
            node,
            first: (original.source, original.source_anchor, node, input),
            second: (node, output, original.target, original.target_anchor),
        }
    }
}

/// Checks that the original edge was removed and both directed halves were committed.
/// Works with either port or node anchors. Full resync receipts require inspecting live edges.
#[must_use]
pub fn verify_splice_commit<S: GraphSource + ?Sized>(
    target: &S,
    receipt: &crate::ChangeReceipt,
    expected: &SpliceExpectation,
) -> bool {
    if target.document_key() != expected.document
        || receipt.document != expected.document.source_id()
        || (receipt.instance_id.is_some() && receipt.instance_id != expected.document.instance_id())
        || target.edge(expected.edge).is_some()
        || (!receipt.full_resync && !receipt.delta.removed_edges.contains(&expected.edge))
    {
        return false;
    }
    let mut first = false;
    let mut second = false;
    let mut check = |id| {
        if let Some(edge) = target.edge(id) {
            let endpoints = (
                edge.source,
                edge.source_anchor,
                edge.target,
                edge.target_anchor,
            );
            first |= endpoints == expected.first;
            second |= endpoints == expected.second;
        }
    };
    if receipt.full_resync {
        target.for_each_node_edge(expected.node, &mut check);
    } else {
        receipt.delta.added_edges.iter().copied().for_each(check);
    }
    first && second
}

fn rejected(message: &str) -> DropCommitOutcome {
    DropCommitOutcome::Rejected(CommitError::Validation(message.into()))
}
