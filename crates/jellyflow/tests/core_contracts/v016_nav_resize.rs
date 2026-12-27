use jellyflow::*;
const SIZE: ViewSize = ViewSize::new(800., 600.);
fn p(x: f32, y: f32) -> CanvasPoint {
    CanvasPoint::new(x, y)
}
fn card(x: f32, y: f32) -> Node {
    Node::new("card", p(x, y), ())
        .with_fixed_size(CanvasSize::new(120., 80.))
        .with_resizable(true)
}
fn frame(engine: &mut CanvasEngine, store: &GraphStore) -> FramePlan {
    let mount = engine.begin_frame(store, SIZE);
    engine.finish_frame(store, mount, [])
}
fn send(engine: &mut CanvasEngine, store: &mut GraphStore, input: CanvasInput) -> CanvasEffects {
    let mut ctx = InputContext::default();
    ctx.has_keyboard_focus = true;
    engine.dispatch(store, input, ctx)
}
fn key(
    engine: &mut CanvasEngine,
    store: &mut GraphStore,
    key: LogicalKey,
    alt: bool,
) -> CanvasEffects {
    send(
        engine,
        store,
        CanvasInput::Key(KeySample::new(
            key,
            ModifiersState::new(false, alt, false, false, false),
        )),
    )
}
fn pointer(pos: ViewPoint, t: f64) -> PointerSample {
    PointerSample::new(
        pos,
        PointerButton::Left,
        ModifiersState::default(),
        SIZE,
        t,
        1,
    )
}
fn close(a: f32, b: f32) {
    assert!((a - b).abs() <= 0.0001, "{a} vs {b}");
}
fn resize_profile() -> CanvasProfile {
    let mut profile = CanvasProfile::workflow();
    profile.scene.resize_handle_style = ResizeHandleStyle::EightHandles;
    profile.gestures.grid_snap = Some(CanvasSize::new(31., 23.));
    profile.gestures.min_node_size = CanvasSize::new(48., 48.);
    profile
}
fn start(
    engine: &mut CanvasEngine,
    store: &mut GraphStore,
    at: ViewPoint,
    dx: f32,
    dy: f32,
) -> PointerSample {
    send(engine, store, CanvasInput::PointerDown(pointer(at, 1.)));
    let mut end = pointer(ViewPoint::new(at.x + dx, at.y + dy), 1.1);
    end.modifiers.shift = true;
    send(engine, store, CanvasInput::PointerMove(end));
    end
}

#[test]
fn shift_all_eight_handles_preserve_anchor_and_commit_both_dimensions() {
    use ResizeHandle::*;
    for (handle, ax, ay) in [
        (TopLeft, 1., 1.),
        (TopRight, 0., 1.),
        (BottomLeft, 1., 0.),
        (BottomRight, 0., 0.),
        (Left, 1., 0.5),
        (Right, 0., 0.5),
        (Top, 0.5, 1.),
        (Bottom, 0.5, 0.),
    ] {
        let mut g: Graph = Graph::new();
        let id = g.add_node(card(300., 220.));
        let mut store = GraphStore::new(g);
        let mut engine = CanvasEngine::new(resize_profile());
        engine.select_node(&store, Some(id));
        let plan = frame(&mut engine, &store);
        let at = plan
            .resize_handles()
            .iter()
            .find(|i| i.handle == handle)
            .unwrap()
            .screen_pos;
        let end = start(
            &mut engine,
            &mut store,
            at,
            (1. - 2. * ax) * 71.,
            (1. - 2. * ay) * 29.,
        );
        let preview = engine.presentation(&store).resizing_node.unwrap();
        let rect = preview.rect;
        close(rect.size.width / rect.size.height, 1.5);
        close(rect.left() + ax * rect.size.width, 300. + ax * 120.);
        close(rect.top() + ay * rect.size.height, 220. + ay * 80.);
        if ax == 0.5 {
            close(
                if ay == 1. { rect.top() } else { rect.bottom() },
                (end.view_pos.y / 23.).round() * 23.,
            );
        } else {
            close(if ax == 1. { rect.left() } else { rect.right() }, {
                let projected = if ay == 0.5 {
                    end.view_pos.x
                } else {
                    at.x + (1. - 2. * ax) * 120. * (71. * 120. + 29. * 80.)
                        / (120. * 120. + 80. * 80.)
                };
                (projected / 31.).round() * 31.
            });
        }
        assert_eq!(preview.sizing, NodeSizing::fixed_size(rect.size));
        let effects = send(&mut engine, &mut store, CanvasInput::PointerUp(end));
        assert!(matches!(
            effects.last_apply_outcome().cloned(),
            Some(ApplyOutcome::Applied(_))
        ));
        assert_eq!(
            store.node(id).unwrap().sizing,
            NodeSizing::fixed_size(rect.size)
        );
    }
}

