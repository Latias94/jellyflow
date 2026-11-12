use std::cell::{Cell, RefCell};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;
use std::sync::Arc;

use jellyflow_core::core::{
    CanvasPoint, CanvasRect, CanvasSize, Edge, EdgeId, EdgeKind, Graph, GraphBuilder, GraphId,
    Node, NodeId, NodeKindKey, Port, PortCapacity, PortDirection, PortId, PortKey, PortKind,
};
use jellyflow_runtime::commands::GraphCommand;
use jellyflow_runtime::geometry::{HandlePosition, ViewPoint, ViewRect, ViewSize};
use jellyflow_runtime::graph::{
    ExternalGraphDocument, ExternalGraphError, ExternalGraphFacts, ExternalIncarnationIssue,
    GraphRuntimeError, GraphRuntimePolicy, RuntimeFactKey, RuntimePatchKind,
};
use jellyflow_runtime::schema::NodeCatalog;
use jellyflow_runtime::view::{
    AdapterFrame, FeedbackCollectorError, FeedbackSubmissionError, FeedbackSubmissionFailure,
    FrameRequest, LayoutNodeStatus, NodeLayout, RendererStamp, ViewCloseReason, ViewSessionError,
    ViewSessionEvent, ViewSessionOptions,
};
use jellyflow_runtime::viewport::ViewportTransform;

#[path = "external_document/canonical_sizes.rs"]
mod canonical_sizes;

struct GraphFixture {
    graph: Arc<Graph>,
    nodes: [NodeId; 2],
    ports: [PortId; 2],
    edge: EdgeId,
}

impl GraphFixture {
    fn new() -> Self {
        let nodes = [NodeId::from_u128(0xe101), NodeId::from_u128(0xe102)];
        let ports = [PortId::from_u128(0xe201), PortId::from_u128(0xe202)];
        let edge = EdgeId::from_u128(0xe301);
        let mut builder = GraphBuilder::new(GraphId::from_u128(0xe001));
        for (index, (node, port)) in nodes.into_iter().zip(ports).enumerate() {
            builder.insert_node(
                node,
                Node {
                    kind: NodeKindKey::new("external.public"),
                    kind_version: 1,
                    pos: CanvasPoint {
                        x: 40.0 + index as f32 * 300.0,
                        y: 60.0,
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
                        width: 160.0,
                        height: 96.0,
                    }),
                    hidden: false,
                    collapsed: false,
                    ports: vec![port],
                    data: serde_json::json!({"label": "original"}),
                },
            );
            builder.insert_port(
                port,
                Port {
                    node,
                    key: PortKey::new(if index == 0 { "output" } else { "input" }),
                    dir: if index == 0 {
                        PortDirection::Out
                    } else {
                        PortDirection::In
                    },
                    kind: PortKind::Exec,
                    capacity: PortCapacity::Multi,
                    connectable: None,
                    connectable_start: None,
                    connectable_end: None,
                    ty: None,
                    data: serde_json::Value::Null,
                },
            );
        }
        builder.insert_edge(edge, Edge::new(EdgeKind::Exec, ports[0], ports[1]));
        Self {
            graph: Arc::new(builder.build().expect("valid external graph")),
            nodes,
            ports,
            edge,
        }
    }

    fn node_incarnations(&self) -> Vec<(NodeId, u64)> {
        vec![(self.nodes[0], 11), (self.nodes[1], 12)]
    }

    fn port_incarnations(&self) -> Vec<(PortId, u64)> {
        vec![(self.ports[0], 21), (self.ports[1], 22)]
    }

    fn edge_incarnations(&self) -> Vec<(EdgeId, u64)> {
        vec![(self.edge, 31)]
    }

    fn facts(&self) -> ExternalGraphFacts {
        ExternalGraphFacts::new(
            Arc::clone(&self.graph),
            self.node_incarnations(),
            self.port_incarnations(),
            self.edge_incarnations(),
        )
        .expect("complete external facts")
    }

    fn facts_with_label(&self, label: &str) -> ExternalGraphFacts {
        let mut builder = GraphBuilder::from_detached_graph(self.graph.as_ref().clone());
        builder.node_mut(&self.nodes[0]).expect("source node").data =
            serde_json::json!({"label": label});
        ExternalGraphFacts::new(
            Arc::new(builder.build().expect("updated external graph")),
            self.node_incarnations(),
            self.port_incarnations(),
            self.edge_incarnations(),
        )
        .expect("updated external facts")
    }

    fn document(&self) -> ExternalGraphDocument {
        ExternalGraphDocument::new(
            NodeCatalog::new(),
            GraphRuntimePolicy::default(),
            self.facts(),
        )
        .expect("external document")
    }
}

fn assert_incarnation_issue(
    result: Result<ExternalGraphFacts, ExternalGraphError>,
    expected_fact: RuntimeFactKey,
    expected_issue: ExternalIncarnationIssue,
) {
    match result.expect_err("invalid incarnation metadata must be rejected") {
        ExternalGraphError::InvalidIncarnation { fact, issue } => {
            assert_eq!(fact, expected_fact);
            assert_eq!(issue, expected_issue);
        }
        error => panic!("expected an exact incarnation error, got {error:?}"),
    }
}

