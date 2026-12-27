use jellyflow::*;

const SIZE: ViewSize = ViewSize::new(800., 600.);
fn card(x: f32, y: f32) -> Node {
    Node::new("card", CanvasPoint::new(x, y), ())
        .with_fixed_size(CanvasSize::new(120., 80.))
        .with_resizable(true)
}
fn profile() -> CanvasProfile {
    let mut p = CanvasProfile::workflow();
    p.connection.show_node_connect_handles = true;
    p.gestures.grid_snap = None;
    p.gestures.alignment_snap_px = None;
    p.motion = MotionProfile::instant();
    p
}
fn setup(p: CanvasProfile) -> (CanvasEngine, GraphStore, NodeId) {
    let mut g: Graph = Graph::new();
    let id = g.add_node(card(100., 100.));
    let s = GraphStore::new(g);
    let mut e = CanvasEngine::new(p);
    e.select_node(&s, Some(id));
    (e, s, id)
}
fn frame(e: &mut CanvasEngine, s: &GraphStore) -> FramePlan {
    let m = e.begin_frame(s, SIZE);
    e.finish_frame(s, m, [])
}
fn point(x: f32, y: f32) -> ViewPoint {
    ViewPoint::new(x, y)
}
fn sample(pos: ViewPoint, t: f64) -> PointerSample {
    PointerSample::new(pos, PointerButton::Left, Default::default(), SIZE, t, 1)
}
fn send(e: &mut CanvasEngine, s: &mut GraphStore, input: CanvasInput) -> CanvasEffects {
    let mut context = InputContext::default();
    context.has_keyboard_focus = true;
    e.dispatch(s, input, context)
}
fn hover(e: &mut CanvasEngine, s: &mut GraphStore, pos: ViewPoint) -> CanvasEffects {
    send(e, s, CanvasInput::PointerMove(sample(pos, 1.)))
}
fn click(e: &mut CanvasEngine, s: &mut GraphStore, pos: ViewPoint, t: f64) -> CanvasEffects {
    send(e, s, CanvasInput::PointerDown(sample(pos, t)));
    send(e, s, CanvasInput::PointerUp(sample(pos, t + 0.01)))
}
fn block(pos: ViewPoint) -> ViewRect {
    ViewRect::new(point(pos.x - 2., pos.y - 2.), ViewSize::new(4., 4.))
}

#[test]
fn resize_styles_control_visuals_and_hit_bands_for_cards_and_groups() {
    use ResizeHandleStyle::*;
    for (style, count) in [(CornersWithEdgeHit, 4), (EightHandles, 8), (EdgeHitOnly, 0)] {
        for group in [false, true] {
            let mut p = profile();
            p.scene.resize_handle_style = style;
            let mut graph: Graph = Graph::new();
            let a = graph.add_node(card(100., 100.));
            let b = graph.add_node(card(300., 100.));
            let mut selection = Selection::default();
            selection.nodes.insert(a);
            if group {
                selection.nodes.insert(b);
            }
            let mut e = CanvasEngine::new(p);
            let mut s = GraphStore::new(graph);
            e.set_selection(&s, selection);
            p.connection.show_node_connect_handles = false;
            e.set_profile(p);
            hover(&mut e, &mut s, point(155., 130.));
            let mut f = frame(&mut e, &s);
            let safe = e.safe_viewport_rect(SIZE);
            let bar = f
                .place_selection_overlay(safe, ViewSize::new(110., 28.), 0.)
                .unwrap();
            let mut hits = FrameHits::default();
            let (_, owner, action) = f
                .place_node_hover_chrome_avoiding(
                    safe,
                    ViewSize::new(85., 20.),
                    0.,
                    None,
                    &hits,
                    &[bar],
                    &mut PlacementScratch::default(),
                )
                .unwrap();
            let action = action.floating_rect().unwrap();
            hits.push_overlay(OverlayId::new(5), bar, None);
            hits.push_overlay(OverlayId::new(6), action, Some((a, owner)));
            assert!(e.publish_frame_hits(&mut f, hits));
            for (id, rect) in [(5, bar), (6, action)] {
                assert_eq!(
                    f.hit_plan.pick(e.view(), &s, rect.center().unwrap()),
                    HitTarget::Overlay(OverlayId::new(id))
                );
            }
            assert_eq!(f.resize_handles().len(), if group { 0 } else { count });
            assert_eq!(
                f.group_resize_handles().len(),
                if group { count } else { 0 }
            );
            let right = if group { 420. } else { 220. };
            for (x, y, h, cursor) in [
                (125., 97., ResizeHandle::Top, CursorHint::ResizeNs),
                (125., 183., ResizeHandle::Bottom, CursorHint::ResizeNs),
                (97., 124., ResizeHandle::Left, CursorHint::ResizeEw),
                (right + 3., 124., ResizeHandle::Right, CursorHint::ResizeEw),
            ] {
                let pt = point(x, y);
                let hit = f.hit_plan.pick(e.view(), &s, pt);
                if style == EightHandles {
                    assert_eq!(hit, HitTarget::Background);
                } else {
                    assert_eq!(
                        hit,
                        if group {
                            HitTarget::GroupResize(h)
                        } else {
                            HitTarget::Resize(a, h)
                        }
                    );
                    assert_eq!(hover(&mut e, &mut s, pt).cursor, Some(cursor));
                }
            }
            if count > 0 {
                assert_eq!(
                    f.hit_plan.pick(e.view(), &s, point(103., 102.)),
                    if group {
                        HitTarget::GroupResize(ResizeHandle::TopLeft)
                    } else {
                        HitTarget::Resize(a, ResizeHandle::TopLeft)
                    }
                );
            }
            let at = point(100., 100.);
            e.set_occluders(&[block(at)]);
            let masked = frame(&mut e, &s);
            assert!(
                masked
                    .resize_handles()
                    .iter()
                    .chain(masked.group_resize_handles())
                    .all(|h| h.screen_pos != at)
            );
            assert_eq!(masked.hit_plan.pick(e.view(), &s, at), HitTarget::Occluder);
            p.scene.min_resize_handle_extent_px = 81.;
            e.set_profile(p);
            let tiny = frame(&mut e, &s);
            assert!(tiny.resize_handles().is_empty() && tiny.group_resize_handles().is_empty());
        }
    }
}

