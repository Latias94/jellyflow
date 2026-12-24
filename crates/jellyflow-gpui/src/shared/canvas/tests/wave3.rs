use super::*;
use crate::backend::{WindowVisibility, hsla};
use crate::{CanvasAppearance, MiniMapPlacement, NodeViewCache};
use jellyflow::{
    CanvasEvent, CanvasPart, FocusOptions, HostShortcut, HostShortcutPolicy, NodeLod,
    OffscreenIndicatorPolicy,
};
use std::cell::Cell;

#[test]
fn watchdog_replaces_orphaned_frames_and_hidden_windows_resume() {
    let (_, mut ui, canvas) = mount(Graph::new());
    let latch = super::super::NextFrameLatch::default();
    let calls = Rc::new(Cell::new(0));
    ui.update(|window, cx| {
        assert!(window.is_visible());
        let first = calls.clone();
        latch.schedule(window, cx, move |_, _, _| first.set(first.get() + 10));
    });
    ui.executor().advance_clock(Duration::from_millis(250));
    ui.update(|window, cx| latch.schedule(window, cx, |_, _, _| panic!("early replacement")));
    ui.executor().advance_clock(Duration::from_millis(1));
    ui.update(|window, cx| {
        let second = calls.clone();
        latch.schedule(window, cx, move |_, _, _| second.set(second.get() + 1));
        latch.schedule(window, cx, |_, _, _| panic!("duplicate frame"));
        window.simulate_next_frame(cx);
    });
    assert_eq!(calls.get(), 1);
    assert!(!latch.is_scheduled());
    ui.simulate_visibility_change(WindowVisibility::Hidden);
    ui.update(|window, cx| {
        canvas.update(cx, |c, cx| {
            c.set_zoom(1.5, Some(ViewportTransition::SPRING), window, cx);
            assert!(c.is_camera_active());
            assert!(!c.tick_scheduled.is_scheduled());
        })
    });
    ui.simulate_visibility_change(WindowVisibility::Visible);
    assert!(ui.read(|cx| canvas.read(cx).tick_scheduled.is_scheduled()));
    next_tick(&mut ui);
    ui.update(|window, cx| {
        canvas.update(cx, |c, cx| {
            c.settle_animations(window, cx);
            assert_eq!(c.viewport().zoom, 1.5);
            assert!(!c.is_camera_active());
            c.set_host_reduce_motion(true, cx);
            assert!(c.host_reduce_motion() && c.is_motion_disabled());
            assert!(!c.engine().system_reduce_motion());
            c.set_zoom(1.8, Some(ViewportTransition::SPRING), window, cx);
            assert!(!c.tick_scheduled.is_scheduled());
            c.set_host_reduce_motion(false, cx);
            assert!(!c.is_motion_disabled());
        })
    });
}

