use super::*;
use crate::CachedRasterSlot;
use crate::backend::CursorStyle;
use jellyflow::{
    CanvasEvent, CanvasKeyAction, CanvasRect, CrossingBudgetPolicy, CustomDropRegion, DropIntent,
    DropRegionId, Edge, EdgeRoute, FrameBudgetPolicy, HostShortcut, KeyBinding, KeyChord,
    KeymapOverrides, LayoutCoordinatePolicy, LogicalKey, ModifiersState,
    OffscreenIndicatorClickPolicy, ResizeHandleStyle,
};
use std::sync::Arc;

#[test]
fn bend_and_label_hover_show_open_hand_not_closed_hand_and_drag_shows_closed_hand() {
    let mut graph = Graph::new();
    let a = graph.add_node(card(80., 180.));
    let b = graph.add_node(card(480., 180.));
    let edge = graph.add_edge(
        Edge::between_nodes(a, b)
            .with_route(EdgeRoute::workflow_bezier())
            .with_label("step"),
    );
    let (_, mut ui, canvas) = mount(graph);
    ui.update(|_, cx| {
        canvas.update(cx, |canvas, cx| {
            canvas.select_edge(Some(edge), cx);
        });
    });
    ui.refresh().unwrap();

    let bend_pos = ui.read(|cx| {
        let canvas = canvas.read(cx);
        let bend = canvas.buffers.borrow().frame.bend_handles()[0].screen_pos;
        canvas.view_to_window(bend)
    });
    let mods = Modifiers::default();

    // Hovering bend handle -> OpenHand (never ClosedHand); dragging -> ClosedHand.
    ui.simulate_mouse_move(bend_pos, None, mods);
    assert_eq!(
        ui.read(|cx| canvas.read(cx).cursor_style()),
        CursorStyle::OpenHand
    );
    ui.simulate_mouse_down(bend_pos, MouseButton::Left, mods);
    let bend_drag = bend_pos + point(px(0.), px(28.));
    ui.simulate_mouse_move(bend_drag, Some(MouseButton::Left), mods);
    assert_eq!(
        ui.read(|cx| canvas.read(cx).cursor_style()),
        CursorStyle::ClosedHand
    );
    ui.simulate_mouse_up(bend_drag, MouseButton::Left, mods);
    ui.refresh().unwrap();

    // Hovering edge label -> OpenHand (never ClosedHand); dragging -> ClosedHand.
    let label_pos = ui.read(|cx| {
        let canvas = canvas.read(cx);
        let center = canvas
            .engine()
            .hit_plan()
            .unwrap()
            .edge_label_bounds(edge)
            .unwrap()
            .center()
            .unwrap();
        canvas.view_to_window(center)
    });
    ui.simulate_mouse_move(label_pos, None, mods);
    assert_eq!(
        ui.read(|cx| canvas.read(cx).cursor_style()),
        CursorStyle::OpenHand
    );
    ui.simulate_mouse_down(label_pos, MouseButton::Left, mods);
    let label_drag = label_pos + point(px(36.), px(20.));
    ui.simulate_mouse_move(label_drag, Some(MouseButton::Left), mods);
    assert_eq!(
        ui.read(|cx| canvas.read(cx).cursor_style()),
        CursorStyle::ClosedHand
    );
    ui.simulate_mouse_up(label_drag, MouseButton::Left, mods);
}