fn frame_request() -> FrameRequest {
    FrameRequest::new(
        CanvasRect {
            origin: CanvasPoint::default(),
            size: CanvasSize {
                width: 1000.0,
                height: 800.0,
            },
        },
        RendererStamp::new("external.public", 1),
    )
}

fn source_node_layout(frame: &AdapterFrame, fixture: &GraphFixture, node_x: f32) -> NodeLayout {
    let node = frame
        .nodes()
        .iter()
        .find(|node| node.id() == fixture.nodes[0])
        .expect("materialized external source node");
    let port = node
        .ports()
        .iter()
        .find(|port| port.id() == fixture.ports[0])
        .expect("materialized external output");
    let mut layout = node.begin_layout(ViewRect::new(
        ViewPoint::new(node_x, 120.0),
        ViewSize::new(240.0, 144.0),
    ));
    layout
        .port_rendered(
            port.layout_target(),
            ViewRect::new(
                ViewPoint::new(node_x + 228.0, 180.0),
                ViewSize::new(12.0, 12.0),
            ),
            ViewRect::new(
                ViewPoint::new(node_x + 220.0, 172.0),
                ViewSize::new(28.0, 28.0),
            ),
            ViewPoint::new(node_x + 240.0, 186.0),
            HandlePosition::Right,
        )
        .expect("exact external output layout");
    layout.finish().expect("complete external node layout")
}

#[test]
fn node_incarnations_require_complete_unique_nonzero_known_metadata() {
    let fixture = GraphFixture::new();
    for issue in [
        ExternalIncarnationIssue::Missing,
        ExternalIncarnationIssue::Duplicate,
        ExternalIncarnationIssue::Zero,
        ExternalIncarnationIssue::Unknown,
    ] {
        let mut metadata = fixture.node_incarnations();
        let node = match issue {
            ExternalIncarnationIssue::Missing => metadata.remove(0).0,
            ExternalIncarnationIssue::Duplicate => {
                metadata.push((fixture.nodes[0], 111));
                fixture.nodes[0]
            }
            ExternalIncarnationIssue::Zero => {
                metadata[0].1 = 0;
                fixture.nodes[0]
            }
            ExternalIncarnationIssue::Unknown => {
                let unknown = NodeId::from_u128(0xeff1);
                metadata.push((unknown, 111));
                unknown
            }
        };
        assert_incarnation_issue(
            ExternalGraphFacts::new(
                Arc::clone(&fixture.graph),
                metadata,
                fixture.port_incarnations(),
                fixture.edge_incarnations(),
            ),
            RuntimeFactKey::Node(node),
            issue,
        );
    }
}

#[test]
fn port_incarnations_require_complete_unique_nonzero_known_metadata() {
    let fixture = GraphFixture::new();
    for issue in [
        ExternalIncarnationIssue::Missing,
        ExternalIncarnationIssue::Duplicate,
        ExternalIncarnationIssue::Zero,
        ExternalIncarnationIssue::Unknown,
    ] {
        let mut metadata = fixture.port_incarnations();
        let port = match issue {
            ExternalIncarnationIssue::Missing => metadata.remove(0).0,
            ExternalIncarnationIssue::Duplicate => {
                metadata.push((fixture.ports[0], 121));
                fixture.ports[0]
            }
            ExternalIncarnationIssue::Zero => {
                metadata[0].1 = 0;
                fixture.ports[0]
            }
            ExternalIncarnationIssue::Unknown => {
                let unknown = PortId::from_u128(0xeff2);
                metadata.push((unknown, 121));
                unknown
            }
        };
        assert_incarnation_issue(
            ExternalGraphFacts::new(
                Arc::clone(&fixture.graph),
                fixture.node_incarnations(),
                metadata,
                fixture.edge_incarnations(),
            ),
            RuntimeFactKey::Port(port),
            issue,
        );
    }
}

#[test]
fn edge_incarnations_require_complete_unique_nonzero_known_metadata() {
    let fixture = GraphFixture::new();
    for issue in [
        ExternalIncarnationIssue::Missing,
        ExternalIncarnationIssue::Duplicate,
        ExternalIncarnationIssue::Zero,
        ExternalIncarnationIssue::Unknown,
    ] {
        let mut metadata = fixture.edge_incarnations();
        let edge = match issue {
            ExternalIncarnationIssue::Missing => metadata.remove(0).0,
            ExternalIncarnationIssue::Duplicate => {
                metadata.push((fixture.edge, 131));
                fixture.edge
            }
            ExternalIncarnationIssue::Zero => {
                metadata[0].1 = 0;
                fixture.edge
            }
            ExternalIncarnationIssue::Unknown => {
                let unknown = EdgeId::from_u128(0xeff3);
                metadata.push((unknown, 131));
                unknown
            }
        };
        assert_incarnation_issue(
            ExternalGraphFacts::new(
                Arc::clone(&fixture.graph),
                fixture.node_incarnations(),
                fixture.port_incarnations(),
                metadata,
            ),
            RuntimeFactKey::Edge(edge),
            issue,
        );
    }
}

