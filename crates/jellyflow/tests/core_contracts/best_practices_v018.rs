//! Compile-checked executable recipes matching `docs/best-practices.md#v018-host-recipes`.

use jellyflow::{
    CanvasChromeStyle, CanvasEffects, CanvasEngine, CanvasEvent, CanvasInput, CanvasKeyAction,
    CanvasPoint, CanvasProfile, CanvasSize, CanvasWake, ConnectHandleGlyph,
    ConnectHandleVisualStyle, ConnectTriggerMode, Edge, EdgeInkInput, EdgeInkPalette,
    EdgeLabelFeedback, EdgeLabelPass, EdgeLabelPassScratch, EdgeMarkerKind, EdgeStyle,
    FinishFrameStatus, FrameBudgetPolicy, FramePlan, Graph, GraphSource, GraphStore, InputContext,
    InteractionOverlayScene, KeyBinding, KeyChord, KeySample, KeymapMode, KeymapOverrides,
    LayoutCoordinatePolicy, LogicalKey, ModifiersState, MountPlan, Node, NodeMeasurement,
    OverlayLayer, OverlayPrimitive, PointerButton, PointerSample, PortMeasurement,
    PublishHitsOutcome, RasterSlot, ResizeHandleStyle, StrokeWalkScratch, SwrLookup,
    SwrRasterCache, ToolMode, ViewDelta, ViewPoint, ViewSize, WheelSample, WheelSource,
    build_interaction_overlay_primitives, for_each_shaft_segment, resolve_edge_ink,
};

#[derive(Debug, Clone, Copy, PartialEq)]
struct Rgba(f32, f32, f32, f32);

#[derive(Default)]
struct HostFrameLoop {
    mount: MountPlan,
    frame: FramePlan,
    stroke_scratch: StrokeWalkScratch,
    label_pass: EdgeLabelPass,
    label_scratch: EdgeLabelPassScratch,
    measurements: Vec<NodeMeasurement>,
}

impl HostFrameLoop {
    fn step<S: GraphSource + ?Sized>(
        &mut self,
        engine: &mut CanvasEngine,
        source: &S,
        viewport_size: ViewSize,
        dt_secs: f32,
        chrome: &CanvasChromeStyle,
    ) -> (CanvasEffects, CanvasWake, FinishFrameStatus, usize) {
        let mut effects = engine.take_pending_effects();
        if engine.wake_demand().motion.needs_visual_frame() && dt_secs > 0.0 {
            effects.merge(engine.tick(source, dt_secs));
        }

        engine.begin_frame_into(source, viewport_size, &mut self.mount);
        self.measurements.clear();
        for node in self
            .mount
            .foreground_nodes
            .iter()
            .chain(&self.mount.backdrop_nodes)
        {
            self.measurements.push(NodeMeasurement::new(
                node.id,
                CanvasSize::new(140.0, 64.0),
                PortMeasurement::Unreported,
            ));
        }
        let status = engine.finish_frame_measurements_into(
            source,
            &mut self.mount,
            &self.measurements,
            &mut self.frame,
        );

        // Two-phase edge label layout + knockout registration + atomic FrameHits publication.
        let candidates = self.label_pass.prepare_candidates(
            &self.frame,
            source,
            chrome,
            &mut self.label_scratch,
        );
        for candidate in candidates {
            candidate.size = ViewSize::new(56.0, 22.0);
        }
        let resolved_count = self
            .label_pass
            .resolve_layout(&self.frame, &mut self.label_scratch)
            .len();
        for i in 0..resolved_count {
            if let Some(rect) = self.label_pass.rect(i) {
                self.label_pass.report_feedback(
                    i,
                    EdgeLabelFeedback::Visible {
                        visual: rect,
                        hit: rect,
                    },
                );
            }
        }
        let mut frame_hits = engine.take_frame_hits_scratch();
        self.label_pass
            .finalize(&mut self.label_scratch, &mut frame_hits);
        let published = engine.publish_frame_hits_reusing(&mut self.frame, &mut frame_hits);
        assert_eq!(published, PublishHitsOutcome::Published);

        // Resolve ink & prepare zero-alloc edge strokes reusing cached paint spans + label knockouts.
        let palette = EdgeInkPalette::new(Rgba(0.05, 0.05, 0.05, 1.0), Rgba(0.6, 0.6, 0.6, 1.0))
            .with_flow(Rgba(0.2, 0.55, 0.9, 1.0))
            .with_selected(Rgba(0.1, 0.75, 0.95, 1.0));
        let style = EdgeStyle::new()
            .with_markers(EdgeMarkerKind::None, EdgeMarkerKind::ArrowClosed)
            .with_label_knockout(4.0);
        let mut emitted = 0usize;
        for edge in self
            .frame
            .edge_plan
            .resting_edges
            .iter()
            .chain(&self.frame.edge_plan.elevated_edges)
        {
            let input = EdgeInkInput::from_edge_item(
                edge,
                &self.frame.presentation,
                style,
                self.frame.viewport.zoom,
                2.0,
            );
            let Some(ink) = resolve_edge_ink(
                input,
                &palette,
                |c, a| Rgba(c.0, c.1, c.2, c.3 * a),
                |c| c.3 > 0.0,
            ) else {
                continue;
            };
            let knockouts = edge
                .authored_edge()
                .map_or(&[][..], |id| self.label_scratch.knockouts_for_edge(id));
            if let Some(prepared) = self.frame.prepare_edge_stroke_into(
                edge,
                engine.view(),
                knockouts,
                ink.stroke_prepare_options(),
                &mut self.stroke_scratch,
            ) {
                for_each_shaft_segment(prepared.interval.shaft, &self.stroke_scratch.gaps, |_| {
                    emitted += 1;
                });
            }
        }

        (effects, engine.wake_demand(), status, emitted)
    }
}