#[test]
fn v018_flow_canvas_wrappers_keymap_budget_regions_and_projected_containers() {
    let mut graph = Graph::new();
    let container = graph.add_node(
        Node::new("group", CanvasPoint::new(100., 100.), ())
            .with_sizing(NodeSizing::fixed(200., 140.))
            .with_is_container(true),
    );
    let member = graph.add_node(card(140., 140.).with_container(container));
    let other = graph.add_node(card(420., 140.));
    let (_, mut ui, canvas) = mount(graph);

    let mut keymap = KeymapOverrides::new();
    keymap.bind(
        KeyChord::new(LogicalKey::Char('k'), ModifiersState::default()),
        KeyBinding::Action(CanvasKeyAction::SelectAll),
    );
    let budget = FrameBudgetPolicy {
        max_dirty_routes_per_frame: Some(32),
        crossing_budget: CrossingBudgetPolicy::DeferDuringCameraMotion,
    };
    let region_id = DropRegionId(7);
    let region = CustomDropRegion::new(
        region_id,
        CanvasRect::new(CanvasPoint::new(560., 120.), CanvasSize::new(140., 90.)),
    );
    let override_rect = CanvasRect::new(CanvasPoint::new(80., 80.), CanvasSize::new(260., 180.));

    ui.update(|window, cx| {
        canvas.update(cx, |canvas, cx| {
            canvas.set_keymap_overrides(keymap.clone(), cx);
            assert_eq!(*canvas.keymap_overrides(), keymap);

            canvas.set_resize_handle_style(ResizeHandleStyle::EightHandles, cx);
            assert_eq!(
                canvas.profile().scene.resize_handle_style,
                ResizeHandleStyle::EightHandles
            );

            assert!(canvas.set_frame_budget_policy(budget, cx));
            assert_eq!(canvas.profile().frame_budget, budget);

            canvas
                .set_offscreen_indicator_click_policy(OffscreenIndicatorClickPolicy::EmitEvent, cx);
            assert_eq!(
                canvas
                    .profile()
                    .interaction
                    .offscreen_indicator_click_policy,
                OffscreenIndicatorClickPolicy::EmitEvent
            );

            canvas.set_layout_coordinate_policy(LayoutCoordinatePolicy::ProjectedView, cx);
            assert_eq!(
                canvas.profile().interaction.layout_coordinate_policy,
                LayoutCoordinatePolicy::ProjectedView
            );

            assert!(canvas.set_view_container_rect_overrides([(container, override_rect)], cx));
            assert_eq!(
                canvas.view_container_rect_overrides().get(&container),
                Some(&override_rect)
            );
            assert!(canvas.auto_fit_projected_containers(16., cx));
            assert!(canvas.clear_view_container_rect_overrides(cx));
            assert!(canvas.view_container_rect_overrides().is_empty());

            assert!(canvas.set_custom_drop_regions(&[region], cx));

            // Dispatch a semantic key binding directly (SelectAll).
            assert!(canvas.dispatch_key_binding(
                KeyBinding::Action(CanvasKeyAction::SelectAll),
                window,
                cx,
            ));
            assert!(canvas.selection().nodes.contains(&member));
            assert!(canvas.selection().nodes.contains(&other));

            // Dispatch Copy + Paste via dispatch_key_binding to verify native clipboard arbitration.
            assert!(canvas.dispatch_key_binding(
                KeyBinding::Shortcut(HostShortcut::Copy),
                window,
                cx,
            ));
            let count_before = canvas.source().read(cx).graph().nodes.len();
            assert!(canvas.dispatch_key_binding(
                KeyBinding::Shortcut(HostShortcut::Paste),
                window,
                cx,
            ));
            assert!(canvas.source().read(cx).graph().nodes.len() > count_before);
        });
    });

    // External drag over the registered CustomDropRegion resolves to DropIntent::CustomRegion.
    ui.refresh().unwrap();
    ui.update(|window, cx| {
        canvas.update(cx, |canvas, cx| {
            let preview = canvas
                .update_external_drag(
                    "custom-region-payload",
                    point(px(620.), px(160.)),
                    Modifiers::default(),
                    window,
                    cx,
                )
                .unwrap();
            assert!(matches!(
                preview.intent,
                DropIntent::CustomRegion { region, .. } if region == region_id
            ));
            assert!(canvas.cancel_external_drag(window, cx));
        });
    });
}

