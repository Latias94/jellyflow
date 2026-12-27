use crate::{
    MindmapCommand as Command, MindmapError as Error, MindmapPlan, MindmapPolicy, PendingNodeSpec,
    SiblingPosition,
    draft::Draft,
    ordering::{BranchIndex, Measurements, children, facts, selected_roots},
};
use jellyflow::{
    BranchSide as Side, BranchSummary, CanvasPoint, ChangeBatch, GraphChange as Change,
    GraphSource, NodeId, StoreError,
};
use jellyflow_layout::{LayoutGeometry, LayoutScratch};

mod delete;
mod drop;
mod placement;
mod topology;
mod wrap;

pub(crate) use placement::finish_layout;

type Result<T> = std::result::Result<T, Error>;

/// Prepare a replayable edit without creating payloads or changing the graph.
pub fn plan_mindmap_command<S: GraphSource + ?Sized>(
    source: &S,
    policy: &MindmapPolicy,
    geometry: &LayoutGeometry,
    scratch: &mut LayoutScratch,
    command: &Command,
) -> Result<MindmapPlan> {
    plan_with_factory(source, policy, geometry, scratch, command, |_| ()).map(|(plan, _)| plan)
}

pub(crate) fn plan_with_factory<S: GraphSource + ?Sized, T>(
    source: &S,
    policy: &MindmapPolicy,
    geometry: &LayoutGeometry,
    scratch: &mut LayoutScratch,
    command: &Command,
    mut make: impl FnMut(&PendingNodeSpec) -> T,
) -> Result<(MindmapPlan, Vec<T>)> {
    let (mut draft, mut plan) = prepare(source, policy, geometry, scratch, command)?;
    let nodes = plan.create_nodes.iter().map(|p| make(&p.spec)).collect();
    placement::finish(&mut draft, policy, geometry, scratch, command, &mut plan)?;
    finish_plan(source, command, policy, geometry, &mut plan, None)?;
    Ok((plan, nodes))
}

pub(crate) fn plan_pending_drop<S: GraphSource + ?Sized>(
    source: &S,
    policy: &MindmapPolicy,
    geometry: &LayoutGeometry,
    scratch: &mut LayoutScratch,
    mut request: jellyflow::DropRequest,
    (mut spec, pos): (PendingNodeSpec, CanvasPoint),
    preserved_pos: Option<CanvasPoint>,
) -> Result<MindmapPlan> {
    let stamp = jellyflow::DocumentStamp::of(source);
    let mut staged = Draft::new(source);
    staged.add(&spec, pos)?;
    request.drag_roots = vec![spec.id];
    request.drag_delta = CanvasPoint::default();
    // The live request was validated before staging. Keep its edits on the unversioned draft.
    let expected_content_rev = request.default_batch.expected_content_rev;
    request.default_batch = ChangeBatch::new(request.default_batch.changes);
    let command = Command::Drop(request);
    let (mut draft, mut plan) = prepare(&staged, policy, geometry, scratch, &command)?;
    plan.base_document_key = Some(stamp.key);
    plan.base_stamp = Some(stamp);
    plan.base_revisions = stamp.known_revisions();
    plan.expected_content_rev = expected_content_rev;
    let n = facts(&draft, spec.id)?;
    spec.container = n.container;
    plan.create_nodes
        .push(crate::PendingNodePlacement::from_facts(spec, &n));
    placement::finish(&mut draft, policy, geometry, scratch, &command, &mut plan)?;
    finish_plan(source, &command, policy, geometry, &mut plan, preserved_pos)?;
    Ok(plan)
}

fn finish_plan<S: GraphSource + ?Sized>(
    source: &S,
    command: &Command,
    policy: &MindmapPolicy,
    geometry: &LayoutGeometry,
    plan: &mut MindmapPlan,
    preserved_pos: Option<CanvasPoint>,
) -> Result<()> {
    if uses_projected_geometry(geometry) {
        drop::split_projected_changes(source, geometry, policy, command, plan, preserved_pos)?;
    }
    // Retain only non-document baselines needed for subsequent impact queries.
    for (&id, &after) in &plan.preview_positions {
        let before = geometry.node_position(source, id);
        if let Some(pos) = before
            && source.node(id).is_some_and(|n| n.pos != pos)
        {
            plan.projected_baseline.insert(id, pos);
        }
        if let Some(before) = before.filter(|&pos| pos != after) {
            plan.displaced_nodes += 1;
            if plan.anchor_node == Some(id) {
                plan.anchor_world_delta = after - before;
            }
        }
    }
    if let Command::Drop(request) = command {
        drop::preserve_routes(source, request, geometry, plan)?;
    }
    Ok(())
}

