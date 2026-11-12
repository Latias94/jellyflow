use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use jellyflow_core::{
    CanvasPoint, CanvasRect, CanvasSize, Edge, EdgeId, EdgeKind, Graph, GraphBuilder, GraphId,
    Node, NodeId, NodeKindKey, NodeOrigin, Port, PortCapacity, PortDirection, PortId, PortKey,
    PortKind,
};
use jellyflow_open_gpui::authoring::OpenGpuiNodeBinding;
use jellyflow_open_gpui::host::{OPEN_GPUI_DEFAULT_ELIGIBLE_PARKED_CAPACITY, OpenGpuiSceneHost};
use jellyflow_open_gpui::registry::{
    OpenGpuiNodeAdapterPresentation, OpenGpuiNodeRegistrationPolicy, OpenGpuiNodeRegistry,
    OpenGpuiNodeRendererDescriptor,
};
use jellyflow_open_gpui::size_policy::{
    OpenGpuiContentHeightPolicy, OpenGpuiContentSizePolicy, OpenGpuiNodeSizeConvergence,
    OpenGpuiNodeSizePolicy,
};
use jellyflow_runtime::geometry::ViewSize;
use jellyflow_runtime::graph::{
    ExternalGraphDocument, ExternalGraphFacts, GraphRuntimePolicy, GraphSnapshot,
};
use jellyflow_runtime::interaction::fit_viewport;
use jellyflow_runtime::schema::{NodeCatalog, NodeKindSpec};
use jellyflow_runtime::view::{
    GeometrySnapshot, RendererStamp, ViewSessionOptions, WeakViewSession,
};
use jellyflow_runtime::viewport::ViewportTransform;
use open_gpui::{
    AppContext, Context, Entity, IntoElement, ParentElement, Render, Styled, TestAppContext,
    VisualTestContext, WeakEntity, Window, div, measured_element, px,
};

const CONTENT_KIND: &str = "test.canonical-content";
const CONTENT_RENDERER: &str = "test.native.canonical-content";
const PLAIN_KIND: &str = "test.canonical-plain";
const PLAIN_RENDERER: &str = "test.native.canonical-plain";

#[derive(Clone, Copy)]
struct NativeContent {
    size: CanvasSize,
    complete_ports: bool,
}

struct NodeProbe {
    content: Cell<NativeContent>,
    current: RefCell<Option<WeakEntity<ContentNode>>>,
    roots: RefCell<Vec<Option<ViewSize>>>,
    renders: Cell<usize>,
}

impl NodeProbe {
    fn new(size: CanvasSize) -> Rc<Self> {
        Rc::new(Self {
            content: Cell::new(NativeContent {
                size,
                complete_ports: true,
            }),
            current: RefCell::new(None),
            roots: RefCell::new(Vec::new()),
            renders: Cell::new(0),
        })
    }

    fn update(&self, content: NativeContent, cx: &mut VisualTestContext) {
        let entity = self
            .current
            .borrow()
            .as_ref()
            .and_then(WeakEntity::upgrade)
            .expect("the original native content entity remains mounted");
        cx.update_entity(&entity, |node, cx| {
            node.probe.content.set(content);
            node.binding.update(cx, |binding, cx| {
                assert!(
                    binding
                        .invalidate_layout(cx)
                        .expect("original mount invalidation")
                );
            });
            cx.notify();
        });
    }
}

struct ContentNode {
    binding: Entity<OpenGpuiNodeBinding>,
    probe: Rc<NodeProbe>,
    mount_index: usize,
    fixed_width: bool,
}

