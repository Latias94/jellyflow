use crate::{RibbonSection, ViewPoint, ribbon_outline_polygon_into};

#[derive(Debug, Clone, Copy)]
pub struct GradientBand<'a> {
    pub outline: &'a [ViewPoint],
    pub first: RibbonSection,
    pub last: RibbonSection,
    pub fan: bool,
    /// Backing for the seam with the next band, in winding order.
    pub joint_backing: Option<[ViewPoint; 6]>,
}
#[derive(Debug, Default, Clone)]
pub struct GradientBandBuilder {
    outline: Vec<ViewPoint>,
}

// Follow both sides of the seam, including a fan's stationary inner vertex.
fn joint_backing([prev, joint, next]: &[RibbonSection; 3], pixel: f32) -> [ViewPoint; 6] {
    let toward = |p: ViewPoint, q: ViewPoint| {
        let dx = f64::from(q.x) - f64::from(p.x);
        let dy = f64::from(q.y) - f64::from(p.y);
        let t = (f64::from(pixel) / dx.hypot(dy)).min(0.5);
        ViewPoint::new(
            (f64::from(p.x) + dx * t) as f32,
            (f64::from(p.y) + dy * t) as f32,
        )
    };
    [
        toward(joint.left, prev.left),
        joint.left,
        toward(joint.left, next.left),
        toward(joint.right, next.right),
        joint.right,
        toward(joint.right, prev.right),
    ]
}

impl GradientBandBuilder {
    /// Compare original path distances so clipped runs keep their gradient phase.
    pub fn walk(
        &mut self,
        sections: &[RibbonSection],
        pixels_per_point: f32,
        mut can_merge: impl FnMut(f64, f64) -> bool,
        mut emit: impl FnMut(GradientBand<'_>),
    ) {
        if !pixels_per_point.is_finite()
            || pixels_per_point <= 0.
            || sections
                .iter()
                .any(|s| !s.left.is_finite() || !s.right.is_finite())
        {
            return;
        }
        // The same section terminates one band and starts the next. Only true run ends
        // carry caps, and clipping/dashing never reset the distance along the original path.
        let mut i = 0;
        while i + 1 < sections.len() {
            let mut end = i + 1;
            let fan = sections[i].distance_px == sections[end].distance_px;
            if fan {
                // Paint the entire arc in one polygon. A zero-length centerline
                // has no gradient direction and per-triangle AA would show seams.
                while end + 1 < sections.len()
                    && sections[end + 1].distance_px == sections[i].distance_px
                {
                    end += 1;
                }
            }
            // Cross a round join only when its entire fan and the next leg fit.
            if !fan {
                let start = sections[i].distance_px;
                let mut candidate = end + 1;
                while let Some(next) = sections.get(candidate) {
                    if next.distance_px == sections[end].distance_px {
                        candidate += 1;
                        continue;
                    }
                    if !can_merge(start, next.distance_px)
                        || next.center.distance_to(sections[i].center) < 0.001
                    {
                        break;
                    }
                    end = candidate;
                    candidate += 1;
                }
            }
            ribbon_outline_polygon_into(&sections[i..=end], &mut self.outline);
            emit(GradientBand {
                outline: &self.outline,
                first: sections[i],
                last: sections[end],
                fan,
                joint_backing: sections[end - 1..]
                    .first_chunk::<3>()
                    .map(|join| joint_backing(join, 1. / pixels_per_point)),
            });
            i = end;
        }
    }
}

#[test]
fn extreme_joint_and_fold_are_finite() {
    let section = |x| RibbonSection {
        center: ViewPoint::new(x, 0.),
        left: ViewPoint::new(x, -1.),
        right: ViewPoint::new(x, 1.),
        round_cap: false,
        distance_px: 0.,
    };
    let vertices = joint_backing(&[section(-2e38), section(2e38), section(-2e38)], 1.);
    assert!(vertices.iter().all(|v| v.is_finite()));
    let points = [
        ViewPoint::new(0., 2e38),
        ViewPoint::new(1., 2e38),
        ViewPoint::new(1., 2.1e38),
    ];
    let joins = crate::solve_ribbon_joins_with_fringe(&points, &[2e38; 3], 1.);
    assert_eq!(joins.len(), 1);
    assert!(joins[0].core.is_finite() && joins[0].fade.is_finite());
}
