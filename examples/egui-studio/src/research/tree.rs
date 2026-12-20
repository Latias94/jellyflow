//! A branch hierarchy owns the reading order. Excerpts have no authored edges.
use super::*;
use jellyflow::{BranchAttachment, BranchConnectorStyle, BranchLayoutMode, BranchSide};
use jellyflow_egui::{RevealOptions, RevealRestore};
use jellyflow_layout::{
    LayoutAlgorithm, LayoutApplyOptions, LayoutGeometry, LayoutRequest, LayoutScratch, TreeMode,
    layout,
};
use jellyflow_mindmap::{MindmapCommand, MindmapPolicy, plan_mindmap_command};

const CHAPTER: &str = "Chapter 4: Memory Architecture & Systems";
const REPORT_WIDTH: f32 = 392.;
const REPORT_MIN_HEIGHT: f32 = 138.;
const REPORT: &str = "p. 108: Sperling's Partial Report Paradigm";
const THEMES: [(&str, Color32); 4] = [
    ("1. Sensory Memory", BLUE),
    ("2. Working Memory", ORANGE),
    ("3. Long-Term Memory", VIOLET),
    ("4. Retrieval & Forgetting", GREEN),
];

pub(super) fn build() -> Diagram {
    let mut g = Document::new();
    let root = g.add_node(card("chapter", CHAPTER, "", BLUE, [0., 0., 284., 150.]));
    let themes = THEMES.map(|(title, c)| {
        let order = g.nodes.len() as i64;
        g.add_node(
            card("theme", title, "", c, [0., 0., 222., 62.])
                .with_branch_parent(root, order)
                .with_branch_side(BranchSide::Right),
        )
    });
    let excerpts = [
        (
            0,
            "Iconic traces fade rapidly",
            REPORT,
            "A tone cues one row after the flash. The other rows fade within a second.",
            &["Experiment", "Core Model"],
        ),
        (
            1,
            "Rehearsal sustains sound",
            "p. 115: Articulatory Suppression Effect",
            "Repeating a syllable blocks rehearsal.",
            &["Experiment", "Core Model"],
        ),
        (
            1,
            "Chunks reduce load",
            "p. 118: Chunking Capacity",
            "Group familiar items into one unit.",
            &["Definition", "Review"],
        ),
        (
            2,
            "Concepts share links",
            "p. 128: Semantic Memory Network",
            "Activation spreads to related concepts.",
            &["Core Model", "Definition"],
        ),
        (
            2,
            "Traces become stable",
            "p. 132: Hippocampal Consolidation",
            "Replay helps stabilize new associations.",
            &["Core Model", "Definition"],
        ),
        (
            3,
            "Recall depends on cues",
            "p. 141: Encoding Specificity",
            "Reinstate the context to improve recall.",
            &["Definition", "Review"],
        ),
    ];
    for (i, (theme, claim, title, detail, tags)) in excerpts.into_iter().enumerate() {
        let c = THEMES[theme].1;
        let parent = g.add_node(
            card("claim", claim, "", c, [0., 0., 216., 44.])
                .with_branch_parent(themes[theme], i as i64)
                .with_branch_connector(
                    BranchConnectorStyle::new()
                        .with_attachment(BranchAttachment::bottom_underline(2)),
                ),
        );
        let mut excerpt = card(
            if title == REPORT { "report" } else { "excerpt" },
            title,
            detail,
            c,
            [0., 0., 330., 92.],
        );
        if title == REPORT {
            excerpt.sizing = jellyflow::NodeSizing::fixed_width(REPORT_WIDTH);
        }
        excerpt.data.tags = tags;
        g.add_node(excerpt.with_branch_parent(parent, 0).with_branch_connector(
            BranchConnectorStyle::new().with_attachment(BranchAttachment::SideCenter),
        ));
    }
    let mut profile = CanvasProfile::mindmap_derived();
    profile.drop.orientation = BranchLayoutMode::Right;
    profile.scene.keep_selected_full_lod = true;
    profile.scene.lod_hysteresis = 0.04;
    let mut d = Diagram::new(g, profile, render);
    d.canvas.appearance.theme.background = Color32::from_rgb(252, 249, 241);
    d.canvas.appearance.theme.grid = Color32::from_rgb(232, 225, 210);
    d.adorn = Some(fold_button);
    d.excerpt = Some(Excerpt::default());
    reflow(&mut d);
    d.store.clear_history();
    d
}