#[test]
fn invalid_graph_facts_leave_the_installed_snapshot_available_for_retry() {
    let fixture = GraphFixture::new();
    let document = fixture.document();
    let view = document.attach_view(ViewSessionOptions::default()).unwrap();
    let before = document.snapshot().unwrap();
    let mut invalid = GraphBuilder::from_detached_graph(fixture.graph.as_ref().clone());
    invalid.remove_port(&fixture.ports[0]);

    let error = ExternalGraphFacts::new(
        Arc::new(invalid.build_unchecked()),
        fixture.node_incarnations(),
        fixture.port_incarnations(),
        fixture.edge_incarnations(),
    )
    .expect_err("dangling graph references cannot become published facts");

    match error {
        ExternalGraphError::Runtime(GraphRuntimeError::InvalidGraph { errors }) => {
            assert!(!errors.is_empty());
        }
        error => panic!("expected structural graph validation, got {error:?}"),
    }
    assert!(before.ptr_eq(&document.snapshot().unwrap()));
    assert!(before.ptr_eq(&view.graph_snapshot().unwrap()));
    assert_eq!(view.close_reason(), None);

    let patch = document
        .publish(before.version(), fixture.facts_with_label("valid retry"))
        .expect("valid publication after invalid fact construction");
    assert_eq!(patch.from_version(), before.version());
    assert_eq!(patch.to_revision(), before.revision() + 1);
    assert!(patch.snapshot().ptr_eq(&view.graph_snapshot().unwrap()));
}

#[test]
fn stale_and_foreign_versions_preserve_the_snapshot_and_allow_exact_retry() {
    let fixture = GraphFixture::new();
    let document = fixture.document();
    let foreign = fixture.document();
    let first = document.attach_view(ViewSessionOptions::default()).unwrap();
    let second = document.attach_view(ViewSessionOptions::default()).unwrap();
    let initial = document.snapshot().unwrap();
    let foreign_version = foreign.snapshot().unwrap().version();
    assert_eq!(initial.revision(), foreign_version.revision());
    assert_ne!(initial.provenance(), foreign_version.provenance());

    match document
        .publish(foreign_version, fixture.facts_with_label("foreign"))
        .expect_err("another source's version is not admission")
    {
        ExternalGraphError::StalePublication { expected, current } => {
            assert_eq!(expected, foreign_version);
            assert_eq!(current, initial.version());
        }
        error => panic!("expected foreign-version refusal, got {error:?}"),
    }
    assert!(initial.ptr_eq(&document.snapshot().unwrap()));
    assert!(initial.ptr_eq(&first.graph_snapshot().unwrap()));
    assert!(initial.ptr_eq(&second.graph_snapshot().unwrap()));

    document
        .publish(initial.version(), fixture.facts_with_label("first"))
        .expect("current version remains usable after foreign refusal");
    let current = document.snapshot().unwrap();
    match document
        .publish(initial.version(), fixture.facts_with_label("stale"))
        .expect_err("an old observation cannot overwrite the current source")
    {
        ExternalGraphError::StalePublication { expected, current } => {
            assert_eq!(expected, initial.version());
            assert_eq!(current, document.snapshot().unwrap().version());
        }
        error => panic!("expected stale-version refusal, got {error:?}"),
    }
    assert!(current.ptr_eq(&document.snapshot().unwrap()));
    assert!(current.ptr_eq(&first.graph_snapshot().unwrap()));
    assert!(current.ptr_eq(&second.graph_snapshot().unwrap()));
    assert_eq!(first.close_reason(), None);
    assert_eq!(second.close_reason(), None);

    let patch = document
        .publish(current.version(), fixture.facts_with_label("second"))
        .expect("current version remains usable after stale refusal");
    assert_eq!(patch.to_revision(), current.revision() + 1);
    assert!(patch.snapshot().ptr_eq(&first.graph_snapshot().unwrap()));
    assert!(patch.snapshot().ptr_eq(&second.graph_snapshot().unwrap()));
}

#[test]
fn incremental_graph_identity_change_is_atomic_and_does_not_stick_publication() {
    let fixture = GraphFixture::new();
    let document = fixture.document();
    let view = document.attach_view(ViewSessionOptions::default()).unwrap();
    let before = document.snapshot().unwrap();
    let foreign_graph = GraphId::from_u128(0xeff0);
    let foreign_facts =
        ExternalGraphFacts::new(Arc::new(Graph::new(foreign_graph)), [], [], []).unwrap();

    match document
        .publish(before.version(), foreign_facts)
        .expect_err("incremental publication cannot change document identity")
    {
        ExternalGraphError::GraphIdentityChanged { expected, actual } => {
            assert_eq!(expected, fixture.graph.graph_id());
            assert_eq!(actual, foreign_graph);
        }
        error => panic!("expected graph identity refusal, got {error:?}"),
    }
    assert!(before.ptr_eq(&document.snapshot().unwrap()));
    assert!(before.ptr_eq(&view.graph_snapshot().unwrap()));
    document
        .publish(before.version(), fixture.facts())
        .expect("failed graph identity admission releases the publication guard");
    assert_eq!(
        document.snapshot().unwrap().revision(),
        before.revision() + 1
    );
}

