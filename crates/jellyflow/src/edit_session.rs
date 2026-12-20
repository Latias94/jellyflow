//! Host-owned drafts for inline editing across document updates.

use crate::{DocumentKey, NodeId};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum EditPhase {
    Pending,
    Active,
    Suspended,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum EditReconcile {
    Clean,
    Dirty,
    Conflicted,
    Missing,
    WrongDocument,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditSession<T> {
    document: DocumentKey,
    target: NodeId,
    phase: EditPhase,
    baseline: T,
    draft: T,
    conflict: Option<T>,
}

impl<T> EditSession<T> {
    #[must_use]
    pub const fn document(&self) -> DocumentKey {
        self.document
    }

    #[must_use]
    pub const fn target(&self) -> NodeId {
        self.target
    }

    #[must_use]
    pub const fn phase(&self) -> EditPhase {
        self.phase
    }

    pub fn promote_active(&mut self) {
        self.phase = EditPhase::Active;
    }

    pub fn suspend(&mut self) {
        self.phase = EditPhase::Suspended;
    }

    #[must_use]
    pub const fn baseline(&self) -> &T {
        &self.baseline
    }

    #[must_use]
    pub const fn draft(&self) -> &T {
        &self.draft
    }

    pub fn draft_mut(&mut self) -> &mut T {
        &mut self.draft
    }

    #[must_use]
    pub const fn conflict(&self) -> Option<&T> {
        self.conflict.as_ref()
    }

    /// Acknowledge the latest value before explicitly saving the current draft over it.
    pub fn accept_live_as_baseline(&mut self, live: T) {
        self.baseline = live;
        self.conflict = None;
    }
}

impl<T: Clone> EditSession<T> {
    #[must_use]
    pub fn new_pending(document: DocumentKey, target: NodeId, baseline: T) -> Self {
        Self {
            document,
            target,
            phase: EditPhase::Pending,
            draft: baseline.clone(),
            baseline,
            conflict: None,
        }
    }

    #[must_use]
    pub fn new_active(document: DocumentKey, target: NodeId, baseline: T) -> Self {
        let mut session = Self::new_pending(document, target, baseline);
        session.promote_active();
        session
    }

    /// Discard the draft and adopt the current document value.
    pub fn rebase_to_live(&mut self, live: T) {
        self.draft.clone_from(&live);
        self.accept_live_as_baseline(live);
    }
}

impl<T: PartialEq> EditSession<T> {
    #[must_use]
    pub fn is_dirty(&self) -> bool {
        self.draft != self.baseline
    }

    pub fn reconcile(&mut self, current_doc: DocumentKey, live: Option<&T>) -> EditReconcile
    where
        T: Clone,
    {
        if self.document != current_doc {
            return EditReconcile::WrongDocument;
        }
        let Some(live) = live else {
            self.conflict = None;
            return EditReconcile::Missing;
        };
        if self.is_dirty() && live == &self.draft {
            self.baseline = live.clone();
            self.conflict = None;
            return EditReconcile::Clean;
        }
        if self.is_dirty() && live != &self.baseline {
            if self.conflict.as_ref() != Some(live) {
                self.conflict = Some(live.clone());
            }
            return EditReconcile::Conflicted;
        }
        self.conflict = None;
        if self.is_dirty() {
            return EditReconcile::Dirty;
        }
        if live != &self.baseline {
            self.rebase_to_live(live.clone());
        }
        EditReconcile::Clean
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::GraphId;

    #[test]
    fn edit_lifecycle_tracks_external_updates_and_explicit_resolution() {
        let key = DocumentKey::new(GraphId::from_u64(1), Some(2));
        let target = NodeId::from_u64(5);
        let mut edit = EditSession::new_pending(key, target, "initial");
        assert_eq!(
            (edit.document(), edit.target(), edit.phase()),
            (key, target, EditPhase::Pending)
        );
        edit.promote_active();
        assert_eq!(edit, EditSession::new_active(key, target, "initial"));
        edit.suspend();
        assert_eq!(edit.phase(), EditPhase::Suspended);
        assert_eq!(edit.reconcile(key, Some(&"live")), EditReconcile::Clean);
        assert_eq!((*edit.baseline(), *edit.draft()), ("live", "live"));
        edit.promote_active();
        *edit.draft_mut() = "draft";
        assert_eq!(edit.reconcile(key, Some(&"live")), EditReconcile::Dirty);
        assert_eq!(
            edit.reconcile(key, Some(&"other")),
            EditReconcile::Conflicted
        );
        assert_eq!(edit.conflict(), Some(&"other"));
        let mut converged = edit.clone();
        assert_eq!(
            converged.reconcile(key, Some(&"draft")),
            EditReconcile::Clean
        );
        assert!(!converged.is_dirty() && converged.conflict().is_none());
        assert_eq!(
            edit.reconcile(DocumentKey::new(key.source_id(), Some(3)), None),
            EditReconcile::WrongDocument
        );
        assert_eq!(edit.reconcile(key, None), EditReconcile::Missing);
        assert_eq!(*edit.draft(), "draft");
        assert_eq!(
            edit.reconcile(key, Some(&"updated")),
            EditReconcile::Conflicted
        );
        edit.accept_live_as_baseline("updated");
        assert!(edit.is_dirty());
        assert_eq!(edit.conflict(), None);
        assert_eq!(edit.reconcile(key, Some(&"updated")), EditReconcile::Dirty);
        assert_eq!(
            edit.reconcile(key, Some(&"remote")),
            EditReconcile::Conflicted
        );
        edit.rebase_to_live("remote");
        assert_eq!(edit.conflict(), None);
        assert!(!edit.is_dirty());
        assert_eq!(*edit.draft(), "remote");
    }
}
