use super::*;

#[test]
fn measured_labels_native_suppression_and_stroke_mesh() {
    let mut g: Graph = Graph::new();
    let a = g.add_node(node_at(20., 40.));
    let b = g.add_node(node_at(500., 260.));
    let edge = g.add_edge(
        Edge::between_nodes(a, b)
            .with_route(EdgeRoute::bezier())
            .with_label("primary")
            .with_extra_label(
                EdgeLabel::new("pin").with_placement(EdgeLabelPlacement::along_path(0.7)),
            ),
    );
    let store = GraphStore::new(g);
    let mut e = CanvasEngine::default();
    let mut frame = FramePlan::default();
    let mut m = MountPlan::default();
    let mut fx = CanvasEffects::default();
    let mut hits = e.take_frame_hits_scratch();
    let mut pass = EdgeLabelPass::default();
    let mut labels = EdgeLabelPassScratch::default();
    let mut stroke = StrokeWalkScratch::default();
    let mut ribbon = RibbonScratch::default();
    let mut mesh = RibbonMeshBuilder::default();
    let mut bands = GradientBandBuilder::default();
    let mut vertices = Vec::new();
    let mut indices = Vec::new();
    let mut drop_scene = DropPreviewScene::default();
    let mut overlay = InteractionOverlayScene::default();
    let chrome = CanvasChromeStyle::egui_defaults();
    let size = ViewSize::new(6000., 600.);
    let clip = ViewRect::new(ViewPoint::default(), size);
    let mut sel = Selection::default();
    sel.edges.insert(edge);
    e.set_selection(&store, sel);
    for i in 0..40 {
        let empty = i % 2 == 0;
        let n = allocations(|| {
            e.set_viewport_into(
                ViewportTransform::new(CanvasPoint::new((i % 10) as f32 * 512., 0.), 1.).unwrap(),
                &mut fx,
            );
            e.begin_frame_into(&store, size, &mut m);
            assert_eq!(
                e.finish_frame_into(&store, &mut m, &[], &mut frame),
                FinishFrameStatus::Accepted
            );
            frame.presentation.drop_preview = Some(DropPreview::for_edge(
                DropIntent::AttachToEdge {
                    edge,
                    label_slot: Some(0),
                    position: CanvasPoint::new(240., 120.),
                    progress: 0.5,
                },
                edge,
            ));
            let candidates = pass.prepare_candidates(&frame, &store, &chrome, &mut labels);
            assert_eq!(candidates.len(), 2);
            assert!(candidates[1].pinned);
            assert!(!candidates[0].pinned);
            for c in candidates {
                c.size = ViewSize::new(72., 24.);
            }
            pass.resolve_layout(&frame, &mut labels);
            let r = pass.rect(0).unwrap();
            let pin = pass.rect(1).unwrap();
            if !empty {
                pass.report_feedback(
                    0,
                    EdgeLabelFeedback::Visible {
                        visual: r,
                        hit: r.expand_to_min_size(ViewSize::new(90., 32.)),
                    },
                );
            }
            pass.report_feedback(
                1,
                EdgeLabelFeedback::Visible {
                    visual: pin,
                    hit: pin,
                },
            );
            hits.clear();
            pass.finalize(&mut labels, &mut hits);
            assert_eq!(pass.attach_label_rect, (!empty).then_some(r));
            let holes = labels.knockouts_for_edge(edge);
            assert_eq!(holes, &[r, pin][usize::from(empty)..]);
            assert_eq!(
                e.publish_frame_hits_reusing(&mut frame, &mut hits),
                PublishHitsOutcome::Published
            );
            assert_eq!(
                e.edge_label_bounds(edge),
                (!empty).then_some(r.expand_to_min_size(ViewSize::new(90., 32.)))
            );
            build_drop_preview_primitives(
                &frame,
                &DropPreviewStyle::egui_defaults(),
                &DropPreviewFrameInputs {
                    attach_label_rect: pass.attach_label_rect,
                    ..DropPreviewFrameInputs::egui_defaults()
                },
                &mut drop_scene,
            );
            assert_eq!(drop_scene.primitives.len(), if empty { 3 } else { 4 });
            build_interaction_overlay_primitives(&frame, &chrome, &mut overlay);
            assert!(
                overlay
                    .layer(OverlayLayer::Handles)
                    .any(|p| matches!(p, OverlayPrimitive::Halo { .. }))
            );
            let plan = &frame.edge_plan;
            let item = &plan.elevated_edges[0];
            let commands = plan.paint_commands(item, e.view()).unwrap();
            let len = flatten_edge_path_to_screen_into(commands, frame.viewport, 0.1, &mut stroke)
                .unwrap();
            assert_eq!(
                stroke.flatten_segments,
                plan.paint_segments(item, e.view()).unwrap()
            );
            let cubic = ScreenCubic::project(frame.viewport, commands)
                .unwrap()
                .measure()
                .unwrap();
            let interval = resolve_edge_stroke_interval_with_cap(
                cubic.length(),
                0.,
                0.,
                1.,
                1.,
                EdgeMarkerKind::None,
                EdgeMarkerKind::ArrowClosed,
                2.,
                2.,
                StrokeCap::Round,
                0.,
            )
            .unwrap();
            let marker = resolve_marker_shape(
                EdgeMarkerKind::ArrowClosed,
                cubic.marker_pose(&interval, false).unwrap(),
                2.,
                Default::default(),
            )
            .unwrap();
            assert!(marker.cull_bounds.is_positive_finite());
            let gap = EdgeCrossingGap::new(CanvasPoint::default(), 0.25, 10.);
            resolve_crossing_arc_gaps_into(len, &[gap], &mut stroke.gaps);
            let mut pieces = 0;
            for_each_shaft_segment(interval.shaft.clone(), &stroke.gaps, |s| {
                assert!(cubic.trim(s).is_some());
                pieces += 1;
            });
            assert_eq!(pieces, 2);
            expand_knockout_rects_into(holes, 1., &mut stroke.knockouts);
            vertices.clear();
            indices.clear();
            let mut count = 0;
            assert!(walk_visible_stroke_runs_with_scratch(
                &stroke.screen_segments,
                0.0..len,
                clip,
                &stroke.knockouts,
                &stroke.gaps,
                None,
                0.,
                0,
                &mut stroke.intervals,
                &mut stroke.run,
                |run| {
                    assert!(mesh.append(
                        run,
                        0.0..len,
                        Default::default(),
                        &mut vertices,
                        &mut indices
                    ));
                    solve_ribbon_sections_with_scratch(
                        run,
                        StrokeCap::Round,
                        |_| 1.,
                        |sections| {
                            bands.walk(
                                sections,
                                1.,
                                |_, _| false,
                                |band| {
                                    assert!(!band.outline.is_empty());
                                    count += 1;
                                },
                            )
                        },
                        &mut ribbon,
                    );
                }
            ));
            assert!(!indices.is_empty() && !vertices.is_empty() && count > 0);
        });
        if i >= 12 {
            assert_eq!(n, 0, "label + paint pass {i}");
        }
    }
}

