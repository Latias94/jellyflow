use std::collections::BTreeMap;
use std::sync::{Arc, LazyLock};

use jellyflow_core::core::{
    CanvasPoint, CanvasRect, CanvasSize, Edge, EdgeId, EdgeKind, GraphBuilder, GraphId, Node,
    NodeId, NodeKindKey, Port, PortCapacity, PortDirection, PortId, PortKey, PortKind,
};
use jellyflow_core::interaction::NodeGraphConnectionMode;
use jellyflow_runtime::geometry::{HandlePosition, ViewPoint, ViewRect, ViewSize};
use jellyflow_runtime::graph::{
    EdgeEndpoint, ExternalGraphDocument, ExternalGraphFacts, GraphRuntimePolicy, RuntimePatch,
};
use jellyflow_runtime::interaction::{
    BoundInteractionSubmission, CanvasInteractionConfig, CanvasInteractionEffect,
    CanvasInteractionSession, CanvasInteractionUpdate, CanvasPressTarget, ExternalGraphRequest,
    GraphMutationIntent, InteractionGraphSubmission, InteractionSubmissionSettlementEvidence,
    InteractionSubmissionSettlementResult, NodeNudgeDirection,
};
use jellyflow_runtime::schema::{NodeCatalog, NodeCreation, NodeKindSpec, NodePortSpec};
use jellyflow_runtime::view::{
    FrameFeedback, FrameRequest, RendererStamp, ViewSession, ViewSessionOptions,
};

pub static SOURCE: LazyLock<NodeId> = LazyLock::new(|| NodeId::from_u128(0xa101));
pub static TARGET: LazyLock<NodeId> = LazyLock::new(|| NodeId::from_u128(0xa102));
pub static SPARE: LazyLock<NodeId> = LazyLock::new(|| NodeId::from_u128(0xa103));
pub static OUTPUT: LazyLock<PortId> = LazyLock::new(|| PortId::from_u128(0xa201));
pub static INPUT: LazyLock<PortId> = LazyLock::new(|| PortId::from_u128(0xa202));
pub static SPARE_INPUT: LazyLock<PortId> = LazyLock::new(|| PortId::from_u128(0xa203));
pub static PROPOSED_EDGE: LazyLock<EdgeId> = LazyLock::new(|| EdgeId::from_u128(0xa301));
pub static CANONICAL_EDGE: LazyLock<EdgeId> = LazyLock::new(|| EdgeId::from_u128(0xa302));
pub static OTHER_EDGE: LazyLock<EdgeId> = LazyLock::new(|| EdgeId::from_u128(0xa303));
pub static PROPOSED_NODE: LazyLock<NodeId> = LazyLock::new(|| NodeId::from_u128(0xa401));
pub static PROPOSED_PORT: LazyLock<PortId> = LazyLock::new(|| PortId::from_u128(0xa402));
pub static PROPOSED_OTHER_PORT: LazyLock<PortId> = LazyLock::new(|| PortId::from_u128(0xa403));
pub static CANONICAL_NODE: LazyLock<NodeId> = LazyLock::new(|| NodeId::from_u128(0xa501));
pub static CANONICAL_PORT: LazyLock<PortId> = LazyLock::new(|| PortId::from_u128(0xa502));
pub static CANONICAL_OTHER_PORT: LazyLock<PortId> = LazyLock::new(|| PortId::from_u128(0xa503));

pub struct OwnerBasis {
    pub revision: u64,
    pub label: String,
}

#[derive(Clone)]
pub struct Facts {
    pub nodes: BTreeMap<NodeId, (Node, u64)>,
    pub ports: BTreeMap<PortId, (Port, u64)>,
    pub edges: BTreeMap<EdgeId, (Edge, u64)>,
    pub basis: Arc<OwnerBasis>,
}

