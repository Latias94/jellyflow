use std::collections::BTreeSet;

use egui::{Context, Event, Id, ImeEvent, Key};
use jellyflow::{
    ApplyOutcome, CanvasSize, EdgeRoute, KeySample, LogicalKey, ModifiersState, NodeId, NodeSizing,
};
use jellyflow_layout::LayoutGeometry;
use jellyflow_mindmap::{
    CollectorTarget, FocusScope, MindmapCommand, MindmapKeyIntent, PendingNodeSpec,
    apply_mindmap_command, compact_view_for_fold, navigate_branch, resolve_mindmap_key,
};

use super::{StudyCard, StudyScene};

impl StudyScene {
    pub(super) fn note_size(&self) -> CanvasSize {
        if self.topics {
            return CanvasSize::new(132.0, 46.0);
        }
        let style = self.theme.resolve_node_style(0, None);
        let height = if style.shape == jellyflow_mindmap::NodeShape::Card {
            96.0
        } else {
            style.font_size_px * 1.25 + 2.0 * style.padding_y_px
        };
        CanvasSize::new(220.0, height)
    }

    fn pending_card(&self) -> PendingNodeSpec {
        let mut spec = PendingNodeSpec::new(NodeId::new(), self.note_size());
        spec.sizing = if self.topics {
            NodeSizing::fixed_size(spec.size_hint)
        } else {
            NodeSizing::fixed_width(spec.size_hint.width)
        };
        spec
    }

    pub(crate) fn toggle_fold(&mut self, node: NodeId) {
        if self.canvas.toggle_view_collapsed(&self.store, node) {
            self.refresh_fold_layout();
        }
    }

    pub(crate) fn refresh_fold_layout(&mut self) {
        let policy = self.policy();
        let engine = &mut self.canvas.engine;
        if self.layout_mode == super::StudyLayoutMode::Shoal {
            engine.clear_view_layout_overrides(None, false);
            return;
        }
        let view = engine.view();
        let roots: BTreeSet<_> = self
            .store
            .graph()
            .nodes
            .keys()
            .copied()
            .filter(|&id| {
                view.is_node_effectively_visible(id)
                    && view.is_collapsed(id)
                    && view.has_branch_children(id)
            })
            .map(|id| {
                view.focus_root()
                    .or_else(|| view.ancestors(id).last().copied())
                    .unwrap_or(id)
            })
            .collect();
        let stale: Vec<_> = view
            .view_layout_overrides()
            .keys()
            .filter(|id| !roots.contains(id))
            .copied()
            .collect();
        for root in stale {
            engine.clear_view_layout_overrides(Some(root), true);
        }
        for root in roots {
            match compact_view_for_fold(
                &self.store,
                engine.view(),
                &policy,
                root,
                &mut self.layout_scratch,
            ) {
                Ok(map) => {
                    engine.set_view_layout_overrides(root, map, true);
                }
                Err(error) => {
                    engine.clear_view_layout_overrides(Some(root), true);
                    self.status = error.to_string();
                }
            }
        }
    }

    pub(super) fn spawn_quick_card(&mut self) {
        let graph = self.store.graph();
        let selected = self
            .canvas
            .engine
            .view()
            .selection()
            .nodes
            .iter()
            .copied()
            .find(|id| {
                graph
                    .nodes
                    .get(id)
                    .is_some_and(|n| !n.data.is_frame && n.container.is_none())
            });
        let fallback = graph
            .nodes
            .values()
            .filter(|n| !n.data.is_frame && n.branch_parent.is_none() && n.container.is_none())
            .min_by_key(|n| (n.sibling_order, n.id))
            .map(|n| n.id);
        let Some(parent) = selected.or(fallback) else {
            return;
        };
        // Selecting the last inserted note is feedback. Keep the collection cursor on its topic.
        let mut collector = self
            .collector
            .filter(|c| c.after_sibling == selected || c.parent == parent)
            .unwrap_or_else(|| CollectorTarget::new(parent));
        collector.fallback_root = fallback;
        let spec = self.pending_card();
        let id = spec.id;
        let Some(command) = collector.next_command(&self.store, &self.policy(), spec) else {
            return;
        };
        if self.apply_edit(command) {
            collector.parent = self.store.graph().nodes[&id]
                .branch_parent
                .unwrap_or(parent);
            collector.after_sibling = Some(id);
            self.collector = Some(collector);
        }
    }

