use super::*;
use crate::backend::{Hsla, ScrollDelta, ScrollEvent, ScrollSource, TouchPhase, Window, hsla};
use crate::{CanvasAppearance, EdgeStyle, MiniMapPlacement, edge_style_resolver};
use jellyflow::{
    CanvasEvent, DropIntent, Edge, HandlePosition, HitTarget, LogicalKey, NodeLod,
    PopoverPlacement, Port, PortDirection, ViewPoint, ViewRect, ViewSize,
};
use std::cell::Cell;

#[test]
fn hidden_focus_preserves_selection_and_reveal_publishes_one_focus_event() {
    let mut graph = Graph::new();
    let selected = graph.add_node(card(120., 80.));
    let hidden = graph.add_node(hidden_card(280., 80.));
    let outside = graph.add_node(card(440., 80.));
    let (_, mut ui, canvas) = mount(graph);
    let events = Rc::new(RefCell::new(Vec::new()));
    let captured = events.clone();
    ui.update(|window, cx| {
        cx.subscribe(&canvas, move |_, event, _| {
            if let FlowCanvasEvent::Engine(CanvasEvent::FocusRootChanged { root, .. }) = event {
                captured.borrow_mut().push(*root);
            }
        })
        .detach();
        canvas.update(cx, |canvas, cx| {
            canvas.select_node(Some(selected), cx);
            canvas.focus_node(hidden, true, None, window, cx);
            assert_eq!(
                canvas.selection().nodes.into_iter().collect::<Vec<_>>(),
                vec![selected]
            );
            canvas.set_focus_root(Some(selected), false, window, cx);
        });
    });
    events.borrow_mut().clear();
    ui.update(|window, cx| {
        canvas.update(cx, |canvas, cx| {
            canvas.reveal_node_in_window(
                outside,
                RevealOptions::default().with_allow_exit_focus_root(true),
                None,
                window,
                cx,
            );
        });
    });
    assert_eq!(*events.borrow(), vec![None]);
}

#[test]
fn minimap_capture_is_distinct_from_ordinary_pan() {
    let mut graph = Graph::new();
    graph.add_node(card(140., 120.));
    let (_, mut ui, canvas) = mount(graph);
    let mods = Modifiers::default();
    let pan = point(px(460.), px(280.));
    ui.update(|_, cx| {
        canvas.update(cx, |canvas, cx| canvas.set_tool_mode(ToolMode::Hand, cx));
    });
    let start_panel = ui.read(|cx| canvas.read(cx).minimap_bounds());
    let pan_end = pan + point(px(40.), px(15.));
    ui.simulate_mouse_down(pan, MouseButton::Left, mods);
    ui.simulate_mouse_move(pan_end, Some(MouseButton::Left), mods);
    assert!(ui.read(|cx| canvas.read(cx).is_viewport_moving()));
    assert!(!ui.read(|cx| canvas.read(cx).is_minimap_dragging()));
    ui.update(|_, cx| {
        canvas.update(cx, |canvas, cx| {
            canvas.set_minimap_placement(MiniMapPlacement::TopLeft, cx);
        })
    });
    ui.refresh().unwrap();
    assert_ne!(ui.read(|cx| canvas.read(cx).minimap_bounds()), start_panel);
    ui.simulate_mouse_up(pan_end, MouseButton::Left, mods);
    let minimap = ui.read(|cx| {
        let canvas = canvas.read(cx);
        canvas.view_to_window(canvas.minimap_bounds().unwrap().center().unwrap())
    });
    ui.simulate_mouse_down(minimap, MouseButton::Left, mods);
    assert!(ui.read(|cx| canvas.read(cx).is_minimap_dragging()));
    let before = ui.read(|cx| canvas.read(cx).minimap_bounds());
    ui.update(|_, cx| {
        canvas.update(cx, |canvas, cx| {
            canvas.set_minimap_placement(MiniMapPlacement::BottomRight, cx);
        })
    });
    ui.refresh().unwrap();
    assert_eq!(ui.read(|cx| canvas.read(cx).minimap_bounds()), before);
    ui.simulate_mouse_up(minimap, MouseButton::Left, mods);
    ui.refresh().unwrap();
    assert!(!ui.read(|cx| canvas.read(cx).is_minimap_dragging()));
    assert_ne!(ui.read(|cx| canvas.read(cx).minimap_bounds()), before);
}

