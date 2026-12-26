use egui::{Color32, Event, Rect, Sense, Shape, Vec2, pos2, vec2};
use jellyflow::{
    CanvasPoint, CanvasSize, Edge, EdgeEndpoint, EdgePathAnchor, EdgeRoute, Graph, GraphStore,
    HandlePosition, HitTarget, Node, NodeLod, Port, PortDirection, ResizeHandle, Selection,
    SelectionMode, ViewportTransform,
};
use jellyflow_egui::{
    CanvasAppearance, EdgeStyle, FlowCanvasCallbacks, FlowCanvasState, NodeRenderContext,
    ScreenOverlay,
};

use super::support::{assert_point, button, card, hit, raw_frame, run_frame};

#[test]
fn anchored_auto_card_paints_with_post_flush_chrome_and_hit_geometry() {
    let mut graph: Graph = Graph::new();
    let left = graph.add_node(
        Node::new("auto", CanvasPoint::new(190.0, 200.0), ())
            .with_origin((0.5, 0.5))
            .with_resizable(true),
    );
    let right = graph.add_node(
        Node::new("target", CanvasPoint::new(410.0, 155.0), ())
            .with_fixed_size(CanvasSize::new(110.0, 90.0)),
    );
    let out = graph.add_port(Port::new(left, "out", PortDirection::Out));
    let input = graph.add_port(Port::new(right, "in", PortDirection::In));
    let edge = graph.add_edge(
        Edge::between_ports(left, out, right, input)
            .with_route(EdgeRoute::orthogonal())
            .with_label("Connection"),
    );
    let mut store = GraphStore::new(graph);
    let mut canvas = FlowCanvasState::default()
        .with_node_connect_handle_visibility(
            jellyflow::NodeConnectHandleVisibility::HoveredOrSelected,
        )
        .with_appearance(
            CanvasAppearance::default().with_background(jellyflow::CanvasBackground::none()),
        );
    let mut selection = Selection::default();
    selection.select_node(left, SelectionMode::Replace);
    selection.select_edge(edge, SelectionMode::Add);
    canvas.engine.set_selection(&store, selection);
    let egui = egui::Context::default();
    let mut draw = |ui: &mut egui::Ui, _: &GraphStore, ctx: &mut NodeRenderContext<'_>| {
        let size = if ctx.id() == left {
            vec2(180.0, 90.0)
        } else {
            vec2(110.0, 90.0)
        };
        let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
        if ctx.id() == left {
            ui.painter().rect_filled(rect, 0, Color32::BLUE);
            // A socket positioned from the final card bounds must use the rendered measurement.
            let socket = pos2(ctx.rect.right() - 4.0, ctx.rect.top() + 20.0);
            ctx.track_port(
                ui,
                out,
                HandlePosition::Right,
                Rect::from_center_size(socket, Vec2::splat(8.0)),
            );
        }
    };
    let mut bounds = None;
    let mut label = None;
    let rendered = run_frame(&egui, raw_frame(0.0, Vec::new()), |ui| {
        let mut draw_selection =
            |_: &mut egui::Ui, _: &GraphStore, overlay: jellyflow_egui::SelectionOverlayContext| {
                bounds = Some(overlay.bounds);
            };
        let mut draw_label =
            |_: &mut egui::Ui, _: &GraphStore, overlay: jellyflow_egui::EdgeLabelContext| {
                label = Some(overlay.rect.center());
            };
        let mut cb = FlowCanvasCallbacks::new(&mut draw);
        cb.selection_overlay = Some(ScreenOverlay::new(vec2(72.0, 22.0), &mut draw_selection));
        cb.edge_label = Some(ScreenOverlay::new(vec2(62.0, 20.0), &mut draw_label));
        canvas.show(ui, &mut store, &mut cb);
    });
    let expected = Rect::from_min_max(pos2(100.0, 155.0), pos2(280.0, 245.0));
    assert_eq!(bounds, Some(expected));
    assert!(rendered.shapes.iter().any(
        |s| matches!(&s.shape, Shape::Rect(r) if r.fill == Color32::BLUE && r.rect == expected)
    ));
    let resize = expected.right_bottom();
    assert!(rendered.shapes.iter().any(|s| matches!(&s.shape, Shape::Rect(r) if r.rect.center() == resize && r.rect.size() == Vec2::splat(7.0))));
    assert_eq!(
        hit(&canvas, &store, resize),
        HitTarget::Resize(left, ResizeHandle::BottomRight)
    );
    let connect = expected.center_top()
        - vec2(
            0.0,
            canvas
                .engine
                .profile()
                .connection
                .node_connect_handle_offset_px,
        );
    let rest_opacity = 0.48 * 0.65;
    assert!(rendered.shapes.iter().any(
        |s| matches!(&s.shape, Shape::Circle(c) if c.center == connect
            && (c.radius + c.stroke.width * 0.5 - 3.5).abs() < 1e-3
            && c.fill == canvas.appearance.theme.surface.card.gamma_multiply(rest_opacity)
            && c.stroke.color == canvas.appearance.theme.interaction.accent.gamma_multiply(rest_opacity))
    ));
    assert_eq!(
        hit(&canvas, &store, connect),
        HitTarget::Connect(left, HandlePosition::Top)
    );

    let route = canvas.engine.view().edge_route(edge).unwrap();
    assert_eq!(route.endpoints.source.point, CanvasPoint::new(280.0, 175.0));
    let midpoint = route.path.label.point;
    let bend_pos = pos2(midpoint.x, midpoint.y);
    let clearance = canvas.appearance.chrome.bend_handle_radius + 6.0;
    assert_point(
        label.unwrap(),
        pos2(midpoint.x, midpoint.y - clearance - 10.0),
    );
    assert!(rendered.shapes.iter().any(
        |s| matches!(&s.shape, Shape::Circle(c) if c.center == bend_pos
            && c.radius + c.stroke.width * 0.5 == 4.5
            && c.fill == canvas.appearance.theme.surface.card
            && c.stroke.color == canvas.appearance.theme.interaction.accent)
    ));
    let endpoint = route.path.sample(EdgePathAnchor::Source).unwrap();
    let reconnect = pos2(endpoint.point.x, endpoint.point.y)
        + vec2(endpoint.tangent.x, endpoint.tangent.y) * 14.0;
    assert!(rendered.shapes.iter().any(
        |s| matches!(&s.shape, Shape::Circle(c) if c.center == reconnect
            && (c.radius + c.stroke.width * 0.5 - 5.0).abs() < 1e-3)
    ));
    assert_eq!(
        hit(&canvas, &store, reconnect),
        HitTarget::Reconnect(edge, EdgeEndpoint::Source)
    );
    assert_eq!(hit(&canvas, &store, bend_pos), HitTarget::Bend(edge));
    assert_eq!(hit(&canvas, &store, label.unwrap()), HitTarget::Edge(edge));
    run_frame(&egui, raw_frame(0.1, vec![button(resize, true)]), |ui| {
        canvas.show(ui, &mut store, &mut FlowCanvasCallbacks::new(&mut draw));
    });
    run_frame(
        &egui,
        raw_frame(0.2, vec![Event::PointerMoved(resize + vec2(30.0, 20.0))]),
        |ui| {
            canvas.show(ui, &mut store, &mut FlowCanvasCallbacks::new(&mut draw));
        },
    );
    assert!(canvas.engine.presentation(&store).resizing_node.is_some());
}