#[test]
fn repeated_reads_are_stable_and_equal_publication_retains_every_live_key() {
    let fixture = GraphFixture::new();
    let facts = fixture.facts();
    assert!(Arc::ptr_eq(facts.graph(), &fixture.graph));
    let document =
        ExternalGraphDocument::new(NodeCatalog::new(), GraphRuntimePolicy::default(), facts)
            .unwrap();
    let first = document.attach_view(ViewSessionOptions::default()).unwrap();
    let second = document.attach_view(ViewSessionOptions::default()).unwrap();
    let weak = first.downgrade();
    let before = document.snapshot().unwrap();
    for _iteration in 0..8 {
        assert!(before.ptr_eq(&document.snapshot().unwrap()));
        assert!(before.ptr_eq(&first.graph_snapshot().unwrap()));
        assert!(before.ptr_eq(&second.graph_snapshot().unwrap()));
        assert!(before.ptr_eq(&weak.graph_snapshot().unwrap()));
    }

    let patch = document.publish(before.version(), fixture.facts()).unwrap();
    let after = document.snapshot().unwrap();
    assert_eq!(patch.kind(), RuntimePatchKind::Incremental);
    assert_eq!(after.revision(), before.revision() + 1);
    assert_eq!(after.document_epoch(), before.document_epoch());
    assert_ne!(after.version(), before.version());
    assert!(!after.ptr_eq(&before));
    assert!(std::ptr::eq(before.graph(), after.graph()));
    assert!(after.ptr_eq(patch.snapshot()));
    assert!(after.ptr_eq(&first.graph_snapshot().unwrap()));
    assert!(after.ptr_eq(&second.graph_snapshot().unwrap()));
    assert!(after.ptr_eq(&weak.graph_snapshot().unwrap()));
    assert!(patch.facts().is_empty());
    assert_eq!(patch.node_lifetime_changes().count(), 0);
    for node in fixture.nodes {
        assert_eq!(
            after.node_lifetime_key(node),
            before.node_lifetime_key(node)
        );
    }
    for port in fixture.ports {
        assert_eq!(
            after.port_instance_key(port),
            before.port_instance_key(port)
        );
    }
    assert_eq!(
        after.edge_instance_key(fixture.edge),
        before.edge_instance_key(fixture.edge)
    );
    assert_eq!(document.live_view_count(), 2);
}

#[test]
fn reset_with_equal_ids_and_metadata_retires_all_previous_native_identities() {
    let fixture = GraphFixture::new();
    let document = fixture.document();
    let first = document.attach_view(ViewSessionOptions::default()).unwrap();
    let second = document.attach_view(ViewSessionOptions::default()).unwrap();
    let weak = first.downgrade();
    let before = document.snapshot().unwrap();

    let patch = document.reset(before.version(), fixture.facts()).unwrap();
    let after = document.snapshot().unwrap();

    assert_eq!(patch.kind(), RuntimePatchKind::DocumentReset);
    assert_eq!(after.revision(), before.revision() + 1);
    assert_eq!(after.document_epoch(), before.document_epoch() + 1);
    assert_eq!(after.provenance(), before.provenance());
    assert!(std::ptr::eq(before.graph(), after.graph()));
    assert!(after.ptr_eq(patch.snapshot()));
    assert!(after.ptr_eq(&first.graph_snapshot().unwrap()));
    assert!(after.ptr_eq(&second.graph_snapshot().unwrap()));
    assert!(after.ptr_eq(&weak.graph_snapshot().unwrap()));
    for node in fixture.nodes {
        let old_key = before.node_lifetime_key(node).unwrap();
        let new_key = after.node_lifetime_key(node).unwrap();
        assert_ne!(old_key, new_key);
        assert!(before.node_lifetime_is_current(old_key));
        assert!(!after.node_lifetime_is_current(old_key));
        assert!(after.node_lifetime_is_current(new_key));
        assert_eq!(patch.node_lifetime_change(node), Some(Some(new_key)));
    }
    for port in fixture.ports {
        let old_key = before.port_instance_key(port).unwrap();
        let new_key = after.port_instance_key(port).unwrap();
        assert_ne!(old_key, new_key);
        assert!(!after.port_instance_is_current(old_key));
        assert!(after.port_instance_is_current(new_key));
    }
    let old_edge = before.edge_instance_key(fixture.edge).unwrap();
    let new_edge = after.edge_instance_key(fixture.edge).unwrap();
    assert_ne!(old_edge, new_edge);
    assert!(!after.edge_instance_is_current(old_edge));
    assert!(after.edge_instance_is_current(new_edge));
    assert!(weak.is_open());
    assert_eq!(first.close_reason(), None);
    assert_eq!(second.close_reason(), None);
    assert_eq!(document.live_view_count(), 2);
}