#[test]
fn dragging_a_wire_keeps_the_source_connect_handle_visible() {
    let mut graph = Graph::new();
    let node = graph.add_node(card(100., 90.));
    let (_, mut ui, canvas) = mount(graph);
    let mods = Modifiers::default();
    ui.simulate_mouse_move(point(px(180.), px(122.)), None, mods);
    ui.refresh().unwrap();
    let (source_handle, border) = ui.read(|cx| {
        let canvas = canvas.read(cx);
        let offset = canvas.profile().connection.node_connect_handle_offset_px;
        let center = canvas.view_to_window(ViewPoint::new(196. + offset, 122.));
        (center, canvas.appearance().theme.handle_stroke)
    });
    assert_eq!(
        ui.read(|cx| canvas
            .read(cx)
            .pick_detail(source_handle)
            .map(|hit| hit.target)),
        Some(HitTarget::Connect(node, HandlePosition::Right)),
    );
    ui.simulate_mouse_down(source_handle, MouseButton::Left, mods);
    let end = point(px(420.), px(220.));
    ui.simulate_mouse_move(end, Some(MouseButton::Left), mods);
    ui.refresh().unwrap();
    ui.update(|window, _| {
        let scale = window.scale_factor();
        assert!(window.painted_quads().into_iter().any(|quad| {
            let center = quad.bounds.center();
            quad.border_color == border
                && (center.x.as_f32() / scale - source_handle.x.as_f32()).abs() < 1.0
                && (center.y.as_f32() / scale - source_handle.y.as_f32()).abs() < 1.0
        }));
    });
    ui.simulate_mouse_up(end, MouseButton::Left, mods);
}

#[test]
fn edge_animation_uses_executor_time_and_reduced_motion_stops_it() {
    let mut graph = Graph::new();
    let source = graph.add_node(card(80., 110.));
    let target = graph.add_node(card(560., 170.));
    graph.add_edge(Edge::between_nodes(source, target));
    let (_, mut ui, canvas) = mount(graph);
    ui.update(|_, cx| {
        canvas.update(cx, |canvas, cx| {
            canvas.set_edge_style_resolver(
                Some(edge_style_resolver(|_, _, _| {
                    EdgeStyle::default().with_animated(true).with_speed(30.)
                })),
                cx,
            );
        })
    });
    ui.refresh().unwrap();
    ui.update(|window, cx| window.simulate_next_frame(cx));
    ui.refresh().unwrap();
    let before = ui.read(|cx| canvas.read(cx).edge_anim_phase.get());
    ui.executor().advance_clock(Duration::from_millis(37));
    ui.update(|window, cx| window.simulate_next_frame(cx));
    let after = ui.read(|cx| canvas.read(cx).edge_anim_phase.get());
    assert!((after - before - 0.037).abs() < 1e-6, "{before} -> {after}");
    ui.update(|_, cx| canvas.update(cx, |c, cx| c.set_host_reduce_motion(true, cx)));
    ui.refresh().unwrap();
    assert!(!ui.read(|cx| canvas.read(cx).edge_anim_scheduled.is_scheduled()));
    ui.update(|_, cx| {
        cx.set_reduce_motion(true);
        canvas.update(cx, |c, cx| c.set_host_reduce_motion(false, cx));
    });
    ui.refresh().unwrap();
    assert!(ui.read(|cx| canvas.read(cx).is_motion_disabled()));
    ui.executor().advance_clock(Duration::from_secs(2));
    ui.update(|window, cx| window.simulate_next_frame(cx));
    assert_eq!(ui.read(|cx| canvas.read(cx).edge_anim_phase.get()), after);
    assert!(ui.read(|cx| canvas.read(cx).last_edge_anim_at.get().is_none()));
    ui.update(|_, cx| {
        cx.set_reduce_motion(false);
        canvas.update(cx, |c, cx| {
            c.set_motion_profile(jellyflow::MotionProfile::instant(), cx)
        });
    });
    ui.refresh().unwrap();
    assert!(!ui.read(|cx| canvas.read(cx).edge_anim_scheduled.is_scheduled()));
}

