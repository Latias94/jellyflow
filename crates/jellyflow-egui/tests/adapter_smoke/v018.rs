use egui::{
    Color32, CursorIcon, Event, Key, Modifiers, Rect, Sense, Shape, TouchDeviceId, TouchId,
    TouchPhase, pos2, vec2,
};
use jellyflow::{
    BranchSummary, CanvasEvent, CanvasPart, CanvasPoint, CanvasProfile, CanvasRect, CanvasSize,
    ConnectHandleGlyph, ConnectTriggerMode, CustomPointerPhase, EdgeRoute, Graph, GraphSource,
    GraphStore, HandlePosition, HostShortcut, InputContext, KeyBinding, KeyBindingOverride,
    KeyChord, KeySample, KeymapOverrides, LayoutCoordinatePolicy, LogicalKey, MiniMapPlacement,
    ModifiersState, MotionProfile, Node, Port, PortDirection, ResizeHandleStyle, ToolMode,
    ViewPoint, ViewRect, ViewSize, ViewportTransform,
};
use jellyflow_egui::{
    CanvasAppearance, CanvasChromeStyle, FlowCanvasCallbacks, FlowCanvasState, NodeRenderContext,
};

use super::support::{button, card, hit, key, raw_frame, run_frame, step_canvas};

#[test]
fn resize_handle_style_paints_four_corners_and_resizes_from_invisible_edge_bands() {
    let mut graph: Graph = Graph::new();
    let id = graph.add_node(
        Node::new("card", CanvasPoint::new(100.0, 100.0), ())
            .with_fixed_size(CanvasSize::new(160.0, 100.0))
            .with_resizable(true),
    );
    let mut store = GraphStore::new(graph);
    let ctx = egui::Context::default();
    let mut canvas = FlowCanvasState::default();
    canvas.set_motion_profile(MotionProfile::instant());
    canvas.select_node(&store, Some(id));

    let count_resize_rects = |out: &egui::FullOutput, accent: Color32| {
        out.shapes
            .iter()
            .filter(|entry| match &entry.shape {
                Shape::Rect(rect) => {
                    (rect.stroke.color == accent || rect.fill == accent)
                        && (6.5..=9.5).contains(&rect.rect.width())
                        && (6.5..=9.5).contains(&rect.rect.height())
                }
                _ => false,
            })
            .count()
    };

    let out = run_frame(&ctx, raw_frame(0.0, vec![]), |ui| {
        canvas.show(ui, &mut store, &mut FlowCanvasCallbacks::new(&mut card));
    });
    assert_eq!(
        count_resize_rects(&out, canvas.appearance.theme.interaction.accent),
        4
    );

    // Invisible edge hit bands show directional resize cursors without painting mid-edge boxes.
    let top_edge = pos2(180.0, 99.0);
    let out_top = run_frame(
        &ctx,
        raw_frame(0.05, vec![Event::PointerMoved(top_edge)]),
        |ui| {
            canvas.show(ui, &mut store, &mut FlowCanvasCallbacks::new(&mut card));
        },
    );
    assert_eq!(
        out_top.platform_output.cursor_icon,
        CursorIcon::ResizeVertical
    );

    let right_edge = pos2(261.0, 150.0);
    let out_right = run_frame(
        &ctx,
        raw_frame(0.10, vec![Event::PointerMoved(right_edge)]),
        |ui| {
            canvas.show(ui, &mut store, &mut FlowCanvasCallbacks::new(&mut card));
        },
    );
    assert_eq!(
        out_right.platform_output.cursor_icon,
        CursorIcon::ResizeHorizontal
    );

    // Dragging the invisible right edge band resizes the node cleanly.
    step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        0.12,
        vec![button(right_edge, true)],
    );
    step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        0.14,
        vec![Event::PointerMoved(pos2(301.0, 150.0))],
    );
    let released = step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        0.16,
        vec![button(pos2(301.0, 150.0), false)],
    );
    assert!(released.changed);
    let resized = store.node(id).unwrap().sizing.width.fixed_value().unwrap();
    assert!((resized - 200.0).abs() < 2.0, "got {resized:?}");

    canvas.set_resize_handle_style(ResizeHandleStyle::EightHandles);
    let eight = run_frame(&ctx, raw_frame(0.20, vec![]), |ui| {
        canvas.show(ui, &mut store, &mut FlowCanvasCallbacks::new(&mut card));
    });
    assert_eq!(
        count_resize_rects(&eight, canvas.appearance.theme.interaction.accent),
        8
    );

    canvas.set_resize_handle_style(ResizeHandleStyle::EdgeHitOnly);
    let none = run_frame(&ctx, raw_frame(0.25, vec![]), |ui| {
        canvas.show(ui, &mut store, &mut FlowCanvasCallbacks::new(&mut card));
    });
    assert_eq!(
        count_resize_rects(&none, canvas.appearance.theme.interaction.accent),
        0
    );
}

#[test]
fn progressive_connect_handles_click_emit_or_drag_and_glyphs() {
    let mut graph: Graph = Graph::new();
    let id = graph.add_node(
        Node::new("card", CanvasPoint::new(160.0, 140.0), ())
            .with_fixed_size(CanvasSize::new(160.0, 100.0)),
    );
    let mut store = GraphStore::new(graph);
    let ctx = egui::Context::default();
    let mut canvas = FlowCanvasState::default()
        .with_spatial_preset()
        .with_node_connect_handle_visibility(
            jellyflow::NodeConnectHandleVisibility::HoveredOrSelected,
        );
    canvas.set_connect_trigger_mode(ConnectTriggerMode::ClickEmitOrDrag);
    canvas.select_node(&store, Some(id));

    let right_handle = pos2(336.0, 190.0);
    let resting = run_frame(&ctx, raw_frame(0.0, vec![]), |ui| {
        canvas.show(ui, &mut store, &mut FlowCanvasCallbacks::new(&mut card));
    });
    let surface = canvas.appearance.theme.surface.card;
    let handle_radius = |out: &egui::FullOutput| {
        out.shapes.iter().find_map(|entry| match &entry.shape {
            Shape::Circle(c) if c.center.distance(right_handle) < 0.5 => {
                Some(c.radius + c.stroke.width * 0.5)
            }
            _ => None,
        })
    };
    let glyph_lines = |out: &egui::FullOutput| {
        out.shapes
            .iter()
            .filter(|entry| match &entry.shape {
                Shape::LineSegment { points, stroke } => {
                    stroke.color.r() == surface.r()
                        && stroke.color.g() == surface.g()
                        && stroke.color.b() == surface.b()
                        && stroke.color.a() > 0
                        && points[0].distance(right_handle) < 12.0
                        && points[1].distance(right_handle) < 12.0
                }
                _ => false,
            })
            .count()
    };

    // Stage 1: subtle resting dot without a `+` glyph.
    assert_eq!(handle_radius(&resting), Some(3.5));
    assert_eq!(glyph_lines(&resting), 0);

    // Stage 2: hovering expands the handle and reveals the `+` glyph (2 orthogonal lines).
    step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        0.02,
        vec![Event::PointerMoved(right_handle)],
    );
    let mut hovered_out = None;
    for step in 1..=15 {
        hovered_out = Some(run_frame(
            &ctx,
            raw_frame(0.02 + step as f64 * 0.02, vec![]),
            |ui| {
                canvas.show(ui, &mut store, &mut FlowCanvasCallbacks::new(&mut card));
            },
        ));
    }
    let hovered_out = hovered_out.unwrap();
    assert!(handle_radius(&hovered_out).unwrap() > 6.0);
    assert_eq!(glyph_lines(&hovered_out), 2);

    // Switching the hover glyph to DirectionalArrow paints 3 arrow strokes.
    canvas.appearance.chrome = CanvasChromeStyle::egui_defaults()
        .with_connect_handle_hover_glyph(ConnectHandleGlyph::DirectionalArrow);
    let arrow_out = run_frame(&ctx, raw_frame(0.40, vec![]), |ui| {
        canvas.show(ui, &mut store, &mut FlowCanvasCallbacks::new(&mut card));
    });
    assert_eq!(glyph_lines(&arrow_out), 3);

    // Click emits ConnectHandleClicked without starting a sticky wire.
    step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        0.45,
        vec![button(right_handle, true)],
    );
    let clicked = step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        0.47,
        vec![button(right_handle, false)],
    );
    assert!(clicked.events.iter().any(|event| matches!(
        event,
        CanvasEvent::ConnectHandleClicked {
            node,
            side: HandlePosition::Right,
            ..
        } if *node == id
    )));
    assert!(
        canvas
            .engine
            .presentation(&store)
            .connection_preview
            .is_none()
    );

    // Dragging beyond threshold starts a wire and emits WireDropped when configured.
    let mut profile = *canvas.engine.profile();
    profile.connection.empty_wire_drop = jellyflow::EmptyWireDropPolicy::EmitWireDrop;
    canvas.set_profile(profile);
    step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        0.55,
        vec![
            Event::PointerMoved(right_handle),
            button(right_handle, true),
        ],
    );
    step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        0.57,
        vec![Event::PointerMoved(pos2(480.0, 190.0))],
    );
    let dropped = step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        0.59,
        vec![button(pos2(480.0, 190.0), false)],
    );
    assert!(dropped.dropped_wire().is_some());
    assert!(
        !dropped
            .events
            .iter()
            .any(|event| matches!(event, CanvasEvent::ConnectHandleClicked { .. }))
    );
}

