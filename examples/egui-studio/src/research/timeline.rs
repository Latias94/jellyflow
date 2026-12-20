//! The solved timeline owns milestone, backdrop, heading and navigation geometry.
//! Citation labels follow the arc, even when a milestone is dragged.
use super::*;
use jellyflow::EdgeLabelPlacement;
use jellyflow_layout::{
    LayoutAlgorithm, LayoutRequest, LayoutScope, TimelineAxis, TimelineGeometry, TimelineItemSpec,
    TimelineOptions, TimelinePosition, layout,
};

const ERAS: [&str; 4] = [
    "[2012–2014: Word Vectors]",
    "[2015–2017: Seq2Seq & Attention]",
    "[2018–2021: Self-Supervised Pre-training]",
    "[2022–2025+: Foundation & Reasoning]",
];
const TRACKS: [(&str, Color32); 4] = [
    ("TRACK 1: Representation Foundations", BLUE),
    ("TRACK 2: Architectural Breakthroughs", VIOLET),
    ("TRACK 3: Pre-training & Scale", GREEN),
    ("TRACK 4: Reasoning & Cognitive Synthesis", ORANGE),
];
pub(super) struct Axis {
    geometry: TimelineGeometry,
    stops: Vec<f32>,
    dividers: [f32; 5],
}

impl Axis {
    fn new(geometry: TimelineGeometry, graph: &Document) -> Self {
        // Timeline ticks are leading edges. Navigate to column centers and put
        // dividers halfway through the actual clearance between adjacent cards.
        let ticks: Vec<_> = geometry
            .ticks
            .iter()
            .map(|&(year, x)| {
                let width = graph
                    .nodes
                    .values()
                    .filter(|n| !n.is_container && n.pos.x == x)
                    .map(|n| bounds(n).size.width)
                    .fold(0., f32::max);
                (year, x + width * 0.5)
            })
            .collect();
        let (left, right) = geometry.axis_bounds;
        let year_x = |year: f64| {
            let i = ticks.partition_point(|(t, _)| *t < year);
            if i == 0 {
                return if year < ticks[0].0 { left } else { ticks[0].1 };
            }
            if i == ticks.len() {
                return right;
            }
            let (a, x) = ticks[i - 1];
            let (b, y) = ticks[i];
            x + (y - x) * ((year - a) / (b - a)) as f32
        };
        let stops = (2012..=2025).map(|year| year_x(year as f64)).collect();
        let band = geometry.lanes[0].rect;
        let gap = |year| {
            let i = ticks.partition_point(|(t, _)| *t < year);
            ticks[i - 1].1 + (geometry.ticks[i].1 - geometry.ticks[i - 1].1) * 0.5
        };
        let dividers = [
            band.left(),
            gap(2015.),
            gap(2018.),
            gap(2022.),
            band.right(),
        ];
        Self {
            geometry,
            stops,
            dividers,
        }
    }
}

fn track<const N: usize>(
    g: &mut Document,
    track: usize,
    entries: [(&'static str, &'static str); N],
) -> [NodeId; N] {
    let (title, color) = TRACKS[track];
    let mut backdrop = container(title, color, [0., 0., 1., 1.]);
    backdrop.sibling_order = track as i64;
    let frame = g.add_node(backdrop);
    entries.map(|(name, year)| {
        let featured = year == "2017";
        let (kind, c, w) = if featured {
            ("breakthrough", VIOLET, 194.)
        } else {
            ("milestone", color, 158.)
        };
        let mut node = card(kind, name, year, c, [0., 0., w, 60.]).with_container(frame);
        node.sibling_order = g.nodes.len() as i64;
        g.add_node(node)
    })
}

