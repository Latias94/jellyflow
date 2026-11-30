use std::time::Duration;

use jellyflow::{
    CanvasPoint, CanvasRect, CanvasSize, EdgePathAnchor, EdgeRoute, GraphChange, NodeId, ViewPoint,
    ViewportTransform,
};
use jellyflow_open_gpui::{BackgroundVariant, GraphTheme};
use open_gpui::{
    Focusable, KeyDownEvent, KeyUpEvent, Keystroke, Modifiers, MouseButton, Pixels, Point,
    TestAppContext, VisualTestContext, accesskit, point, px, size,
};
use open_gpui_canvas_jellyflow::app::{DemoMode, ShowcaseApp, open_showcase_window};
use open_gpui_canvas_jellyflow::nodes::make_group_frame;
use open_gpui_ui_components::ThemeMode;
use open_gpui_ui_components::gpui_adapter::init_text_input;
use open_gpui_ui_components::theme::set_app_theme_mode;

fn settle_showcase(visual: &mut VisualTestContext) {
    visual.run_until_parked();
    // Finish the FAST transition and expire GPUI's high-rate input presentation interval.
    visual
        .background_executor
        .advance_clock(Duration::from_secs(1));
    for _ in 0..6 {
        if !visual.simulate_scheduled_frame() {
            break;
        }
    }
    assert!(!visual.frame_scheduled());
}

fn showcase_button(
    visual: &mut VisualTestContext,
    label: &str,
) -> Option<(accesskit::NodeId, accesskit::Node)> {
    assert!(visual.activate_accessibility());
    visual
        .latest_accessibility_tree_update()
        .unwrap()
        .nodes
        .into_iter()
        .find(|(_, node)| node.role() == accesskit::Role::Button && node.label() == Some(label))
}

fn button_center(visual: &mut VisualTestContext, label: &str) -> Point<Pixels> {
    let (_, node) =
        showcase_button(visual, label).unwrap_or_else(|| panic!("missing {label} button"));
    let bounds = node.bounds().unwrap();
    let scale = visual.update(|window, _| f64::from(window.scale_factor()));
    point(
        px(((bounds.x0 + bounds.x1) * 0.5 / scale) as f32),
        px(((bounds.y0 + bounds.y1) * 0.5 / scale) as f32),
    )
}

#[open_gpui::test]
fn shader_and_workflow_demos_mount_measure_and_toggle_theme(cx: &mut TestAppContext) {
    cx.update(|cx| {
        cx.init_colors();
        init_text_input(cx);
        set_app_theme_mode(cx, ThemeMode::Dark).unwrap();
    });

    for mode in [DemoMode::Shader, DemoMode::Workflow] {
        let win = cx.open_window(size(px(1180.0), px(720.0)), move |_window, cx| {
            ShowcaseApp::new(mode, cx)
        });
        let mut visual = open_gpui::VisualTestContext::from_window(win.into(), cx);
        visual.run_until_parked();
        let app_entity = win.entity(&visual).unwrap();

        let (total, mounted, measured, dark_bg) = visual.update(|_, cx| {
            let app = app_entity.read(cx);
            let total = app.store().read(cx).graph().nodes.len();
            let canvas = app.canvas().read(cx);
            (
                total,
                canvas.mounted_node_count(),
                canvas.measured_node_sizes().len(),
                canvas.theme().background,
            )
        });
        assert!(total >= 3);
        assert_eq!(mounted, total);
        assert_eq!(measured, total);
        assert_eq!(dark_bg, GraphTheme::dark().background);

        // Toggle Dark -> Light and verify GraphCanvas tracks ThemeResolver automatically
        visual.update(|_, cx| {
            app_entity.update(cx, |app, cx| app.toggle_theme(cx));
        });
        visual.run_until_parked();
        let light_bg =
            visual.update(|_, cx| app_entity.read(cx).canvas().read(cx).theme().background);
        assert_eq!(light_bg, GraphTheme::light().background);

        // Reset back to Dark for next iteration
        visual.update(|_, cx| {
            let _ = set_app_theme_mode(cx, ThemeMode::Dark);
        });
    }
}

