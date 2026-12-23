use super::commands::is_shader_node;
use super::{COMMENT_PADDING, ShaderGraphWorkspace};
use crate::model::{ShaderNode, ShaderNodeKind, ShaderStore};
use gpui_kit::{Context, Window};
use jellyflow::{
    AlignAxis, ApplyOutcome, CanvasEngine, DistributeAxis, EdgeId, GraphChange, Node, NodeId,
    container_padding_trbl, plan_align_nodes, plan_distribute_nodes,
};
use jellyflow_layout::{
    ContainerFitGeometry, ContainerFitMode, ContainerFitOptions, EdgeRouteRequest, EdgeRouteResult,
    LayoutAlgorithm, LayoutApplyOptions, LayoutConstraints, LayoutError, LayoutGeometry,
    LayoutRequest, LayoutScratch, LayoutSpacing, StampedLayoutResult,
    apply_stamped_layout_to_engine, fit_containers, layout_stamped_with_scratch, route_edges,
};

impl ShaderGraphWorkspace {
    pub(super) fn run_shoal_dag_layout(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let scratch = &mut self.layout_scratch;
        let result = self.canvas.update(cx, |canvas, canvas_cx| {
            canvas.sync_now(canvas_cx);
            let store_entity = canvas.source().clone();
            let result = store_entity.update(canvas_cx, |store, store_cx| {
                let mut engine = canvas.engine_mut();
                let (stamped, geometry) = solve_shoal_layout_stamped(store, &engine, scratch)?;
                let prepared = stamped.prepare_apply(
                    &engine,
                    store,
                    LayoutApplyOptions::fitted(&geometry, comment_fit_options()),
                )?;
                let report = apply_stamped_layout_to_engine(&mut engine, store, prepared, true)?;
                if matches!(report.apply_outcome, ApplyOutcome::Applied(_)) {
                    store_cx.notify();
                }
                Ok::<_, LayoutError>(report.apply_outcome)
            });
            canvas.with_engine_mut_and_tick(window, canvas_cx, |_, _| ());
            result
        });
        match result {
            Ok(ApplyOutcome::Applied(_)) => {
                self.status_banner =
                    "Applied animated port-aware Shoal compound DAG auto-layout.".into();
                self.reconcile_document(cx);
            }
            Ok(ApplyOutcome::Rejected(error)) => {
                self.status_banner = format!("Cannot compute Shoal layout: {error}");
            }
            Err(error) => self.status_banner = format!("Cannot compute Shoal layout: {error}"),
            Ok(_) => return,
        }
        cx.notify();
    }

    pub(super) fn route_wire(&mut self, edge: EdgeId, window: &mut Window, cx: &mut Context<Self>) {
        let result = self.canvas.update(cx, |c, cx| {
            c.apply_layout_animated(window, cx, |src, view| {
                let request = EdgeRouteRequest::new([edge])
                    .with_geometry(LayoutGeometry::from_view(src, view));
                route_edges(src, &request).map(EdgeRouteResult::into_changes)
            })
        });
        match result {
            Ok(true) => self.status_banner = "Routed wire around cards.".into(),
            Err(error) => self.status_banner = format!("Cannot route wire: {error}"),
            _ => {}
        }
    }

    pub(super) fn run_alignment(
        &mut self,
        alignment: AlignAxis,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let targets = self.alignment_targets(cx);
        if targets.len() < 2 {
            self.status_banner = "Select 2+ shader nodes to align.".into();
            cx.notify();
            return;
        }
        let applied = self.canvas.update(cx, |c, cx| {
            c.apply_layout_animated(window, cx, |src, view| {
                let Some(batch) = plan_align_nodes(src, view, &src.policy(), &targets, alignment)
                else {
                    return Ok::<_, ()>(Vec::new());
                };
                let mut changes = batch.changes;
                if let Some(GraphChange::MoveNodes(moves)) = changes
                    .iter()
                    .find(|change| matches!(change, GraphChange::MoveNodes(_)))
                {
                    let geometry = ContainerFitGeometry::after_moves(src, view, moves);
                    changes.extend(fit_containers(src, &geometry, &comment_fit_options()));
                }
                Ok(changes)
            })
        });
        if let Ok(true) = applied {
            self.status_banner = format!("Aligned {} selected nodes cleanly.", targets.len());
            self.reconcile_document(cx);
            cx.notify();
        }
    }