#[test]
fn hud_occluders_protect_cursors_minimap_grabs_and_rejected_wire_shows_not_allowed() {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(
        Node::new("a", CanvasPoint::new(140.0, 100.0), ())
            .with_fixed_size(CanvasSize::new(120.0, 80.0)),
    );
    let b = graph.add_node(
        Node::new("b", CanvasPoint::new(340.0, 100.0), ())
            .with_fixed_size(CanvasSize::new(120.0, 80.0)),
    );
    let out_a = graph.add_port(Port::new(a, "out_a", PortDirection::Out));
    let out_b = graph.add_port(Port::new(b, "out_b", PortDirection::Out));
    let mut store = GraphStore::new(graph);
    let ctx = egui::Context::default();
    let mut canvas = FlowCanvasState::default().with_shader_graph_preset();
    let hud = ViewRect::new(ViewPoint::default(), ViewSize::new(100.0, 480.0));
    canvas.set_occluders(&[hud]);

    let mut render_ports = |ui: &mut egui::Ui, _: &GraphStore, node: &mut NodeRenderContext<'_>| {
        ui.allocate_exact_size(vec2(120.0, 80.0) * node.zoom, Sense::hover());
        let port = if node.id() == a { out_a } else { out_b };
        let socket = Rect::from_center_size(
            pos2(node.rect.right(), node.rect.center().y),
            vec2(14.0, 14.0),
        );
        node.track_port(ui, port, HandlePosition::Right, socket);
    };

    // Prime frame & check Hand tool cursor over open canvas vs HUD occluder.
    canvas.set_tool_mode(ToolMode::Hand);
    run_frame(&ctx, raw_frame(0.0, vec![]), |ui| {
        canvas.show(
            ui,
            &mut store,
            &mut FlowCanvasCallbacks::new(&mut render_ports),
        );
    });
    let over_canvas = run_frame(
        &ctx,
        raw_frame(0.05, vec![Event::PointerMoved(pos2(300.0, 260.0))]),
        |ui| {
            canvas.show(
                ui,
                &mut store,
                &mut FlowCanvasCallbacks::new(&mut render_ports),
            );
        },
    );
    assert_eq!(over_canvas.platform_output.cursor_icon, CursorIcon::Grab);

    let mut hud_part = None;
    let over_hud = run_frame(
        &ctx,
        raw_frame(0.10, vec![Event::PointerMoved(pos2(50.0, 100.0))]),
        |ui| {
            // Simulate a HUD button setting PointingHand before canvas paints.
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            let resp = canvas.show(
                ui,
                &mut store,
                &mut FlowCanvasCallbacks::new(&mut render_ports),
            );
            hud_part = resp.hovered_part();
        },
    );
    assert_eq!(hud_part, Some(CanvasPart::Occluder));
    assert_eq!(
        over_hud.platform_output.cursor_icon,
        CursorIcon::PointingHand
    );

    // Minimap shows Grab on hover and Grabbing while dragging in Select mode.
    canvas.set_tool_mode(ToolMode::Select);
    let map_center = canvas.minimap_screen_rect().unwrap().center();
    let over_map = run_frame(
        &ctx,
        raw_frame(0.15, vec![Event::PointerMoved(map_center)]),
        |ui| {
            canvas.show(
                ui,
                &mut store,
                &mut FlowCanvasCallbacks::new(&mut render_ports),
            );
        },
    );
    assert_eq!(over_map.platform_output.cursor_icon, CursorIcon::Grab);
    let drag_map = run_frame(
        &ctx,
        raw_frame(0.20, vec![button(map_center, true)]),
        |ui| {
            canvas.show(
                ui,
                &mut store,
                &mut FlowCanvasCallbacks::new(&mut render_ports),
            );
        },
    );
    assert_eq!(drag_map.platform_output.cursor_icon, CursorIcon::Grabbing);
    run_frame(
        &ctx,
        raw_frame(0.25, vec![button(map_center, false)]),
        |ui| {
            canvas.show(
                ui,
                &mut store,
                &mut FlowCanvasCallbacks::new(&mut render_ports),
            );
        },
    );

    // Dragging an output port onto another output port shows NotAllowed.
    let from = pos2(260.0, 140.0);
    let to = pos2(460.0, 140.0);
    run_frame(
        &ctx,
        raw_frame(0.30, vec![Event::PointerMoved(from), button(from, true)]),
        |ui| {
            canvas.show(
                ui,
                &mut store,
                &mut FlowCanvasCallbacks::new(&mut render_ports),
            );
        },
    );
    let rejected = run_frame(&ctx, raw_frame(0.35, vec![Event::PointerMoved(to)]), |ui| {
        canvas.show(
            ui,
            &mut store,
            &mut FlowCanvasCallbacks::new(&mut render_ports),
        );
    });
    assert_eq!(rejected.platform_output.cursor_icon, CursorIcon::NotAllowed);
}

#[test]
fn keymap_overrides_rebind_command_v_and_dispatch_bindings() {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(
        Node::new("a", CanvasPoint::new(80.0, 80.0), ())
            .with_fixed_size(CanvasSize::new(100.0, 60.0)),
    );
    let b = graph.add_node(
        Node::new("b", CanvasPoint::new(260.0, 80.0), ())
            .with_fixed_size(CanvasSize::new(100.0, 60.0)),
    );
    let mut store = GraphStore::new(graph);
    let ctx = egui::Context::default();

    let mut overrides = KeymapOverrides::default();
    let cmd_v = KeyChord::new(
        LogicalKey::Char('v'),
        ModifiersState::new(false, false, false, false, true),
    );
    overrides.bind(cmd_v, KeyBinding::Shortcut(HostShortcut::ZoomIn));
    let mut canvas = FlowCanvasState::default()
        .with_keymap_overrides(overrides)
        .with_host_reduce_motion(true);
    step_canvas(&ctx, &mut canvas, &mut store, 0.0, vec![]);
    canvas.request_focus(&ctx);

    let zoom_before = canvas.engine.viewport().zoom;
    assert_eq!(
        canvas.resolve_key_binding(KeySample::new(
            LogicalKey::Char('v'),
            ModifiersState::new(false, false, false, false, true),
        )),
        Some(KeyBinding::Shortcut(HostShortcut::ZoomIn))
    );
    step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        0.1,
        vec![
            key(Key::V, Modifiers::COMMAND, true),
            key(Key::V, Modifiers::COMMAND, false),
        ],
    );
    assert!(
        canvas.engine.viewport().zoom > zoom_before,
        "rebound Cmd+V must reach canvas key handling"
    );

    // Host-resolved dispatch_key_binding and dispatch_with_key_resolver forward events cleanly.
    let mut context = InputContext::default();
    context.has_keyboard_focus = true;
    assert!(canvas.dispatch_key_binding(
        &mut store,
        KeyBinding::Shortcut(jellyflow::HostShortcut::SelectAll),
        context,
    ));
    let resp = step_canvas(&ctx, &mut canvas, &mut store, 0.2, vec![]);
    assert!(canvas.engine.view().selection().nodes.contains(&a));
    assert!(canvas.engine.view().selection().nodes.contains(&b));
    assert!(
        resp.events
            .iter()
            .any(|event| matches!(event, CanvasEvent::SelectionChanged { .. }))
    );

    assert!(canvas.dispatch_with_key_resolver(
        &mut store,
        KeySample::new(LogicalKey::Char('r'), ModifiersState::default()),
        context,
        |_| KeyBindingOverride::Bind(KeyBinding::Shortcut(HostShortcut::ResetZoom)),
    ));
    assert!((canvas.engine.viewport().zoom - 1.0).abs() < 1e-4);
}

#[test]
fn wake_demand_and_no_duplicate_fold_focus_or_settle_events() {
    let mut graph: Graph = Graph::new();
    let root = graph.add_node(
        Node::new("root", CanvasPoint::new(40.0, 120.0), ())
            .with_fixed_size(CanvasSize::new(100.0, 50.0)),
    );
    let _child = graph.add_node(
        Node::new("child", CanvasPoint::new(220.0, 120.0), ())
            .with_fixed_size(CanvasSize::new(100.0, 50.0))
            .with_branch_parent(root, 0),
    );
    let mut store = GraphStore::new(graph);
    let ctx = egui::Context::default();
    let mut canvas = FlowCanvasState::default()
        .with_mindmap_preset()
        .with_host_reduce_motion(true);
    step_canvas(&ctx, &mut canvas, &mut store, 0.0, vec![]);

    assert!(canvas.set_view_collapsed(&store, root, Some(true)));
    let folded = step_canvas(&ctx, &mut canvas, &mut store, 0.1, vec![]);
    let fold_events = folded
        .events
        .iter()
        .filter(|e| {
            matches!(
                e,
                CanvasEvent::NodeFoldToggled {
                    node,
                    collapsed: true,
                    ..
                } if *node == root
            )
        })
        .count();
    assert_eq!(fold_events, 1);

    assert!(canvas.set_focus_root(&store, Some(root)));
    let focused = step_canvas(&ctx, &mut canvas, &mut store, 0.2, vec![]);
    let focus_events = focused
        .events
        .iter()
        .filter(|e| {
            matches!(
                e,
                CanvasEvent::FocusRootChanged {
                    root: Some(id),
                    ..
                } if *id == root
            )
        })
        .count();
    assert_eq!(focus_events, 1);

    canvas.navigate_to(
        ViewportTransform::new(CanvasPoint::new(30.0, 15.0), 1.0).unwrap(),
        None,
    );
    let moved = step_canvas(&ctx, &mut canvas, &mut store, 0.3, vec![]);
    let settle_events = moved
        .events
        .iter()
        .filter(|e| matches!(e, CanvasEvent::ViewportSettled(_)))
        .count();
    assert_eq!(settle_events, 1);
    assert!(moved.viewport_settled().is_some());

    let idle = step_canvas(&ctx, &mut canvas, &mut store, 0.4, vec![]);
    assert!(idle.viewport_settled().is_none());
    assert!(canvas.wake_demand().is_idle());
}

