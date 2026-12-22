use jellyflow::{DerivedEdgeRoute, EdgeId, GraphChange, GraphSource};

use crate::result::{derived_edge_routes, unique_routes};
use crate::{LayoutBudget, LayoutEdgeRoute, LayoutError, LayoutGeometry, LayoutSpacing};

/// Obstacle routing for selected edges on an already placed canvas.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct EdgeRouteRequest {
    pub edges: Vec<EdgeId>,
    pub geometry: LayoutGeometry,
    /// Spacing between parallel routes and twice the minimum card clearance, in canvas units.
    pub separation: f32,
    pub budget: LayoutBudget,
}

impl Default for EdgeRouteRequest {
    fn default() -> Self {
        Self {
            edges: Vec::new(),
            geometry: LayoutGeometry::default(),
            separation: LayoutSpacing::default().edgesep,
            budget: LayoutBudget::default(),
        }
    }
}

impl EdgeRouteRequest {
    #[must_use]
    pub fn new(edges: impl IntoIterator<Item = EdgeId>) -> Self {
        Self {
            edges: edges.into_iter().collect(),
            ..Self::default()
        }
    }

    #[must_use]
    pub fn with_geometry(mut self, geometry: LayoutGeometry) -> Self {
        self.geometry = geometry;
        self
    }

    #[must_use]
    pub const fn with_separation(mut self, separation: f32) -> Self {
        self.separation = separation;
        self
    }

    #[must_use]
    pub const fn with_budget(mut self, budget: LayoutBudget) -> Self {
        self.budget = budget;
        self
    }
}

/// Routed polylines in request order, including both endpoint contacts.
#[derive(Debug, Clone, Default, PartialEq)]
#[non_exhaustive]
pub struct EdgeRouteResult {
    pub routes: Vec<LayoutEdgeRoute>,
}

impl EdgeRouteResult {
    /// Converts routes to view-owned waypoints and label centers for the routed canvas.
    #[must_use]
    pub fn to_derived_edge_routes(&self, border_radius: f32) -> Vec<DerivedEdgeRoute> {
        derived_edge_routes(&self.routes, border_radius)
    }

    /// Convert valid routes and their labels, omitting unchanged edits.
    #[must_use]
    pub fn into_changes_with_radius<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        border_radius: f32,
    ) -> Vec<GraphChange> {
        self.try_into_changes_strict(source, border_radius).changes
    }

    /// Report rejected geometry by edge ID. The last route for each ID wins.
    #[must_use]
    pub fn try_into_changes_strict<S: GraphSource + ?Sized>(
        &self,
        source: &S,
        border_radius: f32,
    ) -> crate::RouteConversionReport {
        crate::result::route_changes(source, &self.routes, border_radius)
    }

    /// Converts routes into polyline edits with their interior waypoints.
    #[must_use]
    pub fn into_changes(self) -> Vec<GraphChange> {
        unique_routes(self.routes)
            .filter_map(|route| Some(route.polyline_change(route.waypoints()?, 0.0)))
            .collect()
    }
}

/// Routes orthogonal edges around effectively visible cards and collapsed containers. Exact
/// measured port contacts are used when supplied. Hidden endpoints can route through visible
/// proxies. An unroutable edge fails the batch. Requires the `shoal` feature.
pub fn route_edges<S: GraphSource + ?Sized>(
    source: &S,
    request: &EdgeRouteRequest,
) -> Result<EdgeRouteResult, LayoutError> {
    #[cfg(feature = "shoal")]
    {
        crate::shoal::route_edges(source, request)
    }
    #[cfg(not(feature = "shoal"))]
    {
        let _ = (source, request);
        Err(LayoutError::BackendUnavailable("shoal"))
    }
}
