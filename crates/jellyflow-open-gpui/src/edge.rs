use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use jellyflow::{
    CanvasPoint, CanvasSize, EdgeId, EdgePath, EdgePathAnchor, PathCommand, ViewportTransform,
};
use open_gpui::{
    Hsla, LineCap, LineJoin, Path, PathBuilder, PathStyle, Pixels, Point, StrokeOptions, point, px,
};

const MIN_GRID_SPACING_PX: f32 = 12.0;
const MAJOR_GRID_INTERVAL: i64 = 5;
const MAX_GRID_LINES_PER_AXIS: usize = 256;

/// Stroke pattern for a rendered edge.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum EdgeStrokePattern {
    #[default]
    Solid,
    Dashed,
    Dotted,
}

/// Optional endpoint marker drawn on an edge.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum EdgeMarker {
    #[default]
    None,
    Arrow,
    Circle,
}

/// Visual styling resolved for one edge.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EdgeVisualStyle {
    pub color: Hsla,
    pub width: f32,
    pub pattern: EdgeStrokePattern,
    pub target_marker: EdgeMarker,
}

impl EdgeVisualStyle {
    #[must_use]
    pub const fn solid(color: Hsla, width: f32) -> Self {
        Self {
            color,
            width,
            pattern: EdgeStrokePattern::Solid,
            target_marker: EdgeMarker::None,
        }
    }

    #[must_use]
    pub const fn with_pattern(mut self, pattern: EdgeStrokePattern) -> Self {
        self.pattern = pattern;
        self
    }