impl Render for ContentNode {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.probe.renders.set(self.probe.renders.get() + 1);
        let binding = self.binding.read(cx);
        let authoring = binding.authoring().expect("external node authoring facts");
        let input = authoring.port(input_port()).unwrap().handle().clone();
        let output = authoring.port(output_port()).unwrap().handle().clone();
        let content = self.probe.content.get();
        let mut body = div()
            .relative()
            .flex_shrink_0()
            .h(px(content.size.height))
            .child(
                div()
                    .absolute()
                    .left_0()
                    .top(px(content.size.height * 0.5 - 4.0))
                    .child(input.measure(div().w(px(8.0)).h(px(8.0)))),
            );
        body = if self.fixed_width {
            body.w_full()
        } else {
            body.w(px(content.size.width))
        };
        if content.complete_ports {
            body = body.child(
                div()
                    .absolute()
                    .right_0()
                    .top(px(content.size.height * 0.5 - 4.0))
                    .child(output.measure(div().w(px(8.0)).h(px(8.0)))),
            );
        }
        let probe = Rc::clone(&self.probe);
        let mount_index = self.mount_index;
        measured_element(
            ("canonical-native-root", cx.entity_id()),
            div()
                .relative()
                .size_full()
                .child(binding.measure_content(body)),
            move |snapshot, _| {
                let bounds = snapshot.geometry().layout_bounds();
                probe.roots.borrow_mut()[mount_index].get_or_insert(ViewSize::new(
                    bounds.size.width.as_f32(),
                    bounds.size.height.as_f32(),
                ));
            },
        )
    }
}

struct PlainNode {
    binding: Entity<OpenGpuiNodeBinding>,
}

impl Render for PlainNode {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let binding = self.binding.read(cx);
        let authoring = binding.authoring().expect("plain external node");
        let mut root = div().relative().size_full();
        if let Some(port) = authoring.port(sink_port()) {
            root = root.child(
                div()
                    .absolute()
                    .left_0()
                    .top(px(21.0))
                    .child(port.handle().measure(div().w(px(8.0)).h(px(8.0)))),
            );
        }
        root
    }
}

struct Scene {
    hosts: Vec<Entity<OpenGpuiSceneHost>>,
}

impl Render for Scene {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .children(self.hosts.iter().map(|host| {
                div()
                    .w(px(480.0))
                    .h(px(600.0))
                    .flex_shrink_0()
                    .child(host.clone())
            }))
    }
}

struct MountedView {
    host: Entity<OpenGpuiSceneHost>,
    view: WeakViewSession,
}

struct Fixture {
    document: ExternalGraphDocument,
    views: Vec<MountedView>,
    probes: [Rc<NodeProbe>; 2],
}

impl Fixture {
    fn mount(cx: &mut TestAppContext) -> (Self, &mut VisualTestContext) {
        let catalog = catalog();
        let document = ExternalGraphDocument::new(
            catalog.clone(),
            GraphRuntimePolicy::default(),
            facts(graph()),
        )
        .expect("immutable external source");
        let views = [1.5, 2.0]
            .into_iter()
            .map(|zoom| {
                let view = document.attach_view(ViewSessionOptions::default()).unwrap();
                view.set_viewport(ViewportTransform::new(CanvasPoint::default(), zoom).unwrap())
                    .unwrap();
                view
            })
            .collect::<Vec<_>>();
        let probes = [
            NodeProbe::new(size(200.0, 160.0)),
            NodeProbe::new(size(260.0, 260.0)),
        ];
        let captured = Rc::new(RefCell::new(Vec::new()));
        let scene_captured = Rc::clone(&captured);
        let scene_probes = probes.clone();
        let (_, cx) = cx.add_window_view(move |_, cx| {
            let mut hosts = Vec::new();
            for (index, view) in views.into_iter().enumerate() {
                let weak_view = view.downgrade();
                let registry = registry(&catalog, Rc::clone(&scene_probes[index]), index == 0);
                let host =
                    cx.new(|_| OpenGpuiSceneHost::new(view, registry, visible_bounds()).unwrap());
                scene_captured.borrow_mut().push(MountedView {
                    host: host.clone(),
                    view: weak_view,
                });
                hosts.push(host);
            }
            Scene { hosts }
        });
        let fixture = Self {
            document,
            views: std::mem::take(&mut *captured.borrow_mut()),
            probes,
        };
        settle(cx);
        (fixture, cx)
    }