#[test]
fn cached_raster_slot_for_canvas_freezes_on_zoom_and_rerenders_on_settle() {
    let mut graph = Graph::new();
    graph.add_node(card(200., 160.));
    let (_, mut ui, canvas) = mount(graph);
    let mut slot: CachedRasterSlot<u8, u8> = CachedRasterSlot::with_quantization(4, 64, 4);

    // Initial settled frame schedules one render at zoom 1.0 * scale 2.0 = 2.0.
    let initial_ticket = ui.read(|cx| {
        let mut ticket = None;
        assert!(
            slot.for_canvas(1, 1, canvas.read(cx), 2.0, |t| ticket = Some(t))
                .is_none()
        );
        ticket.unwrap()
    });
    assert_eq!(initial_ticket.scale(), 2.0);
    let v1 = Arc::new(1u8);
    assert!(slot.complete(initial_ticket, v1.clone(), 8));

    // Start an animated zoom: is_zooming() / is_camera_active() freezes new renders and serves stale fallback.
    ui.update(|window, cx| {
        canvas.update(cx, |canvas, cx| {
            canvas.set_zoom(1.5, Some(ViewportTransition::SPRING), window, cx);
        });
    });
    next_tick(&mut ui);
    ui.read(|cx| {
        let c = canvas.read(cx);
        assert!(c.is_zooming() || c.is_camera_active());
        let shown = slot
            .for_canvas(1, 1, c, 2.0, |_| {
                panic!("must not schedule during zoom freeze")
            })
            .unwrap();
        assert!(Arc::ptr_eq(&v1, &shown));
    });

    // After camera settles, exactly one replacement job is scheduled at the new scale (1.5 * 2.0 = 3.0).
    settle(&mut ui, &canvas);
    let settled_ticket = ui.read(|cx| {
        let c = canvas.read(cx);
        assert!(!c.is_zooming() && !c.is_camera_active());
        let mut ticket = None;
        let fallback = slot.for_canvas(1, 1, c, 2.0, |t| ticket = Some(t)).unwrap();
        assert!(Arc::ptr_eq(&v1, &fallback));
        ticket.unwrap()
    });
    assert_eq!(settled_ticket.scale(), 3.0);
    assert!(slot.complete(settled_ticket, Arc::new(2u8), 8));
    ui.read(|cx| {
        assert_eq!(
            slot.for_canvas(1, 1, canvas.read(cx), 2.0, |_| panic!()),
            Some(Arc::new(2u8))
        );
    });
}

#[test]
fn programmatic_fold_and_focus_emit_single_events_without_duplicates() {
    let mut graph = Graph::new();
    let root = graph.add_node(card(120., 120.));
    let _child = graph.add_node(card(320., 120.).with_branch_parent(root, 0));
    let (_, mut ui, canvas) = mount(graph);
    let folds = Rc::new(RefCell::new(Vec::new()));
    let focuses = Rc::new(RefCell::new(Vec::new()));
    ui.update(|window, cx| {
        let folds_ref = folds.clone();
        let focuses_ref = focuses.clone();
        cx.subscribe(&canvas, move |_, event, _| match event {
            FlowCanvasEvent::Engine(CanvasEvent::NodeFoldToggled {
                node, collapsed, ..
            }) => folds_ref.borrow_mut().push((*node, *collapsed)),
            FlowCanvasEvent::Engine(CanvasEvent::FocusRootChanged { root, .. }) => {
                focuses_ref.borrow_mut().push(*root)
            }
            _ => {}
        })
        .detach();
        canvas.update(cx, |canvas, cx| {
            canvas.toggle_view_collapsed(root, window, cx);
            canvas.set_focus_root(Some(root), false, window, cx);
            canvas.set_focus_root(None, false, window, cx);
        });
    });
    ui.refresh().unwrap();
    assert_eq!(*folds.borrow(), vec![(root, true)]);
    assert_eq!(*focuses.borrow(), vec![Some(root), None]);
}