    #[must_use]
    pub const fn with_target_marker(mut self, marker: EdgeMarker) -> Self {
        self.target_marker = marker;
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct EdgeCacheKey {
    width_bits: u32,
    pattern: EdgeStrokePattern,
    marker: EdgeMarker,
    marker_backoff_bits: u32,
    path_hash: u64,
}

/// Lightweight cache of built `open_gpui::Path` strokes and target markers (internally
/// `Arc`-backed so cloning is O(1)), keyed by [`EdgeId`] so edits overwrite in place without
/// mid-frame thrashing on large graphs.
#[derive(Debug, Default)]
pub(crate) struct EdgePathCache {
    viewport_sig: (u32, u32, u32, u32, u32),
    paths: HashMap<EdgeId, (EdgeCacheKey, Path, Option<Path>)>,
}

impl EdgePathCache {
    #[allow(clippy::too_many_arguments)]
    pub fn get_or_build(
        &mut self,
        edge: EdgeId,
        path: &EdgePath,
        style: EdgeVisualStyle,
        marker_backoff_px: f32,
        transform: ViewportTransform,
        scene_origin: Point<Pixels>,
    ) -> Option<(Path, Option<Path>)> {
        let sig = (
            transform.pan.x.to_bits(),
            transform.pan.y.to_bits(),
            transform.zoom.to_bits(),
            scene_origin.x.as_f32().to_bits(),
            scene_origin.y.as_f32().to_bits(),
        );
        if self.viewport_sig != sig {
            self.paths.clear();
            self.viewport_sig = sig;
        }
        let key = EdgeCacheKey {
            width_bits: style.width.to_bits(),
            pattern: style.pattern,
            marker: style.target_marker,
            marker_backoff_bits: marker_backoff_px.to_bits(),
            path_hash: hash_edge_path(path),
        };
        if let Some((cached_key, stroke, marker)) = self.paths.get(&edge)
            && *cached_key == key
        {
            return Some((stroke.clone(), marker.clone()));
        }
        let stroke = build_edge_stroke(path, style, transform, scene_origin)?;
        let marker_size = scaled_marker_size(style.width, transform.zoom);
        let marker = build_target_marker(
            path,
            style.target_marker,
            marker_size,
            marker_backoff_px,
            transform,
            scene_origin,
        );
        self.paths
            .insert(edge, (key, stroke.clone(), marker.clone()));
        Some((stroke, marker))
    }

    pub fn retain_edges(&mut self, keep: impl Fn(&EdgeId) -> bool) {
        self.paths.retain(|id, _| keep(id));
    }
}

/// Cached background grid paths rebuilt only when viewport size, grid spacing, or camera changes.
#[derive(Debug, Default)]
pub(crate) struct GridPathCache {
    key: Option<[u32; 9]>,
    minor: Option<Path>,
    major: Option<Path>,
}

impl GridPathCache {
    pub fn get_or_build(
        &mut self,
        viewport_size: CanvasSize,
        grid: CanvasSize,
        transform: ViewportTransform,
        scene_origin: Point<Pixels>,
    ) -> (Option<Path>, Option<Path>) {
        let key = [
            viewport_size.width.to_bits(),
            viewport_size.height.to_bits(),
            grid.width.to_bits(),
            grid.height.to_bits(),
            transform.pan.x.to_bits(),
            transform.pan.y.to_bits(),
            transform.zoom.to_bits(),
            scene_origin.x.as_f32().to_bits(),
            scene_origin.y.as_f32().to_bits(),
        ];
        if self.key != Some(key) {
            let (minor, major) = build_grid_paths(viewport_size, grid, transform, scene_origin);
            self.minor = minor;
            self.major = major;
            self.key = Some(key);
        }
        (self.minor.clone(), self.major.clone())
    }
}

#[must_use]
pub(crate) fn scaled_marker_size(stroke_width: f32, zoom: f32) -> f32 {
    stroke_width * 3.8 * zoom.clamp(0.45, 1.35)
}

/// Converts a headless [`EdgePath`] directly into an `open_gpui::Path` using Open GPUI's native
/// analytic stroke builder (with round caps/joins and optional dash patterns).
#[must_use]
pub fn build_edge_stroke(
    path: &EdgePath,
    style: EdgeVisualStyle,
    transform: ViewportTransform,
    scene_origin: Point<Pixels>,
) -> Option<Path> {
    if path.commands.is_empty() || !style.width.is_finite() || style.width <= 0.0 {
        return None;
    }
    let mut builder =
        PathBuilder::stroke(px(style.width)).with_style(PathStyle::Stroke(StrokeOptions {
            line_width: style.width,
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            ..Default::default()
        }));
    builder = match style.pattern {
        EdgeStrokePattern::Solid => builder,
        EdgeStrokePattern::Dashed => builder.dash_array(&[px(7.0), px(5.0)]),
        EdgeStrokePattern::Dotted => builder.dash_array(&[px(1.5), px(4.5)]),
    };

    for command in &path.commands {
        match *command {
            PathCommand::MoveTo(pt) => {
                builder.move_to(project_point(pt, transform, scene_origin)?);
            }
            PathCommand::LineTo(pt) => {
                builder.line_to(project_point(pt, transform, scene_origin)?);
            }
            PathCommand::CubicTo {
                control1,
                control2,
                to,
            } => {
                let c1 = project_point(control1, transform, scene_origin)?;
                let c2 = project_point(control2, transform, scene_origin)?;
                let end = project_point(to, transform, scene_origin)?;
                builder.cubic_bezier_to(end, c1, c2);
            }
        }
    }
    builder.build().ok()
}

/// Builds a filled endpoint marker (`Arrow` or `Circle`) at the target end of `path`, optionally
/// backed off by `backoff_px` screen pixels along the incoming tangent so markers clear opaque
/// node borders when ports sit inside card padding.
#[must_use]
pub fn build_target_marker(
    path: &EdgePath,
    marker: EdgeMarker,
    size_px: f32,
    backoff_px: f32,
    transform: ViewportTransform,
    scene_origin: Point<Pixels>,
) -> Option<Path> {
    if marker == EdgeMarker::None
        || !size_px.is_finite()
        || size_px <= 0.0
        || !backoff_px.is_finite()
    {
        return None;
    }
    let sample = path.sample(EdgePathAnchor::Target).ok()?;
    let raw_tip = project_point(sample.point, transform, scene_origin)?;
    let tx = sample.tangent.x;
    let ty = sample.tangent.y;
    let len = tx.hypot(ty);
    if !len.is_finite() || len <= f32::EPSILON {
        return None;
    }
    let ux = tx / len;
    let uy = ty / len;
    let nx = -uy;
    let ny = ux;
    let backoff = backoff_px.max(0.0);
    let tip = point(
        px(raw_tip.x.as_f32() - ux * backoff),
        px(raw_tip.y.as_f32() - uy * backoff),
    );

    let mut builder = PathBuilder::fill();
    match marker {
        EdgeMarker::None => return None,
        EdgeMarker::Arrow => {
            let back = size_px;
            let wing = size_px * 0.55;
            let p1 = point(
                px(tip.x.as_f32() - ux * back + nx * wing),
                px(tip.y.as_f32() - uy * back + ny * wing),
            );
            let p2 = point(
                px(tip.x.as_f32() - ux * back - nx * wing),
                px(tip.y.as_f32() - uy * back - ny * wing),
            );
            builder.add_polygon(&[tip, p1, p2], true);
        }
        EdgeMarker::Circle => {
            let r = size_px * 0.4;
            let mut pts = Vec::with_capacity(12);
            for i in 0..12 {
                let angle = std::f32::consts::TAU * (i as f32 / 12.0);
                pts.push(point(
                    px(tip.x.as_f32() + r * angle.cos()),
                    px(tip.y.as_f32() + r * angle.sin()),
                ));
            }
            builder.add_polygon(&pts, true);
        }
    }
    builder.build().ok()
}

/// Builds minor and major canvas background grid paths in window coordinates.
#[must_use]
pub fn build_grid_paths(
    viewport_size: CanvasSize,
    grid: CanvasSize,
    transform: ViewportTransform,
    scene_origin: Point<Pixels>,
) -> (Option<Path>, Option<Path>) {
    if !viewport_size.is_positive_finite() || !grid.is_positive_finite() || !transform.is_valid() {
        return (None, None);
    }
    let ox = scene_origin.x.as_f32();
    let oy = scene_origin.y.as_f32();
    let mut minor = PathBuilder::stroke(px(1.0));
    let mut major = PathBuilder::stroke(px(1.0));
    let mut minor_n = 0_usize;
    let mut major_n = 0_usize;

    for (pos, is_major) in grid_axis_lines(
        transform.pan.x,
        grid.width,
        transform.zoom,
        viewport_size.width,
    ) {
        let (b, count) = if is_major {
            (&mut major, &mut major_n)
        } else {
            (&mut minor, &mut minor_n)
        };
        b.move_to(point(px(ox + pos), px(oy)));
        b.line_to(point(px(ox + pos), px(oy + viewport_size.height)));
        *count += 1;
    }
    for (pos, is_major) in grid_axis_lines(
        transform.pan.y,
        grid.height,
        transform.zoom,
        viewport_size.height,
    ) {
        let (b, count) = if is_major {
            (&mut major, &mut major_n)
        } else {
            (&mut minor, &mut minor_n)
        };
        b.move_to(point(px(ox), px(oy + pos)));
        b.line_to(point(px(ox + viewport_size.width), px(oy + pos)));
        *count += 1;
    }

    (
        (minor_n > 0).then(|| minor.build().ok()).flatten(),
        (major_n > 0).then(|| major.build().ok()).flatten(),
    )
}

#[must_use]
pub(crate) fn project_point(
    canvas: CanvasPoint,
    transform: ViewportTransform,
    scene_origin: Point<Pixels>,
) -> Option<Point<Pixels>> {
    let view = transform.screen_point_for_canvas(canvas)?;
    Some(point(
        scene_origin.x + px(view.x),
        scene_origin.y + px(view.y),
    ))
}

fn grid_axis_lines(
    pan_canvas: f32,
    grid_canvas: f32,
    zoom: f32,
    extent_view: f32,
) -> Vec<(f32, bool)> {
    let spacing = grid_canvas * zoom;
    if !spacing.is_finite() || spacing <= 0.0 || !extent_view.is_finite() {
        return Vec::new();
    }
    let mut stride = 1_i64;
    while spacing * (stride as f32) < MIN_GRID_SPACING_PX {
        let Some(next) = stride.checked_mul(MAJOR_GRID_INTERVAL) else {
            return Vec::new();
        };
        stride = next;
    }
    let major_step = stride.saturating_mul(MAJOR_GRID_INTERVAL);
    let first = (-pan_canvas / grid_canvas).ceil() as i64;
    let rem = first.rem_euclid(stride);
    let mut idx = if rem == 0 {
        first
    } else {
        first.saturating_add(stride - rem)
    };
    let mut lines = Vec::new();
    while lines.len() < MAX_GRID_LINES_PER_AXIS {
        let pos = (idx as f32 * grid_canvas + pan_canvas) * zoom;
        if !pos.is_finite() || pos > extent_view {
            break;
        }
        if pos >= 0.0 {
            lines.push((pos, idx.rem_euclid(major_step) == 0));
        }
        let Some(next) = idx.checked_add(stride) else {
            break;
        };
        idx = next;
    }
    lines
}

fn hash_edge_path(path: &EdgePath) -> u64 {
    let mut hasher = DefaultHasher::new();
    path.commands.len().hash(&mut hasher);
    for command in &path.commands {
        match *command {
            PathCommand::MoveTo(p) => {
                0_u8.hash(&mut hasher);
                p.x.to_bits().hash(&mut hasher);
                p.y.to_bits().hash(&mut hasher);
            }
            PathCommand::LineTo(p) => {
                1_u8.hash(&mut hasher);
                p.x.to_bits().hash(&mut hasher);
                p.y.to_bits().hash(&mut hasher);
            }
            PathCommand::CubicTo {
                control1,
                control2,
                to,
            } => {
                2_u8.hash(&mut hasher);
                control1.x.to_bits().hash(&mut hasher);
                control1.y.to_bits().hash(&mut hasher);
                control2.x.to_bits().hash(&mut hasher);
                control2.y.to_bits().hash(&mut hasher);
                to.x.to_bits().hash(&mut hasher);
                to.y.to_bits().hash(&mut hasher);
            }
        }
    }
    hasher.finish()
}