#[test]
fn wide_card_nearest_side_filters_hidden_candidates_and_bridges_diagonally() {
    let mut graph: Graph = Graph::new();
    let id = graph.add_node(card(100., 100.).with_fixed_size(CanvasSize::new(400., 100.)));
    let mut s = GraphStore::new(graph);
    let mut p = profile();
    p.connection.node_connect_handle_visibility = NodeConnectHandleVisibility::NearestSideOnHover;
    let mut e = CanvasEngine::new(p);
    hover(&mut e, &mut s, point(120., 102.));
    let f = frame(&mut e, &s);
    let h = f.connect_handles()[0];
    assert_eq!(h.side, HandlePosition::Top);
    assert_eq!(
        f.hit_plan
            .hover_owner(&s, point(140., 95.), HitTarget::Background),
        Some(id)
    );
    // Outside the card the left handle is initially closer. Rebuilding the frame
    // at that point must not drop the corridor leading to the top handle.
    for step in 1..=20 {
        let t = step as f32 / 20.;
        let pos = point(120. + 180. * t, 102. + (h.screen_pos.y - 102.) * t);
        hover(&mut e, &mut s, pos);
        let next = frame(&mut e, &s);
        assert_eq!(next.connect_handles().len(), 1, "at {pos:?}");
        if step == 20 {
            assert_eq!(next.connect_handles()[0].side, HandlePosition::Top);
        }
    }
    hover(&mut e, &mut s, point(120., 102.));
    e.set_occluders(&[block(h.screen_pos)]);
    let f = frame(&mut e, &s);
    assert_eq!(f.connect_handles()[0].side, HandlePosition::Left);
    e.set_occluders(&[]);
    e.set_minimap_override(Some(Some(block(h.screen_pos))), None);
    assert_eq!(
        frame(&mut e, &s).connect_handles()[0].side,
        HandlePosition::Left
    );
    e.set_minimap_override(Some(None), None);
    p.scene.overview_min_extent_px = Some(101.);
    e.set_profile(p);
    assert!(frame(&mut e, &s).connect_handles().is_empty());
}

#[test]
fn small_cards_retreat_and_hide_at_the_minimum() {
    for (height, count) in [(23., 0), (24., 1), (48., 1), (72., 4)] {
        let mut g: Graph = Graph::new();
        let id = g.add_node(card(100., 100.).with_fixed_size(CanvasSize::new(120., height)));
        let mut s = GraphStore::new(g);
        let mut e = CanvasEngine::new(profile());
        e.select_node(&s, Some(id));
        hover(&mut e, &mut s, point(160., 102.));
        let f = frame(&mut e, &s);
        assert_eq!(f.connect_handles().len(), count);
        if count == 1 {
            let h = f.connect_handles()[0];
            assert_eq!(h.side, HandlePosition::Top);
            assert!((84.0..=91.).contains(&h.screen_pos.y));
        }
    }
}

