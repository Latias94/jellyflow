use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::{Rc, Weak};

use crate::io::ViewSelectionSeed;
use crate::runtime::unwind::{PanicCollector, PanicPayload};
use crate::runtime::view_session::{RuntimePatchReconciliationReceipt, ViewGeneration, ViewShared};

use super::subscriptions::RuntimeEventHub;
use super::{GraphRuntimeEvent, RuntimePatch};

pub(super) enum QueuedNotification {
    RuntimeEvent(GraphRuntimeEvent),
    ViewPatch {
        view: Weak<ViewShared>,
        generation: ViewGeneration,
        patch: RuntimePatch,
        selection_changed: Option<ViewSelectionSeed>,
        reconciliation: RuntimePatchReconciliationReceipt,
    },
}

#[derive(Default)]
pub(super) struct NotificationPump {
    pub(super) draining: Cell<bool>,
    pub(super) deferred: Cell<u32>,
    pub(super) queue: RefCell<VecDeque<QueuedNotification>>,
}

pub(crate) struct NotificationBatchGuard<'a> {
    pump: &'a NotificationPump,
    subscriptions: Option<&'a RuntimeEventHub>,
    active: bool,
}

impl NotificationBatchGuard<'_> {
    pub(crate) fn finish(mut self) -> Option<PanicPayload> {
        self.active = false;
        self.pump.release_batch();
        self.pump.drain(self.subscriptions)
    }
}

impl Drop for NotificationBatchGuard<'_> {
    fn drop(&mut self) {
        if self.active {
            self.pump.release_batch();
        }
    }
}

pub(super) struct NotificationDrainGuard<'a>(pub(super) &'a Cell<bool>);

impl Drop for NotificationDrainGuard<'_> {
    fn drop(&mut self) {
        self.0.set(false);
    }
}

impl NotificationPump {
    pub(super) fn defer<'a>(
        &'a self,
        subscriptions: Option<&'a RuntimeEventHub>,
    ) -> NotificationBatchGuard<'a> {
        let depth = self.deferred.get();
        self.deferred.set(depth.saturating_add(1));
        NotificationBatchGuard {
            pump: self,
            subscriptions,
            active: true,
        }
    }

    fn release_batch(&self) {
        let depth = self.deferred.get();
        debug_assert!(depth > 0);
        self.deferred.set(depth.saturating_sub(1));
    }

    pub(super) fn apply_and_queue_patch(
        &self,
        patch: &RuntimePatch,
        sessions: &[(Rc<ViewShared>, ViewGeneration)],
    ) {
        let view_patches = sessions
            .iter()
            .filter_map(|(session, generation)| {
                let (selection_changed, reconciliation) =
                    session.apply_runtime_patch(patch)?.into_parts();
                Some((
                    Rc::downgrade(session),
                    *generation,
                    selection_changed,
                    reconciliation,
                ))
            })
            .collect::<Vec<_>>();
        let mut queue = self.queue.borrow_mut();
        queue.push_back(QueuedNotification::RuntimeEvent(
            GraphRuntimeEvent::Patched {
                patch: patch.clone(),
            },
        ));
        queue.extend(view_patches.into_iter().map(
            |(view, generation, selection_changed, reconciliation)| QueuedNotification::ViewPatch {
                view,
                generation,
                patch: patch.clone(),
                selection_changed,
                reconciliation,
            },
        ));
    }

    pub(super) fn drain(&self, subscriptions: Option<&RuntimeEventHub>) -> Option<PanicPayload> {
        if self.deferred.get() > 0 {
            return None;
        }
        if self.draining.replace(true) {
            return None;
        }
        let guard = NotificationDrainGuard(&self.draining);
        let mut panics = PanicCollector::default();
        loop {
            let notification = self.queue.borrow_mut().pop_front();
            let Some(notification) = notification else {
                break;
            };
            match notification {
                QueuedNotification::RuntimeEvent(event) => {
                    if let Some(subscriptions) = subscriptions {
                        panics.record(subscriptions.publish(event));
                    }
                }
                QueuedNotification::ViewPatch {
                    view,
                    generation,
                    patch,
                    selection_changed,
                    reconciliation,
                } => {
                    let Some(view) = view.upgrade() else {
                        continue;
                    };
                    panics.record(view.publish_runtime_patch(
                        generation,
                        patch,
                        selection_changed,
                        reconciliation,
                    ));
                }
            }
        }
        drop(guard);
        panics.into_payload()
    }
}