#[open_gpui::test]
fn auto_layout_rewraps_nested_frames_and_resets_edge_bends_in_one_undo(cx: &mut TestAppContext) {
    cx.update(|cx| {
        cx.init_colors();
        init_text_input(cx);
        set_app_theme_mode(cx, ThemeMode::Dark).unwrap();
    });

    let win = cx.open_window(size(px(1180.0), px(720.0)), |_window, cx| {
        ShowcaseApp::new(DemoMode::Shader, cx)
    });
    let mut visual = VisualTestContext::from_window(win.into(), cx);
    visual.run_until_parked();
    let app_entity = win.entity(&visual).unwrap();

    let bent_route = EdgeRoute::SmoothStep {
        offset: 38.0,
        step_position: 0.3,
        border_radius: 9.0,
        center: Some(CanvasPoint::new(280.0, 192.0)),
    };
    let (outer_id, inner_id, edge_id) = visual.update(|_, cx| {
        let store = app_entity.read(cx).store().clone();
        let graph = store.read(cx).graph();
        let outer_id = graph.nodes.values().find(|node| node.group).unwrap().id;
        let float = graph
            .nodes
            .values()
            .find(|node| node.kind == "shader.const")
            .unwrap()
            .id;
        let from = graph.find_port(float, "value").unwrap().id;
        let edge_id = graph
            .edges
            .values()
            .find(|edge| edge.from == from)
            .unwrap()
            .id;
        let inner = make_group_frame(
            CanvasRect::new(CanvasPoint::new(24.0, 84.0), CanvasSize::new(252.0, 176.0)),
            "Inner",
            0.54,
        );
        let inner_id = store.update(cx, |store, cx| {
            let inner_id = store.add_node_with_ports(inner, []).unwrap();
            store.set_edge_route(edge_id, bent_route).unwrap();
            cx.notify();
            inner_id
        });
        (outer_id, inner_id, edge_id)
    });
    visual.run_until_parked();

    let snapshot = |visual: &mut VisualTestContext| {
        visual.update(|_, cx| {
            let graph = app_entity.read(cx).store().read(cx).graph();
            let geometry: Vec<_> = graph
                .nodes
                .values()
                .map(|n| (n.id, n.pos, n.size))
                .collect();
            (geometry, graph.edges[&edge_id].route)
        })
    };
    let members = |visual: &mut VisualTestContext| {
        visual.update(|_, cx| {
            let app = app_entity.read(cx);
            let store = app.store().read(cx);
            let canvas = app.canvas().read(cx);
            canvas.with_view(|view| {
                (
                    view.nodes_contained_in(store, outer_id),
                    view.nodes_contained_in(store, inner_id),
                )
            })
        })
    };
    let before = snapshot(&mut visual);
    let before_members = members(&mut visual);
    assert!(!before_members.1.is_empty());

    visual.update(|_, cx| app_entity.update(cx, |app, cx| app.run_auto_layout(cx)));
    visual.run_until_parked();

    let after = snapshot(&mut visual);
    assert_ne!(after.0, before.0);
    assert_eq!(after.1, bent_route.with_center(None));
    assert_eq!(members(&mut visual), before_members);
    visual.update(|_, cx| {
        let app = app_entity.read(cx);
        let store = app.store().read(cx);
        let canvas = app.canvas().read(cx);
        canvas.with_view(|view| {
            let outer = view.node_rect(store, outer_id).unwrap();
            let inner = view.node_rect(store, inner_id).unwrap();
            let inner_max = inner.checked_max().unwrap();
            let outer_max = outer.checked_max().unwrap();
            // Same-z frames must still nest with padding on every side.
            assert!(outer.origin.x < inner.origin.x && outer.origin.y < inner.origin.y);
            assert!(outer_max.x > inner_max.x && outer_max.y > inner_max.y);
        });
    });

    visual.update(|_, cx| {
        let canvas = app_entity.read(cx).canvas().clone();
        canvas.update(cx, |c, cx| assert!(c.undo(cx)));
    });
    visual.run_until_parked();
    assert_eq!(snapshot(&mut visual), before);

    visual.update(|_, cx| app_entity.update(cx, |app, cx| app.run_auto_layout(cx)));
    visual.run_until_parked();
    let untouched_edge = visual.update(|_, cx| {
        let app = app_entity.read(cx);
        let store = app.store().read(cx);
        let graph = store.graph();
        let moved_node = graph.ports[&graph.edges[&edge_id].from].node;
        let other_edge = *graph.edges.keys().find(|&&id| id != edge_id).unwrap();
        let canvas = app.canvas().clone();
        let off_position = graph.nodes[&moved_node]
            .pos
            .offset(CanvasPoint::new(12.0, 12.0));
        canvas.update(cx, |canvas, cx| {
            canvas.apply_changes(
                &[
                    GraphChange::MoveNodes(vec![(moved_node, off_position)]),
                    GraphChange::SetEdgeRoute {
                        edge: edge_id,
                        route: bent_route,
                    },
                    GraphChange::SetEdgeRoute {
                        edge: other_edge,
                        route: bent_route,
                    },
                ],
                cx,
            );
        });
        other_edge
    });
    visual.update(|_, cx| app_entity.update(cx, |app, cx| app.run_auto_layout(cx)));
    assert_eq!(snapshot(&mut visual).1, bent_route.with_center(None));
    assert_eq!(
        visual.update(
            |_, cx| app_entity.read(cx).store().read(cx).graph().edges[&untouched_edge].route
        ),
        bent_route
    );
}