impl Facts {
    pub fn new() -> Self {
        let mut facts = Self {
            nodes: BTreeMap::new(),
            ports: BTreeMap::new(),
            edges: BTreeMap::new(),
            basis: Arc::new(OwnerBasis {
                revision: 7,
                label: "original domain observation".to_owned(),
            }),
        };
        for (index, (node, port, direction)) in [
            (*SOURCE, *OUTPUT, PortDirection::Out),
            (*TARGET, *INPUT, PortDirection::In),
            (*SPARE, *SPARE_INPUT, PortDirection::In),
        ]
        .into_iter()
        .enumerate()
        {
            facts.nodes.insert(
                node,
                (
                    Node {
                        kind: NodeKindKey::new("external.existing"),
                        kind_version: 1,
                        pos: CanvasPoint {
                            x: 40.0 + index as f32 * 260.0,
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
                        data: serde_json::Value::Null,
                    },
                    index as u64 + 11,
                ),
            );
            facts.ports.insert(
                port,
                (
                    Port {
                        node,
                        key: PortKey::new(if direction == PortDirection::Out {
                            "output"
                        } else {
                            "input"
                        }),
                        dir: direction,
                        kind: PortKind::Exec,
                        capacity: PortCapacity::Multi,
                        connectable: None,
                        connectable_start: None,
                        connectable_end: None,
                        ty: None,
                        data: serde_json::Value::Null,
                    },
                    index as u64 + 21,
                ),
            );
        }
        facts
    }

    pub fn observation(&self) -> ExternalGraphFacts {
        let mut builder = GraphBuilder::new(GraphId::from_u128(0xa001));
        for (node, (model, _)) in &self.nodes {
            builder.insert_node(*node, model.clone());
        }
        for (port, (model, _)) in &self.ports {
            builder.insert_port(*port, model.clone());
        }
        for (edge, (model, _)) in &self.edges {
            builder.insert_edge(*edge, model.clone());
        }
        ExternalGraphFacts::new(
            Arc::new(builder.build().expect("valid immutable external facts")),
            self.nodes.iter().map(|(node, (_, epoch))| (*node, *epoch)),
            self.ports.iter().map(|(port, (_, epoch))| (*port, *epoch)),
            self.edges.iter().map(|(edge, (_, epoch))| (*edge, *epoch)),
        )
        .expect("complete external incarnations")
        .with_owner_basis(Arc::clone(&self.basis))
    }

    pub fn next_basis(&mut self) {
        self.basis = Arc::new(OwnerBasis {
            revision: self.basis.revision + 1,
            label: "successor domain observation".to_owned(),
        });
    }

    pub fn apply_move(&mut self, request: &ExternalGraphRequest) {
        let GraphMutationIntent::MoveNodes(edits) = request.intent() else {
            panic!("expected a typed node move");
        };
        assert!(!edits.is_empty());
        for edit in edits {
            let (node, _) = self.nodes.get_mut(&edit.node()).expect("moved source node");
            if let Some(position) = edit.position() {
                node.pos = position;
            }
            if let Some(size) = edit.size() {
                node.size = size;
            }
        }
        self.next_basis();
    }

    pub fn connect(&mut self, edge: EdgeId, from: PortId, to: PortId) {
        assert!(
            self.edges
                .insert(edge, (Edge::new(EdgeKind::Exec, from, to), 31))
                .is_none()
        );
    }

    pub fn add_creation(&mut self, creation: &NodeCreation, node: NodeId, port: PortId) {
        assert_eq!(creation.ports().len(), 1);
        self.add_mapped_creation(creation, node, &[(creation.ports()[0].0, port)]);
    }

    pub fn add_mapped_creation(
        &mut self,
        creation: &NodeCreation,
        node: NodeId,
        mapping: &[(PortId, PortId)],
    ) {
        assert_eq!(creation.ports().len(), mapping.len());
        let mut model = creation.node().clone();
        model.ports = creation
            .node()
            .ports
            .iter()
            .map(|port| {
                mapping
                    .iter()
                    .find(|(proposed, _)| proposed == port)
                    .unwrap()
                    .1
            })
            .collect();
        for (proposed, original) in creation.ports() {
            let canonical = mapping.iter().find(|(port, _)| port == proposed).unwrap().1;
            let mut port_model = original.clone();
            port_model.node = node;
            assert!(self.ports.insert(canonical, (port_model, 51)).is_none());
        }
        assert!(self.nodes.insert(node, (model, 41)).is_none());
    }
}

pub struct Fixture {
    pub facts: Facts,
    pub document: ExternalGraphDocument,
    pub first: ViewSession,
    pub second: ViewSession,
}

impl Fixture {
    pub fn new() -> Self {
        Self::with_facts(Facts::new())
    }

