use super::*;
use jellyflow::{
    CanvasRect, ChangeOrigin, GraphSource, ViewDelta, ViewInsets, ViewRect, ViewportBookmark,
};
use jellyflow_egui::RevealOptions;

struct Scene {
    ctx: egui::Context,
    store: GraphStore,
    canvas: FlowCanvasState,
    node: NodeId,
}

impl Scene {
    fn new() -> Self {
        let mut graph = Graph::new();
        let add = |graph: &mut Graph, x, y| {
            graph.add_node(
                Node::new("card", CanvasPoint::new(x, y), ())
                    .with_fixed_size(CanvasSize::new(160., 80.)),
            )
        };
        let node = add(&mut graph, 1800., 1400.);
        add(&mut graph, 2120., 1640.);
        let mut scene = Self {
            ctx: egui::Context::default(),
            store: GraphStore::new(graph),
            canvas: FlowCanvasState::default().with_appearance(
                CanvasAppearance::default().with_minimap(MiniMapPlacement::BottomRight),
            ),
            node,
        };
        scene.step(0.);
        scene
    }

    fn step(&mut self, time: f64) -> FlowCanvasResponse {
        step_canvas(&self.ctx, &mut self.canvas, &mut self.store, time, vec![])
    }
}

#[derive(Debug, Clone, Copy)]
enum CameraAction {
    FitBounds,
    FitBoundsWithInsets,
    FitView,
    FitViewWithInsets,
    FitNodes,
    FitNodesWithInsets,
    FitSelection,
    FitSelectionWithInsets,
    FitAvoidingPanel,
    FitAvoidingMinimap,
    Center,
    CenterWithInsets,
    BackToContent,
    BackToContentWithInsets,
    SetZoom,
    ResetZoom,
    ZoomBy,
    PanBy,
    NavigateTo,
    NavigateBack,
    NavigateForward,
    GotoBookmark,
    RestoreBookmark,
    FocusNode,
    CommitPreview,
    CancelPreview,
    RevealNode,
    RevealTarget,
    BeginPeek,
    EndPeek,
    ApplyReveal,
    RestoreReveal,
    EngineUpdate,
}

fn destination() -> ViewportTransform {
    ViewportTransform::new(CanvasPoint::new(-1680., -1280.), 1.4).unwrap()
}

fn current_programmatic_events(response: &FlowCanvasResponse) -> Vec<ViewportTransform> {
    response
        .events
        .iter()
        .filter_map(|event| {
            if let CanvasEvent::ViewportChanged { viewport, origin } = event {
                assert_eq!(*origin, ChangeOrigin::Programmatic);
                Some(*viewport)
            } else {
                None
            }
        })
        .collect()
}

