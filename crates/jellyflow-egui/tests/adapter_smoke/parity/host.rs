use super::*;
use jellyflow::{
    CanvasRect, ChangeOrigin, DropIntent, GraphSource, LogicalKey, ViewInsets, ViewRect,
};
use jellyflow_egui::{PopoverPlacement, ime_state, key_sample_from_event};

#[test]
fn key_samples_preserve_native_state_and_normalize_clipboard_events() {
    let mods = Modifiers {
        command: true,
        shift: true,
        ctrl: true,
        ..Modifiers::NONE
    };
    let event = Event::Key {
        key: Key::Z,
        physical_key: Some(Key::Y),
        pressed: false,
        repeat: true,
        modifiers: mods,
    };
    let sample = key_sample_from_event(&event).unwrap();
    assert_eq!(sample.key, LogicalKey::Char('z'));
    assert!(!sample.pressed && sample.repeat && !sample.composing);
    assert!(sample.modifiers.secondary && sample.modifiers.control && sample.modifiers.shift);
    for (event, letter) in [
        (Event::Copy, 'c'),
        (Event::Cut, 'x'),
        (Event::Paste("note".into()), 'v'),
    ] {
        let sample = key_sample_from_event(&event).unwrap();
        assert_eq!(sample.key, LogicalKey::Char(letter));
        assert!(sample.pressed && !sample.repeat && sample.modifiers.secondary);
    }
    assert!(key_sample_from_event(&Event::Text("a".into())).is_none());
}

#[test]
fn ending_inline_edit_restores_focus_and_cancels_stale_ime_and_paste() {
    let ctx = egui::Context::default();
    let (mut store, node, _) = labeled_graph();
    let mut canvas = FlowCanvasState::default();
    assert_eq!(canvas.canvas_id(), None);
    let response = step_canvas(&ctx, &mut canvas, &mut store, 0., vec![]);
    assert_eq!(canvas.canvas_id(), Some(response.response.id));
    canvas.select_nodes(&store, [node]);
    canvas.request_focus(&ctx);
    assert!(canvas.has_focus(&ctx));
    let command = Modifiers {
        command: true,
        ..Modifiers::NONE
    };
    step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        0.02,
        vec![key(Key::V, command, true)],
    );
    canvas.begin_edit(node);
    let ime = Event::Ime(egui::ImeEvent::Preedit {
        text: "stale".into(),
        active_range_chars: None,
    });
    run_frame(&ctx, raw_frame(0.03, vec![ime]), |ui| {
        let mut draw = |ui: &mut egui::Ui, store: &GraphStore, n: &mut NodeRenderContext<'_>| {
            card(ui, store, n);
            if n.is_editing() {
                let editor = ui.add(
                    egui::TextEdit::singleline(&mut String::new())
                        .id(egui::Id::unique("inline-editor")),
                );
                editor.request_focus();
            }
        };
        canvas.show(ui, &mut store, &mut FlowCanvasCallbacks::new(&mut draw));
        assert!(!canvas.has_focus(ui.ctx()));
        assert_eq!(canvas.editing_node(), Some(node));
        assert!(ime_state(ui.ctx()).active);
        canvas.end_edit(ui.ctx());
        assert_eq!(canvas.editing_node(), None);
        assert!(canvas.has_focus(ui.ctx()));
        assert!(!ime_state(ui.ctx()).active);
        assert!(ime_state(ui.ctx()).blocked);
    });
    let after = step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        0.04,
        vec![
            key(Key::V, command, false),
            Event::Paste("stale".into()),
            key(Key::F2, Modifiers::NONE, true),
        ],
    );
    assert!(after.paste_request.is_none());
    assert!(after.events.contains(&CanvasEvent::EditRequested(node)));
    let fresh = step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        0.05,
        vec![Event::Paste("fresh".into())],
    );
    assert_eq!(fresh.paste_request.unwrap().text.as_deref(), Some("fresh"));
}

