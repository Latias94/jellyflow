use crate::{
    EdgeRouteRequest, EdgeRouteResult, LayoutApplyOptions, LayoutEdgeRoute, LayoutError,
    LayoutGeometry, LayoutRequest, LayoutResult, LayoutScratch, PatchMode, ViewLayoutScope,
    layout_with_scratch, route_edges,
};
use jellyflow::{
    CanvasEffects, CanvasEngine, ChangeBatch, CommitError, DocumentStamp, GraphSource, PaneId,
};

/// A reusable layout configuration. Each compute call supplies its own geometry snapshot.
#[derive(Debug, Clone, Default)]
#[non_exhaustive]
pub struct LayoutEngine {
    pub request: LayoutRequest,
}

impl LayoutEngine {
    #[must_use]
    pub fn new(request: LayoutRequest) -> Self {
        Self { request }
    }

    pub fn compute_stamped<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        geometry: &LayoutGeometry,
        engine: Option<&CanvasEngine>,
    ) -> Result<StampedLayoutResult, LayoutError> {
        layout_stamped(
            source,
            &self.request.clone().with_geometry(geometry.clone()),
            engine,
        )
    }
}

/// Geometry revisions cover resting overrides, folds, measurements and port contacts.
fn generation(engine: &CanvasEngine) -> u64 {
    engine.view().revisions().geometry
}

/// Capture the document and optional view before reading solver inputs.
pub fn layout_stamped<S: GraphSource + ?Sized>(
    source: &S,
    request: &LayoutRequest,
    engine: Option<&CanvasEngine>,
) -> Result<StampedLayoutResult, LayoutError> {
    layout_stamped_with_scratch(source, request, engine, &mut LayoutScratch::default())
}

/// Reuse solver buffers while retaining the loading and pane that supplied the inputs.
pub fn layout_stamped_with_scratch<S: GraphSource + ?Sized>(
    source: &S,
    request: &LayoutRequest,
    engine: Option<&CanvasEngine>,
    scratch: &mut LayoutScratch,
) -> Result<StampedLayoutResult, LayoutError> {
    let stamp = DocumentStamp::of(source);
    let view_layout_generation = engine.map(generation);
    let originating_pane = engine.map(CanvasEngine::pane_id);
    let result = layout_with_scratch(source, request, scratch)?;
    let mut geometry = request.geometry.clone();
    if let Some(engine) = engine {
        geometry.capture_origin(engine.view());
    }
    Ok(StampedLayoutResult {
        result,
        stamp,
        view_layout_generation,
        originating_pane,
        geometry,
    })
}

/// Capture the document and optional view before obstacle routing.
pub fn route_edges_stamped<S: GraphSource + ?Sized>(
    source: &S,
    request: &EdgeRouteRequest,
    engine: Option<&CanvasEngine>,
) -> Result<StampedEdgeRouteResult, LayoutError> {
    let stamp = DocumentStamp::of(source);
    let view = engine.map(generation);
    let pane = engine.map(CanvasEngine::pane_id);
    let mut solve = StampedEdgeRouteResult::new(route_edges(source, request)?, stamp, view, pane);
    let mut geometry = request.geometry.clone();
    if let Some(engine) = engine {
        geometry.capture_origin(engine.view());
    }
    solve.geometry = Some(geometry);
    Ok(solve)
}

