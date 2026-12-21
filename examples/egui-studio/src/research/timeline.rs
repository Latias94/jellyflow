//! The solved timeline owns milestone, backdrop, heading and navigation geometry.
//! Citation labels follow the arc, even when a milestone is dragged.
use super::*;
use jellyflow::EdgeLabelPlacement;
use jellyflow_layout::{
    LayoutAlgorithm, LayoutRequest, LayoutScope, TimelineAxis, TimelineGeometry, TimelineItemSpec,
    TimelineLane, TimelineOptions, TimelinePosition, layout,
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

fn track<const N: usize>(
    g: &mut Document,
    track: usize,
    entries: [(&'static str, &'static str); N],
) -> (NodeId, [NodeId; N]) {
    let (title, color) = TRACKS[track];
    let mut backdrop = container(title, color, [0., 0., 1., 1.]);
    backdrop.sibling_order = track as i64;
    let frame = g.add_node(backdrop);
    let cards = entries.map(|(name, year)| {
        let featured = year == "2017";
        let (kind, c, w) = if featured {
            ("breakthrough", VIOLET, 194.)
        } else {
            ("milestone", color, 158.)
        };
        let mut node = card(kind, name, year, c, [0., 0., w, 60.]).with_container(frame);
        node.sibling_order = g.nodes.len() as i64;
        g.add_node(node)
    });
    (frame, cards)
}

pub(super) fn build() -> Diagram {
    let mut g = Document::new();
    let (first, [word, glove]) = track(&mut g, 0, [("Word2Vec", "2013"), ("GloVe", "2014")]);
    let (second, [seq, attention, transformer]) = track(
        &mut g,
        1,
        [
            ("Seq2Seq", "2014"),
            ("Attention", "2015"),
            ("Transformer", "2017"),
        ],
    );
    let (third, [elmo, bert, gpt1, gpt3, instruct]) = track(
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
    let (fourth, [chain, tree, models]) = track(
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
            let lane = g.nodes.get(&n.container?)?.sibling_order as usize;
            let year = n.data.detail.parse().ok()?;
            Some(
                TimelineItemSpec::new(n.id, lane, TimelinePosition::Point(year))
                    .with_tie_break(n.sibling_order),
            )
        })
        .collect();
    let scope = LayoutScope::nodes(items.iter().map(|item| item.node));
    let options = TimelineOptions::default()
        .with_axis(TimelineAxis::Horizontal)
        .with_lanes(
            [first, second, third, fourth].map(|id| TimelineLane::default().with_container(id)),
        )
        .with_items(items)
        .with_column_gap(56.)
        .with_track_gap(22.)
        .with_lane_gap(14.)
        .with_lane_padding(CanvasSize::new(56., 48.))
        .with_min_lane_breadth(172.);
    let result = match layout(
        &g,
        &LayoutRequest::new(LayoutAlgorithm::Timeline(options)).with_scope(scope),
    ) {
        Ok(result) => result,
        Err(error) => {
            eprintln!("Could not lay out the research timeline: {error}");
            return Diagram::new(g, CanvasProfile::workflow(), render);
        }
    };
    for placed in result.nodes {
        if let Some(node) = g.nodes.get_mut(&placed.node) {
            node.pos = placed.pos;
            if result.solved_containers.contains(&node.id) {
                node.sizing = jellyflow::NodeSizing::fixed_size(placed.size);
            }
        }
    }
    let axis = result.timeline;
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
        let Some((source, target)) = g.nodes.get(&from).zip(g.nodes.get(&to)) else {
            continue;
        };
        let mut link = wire(from, to, source.data.accent);
        if source.container != target.container {
            link.route = EdgeRoute::arc(-0.14);
            link.data = link.data.with_dash(7., 4.).with_label_knockout(5.);
        }
        if (from == word && to == seq)
            || (from == instruct && to == chain)
            || (from == elmo && to == bert)
        {
            link.source_anchor = EdgeAnchor::side(HandlePosition::Bottom);
            link.target_anchor = EdgeAnchor::side(HandlePosition::Top);
        } else if from == glove && to == attention {
            link.source_anchor = EdgeAnchor::side(HandlePosition::Bottom);
            // Keep the cross-track arrow clear of the Seq2Seq arrow at mid-height.
            link.target_anchor = EdgeAnchor::side_at(HandlePosition::Left, 0.25);
            link.route = EdgeRoute::arc(0.22);
        } else if to == gpt1 || (from == gpt3 && to == chain) {
            link.source_anchor = EdgeAnchor::side(HandlePosition::Bottom);
            link.route = EdgeRoute::arc(if to == chain { 0.28 } else { 0.22 });
        } else if from == transformer && to == elmo {
            link.target_anchor = EdgeAnchor::side(HandlePosition::Top);
            link.route = EdgeRoute::arc(-0.10);
        } else if from == gpt3 && to == instruct {
            link.source_anchor = EdgeAnchor::side_at(HandlePosition::Right, 0.38);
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
    if let Some(first) = axis
        .as_ref()
        .and_then(|axis| axis.lanes.first())
        .map(|lane| lane.rect)
    {
        d.hud = Some(Hud::Scrubber);
        d.decoration = Some(CanvasRect::new(
            CanvasPoint::new(first.left(), first.top() - 68.),
            CanvasSize::new(first.size.width, 68.),
        ));
    }
    d.timeline = axis;
    d.adorn = Some(star);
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

pub(super) fn epochs(p: &Painter, axis: &TimelineGeometry, f: &CanvasPaintContext) {
    if f.layer != CanvasPaintLayer::AboveBackdrop {
        return;
    }
    let z = f.zoom();
    let Some((first_lane, last_lane)) = axis.lanes.first().zip(axis.lanes.last()) else {
        return;
    };
    let (first, last) = (first_lane.rect, last_lane.rect);
    let dividers = [2012., 2015., 2018., 2022., 2026.].map(|year| axis.divider_before_time(year));
    for (i, (text, span)) in ERAS.iter().zip(dividers.windows(2)).enumerate() {
        let [Some(left), Some(right)] = span else {
            continue;
        };
        let era = CanvasRect::new(
            CanvasPoint::new(*left, first.top() - 66.),
            CanvasSize::new(right - left, last.bottom() - first.top() + 66.),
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
        let radius = 6;
        p.rect_filled(r, radius, tint(c, 0.075));
        let strip = Rect::from_min_size(r.min, vec2(34. * z, r.height()));
        p.rect_filled(
            strip,
            egui::CornerRadius {
                nw: radius,
                sw: radius,
                ne: 0,
                se: 0,
            },
            c,
        );
        let (track, name) = n
            .data
            .title
            .split_once(": ")
            .unwrap_or(("Track", n.data.title));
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
        let radius = (10. * z) as u8;
        p.rect_filled(
            strip,
            egui::CornerRadius {
                nw: radius,
                ne: radius,
                sw: 0,
                se: 0,
            },
            c,
        );
        body(ui, nc, strip, &n.data.detail, 15. * z, WHITE);
        selectable_line(
            ui,
            nc,
            r.translate(vec2(0., 12. * z)).shrink2(vec2(8. * z, 0.)),
            n.data.title,
            16. * z,
            INK,
        );
    }
}

fn star(_: &Painter, s: &Store, ctx: &NodeAdornmentContext, art: &mut NodeAdornments<'_>) {
    if !s
        .graph()
        .nodes
        .get(&ctx.item.id)
        .is_some_and(|node| node.kind == "breakthrough")
    {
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
    axis: &TimelineGeometry,
) {
    let response = ui.interact(
        r,
        ui.scope_id().with("timeline-scrubber"),
        Sense::click_and_drag(),
    );
    if response.clicked() || response.drag_started() {
        response.request_focus();
    }
    if response.drag_started() {
        canvas.begin_camera_preview();
    }
    let preview = canvas.is_camera_preview_active();
    let viewport = if preview {
        canvas.engine.viewport()
    } else {
        canvas.engine.viewport_destination()
    };
    let middle = ViewPoint::new(size.width * 0.5, size.height * 0.5);
    let Some(center) = viewport.canvas_point_at_screen(middle) else {
        return;
    };
    let track = r.shrink2(vec2(54_f32.min(r.width() * 0.22), 0.));
    let (start, end) = axis.axis_bounds;
    let fraction = |x: f32| ((x - start) / (end - start)).clamp(0., 1.);
    let stops = || (2012..=2025).filter_map(|year| axis.coord_for_time(f64::from(year)));
    let t = fraction(center.x);
    let mut target = t;
    if (response.clicked() || (preview && (response.dragged() || response.drag_stopped())))
        && let Some(pos) = response.interact_pointer_pos()
    {
        target = ((pos.x - track.left()) / track.width()).clamp(0., 1.);
    }
    if response.has_focus() && !jellyflow_egui::ime_state(ui.ctx()).blocked {
        ui.input_mut(|input| {
            if input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowLeft) {
                target = stops()
                    .rev()
                    .map(fraction)
                    .find(|x| *x < target - 0.0001)
                    .unwrap_or(0.);
            }
            if input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowRight) {
                target = stops()
                    .map(fraction)
                    .find(|x| *x > target + 0.0001)
                    .unwrap_or(1.);
            }
        });
    }
    if (t - target).abs() * track.width() > 0.01 {
        let mut next = viewport;
        next.pan.x = middle.x / viewport.zoom - (start + target * (end - start));
        if preview {
            canvas.preview_viewport(next);
        } else {
            canvas.navigate_to(next, Some(ViewportTransition::FAST));
        }
    }
    if preview && response.drag_stopped() {
        canvas.commit_camera_preview(None);
    } else if preview && !response.dragged() {
        canvas.cancel_camera_preview(None);
    }
    let center = canvas
        .engine
        .viewport()
        .canvas_point_at_screen(middle)
        .unwrap_or(center);
    let t = fraction(center.x);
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
    for stop in stops() {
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
    if (response.hovered() || response.dragged() || response.has_focus())
        && let Some(year) = axis.time_for_coord(center.x)
    {
        let pill = Rect::from_center_size(thumb - vec2(0., 23.), vec2(44., 18.));
        badge(p, pill, 1., &format!("{year:.0}"), VIOLET);
    }
    if response.dragged() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
    } else {
        response.on_hover_cursor(egui::CursorIcon::PointingHand);
    }
}

#[test]
fn milestones_share_solved_ticks_and_only_cards_participate() {
    let d = build();
    let axis = d.timeline.as_ref().unwrap();
    assert_eq!(axis.lanes.len(), 4);
    assert_eq!(axis.undated_start, None);
    let graph = d.store.graph();
    for n in graph.nodes.values() {
        if let Some(parent) = n.container {
            assert!(bounds(&graph.nodes[&parent]).contains_rect(bounds(n)));
            let year = n.data.detail.parse::<f64>().unwrap();
            let coord = axis.coord_for_time(year).unwrap();
            assert!((coord - bounds(n).left()).abs() < 0.01);
            assert!((axis.time_for_coord(coord).unwrap() - year).abs() < 1e-6);
        } else {
            assert_eq!(bounds(n), axis.lanes[n.sibling_order as usize].rect);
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

#[test]
fn cross_track_arcs_enter_the_target_border_from_outside() {
    let d = build();
    let graph = d.store.graph();
    let mut view = jellyflow::CanvasView::default();
    view.sync_graph(&d.store);
    for edge in graph
        .edges
        .values()
        .filter(|edge| matches!(edge.route, EdgeRoute::Arc { .. }))
    {
        let route = view.resolve_edge_route(&d.store, edge.id).unwrap();
        let tangent = route.path.target_tangent().unwrap();
        let (normal, across) = match route.endpoints.target.position {
            HandlePosition::Left => (tangent.x, tangent.y),
            HandlePosition::Top => (tangent.y, tangent.x),
            side => panic!("Unexpected timeline target side {side:?}"),
        };
        let angle = across.abs().atan2(normal).to_degrees();
        assert!(
            angle < 50.,
            "{} → {} enters at {angle:.1}° from the normal",
            graph.nodes[&edge.source].data.title,
            graph.nodes[&edge.target].data.title,
        );
    }
}