#[test]
fn popovers_flip_at_safe_edges_and_avoid_the_painted_minimap() {
    let ctx = egui::Context::default();
    let mut graph = Graph::new();
    let node = graph.add_node(
        Node::new("near top", CanvasPoint::new(240., 36.), ())
            .with_fixed_size(CanvasSize::new(120., 60.)),
    );
    let mut store = GraphStore::new(graph);
    let mut canvas = FlowCanvasState::default()
        .with_appearance(CanvasAppearance::default().with_minimap(MiniMapPlacement::BottomRight));
    canvas.set_safe_insets(ViewInsets::new(24., 32., 36., 42.));
    let size = ViewSize::new(128., 58.);
    assert!(
        canvas
            .place_popover_at_point(
                ViewPoint::new(100., 20.),
                size,
                PopoverPlacement::Top,
                8.,
                4.
            )
            .is_none()
    );
    step_canvas(&ctx, &mut canvas, &mut store, 0., vec![]);
    let safe = canvas.viewport_metrics().unwrap().safe_view_rect().unwrap();
    let by_node = canvas
        .place_popover_for_node(&store, node, size, PopoverPlacement::Top, 8., 4.)
        .unwrap();
    assert_eq!(by_node.top(), 104.);
    assert_eq!(safe.intersect(by_node), Some(by_node));
    let map = canvas.minimap_bounds().unwrap();
    let anchor = ViewPoint::new(map.center().unwrap().x, map.top() - 10.);
    let by_point = canvas
        .place_popover_at_point(anchor, size, PopoverPlacement::Bottom, 4., 4.)
        .unwrap();
    assert_eq!(by_point.size, size);
    assert!(!by_point.intersects(map));
    assert_eq!(safe.intersect(by_point), Some(by_point));
    let clamped = ViewRect::new(canvas.clamp_overlay_pos(map.origin, size, 4.), size);
    assert_eq!(safe.intersect(clamped), Some(clamped));
    assert!(!clamped.intersects(map));
    assert!(
        canvas
            .place_popover_for_node(
                &store,
                NodeId::new(),
                size,
                PopoverPlacement::AutoAroundPoint,
                0.,
                0.
            )
            .is_none()
    );
}

#[test]
fn stats_and_visible_ids_match_mounted_cards_and_selection_history_helpers() {
    let ctx = egui::Context::default();
    let (mut store, left, edge) = labeled_graph();
    let right = store.edge(edge).unwrap().target;
    let mut canvas = FlowCanvasState::default();
    let response = step_canvas(&ctx, &mut canvas, &mut store, 0., vec![]);
    assert_eq!(
        (
            response.stats.mounted_nodes,
            response.stats.visible_edges,
            response.stats.routed_edges,
            response.stats.lod
        ),
        (2, 1, 1, NodeLod::Full)
    );
    let visible = canvas.visible_node_ids();
    assert_eq!(visible.len(), 2);
    assert!(visible.contains(&left) && visible.contains(&right));
    assert!(canvas.select_nodes(&store, [left, right, left, NodeId::new()]));
    assert!(!canvas.select_nodes(&store, [right, left]));
    let response = step_canvas(&ctx, &mut canvas, &mut store, 0.1, vec![]);
    assert!(response.events.contains(&CanvasEvent::SelectionChanged {
        selection: canvas.engine.view().selection().clone(),
        origin: ChangeOrigin::Programmatic
    }));
    assert!(canvas.clear_selection(&store));
    assert!(!canvas.clear_selection(&store));
    let before = store.node(left).unwrap().pos;
    let after = CanvasPoint::new(92., 84.);
    store.move_nodes([(left, after)]).unwrap();
    canvas.begin_edit(left);
    assert!(!canvas.undo(&mut store));
    canvas.end_edit(&ctx);
    assert!(canvas.undo(&mut store));
    assert_eq!(store.node(left).unwrap().pos, before);
    assert!(canvas.redo(&mut store));
    assert_eq!(store.node(left).unwrap().pos, after);
}

