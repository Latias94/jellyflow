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
            canvas.set_layout_coordinate_policy(LayoutCoordinatePolicy::ProjectedView, cx);
            let projected = CanvasPoint::new(700., 350.);
            assert!(canvas.set_view_layout_overrides(
                root,
                [(root, projected)].into_iter().collect(),
                false,
                window,
                cx
            ));
            let camera = canvas.viewport();
            assert!(canvas.set_focus_root(Some(root), window, cx));
            assert!(!canvas.set_focus_root(Some(root), window, cx));
            assert_eq!(canvas.engine().viewport_destination(), camera);
            assert_eq!(
                canvas.engine().view().view_resting_pos(root),
                Some(projected)
            );
            assert!(canvas.set_focus_root(None, window, cx));
            assert_eq!(canvas.engine().viewport_destination(), camera);
            assert_eq!(canvas.viewport(), camera);
            assert_eq!(
                canvas.engine().view().view_resting_pos(root),
                Some(projected)
            );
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

#[test]
fn edge_hover_action_overlay_preserves_hover_across_modifier_changes_and_prunes_on_delete() {
    use crate::backend::{Capslock, ModifiersChangedEvent};
    use crate::edge_hover_action_renderer;
    use jellyflow::{CanvasPart, EdgeId, OverlayId};
    use std::cell::Cell;

    let mut graph: Graph = Graph::new();
    let a = graph.add_node(
        Node::new("card", CanvasPoint::new(24.0, 12.0), ())
            .with_sizing(NodeSizing::fixed(120., 64.)),
    );
    let b = graph.add_node(
        Node::new("card", CanvasPoint::new(324.0, 12.0), ())
            .with_sizing(NodeSizing::fixed(120., 64.)),
    );
    let edge = graph.add_edge(Edge::between_nodes(a, b).with_route(EdgeRoute::Straight));

    let rendered = Rc::new(Cell::new(None::<EdgeId>));
    let mut app = TestAppContext::single();
    app.update(|cx| cx.set_reduce_motion(false));
    let source = app.new(|_| GraphStore::new(graph));
    let store_handle = source.clone();
    let window = app.open_window(size(px(900.), px(640.)), {
        let rendered = rendered.clone();
        move |_, cx| {
            FlowCanvas::new(
                "edge-hover-overlay",
                source,
                node_renderer(|_, _, _, _| div().size_full()),
                cx,
            )
            .with_spatial_preset()
            .with_edge_hover_action_renderer(edge_hover_action_renderer(move |_, ctx, _, _| {
                rendered.set(Some(ctx.edge));
                div().size(px(32.))
            }))
        }
    });
    let canvas = window.root(&mut app).unwrap();
    let mut ui = VisualTestContext::from_window(window.into(), &app);
    ui.update(|window, cx| window.focus(&canvas.read(cx).focus_handle(cx), cx));
    ui.refresh().unwrap();

    // Hover the edge midpoint so the edge hover action overlay mounts.
    let midpoint = point(px(234.0), px(44.0));
    ui.simulate_mouse_move(midpoint, None, Modifiers::default());
    ui.refresh().unwrap();
    assert_eq!(
        ui.read(|cx| canvas
            .read(cx)
            .buffers
            .borrow()
            .frame
            .presentation
            .hovered_edge),
        Some(edge)
    );
    assert_eq!(rendered.get(), Some(edge));

    // Move onto the overlay corner (off the straight edge centerline at y=44).
    // Without stop_propagation, last_pointer updates to the button while OverlayOwner::Edge(edge)
    // keeps hovered_edge active natively.
    let button_rect = ui.read(|cx| {
        canvas
            .read(cx)
            .engine()
            .hit_plan()
            .unwrap()
            .overlay_debug_rects()
            .last()
            .unwrap()
    });
    let button_corner = point(px(button_rect.origin.x + 4.), px(button_rect.origin.y + 4.));
    ui.simulate_mouse_move(button_corner, None, Modifiers::default());
    ui.refresh().unwrap();
    ui.read(|cx| {
        let c = canvas.read(cx);
        assert_eq!(
            c.buffers.borrow().frame.presentation.hovered_edge,
            Some(edge)
        );
        assert_eq!(c.last_pointer.map(|(p, _)| p), Some(button_corner));
        assert_eq!(
            c.pick_detail(button_corner).map(|d| d.part),
            Some(CanvasPart::Overlay(OverlayId::new(1)))
        );
    });

    // Pressing and releasing a modifier while hovering the edge action button must preserve
    // hovered_edge and keep the button mounted.
    for modifiers in [Modifiers::alt(), Modifiers::default()] {
        rendered.set(None);
        ui.simulate_event(ModifiersChangedEvent {
            modifiers,
            capslock: Capslock::default(),
        });
        ui.refresh().unwrap();
        assert_eq!(
            ui.read(|cx| canvas
                .read(cx)
                .buffers
                .borrow()
                .frame
                .presentation
                .hovered_edge),
            Some(edge)
        );
        assert_eq!(rendered.get(), Some(edge));
    }

    // Deleting the hovered edge prunes the edge overlay natively on the next frame.
    rendered.set(None);
    ui.update(|_, cx| {
        store_handle.update(cx, |store, cx| {
            assert!(store.disconnect(edge).is_ok());
            cx.notify();
        });
    });
    ui.refresh().unwrap();
    assert_eq!(
        ui.read(|cx| canvas
            .read(cx)
            .buffers
            .borrow()
            .frame
            .presentation
            .hovered_edge),
        None
    );
    assert_eq!(rendered.get(), None);
}