#[test]
fn v018_host_frame_loop_recipe() {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(Node::new("A", CanvasPoint::new(80.0, 120.0), ()));
    let b =
        graph.add_node(Node::new("B", CanvasPoint::new(420.0, 120.0), ()).with_branch_parent(a, 0));
    let edge = graph.add_edge(Edge::between_nodes(a, b).with_label("flow"));
    let store = GraphStore::new(graph);

    let mut engine = CanvasEngine::new(CanvasProfile::spatial_hypertext());
    engine.set_frame_budget_policy(FrameBudgetPolicy::default());
    let chrome = CanvasChromeStyle::gpui_defaults();

    let mut loop_state = HostFrameLoop::default();
    let (_effects, wake, status, emitted) = loop_state.step(
        &mut engine,
        &store,
        ViewSize::new(960.0, 640.0),
        0.016,
        &chrome,
    );
    assert_eq!(status, FinishFrameStatus::Accepted);
    assert!(emitted > 0);
    assert!(!wake.motion.needs_visual_frame());
    assert!(engine.edge_label_bounds(edge).is_some());
    assert_eq!(loop_state.label_pass.attach_label_rect(), None);
}

#[test]
fn v018_keymap_and_tactile_handles_recipe() {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(
        Node::new("A", CanvasPoint::new(160.0, 160.0), ())
            .with_fixed_size(CanvasSize::new(140.0, 80.0)),
    );
    let b = graph.add_node(
        Node::new("B", CanvasPoint::new(420.0, 160.0), ())
            .with_fixed_size(CanvasSize::new(140.0, 80.0))
            .with_branch_parent(a, 0),
    );
    graph.add_edge(Edge::between_nodes(a, b));
    let mut store = GraphStore::new(graph);

    let mut profile = CanvasProfile::spatial_hypertext();
    profile.scene.resize_handle_style = ResizeHandleStyle::CornersWithEdgeHit;
    profile.connection.node_handle_trigger = ConnectTriggerMode::ClickEmitOrDrag;
    profile.connection.node_connect_handle_visibility =
        jellyflow::NodeConnectHandleVisibility::HoveredOrSelected;
    profile.connection.small_card_retreat_extent_px = 0.0;

    let mut engine = CanvasEngine::new(profile);
    let overrides = KeymapOverrides::new()
        .with_mode(KeymapMode::Default)
        .with_bind(
            KeyChord::secondary(LogicalKey::Char('k')),
            KeyBinding::Action(CanvasKeyAction::ToggleCollapse),
        );
    engine.set_keymap_overrides(overrides);

    let viewport = ViewSize::new(960.0, 640.0);
    engine.select_node(&store, Some(a));
    let m0 = engine.begin_frame(&store, viewport);
    let f0 = engine.finish_frame(&store, m0, []);

    // Hover a connect handle and verify Progressive + DirectionalArrow emits arrow strokes.
    let handle = f0.connect_handles()[0];
    engine.dispatch(
        &mut store,
        CanvasInput::PointerMove(PointerSample::new(
            handle.screen_pos,
            PointerButton::Left,
            ModifiersState::NONE,
            viewport,
            1.0,
            1,
        )),
        InputContext::default(),
    );
    let m1 = engine.begin_frame(&store, viewport);
    let _ = engine.finish_frame(&store, m1, []);
    engine.tick(&store, 0.05);
    let m2 = engine.begin_frame(&store, viewport);
    let hovered = engine.finish_frame(&store, m2, []);

    let chrome = CanvasChromeStyle::gpui_defaults()
        .with_connect_handle_visual_style(ConnectHandleVisualStyle::Progressive)
        .with_connect_handle_hover_glyph(ConnectHandleGlyph::DirectionalArrow);
    let mut overlay = InteractionOverlayScene::default();
    build_interaction_overlay_primitives(&hovered, &chrome, &mut overlay);
    assert_eq!(
        overlay
            .layer(OverlayLayer::Handles)
            .filter(|p| matches!(p, OverlayPrimitive::Line { .. }))
            .count(),
        3
    );

    // Portable KeyChord::secondary('k') triggers on both Win/Linux Ctrl+K and macOS Cmd+K.
    let mut ctx = InputContext::default();
    ctx.has_keyboard_focus = true;
    let win_ctrl_k = KeySample::new(
        LogicalKey::Char('k'),
        ModifiersState::CONTROL.with_secondary(true),
    );
    let win_fx = engine.dispatch(&mut store, CanvasInput::Key(win_ctrl_k), ctx);
    assert!(win_fx.consumed);
    assert!(engine.view().is_collapsed(a));

    let mac_cmd_k = KeySample::new(
        LogicalKey::Char('k'),
        ModifiersState::META.with_secondary(true),
    );
    let mac_fx = engine.dispatch(&mut store, CanvasInput::Key(mac_cmd_k), ctx);
    assert!(mac_fx.consumed);
    assert!(!engine.view().is_collapsed(a));

    // Projected presets bundle ProjectedView cleanly.
    assert_eq!(
        CanvasProfile::projected_mindmap()
            .interaction
            .layout_coordinate_policy,
        LayoutCoordinatePolicy::ProjectedView
    );
    assert_eq!(
        CanvasProfile::projected_outline()
            .interaction
            .layout_coordinate_policy,
        LayoutCoordinatePolicy::ProjectedView
    );

    // Pressure-enabled CustomPointerEvent works end-to-end.
    engine.set_tool_mode(ToolMode::Custom);
    let mut sample = PointerSample::new(
        ViewPoint::new(100.0, 100.0),
        PointerButton::Left,
        ModifiersState::NONE,
        viewport,
        2.0,
        1,
    );
    sample.pressure = Some(0.65);
    let pen = engine.dispatch(
        &mut store,
        CanvasInput::PointerDown(sample),
        InputContext::default(),
    );
    assert!(pen.events.iter().any(|ev| matches!(
        ev,
        CanvasEvent::CustomPointer(cp) if cp.pressure == Some(0.65)
    )));
}

