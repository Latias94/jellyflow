use super::wires::WireStylePreset;
use super::{ShaderDemoState, ShaderGraphWorkspace, editing};
use crate::model::{
    NodeTemplate, PortType, ShaderNodeKind, ShaderStore, build_initial_shader_graph,
};
use gpui_kit::{
    AppContext as _, Context, EntityInputHandler as _, Focusable as _, KeyDownEvent, Keystroke,
    TestAppContext, VisualTestContext, Window, px, size,
};
use jellyflow::{
    AlignAxis, CanvasEvent, CanvasInput, CanvasPoint, CanvasProfile, DistributeAxis, EdgeRoute,
    EditPhase, GraphSource as _, InputContext, ModifiersState, PointerButton, PointerSample,
    ViewPoint, ViewSize, WireDrop,
};

fn with_workspace(
    cx: &mut TestAppContext,
    mode: ShaderDemoState,
    test: impl FnOnce(&mut ShaderGraphWorkspace, &mut Window, &mut Context<ShaderGraphWorkspace>),
) {
    cx.update(gpui_kit::init);
    cx.add_empty_window().update(|window, cx| {
        let app = cx.new(|cx| ShaderGraphWorkspace::new(mode, window, cx));
        app.update(cx, |app, cx| {
            app.canvas.update(cx, |canvas, cx| canvas.sync_now(cx));
            test(app, window, cx);
        });
    });
}

#[gpui_kit::test]
fn toolbar_dissolve_ignores_the_inspector_preview(cx: &mut TestAppContext) {
    with_workspace(cx, ShaderDemoState::Default, |app, window, cx| {
        assert_eq!(app.inspector_node(cx), Some(app.color_ramp_node));
        assert!(app.canvas.read(cx).selection().nodes.is_empty());
        app.dissolve_selection(window, cx);
        assert!(app.can_settle_initial_state(app.store.read(cx)));
        assert!(
            app.store
                .read(cx)
                .graph()
                .nodes
                .contains_key(&app.color_ramp_node)
        );
    });
}

#[gpui_kit::test]
fn dissolve_prunes_selection_drafts_search_and_preview(cx: &mut TestAppContext) {
    with_workspace(cx, ShaderDemoState::Default, |app, window, cx| {
        let id = app.color_ramp_node;
        app.begin_rename(id, window, cx);
        app.rename_input
            .update(cx, |input, cx| input.set_value("Draft", window, cx));
        app.toggle_search(window, cx);
        assert_eq!(
            app.rename.as_ref().map(|s| (s.target(), s.phase())),
            Some((id, EditPhase::Suspended))
        );
        app.search_input
            .update(cx, |input, cx| input.set_value("Color Ramp", window, cx));
        app.refresh_search(cx);
        assert_eq!(app.search.as_ref().unwrap().hits, [id]);
        let preview = app.cached_sphere.clone();
        app.dissolve_selection(window, cx);
        assert!(!app.store.read(cx).graph().nodes.contains_key(&id));
        assert!(app.canvas.read(cx).selection().nodes.is_empty());
        assert_eq!(app.inspector_node(cx), None);
        assert!(app.rename.is_none());
        assert!(app.search.as_ref().unwrap().hits.is_empty());
        assert_ne!(app.cached_sphere, preview);
        assert!(!app.cached_wgsl.contains("irid_ramp("));
        assert!(app.canvas.update(cx, |c, cx| c.undo(window, cx)));
        app.reconcile_document(cx);
        assert_eq!(app.cached_sphere, preview);
        assert_eq!(app.search.as_ref().unwrap().hits, [id]);
        assert!(!app.store.read(cx).can_undo());
    });
}