#[test]
fn projected_view_never_writes_doc_pos_on_blank_drop_and_auto_fits_containers() {
    let mut graph: Graph = Graph::new();
    let frame_node = graph.add_node(Node::container_frame(
        "frame",
        CanvasRect::new(CanvasPoint::new(20.0, 20.0), CanvasSize::new(200.0, 120.0)),
        (),
    ));
    let member = graph.add_node(
        Node::new("item", CanvasPoint::new(60.0, 50.0), ())
            .with_fixed_size(CanvasSize::new(100.0, 50.0))
            .with_container(frame_node),
    );
    let free = graph.add_node(
        Node::new("free", CanvasPoint::new(320.0, 60.0), ())
            .with_fixed_size(CanvasSize::new(100.0, 50.0)),
    );
    let mut store = GraphStore::new(graph);
    let ctx = egui::Context::default();
    let mut canvas = FlowCanvasState::new(CanvasProfile::projected_mindmap());
    assert_eq!(
        canvas.engine.profile().interaction.layout_coordinate_policy,
        LayoutCoordinatePolicy::ProjectedView
    );
    step_canvas(&ctx, &mut canvas, &mut store, 0.0, vec![]);

    // Dragging a free node onto blank canvas in ProjectedView must not commit MoveNodes.
    let start = pos2(370.0, 85.0);
    let end = pos2(480.0, 240.0);
    step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        0.05,
        vec![Event::PointerMoved(start), button(start, true)],
    );
    step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        0.10,
        vec![Event::PointerMoved(end)],
    );
    let released = step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        0.15,
        vec![button(end, false)],
    );
    assert!(!released.changed);
    assert_eq!(store.node(free).unwrap().pos, CanvasPoint::new(320.0, 60.0));

    // Projected view layout override + auto_fit_projected_containers wraps member in view space
    // without mutating persistent NodeExtent.
    assert!(canvas.set_view_layout_overrides(
        frame_node,
        [(member, CanvasPoint::new(300.0, 180.0))],
        false,
    ));
    assert!(canvas.auto_fit_projected_containers(&store, 16.0));
    step_canvas(&ctx, &mut canvas, &mut store, 0.25, vec![]);
    let screen = canvas.node_screen_bounds(&store, frame_node).unwrap();
    assert!(
        screen.contains(pos2(350.0, 205.0)),
        "frame did not wrap projected member: {screen:?}"
    );
    let frame_sizing = store.node(frame_node).unwrap().sizing;
    assert_eq!(
        (
            frame_sizing.width.fixed_value(),
            frame_sizing.height.fixed_value()
        ),
        (Some(200.0), Some(120.0))
    );
}

#[test]
fn summary_bracket_click_selects_and_optical_hover_ramps_smoothly() {
    let mut graph: Graph = Graph::new();
    let parent = graph.add_node(
        Node::new("root", CanvasPoint::new(20.0, 120.0), ())
            .with_fixed_size(CanvasSize::new(80.0, 40.0)),
    );
    let first = graph.add_node(
        Node::new("a", CanvasPoint::new(180.0, 40.0), ())
            .with_fixed_size(CanvasSize::new(80.0, 40.0))
            .with_branch_parent(parent, 0),
    );
    let last = graph.add_node(
        Node::new("b", CanvasPoint::new(180.0, 200.0), ())
            .with_fixed_size(CanvasSize::new(80.0, 40.0))
            .with_branch_parent(parent, 1),
    );
    let summary = graph.add_node(
        Node::new("sum", CanvasPoint::new(340.0, 120.0), ())
            .with_fixed_size(CanvasSize::new(80.0, 40.0))
            .with_branch_summary(BranchSummary::new(parent, [first, last])),
    );
    let mut store = GraphStore::new(graph);
    let ctx = egui::Context::default();
    let mut canvas = FlowCanvasState::new(
        CanvasProfile::mindmap().with_derived_structural_connectors(EdgeRoute::fork_spine()),
    );
    step_canvas(&ctx, &mut canvas, &mut store, 0.0, vec![]);

    // Clicking the bracket apex selects the summary node without triggering rename/drag.
    let apex = pos2(338.0, 140.0);
    assert_eq!(
        hit(&canvas, &store, apex),
        jellyflow::HitTarget::SummaryBracket(summary)
    );
    let clicked = step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        0.05,
        vec![
            Event::PointerMoved(apex),
            button(apex, true),
            button(apex, false),
        ],
    );
    assert!(canvas.engine.view().selection().nodes.contains(&summary));
    assert!(
        !clicked
            .events
            .iter()
            .any(|e| matches!(e, CanvasEvent::EditRequested(_)))
    );

    // Clear selection and verify optical hover ramps smoothly until idle.
    canvas.clear_selection(&store);
    step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        0.2,
        vec![Event::PointerMoved(pos2(10.0, 10.0))],
    );
    for i in 1..=20 {
        step_canvas(&ctx, &mut canvas, &mut store, 0.2 + i as f64 * 0.02, vec![]);
    }
    step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        0.7,
        vec![Event::PointerMoved(pos2(380.0, 140.0))],
    );
    assert!(canvas.diagnostics().needs_tick.optical_animation);
    for i in 1..=25 {
        step_canvas(&ctx, &mut canvas, &mut store, 0.7 + i as f64 * 0.02, vec![]);
    }
    assert!(!canvas.diagnostics().needs_tick.optical_animation);
    assert!(canvas.wake_demand().is_idle());
}

#[test]
fn custom_pointer_forwards_touch_pressure_and_none_for_mouse() {
    let mut store = GraphStore::default();
    let ctx = egui::Context::default();
    let mut canvas = FlowCanvasState::default().with_tool_mode(ToolMode::Custom);
    step_canvas(&ctx, &mut canvas, &mut store, 0.0, vec![]);

    let start = pos2(120.0, 120.0);
    let moved = pos2(180.0, 150.0);
    let mouse_down = step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        0.1,
        vec![Event::PointerMoved(start), button(start, true)],
    );
    let down_events: Vec<_> = mouse_down.custom_pointer_events().collect();
    assert_eq!(down_events.len(), 1);
    assert_eq!(down_events[0].phase, CustomPointerPhase::Down);
    assert_eq!(down_events[0].pressure, None);
    let mouse_up = step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        0.15,
        vec![Event::PointerMoved(moved), button(moved, false)],
    );
    assert!(
        mouse_up
            .custom_pointer_events()
            .all(|ev| ev.pressure.is_none())
    );

    // Touch/stylus batches carrying Event::Touch { force: Some(..) } forward pressure cleanly.
    let device = TouchDeviceId(1);
    let touch_id = TouchId(7);
    let touch_down = step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        0.25,
        vec![
            Event::Touch {
                device_id: device,
                id: touch_id,
                phase: TouchPhase::Start,
                pos: start,
                force: Some(0.65),
            },
            Event::PointerMoved(start),
            button(start, true),
        ],
    );
    let down = touch_down.custom_pointer_events().next().unwrap();
    assert_eq!(down.phase, CustomPointerPhase::Down);
    assert_eq!(down.pressure, Some(0.65));

    let touch_move = step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        0.30,
        vec![
            Event::Touch {
                device_id: device,
                id: touch_id,
                phase: TouchPhase::Move,
                pos: moved,
                force: Some(0.90),
            },
            Event::PointerMoved(moved),
        ],
    );
    let mv = touch_move.custom_pointer_events().next().unwrap();
    assert_eq!(mv.phase, CustomPointerPhase::Move);
    assert_eq!(mv.pressure, Some(0.90));

    let touch_up = step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        0.35,
        vec![
            Event::Touch {
                device_id: device,
                id: touch_id,
                phase: TouchPhase::End,
                pos: moved,
                force: Some(0.0),
            },
            button(moved, false),
        ],
    );
    let up = touch_up.custom_pointer_events().next().unwrap();
    assert_eq!(up.phase, CustomPointerPhase::Up);
    assert_eq!(up.pressure, Some(0.0));
}