    fn assert_source(&self, original: &GraphSnapshot) {
        assert!(original.ptr_eq(&self.document.snapshot().unwrap()));
        for mounted in &self.views {
            assert!(original.ptr_eq(&mounted.view.graph_snapshot().unwrap()));
        }
    }

    fn set_bounds(&self, index: usize, bounds: CanvasRect, cx: &mut VisualTestContext) {
        cx.update_entity(&self.views[index].host, |host, cx| {
            host.set_frame_bounds(bounds);
            cx.notify();
        });
        settle(cx);
    }

    fn assert_geometry(&self, index: usize, expected: CanvasSize) -> GeometrySnapshot {
        let view = &self.views[index].view;
        let snapshot = self.document.snapshot().unwrap();
        let geometry = view.geometry_snapshot().unwrap();
        let published = geometry
            .node(content_node())
            .expect("accepted native content node");
        assert!(published.is_fresh());
        assert_eq!(published.canonical_size(), Some(expected));
        assert_eq!(
            Some(published.lifetime()),
            snapshot.node_lifetime_key(content_node())
        );
        assert_eq!(
            published.renderer(),
            &RendererStamp::new(CONTENT_RENDERER, 1)
        );
        let transform = view.viewport_transform().unwrap();
        let node = snapshot.graph().node(&content_node()).unwrap();
        let displayed = size(
            expected.width / transform.zoom,
            expected.height / transform.zoom,
        );
        let expected_bounds = node.bounds_for_size(displayed).unwrap();
        assert_rect(published.bounds(), expected_bounds, 0.51 / transform.zoom);
        let input = geometry
            .port(input_port())
            .expect("complete input geometry");
        let output = geometry
            .port(output_port())
            .expect("complete output geometry");
        let expected_input = CanvasPoint {
            x: published.bounds().origin.x + 4.0 / transform.zoom,
            y: published.bounds().origin.y + expected.height * 0.5 / transform.zoom,
        };
        let expected_output = CanvasPoint {
            x: published.bounds().origin.x + (expected.width - 4.0) / transform.zoom,
            y: expected_input.y,
        };
        assert_point(input.route_anchor(), expected_input, 0.51 / transform.zoom);
        assert_point(
            output.route_anchor(),
            expected_output,
            0.51 / transform.zoom,
        );
        assert!(input.hit_bounds().is_some());
        assert!(output.hit_bounds().is_some());
        let route = geometry.route(edge()).expect("accepted incident edge");
        assert_eq!(Some(route.instance()), snapshot.edge_instance_key(edge()));
        assert_eq!(
            Some(route.source_instance()),
            snapshot.port_instance_key(output_port())
        );
        assert_eq!(
            Some(route.target_instance()),
            snapshot.port_instance_key(sink_port())
        );
        assert_eq!(route.facts().endpoints.source.point, output.route_anchor());
        assert_eq!(
            route.facts().endpoints.target.point,
            geometry.port(sink_port()).unwrap().route_anchor()
        );
        geometry
    }
}