#[test]
fn popovers_avoid_safe_insets_and_minimap_and_stats_follow_completed_frames() {
    let mut graph = Graph::new();
    let node = graph.add_node(card(120., 90.));
    let other = graph.add_node(card(460., 190.));
    let hidden = graph.add_node(hidden_card(200., 300.));
    graph.add_edge(Edge::between_nodes(node, other));
    let (_, mut ui, canvas) = mount(graph);
    ui.update(|_, cx| {
        canvas.update(cx, |canvas, cx| {
            canvas.set_safe_insets(ViewInsets::new(35., 45., 40., 55.), cx);
        })
    });
    ui.refresh().unwrap();
    ui.read(|cx| {
        let canvas = canvas.read(cx);
        let stats = canvas.frame_stats();
        assert_eq!(
            (stats.mounted_nodes, stats.visible_edges, stats.routed_edges),
            (2, 1, 1)
        );
        assert_eq!(stats.lod, NodeLod::Full);
        let size = ViewSize::new(220., 140.);
        let safe = canvas
            .safe_insets()
            .inset_rect(canvas.viewport_size())
            .unwrap();
        let panel = canvas.minimap_bounds().unwrap();
        for placement in [
            PopoverPlacement::Top,
            PopoverPlacement::Bottom,
            PopoverPlacement::Left,
            PopoverPlacement::Right,
            PopoverPlacement::AutoAroundPoint,
        ] {
            for point in [
                ViewPoint::new(0., 0.),
                ViewPoint::new(900., 640.),
                panel.center().unwrap(),
            ] {
                let rect = canvas
                    .place_popover_at_point(point, size, placement, 8., 6.)
                    .unwrap();
                assert!(rect.is_positive_finite());
                assert!(rect.left() >= safe.left() && rect.top() >= safe.top());
                assert!(rect.right() <= safe.right() && rect.bottom() <= safe.bottom());
                assert!(!rect.intersects(panel));
            }
            assert!(
                canvas
                    .place_popover_for_node(node, size, placement, 8., 6.)
                    .is_some()
            );
            assert!(
                canvas
                    .place_popover_for_node(hidden, size, placement, 8., 6.)
                    .is_none()
            );
        }
        assert_eq!(
            canvas.place_popover_for_node(
                jellyflow::NodeId::new(),
                size,
                PopoverPlacement::Top,
                0.,
                0.
            ),
            None
        );
        assert_eq!(
            canvas.place_popover_at_point(
                ViewPoint::new(f32::NAN, 0.),
                size,
                PopoverPlacement::Top,
                0.,
                0.
            ),
            None
        );
    });
}

#[test]
fn key_samples_expose_native_keys_and_platform_modifiers() {
    for (text, expected) in [
        ("escape", LogicalKey::Escape),
        ("space", LogicalKey::Space),
        ("up", LogicalKey::ArrowUp),
        ("delete", LogicalKey::Delete),
        ("a", LogicalKey::Char('a')),
    ] {
        let sample = crate::key_sample_from_keystroke(&Keystroke::parse(text).unwrap()).unwrap();
        assert_eq!(sample.key, expected);
        assert!(sample.pressed && !sample.repeat && !sample.composing);
    }
    let command = if cfg!(target_os = "macos") {
        "cmd-shift-z"
    } else {
        "ctrl-shift-z"
    };
    let sample = crate::key_sample_from_keystroke(&Keystroke::parse(command).unwrap()).unwrap();
    assert!(sample.modifiers.secondary && sample.modifiers.shift);
    let mut unsupported = Keystroke::parse("a").unwrap();
    unsupported.key = "unsupported-key".into();
    assert!(crate::key_sample_from_keystroke(&unsupported).is_none());
}