#[test]
fn keymap_overrides_rebind_paste_and_dispatch_copy_tracks_ownership() {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(
        Node::new("a", CanvasPoint::new(80.0, 80.0), ())
            .with_fixed_size(CanvasSize::new(100.0, 60.0)),
    );
    let mut store = GraphStore::new(graph);
    let ctx = egui::Context::default();

    let mut overrides = KeymapOverrides::default();
    let cmd_v = KeyChord::new(
        LogicalKey::Char('v'),
        ModifiersState::new(false, false, false, false, true),
    );
    let cmd_shift_y = KeyChord::new(
        LogicalKey::Char('y'),
        ModifiersState::new(true, false, false, false, true),
    );
    let cmd_shift_v = KeyChord::new(
        LogicalKey::Char('v'),
        ModifiersState::new(true, false, false, false, true),
    );
    overrides.unbind(cmd_v);
    overrides.bind(cmd_shift_y, KeyBinding::Shortcut(HostShortcut::Paste));
    overrides.bind(cmd_shift_v, KeyBinding::Shortcut(HostShortcut::Paste));

    let mut canvas = FlowCanvasState::default()
        .with_keymap_overrides(overrides)
        .with_host_reduce_motion(true);
    canvas.select_node(&store, Some(a));
    step_canvas(&ctx, &mut canvas, &mut store, 0.0, vec![]);
    canvas.request_focus(&ctx);

    let mut context = InputContext::default();
    context.has_keyboard_focus = true;

    // C-P1-6b: dispatch_key_binding Copy marks graph clipboard ownership via queue_effects
    // so a subsequent native Event::Paste with unchanged system text still pastes the graph copy.
    assert!(canvas.dispatch_key_binding(
        &mut store,
        KeyBinding::Shortcut(HostShortcut::Copy),
        context,
    ));
    let copied = step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        0.05,
        vec![
            key(Key::Y, Modifiers::COMMAND | Modifiers::SHIFT, true),
            Event::Paste("stale native clipboard".into()),
            key(Key::Y, Modifiers::COMMAND | Modifiers::SHIFT, false),
        ],
    );
    assert!(copied.paste_request.is_none());
    assert_eq!(store.graph().nodes.len(), 2);

    // dispatch_with_key_resolver Copy also marks graph ownership after a new native paste text.
    let copied_id = store
        .graph()
        .nodes
        .keys()
        .copied()
        .find(|&id| id != a)
        .expect("pasted node should exist");
    canvas.select_node(&store, Some(copied_id));
    assert!(canvas.dispatch_with_key_resolver(
        &mut store,
        KeySample::new(LogicalKey::Char('k'), ModifiersState::default()),
        context,
        |_| KeyBindingOverride::Bind(KeyBinding::Shortcut(HostShortcut::Copy)),
    ));
    let second = step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        0.10,
        vec![
            key(Key::Y, Modifiers::COMMAND | Modifiers::SHIFT, true),
            Event::Paste("stale native clipboard".into()),
            key(Key::Y, Modifiers::COMMAND | Modifiers::SHIFT, false),
        ],
    );
    assert!(second.paste_request.is_none());
    assert_eq!(store.graph().nodes.len(), 3);

    // C-P1-6a: Unbound Cmd+V must NOT trigger paste on press or release.
    step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        0.15,
        vec![
            key(Key::V, Modifiers::COMMAND, true),
            key(Key::V, Modifiers::COMMAND, false),
        ],
    );
    assert_eq!(store.graph().nodes.len(), 3);

    // Rebound Cmd+Shift+Y pastes once on press; repeat and release must not double-paste.
    let repeat_y = Event::Key {
        key: Key::Y,
        physical_key: None,
        pressed: true,
        repeat: true,
        modifiers: Modifiers::COMMAND | Modifiers::SHIFT,
    };
    step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        0.20,
        vec![
            key(Key::Y, Modifiers::COMMAND | Modifiers::SHIFT, true),
            repeat_y,
            key(Key::Y, Modifiers::COMMAND | Modifiers::SHIFT, false),
        ],
    );
    assert_eq!(store.graph().nodes.len(), 4);

    // Orphaned release of rebound chord must NOT invoke the Cmd+V missing-keydown workaround.
    step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        0.25,
        vec![key(Key::Y, Modifiers::COMMAND | Modifiers::SHIFT, false)],
    );
    assert_eq!(store.graph().nodes.len(), 4);

    // Rebound Cmd+Shift+V (same Key::V, different modifiers) pastes immediately on press,
    // does not double-paste on release, and ignores orphaned releases.
    step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        0.30,
        vec![key(Key::V, Modifiers::COMMAND | Modifiers::SHIFT, true)],
    );
    assert_eq!(store.graph().nodes.len(), 5);
    step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        0.35,
        vec![key(Key::V, Modifiers::COMMAND | Modifiers::SHIFT, false)],
    );
    assert_eq!(store.graph().nodes.len(), 5);
    step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        0.40,
        vec![key(Key::V, Modifiers::COMMAND | Modifiers::SHIFT, false)],
    );
    assert_eq!(store.graph().nodes.len(), 5);
}

#[test]
fn projected_presets_api_parity_and_folded_popover_visibility() {
    use jellyflow::{FrameBudgetPolicy, OffscreenIndicatorClickPolicy, PopoverPlacement};
    use jellyflow_egui::CanvasTheme;

    let projected_mm = FlowCanvasState::default().with_projected_mindmap_preset();
    assert_eq!(
        projected_mm
            .engine
            .profile()
            .interaction
            .layout_coordinate_policy,
        LayoutCoordinatePolicy::ProjectedView
    );
    let projected_outline = FlowCanvasState::default().with_projected_outline_preset();
    assert_eq!(
        projected_outline
            .engine
            .profile()
            .interaction
            .layout_coordinate_policy,
        LayoutCoordinatePolicy::ProjectedView
    );

    let mut graph: Graph = Graph::new();
    let frame_node = graph.add_node(Node::container_frame(
        "frame",
        CanvasRect::new(CanvasPoint::new(40.0, 40.0), CanvasSize::new(200.0, 120.0)),
        (),
    ));
    let root = graph.add_node(
        Node::new("root", CanvasPoint::new(80.0, 220.0), ())
            .with_fixed_size(CanvasSize::new(100.0, 50.0)),
    );
    let child = graph.add_node(
        Node::new("child", CanvasPoint::new(260.0, 220.0), ())
            .with_fixed_size(CanvasSize::new(100.0, 50.0))
            .with_branch_parent(root, 0),
    );
    let mut store = GraphStore::new(graph);
    let ctx = egui::Context::default();

    let mut canvas = FlowCanvasState::default()
        .with_resize_handle_style(ResizeHandleStyle::EightHandles)
        .with_connect_trigger_mode(ConnectTriggerMode::ClickEmitOrDrag)
        .with_layout_coordinate_policy(LayoutCoordinatePolicy::ProjectedView)
        .with_offscreen_indicator_click_policy(OffscreenIndicatorClickPolicy::EmitEvent)
        .with_frame_budget_policy(FrameBudgetPolicy::default());
    assert_eq!(
        canvas.engine.profile().scene.resize_handle_style,
        ResizeHandleStyle::EightHandles
    );
    assert_eq!(
        canvas.engine.profile().connection.node_handle_trigger,
        ConnectTriggerMode::ClickEmitOrDrag
    );
    assert_eq!(
        canvas.engine.profile().interaction.layout_coordinate_policy,
        LayoutCoordinatePolicy::ProjectedView
    );
    assert_eq!(
        canvas
            .engine
            .profile()
            .interaction
            .offscreen_indicator_click_policy,
        OffscreenIndicatorClickPolicy::EmitEvent
    );

    assert!(!canvas.is_zooming());
    step_canvas(&ctx, &mut canvas, &mut store, 0.0, vec![]);

    let override_rect =
        CanvasRect::new(CanvasPoint::new(10.0, 10.0), CanvasSize::new(300.0, 200.0));
    assert!(canvas.set_view_container_rect_overrides([(frame_node, override_rect)]));
    assert_eq!(
        canvas.view_container_rect_overrides().get(&frame_node),
        Some(&override_rect)
    );
    assert!(canvas.clear_view_container_rect_overrides());
    assert!(canvas.view_container_rect_overrides().is_empty());

    // Delegated place_popover_for_node honors folded visibility (returns None when hidden).
    assert!(
        canvas
            .place_popover_for_node(
                &store,
                child,
                ViewSize::new(120.0, 60.0),
                PopoverPlacement::Bottom,
                8.0,
                8.0,
            )
            .is_some()
    );
    assert!(canvas.set_view_collapsed(&store, root, Some(true)));
    step_canvas(&ctx, &mut canvas, &mut store, 0.05, vec![]);
    assert!(
        canvas
            .place_popover_for_node(
                &store,
                child,
                ViewSize::new(120.0, 60.0),
                PopoverPlacement::Bottom,
                8.0,
                8.0,
            )
            .is_none()
    );

    // CanvasTheme dark/light minimap & vignette presets mirror GPUI.
    assert_eq!(
        CanvasTheme::dark().minimap_style(),
        CanvasTheme::floating_minimap_dark()
    );
    assert_eq!(
        CanvasTheme::light().minimap_style(),
        CanvasTheme::floating_minimap_light()
    );
    assert_eq!(
        CanvasTheme::dark().subtle_vignette(),
        CanvasTheme::subtle_vignette_dark()
    );
    assert_eq!(
        CanvasTheme::light().subtle_vignette(),
        CanvasTheme::subtle_vignette_light()
    );
}

#[test]
fn deferred_minimap_override_flushes_immediately_on_pointer_up_and_cancel_active_gesture() {
    let mut graph: Graph = Graph::new();
    graph.add_node(
        Node::new("a", CanvasPoint::new(120.0, 120.0), ())
            .with_fixed_size(CanvasSize::new(100.0, 60.0)),
    );
    let mut store = GraphStore::new(graph);
    let ctx = egui::Context::default();
    let mut canvas = FlowCanvasState::default().with_host_reduce_motion(true);
    crate::support::configure_minimap(&mut canvas, |m| m.placement = MiniMapPlacement::BottomRight);

    step_canvas(&ctx, &mut canvas, &mut store, 0.0, vec![]);
    let initial_panel = canvas.engine.minimap_panel_rect().unwrap();
    let initial_center = canvas.minimap_screen_rect().unwrap().center();

    // Start minimap drag at BottomRight.
    step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        0.05,
        vec![
            Event::PointerMoved(initial_center),
            button(initial_center, true),
        ],
    );
    assert!(canvas.engine.is_minimap_dragging());

    // Change placement + size while dragging: override remains deferred during drag.
    crate::support::configure_minimap(&mut canvas, |m| m.placement = MiniMapPlacement::TopLeft);
    crate::support::configure_minimap(&mut canvas, |m| {
        m.size = ViewSize::new(150., 100.);
    });
    step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        0.10,
        vec![Event::PointerMoved(initial_center + vec2(4.0, 4.0))],
    );
    assert!(canvas.engine.is_minimap_dragging());
    assert_eq!(canvas.engine.minimap_panel_rect(), Some(initial_panel));

    // Releasing the pointer flushes the deferred override on that same frame.
    step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        0.15,
        vec![button(initial_center + vec2(4.0, 4.0), false)],
    );
    assert!(!canvas.engine.is_minimap_dragging());
    let after_up = canvas.engine.minimap_panel_rect().unwrap();
    assert_ne!(after_up, initial_panel);
    assert!(
        after_up.origin.x < 100.0 && after_up.origin.y < 100.0,
        "expected TopLeft flush on pointer-up, got {after_up:?}"
    );
    assert_eq!(after_up.size, ViewSize::new(150.0, 100.0));
    assert_eq!(canvas.minimap_bounds(), Some(after_up));

    // Start a second drag at TopLeft, defer a switch back to BottomRight, then call
    // cancel_active_gesture() without running another frame: override flushes immediately.
    let tl_center = canvas.minimap_screen_rect().unwrap().center();
    step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        0.20,
        vec![Event::PointerMoved(tl_center), button(tl_center, true)],
    );
    assert!(canvas.engine.is_minimap_dragging());
    crate::support::configure_minimap(&mut canvas, |m| m.placement = MiniMapPlacement::BottomRight);
    step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        0.25,
        vec![Event::PointerMoved(tl_center + vec2(3.0, 3.0))],
    );
    assert!(canvas.engine.is_minimap_dragging());
    assert_eq!(canvas.engine.minimap_panel_rect(), Some(after_up));

    canvas.cancel_active_gesture();
    assert!(!canvas.engine.is_minimap_dragging());
    let after_cancel = canvas.engine.minimap_panel_rect().unwrap();
    assert_ne!(after_cancel, after_up);
    assert!(
        after_cancel.origin.x > 400.0 && after_cancel.origin.y > 300.0,
        "expected immediate BottomRight flush on cancel_active_gesture, got {after_cancel:?}"
    );
    assert!(
        ctx.has_requested_repaint(),
        "flushing deferred minimap override on cancel_active_gesture should request repaint"
    );
}