#[gpui_kit::test]
fn toolbar_dissolves_the_whole_selection_in_one_step(cx: &mut TestAppContext) {
    with_workspace(cx, ShaderDemoState::Shoal, |app, window, cx| {
        let graph = app.store.read(cx).graph();
        let wires = graph.edges.clone();
        let nodes: Vec<_> = graph
            .nodes
            .values()
            .filter(|node| matches!(node.data.kind, ShaderNodeKind::Reroute(_)))
            .map(|n| n.id)
            .collect();
        assert_eq!(nodes.len(), 2);
        app.canvas.update(cx, |canvas, cx| {
            canvas.select_nodes(nodes.iter().copied(), cx)
        });
        app.dissolve_selection(window, cx);
        let graph = app.store.read(cx).graph();
        assert!(nodes.iter().all(|id| !graph.nodes.contains_key(id)));
        assert!(graph.nodes.contains_key(&app.color_ramp_node));
        assert!(app.canvas.read(cx).selection().nodes.is_empty());
        assert_eq!(app.inspector_node(cx), None);
        assert!(app.store.update(cx, |s, _| s.undo()));
        assert_eq!(app.store.read(cx).graph().edges, wires);
        assert!(!app.store.read(cx).can_undo());
    });
}

#[gpui_kit::test]
fn delayed_fit_and_shoal_preserve_early_edits_and_redo(cx: &mut TestAppContext) {
    with_workspace(cx, ShaderDemoState::Shoal, |app, window, cx| {
        let node = app.color_ramp_node;
        app.store.update(cx, |s, _| {
            s.update_node_data(node, |data| data.title = "Edited".into())
                .unwrap();
        });
        let after_edit = app.store.read(cx).revisions();
        app.settle_initial_state(window, cx);
        assert_eq!(app.store.read(cx).revisions(), after_edit);
        assert!(app.store.update(cx, |s, _| s.undo()));
        let after_undo = app.store.read(cx).revisions();
        app.settle_initial_state(window, cx);
        assert_eq!(app.store.read(cx).revisions(), after_undo);
        assert!(app.store.update(cx, |s, _| s.redo()));
        assert_eq!(app.store.read(cx).graph().nodes[&node].data.title, "Edited");
        app.store.update(cx, |s, _| s.clear_history());
        let after_clear = app.store.read(cx).revisions();
        app.settle_initial_state(window, cx);
        assert_eq!(app.store.read(cx).revisions(), after_clear);
    });
}

#[gpui_kit::test]
fn clean_shoal_startup_leaves_no_undo_or_redo(cx: &mut TestAppContext) {
    with_workspace(cx, ShaderDemoState::Shoal, |app, window, cx| {
        app.settle_initial_state(window, cx);
        let store = app.store.read(cx);
        assert!(
            app.status_banner.starts_with("Shoal"),
            "{}",
            app.status_banner
        );
        assert_ne!(
            store.revisions().geometry,
            app.initial_document.revisions.geometry
        );
        assert!(!store.can_undo() && !store.can_redo());
        assert!(!app.can_settle_initial_state(&build_initial_shader_graph().store));
    });
}

fn key(value: &'static str) -> KeyDownEvent {
    KeyDownEvent {
        keystroke: Keystroke::parse(value).unwrap(),
        is_held: false,
        prefer_character_input: false,
    }
}

#[gpui_kit::test]
fn rename_draft_survives_shortcuts_search_and_reentry(cx: &mut TestAppContext) {
    with_workspace(cx, ShaderDemoState::Default, |app, window, cx| {
        let node = app.color_ramp_node;
        app.begin_rename(node, window, cx);
        app.rename_input
            .update(cx, |input, cx| input.set_value("Pearl", window, cx));
        app.handle_workspace_key(&key("ctrl-f"), window, cx);
        assert!(app.search.is_none());
        app.begin_rename(node, window, cx);
        assert_eq!(app.rename_input.read(cx).value().as_ref(), "Pearl");
        app.toggle_search(window, cx);
        assert!(app.search.is_some());
        app.toggle_search(window, cx);
        app.begin_rename(node, window, cx);
        assert_eq!(app.rename_input.read(cx).value().as_ref(), "Pearl");
        app.handle_workspace_key(
            &KeyDownEvent {
                prefer_character_input: true,
                ..key("escape")
            },
            window,
            cx,
        );
        assert_eq!(app.active_rename_target(), Some(node));
        app.handle_workspace_key(&key("escape"), window, cx);
        assert!(app.rename.is_none());
        app.begin_rename(node, window, cx);
        assert_ne!(app.rename_input.read(cx).value().as_ref(), "Pearl");
    });
}

