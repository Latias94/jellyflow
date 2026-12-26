use egui::{Event, Modifiers, PointerButton, Pos2, Rect, Sense, Vec2, pos2, vec2};
use jellyflow::{
    CanvasEvent, CanvasPoint, CanvasSize, Graph, GraphStore, Node, ViewPoint, ViewportTransform,
};
use jellyflow_egui::{FlowCanvasCallbacks, FlowCanvasState, MiniMapPlacement, NodeRenderContext};

use super::support::{
    assert_point, button, card, raw_frame, run_frame, step_canvas, step_split_canvases,
    store_with_graph_clipboard, viewport_changes,
};

use egui::{
    MouseWheelSource, MouseWheelUnit,
    TouchPhase::{self, Cancel, End, Move, Start},
};
use jellyflow::{ViewRect, ViewSize};
use jellyflow_egui::InputPreset;

type Region = fn(&mut NodeRenderContext<'_>, Rect);

struct Lab {
    ctx: egui::Context,
    canvas: FlowCanvasState,
    store: GraphStore,
    time: f64,
    region: Region,
}

impl Lab {
    fn new(region: Region) -> Self {
        let mut graph = Graph::new();
        graph.add_node(
            Node::new("custom", CanvasPoint::new(70., 70.), ())
                .with_fixed_size(CanvasSize::new(230., 116.)),
        );
        let mut lab = Self {
            ctx: egui::Context::default(),
            canvas: FlowCanvasState::default().with_preset(InputPreset::Trackpad),
            store: GraphStore::new(graph),
            time: 0.,
            region,
        };
        lab.step(vec![]);
        lab.step(vec![]);
        lab
    }

    fn step(&mut self, events: Vec<Event>) -> ViewportTransform {
        self.time += 0.035;
        run_frame(&self.ctx, raw_frame(self.time, events), |ui| {
            let mut draw = |ui: &mut egui::Ui, _: &GraphStore, n: &mut NodeRenderContext<'_>| {
                let (rect, _) = ui.allocate_exact_size(vec2(230., 116.) * n.zoom, Sense::hover());
                (self.region)(n, rect);
            };
            let response = self.canvas.show(
                ui,
                &mut self.store,
                &mut FlowCanvasCallbacks::new(&mut draw),
            );
            assert!(
                viewport_changes(&response).len() <= 1,
                "{:?}",
                response.events
            );
        });
        self.canvas.engine.viewport()
    }

    fn start(&mut self, a: Pos2) -> ViewportTransform {
        self.step(vec![
            Event::PointerMoved(a),
            button(a, true),
            touch(1, Start, a),
        ]);
        self.step(vec![touch(2, Start, a + vec2(40., 0.))])
    }

    fn spread(&mut self, to: Pos2) -> ViewportTransform {
        self.step(vec![
            Event::PointerMoved(to),
            touch(1, Move, to),
            touch(2, Move, to + vec2(60., 0.)),
        ])
    }

    fn panel(&mut self) {
        self.canvas.set_occluders(&[ViewRect::new(
            ViewPoint::new(240., 0.),
            ViewSize::new(240., 330.),
        )]);
    }
}

fn wheel(phase: TouchPhase, source: MouseWheelSource) -> Event {
    Event::MouseWheel {
        unit: MouseWheelUnit::Point,
        delta: vec2(12., 9.),
        phase,
        source,
        modifiers: Modifiers::NONE,
    }
}

#[test]
fn two_finger_motion_over_host_panel() {
    let outside = pos2(140., 250.);
    let inside = pos2(280., 250.);
    let mut control = Lab::new(|_, _| {});
    control.start(outside);
    let expected = control.spread(inside);
    assert_eq!(expected.zoom, 1.5);
    assert_point(
        pos2(expected.pan.x, expected.pan.y) * expected.zoom,
        pos2(70., -125.),
    );

    let mut canvas = Lab::new(|_, _| {});
    canvas.panel();
    canvas.start(outside);
    assert_eq!(canvas.spread(inside), expected);
    // A second update also starts inside the panel.
    assert_eq!(
        canvas.spread(inside + vec2(20., 0.)),
        control.spread(inside + vec2(20., 0.))
    );

    for phase in [End, Cancel] {
        let mut blocked = Lab::new(|_, _| {});
        blocked.panel();
        blocked.start(inside);
        assert_eq!(
            blocked.spread(inside + vec2(12., 0.)),
            ViewportTransform::default()
        );
        assert_eq!(blocked.spread(outside), ViewportTransform::default());
        blocked.step(vec![
            touch(1, phase, outside),
            touch(2, phase, outside + vec2(60., 0.)),
            button(outside, false),
        ]);
        assert_ne!(
            blocked
                .step(vec![
                    Event::PointerMoved(outside),
                    wheel(Move, MouseWheelSource::Trackpad)
                ])
                .pan,
            CanvasPoint::default()
        );
    }
}

