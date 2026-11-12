mod facts;
mod impact;

pub use facts::ExternalGraphFacts;

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::sync::Arc;

use jellyflow_core::core::{GraphId, NodeId};

use crate::runtime::unwind::{PanicCollector, suppress};
use crate::runtime::view_session::{
    AttachViewError, ViewCloseReason, ViewGeneration, ViewId, ViewSession, ViewSessionOptions,
    ViewShared,
};
use crate::schema::NodeCatalog;

use super::execution::{
    allocate_edge_incarnation, allocate_incarnation, allocate_port_incarnation,
};
use super::notifications::NotificationPump;
use super::view_registry::RuntimeViewRegistry;
use super::{
    EdgeIncarnationEntry, EdgeIncarnationMap, GraphIndex, GraphReadState, GraphRevision,
    GraphRuntimeError, GraphRuntimePolicy, GraphSnapshot, GraphVersion, NodeIncarnation,
    NodeIncarnationMap, PortIncarnationEntry, PortIncarnationMap, RuntimeFactKey, RuntimeId,
    RuntimePatch, RuntimeProvenance, WeakGraphSource,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExternalIncarnationIssue {
    Missing,
    Unknown,
    Duplicate,
    Zero,
}

#[derive(Debug, thiserror::Error)]
pub enum ExternalGraphError {
    #[error(transparent)]
    Runtime(#[from] GraphRuntimeError),
    #[error("external graph incarnation is invalid for {fact:?}: {issue:?}")]
    InvalidIncarnation {
        fact: RuntimeFactKey,
        issue: ExternalIncarnationIssue,
    },
    #[error("external graph publication is reentrant")]
    ReentrantPublication,
    #[error("external graph publication expected {expected:?}, but current version is {current:?}")]
    StalePublication {
        expected: GraphVersion,
        current: GraphVersion,
    },
    #[error("incremental publication changed graph identity from {expected:?} to {actual:?}")]
    GraphIdentityChanged { expected: GraphId, actual: GraphId },
}

pub(super) struct ExternalState {
    pub(super) read: GraphReadState,
    pub(super) facts: Arc<ExternalGraphFacts>,
    next_incarnation: u64,
    next_view_id: u64,
}

pub(crate) struct ExternalShared {
    pub(super) id: RuntimeId,
    pub(super) catalog: Arc<NodeCatalog>,
    pub(super) alive: Cell<bool>,
    publishing: Cell<bool>,
    pub(super) state: RefCell<ExternalState>,
    pub(super) views: RuntimeViewRegistry,
    pub(super) notifications: NotificationPump,
}

/// Hosts independently disposable Views over one external document's immutable facts.
///
/// This object owns read publication and native lifetimes, not authored mutations, a graph
/// history or a document codec. Mutating `GraphCommand` submissions are explicitly unavailable.
/// Publish a new observation after the original domain operation, and use `reset` after an
/// external document-incarnation change even when all authored IDs and values are equal.
pub struct ExternalGraphDocument {
    shared: Rc<ExternalShared>,
}

impl std::fmt::Debug for ExternalGraphDocument {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut output = formatter.debug_struct("ExternalGraphDocument");
        if let Ok(state) = self.shared.state.try_borrow() {
            output
                .field("graph_id", &state.read.graph.graph_id())
                .field("revision", &state.read.revision)
                .field("document_epoch", &state.read.document_epoch);
        } else {
            output.field("state", &"<borrowed>");
        }
        output
            .field("live_views", &self.shared.views.live_count())
            .finish()
    }
}

impl ExternalGraphDocument {
    pub fn new(
        catalog: NodeCatalog,
        policy: GraphRuntimePolicy,
        facts: ExternalGraphFacts,
    ) -> Result<Self, ExternalGraphError> {
        let id = RuntimeId::allocate()?;
        let (read, next_incarnation) =
            prepare_read(RuntimeProvenance::new(id), policy, &facts, None, 0, 0, 1)?;
        Ok(Self {
            shared: Rc::new(ExternalShared {
                id,
                catalog: Arc::new(catalog),
                alive: Cell::new(true),
                publishing: Cell::new(false),
                state: RefCell::new(ExternalState {
                    read,
                    facts: Arc::new(facts),
                    next_incarnation,
                    next_view_id: 1,
                }),
                views: RuntimeViewRegistry::default(),
                notifications: NotificationPump::default(),
            }),
        })
    }

    pub fn snapshot(&self) -> Result<GraphSnapshot, ExternalGraphError> {
        let state = self
            .shared
            .state
            .try_borrow()
            .map_err(|_| GraphRuntimeError::Busy)?;
        Ok(state.read.snapshot())
    }

    pub fn catalog(&self) -> &NodeCatalog {
        &self.shared.catalog
    }

    pub fn attach_view(&self, options: ViewSessionOptions) -> Result<ViewSession, AttachViewError> {
        if !self.shared.alive.get() {
            return Err(AttachViewError::RuntimeUnavailable);
        }
        let mut state = self
            .shared
            .state
            .try_borrow_mut()
            .map_err(|_| AttachViewError::RuntimeBusy)?;
        let initial_viewport_claim_available = options.seed.is_none();
        let seed = options.sanitized_seed(&state.read.graph)?;
        let id = ViewId::new(self.shared.id, state.next_view_id);
        let next_view_id = state
            .next_view_id
            .checked_add(1)
            .ok_or(AttachViewError::IdentityExhausted)?;
        let snapshot = state.read.snapshot();
        let view = ViewShared::new(
            id,
            ViewGeneration::initial(),
            state.read.policy,
            &snapshot,
            seed,
            initial_viewport_claim_available,
        );
        state.next_view_id = next_view_id;
        self.shared.views.register(id, &view);
        Ok(ViewSession::new_external(
            WeakGraphSource::External(Rc::downgrade(&self.shared)),
            view,
            Arc::clone(&self.shared.catalog),
        ))
    }

    /// Publishes one new observation of the same external document incarnation.
    ///
    /// A successful call always advances the view version, including equal authored values.
    /// Facts may retain the original immutable domain basis alongside the graph. The caller
    /// must not republish an unchanged observation merely to query it. Preparation scans the
    /// complete facts and rebuilds the read index; this API makes no incremental
    /// publication-cost claim.
    pub fn publish(
        &self,
        expected: GraphVersion,
        facts: ExternalGraphFacts,
    ) -> Result<RuntimePatch, ExternalGraphError> {
        self.install(expected, facts, false)
    }

    /// Replaces the external document incarnation and retires every prior native identity.
    pub fn reset(
        &self,
        expected: GraphVersion,
        facts: ExternalGraphFacts,
    ) -> Result<RuntimePatch, ExternalGraphError> {
        self.install(expected, facts, true)
    }

    pub fn live_view_count(&self) -> usize {
        self.shared.views.live_count()
    }

    fn install(
        &self,
        expected: GraphVersion,
        facts: ExternalGraphFacts,
        reset: bool,
    ) -> Result<RuntimePatch, ExternalGraphError> {
        if self.shared.notifications.draining.get() || self.shared.publishing.replace(true) {
            return Err(ExternalGraphError::ReentrantPublication);
        }
        let guard = PublicationGuard(&self.shared.publishing);
        let (patch, sessions, previous_facts) = {
            let mut state = self
                .shared
                .state
                .try_borrow_mut()
                .map_err(|_| GraphRuntimeError::Busy)?;
            let current = state.read.snapshot().version();
            if expected != current {
                return Err(ExternalGraphError::StalePublication { expected, current });
            }
            if !reset && state.read.graph.graph_id() != facts.graph.graph_id() {
                return Err(ExternalGraphError::GraphIdentityChanged {
                    expected: state.read.graph.graph_id(),
                    actual: facts.graph.graph_id(),
                });
            }
            let revision = state
                .read
                .revision
                .checked_add(1)
                .ok_or(GraphRuntimeError::RevisionExhausted)?;
            let epoch = if reset {
                state
                    .read
                    .document_epoch
                    .checked_add(1)
                    .ok_or(GraphRuntimeError::DocumentEpochExhausted)?
            } else {
                state.read.document_epoch
            };
            let (read, next_incarnation) = prepare_read(
                state.read.provenance,
                state.read.policy,
                &facts,
                (!reset).then_some(&state),
                revision,
                epoch,
                state.next_incarnation,
            )?;
            let changed_nodes = changed_incarnations(&state.facts.nodes, &facts.nodes, reset);
            let changed_ports = changed_incarnations(&state.facts.ports, &facts.ports, reset);
            let changed_edges = changed_incarnations(&state.facts.edges, &facts.edges, reset);
            let incarnation_delta = changed_nodes
                .iter()
                .map(|node| (*node, read.incarnations.get(node).copied()))
                .collect::<BTreeMap<NodeId, Option<NodeIncarnation>>>();
            let patch = if reset {
                RuntimePatch::document_reset(
                    &state.read.graph,
                    state.read.revision,
                    revision,
                    epoch,
                    read.snapshot(),
                    incarnation_delta,
                )
            } else {
                let (deltas, impact) = impact::publication_impact(
                    &state.read.graph,
                    &read.graph,
                    &changed_nodes,
                    &changed_ports,
                    &changed_edges,
                );
                RuntimePatch::incremental(
                    state.read.revision,
                    revision,
                    epoch,
                    read.snapshot(),
                    deltas,
                    impact,
                    incarnation_delta,
                )
            };
            let sessions = self.shared.views.collect_open_for_patch();
            state.read = read;
            let previous_facts = std::mem::replace(&mut state.facts, Arc::new(facts));
            state.next_incarnation = next_incarnation;
            (patch, sessions, previous_facts)
        };
        self.shared
            .notifications
            .apply_and_queue_patch(&patch, &sessions);
        let mut panics = PanicCollector::default();
        panics.catch(|| drop(previous_facts));
        drop(guard);
        panics.record(self.shared.notifications.drain(None));
        panics.resume();
        Ok(patch)
    }
}

impl Drop for ExternalGraphDocument {
    fn drop(&mut self) {
        self.shared.alive.set(false);
        self.shared.notifications.queue.borrow_mut().clear();
        let sessions = self.shared.views.take_registered();
        let terminalizations = sessions
            .iter()
            .map(|session| session.install_terminal(ViewCloseReason::RuntimeDropped))
            .collect::<Vec<_>>();
        for (session, terminalization) in sessions.iter().zip(terminalizations) {
            suppress(session.publish_terminal(terminalization));
        }
    }
}

struct PublicationGuard<'a>(&'a Cell<bool>);