#[test]
fn owned_bookmarks_focus_folding_selection_and_state_round_trip() {
    let mut graph = Graph::new();
    let root = graph.add_node(card(110., 110.));
    let child = graph.add_node(card(510., 110.).with_branch_parent(root, 0));
    let (_, mut ui, canvas) = mount(graph);
    ui.update(|window, cx| {
        canvas.update(cx, |c, cx| {
            let instant = Some(ViewportTransition::INSTANT);
            c.set_zoom(0.58, instant, window, cx);
            c.focus_node(root, false, instant, window, cx);
            assert_eq!(c.viewport().zoom, 0.58);
            c.save_bookmark("first", cx);
            let guard = c.bookmark("first").unwrap();
            assert!(c.try_engine_mut().is_err());
            drop(guard);
            let bookmark = c.bookmark_cloned("first").unwrap();
            assert_eq!(c.bookmarks_snapshot(), vec![bookmark.clone()]);
            assert!(c.try_engine_mut().is_ok());
            c.focus_node_with(
                child,
                FocusOptions::default()
                    .with_min_zoom(1.2)
                    .with_select(true)
                    .with_transition(instant),
                window,
                cx,
            );
            assert_eq!(c.viewport().zoom, 1.2);
            assert!(c.selection().nodes.contains(&child));
            c.fit_subtree(root, None, None, instant, window, cx);
            for id in [root, child] {
                assert!(c.node_screen_bounds(id, cx).is_some());
            }
            assert!(c.restore_bookmark(&bookmark, instant, window, cx));
            assert_eq!(c.viewport().zoom, 0.58);
            let state = c.save_view_state().unwrap();
            assert!(c.select_all(cx));
            assert_eq!(c.selection().nodes.len(), 2);
            c.set_view_collapsed_to_depth(0, false, window, cx);
            assert!(c.engine().view().is_collapsed(root));
            c.expand_all_view_folds(false, window, cx);
            assert!(!c.engine().view().is_collapsed(root));
            c.clear_view_fold_overrides(false, window, cx);
            c.try_restore_view_state(&state, window, cx).unwrap();
            assert!(c.visible_canvas_rect().is_some() && c.safe_canvas_rect().is_some());
            let options = jellyflow::SvgExportOptions::default();
            assert!(
                c.export_svg_in_window(&options, &Default::default(), window, cx)
                    .contains("<svg")
            );
        })
    });
    let origin = point(px(410.), px(420.));
    ui.simulate_mouse_down(origin, MouseButton::Middle, Modifiers::default());
    ui.simulate_mouse_move(
        point(px(430.), px(430.)),
        Some(MouseButton::Middle),
        Modifiers::default(),
    );
    ui.update(|window, cx| {
        canvas.update(cx, |c, cx| {
            assert!(c.has_active_gesture());
            c.cancel_active_gesture(window, cx);
            assert!(!c.has_active_gesture() && c.capture_focus.is_none());
        })
    });
}

struct Labels;
impl jellyflow::CanvasA11yFormatter for Labels {
    fn format(&self, element: jellyflow::CanvasA11yElement<'_>) -> String {
        use jellyflow::CanvasA11yElement::*;
        match element {
            Canvas { .. } => "Workspace".into(),
            Node { title, .. } => {
                assert_eq!(title, None);
                "Topic".into()
            }
            Selection { .. } => "Active topic".into(),
            MiniMap { .. } => "Overview map".into(),
            _ => jellyflow::default_a11y_label(element),
        }
    }
}

#[test]
fn formatter_labels_native_minimap_group_and_distinguishes_drag_policy() {
    let mut graph = Graph::new();
    let mut node = card(105., 90.);
    node.draggable = Some(false);
    let id = graph.add_node(node);
    let (mut ui, canvas) = wave23::mount_custom(
        graph,
        node_renderer(|_, ctx, _, _| {
            assert!(!ctx.can_drag() && !ctx.is_locked());
            div().size_full()
        }),
        |canvas| {
            canvas
                .with_spatial_preset()
                .with_a11y_formatter(Rc::new(Labels))
        },
    );
    ui.simulate_accessibility_activation();
    ui.refresh().unwrap();
    ui.update(|window, cx| {
        let c = canvas.read(cx);
        assert_eq!(c.accessible_summary(), "Workspace");
        assert_eq!(c.selection_announcement(), "Active topic");
        assert_eq!(c.accessible_node_label(id).as_deref(), Some("Topic"));
        assert_ne!(c.focus_handle(cx), *c.minimap_focus_handle());
        let tree = window.debug_a11y_tree_json().unwrap();
        assert!(
            tree.split('}')
                .any(|object| object.contains("Overview map") && object.contains("Group")),
            "{tree}"
        );
    });
    ui.update(|_, cx| {
        canvas.update(cx, |c, cx| {
            c.set_minimap_placement(MiniMapPlacement::Hidden, cx)
        })
    });
    ui.refresh().unwrap();
    ui.update(|window, _| {
        assert!(
            !window
                .debug_a11y_tree_json()
                .unwrap()
                .contains("Overview map")
        )
    });
    ui.update(|_, cx| {
        canvas.update(cx, |c, cx| {
            c.set_minimap_placement(MiniMapPlacement::BottomRight, cx);
            c.set_a11y_formatter(None, cx);
            assert_eq!(c.accessible_node_label(id), Some(format!("Node {id}")));
        })
    });
    ui.refresh().unwrap();
    ui.update(|window, _| {
        let tree = window.debug_a11y_tree_json().unwrap();
        assert!(
            tree.contains("Canvas minimap") && !tree.contains("Overview map"),
            "{tree}"
        );
    });
}

