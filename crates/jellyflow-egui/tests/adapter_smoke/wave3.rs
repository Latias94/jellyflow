use super::support::{
    button, card, copied_text, key, raw_frame, run_frame, step_canvas, store_with_graph_clipboard,
};
use egui::{Event, Key, Modifiers, Rect, Sense, Vec2, pos2, vec2};
use jellyflow::{
    AxisSize, CanvasA11yFormatter, CanvasEvent, CanvasPart, CanvasPoint, CanvasSize,
    EndEditFocusPolicy, FocusOptions, Graph, GraphStore, HandlePosition, HostShortcut,
    HostShortcutPolicy, MiniMapPlacement, Node, NodeLod, NodeSizing, OffscreenIndicatorPolicy,
    Port, PortDirection, TabNavigationPolicy, ViewportTransition,
};
use jellyflow_egui::{
    CanvasAppearance, FlowCanvasCallbacks, FlowCanvasState, NodeRenderContext, ime_state,
    key_sample_from_event,
};

#[test]
fn motion_sources_remain_independent_across_camera_and_resize() {
    let ctx = egui::Context::default();
    let mut store = store_with_graph_clipboard();
    let mut canvas = FlowCanvasState::default().with_host_reduce_motion(true);
    step_canvas(&ctx, &mut canvas, &mut store, 0., vec![]);
    assert!(canvas.host_reduce_motion() && canvas.is_motion_disabled());
    assert!(!canvas.engine.system_reduce_motion());
    canvas.reduce_motion = true;
    canvas.set_host_reduce_motion(false);
    assert!(canvas.engine.system_reduce_motion() && canvas.is_motion_disabled());
    canvas.reduce_motion = false;
    assert!(canvas.zoom_at(pos2(160., 120.), 1.5, Some(ViewportTransition::millis(500))));
    assert!(canvas.is_camera_active() && !canvas.is_viewport_settling());
    assert!(!canvas.is_drag_preview_animating() && !canvas.is_layout_transition_active());
    canvas.set_host_reduce_motion(true);
    assert!(!canvas.is_camera_active());
    let snapped = step_canvas(&ctx, &mut canvas, &mut store, 0.1, vec![]);
    assert_eq!(snapped.viewport_settled().unwrap().viewport.zoom, 1.5);
    canvas.set_host_reduce_motion(false);
    let mut raw = raw_frame(0.2, vec![]);
    raw.screen_rect = Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(680., 480.)));
    run_frame(&ctx, raw, |ui| {
        canvas.show(ui, &mut store, &mut FlowCanvasCallbacks::new(&mut card));
    });
    assert!(!canvas.is_camera_active() && canvas.is_viewport_settling());
}

#[test]
fn direct_commands_report_ordered_receipts_even_when_shortcuts_are_host_owned() {
    let ctx = egui::Context::default();
    let mut store = store_with_graph_clipboard();
    let id = *store.graph().nodes.keys().next().unwrap();
    let mut canvas = FlowCanvasState::default();
    let mut bindings = canvas.engine.profile().bindings;
    bindings.host_shortcut_policy = HostShortcutPolicy::EmitEvent;
    canvas.set_input_bindings(bindings);
    assert!(canvas.select_all(&store));
    assert!(!canvas.select_all(&store));
    step_canvas(&ctx, &mut canvas, &mut store, 0., vec![]);
    canvas.request_focus(&ctx);
    let response = step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        0.1,
        vec![
            key(Key::V, Modifiers::COMMAND, true),
            Event::Paste("text".into()),
            key(Key::V, Modifiers::COMMAND, false),
            key(Key::D, Modifiers::COMMAND, true),
        ],
    );
    assert_eq!(
        response.events,
        [
            CanvasEvent::ShortcutRequested(HostShortcut::Paste),
            CanvasEvent::ShortcutRequested(HostShortcut::Duplicate)
        ]
    );
    assert!(!response.changed && response.paste_request.is_none());
    assert!(canvas.copy_selection(&mut store));
    assert!(canvas.paste_clipboard(&mut store));
    assert!(canvas.duplicate_selection(&mut store));
    assert!(canvas.delete_selection(&mut store));
    assert!(canvas.undo(&mut store));
    assert!(canvas.redo(&mut store));
    canvas.select_node(&store, Some(id));
    assert!(canvas.cut_selection(&mut store));
    let result = step_canvas(&ctx, &mut canvas, &mut store, 0.2, vec![]);
    assert!(result.changed);
    assert_eq!(result.committed_receipts.len(), 6);
    for pair in result.committed_receipts.windows(2) {
        assert_eq!(Some(pair[0].revisions), pair[1].base_revisions);
    }
    assert!(
        step_canvas(&ctx, &mut canvas, &mut store, 0.3, vec![])
            .committed_receipts
            .is_empty()
    );
}

