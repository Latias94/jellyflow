//! Optional headless placement, frame fitting, and routing for [`jellyflow`].
//!
//! [`layout`] takes a [`LayoutRequest`] over any [`jellyflow::GraphSource`]. It returns geometry
//! without mutating the document. Use [`LayoutResult::into_changes`] to prepare a batch of edits.
//!
//! ```
//! use jellyflow::{CanvasPoint, Graph, GraphStore, Node};
//! use jellyflow_layout::{LayoutApplyOptions, LayoutRequest, LayoutScope, TreeMode, layout};
//!
//! let mut graph = Graph::<(), (), ()>::new();
//! let root = graph.add_node(Node::new("root", CanvasPoint::default(), ()));
//! graph.add_node(Node::new("child", CanvasPoint::default(), ()).with_branch_parent(root, 0));
//! let mut store = GraphStore::new(graph);
//! let request = LayoutRequest::tree(TreeMode::Right).with_scope(LayoutScope::Branches(vec![root]));
//! let result = layout(&store, &request)?;
//! let changes = result.into_changes(&store, &LayoutApplyOptions::moves_only());
//! store.apply_changes(&changes)?;
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

#![forbid(unsafe_code)]

mod align;
mod apply;
mod containers;
#[cfg(feature = "dagre")]
mod dugong;
mod flextree;
#[cfg(feature = "force")]
mod force;
mod freeform;
mod geometry;
mod matrix;
mod mind_map;
mod patch;
mod projection;
mod request;
mod result;
mod routing;
#[cfg(feature = "shoal")]
mod shoal;
mod stamped;
mod timeline;
mod work;

pub use align::{
    DistributeAxis, GroupPadding, NodeAlignment, align_nodes, align_nodes_in_view,
    distribute_nodes, distribute_nodes_in_view, group_bounds_for_nodes, group_bounds_in_view,
};
pub use apply::{
    LayoutApplyInput, LayoutApplyReport, PreparedLayoutApply, RouteInstallationStatus,
    apply_stamped_layout_to_engine,
};
pub use patch::{PatchMode, ViewLayoutScope};
/// Axis shared by alignment and distribution policies.
pub type AlignmentAxis = DistributeAxis;
pub use containers::{
    ContainerFitGeometry, ContainerFitMode, ContainerFitOptions, FitContainersReport,
    fit_containers, try_fit_containers,
};
pub use geometry::LayoutGeometry;
pub use jellyflow::{
    ContainerPadding, container_padding_all, container_padding_ltrb, container_padding_trbl,
};
pub use matrix::{
    MatrixCellBand, MatrixCellPacking, MatrixCellSpec, MatrixGeometry, MatrixOptions,
    MatrixTrackBand, compute_matrix_geometry,
};
pub use request::{
    BilateralBalancePolicy, DagreOptions, ForceOptions, FreeformOptions, GridOptions,
    LayoutAlgorithm, LayoutBudget, LayoutConstraints, LayoutDirection, LayoutRequest, LayoutScope,
    LayoutSpacing, RadialOptions, ShoalOptions, TimelineAxis, TimelineItemSpec, TimelineOptions,
    TimelinePosition, TimelineScale, TreeForestPolicy, TreeMode, TreeOptions, TreeSource,
};
pub use result::{
    LayoutApplyOptions, LayoutEdgeRoute, LayoutNodePosition, LayoutResult, RouteChangeError,
    RouteConversionReport, ViewLayoutPatch,
};
pub use routing::{EdgeRouteRequest, EdgeRouteResult, route_edges};
pub use stamped::{
    LayoutEngine, StampedEdgeRouteResult, StampedLayoutResult, layout_stamped,
    layout_stamped_with_scratch, route_edges_stamped,
};
pub use timeline::{
    TimelineBand, TimelineGeometry, TimelineLane, TimelineLaneBand, TimelineTickSpan,
    compute_timeline_bands,
};

use jellyflow::{GraphSource, NodeId};

use crate::projection::{Placements, PreparedInput, PreparedRun};
use crate::work::WorkBudget;

/// Reusable solver storage for repeated layout passes.
#[derive(Default)]
pub struct LayoutScratch {
    tree: flextree::FlexTreeScratch,
    #[cfg(feature = "shoal")]
    shoal: shoal::ShoalScratch,
}