    pub(super) fn run_distribute(
        &mut self,
        axis: DistributeAxis,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let targets = self.alignment_targets(cx);
        if targets.len() < 3 {
            self.status_banner = "Select 3+ shader nodes to distribute evenly.".into();
            cx.notify();
            return;
        }
        let applied = self.canvas.update(cx, |c, cx| {
            c.apply_layout_animated(window, cx, |src, view| {
                let Some(batch) = plan_distribute_nodes(src, view, &src.policy(), &targets, axis)
                else {
                    return Ok::<_, ()>(Vec::new());
                };
                let mut changes = batch.changes;
                if let Some(GraphChange::MoveNodes(moves)) = changes
                    .iter()
                    .find(|change| matches!(change, GraphChange::MoveNodes(_)))
                {
                    let geometry = ContainerFitGeometry::after_moves(src, view, moves);
                    changes.extend(fit_containers(src, &geometry, &comment_fit_options()));
                }
                Ok(changes)
            })
        });
        if let Ok(true) = applied {
            self.status_banner = format!("Distributed {} selected nodes evenly.", targets.len());
            self.reconcile_document(cx);
            cx.notify();
        }
    }

    pub(super) fn wrap_selection_in_group(&mut self, cx: &mut Context<Self>) {
        let selected = self.alignment_targets(cx);
        if selected.is_empty() {
            self.status_banner = "Select 1+ shader nodes to wrap in a Comment Group frame.".into();
            cx.notify();
            return;
        }
        let padding = container_padding_trbl(
            COMMENT_PADDING.top,
            COMMENT_PADDING.right,
            COMMENT_PADDING.bottom,
            COMMENT_PADDING.left,
        );
        let res = self.canvas.update(cx, |canvas, canvas_cx| {
            canvas.sync_now(canvas_cx);
            let store_entity = canvas.source().clone();
            let engine = canvas.engine();
            store_entity.update(canvas_cx, |store, store_cx| {
                let result =
                    store.group_into_container(engine.view(), &selected, padding, |plan| {
                        Node::new(
                            "comment_group",
                            plan.bounds.origin,
                            ShaderNode {
                                title: "Custom Shader Group".into(),
                                subtitle: String::new(),
                                kind: ShaderNodeKind::CommentGroup,
                                param_a: 0.0,
                                param_a_label: "",
                                param_a_range: (0.0, 1.0, 0.1),
                                param_b: 0.0,
                                param_b_label: "",
                                param_b_range: (0.0, 1.0, 0.1),
                            },
                        )
                    });
                if matches!(result, Ok(Some(_))) {
                    store_cx.notify();
                }
                result
            })
        });
        if matches!(res, Ok(Some(_))) {
            self.status_banner = format!(
                "Grouped {} shader node(s) into a Comment Frame (1 atomic Undo).",
                selected.len()
            );
            cx.notify();
        }
    }

    /// Returns strictly the currently selected non-container nodes (never silently moves unselected nodes).
    pub(super) fn alignment_targets(&self, cx: &Context<Self>) -> Vec<NodeId> {
        let c = self.canvas.read(cx);
        let g = self.store.read(cx).graph();
        c.selection()
            .nodes
            .into_iter()
            .filter(|id| is_shader_node(g, id))
            .collect()
    }
}

pub(super) fn comment_fit_options() -> ContainerFitOptions {
    ContainerFitOptions::new(ContainerFitMode::Tight, COMMENT_PADDING)
}

pub(super) fn solve_shoal_layout_stamped(
    store: &ShaderStore,
    engine: &CanvasEngine,
    scratch: &mut LayoutScratch,
) -> Result<(StampedLayoutResult, LayoutGeometry), LayoutError> {
    let geometry = LayoutGeometry::from_view(store, engine.view());
    let mut request = LayoutRequest::shoal()
        .with_geometry(geometry.clone())
        .with_constraints(LayoutConstraints::default().with_group_padding(COMMENT_PADDING));
    if let LayoutAlgorithm::Shoal(options) = &mut request.algorithm {
        options.spacing = LayoutSpacing {
            nodesep: 32.0,
            ranksep: 72.0,
            edgesep: 20.0,
        };
    }
    let stamped = layout_stamped_with_scratch(store, &request, Some(engine), scratch)?;
    Ok((stamped, geometry))
}
