use super::*;
use jellyflow::{ApplyOutcome, CanvasEffects, Selection};

impl FlowCanvasState {
    fn direct_command<T: GraphCommandTarget + ?Sized>(
        &mut self,
        target: &mut T,
        command: impl FnOnce(&mut CanvasEngine, &mut T) -> CanvasEffects,
    ) -> bool {
        if self.is_text_editing() {
            return false;
        }
        self.mutate_engine(|state| {
            let effects = command(&mut state.engine, target);
            let copied = effects.events.contains(&CanvasEvent::ClipboardCopied);
            if copied && let Some(repaint) = &state.repaint_target {
                input::mark_graph_copy(&repaint.ctx, target.document_key());
            }
            let changed = copied || matches!(effects.apply_outcome, Some(ApplyOutcome::Applied(_)));
            state.queue_effects(effects);
            changed
        })
    }

    pub fn undo<T: GraphCommandTarget + ?Sized>(&mut self, target: &mut T) -> bool {
        self.direct_command(target, CanvasEngine::undo)
    }

    pub fn redo<T: GraphCommandTarget + ?Sized>(&mut self, target: &mut T) -> bool {
        self.direct_command(target, CanvasEngine::redo)
    }

    pub fn delete_selection<T: GraphCommandTarget + ?Sized>(&mut self, target: &mut T) -> bool {
        self.direct_command(target, CanvasEngine::delete_selection)
    }

    pub fn cut_selection<T: GraphCommandTarget + ?Sized>(&mut self, target: &mut T) -> bool {
        self.direct_command(target, CanvasEngine::cut_selection)
    }

    pub fn copy_selection<T: GraphCommandTarget + ?Sized>(&mut self, target: &mut T) -> bool {
        self.direct_command(target, CanvasEngine::copy_selection)
    }

    pub fn duplicate_selection<T: GraphCommandTarget + ?Sized>(&mut self, target: &mut T) -> bool {
        self.direct_command(target, CanvasEngine::duplicate_selection)
    }

    pub fn paste_clipboard<T: GraphCommandTarget + ?Sized>(&mut self, target: &mut T) -> bool {
        self.direct_command(target, CanvasEngine::paste_graph_clipboard)
    }

    pub fn dissolve_node<T: GraphCommandTarget + ?Sized>(
        &mut self,
        target: &mut T,
        node: NodeId,
    ) -> ApplyOutcome {
        self.mutate_engine(|state| {
            let outcome = state.engine.dissolve_node(target, node);
            state.record_outcome(target.document_key(), &outcome);
            outcome
        })
    }

    pub fn set_nodes_locked<T: GraphCommandTarget + ?Sized>(
        &mut self,
        target: &mut T,
        nodes: impl IntoIterator<Item = NodeId>,
        locked: bool,
    ) -> ApplyOutcome {
        self.mutate_engine(|state| {
            let outcome =
                state
                    .engine
                    .set_nodes_locked(target, nodes.into_iter().collect(), locked);
            state.record_outcome(target.document_key(), &outcome);
            outcome
        })
    }

    pub fn set_nodes_muted<T: GraphCommandTarget + ?Sized>(
        &mut self,
        target: &mut T,
        nodes: impl IntoIterator<Item = NodeId>,
        muted: bool,
    ) -> ApplyOutcome {
        self.mutate_engine(|state| {
            let outcome = state
                .engine
                .set_nodes_muted(target, nodes.into_iter().collect(), muted);
            state.record_outcome(target.document_key(), &outcome);
            outcome
        })
    }

    fn record_outcome(&mut self, document: DocumentKey, outcome: &ApplyOutcome) {
        if let ApplyOutcome::Applied(receipt) = outcome {
            self.pending_receipts.push((document, receipt.clone()));
            self.wake_focused_canvas();
        }
    }

    pub fn select_node<S: GraphSource + ?Sized>(&mut self, source: &S, node: Option<NodeId>) {
        self.select_nodes(source, node);
    }

    pub fn select_nodes<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        nodes: impl IntoIterator<Item = NodeId>,
    ) -> bool {
        let mut selection = Selection::default();
        selection.nodes.extend(nodes);
        self.set_selection(source, selection)
    }

    pub fn select_edge<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        edge: Option<EdgeId>,
    ) -> bool {
        let mut selection = Selection::default();
        selection.edges.extend(edge);
        self.set_selection(source, selection)
    }

    pub fn clear_selection<S: GraphSource + ?Sized>(&mut self, source: &S) -> bool {
        self.set_selection(source, Selection::default())
    }

    pub fn set_selection<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        mut selection: Selection,
    ) -> bool {
        self.mutate_document(source, |state| {
            selection
                .nodes
                .retain(|&node| state.engine.view().is_node_effectively_visible(node));
            selection.edges.retain(|&edge| source.edge(edge).is_some());
            let before = state.engine.view().selection();
            if *before == selection {
                return false;
            }
            let before = before.clone();
            state.engine.set_selection(source, selection);
            let selection = state.engine.view().selection();
            if before == *selection {
                return false;
            }
            state.queue_events(vec![CanvasEvent::SelectionChanged {
                selection: selection.clone(),
                origin: jellyflow::ChangeOrigin::Programmatic,
            }]);
            true
        })
    }

    // These core operations synchronize their own source and produce ordered effects.
    fn view_command(&mut self, command: impl FnOnce(&mut CanvasEngine) -> CanvasEffects) -> bool {
        self.mutate_engine(|state| {
            let effects = command(&mut state.engine);
            let changed = effects.redraw || !effects.events.is_empty();
            state.queue_effects(effects);
            changed
        })
    }

    pub fn select_all<S: GraphSource + ?Sized>(&mut self, source: &S) -> bool {
        self.view_command(|engine| engine.select_all(source))
    }

    pub fn select_subtree<S: GraphSource + ?Sized>(&mut self, source: &S, root: NodeId) -> bool {
        self.view_command(|engine| engine.select_subtree(source, root))
    }

    pub fn select_container_members<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        container: NodeId,
    ) -> bool {
        self.view_command(|engine| engine.select_container_members(source, container))
    }

    pub fn set_view_collapsed_to_depth<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        max_depth: usize,
        animate: bool,
    ) -> bool {
        self.view_command(|engine| engine.set_view_collapsed_to_depth(source, max_depth, animate))
    }

    pub fn expand_all_view_folds<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        animate: bool,
    ) -> bool {
        self.view_command(|engine| engine.expand_all_view_folds(source, animate))
    }

    pub fn clear_view_fold_overrides<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        animate: bool,
    ) -> bool {
        self.view_command(|engine| engine.clear_view_fold_overrides(source, animate))
    }

    pub fn focus_node_with<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        node: NodeId,
        options: jellyflow::FocusOptions,
    ) -> bool {
        self.view_command(|engine| engine.focus_node_with(source, node, options))
    }

    pub fn fit_subtree<S: GraphSource + ?Sized>(
        &mut self,
        source: &S,
        root: NodeId,
        max_depth: Option<usize>,
        min_zoom: Option<f32>,
        transition: Option<ViewportTransition>,
    ) -> bool {
        self.view_command(|engine| {
            engine.fit_subtree(source, root, max_depth, min_zoom, transition)
        })
    }

    pub fn settle_animations(&mut self) {
        self.mutate_engine(|state| {
            let effects = state.engine.settle_animations();
            state.queue_effects(effects);
        });
    }

    pub fn cancel_active_gesture(&mut self) {
        self.mutate_engine(|state| {
            let effects = state.engine.cancel_active_gesture();
            state.input.reset_after_gesture_cancel();
            state.queue_effects(effects);
        });
    }
}