#[test]
fn shift_intersects_both_ranges_minima_and_all_extent_edges() {
    for (container, dx, limit, expected) in [
        (false, 175., 200., 1.25),
        (true, 175., 200., 1.25),
        (false, 175., 92., 1.15),
        (false, -100., 200., 0.75),
        (true, -100., 200., 0.75),
    ] {
        let mut g: Graph = Graph::new();
        let bounds = CanvasRect::new(p(270., 210.), CanvasSize::new(240., 110.));
        let mut node = card(300., 220.).with_sizing(NodeSizing {
            fallback: None,
            width: AxisSize::range(Some(90.), Some(220.)),
            height: AxisSize::range(Some(40.), Some(limit)),
        });
        if container {
            let parent = g.add_node(
                card(270., 210.)
                    .with_fixed_size(bounds.size)
                    .with_is_container(true)
                    .with_z_index(-1),
            );
            node = node
                .with_container(parent)
                .with_extent(NodeExtent::Container);
        } else {
            node = node.with_extent(NodeExtent::Rect(bounds));
        }
        let id = g.add_node(node);
        let mut store = GraphStore::new(g);
        let mut engine = CanvasEngine::new(resize_profile());
        engine.select_node(&store, Some(id));
        let mount = engine.begin_frame(&store, SIZE);
        let plan = engine.finish_frame(
            &store,
            mount,
            [NodeMeasurement::new(
                id,
                CanvasSize::new(120., 80.),
                PortMeasurement::Unreported,
            )],
        );
        let at = plan
            .resize_handles()
            .iter()
            .find(|i| i.handle == ResizeHandle::Right)
            .unwrap()
            .screen_pos;
        start(&mut engine, &mut store, at, dx, 30.);
        let rect = engine.presentation(&store).resizing_node.unwrap().rect;
        close(rect.size.width, 120. * expected);
        close(rect.size.height, 80. * expected);
        assert!(bounds.contains_rect(rect));
    }
}

#[test]
fn shift_group_uses_one_scale_for_every_member_and_handle() {
    use ResizeHandle::*;
    for handle in [
        TopLeft,
        TopRight,
        BottomLeft,
        BottomRight,
        Left,
        Right,
        Top,
        Bottom,
    ] {
        let mut g: Graph = Graph::new();
        let a = g.add_node(card(200., 190.));
        let b = g.add_node(
            card(400., 290.)
                .with_extent(NodeExtent::Rect(CanvasRect::new(
                    p(100., 100.),
                    CanvasSize::new(460., 300.),
                )))
                .with_sizing(NodeSizing {
                    fallback: None,
                    width: AxisSize::range(None, Some(144.)),
                    height: AxisSize::fixed(80.),
                }),
        );
        let mut store = GraphStore::new(g);
        let mut engine = CanvasEngine::new(resize_profile());
        let mut selection = Selection::default();
        selection.nodes.extend([a, b]);
        engine.set_selection(&store, selection);
        let mount = engine.begin_frame(&store, SIZE);
        let plan = engine.finish_frame(
            &store,
            mount,
            [NodeMeasurement::new(
                b,
                CanvasSize::new(120., 80.),
                PortMeasurement::Unreported,
            )],
        );
        let at = plan
            .group_resize_handles()
            .iter()
            .find(|i| i.handle == handle)
            .unwrap()
            .screen_pos;
        let dx = if at.x < 360. { -120. } else { 120. };
        let dy = if at.y < 280. { -90. } else { 90. };
        start(&mut engine, &mut store, at, dx, dy);
        let group = engine.presentation(&store).group_resize.unwrap();
        let scale = group.bounds.size.width / 320.;
        assert!(scale > 1. && scale <= 1.20001);
        close(group.bounds.size.height, 180. * scale);
        for id in [a, b] {
            let rect = group.nodes[&id];
            close(rect.size.width, 120. * scale);
            close(rect.size.height, 80. * scale);
        }
        assert!(group.nodes[&b].right() <= 560. && group.nodes[&b].bottom() <= 400.);
        if matches!(handle, Left | Right) {
            close(group.bounds.center().unwrap().y, 280.);
        }
        if matches!(handle, Top | Bottom) {
            close(group.bounds.center().unwrap().x, 360.);
        }
    }
}

#[test]
fn arrows_resolve_independently_from_branch_shortcuts() {
    use CanvasKeyAction::*;
    let mut b = InputBindings::default();
    for (mode, action) in [
        (ArrowKeyMode::BranchOrSpatial, NavigateFirstChild),
        (ArrowKeyMode::SpatialOnly, NavigateSpatial { dx: 1, dy: 0 }),
        (
            ArrowKeyMode::NudgeSelection,
            Nudge {
                dx: 1,
                dy: 0,
                fast: false,
            },
        ),
    ] {
        b.arrow_key_mode = mode;
        for shift in [false, true] {
            assert_eq!(
                b.resolve(KeySample::new(
                    LogicalKey::ArrowRight,
                    ModifiersState::new(shift, false, false, false, false)
                )),
                Some(KeyBinding::Action(if shift {
                    Nudge {
                        dx: 1,
                        dy: 0,
                        fast: true,
                    }
                } else {
                    action
                }))
            );
        }
    }
    assert_eq!(
        InputBindings::for_preset(InputPreset::Blueprint).arrow_key_mode,
        ArrowKeyMode::SpatialOnly
    );
}

