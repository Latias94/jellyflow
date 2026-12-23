use crate::ids::{EdgeId, NodeId, PortId};
use crate::interaction::{DropCommitOutcome, DropIntent, DropRequest};
use crate::model::{EdgeAnchor, PortCapacity, PortDirection};
use crate::policy::{
    ConnectionDecision, ConnectionEndpoint, ConnectionMode, ConnectionValidator,
    evaluate_connection,
};

use super::{ApplyOutcome, CommitError, GraphChange, GraphCommandTarget, GraphSource};

/// How the inserted node attaches to each half of the original edge.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub enum SpliceAnchorPolicy {
    #[default]
    AutoCompatible,
    ExplicitAnchors {
        in_anchor: EdgeAnchor,
        out_anchor: EdgeAnchor,
    },
}
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ResolvedSpliceAnchors {
    pub in_anchor: EdgeAnchor,
    pub out_anchor: EdgeAnchor,
}
/// Auto mode preserves the original endpoint domain independently on each side.
pub fn resolve_splice_anchors<S: GraphSource + ?Sized>(
    source: &S,
    edge: EdgeId,
    node: NodeId,
    mode: SpliceAnchorPolicy,
    compatible: impl Fn(PortId, PortId) -> bool,
) -> Option<ResolvedSpliceAnchors> {
    resolve_splice_anchors_with_validator(source, edge, node, mode, None, compatible)
}

