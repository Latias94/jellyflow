use serde::{Deserialize, Serialize};

use super::{EdgeRoute, FloatingStrategy, HandlePosition};
use crate::CanvasRect;

/// Preferred horizontal wing for bilateral mindmap branches.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BranchSide {
    #[default]
    Auto,
    Left,
    Right,
}

/// Orientation of a branch and its descendants.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[non_exhaustive]
#[serde(rename_all = "snake_case")]
pub enum BranchLayoutMode {
    #[default]
    Right,
    Left,
    Bilateral,
    TopDown,
    BottomUp,
    IndentOutline,
    Radial,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BranchAxis {
    Vertical,
    Horizontal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct BranchAxes {
    pub sibling_axis: BranchAxis,
    pub growth_handle: HandlePosition,
    pub incoming_handle: HandlePosition,
}

impl BranchLayoutMode {
    /// Unresolved bilateral wings grow to the right until a layout assigns a side.
    #[must_use]
    pub const fn resolve_axes(self, effective_wing: Option<BranchSide>) -> BranchAxes {
        use HandlePosition::{Bottom, Left, Right, Top};
        let growth_handle = match self {
            Self::Bilateral if matches!(effective_wing, Some(BranchSide::Left)) => Left,
            Self::Left => Left,
            Self::Right | Self::Bilateral | Self::IndentOutline | Self::Radial => Right,
            Self::TopDown => Bottom,
            Self::BottomUp => Top,
        };
        BranchAxes {
            sibling_axis: match growth_handle {
                Left | Right => BranchAxis::Vertical,
                Top | Bottom => BranchAxis::Horizontal,
            },
            growth_handle,
            incoming_handle: growth_handle.opposite(),
        }
    }

    /// Nominal outgoing and incoming connector sides. Radial links depend on geometry.
    #[must_use]
    pub const fn connector_sides(
        self,
        effective_wing: Option<BranchSide>,
    ) -> Option<(HandlePosition, HandlePosition)> {
        match self {
            Self::Radial => None,
            Self::IndentOutline => Some((HandlePosition::Bottom, HandlePosition::Left)),
            Self::Right | Self::Left | Self::Bilateral | Self::TopDown | Self::BottomUp => {
                let axes = self.resolve_axes(effective_wing);
                Some((axes.growth_handle, axes.incoming_handle))
            }
        }
    }

    #[must_use]
    pub const fn is_radial(self) -> bool {
        matches!(self, Self::Radial)
    }

    #[must_use]
    pub const fn supports_underline(self) -> bool {
        matches!(
            self,
            Self::Right | Self::Left | Self::Bilateral | Self::IndentOutline
        )
    }
}

/// Endpoint placement for derived branch connectors.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
#[serde(rename_all = "snake_case")]
pub enum BranchAttachment {
    #[default]
    SideCenter,
    BottomUnderline {
        min_depth: u16,
        #[serde(default)]
        inset_px: f32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        baseline_ratio: Option<f32>,
    },
    Floating(FloatingStrategy),
}

impl BranchAttachment {
    /// Underlines run horizontally below cards in vertical sibling lists.
    #[must_use]
    pub const fn applies_underline_at(self, depth: usize, sibling_axis_is_vertical: bool) -> bool {
        sibling_axis_is_vertical
            && matches!(self, Self::BottomUnderline {min_depth, ..} if depth >= min_depth as usize)
    }

    pub const fn bottom_underline(min_depth: u16) -> Self {
        Self::BottomUnderline {
            min_depth,
            inset_px: 0.0,
            baseline_ratio: None,
        }
    }

    #[must_use]
    pub const fn bottom_underline_ratio(min_depth: u16, baseline_ratio: f32) -> Self {
        Self::bottom_underline(min_depth).with_baseline_ratio(baseline_ratio)
    }

    #[must_use]
    pub const fn with_inset_px(mut self, inset_px: f32) -> Self {
        if let Self::BottomUnderline {
            inset_px: value, ..
        } = &mut self
        {
            *value = inset_px;
        }
        self
    }

    #[must_use]
    pub const fn with_baseline_ratio(mut self, ratio: f32) -> Self {
        if let Self::BottomUnderline { baseline_ratio, .. } = &mut self {
            *baseline_ratio = Some(ratio);
        }
        self
    }

    /// Canvas-space underline baseline shared by branches, rails and summary brackets.
    #[must_use]
    pub fn underline_y(self, rect: CanvasRect) -> f32 {
        match self {
            Self::BottomUnderline {
                inset_px,
                baseline_ratio,
                ..
            } => (rect.top() + rect.size.height * baseline_ratio.unwrap_or(1.0).clamp(0.0, 1.0)
                - inset_px.max(0.0))
            .clamp(rect.top(), rect.bottom()),
            _ => rect.bottom(),
        }
    }

    pub fn is_valid(self) -> bool {
        match self {
            Self::BottomUnderline {
                inset_px,
                baseline_ratio,
                ..
            } => {
                inset_px.is_finite()
                    && inset_px >= 0.0
                    && baseline_ratio.is_none_or(|r| r.is_finite() && (0.0..=1.0).contains(&r))
            }
            _ => true,
        }
    }
}

/// Each absent field inherits independently from the enclosing branch.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct BranchConnectorStyle {
    pub route: Option<EdgeRoute>,
    pub attachment: Option<BranchAttachment>,
}

impl BranchConnectorStyle {
    pub const fn new() -> Self {
        Self {
            route: None,
            attachment: None,
        }
    }
    #[must_use]
    pub const fn with_route(mut self, route: EdgeRoute) -> Self {
        self.route = Some(route);
        self
    }
    #[must_use]
    pub const fn with_attachment(mut self, attachment: BranchAttachment) -> Self {
        self.attachment = Some(attachment);
        self
    }
    pub fn is_valid(self) -> bool {
        self.route.is_none_or(EdgeRoute::is_valid)
            && self.attachment.is_none_or(BranchAttachment::is_valid)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum StructuralConnectorMode {
    #[default]
    ExplicitEdges,
    DerivedFromBranchHierarchy {
        route: EdgeRoute,
        #[serde(default)]
        attachment: BranchAttachment,
    },
}

impl StructuralConnectorMode {
    pub const fn derived(route: EdgeRoute) -> Self {
        Self::derived_with_attachment(route, BranchAttachment::SideCenter)
    }
    pub const fn derived_with_attachment(route: EdgeRoute, attachment: BranchAttachment) -> Self {
        Self::DerivedFromBranchHierarchy { route, attachment }
    }
}