#[test]
fn badge_slot_paints_localized_child_label_when_wide_and_falls_back_to_plus_when_narrow_or_empty() {
    use crate::DropPreviewLabels;
    use crate::shared::paint::shape_badge_caption;
    use jellyflow::{ChildDropZoneMode, paint::DropPreviewPrimitive};

    let mut graph = Graph::new();
    let _target = graph.add_node(card(220., 220.));
    let (_, mut ui, canvas) = mount(graph);

    let configure =
        |ui: &mut VisualTestContext, width_px: f32, height_px: f32, child: &'static str| {
            ui.update(|window, cx| {
                canvas.update(cx, |c, cx| {
                    let mut profile = jellyflow::CanvasProfile::mindmap();
                    profile.drop.child_zone = ChildDropZoneMode::ExternalSideBadge {
                        width_px,
                        height_px,
                        gap_px: 10.0,
                    };
                    profile.drop.external_child_zone = Some(profile.drop.child_zone);
                    c.set_profile(profile, cx);
                    c.set_host_reduce_motion(true, cx);
                    c.set_appearance(
                        crate::CanvasAppearance::default()
                            .with_drop_preview_labels(DropPreviewLabels::new(child, "Detach")),
                        cx,
                    );
                    c.update_external_drag(
                        "topic",
                        point(px(268.), px(252.)),
                        Modifiers::default(),
                        window,
                        cx,
                    );
                });
            });
            ui.refresh().unwrap();
        };

    let inspect_badge = |ui: &mut VisualTestContext| {
        ui.update(|window, cx| {
            let c = canvas.read(cx);
            let scale = c.appearance().resolved_ui_scale(window);
            let pixel_scale = window.scale_factor();
            let rect = c
                .buffers
                .borrow()
                .drop_scene
                .primitives
                .iter()
                .find_map(|p| match *p {
                    DropPreviewPrimitive::BadgeSlot { rect, .. } => Some(rect),
                    _ => None,
                })
                .expect("expected BadgeSlot primitive");
            let shaped = shape_badge_caption(
                rect,
                c.appearance().drop_preview_labels.child,
                scale,
                c.appearance().theme.drop.attach,
                window,
            );
            let origin = c.view_to_window(jellyflow::ViewPoint::default());
            let badge_bounds =
                crate::shared::paint::view_rect_to_window(origin, rect).scale(pixel_scale);
            let plus_bars = window
                .painted_quads()
                .iter()
                .filter(|q| {
                    let w = q.bounds.size.width.as_f32() / pixel_scale;
                    let h = q.bounds.size.height.as_f32() / pixel_scale;
                    let is_plus_bar = ((w - 10.0).abs() < 0.25 && (h - 2.0).abs() < 0.25)
                        || ((w - 2.0).abs() < 0.25 && (h - 10.0).abs() < 0.25);
                    is_plus_bar && badge_bounds.contains(&q.bounds.center())
                })
                .count();
            (shaped.is_some(), plus_bars)
        })
    };

    // Wide badge with non-empty localized child caption paints shaped text instead of `+`.
    configure(&mut ui, 96.0, 32.0, "+ Subtopic");
    assert_eq!(inspect_badge(&mut ui), (true, 0));

    // Empty child caption falls back to painting the two centered `+` bars.
    configure(&mut ui, 96.0, 32.0, "");
    assert_eq!(inspect_badge(&mut ui), (false, 2));

    // Narrow badge that cannot fit the shaped caption + padding falls back to `+`.
    configure(&mut ui, 22.0, 22.0, "+ Subtopic");
    assert_eq!(inspect_badge(&mut ui), (false, 2));

    // Wide but vertically cramped badge falls back to `+`.
    configure(&mut ui, 96.0, 12.0, "+ Subtopic");
    assert_eq!(inspect_badge(&mut ui), (false, 2));

    ui.update(|window, cx| {
        canvas.update(cx, |c, cx| {
            c.cancel_external_drag(window, cx);
        });
    });
}

