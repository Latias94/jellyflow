use std::any::Any;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::Arc;

use jellyflow_core::core::{EdgeId, NodeId, PortId};

use crate::rules::EdgeEndpoint;
use crate::runtime::graph_runtime::{
    ExternalGraphFacts, GraphSnapshot, GraphVersion, RuntimePatch, RuntimePatchKind,
};

use super::connection_settlement::ConnectionPublicationProof;
use super::intent::{GraphConnectionTarget, GraphMutationIntent};

struct ExternalGraphRequestMarker;

/// Exact identity of one bound external operation, independent of its proposed graph IDs.
#[derive(Clone)]
pub struct ExternalGraphRequestIdentity(Arc<ExternalGraphRequestMarker>);

impl fmt::Debug for ExternalGraphRequestIdentity {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("ExternalGraphRequestIdentity(<opaque>)")
    }
}

impl PartialEq for ExternalGraphRequestIdentity {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for ExternalGraphRequestIdentity {}

/// A domain operation captured by the original interaction session.
///
/// Semantic data can be inspected or copied, but this request cannot be cloned. Consume it
/// exactly once with its original publication receipt or an explicit domain refusal. Dropping
/// delivered work does not prove that the domain did not execute it.
#[derive(Debug)]
#[must_use = "an external request must retain its exact domain result association"]
pub struct ExternalGraphRequest {
    identity: ExternalGraphRequestIdentity,
    snapshot: GraphSnapshot,
    facts: Arc<ExternalGraphFacts>,
    intent: GraphMutationIntent,
}

/// The original domain's successful operation classification.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExternalGraphEffect {
    Applied,
    Noop,
}

/// Canonical identities returned by the original connection operation.
///
/// Proposed IDs need not survive domain allocation. `target` is the endpoint opposite the
/// gesture's fixed endpoint; `created_node` is required only for creation from a wire.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalConnectionIdentity {
    pub edge: EdgeId,
    pub target: PortId,
    pub created_node: Option<ExternalCreatedNodeIdentity>,
}

/// Complete port correspondence supplied by the original node allocator.
///
/// Each pair maps a proposed creation port to its canonical port. Dynamic domain keys may
/// differ, so the domain must derive this semantic mapping from its exact accepted result.
/// Direction or port kind alone never selects the canonical target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalCreatedNodeIdentity {
    pub node: NodeId,
    pub port_mapping: Vec<(PortId, PortId)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ExternalGraphCompletionError {
    #[error("the publication belongs to another graph source")]
    ForeignPublication,
    #[error("the publication does not follow the request's original observation")]
    PredecessorMismatch,
    #[error("a document reset cannot acknowledge an earlier operation")]
    DocumentReplaced,
    #[error("the publication does not contain the accepted operation's effects")]
    EffectMismatch,
    #[error("a successful connection requires canonical endpoint and edge identities")]
    ConnectionIdentityRequired,
    #[error("a non-connection operation cannot accept a connection identity")]
    UnexpectedConnectionIdentity,
    #[error("canonical connection identities do not satisfy the original gesture")]
    InvalidConnectionIdentity,
    #[error("canonical creation identities do not belong to the newly created node")]
    InvalidCreatedIdentity,
    #[error("a successful no-op publication changed source or live identities")]
    NoopChangedSource,
}

/// Invalid evidence retains the original request and supplied publication for explicit repair.
#[derive(Debug, thiserror::Error)]
#[error("{error}")]
pub struct ExternalGraphCompletionFailure {
    request: Box<ExternalGraphRequest>,
    patch: RuntimePatch,
    effect: ExternalGraphEffect,
    connection: Option<ExternalConnectionIdentity>,
    error: ExternalGraphCompletionError,
}

impl ExternalGraphCompletionFailure {
    pub fn error(&self) -> ExternalGraphCompletionError {
        self.error
    }

    pub fn into_parts(
        self,
    ) -> (
        ExternalGraphRequest,
        RuntimePatch,
        ExternalGraphEffect,
        Option<ExternalConnectionIdentity>,
        ExternalGraphCompletionError,
    ) {
        (
            *self.request,
            self.patch,
            self.effect,
            self.connection,
            self.error,
        )
    }
}

/// Single-use terminal domain evidence minted only by its original external request.
#[derive(Debug)]
pub struct ExternalGraphCompletion {
    identity: ExternalGraphRequestIdentity,
    expected_version: GraphVersion,
    pub(super) result: ExternalGraphCompletionResult,
}

#[derive(Debug)]
pub(super) enum ExternalGraphCompletionResult {
    Accepted {
        patch: RuntimePatch,
        effect: ExternalGraphEffect,
        connection: Option<ConnectionPublicationProof>,
    },
    Rejected {
        diagnostic: String,
    },
}