#[test]
fn compact_auto_size_is_clipped_to_routed_bounds() {
    let mut graph = Graph::new();
    let id = graph.add_node(card(100., 110.).with_sizing(NodeSizing::auto()));
    let ink = hsla(0.6, 0.65, 0.48, 1.);
    let (mut ui, canvas) = wave23::mount_custom(
        graph,
        node_renderer(move |_, ctx, _, _| {
            div()
                .w(px(165.))
                .h(px(if ctx.item.lod == NodeLod::Full {
                    82.
                } else {
                    200.
                }))
                .bg(ink)
        }),
        |c| c.with_spatial_preset(),
    );
    ui.update(|_, cx| {
        canvas.update(cx, |c, cx| {
            assert!(c.appearance().lock_simplified_lod_size);
            c.set_node_lod_override(id, Some(NodeLod::Compact), cx);
        })
    });
    ui.refresh().unwrap();
    ui.update(|window, cx| {
        let bounds = canvas.read(cx).node_screen_bounds(id, cx).unwrap();
        let quads = window.painted_quads();
        let quad = quads.iter().find(|q| q.background == ink.into()).unwrap();
        assert_eq!(bounds.size.height, px(82.));
        assert!(
            (quad.content_mask.bounds.size.height.as_f32() / window.scale_factor() - 82.).abs()
                < 1.
        );
        wave23::capture_clip_artifact(window, ink, "compact.svg");
    });
}

#[test]
fn custom_tool_drags_the_minimap_without_focusing_its_landmark() {
    let mut graph = Graph::new();
    graph.add_node(card(100., 120.));
    graph.add_node(card(1800., 900.));
    let (_, mut ui, canvas) = mount(graph);
    let start = ui.update(|_, cx| {
        canvas.update(cx, |c, cx| {
            c.set_tool_mode(ToolMode::Custom, cx);
            c.view_to_window(c.minimap_bounds().unwrap().center().unwrap())
        })
    });
    ui.refresh().unwrap();
    let mods = Modifiers::default();
    ui.simulate_mouse_down(start, MouseButton::Left, mods);
    let before = ui.update(|window, cx| {
        let c = canvas.read(cx);
        assert!(c.is_minimap_dragging());
        assert!(!c.minimap_focus_handle().is_focused(window));
        c.viewport()
    });
    let end = start + point(px(24.), px(8.));
    ui.simulate_mouse_move(end, Some(MouseButton::Left), mods);
    assert_ne!(ui.read(|cx| canvas.read(cx).viewport()), before);
    ui.simulate_mouse_up(end, MouseButton::Left, mods);
    assert!(!ui.read(|cx| canvas.read(cx).is_minimap_dragging()));
}

#[test]
fn double_scale_pills_clear_each_other_edge_cards_and_the_minimap() {
    let mut graph = Graph::new();
    // The bottom edge projects these centers to x = 425, 475 and 800.
    let mut expected = [352., 452., 1102.]
        .map(|x| graph.add_node(card(x, 900.)))
        .to_vec();
    let edge_card = graph.add_node(card(300., 570.));
    let (mut ui, canvas) =
        wave23::mount_custom(graph, node_renderer(|_, _, _, _| div().size_full()), |c| {
            c.with_spatial_preset()
                .with_appearance(
                    CanvasAppearance::default()
                        .with_ui_scale(2.)
                        .with_minimap(MiniMapPlacement::BottomRight),
                )
                .with_offscreen_indicator_policy(OffscreenIndicatorPolicy::standard())
        });
    ui.update(|window, cx| {
        let c = canvas.read(cx);
        let scale = window.scale_factor();
        let card = c.node_screen_bounds(edge_card, cx).unwrap();
        let mut occupied = vec![
            c.minimap_bounds().unwrap(),
            jellyflow::ViewRect::new(
                c.window_to_view(card.origin),
                jellyflow::ViewSize::new(card.size.width.as_f32(), card.size.height.as_f32()),
            ),
        ];
        for quad in window.painted_quads().iter().filter(|q| {
            (q.bounds.size.width.as_f32() / scale - 76.).abs() < 0.1
                && (q.bounds.size.height.as_f32() / scale - 44.).abs() < 0.1
        }) {
            let origin = point(
                px(quad.bounds.origin.x.as_f32() / scale),
                px(quad.bounds.origin.y.as_f32() / scale),
            );
            let rect = jellyflow::ViewRect::new(
                c.window_to_view(origin),
                jellyflow::ViewSize::new(76., 44.),
            );
            // A rounded pill may be split into multiple quads with the same bounds.
            if occupied[2..].contains(&rect) {
                continue;
            }
            assert!(
                occupied.iter().all(|r| !rect.intersects(*r)),
                "{rect:?} overlaps {occupied:?}"
            );
            occupied.push(rect);
            let hit = c.pick_detail(origin + point(px(38.), px(22.))).unwrap();
            let CanvasPart::OffscreenIndicator { representative } = hit.part else {
                panic!("{hit:?}")
            };
            assert!(expected.contains(&representative));
            expected.retain(|id| *id != representative);
            assert_eq!(hit.bounds, Some(rect));
        }
        assert!(expected.is_empty(), "missing pills for {expected:?}");
        wave23::capture_clip_artifact(
            window,
            c.appearance().theme.edge_label_bg,
            "scaled-pills.svg",
        );
    });
}