#[test]
fn minimap_paint_clamps_nonfinite_and_oversized_decorations() {
    use crate::{MiniMapPlacement, MiniMapStyle};

    let mut graph = Graph::new();
    let a = graph.add_node(card(80., 120.));
    let b = graph.add_node(card(420., 240.));
    graph.add_edge(Edge::between_nodes(a, b).with_route(EdgeRoute::Straight));
    let (_, mut ui, canvas) = mount(graph);

    let bad_styles = [
        MiniMapStyle::default()
            .with_corner_radius(f32::NAN)
            .with_border_width(f32::INFINITY)
            .with_node_corner_radius(f32::INFINITY)
            .with_edge_width(f32::INFINITY)
            .with_viewport_corner_radius(f32::INFINITY)
            .with_viewport_border_width(f32::NAN)
            .with_shadow(jellyflow::paint::MiniMapShadow::new(
                f32::NAN,
                f32::INFINITY,
                f32::NAN,
                f32::NEG_INFINITY,
                crate::backend::Hsla::black(),
            )),
        MiniMapStyle::default()
            .with_corner_radius(500.0)
            .with_border_width(500.0)
            .with_node_corner_radius(500.0)
            .with_edge_width(500.0)
            .with_viewport_corner_radius(500.0)
            .with_viewport_border_width(500.0)
            .with_shadow(jellyflow::paint::MiniMapShadow::new(
                1e38,
                -1e38,
                1e38,
                -1e38,
                crate::backend::Hsla::black(),
            )),
        MiniMapStyle::default().with_shadow(jellyflow::paint::MiniMapShadow::new(
            -1e38,
            1e38,
            -50.0,
            1e38,
            crate::backend::Hsla::black(),
        )),
    ];

    for (case_idx, style) in bad_styles.into_iter().enumerate() {
        ui.update(|_, cx| {
            canvas.update(cx, |c, cx| {
                c.set_minimap_placement(MiniMapPlacement::BottomRight, cx);
                c.set_appearance(
                    crate::CanvasAppearance::default().with_minimap_style(style),
                    cx,
                );
            });
        });
        ui.refresh().unwrap();

        ui.update(|window, cx| {
            let c = canvas.read(cx);
            let theme = &c.appearance().theme;
            let quads = window.painted_quads();
            let panel_quad = quads
                .iter()
                .find(|q| {
                    q.background == crate::backend::solid_background(theme.minimap.background)
                })
                .expect("minimap panel quad must be painted");
            let lens_quad = quads
                .iter()
                .find(|q| {
                    q.background == crate::backend::solid_background(theme.minimap.viewport_fill)
                })
                .expect("minimap viewport lens quad must be painted");

            for quad in [panel_quad, lens_quad] {
                let half_min = quad
                    .bounds
                    .size
                    .width
                    .as_f32()
                    .min(quad.bounds.size.height.as_f32())
                    * 0.5;
                let radius = quad.corner_radii.top_left.as_f32();
                let border = quad.border_widths.top.as_f32();
                assert!(radius.is_finite() && radius >= 0.0 && radius <= half_min + 0.5);
                assert!(border.is_finite() && border >= 0.0 && border <= half_min + 0.5);
                if case_idx == 0 {
                    assert_eq!(radius, 0.0, "non-finite radius must clamp to 0");
                    assert_eq!(border, 0.0, "non-finite border width must clamp to 0");
                }
            }
        });
    }
}