#[test]
fn measured_port_moves_and_disappearing_port_clears_anchor_in_the_same_frame() {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(
        Node::new("source", CanvasPoint::new(70.0, 80.0), ())
            .with_fixed_size(CanvasSize::new(160.0, 128.0)),
    );
    let b = graph.add_node(
        Node::new("target", CanvasPoint::new(390.0, 80.0), ())
            .with_fixed_size(CanvasSize::new(120.0, 128.0)),
    );
    let output = graph.add_port(Port::new(a, "out", PortDirection::Out));
    let input = graph.add_port(Port::new(b, "in", PortDirection::In));
    let edge =
        graph.add_edge(Edge::between_ports(a, output, b, input).with_route(EdgeRoute::Straight));
    let mut store = GraphStore::new(graph);
    let revisions = store.revisions();
    let mut canvas = FlowCanvasState::default().with_workflow_preset();
    let egui = egui::Context::default();
    for (step, offset, unreported, expected_y) in [
        (0, Some(20.0), false, 100.0),
        (1, Some(101.0), false, 181.0),
        (2, None, true, 181.0),
        (3, None, false, 144.0),
    ] {
        run_frame(&egui, raw_frame(f64::from(step) * 0.1, Vec::new()), |ui| {
            let mut draw =
                |ui: &mut egui::Ui, store: &GraphStore, ctx: &mut NodeRenderContext<'_>| {
                    card(ui, store, ctx);
                    if ctx.id() == a {
                        if let Some(y) = offset {
                            let socket = ctx.rect.right_top() + vec2(-4.0, y);
                            ctx.track_port(
                                ui,
                                output,
                                HandlePosition::Right,
                                Rect::from_center_size(socket, Vec2::splat(8.0)),
                            );
                        } else if unreported {
                            ctx.skip_port_measurement();
                        }
                    }
                };
            canvas.show(ui, &mut store, &mut FlowCanvasCallbacks::new(&mut draw));
        });
        let view = canvas.engine.view();
        assert_eq!(
            view.edge_route(edge).unwrap().endpoints.source.point.y,
            expected_y
        );
        assert_eq!(view.port_geometry(output).is_none(), step == 3);
    }
    assert_ne!(
        hit(&canvas, &store, pos2(226.0, 181.0)),
        HitTarget::Port(output)
    );
    assert_eq!(store.revisions(), revisions);
}