#[derive(Default)]
pub(super) struct Excerpt {
    target: Option<NodeId>,
    draft: String,
    heights: std::collections::BTreeMap<NodeId, f32>,
    fit_after_edit: bool,
}

fn reflow(d: &mut Diagram) {
    let mut geometry = LayoutGeometry::sizes_from_view(d.canvas.engine.view());
    for n in d
        .store
        .graph()
        .nodes
        .values()
        .filter(|n| n.kind == "report")
    {
        geometry
            .node_sizes
            .entry(n.id)
            .or_insert(CanvasSize::new(REPORT_WIDTH, REPORT_MIN_HEIGHT));
    }
    let mut request = LayoutRequest::tree(TreeMode::Right);
    if let LayoutAlgorithm::Tree(t) = &mut request.algorithm {
        t.node_gap = 18.;
        t.rank_gap = 56.;
    }
    let changes = layout(&d.store, &request.with_geometry(geometry))
        .unwrap()
        .into_changes(&d.store, &LayoutApplyOptions::geometry());
    d.store.apply_changes(&changes).unwrap();
    d.canvas.engine.sync(&d.store);
}

pub(super) fn report_height(p: &Painter, detail: &str, z: f32) -> f32 {
    let text = p.layout(
        detail.into(),
        FontId::proportional(14. * z),
        SLATE,
        232. * z,
    );
    (text.size().y + 76. * z).max(REPORT_MIN_HEIGHT * z)
}

pub(super) fn edit_button(ui: &mut Ui, nc: &mut NodeRenderContext<'_>, r: Rect) -> bool {
    let rect = Rect::from_min_size(
        r.right_top() + vec2(-62., 7.) * nc.zoom,
        vec2(50., 23.) * nc.zoom,
    );
    let response = ui.interact(rect, ui.scope_id().with(nc.id()), Sense::click());
    nc.nodrag_response(&response);
    badge(
        ui.painter(),
        rect,
        nc.zoom,
        "Edit",
        if response.hovered() { INK } else { BLUE },
    );
    response.clicked()
}

pub(super) fn update(d: &mut Diagram, ctx: &egui::Context, edit: Option<NodeId>) {
    let excerpt = d.excerpt.as_mut().unwrap();
    if let Some(id) = edit
        && let Some(node) = d.store.graph().nodes.get(&id)
    {
        excerpt.target = Some(id);
        excerpt.draft.clone_from(&node.data.detail);
    }
    if excerpt
        .target
        .is_some_and(|id| !d.store.graph().nodes.contains_key(&id))
    {
        excerpt.target = None;
        excerpt.draft.clear();
    }
    if let Some(id) = excerpt.target {
        let mut open = true;
        let mut save = false;
        egui::Window::new("Edit Sperling excerpt")
            .open(&mut open)
            .collapsible(false)
            .show(ctx, |ui| {
                let draft = &mut excerpt.draft;
                ui.add(
                    egui::TextEdit::multiline(draft)
                        .desired_width(350.)
                        .desired_rows(6),
                );
                save = ui
                    .add_enabled(!draft.trim().is_empty(), egui::Button::new("Save excerpt"))
                    .clicked();
            });
        if save
            || !open
            || ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
        {
            excerpt.target = None;
            let text = std::mem::take(&mut excerpt.draft);
            if save {
                d.store
                    .update_node_data(id, |card| card.detail = text)
                    .unwrap();
                excerpt.fit_after_edit = true;
            }
            ctx.request_repaint();
        }
    }
    // Fit once after saving. Font rounding during manual zoom can also
    // change the measured height and must never pull the camera back to Fit.
    else if std::mem::take(&mut excerpt.fit_after_edit) {
        d.fit = true;
        ctx.request_discard("Fit edited excerpt");
    }
    // Only resting full-detail passes publish a new canonical height.
    let nodes = &d.store.graph().nodes;
    excerpt.heights.retain(|id, _| nodes.contains_key(id));
    let mut needs_layout = false;
    for n in nodes.values().filter(|n| n.kind == "report") {
        let height = excerpt.heights.entry(n.id).or_insert(REPORT_MIN_HEIGHT);
        if let Some(size) = d.canvas.engine.view().node_size(n.id)
            && (size.height - *height).abs() > 2.
        {
            *height = size.height;
            // A detached duplicate has no siblings to reflow.
            needs_layout |= n.branch_parent.is_some();
        }
    }
    if needs_layout {
        reflow(d);
        ctx.request_discard("Reflow measured excerpt");
    }
}