#[test]
fn spatial_cone_prefers_short_edge_gap_and_selectable_backdrop() {
    for profile in [CanvasProfile::workflow(), CanvasProfile::shader_graph()] {
        let mut g: Graph = Graph::new();
        let a = g.add_node(card(20., 200.));
        g.add_node(card(240., 200.));
        g.add_node(card(145., 300.));
        let container = g.add_node(
            card(190., 180.)
                .with_fixed_size(CanvasSize::new(450., 120.))
                .with_is_container(true)
                .with_z_index(-2),
        );
        let mut store = GraphStore::new(g);
        let mut engine = CanvasEngine::new(profile);
        engine.select_node(&store, Some(a));
        frame(&mut engine, &store);
        let result = key(&mut engine, &mut store, LogicalKey::ArrowRight, false);
        assert!(result.consumed && result.last_apply_outcome().cloned().is_none());
        assert_eq!(engine.view().selection().nodes.first(), Some(&container));
        assert!(
            engine.keyboard_focus_visible() && frame(&mut engine, &store).keyboard_focus_visible
        );
        send(
            &mut engine,
            &mut store,
            CanvasInput::PointerDown(pointer(ViewPoint::new(5., 5.), 1.)),
        );
        assert!(!engine.keyboard_focus_visible());
    }
}

#[test]
fn lineage_cycles_distinct_peers_then_steps_a_chain_and_clears_stale_cursor() {
    use LogicalKey::*;
    let mut g: Graph = Graph::new();
    let a = g.add_node(card(10., 250.));
    let b = g.add_node(card(250., 100.));
    let c = g.add_node(card(250., 350.));
    let d = g.add_node(card(500., 250.));
    let e = g.add_node(card(650., 250.));
    for (from, to) in [(a, c), (a, b), (a, b), (c, d), (b, d), (d, e)] {
        g.add_edge(Edge::between_nodes(from, to));
    }
    let mut store = GraphStore::new(g);
    let mut engine = CanvasEngine::new(CanvasProfile::workflow());
    engine.select_node(&store, Some(a));
    frame(&mut engine, &store);
    for (k, alt, next) in [
        (ArrowDown, true, b),
        (Char(']'), false, c),
        (Char('['), false, b),
        (ArrowDown, true, d),
        (ArrowDown, true, e),
        (ArrowUp, true, d),
        (ArrowUp, true, b),
        (Char('['), false, c),
    ] {
        assert!(key(&mut engine, &mut store, k, alt).consumed);
        assert_eq!(engine.view().selection().nodes.first(), Some(&next));
    }
    engine.select_node(&store, Some(e));
    engine.select_node(&store, Some(c));
    key(&mut engine, &mut store, Char(']'), false);
    assert_eq!(engine.view().selection().nodes.first(), Some(&c));
}

#[test]
fn derived_lineage_reveals_only_when_enabled_and_focus_tracks_input() {
    for reveal in [true, false] {
        let mut g: Graph = Graph::new();
        let root = g.add_node(card(20., 200.));
        let target = g.add_node(card(1400., 200.).with_branch_parent(root, 0));
        let mut store = GraphStore::new(g);
        let mut profile = CanvasProfile::mindmap();
        profile.scene.structural_connectors = StructuralConnectorMode::derived(EdgeRoute::Straight);
        profile.bindings.auto_reveal_keyboard_selection = reveal;
        let mut engine = CanvasEngine::new(profile);
        engine.select_node(&store, Some(root));
        frame(&mut engine, &store);
        let before = engine.viewport();
        key(&mut engine, &mut store, LogicalKey::ArrowDown, true);
        assert_eq!(engine.view().selection().nodes.first(), Some(&target));
        assert_eq!(engine.viewport_destination() != before, reveal);
        assert!(engine.keyboard_focus_visible());
        send(&mut engine, &mut store, CanvasInput::FocusLost);
        assert!(!engine.keyboard_focus_visible());
        key(&mut engine, &mut store, LogicalKey::ArrowUp, true);
        assert_eq!(engine.view().selection().nodes.first(), Some(&root));
        send(&mut engine, &mut store, CanvasInput::WindowBlur);
        assert!(!frame(&mut engine, &store).keyboard_focus_visible);
    }
}

#[test]
fn indicators_use_inset_border_cluster_and_prioritize_selected() {
    let mut g: Graph = Graph::new();
    g.add_node(card(100., 200.));
    g.add_node(card(750., 200.));
    let mut engine = CanvasEngine::default();
    let mut scene = SceneSettings::default();
    scene.offscreen_indicators = OffscreenIndicatorPolicy::standard();
    engine.set_scene_settings(scene);
    assert_eq!(
        frame(&mut engine, &GraphStore::new(g.clone()))
            .offscreen_indicators()
            .len(),
        0
    );
    let far = g.add_node(card(1500., 260.));
    g.add_node(card(1000., 260.));
    for y in [260., 265., 270.] {
        g.add_node(card(-500., y));
    }
    let store = GraphStore::new(g);
    engine.set_scene_settings(SceneSettings::default());
    assert_eq!(frame(&mut engine, &store).offscreen_indicators().len(), 0);
    engine.set_safe_insets(ViewInsets::all(20.));
    engine.select_node(&store, Some(far));
    engine.set_scene_settings(scene);
    let presented = frame(&mut engine, &store);
    let items = presented.offscreen_indicators();
    assert_eq!(items.len(), 2);
    assert_eq!(items[0].count, 2);
    assert_eq!(items[1].count, 3);
    assert!(items[0].includes_selected);
    assert_eq!(items[0].representative, far);
    assert_eq!(items[0].screen_pos, ViewPoint::new(759., 300.));
    assert_eq!(items[0].direction, ViewPoint::new(1., 0.));
    for selected_only in [false, true] {
        scene.offscreen_indicators = OffscreenIndicatorPolicy::Active {
            max_indicators: 1,
            cluster_distance_px: 48.,
            selected_only,
            include_containers: false,
        };
        engine.set_scene_settings(scene);
        let presented = frame(&mut engine, &store);
        let items = presented.offscreen_indicators();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].representative, far);
        assert_eq!(items[0].count, if selected_only { 1 } else { 2 });
    }
}