#[test]
fn node_context_tracks_zoom_and_settled_scale() {
    let ctx = egui::Context::default();
    let mut graph = Graph::new();
    let [left, right] = [195., 380.].map(|x| {
        graph.add_node(
            Node::new("card", CanvasPoint::new(x, 180.), ())
                .with_fixed_size(CanvasSize::new(100., 80.)),
        )
    });
    let mut store = GraphStore::new(graph);
    let mut canvas = FlowCanvasState::default();
    canvas.select_nodes(&store, [left, right]);
    let check =
        |canvas: &mut FlowCanvasState, store: &mut GraphStore, time, zooming, panning, settled| {
            let mut rendered = 0;
            run_frame(&ctx, raw_frame(time, vec![]), |ui| {
                let mut draw =
                    |ui: &mut egui::Ui, source: &GraphStore, n: &mut NodeRenderContext<'_>| {
                        rendered += 1;
                        assert_eq!(n.lod(), n.item.lod);
                        assert_eq!(
                            n.is_measuring_canonical(),
                            n.item.accepts_canonical_measurement()
                        );
                        assert_eq!(n.selected_count(), 2);
                        assert_eq!(
                            (n.is_zooming(), n.is_panning(), n.is_viewport_moving()),
                            (zooming, panning, zooming || panning)
                        );
                        assert_eq!(n.settled_zoom(), settled);
                        assert_eq!(n.zoom_scale_ratio(), n.zoom / settled);
                        assert_eq!(n.scale_px(10.), 10. * n.zoom);
                        assert_eq!(n.scale_clamped(200., 8., 80.), 80.);
                        assert_eq!(n.font_px(1., 8., 18.), 8.);
                        assert_eq!(n.quantized_zoom(0.25), (n.zoom * 4.).round() / 4.);
                        assert_eq!(n.quantized_zoom(f32::NAN), n.zoom);
                        assert!(n.fits_screen_px(90., 70.));
                        assert!(!n.fits_screen_px(160., 120.));
                        card(ui, source, n);
                    };
                canvas.show(ui, store, &mut FlowCanvasCallbacks::new(&mut draw));
            });
            assert_eq!(rendered, 2);
        };
    check(&mut canvas, &mut store, 0., false, false, 1.);
    assert!(canvas.set_zoom(1.25, Some(ViewportTransition::SPRING)));
    check(&mut canvas, &mut store, 60., true, false, 1.);
    check(&mut canvas, &mut store, 60.016, true, false, 1.);
    for frame in 2..=200 {
        step_canvas(
            &ctx,
            &mut canvas,
            &mut store,
            60. + f64::from(frame) * 0.016,
            vec![],
        );
        if !canvas.engine.needs_tick() {
            break;
        }
    }
    check(&mut canvas, &mut store, 64., false, false, 1.25);
    canvas.pan_by(
        jellyflow::ViewDelta::new(24., 16.),
        Some(ViewportTransition::SPRING),
    );
    check(&mut canvas, &mut store, 80., false, true, 1.25);
}

