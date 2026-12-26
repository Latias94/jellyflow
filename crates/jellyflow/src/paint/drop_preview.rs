//! Drop affordances. Hosts choose colors and render localized text in the supplied slots.
use super::{CanvasChromeStyle, centered, expanded};
use crate::{
    BranchSide, DEFAULT_AS_CHILD_STUB_PX, DropIntent, FramePlan, ViewPoint, ViewRect, ViewSize,
};

/// Localized captions for the built-in drop preview badges and detach pills.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DropPreviewLabels {
    pub child: &'static str,
    pub detach: &'static str,
}

impl Default for DropPreviewLabels {
    fn default() -> Self {
        Self {
            child: "+ Child",
            detach: "Detach",
        }
    }
}

impl DropPreviewLabels {
    #[must_use]
    pub const fn new(child: &'static str, detach: &'static str) -> Self {
        Self { child, detach }
    }

    #[must_use]
    pub const fn with_child(mut self, child: &'static str) -> Self {
        self.child = child;
        self
    }

    #[must_use]
    pub const fn with_detach(mut self, detach: &'static str) -> Self {
        self.detach = detach;
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DropPreviewFrameInputs {
    pub chrome: CanvasChromeStyle,
    pub attach_label_rect: Option<ViewRect>,
    pub detach_pill_size: Option<ViewSize>,
}
impl Default for DropPreviewFrameInputs {
    fn default() -> Self {
        Self::gpui_defaults()
    }
}
impl DropPreviewFrameInputs {
    pub const fn gpui_defaults() -> Self {
        Self {
            chrome: CanvasChromeStyle::gpui_defaults(),
            attach_label_rect: None,
            detach_pill_size: None,
        }
    }
    pub const fn egui_defaults() -> Self {
        Self {
            chrome: CanvasChromeStyle::egui_defaults(),
            attach_label_rect: None,
            detach_pill_size: Some(ViewSize::new(66., 22.)),
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DropPreviewStyle {
    pub opacity: f32,
    pub show_badges: bool,
    pub sibling_width: f32,
    pub child_stub_length: f32,
    pub ring_corner_radius: f32,
    pub ring_border_width: f32,
    pub merge_corner_radius: f32,
    pub container_corner_radius: f32,
    pub side_badge_corner_radius: f32,
    pub dashed_container: bool,
    pub linked_attachment: bool,
    pub ring_padding: f32,
    pub double_merge_ring: bool,
    pub sibling_cap_radius: f32,
    pub child_stub_width: f32,
    pub splice_radius: f32,
    pub splice_border_width: f32,
    pub splice_cross_arm: f32,
    pub splice_cross_width: f32,
}
impl DropPreviewStyle {
    #[must_use]
    pub const fn with_ring_corner_radius(mut self, value: f32) -> Self {
        self.ring_corner_radius = value;
        self
    }

    #[must_use]
    pub const fn with_ring_border_width(mut self, value: f32) -> Self {
        self.ring_border_width = value;
        self
    }

    #[must_use]
    pub const fn with_merge_corner_radius(mut self, value: f32) -> Self {
        self.merge_corner_radius = value;
        self
    }

    #[must_use]
    pub const fn with_container_corner_radius(mut self, value: f32) -> Self {
        self.container_corner_radius = value;
        self
    }

    #[must_use]
    pub const fn with_side_badge_corner_radius(mut self, value: f32) -> Self {
        self.side_badge_corner_radius = value;
        self
    }

    pub const fn gpui_defaults() -> Self {
        Self {
            opacity: 1.,
            show_badges: true,
            sibling_width: 3.,
            child_stub_length: DEFAULT_AS_CHILD_STUB_PX,
            ring_corner_radius: 8.0,
            ring_border_width: 2.0,
            merge_corner_radius: 10.0,
            container_corner_radius: 12.0,
            side_badge_corner_radius: 8.0,
            dashed_container: true,
            linked_attachment: false,
            ring_padding: 0.,
            double_merge_ring: false,
            sibling_cap_radius: 4.,
            child_stub_width: 3.,
            splice_radius: 12.,
            splice_border_width: 2.2,
            splice_cross_arm: 5.,
            splice_cross_width: 2.,
        }
    }
    pub const fn egui_defaults() -> Self {
        Self {
            dashed_container: false,
            linked_attachment: true,
            ring_padding: 3.,
            double_merge_ring: true,
            sibling_cap_radius: 3.5,
            child_stub_width: 2.5,
            splice_radius: 7.,
            splice_border_width: 2.,
            splice_cross_arm: 3.,
            splice_cross_width: 1.5,
            ..Self::gpui_defaults()
        }
    }
}
impl Default for DropPreviewStyle {
    fn default() -> Self {
        Self::gpui_defaults()
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub enum DropPreviewPrimitive {
    RingRect {
        rect: ViewRect,
        radius: f32,
        width: f32,
    },
    DashedRect {
        rect: ViewRect,
        radius: f32,
        width: f32,
    },
    SolidRect {
        rect: ViewRect,
        radius: f32,
    },
    LineWithCaps {
        start: ViewPoint,
        end: ViewPoint,
        width: f32,
        start_radius: f32,
        end_radius: f32,
    },
    Circle {
        center: ViewPoint,
        radius: f32,
        width: f32,
    },
    Crosshair {
        center: ViewPoint,
        arm: f32,
        width: f32,
    },
    /// Localized child label.
    BadgeSlot {
        rect: ViewRect,
        active: bool,
        side: Option<BranchSide>,
        radius: f32,
    },
    /// Localized detach label.
    PillAnchor {
        rect: ViewRect,
        radius: f32,
    },
}
#[derive(Debug, Default, Clone, PartialEq)]
pub struct DropPreviewScene {
    pub intent: Option<DropIntent>,
    pub opacity: f32,
    pub primitives: Vec<DropPreviewPrimitive>,
}

fn pill_rect(frame: &FramePlan, point: ViewPoint, size: ViewSize, viewport: ViewRect) -> ViewRect {
    let card = frame
        .foreground_nodes
        .iter()
        .chain(&frame.backdrop_nodes)
        .filter(|n| frame.presentation.drag_roots.contains(&n.id))
        .map(|n| n.screen_rect())
        .find(|r| r.contains_point(point))
        .unwrap_or_else(|| centered(point, ViewSize::new(16., 16.)));
    let gap = 7.;
    let offset = size.height * 0.5 + gap;
    let clamp = |x, y| viewport.clamp_child(centered(ViewPoint::new(x, y), size), 4.);
    let above = clamp(point.x, card.top() - offset);
    let below = clamp(point.x, card.bottom() + offset);
    let dx = size.width * 0.5 + gap;
    [
        above,
        below,
        clamp(card.left() - dx, point.y),
        clamp(card.right() + dx, point.y),
    ]
    .into_iter()
    .find(|r| r.intersect(card).is_none())
    .unwrap_or(below)
}

/// Replace the scene in painter order. Use the intent and badge slots to select
/// host colors and localized text. All lengths are logical pixels.
pub fn build_drop_preview_primitives(
    frame: &FramePlan,
    options: &DropPreviewStyle,
    inputs: &DropPreviewFrameInputs,
    out: &mut DropPreviewScene,
) {
    use DropPreviewPrimitive::*;
    out.primitives.clear();
    out.opacity = frame.drop_preview_opacity * options.opacity.clamp(0., 1.);
    out.intent = frame.presentation.drop_preview.map(|d| d.intent);
    let Some(drop) = frame.presentation.drop_preview else {
        return;
    };
    let chrome = &inputs.chrome;
    let viewport =
        crate::ViewportMetrics::new(frame.viewport, frame.viewport_size, frame.safe_insets)
            .effective_safe_view_rect()
            .unwrap_or_default();
    let project = |p| frame.viewport.screen_point_for_canvas(p);
    let target = drop
        .target_rect
        .and_then(|r| r.to_view_rect(frame.viewport));
    let v = &mut out.primitives;
    let radius = options.side_badge_corner_radius;
    if options.show_badges {
        for badge in drop.side_badges_iter() {
            if let Some(rect) = badge.rect.to_view_rect(frame.viewport) {
                v.push(BadgeSlot {
                    rect: viewport.clamp_child(rect, 0.),
                    active: badge.active,
                    side: Some(badge.side),
                    radius,
                });
            }
        }
        if v.is_empty()
            && let Some(rect) = drop.badge_rect.and_then(|r| r.to_view_rect(frame.viewport))
        {
            v.push(BadgeSlot {
                rect: viewport.clamp_child(rect, 0.),
                active: true,
                side: None,
                radius,
            });
        }
    }
    let badge = !v.is_empty();
    match drop.intent {
        DropIntent::Canvas { pos } => {
            if let Some(center) = project(pos) {
                v.push(Circle {
                    center,
                    radius: 6.,
                    width: 1.5,
                });
            }
        }
        DropIntent::InsertSibling {
            indicator_start,
            indicator_end,
            ..
        } => {
            if let (Some(start), Some(end)) = (project(indicator_start), project(indicator_end)) {
                v.push(LineWithCaps {
                    start,
                    end,
                    width: options.sibling_width,
                    start_radius: options.sibling_cap_radius,
                    end_radius: options.sibling_cap_radius,
                });
            }
        }
        DropIntent::AsChild { side, .. } => {
            if let Some(rect) = target {
                v.push(RingRect {
                    rect: expanded(rect, options.ring_padding),
                    radius: options.ring_corner_radius,
                    width: options.ring_border_width,
                });
                if !badge && let Some(mid) = rect.center() {
                    let (x, dir) = if side == BranchSide::Left {
                        (rect.left(), -1.)
                    } else {
                        (rect.right(), 1.)
                    };
                    v.push(LineWithCaps {
                        start: ViewPoint::new(x, mid.y),
                        end: ViewPoint::new(x + dir * options.child_stub_length, mid.y),
                        width: options.child_stub_width,
                        start_radius: 0.,
                        end_radius: options.sibling_cap_radius + 1.,
                    });
                }
            }
        }
        DropIntent::MergeInto { .. } => {
            if let Some(rect) = target {
                let radius = options.merge_corner_radius;
                if options.double_merge_ring {
                    v.push(RingRect {
                        rect: expanded(rect, 2.),
                        radius,
                        width: 2.2,
                    });
                    if let Some(rect) = rect.shrink(4.) {
                        v.push(RingRect {
                            rect,
                            radius: (radius - 2.).max(0.),
                            width: 1.4,
                        });
                    }
                } else {
                    v.push(RingRect {
                        rect,
                        radius,
                        width: 2.5,
                    });
                }
            }
        }
        DropIntent::CustomRegion { .. } | DropIntent::InsideContainer { .. } => {
            if let Some(rect) = target {
                let rect = expanded(rect, options.ring_padding);
                let radius = options.container_corner_radius;
                let width = options.ring_border_width;
                v.push(if options.dashed_container {
                    DashedRect {
                        rect,
                        radius,
                        width,
                    }
                } else {
                    RingRect {
                        rect,
                        radius,
                        width,
                    }
                });
            }
        }
        DropIntent::DetachBranch { pos } => {
            if let Some(center) = project(pos) {
                if let Some(size) = inputs.detach_pill_size.filter(|s| s.is_positive_finite()) {
                    v.push(Circle {
                        center,
                        radius: 8.,
                        width: 2.,
                    });
                    v.push(PillAnchor {
                        rect: pill_rect(frame, center, size, viewport),
                        radius,
                    });
                } else {
                    v.push(DashedRect {
                        rect: centered(center, ViewSize::new(28., 28.)),
                        radius: 14.,
                        width: 2.,
                    });
                    v.push(SolidRect {
                        rect: centered(center, ViewSize::new(10., 8.)),
                        radius: 2.,
                    });
                }
            }
        }
        DropIntent::AttachToEdge {
            position,
            label_slot,
            ..
        } => {
            let center = if let Some(rect) = inputs
                .attach_label_rect
                .filter(|r| label_slot.is_some() && r.is_positive_finite())
            {
                let (radius, pad) = if options.linked_attachment {
                    (rect.size.height * 0.5, 2.)
                } else {
                    (chrome.edge_label_corner_radius, 0.)
                };
                v.push(RingRect {
                    rect: expanded(rect, pad),
                    radius,
                    width: 2.,
                });
                ViewPoint::new(rect.right(), rect.top())
            } else if let Some(p) = project(position) {
                p
            } else {
                return;
            };
            if options.linked_attachment {
                let center = viewport
                    .clamp_child(centered(center, ViewSize::new(20., 20.)), 1.)
                    .center()
                    .unwrap_or(center);
                v.push(Circle {
                    center,
                    radius: 9.,
                    width: 1.5,
                });
                for d in [-2.25, 2.25] {
                    v.push(Circle {
                        center: ViewPoint::new(center.x + d, center.y - d),
                        radius: 3.75,
                        width: 1.6,
                    });
                }
            } else {
                v.push(Circle {
                    center,
                    radius: 8.,
                    width: 2.,
                });
                v.push(Circle {
                    center,
                    radius: 3.5,
                    width: 0.,
                });
            }
        }
        DropIntent::SpliceEdge { canvas_pos, .. } => {
            if let Some(center) = project(canvas_pos) {
                let radius = options.splice_radius;
                let width = options.splice_border_width;
                v.push(Circle {
                    center,
                    radius,
                    width,
                });
                v.push(Crosshair {
                    center,
                    arm: options.splice_cross_arm,
                    width: options.splice_cross_width,
                });
            }
        }
    }
}
