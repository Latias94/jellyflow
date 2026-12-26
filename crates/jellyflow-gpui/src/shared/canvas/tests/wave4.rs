use super::*;
use crate::{CanvasAppearance, CanvasTheme, MiniMapPlacement};
use jellyflow::{OffscreenIndicatorPolicy, OffscreenIndicatorStyle};

#[test]
fn custom_indicator_uses_measured_caption_padding_and_suppresses_clipped_hits() {
    let mut graph = Graph::new();
    let far = graph.add_node(card(2400., 200.));
    let style = OffscreenIndicatorStyle {
        show_single_count: true,
        corner_radius_px: 5.,
        font_size_px: 18.,
        padding_x_px: 12.,
        padding_y_px: 8.,
        min_height_px: 48.,
    };
    let (mut ui, canvas) = wave23::mount_custom(
        graph,
        node_renderer(|_, _, _, _| div().size_full()),
        move |c| {
            c.with_spatial_preset()
                .with_minimap_placement(MiniMapPlacement::Hidden)
                .with_appearance(
                    CanvasAppearance::default()
                        .with_ui_scale(1.)
                        .with_indicator_style(style),
                )
                .with_offscreen_indicator_policy(OffscreenIndicatorPolicy::standard())
        },
    );
    let center = ui.update(|w, cx| {
        let c = canvas.read(cx);
        let scale = w.scale_factor();
        let quads = w.painted_quads();
        let pill = quads
            .iter()
            .find(|q| {
                q.bounds.size.height.as_f32() == 48. * scale
                    && q.corner_radii.top_left.as_f32() == 5. * scale
            })
            .unwrap();
        assert!(pill.bounds.size.width.as_f32() > 38. * scale);
        let center = pill.bounds.center();
        let pos = point(px(center.x.as_f32() / scale), px(center.y.as_f32() / scale));
        assert_eq!(
            c.pick_detail(pos).unwrap().part,
            jellyflow::CanvasPart::OffscreenIndicator {
                representative: far
            }
        );
        wave23::capture_clip_artifact(w, c.appearance().theme.labels.background, "custom-pill.svg");
        pos
    });
    ui.update(|_, cx| {
        canvas.update(cx, |c, cx| {
            c.update_appearance(|a| a.indicator_style.min_height_px = 1000., cx)
        })
    });
    ui.refresh().unwrap();
    ui.read(|cx| {
        assert_ne!(
            canvas.read(cx).pick_detail(center).map(|hit| hit.part),
            Some(jellyflow::CanvasPart::OffscreenIndicator {
                representative: far
            })
        )
    });
}

#[test]
fn palette_conversion_preserves_alpha_and_independent_drop_tokens() {
    use jellyflow::{CanvasPalette, Rgba8, SemanticPalette};
    assert_eq!(CanvasTheme::default(), CanvasTheme::light());
    for mut semantic in [SemanticPalette::dark(), SemanticPalette::light()] {
        semantic.merge = Rgba8::rgba(10, 20, 30, 129);
        let mut theme = CanvasTheme::from_semantic(semantic);
        let palette: &CanvasPalette<crate::backend::Hsla> = &theme;
        assert_eq!(palette.drop.merge_stroke.a, 129. / 255.);
        assert_ne!(palette.drop.merge_stroke, palette.edges.invalid);
        assert_ne!(
            palette.interaction.lasso_stroke,
            palette.interaction.marquee_stroke
        );
        let external = theme.drop.external_stroke;
        theme.drop.insert = external;
        assert_eq!(theme.drop.insert, external);
    }
}

#[test]
fn summary_shape_changes_reach_the_native_style_resolver() {
    use jellyflow::{BranchSummary, SummaryBracketShape::*};
    let mut graph = Graph::new();
    let root = graph.add_node(card(20., 120.));
    let a = graph.add_node(card(200., 20.).with_branch_parent(root, 0));
    let b = graph.add_node(card(200., 220.).with_branch_parent(root, 1));
    graph.add_node(card(410., 120.).with_branch_summary(BranchSummary::new(root, [a, b])));
    let seen = Rc::new(std::cell::Cell::new(None));
    let observed = seen.clone();
    let (mut ui, canvas) = wave23::mount_custom(
        graph,
        node_renderer(|_, _, _, _| div().size_full()),
        move |c| {
            c.with_mindmap_preset()
                .with_edge_style_resolver(crate::edge_style_resolver(move |_, target, _| {
                    if let crate::EdgeStyleTarget::SummaryBracket { item } = target {
                        observed.set(Some(item.shape));
                        return crate::EdgeStyle::default().with_width(3.);
                    }
                    crate::EdgeStyle::default()
                }))
        },
    );
    for shape in [SquareBracket, StraightBar, CurlyBrace] {
        seen.set(None);
        ui.update(|_, cx| {
            canvas.update(cx, |c, cx| {
                let mut scene = c.profile().scene;
                scene.summary_bracket_shape = shape;
                c.set_scene_settings(scene, cx);
            })
        });
        ui.refresh().unwrap();
        assert_eq!(seen.get(), Some(shape));
    }
}