#[test]
fn sibling_widgets_do_not_shift_card_ids_or_steal_shared_document_paste() {
    let ctx = egui::Context::default();
    let mut store = store_with_graph_clipboard();
    let mut left = FlowCanvasState::default().with_id_salt("left");
    let mut right = FlowCanvasState::default();
    left.select_all(&store);
    let mut first = None;
    for (time, events) in [
        (0., vec![]),
        (0.1, vec![Event::Copy]),
        (0.2, vec![Event::Paste("unchanged native text".into())]),
    ] {
        let output = run_frame(&ctx, raw_frame(time, events), |ui| {
            if time > 0. {
                let _ = ui.button("Sibling");
            }
            ui.columns(2, |columns| {
                let mut child_id = None;
                let mut render =
                    |ui: &mut egui::Ui, store: &GraphStore, node: &mut NodeRenderContext<'_>| {
                        child_id = Some(ui.unique_id());
                        card(ui, store, node);
                    };
                let a = left.show(
                    &mut columns[0],
                    &mut store,
                    &mut FlowCanvasCallbacks::new(&mut render),
                );
                let b = right.show_with_id(
                    &mut columns[1],
                    "right",
                    &mut store,
                    &mut FlowCanvasCallbacks::new(&mut card),
                );
                let ids = (a.response.id, b.response.id, child_id.unwrap());
                assert_eq!(*first.get_or_insert(ids), ids);
                if time == 0. {
                    a.response.request_focus();
                }
                if time == 0.1 {
                    assert!(a.events.contains(&CanvasEvent::ClipboardCopied));
                    b.response.request_focus();
                }
                if time == 0.2 {
                    assert!(b.changed && b.paste_request.is_none());
                    assert!(!a.changed);
                }
            });
        });
        assert!(copied_text(&output).is_none());
    }
    assert_eq!(store.graph().nodes.len(), 2);
}

#[test]
fn async_edit_end_preserves_another_editors_focus_and_composition() {
    let ctx = egui::Context::default();
    let mut store = store_with_graph_clipboard();
    let id = *store.graph().nodes.keys().next().unwrap();
    let mut a = FlowCanvasState::default().with_id_salt("a");
    let mut b = FlowCanvasState::default().with_id_salt("b");
    a.select_node(&store, Some(id));
    b.select_node(&store, Some(id));
    a.begin_edit(id);
    b.begin_edit(id);
    let composing = Event::Ime(egui::ImeEvent::Preedit {
        text: "preedit".into(),
        active_range_chars: None,
    });
    run_frame(&ctx, raw_frame(0., vec![composing]), |ui| {
        ui.columns(2, |panes| {
            let mut editor = |ui: &mut egui::Ui, _: &GraphStore, _: &mut NodeRenderContext<'_>| {
                ui.text_edit_singleline(&mut String::new()).request_focus();
            };
            a.show(
                &mut panes[0],
                &mut store,
                &mut FlowCanvasCallbacks::new(&mut editor),
            );
            b.show(
                &mut panes[1],
                &mut store,
                &mut FlowCanvasCallbacks::new(&mut editor),
            );
        });
        let owner = ctx.memory(|m| m.focused()).unwrap();
        a.end_edit_with_policy(&ctx, EndEditFocusPolicy::RestoreIfOwned);
        assert_eq!(ctx.memory(|m| m.focused()), Some(owner));
        assert!(ime_state(&ctx).active);
        b.end_edit_with_policy(&ctx, EndEditFocusPolicy::Preserve);
        assert_eq!(ctx.memory(|m| m.focused()), Some(owner));
    });
}