#[gpui_kit::test]
fn composing_inputs_own_search_escape_and_enter(cx: &mut TestAppContext) {
    with_workspace(cx, ShaderDemoState::Default, |app, window, cx| {
        app.begin_rename(app.color_ramp_node, window, cx);
        for input in [app.rename_input.clone(), app.search_input.clone()] {
            let search = input == app.search_input;
            if search {
                app.toggle_search(window, cx);
            }
            input.update(cx, |input, cx| {
                input.focus(window, cx);
                input.replace_and_mark_text_in_range(None, "拼", None, window, cx);
            });
            for shortcut in ["escape", "ctrl-f", "enter"] {
                app.handle_workspace_key(&key(shortcut), window, cx);
                assert!(input.read(cx).is_composing());
                assert_eq!(app.search.is_some(), search);
                assert_eq!(app.active_rename_target().is_some(), !search);
            }
            input.update(cx, |input, cx| input.unmark_text(window, cx));
        }
    });
}

#[gpui_kit::test]
fn geometry_only_edits_keep_the_preview_and_wgsl(cx: &mut TestAppContext) {
    with_workspace(cx, ShaderDemoState::Default, |app, _, cx| {
        let sphere = app.cached_sphere.as_ptr();
        let wgsl = app.cached_wgsl.as_ptr();
        let node = app
            .store
            .read(cx)
            .graph()
            .nodes
            .values()
            .find(|node| node.data.kind == ShaderNodeKind::Time)
            .unwrap()
            .id;
        app.store.update(cx, |s, _| {
            s.move_nodes([(node, CanvasPoint::new(-200., -100.))])
                .unwrap()
        });
        app.reconcile_document(cx);
        app.cycle_wire_style(cx);
        assert_eq!(app.cached_sphere.as_ptr(), sphere);
        assert_eq!(app.cached_wgsl.as_ptr(), wgsl);
        assert_eq!(
            app.cached_wgsl,
            crate::model::generate_wgsl(app.store.read(cx).graph())
        );
    });
}

#[gpui_kit::test]
fn routing_follows_undo_redo_and_preserves_overrides(cx: &mut TestAppContext) {
    with_workspace(cx, ShaderDemoState::Default, |app, window, cx| {
        let id = app.cut_target_edges[0];
        let route = EdgeRoute::bezier_with_curvature(0.44);
        let path = vec![CanvasPoint::new(48., 50.)];
        app.store.update(cx, |s, _| {
            s.set_edge_route(id, route, Some(path.clone())).unwrap()
        });
        app.cycle_wire_style(cx);
        assert_eq!(app.wire_preset, WireStylePreset::Taut);
        assert!(app.canvas.update(cx, |canvas, cx| canvas.undo(window, cx)));
        app.reconcile_document(cx);
        assert_eq!(app.wire_preset, WireStylePreset::Noodle);
        assert!(app.canvas.update(cx, |canvas, cx| canvas.redo(window, cx)));
        app.reconcile_document(cx);
        assert_eq!(app.wire_preset, WireStylePreset::Taut);
        app.cycle_wire_style(cx);
        assert_eq!(app.wire_preset, WireStylePreset::Step);
        app.cycle_wire_style(cx);
        let original = &app.store.read(cx).graph().edges[&id];
        assert_eq!(original.route, route);
        assert_eq!(original.waypoints, path);
    });
}

