//! A variable-height extraction tree. Only branch_parent defines the teaching order.
use super::*;
use gpui_kit::Focusable as _;
use gpui_kit::base::input::{Textarea, TextareaState};
use jellyflow::{
    BranchAttachment, BranchLayoutMode, DocumentKey, GraphSource, StructuralConnectorMode,
};
use jellyflow_layout::{LayoutAlgorithm, LayoutScratch, TreeMode, TreeOptions};
use jellyflow_mindmap::{MindmapPolicy, compact_view_for_fold};

pub(super) fn profile() -> CanvasProfile {
    let mut p = CanvasProfile::mindmap();
    p.drop.orientation = BranchLayoutMode::Right;
    p.scene.include_unmeasured_offscreen = true;
    p.scene.structural_connectors = StructuralConnectorMode::derived_with_attachment(
        EdgeRoute::MindmapBranch {
            curvature: 0.45,
            underline: false,
        },
        BranchAttachment::SideCenter,
    );
    p
}
pub(super) fn build() -> Scene {
    let mut graph = Document::new();
    let chapter = Card::new(
        "Chapter 4: Memory Architecture & Systems",
        "Chapter Goals\n• Trace a signal into memory.\n• Compare storage limits.\n• Explain retrieval failure.",
        BLUE,
    ).tags(&["Summary"]).face(Face::Chapter);
    let root = graph.add_node(chapter.at(rect(0., 0., 252., 222.)));
    let topics = [
        ("1. Sensory Memory", BLUE),
        ("2. Working Memory", TEAL),
        ("3. Long-Term Memory", PURPLE),
        ("4. Retrieval & Forgetting", ROSE),
    ]
    .map(|(name, color)| Card::new(name, "", color).face(Face::Topic));
    let topics: Vec<_> = topics
        .into_iter()
        .enumerate()
        .map(|(i, topic)| {
            graph.add_node(
                topic
                    .at(rect(0., 0., 232., 48.))
                    .with_branch_parent(root, i as i64),
            )
        })
        .collect();
    for (i, (parent, claim, title, body, tags)) in [
        (
            0,
            "Iconic traces fade rapidly",
            "p. 108: Sperling's Partial Report Paradigm",
            "• A tone cues a row after the flash.\n• Delays erase the iconic trace.",
            &["Experiment", "Iconic trace"][..],
        ),
        (
            1,
            "The phonological loop",
            "p. 115: Articulatory Suppression Effect",
            "Repeating a sound blocks verbal rehearsal.",
            &["Experiment", "Rehearsal"],
        ),
        (
            1,
            "Grouping expands recall",
            "p. 118: Chunking Capacity",
            "Familiar units compress several items into one.",
            &["Definition", "Core Model"],
        ),
        (
            2,
            "Concepts form associations",
            "p. 128: Semantic Memory Network",
            "Activation spreads across related concepts.",
            &["Core Model", "Semantic"],
        ),
        (
            2,
            "Consolidation takes time",
            "p. 132: Hippocampal Consolidation",
            "New associations stabilize across sleep and recall.",
            &["Definition", "Systems"],
        ),
        (
            3,
            "Recall depends on context",
            "p. 139: Encoding Specificity",
            "Matching retrieval cues restore access to stored traces.",
            &["Experiment", "Retrieval"],
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let parent = topics[parent];
        let color = graph.nodes[&parent].data.color;
        let claim = graph.add_node(
            Card::new(claim, "", color)
                .face(Face::Claim)
                .at(rect(0., 0., 246., 46.))
                .with_branch_parent(parent, i as i64),
        );
        let detail = Card::new(title, body, color).tags(tags);
        let detail = if i == 0 {
            Node::new(
                "excerpt",
                CanvasPoint::default(),
                detail.face(Face::Letters),
            )
            .with_fixed_width(340.)
        } else {
            detail.at(rect(0., 0., 310., 122.))
        };
        graph.add_node(detail.with_branch_parent(claim, 0));
    }
    let options = TreeOptions::new(TreeMode::Right).with_gaps(16., 64.);
    let result =
        layout(&graph, &LayoutRequest::new(LayoutAlgorithm::Tree(options))).expect("valid tree");
    Scene::new(
        apply_layout(graph, result, false),
        "F2   Edit p. 108    ·    + / −   Fold branch    ·    Esc   Return",
    )
}

pub(super) fn letter_grid(z: f32) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(2. * z))
        .children(["QTRM", "BKPS", "HFZX"].map(|row| {
            div().flex().gap(px(3. * z)).children(row.chars().map(|c| {
                div()
                    .w(px(23. * z))
                    .rounded(px(3. * z))
                    .text_center()
                    .text_size(px(12. * z))
                    .line_height(px(17. * z))
                    .bg(tint(BLUE, 20))
                    .child(c.to_string())
            }))
        }))
}
pub(super) struct Editor<T = Entity<TextareaState>> {
    pub node: NodeId,
    pub input: T,
    document: DocumentKey,
    baseline: String,
}

