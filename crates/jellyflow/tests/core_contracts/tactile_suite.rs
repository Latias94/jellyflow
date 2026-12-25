use super::*;

fn down(e: &mut CanvasEngine, s: &mut GraphStore, pos: ViewPoint) -> CanvasEffects {
    send(e, s, CanvasInput::PointerDown(sample(pos, 0.)))
}
fn pinch(factor: f32, dx: f32, dy: f32) -> CanvasInput {
    CanvasInput::Pinch(
        PinchSample::new(point(0., 0.), factor, SIZE).with_pan_delta(ViewDelta::new(dx, dy)),
    )
}
fn space(e: &mut CanvasEngine, s: &mut GraphStore, held: bool) -> CanvasEffects {
    send(e, s, CanvasInput::KeyBinding(KeyBinding::SpacePan(held)))
}
fn changed(fx: &CanvasEffects) -> usize {
    fx.events
        .iter()
        .filter(|ev| matches!(ev, CanvasEvent::SelectionChanged { .. }))
        .count()
}
#[test]
fn marquee_directions_edges_and_live_modifiers() {
    use MarqueeSelectionMode::*;
    let mut g: Graph = Graph::new();
    let a = g.add_node(card(100., 100.));
    let b = g.add_node(card(450., 100.));
    let edge = g.add_edge(Edge::between_nodes(a, b));
    let mut s = GraphStore::new(g);
    for (mode, reverse, contains) in [
        (Intersects, false, false),
        (Contains, false, true),
        (Directional, false, true),
        (Directional, true, false),
    ] {
        for edges in [false, true] {
            let mut e = CanvasEngine::new(profile());
            e.set_marquee_selection_mode(mode);
            e.set_marquee_select_edges(edges);
            e.select_node(&s, Some(b));
            frame(&mut e, &s);
            let (left, right) = (point(150., 70.), point(400., 220.));
            let (start, end) = if reverse {
                (right, left)
            } else {
                (left, right)
            };
            down(&mut e, &mut s, start);
            hover(&mut e, &mut s, end);
            assert_eq!(e.presentation(&s).marquee_contains_mode, contains);
            assert_eq!(e.view().selection().nodes.contains(&a), !contains);
            assert_eq!(e.view().selection().edges.contains(&edge), edges);
            let fx = send(
                &mut e,
                &mut s,
                CanvasInput::ModifiersChanged(ModifiersState::default().with_shift(true)),
            );
            assert!(fx.redraw && changed(&fx) == 1);
            assert!(e.view().selection().nodes.contains(&b));
            let fx = send(
                &mut e,
                &mut s,
                CanvasInput::ModifiersChanged(Default::default()),
            );
            assert_eq!(changed(&fx), 1);
            assert!(!e.view().selection().nodes.contains(&b));
            send(&mut e, &mut s, CanvasInput::PointerCancel);
            assert!(!e.presentation(&s).marquee_contains_mode);
        }
    }
}

#[test]
fn region_toggle_and_camera_reproject_without_pointer_motion() {
    for tool in [ToolMode::Select, ToolMode::Lasso] {
        let (mut e, mut s, id) = setup(profile());
        e.set_tool_mode(tool);
        frame(&mut e, &s);
        down(&mut e, &mut s, point(70., 70.));
        if tool == ToolMode::Lasso {
            hover(&mut e, &mut s, point(260., 70.));
            hover(&mut e, &mut s, point(260., 210.));
        }
        hover(
            &mut e,
            &mut s,
            point(if tool == ToolMode::Lasso { 70. } else { 260. }, 210.),
        );
        assert!(e.view().selection().nodes.contains(&id));
        let fx = send(
            &mut e,
            &mut s,
            CanvasInput::ModifiersChanged(ModifiersState::default().with_secondary(true)),
        );
        assert_eq!(changed(&fx), 1);
        assert!(!e.view().selection().nodes.contains(&id));
        let fx = send(
            &mut e,
            &mut s,
            CanvasInput::ModifiersChanged(ModifiersState::default().with_shift(true)),
        );
        assert_eq!(changed(&fx), 1);
        send(
            &mut e,
            &mut s,
            CanvasInput::ModifiersChanged(Default::default()),
        );
        let fx = send(&mut e, &mut s, pinch(1., 0., 150.));
        assert!(fx.redraw);
        if tool == ToolMode::Select {
            assert_eq!(changed(&fx), 1);
            assert!(e.view().selection().nodes.is_empty());
        } else {
            assert_eq!(e.presentation(&s).lasso_polygon.last().unwrap().y, 60.);
            assert_eq!(changed(&fx), 1);
            assert!(e.view().selection().nodes.is_empty());
        }
    }
}

#[test]
fn zoom_detent_crosses_absorbs_reverses_and_releases_excess() {
    let (mut e, mut s, _) = setup(profile());
    assert!(e.set_zoom_detent(Some(ZoomDetent::hundred_percent())));
    for (initial, ratio, sign) in [(0.8, 1.4, 1.0_f32), (1.25, 0.7, -1.), (0.9, 1.08, 1.)] {
        e.set_viewport(ViewportTransform::new(CanvasPoint::default(), initial).unwrap());
        send(&mut e, &mut s, pinch(ratio, 0., 0.));
        assert_eq!(e.viewport().zoom, 1.);
        for d in [-0.05, 0.04, 0.03] {
            send(&mut e, &mut s, pinch((sign * d).exp(), 0., 0.));
            assert_eq!(e.viewport().zoom, 1.);
        }
        send(&mut e, &mut s, pinch((sign * 0.03).exp(), 0., 0.));
        assert!((e.viewport().zoom - (sign * 0.02).exp()).abs() < 1e-5);
        send(&mut e, &mut s, pinch((sign * 0.01).exp(), 0., 0.));
        assert!((e.viewport().zoom - (sign * 0.03).exp()).abs() < 1e-5);
        e.set_viewport(ViewportTransform::new(CanvasPoint::default(), 1.01).unwrap());
        assert_eq!(e.viewport().zoom, 1.01);
    }
}

fn wheel(dx: f32, phase: GesturePhase) -> CanvasInput {
    CanvasInput::Wheel(
        WheelSample::new(
            point(300., 300.),
            ViewDelta::new(dx, 0.),
            Default::default(),
            SIZE,
        )
        .with_source(WheelSource::Precision)
        .with_phase(phase),
    )
}
fn smooth_zoom() -> CanvasInput {
    CanvasInput::Wheel(
        WheelSample::new(
            point(350., 350.),
            ViewDelta::new(0., 32.),
            Default::default(),
            SIZE,
        )
        .with_source(WheelSource::MouseWheel),
    )
}
fn animated() -> CanvasProfile {
    let mut p = profile();
    p.bindings.wheel_mode = WheelMode::AUTO;
    p.motion = MotionProfile::snappy();
    p
}
#[test]
fn bounded_direct_pan_returns_on_release_cancel_and_reduce_motion() {
    for resistance in [0., 0.65] {
        for reduce in [false, true] {
            for drag in [false, true] {
                for cancel in [false, true] {
                    let mut p = animated();
                    p.camera.constraints = ViewportConstraints::with_world_extent(CanvasRect::new(
                        CanvasPoint::default(),
                        CanvasSize::new(1200., 1000.),
                    ));
                    p.motion = p.motion.with_overscroll_resistance(resistance);
                    let (mut e, mut s, _) = setup(p);
                    e.set_reduce_motion(reduce);
                    frame(&mut e, &s);
                    if drag {
                        e.set_tool_mode(ToolMode::Hand);
                        down(&mut e, &mut s, point(300., 300.));
                    }
                    for x in [40., 80.] {
                        let before = e.viewport().pan.x;
                        if drag {
                            hover(&mut e, &mut s, point(300. + x, 300.));
                        } else {
                            send(&mut e, &mut s, wheel(40., GesturePhase::Update));
                        }
                        if resistance == 0. {
                            assert_eq!(e.viewport().pan.x, 0.);
                        } else {
                            assert!(e.viewport().pan.x > before && e.viewport().pan.x < x);
                        }
                    }
                    let peak = e.viewport().pan.x;
                    let release = match (drag, cancel) {
                        (true, true) => CanvasInput::PointerCancel,
                        (true, false) => CanvasInput::PointerUp(sample(point(380., 300.), 1.1)),
                        (false, true) => wheel(0., GesturePhase::Cancel),
                        (false, false) => wheel(0., GesturePhase::End),
                    };
                    send(&mut e, &mut s, release);
                    if !reduce && resistance > 0. {
                        assert!(e.is_camera_active());
                        e.tick(&s, 0.016);
                        assert!(e.viewport().pan.x > 0. && e.viewport().pan.x < peak);
                        for _ in 0..60 {
                            e.tick(&s, 0.016);
                        }
                    }
                    assert_eq!(e.viewport().pan.x, 0.);
                }
            }
        }
    }
}