#[test]
fn node_context_exposes_drop_intent_only_to_the_target_card() {
    let ctx = egui::Context::default();
    let mut graph = Graph::new();
    let container = graph.add_node(Node::container_frame(
        "group",
        CanvasRect::new(CanvasPoint::new(60., 80.), CanvasSize::new(220., 180.)),
        (),
    ));
    let other = graph.add_node(
        Node::new("other", CanvasPoint::new(350., 120.), ())
            .with_fixed_size(CanvasSize::new(100., 80.)),
    );
    let mut store = GraphStore::new(graph);
    let mut profile = CanvasProfile::spatial_hypertext();
    profile.drop.enable_container_drop = true;
    let mut canvas = FlowCanvasState::new(profile);
    step_canvas(&ctx, &mut canvas, &mut store, 0., vec![]);
    let payload: jellyflow::ExternalDragPayload =
        ExternalDragPayload::new("card", "Card").with_kind("note");
    canvas.begin_external_drag(payload.clone());
    let mut seen = Vec::new();
    let pos = pos2(150., 160.);
    run_frame(
        &ctx,
        raw_frame(0.1, vec![Event::PointerMoved(pos), button(pos, true)]),
        |ui| {
            let mut draw =
                |ui: &mut egui::Ui, source: &GraphStore, n: &mut NodeRenderContext<'_>| {
                    assert!(!n.is_connecting() && n.active_connection().is_none());
                    assert_eq!(n.is_drop_target(), n.drop_intent().is_some());
                    seen.push((n.id(), n.drop_intent()));
                    card(ui, source, n);
                };
            canvas.show(ui, &mut store, &mut FlowCanvasCallbacks::new(&mut draw));
        },
    );
    assert!(
        seen.contains(&(container, Some(DropIntent::InsideContainer { container }))),
        "{seen:?}"
    );
    assert!(seen.contains(&(other, None)));
    assert_eq!(canvas.active_external_drag(), Some(&payload));
}

#[test]
fn rejected_wire_stays_still_and_node_context_keeps_the_live_connection() {
    use jellyflow_egui::EdgeStyleTarget;
    let ctx = egui::Context::default();
    let mut graph = Graph::new();
    let [left, right] = [100., 360.].map(|x| {
        graph.add_node(
            Node::new("output", CanvasPoint::new(x, 140.), ())
                .with_fixed_size(CanvasSize::new(100., 80.)),
        )
    });
    let [from, invalid] =
        [left, right].map(|node| graph.add_port(Port::new(node, "out", PortDirection::Out)));
    let mut store = GraphStore::new(graph);
    let mut canvas = FlowCanvasState::default().with_shader_graph_preset();
    let mut frame = |time, events, rejected| {
        let out = run_frame(&ctx, raw_frame(time, events), |ui| {
            let mut draw =
                |ui: &mut egui::Ui, source: &GraphStore, n: &mut NodeRenderContext<'_>| {
                    card(ui, source, n);
                    let port = if n.id() == left { from } else { invalid };
                    n.track_port(
                        ui,
                        port,
                        HandlePosition::Right,
                        Rect::from_center_size(n.rect.right_center(), Vec2::splat(10.)),
                    );
                    if rejected {
                        assert!(n.is_connecting());
                        assert_eq!(n.is_connection_target(), n.id() == right);
                        let wire = n.active_connection().unwrap();
                        assert_eq!(wire.from.anchor.port_id(), Some(from));
                        let (target, decision) = wire.target.as_ref().unwrap();
                        assert_eq!(target.anchor.port_id(), Some(invalid));
                        assert!(!decision.is_allowed());
                    }
                };
            let mut resolver = |_: &GraphStore, target, role| {
                assert_eq!(role, jellyflow::EdgeVisualRole::Default);
                assert!(matches!(target, EdgeStyleTarget::ConnectionPreview { .. }));
                EdgeStyle::default().with_animated(true).with_speed(35.)
            };
            let mut cb =
                FlowCanvasCallbacks::new(&mut draw).with_edge_visual_style_resolver(&mut resolver);
            let response = canvas.show(ui, &mut store, &mut cb);
            if rejected {
                assert!(!response.animated);
            }
        });
        let invalid_color = canvas.appearance.theme.invalid;
        out.shapes.into_iter().find_map(|s| match s.shape {
            Shape::Mesh(mesh) if mesh.vertices.iter().any(|v| v.color == invalid_color) => {
                Some(mesh)
            }
            _ => None,
        })
    };
    frame(0., vec![], false);
    let start = pos2(200., 180.);
    let end = pos2(460., 180.);
    frame(
        0.01,
        vec![Event::PointerMoved(start), button(start, true)],
        false,
    );
    let first = frame(0.02, vec![Event::PointerMoved(end)], true).unwrap();
    let second = frame(1.0, vec![], true).unwrap();
    assert_eq!(first, second);
}

