//! A branch hierarchy owns the reading order. Excerpts have no authored edges.
use super::*;
use jellyflow::{
    BranchAttachment, BranchConnectorStyle, BranchLayoutMode, BranchSide, EditReconcile,
    EditSession, GraphSource, RevealOptions,
};
use jellyflow_layout::{
    LayoutAlgorithm, LayoutGeometry, LayoutRequest, LayoutScope, LayoutScratch, TreeMode, layout,
};
use jellyflow_mindmap::{
    CompactionOptions, MindmapPolicy, begin_peek_reveal_compacted, end_peek_reveal_compacted,
    pop_reveal_return_compacted, reveal_node_compacted_with_options,
    sync_fold_compaction_with_options, toggle_fold_compacted,
};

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
    // Seed authored positions once, before the document acquires history.
    for placement in positions(&g, root, LayoutGeometry::default()) {
        if let Some(node) = g.nodes.get_mut(&placement.node) {
            node.pos = placement.pos;
        }
    }
    let mut d = Diagram::new(g, profile, render);
    d.canvas.appearance.theme.surface.background = Color32::from_rgb(252, 249, 241);
    d.canvas.appearance.theme.surface.grid = Color32::from_rgb(232, 225, 210);
    d.adorn = Some(fold_button);
    d.excerpt = Some(Excerpt::default());
    d.canvas.engine.sync(&d.store);
    d
}

#[derive(Default)]
pub(super) struct Excerpt {
    edit: Option<EditSession<String>>,
    scratch: LayoutScratch,
    heights: std::collections::BTreeMap<NodeId, f32>,
    fit_after_edit: bool,
    return_focus: bool,
}

fn policy() -> MindmapPolicy {
    let mut policy = MindmapPolicy::default().with_layout(jellyflow_mindmap::MindmapLayout::Right);
    policy.spacing.nodesep = 18.;
    policy.spacing.ranksep = 56.;
    policy.default_card_size = CanvasSize::new(REPORT_WIDTH, REPORT_MIN_HEIGHT);
    policy
}

fn positions(
    graph: &Document,
    root: NodeId,
    mut geometry: LayoutGeometry,
) -> Vec<jellyflow_layout::LayoutNodePosition> {
    for n in graph.nodes.values().filter(|n| n.kind == "report") {
        geometry
            .node_sizes
            .entry(n.id)
            .or_insert(CanvasSize::new(REPORT_WIDTH, REPORT_MIN_HEIGHT));
    }
    let mut request = LayoutRequest::tree(TreeMode::Right);
    if let LayoutAlgorithm::Tree(t) = &mut request.algorithm {
        let spacing = policy().spacing;
        t.node_gap = spacing.nodesep;
        t.rank_gap = spacing.ranksep;
    }
    match layout(
        graph,
        &request
            .with_scope(LayoutScope::Branches(vec![root]))
            .with_geometry(geometry),
    ) {
        Ok(result) => result.nodes,
        Err(error) => {
            eprintln!("Could not lay out the research tree: {error}");
            Vec::new()
        }
    }
}

fn compaction(canvas: &mut FlowCanvasState, animate: bool) -> CompactionOptions {
    canvas.engine.set_reduce_motion(canvas.reduce_motion);
    CompactionOptions::new(animate && !canvas.reduce_motion).with_preserve_measured_roots(true)
}

pub(super) fn reflow(d: &mut Diagram, animate: bool) {
    if let Some(excerpt) = &mut d.excerpt {
        let options = compaction(&mut d.canvas, animate);
        let _ = sync_fold_compaction_with_options(
            &d.store,
            &mut d.canvas.engine,
            &policy(),
            &mut excerpt.scratch,
            options,
        );
    }
}

// Measure in canvas units. Pixel rounding at the post-edit fit zoom must not
// change the canonical height and start a second sibling reflow.
pub(super) fn report_height(p: &Painter, detail: &str) -> f32 {
    let text = p.layout(detail.into(), FontId::proportional(14.), SLATE, 232.);
    (text.size().y + 76.).max(REPORT_MIN_HEIGHT)
}