pub(crate) fn validate<S: GraphSource + ?Sized>(
    stamp: DocumentStamp,
    view: Option<u64>,
    pane: Option<PaneId>,
    source: &S,
    engine: Option<&CanvasEngine>,
) -> Result<(), CommitError> {
    let actual = DocumentStamp::of(source);
    let check_key = |key: jellyflow::DocumentKey| {
        if stamp.key.source_id() != key.source_id() {
            Err(CommitError::StaleDocument {
                expected: stamp.key.source_id(),
                actual: key.source_id(),
            })
        } else if stamp.key != key {
            Err(CommitError::StaleInstance)
        } else {
            Ok(())
        }
    };
    check_key(actual.key)?;
    if let Some(key) = engine.and_then(CanvasEngine::document_key) {
        check_key(key)?;
    }
    if actual.topology_or_geometry_changed(&stamp) {
        let expected = stamp.known_revisions();
        return Err(CommitError::StaleRevision {
            expected_topology: expected.map(|r| r.topology),
            actual_topology: actual.revisions.topology,
            expected_geometry: expected.map(|r| r.geometry),
            actual_geometry: actual.revisions.geometry,
        });
    }
    if let Some(engine) = engine
        && (pane.is_some_and(|id| id != engine.pane_id())
            || view.is_some_and(|expected| generation(engine) != expected || pane.is_none()))
    {
        return Err(CommitError::StaleRevision {
            expected_topology: None,
            actual_topology: actual.revisions.topology,
            expected_geometry: view,
            actual_geometry: generation(engine),
        });
    }
    Ok(())
}

fn install<S: GraphSource + ?Sized>(
    engine: &mut CanvasEngine,
    source: &S,
    routes: &[LayoutEdgeRoute],
) -> Result<usize, CommitError> {
    let derived =
        crate::result::strict_routes(source, routes, 0.0).map_err(|error| match error {
            LayoutError::Route(crate::RouteChangeError::MissingEdge(edge)) => {
                CommitError::MissingEdge(edge)
            }
            _ => CommitError::InvalidGeometry,
        })?;
    let ids: Vec<_> = derived.iter().map(|route| route.edge).collect();
    engine.set_derived_edge_routes(source, derived);
    Ok(ids
        .into_iter()
        .filter(|&id| engine.has_active_derived_route(id))
        .count())
}

/// A solve tied to the document loading and optional view geometry used to produce it.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct StampedLayoutResult {
    pub result: LayoutResult,
    pub stamp: DocumentStamp,
    pub view_layout_generation: Option<u64>,
    pub originating_pane: Option<PaneId>,
    pub(crate) geometry: LayoutGeometry,
}

impl StampedLayoutResult {
    #[must_use]
    pub fn new(
        result: LayoutResult,
        stamp: DocumentStamp,
        view_layout_generation: Option<u64>,
        originating_pane: Option<PaneId>,
        geometry: LayoutGeometry,
    ) -> Self {
        Self {
            result,
            stamp,
            view_layout_generation,
            originating_pane,
            geometry,
        }
    }

    pub fn is_fresh_for<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        engine: Option<&CanvasEngine>,
    ) -> bool {
        validate(
            self.stamp,
            self.view_layout_generation,
            self.originating_pane,
            source,
            engine,
        )
        .is_ok()
            && engine.is_none_or(|engine| self.geometry.matches_origin(engine.view()))
    }

    pub(crate) fn check_view<S: GraphSource + ?Sized>(
        &self,
        engine: &CanvasEngine,
        source: &S,
    ) -> Result<(), LayoutError> {
        validate(
            self.stamp,
            self.view_layout_generation,
            self.originating_pane,
            source,
            Some(engine),
        )?;
        if !engine.is_spatially_synced_with(source)
            || !self.geometry.matches_view(source, engine.view())
        {
            return Err(LayoutError::StaleView);
        }
        Ok(())
    }

    /// Validate the original pane and all conversions before changing any view state.
    pub fn try_apply_view_patch<S: GraphSource + ?Sized>(
        &self,
        engine: &mut CanvasEngine,
        source: &S,
        scope: ViewLayoutScope,
        mode: PatchMode,
        animate: bool,
    ) -> Result<CanvasEffects, LayoutError> {
        self.check_view(engine, source)?;
        if source.node(scope.root).is_none() {
            return Err(LayoutError::MissingNodePosition(scope.root));
        }
        Ok(self
            .result
            .to_view_layout_patch(source)?
            .apply_to(engine, source, scope, mode, animate))
    }

    /// Persist placement and frame sizing. Routes remain view-local by default.
    pub fn try_into_batch<S: GraphSource + ?Sized>(
        &self,
        source: &S,
    ) -> Result<ChangeBatch, CommitError> {
        validate(
            self.stamp,
            self.view_layout_generation,
            self.originating_pane,
            source,
            None,
        )?;
        self.result
            .validate_placements(source)
            .map_err(|_| CommitError::InvalidGeometry)?;
        crate::result::strict_routes(source, &self.result.edge_routes, 0.0)
            .map_err(|_| CommitError::InvalidGeometry)?;
        let changes = self
            .result
            .try_into_changes_strict(source, &LayoutApplyOptions::default())
            .map_err(|_| CommitError::InvalidGeometry)?;
        Ok(ChangeBatch::new(changes).with_geometry_stamp(self.stamp))
    }

    pub fn try_install_routes<S: GraphSource + ?Sized>(
        &self,
        engine: &mut CanvasEngine,
        source: &S,
    ) -> Result<usize, CommitError> {
        validate(
            self.stamp,
            self.view_layout_generation,
            self.originating_pane,
            source,
            Some(engine),
        )?;
        if !engine.is_spatially_synced_with(source)
            || !self.geometry.matches_view(source, engine.view())
            || self.result.nodes.iter().any(|placed| {
                engine.view().view_resting_pos(placed.node) != Some(placed.pos)
                    || engine
                        .view()
                        .node_rect(source, placed.node)
                        .map(|rect| rect.size)
                        != Some(placed.size)
            })
        {
            return Err(CommitError::InvalidGeometry);
        }
        install(engine, source, &self.result.edge_routes)
    }
}