#[test]
fn handle_click_uses_the_pressed_side_even_with_floating_anchors() {
    let mut p = profile();
    p.connection.node_handle_trigger = ConnectTriggerMode::ClickEmitOrDrag;
    let (mut e, mut s, id) = setup(p);
    let pos = frame(&mut e, &s).connect_handles()[1].screen_pos;
    let fx = click(&mut e, &mut s, pos, 1.);
    assert!(fx.events.iter().any(|ev|matches!(ev,CanvasEvent::ConnectHandleClicked{node,side:HandlePosition::Right,anchor_canvas} if *node==id && *anchor_canvas==CanvasPoint::new(220.,140.))));
    assert!(e.presentation(&s).connection_preview.is_none());
    send(&mut e, &mut s, CanvasInput::PointerDown(sample(pos, 2.)));
    let end = sample(point(410., 140.), 2.2);
    send(&mut e, &mut s, CanvasInput::PointerMove(end));
    let active = frame(&mut e, &s).active_connect_handle.unwrap();
    e.set_occluders(&[block(active.screen_pos)]);
    assert!(frame(&mut e, &s).active_connect_handle.is_none());
    let fx = send(&mut e, &mut s, CanvasInput::PointerUp(end));
    assert!(
        fx.events
            .iter()
            .any(|ev| matches!(ev, CanvasEvent::WireDropped(_)))
    );
    assert!(
        !fx.events
            .iter()
            .any(|ev| matches!(ev, CanvasEvent::ConnectHandleClicked { .. }))
    );
}

#[test]
fn progressive_hover_expands_only_the_direct_handle() {
    let mut p = profile();
    p.motion = MotionProfile::snappy();
    let (mut e, mut s, _) = setup(p);
    let mut scene = InteractionOverlayScene::default();
    let mut style = CanvasChromeStyle::gpui_defaults();
    let f = frame(&mut e, &s);
    let pos = f.connect_handles()[0].screen_pos;
    build_interaction_overlay_primitives(&f, &style, &mut scene);
    assert!(
        !scene
            .primitives
            .iter()
            .any(|(_, v)| matches!(v, OverlayPrimitive::Plus { .. }))
    );
    hover(&mut e, &mut s, pos);
    frame(&mut e, &s);
    e.tick(&s, 0.02);
    let f = frame(&mut e, &s);
    let h = f.connect_handles()[0];
    assert!(h.hover_progress > 0. && h.hover_progress < 1.);
    assert!(
        f.connect_handles()[1..]
            .iter()
            .all(|h| h.hover_progress == 0.)
    );
    build_interaction_overlay_primitives(&f, &style, &mut scene);
    assert_eq!(
        scene
            .primitives
            .iter()
            .filter(|(_, v)| matches!(v, OverlayPrimitive::Plus { .. }))
            .count(),
        1
    );
    style.connect_handle_hover_glyph = ConnectHandleGlyph::DirectionalArrow;
    build_interaction_overlay_primitives(&f, &style, &mut scene);
    assert_eq!(
        scene
            .primitives
            .iter()
            .filter(|(_, v)| matches!(v, OverlayPrimitive::Line { .. }))
            .count(),
        3
    );
    for (mode, count) in [
        (ConnectHandleVisualStyle::AlwaysPlus, 4),
        (ConnectHandleVisualStyle::DotOnly, 0),
    ] {
        style.connect_handle_visual_style = mode;
        build_interaction_overlay_primitives(&f, &style, &mut scene);
        assert_eq!(
            scene
                .primitives
                .iter()
                .filter(|(_, v)| matches!(v, OverlayPrimitive::Plus { .. }))
                .count(),
            count
        );
    }
}

#[test]
fn edge_chrome_respects_spans_overview_and_hud() {
    for (gap, overview, bends, knobs) in [
        (24., false, 0, 0),
        (32., false, 0, 2),
        (200., false, 1, 2),
        (200., true, 0, 0),
    ] {
        let mut g: Graph = Graph::new();
        let a = g.add_node(card(100., 100.));
        let b = g.add_node(card(220. + gap, 100.));
        let edge = g.add_edge(Edge::between_nodes(a, b).with_route(EdgeRoute::workflow_bezier()));
        let s = GraphStore::new(g);
        let mut p = profile();
        if overview {
            p.scene.overview_zoom = Some(1.1);
        }
        let mut e = CanvasEngine::new(p);
        let mut selection = Selection::default();
        selection.edges.insert(edge);
        e.set_selection(&s, selection);
        let f = frame(&mut e, &s);
        assert_eq!(f.bend_handles().len(), bends);
        assert_eq!(f.reconnect_knobs().len(), knobs);
        if bends != 0 {
            let obstacles = [
                block(f.bend_handles()[0].screen_pos),
                block(f.reconnect_knobs()[0].screen_pos),
            ];
            e.set_occluders(&obstacles);
            let f = frame(&mut e, &s);
            assert!(f.bend_handles().is_empty());
            assert_eq!(f.reconnect_knobs().len(), 1);
        }
    }
}

