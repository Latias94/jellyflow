use std::any::Any;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use jellyflow_core::core::{EdgeId, Graph, NodeId, PortId};

use super::super::RuntimeFactKey;
use super::super::execution::validate_graph;
use super::{ExternalGraphError, ExternalIncarnationIssue};

/// Complete immutable graph facts supplied by an external document owner.
///
/// Incarnation numbers are source observations, not command capabilities. Change the number
/// when an entity is removed and restored, including changes coalesced between observations.
/// The source still issues its own opaque native identities and validates publication versions.
#[derive(Clone)]
pub struct ExternalGraphFacts {
    pub(super) graph: Arc<Graph>,
    pub(super) nodes: BTreeMap<NodeId, u64>,
    pub(super) ports: BTreeMap<PortId, u64>,
    pub(super) edges: BTreeMap<EdgeId, u64>,
    owner_basis: Option<Arc<dyn Any + Send + Sync>>,
}

impl std::fmt::Debug for ExternalGraphFacts {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ExternalGraphFacts")
            .field("graph", &self.graph)
            .field("nodes", &self.nodes)
            .field("ports", &self.ports)
            .field("edges", &self.edges)
            .field(
                "owner_basis",
                &self.owner_basis.as_ref().map(|_| "<opaque>"),
            )
            .finish()
    }
}

impl ExternalGraphFacts {
    /// Validates structure and exact, nonzero incarnation coverage before publication.
    ///
    /// The graph is retained without canonicalization or a mutable copy. Domain meaning and
    /// authored edits remain with the external document; no history is created here.
    pub fn new(
        graph: Arc<Graph>,
        nodes: impl IntoIterator<Item = (NodeId, u64)>,
        ports: impl IntoIterator<Item = (PortId, u64)>,
        edges: impl IntoIterator<Item = (EdgeId, u64)>,
    ) -> Result<Self, ExternalGraphError> {
        validate_graph(&graph)?;
        let nodes =
            collect_incarnations(nodes, graph.nodes().keys().copied(), RuntimeFactKey::Node)?;
        let ports =
            collect_incarnations(ports, graph.ports().keys().copied(), RuntimeFactKey::Port)?;
        let edges =
            collect_incarnations(edges, graph.edges().keys().copied(), RuntimeFactKey::Edge)?;
        Ok(Self {
            graph,
            nodes,
            ports,
            edges,
            owner_basis: None,
        })
    }

    pub fn graph(&self) -> &Arc<Graph> {
        &self.graph
    }

    /// Retains one immutable owner observation alongside this publication's graph facts.
    ///
    /// Replaces any previous observation. Clones share the original allocation; the runtime
    /// neither interprets the value nor treats it as a mutation capability.
    pub fn with_owner_basis<T: Any + Send + Sync>(mut self, basis: Arc<T>) -> Self {
        self.owner_basis = Some(basis);
        self
    }

    /// Returns the original observation only when its concrete type matches `T`.
    pub fn owner_basis<T: Any + Send + Sync>(&self) -> Option<&T> {
        self.owner_basis.as_deref()?.downcast_ref()
    }
}

fn collect_incarnations<Identity: Copy + Ord>(
    entries: impl IntoIterator<Item = (Identity, u64)>,
    expected: impl Iterator<Item = Identity>,
    fact: impl Fn(Identity) -> RuntimeFactKey,
) -> Result<BTreeMap<Identity, u64>, ExternalGraphError> {
    let expected = expected.collect::<BTreeSet<_>>();
    let mut result = BTreeMap::new();
    for (identity, incarnation) in entries {
        let issue = if incarnation == 0 {
            Some(ExternalIncarnationIssue::Zero)
        } else if !expected.contains(&identity) {
            Some(ExternalIncarnationIssue::Unknown)
        } else if result.insert(identity, incarnation).is_some() {
            Some(ExternalIncarnationIssue::Duplicate)
        } else {
            None
        };
        if let Some(issue) = issue {
            return Err(ExternalGraphError::InvalidIncarnation {
                fact: fact(identity),
                issue,
            });
        }
    }
    if let Some(identity) = expected
        .iter()
        .find(|identity| !result.contains_key(*identity))
    {
        return Err(ExternalGraphError::InvalidIncarnation {
            fact: fact(*identity),
            issue: ExternalIncarnationIssue::Missing,
        });
    }
    Ok(result)
}