    pub(crate) fn add_summary(&mut self) {
        let nodes = &self.store.graph().nodes;
        let mut targets: Vec<_> = self
            .canvas
            .engine
            .view()
            .selection()
            .nodes
            .iter()
            .copied()
            .collect();
        let parent = targets.first().and_then(|id| nodes.get(id)?.branch_parent);
        let Some(parent) = parent.filter(|&parent| {
            targets.iter().all(|id| {
                nodes
                    .get(id)
                    .is_some_and(|n| !n.is_container && n.branch_parent == Some(parent))
            })
        }) else {
            self.status = "Select one branch or adjacent siblings under the same parent.".into();
            return;
        };
        // The command validates contiguity and wing membership in document order.
        targets.sort_by_key(|id| (nodes[id].sibling_order, *id));
        if self.apply_edit(MindmapCommand::AddSummary {
            parent,
            targets,
            node: self.pending_card(),
        }) {
            self.status = "Added summary. Press F2 to rename it.".into();
        }
    }

    pub(crate) fn cycle_connector(&mut self) {
        let selection = &self.canvas.engine.view().selection().nodes;
        let Some(&node) = selection
            .first()
            .filter(|id| selection.len() == 1 && !self.store.graph().nodes[id].is_container)
        else {
            self.status = "Select one branch to change its connectors.".into();
            return;
        };
        let connector = super::shared::next_connector(&self.store, &self.theme, node);
        let label = match connector.and_then(|style| style.route) {
            Some(EdgeRoute::ForkSpine { .. }) => "Fork spine",
            Some(_) => "Curved underline",
            None => "Inherited connectors",
        };
        if self.apply_edit(MindmapCommand::SetBranchConnector { node, connector }) {
            self.status = label.into();
        }
    }

    fn apply_edit(&mut self, command: MindmapCommand) -> bool {
        let new_id = match &command {
            MindmapCommand::AddSummary { node: new_node, .. }
            | MindmapCommand::InsertChild { new_node, .. }
            | MindmapCommand::InsertSibling { new_node, .. } => Some(new_node.id),
            _ => None,
        };
        let before = self.canvas.capture_layout_rect_snapshot(&self.store);
        let geometry = LayoutGeometry::sizes_from_view(self.canvas.engine.view());
        let policy = self.policy();
        let result = apply_mindmap_command(
            &mut self.store,
            &policy,
            &geometry,
            &mut self.layout_scratch,
            &command,
            |spec| {
                if self.topics {
                    return StudyCard::topic(if spec.branch_summary.is_some() {
                        "Summary"
                    } else {
                        "New topic"
                    });
                }
                let mut node = StudyCard::excerpt(self.spawn_counter + 1);
                if spec.branch_summary.is_some() {
                    node.data.title = "Summary".into();
                    node.data.citation.clear();
                    node.data.tags.clear();
                }
                node
            },
        );
        match result {
            Ok(ApplyOutcome::Applied(_)) => {
                self.canvas.engine.sync(&self.store);
                if let Some(id) = new_id {
                    self.spawn_counter += 1;
                    if let Some(parent) = self.store.graph().nodes[&id].branch_parent
                        && self.canvas.engine.view().is_collapsed(parent)
                    {
                        self.canvas
                            .set_view_collapsed(&self.store, parent, Some(false));
                    }
                    self.canvas.select_node(&self.store, Some(id));
                    if self.topics {
                        self.reveal_node(id, false);
                    }
                }
                self.canvas
                    .animate_layout_from_rect_snapshot(&before, &self.store);
                self.refresh_fold_layout();
                return true;
            }
            Err(error) => self.status = error.to_string(),
            Ok(ApplyOutcome::Rejected(error)) => self.status = error.to_string(),
            _ => {}
        }
        false
    }

