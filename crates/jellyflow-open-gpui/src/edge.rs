use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use jellyflow::{CanvasPoint, EdgeId, EdgePath, EdgePathAnchor, PathCommand, ViewportTransform};
use open_gpui::{
    Hsla, LineCap, LineJoin, Path, PathBuilder, PathStyle, Pixels, Point, StrokeOptions, point, px,
};

pub(crate) use crate::grid::GridPathCache;
pub use crate::grid::build_grid_paths;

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
