//! Horizontal tracks share one year axis. The epoch grid is a world layer,
//! independent of citation routing and the cards' container membership.
use super::*;
use jellyflow::{
    CanvasEngine, EdgeAnchor, HandlePosition, KeySample, LogicalKey, ViewportTransform,
};
use jellyflow_layout::{
    LayoutAlgorithm, LayoutScope, TimelineAxis, TimelineGeometry, TimelineItemSpec, TimelineLane,
    TimelineOptions, TimelinePosition, TimelineScale,
};

// These are editorial date ranges. The solver owns all world coordinates.
const ERAS: [(i32, &str); 4] = [
    (2012, "[2012–2014]"),
    (2015, "[2015–2017]"),
    (2018, "[2018–2021]"),
    (2022, "[2022–2025+]"),
];
#[derive(Clone)]
pub(super) struct Axis {
    geometry: TimelineGeometry,
    starts: [f32; ERAS.len()],
}
impl Axis {
    fn new(geometry: TimelineGeometry) -> Option<Self> {
        let mut starts = [0.; ERAS.len()];
        for (start, (year, _)) in starts.iter_mut().zip(ERAS) {
            *start = geometry.divider_before_time(f64::from(year))?;
        }
        Some(Self { geometry, starts })
    }
    fn end(&self, i: usize) -> f32 {
        self.starts
            .get(i + 1)
            .copied()
            .unwrap_or(self.geometry.axis_bounds.1)
    }
    pub(super) fn center(&self, i: usize) -> Option<CanvasPoint> {
        let lanes = &self.geometry.lanes;
        let first = self.geometry.time_for_coord(*self.starts.get(i)?)?;
        let last = self.geometry.time_for_coord(self.end(i))?;
        Some(CanvasPoint::new(
            self.geometry.coord_for_time(first.midpoint(last))?,
            (lanes.first()?.rect.top() + lanes.last()?.rect.bottom()) * 0.5,
        ))
    }
    fn camera_era(&self, engine: &CanvasEngine, size: ViewSize) -> Option<usize> {
        let x = engine
            .safe_viewport_rect(size)
            .center()?
            .to_canvas_point(engine.viewport_destination())?
            .x;
        Some(
            self.starts
                .partition_point(|&start| start <= x)
                .saturating_sub(1),
        )
    }
    fn era_viewport(
        &self,
        engine: &CanvasEngine,
        size: ViewSize,
        index: usize,
    ) -> Option<ViewportTransform> {
        let anchor = engine.safe_viewport_rect(size).center()?;
        let mut target = engine.viewport();
        target.pan = CanvasPoint::new(anchor.x / target.zoom, anchor.y / target.zoom)
            - self.center(index)?;
        Some(target)
    }
    pub(super) fn paint(&self, p: &mut Painter<'_>) {
        if p.frame.layer != CanvasPaintLayer::AboveBackdrop {
            return;
        }
        let Some((first, last)) = self.geometry.lanes.first().zip(self.geometry.lanes.last())
        else {
            return;
        };
        let top = first.rect.top();
        let bottom = last.rect.bottom();
        for (i, (_, label)) in ERAS.into_iter().enumerate() {
            let x = self.starts[i];
            let end = self.end(i);
            if i > 0 {
                p.line((x, top - 12.), (x, bottom), tint(MUTED, 130), true);
                let callout = rect(x - 69., top - 12., 138., 26.);
                p.panel(callout, rgb(PURPLE).into(), 13.);
                p.text("Paradigm Shift", callout, 13., 0xffffff);
            }
            p.path(
                &[
                    (x + 8., top - 10.),
                    (x + 8., top - 21.),
                    (end - 8., top - 21.),
                    (end - 8., top - 10.),
                ],
                tint(MUTED, 140),
                false,
                false,
            );
            p.text(label, rect(x, top - 54., end - x, 28.), 18., INK);
        }
    }
}
pub(super) fn build() -> Scene {
    let mut g = Document::new();
    let lanes: Vec<_> = [
        ("Representation Foundations", BLUE),
        ("Architectural Breakthroughs", TEAL),
        ("Pre-training & Scale", PURPLE),
        ("Reasoning & Cognitive Synthesis", ROSE),
    ]
    .into_iter()
    .enumerate()
    .map(|(i, (title, color))| {
        g.add_node(
            Card::new(title, ["T1", "T2", "T3", "T4"][i], color)
                .face(Face::Lane)
                .at(rect(0., 0., 1., 1.)),
        )
    })
    .collect();
    let mut items = Vec::new();
    let mut add = |lane: usize, w: f32, card: Card| {
        let date = card.body.parse().map_or(
            TimelinePosition::Undated { relative_order: 0 },
            TimelinePosition::Point,
        );
        let id = g.add_node(card.at(rect(0., 0., w, 108.)).with_container(lanes[lane]));
        items.push(TimelineItemSpec::new(id, lane, date).with_tie_break(items.len() as i64));
        id
    };
    let milestone = |title, year, color, tags| {
        Card::new(title, year, color)
            .tags(tags)
            .face(Face::Milestone)
    };
    let word = add(
        0,
        122.,
        milestone("Word2Vec", "2013", BLUE, &["Mikolov et al."]),
    );
    let glove = add(
        0,
        126.,
        milestone("GloVe", "2014", BLUE, &["Pennington et al."]),
    );
    let seq = add(
        1,
        170.,
        milestone("Seq2Seq", "2014", BLUE, &["Sutskever et al."]),
    );
    let att = add(
        1,
        140.,
        milestone("Attention", "2015", TEAL, &["Bahdanau et al."]),
    );
    let transformer = add(
        1,
        180.,
        Card::new("Transformer", "2017", PURPLE)
            .face(Face::Breakthrough)
            .tags(&["Vaswani et al."]),
    );
    let elmo = add(
        0,
        128.,
        milestone("ELMo", "2018", PURPLE, &["Peters et al."]),
    );
    let sentence = add(
        0,
        174.,
        milestone("Sentence-BERT", "2019", PURPLE, &["Reimers & Gurevych"]),
    );
    let contrast = add(
        0,
        156.,
        milestone("SimCSE", "2021", PURPLE, &["Gao et al."]),
    );
    let embed = add(0, 152., milestone("E5", "2022", ROSE, &["Wang et al."]));
    let sparse = add(
        1,
        160.,
        milestone("Longformer", "2020", PURPLE, &["Beltagy et al."]),
    );
    let flash = add(
        1,
        160.,
        milestone("FlashAttention", "2022", ROSE, &["Dao et al."]),
    );
    let bert = add(
        2,
        124.,
        milestone("BERT", "2018", PURPLE, &["Devlin et al."]),
    );
    let gpt = add(
        2,
        130.,
        milestone("GPT-1", "2018", PURPLE, &["Radford et al."]),
    );
    let scale = add(
        2,
        132.,
        milestone("GPT-3", "2020", PURPLE, &["Brown et al."]),
    );
    let instruct = add(
        2,
        160.,
        milestone("InstructGPT", "2022", ROSE, &["Ouyang et al."]),
    );
    let chain = add(
        3,
        150.,
        milestone("Chain-of-Thought", "2022", ROSE, &["Wei et al."]),
    );
    let tree = add(
        3,
        144.,
        milestone("Tree of Thoughts", "2023", ROSE, &["Yao et al."]),
    );
    let reasoning = add(
        3,
        152.,
        milestone("Reasoning Models", "2025", ROSE, &["Guo et al."]),
    );
    let scope = LayoutScope::nodes(items.iter().map(|item| item.node));
    let options = TimelineOptions::default()
        .with_axis(TimelineAxis::Horizontal)
        .with_scale(TimelineScale::Compressed)
        .with_lanes(
            lanes
                .iter()
                .map(|&id| TimelineLane::default().with_container(id)),
        )
        .with_items(items)
        .with_lane_padding(CanvasSize::new(54., 44.))
        .with_column_gap(36.)
        .with_lane_gap(16.)
        .with_track_gap(32.);
    let request = LayoutRequest::new(LayoutAlgorithm::Timeline(options)).with_scope(scope);
    let legend =
        "Citation paths    /    Solid   Direct lineage       Dashed   Cross-track influence";
    let mut result = match layout(&g, &request) {
        Ok(result) => result,
        Err(error) => {
            eprintln!("Could not lay out the milestone timeline: {error}");
            return Scene::new(g, legend);
        }
    };
    let axis = result.timeline.take().and_then(Axis::new);
    let mut g = apply_layout(g, result, false);
    for (a, b, label, progress, normal, dashed) in [
        (word, glove, "", 0.5, 0., false),
        (word, seq, "pioneered", 0.30, -4., false),
        (seq, att, "", 0.5, 0., false),
        (att, transformer, "", 0.5, 0., false),
        (glove, elmo, "", 0.5, 0., true),
        (elmo, sentence, "", 0.5, 0., false),
        (sentence, contrast, "", 0.5, 0., false),
        (contrast, embed, "", 0.5, 0., false),
        (transformer, sparse, "", 0.5, 0., true),
        (sparse, flash, "", 0.5, 0., false),
        (transformer, bert, "cited by 12k+", 0.37, 5., true),
        (transformer, gpt, "paradigm shift", 0.60, 12., false),
        (bert, sentence, "derived from", 0.62, 5., true),
        (gpt, scale, "", 0.5, 0., false),
        (scale, instruct, "", 0.5, 0., false),
        (scale, chain, "prompting", 0.68, 4., true),
        (instruct, reasoning, "alignment", 0.6, -5., true),
        (chain, tree, "", 0.5, 0., false),
        (tree, reasoning, "", 0.5, 0., false),
    ] {
        let Some(source) = g.nodes.get(&a) else {
            continue;
        };
        let mut edge = wire(a, b, source.data.color);
        if !label.is_empty() {
            let curvature = match label {
                "paradigm shift" => 0.34,
                "pioneered" | "cited by 12k+" => -0.14,
                "derived from" => 0.14,
                _ => -0.16,
            };
            edge = edge.with_route(EdgeRoute::arc(curvature));
        }
        if [(word, seq), (transformer, bert), (scale, chain)].contains(&(a, b)) {
            // Cross the lane gutter and approach the next card through its top edge.
            edge.source_anchor = EdgeAnchor::side_at(HandlePosition::Bottom, 0.82);
            edge.target_anchor = EdgeAnchor::side_at(HandlePosition::Top, 0.24);
        } else if a == transformer && b == gpt {
            // GPT shares BERT's year. Approach the lower track from the gutter.
            edge.source_anchor = EdgeAnchor::side(HandlePosition::Bottom);
            edge.target_anchor = EdgeAnchor::side(HandlePosition::Left);
        } else if b == reasoning && a == instruct {
            edge.target_anchor = EdgeAnchor::side(HandlePosition::Top);
        }
        edge.data.dashed = dashed;
        if !label.is_empty() {
            edge = edge.with_label(label).with_label_placement(
                EdgeLabelPlacement::along_path(progress).with_normal_offset(normal),
            );
        }
        g.add_edge(edge);
    }
    let mut scene = Scene::new(g, legend);
    scene.filters = vec![
        ("All Eras", vec![]),
        (
            "Breakthrough Lineage",
            vec![word, seq, att, transformer, bert, gpt, scale],
        ),
        (
            "Reasoning Frontier",
            vec![scale, instruct, chain, tree, reasoning],
        ),
    ];
    scene.timeline = axis;
    scene
}

