//! Compact topic editor built on the Study canvas and its mindmap commands.

use egui::{Context, Ui};
use jellyflow::{
    BranchConnectorStyle, BranchSide, BranchSummary, Edge, EdgeRoute, NodeId, ViewportTransition,
};
use jellyflow_mindmap::{MindmapKeyIntent, SiblingPosition};

use crate::study::{
    StudyCard, StudyGraph, StudyLayoutMode, StudyScene, StudyStore, layout_with_sizes,
    styles::{self, Preset},
};

use crate::study::HISTORY_LIMIT;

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

pub struct MindmapScene {
    pub(crate) editor: StudyScene,
    initialized: bool,
}

impl MindmapScene {
    pub(crate) fn new() -> Self {
        let mut editor = StudyScene::for_topics(ocean());
        editor.status = "Select a topic · Tab adds a child · Enter adds a sibling · F2 renames · Alt-drag merges".into();
        Self {
            editor,
            initialized: false,
        }
    }

    fn fit(&mut self) {
        self.editor.fit_topics(Some(ViewportTransition::SPRING));
    }

    fn arrange(&mut self, ui: &Ui, preset: Option<Preset>, layout: Option<StudyLayoutMode>) {
        let editor = &mut self.editor;
        let old = editor.presentation();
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
                let style = styles::node_style(
                    &editor.palette,
                    &editor.theme,
                    &editor.store,
                    node.id,
                    policy.layout.branch_layout_mode(),
                );
                let children = editor.canvas.engine.view().has_branch_children(node.id);
                (
                    node.id,
                    styles::topic_size(ui.painter(), &node.data.title, style, children),
                )
            })
            .collect();
        if let Err(error) =
            layout_with_sizes(&mut editor.store, None, editor.layout_mode, policy, &sizes)
        {
            editor.restore_presentation(old);
            editor.status = error.to_string();
            return;
        }
        if self.initialized {
            editor.reflow_from_snapshot(&before);
            self.fit();
        } else {
            editor.refresh_fold_layout();
            editor.store.clear_history();
            editor.reset_history();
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
                    let root = self.editor.canvas.engine.view().focus_root().or(root);
                    self.editor.canvas.select_node(&self.editor.store, root);
                }
                self.editor.apply_key(MindmapKeyIntent::InsertChild);
            }
            let selected = self.selected();
            if ui
                .add_enabled(
                    selected.is_some() && selected != self.editor.canvas.engine.view().focus_root(),
                    egui::Button::new("+ Sibling"),
                )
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
                .add_enabled(
                    self.editor.canvas.engine.view().focus_root().is_none(),
                    egui::Button::new("Wrap Selection"),
                )
                .on_disabled_hover_text("Exit focus before creating a new root")
                .on_hover_text("Create a shared parent for selected branches")
                .clicked()
            {
                self.editor.wrap_selection();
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
                .on_hover_cursor(egui::CursorIcon::PointingHand)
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
                .add_enabled(!self.editor.undo.is_empty(), egui::Button::new("Undo"))
                .clicked()
            {
                self.editor.history(false);
            }
            if ui
                .add_enabled(!self.editor.redo.is_empty(), egui::Button::new("Redo"))
                .clicked()
            {
                self.editor.history(true);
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
        let toolbar_edit = self.editor.record();
        self.editor.rename_banner(ui);
        let canvas = self.editor.render_canvas_body(ctx, ui);
        if toolbar_edit {
            canvas.response.request_focus();
        }
        self.editor.record();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, Key, Modifiers, RawInput, Rect};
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
        assert!(scene.editor.record());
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
        assert!(scene.editor.record());
        assert_eq!(scene.editor.undo.back().unwrap().folds, [(branch, false)]);
        let after = scene.editor.store.graph().clone();
        for _ in 0..2 {
            scene.editor.history(false);
            assert_eq!(scene.editor.store.graph(), &before);
            assert!(!scene.editor.canvas.engine.view().is_collapsed(branch));
            assert!(scene.editor.store.can_undo());
            assert!(!scene.editor.record());
            scene.editor.history(true);
            assert_eq!(scene.editor.store.graph(), &after);
            assert!(scene.editor.canvas.engine.view().is_collapsed(branch));
            assert!(!scene.editor.store.can_redo());
            assert!(!scene.editor.record());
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

        scene.editor.history(false);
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
        assert!(scene.editor.record());
        let before = scene.editor.store.graph().clone();
        scene.editor.history(false);
        assert_eq!(scene.editor.store.graph(), &before);
        assert!(scene.editor.canvas.engine.view().is_collapsed(branch));
        assert!(!scene.editor.store.can_redo());
        assert!(!scene.editor.record());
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
            assert_eq!((scene.editor.undo.len(), scene.editor.redo.len()), (1, 1));
            assert!(scene.editor.store.can_redo());
            press(&mut scene, &ctx, key, modifiers);
            assert_eq!(scene.editor.store.graph().nodes[&root].data.title, "Second");
            assert_eq!((scene.editor.undo.len(), scene.editor.redo.len()), (2, 0));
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
            scene.editor.history(false);
            assert_eq!(scene.editor.store.graph(), expected);
        }
        scene.editor.history(false);
        assert_eq!(scene.editor.store.graph(), &initial);
        assert!(scene.editor.canvas.engine.view().is_collapsed(branch));
        scene.editor.history(false);
        assert!(!scene.editor.canvas.engine.view().is_collapsed(branch));
        assert!(scene.editor.undo.is_empty());
        while !scene.editor.redo.is_empty() {
            scene.editor.history(true);
        }
        assert_eq!(scene.editor.store.graph(), &renamed);
    }

    fn down(key: Key, modifiers: Modifiers, repeat: bool) -> Event {
        Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat,
            modifiers,
        }
    }
    #[test]
    fn history_preserves_mixed_and_repeat_order_and_blocks_ime() {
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
        let undo = || down(Key::Z, Modifiers::COMMAND, false);
        let redo = || down(Key::Y, Modifiers::COMMAND, false);
        step(&mut scene, &ctx, vec![undo(), redo()]);
        assert_eq!(scene.editor.store.graph().nodes[&root].data.title, "Second");
        assert_eq!((scene.editor.undo.len(), scene.editor.redo.len()), (2, 0));
        step(
            &mut scene,
            &ctx,
            vec![undo(), down(Key::Z, Modifiers::COMMAND, true)],
        );
        assert_eq!(
            scene.editor.store.graph().nodes[&root].data.title,
            "Blue planet"
        );
        assert_eq!((scene.editor.undo.len(), scene.editor.redo.len()), (0, 2));
        step(
            &mut scene,
            &ctx,
            vec![
                Event::Ime(egui::ImeEvent::Preedit {
                    text: "go".into(),
                    active_range_chars: None,
                }),
                redo(),
            ],
        );
        step(
            &mut scene,
            &ctx,
            vec![Event::Ime(egui::ImeEvent::Commit("語".into())), redo()],
        );
        assert_eq!(scene.editor.redo.len(), 2);
        step(
            &mut scene,
            &ctx,
            vec![redo(), down(Key::Y, Modifiers::COMMAND, true)],
        );
        assert_eq!(scene.editor.store.graph().nodes[&root].data.title, "Second");
        assert!(!scene.editor.store.can_redo());
    }
    #[test]
    fn focused_branch_blocks_sibling_and_groups_each_command_separately() {
        let ctx = Context::default();
        let mut scene = MindmapScene::new();
        step(&mut scene, &ctx, vec![]);
        let root = id(&scene, "Coasts");
        scene
            .editor
            .canvas
            .set_focus_root(&scene.editor.store, Some(root));
        scene
            .editor
            .canvas
            .select_node(&scene.editor.store, Some(root));
        let initial = scene.editor.store.graph().nodes.len();
        press(&mut scene, &ctx, Key::Enter, Modifiers::NONE);
        assert_eq!(scene.editor.store.graph().nodes.len(), initial);
        step(
            &mut scene,
            &ctx,
            vec![
                down(Key::Tab, Modifiers::NONE, false),
                down(Key::Enter, Modifiers::NONE, false),
            ],
        );
        assert_eq!(scene.editor.store.graph().nodes.len(), initial + 2);
        assert_eq!(scene.editor.undo.len(), 2);
        assert!(
            scene
                .editor
                .canvas
                .engine
                .view()
                .is_node_effectively_visible(scene.selected().unwrap())
        );
        for count in [initial + 1, initial] {
            scene.editor.history(false);
            assert_eq!(scene.editor.store.graph().nodes.len(), count);
        }
    }
}
