use crate::{ViewPoint, ViewRect};

/// The first two vertices are opaque edge stops, the last two fade to transparent.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VignetteTrapezoid {
    pub vertices: [ViewPoint; 4],
}

/// Clockwise from the top. Adjacent panels share their complete diagonal edge.
pub fn build_vignette_trapezoids(
    bounds: ViewRect,
    extent_ratio: f32,
) -> Option<[VignetteTrapezoid; 4]> {
    if !bounds.is_positive_finite() || !extent_ratio.is_finite() || extent_ratio <= 0. {
        return None;
    }
    let corners = |ratio: f32| {
        let dx = bounds.size.width * ratio;
        let dy = bounds.size.height * ratio;
        let (l, r, t, b) = (
            bounds.left() + dx,
            bounds.right() - dx,
            bounds.top() + dy,
            bounds.bottom() - dy,
        );
        [
            ViewPoint::new(l, t),
            ViewPoint::new(r, t),
            ViewPoint::new(r, b),
            ViewPoint::new(l, b),
        ]
    };
    let outer = corners(0.);
    let inner = corners(extent_ratio.min(0.5));
    Some(std::array::from_fn(|i| {
        let j = (i + 1) % 4;
        VignetteTrapezoid {
            vertices: [outer[i], outer[j], inner[j], inner[i]],
        }
    }))
}
