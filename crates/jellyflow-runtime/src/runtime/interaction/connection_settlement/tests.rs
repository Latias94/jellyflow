use std::sync::Arc;

use jellyflow_core::core::{
    CanvasPoint, CanvasRect, CanvasSize, Edge, EdgeId, EdgeKind, Graph, GraphBuilder, GraphId,
    Node, NodeId, NodeKindKey, Port, PortCapacity, PortDirection, PortId, PortKey, PortKind,
};
use jellyflow_core::interaction::NodeGraphConnectionMode;

use super::*;
use crate::runtime::adapter_protocol::{
    FrameRequest, RendererStamp, ViewPoint, ViewRect, ViewSize, side_anchor,
};
use crate::runtime::geometry::HandlePosition;
use crate::runtime::graph_runtime::{ExternalGraphDocument, ExternalGraphFacts};
use crate::runtime::view_session::{ViewSession, ViewSessionOptions};
use crate::schema::NodeCreation;

#[test]
fn canonical_allocation_waits_for_the_original_views_actual_route() {
    let (document, view) = external_document(graph(None, None));
    let before = document.snapshot().expect("original source snapshot");
    let intent = creation_intent(&view, &before).without_observation_inference();
    for _ in 0..2 {
        let current = document.snapshot().expect("intervening source snapshot");
        document
            .publish(current.version(), facts(graph(None, None)))
            .expect("intervening publication");
    }
    let current = document.snapshot().expect("pre-allocation source snapshot");
    let canonical_node = NodeId::from_u128(200);
    let canonical_port = PortId::from_u128(1200);
    let canonical_edge = EdgeId::from_u128(2100);
    let publication = document
        .publish(
            current.version(),
            facts(graph(
                Some((canonical_node, canonical_port)),
                Some(canonical_edge),
            )),
        )
        .expect("canonical allocation publication");
    let accepted = publication.snapshot();
    let proof = canonical_proof(accepted, canonical_edge, canonical_port);
    assert_ne!(
        accepted.revision(),
        intent.submission_revision().checked_add(1).unwrap(),
    );
    assert_eq!(proof.minimum_revision, accepted.revision());
    assert_eq!(proof.route().edge().edge(), canonical_edge);
    assert_eq!(proof.route().target().node(), canonical_node);
    assert_eq!(proof.route().target().port(), canonical_port);
    assert!(!intent.is_satisfied(accepted));
    assert!(ConnectionSettlementOwner::awaiting_publication(intent.clone(), accepted).is_none());
    let mut owner = ConnectionSettlementOwner::awaiting_proven_publication(intent, proof);
    assert_eq!(
        owner.reconcile(accepted, GraphRuntimePolicy::default()),
        ConnectionSettlementReconciliation::Pending,
    );
    assert_eq!(
        owner.required_nodes(accepted),
        BTreeSet::from([source_node(), canonical_node]),
    );
    assert!(!owner.can_retry());
    assert!(!owner.is_published(
        accepted,
        &view.geometry_snapshot().expect("unpublished geometry"),
    ));

    let other_view = document
        .attach_view(ViewSessionOptions::default())
        .expect("independent source view");
    publish_geometry(&other_view);
    let other_geometry = other_view.geometry_snapshot().expect("other view geometry");
    assert!(other_geometry.route(canonical_edge).is_some());
    assert!(!owner.is_published(accepted, &other_geometry));

    publish_geometry(&view);
    assert!(owner.is_published(
        accepted,
        &view.geometry_snapshot().expect("original view geometry"),
    ));
}