impl<T> Editor<T> {
    fn new(store: &Store, node: NodeId, input: T) -> Self {
        Self {
            node,
            input,
            document: store.document_key(),
            baseline: store.graph().nodes[&node].data.body.clone(),
        }
    }

    fn conflicted(&self, store: &Store) -> bool {
        self.document != store.document_key()
            || store
                .graph()
                .nodes
                .get(&self.node)
                .is_none_or(|n| n.data.body != self.baseline)
    }

    fn save(&self, store: &mut Store, value: String, overwrite: bool) -> bool {
        if self.document != store.document_key() || (!overwrite && self.conflicted(store)) {
            return false;
        }
        let Some(node) = store.graph().nodes.get(&self.node) else {
            return false;
        };
        node.data.body == value
            || store
                .update_node_data(self.node, |card| card.body = value)
                .is_ok()
    }
}

pub(super) fn edit_target(
    graph: &Document,
    selection: &jellyflow::Selection,
    review: Option<NodeId>,
    report: Option<NodeId>,
) -> Option<NodeId> {
    selection
        .nodes
        .iter()
        .copied()
        .chain(review)
        .chain(report)
        .find(|id| {
            graph
                .nodes
                .get(id)
                .is_some_and(|n| n.data.face == Face::Letters)
        })
}

fn discard_missing<T>(editor: &mut Option<Editor<T>>, store: &Store) -> bool {
    editor
        .take_if(|e| {
            e.document != store.document_key() || !store.graph().nodes.contains_key(&e.node)
        })
        .is_some()
}

pub(super) fn reconcile_editor(
    this: &mut Research,
    window: &mut Window,
    cx: &mut Context<Research>,
) {
    if discard_missing(&mut this.editor, this.store.read(cx)) {
        window.focus(&this.canvas.read(cx).focus_handle(cx), cx);
    }
    cx.notify();
}

pub(super) fn edit(
    this: &mut Research,
    id: NodeId,
    window: &mut Window,
    cx: &mut Context<Research>,
) {
    let Some(card) = this.store.read(cx).graph().nodes.get(&id) else {
        return;
    };
    if card.data.face != Face::Letters || this.editor.is_some() {
        return;
    }
    let value = card.data.body.clone();
    if !this.canvas.read(cx).visible_node_ids().contains(&id) {
        this.reveal(id, window, cx);
    }
    this.review = Some(id);
    let input = cx.new(|cx| TextareaState::new(window, cx).auto_grow(4, 8));
    input.update(cx, |input, cx| {
        input.set_value(value, window, cx);
        input.focus(window, cx);
    });
    // This is a sidebar draft. Registering it as an inline canvas editor would
    // intercept Escape and Undo even after focus returns to the canvas.
    this.editor = Some(Editor::new(this.store.read(cx), id, input));
    cx.notify();
}
pub(super) fn close(this: &mut Research, window: &mut Window, cx: &mut Context<Research>) {
    this.editor = None;
    window.focus(&this.canvas.read(cx).focus_handle(cx), cx);
    cx.notify();
}
pub(super) fn save_draft(
    this: &mut Research,
    overwrite: bool,
    window: &mut Window,
    cx: &mut Context<Research>,
) {
    let Some(editor) = &this.editor else { return };
    let value = editor.input.read(cx).value().to_string();
    if this.store.update(cx, |store, cx| {
        let saved = editor.save(store, value, overwrite);
        if saved {
            cx.notify();
        }
        saved
    }) {
        close(this, window, cx);
    } else {
        cx.notify();
    }
}

