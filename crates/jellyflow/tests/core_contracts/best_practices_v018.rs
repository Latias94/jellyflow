//! Compile-checked executable recipes matching `docs/best-practices.md#v018-host-recipes`.

use jellyflow::{
    CanvasEffects, CanvasEngine, CanvasEvent, CanvasInput, CanvasKeyAction, CanvasPoint,
    CanvasProfile, CanvasWake, ConnectTriggerMode, Edge, EdgeMarkerKind, FinishFrameStatus,
    FrameBudgetPolicy, FramePlan, Graph, GraphSource, GraphStore, InputContext, KeyBinding,
    KeyChord, KeySample, KeymapMode, KeymapOverrides, LayoutCoordinatePolicy, LogicalKey,
    ModifiersState, MountPlan, Node, NodeMeasurementRef, PointerButton, PointerSample,
    ResizeHandleStyle, StrokeWalkScratch, SwrLookup, SwrRasterCache, ToolMode, ViewPoint, ViewSize,
    for_each_shaft_segment, resolve_edge_stroke_interval,
};

struct HostFrameLoop {
    mount: MountPlan,
    frame: FramePlan,
    scratch: StrokeWalkScratch,
}

impl HostFrameLoop {
    fn step<'m, S: GraphSource + ?Sized>(
        &mut self,
        engine: &mut CanvasEngine,
        source: &S,
        viewport_size: ViewSize,
        dt_secs: f32,
        measurements: &[NodeMeasurementRef<'m>],
    ) -> (CanvasEffects, CanvasWake, FinishFrameStatus) {
        let mut effects = engine.take_pending_effects();
        if engine.wake_demand().motion.needs_visual_frame() && dt_secs > 0.0 {
            effects.merge(engine.tick(source, dt_secs));
        }

        engine.begin_frame_into(source, viewport_size, &mut self.mount);
        let status =
            engine.finish_frame_into(source, &mut self.mount, measurements, &mut self.frame);

        let zoom = self.frame.viewport.zoom;
        let mut emitted = 0usize;
        for edge in self
            .frame
            .edge_plan
            .resting_edges
            .iter()
            .chain(&self.frame.edge_plan.elevated_edges)
        {
            if let Some(total_len) = self.frame.project_edge_stroke_into(edge, &mut self.scratch)
                && let Some(interval) = resolve_edge_stroke_interval(
                    total_len,
                    0.0,
                    0.0,
                    zoom,
                    1.0,
                    EdgeMarkerKind::None,
                    EdgeMarkerKind::ArrowClosed,
                )
            {
                for_each_shaft_segment(interval.shaft, &self.scratch.gaps, |_span| {
                    emitted += 1;
                });
            }
        }
        assert!(emitted > 0);

        (effects, engine.wake_demand(), status)
    }
}

#[test]
fn best_practices_v018_zero_alloc_loop_wake_and_ergonomics() {
    let mut graph: Graph = Graph::new();
    let a = graph.add_node(Node::new("A", CanvasPoint::new(80.0, 120.0), ()));
    let b =
        graph.add_node(Node::new("B", CanvasPoint::new(380.0, 120.0), ()).with_branch_parent(a, 0));
    graph.add_edge(Edge::between_nodes(a, b));
    let mut store = GraphStore::new(graph);

    let mut profile = CanvasProfile::spatial_hypertext();
    profile.scene.resize_handle_style = ResizeHandleStyle::CornersWithEdgeHit;
    profile.connection.node_handle_trigger = ConnectTriggerMode::ClickEmitOrDrag;

    let mut engine = CanvasEngine::new(profile);
    engine.set_frame_budget_policy(FrameBudgetPolicy::default());
    let mut overrides = KeymapOverrides::new().with_mode(KeymapMode::Default);
    let fold_chord = KeyChord::new(
        LogicalKey::Char('k'),
        ModifiersState::new(false, false, false, false, true),
    );
    overrides.bind(
        fold_chord,
        KeyBinding::Action(CanvasKeyAction::ToggleCollapse),
    );
    engine.set_keymap_overrides(overrides);

    let mut loop_state = HostFrameLoop {
        mount: MountPlan::default(),
        frame: FramePlan::default(),
        scratch: StrokeWalkScratch::default(),
    };
    let (_effects, wake, status) =
        loop_state.step(&mut engine, &store, ViewSize::new(960.0, 640.0), 0.016, &[]);
    assert_eq!(status, FinishFrameStatus::Accepted);
    assert!(!wake.motion.needs_visual_frame());

    // Custom keybinding triggers ToggleCollapse on the selected branch parent.
    engine.select_node(&store, Some(a));
    let mut ctx = InputContext::default();
    ctx.has_keyboard_focus = true;
    let key_effects = engine.dispatch(
        &mut store,
        CanvasInput::Key(KeySample::new(fold_chord.key, fold_chord.modifiers)),
        ctx,
    );
    assert!(key_effects.consumed);
    assert!(engine.view().is_collapsed(a));

    // Projected presets bundle ProjectedView cleanly.
    let projected = CanvasProfile::projected_mindmap();
    assert_eq!(
        projected.interaction.layout_coordinate_policy,
        LayoutCoordinatePolicy::ProjectedView
    );
    assert_eq!(
        CanvasProfile::projected_outline()
            .interaction
            .layout_coordinate_policy,
        LayoutCoordinatePolicy::ProjectedView
    );

    // Pressure-enabled CustomPointerEvent and SwrRasterCache work end-to-end.
    engine.set_tool_mode(ToolMode::Custom);
    let mut sample = PointerSample::new(
        ViewPoint::new(100.0, 100.0),
        PointerButton::Left,
        ModifiersState::default(),
        ViewSize::new(960.0, 640.0),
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