#[test]
fn later_publications_preserve_the_exact_canonical_proof_and_revision_floor() {
    let target = (NodeId::from_u128(200), PortId::from_u128(1200));
    let edge = EdgeId::from_u128(2100);
    let installed = graph(Some(target), Some(edge));
    let (document, view) = external_document(installed.clone());
    let before = document.snapshot().expect("earlier identical topology");
    let intent = creation_intent(&view, &before).without_observation_inference();
    let publication = document
        .publish(before.version(), facts(installed.clone()))
        .expect("exact accepted publication");
    let accepted = publication.snapshot();
    let proof = canonical_proof(accepted, edge, target.1);
    assert_eq!(
        before.edge_instance_key(edge),
        accepted.edge_instance_key(edge),
    );
    assert!(!proof.is_current(&before));
    let mut owner = ConnectionSettlementOwner::awaiting_proven_publication(intent, proof);
    assert_eq!(
        owner.reconcile(&before, GraphRuntimePolicy::default()),
        ConnectionSettlementReconciliation::Pending,
    );
    publish_geometry(&view);
    let geometry = view.geometry_snapshot().expect("accepted geometry");
    assert!(!owner.is_published(&before, &geometry));
    assert!(owner.is_published(accepted, &geometry));

    let later = document
        .publish(accepted.version(), facts(installed))
        .expect("later unchanged identities");
    assert!(later.snapshot().revision() > proof.minimum_revision);
    assert_eq!(
        owner.reconcile(later.snapshot(), GraphRuntimePolicy::default()),
        ConnectionSettlementReconciliation::Pending,
    );
    assert_eq!(owner.publication_proof(), Some(proof));
    assert!(owner.is_published(later.snapshot(), &geometry));
}

#[test]
fn canonical_proof_rejects_foreign_keys_and_reversed_endpoints() {
    let target = (NodeId::from_u128(200), PortId::from_u128(1200));
    let edge = EdgeId::from_u128(2100);
    let installed = graph(Some(target), Some(edge));
    let (document, _view) = external_document(installed.clone());
    let (foreign_document, _foreign_view) = external_document(installed);
    let snapshot = document.snapshot().expect("original source snapshot");
    let foreign = foreign_document
        .snapshot()
        .expect("foreign source snapshot");
    let current = canonical_proof(&snapshot, edge, target.1).route();
    let other = canonical_proof(&foreign, edge, target.1).route();

    for (edge, source, target) in [
        (other.edge(), current.source(), current.target()),
        (current.edge(), other.source(), current.target()),
        (current.edge(), current.source(), other.target()),
        (other.edge(), other.source(), other.target()),
        (current.edge(), current.target(), current.source()),
    ] {
        assert!(
            ConnectionPublicationProof::from_canonical(&snapshot, edge, source, target).is_none()
        );
    }
}

#[test]
fn retired_edge_proof_cannot_authorize_a_same_id_successor() {
    let target = (NodeId::from_u128(200), PortId::from_u128(1200));
    let edge = EdgeId::from_u128(2100);
    let installed = graph(Some(target), Some(edge));
    let (document, view) = external_document(installed.clone());
    let snapshot = document.snapshot().expect("original edge snapshot");
    let proof = canonical_proof(&snapshot, edge, target.1);
    let intent = creation_intent(&view, &snapshot).without_observation_inference();
    let mut owner = ConnectionSettlementOwner::awaiting_proven_publication(intent, proof);
    publish_geometry(&view);
    let original_geometry = view.geometry_snapshot().expect("original route geometry");
    assert!(owner.is_published(&snapshot, &original_geometry));

    let removed = document
        .publish(snapshot.version(), facts(graph(Some(target), None)))
        .expect("edge removal");
    assert_eq!(
        owner.reconcile(removed.snapshot(), GraphRuntimePolicy::default()),
        ConnectionSettlementReconciliation::OwnerRetired,
    );
    let restored = document
        .publish(removed.snapshot().version(), facts(installed))
        .expect("same-id edge restoration");
    let successor = restored.snapshot();
    assert_ne!(
        successor.edge_instance_key(edge),
        Some(proof.route().edge())
    );
    assert!(
        ConnectionPublicationProof::from_canonical(
            successor,
            proof.route().edge(),
            proof.route().source(),
            proof.route().target(),
        )
        .is_none()
    );
    assert_eq!(
        owner.reconcile(successor, GraphRuntimePolicy::default()),
        ConnectionSettlementReconciliation::OwnerRetired,
    );
    assert!(!owner.is_published(successor, &original_geometry));
    publish_geometry(&view);
    assert!(!owner.is_published(
        successor,
        &view.geometry_snapshot().expect("successor route geometry"),
    ));
    assert!(canonical_proof(successor, edge, target.1).is_current(successor));
}