impl ExternalGraphCompletion {
    pub fn identity(&self) -> &ExternalGraphRequestIdentity {
        &self.identity
    }

    pub fn expected_version(&self) -> GraphVersion {
        self.expected_version
    }

    pub fn publication(&self) -> Option<&RuntimePatch> {
        match &self.result {
            ExternalGraphCompletionResult::Accepted { patch, .. } => Some(patch),
            ExternalGraphCompletionResult::Rejected { .. } => None,
        }
    }

    pub fn effect(&self) -> Option<ExternalGraphEffect> {
        match &self.result {
            ExternalGraphCompletionResult::Accepted { effect, .. } => Some(*effect),
            ExternalGraphCompletionResult::Rejected { .. } => None,
        }
    }

    pub fn rejection(&self) -> Option<&str> {
        match &self.result {
            ExternalGraphCompletionResult::Rejected { diagnostic } => Some(diagnostic),
            ExternalGraphCompletionResult::Accepted { .. } => None,
        }
    }
}

impl ExternalGraphRequest {
    pub(super) fn new(
        snapshot: GraphSnapshot,
        facts: Arc<ExternalGraphFacts>,
        intent: GraphMutationIntent,
    ) -> Self {
        Self {
            identity: ExternalGraphRequestIdentity(Arc::new(ExternalGraphRequestMarker)),
            snapshot,
            facts,
            intent,
        }
    }

    pub fn identity(&self) -> &ExternalGraphRequestIdentity {
        &self.identity
    }

    pub fn snapshot(&self) -> &GraphSnapshot {
        &self.snapshot
    }

    pub fn expected_version(&self) -> GraphVersion {
        self.snapshot.version()
    }

    pub fn intent(&self) -> &GraphMutationIntent {
        &self.intent
    }

    /// Reads the immutable domain observation captured with the original graph snapshot.
    pub fn owner_basis<T: Any + Send + Sync>(&self) -> Option<&T> {
        self.facts.owner_basis::<T>()
    }

    pub fn reject(self, diagnostic: impl Into<String>) -> ExternalGraphCompletion {
        ExternalGraphCompletion {
            identity: self.identity,
            expected_version: self.snapshot.version(),
            result: ExternalGraphCompletionResult::Rejected {
                diagnostic: diagnostic.into(),
            },
        }
    }

    /// Accepts only the original operation's incremental publication.
    ///
    /// A later current observation is not a substitute for this receipt. Successful completion
    /// does not roll current facts backward or prove that a native route has been presented.
    pub fn accept(
        self,
        patch: RuntimePatch,
        effect: ExternalGraphEffect,
        connection: Option<ExternalConnectionIdentity>,
    ) -> Result<ExternalGraphCompletion, ExternalGraphCompletionFailure> {
        let proof = match self.validate(&patch, effect, connection.as_ref()) {
            Ok(proof) => proof,
            Err(error) => {
                return Err(ExternalGraphCompletionFailure {
                    request: Box::new(self),
                    patch,
                    effect,
                    connection,
                    error,
                });
            }
        };
        Ok(ExternalGraphCompletion {
            identity: self.identity,
            expected_version: self.snapshot.version(),
            result: ExternalGraphCompletionResult::Accepted {
                patch,
                effect,
                connection: proof,
            },
        })
    }

