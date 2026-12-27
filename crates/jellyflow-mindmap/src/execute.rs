use crate::{
    ContainerDropPlacement, MindmapCommand, MindmapCommitReport, MindmapError, MindmapPlan,
    MindmapPolicy, PendingNodeSpec, plan_mindmap_command,
};
use jellyflow::{
    ApplyOutcome, CanvasPoint, CanvasView, CommitError, DropCommitOutcome, DropIntent, DropRequest,
    GraphCommandTarget, GraphSource, GraphStore, GraphTransaction, Node, node_bounds_checked,
};
use jellyflow_layout::{LayoutGeometry, LayoutScratch};

/// Commit one command and one undo entry. The factory supplies the kind and payload.
/// Validation of revision stamps happens against the store before opening its unversioned view.
pub fn apply_mindmap_command<N: Clone, E: Clone + Default, P: Clone, FNode>(
    store: &mut GraphStore<N, E, P>,
    policy: &MindmapPolicy,
    geometry: &LayoutGeometry,
    scratch: &mut LayoutScratch,
    command: &MindmapCommand,
    make_node: FNode,
) -> Result<ApplyOutcome, MindmapError>
where
    FNode: FnMut(&PendingNodeSpec) -> Node<N>,
{
    apply_mindmap_command_with_plan(store, policy, geometry, scratch, command, make_node)
        .map(|(_, outcome)| outcome)
}

/// Plan once and return the exact edit committed with its selection and editing hints.
pub fn apply_mindmap_command_with_plan<N: Clone, E: Clone + Default, P: Clone, FNode>(
    store: &mut GraphStore<N, E, P>,
    policy: &MindmapPolicy,
    geometry: &LayoutGeometry,
    scratch: &mut LayoutScratch,
    command: &MindmapCommand,
    make_node: FNode,
) -> Result<(MindmapPlan, ApplyOutcome), MindmapError>
where
    FNode: FnMut(&PendingNodeSpec) -> Node<N>,
{
    let (plan, nodes) =
        crate::planner::plan_with_factory(store, policy, geometry, scratch, command, make_node)?;
    let outcome = commit_nodes(store, &plan, nodes)?;
    Ok((plan, outcome))
}

/// Plan once with the host's node factory, then commit and synchronize one local receipt.
/// Planning errors return early. The report includes pane and transaction rejections.
#[allow(clippy::too_many_arguments)]
pub fn apply_mindmap_command_to_engine<N: Clone, E: Clone + Default, P: Clone, FNode>(
    engine: &mut jellyflow::CanvasEngine,
    store: &mut GraphStore<N, E, P>,
    policy: &MindmapPolicy,
    geometry: &LayoutGeometry,
    scratch: &mut LayoutScratch,
    command: &MindmapCommand,
    make_node: FNode,
    animate: bool,
) -> Result<MindmapCommitReport, MindmapError>
where
    FNode: FnMut(&PendingNodeSpec) -> Node<N>,
{
    let (plan, nodes) =
        crate::planner::plan_with_factory(store, policy, geometry, scratch, command, make_node)?;
    Ok(crate::commit::apply_mindmap_plan_to_engine_with(
        engine,
        store,
        &plan,
        animate,
        |store, plan| {
            commit_nodes(store, plan, nodes)
                .unwrap_or_else(|e| ApplyOutcome::Rejected(commit_error(e)))
        },
    ))
}

/// Controlled stores validate the stamped batch before writing, create all records with
/// PendingNodePlacement::into_node, then apply its edits and return one atomic receipt.
pub trait MindmapCommitTarget: GraphCommandTarget {
    fn commit_mindmap_plan(&mut self, plan: &MindmapPlan) -> ApplyOutcome;
}

/// Dispatch a prepared edit to a controlled store after checking its read preconditions.
pub fn apply_mindmap_plan_to<T: MindmapCommitTarget + ?Sized>(
    target: &mut T,
    plan: &MindmapPlan,
) -> ApplyOutcome {
    if let Err(error) = plan.validate_for(target) {
        return ApplyOutcome::Rejected(error);
    }
    target.commit_mindmap_plan(plan)
}