#[test]
fn wheel_zoom_settle_unfreezes_canonical_measurement_and_clips_frozen_overflow() {
    let ctx = egui::Context::default();
    let mut graph = Graph::new();
    let node = graph.add_node(
        Node::new("auto", CanvasPoint::new(180., 140.), ())
            .with_sizing(jellyflow::NodeSizing::auto()),
    );
    let mut store = GraphStore::new(graph);
    let mut canvas =
        FlowCanvasState::default().with_viewport_settle_delay(std::time::Duration::from_millis(80));
    let mut run_pass = |time: f64, events: Vec<Event>| {
        let mut observed = None;
        run_frame(&ctx, raw_frame(time, events), |ui| {
            let mut draw = |ui: &mut egui::Ui, _: &GraphStore, n: &mut NodeRenderContext<'_>| {
                let target_height = if n.is_zooming() { 260. } else { 64. * n.zoom };
                let _ = ui
                    .allocate_exact_size(vec2(120. * n.zoom, target_height), egui::Sense::hover());
                observed = Some((
                    n.is_zooming(),
                    n.item.zoom_measurement_frozen,
                    n.is_measuring_canonical(),
                    ui.clip_rect(),
                    n.rect,
                ));
            };
            canvas.show(ui, &mut store, &mut FlowCanvasCallbacks::new(&mut draw));
        });
        (observed.unwrap(), canvas.engine.view().node_size(node))
    };

    let ((zooming, frozen, canonical, _, _), initial_size) = run_pass(0.0, vec![]);
    assert!(!zooming && !frozen && canonical);

    let ((zooming, frozen, canonical, clip_rect, node_rect), zoomed_size) = run_pass(
        0.02,
        vec![Event::PointerMoved(pos2(240., 180.)), Event::Zoom(1.25)],
    );
    assert!(zooming && frozen && !canonical);
    assert!(clip_rect.max.y <= node_rect.max.y + 0.01);
    assert_eq!(zoomed_size, initial_size);

    let ((zooming, frozen, canonical, _, _), _) = run_pass(0.25, vec![]);
    assert!(!zooming && !frozen && canonical);
}

#[test]
fn clamp_overlay_pos_stays_inside_safe_area_around_flush_minimap() {
    let ctx = egui::Context::default();
    let (mut store, _, _) = labeled_graph();
    let mut canvas = FlowCanvasState::default()
        .with_appearance(CanvasAppearance::default().with_minimap(MiniMapPlacement::BottomRight));
    canvas.set_safe_insets(ViewInsets::new(140., 120., 140., 120.));
    step_canvas(&ctx, &mut canvas, &mut store, 0., vec![]);
    let safe = canvas.viewport_metrics().unwrap().safe_view_rect().unwrap();
    let map = canvas.minimap_bounds().unwrap();
    let overlay_size = ViewSize::new(safe.size.width - 32., safe.size.height - 32.);
    let pos = canvas.clamp_overlay_pos(map.origin, overlay_size, 8.);
    let placed = ViewRect::new(pos, overlay_size);
    assert_eq!(safe.intersect(placed), Some(placed));
}

#[test]
fn delete_resolver_can_reenter_context_during_paste_matching() {
    let ctx = egui::Context::default();
    let (mut store, _, _) = labeled_graph();
    let resolved = std::rc::Rc::new(std::cell::Cell::new(false));
    let mut canvas = FlowCanvasState::default().with_key_resolver({
        let ctx = ctx.clone();
        let resolved = resolved.clone();
        move |sample| {
            if sample.key == LogicalKey::Delete {
                let _ = ctx.memory(|m| m.focused());
                let _ = ctx.data(|data| data.get_temp::<bool>(egui::Id::NULL));
                resolved.set(true);
            }
            jellyflow::KeyBindingOverride::Inherit
        }
    });
    step_canvas(&ctx, &mut canvas, &mut store, 0., vec![]);
    canvas.request_focus(&ctx);
    step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        0.1,
        vec![key(Key::Delete, Modifiers::NONE, true)],
    );
    assert!(resolved.get());
}