#[open_gpui::test]
fn search_shortcut_works_at_launch_and_enter_activates_the_focused_result(cx: &mut TestAppContext) {
    let win = cx.update(|cx| {
        cx.init_colors();
        init_text_input(cx);
        open_showcase_window(cx, DemoMode::Shader, (1180.0, 720.0)).unwrap()
    });
    let mut visual = VisualTestContext::from_window(win.into(), cx);
    settle_showcase(&mut visual);
    let app_entity = win.entity(&visual).unwrap();

    let (first_id, second_id, initial_zoom) = visual.update(|window, cx| {
        let app = app_entity.read(cx);
        let canvas = app.canvas().read(cx);
        assert!(canvas.focus_handle(cx).is_focused(window));
        let store = app.store().read(cx);
        let first = store
            .graph()
            .nodes
            .values()
            .find(|node| node.kind == "shader.const")
            .unwrap();
        let second = store
            .graph()
            .nodes
            .values()
            .find(|node| node.group)
            .unwrap();
        (first.id, second.id, canvas.viewport().zoom)
    });
    let assert_selected = |visual: &mut VisualTestContext, id| {
        visual.update(|window, cx| {
            let app = app_entity.read(cx);
            let canvas = app.canvas().read(cx);
            assert!(!app.is_palette_open());
            assert_eq!(
                canvas.selection().nodes.into_iter().collect::<Vec<_>>(),
                vec![id]
            );
            assert!(canvas.focus_handle(cx).is_focused(window));
        });
    };
    let assert_centered = |visual: &mut VisualTestContext, id| {
        settle_showcase(visual);
        visual.update(|_, cx| {
            let app = app_entity.read(cx);
            let canvas = app.canvas().read(cx);
            let center = canvas.with_view(|view| {
                view.node_rect(app.store().read(cx), id)
                    .unwrap()
                    .center()
                    .unwrap()
            });
            let point = canvas.viewport().screen_point_for_canvas(center).unwrap();
            let size = canvas.viewport_size();
            assert!(point.distance_to(ViewPoint::new(size.width * 0.5, size.height * 0.5)) < 0.5);
            if id == first_id {
                assert_eq!(canvas.viewport().zoom, initial_zoom.max(0.85));
            }
        });
    };

    visual.simulate_keystrokes("secondary-k");
    assert!(visual.update(|_, cx| app_entity.read(cx).is_palette_open()));
    visual.simulate_keystrokes("enter");
    assert_selected(&mut visual, first_id);
    assert_centered(&mut visual, first_id);

    visual.simulate_keystrokes("secondary-k tab tab");
    assert!(visual.update(|_, cx| app_entity.read(cx).is_palette_open()));
    // Button activation requires a platform key-down/key-up pair.
    let enter = Keystroke::parse("enter").unwrap();
    visual.simulate_event(KeyDownEvent {
        keystroke: enter.clone(),
        is_held: false,
        prefer_character_input: false,
    });
    assert!(visual.update(|_, cx| app_entity.read(cx).is_palette_open()));
    visual.simulate_event(KeyUpEvent { keystroke: enter });
    assert_selected(&mut visual, second_id);
    assert_centered(&mut visual, second_id);

    visual.simulate_keystrokes("secondary-k");
    assert!(visual.update(|_, cx| app_entity.read(cx).is_palette_open()));
    let input = visual.update(|window, cx| window.focused(cx).unwrap());
    visual.simulate_keystrokes("shift-tab");
    assert_ne!(
        visual.update(|window, cx| window.focused(cx).unwrap()),
        input
    );
    visual.simulate_keystrokes("tab");
    assert_eq!(
        visual.update(|window, cx| window.focused(cx).unwrap()),
        input
    );
    visual.simulate_keystrokes("escape");
    assert_selected(&mut visual, second_id);

    // Extra modifiers and key-repeat events must not spuriously toggle Quick Search,
    // and modified Escape chords must not dismiss it.
    visual.simulate_keystrokes("secondary-shift-k");
    visual.simulate_keystrokes("secondary-alt-k");
    assert!(!visual.update(|_, cx| app_entity.read(cx).is_palette_open()));

    let secondary_k = Keystroke::parse(if cfg!(target_os = "macos") {
        "cmd-k"
    } else {
        "ctrl-k"
    })
    .unwrap();
    visual.simulate_event(KeyDownEvent {
        keystroke: secondary_k.clone(),
        is_held: true,
        prefer_character_input: false,
    });
    assert!(!visual.update(|_, cx| app_entity.read(cx).is_palette_open()));

    visual.simulate_keystrokes("secondary-k");
    assert!(visual.update(|_, cx| app_entity.read(cx).is_palette_open()));
    visual.simulate_event(KeyDownEvent {
        keystroke: secondary_k,
        is_held: true,
        prefer_character_input: false,
    });
    visual.simulate_keystrokes("shift-escape");
    assert!(visual.update(|_, cx| app_entity.read(cx).is_palette_open()));

    visual.simulate_keystrokes("escape");
    assert_selected(&mut visual, second_id);
}