#[test]
fn hull_callback_only_receives_containers_with_live_geometry() {
    let mut graph = Graph::new();
    let group = graph.add_node(
        Node::new("group", CanvasPoint::new(40., 40.), ())
            .with_sizing(NodeSizing::fixed(360., 200.))
            .with_is_container(true),
    );
    graph.add_node(card(80., 80.).with_container(group));
    graph.add_node(card(220., 140.).with_container(group));
    let calls = Rc::new(std::cell::Cell::new(0));
    let observed = calls.clone();
    let layer = Rc::new(std::cell::Cell::new(None));
    let current = layer.clone();
    let style = jellyflow::ContainerHullStyle {
        fill: Some(CanvasTheme::default().drop.container_fill),
        stroke: Some(CanvasTheme::default().drop.container_stroke),
        stroke_width: 1.5,
        dash: None,
    };
    let (mut ui, canvas) = wave23::mount_custom(
        graph,
        node_renderer(|_, _, _, _| div().size_full()),
        move |c| {
            c.with_appearance(CanvasAppearance::default().with_hull_style(style))
                .with_layer_painter(crate::canvas_layer_painter(move |_, ctx, _, _| {
                    current.set(Some(ctx.layer))
                }))
                .with_hull_style_resolver(move |_, id, _| {
                    assert_eq!(layer.get(), Some(crate::CanvasPaintLayer::BehindBackdrop));
                    assert_eq!(id, group);
                    observed.set(observed.get() + 1);
                    let mut override_style = style;
                    override_style.dash = Some([5., 3.]);
                    crate::ContainerHullOverride::Style(override_style)
                })
        },
    );
    assert_eq!(calls.get(), 0);
    ui.update(|_, cx| {
        canvas.update(cx, |c, cx| {
            c.set_container_hull(group, Some(jellyflow::HullOptions::new(14., 12.)), cx)
        })
    });
    ui.refresh().unwrap();
    assert!(calls.get() > 0);
    use crate::ContainerHullOverride::{Hide, Inherit, Style};
    let replacement = jellyflow::ContainerHullStyle {
        stroke_width: 3.,
        ..style
    };
    for (local, expected) in [
        (Inherit, Some(style)),
        (Style(replacement), Some(replacement)),
        (Hide, None),
    ] {
        ui.update(|_, cx| {
            canvas.update(cx, |c, cx| {
                c.set_hull_style_resolver(Some(Rc::new(move |_, _, _| local)), cx);
                let resolver = c.hull_style_resolver.as_ref().unwrap();
                assert_eq!(
                    jellyflow::resolve_container_hull(
                        c.appearance().hull_style.as_ref(),
                        resolver(&c.source, group, cx)
                    ),
                    expected
                );
            })
        });
        ui.refresh().unwrap();
    }
    ui.update(|_, cx| canvas.update(cx, |c, cx| c.set_hull_style_resolver(None, cx)));
    ui.refresh().unwrap();
}