#[test]
fn metadata_only_publication_detects_coalesced_replacement_without_a_reset() {
    let fixture = GraphFixture::new();
    let document = fixture.document();
    let view = document.attach_view(ViewSessionOptions::default()).unwrap();
    let before = document.snapshot().unwrap();
    let replacement = ExternalGraphFacts::new(
        Arc::clone(&fixture.graph),
        [(fixture.nodes[0], 101), (fixture.nodes[1], 12)],
        [(fixture.ports[0], 201), (fixture.ports[1], 22)],
        [(fixture.edge, 301)],
    )
    .unwrap();

    let patch = document.publish(before.version(), replacement).unwrap();
    let after = document.snapshot().unwrap();

    assert_eq!(patch.kind(), RuntimePatchKind::Incremental);
    assert_eq!(after.document_epoch(), before.document_epoch());
    assert!(std::ptr::eq(before.graph(), after.graph()));
    assert_ne!(
        after.node_lifetime_key(fixture.nodes[0]),
        before.node_lifetime_key(fixture.nodes[0])
    );
    assert_ne!(
        after.port_instance_key(fixture.ports[0]),
        before.port_instance_key(fixture.ports[0])
    );
    assert_ne!(
        after.edge_instance_key(fixture.edge),
        before.edge_instance_key(fixture.edge)
    );
    assert_eq!(
        after.node_lifetime_key(fixture.nodes[1]),
        before.node_lifetime_key(fixture.nodes[1])
    );
    assert_eq!(
        after.port_instance_key(fixture.ports[1]),
        before.port_instance_key(fixture.ports[1])
    );
    for fact in [
        RuntimeFactKey::Node(fixture.nodes[0]),
        RuntimeFactKey::Port(fixture.ports[0]),
        RuntimeFactKey::Edge(fixture.edge),
    ] {
        assert!(patch.facts().iter().any(|delta| delta.key() == fact));
    }
    assert!(after.ptr_eq(&view.graph_snapshot().unwrap()));
}

#[test]
fn dropping_the_source_terminalizes_both_views_and_their_weak_handles() {
    let fixture = GraphFixture::new();
    let document = fixture.document();
    let first = document.attach_view(ViewSessionOptions::default()).unwrap();
    let second = document.attach_view(ViewSessionOptions::default()).unwrap();
    let weak_first = first.downgrade();
    let weak_second = second.downgrade();
    let closed = Rc::new(RefCell::new(Vec::new()));
    for (index, view) in [&first, &second].into_iter().enumerate() {
        let closed = Rc::clone(&closed);
        view.subscribe(move |event| {
            if let ViewSessionEvent::Closed { reason } = event {
                closed.borrow_mut().push((index, reason));
            }
        })
        .unwrap();
    }
    let captured = document.snapshot().unwrap();
    assert!(weak_first.is_open());
    assert!(weak_second.is_open());
    assert_eq!(document.live_view_count(), 2);

    drop(document);

    assert_eq!(first.close_reason(), Some(ViewCloseReason::RuntimeDropped));
    assert_eq!(second.close_reason(), Some(ViewCloseReason::RuntimeDropped));
    assert!(!weak_first.is_open());
    assert!(!weak_second.is_open());
    for view in [&first, &second] {
        assert!(matches!(
            view.graph_snapshot(),
            Err(ViewSessionError::Closed {
                reason: ViewCloseReason::RuntimeDropped
            })
        ));
    }
    for weak in [&weak_first, &weak_second] {
        assert!(matches!(
            weak.graph_snapshot(),
            Err(ViewSessionError::Closed {
                reason: ViewCloseReason::RuntimeDropped
            })
        ));
    }
    let mut notifications = closed.borrow().clone();
    notifications.sort_by_key(|(index, _reason)| *index);
    assert_eq!(
        notifications,
        vec![
            (0, ViewCloseReason::RuntimeDropped),
            (1, ViewCloseReason::RuntimeDropped),
        ]
    );
    assert_eq!(captured.graph().nodes().len(), 2);
    assert_eq!(captured.graph().edges().len(), 1);
    assert!(captured.node_lifetime_key(fixture.nodes[0]).is_some());
    drop(first);
    drop(second);
    assert!(!weak_first.is_open());
    assert!(!weak_second.is_open());
    assert_eq!(closed.borrow().len(), 2);
}