#[test]
fn scaled_indicator_hits_the_painted_pill_and_frames_its_representative() {
    let mut graph = Graph::new();
    let distant = graph.add_node(card(1700., 290.));
    graph.add_node(card(805., 285.));
    let (mut ui, canvas) =
        wave23::mount_custom(graph, node_renderer(|_, _, _, _| div().size_full()), |c| {
            c.with_spatial_preset()
                .with_host_reduce_motion(true)
                .with_appearance(
                    CanvasAppearance::default()
                        .with_ui_scale(1.5)
                        .with_minimap(MiniMapPlacement::Hidden),
                )
                .with_offscreen_indicator_policy(OffscreenIndicatorPolicy::standard())
        });
    let pos = ui.update(|window, cx| {
        let c = canvas.read(cx);
        let scale = window.scale_factor();
        let quads = window.painted_quads();
        let pill = quads
            .iter()
            .find(|q| {
                (q.bounds.size.width.as_f32() / scale - 57.).abs() < 1.
                    && (q.bounds.size.height.as_f32() / scale - 33.).abs() < 1.
            })
            .unwrap();
        let p = point(
            px(pill.bounds.origin.x.as_f32() / scale + 3.),
            px(pill.bounds.origin.y.as_f32() / scale + 16.),
        );
        let hit = c.pick_detail(p).unwrap();
        assert_eq!(
            hit.part,
            CanvasPart::OffscreenIndicator {
                representative: distant
            }
        );
        assert_eq!(hit.bounds.unwrap().size.width, 57.);
        p
    });
    ui.simulate_mouse_move(pos, None, Modifiers::default());
    ui.refresh().unwrap();
    ui.update(|window, cx| {
        let c = canvas.read(cx);
        assert_eq!(
            c.hovered_part(),
            Some(CanvasPart::OffscreenIndicator {
                representative: distant
            })
        );
        wave23::capture_clip_artifact(window, c.appearance().theme.edge_selected, "indicator.svg");
    });
    ui.simulate_click(pos, Modifiers::default());
    ui.read(|cx| {
        let c = canvas.read(cx);
        assert!(c.node_screen_bounds(distant, cx).unwrap().origin.x < px(900.));
        assert!(c.selection().nodes.is_empty());
    });
}

#[test]
fn empty_native_clipboard_falls_back_to_a_host_graph_copy() {
    let mut graph = Graph::new();
    let id = graph.add_node(card(130., 100.));
    let (handle, mut ui, canvas) = mount(graph);
    let requests = Rc::new(Cell::new(0));
    ui.update(|_, cx| {
        assert!(cx.read_from_clipboard().is_none());
        let store = canvas.read(cx).source().clone();
        assert!(store.update(cx, |store, _| store.copy_to_clipboard([id])));
        let count = requests.clone();
        cx.subscribe(&canvas, move |_, event, _| {
            if matches!(event, FlowCanvasEvent::PasteRequested(_)) {
                count.set(count.get() + 1);
            }
        })
        .detach();
    });
    let key = if cfg!(target_os = "macos") {
        "cmd-v"
    } else {
        "ctrl-v"
    };
    ui.dispatch_keystroke(handle, Keystroke::parse(key).unwrap());
    assert_eq!(
        ui.read(|cx| canvas.read(cx).source().read(cx).graph().nodes.len()),
        2
    );
    assert_eq!(requests.get(), 0);
}