pub(super) fn build() -> Diagram {
    let mut g = Document::new();
    let [word, glove] = track(&mut g, 0, [("Word2Vec", "2013"), ("GloVe", "2014")]);
    let [seq, attention, transformer] = track(
        &mut g,
        1,
        [
            ("Seq2Seq", "2014"),
            ("Attention", "2015"),
            ("Transformer", "2017"),
        ],
    );
    let [elmo, bert, gpt1, gpt3, instruct] = track(
        &mut g,
        2,
        [
            ("ELMo", "2018"),
            ("BERT", "2018"),
            ("GPT-1", "2018"),
            ("GPT-3", "2020"),
            ("InstructGPT", "2022"),
        ],
    );
    let [chain, tree, models] = track(
        &mut g,
        3,
        [
            ("Chain-of-Thought", "2022"),
            ("Tree of Thoughts", "2023"),
            ("Reasoning Models", "2025"),
        ],
    );
    let items: Vec<_> = g
        .nodes
        .values()
        .filter_map(|n| {
            let lane = g.nodes[&n.container?].sibling_order as usize;
            let year = n.data.detail.parse().expect("milestone year");
            Some(
                TimelineItemSpec::new(n.id, lane, TimelinePosition::Point(year))
                    .with_tie_break(n.sibling_order),
            )
        })
        .collect();
    let scope = LayoutScope::nodes(items.iter().map(|item| item.node));
    let options = TimelineOptions::default()
        .with_axis(TimelineAxis::Horizontal)
        .with_lane_count(TRACKS.len())
        .with_items(items)
        .with_column_gap(56.)
        .with_track_gap(22.)
        .with_lane_gap(14.)
        .with_lane_padding(CanvasSize::new(56., 48.))
        .with_min_lane_breadth(172.);
    let result = layout(
        &g,
        &LayoutRequest::new(LayoutAlgorithm::Timeline(options)).with_scope(scope),
    )
    .expect("dated milestones");
    for n in g.nodes.values_mut().filter(|n| n.is_container) {
        let band = result.timeline_bands()[n.sibling_order as usize].rect;
        n.pos = band.origin;
        n.sizing = jellyflow::NodeSizing::fixed_size(band.size);
    }
    for p in result.nodes {
        g.nodes.get_mut(&p.node).unwrap().pos = p.pos;
    }
    let axis = Axis::new(result.timeline.unwrap(), &g);
    // The label offsets leave the diagonal corridor between tracks clear.
    for (from, to, text, progress, offset) in [
        (word, glove, "", 0.5, 0.),
        (word, seq, "pioneered", 0.42, -14.),
        (glove, attention, "derived from", 0.54, -18.),
        (seq, attention, "", 0.5, 0.),
        (attention, transformer, "", 0.5, 0.),
        (transformer, elmo, "influenced", 0.55, -48.),
        (transformer, gpt1, "inspired", 0.53, 0.),
        (elmo, bert, "", 0.5, 0.),
        (gpt1, gpt3, "", 0.5, 0.),
        (gpt3, instruct, "", 0.5, 0.),
        (gpt3, chain, "", 0.5, 0.),
        (instruct, chain, "", 0.5, 0.),
        (chain, tree, "", 0.5, 0.),
        (tree, models, "", 0.5, 0.),
    ] {
        let mut link = wire(from, to, g.nodes[&from].data.accent);
        if g.nodes[&from].container != g.nodes[&to].container {
            link.route = EdgeRoute::Arc {
                curvature: if to == gpt1 { 0.18 } else { -0.14 },
            };
            link.data = link.data.with_dash(7., 4.).with_label_knockout(5.);
        }
        if (from == word && to == seq)
            || (from == instruct && to == chain)
            || (from == elmo && to == bert)
        {
            link.source_anchor = EdgeAnchor::side(HandlePosition::Bottom);
            link.target_anchor = EdgeAnchor::side(HandlePosition::Top);
        } else if from == gpt3 {
            let ratio = if to == instruct { 0.38 } else { 0.68 };
            link.source_anchor = EdgeAnchor::side_at(HandlePosition::Right, ratio);
        } else if from == transformer && to == gpt1 {
            link.source_anchor = EdgeAnchor::side(HandlePosition::Bottom);
        }
        if !text.is_empty() {
            link = link
                .with_label(text)
                .with_label_placement(EdgeLabelPlacement::AlongPath {
                    progress,
                    normal_offset: offset,
                    tangent_offset: 0.,
                });
        }
        g.add_edge(link);
    }
    let mut d = Diagram::new(g, CanvasProfile::workflow(), render);
    let first = axis.geometry.lanes[0].rect;
    d.timeline = Some(axis);
    d.hud = Some(Hud::Scrubber);
    d.adorn = Some(star);
    d.decoration = Some(CanvasRect::new(
        CanvasPoint::new(first.left(), first.top() - 68.),
        CanvasSize::new(first.size.width, 68.),
    ));
    d.filters = vec![
        ("All Eras", EmphasisMode::None),
        (
            "Breakthrough Lineage",
            EmphasisMode::Custom {
                nodes: [word, seq, attention, transformer, gpt1, gpt3].into(),
                edges: Default::default(),
            },
        ),
        (
            "Reasoning Frontier",
            EmphasisMode::Custom {
                nodes: [gpt3, instruct, chain, tree, models].into(),
                edges: Default::default(),
            },
        ),
    ];
    d
}