#[test]
fn closing_one_view_unregisters_it_without_closing_the_source_or_other_view() {
    let fixture = GraphFixture::new();
    let document = fixture.document();
    let first = document.attach_view(ViewSessionOptions::default()).unwrap();
    let second = document.attach_view(ViewSessionOptions::default()).unwrap();
    let weak = first.downgrade();
    assert_eq!(document.live_view_count(), 2);

    assert_eq!(first.close().unwrap().reason(), ViewCloseReason::HostClosed);

    assert_eq!(document.live_view_count(), 1);
    assert!(!weak.is_open());
    assert!(matches!(
        weak.graph_snapshot(),
        Err(ViewSessionError::Closed {
            reason: ViewCloseReason::HostClosed
        })
    ));
    let before = document.snapshot().unwrap();
    let patch = document
        .publish(before.version(), fixture.facts_with_label("still live"))
        .unwrap();
    assert!(patch.snapshot().ptr_eq(&second.graph_snapshot().unwrap()));
    assert_eq!(second.close_reason(), None);
    drop(first);
    assert_eq!(document.live_view_count(), 1);
    drop(second);
    assert_eq!(document.live_view_count(), 0);
    assert!(patch.snapshot().ptr_eq(&document.snapshot().unwrap()));
}

#[test]
fn a_panicking_callback_does_not_starve_other_views_or_stick_publication() {
    let fixture = GraphFixture::new();
    let document = fixture.document();
    let first = document.attach_view(ViewSessionOptions::default()).unwrap();
    let second = document.attach_view(ViewSessionOptions::default()).unwrap();
    let panic_once = Rc::new(Cell::new(true));
    let callback_panic = Rc::clone(&panic_once);
    first
        .subscribe(move |event| {
            if matches!(event, ViewSessionEvent::RuntimePatched { .. })
                && callback_panic.replace(false)
            {
                panic!("external publication callback panic");
            }
        })
        .unwrap();
    let first_revisions = Rc::new(RefCell::new(Vec::new()));
    let first_observed = Rc::clone(&first_revisions);
    first
        .subscribe(move |event| {
            if let ViewSessionEvent::RuntimePatched { patch, .. } = event {
                first_observed.borrow_mut().push(patch.to_revision());
            }
        })
        .unwrap();
    let second_revisions = Rc::new(RefCell::new(Vec::new()));
    let second_observed = Rc::clone(&second_revisions);
    second
        .subscribe(move |event| {
            if let ViewSessionEvent::RuntimePatched { patch, .. } = event {
                second_observed.borrow_mut().push(patch.to_revision());
            }
        })
        .unwrap();
    let initial = document.snapshot().unwrap();

    let outcome = catch_unwind(AssertUnwindSafe(|| {
        document.publish(
            initial.version(),
            fixture.facts_with_label("published before panic"),
        )
    }));

    let panic = outcome.expect_err("the first callback panic must be resumed");
    assert_eq!(
        panic.downcast_ref::<&str>().copied(),
        Some("external publication callback panic")
    );
    let current = document.snapshot().unwrap();
    assert_eq!(current.revision(), initial.revision() + 1);
    assert_eq!(
        current.graph().node(&fixture.nodes[0]).unwrap().data["label"],
        "published before panic"
    );
    assert!(current.ptr_eq(&first.graph_snapshot().unwrap()));
    assert!(current.ptr_eq(&second.graph_snapshot().unwrap()));
    assert_eq!(*first_revisions.borrow(), vec![current.revision()]);
    assert_eq!(*second_revisions.borrow(), vec![current.revision()]);

    let patch = document
        .publish(
            current.version(),
            fixture.facts_with_label("published after panic"),
        )
        .expect("both publication and notification guards must recover from unwind");
    assert_eq!(patch.to_revision(), current.revision() + 1);
    assert_eq!(
        *first_revisions.borrow(),
        vec![current.revision(), patch.to_revision()]
    );
    assert_eq!(
        *second_revisions.borrow(),
        vec![current.revision(), patch.to_revision()]
    );
    assert!(patch.snapshot().ptr_eq(&first.graph_snapshot().unwrap()));
    assert!(patch.snapshot().ptr_eq(&second.graph_snapshot().unwrap()));
}

#[test]
fn callback_reentrant_publish_and_reset_are_refused_without_stale_state() {
    let fixture = GraphFixture::new();
    let document = Rc::new(fixture.document());
    let first = document.attach_view(ViewSessionOptions::default()).unwrap();
    let second = document.attach_view(ViewSessionOptions::default()).unwrap();
    let weak_source = Rc::downgrade(&document);
    let candidate = fixture.facts_with_label("must never be installed");
    let attempts = Rc::new(RefCell::new(Vec::new()));
    let recorded = Rc::clone(&attempts);
    first
        .subscribe(move |event| {
            let ViewSessionEvent::RuntimePatched { patch, .. } = event else {
                return;
            };
            let document = weak_source.upgrade().expect("source remains owned");
            let before = document.snapshot().unwrap();
            assert_eq!(before.version(), patch.to_version());
            let publish_refused = matches!(
                document.publish(before.version(), candidate.clone()),
                Err(ExternalGraphError::ReentrantPublication)
            );
            let reset_refused = matches!(
                document.reset(before.version(), candidate.clone()),
                Err(ExternalGraphError::ReentrantPublication)
            );
            let unchanged = before.ptr_eq(&document.snapshot().unwrap());
            recorded.borrow_mut().push((
                before.revision(),
                publish_refused,
                reset_refused,
                unchanged,
            ));
        })
        .unwrap();
    let initial = document.snapshot().unwrap();

    let first_patch = document
        .publish(
            initial.version(),
            fixture.facts_with_label("first outer publication"),
        )
        .unwrap();
    let second_patch = document
        .publish(
            first_patch.to_version(),
            fixture.facts_with_label("second outer publication"),
        )
        .expect("a rejected callback cannot leave a stuck publication guard");

    assert_eq!(
        *attempts.borrow(),
        vec![
            (initial.revision() + 1, true, true, true),
            (initial.revision() + 2, true, true, true),
        ]
    );
    assert_eq!(second_patch.to_revision(), initial.revision() + 2);
    let current = document.snapshot().unwrap();
    assert!(current.ptr_eq(&first.graph_snapshot().unwrap()));
    assert!(current.ptr_eq(&second.graph_snapshot().unwrap()));
    assert_eq!(
        current.graph().node(&fixture.nodes[0]).unwrap().data["label"],
        "second outer publication"
    );
}