#[test]
fn tab_at_the_last_node_only_wraps_in_cycle_mode() {
    for policy in [
        TabNavigationPolicy::Host,
        TabNavigationPolicy::ExitAtBoundary,
        TabNavigationPolicy::CycleNodes,
    ] {
        let ctx = egui::Context::default();
        let mut store = store_with_graph_clipboard();
        let mut canvas = FlowCanvasState::default();
        canvas.set_tab_navigation_policy(policy);
        canvas.select_all(&store);
        for frame in 0..3 {
            let events = if frame == 2 {
                vec![key(Key::Tab, Modifiers::NONE, true)]
            } else {
                vec![]
            };
            run_frame(&ctx, raw_frame(frame as f64, events), |ui| {
                ui.columns(2, |panes| {
                    let r = canvas.show(
                        &mut panes[0],
                        &mut store,
                        &mut FlowCanvasCallbacks::new(&mut card),
                    );
                    if frame == 0 {
                        r.response.request_focus();
                    }
                    let next = panes[1].button("Next");
                    if frame == 2 {
                        assert_eq!(
                            next.has_focus(),
                            policy != TabNavigationPolicy::CycleNodes,
                            "{policy:?}"
                        );
                    }
                });
            });
        }
    }
    for (k, c) in [
        (Key::B, 'b'),
        (Key::V, 'v'),
        (Key::M, 'm'),
        (Key::Num4, '4'),
        (Key::Num9, '9'),
    ] {
        assert_eq!(
            key_sample_from_event(&key(k, Modifiers::NONE, true))
                .unwrap()
                .key,
            jellyflow::LogicalKey::Char(c)
        );
    }
}

#[test]
fn tab_exits_only_after_the_last_or_first_node() {
    for reverse in [false, true] {
        let ctx = egui::Context::default();
        let mut graph = Graph::new();
        let mut nodes = [30., 130., 230.].map(|y| {
            graph.add_node(
                Node::new("card", CanvasPoint::new(10., y), ())
                    .with_fixed_size(CanvasSize::new(100., 60.)),
            )
        });
        if reverse {
            nodes.reverse();
        }
        let mut store = GraphStore::new(graph);
        let mut canvas = FlowCanvasState::default();
        canvas.set_tab_navigation_policy(TabNavigationPolicy::ExitAtBoundary);
        canvas.select_node(&store, Some(nodes[0]));
        let mods = if reverse {
            Modifiers::SHIFT
        } else {
            Modifiers::NONE
        };
        for frame in 0..=4 {
            let events = if (1..=3).contains(&frame) {
                vec![key(Key::Tab, mods, true), key(Key::Tab, mods, false)]
            } else {
                vec![]
            };
            run_frame(&ctx, raw_frame(frame as f64, events), |ui| {
                ui.columns(3, |panes| {
                    let previous = panes[0].button("Previous");
                    let response = canvas
                        .show(
                            &mut panes[1],
                            &mut store,
                            &mut FlowCanvasCallbacks::new(&mut card),
                        )
                        .response;
                    let next = panes[2].button("Next");
                    if frame == 0 {
                        response.request_focus();
                    }
                    if frame < 3 {
                        assert!(response.has_focus());
                    }
                    if frame == 4 {
                        assert_eq!(previous.has_focus(), reverse);
                        assert_eq!(next.has_focus(), !reverse);
                    }
                });
            });
            assert!(
                canvas
                    .engine
                    .view()
                    .selection()
                    .nodes
                    .contains(&nodes[frame.min(2)])
            );
        }
    }
}

#[test]
fn settling_keyboard_zoom_reports_the_user_transform_once() {
    let ctx = egui::Context::default();
    let mut canvas = FlowCanvasState::default();
    let mut store = GraphStore::default();
    step_canvas(&ctx, &mut canvas, &mut store, 0., vec![])
        .response
        .request_focus();
    step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        0.1,
        vec![key(Key::Plus, Modifiers::COMMAND, true)],
    );
    assert!(canvas.is_camera_active());
    let destination = canvas.engine.viewport_destination();
    canvas.settle_animations();
    let result = step_canvas(&ctx, &mut canvas, &mut store, 0.2, vec![]);
    let changes: Vec<_> = result
        .events
        .iter()
        .filter_map(|event| match event {
            CanvasEvent::ViewportChanged { viewport, origin } => Some((*viewport, *origin)),
            _ => None,
        })
        .collect();
    assert_eq!(changes, [(destination, jellyflow::ChangeOrigin::User)]);
}