#[test]
fn single_pass_edge_label_measurement_highlights_attach_target() {
    use crate::edge_label_renderer;
    use jellyflow::{EdgeDropMode, EdgeLabel, EdgeLabelPlacement};
    use std::cell::Cell;

    let mut graph: Graph = Graph::new();
    let a = graph.add_node(card(80., 180.));
    let b = graph.add_node(card(560., 180.));
    let anchor = |x| EdgeLabelPlacement::canvas_point(CanvasPoint::new(x, 212.));
    let edge = graph.add_edge(
        Edge::between_nodes(a, b)
            .with_route(EdgeRoute::Straight)
            .with_label("first")
            .with_label_placement(anchor(260.))
            .with_extra_label(EdgeLabel::new("second").with_placement(anchor(440.))),
    );

    let seen_attach = Rc::new([Cell::new(false), Cell::new(false)]);
    let mut app = TestAppContext::single();
    app.update(|cx| cx.set_reduce_motion(false));
    let source = app.new(|_| GraphStore::new(graph));
    let window = app.open_window(size(px(900.), px(640.)), {
        let seen_attach = seen_attach.clone();
        move |_, cx| {
            let mut profile = jellyflow::CanvasProfile::default();
            profile.drop.set_edge_drop_mode(EdgeDropMode::Attach);
            FlowCanvas::new(
                "single-pass-labels",
                source,
                node_renderer(|_, _, _, _| div().size_full()),
                cx,
            )
            .with_profile(profile)
            .with_host_reduce_motion(true)
            .with_edge_label_renderer(edge_label_renderer(move |_, ctx, _, _| {
                seen_attach[ctx.item.label_index].set(ctx.attach_target);
                div().w(px(52.)).h(px(20.))
            }))
        }
    });
    let canvas = window.root(&mut app).unwrap();
    let mut ui = VisualTestContext::from_window(window.into(), &app);
    ui.refresh().unwrap();

    ui.update(|window, cx| {
        canvas.update(cx, |c, cx| {
            c.update_external_drag(
                "payload",
                point(px(440.), px(212.)),
                Modifiers::default(),
                window,
                cx,
            );
        });
    });
    ui.refresh().unwrap();

    assert!(!seen_attach[0].get());
    assert!(seen_attach[1].get());
    ui.read(|cx| {
        let c = canvas.read(cx);
        let engine = c.engine();
        let hit_plan = engine.hit_plan().unwrap();
        assert!(hit_plan.edge_label_bounds_at(edge, 0).is_some());
        let slot1 = hit_plan.edge_label_bounds_at(edge, 1).unwrap();
        assert_eq!(c.buffers.borrow().labels.attach_label_rect, Some(slot1));
    });
}