#[test]
fn clipboard_is_shared_by_document_and_emit_event_never_inserts() {
    let mut graph = Graph::new();
    let id = graph.add_node(card(130., 100.));
    let (handle, mut ui, canvas) = mount(graph);
    let requests = Rc::new(RefCell::new(Vec::new()));
    ui.update(|window, cx| {
        let store = canvas.read(cx).source().clone();
        let other = cx.new(|cx| {
            FlowCanvas::new(
                "other",
                store.clone(),
                node_renderer(|_, _, _, _| div()),
                cx,
            )
        });
        other.update(cx, |other, cx| {
            other.select_node(Some(id), cx);
            assert!(other.copy_selection(cx));
        });
        canvas.update(cx, |c, cx| {
            let mut cache = NodeViewCache::new(16);
            let doc = store.read(cx).document_key();
            cache.sync_document(doc);
            cache.get_or_insert_with(id, || cx.new(|_| ()));
            cache.pin(id);
            cache.sync_document(doc);
            assert_eq!(cache.len(), 1);
            cache.sync_document(jellyflow::DocumentKey::new(
                doc.source_id(),
                Some(doc.instance_id().unwrap_or_default() + 1),
            ));
            assert!(cache.is_empty());
            assert!(c.paste_native(window, cx));
            assert_eq!(store.read(cx).graph().nodes.len(), 2);
            let mut bindings = c.profile().bindings;
            bindings.host_shortcut_policy = HostShortcutPolicy::EmitEvent;
            c.set_input_bindings(bindings, cx);
        });
        let observed = requests.clone();
        cx.subscribe(&canvas, move |_, event, _| {
            if let FlowCanvasEvent::Engine(CanvasEvent::ShortcutRequested(key)) = event {
                observed.borrow_mut().push(*key);
            }
        })
        .detach();
    });
    let key = if cfg!(target_os = "macos") {
        "cmd-v"
    } else {
        "ctrl-v"
    };
    ui.dispatch_keystroke(handle, Keystroke::parse(key).unwrap());
    ui.update(|window, cx| {
        canvas.update(cx, |c, cx| {
            assert!(!c.duplicate_selection(jellyflow::DEFAULT_PASTE_OFFSET, window, cx));
            assert_eq!(c.source().read(cx).graph().nodes.len(), 2);
        })
    });
    assert_eq!(
        *requests.borrow(),
        [HostShortcut::Paste, HostShortcut::Duplicate]
    );
}

#[test]
fn commands_publish_receipts_before_refresh_and_host_keys_take_priority() {
    let mut graph = Graph::new();
    let node = graph.add_node(card(150., 100.));
    let (handle, mut ui, canvas) = mount(graph);
    let order = Rc::new(RefCell::new(Vec::new()));
    ui.update(|window, cx| {
        let source = canvas.read(cx).source().clone();
        let key = source.read(cx).document_key();
        let events = order.clone();
        cx.subscribe(&canvas, move |_, event, _| {
            if let FlowCanvasEvent::DocumentCommitted {
                document,
                receipt,
                origin,
            } = event
            {
                assert_eq!(*document, key);
                assert_eq!(receipt.document, key.source_id());
                assert_eq!(*origin, jellyflow::ChangeOrigin::Programmatic);
                events.borrow_mut().push("receipt");
            }
        })
        .detach();
        let events = order.clone();
        cx.observe(&source, move |_, _| events.borrow_mut().push("refresh"))
            .detach();
        canvas.update(cx, |c, cx| {
            c.select_node(Some(node), cx);
            c.set_key_interceptor(Some(Rc::new(|_, key, _, _| key.key == "delete")), cx);
            assert!(c.set_nodes_muted([node], true, window, cx));
        });
    });
    assert_eq!(*order.borrow(), ["receipt", "refresh"]);
    ui.dispatch_keystroke(handle, Keystroke::parse("delete").unwrap());
    ui.update(|window, cx| {
        canvas.update(cx, |c, cx| {
            assert!(c.source().read(cx).node(node).unwrap().muted);
            assert!(c.undo(window, cx));
            assert!(!c.source().read(cx).node(node).unwrap().muted);
            assert!(c.redo(window, cx));
            assert!(c.source().read(cx).node(node).unwrap().muted);
        })
    });
}