pub(super) const WIDTH: f32 = 544.;
pub(super) fn next(era: Option<usize>, right: bool) -> usize {
    if right {
        era.map_or(0, |i| (i + 1).min(ERAS.len() - 1))
    } else {
        era.map_or(ERAS.len() - 1, |i| i.saturating_sub(1))
    }
}
fn scrub(this: &mut Research, index: usize, window: &mut Window, cx: &mut Context<Research>) {
    let Some(axis) = &this.timeline else { return };
    this.canvas.update(cx, |canvas, cx| {
        let Some(target) = axis.era_viewport(&canvas.engine(), canvas.viewport_size(), index)
        else {
            return;
        };
        if canvas.is_camera_preview_active() || canvas.begin_camera_preview(cx) {
            canvas.preview_viewport(target, window, cx);
        }
    });
    cx.notify();
}

fn finish(this: &mut Research, window: &mut Window, cx: &mut Context<Research>) {
    if this.canvas.read(cx).is_camera_preview_active() {
        this.canvas.update(cx, |canvas, cx| {
            canvas.commit_camera_preview(None, window, cx)
        });
        cx.notify();
    }
}

pub(super) fn step(
    this: &mut Research,
    key: KeySample,
    window: &mut Window,
    cx: &mut Context<Research>,
) -> bool {
    if this.canvas.read(cx).is_camera_preview_active() {
        if key.key == LogicalKey::Escape {
            this.canvas.update(cx, |canvas, cx| {
                canvas.cancel_camera_preview(None, window, cx)
            });
            cx.notify();
        }
        return matches!(
            key.key,
            LogicalKey::Escape | LogicalKey::ArrowLeft | LogicalKey::ArrowRight
        );
    }
    let canvas = this.canvas.read(cx);
    if key.modifiers != Default::default()
        || canvas.has_active_gesture()
        || !matches!(key.key, LogicalKey::ArrowLeft | LogicalKey::ArrowRight)
    {
        return false;
    }
    let Some(axis) = &this.timeline else {
        return false;
    };
    let index = next(
        axis.camera_era(&canvas.engine(), canvas.viewport_size()),
        key.key == LogicalKey::ArrowRight,
    );
    let Some(center) = axis.center(index) else {
        return false;
    };
    this.canvas.update(cx, |canvas, cx| {
        canvas.center_on_with_insets(
            center,
            canvas.viewport().zoom,
            canvas.safe_insets(),
            Some(jellyflow::ViewportTransition::FAST),
            window,
            cx,
        );
    });
    cx.notify();
    true
}
pub(super) fn scrubber(this: &Research, cx: &mut Context<Research>) -> Div {
    use gpui_kit::MouseButton;
    let canvas = this.canvas.read(cx);
    let Some(axis) = &this.timeline else {
        return div();
    };
    let era = axis.camera_era(&canvas.engine(), canvas.viewport_size());
    div()
        .absolute()
        .bottom(px(14.))
        .w_full()
        .flex()
        .justify_center()
        .child(
            div()
                .id("eras")
                .w(px(WIDTH))
                .h(px(48.))
                .flex()
                .items_center()
                .p(px(5.))
                .occlude()
                .bg(rgb(0xffffff))
                .border_1()
                .border_color(tint(INK, 32))
                .shadow_sm()
                .rounded(px(14.))
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| finish(this, window, cx)),
                )
                .on_mouse_up_out(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| finish(this, window, cx)),
                )
                .children(ERAS.iter().enumerate().map(|(i, &(_, name))| {
                    let active = era == Some(i);
                    div()
                        .id(("era", i))
                        .flex_1()
                        .h_full()
                        .flex()
                        .relative()
                        .justify_center()
                        .items_center()
                        .rounded(px(8.))
                        .cursor_pointer()
                        .bg(if active { rgb(PURPLE) } else { rgb(0xffffff) })
                        .text_color(rgb(if active { 0xffffff } else { INK }))
                        .text_size(px(12.))
                        .line_height(px(12.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .font_features(tabular())
                        .hover(move |s| s.bg(rgb(if active { PURPLE } else { 0xf0ecfa })))
                        .child(name)
                        .child(
                            div()
                                .absolute()
                                .bottom_0()
                                .left_0()
                                .right_0()
                                .h(px(3.))
                                .bg(tint(if active { 0xffffff } else { PURPLE }, 95)),
                        )
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, window, cx| {
                                scrub(this, i, window, cx);
                                cx.stop_propagation();
                            }),
                        )
                        .on_mouse_move(cx.listener(
                            move |this, event: &gpui_kit::MouseMoveEvent, window, cx| {
                                if this.canvas.read(cx).is_camera_preview_active()
                                    && event.pressed_button == Some(MouseButton::Left)
                                {
                                    let canvas = this.canvas.read(cx);
                                    if this.timeline.as_ref().is_some_and(|axis| {
                                        axis.camera_era(&canvas.engine(), canvas.viewport_size())
                                            != Some(i)
                                    }) {
                                        scrub(this, i, window, cx);
                                    }
                                }
                            },
                        ))
                })),
        )
}

