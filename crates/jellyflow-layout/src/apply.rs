use std::borrow::Borrow;

use jellyflow::{
    ApplyOutcome, CanvasEffects, CanvasEngine, CanvasEvent, CanvasPoint, CanvasRect, CanvasSize,
    ChangeBatch, DerivedEdgeRoute, DocumentStamp, EdgeAnchor, EdgeId, EdgeKind, EdgeRoute,
    FxHashMap, GraphChange, GraphCommandTarget, GraphSource, HandlePosition, NodeId, NodeSizing,
    PaneId, PortId, StructuralConnectorMode,
};

use crate::{
    LayoutApplyOptions, LayoutError, StampedLayoutResult, result::strict_routes, stamped::validate,
};

/// The document transaction and the pane-local route publication have separate outcomes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum RouteInstallationStatus {
    Installed,
    SkippedNoRoutes,
    SkippedAuthoredRoute,
    StaleView,
    PostCommitGeometryMismatch,
    InvalidRoute,
    NotCommitted,
}

#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct LayoutApplyReport {
    pub apply_outcome: ApplyOutcome,
    pub route_installation: RouteInstallationStatus,
    pub effects: CanvasEffects,
}

/// Validated, immutable commands and geometry expectations for a single pane.
#[derive(Debug)]
pub struct PreparedLayoutApply {
    stamp: DocumentStamp,
    pane: PaneId,
    generation: u64,
    coordinate_lock_rev: u64,
    batch: ChangeBatch,
    routes: Vec<DerivedEdgeRoute>,
    expected: Option<ExpectedGeometry>,
    persist_routes: bool,
}

#[derive(Debug, PartialEq)]
struct NodeGeometry {
    pos: CanvasPoint,
    sizing: NodeSizing,
    resting: CanvasPoint,
    size: CanvasSize,
    origin: (f32, f32),
    parent: Option<NodeId>,
    container: Option<NodeId>,
    authored_folds: (bool, bool),
    folds: (bool, bool),
    visible: bool,
}

#[derive(Debug, PartialEq)]
struct PortContact {
    owner: NodeId,
    side: HandlePosition,
    // Local geometry is invariant under the expected translation of its node.
    measured: Option<(CanvasRect, HandlePosition)>,
}

#[derive(Debug, PartialEq)]
struct ExpectedGeometry {
    nodes: FxHashMap<NodeId, NodeGeometry>,
    ports: FxHashMap<PortId, PortContact>,
    endpoints: FxHashMap<EdgeId, (NodeId, EdgeAnchor, NodeId, EdgeAnchor)>,
}

impl ExpectedGeometry {
    fn capture<S: GraphSource + ?Sized>(
        engine: &CanvasEngine,
        source: &S,
        routes: &[DerivedEdgeRoute],
    ) -> Option<Self> {
        let view = engine.view();
        let mut nodes = FxHashMap::default();
        let mut ports = FxHashMap::default();
        let mut endpoints = FxHashMap::default();
        source.for_each_node(&mut |node| {
            let id = node.id;
            if let (Some(resting), Some(rect)) =
                (view.view_resting_pos(id), view.node_rect(source, id))
            {
                nodes.insert(
                    id,
                    NodeGeometry {
                        pos: node.pos,
                        sizing: node.sizing,
                        resting,
                        size: rect.size,
                        origin: node.origin,
                        parent: node.branch_parent,
                        container: node.container,
                        authored_folds: (node.collapsed, node.container_collapsed),
                        folds: (view.is_collapsed(id), view.is_container_collapsed(id)),
                        visible: view.is_node_effectively_visible(id),
                    },
                );
            }
        });
        if nodes.len() != source.node_count() {
            return None;
        }
        source.for_each_port(&mut |port| {
            ports.insert(
                port.id,
                PortContact {
                    owner: port.node,
                    side: port.resolved_side(),
                    measured: view
                        .port_geometry(port.id)
                        .map(|p| (p.rect_in_node, p.anchor.position)),
                },
            );
        });
        for route in routes {
            let edge = source.edge(route.edge)?;
            endpoints.insert(
                edge.id,
                (
                    edge.source,
                    edge.source_anchor,
                    edge.target,
                    edge.target_anchor,
                ),
            );
        }
        Some(Self {
            nodes,
            ports,
            endpoints,
        })
    }

    fn after_changes(&mut self, changes: &[GraphChange]) -> Result<(), LayoutError> {
        for change in changes {
            match change {
                GraphChange::MoveNodes(moves) => {
                    for &(id, pos) in moves {
                        let node = self
                            .nodes
                            .get_mut(&id)
                            .ok_or(LayoutError::MissingNodePosition(id))?;
                        node.pos = pos;
                        node.resting = pos;
                    }
                }
                GraphChange::ResizeNode { node: id, sizing } => {
                    let node = self
                        .nodes
                        .get_mut(id)
                        .ok_or(LayoutError::MissingNodePosition(*id))?;
                    node.sizing = *sizing;
                    node.size = sizing.resolve(None, node.size);
                }
                _ => {}
            }
        }
        Ok(())
    }
}