#[test]
fn canonical_proof_rejects_coalesced_node_and_port_aba() {
    let target = (NodeId::from_u128(200), PortId::from_u128(1200));
    let edge = EdgeId::from_u128(2100);
    for (changed_node, changed_port) in [
        (Some(source_node()), None),
        (Some(target.0), None),
        (None, Some(source_port())),
        (None, Some(target.1)),
    ] {
        let installed = graph(Some(target), Some(edge));
        let (document, view) = external_document(installed.clone());
        let snapshot = document.snapshot().expect("original endpoint snapshot");
        let proof = canonical_proof(&snapshot, edge, target.1);
        let intent = creation_intent(&view, &snapshot).without_observation_inference();
        let mut owner = ConnectionSettlementOwner::awaiting_proven_publication(intent, proof);
        let replacement = ExternalGraphFacts::new(
            Arc::new(installed.clone()),
            installed
                .nodes()
                .keys()
                .map(|node| (*node, if Some(*node) == changed_node { 2 } else { 1 })),
            installed
                .ports()
                .keys()
                .map(|port| (*port, if Some(*port) == changed_port { 2 } else { 1 })),
            installed.edges().keys().map(|edge| (*edge, 1)),
        )
        .expect("complete successor incarnation observations");
        let publication = document
            .publish(snapshot.version(), replacement)
            .expect("coalesced endpoint replacement");
        let successor = publication.snapshot();
        assert_eq!(
            snapshot
                .graph()
                .edge(&edge)
                .map(|edge| (edge.from, edge.to)),
            successor
                .graph()
                .edge(&edge)
                .map(|edge| (edge.from, edge.to)),
        );
        assert_eq!(
            snapshot.edge_instance_key(edge),
            successor.edge_instance_key(edge),
        );
        assert!(!proof.is_current(successor));
        assert!(
            ConnectionPublicationProof::from_canonical(
                successor,
                proof.route().edge(),
                proof.route().source(),
                proof.route().target(),
            )
            .is_none()
        );
        assert_eq!(
            owner.reconcile(successor, GraphRuntimePolicy::default()),
            ConnectionSettlementReconciliation::OwnerRetired,
        );
        publish_geometry(&view);
        assert!(
            !owner.is_published(
                successor,
                &view
                    .geometry_snapshot()
                    .expect("replacement endpoint geometry"),
            )
        );
    }
}

#[test]
fn source_reset_retires_canonical_proof_despite_identical_authored_ids() {
    let target = (NodeId::from_u128(200), PortId::from_u128(1200));
    let edge = EdgeId::from_u128(2100);
    let installed = graph(Some(target), Some(edge));
    let (document, view) = external_document(installed.clone());
    let snapshot = document.snapshot().expect("original document snapshot");
    let proof = canonical_proof(&snapshot, edge, target.1);
    let intent = creation_intent(&view, &snapshot).without_observation_inference();
    let mut owner = ConnectionSettlementOwner::awaiting_proven_publication(intent, proof);
    let replacement = document
        .reset(snapshot.version(), facts(installed))
        .expect("equal-value document replacement");
    assert!(!proof.is_current(replacement.snapshot()));
    assert_eq!(
        owner.reconcile(replacement.snapshot(), GraphRuntimePolicy::default()),
        ConnectionSettlementReconciliation::OwnerRetired,
    );
    publish_geometry(&view);
    assert!(
        !owner.is_published(
            replacement.snapshot(),
            &view
                .geometry_snapshot()
                .expect("replacement document geometry"),
        )
    );
}