impl<N: Clone + Default, E: Clone + Default, P: Clone> MindmapCommitTarget for GraphStore<N, E, P> {
    fn commit_mindmap_plan(&mut self, plan: &MindmapPlan) -> ApplyOutcome {
        let nodes = plan
            .create_nodes
            .iter()
            .map(|p| Node::new("mindmap", p.pos, N::default()));
        commit_nodes(self, plan, nodes).unwrap_or_else(|e| ApplyOutcome::Rejected(commit_error(e)))
    }
}

fn commit_nodes<N: Clone, E: Clone + Default, P: Clone>(
    store: &mut GraphStore<N, E, P>,
    plan: &MindmapPlan,
    nodes: impl IntoIterator<Item = Node<N>>,
) -> Result<ApplyOutcome, MindmapError> {
    plan.validate_for(store)?;
    store.try_transaction_receipt(|tx| -> Result<(), MindmapError> {
        for (p, node) in plan.create_nodes.iter().zip(nodes) {
            tx.add_node_with_ports(p.apply_to_node(node), [])?;
        }
        tx.apply_changes(&plan.changes)?;
        Ok(())
    })
}

fn commit_error(error: MindmapError) -> CommitError {
    match error {
        MindmapError::Commit(e) => e,
        MindmapError::Store(e) => e.into(),
        e => CommitError::Validation(e.to_string()),
    }
}