#[test]
fn badge_slot_caption_fits_or_falls_back_to_plus_and_empty_detach_skips_text() {
    use jellyflow::{ChildDropZoneMode, DropPreviewLabels};
    use jellyflow_egui::ExternalDragPayload;

    let mut graph: Graph = Graph::new();
    let _target = graph.add_node(
        Node::new("target", CanvasPoint::new(140.0, 190.0), ())
            .with_fixed_size(CanvasSize::new(100.0, 60.0)),
    );
    let mut store = GraphStore::new(graph);

    let mut inspect_texts = |width_px: f32, height_px: f32, child: &'static str| -> Vec<String> {
        let ctx = egui::Context::default();
        let mut profile = CanvasProfile::mindmap();
        profile.drop.child_zone = ChildDropZoneMode::ExternalSideBadge {
            width_px,
            height_px,
            gap_px: 10.0,
        };
        profile.drop.external_child_zone = Some(profile.drop.child_zone);
        let mut canvas = FlowCanvasState::new(profile).with_host_reduce_motion(true);
        canvas.appearance = canvas
            .appearance
            .with_drop_preview_labels(DropPreviewLabels::new(child, ""));
        step_canvas(&ctx, &mut canvas, &mut store, 0.0, vec![]);
        canvas.begin_external_drag(ExternalDragPayload::new("topic", "Topic"));
        let hover = pos2(180.0, 210.0);
        step_canvas(
            &ctx,
            &mut canvas,
            &mut store,
            0.05,
            vec![button(pos2(10.0, 10.0), true), Event::PointerMoved(hover)],
        );
        let out = run_frame(
            &ctx,
            raw_frame(0.10, vec![Event::PointerMoved(hover)]),
            |ui| {
                canvas.show(ui, &mut store, &mut FlowCanvasCallbacks::new(&mut card));
            },
        );
        out.shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Text(t) => Some(t.galley.text().to_owned()),
                _ => None,
            })
            .collect()
    };

    // Wide & tall badge fits localized caption.
    let wide = inspect_texts(96.0, 32.0, "+ Subtopic");
    assert!(wide.iter().any(|t| t == "+ Subtopic"), "got {wide:?}");
    assert!(!wide.iter().any(|t| t == "+"), "got {wide:?}");

    // Narrow badge falls back to "+".
    let narrow = inspect_texts(22.0, 22.0, "+ Subtopic");
    assert!(narrow.iter().any(|t| t == "+"), "got {narrow:?}");
    assert!(!narrow.iter().any(|t| t == "+ Subtopic"), "got {narrow:?}");

    // Wide but vertically cramped badge falls back to "+".
    let short = inspect_texts(96.0, 10.0, "+ Subtopic");
    assert!(short.iter().any(|t| t == "+"), "got {short:?}");
    assert!(!short.iter().any(|t| t == "+ Subtopic"), "got {short:?}");

    // Empty child caption falls back to "+".
    let empty = inspect_texts(96.0, 32.0, "");
    assert!(empty.iter().any(|t| t == "+"), "got {empty:?}");

    // Empty detach label paints no text shape in PillAnchor when detaching a branch.
    let ctx = egui::Context::default();
    let mut detach_graph: Graph = Graph::new();
    let root = detach_graph.add_node(
        Node::new("root", CanvasPoint::new(80.0, 180.0), ())
            .with_fixed_size(CanvasSize::new(100.0, 60.0)),
    );
    let _child = detach_graph.add_node(
        Node::new("child", CanvasPoint::new(260.0, 180.0), ())
            .with_fixed_size(CanvasSize::new(100.0, 60.0))
            .with_branch_parent(root, 0),
    );
    let mut detach_store = GraphStore::new(detach_graph);
    let mut detach_profile = CanvasProfile::mindmap();
    detach_profile.scene.minimap.placement = MiniMapPlacement::Hidden;
    detach_profile.drop.enable_detach_zone = true;
    let mut detach_canvas = FlowCanvasState::new(detach_profile).with_host_reduce_motion(true);
    detach_canvas.appearance = detach_canvas
        .appearance
        .with_drop_preview_labels(DropPreviewLabels::new("+", ""));
    step_canvas(&ctx, &mut detach_canvas, &mut detach_store, 0.0, vec![]);
    let start = pos2(310.0, 210.0);
    let far = pos2(580.0, 420.0);
    step_canvas(
        &ctx,
        &mut detach_canvas,
        &mut detach_store,
        0.05,
        vec![Event::PointerMoved(start), button(start, true)],
    );
    let out = run_frame(
        &ctx,
        raw_frame(0.10, vec![Event::PointerMoved(far)]),
        |ui| {
            detach_canvas.show(
                ui,
                &mut detach_store,
                &mut FlowCanvasCallbacks::new(&mut card),
            );
        },
    );
    assert!(matches!(
        detach_canvas
            .engine
            .presentation(&detach_store)
            .drop_preview
            .map(|p| p.intent),
        Some(jellyflow::DropIntent::DetachBranch { .. })
    ));
    let empty_text = out
        .shapes
        .iter()
        .any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text().is_empty()));
    assert!(
        !empty_text,
        "empty detach label must not emit empty text shape"
    );
    let surface = detach_canvas.appearance.theme.surface.card;
    let accent = detach_canvas.appearance.theme.interaction.accent;
    let blank_pill = out.shapes.iter().any(|s| match &s.shape {
        egui::Shape::Rect(rect) => {
            rect.fill == surface
                && rect.stroke.color == accent
                && rect.rect.width() >= 65.0
                && (rect.rect.height() - 22.0).abs() < 1.5
        }
        _ => false,
    });
    assert!(
        !blank_pill,
        "empty detach label must omit blank 66x22 PillAnchor"
    );
    let has_solid_icon = out.shapes.iter().any(|s| match &s.shape {
        egui::Shape::Rect(rect) => {
            rect.fill == accent
                && (rect.rect.width() - 10.0).abs() < 0.5
                && (rect.rect.height() - 8.0).abs() < 0.5
        }
        _ => false,
    });
    let has_dashed_ring_fill = out.shapes.iter().any(|s| match &s.shape {
        egui::Shape::Rect(rect) => {
            rect.fill.a() > 0
                && (rect.rect.width() - 28.0).abs() < 0.5
                && (rect.rect.height() - 28.0).abs() < 0.5
        }
        _ => false,
    });
    let dashed_ring_strokes = out
        .shapes
        .iter()
        .filter(|s| {
            matches!(
                &s.shape,
                egui::Shape::Path(p) if p.stroke.color == egui::epaint::ColorMode::Solid(accent)
            )
        })
        .count();
    assert!(
        has_solid_icon && has_dashed_ring_fill && dashed_ring_strokes >= 2,
        "empty detach label should paint icon-only DashedRect + SolidRect detach ring"
    );

    // Non-empty detach label still paints the localized PillAnchor cleanly.
    detach_canvas.appearance = detach_canvas
        .appearance
        .with_drop_preview_labels(DropPreviewLabels::new("+", "Detach Branch"));
    let labeled_out = run_frame(
        &ctx,
        raw_frame(0.15, vec![Event::PointerMoved(far)]),
        |ui| {
            detach_canvas.show(
                ui,
                &mut detach_store,
                &mut FlowCanvasCallbacks::new(&mut card),
            );
        },
    );
    assert!(
        labeled_out.shapes.iter().any(
            |s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == "Detach Branch")
        )
    );
}