#[test]
fn branch_knobs_are_independently_pickable_and_can_auto_pan() {
    let mut g: Graph = Graph::new();
    let a = g.add_node(card(100., 100.));
    let b = g.add_node(card(420., 100.).with_branch_parent(a, 0));
    let mut s = GraphStore::new(g);
    let mut p = CanvasProfile::mindmap_derived();
    let mut e = CanvasEngine::new(p);
    let mut selection = Selection::default();
    selection.structural_branches.insert(b);
    e.set_selection(&s, selection);
    let pos = frame(&mut e, &s).branch_reconnect_knobs()[0].1;
    assert_eq!(
        hover(&mut e, &mut s, pos).cursor,
        Some(CursorHint::Crosshair)
    );
    assert_eq!(e.hovered_part(), Some(CanvasPart::BranchReconnectKnob(b)));
    e.set_occluders(&[block(pos)]);
    assert!(frame(&mut e, &s).branch_reconnect_knobs().is_empty());
    e.set_occluders(&[]);
    p.scene.show_reconnect_knobs = false;
    e.set_profile(p);
    assert!(frame(&mut e, &s).branch_reconnect_knobs().is_empty());
    p.scene.show_reconnect_knobs = true;
    e.set_profile(p);
    frame(&mut e, &s);
    send(&mut e, &mut s, CanvasInput::PointerDown(sample(pos, 1.1)));
    let fx = hover(&mut e, &mut s, point(790., 200.));
    assert_eq!(fx.cursor, Some(CursorHint::Crosshair));
    assert!(e.tick_breakdown().drag_auto_pan);
    e.tick(&s, 0.02);
    assert!(e.viewport().pan.x < 0.);
}

#[test]
fn indicators_move_clear_of_occluders_and_disappear_if_fully_blocked() {
    let mut g: Graph = Graph::new();
    g.add_node(card(1800., 200.));
    let s = GraphStore::new(g);
    let mut p = profile();
    p.scene.offscreen_indicators = OffscreenIndicatorPolicy::standard();
    let mut e = CanvasEngine::new(p);
    let old = frame(&mut e, &s).offscreen_indicators()[0].screen_rect;
    e.set_occluders(&[old]);
    let new = frame(&mut e, &s).offscreen_indicators()[0].screen_rect;
    assert!(new.intersect(old).is_none());
    e.set_occluders(&[ViewRect::new(point(0., 0.), SIZE)]);
    assert!(frame(&mut e, &s).offscreen_indicators().is_empty());
}

#[test]
fn double_press_resets_only_the_grabbed_axes_and_uses_independent_slop() {
    for (pos, width, height) in [
        (point(220., 140.), true, false),
        (point(160., 180.), false, true),
        (point(220., 180.), true, true),
    ] {
        let mut p = profile();
        p.gestures.node_drag_threshold_px = 2.;
        let (mut e, mut s, id) = setup(p);
        click(&mut e, &mut s, pos, 1.);
        let mut second = pos;
        if width {
            second.y -= 5.;
        } else {
            second.x -= 5.;
        }
        let fx = click(&mut e, &mut s, second, 1.25);
        assert!(matches!(
            fx.last_apply_outcome(),
            Some(ApplyOutcome::Applied(_))
        ));
        let sizing = s.node(id).unwrap().sizing;
        assert_eq!(sizing.width == AxisSize::Auto, width);
        assert_eq!(sizing.height == AxisSize::Auto, height);
    }
}

#[test]
fn centered_resize_clamps_extents_and_ranges_for_single_and_group() {
    for grouped in [false, true] {
        let mut g: Graph = Graph::new();
        let a = g.add_node(
            card(100., 100.)
                .with_sizing(NodeSizing {
                    fallback: None,
                    width: AxisSize::range(Some(80.), Some(135.)),
                    height: AxisSize::fixed(80.),
                })
                .with_extent(NodeExtent::Rect(CanvasRect::new(
                    CanvasPoint::new(90., 80.),
                    CanvasSize::new(240., 160.),
                ))),
        );
        let b = g.add_node(card(300., 100.));
        let mut s = GraphStore::new(g);
        let mut p = profile();
        p.gestures.grid_snap = Some(CanvasSize::new(90., 90.));
        let mut e = CanvasEngine::new(p);
        let mut selection = Selection::default();
        selection.nodes.insert(a);
        if grouped {
            selection.nodes.insert(b);
        }
        e.set_selection(&s, selection);
        let mount = e.begin_frame(&s, SIZE);
        e.finish_frame(
            &s,
            mount,
            [NodeMeasurement::new(
                a,
                CanvasSize::new(120., 80.),
                PortMeasurement::Unreported,
            )],
        );
        let x = if grouped { 420. } else { 220. };
        send(
            &mut e,
            &mut s,
            CanvasInput::PointerDown(sample(point(x, 140.), 1.)),
        );
        let mut end = sample(point(x + 50., 140.), 1.1);
        end.modifiers.alt = true;
        send(&mut e, &mut s, CanvasInput::PointerMove(end));
        let preview = e.presentation(&s);
        let rect = if grouped {
            let group = preview.group_resize.unwrap();
            assert_eq!(group.bounds.center().unwrap().x, 260.);
            group.nodes[&a]
        } else {
            let r = preview.resizing_node.unwrap().rect;
            assert_eq!(r.center().unwrap().x, 160.);
            r
        };
        assert!((rect.size.width - if grouped { 127.5 } else { 135. }).abs() < 0.001);
        assert!(rect.left() >= 90.);
    }
}

