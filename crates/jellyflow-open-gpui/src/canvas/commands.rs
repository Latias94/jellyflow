use jellyflow::{CanvasKeyAction, CanvasPoint, EdgeId, GraphChange, NodeId};
use open_gpui::{App, Context};

use super::{CanvasDataSource, GraphCanvas};

impl<S: CanvasDataSource + 'static> GraphCanvas<S> {
    /// Resets a custom midpoint bend (`EdgeRoute::center = None`) on `edge_id` as one undo step.
    pub fn reset_edge_bend(&mut self, edge_id: EdgeId, cx: &mut Context<Self>) -> bool {
        let Some(route) = self.source.read(cx).edge(edge_id).map(|e| e.route) else {
            return false;
        };
        if route.center().is_none() {
            return false;
        }
        self.apply_changes(
            &[GraphChange::SetEdgeRoute {
                edge: edge_id,
                route: route.with_center(None),
            }],
            cx,
        );
        true
    }

    /// Copies the currently selected nodes (and internal edges) via `CanvasDataSource`.
    pub fn copy_selection(&mut self, cx: &mut Context<Self>) -> bool {
        let nodes: Vec<NodeId> = self.view.borrow().selection.nodes.iter().copied().collect();
        if nodes.is_empty() {
            return false;
        }
        self.source.update(cx, |src, _| src.copy_selection(&nodes))
    }

    /// Pastes the clipboard subgraph and selects the newly inserted elements.
    pub fn paste(&mut self, cx: &mut Context<Self>) -> bool {
        let created = self.source.update(cx, |src, cx| {
            let res = src.paste_clipboard(CanvasPoint::new(36.0, 36.0));
            if res.as_ref().is_some_and(|(n, _)| !n.is_empty()) {
                cx.notify();
            }
            res
        });
        self.select_created_subgraph(created, cx)
    }

    /// Duplicates the currently selected nodes (and internal edges) and selects the new copies.
    pub fn duplicate_selection(&mut self, cx: &mut Context<Self>) -> bool {
        let nodes: Vec<NodeId> = self.view.borrow().selection.nodes.iter().copied().collect();
        if nodes.is_empty() {
            return false;
        }
        let created = self.source.update(cx, |src, cx| {
            let res = src.duplicate_selection(&nodes, CanvasPoint::new(36.0, 36.0));
            if res.as_ref().is_some_and(|(n, _)| !n.is_empty()) {
                cx.notify();
            }
            res
        });
        self.select_created_subgraph(created, cx)
    }

    fn select_created_subgraph(
        &mut self,
        created: Option<(Vec<NodeId>, Vec<EdgeId>)>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some((new_nodes, new_edges)) = created else {
            return false;
        };
        if new_nodes.is_empty() {
            return false;
        }
        self.sync_from_source(cx);
        {
            let mut view = self.view.borrow_mut();
            view.selection.clear();
            view.selection.nodes.extend(new_nodes);
            view.selection.edges.extend(new_edges);
        }
        cx.notify();
        true
    }

    pub fn undo(&mut self, cx: &mut Context<Self>) -> bool {
        let changed = self.source.update(cx, |src, cx| {
            let ok = src.undo();
            if ok {
                cx.notify();
            }
            ok
        });
        if changed {
            self.sync_from_source(cx);
            cx.notify();
        }
        changed
    }

    pub fn redo(&mut self, cx: &mut Context<Self>) -> bool {
        let changed = self.source.update(cx, |src, cx| {
            let ok = src.redo();
            if ok {
                cx.notify();
            }
            ok
        });
        if changed {
            self.sync_from_source(cx);
            cx.notify();
        }
        changed
    }

    pub fn apply_changes(&mut self, changes: &[GraphChange], cx: &mut Context<Self>) {
        if changes.is_empty() {
            return;
        }
        self.source.update(cx, |src, cx| {
            src.apply_changes(changes);
            cx.notify();
        });
        self.sync_from_source(cx);
        cx.notify();
    }

    /// Selects all visible elements allowed by the source policy.
    pub fn select_all(&mut self, cx: &mut Context<Self>) {
        let source = self.source.read(cx);
        let effects = self.session.borrow_mut().on_key_action(
            source,
            &mut self.view.borrow_mut(),
            CanvasKeyAction::SelectAll,
            &source.policy(),
        );
        if effects.needs_redraw {
            cx.notify();
        }
    }

    pub fn clear_selection(&mut self, cx: &mut Context<Self>) {
        let mut view = self.view.borrow_mut();
        if !view.selection.is_empty() {
            view.selection.clear();
            cx.notify();
        }
    }

    pub(super) fn sync_from_source(&mut self, cx: &App) {
        let src = self.source.read(cx);
        let rev = src.revision();
        if rev.is_some() && self.last_synced_revision == rev {
            return;
        }
        self.last_synced_revision = rev;
        self.view.borrow_mut().sync_graph(src);
        self.session.borrow_mut().controller_mut().prune_hover(src);

        self.mounted_nodes.retain(|&id, (kind, _)| {
            src.node(id)
                .is_some_and(|n| n.kind.as_ref() == kind.as_str())
        });
        self.edge_cache
            .borrow_mut()
            .retain_edges(|id| src.edge(*id).is_some());
    }
}