#[test]
fn two_finger_pan_on_minimap() {
    let mut lab = Lab::new(|_, _| {});
    crate::support::configure_minimap(&mut lab.canvas, |m| {
        m.placement = MiniMapPlacement::BottomRight
    });
    lab.step(vec![]);
    let area = lab.canvas.minimap_screen_rect().unwrap();
    let pos = area.min + vec2(25., 35.);
    let initial = lab.start(pos);
    assert_eq!(initial.zoom, 1.);
    assert_eq!(lab.spread(pos + vec2(10., 0.)), initial);
    assert_eq!(lab.spread(pos2(200., 200.)), initial);
}

#[test]
fn widget_input_ownership() {
    let pos = pos2(130., 110.);
    let policies: [(Region, bool, bool, bool); 6] = [
        (|_, _| {}, true, true, true),
        (|n, r| n.nodrag(r), false, false, true),
        (|n, r| n.nowheel(r), true, false, true),
        (|n, r| n.nopinch(r), true, true, false),
        (
            |n, r| n.interactive_region(r, false, true, false),
            false,
            true,
            false,
        ),
        (
            |n, r| {
                n.nowheel(r);
                n.nopinch(r);
            },
            true,
            false,
            false,
        ),
    ];
    for (region, drag, scroll, pinch) in policies {
        let mut lab = Lab::new(region);
        lab.step(vec![Event::PointerMoved(pos), button(pos, true)]);
        assert_eq!(lab.canvas.engine.captured_button().is_some(), drag);
        let v = Lab::new(region).step(vec![
            Event::PointerMoved(pos),
            wheel(Move, MouseWheelSource::Unknown),
        ]);
        assert_eq!(v.pan != CanvasPoint::default(), scroll);
        let v = Lab::new(region).step(vec![Event::PointerMoved(pos), Event::Zoom(1.5)]);
        assert_eq!(v.zoom, if pinch { 1.5 } else { 1. });
        let mut lab = Lab::new(region);
        lab.start(pos);
        let v = lab.spread(pos + vec2(14., 0.));
        assert_eq!(v.zoom, if pinch { 1.5 } else { 1. });
        assert_eq!(v.pan != CanvasPoint::default(), pinch);
    }
}

#[test]
fn cancelling_a_pinch_requires_a_fresh_touch_start() {
    let pos = pos2(140., 250.);
    let mut lab = Lab::new(|_, _| {});
    let initial = lab.start(pos);
    let active = lab.spread(pos + vec2(20., 0.));
    assert!(active.zoom > initial.zoom);
    lab.canvas.cancel_active_gesture();
    let stopped = lab.canvas.engine.viewport();
    assert_eq!(
        lab.step(vec![touch(2, Move, pos + vec2(130., 40.))]),
        stopped
    );
    assert_eq!(lab.spread(pos + vec2(50., 0.)), stopped);
    assert_eq!(
        lab.step(vec![
            touch(2, End, pos),
            touch(3, Start, pos + vec2(90., 0.))
        ]),
        stopped
    );
    let replaced = lab.step(vec![touch(3, Move, pos + vec2(110., 0.))]);
    assert!(replaced.zoom > stopped.zoom);
    lab.canvas.cancel_active_gesture();
    lab.step(vec![
        touch(1, End, pos),
        touch(3, End, pos),
        button(pos, false),
    ]);
    lab.start(pos);
    let resumed = lab.spread(pos + vec2(50., 0.));
    assert!(resumed.zoom > replaced.zoom);
    assert_ne!(resumed.pan, replaced.pan);
}

#[test]
fn window_blur_ends_the_pinch_until_new_touches_begin() {
    let pos = pos2(140., 250.);
    let mut lab = Lab::new(|_, _| {});
    let start = lab.start(pos);
    lab.step(vec![Event::WindowFocused(false)]);
    lab.step(vec![Event::WindowFocused(true)]);
    assert_eq!(lab.spread(pos + vec2(50., 0.)), start);
    lab.step(vec![
        touch(1, End, pos),
        touch(2, End, pos),
        button(pos, false),
    ]);
    lab.start(pos);
    assert_eq!(lab.spread(pos + vec2(50., 0.)).zoom, 1.5);
}