#[test]
fn body_cursor_hover_suppression_and_restoration() {
    for suppress in [true, false] {
        let (mut e, mut s, id) = setup(animated());
        e.set_node_body_connect_modifier(NodeBodyConnectModifier::AltShift);
        e.set_suppress_hover_during_camera_motion(suppress);
        let pos = point(160., 140.);
        frame(&mut e, &s);
        let normal = hover(&mut e, &mut s, pos).cursor;
        let mods = ModifiersState::default().with_alt(true).with_shift(true);
        assert_ne!(normal, Some(CursorHint::Crosshair));
        assert_eq!(
            send(&mut e, &mut s, CanvasInput::ModifiersChanged(mods)).cursor,
            Some(CursorHint::Crosshair)
        );
        assert_eq!(
            send(
                &mut e,
                &mut s,
                CanvasInput::ModifiersChanged(Default::default())
            )
            .cursor,
            normal
        );
        send(&mut e, &mut s, wheel(2., GesturePhase::None));
        assert_eq!(e.presentation(&s).hovered_node, (!suppress).then_some(id));
        hover(&mut e, &mut s, pos);
        assert_eq!(e.presentation(&s).hovered_node, Some(id));
        send(&mut e, &mut s, smooth_zoom());
        assert!(e.is_camera_active());
        hover(&mut e, &mut s, pos);
        assert_eq!(e.presentation(&s).hovered_node, (!suppress).then_some(id));
        for _ in 0..100 {
            e.tick(&s, 0.016);
        }
        assert!(!e.is_camera_active());
        let center = CanvasPoint::new(160., 140.)
            .to_view_point(e.viewport())
            .unwrap();
        hover(&mut e, &mut s, center);
        assert_eq!(e.presentation(&s).hovered_node, Some(id));
        e.set_occluders(&[block(center)]);
        assert_ne!(
            send(&mut e, &mut s, CanvasInput::ModifiersChanged(mods)).cursor,
            Some(CursorHint::Crosshair)
        );
    }
}

#[derive(Debug, Clone, Copy)]
enum Gesture {
    Drag,
    Resize,
    Group,
    Wire,
    Armed,
    Marquee,
    Lasso,
    Cut,
    Bend,
    Label,
}
impl Gesture {
    fn start(self) -> (CanvasEngine, GraphStore, ViewPoint) {
        let mut g: Graph = Graph::new();
        let a = g.add_node(card(100., 100.));
        let b = g.add_node(card(500., 100.));
        let mut selection = Selection::default();
        selection.nodes.insert(a);
        if matches!(self, Self::Group) {
            selection.nodes.insert(b);
        }
        if matches!(self, Self::Bend) {
            selection.edges.insert(
                g.add_edge(Edge::between_nodes(a, b).with_route(EdgeRoute::workflow_bezier())),
            );
        }
        if matches!(self, Self::Label) {
            g.add_edge(
                Edge::between_nodes(a, b)
                    .with_label("name")
                    .with_route(EdgeRoute::Straight),
            );
        }
        let mut s = GraphStore::new(g);
        let mut e = CanvasEngine::new(animated());
        e.set_selection(&s, selection);
        let f = frame(&mut e, &s);
        let start = match self {
            Self::Drag => point(160., 140.),
            Self::Resize => {
                f.resize_handles()
                    .iter()
                    .find(|h| h.handle == ResizeHandle::BottomRight)
                    .unwrap()
                    .screen_pos
            }
            Self::Group => {
                f.group_resize_handles()
                    .iter()
                    .find(|h| h.handle == ResizeHandle::BottomRight)
                    .unwrap()
                    .screen_pos
            }
            Self::Wire => f.connect_handles()[1].screen_pos,
            Self::Armed => {
                e.begin_connect_from_node(&s, a, None);
                point(300., 140.)
            }
            Self::Marquee => point(60., 60.),
            Self::Lasso => {
                e.set_tool_mode(ToolMode::Lasso);
                point(60., 60.)
            }
            Self::Cut => {
                e.set_tool_mode(ToolMode::Cut);
                point(280., 280.)
            }
            Self::Bend => f.bend_handles()[0].screen_pos,
            Self::Label => {
                let l = f.edge_labels()[0];
                e.register_edge_label_bounds(l.edge, block(l.screen_pos));
                l.screen_pos
            }
        };
        if !matches!(self, Self::Armed) {
            down(&mut e, &mut s, start);
        }
        let pos = point(start.x + 45., start.y + 60.);
        hover(&mut e, &mut s, pos);
        (e, s, pos)
    }
    fn tip(self, p: InteractionPresentation) -> CanvasPoint {
        match self {
            Self::Drag => {
                assert!(!p.dragging_nodes.is_empty());
                p.drag_delta
            }
            Self::Resize => {
                let r = p.resizing_node.unwrap().rect;
                CanvasPoint::new(r.right(), r.bottom())
            }
            Self::Group => {
                let r = p.group_resize.unwrap().bounds;
                CanvasPoint::new(r.right(), r.bottom())
            }
            Self::Wire | Self::Armed => p.connection_preview.unwrap().cursor_canvas,
            Self::Marquee => {
                let r = p.marquee_rect.unwrap();
                CanvasPoint::new(r.right(), r.bottom())
            }
            Self::Lasso => *p.lasso_polygon.last().unwrap(),
            Self::Cut => *p.cut_polyline.last().unwrap(),
            Self::Bend => p.bending_edge.unwrap().route.center().unwrap(),
            Self::Label => p.dragging_edge_label.unwrap().canvas_pos,
        }
    }
}
#[test]
fn active_gestures_follow_camera_and_space_pan_without_repressing() {
    use Gesture::*;
    for gesture in [
        Drag, Resize, Group, Wire, Armed, Marquee, Lasso, Cut, Bend, Label,
    ] {
        let (mut e, mut s, pos) = gesture.start();
        let before = gesture.tip(e.presentation(&s));
        for input in [
            wheel(8., GesturePhase::None),
            pinch(1., 0., -10.),
            smooth_zoom(),
        ] {
            send(&mut e, &mut s, input);
            if e.is_camera_active() {
                e.tick(&s, 0.016);
            }
            let tip = gesture.tip(e.presentation(&s));
            let expected = before
                + (pos.to_canvas_point(e.viewport()).unwrap()
                    - pos.to_canvas_point(ViewportTransform::default()).unwrap());
            assert!(
                tip.distance_to(expected) < 0.1,
                "{gesture:?} {tip:?} expected {expected:?}"
            );
        }
        let old = e.viewport();
        let tip = gesture.tip(e.presentation(&s));
        assert_eq!(space(&mut e, &mut s, true).cursor, Some(CursorHint::Grab));
        let moved = point(pos.x + 45., pos.y + 35.);
        assert_eq!(
            hover(&mut e, &mut s, moved).cursor,
            Some(CursorHint::Grabbing)
        );
        assert_ne!(e.viewport(), old);
        assert!(
            gesture.tip(e.presentation(&s)).distance_to(tip) < 0.1,
            "{gesture:?}"
        );
        space(&mut e, &mut s, false);
        hover(&mut e, &mut s, point(moved.x + 20., moved.y + 20.));
        assert_ne!(tip, gesture.tip(e.presentation(&s)));
        space(&mut e, &mut s, true);
        let end = point(798., 400.);
        hover(&mut e, &mut s, end);
        let stopped = e.viewport();
        e.tick(&s, 0.05);
        assert_eq!(e.viewport(), stopped);
        send(&mut e, &mut s, CanvasInput::PointerUp(sample(end, 1.2)));
        assert_eq!(e.captured_button(), None);
        assert!(!e.is_camera_active() || matches!(gesture, Armed));
    }
}