#[test]
fn measured_ports_and_paint_order_are_current_on_the_first_frame() {
    let mut graph: Graph = Graph::new();
    let backdrop = graph.add_node(
        Node::new("frame", CanvasPoint::new(28.0, 34.0), ())
            .with_z_index(-1)
            .with_fixed_size(CanvasSize::new(480.0, 220.0)),
    );
    let left = graph.add_node(Node::new("auto", CanvasPoint::new(60.0, 60.0), ()));
    let right = graph.add_node(Node::new("auto", CanvasPoint::new(330.0, 70.0), ()));
    let output = graph.add_port(Port::new(left, "out", PortDirection::Out));
    let input = graph.add_port(Port::new(right, "in", PortDirection::In));
    let edge = graph
        .add_edge(Edge::between_ports(left, output, right, input).with_route(EdgeRoute::Straight));
    let mut store = GraphStore::new(graph);
    let mut canvas = FlowCanvasState::default()
        .with_node_connect_handle_visibility(
            jellyflow::NodeConnectHandleVisibility::HoveredOrSelected,
        )
        .with_appearance(
            CanvasAppearance::default().with_background(jellyflow::CanvasBackground::none()),
        );
    let mut profile = *canvas.engine.profile();
    profile.scene.compact_zoom = Some(0.8);
    profile.scene.overview_zoom = Some(0.4);
    canvas.engine.set_profile(profile);

    let egui = egui::Context::default();
    let mut draw = |ui: &mut egui::Ui, _: &GraphStore, ctx: &mut NodeRenderContext<'_>| {
        let size = match ctx.item.lod {
            NodeLod::Full => vec2(120.0, 95.0),
            NodeLod::Compact => vec2(90.0, 40.0),
            _ => vec2(40.0, 20.0),
        } * ctx.zoom;
        let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
        let color = if ctx.item.id == backdrop {
            Color32::DARK_GREEN
        } else {
            Color32::DARK_BLUE
        };
        ui.painter().rect_filled(rect, 0, color);
        if ctx.item.id == left {
            ctx.track_port(
                ui,
                output,
                HandlePosition::Right,
                Rect::from_center_size(
                    rect.right_top() + vec2(0.0, 61.0) * ctx.zoom,
                    Vec2::splat(8.0) * ctx.zoom,
                ),
            );
        }
        if ctx.item.id == right {
            ctx.track_port(
                ui,
                input,
                HandlePosition::Left,
                Rect::from_center_size(
                    rect.left_top() + vec2(0.0, 22.0) * ctx.zoom,
                    Vec2::splat(8.0) * ctx.zoom,
                ),
            );
        }
    };
    let mut edge_style = |_: &GraphStore, _: jellyflow::EdgeStyleTarget| {
        EdgeStyle::default().with_color(Color32::YELLOW)
    };
    let mut callbacks = FlowCanvasCallbacks::new(&mut draw);
    callbacks.edge_style = Some(&mut edge_style);

    let rendered = run_frame(&egui, raw_frame(0.0, Vec::new()), |ui| {
        canvas.show(ui, &mut store, &mut callbacks);
    });
    let route = canvas.engine.view().edge_route(edge).unwrap();
    assert_eq!(
        canvas.engine.view().node_size(left),
        Some(CanvasSize::new(120.0, 95.0))
    );
    assert_eq!(route.endpoints.source.point.y, 121.0);
    assert_eq!(route.endpoints.target.point.y, 92.0);
    let bounds = rendered
        .shapes
        .iter()
        .find_map(|entry| match &entry.shape {
            Shape::Vec(shapes) if !shapes.is_empty() => Some(shapes[0].visual_bounding_rect()),
            _ => None,
        })
        .expect("an edge must be painted in the first pass");
    assert!(
        bounds.expand(2.0).contains(pos2(
            route.endpoints.source.point.x,
            route.endpoints.source.point.y
        )),
        "edge bounds {bounds:?} should cover source endpoint {:?}",
        route.endpoints.source.point
    );

    let backdrop_idx = rendered
        .shapes
        .iter()
        .position(
            |entry| matches!(&entry.shape, Shape::Rect(item) if item.fill == Color32::DARK_GREEN),
        )
        .unwrap();
    let edge_idx = rendered
        .shapes
        .iter()
        .position(|entry| matches!(&entry.shape, Shape::Vec(items) if !items.is_empty()))
        .unwrap();
    let card_idx = rendered
        .shapes
        .iter()
        .position(
            |entry| matches!(&entry.shape, Shape::Rect(item) if item.fill == Color32::DARK_BLUE),
        )
        .unwrap();
    assert!(backdrop_idx < edge_idx && edge_idx < card_idx);

    for zoom in [0.65, 0.3] {
        canvas
            .engine
            .set_viewport(ViewportTransform::new(CanvasPoint::default(), zoom).unwrap());
        let _ = run_frame(&egui, raw_frame(0.1, Vec::new()), |ui| {
            canvas.show(ui, &mut store, &mut callbacks);
        });
        // Canonical measurements stay strictly protected in Compact and Overview LOD.
        assert_eq!(
            canvas.engine.view().node_size(left),
            Some(CanvasSize::new(120.0, 95.0))
        );
        assert_eq!(
            canvas
                .engine
                .view()
                .port_geometry(output)
                .unwrap()
                .anchor
                .point
                .y,
            121.0
        );
    }
}