#[test]
fn drop_presets_and_overlay_layers_keep_pane_local_geometry() {
    use DropPreviewPrimitive as D;
    use OverlayPrimitive as O;
    let mut graph: Graph = Graph::new();
    let rect = CanvasRect::new(CanvasPoint::new(80., 60.), CanvasSize::new(100., 60.));
    graph.add_node(Node::container_frame(
        "back",
        CanvasRect::new(CanvasPoint::default(), CanvasSize::new(320., 180.)),
        (),
    ));
    let node = graph.add_node(node_at(80., 60.).with_fixed_size(rect.size));
    let store = GraphStore::new(graph);
    let mut profile = CanvasProfile::default();
    profile.connection.node_connect_handle_visibility =
        jellyflow::NodeConnectHandleVisibility::HoveredOrSelected;
    let mut engine = CanvasEngine::new(profile);
    let mut selection = Selection::default();
    selection.nodes.insert(node);
    engine.set_selection(&store, selection);
    engine.set_viewport(ViewportTransform::new(CanvasPoint::new(5., 10.), 2.).unwrap());
    let m = engine.begin_frame(&store, ViewSize::new(800., 500.));
    let mut f = engine.finish_frame(&store, m, []);
    let pos = rect.center().unwrap();
    let edge = EdgeId::from_u64(1);
    let target = rect.to_view_rect(f.viewport).unwrap();
    f.presentation.drag_roots.insert(node);
    let mut out = DropPreviewScene::default();
    for _ in 0..3 {
        for (egui, options) in [
            (false, DropPreviewStyle::gpui_defaults()),
            (true, DropPreviewStyle::egui_defaults()),
        ] {
            let inputs = if egui {
                DropPreviewFrameInputs::egui_defaults()
            } else {
                DropPreviewFrameInputs::gpui_defaults()
            };
            for intent in [
                DropIntent::Canvas { pos },
                DropIntent::DetachBranch { pos },
                DropIntent::InsideContainer { container: node },
                DropIntent::AsChild {
                    parent: node,
                    side: BranchSide::Left,
                },
                DropIntent::InsertSibling {
                    side: None,
                    parent: None,
                    before_node: None,
                    after_node: None,
                    sibling_order: 0,
                    indicator_start: pos,
                    indicator_end: rect.origin,
                },
                DropIntent::MergeInto { target: node },
                DropIntent::SpliceEdge {
                    edge,
                    canvas_pos: pos,
                },
                DropIntent::AttachToEdge {
                    edge,
                    label_slot: None,
                    position: pos,
                    progress: 0.5,
                },
            ] {
                f.presentation.drop_preview =
                    Some(DropPreview::new(intent, Some(node), Some(rect)));
                build_drop_preview_primitives(&f, &options, &inputs, &mut out);
                assert_eq!(out.intent, Some(intent));
                match intent {
                    DropIntent::Canvas { .. } => assert!(
                        matches!(out.primitives[..],[D::Circle{center,..}] if center==target.center().unwrap())
                    ),
                    DropIntent::DetachBranch { .. } if egui => assert!(
                        matches!(out.primitives[..],[D::Circle{..},D::PillAnchor{rect,..}] if rect.intersect(target).is_none())
                    ),
                    DropIntent::DetachBranch { .. } => assert!(matches!(
                        out.primitives[..],
                        [D::DashedRect { radius: 14., .. }, D::SolidRect { .. }]
                    )),
                    DropIntent::InsideContainer { .. } => {
                        assert_eq!(matches!(out.primitives[..], [D::DashedRect { .. }]), !egui)
                    }
                    DropIntent::AsChild { .. } => assert!(
                        matches!(out.primitives[..],[D::RingRect{..},D::LineWithCaps{start,end,..}] if start.x-end.x==DEFAULT_AS_CHILD_STUB_PX)
                    ),
                    DropIntent::InsertSibling { .. } => assert!(
                        matches!(out.primitives[..],[D::LineWithCaps{start,end,..}] if start==target.center().unwrap() && end==target.origin)
                    ),
                    DropIntent::MergeInto { .. } => {
                        assert_eq!(out.primitives.len(), 1 + usize::from(egui))
                    }
                    DropIntent::SpliceEdge { .. } => assert!(matches!(
                        out.primitives[..],
                        [D::Circle { .. }, D::Crosshair { .. }]
                    )),
                    DropIntent::AttachToEdge { .. } => {
                        assert_eq!(out.primitives.len(), 2 + usize::from(egui))
                    }
                    _ => unreachable!(),
                }
                assert_eq!(
                    allocations(|| build_drop_preview_primitives(&f, &options, &inputs, &mut out)),
                    0
                );
            }
        }
    }
    f.presentation.drop_preview = None;
    build_drop_preview_primitives(&f, &Default::default(), &Default::default(), &mut out);
    assert!(out.primitives.is_empty());
    f.backdrop_nodes[0].emphasis_dim = 0.5;
    f.foreground_nodes[0].emphasis_dim = 0.4;
    f.foreground_nodes[0].drag_elevation = 0.8;
    f.keyboard_focus_visible = true;
    f.presentation.marquee_rect = Some(rect);
    f.group_resize_bounds = Some(target);
    let span = (rect.origin, pos);
    f.presentation
        .spacing_guides
        .push(SpacingGuide::new(AlignmentAxis::Vertical, span, span, 50.));
    f.presentation.cut_polyline.extend([rect.origin, pos]);
    f.presentation
        .lasso_polygon
        .extend([rect.origin, pos, CanvasPoint::default()]);
    let mut scene = InteractionOverlayScene::default();
    let mut chrome = CanvasChromeStyle::egui_defaults();
    chrome.connect_handle_visual_style = ConnectHandleVisualStyle::AlwaysPlus;
    build_interaction_overlay_primitives(&f, &chrome, &mut scene);
    assert_eq!(
        allocations(|| build_interaction_overlay_primitives(&f, &chrome, &mut scene)),
        0
    );
    assert!(scene.primitives.is_sorted_by_key(|(layer, _)| *layer));
    for layer in [
        OverlayLayer::BackdropWash,
        OverlayLayer::ForegroundWash,
        OverlayLayer::Marquee,
        OverlayLayer::Lasso,
        OverlayLayer::GroupResize,
    ] {
        assert_eq!(scene.layer(layer).count(), 1);
    }
    assert_eq!(scene.layer(OverlayLayer::NodeRings).count(), 3);
    assert_eq!(
        scene
            .layer(OverlayLayer::Guides)
            .filter(|p| matches!(p,O::Line{start,end,..} if end.x-start.x==6.))
            .count(),
        4
    );
    assert!(
        matches!(scene.layer(OverlayLayer::Knife).last(),Some(O::KnifeTip{center,..}) if Some(*center)==target.center())
    );
    assert!(
        scene
            .layer(OverlayLayer::Handles)
            .any(|p| matches!(p, O::Plus { .. }))
    );
}