#[test]
fn focused_editor_keeps_repeat_presses_and_escape_returns_to_its_canvas() {
    use crate::backend::InteractiveElement as _;
    let mut graph = Graph::new();
    let node = graph.add_node(card(100., 100.));
    let child = Rc::new(RefCell::new(None));
    let editor = child.clone();
    let (mut ui, canvas) = wave23::mount_custom(
        graph,
        node_renderer(move |_, _, _, cx| {
            let mut editor = editor.borrow_mut();
            div()
                .size_full()
                .track_focus(editor.get_or_insert_with(|| cx.focus_handle()))
        }),
        |c| c,
    );
    let child = child.borrow().clone().unwrap();
    ui.update(|window, cx| {
        canvas.update(cx, |c, cx| c.begin_edit(node, cx));
        window.focus(&child, cx);
    });
    ui.refresh().unwrap();
    let pos = point(px(130.), px(120.));
    ui.simulate_mouse_down(pos, MouseButton::Left, Modifiers::default());
    ui.simulate_mouse_move(
        point(px(150.), px(130.)),
        Some(MouseButton::Left),
        Modifiers::default(),
    );
    ui.update(|window, cx| {
        assert!(child.is_focused(window));
        assert!(!canvas.read(cx).has_active_gesture());
    });
    ui.simulate_mouse_up(pos, MouseButton::Left, Modifiers::default());
    ui.simulate_keystrokes("escape");
    ui.update(|window, cx| {
        assert_eq!(canvas.read(cx).editing_node(), None);
        assert!(canvas.read(cx).focus_handle(cx).is_focused(window));
        let sibling = cx.focus_handle();
        for policy in [
            jellyflow::EndEditFocusPolicy::Preserve,
            jellyflow::EndEditFocusPolicy::RestoreIfOwned,
        ] {
            canvas.update(cx, |c, cx| c.begin_edit(node, cx));
            window.focus(&sibling, cx);
            canvas.update(cx, |c, cx| c.end_edit_with_policy(policy, window, cx));
            assert!(sibling.is_focused(window));
        }
    });
}

#[test]
fn unreported_ports_survive_placeholder_and_reloaded_measurements_are_discarded() {
    use crate::backend::ParentElement as _;
    use jellyflow::{HandlePosition, Port, PortDirection};
    let mut graph = Graph::new();
    let node = graph.add_node(card(100., 100.).with_sizing(NodeSizing::auto()));
    let port = graph.add_port(Port::new(node, "out", PortDirection::Out));
    let pending = Rc::new(Cell::new(false));
    let placeholder = pending.clone();
    let (mut ui, canvas) = wave23::mount_custom(
        graph,
        crate::node_renderer_mut(move |_, ctx, _, _| {
            let body = div().w(px(120.)).h(px(88.));
            if placeholder.get() {
                ctx.skip_port_measurement();
                body
            } else {
                body.child(ctx.track_port(port, HandlePosition::Right, div().size(px(10.))))
            }
        }),
        |c| c,
    );
    let measured = ui.read(|cx| canvas.read(cx).engine().view().port_geometry(port).unwrap());
    let counts = Rc::new(Cell::new((0, 0)));
    let events = counts.clone();
    ui.update(|_, cx| {
        cx.subscribe(&canvas, move |_, event, _| {
            let (geometry, delta) = events.get();
            match event {
                FlowCanvasEvent::GeometryMeasured => events.set((geometry + 1, delta)),
                FlowCanvasEvent::MeasurementDelta(change) if !change.is_empty() => {
                    events.set((geometry, delta + 1))
                }
                _ => {}
            }
        })
        .detach();
        pending.set(true);
        canvas.update(cx, |_, cx| cx.notify());
    });
    ui.refresh().unwrap();
    ui.update(|window, cx| {
        let source = canvas.read(cx).source().clone();
        assert_eq!(
            canvas.read(cx).engine().view().port_geometry(port),
            Some(measured)
        );
        source.update(cx, |store, cx| {
            store.reload_graph(store.graph().clone()).unwrap();
            cx.notify();
        });
        window.simulate_next_frame(cx);
    });
    assert_eq!(counts.get(), (0, 0));
    ui.refresh().unwrap();
    next_tick(&mut ui);
    assert_eq!(counts.get(), (1, 1));
}

