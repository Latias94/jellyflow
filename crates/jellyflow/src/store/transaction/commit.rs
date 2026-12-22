use crate::model::Graph;
use crate::store::delta::PayloadEq;
use crate::store::history::UndoOp;
use crate::store::source::GraphIndex;
use crate::store::{
    ApplyOutcome, ChangeReceipt, GraphDelta, GraphSource, GraphStore, GraphTransaction,
    RevisionDelta, StoreError,
};

impl<N: Clone, E: Clone, P: Clone> GraphStore<N, E, P> {
    /// Runs a trusted maintenance mutation with structural validation. An unchanged graph leaves
    /// history and revisions intact. The closure's result is returned in both cases.
    /// For panic-safe snapshots, cloning a payload must produce independent mutable state.
    /// Mutations through shared interior state cannot be rolled back.
    pub fn mutate<R>(&mut self, f: impl FnOnce(&mut Graph<N, E, P>) -> R) -> Result<R, StoreError>
    where
        N: PartialEq,
        E: PartialEq,
        P: PartialEq,
    {
        let mut after = self.graph.clone();
        let out = f(&mut after);
        if let Err(errors) = after.validate() {
            return Err(StoreError::Validation(errors.len(), errors));
        }
        if self.graph == after {
            return Ok(out);
        }
        let revisions = RevisionDelta::between(&self.graph, &after);
        let index = GraphIndex::rebuild(&after);
        let before = std::mem::replace(&mut self.graph, after.clone());
        self.index = index;
        let op = UndoOp::Snapshot {
            revisions,
            before: Box::new(before),
            after: Box::new(after),
        };
        self.bump_revisions_for(&op);
        self.push_undo_op(op, None);
        Ok(out)
    }