/// Adapter callback. A merge handler owns its domain mutation inside the same transaction.
/// Return None from the external factory to let the host handle an unknown payload.
pub fn handle_mindmap_drop<N: Clone, E: Clone + Default, P: Clone, FMerge, FExternal>(
    store: &mut GraphStore<N, E, P>,
    policy: &MindmapPolicy,
    geometry: &LayoutGeometry,
    scratch: &mut LayoutScratch,
    request: DropRequest,
    merge: FMerge,
    external: FExternal,
) -> DropCommitOutcome
where
    FMerge: FnOnce(&mut GraphTransaction<'_, N, E, P>, &DropRequest) -> Result<(), MindmapError>,
    FExternal: FnOnce(&DropRequest) -> Option<Node<N>>,
{
    commit_drop(store, policy, geometry, scratch, request, merge, external).0
}

/// Use inside the core drop callback. Return the first value to the engine and retain the
/// committed plan to call [crate::MindmapCommitReport::after_drop] once dispatch releases the pane.
pub fn handle_mindmap_drop_detailed<N: Clone, E: Clone + Default, P: Clone, FMerge, FExternal>(
    store: &mut GraphStore<N, E, P>,
    policy: &MindmapPolicy,
    view: &CanvasView,
    scratch: &mut LayoutScratch,
    request: DropRequest,
    merge: FMerge,
    external: FExternal,
) -> (DropCommitOutcome, Option<MindmapPlan>)
where
    FMerge: FnOnce(&mut GraphTransaction<'_, N, E, P>, &DropRequest) -> Result<(), MindmapError>,
    FExternal: FnOnce(&DropRequest) -> Option<Node<N>>,
{
    let geometry = LayoutGeometry::from_view(store, view);
    let (outcome, mut plan) =
        commit_drop(store, policy, &geometry, scratch, request, merge, external);
    if let Some(plan) = &mut plan {
        let owners = plan
            .projected_positions
            .keys()
            .chain(plan.projected_container_rects.keys())
            .chain(&plan.affected_roots)
            .copied()
            .chain(plan.create_nodes.iter().filter_map(|p| p.spec.container))
            .map(|id| {
                (
                    id,
                    (view.is_node_projected(id), view.projected_layout_owner(id)),
                )
            })
            .collect();
        plan.drop_projection = Some(crate::command::DropProjection {
            policy: view.layout_coordinate_policy(),
            owners,
        });
    }
    (outcome, plan)
}

fn commit_drop<N: Clone, E: Clone + Default, P: Clone, FMerge, FExternal>(
    store: &mut GraphStore<N, E, P>,
    policy: &MindmapPolicy,
    geometry: &LayoutGeometry,
    scratch: &mut LayoutScratch,
    request: DropRequest,
    merge: FMerge,
    external: FExternal,
) -> (DropCommitOutcome, Option<MindmapPlan>)
where
    FMerge: FnOnce(&mut GraphTransaction<'_, N, E, P>, &DropRequest) -> Result<(), MindmapError>,
    FExternal: FnOnce(&DropRequest) -> Option<Node<N>>,
{
    match accepts_drop(store, &request) {
        Ok(true) => {}
        Ok(false) => return (DropCommitOutcome::Unhandled, None),
        Err(error) => return (DropCommitOutcome::Rejected(error), None),
    }
    let mut committed_plan = None;
    let outcome = if let DropIntent::MergeInto { target } = request.preview.intent {
        store.try_transaction_receipt(|tx| {
            let mut changed_nodes = vec![target];
            for &id in &request.drag_roots {
                if let Some(parent) = tx.as_source().node(id).and_then(|n| n.hierarchy_parent()) {
                    changed_nodes.push(parent);
                }
            }
            merge(tx, &request)?;
            changed_nodes.retain(|&id| id == target || tx.as_source().node(id).is_some());
            let command = MindmapCommand::ReflowOnSizeChange {
                changed_nodes,
                anchor: None,
            };
            let plan = plan_mindmap_command(&tx.as_source(), policy, geometry, scratch, &command)?;
            tx.apply_changes(&plan.changes)?;
            committed_plan = Some(plan);
            Ok::<_, MindmapError>(())
        })
    } else {
        let node = if request.external_payload_id.is_some() {
            let Some(node) = external(&request) else {
                return (DropCommitOutcome::Unhandled, None);
            };
            Some(node)
        } else {
            None
        };
        let pending = node.as_ref().map(|node| {
            let size = node.sizing.resolve(
                geometry.node_sizes.get(&node.id).copied(),
                policy.default_card_size,
            );
            let mut spec = PendingNodeSpec::new(node.id, size);
            spec.sizing = node.sizing;
            spec.origin = node.origin;
            spec.container = node.container;
            spec.collapsed = node.collapsed;
            spec.extent = node.extent;
            spec.expand_container = node.expand_container;
            spec.branch_connector = node.branch_connector;
            spec.branch_summary.clone_from(&node.branch_summary);
            (spec, Some(node.pos))
        });
        match plan_drop(store, policy, geometry, scratch, &request, pending) {
            Ok(Some(plan)) => {
                let outcome = commit_nodes(store, &plan, node);
                committed_plan = Some(plan);
                outcome
            }
            Ok(None) => return (DropCommitOutcome::Unhandled, None),
            Err(error) => Err(error),
        }
    };
    let outcome = outcome.unwrap_or_else(|e| ApplyOutcome::Rejected(commit_error(e)));
    if !matches!(outcome, ApplyOutcome::Applied(_)) {
        committed_plan = None;
    }
    let drop = match outcome {
        ApplyOutcome::Applied(receipt) => DropCommitOutcome::Committed {
            receipt,
            semantic_completed: true,
        },
        ApplyOutcome::Rejected(e) => DropCommitOutcome::Rejected(e),
        _ => DropCommitOutcome::Noop,
    };
    (drop, committed_plan)
}

/// A drop uses the same atomic creation and edit protocol as a keyboard command.
pub type MindmapDropPlan = MindmapPlan;

/// Plan an internal move or an external insertion using the synchronized pane.
/// Supply a card specification for an external payload. Invalid requests and host-owned intents
/// return None. Use try_plan_external_mindmap_drop to distinguish rejection from fallback.
pub fn plan_external_mindmap_drop<S: GraphSource + ?Sized>(
    source: &S,
    view: &CanvasView,
    request: &DropRequest,
    policy: &MindmapPolicy,
    scratch: &mut LayoutScratch,
    external: Option<PendingNodeSpec>,
) -> Option<MindmapDropPlan> {
    try_plan_external_mindmap_drop(source, view, request, policy, scratch, external)
        .ok()
        .flatten()
}

/// Validate before reading pane geometry. Only Ok(None) permits host fallback.
pub fn try_plan_external_mindmap_drop<S: GraphSource + ?Sized>(
    source: &S,
    view: &CanvasView,
    request: &DropRequest,
    policy: &MindmapPolicy,
    scratch: &mut LayoutScratch,
    external: Option<PendingNodeSpec>,
) -> Result<Option<MindmapDropPlan>, MindmapError> {
    try_plan_external_mindmap_drop_with_position(
        source, view, request, policy, scratch, external, None,
    )
}

/// Plan a controlled drop with the same document-space anchor a node factory
/// would supply. The preserve-position policy uses this anchor when finite.
pub fn try_plan_external_mindmap_drop_with_position<S: GraphSource + ?Sized>(
    source: &S,
    view: &CanvasView,
    request: &DropRequest,
    policy: &MindmapPolicy,
    scratch: &mut LayoutScratch,
    external: Option<PendingNodeSpec>,
    provided_position: Option<CanvasPoint>,
) -> Result<Option<MindmapDropPlan>, MindmapError> {
    if !accepts_drop(source, request)?
        || matches!(request.preview.intent, DropIntent::MergeInto { .. })
    {
        return Ok(None);
    }
    let geometry = LayoutGeometry::from_view(source, view);
    let pending = external.map(|spec| (spec, provided_position));
    plan_drop(source, policy, &geometry, scratch, request, pending)
}

fn accepts_drop<S: GraphSource + ?Sized>(
    source: &S,
    request: &DropRequest,
) -> Result<bool, CommitError> {
    if matches!(
        request.preview.intent,
        DropIntent::CustomRegion { .. }
            | DropIntent::AttachToEdge { .. }
            | DropIntent::SpliceEdge { .. }
    ) {
        return Ok(false);
    }
    request.default_batch.validate(source)?;
    Ok(true)
}

fn plan_drop<S: GraphSource + ?Sized>(
    source: &S,
    policy: &MindmapPolicy,
    geometry: &LayoutGeometry,
    scratch: &mut LayoutScratch,
    request: &DropRequest,
    pending: Option<(PendingNodeSpec, Option<CanvasPoint>)>,
) -> Result<Option<MindmapDropPlan>, MindmapError> {
    if request.external_payload_id.is_none() {
        if matches!(request.preview.intent, DropIntent::Canvas { .. })
            && !request.drag_roots.is_empty()
            && request
                .drag_roots
                .iter()
                .chain(&request.dragging_nodes)
                .all(|&id| geometry.is_coordinate_locked(id))
        {
            return Ok(None);
        }
        return plan_mindmap_command(
            source,
            policy,
            geometry,
            scratch,
            &MindmapCommand::Drop(request.clone()),
        )
        .map(Some);
    }
    let Some((spec, provided)) = pending else {
        return Ok(None);
    };
    let mut pos = provided.or(request.drop_canvas_pos).unwrap_or_default();
    let mut preserved_pos = None;
    if let DropIntent::Canvas { pos: at } | DropIntent::DetachBranch { pos: at } =
        request.preview.intent
    {
        pos = at;
    }
    if let DropIntent::InsideContainer { container } = request.preview.intent
        && let Some(frame) = source.node(container)
    {
        if policy.container_drop_placement == ContainerDropPlacement::PreserveProvidedPosition
            && let Some(anchor) = provided.filter(|point| point.is_finite())
        {
            pos = anchor;
            if geometry.is_coordinate_locked(container) {
                let resting = geometry
                    .node_position(source, container)
                    .ok_or(jellyflow::StoreError::InvalidGeometry)?;
                pos = resting + (anchor - frame.pos);
                preserved_pos = Some(anchor);
            }
        } else {
            let size = frame.sizing.resolve(
                geometry.node_sizes.get(&container).copied(),
                policy.default_card_size,
            );
            let Some(rect) = (!geometry.is_container_collapsed(&frame))
                .then_some(request.preview.target_rect)
                .flatten()
                .filter(|r| r.is_positive_finite())
                .or_else(|| geometry.view_container_rects.get(&container).copied())
                .or_else(|| {
                    node_bounds_checked(
                        geometry.node_position(source, container)?,
                        size,
                        frame.origin,
                    )
                })
            else {
                return Err(jellyflow::StoreError::InvalidGeometry.into());
            };
            let card = spec.resolved_size();
            if !card.is_positive_finite() {
                return Err(jellyflow::StoreError::InvalidGeometry.into());
            }
            let release = request
                .drop_canvas_pos
                .filter(|&pos| rect.contains_point(pos));
            pos = clamped_drop_position(rect, card, spec.origin, release);
            // Unlocked drafts use document coordinates. Locked frames stay in pane space through fitting.
            if !geometry.is_coordinate_locked(container)
                && let Some(&rest) = geometry.view_positions.get(&container)
            {
                pos = frame.pos + (pos - rest);
            }
        }
    }
    crate::planner::plan_pending_drop(
        source,
        policy,
        geometry,
        scratch,
        request.clone(),
        (spec, pos),
        preserved_pos,
    )
    .map(Some)
}

pub(crate) fn clamped_drop_position(
    rect: jellyflow::CanvasRect,
    card: jellyflow::CanvasSize,
    origin: (f32, f32),
    release: Option<CanvasPoint>,
) -> CanvasPoint {
    let (origin_x, origin_y) = jellyflow::model::normalized_origin(origin);
    CanvasPoint::new(
        clamped_drop_axis(
            rect.left(),
            rect.size.width,
            card.width,
            origin_x,
            release.map(|p| p.x),
        ),
        clamped_drop_axis(
            rect.top(),
            rect.size.height,
            card.height,
            origin_y,
            release.map(|p| p.y),
        ),
    )
}

fn clamped_drop_axis(start: f32, span: f32, size: f32, origin: f32, release: Option<f32>) -> f32 {
    let card = f64::from(size.min(span));
    let min = f64::from(start) + card * f64::from(origin);
    let max = min + (f64::from(span) - card);
    let anchor = release.map_or(min.midpoint(max), |pos| f64::from(pos).clamp(min, max));
    let rounded = anchor as f32;
    // At a clamped edge, round into the available band when it contains a
    // representable anchor. The final rectangle check runs after frame fitting.
    let inward = if f64::from(rounded) < min {
        rounded.next_up()
    } else if f64::from(rounded) > max {
        rounded.next_down()
    } else {
        rounded
    };
    if (min..=max).contains(&f64::from(inward)) {
        inward
    } else {
        rounded
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jellyflow::{CanvasRect, CanvasSize, ChangeBatch, DropPreview, Graph};

    #[test]
    fn external_drop_onto_collapsed_container_clamps_to_expanded_bounds() {
        let mut graph: Graph = Graph::new();
        let frame = graph.add_node(
            Node::container_frame(
                "frame",
                CanvasRect::new(
                    CanvasPoint::new(100.0, 100.0),
                    CanvasSize::new(300.0, 220.0),
                ),
                (),
            )
            .with_container_collapsed(true),
        );
        let mut store = GraphStore::new(graph);
        let policy = MindmapPolicy::default();
        let mut geometry = LayoutGeometry::default()
            .with_collapsed_containers([(frame, CanvasSize::new(140.0, 36.0))]);
        geometry.default_node_size = CanvasSize::new(120.0, 60.0);
        let mut scratch = LayoutScratch::default();
        let preview = DropPreview::new(
            DropIntent::InsideContainer { container: frame },
            Some(frame),
            Some(CanvasRect::new(
                CanvasPoint::new(100.0, 100.0),
                CanvasSize::new(140.0, 36.0),
            )),
        );
        let mut request = DropRequest::new(
            preview,
            Vec::new(),
            Vec::new(),
            CanvasPoint::default(),
            CanvasPoint::default(),
            Some("clip-1".into()),
            ChangeBatch::default(),
        );
        request.drop_canvas_pos = Some(CanvasPoint::new(120.0, 118.0));

        let outcome = handle_mindmap_drop(
            &mut store,
            &policy,
            &geometry,
            &mut scratch,
            request,
            |_, _| Ok(()),
            |_| {
                Some(
                    Node::new("dropped", CanvasPoint::default(), ())
                        .with_fixed_size(CanvasSize::new(100.0, 80.0))
                        .with_origin((0.5, 0.5)),
                )
            },
        );
        assert!(
            matches!(
                outcome,
                DropCommitOutcome::Committed {
                    semantic_completed: true,
                    ..
                }
            ),
            "{outcome:?}"
        );
        let dropped = store
            .graph()
            .nodes
            .values()
            .find(|node| node.id != frame)
            .unwrap();
        assert_eq!(dropped.container, Some(frame));
        let bounds =
            node_bounds_checked(dropped.pos, CanvasSize::new(100.0, 80.0), dropped.origin).unwrap();
        let expanded = CanvasRect::new(
            CanvasPoint::new(100.0, 100.0),
            CanvasSize::new(300.0, 220.0),
        );
        assert!(
            expanded.contains_rect(bounds),
            "{bounds:?} outside {expanded:?}"
        );
    }
}