#[test]
fn node_splice_commits_both_halves_and_move_in_one_undo_step() {
    for typed in [None, Some(true), Some(false)] {
        use jellyflow::{EdgeAnchor, Port, PortDirection};
        let mut graph = Graph::new();
        let first = graph.add_node(card(60., 200.));
        let last = graph.add_node(card(500., 200.));
        let middle = graph.add_node(card(280., 60.));
        let mut original = jellyflow::Edge::between_nodes(first, last);
        let pair = typed.map(|typed_source| {
            let out = graph.add_port(Port::new(
                if typed_source { first } else { middle },
                "out",
                PortDirection::Out,
            ));
            let input = graph.add_port(Port::new(
                if typed_source { middle } else { last },
                "in",
                PortDirection::In,
            ));
            if typed_source {
                original.source_anchor = EdgeAnchor::port(out);
            } else {
                original.target_anchor = EdgeAnchor::port(input);
            }
            (out, input)
        });
        let edge = graph.add_edge(original);
        let (mut ui, canvas) = wave23::mount_custom(
            graph,
            node_renderer(|_, _, _, _| div().size_full()),
            move |c| {
                c.with_shader_graph_preset()
                    .with_edge_splice_resolver(move |_, output, input| {
                        assert_eq!(pair, Some((output, input)));
                        true
                    })
            },
        );
        let committed = Rc::new(Cell::new(0));
        let observed = committed.clone();
        ui.update(|_, cx| {
            cx.subscribe(&canvas, move |_, event, _| {
                if matches!(
                    event,
                    FlowCanvasEvent::Engine(CanvasEvent::DropCommitted { .. })
                ) {
                    observed.set(observed.get() + 1);
                }
            })
            .detach()
        });
        let start = point(px(328.), px(92.));
        let end = point(px(328.), px(232.));
        ui.simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
        ui.simulate_mouse_move(end, Some(MouseButton::Left), Modifiers::default());
        ui.simulate_mouse_up(end, MouseButton::Left, Modifiers::default());
        assert_eq!(committed.get(), 1);
        ui.update(|window, cx| {
            canvas.update(cx, |c, cx| {
                let store = c.source().read(cx);
                assert!(store.edge(edge).is_none());
                assert_eq!(store.graph().edges.len(), 2);
                if let Some((output, input)) = pair {
                    assert!(
                        store
                            .graph()
                            .edges
                            .values()
                            .any(|e| e.source_anchor.port_id() == Some(output)
                                && e.target_anchor.port_id() == Some(input))
                    );
                }
                for (from, to) in [(first, middle), (middle, last)] {
                    assert!(
                        store
                            .graph()
                            .edges
                            .values()
                            .any(|e| e.source == from && e.target == to)
                    );
                }
                assert!(c.undo(window, cx));
                let store = c.source().read(cx);
                assert!(store.edge(edge).is_some());
                assert_eq!(store.node(middle).unwrap().pos, CanvasPoint::new(280., 60.));
            })
        });
    }
}