#[test]
fn optical_handle_channels_interpolate_overlay_radius_and_fade_out() {
    for kind in ["resize", "group", "bend", "reconnect"] {
        let mut g: Graph = Graph::new();
        let a = g.add_node(card(100., 100.));
        let b = g.add_node(card(500., 100.));
        let edge = g.add_edge(Edge::between_nodes(a, b).with_route(EdgeRoute::workflow_bezier()));
        let mut s = GraphStore::new(g);
        let mut e = CanvasEngine::new(animated());
        let mut sel = Selection::default();
        if kind == "resize" || kind == "group" {
            sel.nodes.insert(a);
        } else {
            sel.edges.insert(edge);
        }
        if kind == "group" {
            sel.nodes.insert(b);
        }
        e.set_selection(&s, sel);
        let mut style = CanvasChromeStyle::gpui_defaults();
        style.handle_hover_scale = 1.6;
        let inspect = |f: &FramePlan| {
            let (pos, progress, base, hit) = match kind {
                "resize" => {
                    let h = f.resize_handles()[0];
                    (
                        h.screen_pos,
                        h.hover_progress,
                        style.resize_handle_radius,
                        HitTarget::Resize(a, h.handle),
                    )
                }
                "group" => {
                    let h = f.group_resize_handles()[0];
                    (
                        h.screen_pos,
                        h.hover_progress,
                        style.resize_handle_radius,
                        HitTarget::GroupResize(h.handle),
                    )
                }
                "bend" => {
                    let h = f.bend_handles()[0];
                    (
                        h.screen_pos,
                        h.hover_progress,
                        style.bend_handle_radius,
                        HitTarget::Bend(edge),
                    )
                }
                _ => {
                    let h = f.reconnect_knobs()[0];
                    (
                        h.screen_pos,
                        h.hover_progress,
                        style.reconnect_knob_radius,
                        HitTarget::Reconnect(edge, h.endpoint),
                    )
                }
            };
            let mut scene = InteractionOverlayScene::default();
            build_interaction_overlay_primitives(f, &style, &mut scene);
            let radius = scene
                .layer(OverlayLayer::Handles)
                .find_map(|p| match p {
                    OverlayPrimitive::Handle { target, radius, .. } if *target == hit => {
                        Some(*radius)
                    }
                    _ => None,
                })
                .unwrap();
            assert!((radius - base * (1. + 0.6 * progress)).abs() < 1e-5);

            (pos, progress)
        };
        let (pos, rest) = inspect(&frame(&mut e, &s));
        assert_eq!(rest, 0.);
        hover(&mut e, &mut s, pos);
        e.tick(&s, 0.016);
        let (_, enter) = inspect(&frame(&mut e, &s));
        assert!(enter > 0. && enter < 1., "{kind}");
        e.settle_animations();
        assert_eq!(inspect(&frame(&mut e, &s)).1, 1.);
        hover(&mut e, &mut s, point(700., 400.));
        e.tick(&s, 0.016);
        let (_, leave) = inspect(&frame(&mut e, &s));
        assert!(leave > 0. && leave < 1.);

        let mut cold = CanvasEngine::new(animated());
        cold.set_selection(&s, e.view().selection().clone());
        frame(&mut cold, &s);
        down(&mut cold, &mut s, pos);
        assert_eq!(inspect(&frame(&mut cold, &s)).1, 1., "pressed {kind}");
    }
}

#[test]
fn pending_handles_and_marquee_ignore_camera_motion() {
    for index in 0..4 {
        let (mut e, mut s, _) = setup(animated());
        let f = frame(&mut e, &s);
        let pos = [
            point(300., 300.),
            point(140., 140.),
            f.resize_handles()[0].screen_pos,
            f.connect_handles()[0].screen_pos,
        ][index];
        down(&mut e, &mut s, pos);
        let before = e.presentation(&s);
        send(&mut e, &mut s, wheel(130., GesturePhase::None));
        send(&mut e, &mut s, pinch(1.1, 0., 0.));
        let p = e.presentation(&s);
        assert!(
            p.dragging_nodes.is_empty() && p.marquee_rect.is_none() && p.resizing_node.is_none()
        );
        assert_eq!(
            p.connection_preview.map(|w| w.cursor_canvas),
            before.connection_preview.map(|w| w.cursor_canvas)
        );
    }
}

#[test]
fn armed_and_dragged_wires_snap_and_validate_under_a_stationary_pointer() {
    for gesture in [Gesture::Wire, Gesture::Armed] {
        let (mut e, s, _) = gesture.start();
        let mut s = s.with_connection_validator(|_, _, _, _| Err("blocked".into()));
        hover(&mut e, &mut s, point(400., 140.));
        let before = e.presentation(&s).connection_preview.unwrap();
        assert!(before.target.is_none());
        send(&mut e, &mut s, wheel(-100., GesturePhase::None));
        let after = e.presentation(&s).connection_preview.unwrap();
        assert_ne!(before.path, after.path);
        assert!(!after.target.unwrap().1.is_allowed());
        send(&mut e, &mut s, pinch(1., 100., 0.));
        assert!(
            e.presentation(&s)
                .connection_preview
                .unwrap()
                .target
                .is_none()
        );
    }
}

#[test]
fn pan_inertia_suppresses_hover_until_settled() {
    let (mut e, mut s, id) = setup(animated());
    let pan = |x, t| {
        let mut p = sample(point(x, 140.), t);
        p.button = PointerButton::Middle;
        p
    };
    hover(&mut e, &mut s, point(160., 140.));
    send(&mut e, &mut s, CanvasInput::PointerDown(pan(160., 0.)));
    for i in 1..=10 {
        send(
            &mut e,
            &mut s,
            CanvasInput::PointerMove(pan(160. + i as f32 * 8., i as f64 * 0.006)),
        );
        assert_eq!(e.presentation(&s).hovered_node, None);
    }
    send(&mut e, &mut s, CanvasInput::PointerUp(pan(240., 0.07)));
    assert!(e.is_camera_active());
    hover(&mut e, &mut s, point(240., 140.));
    assert_eq!(e.presentation(&s).hovered_node, None);
    e.settle_animations();
    hover(&mut e, &mut s, point(240., 140.));
    assert_eq!(e.presentation(&s).hovered_node, Some(id));
}

#[test]
fn custom_wire_policy_survives_read_only_zoom_ticks_and_modifiers() {
    let (mut e, s, _) = Gesture::Armed.start();
    let calls = std::rc::Rc::new(std::cell::Cell::new(0));
    let count = calls.clone();
    let mut s = s.with_connection_validator(move |_, _, _, _| {
        count.set(count.get() + 1);
        Err("blocked".into())
    });
    hover(&mut e, &mut s, point(535., 140.));
    calls.set(0);
    send(
        &mut e,
        &mut s,
        CanvasInput::ModifiersChanged(ModifiersState::default().with_shift(true)),
    );
    assert_eq!(calls.get(), 1);
    calls.set(0);
    send(&mut e, &mut s, smooth_zoom());
    e.tick(&s, 0.016);
    assert_eq!(calls.get(), 1);
    assert!(
        !e.presentation(&s)
            .connection_preview
            .unwrap()
            .target
            .unwrap()
            .1
            .is_allowed()
    );
}