#[test]
fn preview_resolver_waits_for_drag_and_stops_on_cancel() {
    use jellyflow::ViewPoint;
    let mut graph = Graph::new();
    graph.add_node(card(100., 90.));
    let (_, mut ui, canvas) = mount(graph);
    let calls = Rc::new(std::cell::Cell::new(0));
    let seen = calls.clone();
    ui.update(|_, cx| {
        canvas.update(cx, |c, cx| {
            c.set_connect_trigger_mode(crate::ConnectTriggerMode::ClickEmitOrDrag, cx);
            c.set_edge_style_resolver(
                Some(crate::edge_style_resolver(move |_, target, _| {
                    assert!(matches!(
                        target,
                        crate::EdgeStyleTarget::ConnectionPreview { .. }
                    ));
                    seen.set(seen.get() + 1);
                    crate::EdgeStyle::default()
                })),
                cx,
            );
        })
    });
    let mods = Modifiers::default();
    ui.simulate_mouse_move(point(px(180.), px(122.)), None, mods);
    ui.refresh().unwrap();
    let handle = ui.read(|cx| {
        let c = canvas.read(cx);
        c.view_to_window(ViewPoint::new(
            196. + c.profile().connection.node_connect_handle_offset_px,
            122.,
        ))
    });
    ui.simulate_mouse_down(handle, MouseButton::Left, mods);
    ui.refresh().unwrap();
    assert!(ui.read(|cx| {
        canvas
            .read(cx)
            .current_presentation(cx)
            .connection_preview
            .unwrap()
            .path
            .is_none()
    }));
    assert_eq!(calls.get(), 0);
    ui.simulate_mouse_move(point(px(420.), px(220.)), Some(MouseButton::Left), mods);
    ui.refresh().unwrap();
    let dragging = calls.get();
    assert!(dragging > 0);
    ui.update(|w, cx| canvas.update(cx, |c, cx| c.cancel_active_gesture(w, cx)));
    ui.refresh().unwrap();
    assert!(ui.read(|cx| {
        canvas
            .read(cx)
            .current_presentation(cx)
            .connection_preview
            .is_none()
    }));
    assert_eq!(calls.get(), dragging);
}

#[test]
fn default_labels_remeasure_padding_and_clear_hits_when_disabled() {
    let mut graph = Graph::new();
    let a = graph.add_node(card(80., 100.));
    let b = graph.add_node(card(580., 100.));
    let edge = graph.add_edge(jellyflow::Edge::between_nodes(a, b).with_label("link"));
    let (_, mut ui, canvas) = mount(graph);
    let bounds = |ui: &VisualTestContext| {
        ui.read(|cx| {
            canvas
                .read(cx)
                .engine()
                .hit_plan()
                .unwrap()
                .edge_label_bounds(edge)
        })
    };
    let before = bounds(&ui).unwrap().size;
    ui.update(|_, cx| {
        canvas.update(cx, |c, cx| {
            c.update_appearance(
                |a| {
                    a.chrome.edge_label_padding_x += 6.;
                    a.chrome.edge_label_padding_y += 4.;
                },
                cx,
            )
        })
    });
    ui.refresh().unwrap();
    let after = bounds(&ui).unwrap().size;
    assert_eq!(
        (after.width - before.width, after.height - before.height),
        (12., 8.)
    );
    ui.update(|_, cx| {
        canvas.update(cx, |c, cx| {
            c.update_appearance(|a| a.default_edge_labels = false, cx)
        })
    });
    ui.refresh().unwrap();
    assert_eq!(bounds(&ui), None);
}

#[test]
fn live_drop_badge_visibility_updates_picking_before_and_after_repaint() {
    let mut graph = Graph::new();
    let parent = graph.add_node(card(180., 150.));
    let mut profile = jellyflow::CanvasProfile::default();
    profile.drop.orientation = jellyflow::BranchLayoutMode::Right;
    profile.drop.external_child_zone = Some(jellyflow::ChildDropZoneMode::ExternalSideBadge {
        width_px: 80.,
        height_px: 26.,
        gap_px: 10.,
    });
    profile.drop.enable_sibling_reorder = false;
    profile.drop.merge_mode = jellyflow::DropMergeMode::AltOnly;
    let (mut ui, canvas) = wave23::mount_custom(
        graph,
        node_renderer(|_, _, _, _| div().size_full()),
        move |c| c.with_profile(profile),
    );
    let pos = point(px(320.), px(182.));
    for at in [point(px(195.), px(182.)), pos] {
        ui.update(|window, cx| {
            canvas.update(cx, |c, cx| {
                c.update_external_drag("chapter", at, Modifiers::default(), window, cx);
            })
        });
    }
    ui.refresh().unwrap();
    let hit = |c: &Canvas| matches!(c.pick_detail(pos).map(|h| h.part), Some(jellyflow::CanvasPart::DropBadge { node, .. }) if node == parent);
    for show in [true, false, true] {
        ui.update(|_, cx| {
            canvas.update(cx, |c, cx| {
                c.update_appearance(|a| a.drop_preview.show_badges = show, cx);
                assert_eq!(hit(c), show);
            })
        });
        ui.refresh().unwrap();
        assert_eq!(ui.read(|cx| hit(canvas.read(cx))), show);
    }
}