pub(super) fn mount_custom(
    graph: Graph,
    renderer: crate::NodeRenderer<GraphStore>,
    configure: impl FnOnce(Canvas) -> Canvas + 'static,
) -> (VisualTestContext, Entity<Canvas>) {
    let mut app = TestAppContext::single();
    app.update(|cx| cx.set_reduce_motion(false));
    let source = app.new(|_| GraphStore::new(graph));
    let window = app.open_window(size(px(900.), px(640.)), move |_, cx| {
        configure(FlowCanvas::new("wave23", source, renderer, cx))
    });
    let canvas = window.root(&mut app).unwrap();
    let mut ui = VisualTestContext::from_window(window.into(), &app);
    ui.refresh().unwrap();
    (ui, canvas)
}

fn hidden_card(x: f32, y: f32) -> Node<()> {
    let mut node = card(x, y);
    node.hidden = true;
    node
}

#[test]
fn node_context_helpers_follow_mount_motion_lod_and_selection() {
    let mut graph = Graph::new();
    let node = graph.add_node(card(100., 90.));
    let latest = Rc::new(RefCell::new(None));
    let capture = latest.clone();
    let (mut ui, canvas) = mount_custom(
        graph,
        node_renderer(move |_, context, _, _| {
            *capture.borrow_mut() = Some(context.clone());
            div().size_full()
        }),
        |canvas| {
            canvas
                .with_spatial_preset()
                .with_tool_mode(ToolMode::Select)
        },
    );
    let initial = latest.borrow().clone().unwrap();
    assert_eq!(initial.lod(), NodeLod::Full);
    assert!(initial.is_measuring_canonical());
    assert!(!initial.is_zooming() && !initial.is_panning() && !initial.is_viewport_moving());
    assert_eq!(initial.selected_count(), 0);
    assert_eq!(initial.settled_zoom(), 1.);
    assert_eq!(initial.zoom_scale_ratio(), 1.);
    assert_eq!(initial.scale_px(12.), 12.);
    assert_eq!(initial.scale_clamped(12., 16., 40.), 16.);
    assert_eq!(initial.font_px(12., 8., 24.), 12.);
    assert_eq!(initial.quantized_zoom(0.25), 1.);
    assert_eq!(initial.quantized_zoom(f32::NAN), 1.);
    assert!(initial.fits_screen_px(96., 64.));
    assert!(!initial.fits_screen_px(97., 64.));
    ui.update(|window, cx| {
        canvas.update(cx, |canvas, cx| {
            canvas.select_node(Some(node), cx);
            canvas.set_zoom(1.8, Some(ViewportTransition::SPRING), window, cx);
        })
    });
    next_tick(&mut ui);
    ui.refresh().unwrap();
    let zooming = latest.borrow().clone().unwrap();
    assert!(zooming.is_zooming() && zooming.is_viewport_moving() && !zooming.is_panning());
    assert_eq!(zooming.selected_count(), 1);
    assert_eq!(zooming.settled_zoom(), 1.);
    assert!((zooming.zoom_scale_ratio() - zooming.zoom).abs() < 1e-5);
    settle(&mut ui, &canvas);
    ui.refresh().unwrap();
    let settled = latest.borrow().clone().unwrap();
    assert_eq!(settled.settled_zoom(), settled.zoom);
    assert_eq!(settled.zoom_scale_ratio(), 1.);
    let pan = point(px(500.), px(320.));
    ui.simulate_mouse_down(pan, MouseButton::Middle, Modifiers::default());
    ui.simulate_mouse_move(
        pan + point(px(25.), px(0.)),
        Some(MouseButton::Middle),
        Modifiers::default(),
    );
    ui.refresh().unwrap();
    assert!(latest.borrow().as_ref().unwrap().is_panning());
    ui.simulate_mouse_up(pan, MouseButton::Middle, Modifiers::default());
    ui.update(|_, cx| {
        canvas.update(cx, |canvas, cx| {
            canvas.set_node_lod_override(node, Some(NodeLod::Compact), cx);
        })
    });
    ui.refresh().unwrap();
    let compact = latest.borrow().clone().unwrap();
    assert_eq!(compact.lod(), NodeLod::Compact);
    assert!(!compact.is_measuring_canonical());
}