#[test]
fn accessibility_labels_include_counts_focus_and_fold_state() {
    use CanvasA11yElement as E;
    let mut graph: Graph = Graph::new();
    let id = graph.add_node(card(40., 40.));
    let mut item = frame(&mut CanvasEngine::default(), &GraphStore::new(graph))
        .foreground_nodes
        .remove(0);
    assert_eq!(
        default_a11y_label(E::Canvas {
            total_nodes: 4,
            selected_nodes: 1,
            total_edges: 1,
            zoom: 1.25
        }),
        "Canvas, 4 nodes, 1 selected, 1 edge, 125% zoom"
    );
    assert_eq!(
        default_a11y_label(E::Node {
            item: &item,
            title: Some(""),
            kind_label: None
        }),
        format!("Node {id}")
    );
    item.selected = true;
    item.collapsed = true;
    item.collapsed_descendant_count = 2;
    assert_eq!(
        default_a11y_label(E::Node {
            item: &item,
            title: Some(" Book "),
            kind_label: Some("Topic")
        }),
        "Book, Topic, selected, collapsed, 2 nodes hidden"
    );
    let mut selection = Selection::default();
    let announce = |selection: &Selection| {
        default_a11y_label(E::Selection {
            selection,
            focused_title: Some("Book"),
        })
    };
    assert_eq!(announce(&selection), "Selection cleared");
    selection.nodes.insert(id);
    assert_eq!(announce(&selection), "Book selected");
    selection.edges.insert(EdgeId::from_u64(1));
    selection.structural_branches.insert(id);
    assert_eq!(announce(&selection), "1 node and 2 edges selected");
}

#[test]
fn shift_respects_secondary_minimum_extent_and_alt_bypass() {
    for (dx, min_height, alt, expected) in [
        (-95., 64., false, 96.),
        (19., 64., true, 144.),
        // The effective minimum stays at 80. The extent allows growth to 96.
        (80., 100., false, 144.),
    ] {
        let mut g: Graph = Graph::new();
        let id = g.add_node(
            card(300., 220.).with_extent(NodeExtent::Rect(CanvasRect::new(
                p(100., 212.),
                CanvasSize::new(500., 96.),
            ))),
        );
        let mut store = GraphStore::new(g);
        let mut profile = resize_profile();
        profile.gestures.min_node_size.height = min_height;
        let mut engine = CanvasEngine::new(profile);
        engine.select_node(&store, Some(id));
        let plan = frame(&mut engine, &store);
        let at = plan
            .resize_handles()
            .iter()
            .find(|i| i.handle == ResizeHandle::Right)
            .unwrap()
            .screen_pos;
        send(
            &mut engine,
            &mut store,
            CanvasInput::PointerDown(pointer(at, 1.)),
        );
        let mut end = pointer(ViewPoint::new(at.x + dx, at.y), 1.1);
        end.modifiers.shift = true;
        end.modifiers.alt = alt;
        send(&mut engine, &mut store, CanvasInput::PointerMove(end));
        let rect = engine.presentation(&store).resizing_node.unwrap().rect;
        close(rect.size.width, expected);
        close(rect.size.height, expected / 1.5);
    }
}

#[test]
fn spatial_half_plane_fallback_and_tab_reveal_work_without_branch_edges() {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(card(120., 100.));
    let b = graph.add_node(card(190., 920.));
    let mut store = GraphStore::new(graph);
    let mut engine = CanvasEngine::new(CanvasProfile::workflow());
    engine.select_node(&store, Some(a));
    frame(&mut engine, &store);
    for key_name in [LogicalKey::ArrowRight, LogicalKey::Tab] {
        engine.set_viewport(ViewportTransform::default());
        engine.select_node(&store, Some(a));
        let effects = key(&mut engine, &mut store, key_name, false);
        assert!(effects.needs_tick && engine.keyboard_focus_visible());
        assert_eq!(engine.view().selection().nodes.first(), Some(&b));
        assert!(engine.viewport_destination().pan.y < 0.0);
    }
}

#[test]
fn deleting_the_keyboard_target_retires_its_pending_pan() {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(card(120., 100.));
    let b = graph.add_node(card(1600., 100.));
    let mut store = GraphStore::new(graph);
    let mut engine = CanvasEngine::new(CanvasProfile::workflow());
    engine.select_node(&store, Some(a));
    frame(&mut engine, &store);
    key(&mut engine, &mut store, LogicalKey::ArrowRight, false);
    assert!(engine.needs_tick());
    key(&mut engine, &mut store, LogicalKey::Delete, false);
    assert!(store.node(b).is_none());
    assert!(!engine.needs_tick());
}

#[test]
fn stationary_text_cursor_follows_selection_without_a_pointer_move() {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(card(120., 100.));
    let mut store = GraphStore::new(graph);
    let mut profile = CanvasProfile::workflow();
    profile.text = TextDragPolicy::SelectWhenSelected;
    let mut engine = CanvasEngine::new(profile);
    frame(&mut engine, &store);
    let mut ctx = InputContext::default();
    ctx.over_selectable_text = true;
    let hover = CanvasInput::PointerMove(pointer(ViewPoint::new(165., 140.), 1.));
    assert_ne!(
        engine.dispatch(&mut store, hover, ctx).cursor,
        Some(CursorHint::Text)
    );
    for selection in [Some(a), None] {
        engine.select_node(&store, selection);
        let changed = send(
            &mut engine,
            &mut store,
            CanvasInput::ModifiersChanged(ModifiersState::default()),
        );
        assert_eq!(
            changed.cursor == Some(CursorHint::Text),
            selection.is_some()
        );
    }
}