#[test]
fn modified_wheel_owns_start_through_end_or_timeout_independently_of_pinch() {
    let canvas = pos2(380., 250.);
    let widget = pos2(150., 110.);
    let modified = |pos, phase| {
        vec![
            Event::PointerMoved(pos),
            Event::MouseWheel {
                unit: MouseWheelUnit::Point,
                delta: vec2(0., 6.),
                phase,
                source: MouseWheelSource::Trackpad,
                modifiers: Modifiers::CTRL | Modifiers::COMMAND,
            },
        ]
    };
    for timeout in [false, true] {
        let mut lab = Lab::new(|node, rect| node.nowheel(rect));
        let start = lab.step(modified(canvas, Start));
        let zoomed = lab.step(modified(canvas, Move));
        assert!(zoomed.zoom > start.zoom);
        let continued = lab.step(modified(widget, Move));
        assert!(continued.zoom > zoomed.zoom);
        if timeout {
            lab.time += 2.;
            lab.step(vec![]);
            assert!(!lab.ctx.input(|i| i.is_scrolling()));
        } else {
            lab.step(modified(widget, End));
        }
        // A fresh Start would reset even a leaked wheel owner. Probe with a lone Move.
        assert_eq!(lab.step(modified(widget, Move)), continued);
        lab.step(modified(widget, Start));
        assert_eq!(lab.step(modified(widget, Move)), continued);
        assert_eq!(lab.step(modified(canvas, Move)), continued);
        lab.step(modified(canvas, End));
        lab.step(modified(canvas, Start));
        let resumed = lab.step(modified(widget, Move));
        assert!(resumed.zoom > continued.zoom);
        lab.step(modified(widget, End));
        lab.start(widget);
        assert!(lab.spread(widget).zoom > resumed.zoom);
    }
}

#[test]
fn wheel_source_and_zero_delta_boundaries_control_the_whole_scroll() {
    let outside = pos2(140., 250.);
    let inside = pos2(280., 250.);
    let mut lab = Lab::new(|_, _| {});
    lab.canvas = lab.canvas.with_preset(InputPreset::Auto);
    lab.panel();
    let trackpad = |pos, phase| {
        vec![
            Event::PointerMoved(pos),
            wheel(phase, MouseWheelSource::Trackpad),
        ]
    };
    lab.step(trackpad(outside, Start));
    let v = lab.step(trackpad(inside, Move));
    assert_eq!(v.pan, CanvasPoint::new(12., 9.));
    assert_eq!(v.zoom, 1.);
    let v = lab.step(vec![wheel(Move, MouseWheelSource::Momentum)]);
    assert_eq!(v.pan, CanvasPoint::new(24., 18.));
    lab.step(trackpad(inside, End));
    lab.step(trackpad(inside, Start));
    assert_eq!(lab.step(trackpad(outside, Move)), v);
    lab.step(trackpad(outside, Cancel));
    let v = lab.step(vec![wheel(Move, MouseWheelSource::Wheel)]);
    assert!(v.zoom > 1.);
}

fn touch(id: u64, phase: egui::TouchPhase, pos: Pos2) -> Event {
    Event::Touch {
        device_id: egui::TouchDeviceId(1),
        id: egui::TouchId(id),
        phase,
        pos,
        force: None,
    }
}