#[gpui_kit::test]
fn wire_cycle_sets_new_routes_without_managed_wires(cx: &mut TestAppContext) {
    with_workspace(cx, ShaderDemoState::Default, |app, _, cx| {
        let edges = &app.store.read(cx).graph().edges;
        let wire = edges.values().next().unwrap();
        let (jellyflow::EdgeAnchor::Port(out), jellyflow::EdgeAnchor::Port(input)) =
            (wire.source_anchor, wire.target_anchor)
        else {
            panic!()
        };
        let edges = edges.keys().copied().collect::<Vec<_>>();
        app.store.update(cx, |s, _| s.delete([], edges));
        app.cycle_wire_style(cx);
        app.reconcile_document(cx);
        assert_eq!(app.wire_preset, WireStylePreset::Taut);
        let edge = app
            .store
            .update(cx, |s, _| s.connect_ports(out, input).unwrap().0);
        assert_eq!(
            app.store.read(cx).graph().edges[&edge].route,
            EdgeRoute::shader_taut()
        );
        let path = vec![CanvasPoint::new(26., 40.)];
        app.store.update(cx, |s, _| {
            s.set_edge_route(edge, EdgeRoute::polyline(), Some(path.clone()))
                .unwrap()
        });
        app.reconcile_document(cx);
        app.cycle_wire_style(cx);
        assert_eq!(app.wire_preset, WireStylePreset::Step);
        assert_eq!(app.store.read(cx).graph().edges[&edge].waypoints, path);
    });
}

#[gpui_kit::test]
fn parameter_step_after_undo_starts_a_new_burst(cx: &mut TestAppContext) {
    with_workspace(cx, ShaderDemoState::Default, |app, window, cx| {
        let node = app.color_ramp_node;
        app.nudge_param(node, false, 1., cx);
        let first = app.store.read(cx).graph().nodes[&node].data.param_a;
        app.nudge_param(node, false, -1., cx);
        assert!(app.canvas.update(cx, |c, cx| c.undo(window, cx)));
        app.nudge_param(node, false, 1., cx);
        assert!(!app.store.read(cx).can_redo());
        assert!(app.store.update(cx, |s, _| s.undo()));
        assert_eq!(app.store.read(cx).graph().nodes[&node].data.param_a, first);
        assert!(app.store.read(cx).can_undo());
    });
}

#[gpui_kit::test]
fn parameter_bursts_coalesce_and_bounds_preserve_redo(cx: &mut TestAppContext) {
    with_workspace(cx, ShaderDemoState::Default, |app, _, cx| {
        let node = app.store.read(cx).graph().ports[&app.noise_out_port].node;
        for _ in 0..2 {
            app.nudge_param(node, false, 1., cx);
        }
        assert_eq!(app.store.read(cx).graph().nodes[&node].data.param_a, 6.);
        app.nudge_param(node, true, 1., cx);
        assert!(app.store.update(cx, |s, _| s.undo()));
        let version = app.store.read(cx).revisions();
        app.nudge_param(node, false, 1., cx);
        assert_eq!(app.store.read(cx).revisions(), version);
        assert!(app.store.read(cx).can_redo());
        assert!(app.store.update(cx, |s, _| s.undo()));
        assert_eq!(app.store.read(cx).graph().nodes[&node].data.param_a, 4.);
        assert!(!app.store.read(cx).can_undo());
        for _ in 0..3 {
            app.nudge_param(node, false, -1., cx);
        }
        let version = app.store.read(cx).revisions();
        app.nudge_param(node, false, -1., cx);
        assert_eq!(app.store.read(cx).revisions(), version);
    });
}