#[test]
fn mixed_command_feedback_returns_its_original_packet_for_layout_only_retry() {
    let fixture = GraphFixture::new();
    let document = fixture.document();
    let view = document.attach_view(ViewSessionOptions::default()).unwrap();
    let weak = view.downgrade();
    let original = document.snapshot().unwrap();
    let frame = view.frame(frame_request()).unwrap();
    let collector = frame.collector();
    collector
        .layout(source_node_layout(&frame, &fixture, 80.0))
        .unwrap();
    let command = GraphCommand::set_node_data(
        original.version(),
        fixture.nodes[0],
        serde_json::json!({"label": "not external mutation authority"}),
    );
    let command_identity = command.identity().clone();
    collector.command(command).unwrap();

    let failure: FeedbackSubmissionFailure = view
        .submit_feedback(collector.finish().unwrap())
        .expect_err("external documents cannot execute runtime commands");

    assert!(matches!(
        failure.error(),
        FeedbackSubmissionError::Session(ViewSessionError::ExternalMutationRequired)
    ));
    assert!(original.ptr_eq(&document.snapshot().unwrap()));
    assert!(original.ptr_eq(&view.graph_snapshot().unwrap()));
    assert!(original.ptr_eq(&weak.graph_snapshot().unwrap()));
    assert_eq!(view.close_reason(), None);
    assert!(weak.is_open());
    let geometry = view.geometry_snapshot().unwrap();
    assert_eq!(geometry.layout_revision(), 0);
    assert!(geometry.node(fixture.nodes[0]).is_none());
    assert!(geometry.port(fixture.ports[0]).is_none());

    let (error, reusable) = failure.into_parts();
    assert!(matches!(
        error,
        FeedbackSubmissionError::Session(ViewSessionError::ExternalMutationRequired)
    ));
    let (layout_feedback, commands) = reusable
        .expect("pre-admission refusal returns ownership of the original feedback")
        .split_commands();
    assert_eq!(commands.len(), 1);
    assert_eq!(commands[0].identity(), &command_identity);
    assert!(matches!(
        collector.finish(),
        Err(FeedbackCollectorError::CollectorClosed)
    ));
    assert!(matches!(
        frame.collector().finish(),
        Err(FeedbackCollectorError::CollectorClosed)
    ));
    assert!(matches!(
        collector.layout(source_node_layout(&frame, &fixture, 80.0)),
        Err(FeedbackCollectorError::CollectorClosed)
    ));

    let receipt = view
        .submit_feedback(layout_feedback)
        .expect("the returned original token still admits its original layout");

    assert_eq!(receipt.command_completions().count(), 0);
    let layouts = receipt.layout_receipts().collect::<Vec<_>>();
    assert_eq!(layouts.len(), 1);
    assert_eq!(layouts[0].node(), fixture.nodes[0]);
    assert_eq!(layouts[0].status(), Some(LayoutNodeStatus::Published));
    let publication = receipt.publication().unwrap();
    assert_eq!(publication.before_revision(), 0);
    assert_eq!(publication.after_revision(), 1);
    assert_eq!(publication.published_nodes(), &[fixture.nodes[0]]);
    let geometry = view.geometry_snapshot().unwrap();
    assert_eq!(geometry.layout_revision(), 1);
    let node = geometry.node(fixture.nodes[0]).unwrap();
    assert!(node.is_fresh());
    assert_eq!(
        node.lifetime(),
        original.node_lifetime_key(fixture.nodes[0]).unwrap()
    );
    assert_eq!(
        node.bounds(),
        CanvasRect {
            origin: CanvasPoint { x: 80.0, y: 120.0 },
            size: CanvasSize {
                width: 240.0,
                height: 144.0,
            },
        }
    );
    let port = geometry.port(fixture.ports[0]).unwrap();
    assert_eq!(port.node(), fixture.nodes[0]);
    assert_eq!(
        port.visual_bounds(),
        CanvasRect {
            origin: CanvasPoint { x: 308.0, y: 180.0 },
            size: CanvasSize {
                width: 12.0,
                height: 12.0,
            },
        }
    );
    assert_eq!(
        port.hit_bounds(),
        Some(CanvasRect {
            origin: CanvasPoint { x: 300.0, y: 172.0 },
            size: CanvasSize {
                width: 28.0,
                height: 28.0,
            },
        })
    );
    assert_eq!(port.route_anchor(), CanvasPoint { x: 320.0, y: 186.0 });
    assert_eq!(port.outward(), HandlePosition::Right);
    assert!(original.ptr_eq(&document.snapshot().unwrap()));
    assert!(original.ptr_eq(&view.graph_snapshot().unwrap()));
    assert!(original.ptr_eq(&weak.graph_snapshot().unwrap()));
    assert_eq!(view.close_reason(), None);
    assert!(weak.is_open());
    assert!(matches!(
        collector.finish(),
        Err(FeedbackCollectorError::CollectorClosed)
    ));
}