#[test]
fn undoing_a_duplicate_closes_its_report_editor() {
    let mut d = build();
    let original = d
        .store
        .graph()
        .nodes
        .values()
        .find(|n| n.kind == "report")
        .unwrap()
        .id;
    let (copies, _) = d
        .store
        .duplicate_nodes([original], CanvasPoint::new(450., 0.))
        .unwrap();
    let ctx = egui::Context::default();
    let frame = |d: &mut Diagram, edit| {
        ctx.run_ui(Default::default(), |ui| update(d, ui.ctx(), edit))
            .textures_delta
            .clear();
    };
    frame(&mut d, Some(copies[0]));
    assert_eq!(d.excerpt.as_ref().unwrap().target, Some(copies[0]));
    assert!(d.store.undo());
    frame(&mut d, None);
    let editor = d.excerpt.as_ref().unwrap();
    assert!(editor.target.is_none() && editor.draft.is_empty());
    assert!(d.store.can_redo());
}

fn render(ui: &mut Ui, nc: &mut NodeRenderContext<'_>, n: &Node<Card>, r: Rect, z: f32) {
    let p = &ui.painter().clone();
    let c = n.data.accent;
    let area = |x, y, w, h| Rect::from_min_size(r.min + vec2(x, y) * z, vec2(w, h) * z);
    match n.kind.as_str() {
        "chapter" => {
            surface(p, r, z, c, true);
            let cover = area(14., 14., 52., 62.);
            p.rect_filled(cover, 4, c);
            p.vline(
                cover.left() + 7. * z,
                cover.y_range(),
                Stroke::new(z, tint(c, 0.5)),
            );
            line(p, cover, "04", 23. * z, WHITE);
            body(
                ui,
                nc,
                area(74., 13., 194., 28.),
                "Memory Architecture",
                18. * z,
                INK,
            );
            body(ui, nc, area(74., 43., 194., 26.), "& Systems", 18. * z, INK);
            body(
                ui,
                nc,
                area(10., 88., 264., 22.),
                "• Compare stores and their limits",
                15. * z,
                SLATE,
            );
            body(
                ui,
                nc,
                area(10., 112., 264., 22.),
                "• Explain when retrieval fails",
                15. * z,
                SLATE,
            );
        }
        "claim" | "theme" => {
            if n.kind == "claim" {
                p.line_segment([r.left_bottom(), r.right_bottom()], Stroke::new(1.6 * z, c));
            } else {
                p.rect_filled(r, (31. * z) as u8, tint(c, 0.16));
            }
            body(
                ui,
                nc,
                r.shrink2(vec2(14. * z, 0.)),
                n.data.title,
                16. * z,
                INK,
            );
        }
        _ => {
            surface(p, r, z, c, false);
            let report = n.kind == "report";
            body(ui, nc, area(10., 8., 310., 22.), n.data.title, 16. * z, INK);
            let (w, tag_x) = if report { (232., 17.) } else { (310., 64.) };
            body(
                ui,
                nc,
                area(10., 34., w, r.height() / z - 72.),
                &n.data.detail,
                14. * z,
                SLATE,
            );
            if report {
                for (i, letter) in "KZRTNQSPVHXG".chars().enumerate() {
                    let cell = area(
                        256. + (i % 4) as f32 * 30.,
                        r.height() / z * 0.5 - 27. + (i / 4) as f32 * 25.,
                        27.,
                        22.,
                    );
                    p.rect_filled(cell, 3, if i / 4 == 1 { c } else { tint(c, 0.1) });
                    line(
                        p,
                        cell,
                        &letter.to_string(),
                        15. * z,
                        if i / 4 == 1 { WHITE } else { INK },
                    );
                }
            }
            for (i, tag) in n.data.tags.iter().enumerate() {
                badge(
                    p,
                    area(tag_x + i as f32 * 104., r.height() / z - 30., 98., 21.),
                    z,
                    tag,
                    c,
                );
            }
        }
    }
}