#[gpui_kit::test]
fn custom_group_membership_is_live_in_the_inspector_and_search(cx: &mut TestAppContext) {
    with_workspace(cx, ShaderDemoState::Default, |app, _, cx| {
        let a = app.color_ramp_node;
        let b = app.store.read(cx).graph().ports[&app.noise_out_port].node;
        app.canvas.update(cx, |c, cx| c.select_nodes([a, b], cx));
        app.wrap_selection_in_group(cx);
        let group = app.store.read(cx).graph().nodes[&a].container.unwrap();
        let check = |store: &ShaderStore, subtitle: &str| {
            assert_eq!(
                store.graph().nodes[&group]
                    .data
                    .display_subtitle(store, group),
                subtitle
            );
            assert_eq!(editing::shader_search_hits(store, subtitle), [group]);
        };
        check(app.store.read(cx), "2 nodes");
        app.store
            .update(cx, |s, _| s.set_container(b, None).unwrap());
        check(app.store.read(cx), "1 node");
        app.store.update(cx, |s, _| s.delete([a], []));
        check(app.store.read(cx), "0 nodes");
        app.store.update(cx, |s, _| s.undo());
        check(app.store.read(cx), "1 node");
    });
}

fn drop_noise_wire(store: &mut ShaderStore, port: jellyflow::PortId) -> WireDrop {
    let mut engine = jellyflow::CanvasEngine::new(CanvasProfile::shader_graph());
    let size = ViewSize::new(1760., 940.);
    let mount = engine.begin_frame(store, size);
    engine.finish_frame(store, mount, []);
    let start = engine.view().port_anchor(store, port).unwrap().point;
    let start = engine.viewport().screen_point_for_canvas(start).unwrap();
    let end = ViewPoint::new(1500., 80.);
    let sample = |pt| {
        PointerSample::new(
            pt,
            PointerButton::Left,
            ModifiersState::default(),
            size,
            0.,
            1,
        )
    };
    for input in [
        CanvasInput::PointerDown(sample(start)),
        CanvasInput::PointerMove(sample(end)),
        CanvasInput::PointerUp(sample(end)),
    ] {
        let effects = engine.dispatch(store, input, InputContext::default());
        for event in effects.events {
            if let CanvasEvent::WireDropped(wire) = event {
                return wire;
            }
        }
    }
    panic!("Expected a wire drop over empty canvas");
}

#[gpui_kit::test]
fn quick_add_restores_focus_and_uses_the_undone_route(cx: &mut TestAppContext) {
    with_workspace(cx, ShaderDemoState::Default, |app, window, cx| {
        app.cycle_wire_style(cx);
        assert!(app.canvas.update(cx, |canvas, cx| canvas.undo(window, cx)));
        app.reconcile_document(cx);
        let wire = app
            .store
            .update(cx, |s, _| drop_noise_wire(s, app.noise_out_port));
        let focus = app.canvas.read(cx).focus_handle(cx);
        app.open_quick_add_for_wire(wire, window, cx);
        app.dismiss_quick_add(window, cx);
        assert!(focus.is_focused(window));
        app.open_quick_add_for_wire(wire, window, cx);
        app.quick_add.as_mut().unwrap().query = "inv".into();
        app.commit_quick_add(NodeTemplate::Reroute(PortType::Texture2D), window, cx);
        assert!(focus.is_focused(window));
        assert_eq!(app.quick_add.as_ref().unwrap().query, "inv");
        assert!(app.store.read(cx).can_redo());
        app.commit_quick_add(NodeTemplate::Invert, window, cx);
        assert!(app.quick_add.is_none());
        assert!(focus.is_focused(window));
        let graph = app.store.read(cx).graph();
        let id = app.inspector_node(cx).unwrap();
        assert_eq!(graph.nodes[&id].data.kind, ShaderNodeKind::Invert);
        assert_eq!(
            graph.edges.values().find(|e| e.target == id).unwrap().route,
            EdgeRoute::shader_noodle()
        );
    });
}