#[test]
fn label_drag_keeps_grab_offset_and_center_snap_hysteresis() {
    let mut g: Graph = Graph::new();
    let a = g.add_node(card(100., 100.));
    let b = g.add_node(card(500., 100.));
    let id = g.add_edge(
        Edge::between_nodes(a, b)
            .with_label("wide label")
            .with_route(EdgeRoute::Straight),
    );
    let mut s = GraphStore::new(g);
    let mut e = CanvasEngine::new(profile());
    let center = frame(&mut e, &s).edge_labels()[0].screen_pos;
    e.register_edge_label_bounds(
        id,
        ViewRect::new(
            point(center.x - 70., center.y - 10.),
            ViewSize::new(140., 20.),
        ),
    );
    let press = point(center.x + 45., center.y + 3.);
    assert_eq!(hover(&mut e, &mut s, press).cursor, Some(CursorHint::Grab));
    assert_eq!(
        send(&mut e, &mut s, CanvasInput::PointerDown(sample(press, 1.))).cursor,
        Some(CursorHint::Grab)
    );
    for (dy, expected) in [(9., 0.), (14., 0.), (16., 16.)] {
        assert_eq!(
            hover(&mut e, &mut s, point(press.x + 20., press.y + dy)).cursor,
            Some(CursorHint::Grabbing)
        );
        let at = e.presentation(&s).dragging_edge_label.unwrap().canvas_pos;
        assert!((at.x - center.x - 20.).abs() < 0.01);
        assert!((at.y - center.y - expected).abs() < 0.01);
    }
}

#[test]
fn obstacle_displaced_label_drag_preserves_visual_center_without_jump() {
    let mut g: Graph = Graph::new();
    let a = g.add_node(card(100., 100.));
    let b = g.add_node(card(500., 100.));
    let id = g.add_edge(
        Edge::between_nodes(a, b)
            .with_label("displaced")
            .with_route(EdgeRoute::Straight),
    );
    let mut s = GraphStore::new(g);
    let mut e = CanvasEngine::new(profile());
    let anchor = frame(&mut e, &s).edge_labels()[0].screen_pos;
    // Simulate an obstacle-avoided visual pill placed 40 px above the straight route.
    let displaced = point(anchor.x, anchor.y - 40.);
    e.register_edge_label_bounds(
        id,
        ViewRect::new(
            point(displaced.x - 45., displaced.y - 10.),
            ViewSize::new(90., 20.),
        ),
    );
    let grab = point(displaced.x + 12., displaced.y - 3.);
    send(&mut e, &mut s, CanvasInput::PointerDown(sample(grab, 1.)));
    hover(&mut e, &mut s, point(grab.x + 30., grab.y));
    let at = e.presentation(&s).dragging_edge_label.unwrap().canvas_pos;
    assert!((at.x - (displaced.x + 30.)).abs() < 0.01, "at={at:?}");
    assert!((at.y - displaced.y).abs() < 0.01, "at={at:?}");
}

#[test]
fn nearer_port_overrides_hysteresis_and_right_click_disarms() {
    let mut g: Graph = Graph::new();
    let a = g.add_node(card(100., 100.));
    let b = g.add_node(card(400., 100.));
    let c = g.add_node(card(400., 116.));
    let out = g.add_port(Port::new(a, "out", PortDirection::Out));
    let first = g.add_port(Port::new(b, "in", PortDirection::In));
    let second = g.add_port(Port::new(c, "in", PortDirection::In));
    let mut s = GraphStore::new(g);
    let mut e = CanvasEngine::new(profile());
    e.select_node(&s, Some(a));
    let f = frame(&mut e, &s);
    let start = point(220., 140.);
    assert_eq!(f.hit_plan.pick(e.view(), &s, start), HitTarget::Port(out));
    click(&mut e, &mut s, start, 1.);
    for (y, port) in [(140., first), (149., first), (153., second)] {
        hover(&mut e, &mut s, point(400., y));
        let target = e
            .presentation(&s)
            .connection_preview
            .unwrap()
            .target
            .unwrap();
        assert_eq!(target.0.anchor, EdgeAnchor::Port(port));
    }
    hover(&mut e, &mut s, point(2., 300.));
    assert!(e.tick_breakdown().drag_auto_pan);
    let mut right = sample(point(2., 300.), 2.);
    right.button = PointerButton::Right;
    send(&mut e, &mut s, CanvasInput::PointerDown(right));
    assert!(e.presentation(&s).connection_preview.is_none());
}