#[test]
fn accesskit_widget_info_exposes_canvas_nodes_and_ports() {
    let mut graph: Graph = Graph::new();
    let node = graph.add_node(
        Node::new("shader", CanvasPoint::new(100.0, 100.0), ())
            .with_fixed_size(CanvasSize::new(160.0, 80.0)),
    );
    graph.nodes.get_mut(&node).unwrap().draggable = Some(false);
    let port = graph.add_port(Port::new(node, "base_color", PortDirection::In));
    let mut store = GraphStore::new(graph);
    let mut canvas = FlowCanvasState::default().with_shader_graph_preset();
    canvas.select_node(&store, Some(node));

    let egui = egui::Context::default();
    egui.enable_accesskit();

    let mut draw = |ui: &mut egui::Ui, _: &GraphStore, ctx: &mut NodeRenderContext<'_>| {
        assert!(!ctx.can_drag() && !ctx.is_locked());
        ctx.set_accessible_label("PBR Material");
        let (rect, _) = ui.allocate_exact_size(vec2(160.0, 80.0) * ctx.zoom, Sense::hover());
        ctx.track_port_labeled(
            ui,
            port,
            HandlePosition::Left,
            Rect::from_center_size(rect.left_center(), Vec2::splat(10.0)),
            "Base Color",
        );
    };
    let mut cb = FlowCanvasCallbacks::new(&mut draw);
    let out = run_frame(&egui, raw_frame(0.0, Vec::new()), |ui| {
        canvas.show(ui, &mut store, &mut cb);
    });
    let update = out
        .platform_output
        .accesskit_update
        .expect("AccessKit update must be emitted when enabled");
    let find = |prefix: &str| {
        update
            .nodes
            .iter()
            .find(|(_, n)| n.label().is_some_and(|s| s.starts_with(prefix)))
            .map(|(_, n)| n)
            .unwrap()
    };
    let region = find("Canvas,");
    assert_eq!(region.role(), egui::Role::Region);
    assert_eq!(region.description(), Some("PBR Material selected"));
    let group = find("PBR Material");
    assert_eq!(group.is_selected(), Some(true));
    assert_eq!(group.role(), egui::Role::Group);
    let socket = find("Base Color");
    assert_eq!(socket.role(), egui::Role::Group);
    assert!(!socket.is_disabled());
    let labels: Vec<String> = update
        .nodes
        .iter()
        .filter_map(|(_, n)| n.label().map(str::to_owned))
        .collect();
    assert!(
        labels
            .iter()
            .any(|l| l == "Canvas, 1 node, 1 selected, 0 edges, 100% zoom"),
        "expected canvas region label in AccessKit tree, got {labels:?}"
    );
    assert!(
        labels.iter().any(|l| l == "PBR Material, selected"),
        "expected node group label with state suffix in AccessKit tree, got {labels:?}"
    );
    assert!(
        labels.iter().any(|l| l == "Base Color, left port"),
        "expected labeled port group in AccessKit tree, got {labels:?}"
    );
}