#[test]
fn collapsed_container_clips_oversized_children() {
    let mut graph = Graph::new();
    graph.add_node(
        card(100., 90.)
            .with_is_container(true)
            .with_container_collapsed(true),
    );
    let ink = hsla(0.4, 0.85, 0.4, 1.);
    let rect = Rc::new(Cell::new(ViewRect::default()));
    let captured = rect.clone();
    let (mut ui, _) = mount_custom(
        graph,
        node_renderer(move |_, context, _, _| {
            captured.set(context.item.screen_rect());
            div().w(px(320.)).h(px(240.)).bg(ink)
        }),
        |canvas| {
            canvas
                .with_appearance(CanvasAppearance::default().with_minimap(MiniMapPlacement::Hidden))
        },
    );
    ui.update(|window, _| {
        let expected = rect.get();
        assert!(expected.size.height < 100.);
        let matching: Vec<_> = window
            .painted_quads()
            .into_iter()
            .filter(|quad| quad.background == ink.into())
            .collect();
        assert!(!matching.is_empty());
        for quad in &matching {
            let mask = quad.content_mask.bounds;
            let scale = window.scale_factor();
            assert!(mask.origin.x.as_f32() >= expected.left() * scale);
            assert!(mask.origin.y.as_f32() >= expected.top() * scale);
            assert!(mask.bottom().as_f32() <= expected.bottom() * scale + 0.01);
        }
        capture_clip_artifact(window, ink, "folded-header.svg");
    });
}

#[test]
fn zoom_frozen_auto_card_clips_without_updating_canonical_size() {
    let mut graph = Graph::new();
    let node = graph.add_node(card(280., 200.).with_sizing(NodeSizing::auto()));
    let ink = hsla(0.55, 0.8, 0.4, 1.);
    let latest = Rc::new(RefCell::new(None));
    let capture = latest.clone();
    let (mut ui, canvas) = mount_custom(
        graph,
        node_renderer(move |_, context, _, _| {
            *capture.borrow_mut() = Some(context.clone());
            div()
                .w(px(120. * context.zoom))
                .h(px(if context.is_zooming() {
                    300.
                } else {
                    60. * context.zoom
                }))
                .bg(ink)
        }),
        |canvas| {
            canvas
                .with_spatial_preset()
                .with_appearance(CanvasAppearance::default().with_minimap(MiniMapPlacement::Hidden))
        },
    );
    let canonical = ui.read(|cx| canvas.read(cx).engine().view().node_size(node));
    ui.update(|window, cx| {
        canvas.update(cx, |canvas, cx| {
            canvas.set_zoom(1.6, Some(ViewportTransition::SPRING), window, cx);
        })
    });
    next_tick(&mut ui);
    ui.refresh().unwrap();
    let context = latest.borrow().clone().unwrap();
    assert!(context.is_zooming() && context.item.zoom_measurement_frozen);
    assert!(!context.is_measuring_canonical());
    assert_eq!(
        ui.read(|cx| canvas.read(cx).engine().view().node_size(node)),
        canonical
    );
    ui.update(|window, _| {
        let expected = context.item.screen_rect();
        let quads = window.painted_quads();
        let quad = quads
            .iter()
            .find(|quad| quad.background == ink.into())
            .unwrap();
        let scale = window.scale_factor();
        assert!(quad.bounds.size.height.as_f32() > expected.size.height * scale);
        let mask = quad.content_mask.bounds;
        // GPUI snaps native layout edges to logical pixels before painting.
        for (actual, edge) in [
            (mask.origin.x.as_f32(), expected.left()),
            (mask.origin.y.as_f32(), expected.top()),
            (mask.right().as_f32(), expected.right()),
            (mask.bottom().as_f32(), expected.bottom()),
        ] {
            assert!(
                (actual / scale - edge).abs() <= 1.0,
                "{mask:?}, {expected:?}"
            );
        }
        capture_clip_artifact(window, ink, "zoom-frozen.svg");
    });
}