#[open_gpui::test]
fn blueprint_context_menu_wraps_only_groupable_nodes(cx: &mut TestAppContext) {
    let win = cx.update(|cx| {
        cx.init_colors();
        init_text_input(cx);
        open_showcase_window(cx, DemoMode::Shader, (1180.0, 720.0)).unwrap()
    });
    let mut visual = VisualTestContext::from_window(win.into(), cx);
    visual.run_until_parked();
    let app_entity = win.entity(&visual).unwrap();

    // Place two frames and two content nodes at known, non-overlapping hit targets.
    let (frame, other_frame, first, second) = visual.update(|_, cx| {
        let app = app_entity.read(cx);
        let store = app.store().clone();
        let canvas = app.canvas().clone();
        let graph = store.read(cx).graph();
        let frame = graph.nodes.values().find(|n| n.group).unwrap().id;
        let content = |kind| graph.nodes.values().find(|n| n.kind == kind).unwrap().id;
        let first = content("shader.const");
        let second = content("shader.multiply");
        let output = content("shader.output");
        let other = make_group_frame(
            CanvasRect::new(
                CanvasPoint::new(740.0, 300.0),
                CanvasSize::new(240.0, 140.0),
            ),
            "Other",
            0.54,
        );
        let other_frame = store.update(cx, |store, cx| {
            let id = store.add_node_with_ports(other, []).unwrap();
            cx.notify();
            id
        });
        canvas.update(cx, |canvas, cx| {
            canvas.apply_changes(
                &[
                    GraphChange::MoveNodes(vec![
                        (frame, CanvasPoint::new(400.0, 300.0)),
                        (first, CanvasPoint::new(60.0, 100.0)),
                        (second, CanvasPoint::new(400.0, 100.0)),
                        (output, CanvasPoint::new(740.0, 100.0)),
                    ]),
                    GraphChange::ResizeNode {
                        node: frame,
                        size: Some(CanvasSize::new(240.0, 140.0)),
                    },
                ],
                cx,
            );
        });
        (frame, other_frame, first, second)
    });
    visual.run_until_parked();

    let open_menu = |visual: &mut VisualTestContext, selection: &[NodeId], target: NodeId| {
        let cursor = visual.update(|window, cx| {
            let app = app_entity.read(cx);
            let store = app.store().clone();
            let canvas = app.canvas().clone();
            canvas.update(cx, |c, cx| {
                c.focus_nodes(selection, true, cx);
                c.set_viewport(ViewportTransform::default(), cx);
            });
            let canvas = canvas.read(cx);
            let rect = canvas.with_view(|view| view.node_rect(store.read(cx), target).unwrap());
            let press = rect.origin.offset(CanvasPoint::new(64.0, 12.0));
            let canvas_top = window.viewport_size().height - px(canvas.viewport_size().height);
            point(px(press.x), canvas_top + px(press.y))
        });
        visual.run_until_parked();
        visual.simulate_mouse_down(cursor, MouseButton::Right, Modifiers::none());
        visual.simulate_mouse_up(cursor, MouseButton::Right, Modifiers::none());
        assert!(visual.update(|_, cx| app_entity.read(cx).has_context_menu()));
        assert!(visual.activate_accessibility());
        visual.latest_accessibility_tree_update().unwrap()
    };
    let item = |menu: &accesskit::TreeUpdate, label: &str| {
        menu.nodes
            .iter()
            .find_map(|(id, node)| (node.label() == Some(label)).then_some(*id))
    };

    for (selection, delete_label) in [
        ([first, second], "Delete Group"),
        ([frame, other_frame], "Delete Selected"),
    ] {
        let menu = open_menu(&mut visual, &selection, frame);
        assert!(item(&menu, delete_label).is_some());
        assert!(item(&menu, "Wrap in Group").is_none());
        assert!(item(&menu, "Group Selected").is_none());
        visual.simulate_keystrokes("escape");
        assert!(!visual.update(|_, cx| app_entity.read(cx).has_context_menu()));
    }

    let menu = open_menu(&mut visual, &[frame, first, second], frame);
    assert!(item(&menu, "Group Selected").is_some());
    visual.simulate_keystrokes("escape");

    let menu = open_menu(&mut visual, &[frame, first], frame);
    assert!(item(&menu, "Group Selected").is_none());
    assert!(
        visual.dispatch_accessibility_action(accesskit::ActionRequest {
            action: accesskit::Action::Click,
            target_tree: accesskit::TreeId::ROOT,
            target_node: item(&menu, "Wrap in Group").unwrap(),
            data: None,
        })
    );
    visual.run_until_parked();
    visual.update(|window, cx| {
        let app = app_entity.read(cx);
        assert!(
            app.canvas().read(cx).focus_handle(cx).is_focused(window),
            "context-menu activation must restore keyboard focus to the canvas"
        );
        let store = app.store().read(cx);
        let created = store
            .graph()
            .nodes
            .values()
            .find(|n| n.group && n.id != frame && n.id != other_frame)
            .expect("wrapping the selection creates a group frame");
        let members = app
            .canvas()
            .read(cx)
            .with_view(|view| view.nodes_contained_in(store, created.id));
        assert_eq!(members, vec![first]);
    });
}