#[test]
fn native_paste_requires_the_panes_command_v_binding() {
    use jellyflow::{HostShortcut, KeyBinding, KeyChord, KeymapMode, KeymapOverrides};
    for (mode, exact) in [
        (KeymapMode::Default, false),
        (KeymapMode::Default, true),
        (KeymapMode::HostOnly, false),
    ] {
        let ctx = egui::Context::default();
        let (mut store, _, _) = labeled_graph();
        let mut bindings = KeymapOverrides::default().with_mode(mode);
        if exact {
            let mac = ctx.os().is_mac();
            bindings.unbind(KeyChord::new(
                LogicalKey::Char('v'),
                jellyflow::ModifiersState::new(false, false, !mac, mac, true),
            ));
        } else if mode == KeymapMode::Default {
            bindings.unbind(KeyChord::secondary(LogicalKey::Char('v')));
        }
        bindings.bind(
            KeyChord::bare(LogicalKey::Char('g')),
            KeyBinding::Shortcut(HostShortcut::Paste),
        );
        let mut canvas = FlowCanvasState::default().with_keymap_overrides(bindings);
        step_canvas(&ctx, &mut canvas, &mut store, 0., vec![]);
        canvas.request_focus(&ctx);
        let image = egui::ColorImage::new([1, 1], vec![egui::Color32::WHITE]);
        for (i, event) in [
            Event::Paste("external".into()),
            Event::PasteImage(std::sync::Arc::new(image)),
        ]
        .into_iter()
        .enumerate()
        {
            let result = step_canvas(&ctx, &mut canvas, &mut store, 0.1 + i as f64, vec![event]);
            assert!(result.paste_request.is_none());
        }
        let result = step_canvas(
            &ctx,
            &mut canvas,
            &mut store,
            2.,
            vec![
                key(Key::G, Modifiers::NONE, true),
                Event::Paste("custom".into()),
            ],
        );
        assert_eq!(
            result.paste_request.unwrap().text.as_deref(),
            Some("custom")
        );
    }
}

#[test]
fn child_preedit_keeps_the_inline_editor_when_the_root_focuses_another_widget() {
    let ctx = egui::Context::default();
    ctx.set_embed_viewports(false);
    let child = egui::ViewportId::from_hash_of("editor viewport");
    let editor = egui::Id::unique("child editor");
    let mut store = store_with_graph_clipboard();
    let node = *store.graph().nodes.keys().next().unwrap();
    let mut canvas = FlowCanvasState::default();
    canvas.engine.sync(&store);
    canvas.begin_edit(node);
    let mut text = String::new();
    let mut show_child = |time, events| {
        let mut raw = raw_frame(time, events);
        raw.viewport_id = child;
        raw.viewports.insert(
            child,
            egui::ViewportInfo {
                parent: Some(egui::ViewportId::ROOT),
                ..Default::default()
            },
        );
        run_frame(&ctx, raw, |ui| {
            if time > 0. {
                assert!(ui.memory(|m| m.has_focus(editor)));
            }
            let mut draw = |ui: &mut egui::Ui, _: &GraphStore, n: &mut NodeRenderContext<'_>| {
                if n.is_editing() {
                    let response = ui.add(egui::TextEdit::singleline(&mut text).id(editor));
                    if time == 0. {
                        response.request_focus();
                    }
                }
            };
            let response = canvas.show(ui, &mut store, &mut FlowCanvasCallbacks::new(&mut draw));
            assert_eq!(
                canvas.editing_node(),
                Some(node),
                "child pass {time}: {:?}",
                response.events
            );
            assert!(ui.memory(|m| m.has_focus(editor)));
        });
    };
    show_child(0., vec![]);
    // Let the canvas observe the transfer from the card to its native editor.
    show_child(0.1, vec![]);
    run_frame(&ctx, raw_frame(0.2, vec![]), |ui| {
        ctx.show_viewport_deferred(child, Default::default(), |_, _| {});
        ui.button("Root widget").request_focus();
    });
    show_child(
        0.3,
        vec![Event::Ime(egui::ImeEvent::Preedit {
            text: "ka".into(),
            active_range_chars: None,
        })],
    );
}