#[test]
fn immediate_sync_scene_settings_applies_on_settings_profile_reset_and_remote_sync() {
    use jellyflow::{ApplyOutcome, GraphChange};

    let mut graph: Graph = Graph::new();
    let a = graph.add_node(
        Node::new("a", CanvasPoint::new(120.0, 120.0), ())
            .with_fixed_size(CanvasSize::new(100.0, 60.0)),
    );
    let mut store = GraphStore::new(graph);
    let ctx = egui::Context::default();
    let mut canvas = FlowCanvasState::default().with_host_reduce_motion(true);
    crate::support::configure_minimap(&mut canvas, |m| m.placement = MiniMapPlacement::BottomRight);

    // Prime viewport geometry via one frame.
    step_canvas(&ctx, &mut canvas, &mut store, 0.0, vec![]);
    let initial_rect = canvas.engine.minimap_panel_rect().unwrap();
    assert_eq!(
        initial_rect.size,
        canvas.engine.profile().scene.minimap.size
    );

    // 1. set_scene_settings updates minimap_panel_rect immediately without waiting for show().
    let mut scene = canvas.engine.profile().scene;
    scene.minimap.size = ViewSize::new(240.0, 150.0);
    canvas.set_scene_settings(scene);
    assert_eq!(
        canvas.engine.minimap_panel_rect().unwrap().size,
        ViewSize::new(240.0, 150.0)
    );

    // 2. set_profile updates minimap_panel_rect immediately without waiting for show().
    let mut profile = *canvas.engine.profile();
    profile.scene.minimap.size = ViewSize::new(180.0, 110.0);
    canvas.set_profile(profile);
    assert_eq!(
        canvas.engine.minimap_panel_rect().unwrap().size,
        ViewSize::new(180.0, 110.0)
    );

    // 3. reset_profile_preserving_view updates minimap_panel_rect immediately.
    let mut reset_profile = *canvas.engine.profile();
    reset_profile.scene.minimap.size = ViewSize::new(210.0, 130.0);
    canvas.reset_profile_preserving_view(reset_profile);
    assert_eq!(
        canvas.engine.minimap_panel_rect().unwrap().size,
        ViewSize::new(210.0, 130.0)
    );

    // 4. Both sync_remote_receipt and sync_remote_receipt_animated flush deferred minimap
    //    overrides immediately when remote sync cancels an active minimap drag (e.g. doc reload).
    for (idx, animated) in [(0usize, false), (1usize, true)] {
        let t = 0.1 + idx as f64 * 0.2;
        crate::support::configure_minimap(&mut canvas, |m| {
            m.placement = MiniMapPlacement::BottomRight
        });
        step_canvas(&ctx, &mut canvas, &mut store, t, vec![]);
        let drag_start = canvas.minimap_screen_rect().unwrap().center();
        let before_drag = canvas.engine.minimap_panel_rect().unwrap();
        step_canvas(
            &ctx,
            &mut canvas,
            &mut store,
            t + 0.05,
            vec![Event::PointerMoved(drag_start), button(drag_start, true)],
        );
        assert!(canvas.engine.is_minimap_dragging());

        // Defer placement move to TopLeft while minimap drag is active.
        crate::support::configure_minimap(&mut canvas, |m| m.placement = MiniMapPlacement::TopLeft);
        step_canvas(
            &ctx,
            &mut canvas,
            &mut store,
            t + 0.08,
            vec![Event::PointerMoved(drag_start + vec2(3.0, 3.0))],
        );
        assert!(canvas.engine.is_minimap_dragging());
        assert_eq!(canvas.engine.minimap_panel_rect(), Some(before_drag));

        // Deliver a remote receipt for a fresh document instance (cancels drag immediately).
        let mut next_graph: Graph = Graph::new();
        let next_a = next_graph.add_node(
            Node::new("a", CanvasPoint::new(120.0, 120.0), ())
                .with_fixed_size(CanvasSize::new(100.0, 60.0))
                .with_id(a),
        );
        let mut next_store = GraphStore::new(next_graph);
        let ApplyOutcome::Applied(receipt) =
            next_store.apply_remote_batch(&jellyflow::ChangeBatch::new(vec![
                GraphChange::MoveNodes(vec![(next_a, CanvasPoint::new(140.0, 130.0))]),
            ]))
        else {
            panic!("expected remote receipt");
        };
        let effects = if animated {
            canvas.sync_remote_receipt_animated(&next_store, &receipt)
        } else {
            canvas.sync_remote_receipt(&next_store, &receipt)
        };
        assert!(!canvas.engine.is_minimap_dragging());
        assert!(effects.redraw);
        let flushed = canvas.engine.minimap_panel_rect().unwrap();
        assert_ne!(flushed, before_drag);
        assert!(
            flushed.origin.x < 100.0 && flushed.origin.y < 100.0,
            "expected immediate TopLeft flush on remote sync (animated={animated}), got {flushed:?}"
        );
        store = next_store;
    }
}

#[test]
fn r5_minimap_collapse_via_scene_settings_during_active_drag_cancels_immediately() {
    let mut graph: Graph = Graph::new();
    graph.add_node(
        Node::new("a", CanvasPoint::new(120.0, 120.0), ())
            .with_fixed_size(CanvasSize::new(100.0, 60.0)),
    );
    let mut store = GraphStore::new(graph);
    let ctx = egui::Context::default();
    let mut canvas = FlowCanvasState::default().with_host_reduce_motion(true);
    crate::support::configure_minimap(&mut canvas, |m| m.placement = MiniMapPlacement::BottomRight);

    // Prime viewport and start an active minimap drag.
    step_canvas(&ctx, &mut canvas, &mut store, 0.0, vec![]);
    let start_rect = canvas.engine.minimap_panel_rect().unwrap();
    let drag_start = canvas.minimap_screen_rect().unwrap().center();
    step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        0.05,
        vec![Event::PointerMoved(drag_start), button(drag_start, true)],
    );
    assert!(canvas.engine.is_minimap_dragging());

    // 1. Visible-to-visible minimap resize during drag remains deferred by core.
    let mut resized_scene = canvas.engine.profile().scene;
    resized_scene.minimap.size = ViewSize::new(240.0, 150.0);
    canvas.set_scene_settings(resized_scene);
    assert!(canvas.engine.is_minimap_dragging());
    assert_eq!(canvas.engine.minimap_panel_rect(), Some(start_rect));

    // 2. Collapsing minimap_size to ZERO during drag cancels drag and collapses immediately.
    let mut zero_scene = canvas.engine.profile().scene;
    zero_scene.minimap.size = ViewSize::default();
    canvas.set_scene_settings(zero_scene);
    assert!(!canvas.engine.is_minimap_dragging());
    assert_eq!(canvas.engine.minimap_panel_rect(), None);

    // Release pointer, restore minimap size, and start a second minimap drag.
    step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        0.10,
        vec![button(drag_start, false)],
    );
    let mut restored_scene = canvas.engine.profile().scene;
    restored_scene.minimap.size = ViewSize::new(200.0, 120.0);
    canvas.set_scene_settings(restored_scene);
    step_canvas(&ctx, &mut canvas, &mut store, 0.15, vec![]);
    let drag_start2 = canvas.minimap_screen_rect().unwrap().center();
    step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        0.20,
        vec![Event::PointerMoved(drag_start2), button(drag_start2, true)],
    );
    assert!(canvas.engine.is_minimap_dragging());

    // 3. Raising minimap_min_viewport above current viewport collapses and cancels immediately.
    let mut threshold_scene = canvas.engine.profile().scene;
    threshold_scene.minimap.min_viewport = ViewSize::new(5000.0, 5000.0);
    canvas.set_scene_settings(threshold_scene);
    assert!(!canvas.engine.is_minimap_dragging());
    assert_eq!(canvas.engine.minimap_panel_rect(), None);
}

#[test]
fn secondary_key_chord_triggers_on_real_egui_command_events() {
    use jellyflow::CanvasKeyAction;
    use jellyflow_egui::{KeyBinding, KeyChord, KeymapOverrides, LogicalKey};

    let mut graph: Graph = Graph::new();
    let a = graph.add_node(
        Node::new("a", CanvasPoint::new(80.0, 80.0), ())
            .with_fixed_size(CanvasSize::new(100.0, 60.0)),
    );
    let b = graph.add_node(
        Node::new("b", CanvasPoint::new(260.0, 80.0), ())
            .with_fixed_size(CanvasSize::new(100.0, 60.0)),
    );
    let mut store = GraphStore::new(graph);
    let ctx = egui::Context::default();

    let overrides = KeymapOverrides::new().with_bind(
        KeyChord::secondary(LogicalKey::Char('k')),
        KeyBinding::Action(CanvasKeyAction::SelectAll),
    );
    let mut canvas = FlowCanvasState::default()
        .with_keymap_overrides(overrides)
        .with_host_reduce_motion(true);
    step_canvas(&ctx, &mut canvas, &mut store, 0.0, vec![]);
    canvas.request_focus(&ctx);

    let ctrl_cmd = Modifiers {
        ctrl: true,
        command: true,
        ..Modifiers::NONE
    };
    let mac_cmd = Modifiers {
        mac_cmd: true,
        command: true,
        ..Modifiers::NONE
    };

    for (idx, mods) in [ctrl_cmd, mac_cmd].into_iter().enumerate() {
        canvas.clear_selection(&store);
        let t = 0.1 + idx as f64 * 0.1;
        step_canvas(
            &ctx,
            &mut canvas,
            &mut store,
            t,
            vec![key(Key::K, mods, true), key(Key::K, mods, false)],
        );
        assert!(canvas.engine.view().selection().nodes.contains(&a));
        assert!(canvas.engine.view().selection().nodes.contains(&b));
    }

    // Bare K without command modifier must not match KeyChord::secondary.
    canvas.clear_selection(&store);
    step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        0.3,
        vec![
            key(Key::K, Modifiers::NONE, true),
            key(Key::K, Modifiers::NONE, false),
        ],
    );
    assert!(canvas.engine.view().selection().nodes.is_empty());
}