#[test]
fn every_programmatic_camera_move_publishes_changes_and_starts_at_dt_zero() {
    use CameraAction::*;
    for action in [
        FitBounds,
        FitBoundsWithInsets,
        FitView,
        FitViewWithInsets,
        FitNodes,
        FitNodesWithInsets,
        FitSelection,
        FitSelectionWithInsets,
        FitAvoidingPanel,
        FitAvoidingMinimap,
        Center,
        CenterWithInsets,
        BackToContent,
        BackToContentWithInsets,
        SetZoom,
        ResetZoom,
        ZoomBy,
        PanBy,
        NavigateTo,
        NavigateBack,
        NavigateForward,
        GotoBookmark,
        RestoreBookmark,
        FocusNode,
        CommitPreview,
        CancelPreview,
        RevealNode,
        RevealTarget,
        BeginPeek,
        EndPeek,
        ApplyReveal,
        RestoreReveal,
        EngineUpdate,
    ] {
        for transition in [None, Some(ViewportTransition::SPRING)] {
            let mut scene = Scene::new();
            let target = jellyflow::RevealTarget::Node(scene.node);
            let options = RevealOptions::default();
            let mut restore = None;
            match action {
                FitSelection | FitSelectionWithInsets => {
                    assert!(scene.canvas.select_nodes(&scene.store, [scene.node]))
                }
                NavigateBack | ResetZoom => scene.canvas.navigate_to(destination(), None),
                NavigateForward => {
                    scene.canvas.navigate_to(destination(), None);
                    assert!(scene.canvas.navigate_back(None));
                }
                GotoBookmark => {
                    scene.canvas.navigate_to(destination(), None);
                    scene.canvas.save_bookmark("destination");
                    assert!(scene.canvas.navigate_back(None));
                }
                CommitPreview | CancelPreview => {
                    assert!(scene.canvas.begin_camera_preview());
                    scene.canvas.preview_viewport(destination());
                }
                EndPeek => assert!(
                    scene
                        .canvas
                        .begin_peek_reveal(&scene.store, target, options, None)
                        .is_some()
                ),
                RestoreReveal => {
                    let plan = scene
                        .canvas
                        .reveal_node(&scene.store, scene.node, options, None)
                        .unwrap();
                    restore = Some(plan.restore);
                }
                _ => {}
            }
            scene.step(0.02);
            assert!(!scene.canvas.engine.needs_tick(), "{action:?}");
            let before = scene.canvas.engine.viewport();
            let Scene {
                canvas,
                store,
                node,
                ..
            } = &mut scene;
            let point = store.node(*node).unwrap().pos;
            let bounds = CanvasRect::new(point, CanvasSize::new(160., 80.));
            let insets = ViewInsets::new(20., 48., 32., 64.);
            let padding = 24.;
            let size = canvas.viewport_metrics().unwrap().viewport_size;
            match action {
                FitBounds => assert!(canvas.fit_bounds(bounds, padding, transition)),
                FitBoundsWithInsets => {
                    assert!(canvas.fit_bounds_with_insets(bounds, insets, transition))
                }
                FitView => assert!(canvas.fit_view(store, padding, transition)),
                FitViewWithInsets => {
                    assert!(canvas.fit_view_with_insets(store, insets, transition))
                }
                FitNodes => assert!(canvas.fit_nodes(store, &[*node], padding, transition)),
                FitNodesWithInsets => {
                    assert!(canvas.fit_nodes_with_insets(store, &[*node], insets, transition))
                }
                FitSelection => assert!(canvas.fit_selection(store, padding, transition)),
                FitSelectionWithInsets => {
                    assert!(canvas.fit_selection_with_insets(store, insets, transition))
                }
                FitAvoidingPanel => assert!(canvas.fit_content_avoiding_panel(
                    store,
                    Some(ViewRect::new(
                        ViewPoint::default(),
                        ViewSize::new(128., 112.)
                    )),
                    padding,
                    transition
                )),
                FitAvoidingMinimap => {
                    assert!(canvas.fit_content_avoiding_minimap(store, padding, transition))
                }
                Center => assert!(canvas.center_on(point, 1.2, transition)),
                CenterWithInsets => {
                    assert!(canvas.center_on_with_insets(point, 1.2, insets, transition))
                }
                BackToContent => assert!(canvas.back_to_content(store, padding, transition)),
                BackToContentWithInsets => {
                    assert!(canvas.back_to_content_with_insets(store, insets, transition))
                }
                SetZoom => assert!(canvas.set_zoom(1.4, transition)),
                ResetZoom => assert!(canvas.reset_zoom(transition)),
                ZoomBy => assert!(canvas.zoom_by(1.4, transition)),
                PanBy => canvas.pan_by(ViewDelta::new(100., 42.), transition),
                NavigateTo => canvas.navigate_to(destination(), transition),
                NavigateBack => assert!(canvas.navigate_back(transition)),
                NavigateForward => assert!(canvas.navigate_forward(transition)),
                GotoBookmark => assert!(canvas.goto_bookmark(store, "destination", transition)),
                RestoreBookmark => canvas.restore_bookmark(
                    store,
                    &ViewportBookmark::new("destination", destination()),
                    transition,
                ),
                FocusNode => canvas.focus_node(store, *node, 1.2, transition),
                CommitPreview => canvas.commit_camera_preview(transition),
                CancelPreview => canvas.cancel_camera_preview(transition),
                RevealNode => assert!(
                    canvas
                        .reveal_node(store, *node, options, transition)
                        .is_some()
                ),
                RevealTarget => assert!(
                    canvas
                        .reveal_target(store, target, options, transition)
                        .is_some()
                ),
                BeginPeek => assert!(
                    canvas
                        .begin_peek_reveal(store, target, options, transition)
                        .is_some()
                ),
                EndPeek => assert!(canvas.end_peek_reveal(store, transition)),
                ApplyReveal => {
                    let plan = canvas
                        .engine
                        .plan_reveal(store, target, size, options)
                        .unwrap();
                    let _ = canvas.apply_reveal_checked(store, &plan, transition);
                }
                RestoreReveal => canvas.restore_reveal(store, &restore.unwrap(), transition),
                EngineUpdate => assert!(canvas.with_engine_mut(store, |engine, _| {
                    engine.fit_bounds(bounds, size, padding, transition)
                })),
            }
            let after_call = scene.canvas.engine.viewport();
            let label = (action, transition);
            assert_eq!(
                scene.canvas.engine.needs_tick(),
                transition.is_some(),
                "{label:?}"
            );
            let first = scene.step(60.);
            assert_eq!(
                scene.canvas.engine.viewport(),
                after_call,
                "{label:?}: first frame spent idle time"
            );
            let expected: Vec<_> = (before != after_call)
                .then_some(after_call)
                .into_iter()
                .collect();
            assert_eq!(current_programmatic_events(&first), expected, "{label:?}");
            if transition.is_some() {
                let response = scene.step(60.016);
                let next = scene.canvas.engine.viewport();
                assert_ne!(next, after_call, "{label:?}");
                assert_eq!(current_programmatic_events(&response), [next], "{label:?}");
            } else if !matches!(action, CommitPreview) {
                assert_ne!(after_call, before, "{label:?}");
            }
            if transition.is_none() {
                assert!(
                    current_programmatic_events(&scene.step(60.016)).is_empty(),
                    "{label:?}"
                );
            }
        }
    }
}