impl StampedLayoutResult {
    /// Convert all placements, fitted frames and routes before the target can be written.
    pub fn prepare_apply<'a, S: GraphSource + ?Sized>(
        &self,
        engine: &CanvasEngine,
        source: &S,
        options: impl Borrow<LayoutApplyOptions<'a>>,
    ) -> Result<PreparedLayoutApply, LayoutError> {
        self.check_view(engine, source)?;
        let options = options.borrow();
        self.result.validate_placements(source)?;
        if let Some((geometry, fit)) = &options.fit_containers {
            if !geometry.matches_view(source, engine.view()) {
                return Err(LayoutError::StaleView);
            }
            if !fit.padding.is_valid() {
                return Err(LayoutError::InvalidGeometry);
            }
        }
        let routes = strict_routes(
            source,
            &self.result.edge_routes,
            options.edge_route_border_radius,
        )?;
        let changes = self.result.try_into_changes_strict(source, options)?;
        let coordinate_lock_rev = engine.view().coordinate_lock_rev();
        if engine
            .view()
            .first_locked_coordinate_write(source, &changes)
            .is_some()
        {
            return Err(LayoutError::StaleView);
        }
        let expected = if routes.is_empty() {
            None
        } else {
            let mut expected =
                ExpectedGeometry::capture(engine, source, &routes).ok_or(LayoutError::StaleView)?;
            expected.after_changes(&changes)?;
            if options.include_edge_routes {
                // A fitted frame outside the solve is also an obstacle for persisted routes.
                let placements: FxHashMap<_, _> =
                    self.result.nodes.iter().map(|p| (p.node, p)).collect();
                for (&id, node) in &expected.nodes {
                    if !node.visible {
                        continue;
                    }
                    let solved = placements.get(&id);
                    let pos = solved
                        .map(|p| p.pos)
                        .or_else(|| self.geometry.node_position(source, id));
                    let size = solved
                        .map(|p| p.size)
                        .or_else(|| self.geometry.node_rect(source, id).map(|r| r.size));
                    if pos != Some(node.pos) || pos != Some(node.resting) || size != Some(node.size)
                    {
                        return Err(LayoutError::InvalidGeometry);
                    }
                }
            }
            // An epsilon, pin, moves-only, or post-solve container-fit policy can diverge from
            // the solved geometry. Those routes must still match the actual resting scene before
            // publication.
            for placed in &self.result.nodes {
                let node = expected
                    .nodes
                    .get_mut(&placed.node)
                    .ok_or(LayoutError::MissingNodePosition(placed.node))?;
                node.resting = placed.pos;
                node.size = placed.size;
            }
            Some(expected)
        };
        Ok(PreparedLayoutApply {
            stamp: self.stamp,
            pane: engine.pane_id(),
            generation: engine.view().revisions().geometry,
            coordinate_lock_rev,
            batch: ChangeBatch::new(changes).with_geometry_stamp(self.stamp),
            routes,
            expected,
            persist_routes: options.include_edge_routes,
        })
    }
}

impl PreparedLayoutApply {
    /// Inspect the original preconditions without permitting mutation of the prepared write.
    pub fn batch(&self) -> &ChangeBatch {
        &self.batch
    }

