use jellyflow::{CanvasSize, ViewportTransform};
use open_gpui::{Path, PathBuilder, Pixels, Point, point, px};

use crate::theme::BackgroundVariant;

const MIN_GRID_SPACING_PX: f32 = 12.0;
const MAJOR_GRID_INTERVAL: usize = 5;
const MAX_GRID_LINES_PER_AXIS: usize = 256;
const MAX_GRID_MARKS: usize = 4096;

/// Cached background paths keyed by viewport geometry and native pattern.
#[derive(Debug, Default)]
pub(crate) struct GridPathCache {
    key: Option<([u32; 9], BackgroundVariant)>,
    paths: (Option<Path>, Option<Path>),
}

impl GridPathCache {
    pub fn get_or_build(
        &mut self,
        viewport_size: CanvasSize,
        grid: CanvasSize,
        transform: ViewportTransform,
        scene_origin: Point<Pixels>,
        variant: BackgroundVariant,
    ) -> (Option<Path>, Option<Path>) {
        let viewport_sig = [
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
        let key = (viewport_sig, variant);
        if self.key != Some(key) {
            self.paths = match variant {
                BackgroundVariant::Lines => {
                    build_grid_paths(viewport_size, grid, transform, scene_origin)
                }
                BackgroundVariant::Dots => build_grid_marks(
                    viewport_size,
                    grid,
                    transform,
                    scene_origin,
                    PathBuilder::fill,
                    add_dot,
                ),
                BackgroundVariant::Cross => build_grid_marks(
                    viewport_size,
                    grid,
                    transform,
                    scene_origin,
                    || PathBuilder::stroke(px(1.0)),
                    add_cross,
                ),
                BackgroundVariant::None => (None, None),
            };
            self.key = Some(key);
        }
        self.paths.clone()
    }
}

/// Builds minor and major canvas background grid paths in window coordinates.
#[must_use]
pub fn build_grid_paths(
    viewport_size: CanvasSize,
    grid: CanvasSize,
    transform: ViewportTransform,
    scene_origin: Point<Pixels>,
) -> (Option<Path>, Option<Path>) {
    if !valid_grid_frame(viewport_size, grid, transform, scene_origin) {
        return (None, None);
    }
    let zoom = f64::from(transform.zoom);
    let ox = scene_origin.x.as_f32();
    let oy = scene_origin.y.as_f32();
    let mut minor = PathBuilder::stroke(px(1.0));
    let mut major = PathBuilder::stroke(px(1.0));
    let mut minor_n = 0_usize;
    let mut major_n = 0_usize;

    for (pos, is_major) in grid_axis(
        f64::from(transform.pan.x) * zoom,
        grid_spacing(grid.width, zoom),
        f64::from(viewport_size.width),
    )
    .take(MAX_GRID_LINES_PER_AXIS)
    {
        let (b, count) = if is_major {
            (&mut major, &mut major_n)
        } else {
            (&mut minor, &mut minor_n)
        };
        b.move_to(point(px(ox + pos), px(oy)));
        b.line_to(point(px(ox + pos), px(oy + viewport_size.height)));
        *count += 1;
    }
    for (pos, is_major) in grid_axis(
        f64::from(transform.pan.y) * zoom,
        grid_spacing(grid.height, zoom),
        f64::from(viewport_size.height),
    )
    .take(MAX_GRID_LINES_PER_AXIS)
    {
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

fn valid_grid_frame(
    viewport_size: CanvasSize,
    grid: CanvasSize,
    transform: ViewportTransform,
    scene_origin: Point<Pixels>,
) -> bool {
    viewport_size.is_positive_finite()
        && grid.is_positive_finite()
        && transform.is_valid()
        && (scene_origin.x.as_f32() + viewport_size.width).is_finite()
        && (scene_origin.y.as_f32() + viewport_size.height).is_finite()
}

fn build_grid_marks(
    viewport_size: CanvasSize,
    grid: CanvasSize,
    transform: ViewportTransform,
    scene_origin: Point<Pixels>,
    new_path: impl Fn() -> PathBuilder,
    add_mark: impl Fn(&mut PathBuilder, Point<Pixels>, bool),
) -> (Option<Path>, Option<Path>) {
    if !valid_grid_frame(viewport_size, grid, transform, scene_origin) {
        return (None, None);
    }

    let zoom = f64::from(transform.zoom);
    let width = f64::from(viewport_size.width);
    let height = f64::from(viewport_size.height);
    let mut x_spacing = grid_spacing(grid.width, zoom);
    let mut y_spacing = grid_spacing(grid.height, zoom);
    // Coarsen both axes until a full viewport of marks fits, regardless of pan.
    while (width / x_spacing + 1.0) * (height / y_spacing + 1.0) > MAX_GRID_MARKS as f64 {
        x_spacing *= 2.0;
        y_spacing *= 2.0;
    }

    let columns = grid_axis(f64::from(transform.pan.x) * zoom, x_spacing, width);
    let rows = grid_axis(f64::from(transform.pan.y) * zoom, y_spacing, height);
    let intersections = rows
        .flat_map(|row| columns.clone().map(move |column| (column, row)))
        .take(MAX_GRID_MARKS);
    let mut minor = None;
    let mut major = None;
    for ((x, major_column), (y, major_row)) in intersections {
        let is_major = major_column && major_row;
        let path = if is_major { &mut major } else { &mut minor };
        let center = point(scene_origin.x + px(x), scene_origin.y + px(y));
        add_mark(path.get_or_insert_with(&new_path), center, is_major);
    }
    (
        minor.and_then(|path| path.build().ok()),
        major.and_then(|path| path.build().ok()),
    )
}

fn grid_spacing(grid: f32, zoom: f64) -> f64 {
    let mut spacing = f64::from(grid) * zoom;
    while spacing < f64::from(MIN_GRID_SPACING_PX) {
        spacing *= MAJOR_GRID_INTERVAL as f64;
    }
    spacing
}

fn grid_axis(pan_px: f64, spacing: f64, extent: f64) -> impl Iterator<Item = (f32, bool)> + Clone {
    let major_spacing = spacing * MAJOR_GRID_INTERVAL as f64;
    let first_major = pan_px.rem_euclid(major_spacing);
    let steps_before_major = (first_major / spacing).floor() as usize;
    let first = (first_major - steps_before_major as f64 * spacing).max(0.0);

    (0..MAX_GRID_MARKS)
        .map(move |step| {
            let position = first + step as f64 * spacing;
            let is_major = step
                .abs_diff(steps_before_major)
                .is_multiple_of(MAJOR_GRID_INTERVAL);
            (position, is_major)
        })
        .take_while(move |(position, _)| *position <= extent)
        .map(|(position, is_major)| (position as f32, is_major))
}

fn add_dot(path: &mut PathBuilder, center: Point<Pixels>, is_major: bool) {
    let radius = px(if is_major { 1.5 } else { 1.0 });
    let left = center.x - radius;
    let right = center.x + radius;
    let top = center.y - radius;
    let bottom = center.y + radius;
    path.move_to(point(left, top));
    path.line_to(point(right, top));
    path.line_to(point(right, bottom));
    path.line_to(point(left, bottom));
    path.close();
}

fn add_cross(path: &mut PathBuilder, center: Point<Pixels>, is_major: bool) {
    let arm = px(if is_major { 3.5 } else { 2.5 });
    path.move_to(point(center.x - arm, center.y));
    path.line_to(point(center.x + arm, center.y));
    path.move_to(point(center.x, center.y - arm));
    path.line_to(point(center.x, center.y + arm));
}

#[cfg(test)]
mod tests {
    use jellyflow::CanvasPoint;

    use super::*;

    #[test]
    fn line_grid_handles_extreme_pan_and_rejects_invalid_scene_origin() {
        let viewport = CanvasSize::new(800.0, 600.0);
        let spacing = CanvasSize::new(24.0, 24.0);
        for pan in [-1e18, -f32::MAX, f32::MAX] {
            let transform = ViewportTransform::new(CanvasPoint::new(pan, pan), 1.0).unwrap();
            let (minor, major) = build_grid_paths(viewport, spacing, transform, Point::default());
            assert!(minor.is_some() && major.is_some());
        }
        let invalid = point(px(f32::NAN), px(0.0));
        let (minor, major) =
            build_grid_paths(viewport, spacing, ViewportTransform::default(), invalid);
        assert!(minor.is_none() && major.is_none());
    }
}