#[open_gpui::test]
fn external_native_views_keep_intrinsic_geometry_through_edits_remount_and_refusal(
    cx: &mut TestAppContext,
) {
    let (fixture, cx) = Fixture::mount(cx);
    let original = fixture.document.snapshot().unwrap();
    let first = fixture.assert_geometry(0, size(200.0, 160.0));
    fixture.assert_geometry(1, size(260.0, 260.0));
    fixture.assert_source(&original);
    assert_eq!(fixture.probes[0].roots.borrow().len(), 1);
    assert_eq!(fixture.probes[1].roots.borrow().len(), 1);
    let other_bounds = fixture.views[1]
        .view
        .geometry_snapshot()
        .unwrap()
        .node(content_node())
        .unwrap()
        .bounds();

    for height in [280.0, 120.0] {
        fixture.probes[0].update(
            NativeContent {
                size: size(200.0, height),
                complete_ports: true,
            },
            cx,
        );
        settle(cx);
        let current = fixture.assert_geometry(0, size(200.0, height));
        assert!(current.layout_revision() > first.layout_revision());
        assert!(
            current.node(content_node()).unwrap().layout_generation()
                > first.node(content_node()).unwrap().layout_generation()
        );
        let other = fixture.assert_geometry(1, size(260.0, 260.0));
        assert_eq!(other.node(content_node()).unwrap().bounds(), other_bounds);
        fixture.assert_source(&original);
    }

    for content_size in [size(300.0, 320.0), size(260.0, 260.0)] {
        fixture.probes[1].update(
            NativeContent {
                size: content_size,
                complete_ports: true,
            },
            cx,
        );
        settle(cx);
        fixture.assert_geometry(1, content_size);
        fixture.assert_geometry(0, size(200.0, 120.0));
        fixture.assert_source(&original);
    }

    fixture.set_bounds(0, ballast_bounds(), cx);
    assert!(
        fixture.probes[0]
            .current
            .borrow()
            .as_ref()
            .unwrap()
            .upgrade()
            .is_some()
    );
    fixture.set_bounds(0, offscreen_bounds(), cx);
    assert!(
        fixture.probes[0]
            .current
            .borrow()
            .as_ref()
            .unwrap()
            .upgrade()
            .is_none()
    );
    cx.read_entity(&fixture.views[0].host, |host, _| {
        assert_eq!(host.resource_snapshot().active_nodes(), 0);
        assert_eq!(
            host.resource_snapshot().parked_nodes(),
            OPEN_GPUI_DEFAULT_ELIGIBLE_PARKED_CAPACITY
        );
        assert_eq!(host.resource_snapshot().protected_leases(), 0);
    });
    let offscreen = fixture.views[0].view.geometry_snapshot().unwrap();
    assert!(offscreen.node(content_node()).is_none());
    assert_eq!(
        offscreen
            .retained_node(content_node())
            .unwrap()
            .canonical_size(),
        Some(size(200.0, 120.0))
    );
    let other_viewport = fixture.views[1].view.viewport_transform().unwrap();
    let expected_fit = cx.read_entity(&fixture.views[0].host, |host, _| {
        let config = host.navigation_config();
        let surface = host.surface_size().expect("actual measured Host surface");
        let canonical_bounds = source_bounds(&original, &offscreen, true);
        let authored_bounds = source_bounds(&original, &offscreen, false);
        let fit = |bounds| {
            fit_viewport(
                bounds,
                surface,
                config.fit_view_padding_in_view(),
                config.min_zoom(),
                config.max_zoom(),
            )
            .unwrap()
        };
        let expected = fit(canonical_bounds);
        assert_ne!(expected, fit(authored_bounds));
        expected
    });
    cx.update_entity(&fixture.views[0].host, |host, cx| {
        assert!(host.fit_view(cx).unwrap());
    });
    assert_eq!(
        fixture.views[0].view.viewport_transform().unwrap(),
        expected_fit
    );
    assert_eq!(
        fixture.views[1].view.viewport_transform().unwrap(),
        other_viewport
    );
    fixture.views[0]
        .view
        .set_viewport(ViewportTransform::new(CanvasPoint::default(), 1.5).unwrap())
        .unwrap();
    fixture.set_bounds(0, visible_bounds(), cx);
    fixture.assert_geometry(0, size(200.0, 120.0));
    assert_eq!(fixture.probes[0].roots.borrow().len(), 2);
    let first_remounted_root = fixture.probes[0].roots.borrow()[1].unwrap();
    assert_close(first_remounted_root.width, 200.0, 0.51);
    assert_close(first_remounted_root.height, 120.0, 0.51);
    fixture.assert_geometry(1, size(260.0, 260.0));
    fixture.assert_source(&original);

    let mut resized = GraphBuilder::from_detached_graph(original.graph().clone());
    resized.node_mut(&content_node()).unwrap().size = Some(size(280.0, 90.0));
    fixture
        .document
        .publish(original.version(), facts(resized.build().unwrap()))
        .expect("actual authored resize from the external source");
    settle(cx);
    let resized_source = fixture.document.snapshot().unwrap();
    assert_eq!(resized_source.revision(), original.revision() + 1);
    assert_eq!(
        resized_source.node_lifetime_key(content_node()),
        original.node_lifetime_key(content_node())
    );
    assert_eq!(
        resized_source.port_instance_key(output_port()),
        original.port_instance_key(output_port())
    );
    let before_incomplete = fixture.assert_geometry(0, size(280.0, 120.0));
    fixture.assert_geometry(1, size(260.0, 260.0));
    fixture.assert_source(&resized_source);

    fixture.probes[0].update(
        NativeContent {
            size: size(280.0, 360.0),
            complete_ports: false,
        },
        cx,
    );
    settle(cx);
    let incomplete = fixture.views[0].view.geometry_snapshot().unwrap();
    let retained = incomplete.retained_node(content_node()).unwrap();
    assert!(!retained.is_fresh());
    assert_eq!(retained.canonical_size(), Some(size(280.0, 120.0)));
    assert_eq!(
        retained.bounds(),
        before_incomplete.node(content_node()).unwrap().bounds()
    );
    assert!(
        incomplete
            .port(output_port())
            .and_then(|port| port.hit_bounds())
            .is_none(),
        "an incomplete candidate cannot expose a new authoritative port hit target"
    );
    cx.read_entity(&fixture.views[0].host, |host, _| {
        assert_eq!(host.resource_snapshot().protected_leases(), 0);
        assert!(host.last_diagnostic().is_some());
    });
    assert_quiescent(&fixture, cx);
    fixture.assert_geometry(1, size(260.0, 260.0));
    fixture.assert_source(&resized_source);

    fixture.probes[0].update(
        NativeContent {
            size: size(280.0, 360.0),
            complete_ports: true,
        },
        cx,
    );
    settle(cx);
    fixture.assert_geometry(0, size(280.0, 360.0));
    fixture.assert_geometry(1, size(260.0, 260.0));
    fixture.assert_source(&resized_source);
    assert_quiescent(&fixture, cx);
}