#[test]
fn batch_folds_framing_and_cancellation_use_live_geometry() {
    let ctx = egui::Context::default();
    let mut graph: Graph = Graph::new();
    let root = graph.add_node(
        Node::new("root", CanvasPoint::new(60., 80.), ())
            .with_fixed_size(CanvasSize::new(140., 80.)),
    );
    let child = graph.add_node(
        Node::new("child", CanvasPoint::new(850., 100.), ())
            .with_branch_parent(root, 0)
            .with_fixed_size(CanvasSize::new(140., 80.)),
    );
    let mut store = GraphStore::new(graph);
    let mut canvas = FlowCanvasState::default();
    step_canvas(&ctx, &mut canvas, &mut store, 0., vec![]);
    step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        0.1,
        vec![
            button(pos2(100., 110.), true),
            Event::PointerMoved(pos2(150., 160.)),
        ],
    );
    assert!(canvas.engine.has_active_gesture());
    canvas.cancel_active_gesture();
    assert!(!canvas.engine.has_active_gesture());
    assert!(canvas.set_view_collapsed_to_depth(&store, 0, false));
    assert!(canvas.node_screen_bounds(&store, child).is_none());
    assert!(canvas.expand_all_view_folds(&store, false));
    canvas.clear_view_fold_overrides(&store, false);
    canvas.focus_node_with(
        &store,
        child,
        FocusOptions::default()
            .with_select(true)
            .with_transition(ViewportTransition::SPRING),
    );
    assert!(canvas.is_camera_active());
    canvas.settle_animations();
    assert!(!canvas.is_camera_active());
    assert!(canvas.engine.view().selection().nodes.contains(&child));
    assert!(
        canvas
            .node_screen_bounds(&store, child)
            .unwrap()
            .center()
            .distance(pos2(320., 240.))
            < 1.
    );
    canvas.fit_subtree(&store, root, None, None, None);
    canvas.settle_animations();
    for node in [root, child] {
        assert!(
            Rect::from_min_size(egui::Pos2::ZERO, vec2(640., 480.))
                .contains_rect(canvas.node_screen_bounds(&store, node).unwrap())
        );
    }
    assert!(canvas.select_subtree(&store, root));
    assert_eq!(canvas.engine.view().selection().nodes.len(), 2);
    assert_eq!(canvas.visible_canvas_rect(), canvas.safe_canvas_rect());
    let svg = canvas.export_svg_with_fonts(&store, &jellyflow::SvgExportOptions::default(), &ctx);
    assert!(svg.contains("<svg"));
}