#[open_gpui::test]
fn showcase_background_toolbar_and_workflow_edge_label_are_interactive(cx: &mut TestAppContext) {
    let win = cx.update(|cx| {
        cx.init_colors();
        init_text_input(cx);
        open_showcase_window(cx, DemoMode::Workflow, (1180.0, 720.0)).unwrap()
    });
    let mut visual = VisualTestContext::from_window(win.into(), cx);
    settle_showcase(&mut visual);
    let entity = win.entity(&visual).unwrap();
    let (canvas, store, node, edge) = visual.update(|_, cx| {
        let app = entity.read(cx);
        let graph = app.store().read(cx).graph();
        let node = graph
            .nodes
            .values()
            .find(|node| node.kind == "workflow.llm")
            .unwrap()
            .id;
        let edge = graph
            .edges
            .values()
            .find(|edge| edge.label.as_deref() == Some("prompt"))
            .unwrap()
            .id;
        (app.canvas().clone(), app.store().clone(), node, edge)
    });
    let press = |visual: &mut VisualTestContext, label: &str| {
        let (target_node, _) =
            showcase_button(visual, label).unwrap_or_else(|| panic!("missing {label} button"));
        assert!(
            visual.dispatch_accessibility_action(accesskit::ActionRequest {
                action: accesskit::Action::Click,
                target_tree: accesskit::TreeId::ROOT,
                target_node,
                data: None,
            })
        );
        visual.run_until_parked();
    };

    for (label, variant) in [
        ("Grid Lines", BackgroundVariant::Dots),
        ("Grid Dots", BackgroundVariant::Cross),
        ("Grid Cross", BackgroundVariant::Lines),
    ] {
        press(&mut visual, label);
        settle_showcase(&mut visual);
        assert_eq!(
            visual.update(|_, cx| canvas.read(cx).theme().background_variant),
            variant
        );
    }

    let starting = ViewportTransform::new(CanvasPoint::new(60.0, 20.0), 0.45).unwrap();
    let fitted = visual.update(|_, cx| {
        canvas.update(cx, |canvas, cx| {
            assert!(canvas.fit_view(false, cx));
            let fitted = canvas.viewport();
            canvas.set_viewport(starting, cx);
            fitted
        })
    });
    press(&mut visual, "Fit View");
    assert_eq!(visual.update(|_, cx| canvas.read(cx).viewport()), starting);
    settle_showcase(&mut visual);
    assert_eq!(visual.update(|_, cx| canvas.read(cx).viewport()), fitted);

    visual
        .update(|_, cx| canvas.update(cx, |canvas, cx| assert!(canvas.focus_node(node, true, cx))));
    settle_showcase(&mut visual);
    press(&mut visual, "Wrap in Group");
    settle_showcase(&mut visual);
    visual.update(|_, cx| {
        let store = store.read(cx);
        assert!(
            store
                .graph()
                .nodes
                .values()
                .filter(|node| node.group)
                .any(|group| {
                    canvas
                        .read(cx)
                        .with_view(|view| view.nodes_contained_in(store, group.id))
                        .contains(&node)
                })
        );
        assert!(canvas.read(cx).is_node_selected(node));
    });
    press(&mut visual, "Duplicate Node");
    let copy = visual.update(|_, cx| {
        let selection = canvas.read(cx).selection();
        let copy = *selection.nodes.first().unwrap();
        assert_ne!(copy, node);
        assert_eq!(store.read(cx).graph().nodes[&copy].kind, "workflow.llm");
        copy
    });
    settle_showcase(&mut visual);
    let delete_node = button_center(&mut visual, "Delete Node");
    visual.simulate_click(delete_node, Modifiers::none());
    visual.update(|window, cx| {
        let graph = store.read(cx).graph();
        assert!(graph.nodes.contains_key(&node) && !graph.nodes.contains_key(&copy));
        assert!(canvas.read(cx).focus_handle(cx).is_focused(window));
    });
    visual.update(|_, cx| canvas.update(cx, |canvas, cx| assert!(canvas.fit_view(false, cx))));
    settle_showcase(&mut visual);
    let route_press = visual.update(|window, cx| {
        let canvas = canvas.read(cx);
        let sampled = canvas.with_view(|view| {
            view.edge_route(edge)
                .unwrap()
                .path
                .sample(EdgePathAnchor::Progress(0.3))
                .unwrap()
                .point
        });
        let screen = canvas.viewport().screen_point_for_canvas(sampled).unwrap();
        let scene_top = window.viewport_size().height - px(canvas.viewport_size().height);
        point(px(screen.x), scene_top + px(screen.y))
    });
    visual.simulate_click(route_press, Modifiers::none());
    assert!(visual.update(|_, cx| canvas.read(cx).selection().edges.contains(&edge)));
    visual.update(|_, cx| {
        let route = store.read(cx).graph().edges[&edge].route;
        canvas.update(cx, |canvas, cx| {
            canvas.apply_changes(
                &[GraphChange::SetEdgeRoute {
                    edge,
                    route: route.with_center(Some(CanvasPoint::new(270.0, 170.0))),
                }],
                cx,
            )
        });
    });
    settle_showcase(&mut visual);
    press(&mut visual, "Reset Edge Bend");
    settle_showcase(&mut visual);
    assert!(visual.update(|_, cx| store.read(cx).graph().edges[&edge].route.center().is_none()));
    visual.update(|_, cx| canvas.update(cx, |canvas, cx| canvas.clear_selection(cx)));
    visual.run_until_parked();
    visual.simulate_mouse_move(route_press, None, Modifiers::none());
    assert!(visual.update(|_, cx| canvas.read(cx).selection().edges.is_empty()));
    let delete_edge = button_center(&mut visual, "Delete Edge");
    visual.simulate_mouse_move(delete_edge, None, Modifiers::none());
    assert!(showcase_button(&mut visual, "Delete Edge").is_some());
    visual.simulate_mouse_down(delete_edge, MouseButton::Left, Modifiers::none());
    assert!(showcase_button(&mut visual, "Delete Edge").is_some());
    visual.simulate_mouse_up(delete_edge, MouseButton::Left, Modifiers::none());
    assert!(visual.update(|_, cx| !store.read(cx).graph().edges.contains_key(&edge)));
    assert!(visual.update(|window, cx| canvas.read(cx).focus_handle(cx).is_focused(window)));
    visual.simulate_keystrokes("secondary-z");
    assert!(visual.update(|_, cx| store.read(cx).graph().edges.contains_key(&edge)));
    settle_showcase(&mut visual);
    assert!(showcase_button(&mut visual, "Delete Edge").is_none());
}