impl Drop for PublicationGuard<'_> {
    fn drop(&mut self) {
        self.0.set(false);
    }
}

fn changed_incarnations<Identity: Copy + Ord>(
    before: &BTreeMap<Identity, u64>,
    after: &BTreeMap<Identity, u64>,
    reset: bool,
) -> BTreeSet<Identity> {
    before
        .keys()
        .chain(after.keys())
        .copied()
        .filter(|identity| reset || before.get(identity) != after.get(identity))
        .collect()
}

fn prepare_read(
    provenance: RuntimeProvenance,
    policy: GraphRuntimePolicy,
    facts: &ExternalGraphFacts,
    previous: Option<&ExternalState>,
    revision: GraphRevision,
    document_epoch: u64,
    mut next: u64,
) -> Result<(GraphReadState, u64), GraphRuntimeError> {
    let mut incarnations = NodeIncarnationMap::new_sync();
    for (node, identity) in &facts.nodes {
        let retained = previous
            .filter(|old| old.facts.nodes.get(node) == Some(identity))
            .and_then(|old| old.read.incarnations.get(node).copied());
        let incarnation = match retained {
            Some(value) => value,
            None => allocate_incarnation(&mut next, revision)?,
        };
        incarnations.insert_mut(*node, incarnation);
    }
    let mut port_incarnations = PortIncarnationMap::new_sync();
    for (port, identity) in &facts.ports {
        let retained = previous
            .filter(|old| old.facts.ports.get(port) == Some(identity))
            .and_then(|old| old.read.port_incarnations.get(port).cloned());
        let incarnation = match retained {
            Some(value) => value,
            None => PortIncarnationEntry(allocate_port_incarnation(&mut next, revision)?),
        };
        port_incarnations.insert_mut(*port, incarnation);
    }
    let mut edge_incarnations = EdgeIncarnationMap::new_sync();
    for (edge, identity) in &facts.edges {
        let retained = previous
            .filter(|old| old.facts.edges.get(edge) == Some(identity))
            .and_then(|old| old.read.edge_incarnations.get(edge).cloned());
        let incarnation = match retained {
            Some(value) => value,
            None => EdgeIncarnationEntry(allocate_edge_incarnation(&mut next, revision)?),
        };
        edge_incarnations.insert_mut(*edge, incarnation);
    }
    Ok((
        GraphReadState {
            provenance,
            graph: Arc::clone(&facts.graph),
            revision,
            document_epoch,
            policy,
            index: GraphIndex::from_graph(&facts.graph),
            incarnations,
            edge_incarnations,
            port_incarnations,
        },
        next,
    ))
}