#[test]
fn idle_native_publication_suppresses_every_empty_slot() {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(node_at(10., 10.));
    let b = graph.add_node(node_at(500., 10.));
    let edge = graph.add_edge(Edge::between_nodes(a, b).with_label("empty callback"));
    let store = GraphStore::new(graph);
    let mut profile = CanvasProfile::default();
    profile.connection.node_connect_handle_visibility =
        jellyflow::NodeConnectHandleVisibility::HoveredOrSelected;
    let mut engine = CanvasEngine::new(profile);
    let mut mount = MountPlan::default();
    let mut frame = FramePlan::default();
    let mut hits = engine.take_frame_hits_scratch();
    let mut pass = EdgeLabelPass::default();
    let mut scratch = EdgeLabelPassScratch::default();
    let mut fx = CanvasEffects::default();
    for i in 0..24 {
        let n = allocations(|| {
            engine.tick_into(&store, 0.016, &mut fx);
            engine.take_pending_effects_into(&mut fx);
            engine.begin_frame_into(&store, ViewSize::new(800., 600.), &mut mount);
            assert_eq!(
                engine.finish_frame_into(&store, &mut mount, &[], &mut frame),
                FinishFrameStatus::Accepted
            );
            assert_eq!(frame.foreground_nodes.len(), 2);
            assert_eq!(frame.edge_plan.resting_edges.len(), 1);
            let candidates = pass.prepare_candidates(
                &frame,
                &store,
                &CanvasChromeStyle::gpui_defaults(),
                &mut scratch,
            );
            candidates[0].size = ViewSize::new(100., 24.);
            let rect = pass.resolve_layout(&frame, &mut scratch)[0].unwrap();
            pass.report_feedback(
                0,
                EdgeLabelFeedback::Visible {
                    visual: rect,
                    hit: rect,
                },
            );
            if i % 2 == 0 {
                pass.report_feedback(0, EdgeLabelFeedback::Suppressed);
            }
            hits.clear();
            hits.push_adornment(
                a,
                1,
                frame
                    .foreground_nodes
                    .iter()
                    .find(|n| n.id == a)
                    .unwrap()
                    .screen_rect(),
            );
            pass.finalize(&mut scratch, &mut hits);
            assert_eq!(scratch.knockouts_for_edge(edge).len(), i % 2);
            assert_eq!(
                engine.publish_frame_hits_reusing(&mut frame, &mut hits),
                PublishHitsOutcome::Published
            );
            assert_eq!(
                frame
                    .hit_plan
                    .pick_detail(engine.view(), &store, rect.center().unwrap())
                    .part
                    .precise_target()
                    == HitTarget::EdgeLabel(edge, 0),
                i % 2 == 1
            );
            assert_eq!(engine.edge_label_bounds(edge).is_some(), i % 2 == 1);
        });
        if i >= 8 {
            assert_eq!(n, 0, "idle frame {i}");
        }
    }
}