pub(super) fn edit_button(ui: &mut Ui, nc: &mut NodeRenderContext<'_>, r: Rect) -> bool {
    let rect = Rect::from_min_size(
        r.right_top() + vec2(-62., 7.) * nc.zoom,
        vec2(50., 23.) * nc.zoom,
    );
    let response = ui
        .interact(rect, ui.scope_id().with(nc.id()), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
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

impl Excerpt {
    fn target(&self) -> Option<NodeId> {
        self.edit.as_ref().map(EditSession::target)
    }

    fn close(&mut self) {
        self.return_focus = true;
        self.edit = None;
    }
}

pub(super) fn before_canvas(d: &mut Diagram, ui: &Ui) -> bool {
    let Some(excerpt) = &mut d.excerpt else {
        return false;
    };
    let ctx = ui.ctx();
    // egui keeps the modal layer active until the end of the first pass without it.
    if excerpt.return_focus {
        if ui.memory(|m| m.is_above_modal_layer(ui.layer_id())) {
            ui.memory_mut(|m| m.request_focus(ui.next_auto_id()));
            excerpt.return_focus = false;
        } else {
            ctx.request_discard("Return focus after closing excerpt");
        }
    }
    let editing = excerpt.edit.is_some();
    if editing
        && !jellyflow_egui::ime_state(ctx).blocked
        && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
    {
        excerpt.close();
        ctx.request_repaint();
    }
    d.canvas.set_editing_node(excerpt.target());
    editing
}

pub(super) fn update(d: &mut Diagram, ctx: &egui::Context, edit: Option<NodeId>) {
    let Some(excerpt) = d.excerpt.as_mut() else {
        return;
    };
    let document = d.store.document_key();
    let mut opening = false;
    if let Some(id) = edit
        && excerpt.edit.is_none()
        && let Some(node) = d.store.graph().nodes.get(&id)
    {
        excerpt.edit = Some(EditSession::new_active(
            document,
            id,
            node.data.detail.clone(),
        ));
        d.canvas.select_node(&d.store, Some(id));
        d.canvas.begin_edit(id);
        opening = true;
    }
    if let Some(session) = &mut excerpt.edit {
        let id = session.target();
        let live = d.store.graph().nodes.get(&id).map(|node| &node.data.detail);
        let state = session.reconcile(document, live);
        let unavailable = matches!(state, EditReconcile::Missing | EditReconcile::WrongDocument);
        if unavailable && !session.is_dirty() {
            excerpt.close();
        } else {
            let conflict = unavailable || state == EditReconcile::Conflicted;
            let mut save = false;
            let mut cancel = false;
            let modal = egui::Id::unique(("excerpt", session.document(), id));
            egui::Modal::new(modal).show(ctx, |ui| {
                ui.heading("Edit Sperling excerpt");
                let response = ui.add(
                    egui::TextEdit::multiline(session.draft_mut())
                        .desired_width(350.)
                        .desired_rows(6),
                );
                if opening {
                    response.request_focus();
                }
                if conflict {
                    ui.colored_label(
                        ROSE,
                        if !unavailable {
                            "This excerpt changed. Review your draft before overwriting."
                        } else {
                            "Original report unavailable. Copy your draft before closing."
                        },
                    );
                }
                ui.horizontal(|ui| {
                    save = ui
                        .add_enabled(
                            !jellyflow_egui::ime_state(ctx).active
                                && !unavailable
                                && !session.draft().trim().is_empty(),
                            egui::Button::new(if conflict {
                                "Overwrite excerpt"
                            } else {
                                "Save excerpt"
                            }),
                        )
                        .clicked();
                    cancel = ui.button("Cancel").clicked();
                });
            });
            let changed = save && !unavailable && live != Some(session.draft());
            if changed
                && let Err(error) = d
                    .store
                    .update_node_data(id, |card| card.detail.clone_from(session.draft()))
            {
                eprintln!("Could not save the excerpt: {error}");
            } else if save || cancel {
                excerpt.fit_after_edit = changed;
                excerpt.close();
                ctx.request_repaint();
            }
        }
    } else if std::mem::take(&mut excerpt.fit_after_edit) {
        d.fit = Some(None);
        ctx.request_discard("Fit edited excerpt");
    }
    d.canvas.set_editing_node(excerpt.target());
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
        reflow(d, true);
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
    assert_eq!(d.excerpt.as_ref().unwrap().target(), Some(copies[0]));
    assert!(d.store.undo());
    frame(&mut d, None);
    let editor = d.excerpt.as_ref().unwrap();
    assert!(editor.edit.is_none());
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
            line(p, area(21., 14., 45., 62.), "04", 23. * z, WHITE);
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
            if n.kind == "theme" {
                p.rect_filled(r, (31. * z) as u8, tint(c, 0.16));
            } else if !nc.item.has_structural_underline {
                p.hline(r.x_range(), r.bottom() - 0.5, Stroke::new(1.6 * z, c));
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
            selectable_line(ui, nc, area(10., 8., 310., 22.), n.data.title, 16. * z, INK);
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
fn fold_button(p: &Painter, s: &Store, ctx: &NodeAdornmentContext, art: &mut NodeAdornments<'_>) {
    if !ctx.item.has_branch_children || !ctx.item.accepts_adornments() {
        return;
    }
    let Some(node) = s.graph().nodes.get(&ctx.item.id) else {
        return;
    };
    let c = node.data.accent;
    let placement = if node.kind == "claim" {
        AdornmentPlacement::side((1., 1.), (0.5, 0.5))
    } else {
        AdornmentPlacement::right_center()
    };
    let side = (24. * ctx.zoom).max(22.);
    let hidden = ctx
        .item
        .collapsed
        .then_some(ctx.item.collapsed_descendant_count.max(1));
    let width = if hidden.is_some() { side * 1.65 } else { side };
    art.interactive(FOLD, placement, vec2(width, side), |r| {
        crate::fold_mark(p, r, c, hidden, ctx.is_slot_hovered(FOLD))
    });
}

pub(super) struct Review {
    pub open: bool,
    restore: jellyflow::RevealReturnStack,
    preview: Option<NodeId>,
    hovered: Option<NodeId>,
}

impl Default for Review {
    fn default() -> Self {
        Self {
            open: true,
            restore: jellyflow::RevealReturnStack::new(),
            preview: None,
            hovered: None,
        }
    }
}

impl Review {
    pub(super) fn fold(&mut self, d: &mut Diagram, node: NodeId) {
        if let Some(excerpt) = &mut d.excerpt {
            let options = compaction(&mut d.canvas, true);
            let _ = toggle_fold_compacted(
                &d.store,
                &mut d.canvas.engine,
                &policy(),
                &mut excerpt.scratch,
                node,
                options,
            );
        }
    }

    fn peek(&mut self, d: &mut Diagram, id: NodeId) {
        if self.preview == Some(id) {
            return;
        }
        let Some(excerpt) = &mut d.excerpt else {
            return;
        };
        let options = compaction(&mut d.canvas, true);
        if let Ok(Some(_)) = begin_peek_reveal_compacted(
            &d.store,
            &mut d.canvas.engine,
            &policy(),
            &mut excerpt.scratch,
            jellyflow::RevealTarget::Node(id),
            RevealOptions::default().with_restore_selection(true),
            options,
            Some(ViewportTransition::FAST),
        ) {
            d.canvas.select_node(&d.store, Some(id));
            self.preview = Some(id);
        }
    }
    pub(super) fn cancel(&mut self, d: &mut Diagram) {
        if self.preview.is_some()
            && let Some(excerpt) = &mut d.excerpt
        {
            let options = compaction(&mut d.canvas, true);
            if end_peek_reveal_compacted(
                &d.store,
                &mut d.canvas.engine,
                &policy(),
                &mut excerpt.scratch,
                options,
                Some(ViewportTransition::FAST),
            )
            .is_ok()
            {
                self.preview = None;
            }
        }
    }
    pub(super) fn reveal(&mut self, d: &mut Diagram, id: NodeId) {
        if self.preview.is_some() {
            self.peek(d, id);
            if self.preview == Some(id)
                && let Some(restore) = d.canvas.commit_peek_reveal()
            {
                crate::push_merged_reveal(&mut self.restore, restore);
                self.preview = None;
            }
            return;
        }
        let Some(excerpt) = &mut d.excerpt else {
            return;
        };
        let options = compaction(&mut d.canvas, true);
        if let Ok(Some((plan, _))) = reveal_node_compacted_with_options(
            &d.store,
            &mut d.canvas.engine,
            &policy(),
            &mut excerpt.scratch,
            id,
            RevealOptions::default().with_restore_selection(true),
            options,
            Some(ViewportTransition::FAST),
        ) {
            if plan.moved || !plan.unfolded_ancestors.is_empty() || plan.exit_focus_root {
                crate::push_merged_reveal(&mut self.restore, plan.restore);
            }
            d.canvas.select_node(&d.store, Some(id));
        }
    }

    pub(super) fn show(&mut self, ui: &mut Ui, d: &mut Diagram, lab_open: bool) {
        let visible = self.open && !lab_open && ui.available_width() >= 550.;
        let Some(excerpt) = &d.excerpt else {
            return;
        };
        let editing = excerpt.edit.is_some();
        if self
            .restore
            .peek()
            .is_some_and(|(restore, _)| restore.document_key() != d.store.document_key())
        {
            self.restore.clear();
        }
        let blocked = jellyflow_egui::ime_state(ui.ctx()).blocked;
        if !visible || editing {
            self.hovered = None;
            if self.preview.is_some() {
                self.cancel(d);
            }
        } else if let Some(id) = self.preview
            && !blocked
        {
            if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
                self.cancel(d);
            }
            if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter)) {
                self.reveal(d, id);
            }
        }
        if !blocked
            && !d.canvas.engine.has_active_gesture()
            && !d.canvas.has_text_selection(ui.ctx())
            && !editing
            && let Some(excerpt) = &mut d.excerpt
            && !self.restore.is_empty()
            && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
        {
            let options = compaction(&mut d.canvas, true);
            let _ = pop_reveal_return_compacted(
                &mut self.restore,
                &d.store,
                &mut d.canvas.engine,
                &policy(),
                &mut excerpt.scratch,
                options,
                Some(ViewportTransition::FAST),
            );
        }
        if !visible {
            return;
        }
        egui::Panel::right("chapter-review")
            .default_size(200.)
            .resizable(false)
            .show(ui, |ui| {
                ui.add_space(10.);
                ui.heading("Outline & Review");
                ui.small("Hover to preview · Enter to open · Esc to return");
                ui.separator();
                egui::ScrollArea::vertical().show(ui, |ui| {
                    let mut clicked = None;
                    let mut hovered = None;
                    let mut rows: Vec<_> = d.store.graph().nodes.values().collect();
                    rows.sort_by_key(|n| n.sibling_order);
                    for theme in rows.iter().filter(|n| n.kind == "theme") {
                        ui.add_space(9.);
                        let response = ui.selectable_label(
                            false,
                            RichText::new(theme.data.title)
                                .color(theme.data.accent)
                                .strong(),
                        );
                        if response.hovered() {
                            hovered = Some(theme.id);
                        }
                        if response.clicked() {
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
                                let response = ui.selectable_label(selected, excerpt.data.title);
                                if response.hovered() {
                                    hovered = Some(excerpt.id);
                                }
                                if response.clicked() {
                                    clicked = Some(excerpt.id);
                                }
                            }
                        }
                    }
                    if !editing
                        && !blocked
                        && !d.canvas.engine.has_active_gesture()
                        && !d.canvas.has_text_selection(ui.ctx())
                        && hovered != self.hovered
                    {
                        if let Some(id) = hovered {
                            self.peek(d, id);
                        } else if self.preview.is_some() {
                            self.cancel(d);
                        }
                        self.hovered = hovered;
                    }
                    if !editing
                        && !blocked
                        && let Some(id) = clicked
                    {
                        self.reveal(d, id);
                    }
                });
            });
    }
}