#[test]
fn horizontal_resize_preserves_untouched_sizing_and_fractional_height() {
    for handle in [ResizeHandle::Left, ResizeHandle::Right] {
        for height in [AxisSize::Auto, AxisSize::range(Some(50.), Some(100.))] {
            let mut graph: Graph = Graph::new();
            let id = graph.add_node(card(300., 100.).with_sizing(NodeSizing {
                fallback: None,
                width: AxisSize::fixed(160.),
                height,
            }));
            let mut store = GraphStore::new(graph);
            let mut profile = CanvasProfile::workflow();
            profile.scene.resize_handle_style = jellyflow::ResizeHandleStyle::EightHandles;
            let mut engine = CanvasEngine::new(profile);
            engine.select_node(&store, Some(id));
            let mount = engine.begin_frame(&store, SIZE);
            let plan = engine.finish_frame(
                &store,
                mount,
                [NodeMeasurement::new(
                    id,
                    CanvasSize::new(160., 80.1),
                    PortMeasurement::Unreported,
                )],
            );
            let at = plan
                .resize_handles()
                .iter()
                .find(|h| h.handle == handle)
                .unwrap()
                .screen_pos;
            send(
                &mut engine,
                &mut store,
                CanvasInput::PointerDown(pointer(at, 1.)),
            );
            let end = pointer(ViewPoint::new(at.x + 25., at.y + 15.), 1.1);
            send(&mut engine, &mut store, CanvasInput::PointerMove(end));
            let preview = engine.presentation(&store).resizing_node.unwrap();
            assert_eq!(preview.rect.size.height, 80.1);
            assert_eq!(preview.sizing.height, height);
            assert_ne!(preview.rect.size.width, 160.);
            send(&mut engine, &mut store, CanvasInput::PointerUp(end));
            assert_eq!(store.node(id).unwrap().sizing.height, height);
            assert_eq!(
                engine.view().node_rect(&store, id).unwrap().size.height,
                80.1
            );
        }
    }
}

fn unsnapped() -> CanvasProfile {
    let mut profile = CanvasProfile::workflow();
    profile.scene.resize_handle_style = ResizeHandleStyle::EightHandles;
    profile.gestures.grid_snap = None;
    profile.gestures.alignment_snap_px = None;
    profile.gestures.min_node_size = CanvasSize::new(120., 64.);
    profile
}

#[test]
fn shift_small_cards_grow_from_current_size_in_single_and_group_resizes() {
    for grouped in [false, true] {
        let mut graph: Graph = Graph::new();
        let [a, b] = [200., 360.]
            .map(|x| graph.add_node(card(x, 200.).with_fixed_size(CanvasSize::new(40., 40.))));
        let mut store = GraphStore::new(graph);
        let mut engine = CanvasEngine::new(unsnapped());
        let mut selection = Selection::default();
        selection.nodes.insert(a);
        if grouped {
            selection.nodes.insert(b);
        }
        engine.set_selection(&store, selection);
        let plan = frame(&mut engine, &store);
        let at = if grouped {
            plan.group_resize_handles()
                .iter()
                .find(|h| h.handle == ResizeHandle::Right)
                .unwrap()
                .screen_pos
        } else {
            plan.resize_handles()
                .iter()
                .find(|h| h.handle == ResizeHandle::Right)
                .unwrap()
                .screen_pos
        };
        let end = start(
            &mut engine,
            &mut store,
            at,
            if grouped { 50. } else { 10. },
            0.,
        );
        send(&mut engine, &mut store, CanvasInput::PointerUp(end));
        assert_eq!(store.node(a).unwrap().sizing, NodeSizing::fixed(50., 50.));
        if grouped {
            assert_eq!(store.node(b).unwrap().sizing, NodeSizing::fixed(50., 50.));
        }
    }
}

#[test]
fn shift_expands_only_a_growable_parent() {
    for grow in [false, true] {
        let mut graph: Graph = Graph::new();
        let bounds = CanvasRect::new(p(180., 160.), CanvasSize::new(160., 160.));
        let parent =
            graph.add_node(Node::container_frame("frame", bounds, ()).with_resizable(grow));
        let id = graph.add_node(
            card(200., 200.)
                .with_container(parent)
                .with_extent(NodeExtent::Container)
                .with_expand_container(true),
        );
        let mut store = GraphStore::new(graph);
        let mut engine = CanvasEngine::new(unsnapped());
        engine.select_node(&store, Some(id));
        let at = frame(&mut engine, &store)
            .resize_handles()
            .iter()
            .find(|h| h.handle == ResizeHandle::Right)
            .unwrap()
            .screen_pos;
        let end = start(&mut engine, &mut store, at, 60., 0.);
        let preview = engine.presentation(&store).resizing_node.unwrap();
        close(preview.rect.size.width, if grow { 180. } else { 140. });
        send(&mut engine, &mut store, CanvasInput::PointerUp(end));
        let after = engine.view().node_rect(&store, parent).unwrap();
        assert_eq!(after != bounds, grow);
        assert!(after.contains_rect(preview.rect));
    }
}