    fn install<S: GraphSource + ?Sized>(
        self,
        engine: &mut CanvasEngine,
        source: &S,
        outcome: &ApplyOutcome,
    ) -> RouteInstallationStatus {
        use RouteInstallationStatus as Status;
        if matches!(outcome, ApplyOutcome::Rejected(_)) {
            return Status::NotCommitted;
        }
        let Some(expected) = self.expected else {
            return Status::SkippedNoRoutes;
        };
        if engine.pane_id() != self.pane
            || source.document_key() != self.stamp.key
            || !engine.is_spatially_synced_with(source)
        {
            return Status::StaleView;
        }
        if let ApplyOutcome::Applied(receipt) = outcome
            && (receipt.document_key() != self.stamp.key
                || Some(receipt.revisions) != source.revisions()
                || receipt.base_revisions.is_some_and(|rev| {
                    rev.topology != self.stamp.revisions.topology
                        || rev.geometry != self.stamp.revisions.geometry
                }))
        {
            return Status::PostCommitGeometryMismatch;
        }
        if ExpectedGeometry::capture(engine, source, &self.routes).as_ref() != Some(&expected) {
            return Status::PostCommitGeometryMismatch;
        }
        if self.persist_routes {
            return Status::SkippedAuthoredRoute;
        }
        let mut skipped = false;
        let mut eligible = Vec::new();
        {
            let view = engine.view();
            let suppress_structural = !matches!(
                view.structural_connectors(),
                StructuralConnectorMode::ExplicitEdges
            );
            for route in self.routes {
                let Some(edge) = source.edge(route.edge) else {
                    return Status::InvalidRoute;
                };
                if !edge.waypoints.is_empty() || edge.route.center().is_some() {
                    skipped = true;
                    continue;
                }
                if edge.hidden
                    || (edge.kind == EdgeKind::Structural && suppress_structural)
                    || !EdgeRoute::polyline_rounded(route.border_radius).is_valid()
                    || route.points.iter().any(|pt| !pt.is_finite())
                    || route.label_center.is_some_and(|pt| !pt.is_finite())
                {
                    return Status::InvalidRoute;
                }
                let (Some(eff_src), Some(eff_dst)) = (
                    view.visible_endpoint_or_proxy(edge.source),
                    view.visible_endpoint_or_proxy(edge.target),
                ) else {
                    return Status::InvalidRoute;
                };
                let proxied = eff_src != edge.source || eff_dst != edge.target;
                if (proxied && eff_src == eff_dst)
                    || view.node_rect(source, eff_src).is_none()
                    || view.node_rect(source, eff_dst).is_none()
                {
                    return Status::InvalidRoute;
                }
                eligible.push(route);
            }
        }
        if !eligible.is_empty() {
            let ids: Vec<_> = eligible.iter().map(|route| route.edge).collect();
            engine.set_derived_edge_routes(source, eligible);
            if ids.iter().any(|&id| !engine.has_active_derived_route(id)) {
                return Status::InvalidRoute;
            }
        }
        if skipped {
            Status::SkippedAuthoredRoute
        } else {
            Status::Installed
        }
    }
}

/// Accepted inputs for [apply_stamped_layout_to_engine]. Pass a borrowed solve to use
/// default placement options or a prepared write for explicit configuration.
pub trait LayoutApplyInput {
    fn into_prepared<S: GraphSource + ?Sized>(
        self,
        engine: &CanvasEngine,
        source: &S,
    ) -> Result<PreparedLayoutApply, LayoutError>;
}

impl LayoutApplyInput for PreparedLayoutApply {
    fn into_prepared<S: GraphSource + ?Sized>(
        self,
        _: &CanvasEngine,
        _: &S,
    ) -> Result<PreparedLayoutApply, LayoutError> {
        Ok(self)
    }
}

impl LayoutApplyInput for &StampedLayoutResult {
    fn into_prepared<S: GraphSource + ?Sized>(
        self,
        engine: &CanvasEngine,
        source: &S,
    ) -> Result<PreparedLayoutApply, LayoutError> {
        self.prepare_apply(engine, source, LayoutApplyOptions::default())
    }
}

impl LayoutApplyInput for StampedLayoutResult {
    fn into_prepared<S: GraphSource + ?Sized>(
        self,
        engine: &CanvasEngine,
        source: &S,
    ) -> Result<PreparedLayoutApply, LayoutError> {
        (&self).into_prepared(engine, source)
    }
}

/// Recheck the original guards, submit once, then verify the committed scene.
/// After submission every route failure is reported alongside the actual transaction outcome.
pub fn apply_stamped_layout_to_engine<T: GraphCommandTarget + ?Sized>(
    engine: &mut CanvasEngine,
    target: &mut T,
    input: impl LayoutApplyInput,
    animate: bool,
) -> Result<LayoutApplyReport, LayoutError> {
    let prepared = input.into_prepared(engine, target)?;
    validate(
        prepared.stamp,
        Some(prepared.generation),
        Some(prepared.pane),
        target,
        Some(engine),
    )?;
    if !engine.is_spatially_synced_with(target)
        || prepared.coordinate_lock_rev != engine.view().coordinate_lock_rev()
        || engine
            .view()
            .first_locked_coordinate_write(target, &prepared.batch.changes)
            .is_some()
    {
        return Err(LayoutError::StaleView);
    }
    let apply_outcome = if animate {
        engine.apply_batch_animated(target, &prepared.batch)
    } else {
        engine.apply_batch(target, &prepared.batch)
    };
    let scene = engine.view().scene_rev();
    let route_installation = prepared.install(engine, target, &apply_outcome);
    let mut effects = if let ApplyOutcome::Rejected(error) = &apply_outcome {
        let wake = engine.wake_demand();
        let mut effects = CanvasEffects::default();
        effects
            .events
            .push(CanvasEvent::MutationRejected(error.clone()));
        effects.wake = Some(wake);
        effects.needs_tick = wake.needs_tick();
        effects.needs_visual_frame = wake.needs_visual_frame();
        effects
    } else {
        engine.take_pending_effects()
    };
    effects.redraw |=
        matches!(apply_outcome, ApplyOutcome::Applied(_)) || scene != engine.view().scene_rev();
    effects.apply_outcomes.push(apply_outcome.clone());
    Ok(LayoutApplyReport {
        apply_outcome,
        route_installation,
        effects,
    })
}