pub(super) fn capture_clip_artifact(window: &Window, ink: Hsla, name: &str) {
    let Some(directory) = std::env::var_os("JELLYFLOW_GPUI_ARTIFACT_DIR") else {
        return;
    };
    use std::fmt::Write as _;
    let directory = std::path::PathBuf::from(directory);
    let rgb = ink.to_rgb();
    std::fs::create_dir_all(&directory).unwrap();
    let mut svg = String::from(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"900\" height=\"640\" viewBox=\"0 0 900 640\"><rect width=\"900\" height=\"640\" fill=\"#fafafa\"/>",
    );
    let scale = window.scale_factor();
    for (index, quad) in window
        .painted_quads()
        .iter()
        .filter(|quad| quad.background == ink.into())
        .enumerate()
    {
        let mask = quad.content_mask.bounds;
        let bounds = quad.bounds;
        write!(svg, "<defs><clipPath id=\"c{index}\"><rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\"/></clipPath></defs><rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" rx=\"{}\" fill=\"rgb({},{},{})\" clip-path=\"url(#c{index})\"/>",
            mask.origin.x.as_f32() / scale, mask.origin.y.as_f32() / scale, mask.size.width.as_f32() / scale, mask.size.height.as_f32() / scale,
            bounds.origin.x.as_f32() / scale, bounds.origin.y.as_f32() / scale, bounds.size.width.as_f32() / scale, bounds.size.height.as_f32() / scale,
            quad.corner_radii.top_left.as_f32()/scale,
            (rgb.r * 255.).round(), (rgb.g * 255.).round(), (rgb.b * 255.).round()).unwrap();
    }
    svg.push_str("</svg>");
    std::fs::write(directory.join(name), svg).unwrap();
}

