use super::{ShaderGraphWorkspace, StudioAction};
use crate::model::{NodeTemplate, ShaderGraph, ShaderStore};
use gpui_kit::{Context, Window};
use jellyflow::{CanvasPoint, EdgeId, NodeId, ViewportTransition};
use jellyflow_layout::NodeAlignment;

impl ShaderGraphWorkspace {
    pub(super) fn dissolve_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let selected = self.canvas.read(cx).selection().nodes;
        if !selected.is_empty() {
            self.run_action(
                &StudioAction::Dissolve(selected.into_iter().collect()),
                window,
                cx,
            );
        }
    }

    pub(super) fn run_action(
        &mut self,
        action: &StudioAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.context_menu = None;
        self.focus_canvas(window, cx);
        match action {
            StudioAction::Rename(node) => self.begin_rename(*node, window, cx),
            StudioAction::Mute(nodes, muted) => {
                let result = self.store.update(cx, |store, cx| {
                    let result = store.set_nodes_muted(nodes.iter().copied(), *muted);
                    if matches!(result, Ok(true)) {
                        cx.notify();
                    }
                    result
                });
                if let Err(error) = result {
                    self.status_banner = format!("Cannot change bypass: {error}");
                }
            }
            StudioAction::Lock(nodes, locked) => {
                let result = self.store.update(cx, |store, cx| {
                    let result = store.set_nodes_locked(nodes.iter().copied(), *locked);
                    if matches!(result, Ok(true)) {
                        cx.notify();
                    }
                    result
                });
                if let Err(error) = result {
                    self.status_banner = format!("Cannot change lock: {error}");
                }
            }
            StudioAction::Dissolve(nodes) => {
                let result = self.store.update(cx, |store, cx| {
                    let result = dissolve_shader_nodes(store, nodes);
                    if result.is_ok() {
                        cx.notify();
                    }
                    result
                });
                self.status_banner = match result {
                    Ok(()) => format!(
                        "Dissolved {} node(s). Undo restores the original wiring.",
                        nodes.len()
                    ),
                    Err(error) => format!("Cannot dissolve node: {error}"),
                };
            }
            StudioAction::DeleteNodes(nodes) => {
                self.delete_graph_items(nodes.iter().copied(), [], cx)
            }
            StudioAction::DeleteWire(edge) => self.delete_graph_items([], [*edge], cx),
            StudioAction::InsertReroute(edge, pos) => {
                if let Some(pos) = pos.to_canvas_point(self.canvas.read(cx).viewport()) {
                    self.insert_reroute_on_edge(*edge, pos, cx);
                }
            }
            StudioAction::RouteWire(edge) => self.route_wire(*edge, window, cx),
            StudioAction::AddNode(template, pos) => self.spawn_node(*template, *pos, cx),
            StudioAction::Align => self.run_alignment(NodeAlignment::Left, window, cx),
            StudioAction::Group => self.wrap_selection_in_group(cx),
            StudioAction::Layout => self.run_shoal_dag_layout(window, cx),
            StudioAction::Fit => self.canvas.update(cx, |canvas, cx| {
                canvas.fit_view(46.0, Some(ViewportTransition::FAST), window, cx);
            }),
        }
        self.reconcile_document(cx);
        cx.notify();
    }

    fn delete_graph_items(
        &mut self,
        nodes: impl IntoIterator<Item = NodeId>,
        edges: impl IntoIterator<Item = EdgeId>,
        cx: &mut Context<Self>,
    ) {
        self.store.update(cx, |store, cx| {
            if store.delete(nodes, edges).changed {
                cx.notify();
            }
        });
    }

    pub(super) fn spawn_standalone_node(&mut self, template: NodeTemplate, cx: &mut Context<Self>) {
        self.spawn_counter += 1;
        let offset = (self.spawn_counter % 6) as f32 * 28.0;
        let pos = CanvasPoint::new(620.0 + offset, 430.0 + offset * 0.6);
        self.spawn_node(template, pos, cx);
    }

    fn spawn_node(&mut self, template: NodeTemplate, pos: CanvasPoint, cx: &mut Context<Self>) {
        let (node, ports) = template.build_node_and_ports(pos);
        let new_nid = node.id;
        let res = self.store.update(cx, |s, src_cx| {
            let r = s.add_node_with_ports(node, ports);
            if r.is_ok() {
                src_cx.notify();
            }
            r
        });
        if res.is_ok() {
            self.canvas.update(cx, |c, cx| {
                let _ = c.select_node(Some(new_nid), cx);
            });
            self.status_banner = format!(
                "Added {} — drag it directly onto any compatible wire to splice it inline!",
                template.label()
            );
            self.reconcile_document(cx);
            cx.notify();
        }
    }
}

pub(super) fn is_shader_node(graph: &ShaderGraph, id: &NodeId) -> bool {
    graph
        .nodes
        .get(id)
        .is_some_and(|node| !node.data.is_comment_group())
}

pub(super) fn node_state_actions(
    graph: &ShaderGraph,
    nodes: &[NodeId],
) -> [(&'static str, StudioAction); 4] {
    let all_muted = nodes
        .iter()
        .all(|id| graph.nodes.get(id).is_some_and(|node| node.muted));
    let all_locked = nodes.iter().all(|id| {
        graph
            .nodes
            .get(id)
            .is_some_and(|node| node.draggable == Some(false))
    });
    [
        (
            if all_muted { "Unmute" } else { "Mute" },
            StudioAction::Mute(nodes.to_vec(), !all_muted),
        ),
        (
            if all_locked { "Unlock" } else { "Lock" },
            StudioAction::Lock(nodes.to_vec(), !all_locked),
        ),
        ("Dissolve", StudioAction::Dissolve(nodes.to_vec())),
        ("Delete", StudioAction::DeleteNodes(nodes.to_vec())),
    ]
}

pub(super) fn dissolve_shader_nodes(
    store: &mut ShaderStore,
    nodes: &[NodeId],
) -> Result<(), jellyflow::StoreError> {
    if nodes.is_empty() {
        return Ok(());
    }
    if let [node] = nodes {
        store.dissolve_node(*node)?;
        return Ok(());
    }
    store.transaction(|tx| {
        for &node in nodes {
            tx.dissolve_node(node)?;
        }
        Ok(())
    })
}