#[test]
fn bookmark_recall_reports_cancellation_with_no_instant_camera_change() {
    let mut scene = Scene::new();
    let before = scene.canvas.engine.viewport();
    scene.canvas.save_bookmark("start");
    scene
        .canvas
        .navigate_to(destination(), Some(ViewportTransition::SPRING));
    assert!(scene.canvas.engine.needs_tick());
    assert!(scene.canvas.goto_bookmark(&scene.store, "start", None));
    assert_eq!(scene.canvas.engine.viewport(), before);
    assert!(!scene.canvas.engine.needs_tick());
    assert!(current_programmatic_events(&scene.step(20.)).is_empty());
}

#[test]
fn scrub_and_world_shift_report_one_programmatic_event_each() {
    let mut scene = Scene::new();
    assert!(scene.canvas.begin_camera_preview());
    scene.canvas.preview_viewport(destination());
    scene
        .canvas
        .compensate_world_shift(CanvasPoint::new(10., 20.));
    let expected = scene.canvas.engine.viewport();
    assert_ne!(expected, destination());
    assert_eq!(
        current_programmatic_events(&scene.step(60.)),
        [destination(), expected]
    );
}

#[test]
fn every_layout_entry_point_preserves_the_initial_geometry_after_idle() {
    type Animate = fn(&mut FlowCanvasState, &mut GraphStore, [NodeId; 3]);
    let actions: [(&str, Animate); 9] = [
        ("branch wrapper", |c, s, [root, _, _]| {
            assert!(c.set_view_collapsed(s, root, Some(false)))
        }),
        ("branch set", |c, s, [root, _, _]| {
            assert!(c.set_view_collapsed_with_animation(s, root, Some(false), true))
        }),
        ("branch toggle", |c, s, [root, _, _]| {
            assert!(c.toggle_view_collapsed(s, root))
        }),
        ("container set", |c, s, [_, container, _]| {
            assert!(c.set_view_container_collapsed_with_animation(s, container, Some(false), true))
        }),
        ("container toggle", |c, s, [_, container, _]| {
            assert!(c.toggle_view_container_collapsed(s, container, true))
        }),
        ("positions", |c, s, [root, _, _]| {
            let before = c.capture_layout_snapshot(s);
            s.move_nodes([(root, CanvasPoint::new(108., 82.))]).unwrap();
            assert!(c.animate_layout_from(&before, s));
        }),
        ("rectangles", |c, s, [root, _, _]| {
            let before = c.capture_layout_rect_snapshot(s);
            s.resize_node(root, jellyflow::NodeSizing::fixed(160., 120.))
                .unwrap();
            assert!(c.animate_layout_from_rect_snapshot(&before, s));
        }),
        ("spawn", |c, s, [root, _, child]| {
            c.spawn_layout_from(s, root, [child])
        }),
        ("apply", |c, s, [root, _, _]| {
            let result = c.apply_layout_animated(s, |s| {
                s.move_nodes([(root, CanvasPoint::new(108., 82.))]).unwrap();
                s.resize_node(root, jellyflow::NodeSizing::fixed(160., 120.))
                    .unwrap();
                42
            });
            assert_eq!(result, 42);
        }),
    ];
    for (index, (name, animate)) in actions.into_iter().enumerate() {
        let ctx = egui::Context::default();
        let mut graph = Graph::new();
        let root = graph.add_node(
            Node::new("root", CanvasPoint::new(80., 80.), ())
                .with_fixed_size(CanvasSize::new(120., 70.))
                .with_collapsed(index < 3),
        );
        let container = graph.add_node(
            Node::container_frame(
                "container",
                CanvasRect::new(CanvasPoint::new(250., 80.), CanvasSize::new(250., 220.)),
                (),
            )
            .with_container_collapsed((3..5).contains(&index)),
        );
        let child = graph.add_node(
            Node::new("child", CanvasPoint::new(290., 150.), ())
                .with_fixed_size(CanvasSize::new(120., 70.))
                .with_branch_parent(root, 0)
                .with_container(container),
        );
        let nodes = [root, container, child];
        let mut store = GraphStore::new(graph);
        let mut canvas = FlowCanvasState::default();
        step_canvas(&ctx, &mut canvas, &mut store, 0., vec![]);
        animate(&mut canvas, &mut store, nodes);
        let rects = |canvas: &FlowCanvasState, store: &GraphStore| {
            let presentation = canvas.engine.presentation(store);
            nodes.map(|id| canvas.engine.view().effective_node_rect(id, &presentation))
        };
        let before = rects(&canvas, &store);
        assert!(canvas.is_layout_animating(), "{name}");
        let first = step_canvas(&ctx, &mut canvas, &mut store, 60., vec![]);
        assert!(current_programmatic_events(&first).is_empty(), "{name}");
        assert_eq!(rects(&canvas, &store), before, "{name}");
        step_canvas(&ctx, &mut canvas, &mut store, 60.016, vec![]);
        assert_ne!(rects(&canvas, &store), before, "{name}");
    }
}