#[test]
fn multi_touch_pan_and_pinch_zoom_suppress_single_pointer_drag() {
    let mut graph: Graph = Graph::new();
    let card = graph.add_node(
        Node::new("card", CanvasPoint::new(180.0, 150.0), ())
            .with_fixed_size(CanvasSize::new(140.0, 80.0)),
    );
    let mut store = GraphStore::new(graph);
    let mut canvas = FlowCanvasState::default().with_shader_graph_preset();
    let egui = egui::Context::default();
    fn step(
        egui: &egui::Context,
        canvas: &mut FlowCanvasState,
        store: &mut GraphStore,
        time: f64,
        events: Vec<Event>,
    ) -> Vec<CanvasEvent> {
        let mut result = Vec::new();
        let mut draw = |ui: &mut egui::Ui, _: &GraphStore, ctx: &mut NodeRenderContext<'_>| {
            ui.allocate_exact_size(vec2(140.0, 80.0) * ctx.zoom, Sense::hover());
        };
        let _ = run_frame(egui, raw_frame(time, events), |ui| {
            let mut cb = FlowCanvasCallbacks::new(&mut draw);
            result = canvas.show(ui, store, &mut cb).events;
        });
        result
    }

    step(&egui, &mut canvas, &mut store, 0.0, Vec::new());
    let initial_pos = store.graph().nodes[&card].pos;
    let dev = egui::TouchDeviceId(1);
    let f1 = egui::TouchId(1);
    let f2 = egui::TouchId(2);

    // Finger 1 lands on card (and OS emits primary pointer down -> begins card capture).
    step(
        &egui,
        &mut canvas,
        &mut store,
        0.05,
        vec![
            Event::PointerMoved(pos2(220.0, 180.0)),
            Event::PointerButton {
                pos: pos2(220.0, 180.0),
                button: PointerButton::Primary,
                pressed: true,
                modifiers: Modifiers::NONE,
            },
            Event::Touch {
                device_id: dev,
                id: f1,
                phase: egui::TouchPhase::Start,
                pos: pos2(220.0, 180.0),
                force: None,
            },
        ],
    );

    // Finger 2 lands -> egui activates multi_touch, which cancels the single-finger card capture.
    step(
        &egui,
        &mut canvas,
        &mut store,
        0.08,
        vec![Event::Touch {
            device_id: dev,
            id: f2,
            phase: egui::TouchPhase::Start,
            pos: pos2(300.0, 180.0),
            force: None,
        }],
    );

    // Both fingers spread outward and translate right/down -> pinch zoom + pan, zero card drag.
    let pan_before = canvas.engine.viewport().pan;
    let changes = step(
        &egui,
        &mut canvas,
        &mut store,
        0.12,
        vec![
            Event::Touch {
                device_id: dev,
                id: f1,
                phase: egui::TouchPhase::Move,
                pos: pos2(220.0, 210.0),
                force: None,
            },
            Event::Touch {
                device_id: dev,
                id: f2,
                phase: egui::TouchPhase::Move,
                pos: pos2(380.0, 210.0),
                force: None,
            },
            Event::PointerMoved(pos2(300.0, 210.0)),
        ],
    );

    assert!(
        matches!(changes.as_slice(), [CanvasEvent::ViewportChanged {origin: jellyflow::ChangeOrigin::User, viewport}] if *viewport == canvas.engine.viewport()),
        "{changes:?}"
    );
    assert!(
        canvas.engine.viewport().zoom > 1.5,
        "two-finger spread must zoom in, got {}",
        canvas.engine.viewport().zoom
    );
    assert_ne!(
        canvas.engine.viewport().pan,
        pan_before,
        "two-finger translation must pan the viewport"
    );
    assert_eq!(
        store.graph().nodes[&card].pos,
        initial_pos,
        "multi-touch gesture must cancel any single-finger node drag"
    );

    let zoom = canvas.engine.viewport().zoom;
    let pan_only = step(
        &egui,
        &mut canvas,
        &mut store,
        0.14,
        vec![
            touch(1, egui::TouchPhase::Move, pos2(230., 220.)),
            touch(2, egui::TouchPhase::Move, pos2(390., 220.)),
        ],
    );
    assert_eq!(canvas.engine.viewport().zoom, zoom);
    assert!(matches!(
        pan_only.as_slice(),
        [CanvasEvent::ViewportChanged {
            origin: jellyflow::ChangeOrigin::User,
            ..
        }]
    ));

    // Lift finger 2 while finger 1 moves slightly -> lingering touch must NOT drag the card.
    step(
        &egui,
        &mut canvas,
        &mut store,
        0.15,
        vec![
            Event::Touch {
                device_id: dev,
                id: f2,
                phase: egui::TouchPhase::End,
                pos: pos2(380.0, 200.0),
                force: None,
            },
            Event::Touch {
                device_id: dev,
                id: f1,
                phase: egui::TouchPhase::Move,
                pos: pos2(240.0, 220.0),
                force: None,
            },
            Event::PointerMoved(pos2(240.0, 220.0)),
        ],
    );
    step(
        &egui,
        &mut canvas,
        &mut store,
        0.20,
        vec![
            Event::Touch {
                device_id: dev,
                id: f1,
                phase: egui::TouchPhase::End,
                pos: pos2(240.0, 220.0),
                force: None,
            },
            Event::PointerButton {
                pos: pos2(240.0, 220.0),
                button: PointerButton::Primary,
                pressed: false,
                modifiers: Modifiers::NONE,
            },
        ],
    );
    assert_eq!(
        store.graph().nodes[&card].pos,
        initial_pos,
        "staggered finger lift after multi-touch must not drag the card"
    );
}