#[test]
fn cursor_precedence_and_camera_repick_under_a_stationary_pointer() {
    for tool in [
        ToolMode::Select,
        ToolMode::Cut,
        ToolMode::Custom,
        ToolMode::Connect,
        ToolMode::Lasso,
        ToolMode::Hand,
    ] {
        let (mut e, mut s, _) = setup(profile());
        e.set_tool_mode(tool);
        hover(&mut e, &mut s, point(160., 140.));
        let fx = send(
            &mut e,
            &mut s,
            CanvasInput::Key(KeySample::new(LogicalKey::Space, Default::default())),
        );
        assert_eq!(fx.cursor, Some(CursorHint::Grab));
        e.set_occluders(&[block(point(150., 150.))]);
        assert_eq!(
            hover(&mut e, &mut s, point(150., 150.)).cursor,
            Some(CursorHint::Default)
        );
    }
    let mut p = profile();
    p.bindings.wheel_mode = WheelMode::Zoom;
    let (mut e, mut s, id) = setup(p);
    let panel = e.minimap_panel_rect();
    frame(&mut e, &s);
    let mini = panel
        .or_else(|| e.minimap_panel_rect())
        .unwrap()
        .center()
        .unwrap();
    assert_eq!(hover(&mut e, &mut s, mini).cursor, Some(CursorHint::Grab));
    let pos = point(310., 140.);
    hover(&mut e, &mut s, pos);
    let fx = send(
        &mut e,
        &mut s,
        CanvasInput::Wheel(WheelSample::new(
            pos,
            ViewDelta::new(150., 0.),
            Default::default(),
            SIZE,
        )),
    );
    assert_eq!(e.hovered_part(), Some(CanvasPart::Node(id)));
    assert_eq!(fx.cursor, Some(CursorHint::Pointer));
    let fx = send(
        &mut e,
        &mut s,
        CanvasInput::Pinch(
            PinchSample::new(pos, 1., SIZE).with_pan_delta(ViewDelta::new(-150., 0.)),
        ),
    );
    assert_eq!(fx.cursor, Some(CursorHint::Default));
    let mut mods = ModifiersState::default();
    mods.shift = true;
    send(
        &mut e,
        &mut s,
        CanvasInput::Wheel(WheelSample::new(pos, ViewDelta::new(2., 100.), mods, SIZE)),
    );
    assert_eq!(e.viewport().pan, CanvasPoint::new(100., 0.));
}

#[test]
fn non_draggable_press_stays_pointer_then_rejects_drag() {
    let mut g: Graph = Graph::new();
    g.add_node(card(100., 100.).with_locked(true));
    let mut s = GraphStore::new(g);
    let mut e = CanvasEngine::new(profile());
    assert_eq!(
        send(
            &mut e,
            &mut s,
            CanvasInput::PointerDown(sample(point(140., 140.), 1.))
        )
        .cursor,
        Some(CursorHint::Pointer)
    );
    assert_eq!(
        hover(&mut e, &mut s, point(155., 140.)).cursor,
        Some(CursorHint::NotAllowed)
    );
}

#[cfg(feature = "json")]
#[test]
fn old_scene_json_keeps_resize_defaults() {
    let scene: SceneSettings = serde_json::from_str("{}").unwrap();
    assert_eq!(
        scene.resize_handle_style,
        ResizeHandleStyle::CornersWithEdgeHit
    );
    assert_eq!(scene.min_resize_handle_extent_px, 28.);
}

#[test]
fn smooth_drag_activation_and_resize_alignment_release() {
    let mut p = profile();
    p.gestures.node_drag_threshold_px = 4.;
    p.gestures.alignment_snap_px = Some(6.);
    let mut g: Graph = Graph::new();
    let a = g.add_node(card(100., 100.));
    g.add_node(card(400., 250.));
    let mut s = GraphStore::new(g);
    let mut e = CanvasEngine::new(p);
    send(
        &mut e,
        &mut s,
        CanvasInput::PointerDown(sample(point(150., 130.), 0.)),
    );
    hover(&mut e, &mut s, point(154., 130.));
    assert!(e.presentation(&s).drag_delta.x.abs() < 0.01);
    hover(&mut e, &mut s, point(160., 130.));
    assert_eq!(e.presentation(&s).drag_delta.x, 10.);
    send(&mut e, &mut s, CanvasInput::PointerCancel);
    e.select_node(&s, Some(a));
    frame(&mut e, &s);
    send(
        &mut e,
        &mut s,
        CanvasInput::PointerDown(sample(point(220., 130.), 1.)),
    );
    for (raw, expected) in [(395., 400.), (408., 400.), (410., 410.)] {
        hover(&mut e, &mut s, point(raw, 130.));
        assert_eq!(
            e.presentation(&s).resizing_node.unwrap().rect.right(),
            expected
        );
    }
}