pub(super) const FOLD: u32 = 1;
fn fold_button(_: &Painter, s: &Store, ctx: &NodeAdornmentContext, art: &mut NodeAdornments<'_>) {
    if !ctx.item.has_branch_children || !ctx.item.accepts_canonical_measurement() {
        return;
    }
    let c = s.graph().nodes[&ctx.item.id].data.accent;
    let side = (24. * ctx.zoom).max(22.);
    art.interactive(
        FOLD,
        AdornmentPlacement::right_center(),
        Vec2::splat(side),
        |r| {
            let center = r.center();
            let stroke = Stroke::new(1.6, c);
            let mut shapes = vec![
                Shape::circle_filled(center, side * 0.45, WHITE),
                Shape::circle_stroke(center, side * 0.45, Stroke::new(1.2, c)),
            ];
            for v in [vec2(1., 0.), vec2(0., 1.)]
                .into_iter()
                .take(if ctx.item.collapsed { 2 } else { 1 })
            {
                let arm = v * side * 0.22;
                shapes.push(Shape::line_segment([center - arm, center + arm], stroke));
            }
            Shape::Vec(shapes)
        },
    );
}

pub(super) struct Review {
    pub open: bool,
    restore: Option<RevealRestore>,
}

impl Default for Review {
    fn default() -> Self {
        Self {
            open: true,
            restore: None,
        }
    }
}

impl Review {
    pub(super) fn fold(&mut self, d: &mut Diagram, node: NodeId) {
        // A reveal can temporarily override a persisted fold. Clicking minus in
        // that state simply ends the override, leaving the document folded.
        if d.canvas.engine.set_view_collapsed(&d.store, node, None) {
            return;
        }
        let mut policy = MindmapPolicy::default();
        policy.default_layout = BranchLayoutMode::Right;
        policy.spacing.nodesep = 18.;
        policy.spacing.ranksep = 56.;
        if let Ok(plan) = plan_mindmap_command(
            &d.store,
            &policy,
            &LayoutGeometry::default(),
            &mut LayoutScratch::default(),
            &MindmapCommand::ToggleFold { node },
        ) {
            // Leave room for a temporary outline reveal without shifting or
            // overlapping neighboring branches. Only persist the fold itself.
            let folds: Vec<_> = plan
                .changes
                .into_iter()
                .filter(|change| matches!(change, jellyflow::GraphChange::SetCollapsed { .. }))
                .collect();
            d.store.apply_changes(&folds).unwrap();
        }
    }

    pub(super) fn reveal(&mut self, d: &mut Diagram, id: NodeId) {
        if let Some(plan) = d
            .canvas
            .reveal_node(&d.store, id, RevealOptions::default(), None)
        {
            if let Some(previous) = &mut self.restore {
                previous.unfolded_ancestors.extend(plan.unfolded_ancestors);
            } else {
                self.restore = Some(plan.restore);
            }
            d.canvas.select_node(&d.store, Some(id));
        }
    }

    pub(super) fn show(&mut self, ui: &mut Ui, d: &mut Diagram) {
        if !d.canvas.engine.has_active_gesture()
            && !d.canvas.has_text_selection(ui.ctx())
            && d.excerpt.as_ref().is_none_or(|e| e.target.is_none())
            && self.restore.is_some()
            && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
            && let Some(restore) = self.restore.take()
        {
            d.canvas.restore_reveal(&d.store, &restore, None);
        }
        if !self.open || ui.available_width() < 550. {
            return;
        }
        egui::Panel::right("chapter-review")
            .default_size(200.)
            .resizable(false)
            .show(ui, |ui| {
                ui.add_space(10.);
                ui.heading("Outline & Review");
                ui.small("Select a topic · Esc to return");
                ui.separator();
                egui::ScrollArea::vertical().show(ui, |ui| {
                    let mut clicked = None;
                    let mut rows: Vec<_> = d.store.graph().nodes.values().collect();
                    rows.sort_by_key(|n| n.sibling_order);
                    for theme in rows.iter().filter(|n| n.kind == "theme") {
                        ui.add_space(9.);
                        if ui
                            .selectable_label(
                                false,
                                RichText::new(theme.data.title)
                                    .color(theme.data.accent)
                                    .strong(),
                            )
                            .clicked()
                        {
                            clicked = Some(theme.id);
                        }
                        for claim in rows.iter().filter(|n| n.branch_parent == Some(theme.id)) {
                            for excerpt in rows.iter().filter(|n| n.branch_parent == Some(claim.id))
                            {
                                let selected = d
                                    .canvas
                                    .engine
                                    .view()
                                    .selection()
                                    .nodes
                                    .contains(&excerpt.id);
                                if ui.selectable_label(selected, excerpt.data.title).clicked() {
                                    clicked = Some(excerpt.id);
                                }
                            }
                        }
                    }
                    if let Some(id) = clicked {
                        self.reveal(d, id);
                    }
                });
            });
    }
}
