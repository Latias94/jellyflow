use jellyflow_core::TypeDesc;
use jellyflow_runtime::schema::NodePortSpec;
use open_gpui::{Bounds, VisualTestContext, size};

use super::*;

const BOUNDARY_NODE: u128 = 0xD1FA_0100;
const BOUNDARY_INPUT: u128 = 0xD1FA_0101;
const BOUNDARY_OUTPUT: u128 = 0xD1FA_0102;

#[open_gpui::test]
fn overview_port_minimum_hit_matches_accepted_geometry_at_half_pixel_boundary(
    cx: &mut open_gpui::TestAppContext,
) {
    let (runtime, host, cx) = mount_boundary_scene(cx);
    let node = NodeId::from_u128(BOUNDARY_NODE);
    let input = PortId::from_u128(BOUNDARY_INPUT);
    let source_before = runtime.snapshot().expect("initial typed source");
    let history_before = runtime.history_state().expect("initial source history");

    for zoom in [0.5, 1.0, 2.0, 0.5] {
        cx.read_entity(&host, |host, _| {
            host.view
                .set_viewport(
                    ViewportTransform::new(CanvasPoint::default(), zoom)
                        .expect("finite boundary viewport"),
                )
                .expect("set boundary viewport");
        });
        draw(cx);
        draw(cx);

        let (accepted, expected_bounds) = cx.read_entity(&host, |host, _| {
            let geometry = host
                .view
                .geometry_snapshot()
                .expect("accepted port geometry");
            assert!(
                geometry.node(node).expect("accepted node").is_fresh(),
                "the boundary must come from the current complete publication",
            );
            let accepted = geometry.port(input).expect("accepted real input").clone();
            let transform = host.scene_transform.expect("accepted scene transform");
            let scene_origin = host.scene_origin.expect("accepted scene origin");
            let hit = accepted
                .hit_bounds()
                .expect("visible real input hit bounds");
            let min = transform
                .screen_point_for_canvas(hit.origin)
                .expect("hit origin");
            let max = transform
                .screen_point_for_canvas(CanvasPoint {
                    x: hit.origin.x + hit.size.width,
                    y: hit.origin.y + hit.size.height,
                })
                .expect("hit extent");
            let bounds = Bounds {
                origin: point(scene_origin.x + px(min.x), scene_origin.y + px(min.y)),
                size: size(px(max.x - min.x), px(max.y - min.y)),
            };
            assert!(bounds.size.width >= px(22.0));
            assert!(bounds.size.height >= px(22.0));
            assert_eq!(accepted.outward(), HandlePosition::Left);
            (accepted, bounds)
        });
        let outside = point(
            expected_bounds.origin.x - px(0.5),
            expected_bounds.center().y,
        );
        cx.simulate_mouse_down(outside, MouseButton::Left, Default::default());
        cx.read_entity(&host, |host, _| {
            assert!(host.active_port_drag().is_none());
        });
        cx.simulate_mouse_up(outside, MouseButton::Left, Default::default());

        let inside = point(
            expected_bounds.origin.x + px(0.5),
            expected_bounds.center().y,
        );
        cx.simulate_mouse_down(inside, MouseButton::Left, Default::default());
        let capture = cx
            .update(|window, _| window.captured_pointer())
            .expect("the exact port captures the pointer");
        assert_eq!(capture.button(), MouseButton::Left);
        cx.read_entity(&host, |host, _| {
            let owner = host
                .active_port_drag()
                .expect("inside half-pixel press owns the port");
            assert_eq!(owner.port(), input);
            assert_eq!(owner.instance().node(), node);
        });

        simulate_key_press(cx, "escape");
        cx.simulate_mouse_up(inside, MouseButton::Left, Default::default());
        draw(cx);
        cx.read_entity(&host, |host, _| {
            assert!(host.active_port_drag().is_none());
            assert_eq!(
                host.view
                    .geometry_snapshot()
                    .expect("geometry after cancellation")
                    .port(input)
                    .expect("input after cancellation"),
                &accepted,
                "probing the native boundary must preserve the accepted real-port geometry",
            );
        });
        assert!(cx.update(|window, _| window.captured_pointer()).is_none());
    }

    let source_after = runtime.snapshot().expect("source after boundary probes");
    assert_eq!(source_after.revision(), source_before.revision());
    assert!(source_after.ptr_eq(&source_before));
    assert_eq!(
        runtime
            .history_state()
            .expect("source history after boundary probes"),
        history_before,
    );
}

fn mount_boundary_scene(
    cx: &mut open_gpui::TestAppContext,
) -> (
    GraphRuntime,
    Entity<OpenGpuiSceneHost>,
    &mut VisualTestContext,
) {
    let node = NodeId::from_u128(BOUNDARY_NODE);
    let input = PortId::from_u128(BOUNDARY_INPUT);
    let output = PortId::from_u128(BOUNDARY_OUTPUT);
    let mut catalog = NodeCatalog::new();
    catalog
        .register(
            NodeKindSpec::builder(KIND)
                .port(
                    NodePortSpec::new(
                        "input",
                        PortDirection::In,
                        PortKind::Data,
                        PortCapacity::Single,
                    )
                    .with_type(TypeDesc::String),
                )
                .port(
                    NodePortSpec::new(
                        "output",
                        PortDirection::Out,
                        PortKind::Data,
                        PortCapacity::Single,
                    )
                    .with_type(TypeDesc::String),
                )
                .build(),
        )
        .expect("unique typed boundary node kind");
    let creation = catalog
        .instantiate_node_with_ids(
            &NodeKindKey::new(KIND),
            node,
            CanvasRect {
                origin: CanvasPoint { x: 90.0, y: 210.0 },
                size: CanvasSize {
                    width: 380.0,
                    height: 240.0,
                },
            },
            [input, output],
        )
        .expect("ordinary typed node source");
    let mut graph = GraphBuilder::new(GraphId::from_u128(0xD1FA));
    graph.insert_node(node, creation.node().clone());
    for (id, port) in creation.ports() {
        graph.insert_port(*id, port.clone());
    }
    let runtime = GraphRuntime::builder(catalog.clone())
        .build(graph.build().expect("valid typed graph"))
        .expect("ordinary typed graph runtime");
    let view = runtime
        .attach_view(ViewSessionOptions::default())
        .expect("boundary view");
    let mut registry = OpenGpuiNodeRegistry::builder();
    register_test_renderer(&mut registry, move |binding, _, cx| {
        cx.new(|_| InteractiveRoutedNode {
            binding,
            events: Rc::new(Cell::new(0)),
        })
    });
    let registry = registry.seal(&catalog).expect("typed boundary registry");
    let (host, cx) = cx.add_window_view(move |_, _| {
        OpenGpuiSceneHost::new(view, registry, viewport()).expect("boundary host")
    });
    let _ = cx.update(|window, _| window.activate_window());
    (runtime, host, cx)
}