#[test]
fn shift_group_intersects_fixed_member_and_hidden_follower_extents() {
    for hidden in [false, true] {
        let mut graph: Graph = Graph::new();
        let [a, b] = [100., 300.].map(|x| graph.add_node(card(x, 160.)));
        let extent = CanvasRect::new(p(400., 80.), CanvasSize::new(200., 300.));
        let fixed = card(500., 160.)
            .with_fixed_size(CanvasSize::new(60., 60.))
            .with_resizable(false)
            .with_extent(NodeExtent::Rect(extent));
        let (owner, limited) = if hidden {
            let frame = graph.add_node(
                Node::container_frame(
                    "frame",
                    CanvasRect::new(p(470., 140.), CanvasSize::new(120., 120.)),
                    (),
                )
                .with_container_collapsed(true),
            );
            (frame, graph.add_node(fixed.with_container(frame)))
        } else {
            let id = graph.add_node(fixed);
            (id, id)
        };
        let mut store = GraphStore::new(graph);
        let mut engine = CanvasEngine::new(unsnapped());
        let mut selection = Selection::default();
        selection.nodes.extend([a, b, owner]);
        engine.set_selection(&store, selection);
        let at = frame(&mut engine, &store)
            .group_resize_handles()
            .iter()
            .find(|h| h.handle == ResizeHandle::Right)
            .unwrap()
            .screen_pos;
        let end = start(&mut engine, &mut store, at, 180., 0.);
        let group = engine.presentation(&store).group_resize.unwrap();
        assert!(group.nodes[&a].size.width > 120.);
        assert!(extent.contains_rect(group.nodes[&limited]));
        close(group.nodes[&limited].right(), extent.right());
        send(&mut engine, &mut store, CanvasInput::PointerUp(end));
        assert_eq!(
            store.node(limited).unwrap().pos,
            group.nodes[&limited].origin
        );
        assert_eq!(
            store.node(limited).unwrap().sizing,
            NodeSizing::fixed(60., 60.)
        );
    }
}

#[test]
fn dragging_a_settled_card_takes_over_a_selected_peers_drop_offset() {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(card(100., 100.));
    let b = graph.add_node(card(420., 100.));
    let mut store = GraphStore::new(graph);
    let mut profile = CanvasProfile::mindmap();
    profile.gestures.alignment_snap_px = None;
    let mut engine = CanvasEngine::new(profile);
    frame(&mut engine, &store);
    let at = |x, y| pointer(ViewPoint::new(x, y), 1.);
    send(
        &mut engine,
        &mut store,
        CanvasInput::PointerDown(at(460., 130.)),
    );
    send(
        &mut engine,
        &mut store,
        CanvasInput::PointerMove(at(490., 240.)),
    );
    let target = p(520., 330.);
    engine.dispatch_with_drop_handler(
        &mut store,
        CanvasInput::PointerUp(at(490., 240.)),
        InputContext::default(),
        |store, _, request| {
            let mut batch = request.default_batch;
            batch.changes = vec![GraphChange::MoveNodes(vec![(b, target)])];
            DropCommitOutcome::from_apply(store.apply_change_batch(&batch), true)
        },
    );
    assert_eq!(store.node(b).unwrap().pos, target);
    let mut selection = Selection::default();
    selection.nodes.extend([a, b]);
    engine.set_selection(&store, selection);
    frame(&mut engine, &store);
    send(
        &mut engine,
        &mut store,
        CanvasInput::PointerDown(at(140., 130.)),
    );
    send(&mut engine, &mut store, CanvasInput::Tick { dt_secs: 0.01 });
    let before = engine.presented_pos(b).unwrap();
    assert_ne!(before, target);
    send(
        &mut engine,
        &mut store,
        CanvasInput::PointerMove(at(170., 130.)),
    );
    assert_eq!(engine.presented_pos(a), Some(p(130., 100.)));
    assert!(
        engine
            .presented_pos(b)
            .unwrap()
            .distance_to(before + p(30., 0.))
            < 0.001
    );
    assert_eq!(store.node(b).unwrap().pos, target);
}

#[test]
fn vertical_resize_keeps_auto_width_across_remote_geometry_rebase() {
    let mut graph: Graph = Graph::new();
    let id = graph.add_node(card(100., 200.).with_sizing(NodeSizing {
        fallback: None,
        width: AxisSize::Auto,
        height: AxisSize::fixed(100.),
    }));
    let mut store = GraphStore::new(graph);
    let mut engine = CanvasEngine::new(unsnapped());
    engine.select_node(&store, Some(id));
    let mount = engine.begin_frame(&store, SIZE);
    let plan = engine.finish_frame(
        &store,
        mount,
        [NodeMeasurement::new(
            id,
            CanvasSize::new(80.1, 100.),
            PortMeasurement::Unreported,
        )],
    );
    let at = plan
        .resize_handles()
        .iter()
        .find(|h| h.handle == ResizeHandle::Bottom)
        .unwrap()
        .screen_pos;
    send(
        &mut engine,
        &mut store,
        CanvasInput::PointerDown(pointer(at, 1.)),
    );
    let end = pointer(ViewPoint::new(at.x + 12., at.y + 20.), 1.1);
    send(&mut engine, &mut store, CanvasInput::PointerMove(end));
    let (_, receipt) = store
        .remote_transaction(|tx| tx.move_nodes([(id, p(120., 240.))]))
        .unwrap();
    engine.sync_remote_receipt(&store, &receipt.unwrap());
    let preview = engine.presentation(&store).resizing_node.unwrap();
    assert_eq!(
        preview.rect,
        CanvasRect::new(p(120., 240.), CanvasSize::new(80.1, 120.))
    );
    assert_eq!(preview.sizing.width, AxisSize::Auto);
    send(&mut engine, &mut store, CanvasInput::PointerUp(end));
    assert_eq!(store.node(id).unwrap().sizing.width, AxisSize::Auto);
    assert_eq!(store.node(id).unwrap().pos, p(120., 240.));
}