#[test]
fn draft_detects_undo_redo_and_document_replacement() {
    let mut store = Store::new(build().graph);
    let id = store
        .graph()
        .nodes
        .values()
        .find(|n| n.data.face == Face::Letters)
        .unwrap()
        .id;
    store
        .update_node_data(id, |c| c.body = "changed".into())
        .unwrap();
    let draft = Editor::new(&store, id, "draft");
    assert!(store.undo());
    let undone = Editor::new(&store, id, "another draft");
    assert!(!draft.save(&mut store, draft.input.into(), false));
    assert!(store.redo());
    assert!(!undone.save(&mut store, undone.input.into(), false));
    assert_eq!(store.graph().nodes[&id].data.body, "changed");
    let mut other = Store::new(store.graph().clone());
    assert!(!draft.save(&mut other, draft.input.into(), true));
    assert!(undone.save(&mut store, undone.input.into(), true));
    assert_eq!(store.graph().nodes[&id].data.body, undone.input);
}

#[test]
fn f2_targets_selected_duplicate_and_undo_discards_its_editor() {
    let mut store = Store::new(build().graph);
    let original = store
        .graph()
        .nodes
        .values()
        .find(|n| n.data.face == Face::Letters)
        .unwrap()
        .id;
    let (copies, _) = store
        .duplicate_nodes([original], CanvasPoint::new(10., 10.))
        .unwrap();
    let node = copies[0];
    let mut selection = jellyflow::Selection::default();
    selection.nodes.insert(node);
    assert_eq!(
        edit_target(store.graph(), &selection, Some(original), Some(original)),
        Some(node)
    );
    assert_eq!(
        edit_target(
            store.graph(),
            &Default::default(),
            Some(node),
            Some(original)
        ),
        Some(node)
    );
    assert_eq!(
        edit_target(store.graph(), &Default::default(), None, Some(original)),
        Some(original)
    );
    let late = Editor::new(&store, node, "late save");
    let mut editor = Some(Editor::new(&store, node, "draft"));
    assert!(!discard_missing(&mut editor, &store));
    assert!(store.undo());
    assert!(discard_missing(&mut editor, &store));
    assert!(editor.is_none());
    assert!(!late.save(&mut store, late.input.into(), true));
    assert!(store.can_redo());
}

