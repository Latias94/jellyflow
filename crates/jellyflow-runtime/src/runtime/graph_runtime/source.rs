use std::collections::{BTreeMap, BTreeSet};
use std::rc::{Rc, Weak};
use std::sync::Arc;

use jellyflow_core::core::{EdgeId, NodeId, PortId};

use crate::runtime::view_session::ViewId;

use super::external::ExternalShared;
use super::index::IncidentNodeQuery;
use super::notifications::NotificationBatchGuard;
use super::{
    AdapterFrameNodeFacts, AdapterNodeRuntimeFacts, ConnectionAdmissionCursor,
    ConnectionAdmissionOutcome, EdgeInstanceKey, ExternalGraphFacts, GraphReadState,
    GraphRuntimeError, GraphRuntimePolicy, GraphSnapshot, GraphVersion, NodeLifetimeKey,
    PortConnectionDragQueryOutcome, PortConnectionFacts, PortConnectionQueryResult,
    PortConnectionSummary, PortConnectionSummaryBatch, PortInstanceKey, RuntimeShared,
};

#[derive(Clone)]
pub(crate) enum WeakGraphSource {
    Runtime(Weak<RuntimeShared>),
    External(Weak<ExternalShared>),
}

impl WeakGraphSource {
    pub(crate) fn upgrade(&self) -> Option<GraphSource> {
        match self {
            Self::Runtime(source) => source.upgrade().map(GraphSource::Runtime),
            Self::External(source) => source.upgrade().map(GraphSource::External),
        }
    }
}

pub(crate) enum GraphSource {
    Runtime(Rc<RuntimeShared>),
    External(Rc<ExternalShared>),
}

impl GraphSource {
    pub(crate) fn is_alive(&self) -> bool {
        match self {
            Self::Runtime(source) => source.alive.get(),
            Self::External(source) => source.alive.get(),
        }
    }

    fn read<ResultValue>(
        &self,
        query: impl FnOnce(&GraphReadState) -> ResultValue,
    ) -> Result<ResultValue, GraphRuntimeError> {
        if !self.is_alive() {
            return Err(GraphRuntimeError::RuntimeUnavailable);
        }
        match self {
            Self::Runtime(source) => {
                let state = source
                    .state
                    .try_borrow()
                    .map_err(|_| GraphRuntimeError::Busy)?;
                Ok(query(&state.read))
            }
            Self::External(source) => {
                let state = source
                    .state
                    .try_borrow()
                    .map_err(|_| GraphRuntimeError::Busy)?;
                Ok(query(&state.read))
            }
        }
    }

    pub(crate) fn snapshot(&self) -> Result<GraphSnapshot, GraphRuntimeError> {
        self.read(GraphReadState::snapshot)
    }

    /// Captures graph identity and optional external facts under one source read borrow.
    pub(crate) fn mutation_binding_snapshot(
        &self,
    ) -> Result<(GraphSnapshot, Option<Arc<ExternalGraphFacts>>), GraphRuntimeError> {
        if !self.is_alive() {
            return Err(GraphRuntimeError::RuntimeUnavailable);
        }
        match self {
            Self::Runtime(source) => {
                let state = source
                    .state
                    .try_borrow()
                    .map_err(|_| GraphRuntimeError::Busy)?;
                Ok((state.read.snapshot(), None))
            }
            Self::External(source) => {
                let state = source
                    .state
                    .try_borrow()
                    .map_err(|_| GraphRuntimeError::Busy)?;
                Ok((state.read.snapshot(), Some(Arc::clone(&state.facts))))
            }
        }
    }

    pub(crate) fn policy(&self) -> Result<GraphRuntimePolicy, GraphRuntimeError> {
        self.read(|state| state.policy)
    }

    pub(crate) fn node_lifetime_key(
        &self,
        node: NodeId,
    ) -> Result<Option<NodeLifetimeKey>, GraphRuntimeError> {
        self.read(|state| state.node_lifetime_key(node))
    }

