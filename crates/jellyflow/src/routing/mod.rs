//! Edge anchors, route construction, path sampling, hit testing, and endpoint markers.

mod anchors;
mod dispatch;
mod flatten;
mod fork;
mod markers;
mod orthogonal;
mod parallel;
mod path;

pub(crate) use anchors::branch_endpoint;
pub use anchors::{
    EdgeEndpointPosition, EdgePosition, HandleBounds, handle_anchor_position,
    resolve_anchor_position, resolve_floating_anchor,
};
pub use dispatch::{
    bezier_edge_path, mindmap_branch_edge_path, resolve_edge_path, resolve_edge_path_ex,
    straight_edge_path,
};
pub(crate) use dispatch::{organic_eligible, refill_organic, refill_route};
#[cfg(test)]
pub(crate) use flatten::flatten_for_queries;
pub use flatten::{
    EdgeFlattenOptions, EdgeHitTestOptions, EdgePathFlattenError, EdgePathProjection,
    EdgePathSegment, FlattenedEdgePath, edge_path_contains_point, edge_path_distance,
    flatten_commands, flatten_commands_into, flatten_edge_path, flattened_edge_distance,
};
pub(crate) use flatten::{QueryCurves, flatten_into, refill_flattened_into};
pub use fork::{ForkSpineSegments, SharedTrunkPart, fork_spine_edge_path, fork_spine_segments};
pub(crate) use fork::{fork_endpoints_compatible, refill_fork};
pub use markers::{
    MarkerFillMode, MarkerGeometry, MarkerMetrics, MarkerPose, MarkerShape, MarkerShapeOptions,
    marker_metrics, resolve_edge_marker_poses, resolve_marker_shape, sample_polyline_marker_pose,
    sample_polyline_marker_pose_with_tangent,
};

pub use orthogonal::{orthogonal_edge_path, smoothstep_edge_path};
pub use path::{
    EdgePath, EdgePathAnchor, EdgePathLabel, EdgePathSample, EdgePathSampleError, PathCommand,
    commands_conservative_bounds, polyline_edge_path, rounded_polyline_edge_path,
};
pub(crate) use path::{
    PathLengths, command_endpoint, commands_source_tangent, commands_target_tangent, label_tangent,
    summary_brace, unit_tangent,
};

pub const DEFAULT_EDGE_INTERACTION_WIDTH: f32 = 18.0;
pub const DEFAULT_EDGE_FLATTEN_ERROR: f32 = 0.75;
pub const DEFAULT_EDGE_FLATTEN_MAX_DEPTH: u8 = 12;
pub const DEFAULT_EDGE_FLATTEN_MAX_SEGMENTS: usize = 256;
pub const DEFAULT_PARALLEL_EDGE_SPACING: f32 = 22.0;