#[gpui_kit::test]
fn quick_add_transaction_failure_keeps_filter_and_rolls_back(cx: &mut TestAppContext) {
    with_workspace(cx, ShaderDemoState::Default, |app, window, cx| {
        let wire = app
            .store
            .update(cx, |store, _| drop_noise_wire(store, app.noise_out_port));
        app.open_quick_add_for_wire(wire, window, cx);
        app.quick_add.as_mut().unwrap().query = "inv".into();
        app.store
            .update(cx, |store, _| store.delete([wire.from.node], []));
        let count = app.store.read(cx).node_count();
        app.commit_quick_add(NodeTemplate::Invert, window, cx);
        assert_eq!(app.store.read(cx).node_count(), count);
        assert!(app.canvas.read(cx).focus_handle(cx).is_focused(window));
        assert_eq!(app.quick_add.as_ref().unwrap().query, "inv");
        assert!(app.status_banner.starts_with("Cannot add"));
        assert!(app.store.update(cx, |store, _| store.undo()));
        assert!(
            app.store
                .read(cx)
                .graph()
                .nodes
                .contains_key(&wire.from.node)
        );
    });
}

#[gpui_kit::test]
fn detached_editor_preserves_the_draft_without_blocking_canvas_shortcuts(cx: &mut TestAppContext) {
    with_workspace(cx, ShaderDemoState::Default, |app, window, cx| {
        let id = app.color_ramp_node;
        app.begin_rename(id, window, cx);
        app.rename_input
            .update(cx, |input, cx| input.set_value("Detached", window, cx));
        app.canvas
            .update(cx, |canvas, cx| canvas.set_editing_node(None, cx));
        app.focus_canvas(window, cx);
        app.handle_workspace_key(&key("ctrl-f"), window, cx);
        assert!(app.search.is_some());
        assert_eq!(
            app.rename
                .as_ref()
                .map(|s| (s.target(), s.phase(), s.draft().as_str())),
            Some((id, EditPhase::Suspended, "Detached"))
        );
        app.begin_rename(id, window, cx);
        assert_eq!(app.rename_input.read(cx).value().as_ref(), "Detached");
    });
}

#[gpui_kit::test]
fn rename_blur_suspends_the_draft_with_the_same_node_selected(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let window = cx.open_window(size(px(1480.), px(900.)), |window, cx| {
        ShaderGraphWorkspace::new(ShaderDemoState::Default, window, cx)
    });
    let mut vcx = VisualTestContext::from_window(window.into(), cx);
    vcx.update(|window, _| window.activate_window());
    vcx.run_until_parked();
    window
        .update(&mut vcx, |app, window, cx| {
            app.begin_rename(app.color_ramp_node, window, cx);
            app.rename_input
                .update(cx, |input, cx| input.set_value("Pearl", window, cx));
        })
        .unwrap();
    vcx.run_until_parked();
    window
        .update(&mut vcx, |app, window, cx| {
            assert!(
                app.rename_input
                    .read(cx)
                    .focus_handle(cx)
                    .is_focused(window)
            );
            app.focus_canvas(window, cx);
        })
        .unwrap();
    vcx.run_until_parked();
    window
        .update(&mut vcx, |app, window, cx| {
            assert_eq!(app.active_rename_target(), None);
            assert_eq!(app.canvas.read(cx).editing_node(), None);
            assert!(
                app.canvas
                    .read(cx)
                    .selection()
                    .nodes
                    .contains(&app.color_ramp_node)
            );
            app.begin_rename(app.color_ramp_node, window, cx);
            assert_eq!(app.rename_input.read(cx).value().as_ref(), "Pearl");
        })
        .unwrap();
}