pub(super) fn epochs(p: &Painter, axis: &Axis, f: &CanvasPaintContext) {
    if f.layer != CanvasPaintLayer::AboveBackdrop {
        return;
    }
    let z = f.zoom();
    for (i, text) in ERAS.iter().enumerate() {
        let era = CanvasRect::new(
            CanvasPoint::new(axis.dividers[i], axis.geometry.lanes[0].rect.top() - 66.),
            CanvasSize::new(
                axis.dividers[i + 1] - axis.dividers[i],
                axis.geometry.lanes.last().unwrap().rect.bottom()
                    - axis.geometry.lanes[0].rect.top()
                    + 66.,
            ),
        );
        let Some(r) = f.canvas_rect_to_screen(era) else {
            continue;
        };
        if i > 0 {
            p.extend(Shape::dashed_line(
                &[r.min, r.left_bottom()],
                Stroke::new(1.3 * z, SLATE.gamma_multiply(0.6)),
                8. * z,
                5. * z,
            ));
        }
        if i > 0 {
            let pill = Rect::from_center_size(
                r.min + vec2(0., if i == 1 { 90. } else { 154. }) * z,
                vec2(132., 28.) * z,
            );
            p.rect_filled(pill, 40, TRACKS[i].1);
            line(p, pill, "Paradigm Shift", 14. * z, WHITE);
        }
        let top = Rect::from_min_size(r.min, vec2(r.width(), 48. * z)).shrink2(vec2(9. * z, 0.));
        line(p, top, text, 17. * z, INK);
        let tick = vec2(0., 8. * z);
        p.add(Shape::line(
            vec![
                top.left_bottom() - tick,
                top.left_bottom(),
                top.max,
                top.max - tick,
            ],
            Stroke::new(1.5 * z, TRACKS[i].1),
        ));
    }
}

fn render(ui: &mut Ui, nc: &mut NodeRenderContext<'_>, n: &Node<Card>, r: Rect, z: f32) {
    let p = ui.painter();
    let c = n.data.accent;
    if n.is_container {
        p.rect_filled(r, 6, tint(c, 0.075));
        let strip = Rect::from_min_size(r.min, vec2(34. * z, r.height()));
        p.rect_filled(strip, 4, c);
        let (track, name) = n.data.title.split_once(": ").unwrap();
        let text = p.layout_no_wrap(track.into(), FontId::proportional(16. * z), WHITE);
        let origin = strip.center() + vec2(-text.size().y, text.size().x) * 0.5;
        p.add(
            egui::epaint::TextShape::new(origin, text, WHITE)
                .with_angle(-std::f32::consts::FRAC_PI_2),
        );
        let label = Rect::from_min_size(r.min + vec2(48., 9.) * z, vec2(310., 25.) * z);
        line(p, label, name, 17. * z, c);
    } else {
        surface(p, r, z, c, n.kind == "breakthrough");
        let strip = Rect::from_min_size(r.min, vec2(r.width(), 24. * z));
        p.rect_filled(strip, 5, c);
        body(ui, nc, strip, &n.data.detail, 15. * z, WHITE);
        body(
            ui,
            nc,
            r.translate(vec2(0., 12. * z)),
            n.data.title,
            16. * z,
            INK,
        );
    }
}

fn star(_: &Painter, s: &Store, ctx: &NodeAdornmentContext, art: &mut NodeAdornments<'_>) {
    if s.graph().nodes[&ctx.item.id].kind != "breakthrough" {
        return;
    }
    let z = ctx.zoom;
    art.passive(
        NodeLayer::Foreground,
        AdornmentPlacement::top_right(),
        Vec2::splat(40. * z),
        |r| {
            let mut shapes = vec![Shape::circle_filled(r.center(), 19. * z, WHITE)];
            let point = |i| {
                r.center()
                    + Vec2::angled((i as f32 - 2.5) * std::f32::consts::PI / 5.)
                        * z
                        * if i % 2 == 0 { 18. } else { 8.5 }
            };
            for i in (0..10).step_by(2) {
                shapes.push(Shape::convex_polygon(
                    vec![r.center(), point(i - 1), point(i), point(i + 1)],
                    Color32::from_rgb(247, 177, 21),
                    Stroke::NONE,
                ));
            }
            Shape::Vec(shapes)
        },
    );
}