/// A routing pass tied to the document loading and optional view geometry.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct StampedEdgeRouteResult {
    pub result: EdgeRouteResult,
    pub stamp: DocumentStamp,
    pub view_layout_generation: Option<u64>,
    pub originating_pane: Option<PaneId>,
    geometry: Option<LayoutGeometry>,
}

impl StampedEdgeRouteResult {
    #[must_use]
    pub fn new(
        result: EdgeRouteResult,
        stamp: DocumentStamp,
        view_layout_generation: Option<u64>,
        originating_pane: Option<PaneId>,
    ) -> Self {
        Self {
            result,
            stamp,
            view_layout_generation,
            originating_pane,
            geometry: None,
        }
    }

    pub fn is_fresh_for<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        engine: Option<&CanvasEngine>,
    ) -> bool {
        validate(
            self.stamp,
            self.view_layout_generation,
            self.originating_pane,
            source,
            engine,
        )
        .is_ok()
            && engine.is_none_or(|engine| {
                self.geometry.as_ref().is_none_or(|geometry| {
                    if self.view_layout_generation.is_none() {
                        geometry.matches_view(source, engine.view())
                    } else {
                        geometry.matches_origin(engine.view())
                    }
                })
            })
    }

    pub fn try_into_batch<S: GraphSource + ?Sized>(
        &self,
        source: &S,
    ) -> Result<ChangeBatch, CommitError> {
        validate(
            self.stamp,
            self.view_layout_generation,
            self.originating_pane,
            source,
            None,
        )?;
        let report = self.result.try_into_changes_strict(source, 0.0);
        if let Some(error) = report.errors.first() {
            return Err(match error {
                crate::RouteChangeError::MissingEdge(id) => CommitError::MissingEdge(*id),
                _ => CommitError::InvalidGeometry,
            });
        }
        Ok(ChangeBatch::new(report.changes).with_geometry_stamp(self.stamp))
    }

    pub fn try_install_routes<S: GraphSource + ?Sized>(
        &self,
        engine: &mut CanvasEngine,
        source: &S,
    ) -> Result<usize, CommitError> {
        validate(
            self.stamp,
            self.view_layout_generation,
            self.originating_pane,
            source,
            Some(engine),
        )?;
        if !engine.is_spatially_synced_with(source)
            || self
                .geometry
                .as_ref()
                .is_some_and(|g| !g.matches_view(source, engine.view()))
        {
            return Err(CommitError::InvalidGeometry);
        }
        install(engine, source, &self.result.routes)
    }
}
