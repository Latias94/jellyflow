use crate::ids::DocumentKey;

use super::{GraphRevisions, GraphSource};

/// Revision axes invalidated since an earlier observation.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct RevisionDelta {
    pub topology: bool,
    pub geometry: bool,
    pub content: bool,
}

impl RevisionDelta {
    pub const ALL: Self = Self::new(true, true, true);

    #[must_use]
    pub const fn new(topology: bool, geometry: bool, content: bool) -> Self {
        Self {
            topology,
            geometry,
            content,
        }
    }

    #[must_use]
    pub const fn is_empty(self) -> bool {
        !self.topology && !self.geometry && !self.content
    }

    #[must_use]
    pub const fn topology_or_geometry_changed(self) -> bool {
        self.topology || self.geometry
    }
}

impl GraphRevisions {
    /// Compares counters for the same document loading, including wrapped counters.
    #[must_use]
    pub const fn changed_since(&self, previous: &Self) -> RevisionDelta {
        RevisionDelta::new(
            self.topology != previous.topology,
            self.geometry != previous.geometry,
            self.content != previous.content,
        )
    }

    #[must_use]
    pub const fn topology_or_geometry_changed(&self, previous: &Self) -> bool {
        self.changed_since(previous).topology_or_geometry_changed()
    }
}

/// A document loading and its revision counters captured together.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct DocumentStamp {
    pub key: DocumentKey,
    /// Default counters are used when the source does not expose revisions.
    pub revisions: GraphRevisions,
    has_revisions: bool,
}

impl DocumentStamp {
    #[must_use]
    pub const fn new(key: DocumentKey, revisions: GraphRevisions) -> Self {
        Self {
            key,
            revisions,
            has_revisions: true,
        }
    }

    #[must_use]
    pub fn of<S: GraphSource + ?Sized>(source: &S) -> Self {
        let revisions = source.revisions();
        Self {
            key: source.document_key(),
            revisions: revisions.unwrap_or_default(),
            has_revisions: revisions.is_some(),
        }
    }

    /// Returns the counters when they can be used as revision preconditions.
    #[must_use]
    pub const fn known_revisions(&self) -> Option<GraphRevisions> {
        if self.has_revisions {
            Some(self.revisions)
        } else {
            None
        }
    }

    /// Different documents or loadings invalidate every axis, even with equal counters.
    /// Missing counters conservatively invalidate every axis on every observation.
    #[must_use]
    pub fn changed_since(&self, previous: &Self) -> RevisionDelta {
        if self.key != previous.key || !self.has_revisions || !previous.has_revisions {
            return RevisionDelta::ALL;
        }
        self.revisions.changed_since(&previous.revisions)
    }

    #[must_use]
    pub fn topology_or_geometry_changed(&self, previous: &Self) -> bool {
        self.changed_since(previous).topology_or_geometry_changed()
    }
}