#[test]
fn multi_touch_stays_with_one_canvas_until_all_fingers_lift() {
    use egui::TouchPhase::{End, Move, Start};

    let ctx = egui::Context::default();
    let mut canvases = [FlowCanvasState::default(), FlowCanvasState::default()];
    let mut stores = [GraphStore::default(), GraphStore::default()];
    let mut step = |time, events| {
        step_split_canvases(&ctx, &mut canvases, &mut stores, time, events);
        [canvases[0].engine.viewport(), canvases[1].engine.viewport()]
    };
    let left = pos2(100.0, 170.0);
    let right = pos2(410.0, 200.0);
    let initial = step(0.0, vec![]);
    step(
        0.1,
        vec![
            Event::PointerMoved(left),
            button(left, true),
            touch(1, Start, left),
        ],
    );
    step(0.2, vec![touch(2, Start, left + vec2(50.0, 0.0))]);
    let crossed = step(
        0.3,
        vec![
            Event::PointerMoved(right),
            touch(1, Move, right),
            touch(2, Move, right + vec2(120.0, 0.0)),
        ],
    );
    assert!(crossed[0].zoom > initial[0].zoom);
    assert_ne!(crossed[0].pan, initial[0].pan);
    assert_eq!(crossed[1], initial[1]);

    // Dropping back to one finger lets egui recognize a new pinch when the next finger lands.
    step(0.4, vec![touch(2, End, right + vec2(120.0, 0.0))]);
    step(0.5, vec![touch(3, Start, right + vec2(80.0, 0.0))]);
    let resumed = step(0.6, vec![touch(3, Move, right + vec2(55.0, 10.0))]);
    assert_ne!(resumed[0], crossed[0]);
    assert_eq!(resumed[1], initial[1]);

    step(
        0.7,
        vec![
            touch(1, End, right),
            touch(3, End, right),
            button(right, false),
        ],
    );
    step(
        0.8,
        vec![
            Event::PointerMoved(right),
            button(right, true),
            touch(4, Start, right),
        ],
    );
    step(0.9, vec![touch(5, Start, right + vec2(65.0, 0.0))]);
    let new_gesture = step(1.0, vec![touch(5, Move, right + vec2(110.0, 20.0))]);
    assert_eq!(new_gesture[0], resumed[0]);
    assert!(new_gesture[1].zoom > initial[1].zoom);
}

#[test]
fn multi_touch_owners_are_independent_in_each_egui_viewport() {
    use egui::TouchPhase::{Move, Start};

    let ctx = egui::Context::default();
    ctx.set_embed_viewports(false);
    let viewports = [
        egui::ViewportId::ROOT,
        egui::ViewportId::from_hash_of("second viewport"),
    ];
    let mut canvases = [FlowCanvasState::default(), FlowCanvasState::default()];
    let mut stores = [GraphStore::default(), GraphStore::default()];
    let mut step = |index: usize, time, events| {
        let mut raw = raw_frame(time, events);
        raw.viewport_id = viewports[index];
        for viewport in viewports {
            raw.viewports.entry(viewport).or_default();
        }
        run_frame(&ctx, raw, |ui| {
            if index == 0 {
                ctx.show_viewport_deferred(
                    viewports[1],
                    egui::ViewportBuilder::default(),
                    |_, _| {},
                );
            }
            canvases[index].show(
                ui,
                &mut stores[index],
                &mut FlowCanvasCallbacks::new(&mut card),
            );
        });
        canvases[index].engine.viewport()
    };
    let start = pos2(140.0, 150.0);
    for index in 0..2 {
        step(index, 0.0, vec![]);
        step(
            index,
            0.1,
            vec![Event::PointerMoved(start), touch(1, Start, start)],
        );
    }
    for index in 0..2 {
        step(index, 0.2, vec![touch(2, Start, start + vec2(50.0, 0.0))]);
    }
    for index in 0..2 {
        let viewport = step(index, 0.3, vec![touch(2, Move, start + vec2(100.0, 25.0))]);
        assert!(
            viewport.zoom > 1.0,
            "viewport {index} did not own its pinch"
        );
    }
}