#[test]
fn focus_out_preserves_child_edits_and_restoration_is_editor_specific() {
    use crate::backend::{InteractiveElement as _, ParentElement as _};
    let mut graph = Graph::new();
    let node = graph.add_node(card(100., 100.));
    let handles = Rc::new(RefCell::new(None));
    let out = handles.clone();
    let (mut ui, canvas) = wave23::mount_custom(
        graph,
        node_renderer(move |_, _, _, cx| {
            let mut out = out.borrow_mut();
            let (editor, search) =
                out.get_or_insert_with(|| (cx.focus_handle(), cx.focus_handle()));
            div()
                .size_full()
                .child(div().track_focus(editor))
                .child(div().track_focus(search))
        }),
        |c| c,
    );
    ui.update(|window, _| window.activate_window());
    ui.run_until_parked();
    let (editor, search) = handles.borrow().clone().unwrap();
    let outer = ui.update(|window, cx| {
        window.focus(&canvas.read(cx).focus_handle(cx), cx);
        cx.focus_handle()
    });
    ui.refresh().unwrap();
    let begin = |ui: &mut VisualTestContext| {
        ui.update(|window, cx| {
            canvas.update(cx, |c, cx| {
                c.begin_edit(node, cx);
                c.set_active_editor_focus_handle(Some(editor.clone()));
            });
            window.focus(&editor, cx);
        });
        ui.refresh().unwrap();
        assert_eq!(ui.read(|cx| canvas.read(cx).editing_node()), Some(node));
    };
    begin(&mut ui);
    let old = ui.read(|cx| canvas.read(cx).active_edit_generation().unwrap());
    ui.update(|window, cx| window.focus(&search, cx));
    ui.refresh().unwrap();
    ui.simulate_keystrokes("escape");
    ui.update(|window, cx| {
        assert_eq!(canvas.read(cx).editing_node(), Some(node));
        canvas.update(cx, |c, cx| {
            c.end_edit_with_policy(jellyflow::EndEditFocusPolicy::RestoreIfOwned, window, cx)
        });
        assert!(search.is_focused(window));
    });
    begin(&mut ui);
    ui.update(|window, cx| {
        canvas.update(cx, |c, cx| {
            assert!(!c.end_edit_if_current(
                old,
                jellyflow::EndEditFocusPolicy::RestoreIfOwned,
                window,
                cx
            ));
            assert_eq!(c.editing_node(), Some(node));
            assert!(editor.is_focused(window));
        });
        window.focus(&outer, cx);
    });
    ui.refresh().unwrap();
    assert_eq!(ui.read(|cx| canvas.read(cx).editing_node()), None);
    begin(&mut ui);
    ui.deactivate_window();
    ui.run_until_parked();
    assert_eq!(ui.read(|cx| canvas.read(cx).editing_node()), None);
}

#[test]
fn accessible_frame_labels_edges_ports_summaries_and_indicators() {
    use crate::backend::ParentElement as _;
    use jellyflow::{BranchSummary, Edge, HandlePosition, Port, PortDirection};
    struct SemanticLabels;
    impl jellyflow::CanvasA11yFormatter for SemanticLabels {
        fn format(&self, element: jellyflow::CanvasA11yElement<'_>) -> String {
            use jellyflow::CanvasA11yElement::*;
            match element {
                Connection { .. } => "Semantic wire".into(),
                Port { .. } => "Semantic port".into(),
                SummaryBracket(_) => "Semantic summary".into(),
                OffscreenIndicator(_) => "Semantic indicator".into(),
                _ => jellyflow::default_a11y_label(element),
            }
        }
    }
    let mut graph = Graph::new();
    let root = graph.add_node(card(20., 120.));
    let a = graph.add_node(card(200., 20.).with_branch_parent(root, 0));
    let b = graph.add_node(card(200., 220.).with_branch_parent(root, 10));
    graph.add_node(card(410., 120.).with_branch_summary(BranchSummary::new(root, [a, b])));
    graph.add_edge(Edge::between_nodes(a, b));
    graph.add_node(card(1700., 120.));
    let port = graph.add_port(Port::new(root, "out", PortDirection::Out));
    let (mut ui, _) = wave23::mount_custom(
        graph,
        node_renderer(move |_, ctx, _, _| {
            let body = div().size_full();
            if ctx.item.id == root {
                body.child(ctx.track_port(port, HandlePosition::Right, div().size(px(8.))))
            } else {
                body
            }
        }),
        |c| {
            c.with_offscreen_indicator_policy(OffscreenIndicatorPolicy::standard())
                .with_a11y_formatter(SemanticLabels)
        },
    );
    ui.simulate_accessibility_activation();
    ui.refresh().unwrap();
    ui.update(|window, _| {
        let tree = window.debug_a11y_tree_json().unwrap();
        for label in [
            "Semantic wire",
            "Semantic port",
            "Semantic summary",
            "Semantic indicator",
        ] {
            assert!(tree.contains(label), "{label}: {tree}");
        }
        assert!(tree.contains("Button"));
    });
}