#[test]
fn read_only_source_renders_directly_with_a_disabled_port() {
    let mut graph: Graph = Graph::new();
    let id = graph.add_node(Node::new("card", CanvasPoint::new(40., 40.), ()));
    let port = graph.add_port(Port::new(id, "in", PortDirection::In));
    let mut source = jellyflow::ReadOnly::new(graph);
    let mut canvas = FlowCanvasState::default();
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let output = run_frame(&ctx, raw_frame(0., vec![]), |ui| {
        let mut render = |ui: &mut egui::Ui,
                          _: &jellyflow::ReadOnly<Graph>,
                          node: &mut NodeRenderContext<'_>| {
            let (rect, _) = ui.allocate_exact_size(vec2(100., 50.), Sense::hover());
            node.track_port(
                ui,
                port,
                HandlePosition::Left,
                Rect::from_center_size(rect.left_center(), Vec2::splat(8.)),
            );
        };
        canvas.show(ui, &mut source, &mut FlowCanvasCallbacks::new(&mut render));
    });
    assert_eq!(
        canvas.engine.view().node_size(id),
        Some(CanvasSize::new(100., 50.))
    );
    assert!(
        output
            .platform_output
            .accesskit_update
            .unwrap()
            .nodes
            .iter()
            .any(|(_, n)| n.label() == Some("left port, disabled") && n.is_disabled())
    );
}