#[test]
fn scrub_coalesces_history_and_escape_preserves_prior_stop() {
    let axis = build().timeline.unwrap();
    let size = ViewSize::new(780., 460.);
    for commit in [true, false] {
        let mut engine = CanvasEngine::new(GenealogyTimeline.profile());
        let prior = engine.viewport();
        engine.center_on(size, axis.center(1).unwrap(), 1.25, None);
        let start = engine.viewport();
        assert_eq!(axis.camera_era(&engine, size), Some(1));
        assert!(engine.begin_camera_preview());
        for i in 0..40 {
            engine.preview_viewport(axis.era_viewport(&engine, size, i % 4).unwrap());
            assert_eq!(axis.camera_era(&engine, size), Some(i % 4));
        }
        let end = engine.viewport();
        if commit {
            engine.commit_camera_preview(None);
            assert_eq!(engine.viewport(), end);
            engine.navigate_back(None);
        } else {
            engine.cancel_camera_preview(None);
        }
        assert!(!engine.is_camera_preview_active());
        assert_eq!(engine.viewport(), start);
        engine.navigate_back(None);
        assert_eq!(engine.viewport(), prior);
        assert!(!engine.can_navigate_back());
        assert!(!engine.wake_demand().needs_tick());
    }
}

#[test]
fn solved_lanes_ticks_and_era_guides_contain_disjoint_milestones() {
    let Scene {
        graph, timeline, ..
    } = build();
    let axis = timeline.unwrap();
    let geometry = &axis.geometry;
    assert_eq!(geometry.axis, TimelineAxis::Horizontal);
    assert_eq!(geometry.lanes.len(), 4);
    assert!(geometry.undated_start.is_none());
    let cards: Vec<_> = graph.nodes.values().filter(|n| !n.is_container).collect();
    assert_eq!(cards.len(), 18);
    for (i, card) in cards.iter().enumerate() {
        let band = bounds(&graph.nodes[&card.container.unwrap()]);
        assert!(geometry.lanes.iter().any(|lane| lane.rect == band));
        let r = bounds(card);
        assert!(r.left() >= band.left() && r.right() <= band.right());
        assert!(r.top() >= band.top() + 30. && r.bottom() <= band.bottom() - 30.);
        let year = card.data.body.parse::<f64>().unwrap();
        assert!(geometry.ticks.contains(&(year, r.left())));
        let era = ERAS.partition_point(|&(start, _)| f64::from(start) <= year) - 1;
        assert!(r.left() >= axis.starts[era] && r.right() <= axis.end(era));
        for other in &cards[..i] {
            let s = bounds(other);
            assert!(
                r.right() <= s.left()
                    || s.right() <= r.left()
                    || r.bottom() <= s.top()
                    || s.bottom() <= r.top()
            );
        }
    }
}