#[test]
fn detach_branch_preview_shapes_localized_pill_and_paints_pill_anchor() {
    use crate::DropPreviewLabels;
    use jellyflow::paint::DropPreviewPrimitive;

    let mut graph = Graph::new();
    let root = graph.add_node(card(140., 220.));
    let child = graph.add_node(card(340., 220.).with_branch_parent(root, 0));
    let mut profile = jellyflow::CanvasProfile::mindmap();
    profile.drop.enable_detach_zone = true;
    profile.drop.detach_distance_px = 120.0;
    let (_, mut ui, canvas) = mount(graph);
    ui.update(|_, cx| {
        canvas.update(cx, |canvas, cx| {
            canvas.set_profile(profile, cx);
            canvas.set_appearance(
                crate::CanvasAppearance::default().with_drop_preview_labels(
                    DropPreviewLabels::new("+ Subtopic", "Detach Branch"),
                ),
                cx,
            );
        });
    });
    ui.refresh().unwrap();

    // Drag the child far enough from its parent to trigger DropIntent::DetachBranch.
    let start = ui.read(|cx| {
        canvas
            .read(cx)
            .node_screen_bounds(child, cx)
            .unwrap()
            .center()
    });
    let far = point(start.x + px(320.), start.y + px(180.));
    ui.simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
    ui.simulate_mouse_move(far, Some(MouseButton::Left), Modifiers::default());
    ui.refresh().unwrap();

    ui.read(|cx| {
        let c = canvas.read(cx);
        let buffers = c.buffers.borrow();
        assert!(matches!(
            buffers.drop_scene.intent,
            Some(DropIntent::DetachBranch { .. })
        ));
        let pill = buffers
            .drop_scene
            .primitives
            .iter()
            .find_map(|p| match *p {
                DropPreviewPrimitive::PillAnchor { rect, radius } => Some((rect, radius)),
                _ => None,
            })
            .expect("DetachBranch must emit PillAnchor when detach label is shaped");
        assert!(pill.0.is_positive_finite());
        assert!(pill.0.size.width >= 66.0);
        assert!(pill.1 >= 0.0);
    });
    ui.simulate_mouse_up(far, MouseButton::Left, Modifiers::default());
}

#[test]
fn in_place_setters_preserve_camera_motion_and_parity_apis_work() {
    use jellyflow::{
        ConnectTriggerMode, HostShortcut, KeyBinding, KeySample, KeymapOverrides,
        LayoutCoordinatePolicy, LogicalKey, ModifiersState, OffscreenIndicatorClickPolicy,
        ResizeHandleStyle,
    };

    let mut graph = Graph::new();
    graph.add_node(card(120., 120.));
    let (_, mut ui, canvas) = mount(graph);

    ui.update(|window, cx| {
        canvas.update(cx, |canvas, cx| {
            // Start an animated camera transition, then exercise all in-place setters.
            canvas.set_zoom(1.6, Some(ViewportTransition::SPRING), window, cx);
            assert!(canvas.is_camera_active());
            canvas.set_resize_handle_style(ResizeHandleStyle::CornersWithEdgeHit, cx);
            canvas.set_connect_trigger_mode(ConnectTriggerMode::ClickEmitOrDrag, cx);
            canvas.set_layout_coordinate_policy(LayoutCoordinatePolicy::ProjectedView, cx);
            canvas
                .set_offscreen_indicator_click_policy(OffscreenIndicatorClickPolicy::EmitEvent, cx);
            assert!(
                canvas.is_camera_active(),
                "in-place setters must not cancel active camera animations"
            );
            assert_eq!(
                canvas.profile().scene.resize_handle_style,
                ResizeHandleStyle::CornersWithEdgeHit
            );
            assert_eq!(
                canvas.profile().connection.node_handle_trigger,
                ConnectTriggerMode::ClickEmitOrDrag
            );
            assert_eq!(
                canvas.profile().interaction.layout_coordinate_policy,
                LayoutCoordinatePolicy::ProjectedView
            );
            assert_eq!(
                canvas
                    .profile()
                    .interaction
                    .offscreen_indicator_click_policy,
                OffscreenIndicatorClickPolicy::EmitEvent
            );

            // Parity APIs: frame protocol counters/status/reset and resolve_key_binding.
            assert_eq!(canvas.frame_protocol_counters().unpublished_hit_frames, 0);
            assert!(!canvas.frame_protocol_status().awaiting_hit_publish);
            canvas.reset_frame_protocol_counters();
            let sample = KeySample::new(
                LogicalKey::Char('z'),
                ModifiersState::new(false, false, true, false, true),
            );
            assert_eq!(
                canvas.resolve_key_binding(sample),
                Some(KeyBinding::Shortcut(HostShortcut::Undo))
            );
            let mut overrides = KeymapOverrides::default();
            overrides.unbind(jellyflow::KeyChord::new(
                LogicalKey::Char('z'),
                ModifiersState::new(false, false, true, false, true),
            ));
            canvas.set_keymap_overrides(overrides, cx);
            assert_eq!(canvas.resolve_key_binding(sample), None);
        });
    });
}