#[open_gpui::test]
fn switching_modes_returns_focus_to_the_new_canvas(cx: &mut TestAppContext) {
    let win = cx.update(|cx| {
        cx.init_colors();
        init_text_input(cx);
        open_showcase_window(cx, DemoMode::Shader, (1180.0, 720.0)).unwrap()
    });
    let mut visual = VisualTestContext::from_window(win.into(), cx);
    settle_showcase(&mut visual);
    let app = win.entity(&visual).unwrap();

    for (label, kind_prefix) in [("Workflow", "workflow."), ("Shader Graph", "shader.")] {
        let previous = visual.update(|_, cx| app.read(cx).canvas().clone());
        let button = button_center(&mut visual, label);
        visual.simulate_click(button, Modifiers::none());
        settle_showcase(&mut visual);
        let canvas = visual.update(|window, cx| {
            let app = app.read(cx);
            assert_ne!(app.canvas(), &previous);
            assert!(app.canvas().read(cx).focus_handle(cx).is_focused(window));
            assert!(
                app.store()
                    .read(cx)
                    .graph()
                    .nodes
                    .values()
                    .any(|node| node.kind.starts_with(kind_prefix))
            );
            app.canvas().clone()
        });
        visual.simulate_keystrokes("tab");
        assert_eq!(
            visual.update(|_, cx| canvas.read(cx).selection().nodes.len()),
            1
        );
        visual.simulate_keystrokes("secondary-k");
        assert!(visual.update(|_, cx| app.read(cx).is_palette_open()));
        visual.simulate_keystrokes("escape");
        settle_showcase(&mut visual);
    }
}