#[test]
fn tab_policy_respects_both_boundaries_and_host_shortcuts() {
    let mut g: Graph = Graph::new();
    let a = g.add_node(card(30., 80.));
    let b = g.add_node(card(230., 80.));
    let mut s = GraphStore::new(g);
    let mut e = CanvasEngine::default();
    frame(&mut e, &s);
    let tab = |e: &mut CanvasEngine, s: &mut GraphStore, reverse| {
        send(
            e,
            s,
            CanvasInput::Key(KeySample::new(
                LogicalKey::Tab,
                ModifiersState::new(reverse, false, false, false, false),
            )),
        )
    };
    for (reverse, first, last) in [(false, a, b), (true, b, a)] {
        e.select_node(&s, None);
        e.set_tab_navigation_policy(TabNavigationPolicy::ExitAtBoundary);
        for id in [first, last] {
            assert!(tab(&mut e, &mut s, reverse).consumed);
            assert!(e.view().selection().nodes.contains(&id));
        }
        let exit = tab(&mut e, &mut s, reverse);
        assert!(!exit.consumed && exit.events.is_empty());
        assert!(e.view().selection().nodes.contains(&last));
        e.set_tab_navigation_policy(TabNavigationPolicy::CycleNodes);
        assert!(tab(&mut e, &mut s, reverse).consumed);
        assert!(e.view().selection().nodes.contains(&first));
        e.set_input_bindings(
            e.profile()
                .bindings
                .with_tab_navigation(TabNavigationPolicy::Host),
        );
        assert!(!tab(&mut e, &mut s, reverse).consumed);
        assert!(e.view().selection().nodes.contains(&first));
    }
    let mut bindings = e.profile().bindings;
    bindings.host_shortcut_policy = HostShortcutPolicy::EmitEvent;
    e.set_input_bindings(bindings);
    let fx = send(
        &mut e,
        &mut s,
        CanvasInput::Key(KeySample::new(
            LogicalKey::Char('d'),
            ModifiersState::new(false, false, true, false, true),
        )),
    );
    assert!(fx.consumed);
    assert!(
        fx.events
            .contains(&CanvasEvent::ShortcutRequested(HostShortcut::Duplicate))
    );
    assert_eq!(s.graph().nodes.len(), 2);
    let mut json = serde_json::to_value(bindings).unwrap();
    assert_eq!(json["tab_navigation"], "host");
    json.as_object_mut().unwrap().remove("tab_navigation");
    assert_eq!(
        serde_json::from_value::<InputBindings>(json)
            .unwrap()
            .tab_navigation,
        TabNavigationPolicy::CycleNodes
    );
}

#[test]
fn editor_lifecycle_focus_policy_and_document_ownership() {
    let mut g: Graph = Graph::new();
    let a = g.add_node(card(30., 80.));
    let mut s = GraphStore::new(g);
    let mut e = CanvasEngine::default();
    frame(&mut e, &s);
    let closed = |reason| CanvasEvent::EditingNodeChanged {
        previous: Some(a),
        current: None,
        reason,
    };
    for (policy, owned, focus) in [
        (EndEditFocusPolicy::Preserve, true, FocusEffect::NoChange),
        (
            EndEditFocusPolicy::default(),
            true,
            FocusEffect::RequestCanvas,
        ),
        (
            EndEditFocusPolicy::RestoreIfOwned,
            false,
            FocusEffect::NoChange,
        ),
        (
            EndEditFocusPolicy::RequestCanvas,
            false,
            FocusEffect::RequestCanvas,
        ),
    ] {
        assert!(
            e.begin_edit(a)
                .events
                .contains(&CanvasEvent::EditingNodeChanged {
                    previous: None,
                    current: Some(a),
                    reason: EditEndReason::Host
                })
        );
        assert!(e.begin_edit(a).events.is_empty());
        let end = e.end_edit(EditEndReason::Committed, policy, owned);
        assert_eq!(end.focus, focus);
        assert_eq!(end.events, [closed(EditEndReason::Committed)]);
        assert!(
            e.end_edit(EditEndReason::Host, policy, owned)
                .events
                .is_empty()
        );
    }
    for (input, reason) in [
        (
            CanvasInput::Key(KeySample::new(
                LogicalKey::Escape,
                ModifiersState::default(),
            )),
            EditEndReason::Cancelled,
        ),
        (CanvasInput::FocusLost, EditEndReason::FocusLost),
        (
            CanvasInput::PointerDown(pointer(ViewPoint::new(700., 550.), 2.)),
            EditEndReason::ClickedOutside,
        ),
    ] {
        e.begin_edit(a);
        assert!(send(&mut e, &mut s, input).events.contains(&closed(reason)));
        send(&mut e, &mut s, CanvasInput::PointerCancel);
    }
    e.begin_edit(a);
    e.set_view_node_hidden(&s, a, true);
    assert!(
        e.drain_pending_events()
            .contains(&closed(EditEndReason::TargetHidden))
    );
    e.set_view_node_hidden(&s, a, false);
    e.begin_edit(a);
    e.set_focus_root(&s, Some(a));
    assert!(
        e.drain_pending_events()
            .contains(&closed(EditEndReason::FocusRootChanged))
    );
    e.begin_edit(a);
    e.set_external_text_editing(true);
    let other: Graph = Graph::new();
    e.sync(&other);
    assert!(!e.is_text_editing());
    assert!(
        e.drain_pending_events()
            .contains(&closed(EditEndReason::DocumentChanged))
    );
}