#[test]
fn splice_resolver_commits_move_and_ports_atomically_and_rejection_is_final() {
    for accepted in [true, false] {
        let mut graph = Graph::new();
        let first = graph.add_node(card(60., 200.));
        let last = graph.add_node(card(500., 200.));
        let inserted = graph.add_node(card(280., 60.));
        let source = graph.add_port(Port::new(first, "out", PortDirection::Out));
        let target = graph.add_port(Port::new(last, "in", PortDirection::In));
        let input = graph.add_port(Port::new(inserted, "in", PortDirection::In));
        let output = graph.add_port(Port::new(inserted, "out", PortDirection::Out));
        let edge = graph.add_edge(Edge::between_ports(first, source, last, target));
        let (mut ui, canvas) = mount_custom(
            graph,
            node_renderer(|_, _, _, _| div().size_full()),
            move |canvas| {
                canvas.with_shader_graph_preset().with_edge_splice_resolver(
                    move |_, out, incoming| {
                        accepted && [(source, input), (output, target)].contains(&(out, incoming))
                    },
                )
            },
        );
        let start = point(px(328.), px(92.));
        let end = point(px(328.), px(232.));
        ui.simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
        ui.simulate_mouse_move(end, Some(MouseButton::Left), Modifiers::default());
        assert!(ui.read(
            |cx| matches!(canvas.read(cx).drop_preview(cx).map(|p| p.intent),
            Some(DropIntent::SpliceEdge { edge: id, .. }) if id == edge)
        ));
        ui.simulate_mouse_up(end, MouseButton::Left, Modifiers::default());
        ui.refresh().unwrap();
        ui.read(|cx| {
            let store = canvas.read(cx).source().read(cx);
            assert_eq!(store.graph().edges.len(), if accepted { 2 } else { 1 });
            assert_eq!(store.edge(edge).is_none(), accepted);
            if accepted {
                for (from, to) in [(source, input), (output, target)] {
                    assert!(store.graph().edges.values().any(|edge| {
                        edge.source_anchor.port_id() == Some(from)
                            && edge.target_anchor.port_id() == Some(to)
                    }));
                }
                assert!(store.node(inserted).unwrap().pos.y > 60.);
            } else {
                assert_eq!(
                    store.node(inserted).unwrap().pos,
                    CanvasPoint::new(280., 60.)
                );
            }
        });
        if accepted {
            ui.update(|window, cx| {
                canvas.update(cx, |canvas, cx| {
                    assert!(canvas.undo(window, cx));
                })
            });
            ui.read(|cx| {
                let store = canvas.read(cx).source().read(cx);
                assert!(store.edge(edge).is_some());
                assert_eq!(
                    store.node(inserted).unwrap().pos,
                    CanvasPoint::new(280., 60.)
                );
            });
        }
    }
}

#[test]
fn wheel_zoom_settle_unfreezes_canonical_measurement_in_core() {
    let mut graph = Graph::new();
    let node = graph.add_node(card(260., 180.).with_sizing(NodeSizing::auto()));
    let latest = Rc::new(RefCell::new(None));
    let capture = latest.clone();
    let (mut ui, canvas) = mount_custom(
        graph,
        node_renderer(move |_, context, _, _| {
            *capture.borrow_mut() = Some(context.clone());
            div()
                .w(px(120. * context.zoom))
                .h(px(if context.is_zooming() {
                    240.
                } else {
                    60. * context.zoom
                }))
        }),
        |canvas| {
            let mut profile = jellyflow::CanvasProfile::spatial_hypertext();
            profile.motion.wheel_zoom_smoothing = None;
            canvas
                .with_profile(profile)
                .with_viewport_settle_delay(Duration::from_millis(80))
        },
    );
    let initial = latest.borrow().clone().unwrap();
    assert!(!initial.is_zooming() && !initial.item.zoom_measurement_frozen);
    assert!(initial.is_measuring_canonical());
    assert!(initial.drop_intent().is_none() && initial.active_connection().is_none());
    let canonical = ui.read(|cx| canvas.read(cx).engine().view().node_size(node));

    ui.simulate_event(ScrollEvent {
        position: point(px(320.), px(210.)),
        delta: ScrollDelta::Lines(point(0., -3.)),
        modifiers: Modifiers::default(),
        touch_phase: TouchPhase::Moved,
        source: ScrollSource::default(),
    });
    ui.refresh().unwrap();
    let zooming = latest.borrow().clone().unwrap();
    assert!(zooming.is_zooming() && zooming.item.zoom_measurement_frozen);
    assert!(!zooming.is_measuring_canonical());
    assert_eq!(
        ui.read(|cx| canvas.read(cx).engine().view().node_size(node)),
        canonical
    );

    ui.executor().advance_clock(Duration::from_millis(100));
    ui.run_until_parked();
    ui.refresh().unwrap();
    let settled = latest.borrow().clone().unwrap();
    assert!(!settled.is_zooming() && !settled.item.zoom_measurement_frozen);
    assert!(settled.is_measuring_canonical());
}
