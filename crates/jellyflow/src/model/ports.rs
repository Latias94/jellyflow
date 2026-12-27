use serde::{Deserialize, Serialize};

use crate::ids::{NodeId, PortId};

/// Port connection direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PortDirection {
    In,
    Out,
}

/// Port connection capacity.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PortCapacity {
    /// At most one connected edge; connecting a new edge may replace the existing one depending on policy.
    Single,
    /// Arbitrary number of connected edges.
    #[default]
    Multi,
}

impl PortCapacity {
    #[must_use]
    pub const fn default_for_direction(direction: PortDirection) -> Self {
        match direction {
            PortDirection::In => Self::Single,
            PortDirection::Out => Self::Multi,
        }
    }
}

/// Side of a node or port handle where an edge attaches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HandlePosition {
    Top,
    Right,
    Bottom,
    Left,
}

impl HandlePosition {
    #[must_use]
    pub const fn fallback_for_direction(direction: PortDirection) -> Self {
        match direction {
            PortDirection::In => Self::Left,
            PortDirection::Out => Self::Right,
        }
    }

    #[must_use]
    pub const fn opposite(self) -> Self {
        match self {
            Self::Top => Self::Bottom,
            Self::Right => Self::Left,
            Self::Bottom => Self::Top,
            Self::Left => Self::Right,
        }
    }
}

/// An optional typed graph port belonging to a node, with generic application metadata `P`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Port<P = ()> {
    pub id: PortId,
    pub node: NodeId,
    /// Stable node-local key (e.g. `"a"`, `"result"`, `"branch_0"`).
    pub key: String,
    pub direction: PortDirection,
    pub capacity: PortCapacity,
    #[serde(default)]
    pub side: Option<HandlePosition>,
    /// Fraction along the side, from top or left, until a handle is measured.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fallback_ratio: Option<f32>,
    /// Application-owned port metadata (type tags, default value, UI hints).
    pub data: P,
}

impl<P: Default> Port<P> {
    #[must_use]
    pub fn new(node: NodeId, key: impl Into<String>, direction: PortDirection) -> Self {
        Self::with_data(node, key, direction, P::default())
    }
}

impl<P> Port<P> {
    #[must_use]
    pub fn with_data(
        node: NodeId,
        key: impl Into<String>,
        direction: PortDirection,
        data: P,
    ) -> Self {
        Self {
            id: PortId::new(),
            node,
            key: key.into(),
            direction,
            capacity: PortCapacity::default_for_direction(direction),
            side: None,
            fallback_ratio: None,
            data,
        }
    }

    #[must_use]
    pub const fn with_id(mut self, id: PortId) -> Self {
        self.id = id;
        self
    }

    #[must_use]
    pub const fn with_capacity(mut self, capacity: PortCapacity) -> Self {
        self.capacity = capacity;
        self
    }

    #[must_use]
    pub const fn with_side(mut self, side: HandlePosition) -> Self {
        self.side = Some(side);
        self
    }

    #[must_use]
    pub const fn with_fallback_ratio(mut self, ratio: f32) -> Self {
        self.fallback_ratio = Some(ratio);
        self
    }

    pub(crate) fn valid_fallback_ratio(&self) -> bool {
        self.fallback_ratio
            .is_none_or(|r| r.is_finite() && (0.0..=1.0).contains(&r))
    }

    #[must_use]
    pub fn resolved_side(&self) -> HandlePosition {
        self.side
            .unwrap_or_else(|| HandlePosition::fallback_for_direction(self.direction))
    }
}