#[test]
fn unknown_external_creation_never_adopts_coincidental_proposed_ids() {
    let (document, view) = external_document(graph(None, None));
    let before = document.snapshot().expect("unmodified source snapshot");
    let standalone = creation_intent(&view, &before);
    let external = standalone.clone().without_observation_inference();
    let proposed_edge = standalone.binding().edge_id();
    let proposed_target = standalone.target().port();
    let proposed_node = match standalone.target() {
        ConnectionCommitTarget::CreateFromWire { node, .. } => *node,
        ConnectionCommitTarget::Existing(_) => panic!("fixture proposes a node creation"),
    };
    let publication = document
        .publish(
            before.version(),
            facts(graph(
                Some((proposed_node, proposed_target)),
                Some(proposed_edge),
            )),
        )
        .expect("coincidental exact proposed topology");
    let coincidental = publication.snapshot();
    assert!(standalone.is_satisfied(coincidental));
    assert!(!external.is_satisfied(coincidental));
    assert!(
        !external
            .revalidated_at(before.revision())
            .is_satisfied(coincidental)
    );
    assert!(
        ConnectionSettlementOwner::awaiting_publication(external.clone(), coincidental).is_none()
    );
    let mut owner = ConnectionSettlementOwner::uncertain(external)
        .expect("unknown external creation retains the existing reconciler");
    assert_eq!(
        owner.reconcile(coincidental, GraphRuntimePolicy::default()),
        ConnectionSettlementReconciliation::OwnerRetired,
    );
    assert!(owner.publication_proof().is_none());
    assert!(!owner.can_retry());
    assert!(owner.retry_capability().is_none());
    assert!(matches!(
        owner.prepare_retry(coincidental.revision()),
        Err(ConnectionSettlementRetryError::NotReady),
    ));
}

#[test]
fn unknown_external_creation_has_no_retry_after_newer_unsatisfied_observations() {
    let (document, view) = external_document(graph(None, None));
    let before = document.snapshot().expect("original pending snapshot");
    let standalone = creation_intent(&view, &before);
    let mut standalone_owner =
        ConnectionSettlementOwner::uncertain(standalone.clone()).expect("standalone owner");
    let mut external_owner =
        ConnectionSettlementOwner::uncertain(standalone.without_observation_inference())
            .expect("external owner");
    assert!(!external_owner.can_retry());
    for _ in 0..2 {
        let current = document.snapshot().expect("current source snapshot");
        let publication = document
            .publish(current.version(), facts(graph(None, None)))
            .expect("newer observation without operation evidence");
        let observed = publication.snapshot();
        for owner in [&mut standalone_owner, &mut external_owner] {
            assert_eq!(
                owner.reconcile(observed, GraphRuntimePolicy::default()),
                ConnectionSettlementReconciliation::StateChanged,
            );
            assert_eq!(
                owner.resolution_kind(),
                Some(ConnectionSettlementResolutionKind::Uncertain),
            );
            assert!(owner.publication_proof().is_none());
        }
        assert!(standalone_owner.can_retry());
        assert!(!external_owner.can_retry());
        assert!(external_owner.retry_capability().is_none());
        assert!(matches!(
            external_owner.prepare_retry(observed.revision()),
            Err(ConnectionSettlementRetryError::NotReady),
        ));
        let refreshed = external_owner.intent.revalidated_at(observed.revision());
        assert!(!refreshed.infer_from_observations);
    }
}

fn canonical_proof(
    snapshot: &GraphSnapshot,
    edge: EdgeId,
    target: PortId,
) -> ConnectionPublicationProof {
    ConnectionPublicationProof::from_canonical(
        snapshot,
        snapshot.edge_instance_key(edge).expect("canonical edge"),
        snapshot
            .port_instance_key(source_port())
            .expect("canonical source port"),
        snapshot
            .port_instance_key(target)
            .expect("canonical target port"),
    )
    .expect("exact canonical route identities")
}

fn creation_intent(view: &ViewSession, snapshot: &GraphSnapshot) -> ConnectionSettlementIntent {
    let proposed_node = NodeId::from_u128(2);
    let proposed_port = PortId::from_u128(12);
    let creation = NodeCreation::from_parts_for_test(
        proposed_node,
        node(proposed_port, 200.0),
        vec![(proposed_port, port(proposed_node, PortDirection::In))],
    );
    let target = ConnectionCommitTarget::from_node_creation(snapshot, proposed_port, creation)
        .expect("uninstalled prospective node");
    ConnectionSettlementIntent::new(
        view.provenance().expect("original view provenance"),
        ConnectionGestureBinding::connect(
            snapshot
                .port_instance_key(source_port())
                .expect("original fixed port lifetime"),
            EdgeEndpoint::From,
            EdgeId::from_u128(21),
            NodeGraphConnectionMode::Strict,
        ),
        target,
        snapshot.revision(),
    )
}

