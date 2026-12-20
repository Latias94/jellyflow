//! Compact topic editor built on the Study canvas and its mindmap commands.
use std::collections::{BTreeSet, VecDeque};

use egui::{Context, Key, Modifiers, Ui};
use jellyflow::{
    BranchConnectorStyle, BranchSide, BranchSummary, Edge, EdgeRoute, GraphRevisions, NodeId,
    ViewportTransition,
};
use jellyflow_mindmap::{MindmapKeyIntent, SiblingPosition};

use crate::study::{
    StudyCard, StudyGraph, StudyLayoutMode, StudyScene, StudyStore, layout_with_sizes,
    styles::{self, Preset},
};

const HISTORY_LIMIT: usize = 100;

pub(crate) fn topic(
    graph: &mut StudyGraph,
    title: &str,
    parent: Option<NodeId>,
    side: BranchSide,
) -> NodeId {
    let mut node = StudyCard::topic(title);
    node.branch_parent = parent;
    node.branch_side = side;
    node.sibling_order = graph.nodes.len() as i64 * 10;
    graph.add_node(node)
}

fn ocean() -> StudyStore {
    use BranchSide::{Auto, Left, Right};
    let mut graph = StudyGraph::new();
    let root = topic(&mut graph, "Blue planet", None, Auto);
    let mut branch = |side, name: &str, leaves: [&str; 2]| {
        let id = topic(&mut graph, name, Some(root), side);
        let children = leaves.map(|title| topic(&mut graph, title, Some(id), side));
        (id, children)
    };
    let (coasts, _) = branch(Left, "Coasts", ["Mangroves", "Salt marshes"]);
    let (climate, _) = branch(Right, "Climate", ["Heat", "Carbon"]);
    let (reefs, _) = branch(Left, "Reefs", ["Corals", "Anemones"]);
    branch(Left, "Deep sea", ["Trenches", "Hot vents"]);
    let (tides, forces) = branch(Right, "Tides", ["Moon", "Sun"]);
    branch(Right, "Wildlife", ["Whales", "Dolphins"]);

    graph.nodes.get_mut(&reefs).unwrap().branch_connector =
        Some(BranchConnectorStyle::new().with_route(EdgeRoute::fork_spine()));
    let gravity = topic(&mut graph, "Gravity", None, Right);
    graph.nodes.get_mut(&gravity).unwrap().branch_summary = Some(BranchSummary::new(tides, forces));
    topic(&mut graph, "Spring tides", Some(gravity), Right);
    graph.add_edge(Edge::reference(coasts, climate).with_route(EdgeRoute::reference_link()));
    StudyStore::new(graph).with_max_history(HISTORY_LIMIT)
}

// A fold has no GraphStore entry. Keep its position in the same undo sequence as
// document edits, including implicit unfolds when adding a child to a folded topic.
#[derive(Clone, Copy, PartialEq)]
struct Presentation {
    preset: Preset,
    layout: StudyLayoutMode,
}

impl Presentation {
    fn read(editor: &StudyScene) -> Self {
        Self {
            preset: editor.preset,
            layout: editor.layout_mode,
        }
    }
}

struct Edit {
    revisions: GraphRevisions,
    folds: Vec<(NodeId, bool)>,
    previous: Presentation,
}

fn revision_delta(after: GraphRevisions, before: GraphRevisions) -> GraphRevisions {
    GraphRevisions {
        topology: after.topology.wrapping_sub(before.topology),
        geometry: after.geometry.wrapping_sub(before.geometry),
        content: after.content.wrapping_sub(before.content),
    }
}

impl Edit {
    // GraphStore exposes no stack depth. Each independent transaction advances one or
    // more axes, and replay advances exactly the same axes, even for a mixed batch.
    fn replay(&self, store: &mut StudyStore, redo: bool) -> bool {
        let advance = if redo {
            StudyStore::redo
        } else {
            StudyStore::undo
        };
        let rollback = if redo {
            StudyStore::undo
        } else {
            StudyStore::redo
        };
        let start = store.revisions();
        let mut steps = 0;
        loop {
            let done = revision_delta(store.revisions(), start);
            if done == self.revisions {
                return true;
            }
            if done.topology > self.revisions.topology
                || done.geometry > self.revisions.geometry
                || done.content > self.revisions.content
                || !advance(store)
            {
                // The bounded store may have evicted part of the oldest group.
                // Never apply its presentation or leave the graph half restored.
                for _ in 0..steps {
                    rollback(store);
                }
                return false;
            }
            steps += 1;
        }
    }
}