fn resolve_splice_anchors_with_validator<S: GraphSource + ?Sized>(
    source: &S,
    edge: EdgeId,
    node: NodeId,
    mode: SpliceAnchorPolicy,
    validator: Option<ConnectionValidator<'_>>,
    compatible: impl Fn(PortId, PortId) -> bool,
) -> Option<ResolvedSpliceAnchors> {
    let original = source.edge(edge)?;
    if original.source == node || original.target == node {
        return None;
    }
    source.node(node)?;
    let policy = source.policy().with_replace_on_single_capacity(false);
    if !policy.edge_deletable(&original) {
        return None;
    }
    let strict = policy.connection_mode == ConnectionMode::Strict;
    let resolve_with = |input: bool, blocked_ports: &[PortId], require_validator: bool| {
        let (outer, direction) = if input {
            (
                ConnectionEndpoint::new(original.source, original.source_anchor),
                PortDirection::In,
            )
        } else {
            (
                ConnectionEndpoint::new(original.target, original.target_anchor),
                PortDirection::Out,
            )
        };
        let valid = |anchor: EdgeAnchor, custom: Option<ConnectionValidator<'_>>| {
            if !anchor.is_valid()
                || anchor.port_id().is_some_and(|p| {
                    blocked_ports.contains(&p)
                        || source
                            .port(p)
                            .is_none_or(|f| f.node != node || (strict && f.direction != direction))
                })
            {
                return false;
            }
            let inner = ConnectionEndpoint::new(node, anchor);
            let (a, b) = if input {
                (outer, inner)
            } else {
                (inner, outer)
            };
            matches!(
                evaluate_connection(source, &policy, a, b, original.kind, Some(edge), custom),
                ConnectionDecision::Allowed { source, target, .. } if source == a && target == b
            ) && a
                .anchor
                .port_id()
                .zip(b.anchor.port_id())
                .is_none_or(|(x, y)| compatible(x, y))
        };
        match mode {
            SpliceAnchorPolicy::ExplicitAnchors {
                in_anchor,
                out_anchor,
            } => {
                let anchor = if input { in_anchor } else { out_anchor };
                valid(anchor, None).then_some(anchor)
            }
            SpliceAnchorPolicy::AutoCompatible if outer.anchor.port_id().is_none() => {
                let custom = require_validator.then_some(validator).flatten();
                valid(EdgeAnchor::default(), custom).then(EdgeAnchor::default)
            }
            SpliceAnchorPolicy::AutoCompatible if require_validator => {
                let mut validated_dir = None;
                let mut validated_any = None;
                source.visit_node_ports(node, &mut |p| {
                    if (p.direction == direction || !strict)
                        && valid(EdgeAnchor::port(p.id), validator)
                    {
                        if p.direction == direction {
                            if validated_dir.is_none_or(|id| p.id < id) {
                                validated_dir = Some(p.id);
                            }
                        } else if validated_any.is_none_or(|id| p.id < id) {
                            validated_any = Some(p.id);
                        }
                    }
                });
                validated_dir.or(validated_any).map(EdgeAnchor::port)
            }
            SpliceAnchorPolicy::AutoCompatible => {
                let mut best_dir = None;
                let mut best_any = None;
                let mut candidates = 0usize;
                source.visit_node_ports(node, &mut |p| {
                    if (p.direction == direction || !strict) && valid(EdgeAnchor::port(p.id), None)
                    {
                        candidates += 1;
                        if p.direction == direction {
                            if best_dir.is_none_or(|id| p.id < id) {
                                best_dir = Some(p.id);
                            }
                        } else if best_any.is_none_or(|id| p.id < id) {
                            best_any = Some(p.id);
                        }
                    }
                });
                let fallback = best_dir.or(best_any)?;
                // Only invoke the custom validator pre-commit to disambiguate multiple
                // structurally valid candidate ports; single-candidate splices defer custom
                // validation to the atomic transaction so validators see post-move / post-half
                // topology and surface the exact ConnectionRejection::Custom error.
                if candidates > 1 && validator.is_some() {
                    let mut validated_dir = None;
                    let mut validated_any = None;
                    source.visit_node_ports(node, &mut |p| {
                        if (p.direction == direction || !strict)
                            && valid(EdgeAnchor::port(p.id), validator)
                        {
                            if p.direction == direction {
                                if validated_dir.is_none_or(|id| p.id < id) {
                                    validated_dir = Some(p.id);
                                }
                            } else if validated_any.is_none_or(|id| p.id < id) {
                                validated_any = Some(p.id);
                            }
                        }
                    });
                    return Some(EdgeAnchor::port(
                        validated_dir.or(validated_any).unwrap_or(fallback),
                    ));
                }
                Some(EdgeAnchor::port(fallback))
            }
        }
    };
    if matches!(mode, SpliceAnchorPolicy::AutoCompatible) && !strict && validator.is_some() {
        let mut excluded_in = Vec::new();
        while let Some(in_anchor) = resolve_with(true, &excluded_in, true) {
            let blocked_single = in_anchor.port_id().filter(|&p| {
                source
                    .port(p)
                    .is_some_and(|facts| facts.capacity == PortCapacity::Single)
            });
            if let Some(out_anchor) = resolve_with(false, blocked_single.as_slice(), true) {
                return Some(ResolvedSpliceAnchors {
                    in_anchor,
                    out_anchor,
                });
            }
            let Some(p) = blocked_single else {
                break;
            };
            excluded_in.push(p);
        }
    }
    let resolve = |input: bool, blocked_ports: &[PortId]| resolve_with(input, blocked_ports, false);
    let in_anchor = resolve(true, &[])?;
    let blocked_single = in_anchor.port_id().filter(|&p| {
        source
            .port(p)
            .is_some_and(|facts| facts.capacity == PortCapacity::Single)
    });
    if let Some(out_anchor) = resolve(false, blocked_single.as_slice()) {
        return Some(ResolvedSpliceAnchors {
            in_anchor,
            out_anchor,
        });
    }
    if matches!(mode, SpliceAnchorPolicy::AutoCompatible)
        && !strict
        && let Some(first_blocked) = blocked_single
    {
        let mut excluded_in = vec![first_blocked];
        while let Some(in_anchor) = resolve(true, &excluded_in) {
            let out_blocked = in_anchor.port_id().filter(|&p| {
                source
                    .port(p)
                    .is_some_and(|facts| facts.capacity == PortCapacity::Single)
            });
            if let Some(out_anchor) = resolve(false, out_blocked.as_slice()) {
                return Some(ResolvedSpliceAnchors {
                    in_anchor,
                    out_anchor,
                });
            }
            let Some(p) = out_blocked else {
                break;
            };
            excluded_in.push(p);
        }
    }
    None
}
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
    let anchors = resolve_splice_anchors(
        source,
        edge,
        node,
        SpliceAnchorPolicy::AutoCompatible,
        compatible,
    )?;
    Some((anchors.in_anchor.port_id()?, anchors.out_anchor.port_id()?))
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
    if let DropIntent::SpliceEdge { edge, .. } = request.preview.intent
        && request.external_payload_id.is_none()
        && target.edge(edge).is_some_and(|e| {
            e.source_anchor.port_id().is_none() || e.target_anchor.port_id().is_none()
        })
    {
        if let Err(err) = request.default_batch.validate(target) {
            return DropCommitOutcome::Rejected(err);
        }
        return DropCommitOutcome::Rejected(CommitError::NoSplicePorts);
    }
    commit_resolved_splice_drop(
        target,
        request,
        SpliceAnchorPolicy::AutoCompatible,
        compatible,
    )
}
/// Validate both halves and append one splice to the original stamped drop batch.
pub fn commit_resolved_splice_drop<T: GraphCommandTarget + ?Sized>(
    target: &mut T,
    request: DropRequest,
    mode: SpliceAnchorPolicy,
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
    if !target.policy().edge_deletable(&original) {
        return DropCommitOutcome::Rejected(CommitError::EdgeNotDeletable(edge));
    }
    let validator = |from, to, kind| target.validate_custom_connection(from, to, kind);
    let Some(ResolvedSpliceAnchors {
        in_anchor,
        out_anchor,
    }) = resolve_splice_anchors_with_validator(
        target,
        edge,
        node,
        mode,
        Some(&validator),
        |output, input| compatible(target, output, input),
    )
    else {
        return DropCommitOutcome::Rejected(CommitError::NoSplicePorts);
    };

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