#[test]
fn branch_preview_follows_zoom_and_mid_pan() {
    let mut g: Graph = Graph::new();
    let parent = g.add_node(card(100., 100.));
    let child = g.add_node(card(420., 100.).with_branch_parent(parent, 0));
    let mut s = GraphStore::new(g);
    let mut e = CanvasEngine::new(CanvasProfile::mindmap_derived());
    let mut selection = Selection::default();
    selection.structural_branches.insert(child);
    e.set_selection(&s, selection);
    let knob = frame(&mut e, &s).branch_reconnect_knobs()[0].1;
    down(&mut e, &mut s, knob);
    let pos = point(310., 270.);
    hover(&mut e, &mut s, pos);
    send(&mut e, &mut s, pinch(1.25, 10., 10.));
    let world = pos.to_canvas_point(e.viewport()).unwrap();
    assert_eq!(e.presentation(&s).branch_reconnect, Some((child, world)));
    space(&mut e, &mut s, true);
    hover(&mut e, &mut s, point(360., 320.));
    assert_eq!(e.presentation(&s).branch_reconnect, Some((child, world)));
    send(
        &mut e,
        &mut s,
        CanvasInput::KeyBinding(KeyBinding::Action(CanvasKeyAction::Escape)),
    );
    assert_eq!(e.captured_button(), None);
    assert!(!e.is_camera_active());
    assert_eq!(e.presentation(&s).branch_reconnect, None);
}

#[test]
fn programmatic_wire_without_prior_pointer_does_not_jump_or_lose_capture_state() {
    let (mut e, mut s, id) = setup(animated());
    frame(&mut e, &s);
    e.begin_connect_from_node(&s, id, None);
    space(&mut e, &mut s, true);
    let before = e.viewport();
    let pos = point(420., 380.);
    down(&mut e, &mut s, pos);
    hover(&mut e, &mut s, pos);
    assert_eq!(e.viewport(), before);
    assert!(e.is_connecting());
    hover(&mut e, &mut s, point(430., 385.));
    assert_eq!(e.viewport().pan, CanvasPoint::new(10., 5.));
    space(&mut e, &mut s, false);
    assert!(e.is_connecting());
    assert_eq!(e.captured_button(), None);
    e.cancel_active_gesture();
    assert!(!e.is_camera_active());
}

#[test]
fn space_pan_release_commits_once_and_cancellation_clears_capture() {
    for end in [
        CanvasInput::PointerUp(sample(point(235., 220.), 1.1)),
        CanvasInput::PointerCancel,
        CanvasInput::WindowBlur,
        CanvasInput::FocusLost,
        CanvasInput::KeyBinding(KeyBinding::Action(CanvasKeyAction::Escape)),
    ] {
        let (mut e, mut s, _) = Gesture::Drag.start();
        space(&mut e, &mut s, true);
        hover(&mut e, &mut s, point(235., 220.));
        let commit = matches!(end, CanvasInput::PointerUp(_));
        let fx = send(&mut e, &mut s, end);
        assert_eq!(fx.committed_receipts().count(), usize::from(commit));
        assert_eq!(fx.capture, PointerCaptureEffect::Release);
        assert!(!matches!(
            fx.cursor,
            Some(CursorHint::Grab | CursorHint::Grabbing)
        ));
        assert!(!e.is_camera_active());
        assert!(e.presentation(&s).dragging_nodes.is_empty());
    }
}

#[test]
fn detent_resets_at_stream_boundaries_and_does_not_intercept_fit() {
    let (mut e, mut s, _) = setup(animated());
    e.set_zoom_detent(Some(ZoomDetent::hundred_percent()));
    for phase in [GesturePhase::End, GesturePhase::Cancel] {
        send(&mut e, &mut s, pinch(1.05, 0., 0.));
        send(
            &mut e,
            &mut s,
            CanvasInput::Pinch(PinchSample::new(point(150., 150.), 1., SIZE).with_phase(phase)),
        );
        send(&mut e, &mut s, pinch(1.05, 0., 0.));
        assert_eq!(e.viewport().zoom, 1.);
        e.set_viewport(ViewportTransform::default());
    }
    let mut control = CanvasEngine::new(animated());
    assert!(control.fit_view(&s, SIZE, 0., None));
    assert!(e.fit_view(&s, SIZE, 0., None));
    assert_eq!(e.viewport(), control.viewport());
}

#[test]
fn original_gesture_phase_discriminants_are_stable() {
    use GesturePhase::*;
    assert_eq!(
        [None, Start, Update, Momentum, End, Cancel].map(|v| v as usize),
        [0, 1, 2, 3, 4, 5]
    );
}

mod shadowed_prelude {
    use std::io::Result;
    #[allow(dead_code)]
    type String = ();
    #[allow(dead_code)]
    type Option = ();
    #[allow(dead_code)]
    type Vec = ();
    struct Host(jellyflow::GraphStore);
    jellyflow::delegate_graph_source!(impl for Host => |host| &host.0;);
    jellyflow::delegate_graph_command_target!(impl for Host => |host| &mut host.0;);

    #[test]
    fn both_delegates_ignore_local_type_aliases() -> Result<()> {
        use jellyflow::{GraphCommandTarget, GraphSource};
        let mut host = Host(jellyflow::GraphStore::new(jellyflow::Graph::new()));
        assert_eq!(host.node_count(), 0);
        assert!(!host.undo());
        Ok(())
    }
}

#[test]
fn pending_region_uses_threshold_modifiers_and_press_selection() {
    for tool in [ToolMode::Select, ToolMode::Lasso] {
        for add in [true, false] {
            for notify in [true, false] {
                let mut g: Graph = Graph::new();
                let a = g.add_node(card(100., 100.));
                let b = g.add_node(card(460., 100.));
                let mut s = GraphStore::new(g);
                let mut e = CanvasEngine::new(profile());
                e.set_tool_mode(tool);
                e.select_node(&s, Some(b));
                frame(&mut e, &s);
                let mut press = sample(point(60., 60.), 0.);
                press.modifiers.shift = !add;
                send(&mut e, &mut s, CanvasInput::PointerDown(press));
                let mods = ModifiersState::default().with_shift(add);
                if notify {
                    send(&mut e, &mut s, CanvasInput::ModifiersChanged(mods));
                    let p = e.presentation(&s);
                    assert!(p.marquee_rect.is_none() && p.lasso_polygon.is_empty());
                    assert!(e.view().selection().nodes.contains(&b));
                }
                let mut last = press;
                for pos in [point(260., 60.), point(260., 220.), point(60., 220.)] {
                    last = sample(pos, 1.);
                    last.modifiers = mods;
                    send(&mut e, &mut s, CanvasInput::PointerMove(last));
                    if tool == ToolMode::Select && pos.y == 220. {
                        break;
                    }
                }
                send(&mut e, &mut s, CanvasInput::PointerUp(last));
                assert!(e.view().selection().nodes.contains(&a));
                assert_eq!(
                    e.view().selection().nodes.contains(&b),
                    add,
                    "{tool:?}, notify {notify}"
                );
            }
        }
    }
}

fn bounded_profile() -> CanvasProfile {
    let mut p = animated();
    p.camera.constraints = ViewportConstraints::with_world_extent(CanvasRect::new(
        CanvasPoint::default(),
        CanvasSize::new(1200., 1000.),
    ));
    p.motion = p.motion.with_overscroll_resistance(0.5);
    p
}