fn registry(
    catalog: &NodeCatalog,
    probe: Rc<NodeProbe>,
    fixed_width: bool,
) -> OpenGpuiNodeRegistry {
    let convergence = OpenGpuiNodeSizeConvergence::new(0.5, 2, 4).unwrap();
    let size_policy = if fixed_width {
        OpenGpuiNodeSizePolicy::ContentHeight(
            OpenGpuiContentHeightPolicy::new(80.0, 500.0)
                .unwrap()
                .with_convergence(convergence),
        )
    } else {
        OpenGpuiNodeSizePolicy::Content(
            OpenGpuiContentSizePolicy::new(size(80.0, 80.0), size(500.0, 500.0))
                .unwrap()
                .with_convergence(convergence),
        )
    };
    let mut registry = OpenGpuiNodeRegistry::builder();
    registry
        .register(
            OpenGpuiNodeRendererDescriptor::new(
                CONTENT_KIND,
                1,
                RendererStamp::new(CONTENT_RENDERER, 1),
                OpenGpuiNodeAdapterPresentation::new("Intrinsic external node"),
                move |binding, _, cx| {
                    let mount_index = probe.roots.borrow().len();
                    probe.roots.borrow_mut().push(None);
                    let node = cx.new(|_| ContentNode {
                        binding,
                        probe: Rc::clone(&probe),
                        mount_index,
                        fixed_width,
                    });
                    *probe.current.borrow_mut() = Some(node.downgrade());
                    Ok(node)
                },
            )
            .with_policy(OpenGpuiNodeRegistrationPolicy::default().with_size_policy(size_policy)),
        )
        .unwrap();
    registry
        .register(OpenGpuiNodeRendererDescriptor::new(
            PLAIN_KIND,
            1,
            RendererStamp::new(PLAIN_RENDERER, 1),
            OpenGpuiNodeAdapterPresentation::new("Plain external node"),
            |binding, _, cx| Ok(cx.new(|_| PlainNode { binding })),
        ))
        .unwrap();
    registry.seal(catalog).unwrap()
}