#[test]
fn active_handle_ink_and_bend_cursor_survive_capture() {
    let mut g: Graph = Graph::new();
    let a = g.add_node(card(100., 100.));
    let b = g.add_node(card(500., 100.));
    let edge = g.add_edge(Edge::between_nodes(a, b).with_route(EdgeRoute::workflow_bezier()));
    let mut s = GraphStore::new(g);
    let mut e = CanvasEngine::new(profile());
    let mut sel = Selection::default();
    sel.edges.insert(edge);
    sel.nodes.insert(a);
    e.set_selection(&s, sel);
    let f = frame(&mut e, &s);
    let bend = f.bend_handles()[0].screen_pos;
    let corner = f.resize_handles()[2];
    let mut scene = InteractionOverlayScene::default();
    for (pos, target) in [
        (bend, HitTarget::Bend(edge)),
        (corner.screen_pos, HitTarget::Resize(a, corner.handle)),
    ] {
        let fx = hover(&mut e, &mut s, pos);
        if pos == bend {
            assert_eq!(fx.cursor, Some(CursorHint::Grab));
        }
        send(&mut e, &mut s, CanvasInput::PointerDown(sample(pos, 1.)));
        for dx in [0., 15.] {
            if dx > 0. {
                let fx = hover(&mut e, &mut s, point(pos.x + dx, pos.y + dx));
                if pos == bend {
                    assert_eq!(fx.cursor, Some(CursorHint::Grabbing));
                }
            }
            let f = frame(&mut e, &s);
            build_interaction_overlay_primitives(
                &f,
                &CanvasChromeStyle::gpui_defaults(),
                &mut scene,
            );
            assert!(scene.layer(OverlayLayer::Handles).any(
                |prim| matches!(prim,OverlayPrimitive::Handle{target:t,hot:true,..} if *t==target)
            ));
        }
        send(&mut e, &mut s, CanvasInput::PointerCancel);
    }
}

#[test]
fn port_rejection_has_explicit_cursor_and_does_not_commit() {
    let mut g: Graph = Graph::new();
    let a = g.add_node(card(100., 100.));
    let b = g.add_node(card(400., 100.));
    for n in [a, b] {
        g.add_port(Port::new(n, "out", PortDirection::Out));
    }
    let mut s = GraphStore::new(g);
    let mut e = CanvasEngine::new(profile());
    send(
        &mut e,
        &mut s,
        CanvasInput::PointerDown(sample(point(220., 140.), 1.)),
    );
    let end = point(520., 140.);
    assert_eq!(
        hover(&mut e, &mut s, end).cursor,
        Some(CursorHint::NotAllowed)
    );
    send(&mut e, &mut s, CanvasInput::PointerUp(sample(end, 1.5)));
    assert!(s.graph().edges.is_empty());
}

#[test]
fn resize_container_keeps_five_interior_pixels_for_dragging() {
    let mut graph: Graph = Graph::new();
    let id = graph.add_node(Node::container_frame(
        "frame",
        CanvasRect::new(CanvasPoint::new(100., 100.), CanvasSize::new(300., 200.)),
        (),
    ));
    let s = GraphStore::new(graph);
    let mut e = CanvasEngine::new(profile());
    e.select_node(&s, Some(id));
    let f = frame(&mut e, &s);
    for (x, expected) in [(95., true), (103., true), (104., false), (108., false)] {
        assert_eq!(
            f.hit_plan.pick(e.view(), &s, point(x, 180.))
                == HitTarget::Resize(id, ResizeHandle::Left),
            expected
        );
    }
}

#[test]
fn self_loop_and_node_margin_follow_policy_and_recompute_the_side() {
    let mut g: Graph = Graph::new();
    let a = g.add_node(card(100., 100.));
    let b = g.add_node(card(400., 100.));
    let mut s = GraphStore::new(g);
    s.set_policy(GraphPolicy::default().with_self_loops(true));
    let mut p = profile();
    p.connection.node_connect_anchor_mode = NodeConnectAnchorMode::PinHandleSide;
    let mut e = CanvasEngine::new(p);
    e.select_node(&s, Some(a));
    let start = frame(&mut e, &s).connect_handles()[1].screen_pos;
    send(&mut e, &mut s, CanvasInput::PointerDown(sample(start, 1.)));
    for (x, node, side) in [
        (390., b, HandlePosition::Left),
        (519., b, HandlePosition::Right),
        (101., a, HandlePosition::Left),
    ] {
        hover(&mut e, &mut s, point(x, 140.));
        let ep = e
            .presentation(&s)
            .connection_preview
            .unwrap()
            .target
            .unwrap()
            .0;
        assert_eq!(ep.node, node);
        assert_eq!(
            ep.anchor,
            p.connection
                .resolve_node_handle_anchor(side, p.connection.default_node_edge_kind)
        );
    }
}