#[test]
fn space_up_commits_the_final_displayed_transform_before_return() {
    for reduce in [true, false] {
        for gesture in [Gesture::Drag, Gesture::Marquee, Gesture::Wire] {
            let mut g: Graph = Graph::new();
            let a = g.add_node(card(100., 100.));
            let b = g.add_node(card(500., 100.));
            let mut s = GraphStore::new(g);
            let mut e = CanvasEngine::new(bounded_profile());
            e.set_reduce_motion(reduce);
            e.select_node(&s, Some(a));
            let f = frame(&mut e, &s);
            let (start, anchor) = match gesture {
                Gesture::Drag => (point(160., 140.), point(250., 200.)),
                Gesture::Marquee => (point(60., 60.), point(400., 210.)),
                Gesture::Wire => (f.connect_handles()[1].screen_pos, point(535., 140.)),
                _ => unreachable!(),
            };
            down(&mut e, &mut s, start);
            hover(&mut e, &mut s, anchor);
            space(&mut e, &mut s, true);
            hover(&mut e, &mut s, point(anchor.x + 40., anchor.y));
            let end = point(anchor.x + 120., anchor.y);
            // At 50% resistance 120 px beyond the wall displays 40 px of pan.
            let mut preview = e.clone();
            hover(&mut preview, &mut s, end);
            let displayed = preview.viewport();
            assert_eq!(displayed.pan, CanvasPoint::new(40., 0.));
            let fx = send(&mut e, &mut s, CanvasInput::PointerUp(sample(end, 2.)));
            assert!(fx.events.iter().any(
                |ev| matches!(ev,CanvasEvent::ViewportChanged{viewport,..} if *viewport==displayed)
            ));
            assert_eq!(e.viewport().pan.x, if reduce { 0. } else { 40. });
            assert_eq!(e.captured_button(), None);
            match gesture {
                Gesture::Drag => assert_eq!(
                    s.graph().nodes[&a].pos,
                    CanvasPoint::new(100., 100.) + preview.presentation(&s).drag_delta
                ),
                Gesture::Marquee => {
                    assert_eq!(e.view().selection(), preview.view().selection());
                    assert!(e.view().selection().nodes.contains(&a));
                    assert!(!e.view().selection().nodes.contains(&b));
                }
                Gesture::Wire => {
                    let (target, decision) = preview
                        .presentation(&s)
                        .connection_preview
                        .unwrap()
                        .target
                        .unwrap();
                    assert!(decision.is_allowed());
                    assert_eq!(target.node, b);
                    let edge = s.graph().edges.values().next().unwrap();
                    assert_eq!(edge.source, a);
                    assert_eq!(
                        ConnectionEndpoint::new(edge.target, edge.target_anchor),
                        target
                    );
                }
                _ => unreachable!(),
            }
            if matches!(gesture, Gesture::Marquee) {
                assert!(!s.can_undo());
            } else {
                assert_eq!(fx.committed_receipts().count(), 1);
                assert!(s.undo());
                assert_eq!(s.graph().nodes[&a].pos, CanvasPoint::new(100., 100.));
                assert!(s.graph().edges.is_empty() && !s.can_undo());
            }
        }
    }
}

#[test]
fn instant_shortcuts_and_source_less_camera_changes_reproject_live_gestures() {
    for gesture in [Gesture::Marquee, Gesture::Wire] {
        for action in [
            "zoom",
            "fit",
            "set",
            "settle",
            "system",
            "host",
            "constraints",
        ] {
            let (mut e, mut s, pos) = gesture.start();
            let pos = if matches!(gesture, Gesture::Marquee) {
                let pos = point(85., 85.);
                hover(&mut e, &mut s, pos);
                assert!(e.view().selection().nodes.is_empty());
                pos
            } else {
                pos
            };
            let before = e.viewport();
            let target = ViewportTransform::new(CanvasPoint::new(-120., -80.), 1.).unwrap();
            let fx = match action {
                "zoom" | "fit" => {
                    e.set_motion_profile(MotionProfile::instant());
                    let key = if action == "zoom" {
                        HostShortcut::ZoomIn
                    } else {
                        HostShortcut::FitView
                    };
                    send(
                        &mut e,
                        &mut s,
                        CanvasInput::KeyBinding(KeyBinding::Shortcut(key)),
                    )
                }
                "set" => {
                    e.set_viewport(target);
                    e.sync(&s);
                    e.take_pending_effects()
                }
                "constraints" => {
                    e.set_camera_constraints(ViewportConstraints::with_world_extent(
                        CanvasRect::new(CanvasPoint::new(120., 80.), CanvasSize::new(1200., 1000.)),
                    ));
                    send(
                        &mut e,
                        &mut s,
                        CanvasInput::ModifiersChanged(Default::default()),
                    )
                }
                _ => {
                    e.animate_viewport_to(target, ViewportTransition::FAST);
                    match action {
                        "settle" => {
                            e.settle_animations();
                            frame(&mut e, &s);
                            e.take_pending_effects()
                        }
                        "system" => {
                            e.set_reduce_motion(true);
                            e.tick(&s, 0.)
                        }
                        _ => {
                            e.set_host_reduce_motion(true);
                            e.tick(&s, 0.)
                        }
                    }
                }
            };
            assert_ne!(e.viewport(), before, "{action}");
            let expected = pos.to_canvas_point(e.viewport()).unwrap();
            let presentation = e.presentation(&s);
            if matches!(gesture, Gesture::Marquee) {
                let rect = presentation.marquee_rect.unwrap();
                assert_eq!(
                    rect,
                    CanvasRect::from_points(CanvasPoint::new(60., 60.), expected).unwrap()
                );
                let selected = !e.view().selection().nodes.is_empty();
                assert_eq!(changed(&fx), usize::from(selected), "{action}");
                if action != "fit" {
                    assert!(selected, "{action}");
                }
                assert_eq!(changed(&e.take_pending_effects()), 0);
            } else {
                assert_eq!(gesture.tip(presentation), expected, "{action}");
            }
        }
    }
}

#[test]
fn camera_hover_recovers_without_another_pointer_move() {
    for action in ["wheel", "natural", "forced", "disable"] {
        let (mut e, mut s, id) = setup(animated());
        e.set_suppress_hover_during_camera_motion(true);
        frame(&mut e, &s);
        hover(&mut e, &mut s, point(160., 140.));
        assert_eq!(e.presentation(&s).hovered_node, Some(id));
        if action == "wheel" {
            e.set_viewport_settle_delay_secs(0.1);
            send(&mut e, &mut s, wheel(4., GesturePhase::None));
            assert_eq!(e.presentation(&s).hovered_node, None);
            e.on_viewport_settle_timer_elapsed();
        } else {
            e.animate_viewport_to(
                ViewportTransform::new(CanvasPoint::new(8., 0.), 1.).unwrap(),
                ViewportTransition::FAST,
            );
            e.tick(&s, 0.016);
            assert_eq!(e.presentation(&s).hovered_node, None);
            match action {
                "natural" => {
                    for _ in 0..60 {
                        e.tick(&s, 0.016);
                    }
                }
                "forced" => {
                    e.settle_animations();
                }
                _ => {
                    e.set_suppress_hover_during_camera_motion(false);
                }
            }
        }
        assert_eq!(
            frame(&mut e, &s).presentation.hovered_node,
            Some(id),
            "{action}"
        );
    }
}

#[test]
fn precision_stream_holds_hover_suppression_only_for_canvas_owner() {
    for blocked in [false, true] {
        let (mut e, mut s, id) = setup(animated());
        frame(&mut e, &s);
        let pos = point(160., 140.);
        hover(&mut e, &mut s, pos);
        let mut ctx = InputContext::default();
        ctx.over_occluder = blocked;
        for phase in [
            GesturePhase::Start,
            GesturePhase::Update,
            GesturePhase::Update,
        ] {
            let wheel_fx = e.dispatch(&mut s, wheel(2., phase), ctx);
            assert_eq!(e.presentation(&s).hovered_node, None);
            if blocked {
                assert!(
                    wheel_fx
                        .events
                        .iter()
                        .any(|ev| matches!(ev, CanvasEvent::HoverChanged { node: None, .. }))
                );
            }
            // A fresh unobscured sample re-enters only when the canvas does not own the stream.
            let fx = hover(&mut e, &mut s, pos);
            assert_eq!(
                fx.events
                    .iter()
                    .filter(|ev| matches!(ev, CanvasEvent::HoverChanged { .. }))
                    .count(),
                usize::from(blocked)
            );
            assert_eq!(e.presentation(&s).hovered_node, blocked.then_some(id));
        }
        send(&mut e, &mut s, wheel(0., GesturePhase::End));
        assert_eq!(e.presentation(&s).hovered_node, Some(id));
    }
}