#[test]
fn range_and_fixed_width_wrap_cjk_before_measuring_anchored_cards() {
    for (width, limit, min) in [
        (AxisSize::range(Some(180.), Some(320.)), 320., 180.),
        (AxisSize::fixed(220.), 220., 220.),
    ] {
        let ctx = egui::Context::default();
        let mut graph: Graph = Graph::new();
        let mut sizing = NodeSizing::auto();
        sizing.width = width;
        let node = graph.add_node(
            Node::new("note", CanvasPoint::new(400., 220.), ())
                .with_sizing(sizing)
                .with_origin((0.5, 0.5)),
        );
        let other = graph.add_node(Node::new("other", CanvasPoint::new(20., 20.), ()));
        let port = graph.add_port(Port::new(node, "out", PortDirection::Out));
        let mut store = GraphStore::new(graph);
        let mut canvas = FlowCanvasState::default().with_host_reduce_motion(true);
        canvas.engine.sync(&store);
        canvas.navigate_to(
            jellyflow::ViewportTransform::new(CanvasPoint::default(), 1.25).unwrap(),
            None,
        );
        let mut raw = raw_frame(0., vec![]);
        raw.screen_rect = Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1600., 900.)));
        let mut measured = None;
        run_frame(&ctx, raw, |ui| {
            let mut draw = |ui: &mut egui::Ui, _: &GraphStore, n: &mut NodeRenderContext<'_>| {
                if n.id() == other {
                    ui.allocate_exact_size(vec2(77., 44.), Sense::hover());
                    return;
                }
                assert_eq!(n.zoom, 1.25);
                assert_eq!(ui.max_rect().width(), limit * n.zoom);
                assert_eq!(ui.min_rect().width(), min * n.zoom);
                let text = "\u{6f22}\u{5b57}\u{304b}\u{306a}".repeat(50);
                let label = ui.add(egui::Label::new(text).wrap());
                assert!(label.rect.height() > ui.text_style_height(&egui::TextStyle::Body) * 2.);
                let used = ui.min_rect();
                let socket = Rect::from_center_size(used.right_center(), Vec2::splat(10.));
                n.track_port(ui, port, HandlePosition::Right, socket);
                if !ui.is_sizing_pass() {
                    measured = Some(used);
                }
            };
            let response = canvas.show(ui, &mut store, &mut FlowCanvasCallbacks::new(&mut draw));
            assert!(response.measurement_delta.nodes.contains(&node));
            assert!(response.measurement_delta.nodes.contains(&other));
            assert_eq!(response.measurement_delta.ports, [node]);
        });
        let bounds = canvas.node_screen_bounds(&store, node).unwrap();
        assert!(bounds.center().distance(pos2(500., 275.)) < 1.);
        assert!((bounds.size() - measured.unwrap().size()).length() < 1.);
        let geometry = canvas.engine.view().port_geometry(port).unwrap();
        assert!(
            canvas
                .canvas_rect_to_screen(geometry.bounds)
                .unwrap()
                .center()
                .distance(bounds.right_center())
                < 1.
        );
    }
}

#[test]
fn simplified_cards_keep_their_minimum_size_and_clip_overflow() {
    for lod in [NodeLod::Compact, NodeLod::Overview] {
        for lock in [false, true] {
            let ctx = egui::Context::default();
            let mut store = store_with_graph_clipboard();
            let mut canvas = FlowCanvasState::default();
            assert!(canvas.appearance.lock_simplified_lod_size);
            canvas.appearance = CanvasAppearance::default().with_lock_simplified_lod_size(lock);
            canvas.engine.sync(&store);
            canvas.set_node_lod_override(*store.graph().nodes.keys().next().unwrap(), Some(lod));
            let mut called = false;
            run_frame(&ctx, raw_frame(0., vec![]), |ui| {
                let mut render =
                    |ui: &mut egui::Ui, _: &GraphStore, n: &mut NodeRenderContext<'_>| {
                        called = true;
                        assert_eq!(n.lod(), lod);
                        assert_eq!(ui.max_rect(), n.rect);
                        assert_eq!(ui.min_rect() == n.rect, lock);
                        assert_eq!(ui.clip_rect() == n.rect, lock);
                        ui.allocate_exact_size(vec2(12., 12.), Sense::hover());
                    };
                let response =
                    canvas.show(ui, &mut store, &mut FlowCanvasCallbacks::new(&mut render));
                assert!(response.measurement_delta.is_empty());
            });
            assert!(called);
        }
    }
}

