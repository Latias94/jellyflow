use crate::{ViewPoint, ViewRect, ViewSize};

#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct ExitingNodeStyle<C> {
    pub fill: C,
    pub border: C,
    pub border_width_px: f32,
    pub corner_radius_px: f32,
}

/// Fade the card and its outline together, preserving the first frame's body alpha.
#[must_use]
pub fn resolve_exiting_node_style<C: Copy>(
    item: &crate::ExitingNodeItem,
    palette: &crate::CanvasPalette<C>,
    scale_alpha: impl Fn(C, f32) -> C,
) -> ExitingNodeStyle<C> {
    let accent = if item.is_container {
        palette.edges.proxied
    } else {
        palette.edges.structural
    };
    let opacity = item.opacity.clamp(0., 1.);
    ExitingNodeStyle {
        fill: scale_alpha(palette.surface.card, opacity),
        border: scale_alpha(accent, opacity),
        border_width_px: 1.5,
        corner_radius_px: (7. * item.scale).clamp(1., 12.),
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct IndicatorGeometry {
    pub pill_rect: ViewRect,
    pub arrow: [ViewPoint; 3],
    pub caption_origin: Option<ViewPoint>,
}

/// Caption dimensions are already measured at the host's UI scale. Use the
/// returned size for placement and the placed center for the final geometry.
#[must_use]
pub fn resolve_indicator_geometry(
    item: &crate::OffscreenIndicatorItem,
    caption_size: Option<ViewSize>,
    style: &crate::OffscreenIndicatorStyle,
    ui_scale: f32,
) -> IndicatorGeometry {
    let scale = if ui_scale.is_finite() && ui_scale > 0. {
        ui_scale
    } else {
        1.
    };
    let arrow_size = 10. * scale;
    let gap = 4. * scale;
    let text = caption_size.unwrap_or(ViewSize::ZERO);
    let extra = caption_size.map_or(0., |_| text.width + gap);
    let size = ViewSize::new(
        arrow_size + extra + 2. * style.padding_x_px.max(0.) * scale,
        (arrow_size.max(text.height) + 2. * style.padding_y_px.max(0.) * scale)
            .max(style.min_height_px * scale),
    );
    let p = item.screen_pos;
    let d = item.direction;
    let side = if d.x > 0. { 1. } else { -1. };
    let x = p.x + side * extra * 0.5;
    let at = |along: f32, across: f32| {
        ViewPoint::new(
            x + (d.x * along - d.y * across) * scale,
            p.y + (d.y * along + d.x * across) * scale,
        )
    };
    IndicatorGeometry {
        pill_rect: super::centered(p, size),
        arrow: [at(-2.5, -4.), at(2.5, 0.), at(-2.5, 4.)],
        caption_origin: caption_size.map(|s| {
            ViewPoint::new(
                p.x - (s.width + side * (arrow_size + gap)) * 0.5,
                p.y - s.height * 0.5,
            )
        }),
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct MiniMapNodeInk<C> {
    pub fill: C,
    pub border: Option<(C, f32)>,
}

/// Resolve before adapter-specific dimming and accent-bar painting.
#[must_use]
pub fn resolve_minimap_node_ink<C: Copy>(
    node: &crate::MiniMapNodeRect,
    palette: &crate::MiniMapPalette<C>,
    override_style: Option<&crate::MiniMapNodeStyle<C>>,
) -> MiniMapNodeInk<C> {
    let fill = override_style
        .and_then(|s| s.fill)
        .unwrap_or(if node.selected {
            palette.node_selected
        } else if node.is_container {
            palette.container
        } else {
            palette.node
        });
    let border = override_style.and_then(|s| s.border).or_else(|| {
        if node.is_container {
            None
        } else if node.selected {
            Some(palette.node_selected)
        } else if node.emphasis == crate::NodeEmphasis::Highlighted {
            Some(palette.viewport_stroke)
        } else {
            None
        }
    });
    MiniMapNodeInk {
        fill,
        border: border.map(|color| (color, 1.)),
    }
}

/// Write a closed clockwise outline, reusing the caller's buffer.
pub fn rounded_rect_outline_into(rect: ViewRect, radius: f32, out: &mut Vec<ViewPoint>) {
    use std::f32::consts::FRAC_PI_2;
    out.clear();
    let max_radius = (rect.size.width.min(rect.size.height) * 0.5).max(0.);
    let r = if radius.is_finite() && max_radius.is_finite() {
        radius.clamp(0., max_radius)
    } else {
        0.
    };
    let (left, top, right, bottom) = (rect.left(), rect.top(), rect.right(), rect.bottom());
    if r <= 0.5 {
        out.extend([
            rect.origin,
            ViewPoint::new(right, top),
            ViewPoint::new(right, bottom),
            ViewPoint::new(left, bottom),
            rect.origin,
        ]);
        return;
    }
    const STEPS: usize = 6;
    out.reserve(4 * (STEPS + 1) + 1);
    for (x, y, start) in [
        (right - r, top + r, -1.),
        (right - r, bottom - r, 0.),
        (left + r, bottom - r, 1.),
        (left + r, top + r, 2.),
    ] {
        for i in 0..=STEPS {
            let (sin, cos) = ((start + i as f32 / STEPS as f32) * FRAC_PI_2).sin_cos();
            let p = ViewPoint::new(x + r * cos, y + r * sin);
            if out.last().is_none_or(|prev| prev.distance_to(p) > 0.01) {
                out.push(p);
            }
        }
    }
    let first = out[0];
    if out.last().unwrap().distance_to(first) <= 0.01 {
        *out.last_mut().unwrap() = first;
    } else {
        out.push(first);
    }
}