#[test]
fn stored_key_resolver_works_end_to_end_in_show_and_clears() {
    use jellyflow::CanvasKeyAction;
    use jellyflow_egui::{
        KeyBinding, KeyBindingOverride, KeyResolver, KeySample, LogicalKey, ModifiersState,
    };
    use std::rc::Rc;

    let mut graph: Graph = Graph::new();
    let a = graph.add_node(
        Node::new("a", CanvasPoint::new(80.0, 80.0), ())
            .with_fixed_size(CanvasSize::new(100.0, 60.0)),
    );
    let b = graph.add_node(
        Node::new("b", CanvasPoint::new(260.0, 80.0), ())
            .with_fixed_size(CanvasSize::new(100.0, 60.0)),
    );
    let mut store = GraphStore::new(graph);
    let ctx = egui::Context::default();

    let mut canvas = FlowCanvasState::default()
        .with_host_reduce_motion(true)
        .with_key_resolver(|sample: KeySample| match sample.key {
            LogicalKey::Char('q') => {
                KeyBindingOverride::Bind(KeyBinding::Shortcut(HostShortcut::ZoomIn))
            }
            LogicalKey::Char('v') if sample.modifiers.secondary => {
                KeyBindingOverride::Bind(KeyBinding::Shortcut(HostShortcut::ZoomOut))
            }
            LogicalKey::Char('a') if sample.modifiers.secondary => KeyBindingOverride::Unbound,
            _ => KeyBindingOverride::Inherit,
        });
    step_canvas(&ctx, &mut canvas, &mut store, 0.0, vec![]);
    canvas.request_focus(&ctx);

    let q_sample = KeySample::new(LogicalKey::Char('q'), ModifiersState::NONE);
    assert_eq!(
        canvas.resolve_key_binding(q_sample),
        Some(KeyBinding::Shortcut(HostShortcut::ZoomIn))
    );
    assert_eq!(
        canvas.resolve_key_binding(q_sample.with_composing(true)),
        None
    );
    assert_eq!(
        canvas.resolve_key_binding(KeySample::new(
            LogicalKey::Char('a'),
            ModifiersState::SECONDARY,
        )),
        None
    );

    // 1. Q zooms in, Cmd+V zooms out (not swallowed as paste), Cmd+A is unbound.
    let zoom0 = canvas.engine.viewport().zoom;
    step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        0.1,
        vec![
            key(Key::Q, Modifiers::NONE, true),
            key(Key::Q, Modifiers::NONE, false),
        ],
    );
    let zoom1 = canvas.engine.viewport().zoom;
    assert!(zoom1 > zoom0, "resolver-bound Q must zoom in");

    step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        0.2,
        vec![
            key(Key::V, Modifiers::COMMAND, true),
            key(Key::V, Modifiers::COMMAND, false),
        ],
    );
    let zoom2 = canvas.engine.viewport().zoom;
    assert!(
        zoom2 < zoom1,
        "resolver-rebound Cmd+V must zoom out rather than being swallowed by paste"
    );

    step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        0.3,
        vec![
            key(Key::A, Modifiers::COMMAND, true),
            key(Key::A, Modifiers::COMMAND, false),
        ],
    );
    assert!(
        canvas.engine.view().selection().nodes.is_empty(),
        "resolver-unbound Cmd+A must not select all"
    );

    // 2. set_key_resolver replaces the stored resolver dynamically.
    let select_resolver: Rc<KeyResolver> = Rc::new(|sample: KeySample| {
        if sample.key == LogicalKey::Char('q') {
            KeyBindingOverride::Bind(KeyBinding::Action(CanvasKeyAction::SelectAll))
        } else {
            KeyBindingOverride::Inherit
        }
    });
    canvas.set_key_resolver(Some(select_resolver));
    step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        0.4,
        vec![
            key(Key::Q, Modifiers::NONE, true),
            key(Key::Q, Modifiers::NONE, false),
        ],
    );
    assert!(canvas.engine.view().selection().nodes.contains(&a));
    assert!(canvas.engine.view().selection().nodes.contains(&b));

    // 3. clear_key_resolver restores default profile bindings.
    canvas.clear_key_resolver();
    canvas.clear_selection(&store);
    assert_eq!(canvas.resolve_key_binding(q_sample), None);
    step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        0.5,
        vec![
            key(Key::Q, Modifiers::NONE, true),
            key(Key::Q, Modifiers::NONE, false),
        ],
    );
    assert!(canvas.engine.view().selection().nodes.is_empty());

    step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        0.6,
        vec![
            key(Key::A, Modifiers::COMMAND, true),
            key(Key::A, Modifiers::COMMAND, false),
        ],
    );
    assert!(canvas.engine.view().selection().nodes.contains(&a));
    assert!(canvas.engine.view().selection().nodes.contains(&b));
}

#[test]
fn parity_hit_targets_raster_frozen_fluent_builders_and_minimap_callback_chaining() {
    use jellyflow::{
        ArrowKeyMode, Edge, EdgeCrossingPolicy, EdgeLodPolicy, OffscreenIndicatorPolicy,
        SceneSettings, SideAnchorFanOutPolicy, TabNavigationPolicy, ViewportConstraints,
        ViewportTransition, ZoomRange,
    };
    use jellyflow_egui::{
        EdgeStyle, EdgeVisualRole, LogicalKey, ModifiersState, RasterRequest, RasterSlot,
    };

    // Smoke-check newly added re-exports from jellyflow_egui root.
    let _k = LogicalKey::Char('k');
    let _m = ModifiersState::SECONDARY;
    let _slot: RasterSlot<u8, u8> = RasterSlot::new(2, 16);
    let _req_check: Option<fn(RasterRequest<u8>)> = None;

    assert_eq!(
        CanvasAppearance::default().min_hit_sizes,
        jellyflow::MinHitSizes::ZERO
    );
    // with_min_hit_size and with_comfortable_hit_targets update all three hit-size fields.
    let custom = CanvasAppearance::default().with_min_hit_size(vec2(24.0, 20.0));
    assert_eq!(custom.min_hit_sizes.adornment, ViewSize::new(24.0, 20.0));
    assert_eq!(custom.min_hit_sizes.edge_label, ViewSize::new(24.0, 20.0));
    assert_eq!(custom.min_hit_sizes.host_part, ViewSize::new(24.0, 20.0));
    let comfortable = CanvasAppearance::default().with_comfortable_hit_targets();
    assert_eq!(
        comfortable.min_hit_sizes.adornment,
        ViewSize::new(28.0, 28.0)
    );
    assert_eq!(
        comfortable.min_hit_sizes.edge_label,
        ViewSize::new(28.0, 28.0)
    );
    assert_eq!(
        comfortable.min_hit_sizes.host_part,
        ViewSize::new(28.0, 28.0)
    );

    // All 9 fluent with_* builders match GPUI FlowCanvas.
    let mut scene = SceneSettings::default();
    scene.minimap.size = ViewSize::new(220.0, 140.0);
    let zoom_range = ZoomRange::new(0.25, 3.5);
    let constraints = ViewportConstraints::default();
    let crossing = EdgeCrossingPolicy::Gap {
        width_px: 10.0,
        max_crossings: 16,
    };
    let fan_out = SideAnchorFanOutPolicy::balanced();
    let indicators = OffscreenIndicatorPolicy::default();
    let edge_lod = EdgeLodPolicy::default();

    let mut canvas = FlowCanvasState::default()
        .with_scene_settings(scene)
        .with_zoom_range(zoom_range)
        .with_camera_constraints(constraints)
        .with_arrow_key_mode(ArrowKeyMode::NudgeSelection)
        .with_tab_navigation_policy(TabNavigationPolicy::ExitAtBoundary)
        .with_edge_crossing_policy(crossing)
        .with_side_anchor_fan_out(fan_out)
        .with_offscreen_indicator_policy(indicators)
        .with_edge_lod_policy(edge_lod)
        .with_appearance(CanvasAppearance::default().with_min_hit_size(vec2(28.0, 28.0)));

    assert_eq!(
        canvas.engine.profile().scene.minimap.size,
        scene.minimap.size
    );
    assert_eq!(canvas.engine.profile().camera.zoom_range, zoom_range);
    assert_eq!(canvas.engine.profile().camera.constraints, constraints);
    assert_eq!(
        canvas.engine.profile().bindings.arrow_key_mode,
        ArrowKeyMode::NudgeSelection
    );
    assert_eq!(
        canvas.engine.profile().bindings.tab_navigation,
        TabNavigationPolicy::ExitAtBoundary
    );
    assert_eq!(canvas.engine.profile().scene.edge_crossings, crossing);
    assert_eq!(canvas.engine.profile().scene.side_anchor_fan_out, fan_out);
    assert_eq!(
        canvas.engine.profile().scene.offscreen_indicators,
        indicators
    );
    assert_eq!(canvas.engine.profile().scene.edge_lod_policy, edge_lod);

    // Build a graph with an edge so both minimap overlay and edge visual style resolver fire.
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(
        Node::new("a", CanvasPoint::new(80.0, 80.0), ())
            .with_fixed_size(CanvasSize::new(100.0, 60.0)),
    );
    let b = graph.add_node(
        Node::new("b", CanvasPoint::new(300.0, 80.0), ())
            .with_fixed_size(CanvasSize::new(100.0, 60.0)),
    );
    graph.add_edge(Edge::between_nodes(a, b));
    let mut store = GraphStore::new(graph);
    let ctx = egui::Context::default();

    // Order A: with_minimap_overlay_painter().with_edge_style_resolver().
    let mut minimap_a = 0usize;
    let mut edge_a = 0usize;
    run_frame(&ctx, raw_frame(0.0, vec![]), |ui| {
        let mut render = card;
        let mut resolve_edge = |_: &GraphStore, target: jellyflow::EdgeStyleTarget| {
            let _: EdgeVisualRole = target.role();
            edge_a += 1;
            EdgeStyle::default()
        };
        let mut callbacks = FlowCanvasCallbacks::new(&mut render)
            .with_minimap_overlay_painter(|_, _, _| minimap_a += 1)
            .with_edge_style_resolver(&mut resolve_edge);
        canvas.show(ui, &mut store, &mut callbacks);
    });
    assert!(minimap_a > 0 && edge_a > 0);

    // Order B: with_edge_style_resolver().with_minimap_overlay_painter().
    let mut minimap_b = 0usize;
    let mut edge_b = 0usize;
    run_frame(&ctx, raw_frame(0.05, vec![]), |ui| {
        let mut render = card;
        let mut resolve_edge = |_: &GraphStore, target: jellyflow::EdgeStyleTarget| {
            let _: EdgeVisualRole = target.role();
            edge_b += 1;
            EdgeStyle::default()
        };
        let mut callbacks = FlowCanvasCallbacks::new(&mut render)
            .with_edge_style_resolver(&mut resolve_edge)
            .with_minimap_overlay_painter(|_, _, _| minimap_b += 1);
        canvas.show(ui, &mut store, &mut callbacks);
    });
    assert!(minimap_b > 0 && edge_b > 0);

    // is_raster_frozen() reflects animated zoom motion and clears on settle.
    assert!(!canvas.is_raster_frozen());
    canvas.set_zoom(1.6, Some(ViewportTransition::SPRING));
    step_canvas(&ctx, &mut canvas, &mut store, 0.10, vec![]);
    assert!(canvas.is_raster_frozen());
    for step in 1..=120 {
        step_canvas(
            &ctx,
            &mut canvas,
            &mut store,
            0.10 + step as f64 * 0.05,
            vec![],
        );
        if !canvas.is_raster_frozen() {
            break;
        }
    }
    assert!(!canvas.is_raster_frozen());
}