fn graph() -> Graph {
    let mut graph = GraphBuilder::new(GraphId::from_u128(0xc400));
    let mut content = node(
        CONTENT_KIND,
        CanvasPoint { x: 110.0, y: 160.0 },
        size(200.0, 80.0),
    );
    content.origin = Some(NodeOrigin { x: 0.25, y: 0.75 });
    content.ports = vec![input_port(), output_port()];
    graph.insert_node(content_node(), content);
    let mut sink = node(
        PLAIN_KIND,
        CanvasPoint { x: 210.0, y: 35.0 },
        size(60.0, 50.0),
    );
    sink.ports = vec![sink_port()];
    graph.insert_node(sink_node(), sink);
    graph.insert_port(
        input_port(),
        port(content_node(), "input", PortDirection::In),
    );
    graph.insert_port(
        output_port(),
        port(content_node(), "output", PortDirection::Out),
    );
    graph.insert_port(sink_port(), port(sink_node(), "input", PortDirection::In));
    graph.insert_edge(
        edge(),
        Edge::new(EdgeKind::Data, output_port(), sink_port()),
    );
    for index in 0..=OPEN_GPUI_DEFAULT_ELIGIBLE_PARKED_CAPACITY {
        graph.insert_node(
            NodeId::from_u128(index as u128 + 3),
            node(
                PLAIN_KIND,
                CanvasPoint {
                    x: 10_000.0 + (index % 16) as f32 * 4.0,
                    y: (index / 16) as f32 * 4.0,
                },
                size(3.0, 3.0),
            ),
        );
    }
    graph.build().unwrap()
}

fn node(kind: &str, position: CanvasPoint, size: CanvasSize) -> Node {
    Node {
        kind: NodeKindKey::new(kind),
        kind_version: 1,
        pos: position,
        origin: None,
        selectable: None,
        draggable: None,
        connectable: None,
        deletable: None,
        parent: None,
        extent: None,
        expand_parent: None,
        size: Some(size),
        hidden: false,
        collapsed: false,
        ports: Vec::new(),
        data: serde_json::Value::Null,
    }
}

fn port(node: NodeId, key: &str, direction: PortDirection) -> Port {
    Port {
        node,
        key: PortKey::new(key),
        dir: direction,
        kind: PortKind::Data,
        capacity: PortCapacity::Single,
        connectable: None,
        connectable_start: None,
        connectable_end: None,
        ty: None,
        data: serde_json::Value::Null,
    }
}

fn facts(graph: Graph) -> ExternalGraphFacts {
    let graph = Arc::new(graph);
    ExternalGraphFacts::new(
        Arc::clone(&graph),
        graph
            .nodes()
            .keys()
            .enumerate()
            .map(|(index, node)| (*node, index as u64 + 1)),
        graph
            .ports()
            .keys()
            .enumerate()
            .map(|(index, port)| (*port, index as u64 + 1)),
        graph
            .edges()
            .keys()
            .enumerate()
            .map(|(index, edge)| (*edge, index as u64 + 1)),
    )
    .unwrap()
}

fn catalog() -> NodeCatalog {
    let mut catalog = NodeCatalog::new();
    for kind in [CONTENT_KIND, PLAIN_KIND] {
        catalog
            .register(NodeKindSpec::builder(kind).build())
            .unwrap();
    }
    catalog
}