#[test]
fn preedit_is_released_on_clear_reload_click_and_drop() {
    use super::super::support::button;
    for exit in ["clear", "reload", "click", "drop"] {
        let ctx = egui::Context::default();
        let (mut store, node, _) = labeled_graph();
        let mut canvas = FlowCanvasState::default();
        step_canvas(&ctx, &mut canvas, &mut store, 0., vec![]);
        canvas.request_focus(&ctx);
        canvas.begin_edit(node);
        let preedit = Event::Ime(egui::ImeEvent::Preedit {
            text: "preedit".into(),
            active_range_chars: None,
        });
        run_frame(&ctx, raw_frame(0.1, vec![preedit]), |ui| {
            let mut draw = |ui: &mut egui::Ui, _: &GraphStore, n: &mut NodeRenderContext<'_>| {
                if n.is_editing() {
                    ui.text_edit_singleline(&mut String::new()).request_focus();
                }
            };
            canvas.show(ui, &mut store, &mut FlowCanvasCallbacks::new(&mut draw));
            assert!(ime_state(&ctx).active);
        });
        let mut events = vec![];
        match exit {
            "clear" => canvas.set_editing_node(None),
            "reload" => {
                store.reload_graph(store.graph().clone()).unwrap();
            }
            "click" => {
                let pos = egui::pos2(420., 310.);
                events.extend([Event::PointerMoved(pos), button(pos, true)]);
            }
            _ => canvas = FlowCanvasState::default(),
        }
        step_canvas(&ctx, &mut canvas, &mut store, 0.2, events);
        assert_eq!(canvas.editing_node(), None, "{exit}");
        canvas.select_node(&store, Some(node));
        canvas.request_focus(&ctx);
        let response = step_canvas(
            &ctx,
            &mut canvas,
            &mut store,
            0.3,
            vec![key(Key::F2, Modifiers::NONE, true)],
        );
        assert!(
            response.events.contains(&CanvasEvent::EditRequested(node)),
            "{exit}: {:?}",
            response.events
        );
    }
}

#[test]
fn custom_space_pan_releases_during_preedit_without_consuming_key_up() {
    let ctx = egui::Context::default();
    let (mut store, _, _) = labeled_graph();
    let mut bindings = jellyflow::KeymapOverrides::default();
    bindings.bind(
        jellyflow::KeyChord::bare(LogicalKey::Char('g')),
        jellyflow::KeyBinding::SpacePan(true),
    );
    let mut canvas = FlowCanvasState::default().with_keymap_overrides(bindings);
    step_canvas(&ctx, &mut canvas, &mut store, 0., vec![]);
    canvas.request_focus(&ctx);
    step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        0.1,
        vec![key(Key::G, Modifiers::NONE, true)],
    );
    assert_eq!(
        canvas.engine.presentation(&store).cursor,
        jellyflow::CursorHint::Grab
    );
    let release = key(Key::G, Modifiers::NONE, false);
    run_frame(
        &ctx,
        raw_frame(
            0.2,
            vec![
                Event::Ime(egui::ImeEvent::Preedit {
                    text: "active".into(),
                    active_range_chars: None,
                }),
                release.clone(),
            ],
        ),
        |ui| {
            canvas.show(ui, &mut store, &mut FlowCanvasCallbacks::new(&mut card));
            assert!(ui.input(|i| i.events.contains(&release)));
            assert_ne!(
                canvas.engine.presentation(&store).cursor,
                jellyflow::CursorHint::Grab
            );
        },
    );
    let pos = egui::pos2(420., 310.);
    step_canvas(
        &ctx,
        &mut canvas,
        &mut store,
        0.3,
        vec![
            Event::PointerMoved(pos),
            super::super::support::button(pos, true),
        ],
    );
    assert!(!canvas.engine.is_panning());
}