pub(super) fn positions(
    store: &Store,
    engine: &jellyflow::CanvasEngine,
) -> Option<(NodeId, rustc_hash::FxHashMap<NodeId, CanvasPoint>)> {
    let root = store
        .graph()
        .nodes
        .values()
        .find(|n| n.data.face == Face::Chapter)?
        .id;
    let mut policy = MindmapPolicy::default();
    policy.default_layout = BranchLayoutMode::Right;
    policy.spacing.nodesep = 16.;
    policy.spacing.ranksep = 64.;
    let map = compact_view_for_fold(
        store,
        engine.view(),
        &policy,
        root,
        &mut LayoutScratch::default(),
    )
    .ok()?;
    Some((root, map))
}
pub(super) fn reflow(this: &Research, window: &mut Window, cx: &mut Context<Research>) {
    this.canvas.update(cx, |canvas, cx| {
        let layout = positions(this.store.read(cx), &canvas.engine());
        if let Some((root, map)) = layout {
            canvas.set_view_layout_overrides(root, map, false, window, cx);
        }
    });
}
pub(super) fn measured(this: &mut Research, window: &mut Window, cx: &mut Context<Research>) {
    let sizes = this.canvas.read(cx).engine().view().measured_node_sizes();
    if sizes != this.sizes {
        let first = this.sizes.is_empty();
        this.sizes = sizes;
        reflow(this, window, cx);
        if first {
            this.fit(window, cx);
        }
    }
}
pub(super) fn outline(this: &Research, cx: &mut Context<Research>) -> Div {
    let graph = this.store.read(cx).graph();
    fn visit(g: &Document, parent: Option<NodeId>, depth: usize, rows: &mut Vec<(NodeId, usize)>) {
        let mut nodes: Vec<_> = g
            .nodes
            .values()
            .filter(|n| n.branch_parent == parent)
            .collect();
        nodes.sort_by_key(|n| n.sibling_order);
        for n in nodes {
            rows.push((n.id, depth));
            visit(g, Some(n.id), depth + 1, rows);
        }
    }
    let mut rows = vec![];
    visit(graph, None, 0, &mut rows);
    let review = this
        .review
        .and_then(|id| graph.nodes.get(&id))
        .or_else(|| graph.nodes.get(&rows.first()?.0));
    let heading = |text: &'static str| {
        div()
            .text_size(px(11.))
            .font_weight(FontWeight::BOLD)
            .text_color(rgb(MUTED))
            .child(text)
    };
    div()
        .w(px(252.))
        .h_full()
        .flex_none()
        .flex()
        .flex_col()
        .p(px(14.))
        .gap(px(12.))
        .border_l_1()
        .border_color(tint(INK, 25))
        .child(heading("HIERARCHY OUTLINE"))
        .child(
            div()
                .id("chapter-outline")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .children(rows.into_iter().enumerate().map(|(i, (id, depth))| {
                    let card = &graph.nodes[&id].data;
                    div()
                        .id(("topic", i))
                        .pl(px(5. + depth as f32 * 9.))
                        .py(px(6.))
                        .pr(px(4.))
                        .rounded_md()
                        .text_size(px(12.))
                        .line_height(px(16.))
                        .text_color(rgb(if depth <= 1 { card.color } else { INK }))
                        .when(depth <= 1, |d| d.font_weight(FontWeight::SEMIBOLD))
                        .when(Some(id) == this.review, |d| d.bg(tint(card.color, 24)))
                        .cursor_pointer()
                        .hover(|s| s.bg(tint(BLUE, 15)))
                        .child(card.title)
                        .on_click(
                            cx.listener(move |this, _, window, cx| this.reveal(id, window, cx)),
                        )
                })),
        )
        .child(heading("ACTIVE REVIEW"))
        .when_some(this.editor.as_ref(), |d, editor| {
            let conflict = editor.conflicted(this.store.read(cx));
            let save = button(if conflict { "Overwrite" } else { "Save" }, true)
                .on_click(cx.listener(move |this, _, w, cx| save_draft(this, conflict, w, cx)));
            let cancel = button("Cancel", false)
                .on_click(cx.listener(|this, _, w, cx| close(this, w, cx)));
            d.child(Textarea::new(&editor.input))
                .when(conflict, |d| {
                    d.child(
                        div().text_size(px(12.)).text_color(rgb(ROSE))
                            .child("The excerpt changed. Overwrite it with your draft or cancel to keep the current text."),
                    )
                })
                .child(div().flex().gap(px(6.)).child(save).child(cancel))
        })
        .when_some(review.filter(|_| this.editor.is_none()), |d, n| {
            d.when(n.data.face == Face::Letters, |d| {
                let id = n.id;
                d.child(
                    button("Edit excerpt", true)
                        .on_click(cx.listener(move |this, _, w, cx| edit(this, id, w, cx))),
                )
            })
            .child(
                div()
                    .id("active-review")
                    .max_h(px(160.))
                    .overflow_y_scroll()
                    .p(px(12.))
                    .rounded_lg()
                    .bg(tint(n.data.color, 15))
                    .text_size(px(13.))
                    .text_color(rgb(INK))
                    .child(n.data.title)
                    .child(
                        div()
                            .mt(px(6.))
                            .text_size(px(12.))
                            .text_color(rgb(MUTED))
                            .child(if n.data.body.is_empty() {
                                "Which experiment supports this idea?".to_owned()
                            } else {
                                n.data.body.clone()
                            }),
                    ),
            )
        })
}