pub struct MindmapScene {
    pub(crate) editor: StudyScene,
    undo: VecDeque<Edit>,
    redo: Vec<Edit>,
    previous: Presentation,
    folded: BTreeSet<NodeId>,
    revisions: GraphRevisions,
    initialized: bool,
}

impl MindmapScene {
    pub(crate) fn new() -> Self {
        let mut editor = StudyScene::for_topics(ocean());
        editor.status = "Select a topic · Tab adds a child · Enter adds a sibling · F2 renames · Alt-drag merges".into();
        Self {
            previous: Presentation::read(&editor),
            folded: BTreeSet::new(),
            revisions: editor.store.revisions(),
            editor,
            undo: VecDeque::new(),
            redo: Vec::new(),
            initialized: false,
        }
    }

    fn record(&mut self) -> bool {
        let current = Presentation::read(&self.editor);
        let editor = &mut self.editor;
        let revisions = revision_delta(editor.store.revisions(), self.revisions);
        if revisions.topology != 0 {
            // A removed topic loses its view override without a fold event.
            editor.changed_topic_folds.extend(
                self.folded
                    .iter()
                    .filter(|id| !editor.store.graph().nodes.contains_key(id)),
            );
        }
        let mut folds = Vec::new();
        for id in std::mem::take(&mut editor.changed_topic_folds) {
            let collapsed = editor.store.graph().nodes.contains_key(&id)
                && editor.canvas.engine.view().is_collapsed(id);
            let changed = if collapsed {
                self.folded.insert(id)
            } else {
                self.folded.remove(&id)
            };
            if changed {
                folds.push((id, !collapsed));
            }
        }
        if revisions != GraphRevisions::default() || !folds.is_empty() || current != self.previous {
            if self.undo.len() == HISTORY_LIMIT {
                self.undo.pop_front();
            }
            self.undo.push_back(Edit {
                revisions,
                folds,
                previous: std::mem::replace(&mut self.previous, current),
            });
            editor.store.seal_undo_group();
            self.revisions = editor.store.revisions();
            self.redo.clear();
            return true;
        }
        false
    }

    fn history(&mut self, redo: bool) {
        self.record();
        let entry = if redo {
            self.redo.pop()
        } else {
            self.undo.pop_back()
        };
        let Some(mut entry) = entry else { return };
        let editor = &mut self.editor;
        editor.suspend_rename();
        let before = editor.canvas.capture_layout_rect_snapshot(&editor.store);
        if !entry.replay(&mut editor.store, redo) {
            self.revisions = editor.store.revisions();
            if redo {
                self.redo.push(entry);
            } else if editor.store.policy().is_read_only() {
                self.undo.push_back(entry);
            } else {
                self.undo.clear();
            }
            editor.status = "The full edit is no longer available.".into();
            return;
        }
        editor.reconcile_rename();
        let state = &entry.previous;
        let switched = state.preset != editor.preset || state.layout != editor.layout_mode;
        if switched {
            editor.set_preset(state.preset);
            editor.layout_mode = state.layout;
            editor.sync_topic_profile();
        }
        editor.canvas.engine.sync(&editor.store);
        for (id, collapsed) in &mut entry.folds {
            if *collapsed {
                self.folded.insert(*id);
            } else {
                self.folded.remove(id);
            }
            editor
                .canvas
                .set_view_collapsed(&editor.store, *id, Some(*collapsed));
            *collapsed = !*collapsed;
        }
        editor.refresh_fold_layout();
        editor
            .canvas
            .animate_layout_from_rect_snapshot(&before, &editor.store);
        if switched {
            self.fit();
        }
        self.revisions = self.editor.store.revisions();
        std::mem::swap(&mut self.previous, &mut entry.previous);
        if redo {
            self.undo.push_back(entry);
        } else {
            self.redo.push(entry);
        }
    }