    pub(super) fn handle_keys(&mut self, ctx: &Context, canvas: Id) -> bool {
        // A commit and its confirming Enter can arrive in the same input pass.
        let mut composing = self.ime_active;
        ctx.input(|input| {
            for event in &input.raw.events {
                #[allow(
                    deprecated,
                    reason = "Match legacy IME notifications accepted by the canvas adapter"
                )]
                match event {
                    Event::Ime(ImeEvent::Enabled) => self.ime_active = true,
                    Event::Ime(ImeEvent::Preedit { text, .. }) => {
                        self.ime_active = !text.is_empty()
                    }
                    Event::Ime(ImeEvent::Commit(_)) => {
                        composing = true;
                        self.ime_active = false;
                    }
                    Event::Ime(ImeEvent::Disabled) | Event::WindowFocused(false) => {
                        self.ime_active = false
                    }
                    Event::Ime(ImeEvent::DeleteSurrounding { .. }) => composing = true,
                    _ => {}
                }
                composing |= self.ime_active;
            }
        });
        if !ctx.input(|input| input.focused)
            || self.canvas.editing_node().is_some()
            || !ctx.memory(|m| m.has_focus(canvas))
            || self.canvas.engine.captured_button().is_some()
            || self.canvas.active_external_drag().is_some()
            || self.canvas.engine.view().selection().nodes.is_empty()
        {
            return composing;
        }
        enum Action {
            Summary,
            Connector,
            Mindmap(MindmapKeyIntent),
        }
        let mut intents = Vec::new();
        ctx.input_mut(|input| {
            input.events.retain(|event| {
                let Event::Key {
                    key,
                    pressed: true,
                    modifiers: m,
                    repeat,
                    ..
                } = event
                else {
                    return true;
                };
                if !composing && !repeat && m.shift && !m.alt {
                    let command = m.command || m.ctrl || m.mac_cmd;
                    let shortcut = match (*key, command) {
                        (Key::S, _) => Some(Action::Summary),
                        (Key::B, true) | (Key::C, false) => Some(Action::Connector),
                        _ => None,
                    };
                    if let Some(action) = shortcut {
                        intents.push(action);
                        return false;
                    }
                }
                let logical = match key {
                    Key::Enter => LogicalKey::Enter,
                    Key::Tab => LogicalKey::Tab,
                    Key::ArrowUp => LogicalKey::ArrowUp,
                    Key::ArrowDown => LogicalKey::ArrowDown,
                    Key::ArrowLeft => LogicalKey::ArrowLeft,
                    Key::ArrowRight => LogicalKey::ArrowRight,
                    _ => return true,
                };
                let modifiers = ModifiersState::new(m.shift, m.alt, m.ctrl, m.mac_cmd, m.command);
                let sample = KeySample::new(logical, modifiers)
                    .with_composing(composing)
                    .with_repeat(*repeat);
                if let Some(intent) = resolve_mindmap_key(FocusScope::CanvasNode, sample) {
                    intents.push(Action::Mindmap(intent));
                    return false;
                }
                true
            });
        });
        for intent in intents {
            match intent {
                Action::Summary => self.add_summary(),
                Action::Connector => self.cycle_connector(),
                Action::Mindmap(intent) => self.apply_key(intent),
            }
        }
        composing
    }

    pub(crate) fn apply_key(&mut self, intent: MindmapKeyIntent) {
        let view = self.canvas.engine.view();
        let Some(&node) = view.selection().nodes.first() else {
            return;
        };
        if let MindmapKeyIntent::Navigate(direction) = intent {
            if let Some(next) = navigate_branch(&self.store, view, &self.policy(), node, direction)
            {
                self.canvas.select_node(&self.store, Some(next));
                self.reveal_node(next, false);
            }
            return;
        }
        if self.store.graph().nodes[&node].is_container {
            return;
        }
        let command = match intent {
            MindmapKeyIntent::InsertSibling(position) => MindmapCommand::InsertSibling {
                anchor: node,
                position,
                new_node: self.pending_card(),
                side: None,
            },
            MindmapKeyIntent::InsertChild => MindmapCommand::InsertChild {
                parent: node,
                new_node: self.pending_card(),
                side: None,
            },
            MindmapKeyIntent::Outdent => MindmapCommand::Outdent {
                nodes: view.selection().nodes.iter().copied().collect(),
            },
            MindmapKeyIntent::MoveSibling(direction) => {
                MindmapCommand::MoveSibling { node, direction }
            }
            _ => return,
        };
        self.apply_edit(command);
    }
}