#[test]
fn simultaneous_trackpad_scroll_and_zoom_emit_one_user_change() {
    let ctx = egui::Context::default();
    let mut canvas = FlowCanvasState::default().with_preset(jellyflow::InputPreset::Trackpad);
    let mut store = store_with_graph_clipboard();
    step_canvas(&ctx, &mut canvas, &mut store, 0., vec![]);
    let pos = pos2(300., 200.);
    let events = vec![
        Event::PointerMoved(pos),
        Event::Zoom(1.5),
        Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: vec2(4., 3.),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
            modifiers: Modifiers::NONE,
        },
    ];
    run_frame(&ctx, raw_frame(0.1, events), |ui| {
        let delta = ui.input(|i| i.smooth_scroll_delta());
        assert!(delta.length_sq() > 0.);
        let r = canvas.show(ui, &mut store, &mut FlowCanvasCallbacks::new(&mut card));
        assert_eq!(ui.input(|i| i.smooth_scroll_delta()), Vec2::ZERO);
        let v = canvas.engine.viewport();
        assert_eq!(v.zoom, 1.5);
        assert_point(
            pos2(v.pan.x * v.zoom, v.pan.y * v.zoom),
            pos + (delta - pos.to_vec2()) * v.zoom,
        );
        assert!(
            matches!(r.events.as_slice(), [CanvasEvent::ViewportChanged {origin: jellyflow::ChangeOrigin::User, viewport}] if *viewport == v)
        );
    });
}

#[test]
fn move_only_wheel_latches_and_breaks_out_of_hundred_percent() {
    let mut lab = Lab::new(|_, _| {});
    lab.canvas
        .engine
        .set_zoom_detent(Some(jellyflow::ZoomDetent::hundred_percent()));
    lab.canvas
        .engine
        .set_viewport(ViewportTransform::new(CanvasPoint::default(), 0.96).unwrap());
    let mut latched = 0;
    for _ in 0..32 {
        let zoom = lab
            .step(vec![
                Event::PointerMoved(pos2(380., 250.)),
                Event::MouseWheel {
                    unit: MouseWheelUnit::Point,
                    delta: vec2(0., 8.),
                    phase: Move,
                    source: MouseWheelSource::Trackpad,
                    modifiers: Modifiers::CTRL | Modifiers::COMMAND,
                },
            ])
            .zoom;
        if zoom == 1. {
            latched += 1;
        }
        if zoom > 1. {
            break;
        }
    }
    assert!(latched >= 2);
    assert!(lab.canvas.engine.viewport().zoom > 1.);
}

#[test]
fn synthetic_pointer_moves_keep_hover_suppressed_through_precision_scroll() {
    let mut lab = Lab::new(|_, _| {});
    lab.canvas
        .engine
        .set_suppress_hover_during_camera_motion(true);
    let pos = pos2(190., 140.);
    lab.step(vec![Event::PointerMoved(pos)]);
    let hovered = |lab: &Lab| lab.canvas.engine.presentation(&lab.store).hovered_node;
    let id = hovered(&lab).unwrap();
    for phase in [Start, Move, Move] {
        lab.step(vec![
            Event::PointerMoved(pos),
            wheel(phase, MouseWheelSource::Trackpad),
        ]);
        assert_eq!(hovered(&lab), None);
        lab.step(vec![Event::PointerMoved(pos)]);
        assert_eq!(hovered(&lab), None);
    }
    lab.step(vec![wheel(End, MouseWheelSource::Trackpad)]);
    assert_eq!(hovered(&lab), Some(id));
}

#[test]
fn final_scroll_delta_belongs_to_the_stream_before_end() {
    for blocked in [true, false] {
        let mut lab = Lab::new(|_, _| {});
        lab.canvas = lab.canvas.with_preset(InputPreset::Auto);
        lab.panel();
        let inside = pos2(280., 250.);
        let outside = pos2(140., 250.);
        let start = if blocked { inside } else { outside };
        let end = if blocked { outside } else { inside };
        let before = lab.step(vec![
            Event::PointerMoved(start),
            wheel(Start, MouseWheelSource::Trackpad),
        ]);
        let events = vec![
            Event::PointerMoved(end),
            wheel(End, MouseWheelSource::Trackpad),
        ];
        run_frame(&lab.ctx, raw_frame(lab.time + 0.035, events), |ui| {
            // Some backends clear smoothing on End. Supply the trailing sample explicitly.
            ui.input_mut(|i| i.smooth_scroll_delta = vec2(12., 9.));
            lab.canvas
                .show(ui, &mut lab.store, &mut FlowCanvasCallbacks::new(&mut card));
        });
        let after = lab.canvas.engine.viewport();
        assert_eq!(after.zoom, before.zoom);
        if blocked {
            assert_eq!(after, before);
        } else {
            assert!(after.pan.x > before.pan.x);
        }
    }
}