    fn validate(
        &self,
        patch: &RuntimePatch,
        effect: ExternalGraphEffect,
        connection: Option<&ExternalConnectionIdentity>,
    ) -> Result<Option<ConnectionPublicationProof>, ExternalGraphCompletionError> {
        let before = &self.snapshot;
        let after = patch.snapshot();
        if before.provenance() != after.provenance()
            || before.graph().graph_id() != after.graph().graph_id()
        {
            return Err(ExternalGraphCompletionError::ForeignPublication);
        }
        if patch.kind() != RuntimePatchKind::Incremental
            || before.document_epoch() != after.document_epoch()
        {
            return Err(ExternalGraphCompletionError::DocumentReplaced);
        }
        if patch.from_version() != before.version() {
            return Err(ExternalGraphCompletionError::PredecessorMismatch);
        }
        if effect == ExternalGraphEffect::Noop
            && (!patch.facts().is_empty()
                || before.graph().graph_version() != after.graph().graph_version())
        {
            return Err(ExternalGraphCompletionError::NoopChangedSource);
        }
        match &self.intent {
            GraphMutationIntent::Connection { binding, target } => {
                let identity =
                    connection.ok_or(ExternalGraphCompletionError::ConnectionIdentityRequired)?;
                let fixed = binding.fixed_port_instance();
                if !after.port_instance_is_current(fixed) {
                    return Err(ExternalGraphCompletionError::InvalidConnectionIdentity);
                }
                if let Some(old) = binding.reconnect_edge()
                    && old.edge() != identity.edge
                    && after.graph().edge(&old.edge()).is_some()
                {
                    return Err(ExternalGraphCompletionError::InvalidConnectionIdentity);
                }
                let opposite = after
                    .port_instance_key(identity.target)
                    .ok_or(ExternalGraphCompletionError::InvalidConnectionIdentity)?;
                match target {
                    GraphConnectionTarget::Existing(original) => {
                        if opposite != *original || identity.created_node.is_some() {
                            return Err(ExternalGraphCompletionError::InvalidConnectionIdentity);
                        }
                    }
                    GraphConnectionTarget::CreateFromWire {
                        target: proposed,
                        creation,
                    } => {
                        let created = identity
                            .created_node
                            .as_ref()
                            .ok_or(ExternalGraphCompletionError::InvalidCreatedIdentity)?;
                        let node = created.node;
                        let owner = after
                            .node_lifetime_key(node)
                            .ok_or(ExternalGraphCompletionError::InvalidCreatedIdentity)?;
                        let model = after
                            .graph()
                            .node(&node)
                            .ok_or(ExternalGraphCompletionError::InvalidCreatedIdentity)?;
                        let mapping = created
                            .port_mapping
                            .iter()
                            .copied()
                            .collect::<BTreeMap<_, _>>();
                        let mapped = mapping.values().copied().collect::<BTreeSet<_>>();
                        if before.graph().node(&node).is_some()
                            || opposite.owner() != owner
                            || !after.node_lifetime_was_introduced_at(owner, after.revision())
                            || model.kind != creation.node().kind
                            || model.kind_version != creation.node().kind_version
                            || model.pos != creation.node().pos
                            || mapping.len() != created.port_mapping.len()
                            || mapping.len() != creation.ports().len()
                            || mapped.len() != mapping.len()
                            || model.ports.iter().copied().collect::<BTreeSet<_>>() != mapped
                            || mapping.get(proposed) != Some(&identity.target)
                            || !creation.ports().iter().all(|(proposed, original)| {
                                mapping.get(proposed).is_some_and(|canonical| {
                                    let Some(instance) = after.port_instance_key(*canonical) else {
                                        return false;
                                    };
                                    let Some(port) = after.graph().port(canonical) else {
                                        return false;
                                    };
                                    instance.owner() == owner
                                        && after.port_instance_was_introduced_at(
                                            instance,
                                            after.revision(),
                                        )
                                        && original.dir == port.dir
                                        && original.kind == port.kind
                                        && original.ty == port.ty
                                })
                            })
                        {
                            return Err(ExternalGraphCompletionError::InvalidCreatedIdentity);
                        }
                    }
                }
                let edge = after
                    .edge_instance_key(identity.edge)
                    .ok_or(ExternalGraphCompletionError::InvalidConnectionIdentity)?;
                if binding.reconnect_edge().is_none()
                    && effect == ExternalGraphEffect::Applied
                    && !after.edge_instance_was_introduced_at(edge, after.revision())
                {
                    return Err(ExternalGraphCompletionError::InvalidConnectionIdentity);
                }
                let (source, target) = match binding.fixed_endpoint() {
                    EdgeEndpoint::From => (fixed, opposite),
                    EdgeEndpoint::To => (opposite, fixed),
                };
                ConnectionPublicationProof::from_canonical(after, edge, source, target)
                    .map(Some)
                    .ok_or(ExternalGraphCompletionError::InvalidConnectionIdentity)
            }
            intent => {
                if connection.is_some() {
                    return Err(ExternalGraphCompletionError::UnexpectedConnectionIdentity);
                }
                if effect == ExternalGraphEffect::Noop {
                    return Ok(None);
                }
                let matches = match intent {
                    GraphMutationIntent::MoveNodes(edits) => edits.iter().all(|edit| {
                        before
                            .node_lifetime_key(edit.node())
                            .is_some_and(|owner| after.node_lifetime_is_current(owner))
                            && after.graph().node(&edit.node()).is_some_and(|node| {
                                edit.position().is_none_or(|position| node.pos == position)
                                    && edit.size().is_none_or(|size| node.size == size)
                            })
                    }),
                    GraphMutationIntent::DeleteEdge(edge) => {
                        after.graph().edge(&edge.edge()).is_none()
                    }
                    GraphMutationIntent::DeleteSelection { nodes, edges } => {
                        nodes
                            .iter()
                            .all(|node| after.graph().node(&node.node()).is_none())
                            && edges
                                .iter()
                                .all(|edge| after.graph().edge(&edge.edge()).is_none())
                    }
                    GraphMutationIntent::Connection { .. } => unreachable!(),
                };
                matches
                    .then_some(None)
                    .ok_or(ExternalGraphCompletionError::EffectMismatch)
            }
        }
    }
}
