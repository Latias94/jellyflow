use std::fmt;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

macro_rules! define_uuid_id {
    ($(#[$meta:meta])* $name:ident) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(pub Uuid);

        impl $name {
            /// Allocates a new random UUIDv4 identifier.
            #[must_use]
            pub fn new() -> Self {
                Self(Uuid::new_v4())
            }

            /// Creates a deterministic identifier from a raw `u128`.
            #[must_use]
            pub const fn from_u128(value: u128) -> Self {
                Self(Uuid::from_u128(value))
            }

            /// Creates a deterministic identifier from a `u64` (useful for database row IDs or tests).
            #[must_use]
            pub const fn from_u64(value: u64) -> Self {
                Self(Uuid::from_u128(value as u128))
            }

            /// Creates an identifier from raw 16 bytes.
            #[must_use]
            pub const fn from_bytes(bytes: [u8; 16]) -> Self {
                Self(Uuid::from_bytes(bytes))
            }

            /// Returns the underlying `u128` value.
            #[must_use]
            pub const fn as_u128(self) -> u128 {
                self.0.as_u128()
            }

            /// Returns the underlying 16-byte representation.
            #[must_use]
            pub const fn as_bytes(&self) -> &[u8; 16] {
                self.0.as_bytes()
            }
        }

        impl Default for $name {
            fn default() -> Self {
                Self::new()
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                self.0.fmt(f)
            }
        }

        impl From<Uuid> for $name {
            fn from(value: Uuid) -> Self {
                Self(value)
            }
        }

        impl From<$name> for Uuid {
            fn from(value: $name) -> Self {
                value.0
            }
        }
    };
}

define_uuid_id!(
    /// Stable identifier for a graph document.
    GraphId
);

define_uuid_id!(
    /// Stable identifier for a node.
    NodeId
);

define_uuid_id!(
    /// Stable identifier for an optional port handle.
    PortId
);

define_uuid_id!(
    /// Stable identifier for an edge connecting two nodes.
    EdgeId
);

/// A persisted edge or the connector identified by its branch child.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", content = "id", rename_all = "snake_case")]
pub enum ViewEdgeId {
    Authored(EdgeId),
    Structural(NodeId),
}
impl ViewEdgeId {
    #[must_use]
    pub const fn authored_edge(self) -> Option<EdgeId> {
        match self {
            Self::Authored(id) => Some(id),
            Self::Structural(_) => None,
        }
    }
    #[must_use]
    pub const fn structural_child(self) -> Option<NodeId> {
        match self {
            Self::Structural(id) => Some(id),
            Self::Authored(_) => None,
        }
    }
}

/// Persistent document identity paired with the optional runtime loading identity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DocumentKey {
    source_id: GraphId,
    instance_id: Option<u64>,
}

impl DocumentKey {
    #[must_use]
    pub const fn new(source_id: GraphId, instance_id: Option<u64>) -> Self {
        Self {
            source_id,
            instance_id,
        }
    }

    #[must_use]
    pub fn from_source<S: crate::GraphSource + ?Sized>(source: &S) -> Self {
        source.document_key()
    }

    #[must_use]
    pub const fn source_id(self) -> GraphId {
        self.source_id
    }

    #[must_use]
    pub const fn instance_id(self) -> Option<u64> {
        self.instance_id
    }
}