#[test]
fn custom_tool_hover_and_effect_merging_preserve_latest_directives() {
    let mut s = GraphStore::new(Graph::<()>::new());
    let mut e = CanvasEngine::default();
    frame(&mut e, &s);
    let fx = e.set_tool_mode(ToolMode::Custom);
    assert_eq!(
        fx.events,
        [CanvasEvent::ToolModeChanged {
            previous: ToolMode::Select,
            current: ToolMode::Custom
        }]
    );
    assert!(e.set_tool_mode(ToolMode::Custom).events.is_empty());
    let vp = ViewportTransform::new(p(10., 20.), 2.).unwrap();
    e.set_viewport(vp);
    send(
        &mut e,
        &mut s,
        CanvasInput::PointerMove(pointer(ViewPoint::new(100., 120.), 0.)),
    );
    assert_eq!(e.hovered_canvas_point(), Some(p(40., 40.)));
    send(&mut e, &mut s, CanvasInput::PointerLeave);
    assert_eq!(e.hovered_canvas_point(), None);
    let mut merged = fx;
    merged.focus = FocusEffect::RequestCanvas;
    merged.capture = PointerCaptureEffect::Capture(PointerButton::Left);
    merged.viewport_timer = ViewportTimerAction::Schedule(ViewportSettleWake::new(None, 1, 0.2));
    merged.needs_tick = true;
    merged.apply_outcomes.push(ApplyOutcome::Noop);
    merged.merge(CanvasEffects::default());
    assert_eq!(
        merged.capture,
        PointerCaptureEffect::Capture(PointerButton::Left)
    );
    assert_eq!(
        merged.viewport_timer,
        ViewportTimerAction::Schedule(ViewportSettleWake::new(None, 1, 0.2))
    );
    let mut later = CanvasEffects::default();
    later.capture = PointerCaptureEffect::Release;
    later.needs_visual_frame = true;
    later.consumed = true;
    later.events.push(CanvasEvent::UndoConflict {
        undo: true,
        skipped_conflicted: 2,
    });
    later
        .apply_outcomes
        .push(ApplyOutcome::Rejected(CommitError::ReadOnly));
    let done = ViewportSettled::new(vp, SIZE, NodeLod::Full);
    later.events.push(CanvasEvent::ViewportSettled(done));
    later.viewport_timer = ViewportTimerAction::Cancel;
    merged.merge(later);
    assert!(merged.redraw && merged.consumed && merged.needs_tick && merged.needs_visual_frame);
    assert_eq!(
        merged.events.iter().rev().nth(1),
        Some(&CanvasEvent::UndoConflict {
            undo: true,
            skipped_conflicted: 2,
        })
    );
    assert_eq!(merged.focus, FocusEffect::RequestCanvas);
    assert_eq!(merged.capture, PointerCaptureEffect::Release);
    assert_eq!(
        merged.last_apply_outcome().cloned(),
        Some(ApplyOutcome::Rejected(CommitError::ReadOnly))
    );
    assert_eq!(
        merged
            .events
            .iter()
            .find_map(|event| if let CanvasEvent::ViewportSettled(value) = event {
                Some(*value)
            } else {
                None
            }),
        Some(done)
    );
}

#[test]
fn remote_hide_retires_the_editor_once() {
    let mut g: Graph = Graph::new();
    let a = g.add_node(card(30., 80.));
    let mut s = GraphStore::new(g);
    let mut e = CanvasEngine::default();
    e.sync(&s);
    e.begin_edit(a);
    let receipt = s
        .remote_transaction(|tx| tx.set_node_hidden(a, true))
        .unwrap()
        .1
        .unwrap();
    let fx = e.sync_remote_receipt(&s, &receipt);
    let event = CanvasEvent::EditingNodeChanged {
        previous: Some(a),
        current: None,
        reason: EditEndReason::TargetHidden,
    };
    assert_eq!(fx.events.iter().filter(|ev| **ev == event).count(), 1);
    e.sync(&s);
    assert!(e.drain_pending_events().is_empty());
}

#[test]
fn ignored_input_keeps_host_editor_notifications_available_for_draining() {
    let mut g: Graph = Graph::new();
    let id = g.add_node(card(30., 20.));
    let mut store = GraphStore::new(g);
    let mut e = CanvasEngine::default();
    frame(&mut e, &store);
    e.set_editing_node(Some(id));
    assert!(
        key(&mut e, &mut store, LogicalKey::Tab, false)
            .events
            .is_empty()
    );
    assert_eq!(
        e.drain_pending_events(),
        [CanvasEvent::EditingNodeChanged {
            previous: None,
            current: Some(id),
            reason: EditEndReason::Host
        }]
    );
    assert!(e.drain_pending_events().is_empty());
}