fn source_bounds(
    source: &GraphSnapshot,
    geometry: &GeometrySnapshot,
    use_canonical: bool,
) -> CanvasRect {
    source
        .graph()
        .nodes()
        .into_iter()
        .filter_map(|(node_id, node)| {
            let canonical = use_canonical
                .then(|| {
                    geometry
                        .retained_node(*node_id)
                        .and_then(|node| node.canonical_size())
                })
                .flatten();
            node.bounds_for_size(canonical.or(node.size)?)
        })
        .reduce(|left, right| {
            let origin = CanvasPoint {
                x: left.origin.x.min(right.origin.x),
                y: left.origin.y.min(right.origin.y),
            };
            CanvasRect {
                origin,
                size: size(
                    (left.origin.x + left.size.width).max(right.origin.x + right.size.width)
                        - origin.x,
                    (left.origin.y + left.size.height).max(right.origin.y + right.size.height)
                        - origin.y,
                ),
            }
        })
        .unwrap()
}

fn settle(cx: &mut VisualTestContext) {
    cx.update(|window, _| {
        if !window.is_window_active() {
            let _ = window.activate_window();
        }
    });
    for _ in 0..4 {
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.run_until_parked();
    }
    for _ in 0..16 {
        if !cx.simulate_scheduled_frame() {
            break;
        }
        cx.run_until_parked();
    }
    assert!(
        !cx.frame_scheduled(),
        "native layout recovery must stop requesting frames"
    );
}

fn assert_quiescent(fixture: &Fixture, cx: &mut VisualTestContext) {
    assert!(!cx.frame_scheduled());
    let renders = fixture.probes.each_ref().map(|probe| probe.renders.get());
    cx.executor().advance_clock(Duration::from_millis(250));
    cx.run_until_parked();
    assert!(!cx.frame_scheduled());
    assert_eq!(
        fixture.probes.each_ref().map(|probe| probe.renders.get()),
        renders
    );
    for mounted in &fixture.views {
        cx.read_entity(&mounted.host, |host, _| {
            let resources = host.resource_snapshot();
            assert_eq!(resources.protected_leases(), 0);
            assert!(!resources.interaction_tick_scheduled());
            assert!(!resources.interaction_submission_pending());
        });
    }
}

fn assert_rect(actual: CanvasRect, expected: CanvasRect, tolerance: f32) {
    assert_point(actual.origin, expected.origin, tolerance);
    assert_close(actual.size.width, expected.size.width, tolerance);
    assert_close(actual.size.height, expected.size.height, tolerance);
}

fn assert_point(actual: CanvasPoint, expected: CanvasPoint, tolerance: f32) {
    assert_close(actual.x, expected.x, tolerance);
    assert_close(actual.y, expected.y, tolerance);
}

fn assert_close(actual: f32, expected: f32, tolerance: f32) {
    assert!(
        (actual - expected).abs() <= tolerance,
        "actual={actual}, expected={expected}"
    );
}

fn content_node() -> NodeId {
    NodeId::from_u128(1)
}

fn sink_node() -> NodeId {
    NodeId::from_u128(2)
}

fn input_port() -> PortId {
    PortId::from_u128(0xc401)
}

fn output_port() -> PortId {
    PortId::from_u128(0xc402)
}

fn sink_port() -> PortId {
    PortId::from_u128(0xc403)
}

fn edge() -> EdgeId {
    EdgeId::from_u128(0xc404)
}

fn size(width: f32, height: f32) -> CanvasSize {
    CanvasSize { width, height }
}

fn visible_bounds() -> CanvasRect {
    CanvasRect {
        origin: CanvasPoint {
            x: -100.0,
            y: -200.0,
        },
        size: size(800.0, 1_000.0),
    }
}

fn ballast_bounds() -> CanvasRect {
    CanvasRect {
        origin: CanvasPoint {
            x: 9_900.0,
            y: -100.0,
        },
        size: size(1_000.0, 1_000.0),
    }
}

fn offscreen_bounds() -> CanvasRect {
    CanvasRect {
        origin: CanvasPoint {
            x: -20_000.0,
            y: -20_000.0,
        },
        size: size(400.0, 400.0),
    }
}