#[test]
fn interrupted_return_constrains_document_external_drag_and_preview() {
    for interrupt in ["document", "external", "preview"] {
        let (mut e, mut s, _) = setup(bounded_profile());
        frame(&mut e, &s);
        send(&mut e, &mut s, wheel(100., GesturePhase::Start));
        send(&mut e, &mut s, wheel(0., GesturePhase::End));
        e.tick(&s, 0.01);
        assert!(e.is_camera_active() && e.viewport().pan.x > 0.);
        let mut fx = match interrupt {
            "document" => {
                s = GraphStore::new(Graph::new());
                e.sync(&s);
                e.take_pending_effects()
            }
            "external" => send(
                &mut e,
                &mut s,
                CanvasInput::ExternalDrag(ExternalDragInput::Enter {
                    payload_id: "card".into(),
                    sample: sample(point(350., 300.), 1.),
                }),
            ),
            _ => {
                assert!(e.begin_camera_preview());
                e.take_pending_effects()
            }
        };
        if interrupt != "document" {
            fx.merge(e.tick(&s, 0.016));
            fx.merge(e.take_pending_effects());
            let camera_events: Vec<_> = fx
                .events
                .iter()
                .filter(|ev| {
                    matches!(
                        ev,
                        CanvasEvent::ViewportChanged { .. } | CanvasEvent::ViewportSettled(_)
                    )
                })
                .collect();
            assert!(
                matches!(camera_events.as_slice(), [CanvasEvent::ViewportChanged { viewport, .. }, CanvasEvent::ViewportSettled(settled)] if *viewport == e.viewport() && settled.viewport == e.viewport()),
                "{interrupt}: {camera_events:?}"
            );
        }
        assert_eq!(e.viewport(), ViewportTransform::default(), "{interrupt}");
        assert!(!e.is_camera_active());
        assert!(e.pending_viewport_settle_wake().is_none());
        e.tick(&s, 0.016);
        assert_eq!(e.viewport(), ViewportTransform::default());
    }
}

#[test]
fn edge_auto_pan_waits_for_return_and_smoothed_zoom() {
    for spring in [true, false] {
        let (mut e, mut s, id) = setup(if spring {
            bounded_profile()
        } else {
            animated()
        });
        frame(&mut e, &s);
        e.begin_connect_from_node(&s, id, None);
        if spring {
            hover(&mut e, &mut s, point(700., 300.));
            space(&mut e, &mut s, true);
            hover(&mut e, &mut s, point(795., 300.));
            space(&mut e, &mut s, false);
            let peak = e.viewport().pan.x;
            assert!(peak > 0.);
            e.tick(&s, 0.016);
            assert!(e.viewport().pan.x > 0. && e.viewport().pan.x < peak);
            for _ in 0..40 {
                if e.viewport().pan.x == 0. {
                    break;
                }
                e.tick(&s, 0.016);
            }
            assert_eq!(e.viewport().pan.x, 0.);
        } else {
            hover(&mut e, &mut s, point(795., 300.));
            assert!(e.tick_breakdown().drag_auto_pan);
            send(&mut e, &mut s, smooth_zoom());
            let goal = e.viewport_destination().zoom;
            assert!(goal > 1.);
            for _ in 0..60 {
                e.tick(&s, 0.016);
            }
            assert_eq!(e.viewport().zoom, goal);
            assert!(e.tick_breakdown().drag_auto_pan);
        }
    }
}

#[test]
fn branch_stays_dragged_on_return_to_press_point() {
    for release_space in [true, false] {
        let mut g: Graph = Graph::new();
        let a = g.add_node(card(100., 100.));
        let b = g.add_node(card(420., 100.).with_branch_parent(a, 0));
        let c = g.add_node(card(300., 300.));
        let mut s = GraphStore::new(g);
        let mut e = CanvasEngine::new(CanvasProfile::mindmap_derived());
        let mut selection = Selection::default();
        selection.structural_branches.insert(b);
        e.set_selection(&s, selection);
        let knob = frame(&mut e, &s).branch_reconnect_knobs()[0].1;
        down(&mut e, &mut s, knob);
        hover(&mut e, &mut s, point(360., 340.));
        space(&mut e, &mut s, true);
        hover(&mut e, &mut s, knob);
        if release_space {
            space(&mut e, &mut s, false);
        }
        assert_eq!(
            e.presentation(&s).branch_reconnect,
            Some((b, CanvasPoint::new(360., 340.)))
        );
        let fx = send(&mut e, &mut s, CanvasInput::PointerUp(sample(knob, 2.)));
        assert_eq!(fx.committed_receipts().count(), 1);
        assert_eq!(s.graph().nodes[&b].branch_parent, Some(c));
        assert!(s.undo());
        assert_eq!(s.graph().nodes[&b].branch_parent, Some(a));
    }
}

#[test]
fn click_armed_pan_reanchors_on_pointer_reentry() {
    let (mut e, mut s, _) = Gesture::Armed.start();
    space(&mut e, &mut s, true);
    hover(&mut e, &mut s, point(750., 220.));
    let before = e.viewport();
    send(&mut e, &mut s, CanvasInput::PointerLeave);
    hover(&mut e, &mut s, point(10., 220.));
    assert_eq!(e.viewport(), before);
    assert!(e.is_connecting());
    hover(&mut e, &mut s, point(25., 220.));
    assert_eq!(e.viewport().pan.x, before.pan.x + 15.);
}

#[test]
fn camera_and_modifiers_use_displayed_port_lod_hysteresis() {
    let mut g: Graph = Graph::new();
    let a = g.add_node(card(100., 100.));
    let b = g.add_node(card(400., 100.));
    let out = g.add_port(Port::new(a, "out", PortDirection::Out));
    let input = g.add_port(Port::new(b, "in", PortDirection::In));
    let mut s = GraphStore::new(g);
    let mut p = profile();
    p.scene.overview_zoom = Some(0.5);
    p.scene.lod_hysteresis = 0.05;
    let mut e = CanvasEngine::new(p);
    e.set_viewport(ViewportTransform::new(CanvasPoint::default(), 0.45).unwrap());
    frame(&mut e, &s);
    assert_eq!(e.lod(), NodeLod::Overview);
    e.begin_connect_from_port(&s, out);
    let pos = point(208., 72.8);
    hover(&mut e, &mut s, pos);
    let port = |e: &CanvasEngine, s: &GraphStore| {
        e.presentation(s)
            .connection_preview
            .unwrap()
            .target
            .and_then(|(ep, _)| ep.anchor.port_id())
    };
    send(&mut e, &mut s, pinch(0.52 / 0.45, 0., 0.));
    assert_eq!(port(&e, &s), None);
    send(
        &mut e,
        &mut s,
        CanvasInput::ModifiersChanged(ModifiersState::default().with_shift(true)),
    );
    assert_eq!(port(&e, &s), None);
    let f = frame(&mut e, &s);
    assert_eq!(e.lod(), NodeLod::Overview);
    assert_ne!(f.hit_plan.pick(e.view(), &s, pos), HitTarget::Port(input));
    e.set_node_lod_override(b, Some(NodeLod::Full));
    send(
        &mut e,
        &mut s,
        CanvasInput::ModifiersChanged(Default::default()),
    );
    assert_eq!(port(&e, &s), Some(input));
}

#[test]
fn captured_release_outside_cannot_move_programmatic_wire() {
    for use_port in [false, true] {
        let mut g: Graph = Graph::new();
        let a = g.add_node(card(100., 100.));
        let out = g.add_port(Port::new(a, "out", PortDirection::Out));
        let mut s = GraphStore::new(g);
        let mut e = CanvasEngine::new(animated());
        frame(&mut e, &s);
        down(&mut e, &mut s, point(280., 280.));
        hover(&mut e, &mut s, point(350., 300.));
        send(
            &mut e,
            &mut s,
            CanvasInput::PointerUp(sample(point(910., 310.), 2.)),
        );
        assert!(e.hovered_canvas_point().is_some());
        if use_port {
            e.begin_connect_from_port(&s, out);
        } else {
            e.begin_connect_from_node(&s, a, None);
        }
        let fallback = Gesture::Armed.tip(e.presentation(&s));
        assert_eq!(
            fallback,
            CanvasPoint::new(if use_port { 220. } else { 160. }, 140.)
        );
        send(&mut e, &mut s, wheel(12., GesturePhase::None));
        assert_eq!(Gesture::Armed.tip(e.presentation(&s)), fallback);
        assert!(e.hovered_canvas_point().is_none());
    }
}