#[test]
fn secondary_key_chord_triggers_on_real_gpui_keystroke_and_key_resolver_clears() {
    use crate::{
        KeyBinding, KeyBindingOverride, KeyChord, KeySample, KeymapOverrides, LogicalKey,
        ModifiersState,
    };

    let mut graph = Graph::new();
    let a = graph.add_node(card(80., 120.));
    let b = graph.add_node(card(320., 120.));
    let (handle, mut ui, canvas) = mount(graph);

    let secondary_k = KeyChord::secondary(LogicalKey::Char('k'));
    let select_all = KeyBinding::Action(CanvasKeyAction::SelectAll);
    ui.update(|_, cx| {
        canvas.update(cx, |c, cx| {
            c.set_keymap_overrides(
                KeymapOverrides::new().with_bind(secondary_k, select_all),
                cx,
            );
        });
    });

    // Portable secondary chord resolves both Windows/Linux Ctrl and macOS Cmd shapes.
    ui.read(|cx| {
        let c = canvas.read(cx);
        for mods in [
            ModifiersState::SECONDARY,
            ModifiersState::new(false, false, true, false, true),
            ModifiersState::new(false, false, false, true, true),
        ] {
            assert_eq!(
                c.resolve_key_binding(KeySample::new(LogicalKey::Char('k'), mods)),
                Some(select_all)
            );
        }
        assert_eq!(
            c.resolve_key_binding(KeySample::new(LogicalKey::Char('k'), ModifiersState::NONE)),
            None
        );
        assert_eq!(
            c.resolve_key_binding(KeySample::new(
                LogicalKey::Char('k'),
                ModifiersState::new(false, false, true, true, true),
            )),
            None
        );
    });

    // Real GPUI Keystroke (`cmd-k` on macOS, `ctrl-k` on Windows/Linux) dispatches through FlowCanvas.
    let chord_text = if cfg!(target_os = "macos") {
        "cmd-k"
    } else {
        "ctrl-k"
    };
    ui.dispatch_keystroke(handle, Keystroke::parse(chord_text).unwrap());
    ui.read(|cx| {
        let sel = canvas.read(cx).selection();
        assert!(sel.nodes.contains(&a));
        assert!(sel.nodes.contains(&b));
    });

    // Key resolver overrides and clear_key_resolver restores keymap lookup cleanly.
    ui.update(|_, cx| {
        canvas.update(cx, |c, _| {
            c.set_key_resolver(Some(Rc::new(|sample: KeySample| {
                if sample.key == LogicalKey::Char('k') {
                    KeyBindingOverride::Unbound
                } else {
                    KeyBindingOverride::Inherit
                }
            })));
        });
    });
    ui.read(|cx| {
        assert_eq!(
            canvas.read(cx).resolve_key_binding(KeySample::new(
                LogicalKey::Char('k'),
                ModifiersState::SECONDARY,
            )),
            None
        );
    });
    ui.update(|_, cx| {
        canvas.update(cx, |c, _| c.clear_key_resolver());
    });
    ui.read(|cx| {
        assert_eq!(
            canvas.read(cx).resolve_key_binding(KeySample::new(
                LogicalKey::Char('k'),
                ModifiersState::SECONDARY,
            )),
            Some(select_all)
        );
    });
}

#[test]
fn appearance_comfortable_hit_targets_raster_frozen_and_reexports_parity() {
    use crate::{
        CanvasAppearance, CanvasProfile, CanvasWake, ConnectHandleGlyph, ConnectHandleVisualStyle,
        ConnectTriggerMode, DropCommitOutcome, DropRequest, EdgeVisualRole, EmphasisMode,
        FrameBudgetPolicy, InputPreset, KeyBinding, KeyBindingOverride, KeyChord, KeySample,
        KeymapMode, KeymapOverrides, LayoutCoordinatePolicy, LogicalKey, ModifiersState,
        OffscreenIndicatorClickPolicy, PopoverPlacement, RasterRequest, RasterSlot,
        ResizeHandleStyle, ToolMode, ViewEdgeId,
    };

    // Smoke-verify all parity re-exports from crate root.
    let _profile = CanvasProfile::default();
    let _wake = CanvasWake::default();
    let _glyph = ConnectHandleGlyph::None;
    let _vis = ConnectHandleVisualStyle::Progressive;
    let _trigger = ConnectTriggerMode::ClickEmitOrDrag;
    let _outcome = DropCommitOutcome::Unhandled;
    let _role = EdgeVisualRole::Default;
    let _emphasis = EmphasisMode::default();
    let _budget = FrameBudgetPolicy::default();
    let _preset = InputPreset::Auto;
    let _binding = KeyBinding::Action(CanvasKeyAction::SelectAll);
    let _override = KeyBindingOverride::Inherit;
    let _chord = KeyChord::secondary(LogicalKey::Char('k'));
    let _sample = KeySample::new(LogicalKey::Char('k'), ModifiersState::SECONDARY);
    let _mode = KeymapMode::Default;
    let _overrides = KeymapOverrides::new();
    let _coord_policy = LayoutCoordinatePolicy::ProjectedView;
    let _indicator_policy = OffscreenIndicatorClickPolicy::EmitEvent;
    let _popover = PopoverPlacement::Bottom;
    let _resize = ResizeHandleStyle::CornersWithEdgeHit;
    let _tool = ToolMode::Select;
    let _slot: RasterSlot<u8, u8> = RasterSlot::new(2, 16);
    let _fn_check: Option<fn(DropRequest, RasterRequest<u8>, ViewEdgeId)> = None;

    let appearance = CanvasAppearance::default().with_comfortable_hit_targets();
    assert_eq!(
        appearance.min_hit_sizes.edge_label,
        jellyflow::ViewSize::new(28.0, 28.0)
    );

    let mut graph = Graph::new();
    graph.add_node(card(160., 120.));
    let (_, mut ui, canvas) = mount(graph);
    let mut slot: CachedRasterSlot<u8, u8> = CachedRasterSlot::with_quantization(4, 64, 4);

    assert!(!ui.read(|cx| canvas.read(cx).is_raster_frozen()));
    let ticket = ui.read(|cx| {
        let mut req = None;
        slot.for_canvas(1, 1, canvas.read(cx), 2.0, |t| req = Some(t));
        req.unwrap()
    });
    let cached = Arc::new(7u8);
    assert!(slot.complete(ticket, cached.clone(), 8));

    ui.update(|window, cx| {
        canvas.update(cx, |c, cx| {
            c.set_zoom(1.5, Some(ViewportTransition::SPRING), window, cx);
        });
    });
    next_tick(&mut ui);
    ui.read(|cx| {
        let c = canvas.read(cx);
        assert!(c.is_raster_frozen());
        let shown = slot
            .for_canvas(1, 1, c, 2.0, |_| panic!("frozen canvas must not schedule"))
            .unwrap();
        assert!(Arc::ptr_eq(&cached, &shown));
    });

    settle(&mut ui, &canvas);
    assert!(!ui.read(|cx| canvas.read(cx).is_raster_frozen()));
}