    fn fit(&mut self) {
        self.editor.fit_topics(Some(ViewportTransition::SPRING));
    }

    fn arrange(&mut self, ui: &Ui, preset: Option<Preset>, layout: Option<StudyLayoutMode>) {
        let editor = &mut self.editor;
        let before = editor.canvas.capture_layout_rect_snapshot(&editor.store);
        if let Some(preset) = preset {
            editor.set_preset(preset);
        }
        if let Some(layout) = layout {
            editor.layout_mode = layout;
        }
        let policy = editor.policy();
        editor.sync_topic_profile();
        editor.canvas.engine.sync(&editor.store);
        let sizes: Vec<_> = editor
            .store
            .graph()
            .nodes
            .values()
            .map(|node| {
                let style =
                    styles::node_style(&editor.palette, &editor.theme, &editor.store, node.id);
                let children = editor.canvas.engine.view().has_branch_children(node.id);
                (
                    node.id,
                    styles::topic_size(ui.painter(), &node.data.title, style, children),
                )
            })
            .collect();
        layout_with_sizes(&mut editor.store, None, editor.layout_mode, policy, &sizes);
        editor.canvas.engine.sync(&editor.store);
        editor.refresh_fold_layout();
        if self.initialized {
            editor
                .canvas
                .animate_layout_from_rect_snapshot(&before, &editor.store);
            self.fit();
        } else {
            editor.store.clear_history();
            self.revisions = editor.store.revisions();
            self.previous = Presentation::read(editor);
            self.initialized = true;
        }
    }

    fn selected(&self) -> Option<NodeId> {
        self.editor
            .canvas
            .engine
            .view()
            .selection()
            .nodes
            .first()
            .copied()
    }