#[test]
fn body_cursor_obeys_press_ownership_and_live_disable() {
    let (mut e, mut s, _) = setup(profile());
    e.set_node_body_connect_modifier(NodeBodyConnectModifier::Alt);
    frame(&mut e, &s);
    let mut pointer = sample(point(160., 140.), 1.);
    pointer.modifiers.alt = true;
    for (child, allow) in [(true, true), (false, false), (false, true)] {
        let mut ctx = InputContext::default();
        ctx.over_interactive_child = child;
        ctx.allow_drag = allow;
        let fx = e.dispatch(&mut s, CanvasInput::PointerMove(pointer), ctx);
        assert_eq!(fx.cursor == Some(CursorHint::Crosshair), allow && !child);
    }
    e.set_node_body_connect_modifier(NodeBodyConnectModifier::Disabled);
    assert_ne!(e.take_pending_effects().cursor, Some(CursorHint::Crosshair));
}

#[test]
fn group_handle_fade_and_cursor_belong_to_the_selected_nodes() {
    let mut g: Graph = Graph::new();
    let ids = [(100., 100.), (350., 100.), (100., 300.), (350., 300.)]
        .map(|(x, y)| g.add_node(card(x, y)));
    let mut s = GraphStore::new(g);
    let mut e = CanvasEngine::new(animated());
    let select = |e: &mut CanvasEngine, s: &GraphStore, nodes: &[NodeId]| {
        let mut sel = Selection::default();
        sel.nodes.extend(nodes.iter().copied());
        e.set_selection(s, sel);
    };
    let se = |f: FramePlan| {
        *f.group_resize_handles()
            .iter()
            .find(|h| h.handle == ResizeHandle::BottomRight)
            .unwrap()
    };
    select(&mut e, &s, &ids[..2]);
    let pos = se(frame(&mut e, &s)).screen_pos;
    let resize = hover(&mut e, &mut s, pos).cursor;
    e.tick(&s, 0.03);
    assert!(se(frame(&mut e, &s)).hover_progress > 0.);
    select(&mut e, &s, &ids[2..]);
    assert_ne!(e.take_pending_effects().cursor, resize);
    assert_eq!(se(frame(&mut e, &s)).hover_progress, 0.);
}

#[test]
fn grabbing_a_returning_camera_transfers_release_to_the_new_pan() {
    let (mut e, mut s, _) = setup(bounded_profile());
    e.set_tool_mode(ToolMode::Hand);
    frame(&mut e, &s);
    let pos = point(350., 300.);
    down(&mut e, &mut s, point(250., 300.));
    hover(&mut e, &mut s, pos);
    send(&mut e, &mut s, CanvasInput::PointerUp(sample(pos, 1.1)));
    e.tick(&s, 0.016);
    let before = e.viewport();
    assert!(before.pan.x > 0.);
    down(&mut e, &mut s, pos);
    assert_eq!(e.viewport(), before);
    send(&mut e, &mut s, CanvasInput::PointerUp(sample(pos, 2.)));
    assert!(e.is_camera_active());
    for _ in 0..60 {
        e.tick(&s, 0.016);
    }
    assert_eq!(e.viewport(), ViewportTransform::default());
}

fn assert_camera_returns(e: &mut CanvasEngine, s: &GraphStore) {
    assert!(e.viewport().pan.x > 0. && e.is_camera_active());
    for _ in 0..60 {
        e.tick(s, 0.016);
    }
    assert_eq!(e.viewport(), ViewportTransform::default());
    assert!(!e.is_camera_active());
}

#[test]
fn hand_pan_regrab_moves_and_releases_before_the_next_tick() {
    let (mut e, mut s, _) = setup(bounded_profile());
    e.set_tool_mode(ToolMode::Hand);
    frame(&mut e, &s);
    for x in [250., 350.] {
        let start = point(x, 300.);
        let end = point(x + 100., 300.);
        down(&mut e, &mut s, start);
        assert!(!e.tick_breakdown().viewport_animation);
        hover(&mut e, &mut s, end);
        send(&mut e, &mut s, CanvasInput::PointerUp(sample(end, 1.1)));
        assert!(e.tick_breakdown().viewport_animation);
        if x == 250. {
            e.tick(&s, 0.016);
            assert!(e.viewport().pan.x > 0.);
        }
    }
    assert_camera_returns(&mut e, &s);
}

fn overscrolled_wire() -> (CanvasEngine, GraphStore) {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(card(100., 100.));
    graph.add_node(card(500., 100.));
    let mut s = GraphStore::new(graph);
    let mut e = CanvasEngine::new(bounded_profile());
    frame(&mut e, &s);
    e.begin_connect_from_node(&s, a, None);
    hover(&mut e, &mut s, point(300., 300.));
    space(&mut e, &mut s, true);
    hover(&mut e, &mut s, point(680., 300.));
    assert!(e.viewport().pan.x > 40. && e.is_connecting());
    (e, s)
}

#[test]
fn click_armed_drop_uses_the_displayed_return_transform() {
    let (mut e, mut s) = overscrolled_wire();
    space(&mut e, &mut s, false);
    e.tick(&s, 0.008);
    assert!(e.tick_breakdown().viewport_animation);
    let pos = point(505., 140.);
    let displayed = pos.to_canvas_point(e.viewport()).unwrap();
    assert!(displayed.x < 470.);
    let fx = down(&mut e, &mut s, pos);
    assert!(fx.events.iter().any(|ev| matches!(ev, CanvasEvent::WireDropped(w) if w.canvas_pos == displayed && w.view_pos == pos)));
    assert!(s.graph().edges.is_empty() && !e.is_connecting());
    assert_camera_returns(&mut e, &s);
}

#[test]
fn runtime_space_pan_interruptions_return_the_armed_wire_to_bounds() {
    for editing in [false, true] {
        let (mut e, mut s) = overscrolled_wire();
        if editing {
            e.set_external_text_editing(true);
        } else {
            let mut bindings = e.profile().bindings;
            bindings.space_left_pan = false;
            assert!(e.set_input_bindings(bindings));
        }
        assert!(e.wake_demand().motion.viewport_animation);
        space(&mut e, &mut s, false);
        assert_camera_returns(&mut e, &s);
        assert_eq!(
            Gesture::Armed.tip(e.presentation(&s)),
            CanvasPoint::new(680., 300.)
        );
    }
}

#[test]
fn pending_camera_sync_honors_explicit_connection_validation() {
    struct Host(GraphStore);
    delegate_graph_source!(impl for Host => |h| &h.0;);
    delegate_graph_command_target!(impl for Host => |h| &mut h.0;
        overrides {
            fn validate_custom_connection(&self, _: ConnectionEndpoint, _: ConnectionEndpoint, _: EdgeKind) -> Result<(), String> {
                Err("blocked".into())
            }
        }
    );
    for path in ["handler", "dispatch_tick", "dispatch", "source"] {
        let (mut e, mut s, _) = Gesture::Armed.start();
        hover(&mut e, &mut s, point(400., 140.));
        let mut host = Host(s);
        e.set_viewport(ViewportTransform::new(CanvasPoint::new(-135., 0.), 1.).unwrap());
        match path {
            "handler" => {
                e.tick_with_handlers(
                    &host,
                    0.016,
                    Some(&|a, b, k| host.validate_custom_connection(a, b, k)),
                    |_, _, _, _| None,
                );
            }
            "dispatch_tick" => {
                e.dispatch(
                    &mut host,
                    CanvasInput::Tick { dt_secs: 0.016 },
                    Default::default(),
                );
            }
            "dispatch" => {
                e.dispatch(&mut host, wheel(0., GesturePhase::None), Default::default());
            }
            _ => {
                e.tick(&host, 0.016);
            }
        }
        let (_, decision) = e
            .presentation(&host)
            .connection_preview
            .unwrap()
            .target
            .unwrap();
        assert_eq!(decision.is_allowed(), path == "source", "{path}");
    }
}