#[test]
fn formatter_receives_the_focused_title_and_a_visible_minimap_landmark() {
    struct Labels;
    impl CanvasA11yFormatter for Labels {
        fn format(&self, element: jellyflow::CanvasA11yElement<'_>) -> String {
            use jellyflow::CanvasA11yElement::*;
            match element {
                Canvas { .. } => "Board".into(),
                Node { title, .. } => format!("Card {}", title.unwrap()),
                Selection { focused_title, .. } => format!("Focus {}", focused_title.unwrap()),
                MiniMap { total_nodes, .. } => format!("Map {total_nodes}"),
                _ => jellyflow::default_a11y_label(element),
            }
        }
    }
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let mut store = store_with_graph_clipboard();
    let mut canvas = FlowCanvasState::default().with_a11y_formatter(std::rc::Rc::new(Labels));
    canvas.select_all(&store);
    for visible in [true, false] {
        crate::support::configure_minimap(&mut canvas, |m| {
            m.placement = if visible {
                MiniMapPlacement::TopRight
            } else {
                MiniMapPlacement::Hidden
            }
        });
        let out = run_frame(&ctx, raw_frame(0., vec![]), |ui| {
            let mut draw =
                |ui: &mut egui::Ui, store: &GraphStore, n: &mut NodeRenderContext<'_>| {
                    n.set_accessible_label("Oak");
                    card(ui, store, n);
                };
            canvas.show(ui, &mut store, &mut FlowCanvasCallbacks::new(&mut draw));
        });
        let nodes = out.platform_output.accesskit_update.unwrap().nodes;
        assert!(
            nodes
                .iter()
                .any(|(_, n)| n.label() == Some("Board") && n.description() == Some("Focus Oak"))
        );
        assert!(nodes.iter().any(|(_, n)| n.label() == Some("Card Oak")));
        assert_eq!(
            nodes.iter().any(|(_, n)| n.label() == Some("Map 1")
                && n.role() == egui::Role::Group
                && n.bounds().is_some()),
            visible
        );
    }
}

#[test]
fn indicator_hit_follows_scaled_paint_and_avoids_backdrop_cards() {
    let ctx = egui::Context::default();
    let mut graph: Graph = Graph::new();
    let near = graph.add_node(
        Node::new("under", CanvasPoint::new(530., 125.), ())
            .with_fixed_size(CanvasSize::new(108., 220.)),
    );
    // Negative z-order does not exempt an ordinary card from placement.
    graph.nodes.get_mut(&near).unwrap().z_index = -1;
    for x in [1400., 1450.] {
        graph.add_node(
            Node::new("far", CanvasPoint::new(x, 200.), ())
                .with_fixed_size(CanvasSize::new(80., 80.)),
        );
    }
    let mut store = GraphStore::new(graph);
    let mut canvas = FlowCanvasState::default().with_host_reduce_motion(true);
    canvas.set_offscreen_indicator_policy(OffscreenIndicatorPolicy::standard());
    let mut native_click = false;
    let mut step = |canvas: &mut FlowCanvasState, store: &mut GraphStore, time, events| {
        let mut result = None;
        let out = run_frame(&ctx, raw_frame(time, events), |ui| {
            canvas.appearance.indicator_style.font_size_px = 30.;
            let mut draw = |ui: &mut egui::Ui, _: &GraphStore, n: &mut NodeRenderContext<'_>| {
                let r = ui.put(n.rect, egui::Button::new("Underlying card"));
                n.nodrag_response(&r);
                native_click |= r.clicked();
            };
            result = Some(canvas.show(ui, store, &mut FlowCanvasCallbacks::new(&mut draw)));
        });
        (result.unwrap(), out)
    };
    let (_, out) = step(&mut canvas, &mut store, 0., vec![]);
    let rect = out
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            egui::Shape::Rect(r) if r.rect.left() > 570. && r.rect.height() > 25. => Some(r.rect),
            _ => None,
        })
        .unwrap();
    let pos = rect.left_center() + vec2(3., 0.);
    assert!(
        !canvas
            .node_screen_bounds(&store, near)
            .unwrap()
            .contains(pos)
    );
    let detail = canvas.pick_detail(&store, pos).unwrap();
    let CanvasPart::OffscreenIndicator { representative } = detail.part else {
        panic!("{detail:?}")
    };
    assert_eq!(
        canvas.view_rect_to_screen(detail.bounds.unwrap()).unwrap(),
        rect
    );
    let (hover, _) = step(&mut canvas, &mut store, 0.1, vec![Event::PointerMoved(pos)]);
    assert_eq!(hover.hovered_part(), Some(detail.part));
    let (click, _) = step(
        &mut canvas,
        &mut store,
        0.2,
        vec![button(pos, true), button(pos, false)],
    );
    assert!(click.events.iter().any(|event|matches!(event,CanvasEvent::OffscreenIndicatorClicked{representative:id,count:2,..} if *id==representative)));
    assert!(!native_click);
    assert!(
        canvas
            .node_screen_bounds(&store, representative)
            .unwrap()
            .center()
            .distance(pos2(320., 240.))
            < 1.
    );
}