#[test]
fn inertia_requires_a_recent_sufficiently_long_sample_window() {
    assert_eq!(PanInertia::default().stop_speed_px_per_sec, 5.);
    for (span, delay, coasts) in [(0.011, 0., false), (0.02, 0.036, false), (0.06, 0.01, true)] {
        let mut p = profile();
        p.motion.pan_inertia = Some(PanInertia::default());
        let (mut e, mut s, _) = setup(p);
        let pan = |x, t| {
            let mut ps = sample(point(x, 240.), t);
            ps.button = PointerButton::Middle;
            ps
        };
        send(&mut e, &mut s, CanvasInput::PointerDown(pan(200., 0.)));
        for i in 1..=10 {
            send(
                &mut e,
                &mut s,
                CanvasInput::PointerMove(pan(200. + i as f32 * 8., span * i as f64 / 10.)),
            );
        }
        send(
            &mut e,
            &mut s,
            CanvasInput::PointerUp(pan(280., span + delay)),
        );
        assert_eq!(e.is_camera_active(), coasts);
    }
}

#[test]
fn auto_card_does_not_jump_to_a_larger_minimum() {
    let mut g: Graph = Graph::new();
    let a = g.add_node(Node::new("auto", CanvasPoint::new(100., 100.), ()).with_resizable(true));
    let mut s = GraphStore::new(g);
    let mut p = profile();
    p.gestures.node_drag_threshold_px = 0.;
    p.gestures.min_node_size = CanvasSize::new(120., 64.);
    let mut e = CanvasEngine::new(p);
    e.select_node(&s, Some(a));
    let m = e.begin_frame(&s, SIZE);
    e.finish_frame(
        &s,
        m,
        [NodeMeasurement::new(
            a,
            CanvasSize::new(80., 80.),
            PortMeasurement::Unreported,
        )],
    );
    send(
        &mut e,
        &mut s,
        CanvasInput::PointerDown(sample(point(180., 140.), 1.)),
    );
    hover(&mut e, &mut s, point(179., 140.));
    assert_eq!(
        e.presentation(&s).resizing_node.unwrap().rect.size.width,
        80.
    );
}

#[test]
fn safe_insets_constrain_both_drop_badges_and_detach_pills() {
    let (mut e, s, _) = setup(profile());
    e.set_safe_insets(ViewInsets::all(50.));
    let mut f = frame(&mut e, &s);
    let pos = CanvasPoint::new(4., 2.);
    let mut preview = DropPreview::new(DropIntent::DetachBranch { pos }, None, None);
    preview.badge_rect = Some(CanvasRect::new(pos, CanvasSize::new(80., 20.)));
    f.presentation.drop_preview = Some(preview);
    let mut out = DropPreviewScene::default();
    build_drop_preview_primitives(
        &f,
        &DropPreviewStyle::egui_defaults(),
        &DropPreviewFrameInputs::egui_defaults(),
        &mut out,
    );
    let bounds: Vec<_> = out
        .primitives
        .iter()
        .filter_map(|p| match p {
            DropPreviewPrimitive::PillAnchor { rect, .. }
            | DropPreviewPrimitive::BadgeSlot { rect, .. } => Some(rect),
            _ => None,
        })
        .collect();
    assert_eq!(bounds.len(), 2);
    assert!(bounds.iter().all(|r| r.left() >= 50. && r.top() >= 50.));
}

#[test]
fn view_clipping_and_ports_take_priority_over_bands() {
    let mut g: Graph = Graph::new();
    let id = g.add_node(card(-20., 100.));
    let port = g.add_port(Port::new(id, "out", PortDirection::Out));
    let s = GraphStore::new(g);
    let mut e = CanvasEngine::new(profile());
    e.select_node(&s, Some(id));
    let f = frame(&mut e, &s);
    assert_eq!(f.resize_handles().len(), 2);
    assert_eq!(f.connect_handles().len(), 3);
    assert_eq!(
        f.hit_plan.pick(e.view(), &s, point(100., 140.)),
        HitTarget::Port(port)
    );
    let connect = f
        .connect_handles()
        .iter()
        .find(|h| h.side == HandlePosition::Right)
        .unwrap();
    assert_eq!(
        f.hit_plan.pick(e.view(), &s, connect.screen_pos),
        HitTarget::Connect(id, HandlePosition::Right)
    );
}

#[path = "tactile_suite.rs"]
mod tactile_suite;