#[test]
fn branch_knob_release_alone_crosses_the_reparent_threshold() {
    let mut g: Graph = Graph::new();
    let parent = g.add_node(card(100., 100.));
    let child = g.add_node(card(420., 100.).with_branch_parent(parent, 0));
    let other = g.add_node(card(300., 300.));
    let mut s = GraphStore::new(g);
    let mut e = CanvasEngine::new(CanvasProfile::mindmap_derived());
    let mut selection = Selection::default();
    selection.structural_branches.insert(child);
    e.set_selection(&s, selection);
    let knob = frame(&mut e, &s).branch_reconnect_knobs()[0].1;
    down(&mut e, &mut s, knob);
    let fx = send(
        &mut e,
        &mut s,
        CanvasInput::PointerUp(sample(point(360., 340.), 1.)),
    );
    assert_eq!(fx.committed_receipts().count(), 1);
    assert_eq!(s.graph().nodes[&child].branch_parent, Some(other));
}

#[test]
fn direct_viewport_change_rehits_a_stationary_pointer() {
    let mut g: Graph = Graph::new();
    let a = g.add_node(card(100., 100.));
    let b = g.add_node(card(400., 100.));
    let mut s = GraphStore::new(g);
    let mut e = CanvasEngine::new(profile());
    frame(&mut e, &s);
    hover(&mut e, &mut s, point(160., 140.));
    assert_eq!(e.presentation(&s).hovered_node, Some(a));
    e.set_viewport(ViewportTransform::new(CanvasPoint::new(-300., 0.), 1.).unwrap());
    e.sync(&s);
    assert_eq!(e.presentation(&s).hovered_node, Some(b));
}

#[test]
fn blocked_wheel_cannot_restore_hover_after_settle() {
    let (mut e, mut s, id) = setup(animated());
    frame(&mut e, &s);
    hover(&mut e, &mut s, point(160., 140.));
    assert_eq!(e.presentation(&s).hovered_node, Some(id));
    e.set_viewport_settle_delay_secs(0.1);
    send(&mut e, &mut s, wheel(4., GesturePhase::None));
    assert_eq!(e.presentation(&s).hovered_node, None);
    e.on_viewport_settle_timer_elapsed();
    let mut ctx = InputContext::default();
    ctx.over_occluder = true;
    let fx = e.dispatch(&mut s, wheel(4., GesturePhase::None), ctx);
    assert_eq!(e.presentation(&s).hovered_node, None);
    assert!(
        !fx.events
            .iter()
            .any(|ev| matches!(ev, CanvasEvent::HoverChanged { .. }))
    );
}

#[test]
fn passive_camera_hover_leaves_dirty_routes_for_the_frame_budget() {
    let mut g: Graph = Graph::new();
    let a = g.add_node(card(100., 100.));
    let b = g.add_node(card(400., 100.));
    let edge = g.add_edge(Edge::between_nodes(a, b));
    let mut s = GraphStore::new(g);
    let mut p = animated();
    p.frame_budget.max_dirty_routes_per_frame = Some(0);
    let mut e = CanvasEngine::new(p);
    e.set_suppress_hover_during_camera_motion(false);
    frame(&mut e, &s);
    hover(&mut e, &mut s, point(160., 140.));
    assert!(e.view().edge_route(edge).is_none());
    e.animate_viewport_to(
        ViewportTransform::new(CanvasPoint::new(20., 0.), 1.).unwrap(),
        ViewportTransition::FAST,
    );
    for _ in 0..5 {
        e.tick(&s, 0.008);
        assert!(e.is_camera_active());
        assert!(e.view().edge_route(edge).is_none());
        let f = frame(&mut e, &s);
        assert_eq!(f.stats.dirty_edges_resolved, 0);
        assert_eq!(f.presentation.hovered_node, Some(a));
        assert!(e.tick_breakdown().deferred_routes);
    }
    e.set_frame_budget_policy(FrameBudgetPolicy::default());
    frame(&mut e, &s);
    assert!(e.view().edge_route(edge).is_some());
}

#[test]
fn formal_frame_replaces_a_cloned_deferred_handle_plan() {
    let (mut e, mut s, id) = setup(profile());
    e.set_show_node_connect_handles(false);
    e.set_resize_handle_style(ResizeHandleStyle::EightHandles);
    hover(&mut e, &mut s, point(350., 300.));
    let mut f = FramePlan::default();
    f.hit_plan = e.hit_plan().unwrap().clone();
    let pos = point(125., 97.);
    assert_eq!(f.hit_plan.pick(e.view(), &s, pos), HitTarget::Background);
    e.set_resize_handle_style(ResizeHandleStyle::EdgeHitOnly);
    let mut mount = e.begin_frame(&s, SIZE);
    assert_eq!(
        e.finish_frame_into(&s, &mut mount, &[], &mut f),
        FinishFrameStatus::Accepted
    );
    assert!(f.resize_handles().is_empty());
    assert_eq!(
        f.hit_plan.pick(e.view(), &s, pos),
        HitTarget::Resize(id, ResizeHandle::Top)
    );
}

#[test]
fn rejected_down_revokes_body_connect_without_pointer_motion() {
    let (mut e, mut s, _) = setup(profile());
    e.set_node_body_connect_modifier(NodeBodyConnectModifier::Alt);
    frame(&mut e, &s);
    let mut pointer = sample(point(160., 140.), 1.);
    pointer.modifiers.alt = true;
    for child in [false, true] {
        assert_eq!(
            send(&mut e, &mut s, CanvasInput::PointerMove(pointer)).cursor,
            Some(CursorHint::Crosshair)
        );
        let mut ctx = InputContext::default();
        ctx.allow_drag = child;
        ctx.over_interactive_child = child;
        let fx = e.dispatch(&mut s, CanvasInput::PointerDown(pointer), ctx);
        assert_ne!(fx.cursor, Some(CursorHint::Crosshair));
    }
}

#[test]
fn graph_store_for_profile_applies_shader_graph_edge_defaults_without_arrows() {
    let mut shader_graph: Graph = Graph::new();
    let a = shader_graph.add_node(Node::new("a", CanvasPoint::new(0., 0.), ()));
    let b = shader_graph.add_node(Node::new("b", CanvasPoint::new(220., 0.), ()));
    let mut shader_store = GraphStore::for_profile(&CanvasProfile::shader_graph(), shader_graph);
    let (edge_id, _) = shader_store
        .connect(
            ConnectionEndpoint::floating(a),
            ConnectionEndpoint::floating(b),
            EdgeKind::Flow,
        )
        .unwrap();
    let edge = shader_store.graph().edges.get(&edge_id).unwrap();
    assert_eq!(edge.route, EdgeRoute::shader_noodle());
    assert_eq!(edge.target_marker, EdgeMarkerKind::None);
    assert_eq!(edge.source_marker, EdgeMarkerKind::None);

    let mut workflow_graph: Graph = Graph::new();
    let c = workflow_graph.add_node(Node::new("c", CanvasPoint::new(0., 0.), ()));
    let d = workflow_graph.add_node(Node::new("d", CanvasPoint::new(220., 0.), ()));
    let default_edge: Edge = Edge::between_nodes(c, d);
    let mut workflow_store = GraphStore::for_profile(&CanvasProfile::workflow(), workflow_graph);
    let (wf_edge_id, _) = workflow_store
        .connect(
            ConnectionEndpoint::floating(c),
            ConnectionEndpoint::floating(d),
            EdgeKind::Flow,
        )
        .unwrap();
    let wf_edge = workflow_store.graph().edges.get(&wf_edge_id).unwrap();
    assert_eq!(wf_edge.route, default_edge.route);
    assert_eq!(wf_edge.target_marker, default_edge.target_marker);
}