#[test]
fn with_engine_and_source_mut_publishes_commits_events_and_schedules_ticks() {
    use jellyflow::{ApplyOutcome, CanvasEffects, ChangeBatch, ChangeOrigin, GraphChange};
    use std::cell::Cell;

    let mut graph = Graph::new();
    let a = graph.add_node(card(100., 120.));
    let b = graph.add_node(card(360., 120.));
    let (_, mut ui, canvas) = mount(graph);

    let committed = Rc::new(RefCell::new(Vec::new()));
    let mutated = Rc::new(Cell::new(0usize));
    let selected = Rc::new(RefCell::new(Vec::new()));

    ui.update(|window, cx| {
        let committed_ref = committed.clone();
        let mutated_ref = mutated.clone();
        let selected_ref = selected.clone();
        cx.subscribe(&canvas, move |_, event, _| match event {
            FlowCanvasEvent::DocumentCommitted { origin, .. } => {
                committed_ref.borrow_mut().push(*origin);
            }
            FlowCanvasEvent::GraphMutated => {
                mutated_ref.set(mutated_ref.get() + 1);
            }
            FlowCanvasEvent::Engine(CanvasEvent::SelectionChanged { selection, .. }) => {
                selected_ref.borrow_mut().push(selection.nodes.clone());
            }
            _ => {}
        })
        .detach();

        let outcome = canvas.update(cx, |canvas, cx| {
            canvas.with_engine_and_source_mut(window, cx, |engine, store| {
                let before = engine.capture_layout_rect_snapshot(store);
                let batch = ChangeBatch::new(vec![GraphChange::MoveNodes(vec![(
                    a,
                    CanvasPoint::new(220., 210.),
                )])]);
                let outcome = store.apply_change_batch(&batch);
                let mut effects = match &outcome {
                    ApplyOutcome::Applied(receipt) => {
                        let mut effects = engine.sync_local_receipt_selecting(
                            store,
                            receipt,
                            ChangeOrigin::Programmatic,
                            Some(&[b]),
                        );
                        engine.animate_layout_from_rect_snapshot(&before, store);
                        effects.redraw = true;
                        effects
                    }
                    _ => CanvasEffects::default(),
                };
                effects.apply_outcomes.push(outcome.clone());
                (outcome, effects)
            })
        });

        assert!(matches!(outcome, ApplyOutcome::Applied(_)));
        let c = canvas.read(cx);
        assert_eq!(
            c.source().read(cx).graph().nodes[&a].pos,
            CanvasPoint::new(220., 210.)
        );
        assert!(c.selection().nodes.contains(&b));
        assert!(c.is_layout_animating());
        assert!(c.tick_scheduled.is_scheduled());
    });

    ui.refresh().unwrap();
    assert_eq!(*committed.borrow(), vec![ChangeOrigin::Programmatic]);
    assert_eq!(mutated.get(), 1);
    assert!(selected.borrow().iter().any(|nodes| nodes.contains(&b)));
}