#[test]
fn with_engine_mut_and_with_engine_effects_reconcile_state_and_publish_receipts() {
    use jellyflow::{
        ApplyOutcome, CanvasEffects, ChangeBatch, ChangeOrigin, FrameBudgetPolicy, GraphChange,
    };

    let mut graph: Graph = Graph::new();
    let a = graph.add_node(
        Node::new("a", CanvasPoint::new(100.0, 100.0), ())
            .with_fixed_size(CanvasSize::new(120.0, 64.0)),
    );
    let b = graph.add_node(
        Node::new("b", CanvasPoint::new(320.0, 100.0), ())
            .with_fixed_size(CanvasSize::new(120.0, 64.0)),
    );
    let mut store = GraphStore::new(graph);
    let ctx = egui::Context::default();
    let mut canvas = FlowCanvasState::default();
    step_canvas(&ctx, &mut canvas, &mut store, 0.0, vec![]);

    // `with_engine_mut` applies direct engine mutations and returns the closure value.
    let changed = canvas.with_engine_mut(&store, |engine, _| {
        engine.set_frame_budget_policy(FrameBudgetPolicy::strict())
    });
    assert!(changed);
    assert_eq!(
        canvas.engine.profile().frame_budget,
        FrameBudgetPolicy::strict()
    );

    // `with_engine_effects` queues returned CanvasEffects (receipts, selection, redraw, animation).
    let outcome = canvas.with_engine_effects(|engine| {
        let before = engine.capture_layout_rect_snapshot(&store);
        let batch = ChangeBatch::new(vec![GraphChange::MoveNodes(vec![(
            a,
            CanvasPoint::new(240.0, 190.0),
        )])]);
        let outcome = store.apply_change_batch(&batch);
        let mut effects = match &outcome {
            ApplyOutcome::Applied(receipt) => {
                let mut effects = engine.sync_local_receipt_selecting(
                    &store,
                    receipt,
                    ChangeOrigin::Programmatic,
                    Some(&[b]),
                );
                engine.animate_layout_from_rect_snapshot(&before, &store);
                effects.redraw = true;
                effects
            }
            _ => CanvasEffects::default(),
        };
        effects.apply_outcomes.push(outcome.clone());
        (outcome, effects)
    });
    assert!(matches!(outcome, ApplyOutcome::Applied(_)));
    assert!(canvas.is_layout_animating());
    assert!(canvas.wake_demand().needs_visual_frame());

    let response = step_canvas(&ctx, &mut canvas, &mut store, 0.016, vec![]);
    assert_eq!(response.committed_receipts.len(), 1);
    assert!(response.events.iter().any(|event| matches!(
        event,
        CanvasEvent::SelectionChanged { selection, .. } if selection.nodes.contains(&b)
    )));
    assert_eq!(store.graph().nodes[&a].pos, CanvasPoint::new(240.0, 190.0));
}

#[test]
fn zero_handle_programmatic_connect_and_body_modifier_work_in_egui() {
    use jellyflow_egui::{NodeBodyConnectModifier, NodeConnectHandleVisibility};

    let mut graph: Graph = Graph::new();
    let a = graph.add_node(
        Node::new("a", CanvasPoint::new(100.0, 140.0), ())
            .with_fixed_size(CanvasSize::new(140.0, 80.0)),
    );
    let b = graph.add_node(
        Node::new("b", CanvasPoint::new(380.0, 140.0), ())
            .with_fixed_size(CanvasSize::new(140.0, 80.0)),
    );
    let mut store = GraphStore::new(graph);
    let ctx = egui::Context::default();
    let mut canvas = FlowCanvasState::default()
        .with_spatial_preset()
        .with_show_node_connect_handles(false)
        .with_node_body_connect_modifier(NodeBodyConnectModifier::AltShift);
    assert_eq!(
        canvas
            .engine
            .profile()
            .connection
            .node_connect_handle_visibility,
        NodeConnectHandleVisibility::NearestSideOnHover
    );
    step_canvas(&ctx, &mut canvas, &mut store, 0.0, vec![]);

    // 1. Programmatic connect arms wire without handles and Escape cancels cleanly.
    assert!(canvas.begin_connect_from_node(&store, a, None));
    assert!(canvas.is_connecting());
    step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        0.05,
        vec![
            key(Key::Escape, Modifiers::NONE, true),
            key(Key::Escape, Modifiers::NONE, false),
        ],
    );
    assert!(!canvas.is_connecting());

    // 2. Programmatic connect -> hover target -> click target commits edge.
    assert!(canvas.begin_connect_from_node(&store, a, None));
    let target = pos2(450.0, 180.0);
    step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        0.10,
        vec![Event::PointerMoved(target)],
    );
    step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        0.15,
        vec![button(target, true), button(target, false)],
    );
    assert!(!canvas.is_connecting());
    assert_eq!(store.graph().edges.len(), 1);
    let edge = store.graph().edges.values().next().unwrap();
    assert_eq!((edge.source, edge.target), (a, b));

    // 3. Alt+Shift drag from card b body back to a works even with SelectWhenSelected over
    //    selectable card text (P1-1 + P2-1 regression).
    let mut profile = *canvas.engine.profile();
    profile.text = jellyflow::TextDragPolicy::SelectWhenSelected;
    canvas.set_profile(profile);
    canvas.select_node(&store, Some(b));
    let step_text =
        |canvas: &mut FlowCanvasState, store: &mut GraphStore, time: f64, events: Vec<Event>| {
            let mut render_text =
                |ui: &mut egui::Ui, _: &GraphStore, ctx: &mut NodeRenderContext<'_>| {
                    ui.allocate_ui(ctx.rect.size(), |ui| {
                        ui.add(egui::Label::new("Selectable text").selectable(true));
                    });
                };
            run_frame(&ctx, raw_frame(time, events), |ui| {
                canvas.show(ui, store, &mut FlowCanvasCallbacks::new(&mut render_text));
            })
        };
    step_text(&mut canvas, &mut store, 0.20, vec![]);
    let start_b = pos2(420.0, 165.0);
    let end_a = pos2(170.0, 180.0);
    let alt_shift = Modifiers {
        alt: true,
        shift: true,
        ..Modifiers::NONE
    };
    step_text(
        &mut canvas,
        &mut store,
        0.25,
        vec![
            Event::PointerMoved(start_b),
            Event::PointerButton {
                pos: start_b,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: alt_shift,
            },
        ],
    );
    assert!(canvas.is_connecting());
    step_text(
        &mut canvas,
        &mut store,
        0.30,
        vec![Event::PointerMoved(end_a)],
    );
    step_text(
        &mut canvas,
        &mut store,
        0.35,
        vec![Event::PointerButton {
            pos: end_a,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: alt_shift,
        }],
    );
    assert!(!canvas.is_connecting());
    assert_eq!(store.graph().edges.len(), 2);

    // 4. Interrupting an active inline edit with begin_connect_from_node clears edit state
    //    cleanly so Escape immediately cancels the armed wire (P1-2 regression).
    canvas.begin_edit(a);
    assert_eq!(canvas.editing_node(), Some(a));
    assert!(canvas.begin_connect_from_node(&store, a, None));
    assert_eq!(canvas.editing_node(), None);
    assert!(canvas.is_connecting());
    step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        0.40,
        vec![
            key(Key::Escape, Modifiers::NONE, true),
            key(Key::Escape, Modifiers::NONE, false),
        ],
    );
    assert!(!canvas.is_connecting());
}

#[test]
fn hiding_drop_badges_also_removes_their_live_hit_region() {
    let ctx = egui::Context::default();
    let mut graph: Graph = Graph::new();
    graph.add_node(
        Node::new("target", CanvasPoint::new(140., 190.), ())
            .with_fixed_size(CanvasSize::new(100., 60.)),
    );
    let mut store = GraphStore::new(graph);
    let mut profile = CanvasProfile::mindmap();
    profile.drop.external_child_zone = Some(jellyflow::ChildDropZoneMode::ExternalSideBadge {
        width_px: 96.,
        height_px: 32.,
        gap_px: 10.,
    });
    let mut canvas = FlowCanvasState::new(profile).with_host_reduce_motion(true);
    step_canvas(&ctx, &mut canvas, &mut store, 0., vec![]);
    canvas.begin_external_drag(jellyflow_egui::ExternalDragPayload::new("topic", "Topic"));
    step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        0.05,
        vec![
            button(pos2(10., 10.), true),
            Event::PointerMoved(pos2(180., 210.)),
        ],
    );
    let preview = canvas.engine.presentation(&store).drop_preview.unwrap();
    let slot = preview.side_badges_iter().next().unwrap();
    let pos = canvas.canvas_rect_to_screen(slot.rect).unwrap().center();
    for (i, show) in [true, false, true].into_iter().enumerate() {
        canvas.appearance.drop_preview.show_badges = show;
        step_canvas(
            &ctx,
            &mut canvas,
            &mut store,
            0.1 + i as f64 * 0.05,
            vec![Event::PointerMoved(pos)],
        );
        assert!(
            canvas
                .engine
                .presentation(&store)
                .drop_preview
                .unwrap()
                .badge_rect
                .is_some()
        );
        assert_eq!(
            matches!(
                canvas.pick_detail(&store, pos).unwrap().part,
                jellyflow::CanvasPart::DropBadge { .. }
            ),
            show
        );
    }
}