    pub(crate) fn ui_toolbar(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            for preset in Preset::ALL {
                if ui
                    .selectable_label(self.editor.preset == preset, preset.label())
                    .clicked()
                {
                    self.arrange(ui, Some(preset), None);
                }
            }
            ui.separator();
            self.editor.search_box(ui);
        });
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            if ui.button("+ Child").clicked() {
                if self.selected().is_none() {
                    let root = self
                        .editor
                        .store
                        .graph()
                        .nodes
                        .values()
                        .find(|node| node.hierarchy_parent().is_none())
                        .map(|node| node.id);
                    self.editor.canvas.select_node(&self.editor.store, root);
                }
                self.editor.apply_key(MindmapKeyIntent::InsertChild);
            }
            let selected = self.selected();
            if ui
                .add_enabled(selected.is_some(), egui::Button::new("+ Sibling"))
                .clicked()
            {
                self.editor
                    .apply_key(MindmapKeyIntent::InsertSibling(SiblingPosition::After));
            }
            if ui
                .button("Add Summary")
                .on_hover_text("Select adjacent siblings · Shift+S")
                .clicked()
            {
                self.editor.add_summary();
            }
            if ui
                .button("Subtree Connector")
                .on_hover_text("Cycle the selected branch · Shift+C")
                .clicked()
            {
                self.editor.cycle_connector();
            }
            ui.separator();
            for (label, mode) in StudyLayoutMode::tree_modes() {
                if ui
                    .selectable_label(self.editor.layout_mode == mode, label)
                    .clicked()
                {
                    self.arrange(ui, None, Some(mode));
                }
            }
            ui.separator();
            let view = self.editor.canvas.engine.view();
            let focused = view.focus_root().is_some();
            let branch = selected.filter(|&node| view.has_branch_children(node));
            let folded = branch.is_some_and(|node| view.is_collapsed(node));
            if ui
                .add_enabled(
                    branch.is_some(),
                    egui::Button::new(if folded { "Unfold" } else { "Fold" }),
                )
                .clicked()
                && let Some(node) = branch
            {
                self.editor.toggle_fold(node);
            }
            if ui
                .add_enabled(
                    focused || branch.is_some(),
                    egui::Button::new(if focused { "Exit Focus" } else { "Focus" }),
                )
                .clicked()
            {
                self.editor
                    .canvas
                    .set_focus_root(&self.editor.store, if focused { None } else { branch });
                self.editor.refresh_fold_layout();
                self.fit();
            }
            if ui
                .add_enabled(!self.undo.is_empty(), egui::Button::new("Undo"))
                .clicked()
            {
                self.history(false);
            }
            if ui
                .add_enabled(!self.redo.is_empty(), egui::Button::new("Redo"))
                .clicked()
            {
                self.history(true);
            }
            if ui.button("Fit").clicked() {
                self.fit();
            }
            if ui.button("Reset").clicked() {
                *self = Self::new();
            }
        });
    }

    pub(crate) fn ui_canvas(&mut self, ctx: &Context, ui: &mut Ui) {
        if !self.initialized {
            self.arrange(ui, None, None);
        }
        // Toolbar buttons take keyboard focus. Hand it back after the pointer release
        // so the new selection immediately accepts Tab, Enter and F2.
        let toolbar_edit = self.record();
        self.editor.rename_banner(ui);
        if self.editor.canvas.editing_node().is_none()
            && ctx.memory(|m| m.has_focus(ui.next_auto_id()))
            && let Some(redo) = ctx.input_mut(|i| {
                // Match the more specific shortcut first. egui ignores extra Shift on Z.
                if i.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z)
                    || i.consume_key(Modifiers::COMMAND, Key::Y)
                {
                    Some(true)
                } else {
                    i.consume_key(Modifiers::COMMAND, Key::Z).then_some(false)
                }
            })
        {
            self.history(redo);
        }
        let canvas = self.editor.render_canvas_body(ctx, ui);
        if toolbar_edit {
            canvas.response.request_focus();
        }
        self.record();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, Modifiers, RawInput, Rect};
    use jellyflow::{EdgeKind, ViewSize};

    fn id(scene: &MindmapScene, title: &str) -> NodeId {
        scene
            .editor
            .store
            .graph()
            .nodes
            .values()
            .find(|n| n.data.title == title)
            .unwrap()
            .id
    }

    fn step(scene: &mut MindmapScene, ctx: &Context, events: Vec<Event>) {
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1280., 720.),
            )),
            events,
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| {
            if scene.editor.canvas.editing_node().is_none() {
                ctx.memory_mut(|m| m.request_focus(ui.next_auto_id()));
            }
            scene.ui_canvas(ctx, ui);
        });
        output.textures_delta.clear();
    }

    fn press(scene: &mut MindmapScene, ctx: &Context, key: Key, modifiers: Modifiers) {
        let events = [true, false].map(|pressed| Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers,
        });
        step(scene, ctx, events.into());
    }

    #[test]
    fn two_transactions_and_a_fold_replay_as_one_edit_without_touching_the_previous_edit() {
        let mut scene = MindmapScene::new();
        step(&mut scene, &Context::default(), vec![]);
        let branch = id(&scene, "Coasts");
        let root = id(&scene, "Blue planet");
        scene
            .editor
            .store
            .update_node_data(root, |c| c.title = "Earlier".into())
            .unwrap();
        assert!(scene.record());
        let before = scene.editor.store.graph().clone();
        scene
            .editor
            .store
            .transaction(|tx| {
                tx.update_node_data(root, |c| c.title = "First".into())?;
                tx.move_nodes([(root, jellyflow::CanvasPoint::new(135., 246.))])?;
                Ok(())
            })
            .unwrap();
        scene
            .editor
            .store
            .transaction(|tx| tx.update_node_data(branch, |c| c.title = "Second".into()))
            .unwrap();
        scene.editor.toggle_fold(branch);
        assert!(scene.record());
        assert_eq!(scene.undo.back().unwrap().folds, [(branch, false)]);
        let after = scene.editor.store.graph().clone();
        for _ in 0..2 {
            scene.history(false);
            assert_eq!(scene.editor.store.graph(), &before);
            assert!(!scene.editor.canvas.engine.view().is_collapsed(branch));
            assert!(scene.editor.store.can_undo());
            assert!(!scene.record());
            scene.history(true);
            assert_eq!(scene.editor.store.graph(), &after);
            assert!(scene.editor.canvas.engine.view().is_collapsed(branch));
            assert!(!scene.editor.store.can_redo());
            assert!(!scene.record());
        }
    }

    #[test]
    fn topic_history_preserves_a_dirty_rename_through_conflict_and_resume() {
        let ctx = Context::default();
        let mut scene = MindmapScene::new();
        scene.editor.canvas.reduce_motion = true;
        step(&mut scene, &ctx, vec![]);
        let root = id(&scene, "Blue planet");
        scene
            .editor
            .store
            .update_node_data(root, |c| c.title = "Oceans".into())
            .unwrap();
        scene
            .editor
            .canvas
            .select_node(&scene.editor.store, Some(root));
        step(&mut scene, &ctx, vec![]);
        press(&mut scene, &ctx, Key::F2, Modifiers::NONE);
        step(&mut scene, &ctx, vec![]);
        step(&mut scene, &ctx, vec![Event::Text(" draft".into())]);

        scene.history(false);
        assert_eq!(
            scene.editor.reconcile_rename(),
            Some(jellyflow::EditReconcile::Conflicted)
        );
        assert_eq!(
            scene.editor.store.graph().nodes[&root].data.title,
            "Blue planet"
        );
        step(&mut scene, &ctx, vec![]);
        press(&mut scene, &ctx, Key::Y, Modifiers::COMMAND);
        assert_eq!(
            scene.editor.reconcile_rename(),
            Some(jellyflow::EditReconcile::Dirty)
        );
        assert_eq!(scene.editor.canvas.editing_node(), None);
        assert_eq!(scene.editor.store.graph().nodes[&root].data.title, "Oceans");
        step(&mut scene, &ctx, vec![]);
        press(&mut scene, &ctx, Key::F2, Modifiers::NONE);
        step(&mut scene, &ctx, vec![]);
        assert_eq!(scene.editor.canvas.editing_node(), Some(root));
        press(&mut scene, &ctx, Key::Enter, Modifiers::NONE);
        assert!(
            scene.editor.store.graph().nodes[&root]
                .data
                .title
                .contains("draft")
        );
    }

    #[test]
    fn truncated_group_cannot_partially_undo_a_fold_and_title() {
        let mut scene = MindmapScene::new();
        step(&mut scene, &Context::default(), vec![]);
        let branch = id(&scene, "Coasts");
        for i in 0..=HISTORY_LIMIT {
            scene
                .editor
                .store
                .update_node_data(branch, |c| c.title = i.to_string())
                .unwrap();
        }
        scene.editor.toggle_fold(branch);
        assert!(scene.record());
        let before = scene.editor.store.graph().clone();
        scene.history(false);
        assert_eq!(scene.editor.store.graph(), &before);
        assert!(scene.editor.canvas.engine.view().is_collapsed(branch));
        assert!(!scene.editor.store.can_redo());
        assert!(!scene.record());
    }

    #[test]
    fn history_keys_move_exactly_one_edit_between_stacks() {
        let ctx = Context::default();
        let mut scene = MindmapScene::new();
        step(&mut scene, &ctx, vec![]);
        let root = id(&scene, "Blue planet");
        for title in ["First", "Second"] {
            scene
                .editor
                .store
                .update_node_data(root, |c| c.title = title.into())
                .unwrap();
            step(&mut scene, &ctx, vec![]);
        }
        for (key, modifiers) in [
            (Key::Z, Modifiers::COMMAND | Modifiers::SHIFT),
            (Key::Y, Modifiers::COMMAND),
        ] {
            press(&mut scene, &ctx, Key::Z, Modifiers::COMMAND);
            assert_eq!(scene.editor.store.graph().nodes[&root].data.title, "First");
            assert_eq!((scene.undo.len(), scene.redo.len()), (1, 1));
            assert!(scene.editor.store.can_redo());
            press(&mut scene, &ctx, key, modifiers);
            assert_eq!(scene.editor.store.graph().nodes[&root].data.title, "Second");
            assert_eq!((scene.undo.len(), scene.redo.len()), (2, 0));
        }
    }

    #[test]
    fn ocean_has_balanced_wings_a_fork_a_summary_and_a_cross_link() {
        let scene = MindmapScene::new();
        let graph = scene.editor.store.graph();
        graph.validate().unwrap();
        assert_eq!(graph.nodes.len(), 21);
        let root = id(&scene, "Blue planet");
        for side in [BranchSide::Left, BranchSide::Right] {
            assert_eq!(
                graph
                    .nodes
                    .values()
                    .filter(|n| n.branch_parent == Some(root) && n.branch_side == side)
                    .count(),
                3
            );
        }
        let forks: Vec<_> = graph
            .nodes
            .values()
            .filter(|n| n.branch_connector.is_some())
            .collect();
        assert_eq!(forks.len(), 1);
        assert_eq!(forks[0].branch_parent, Some(root));
        assert_eq!(
            forks[0].branch_connector.unwrap().route,
            Some(EdgeRoute::fork_spine())
        );
        let summary = id(&scene, "Gravity");
        let range = graph.nodes[&summary].branch_summary.as_ref().unwrap();
        assert_eq!(range.parent, id(&scene, "Tides"));
        assert_eq!(range.targets, [id(&scene, "Moon"), id(&scene, "Sun")]);
        assert_eq!(
            graph.nodes[&id(&scene, "Spring tides")].branch_parent,
            Some(summary)
        );
        assert_eq!(graph.edges.len(), 1);
        let link = graph.edges.values().next().unwrap();
        assert_eq!(link.kind, EdgeKind::Reference);
        assert_ne!(
            graph.nodes[&link.source].branch_side,
            graph.nodes[&link.target].branch_side
        );
        assert!(scene.editor.theme.skeleton.reference_dashed);
    }

    #[test]
    fn every_preset_fits_without_topic_overlap() {
        let ctx = Context::default();
        let mut scene = MindmapScene::new();
        step(&mut scene, &ctx, vec![]);
        for preset in Preset::ALL {
            let mut output = ctx.run_ui(RawInput::default(), |ui| {
                scene.arrange(ui, Some(preset), None)
            });
            output.textures_delta.clear();
            step(&mut scene, &ctx, vec![]);
            let editor = &scene.editor;
            let engine = &editor.canvas.engine;
            assert_eq!(editor.dark, editor.theme.palette.surface.dark);
            let visible = engine
                .safe_viewport_rect(ViewSize::new(1280., 720.))
                .to_canvas_rect(engine.viewport_destination())
                .unwrap();
            let mut placed = Vec::new();
            for node in editor.store.graph().nodes.values() {
                let rect = engine.view().node_rect(&editor.store, node.id).unwrap();
                assert!(
                    visible.contains_rect(rect),
                    "{preset:?} clipped {} {rect:?} in {visible:?}",
                    node.data.title
                );
                for (title, other) in &placed {
                    assert!(
                        !rect.intersects(*other),
                        "{preset:?} overlaps {title} and {}",
                        node.data.title
                    );
                }
                placed.push((&node.data.title, rect));
            }
        }
    }

    #[test]
    fn toolbar_child_accepts_rename_without_an_extra_canvas_click() {
        let ctx = Context::default();
        let mut scene = MindmapScene::new();
        scene.editor.canvas.reduce_motion = true;
        let point = egui::pos2(25., 34.);
        let click = |pressed| Event::PointerButton {
            pos: point,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        let rename = Event::Key {
            key: Key::F2,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        };
        for events in [
            vec![],
            vec![Event::PointerMoved(point), click(true)],
            vec![click(false)],
            vec![],
            vec![rename],
            vec![],
        ] {
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1280., 720.),
                )),
                events,
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| {
                scene.ui_toolbar(ui);
                scene.ui_canvas(&ctx, ui);
            });
            output.textures_delta.clear();
        }
        assert_eq!(
            scene.editor.canvas.editing_node(),
            Some(id(&scene, "New topic"))
        );
    }

    #[test]
    fn spring_reflow_settles_without_idle_repaints() {
        let ctx = Context::default();
        let mut scene = MindmapScene::new();
        step(&mut scene, &ctx, vec![]);
        let root = id(&scene, "Blue planet");
        scene
            .editor
            .canvas
            .select_node(&scene.editor.store, Some(root));
        press(&mut scene, &ctx, Key::ArrowLeft, Modifiers::NONE);
        let first = scene.selected().unwrap();
        assert_eq!(
            scene.editor.store.graph().nodes[&first].branch_side,
            BranchSide::Left
        );
        press(&mut scene, &ctx, Key::ArrowDown, Modifiers::ALT);
        assert!(scene.editor.canvas.engine.needs_tick());
        for _ in 0..150 {
            step(&mut scene, &ctx, vec![]);
            if !scene.editor.canvas.engine.needs_tick() {
                break;
            }
        }
        assert!(!scene.editor.canvas.engine.needs_tick());
        step(&mut scene, &ctx, vec![]);
        step(&mut scene, &ctx, vec![]);
        assert!(!ctx.has_requested_repaint());
    }

    #[test]
    fn topic_commands_and_view_folds_share_undo_order() {
        let ctx = Context::default();
        let mut scene = MindmapScene::new();
        scene.editor.canvas.reduce_motion = true;
        step(&mut scene, &ctx, vec![]);
        let branch = id(&scene, "Coasts");
        let initial = scene.editor.store.graph().clone();
        scene
            .editor
            .canvas
            .select_node(&scene.editor.store, Some(branch));
        press(&mut scene, &ctx, Key::F, Modifiers::NONE);
        assert!(scene.editor.canvas.engine.view().is_collapsed(branch));
        assert!(!scene.editor.store.can_undo());
        assert!(
            !scene
                .editor
                .canvas
                .engine
                .view()
                .view_layout_overrides()
                .is_empty()
        );
        press(&mut scene, &ctx, Key::Tab, Modifiers::NONE);
        let child = scene.selected().unwrap();
        assert_eq!(
            scene.editor.store.graph().nodes[&child].branch_parent,
            Some(branch)
        );
        assert!(!scene.editor.canvas.engine.view().is_collapsed(branch));
        let mut states = vec![scene.editor.store.graph().clone()];
        press(&mut scene, &ctx, Key::Enter, Modifiers::NONE);
        let sibling = scene.selected().unwrap();
        assert_ne!(child, sibling);
        assert_eq!(
            scene.editor.store.graph().nodes[&sibling].branch_parent,
            Some(branch)
        );
        states.push(scene.editor.store.graph().clone());
        press(&mut scene, &ctx, Key::S, Modifiers::SHIFT);
        let summary = scene.selected().unwrap();
        assert_eq!(
            scene.editor.store.graph().nodes[&summary]
                .branch_summary
                .as_ref()
                .unwrap()
                .targets,
            [sibling]
        );
        states.push(scene.editor.store.graph().clone());
        scene
            .editor
            .canvas
            .select_node(&scene.editor.store, Some(branch));
        press(
            &mut scene,
            &ctx,
            Key::B,
            Modifiers::COMMAND | Modifiers::SHIFT,
        );
        assert_eq!(
            scene.editor.store.graph().nodes[&branch]
                .branch_connector
                .unwrap()
                .route,
            Some(EdgeRoute::fork_spine())
        );
        states.push(scene.editor.store.graph().clone());
        press(&mut scene, &ctx, Key::F2, Modifiers::NONE);
        step(&mut scene, &ctx, vec![]);
        assert_eq!(scene.editor.canvas.editing_node(), Some(branch));
        step(&mut scene, &ctx, vec![Event::Text(" zone".into())]);
        press(&mut scene, &ctx, Key::Enter, Modifiers::NONE);
        assert!(
            scene.editor.store.graph().nodes[&branch]
                .data
                .title
                .contains("zone")
        );
        let renamed = scene.editor.store.graph().clone();
        for expected in states.iter().rev() {
            scene.history(false);
            assert_eq!(scene.editor.store.graph(), expected);
        }
        scene.history(false);
        assert_eq!(scene.editor.store.graph(), &initial);
        assert!(scene.editor.canvas.engine.view().is_collapsed(branch));
        scene.history(false);
        assert!(!scene.editor.canvas.engine.view().is_collapsed(branch));
        assert!(scene.undo.is_empty());
        while !scene.redo.is_empty() {
            scene.history(true);
        }
        assert_eq!(scene.editor.store.graph(), &renamed);
    }
}