    /// Combines trusted store operations in one transaction and one undo entry.
    /// Summary ranges are checked against the final sibling order and wings. Use [`Self::apply_change_batch`] for user commands.
    pub fn transaction<R>(
        &mut self,
        f: impl FnOnce(&mut GraphTransaction<'_, N, E, P>) -> Result<R, StoreError>,
    ) -> Result<R, StoreError> {
        self.try_transaction(f)
    }

    /// Rolls back staged operations on either a store error or a host error.
    pub fn try_transaction<R, Err: From<StoreError>>(
        &mut self,
        f: impl FnOnce(&mut GraphTransaction<'_, N, E, P>) -> Result<R, Err>,
    ) -> Result<R, Err> {
        self.commit_transaction(f, None).map(|(value, _)| value)
    }

    /// Applies a trusted remote edit without recording history or invalidating redo.
    pub fn remote_transaction<R>(
        &mut self,
        f: impl FnOnce(&mut GraphTransaction<'_, N, E, P>) -> Result<R, StoreError>,
    ) -> Result<(R, Option<ChangeReceipt>), StoreError> {
        let base = self.revisions;
        let (value, delta) = self.commit_transaction_mode(f, None, true)?;
        Ok((
            value,
            delta.map(|delta| {
                ChangeReceipt::new(self.source_id(), self.revisions, delta)
                    .with_base_revisions(base)
            }),
        ))
    }

    /// Applies a remote transaction and reports its incremental receipt.
    pub fn try_remote_transaction_receipt<Err: From<StoreError>>(
        &mut self,
        f: impl FnOnce(&mut GraphTransaction<'_, N, E, P>) -> Result<(), Err>,
    ) -> Result<ApplyOutcome, Err> {
        self.transaction_receipt_mode(f, None, true)
    }

    /// Compares payloads so a net remote no-op leaves revisions and history intact.
    pub fn try_remote_transaction_receipt_eq<Err: From<StoreError>>(
        &mut self,
        f: impl FnOnce(&mut GraphTransaction<'_, N, E, P>) -> Result<(), Err>,
    ) -> Result<ApplyOutcome, Err>
    where
        N: PartialEq,
        E: PartialEq,
        P: PartialEq,
    {
        self.transaction_receipt_mode(
            f,
            Some(PayloadEq {
                node: N::eq,
                edge: E::eq,
                port: P::eq,
            }),
            true,
        )
    }

    /// Commits an indexed transaction and reports its net changes since the base revisions.
    /// The Clone-only path conservatively counts replaced port payloads as changed.
    pub fn try_transaction_receipt<Err: From<StoreError>>(
        &mut self,
        f: impl FnOnce(&mut GraphTransaction<'_, N, E, P>) -> Result<(), Err>,
    ) -> Result<ApplyOutcome, Err> {
        self.transaction_receipt(f, None)
    }

    /// Compares original and final payloads as well as structural facts, so reverted
    /// data edits do not advance revisions or invalidate redo history.
    pub fn try_transaction_receipt_eq<Err: From<StoreError>>(
        &mut self,
        f: impl FnOnce(&mut GraphTransaction<'_, N, E, P>) -> Result<(), Err>,
    ) -> Result<ApplyOutcome, Err>
    where
        N: PartialEq,
        E: PartialEq,
        P: PartialEq,
    {
        self.transaction_receipt(
            f,
            Some(PayloadEq {
                node: N::eq,
                edge: E::eq,
                port: P::eq,
            }),
        )
    }

    fn transaction_receipt<Err: From<StoreError>>(
        &mut self,
        f: impl FnOnce(&mut GraphTransaction<'_, N, E, P>) -> Result<(), Err>,
        eq: Option<PayloadEq<N, E, P>>,
    ) -> Result<ApplyOutcome, Err> {
        self.transaction_receipt_mode(f, eq, false)
    }

    fn transaction_receipt_mode<Err: From<StoreError>>(
        &mut self,
        f: impl FnOnce(&mut GraphTransaction<'_, N, E, P>) -> Result<(), Err>,
        eq: Option<PayloadEq<N, E, P>>,
        remote: bool,
    ) -> Result<ApplyOutcome, Err> {
        let base = self.revisions;
        let ((), delta) = self.commit_transaction_mode(f, eq, remote)?;
        Ok(match delta {
            None => ApplyOutcome::Noop,
            Some(delta) => ApplyOutcome::Applied(
                ChangeReceipt::new(self.source_id(), self.revisions, delta)
                    .with_base_revisions(base),
            ),
        })
    }

    pub(super) fn commit_transaction<R, Err: From<StoreError>>(
        &mut self,
        f: impl FnOnce(&mut GraphTransaction<'_, N, E, P>) -> Result<R, Err>,
        eq: Option<PayloadEq<N, E, P>>,
    ) -> Result<(R, Option<GraphDelta>), Err> {
        self.commit_transaction_mode(f, eq, false)
    }

    fn commit_transaction_mode<R, Err: From<StoreError>>(
        &mut self,
        f: impl FnOnce(&mut GraphTransaction<'_, N, E, P>) -> Result<R, Err>,
        eq: Option<PayloadEq<N, E, P>>,
        remote: bool,
    ) -> Result<(R, Option<GraphDelta>), Err> {
        let mut guard = RollbackGuard(GraphTransaction {
            store: self,
            remote,
            touched_summary_parents: Default::default(),
            summary_edits: Default::default(),
            ops: Vec::new(),
        });
        let tx = &mut guard.0;
        let value = f(tx)?;
        tx.prune_reparented();
        tx.validate_summaries()?;
        if remote && let Err(errors) = tx.graph().validate() {
            return Err(StoreError::Validation(errors.len(), errors).into());
        }
        let (delta, revisions) = GraphDelta::from_undo_ops(tx.graph(), &tx.ops, eq.as_ref());
        // Taking the log disarms the guard, including for a net no-op.
        let ops = std::mem::take(&mut tx.ops);
        if eq.is_some() {
            tx.store.payload_eq = eq;
        }
        if delta.is_empty() && !revisions.content {
            return Ok((value, None));
        }
        let op = UndoOp::Batch { ops, revisions };
        tx.store.bump_revisions_for(&op);
        if remote {
            tx.store.remote_rev = tx.store.remote_rev.wrapping_add(1);
            tx.store.seal_undo_group();
        } else {
            tx.store.push_undo_op(op, None);
        }
        Ok((value, Some(delta)))
    }
}

// Keep Clone bounds on the private guard rather than the public handle.
struct RollbackGuard<'a, N: Clone, E: Clone, P: Clone>(GraphTransaction<'a, N, E, P>);

impl<N: Clone, E: Clone, P: Clone> Drop for RollbackGuard<'_, N, E, P> {
    fn drop(&mut self) {
        self.0.rollback_to(0);
    }
}

impl<N: Clone, E: Clone, P: Clone> GraphTransaction<'_, N, E, P> {
    pub(super) fn rollback_to(&mut self, checkpoint: usize) {
        self.summary_edits.retain(|_, edits| {
            edits.truncate(edits.partition_point(|&index| index < checkpoint));
            !edits.is_empty()
        });
        while self.ops.len() > checkpoint {
            if let Some(op) = self.ops.pop() {
                self.store.replay_undo(op);
            }
        }
    }
}