fn uses_projected_geometry(geometry: &LayoutGeometry) -> bool {
    geometry.all_coordinates_locked || !geometry.locked_coordinates.is_empty()
}

struct Editor<'a, 'b, S: GraphSource + ?Sized> {
    draft: Draft<'a, S>,
    branches: BranchIndex<'b, S>,
    policy: &'b MindmapPolicy,
    geometry: &'b LayoutGeometry,
    plan: MindmapPlan,
}

enum Slot {
    First,
    Append,
    Between(Option<NodeId>, Option<NodeId>),
    // Keep the exact document slot and let the summary group determine the wing.
    AutoSibling(NodeId, SiblingPosition),
}

pub(crate) fn prepare<'a, S: GraphSource + ?Sized>(
    source: &'a S,
    policy: &MindmapPolicy,
    geometry: &LayoutGeometry,
    scratch: &mut LayoutScratch,
    command: &Command,
) -> Result<(Draft<'a, S>, MindmapPlan)> {
    if let Command::Drop(r) = command {
        r.default_batch.validate(source)?;
        finite(r.drag_delta)?;
    } else {
        ChangeBatch::default().validate(source)?;
    }
    let stamp = jellyflow::DocumentStamp::of(source);
    let mut e = Editor {
        draft: match command {
            Command::SetBranchConnector { .. } => Draft::for_metadata(source),
            _ => Draft::new(source),
        },
        branches: BranchIndex::new(source, policy, Measurements::Layout(geometry)),
        policy,
        geometry,
        plan: MindmapPlan {
            view_origin: geometry.view_origin(),
            drop_projection: None,
            projected_baseline: Default::default(),
            base_source_id: stamp.key.source_id(),
            base_document_key: Some(stamp.key),
            base_stamp: Some(stamp),
            base_revisions: stamp.known_revisions(),
            expected_content_rev: match command {
                Command::Drop(request) => request.default_batch.expected_content_rev,
                _ => None,
            },
            create_nodes: vec![],
            changes: vec![],
            affected_roots: vec![],
            preview_positions: Default::default(),
            projected_positions: Default::default(),
            projected_container_rects: Default::default(),
            anchor_node: match command {
                Command::ReflowOnSizeChange {
                    changed_nodes,
                    anchor,
                } => anchor.or_else(|| changed_nodes.first().copied()),
                Command::InsertSibling { anchor, .. } => Some(*anchor),
                Command::InsertChild { parent, .. } => Some(*parent),
                Command::ToggleFold { node } => Some(*node),
                _ => None,
            },
            anchor_world_delta: CanvasPoint::default(),
            displaced_nodes: 0,
            used_local_slack: false,
            next_selection: None,
            edit_target: None,
        },
    };
    if uses_projected_geometry(geometry) {
        // Solve in the pane's coordinate system. A merge may already have removed nodes.
        for (&id, &pos) in &geometry.view_positions {
            if geometry.is_coordinate_locked(id) && source.node(id).is_some() {
                e.draft.edit(id)?.pos = finite(pos)?;
            }
        }
        for (&id, &rect) in &geometry.view_container_rects {
            if geometry.is_coordinate_locked(id) && source.node(id).is_some_and(|n| n.is_container)
            {
                let frame = e.draft.edit(id)?;
                frame.pos = finite(
                    geometry
                        .node_position(source, id)
                        .ok_or(StoreError::InvalidGeometry)?,
                )?;
                frame.sizing = jellyflow::NodeSizing::fixed_size(rect.size);
            }
        }
    }
    match command {
        Command::InsertChild {
            parent,
            new_node,
            side,
        } => e.insert(new_node, *parent, *side, Slot::Append)?,
        Command::InsertSibling {
            anchor,
            position,
            new_node,
            side,
        } => {
            let n = facts(source, *anchor)?;
            if n.branch_summary.is_some() {
                return Err(Error::Invalid("an attached summary has no sibling slot"));
            }
            if let Some(parent) = n.branch_parent {
                let mut grouped = false;
                if n.branch_side == Side::Auto && side.is_none_or(|s| s == Side::Auto) {
                    e.draft
                        .for_each_summary_for_target(*anchor, &mut |_| grouped = true);
                }
                let slot = match position {
                    _ if grouped => Slot::AutoSibling(*anchor, *position),
                    SiblingPosition::Before => Slot::Between(None, Some(*anchor)),
                    SiblingPosition::After => Slot::Between(Some(*anchor), None),
                };
                e.insert(new_node, parent, *side, slot)?;
            } else {
                // Enter on the document root always opens the first document slot,
                // including when the previous first child is hidden or on another wing.
                e.insert(new_node, *anchor, *side, Slot::First)?;
            }
        }
        Command::WrapSelection {
            targets,
            parent,
            side,
        } => e.wrap(targets, parent, *side)?,
        Command::AddSummary {
            parent,
            targets,
            node,
        } => {
            e.touch(*parent)?;
            let spec = node
                .clone()
                .with_branch_summary(BranchSummary::new(*parent, targets.iter().copied()));
            e.draft.add(&spec, facts(source, *parent)?.pos)?;
            e.record_creation(spec)?;
        }
        Command::UpdateSummary { summary, targets } => {
            if targets.is_empty() {
                return Err(Error::Invalid("a summary requires at least one target"));
            }
            let range = attached_summary(source, *summary)?;
            e.touch(range.parent)?;
            e.set_summary(
                *summary,
                Some(
                    BranchSummary::new(range.parent, targets.iter().copied())
                        .with_shape(range.shape),
                ),
            )?;
        }
        Command::DetachSummary { summary } => {
            let range = attached_summary(source, *summary)?;
            e.touch(range.parent)?;
            e.set_summary(*summary, None)?;
            e.plan
                .preview_positions
                .insert(*summary, facts(&e.draft, *summary)?.pos);
        }
        Command::SetBranchConnector { node, connector } => {
            e.draft.set_connector(*node, *connector)?;
            e.plan.changes.push(Change::SetBranchConnector {
                node: *node,
                connector: *connector,
            });
            e.plan
                .preview_positions
                .insert(*node, facts(&e.draft, *node)?.pos);
        }
        Command::Drop(r) => e.drop_nodes(r, scratch)?,
        Command::Indent { nodes } | Command::Outdent { nodes } => {
            e.change_depth(nodes, matches!(command, Command::Indent { .. }))?
        }
        Command::MoveSibling { node, direction } => e.swap(*node, *direction)?,
        Command::SwitchSide { node, side } => {
            let parent = facts(source, *node)?.branch_parent;
            if !e.branches.splits(parent) || *side == Side::Auto {
                return Err(Error::Invalid(
                    "expected a bilateral branch and a concrete wing",
                ));
            }
            e.touch(*node)?;
            e.set_side(*node, *side, true)?;
        }
        Command::DetachToRoot { nodes } => {
            e.detach(&selected_roots(source, nodes)?, CanvasPoint::default())?
        }
        Command::Delete { nodes, mode } => e.delete(source, nodes, *mode)?,
        Command::ToggleFold { node } => {
            e.touch(*node)?;
            let card = e.draft.edit(*node)?;
            card.collapsed = !card.collapsed;
            e.plan.changes.push(Change::SetCollapsed {
                node: *node,
                collapsed: card.collapsed,
            });
        }
        Command::SetSubtreeLayout { node, layout } => {
            e.touch(*node)?;
            e.draft.edit(*node)?.branch_layout = *layout;
            e.plan.changes.push(Change::SetBranchLayout {
                node: *node,
                layout: *layout,
            });
        }
        Command::TidySubtree {
            root,
            clear_manual_offsets,
            ..
        } => {
            e.touch(*root)?;
            if *clear_manual_offsets {
                e.clear_offsets(&[*root])?;
            }
        }
        Command::TidyAllForest {
            clear_manual_offsets,
            ..
        } => {
            let roots = children(&e.draft, None);
            if *clear_manual_offsets {
                e.clear_offsets(&roots)?;
            }
            e.plan.affected_roots = roots;
        }
        Command::ReflowOnSizeChange {
            changed_nodes,
            anchor,
        } => {
            for &id in changed_nodes {
                e.touch(id)?;
            }
            if let Some(id) = anchor {
                facts(source, *id)?;
            }
        }
    }
    for owner in e.draft.invalid_summaries() {
        match command {
            Command::SwitchSide { node, .. } => {
                let mut range = attached_summary(&e.draft, owner)?.clone();
                range.targets.retain(|id| id != node);
                if !range.valid_range(owner, &e.draft) {
                    return Err(StoreError::InvalidSummary(owner).into());
                }
                e.set_summary(owner, Some(range))?;
            }
            _ => return Err(StoreError::InvalidSummary(owner).into()),
        }
    }
    e.plan.affected_roots.retain(|&id| {
        e.draft
            .node(id)
            .is_some_and(|n| n.hierarchy_parent().is_none())
    });
    e.plan.affected_roots.sort_unstable();
    e.plan.affected_roots.dedup();
    Ok((e.draft, e.plan))
}

fn finite(point: CanvasPoint) -> Result<CanvasPoint> {
    if point.is_finite() {
        Ok(point)
    } else {
        Err(StoreError::InvalidGeometry.into())
    }
}

fn attached_summary<S: GraphSource + ?Sized>(source: &S, id: NodeId) -> Result<&BranchSummary> {
    facts(source, id)?
        .branch_summary
        .ok_or(Error::Invalid("expected an attached summary"))
}