    pub fn with_facts(facts: Facts) -> Self {
        let document = ExternalGraphDocument::new(
            catalog(),
            GraphRuntimePolicy::default(),
            facts.observation(),
        )
        .expect("external source");
        let first = document
            .attach_view(ViewSessionOptions::default())
            .expect("first independent view");
        let second = document
            .attach_view(ViewSessionOptions::default())
            .expect("second independent view");
        Self {
            facts,
            document,
            first,
            second,
        }
    }

    pub fn publish(&self) -> RuntimePatch {
        self.document
            .publish(
                self.document.snapshot().expect("current source").version(),
                self.facts.observation(),
            )
            .expect("external owner publication")
    }
}

pub fn catalog() -> NodeCatalog {
    let mut catalog = NodeCatalog::new();
    catalog
        .register(
            NodeKindSpec::builder("external.created")
                .port(NodePortSpec::new(
                    PortKey::new("input"),
                    PortDirection::In,
                    PortKind::Exec,
                    PortCapacity::Multi,
                ))
                .build(),
        )
        .expect("creation recipe");
    catalog
        .register(
            NodeKindSpec::builder("external.output.created")
                .ports(["first", "second"].map(|key| {
                    NodePortSpec::new(
                        PortKey::new(key),
                        PortDirection::Out,
                        PortKind::Exec,
                        PortCapacity::Multi,
                    )
                }))
                .build(),
        )
        .expect("same-kind two-output creation recipe");
    catalog
}

pub fn attach(view: &ViewSession) -> CanvasInteractionSession {
    CanvasInteractionSession::attach(view, CanvasInteractionConfig::default())
        .expect("real canvas interaction owner")
}

pub fn select(view: &ViewSession, nodes: &[NodeId], edges: &[EdgeId]) {
    let snapshot = view.graph_snapshot().expect("selection basis");
    view.set_selection(
        nodes
            .iter()
            .map(|node| {
                snapshot
                    .node_lifetime_key(*node)
                    .expect("live selected node")
            })
            .collect(),
        edges
            .iter()
            .map(|edge| {
                snapshot
                    .edge_instance_key(*edge)
                    .expect("live selected edge")
            })
            .collect(),
        Vec::new(),
    )
    .expect("view-local selection");
}

pub fn take_submission(update: CanvasInteractionUpdate) -> InteractionGraphSubmission {
    let mut effects = update.into_dispatch().effects.into_iter();
    let Some(CanvasInteractionEffect::SubmitGraph { submission }) = effects.next() else {
        panic!("one actual interaction submission is required");
    };
    assert!(effects.next().is_none());
    submission
}

pub fn move_submission(
    session: &mut CanvasInteractionSession,
    view: &ViewSession,
) -> InteractionGraphSubmission {
    select(view, &[*SOURCE], &[]);
    take_submission(
        session
            .nudge_selection(NodeNudgeDirection::Right, false)
            .expect("public keyboard node move"),
    )
}

pub fn bind(
    session: &mut CanvasInteractionSession,
    submission: InteractionGraphSubmission,
) -> (BoundInteractionSubmission, ExternalGraphRequest) {
    let ticket = submission.ticket();
    let mut bound = session
        .bind_external_submission(submission)
        .expect("external transport binding");
    assert_eq!(bound.ticket(), ticket);
    assert!(bound.take_command().is_none());
    let request = bound.take_external_request().expect("one typed request");
    assert!(bound.take_external_request().is_none());
    assert!(bound.take_command().is_none());
    (bound, request)
}

pub fn bind_move(
    session: &mut CanvasInteractionSession,
    view: &ViewSession,
) -> (BoundInteractionSubmission, ExternalGraphRequest) {
    let submission = move_submission(session, view);
    bind(session, submission)
}

pub fn keyboard_submission(
    session: &mut CanvasInteractionSession,
    view: &ViewSession,
) -> InteractionGraphSubmission {
    let snapshot = view.graph_snapshot().expect("keyboard connection basis");
    let source = view
        .keyboard_connection_port(snapshot.port_instance_key(*OUTPUT).expect("live output"))
        .expect("source capability");
    let target = view
        .keyboard_connection_port(snapshot.port_instance_key(*INPUT).expect("live input"))
        .expect("target capability");
    assert!(
        session
            .activate_keyboard_connection(source, *PROPOSED_EDGE, NodeGraphConnectionMode::Strict)
            .expect("arm original keyboard connection")
            .effects()
            .is_empty()
    );
    take_submission(
        session
            .activate_keyboard_connection_target(target)
            .expect("target emits an exact connection"),
    )
}

pub fn creation_submission(
    session: &mut CanvasInteractionSession,
    view: &ViewSession,
) -> InteractionGraphSubmission {
    let creation = catalog()
        .instantiate_node_with_ids(
            &NodeKindKey::new("external.created"),
            *PROPOSED_NODE,
            CanvasRect {
                origin: CanvasPoint { x: 800.0, y: 400.0 },
                size: CanvasSize {
                    width: 160.0,
                    height: 96.0,
                },
            },
            [*PROPOSED_PORT],
        )
        .expect("application-owned creation recipe");
    wire_creation_submission(session, view, *OUTPUT, creation)
}

pub fn output_creation_submission(
    session: &mut CanvasInteractionSession,
    view: &ViewSession,
) -> InteractionGraphSubmission {
    let creation = catalog()
        .instantiate_node_with_ids(
            &NodeKindKey::new("external.output.created"),
            *PROPOSED_NODE,
            CanvasRect {
                origin: CanvasPoint { x: 800.0, y: 400.0 },
                size: CanvasSize {
                    width: 160.0,
                    height: 96.0,
                },
            },
            [*PROPOSED_PORT, *PROPOSED_OTHER_PORT],
        )
        .expect("two distinct same-kind output ports");
    wire_creation_submission(session, view, *INPUT, creation)
}

fn wire_creation_submission(
    session: &mut CanvasInteractionSession,
    view: &ViewSession,
    fixed_port: PortId,
    creation: NodeCreation,
) -> InteractionGraphSubmission {
    view.submit_feedback(layout_feedback(view))
        .expect("initial source layout");
    let snapshot = view.graph_snapshot().expect("pointer connection basis");
    let output = snapshot
        .port_instance_key(fixed_port)
        .expect("live fixed port");
    let port = snapshot.graph().port(&fixed_port).unwrap();
    let node = snapshot.graph().node(&port.node).unwrap();
    let is_output = port.dir == PortDirection::Out;
    let anchor = CanvasPoint {
        x: node.pos.x
            + if is_output {
                node.size.unwrap().width
            } else {
                0.0
            },
        y: node.pos.y + 30.0,
    };
    let intent = view
        .port_connection_drag_intent(output)
        .expect("drag intent query")
        .into_outcome()
        .ready()
        .expect("admitted output drag");
    let start = view
        .connection_start_from_port_drag_intent(
            intent,
            *PROPOSED_EDGE,
            NodeGraphConnectionMode::Strict,
            anchor,
            if is_output {
                HandlePosition::Right
            } else {
                HandlePosition::Left
            },
            if is_output {
                HandlePosition::Left
            } else {
                HandlePosition::Right
            },
            true,
        )
        .expect("public pointer start")
        .expect("output permits creation");
    session
        .press(
            CanvasPressTarget::Connection(start),
            view.viewport_pointer_sample(ViewPoint::new(anchor.x, anchor.y))
                .expect("pointer press"),
        )
        .expect("actual pointer press");
    session
        .release(
            view.viewport_pointer_sample(ViewPoint::new(800.0, 400.0))
                .expect("pointer release"),
        )
        .expect("actual empty-canvas release");
    for _ in 0..32 {
        if !session.query_work_pending() {
            break;
        }
        let advance = session.advance_query_work(16);
        assert_eq!(advance.terminal_error(), None);
        assert!(
            advance
                .update()
                .effects()
                .iter()
                .all(|effect| matches!(effect, CanvasInteractionEffect::Search(_)))
        );
    }
    assert!(!session.query_work_pending());
    let search = session.search_request().expect("pointer-created search");
    session.search_ready(&search, 1).expect("search completes");
    let selection = session
        .create_search_selection(&search, *PROPOSED_PORT, creation)
        .expect("exact search result")
        .expect("compatible created input");
    take_submission(
        session
            .select_search_result(selection)
            .expect("pointer creation emits one submission"),
    )
}

pub fn reconnect_submission(
    session: &mut CanvasInteractionSession,
    view: &ViewSession,
) -> InteractionGraphSubmission {
    view.submit_feedback(layout_feedback(view))
        .expect("original reconnect route layout");
    let route = view
        .geometry_snapshot()
        .expect("original reconnect geometry")
        .route(*PROPOSED_EDGE)
        .expect("original route")
        .clone();
    let start = view
        .connection_start_from_route(
            &route,
            EdgeEndpoint::To,
            route.facts().endpoints.source,
            NodeGraphConnectionMode::Strict,
            false,
        )
        .expect("public reconnect start")
        .expect("original route permits reconnect");
    let detached = route.facts().endpoints.target.point;
    session
        .press(
            CanvasPressTarget::Connection(start),
            view.viewport_pointer_sample(ViewPoint::new(detached.x, detached.y))
                .expect("detached endpoint sample"),
        )
        .expect("actual reconnect pointer press");
    let update = session
        .release(
            view.viewport_pointer_sample(ViewPoint::new(560.0, 90.0))
                .expect("new target sample"),
        )
        .expect("actual pointer reconnect release");
    let mut effects = update.into_dispatch().effects;
    for _ in 0..32 {
        if !session.query_work_pending() {
            break;
        }
        let advance = session.advance_query_work(16);
        assert_eq!(advance.terminal_error(), None);
        let (update, _, _, _) = advance.into_parts();
        effects.extend(update.into_dispatch().effects);
    }
    assert!(!session.query_work_pending());
    let mut effects = effects.into_iter();
    let Some(CanvasInteractionEffect::SubmitGraph { submission }) = effects.next() else {
        panic!("actual pointer reconnect must produce one typed submission");
    };
    assert!(effects.next().is_none());
    submission
}

pub fn settle(
    session: &mut CanvasInteractionSession,
    bound: BoundInteractionSubmission,
    evidence: InteractionSubmissionSettlementEvidence,
) -> CanvasInteractionUpdate {
    match session.settle_submission(bound, evidence) {
        InteractionSubmissionSettlementResult::Settled(update) => update,
        other => panic!("original exact callback must settle: {other:?}"),
    }
}

pub fn layout_feedback(view: &ViewSession) -> FrameFeedback {
    let snapshot = view.graph_snapshot().expect("layout source");
    let frame = view
        .frame(
            FrameRequest::new(
                CanvasRect {
                    origin: CanvasPoint::default(),
                    size: CanvasSize {
                        width: 1200.0,
                        height: 800.0,
                    },
                },
                RendererStamp::new("external.interactions", 1),
            )
            .with_required_nodes(snapshot.graph().nodes().keys().copied()),
        )
        .expect("real adapter frame");
    assert_eq!(frame.nodes().len(), snapshot.graph().nodes().len());
    let collector = frame.collector();
    for record in frame.nodes() {
        let node = snapshot
            .graph()
            .node(&record.id())
            .expect("materialized node");
        let size = node.size.expect("fixture authored size");
        let bounds = ViewRect::new(
            ViewPoint::new(node.pos.x, node.pos.y),
            ViewSize::new(size.width, size.height),
        );
        let mut layout = record.begin_layout(bounds);
        for port in record.ports() {
            let is_output = port.port().expect("real port").dir == PortDirection::Out;
            let x = if is_output {
                node.pos.x + size.width
            } else {
                node.pos.x
            };
            let visual = ViewRect::new(
                ViewPoint::new(x - 6.0, node.pos.y + 24.0),
                ViewSize::new(12.0, 12.0),
            );
            layout
                .port_rendered(
                    port.layout_target(),
                    visual,
                    visual,
                    ViewPoint::new(x, node.pos.y + 30.0),
                    if is_output {
                        HandlePosition::Right
                    } else {
                        HandlePosition::Left
                    },
                )
                .expect("complete real port geometry");
        }
        collector
            .layout(layout.finish().expect("complete node layout"))
            .expect("frame collector remains open");
    }
    collector.finish().expect("unsubmitted exact layout packet")
}
