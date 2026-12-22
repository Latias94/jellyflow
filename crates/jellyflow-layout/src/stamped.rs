use crate::{
    EdgeRouteRequest, EdgeRouteResult, LayoutApplyOptions, LayoutEdgeRoute, LayoutError,
    LayoutGeometry, LayoutRequest, LayoutResult, layout, route_edges,
};
use jellyflow::{CanvasEngine, ChangeBatch, CommitError, DocumentStamp, GraphSource};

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
    let stamp = DocumentStamp::of(source);
    let view = engine.map(generation);
    Ok(StampedLayoutResult::new(
        layout(source, request)?,
        stamp,
        view,
    ))
}

/// Capture the document and optional view before obstacle routing.
pub fn route_edges_stamped<S: GraphSource + ?Sized>(
    source: &S,
    request: &EdgeRouteRequest,
    engine: Option<&CanvasEngine>,
) -> Result<StampedEdgeRouteResult, LayoutError> {
    let stamp = DocumentStamp::of(source);
    let view = engine.map(generation);
    Ok(StampedEdgeRouteResult::new(
        route_edges(source, request)?,
        stamp,
        view,
    ))
}

fn validate<S: GraphSource + ?Sized>(
    stamp: DocumentStamp,
    view: Option<u64>,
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
    let expected = stamp.known_revisions();
    if expected.is_some() != actual.known_revisions().is_some()
        || stamp
            .revisions
            .topology_or_geometry_changed(&actual.revisions)
    {
        return Err(CommitError::StaleRevision {
            expected_topology: expected.map(|r| r.topology),
            actual_topology: actual.revisions.topology,
            expected_geometry: expected.map(|r| r.geometry),
            actual_geometry: actual.revisions.geometry,
        });
    }
    if let Some(engine) = engine {
        if let Some(key) = engine.document_key() {
            check_key(key)?;
        }
        if let Some(expected) = view
            && generation(engine) != expected
        {
            return Err(CommitError::StaleRevision {
                expected_topology: None,
                actual_topology: actual.revisions.topology,
                expected_geometry: Some(expected),
                actual_geometry: generation(engine),
            });
        }
    }
    Ok(())
}

fn install<S: GraphSource + ?Sized>(
    engine: &mut CanvasEngine,
    source: &S,
    routes: &[LayoutEdgeRoute],
) -> Result<usize, CommitError> {
    let unique: std::collections::BTreeMap<_, _> = routes.iter().map(|r| (r.edge, r)).collect();
    let mut derived = Vec::with_capacity(unique.len());
    for (&edge, route) in &unique {
        source.edge(edge).ok_or(CommitError::MissingEdge(edge))?;
        if route.label_center.is_some_and(|p| !p.is_finite()) {
            return Err(CommitError::InvalidGeometry);
        }
        let points = route.waypoints().ok_or(CommitError::InvalidGeometry)?;
        derived.push(
            jellyflow::DerivedEdgeRoute::new(edge, points.to_vec())
                .with_label_center(route.label_center),
        );
    }
    engine.set_derived_edge_routes(source, derived);
    Ok(unique
        .into_keys()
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
}

impl StampedLayoutResult {
    #[must_use]
    pub fn new(
        result: LayoutResult,
        stamp: DocumentStamp,
        view_layout_generation: Option<u64>,
    ) -> Self {
        Self {
            result,
            stamp,
            view_layout_generation,
        }
    }

    pub fn is_fresh_for<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        engine: Option<&CanvasEngine>,
    ) -> bool {
        validate(self.stamp, self.view_layout_generation, source, engine).is_ok()
    }

    /// Persist placement and frame sizing. Routes remain view-local by default.
    pub fn try_into_batch<S: GraphSource + ?Sized>(
        &self,
        source: &S,
    ) -> Result<ChangeBatch, CommitError> {
        validate(self.stamp, self.view_layout_generation, source, None)?;
        let changes = self
            .result
            .try_into_changes(source, &LayoutApplyOptions::default())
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
            source,
            Some(engine),
        )?;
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
}

impl StampedEdgeRouteResult {
    #[must_use]
    pub fn new(
        result: EdgeRouteResult,
        stamp: DocumentStamp,
        view_layout_generation: Option<u64>,
    ) -> Self {
        Self {
            result,
            stamp,
            view_layout_generation,
        }
    }

    pub fn is_fresh_for<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        engine: Option<&CanvasEngine>,
    ) -> bool {
        validate(self.stamp, self.view_layout_generation, source, engine).is_ok()
    }

    pub fn try_into_batch<S: GraphSource + ?Sized>(
        &self,
        source: &S,
    ) -> Result<ChangeBatch, CommitError> {
        validate(self.stamp, self.view_layout_generation, source, None)?;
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
            source,
            Some(engine),
        )?;
        install(engine, source, &self.result.routes)
    }
}