#[test]
fn unnamed_cards_and_wire_endpoints_reach_localization_without_english_titles() {
    use jellyflow_egui::CanvasA11yElement as E;
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let mut rows: Graph = Graph::new();
    let a = rows.add_node(
        Node::new("topic", CanvasPoint::new(100., 100.), ())
            .with_fixed_size(CanvasSize::new(120., 80.)),
    );
    let b = rows.add_node(
        Node::new("topic", CanvasPoint::new(400., 100.), ())
            .with_fixed_size(CanvasSize::new(120., 80.)),
    );
    rows.add_edge(jellyflow::Edge::between_nodes(a, b));
    let input = rows.add_port(Port::new(a, "in", PortDirection::In));
    let output = rows.add_port(Port::new(a, "out", PortDirection::Out));
    let mut store = GraphStore::new(rows);
    let mut canvas =
        FlowCanvasState::default().with_a11y_formatter(|element: E<'_>| match element {
            E::Node {
                title, kind_label, ..
            } => {
                assert_eq!(title, None);
                assert_eq!(kind_label, Some("topic"));
                Some("Sin nombre".into())
            }
            E::MiniMap { .. } => Some("Overview map".into()),
            E::Port { label, side, .. } => match (label, side) {
                (Some("Color"), Some(HandlePosition::Left)) => Some("Entrada de color".into()),
                (None, Some(HandlePosition::Right)) => Some("Salida".into()),
                other => panic!("expected raw port data, got {other:?}"),
            },
            E::Connection {
                structural,
                source_title,
                target_title,
                ..
            } => {
                assert!(!structural);
                assert_eq!((source_title, target_title), (None, None));
                Some("Conexión".into())
            }
            _ => None,
        });
    crate::support::configure_minimap(&mut canvas, |m| m.placement = MiniMapPlacement::TopRight);
    let mut render = |canvas: &mut FlowCanvasState, time| {
        let out = run_frame(&ctx, raw_frame(time, vec![]), |ui| {
            let mut draw = |ui: &mut egui::Ui, _: &GraphStore, n: &mut NodeRenderContext<'_>| {
                if n.id() == a {
                    n.track_port_labeled(
                        ui,
                        input,
                        HandlePosition::Left,
                        Rect::from_center_size(n.rect.left_center(), Vec2::splat(10.)),
                        "Color",
                    );
                    n.track_port(
                        ui,
                        output,
                        HandlePosition::Right,
                        Rect::from_center_size(n.rect.right_center(), Vec2::splat(10.)),
                    );
                }
            };
            canvas.show(ui, &mut store, &mut FlowCanvasCallbacks::new(&mut draw));
        });
        out.platform_output.accesskit_update.unwrap().nodes
    };
    let nodes = render(&mut canvas, 0.);
    assert_eq!(
        nodes
            .iter()
            .filter(|(_, n)| n.label() == Some("Sin nombre"))
            .count(),
        2
    );
    assert!(nodes.iter().any(|(_, n)| n.label() == Some("Conexión")));
    for label in ["Entrada de color", "Salida", "Overview map"] {
        assert!(
            nodes.iter().any(|(_, n)| n.label() == Some(label)),
            "{label}"
        );
    }
    crate::support::configure_minimap(&mut canvas, |m| m.placement = MiniMapPlacement::Hidden);
    let hidden = render(&mut canvas, 0.1);
    assert!(
        !hidden
            .iter()
            .any(|(_, n)| n.label() == Some("Overview map"))
    );
    assert!(hidden.iter().any(|(_, n)| n.label() == Some("Salida")));
    crate::support::configure_minimap(&mut canvas, |m| m.placement = MiniMapPlacement::TopRight);
    canvas.set_a11y_formatter(None);
    let restored = render(&mut canvas, 0.2);
    for label in ["Canvas minimap", "Color, left port", "right port"] {
        assert!(
            restored
                .iter()
                .any(|(_, n)| n.label().is_some_and(|name| name.starts_with(label))),
            "{label}"
        );
    }
}