#[test]
fn v018_swr_raster_cache_recipe() {
    let mut graph: Graph = Graph::new();
    graph.add_node(Node::new("Doc", CanvasPoint::new(100.0, 100.0), ()));
    let mut store = GraphStore::new(graph);
    let mut engine = CanvasEngine::default();
    let viewport = ViewSize::new(960.0, 640.0);
    let m = engine.begin_frame(&store, viewport);
    let _ = engine.finish_frame(&store, m, []);

    // High-level RasterSlot paired with engine.is_raster_frozen().
    let mut slot: RasterSlot<&'static str, String> = RasterSlot::new(8, 4096);
    assert!(!engine.is_raster_frozen());
    let mut pending = None;
    assert_eq!(
        slot.request(
            "card",
            1,
            engine.viewport().zoom,
            2.0,
            engine.is_raster_frozen(),
            |req| pending = Some(req),
        ),
        None
    );
    let ticket = pending.take().expect("settled frame schedules raster job");
    assert!(slot.complete(ticket, "card@2x".into(), 128));
    assert_eq!(
        slot.request(
            "card",
            1,
            engine.viewport().zoom,
            2.0,
            engine.is_raster_frozen(),
            |_| panic!("exact hit must not reschedule"),
        )
        .map(String::as_str),
        Some("card@2x")
    );

    // Zoom wheel activates raster freeze -> RasterSlot serves stale texture without scheduling.
    let zoom_wheel = WheelSample::new(
        ViewPoint::new(400.0, 300.0),
        ViewDelta::new(0.0, 120.0),
        ModifiersState::NONE,
        viewport,
    )
    .with_source(WheelSource::MouseWheel);
    engine.dispatch(
        &mut store,
        CanvasInput::Wheel(zoom_wheel),
        InputContext::default(),
    );
    assert!(engine.is_raster_frozen());
    assert_eq!(
        slot.request(
            "card",
            1,
            engine.viewport().zoom,
            2.0,
            engine.is_raster_frozen(),
            |_| panic!("frozen zoom frame must not schedule re-rasterization"),
        )
        .map(String::as_str),
        Some("card@2x")
    );

    // Low-level SwrRasterCache usage with allow_stale = false / true.
    let mut cache: SwrRasterCache<&'static str, u32> = SwrRasterCache::new(8, 1024);
    let (bucket, generation) = match cache.lookup("card", 1, 1.0, false) {
        SwrLookup::Empty {
            request_bucket,
            generation,
        } => (request_bucket, generation),
        other => panic!("expected Empty, got {other:?}"),
    };
    assert!(cache.commit("card", 1, bucket, generation, 42, 64));
    assert!(matches!(
        cache.lookup("card", 1, 1.0, false),
        SwrLookup::Exact(&42)
    ));
    assert!(matches!(
        cache.lookup("card", 1, 2.0, true),
        SwrLookup::StaleFallback { cached: &42, .. }
    ));
}