#[test]
fn editor_owned_keys_do_not_activate_an_indicator_but_accesskit_can() {
    use egui::accesskit::{Action, ActionRequest, TreeId};
    use jellyflow::{OffscreenIndicatorClickPolicy, OffscreenIndicatorPolicy};

    for (activation, external) in [(Key::Enter, false), (Key::Space, true)] {
        let ctx = egui::Context::default();
        let mut graph: Graph = Graph::new();
        let far = graph.add_node(Node::new("far", CanvasPoint::new(1600., 200.), ()));
        let mut store = GraphStore::new(graph);
        let mut canvas = FlowCanvasState::default()
            .with_host_reduce_motion(true)
            .with_offscreen_indicator_policy(OffscreenIndicatorPolicy::standard())
            .with_offscreen_indicator_click_policy(OffscreenIndicatorClickPolicy::FocusAndEmit);
        let id = step_canvas(&ctx, &mut canvas, &mut store, 0., vec![])
            .response
            .id
            .with((ctx.viewport_id(), store.document_key()))
            .with(("indicator", far));
        canvas.set_external_text_editing(external);
        ctx.memory_mut(|m| m.request_focus(id));
        let before = canvas.engine.viewport();
        let mut events = vec![];
        if !external {
            events.push(Event::Ime(egui::ImeEvent::Preedit {
                text: "ka".into(),
                active_range_chars: None,
            }));
        }
        events.push(key(activation, Modifiers::NONE, true));
        let clicked = |event: &CanvasEvent| matches!(event, CanvasEvent::OffscreenIndicatorClicked { representative, .. } if *representative == far);
        let blocked = step_canvas(&ctx, &mut canvas, &mut store, 0.1, events);
        assert!(!blocked.events.iter().any(clicked));
        assert_eq!(before, canvas.engine.viewport());

        let click = Event::AccessKitActionRequest(ActionRequest {
            action: Action::Click,
            target_tree: TreeId::ROOT,
            target_node: id.accesskit_id(),
            data: None,
        });
        let accessible = step_canvas(&ctx, &mut canvas, &mut store, 0.2, vec![click]);
        assert!(accessible.events.iter().any(clicked));
        assert_ne!(before, canvas.engine.viewport());
    }
}

#[test]
fn keyboard_indicator_click_obeys_each_click_policy_once() {
    use jellyflow::{OffscreenIndicatorClickPolicy::*, OffscreenIndicatorPolicy};
    for policy in [Focus, EmitEvent, FocusAndEmit] {
        let ctx = egui::Context::default();
        let mut graph: jellyflow::Graph = jellyflow::Graph::new();
        let far = graph.add_node(jellyflow::Node::new(
            "far",
            CanvasPoint::new(1600., 200.),
            (),
        ));
        let mut store = GraphStore::new(graph);
        let mut canvas = FlowCanvasState::default()
            .with_host_reduce_motion(true)
            .with_offscreen_indicator_policy(OffscreenIndicatorPolicy::standard())
            .with_offscreen_indicator_click_policy(policy);
        let response = step_canvas(&ctx, &mut canvas, &mut store, 0., vec![]);
        let id = response
            .response
            .id
            .with((ctx.viewport_id(), store.document_key()))
            .with(("indicator", far));
        ctx.memory_mut(|m| m.request_focus(id));
        let before = canvas.engine.viewport();
        let result = step_canvas(
            &ctx,
            &mut canvas,
            &mut store,
            0.1,
            vec![key(Key::Enter, Modifiers::NONE, true)],
        );
        let clicks = result.events.iter().filter(|event| matches!(event, CanvasEvent::OffscreenIndicatorClicked { representative, count: 1, .. } if *representative == far)).count();
        assert_eq!(clicks, usize::from(policy != Focus));
        assert_eq!(before != canvas.engine.viewport(), policy != EmitEvent);
    }
}