    pub(crate) fn port_instance_key(
        &self,
        port: PortId,
    ) -> Result<Option<PortInstanceKey>, GraphRuntimeError> {
        self.read(|state| state.port_instance_key(port))
    }

    pub(crate) fn edge_instance_key(
        &self,
        edge: EdgeId,
    ) -> Result<Option<EdgeInstanceKey>, GraphRuntimeError> {
        self.read(|state| state.edge_instance_key(edge))
    }

    pub(crate) fn port_connection_summary(
        &self,
        port: PortId,
    ) -> Result<PortConnectionQueryResult<Option<PortConnectionSummary>>, GraphRuntimeError> {
        self.read(|state| state.port_connection_summary(port))
    }

    pub(crate) fn port_connection_summaries(
        &self,
        ports: &[PortId],
    ) -> Result<PortConnectionQueryResult<PortConnectionSummaryBatch>, GraphRuntimeError> {
        self.read(|state| state.port_connection_summaries(ports))
    }

    pub(crate) fn port_connection_facts(
        &self,
        port: PortId,
    ) -> Result<PortConnectionQueryResult<Option<PortConnectionFacts>>, GraphRuntimeError> {
        self.read(|state| state.port_connection_facts(port))
    }

    pub(crate) fn port_connection_drag_intent(
        &self,
        port: PortInstanceKey,
    ) -> Result<PortConnectionQueryResult<PortConnectionDragQueryOutcome>, GraphRuntimeError> {
        self.read(|state| state.port_connection_drag_intent(port))
    }

    pub(crate) fn adapter_node_facts(
        &self,
        nodes: &BTreeSet<NodeId>,
    ) -> Result<BTreeMap<NodeId, AdapterNodeRuntimeFacts>, GraphRuntimeError> {
        let port_nodes = nodes.iter().copied().collect::<Vec<_>>();
        self.read(|state| {
            state
                .adapter_frame_node_facts(nodes, &port_nodes, usize::MAX)
                .nodes
        })
    }

    pub(crate) fn adapter_frame_node_facts(
        &self,
        nodes: &BTreeSet<NodeId>,
        port_nodes_in_render_order: &[NodeId],
        port_scan_limit: usize,
    ) -> Result<AdapterFrameNodeFacts, GraphRuntimeError> {
        self.read(|state| {
            state.adapter_frame_node_facts(nodes, port_nodes_in_render_order, port_scan_limit)
        })
    }

    pub(crate) fn adapter_frame_incident_routing_dependencies(
        &self,
        nodes: &BTreeSet<NodeId>,
        excluded: &BTreeSet<NodeId>,
        node_limit: usize,
        scan_limit: usize,
    ) -> Result<IncidentNodeQuery, GraphRuntimeError> {
        self.read(|state| {
            state.adapter_frame_incident_routing_dependencies(
                nodes, excluded, node_limit, scan_limit,
            )
        })
    }

    pub(crate) fn advance_connection_admission(
        &self,
        cursor: &mut ConnectionAdmissionCursor,
        expected_version: GraphVersion,
        work_budget: usize,
    ) -> Result<ConnectionAdmissionOutcome, GraphRuntimeError> {
        if !self.is_alive() {
            return Err(GraphRuntimeError::RuntimeUnavailable);
        }
        match self {
            Self::Runtime(source) => {
                source.advance_connection_admission(cursor, expected_version, work_budget)
            }
            Self::External(_) => self.read(|state| {
                state.advance_connection_admission(cursor, expected_version, work_budget, true)
            }),
        }
    }

    pub(crate) fn defer_notifications(&self) -> NotificationBatchGuard<'_> {
        match self {
            Self::Runtime(source) => source.defer_notifications(),
            Self::External(source) => source.notifications.defer(None),
        }
    }

    pub(crate) fn unregister_view(&self, view: ViewId) {
        match self {
            Self::Runtime(source) => source.unregister_view(view),
            Self::External(source) => source.views.unregister(view),
        }
    }
}