fn external_document(graph: Graph) -> (ExternalGraphDocument, ViewSession) {
    let document = ExternalGraphDocument::new(
        Default::default(),
        GraphRuntimePolicy::default(),
        facts(graph),
    )
    .expect("valid external source");
    let view = document
        .attach_view(ViewSessionOptions::default())
        .expect("original source view");
    (document, view)
}

fn facts(graph: Graph) -> ExternalGraphFacts {
    let graph = Arc::new(graph);
    ExternalGraphFacts::new(
        Arc::clone(&graph),
        graph.nodes().keys().map(|node| (*node, 1)),
        graph.ports().keys().map(|port| (*port, 1)),
        graph.edges().keys().map(|edge| (*edge, 1)),
    )
    .expect("complete source incarnation observations")
}

fn source_node() -> NodeId {
    NodeId::from_u128(1)
}

fn source_port() -> PortId {
    PortId::from_u128(11)
}

fn graph(target: Option<(NodeId, PortId)>, edge: Option<EdgeId>) -> Graph {
    let mut builder = GraphBuilder::new(GraphId::from_u128(100))
        .with_node(source_node(), node(source_port(), 0.0))
        .with_port(source_port(), port(source_node(), PortDirection::Out));
    if let Some((target_node, target_port)) = target {
        builder = builder
            .with_node(target_node, node(target_port, 200.0))
            .with_port(target_port, port(target_node, PortDirection::In));
        if let Some(edge) = edge {
            builder =
                builder.with_edge(edge, Edge::new(EdgeKind::Data, source_port(), target_port));
        }
    }
    builder.build().expect("valid source graph")
}

fn node(port: PortId, position_x: f32) -> Node {
    Node {
        kind: NodeKindKey::new("test.connection"),
        kind_version: 1,
        pos: CanvasPoint {
            x: position_x,
            y: 0.0,
        },
        origin: None,
        selectable: None,
        draggable: None,
        connectable: None,
        deletable: None,
        parent: None,
        extent: None,
        expand_parent: None,
        size: Some(CanvasSize {
            width: 80.0,
            height: 80.0,
        }),
        hidden: false,
        collapsed: false,
        ports: vec![port],
        data: serde_json::Value::Null,
    }
}

fn port(node: NodeId, direction: PortDirection) -> Port {
    Port {
        node,
        key: PortKey::new("connection"),
        dir: direction,
        kind: PortKind::Data,
        capacity: PortCapacity::Multi,
        connectable: None,
        connectable_start: None,
        connectable_end: None,
        ty: None,
        data: serde_json::Value::Null,
    }
}

fn publish_geometry(view: &ViewSession) {
    let frame = view
        .frame(FrameRequest::new(
            CanvasRect {
                origin: CanvasPoint {
                    x: -100.0,
                    y: -100.0,
                },
                size: CanvasSize {
                    width: 600.0,
                    height: 300.0,
                },
            },
            RendererStamp::new("test.connection", 1),
        ))
        .expect("original view geometry frame");
    let collector = frame.collector();
    for node in frame.nodes() {
        let is_source = node.id() == source_node();
        let left = if is_source { 0.0 } else { 200.0 };
        let bounds = ViewRect::new(ViewPoint::new(left, 0.0), ViewSize::new(80.0, 80.0));
        let outward = if is_source {
            HandlePosition::Right
        } else {
            HandlePosition::Left
        };
        let ports = node.ports();
        let [port] = ports else {
            panic!("fixture nodes each contain one real port");
        };
        let port_bounds = ViewRect::new(
            ViewPoint::new(if is_source { left + 74.0 } else { left - 6.0 }, 34.0),
            ViewSize::new(12.0, 12.0),
        );
        let mut layout = node.begin_layout(bounds);
        layout
            .port_rendered(
                port.layout_target(),
                port_bounds,
                port_bounds,
                side_anchor(port_bounds, outward).expect("finite port bounds"),
                outward,
            )
            .expect("current real-port geometry");
        collector
            .layout(layout.finish().expect("complete real-port layout"))
            .expect("append complete node layout");
    }
    view.submit_feedback(collector.finish().expect("complete geometry feedback"))
        .expect("publish original view geometry");
}