#[test]
fn unlabeled_primary_reaches_custom_size_and_paint_callbacks() {
    let mut graph: Graph = Graph::new();
    let [a, b] = [50., 400.].map(|x| {
        graph.add_node(
            Node::new("card", CanvasPoint::new(x, 90.), ())
                .with_fixed_size(CanvasSize::new(90., 50.)),
        )
    });
    let edge = graph.add_edge(Edge::between_nodes(a, b));
    let mut store = GraphStore::new(graph);
    let mut canvas = FlowCanvasState::default();
    let mut scene = canvas.engine.profile().scene;
    scene.include_unlabeled_edge_labels = true;
    canvas.engine.set_scene_settings(scene);
    let mut measured = false;
    let mut painted = false;
    run_frame(&egui::Context::default(), raw_frame(0., vec![]), |ui| {
        let mut node = |_: &mut egui::Ui, _: &GraphStore, _: &mut NodeRenderContext<'_>| {};
        let mut measure =
            |_: &egui::Painter, _: &GraphStore, label: &jellyflow_egui::EdgeLabelContext| {
                assert!(label.text.is_empty());
                measured = true;
                vec2(64., 20.)
            };
        let mut paint =
            |ui: &mut egui::Ui, _: &GraphStore, label: jellyflow_egui::EdgeLabelContext| {
                assert!(label.text.is_empty());
                painted = true;
                ui.label("custom");
            };
        let mut cb = FlowCanvasCallbacks::new(&mut node);
        cb.edge_label = Some(ScreenOverlay::with_size_resolver(&mut measure, &mut paint));
        canvas.show(ui, &mut store, &mut cb);
    });
    assert!(measured && painted && canvas.engine.edge_label_bounds(edge).is_some());
}

#[test]
fn overview_ports_are_disabled_for_scene_and_override() {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let mut graph = Graph::new();
    let node = graph.add_node(
        Node::new("card", CanvasPoint::new(120., 120.), ())
            .with_fixed_size(CanvasSize::new(120., 50.)),
    );
    let port = graph.add_port(Port::new(node, "input", PortDirection::In));
    let mut store = GraphStore::new(graph);
    let mut canvas = FlowCanvasState::default();
    let mut scene = canvas.engine.profile().scene;
    scene.compact_zoom = Some(0.8);
    scene.overview_zoom = Some(0.4);
    canvas.engine.set_scene_settings(scene);
    let mut run = |canvas: &mut FlowCanvasState, time, disabled| {
        let out = run_frame(&ctx, raw_frame(time, vec![]), |ui| {
            let mut draw = |ui: &mut egui::Ui, _: &GraphStore, n: &mut NodeRenderContext<'_>| {
                n.track_port(
                    ui,
                    port,
                    HandlePosition::Left,
                    Rect::from_center_size(n.rect.left_center(), Vec2::splat(8.)),
                );
            };
            canvas.show(ui, &mut store, &mut FlowCanvasCallbacks::new(&mut draw));
        });
        assert!(
            out.platform_output
                .accesskit_update
                .unwrap()
                .nodes
                .iter()
                .any(|(_, n)| n.label()
                    == Some(if disabled {
                        "left port, disabled"
                    } else {
                        "left port"
                    })
                    && n.is_disabled() == disabled)
        );
    };
    run(&mut canvas, 0., false);
    canvas.set_node_lod_override(node, Some(NodeLod::Overview));
    run(&mut canvas, 0.1, true);
    canvas.clear_node_lod_overrides();
    canvas
        .engine
        .set_viewport(ViewportTransform::new(CanvasPoint::default(), 0.3).unwrap());
    run(&mut canvas, 0.2, true);
    assert_eq!(canvas.lod(), NodeLod::Overview);
}