/// Layout failure reasons.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[non_exhaustive]
pub enum LayoutError {
    #[error(transparent)]
    Commit(#[from] jellyflow::CommitError),
    #[error(transparent)]
    Route(#[from] RouteChangeError),
    #[error("layout inputs do not match the synchronized pane")]
    StaleView,
    #[error("layout backend requires the `{0}` Cargo feature")]
    BackendUnavailable(&'static str),
    #[error("the selected layout algorithm does not support pinning node {0}")]
    UnsupportedPin(NodeId),
    #[error("invalid layout options: {0}")]
    InvalidOptions(&'static str),
    #[error("node {0} has invalid geometry")]
    InvalidNodeGeometry(NodeId),
    #[error("layout conversion produced non-finite geometry")]
    InvalidGeometry,
    #[error("missing node position for {0}")]
    MissingNodePosition(NodeId),
    #[error("could not resolve overlap for node {0}")]
    UnresolvedOverlap(NodeId),
    #[error("layout produced non-finite bounds")]
    InvalidBounds,
    #[error("layout work budget exhausted")]
    WorkBudgetExceeded,
    #[error("layout algorithm failed: {0}")]
    AlgorithmFailed(String),
}

impl LayoutError {
    /// The shared projection, solver, or post-processing work limit was exhausted.
    #[allow(non_upper_case_globals)]
    pub const BudgetExceeded: Self = Self::WorkBudgetExceeded;
}

/// Runs the algorithm selected by `request` without changing the source document.
pub fn layout<S: GraphSource + ?Sized>(
    source: &S,
    request: &LayoutRequest,
) -> Result<LayoutResult, LayoutError> {
    layout_with_scratch(source, request, &mut LayoutScratch::default())
}

/// Runs [`layout`] using caller-owned storage. Storage can be reused after errors.
pub fn layout_with_scratch<S: GraphSource + ?Sized>(
    source: &S,
    request: &LayoutRequest,
    scratch: &mut LayoutScratch,
) -> Result<LayoutResult, LayoutError> {
    match &request.algorithm {
        LayoutAlgorithm::Tree(options) => solve_layout(source, request, |input, work| {
            scratch
                .tree
                .solve(source, input, options, &request.geometry, work)
        }),
        LayoutAlgorithm::Radial(options) => solve_layout(source, request, |input, work| {
            mind_map::run(
                source,
                input,
                options.source,
                &mut scratch.tree.forest,
                work,
            )
        }),
        LayoutAlgorithm::Freeform(_) => solve_layout(source, request, freeform::run),
        LayoutAlgorithm::Timeline(options) => solve_layout(source, request, |input, work| {
            timeline::run(input, options, work)
        }),
        LayoutAlgorithm::Matrix(options) => solve_layout(source, request, |input, work| {
            matrix::run(input, options, work)
        }),
        #[cfg(feature = "shoal")]
        LayoutAlgorithm::Shoal(options) => solve_layout(source, request, |input, work| {
            scratch.shoal.solve(input, options, work)
        }),
        #[cfg(feature = "shoal")]
        LayoutAlgorithm::Grid(_) => solve_layout(source, request, shoal::card_grid),
        #[cfg(not(feature = "shoal"))]
        LayoutAlgorithm::Shoal(_) | LayoutAlgorithm::Grid(_) => {
            Err(LayoutError::BackendUnavailable("shoal"))
        }
        #[cfg(feature = "dagre")]
        LayoutAlgorithm::Dagre(_) => solve_layout(source, request, dugong::run),
        #[cfg(not(feature = "dagre"))]
        LayoutAlgorithm::Dagre(_) => Err(LayoutError::BackendUnavailable("dagre")),
        #[cfg(feature = "force")]
        LayoutAlgorithm::Force(_) => solve_layout(source, request, force::run),
        #[cfg(not(feature = "force"))]
        LayoutAlgorithm::Force(_) => Err(LayoutError::BackendUnavailable("force")),
    }
}

fn solve_layout<S: GraphSource + ?Sized>(
    source: &S,
    request: &LayoutRequest,
    solve: impl FnOnce(&PreparedInput, &mut WorkBudget) -> Result<Placements, LayoutError>,
) -> Result<LayoutResult, LayoutError> {
    let mut work = WorkBudget::new(request.budget.max_work_steps);
    let mut run = PreparedRun::prepare(source, request, &mut work)?;
    let placements = solve(&run.input, &mut work)?;
    let bound_containers = std::mem::take(&mut run.timeline_containers);
    let mut result = run.finish(placements, &mut work)?;
    work.charge(request.geometry.collapsed_containers.len())?;
    result.collapsed_containers.extend(
        request
            .geometry
            .collapsed_containers
            .iter()
            .map(|(&id, &size)| (id, size)),
    );
    if !result.collapsed_containers.is_empty() {
        work.charge(request.geometry.view_positions.len())?;
        for (&id, &pos) in &request.geometry.view_positions {
            result.resting_positions.entry(id).or_insert(pos);
        }
        work.charge(
            request
                .geometry
                .visible_nodes
                .as_ref()
                .map_or(0, |nodes| nodes.len()),
        )?;
        result
            .visible_nodes
            .clone_from(&request.geometry.visible_nodes);
    }
    let constraints = &request.constraints;
    work.charge(constraints.pinned_nodes.len())?;
    result.pinned_nodes.extend(&constraints.pinned_nodes);
    result.anchor_node = result.anchor_node.or(constraints.anchor_node);
    if let LayoutAlgorithm::Timeline(options) = &request.algorithm {
        timeline::bind_containers(
            source,
            request,
            options,
            &bound_containers,
            &mut result,
            &mut work,
        )?;
    }
    if let Some(fit) = &constraints.container_fit {
        let geometry = &request.geometry;
        work.charge(geometry.locked_coordinates.len())?;
        work.charge(geometry.node_sizes.len())?;
        work.charge(geometry.view_positions.len())?;
        work.charge(geometry.view_container_rects.len())?;
        work.charge(
            geometry
                .visible_nodes
                .as_ref()
                .map_or(0, |nodes| nodes.len()),
        )?;
        work.charge(geometry.collapsed_containers.len())?;
        work.charge(geometry.endpoint_proxies.len())?;
        work.charge(fit.pinned_containers.len())?;
    }
    result.container_fit = constraints
        .container_fit
        .as_ref()
        .map(|fit| (request.geometry.nodes_only(), fit.clone()));
    Ok(result)
}