#[gpui_kit::test]
fn core_align_distribute_and_stamped_shoal_layout_undo_cleanly(cx: &mut TestAppContext) {
    with_workspace(cx, ShaderDemoState::Default, |app, window, cx| {
        let positions = |store: &ShaderStore| -> std::collections::BTreeMap<_, _> {
            store
                .graph()
                .nodes
                .iter()
                .map(|(&id, node)| (id, node.pos))
                .collect()
        };
        let mut targets: Vec<_> = app
            .store
            .read(cx)
            .graph()
            .nodes
            .values()
            .filter(|n| {
                !n.data.is_comment_group() && !matches!(n.data.kind, ShaderNodeKind::Reroute(_))
            })
            .map(|n| (n.pos.x as i32, n.id))
            .collect();
        targets.sort_unstable();
        targets.dedup_by_key(|(x, _)| *x);
        let targets: Vec<_> = targets.into_iter().take(3).map(|(_, id)| id).collect();
        assert_eq!(targets.len(), 3);
        let original = positions(app.store.read(cx));
        app.canvas
            .update(cx, |c, cx| c.select_nodes(targets.iter().copied(), cx));
        app.run_alignment(AlignAxis::Left, window, cx);
        let rect_left = |id, cx: &Context<ShaderGraphWorkspace>| {
            app.canvas
                .read(cx)
                .engine()
                .view()
                .node_rect(app.store.read(cx), id)
                .unwrap()
                .left()
        };
        let left_x = rect_left(targets[0], cx);
        for &id in &targets[1..] {
            assert!((rect_left(id, cx) - left_x).abs() < 0.01);
        }
        assert!(app.canvas.update(cx, |c, cx| c.undo(window, cx)));
        assert_eq!(positions(app.store.read(cx)), original);

        app.run_distribute(DistributeAxis::Horizontal, window, cx);
        assert!(app.canvas.update(cx, |c, cx| c.undo(window, cx)));
        assert_eq!(positions(app.store.read(cx)), original);

        app.run_shoal_dag_layout(window, cx);
        assert_ne!(positions(app.store.read(cx)), original);
        assert!(app.canvas.update(cx, |c, cx| c.undo(window, cx)));
        assert_eq!(positions(app.store.read(cx)), original);
        assert!(app.canvas.update(cx, |c, cx| c.redo(window, cx)));
        assert_ne!(positions(app.store.read(cx)), original);
    });
}

#[gpui_kit::test]
fn quick_add_rejects_an_externally_reconnected_edge_atomically(cx: &mut TestAppContext) {
    use jellyflow::{ConnectionEndpoint, EdgeEndpoint};
    with_workspace(cx, ShaderDemoState::Default, |app, window, cx| {
        let mut wire = app
            .store
            .update(cx, |s, _| drop_noise_wire(s, app.noise_out_port));
        let graph = app.store.read(cx).graph();
        let id = graph
            .edges
            .values()
            .find(|edge| edge.target == app.color_ramp_node && edge.source == wire.from.node)
            .unwrap()
            .id;
        wire.reconnecting_edge = Some((id, EdgeEndpoint::Target));
        app.open_quick_add_for_wire(wire, window, cx);
        let menu = app.quick_add.as_ref().unwrap().clone();
        app.store.update(cx, |store, _| {
            assert!(menu.origin_exists(store));
            let (node, ports) =
                NodeTemplate::Invert.build_node_and_ports(jellyflow::CanvasPoint::new(1200., 500.));
            let input = ports
                .iter()
                .find(|p| p.direction == jellyflow::PortDirection::In)
                .unwrap();
            let endpoint = ConnectionEndpoint::port(node.id, input.id);
            store
                .transaction(|tx| {
                    tx.add_node_with_ports(node, ports)?;
                    Ok(())
                })
                .unwrap();
            store.reconnect(id, EdgeEndpoint::Target, endpoint).unwrap();
            assert!(!menu.origin_exists(store));
            let before = (
                store.revisions(),
                store.graph().nodes.len(),
                store.graph().ports.len(),
                store.graph().edges.clone(),
            );
            assert!(
                menu.spawn_connected(store, NodeTemplate::Invert)
                    .unwrap_err()
                    .contains("Reconnect edge changed")
            );
            assert_eq!(
                (
                    store.revisions(),
                    store.graph().nodes.len(),
                    store.graph().ports.len(),
                    store.graph().edges.clone()
                ),
                before
            );
            assert!(store.undo());
            assert!(menu.origin_exists(store));
        });
    });
}