pub(super) fn scrubber(
    ui: &mut Ui,
    r: Rect,
    canvas: &mut FlowCanvasState,
    size: ViewSize,
    axis: &Axis,
) {
    let response = ui.interact(
        r,
        ui.scope_id().with("timeline-scrubber"),
        Sense::click_and_drag(),
    );
    if response.clicked() || response.drag_started() {
        response.request_focus();
    }
    let viewport = canvas.engine.viewport();
    if response.drag_started() {
        canvas.begin_camera_preview();
    }
    let middle = ViewPoint::new(size.width * 0.5, size.height * 0.5);
    let Some(center) = viewport.canvas_point_at_screen(middle) else {
        return;
    };
    let track = r.shrink2(vec2(54_f32.min(r.width() * 0.22), 0.));
    let (start, end) = axis.geometry.axis_bounds;
    let fraction = |x: f32| ((x - start) / (end - start)).clamp(0., 1.);
    let mut t = fraction(center.x);
    let mut target = t;
    let preview = canvas.is_camera_preview_active();
    if (response.clicked() || (preview && (response.dragged() || response.drag_stopped())))
        && let Some(pos) = response.interact_pointer_pos()
    {
        target = ((pos.x - track.left()) / track.width()).clamp(0., 1.);
    }
    if response.has_focus() && !crate::input::ime(ui.ctx()).blocked {
        ui.input_mut(|input| {
            for (key, step) in [(egui::Key::ArrowLeft, -1.), (egui::Key::ArrowRight, 1.)] {
                if input.consume_key(egui::Modifiers::NONE, key) {
                    target = if step < 0. {
                        axis.stops
                            .iter()
                            .rev()
                            .map(|x| fraction(*x))
                            .find(|x| *x < target - 0.0001)
                            .unwrap_or(0.)
                    } else {
                        axis.stops
                            .iter()
                            .map(|x| fraction(*x))
                            .find(|x| *x > target + 0.0001)
                            .unwrap_or(1.)
                    };
                }
            }
        });
    }
    if (t - target).abs() * track.width() > 0.01 {
        t = target;
        let mut next = viewport;
        next.pan.x = middle.x / viewport.zoom - (start + t * (end - start));
        if preview {
            canvas.preview_viewport(next);
        } else {
            canvas.navigate_to(next, None);
        }
        ui.ctx().request_repaint();
    }
    if preview && response.drag_stopped() {
        canvas.commit_camera_preview(None);
    } else if preview && !response.dragged() {
        canvas.cancel_camera_preview(None);
        ui.ctx().request_repaint();
    }
    let p = ui.painter();
    for (x, year) in [(r.left() + 26., "2012"), (r.right() - 26., "2025")] {
        line(
            p,
            Rect::from_center_size(egui::pos2(x, r.center().y), vec2(40., 22.)),
            year,
            13.,
            INK,
        );
    }
    let y = r.center().y;
    p.hline(track.x_range(), y, Stroke::new(4., tint(VIOLET, 0.2)));
    let thumb = egui::pos2(track.left() + t * track.width(), y);
    p.hline(track.left()..=thumb.x, y, Stroke::new(4., VIOLET));
    for &stop in &axis.stops {
        p.circle_filled(
            egui::pos2(track.left() + track.width() * fraction(stop), y),
            3.,
            VIOLET,
        );
    }
    p.circle(
        thumb,
        if response.has_focus() { 9. } else { 7. },
        WHITE,
        Stroke::new(3., VIOLET),
    );
    response.on_hover_cursor(egui::CursorIcon::PointingHand);
}

#[test]
fn milestones_share_solved_ticks_and_only_cards_participate() {
    let d = build();
    let axis = d.timeline.as_ref().unwrap();
    assert_eq!(axis.geometry.lanes.len(), 4);
    assert_eq!(axis.geometry.undated_start, None);
    assert!(axis.stops.windows(2).all(|pair| pair[0] < pair[1]));
    let graph = d.store.graph();
    for n in graph.nodes.values() {
        if let Some(parent) = n.container {
            assert!(bounds(&graph.nodes[&parent]).contains_rect(bounds(n)));
            let year = n.data.detail.parse::<usize>().unwrap();
            assert!((axis.stops[year - 2012] - bounds(n).center().unwrap().x).abs() < 0.01);
        } else {
            assert_eq!(
                bounds(n),
                axis.geometry.lanes[n.sibling_order as usize].rect
            );
        }
    }
    let cards: Vec<_> = graph
        .nodes
        .values()
        .filter(|n| n.data.detail == "2018")
        .map(bounds)
        .collect();
    assert_eq!(cards.len(), 3);
    for (i, rect) in cards.iter().enumerate() {
        assert!(cards[i + 1..].iter().all(|other| !rect.intersects(*other)));
    }
}
