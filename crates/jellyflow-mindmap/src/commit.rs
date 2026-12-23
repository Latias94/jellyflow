use crate::{MindmapCommitTarget, MindmapPlan, apply_mindmap_plan_to};
use jellyflow::{
    ApplyOutcome, CanvasEffects, CanvasEngine, CanvasEvent, CanvasPoint, ChangeOrigin, GraphSource,
    LayoutSnapshot, NodeId, Selection,
};

/// A single atomic command and its pane effects. The complete selection lives in the engine.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct MindmapCommitReport {
    pub apply_outcome: ApplyOutcome,
    pub effects: CanvasEffects,
    /// Planned document displacement. The pane compensates for the actual displayed displacement.
    pub anchor_world_delta: CanvasPoint,
    /// First requested node, if any. Multi-selection and explicit clearing are applied in full.
    pub next_selection: Option<NodeId>,
    pub edit_target: Option<NodeId>,
}

/// Commit pending records and existing-record edits together. Only a successful transaction
/// changes the pane. A rejected command leaves pending input and camera directives untouched.
pub fn apply_mindmap_plan_to_engine<T: MindmapCommitTarget + ?Sized>(
    engine: &mut CanvasEngine,
    target: &mut T,
    plan: &MindmapPlan,
    animate: bool,
) -> MindmapCommitReport {
    let before = (animate && !engine.is_motion_disabled())
        .then(|| engine.capture_layout_rect_snapshot(target));
    let anchor = plan.anchor_node.and_then(|id| {
        if engine.is_spatially_synced_with(target) {
            engine.presented_pos(id)
        } else {
            target.node(id).map(|node| node.pos)
        }
    });
    let outcome = apply_mindmap_plan_to(target, plan);
    let mut effects = CanvasEffects::default();
    effects.apply_outcomes.push(outcome.clone());
    if let ApplyOutcome::Applied(receipt) = &outcome {
        effects.merge(engine.sync_local_receipt_selecting(
            target,
            receipt,
            ChangeOrigin::Programmatic,
            plan.next_selection.as_deref(),
        ));
        finish_commit(engine, target, plan, before, anchor, false, &mut effects);
    } else {
        if let ApplyOutcome::Rejected(error) = &outcome {
            effects
                .events
                .push(CanvasEvent::MutationRejected(error.clone()));
        }
        let wake = engine.wake_demand();
        effects.wake = Some(wake);
        effects.needs_tick = wake.needs_tick();
        effects.needs_visual_frame = wake.needs_visual_frame();
    }
    MindmapCommitReport::new(plan, outcome, effects)
}

impl MindmapCommitReport {
    fn new(plan: &MindmapPlan, apply_outcome: ApplyOutcome, effects: CanvasEffects) -> Self {
        Self {
            apply_outcome,
            effects,
            anchor_world_delta: plan.anchor_world_delta,
            next_selection: plan
                .next_selection
                .as_ref()
                .and_then(|ids| ids.first().copied()),
            edit_target: plan.edit_target,
        }
    }

    /// Complete a successful [crate::handle_mindmap_drop_detailed] after dispatch. Pass the
    /// original effects and an optional pre-dispatch rect snapshot to animate. No second write
    /// or receipt synchronization occurs. Stale effects are returned unchanged on failure.
    pub fn after_drop<S: GraphSource + ?Sized>(
        engine: &mut CanvasEngine,
        source: &S,
        plan: &MindmapPlan,
        mut effects: CanvasEffects,
        before: Option<LayoutSnapshot>,
    ) -> Result<Self, Box<CanvasEffects>> {
        let Some(ApplyOutcome::Applied(receipt)) = effects.last_apply_outcome() else {
            return Err(Box::new(effects));
        };
        if receipt.document_key() != source.document_key()
            || source.revisions() != Some(receipt.revisions)
            || !engine.is_spatially_synced_with(source)
            || !effects
                .events
                .iter()
                .any(|e| matches!(e, CanvasEvent::DropCommitted { .. }))
        {
            return Err(Box::new(effects));
        }
        let outcome = ApplyOutcome::Applied(receipt.clone());
        let before = before.filter(|snapshot| {
            snapshot
                .document_key()
                .is_none_or(|key| key == source.document_key())
        });
        let anchor = plan
            .anchor_node
            .and_then(|id| before.as_ref()?.positions.get(&id).copied());
        finish_commit(engine, source, plan, before, anchor, true, &mut effects);
        Ok(Self::new(plan, outcome, effects))
    }
}

fn finish_commit<S: GraphSource + ?Sized>(
    engine: &mut CanvasEngine,
    source: &S,
    plan: &MindmapPlan,
    before: Option<LayoutSnapshot>,
    anchor: Option<CanvasPoint>,
    apply_selection: bool,
    effects: &mut CanvasEffects,
) {
    let delta = match (
        anchor,
        plan.anchor_node
            .and_then(|id| engine.view().view_resting_pos(id)),
    ) {
        (Some(from), Some(to)) => to - from,
        _ => plan.anchor_world_delta,
    };
    effects.merge(engine.compensate_world_shift(delta));
    if let Some(mut before) = before.filter(|_| !engine.is_motion_disabled()) {
        // Pan and the spring start must change coordinate frames together. In particular the
        // focal node must not drift back to its old document coordinate on the first tick.
        for pos in before.positions.values_mut() {
            *pos = *pos + delta;
        }
        for new in &plan.create_nodes {
            if let Some(parent) = new.branch_parent
                && let Some(start) = before.positions.get(&parent).copied()
            {
                before.positions.insert(new.spec.id, start);
            }
        }
        engine.animate_layout_from_rect_snapshot(&before, source);
    }
    if apply_selection && let Some(ids) = &plan.next_selection {
        let policy = source.policy();
        let selection = Selection {
            nodes: ids
                .iter()
                .copied()
                .filter(|&id| {
                    engine.view().is_node_effectively_visible(id)
                        && source
                            .node(id)
                            .is_some_and(|node| policy.node_selectable(&node))
                })
                .collect(),
            ..Selection::default()
        };
        if &selection != engine.view().selection() {
            engine.set_selection(source, selection);
            effects.events.push(CanvasEvent::SelectionChanged {
                selection: engine.view().selection().clone(),
                origin: ChangeOrigin::Programmatic,
            });
        }
    }
    if let Some(node) = plan.edit_target {
        effects.merge(engine.begin_edit(node));
    }
    effects.merge(engine.take_pending_effects());
    effects.redraw = true;
}