#[test]
fn layout_only_feedback_publishes_exact_view_local_geometry_without_source_writes() {
    let fixture = GraphFixture::new();
    let document = fixture.document();
    let first = document.attach_view(ViewSessionOptions::default()).unwrap();
    let second = document.attach_view(ViewSessionOptions::default()).unwrap();
    let original = document.snapshot().unwrap();
    for (view, node_x) in [(&first, 80.0), (&second, 400.0)] {
        let frame = view.frame(frame_request()).unwrap();
        assert_eq!(frame.graph_version(), original.version());
        assert_eq!(
            frame.transform(),
            ViewportTransform::new(CanvasPoint { x: 0.0, y: 0.0 }, 1.0).unwrap()
        );
        let frame_node = frame
            .nodes()
            .iter()
            .find(|node| node.id() == fixture.nodes[0])
            .unwrap();
        assert_eq!(
            frame_node.instance().lifetime(),
            original.node_lifetime_key(fixture.nodes[0]).unwrap()
        );
        let collector = frame.collector();
        collector
            .layout(source_node_layout(&frame, &fixture, node_x))
            .unwrap();

        let receipt = view.submit_feedback(collector.finish().unwrap()).unwrap();

        assert_eq!(receipt.command_completions().count(), 0);
        let layouts = receipt.layout_receipts().collect::<Vec<_>>();
        assert_eq!(layouts.len(), 1);
        assert_eq!(layouts[0].node(), fixture.nodes[0]);
        assert_eq!(layouts[0].status(), Some(LayoutNodeStatus::Published));
        let publication = receipt.publication().unwrap();
        assert_eq!(publication.before_revision(), 0);
        assert_eq!(publication.after_revision(), 1);
        assert_eq!(publication.published_nodes(), &[fixture.nodes[0]]);
        let geometry = view.geometry_snapshot().unwrap();
        assert_eq!(geometry.layout_revision(), 1);
        let node = geometry.node(fixture.nodes[0]).unwrap();
        assert!(node.is_fresh());
        assert_eq!(
            node.bounds(),
            CanvasRect {
                origin: CanvasPoint {
                    x: node_x,
                    y: 120.0
                },
                size: CanvasSize {
                    width: 240.0,
                    height: 144.0,
                },
            }
        );
        let port = geometry.port(fixture.ports[0]).unwrap();
        assert_eq!(port.node(), fixture.nodes[0]);
        assert_eq!(
            port.visual_bounds(),
            CanvasRect {
                origin: CanvasPoint {
                    x: node_x + 228.0,
                    y: 180.0,
                },
                size: CanvasSize {
                    width: 12.0,
                    height: 12.0,
                },
            }
        );
        assert_eq!(
            port.hit_bounds(),
            Some(CanvasRect {
                origin: CanvasPoint {
                    x: node_x + 220.0,
                    y: 172.0,
                },
                size: CanvasSize {
                    width: 28.0,
                    height: 28.0,
                },
            })
        );
        assert_eq!(
            port.route_anchor(),
            CanvasPoint {
                x: node_x + 240.0,
                y: 186.0,
            }
        );
        assert_eq!(port.outward(), HandlePosition::Right);
        assert!(original.ptr_eq(&view.graph_snapshot().unwrap()));
        assert!(original.ptr_eq(&document.snapshot().unwrap()));
    }
    assert_eq!(
        first
            .geometry_snapshot()
            .unwrap()
            .node(fixture.nodes[0])
            .unwrap()
            .bounds()
            .origin
            .x,
        80.0
    );
    assert_eq!(
        second
            .geometry_snapshot()
            .unwrap()
            .node(fixture.nodes[0])
            .unwrap()
            .bounds()
            .origin
            .x,
        400.0
    );
    assert_eq!(
        original.graph().node(&fixture.nodes[0]).unwrap().size,
        Some(CanvasSize {
            width: 160.0,
            height: 96.0,
        })
    );
}
