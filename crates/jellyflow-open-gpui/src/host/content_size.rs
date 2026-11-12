use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use jellyflow_core::{CanvasSize, NodeId};
use jellyflow_runtime::{
    graph::GraphRevision,
    view::{NodeInstanceKey, ViewSession, ViewSessionError},
};
use open_gpui::{Context, Task};

use crate::activity::{OpenGpuiActivityAcquireError, OpenGpuiActivityKind, OpenGpuiActivityLease};
use crate::binding::OpenGpuiMountCapability;
use crate::port_handle::{OpenGpuiMeasurementError, OpenGpuiPendingMeasurements};
use crate::size_policy::{
    OpenGpuiNodeSizeCommand, OpenGpuiNodeSizeEpoch, OpenGpuiNodeSizePolicy, OpenGpuiNodeSizeState,
    OpenGpuiNodeSizeUpdate,
};

use super::OpenGpuiSceneHost;
use super::retained_node_owner::{RetainedContentSizeSource, RetainedNodeOwner};

#[derive(Default)]
pub(super) struct ContentSizeEffects {
    diagnostics: Vec<String>,
    request_next_frame: bool,
}

impl ContentSizeEffects {
    pub(super) fn diagnostics(self) -> impl Iterator<Item = String> {
        self.diagnostics.into_iter()
    }

    pub(super) const fn requests_next_frame(&self) -> bool {
        self.request_next_frame
    }
}

struct ContentSizeNode {
    mount: OpenGpuiMountCapability,
    binding_revision: GraphRevision,
    policy: OpenGpuiNodeSizePolicy,
    canonical_size: CanvasSize,
    content_epoch: u64,
    epoch_live: bool,
    sample_materialized: bool,
    missed_samples: u8,
    reducer: OpenGpuiNodeSizeState,
}

impl ContentSizeNode {
    fn epoch(&self, environment: u64) -> OpenGpuiNodeSizeEpoch {
        OpenGpuiNodeSizeEpoch::new(self.content_epoch, environment)
    }
}

#[derive(Clone)]
struct ContentSizeTarget {
    mount: OpenGpuiMountCapability,
    binding_revision: GraphRevision,
    policy: OpenGpuiNodeSizePolicy,
    command: OpenGpuiNodeSizeCommand,
    staging_retried: bool,
}

#[derive(Default)]
enum PublicationRecovery {
    #[default]
    Fresh,
    Requested,
    Dirty,
}

struct PendingContentSize {
    target: ContentSizeTarget,
    lease: Option<OpenGpuiActivityLease>,
    recovery: PublicationRecovery,
}

struct CapacityWait {
    owner: Rc<()>,
    identity: Rc<()>,
    _task: Task<()>,
}

pub(super) struct ContentSizeOwner {
    nodes: BTreeMap<NodeInstanceKey, ContentSizeNode>,
    queued: BTreeMap<NodeInstanceKey, ContentSizeTarget>,
    pending: BTreeMap<NodeInstanceKey, PendingContentSize>,
    environment_epoch: u64,
    environment_live: bool,
    owner: Rc<()>,
    capacity_wait: Option<CapacityWait>,
    capacity_ready: bool,
}

impl Default for ContentSizeOwner {
    fn default() -> Self {
        Self {
            nodes: BTreeMap::new(),
            queued: BTreeMap::new(),
            pending: BTreeMap::new(),
            environment_epoch: 0,
            environment_live: true,
            owner: Rc::new(()),
            capacity_wait: None,
            capacity_ready: false,
        }
    }
}

impl ContentSizeOwner {
    pub(super) fn environment_epoch(&self) -> u64 {
        self.environment_epoch
    }

    pub(super) fn candidate_sizes(&self) -> BTreeMap<NodeInstanceKey, (GraphRevision, CanvasSize)> {
        self.pending
            .iter()
            .filter(|(instance, pending)| self.target_is_current(instance, &pending.target))
            .map(|(instance, pending)| {
                (
                    instance.clone(),
                    (
                        pending.target.binding_revision,
                        pending.target.command.size(),
                    ),
                )
            })
            .collect()
    }

    pub(super) fn synchronize_retained(
        &mut self,
        sources: Vec<RetainedContentSizeSource>,
    ) -> ContentSizeEffects {
        let mut effects = ContentSizeEffects::default();
        let sources = sources
            .into_iter()
            .map(|source| (source.instance.clone(), source))
            .collect::<BTreeMap<_, _>>();
        let retired = self
            .nodes
            .keys()
            .filter(|instance| !sources.contains_key(*instance))
            .cloned()
            .collect::<Vec<_>>();
        for instance in retired {
            self.retire_target(&instance);
            self.nodes.remove(&instance);
        }
        for (instance, source) in sources {
            let policy = source.registration_policy.size_policy();
            let reset = self.nodes.get(&instance).is_some_and(|state| {
                !state.mount.is_same_mount(&source.mount)
                    || state.binding_revision != source.binding_revision
                    || state.policy != policy
                    || (state.canonical_size != source.canonical_size
                        && !state
                            .reducer
                            .recognizes_authoritative_size(policy, source.canonical_size))
            });
            if reset {
                self.retire_target(&instance);
            }
            if let Some(state) = self.nodes.get_mut(&instance) {
                state.mount = source.mount;
                state.binding_revision = source.binding_revision;
                state.policy = policy;
                state.canonical_size = source.canonical_size;
                if reset {
                    state.missed_samples = 0;
                    state.sample_materialized = false;
                    if !advance_epoch(&mut state.content_epoch, &mut state.epoch_live) {
                        effects.diagnostics.push(format!(
                            "content size identity exhausted for node {:?}",
                            instance.node(),
                        ));
                        continue;
                    }
                    if let Err(error) = state
                        .reducer
                        .reset_epoch(state.epoch(self.environment_epoch), source.canonical_size)
                    {
                        state.epoch_live = false;
                        effects.diagnostics.push(error.to_string());
                    }
                }
            } else if let Ok(reducer) = OpenGpuiNodeSizeState::new(
                OpenGpuiNodeSizeEpoch::new(0, self.environment_epoch),
                source.canonical_size,
            ) {
                self.nodes.insert(
                    instance,
                    ContentSizeNode {
                        mount: source.mount,
                        binding_revision: source.binding_revision,
                        policy,
                        canonical_size: source.canonical_size,
                        content_epoch: 0,
                        epoch_live: true,
                        sample_materialized: false,
                        missed_samples: 0,
                        reducer,
                    },
                );
            } else {
                effects
                    .diagnostics
                    .push("ignored invalid canonical content size".to_owned());
            }
        }
        effects.request_next_frame = self.needs_frame();
        effects
    }

    pub(super) fn advance_environment(&mut self) -> ContentSizeEffects {
        self.retire_all_targets();
        if !self.environment_live {
            return ContentSizeEffects::default();
        }
        if !advance_epoch(&mut self.environment_epoch, &mut self.environment_live) {
            return ContentSizeEffects {
                diagnostics: vec!["content size environment identity exhausted".to_owned()],
                request_next_frame: false,
            };
        }
        let mut effects = ContentSizeEffects::default();
        for state in self.nodes.values_mut().filter(|state| state.epoch_live) {
            state.missed_samples = 0;
            state.sample_materialized = false;
            if let Err(error) = state
                .reducer
                .reset_epoch(state.epoch(self.environment_epoch), state.canonical_size)
            {
                state.epoch_live = false;
                effects.diagnostics.push(error.to_string());
            }
        }
        effects.request_next_frame = true;
        effects
    }

    pub(super) fn invalidate_content(
        &mut self,
        instance: &NodeInstanceKey,
        mount: &OpenGpuiMountCapability,
    ) -> (bool, ContentSizeEffects) {
        if !self
            .nodes
            .get(instance)
            .is_some_and(|state| state.mount.is_same_mount(mount))
        {
            return (false, ContentSizeEffects::default());
        }
        self.retire_target(instance);
        let state = self
            .nodes
            .get_mut(instance)
            .expect("the current mount was checked");
        state.missed_samples = 0;
        state.sample_materialized = false;
        let mut effects = ContentSizeEffects::default();
        if !self.environment_live || !state.epoch_live {
            return (true, effects);
        }
        if !advance_epoch(&mut state.content_epoch, &mut state.epoch_live) {
            effects.diagnostics.push(format!(
                "content size identity exhausted for node {:?}",
                instance.node(),
            ));
        } else if let Err(error) = state
            .reducer
            .reset_epoch(state.epoch(self.environment_epoch), state.canonical_size)
        {
            state.epoch_live = false;
            effects.diagnostics.push(error.to_string());
        } else {
            effects.request_next_frame = true;
        }
        (true, effects)
    }

    pub(super) fn retire_mounts<'mount>(
        &mut self,
        mounts: impl IntoIterator<Item = (&'mount NodeInstanceKey, &'mount OpenGpuiMountCapability)>,
    ) -> ContentSizeEffects {
        for (instance, mount) in mounts {
            if self
                .nodes
                .get(instance)
                .is_some_and(|state| state.mount.is_same_mount(mount))
            {
                self.retire_target(instance);
                self.nodes.remove(instance);
            }
        }
        ContentSizeEffects::default()
    }

    pub(super) fn activate_measurements(
        &self,
        sources: Vec<RetainedContentSizeSource>,
        measurements: &Rc<OpenGpuiPendingMeasurements>,
    ) -> Vec<OpenGpuiMeasurementError> {
        sources
            .into_iter()
            .filter_map(|source| {
                let state = self.nodes.get(&source.instance)?;
                if !self.environment_live
                    || !state.epoch_live
                    || !state.mount.is_same_mount(&source.mount)
                {
                    return None;
                }
                source
                    .measurement
                    .activate(
                        measurements,
                        source.presentation,
                        state.content_epoch,
                        source.canonical_size,
                    )
                    .err()
            })
            .collect()
    }

    pub(super) fn observe_measurements(
        &mut self,
        measurements: &OpenGpuiPendingMeasurements,
        accepted_nodes: &BTreeSet<NodeId>,
    ) -> ContentSizeEffects {
        let mut effects = ContentSizeEffects::default();
        if !self.environment_live || measurements.environment_epoch() != self.environment_epoch {
            return effects;
        }
        let mut updates = Vec::new();
        let mut observed = BTreeSet::new();
        for (instance, epoch, measured_size) in measurements.content_sizes() {
            if !accepted_nodes.contains(&instance.node()) {
                continue;
            }
            let Some(state) = self.nodes.get_mut(&instance) else {
                continue;
            };
            if !state.epoch_live || epoch != state.content_epoch {
                continue;
            }
            let update = state.reducer.observe(
                state.policy,
                state.epoch(self.environment_epoch),
                state.canonical_size,
                measured_size,
            );
            observed.insert(instance.clone());
            updates.push((instance, update));
        }
        for (instance, state) in &mut self.nodes {
            state.sample_materialized = measurements.materialized_layout_basis(instance).is_some();
            if observed.contains(instance) || !state.reducer.needs_sample(state.policy) {
                state.missed_samples = 0;
            } else if state.sample_materialized {
                state.missed_samples = state.missed_samples.saturating_add(1);
            } else {
                state.missed_samples = 2;
            }
        }
        for (instance, update) in updates {
            self.queue_update(instance, update, &mut effects);
        }
        effects.request_next_frame |= self.needs_frame();
        effects
    }

    pub(super) fn stage_layouts(
        &mut self,
        retained: &RetainedNodeOwner,
        view: &ViewSession,
        cx: &mut Context<OpenGpuiSceneHost>,
    ) -> ContentSizeEffects {
        let mut effects = ContentSizeEffects::default();
        if self.capacity_ready {
            self.capacity_wait = None;
            self.capacity_ready = false;
        }
        if self.queued.is_empty() {
            self.capacity_wait = None;
            return effects;
        }
        let instances = self.queued.keys().cloned().collect::<Vec<_>>();
        let admissible = retained.content_size_admission_batch(&instances, instances.len());
        let mut blocked_on_capacity = admissible.len() < instances.len();
        for instance in admissible {
            let Some(mut target) = self.queued.remove(&instance) else {
                continue;
            };
            if !self.target_is_current(&instance, &target) {
                self.retire_ticket(&instance, target);
                continue;
            }
            let Some(activity) = retained.activity_for_mount(&instance, &target.mount) else {
                self.retire_ticket(&instance, target);
                continue;
            };
            let lease = match activity.acquire(OpenGpuiActivityKind::Mutation) {
                Ok(lease) => lease,
                Err(OpenGpuiActivityAcquireError::ProtectedCapacityExceeded { .. }) => {
                    blocked_on_capacity = true;
                    self.queued.insert(instance, target);
                    continue;
                }
                Err(error) => {
                    effects
                        .diagnostics
                        .push(format!("intrinsic layout retention unavailable: {error}"));
                    self.fail_target(instance, target, &mut effects);
                    continue;
                }
            };
            let invalidation = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                view.invalidate_node_layout(&instance)
            })) {
                Ok(result) => result,
                Err(payload) => {
                    self.pending.insert(
                        instance,
                        PendingContentSize {
                            target,
                            lease: Some(lease),
                            recovery: PublicationRecovery::Fresh,
                        },
                    );
                    cx.notify();
                    std::panic::resume_unwind(payload);
                }
            };
            match invalidation {
                Ok(true) => {
                    self.pending.insert(
                        instance,
                        PendingContentSize {
                            target,
                            lease: Some(lease),
                            recovery: PublicationRecovery::Fresh,
                        },
                    );
                    effects.request_next_frame = true;
                }
                Err(ViewSessionError::Busy) if !target.staging_retried => {
                    target.staging_retried = true;
                    self.queued.insert(instance, target);
                    effects.request_next_frame = true;
                }
                Ok(false) => {
                    self.retire_ticket(&instance, target);
                }
                Err(error) => {
                    effects
                        .diagnostics
                        .push(format!("failed to stage intrinsic node layout: {error}"));
                    self.fail_target(instance, target, &mut effects);
                }
            }
        }
        if blocked_on_capacity && !self.queued.is_empty() && self.capacity_wait.is_none() {
            let wait = retained.wait_for_content_size_capacity();
            let owner = Rc::clone(&self.owner);
            let identity = Rc::new(());
            let callback_owner = Rc::clone(&owner);
            let callback_identity = Rc::clone(&identity);
            let host = cx.weak_entity();
            let task = cx.spawn(async move |_, cx| {
                wait.await;
                let _ = host.update(cx, |host, cx| {
                    if host
                        .content_sizes
                        .capacity_wait
                        .as_ref()
                        .is_some_and(|wait| {
                            Rc::ptr_eq(&wait.owner, &callback_owner)
                                && Rc::ptr_eq(&wait.identity, &callback_identity)
                        })
                        && Rc::ptr_eq(&host.content_sizes.owner, &callback_owner)
                    {
                        host.content_sizes.capacity_ready = true;
                        cx.notify();
                    }
                });
            });
            self.capacity_wait = Some(CapacityWait {
                owner,
                identity,
                _task: task,
            });
        }
        effects
    }

    pub(super) fn observe_publication_after_feedback(
        &mut self,
        retained: &RetainedNodeOwner,
        view: &ViewSession,
        materialized: &BTreeSet<NodeInstanceKey>,
        stale_nodes: &BTreeSet<NodeId>,
        measurements: &OpenGpuiPendingMeasurements,
    ) -> ContentSizeEffects {
        let mut effects = ContentSizeEffects::default();
        if !self.environment_live || measurements.environment_epoch() != self.environment_epoch {
            return effects;
        }
        let geometry = view.geometry_snapshot().ok();
        let instances = self.pending.keys().cloned().collect::<Vec<_>>();
        for instance in instances {
            let pending = self
                .pending
                .get(&instance)
                .expect("the pending layout was collected");
            if !self.target_is_current(&instance, &pending.target)
                || !retained.contains_mount(&instance, &pending.target.mount)
            {
                self.retire_target(&instance);
                continue;
            }
            let published =
                measurements
                    .canonical_layout_basis(&instance)
                    .is_some_and(|(generation, size)| {
                        pending
                            .target
                            .policy
                            .sizes_are_equivalent(size, pending.target.command.size())
                            && geometry.as_ref().is_some_and(|geometry| {
                                geometry
                                    .retained_node(instance.node())
                                    .is_some_and(|node| node.layout_generation() == generation)
                                    && retained.has_complete_content_size_publication(
                                        &instance,
                                        &pending.target.mount,
                                        pending.target.command.size(),
                                        pending.target.policy,
                                        geometry,
                                    )
                            })
                    });
            if published {
                let pending = self
                    .pending
                    .remove(&instance)
                    .expect("the accepted layout remains pending");
                let state = self
                    .nodes
                    .get_mut(&instance)
                    .expect("the layout target is current");
                state.canonical_size = pending.target.command.size();
                let update = state
                    .reducer
                    .complete_satisfied(state.policy, pending.target.command.ticket());
                self.queue_update(instance, update, &mut effects);
            } else if !materialized.contains(&instance)
                || measurements
                    .materialized_layout_basis(&instance)
                    .is_some_and(|(_, size)| {
                        pending
                            .target
                            .policy
                            .sizes_are_equivalent(size, pending.target.command.size())
                    })
            {
                let pending = self
                    .pending
                    .get_mut(&instance)
                    .expect("the unaccepted layout remains pending");
                match pending.recovery {
                    PublicationRecovery::Fresh => {
                        pending.recovery = PublicationRecovery::Requested;
                        effects.request_next_frame = true;
                    }
                    PublicationRecovery::Requested => {
                        pending.recovery = PublicationRecovery::Dirty;
                        pending.lease = None;
                        effects.diagnostics.push(format!(
                            "intrinsic size for node {:?} still needs complete accepted geometry; materialized={}, stale={}; pausing layout recovery",
                            instance.node(), materialized.contains(&instance), stale_nodes.contains(&instance.node()),
                        ));
                    }
                    PublicationRecovery::Dirty => {}
                }
            }
        }
        effects.request_next_frame |= self.needs_frame();
        effects
    }

    pub(super) fn awaiting_publication_nodes(&self) -> BTreeSet<NodeId> {
        self.pending
            .iter()
            .filter(|(_, pending)| pending.lease.is_some())
            .map(|(instance, _)| instance.node())
            .collect()
    }

    pub(super) fn needs_frame(&self) -> bool {
        self.environment_live
            && (self.capacity_ready
                || (!self.queued.is_empty() && self.capacity_wait.is_none())
                || self
                    .pending
                    .values()
                    .any(|pending| !matches!(pending.recovery, PublicationRecovery::Dirty))
                || self.nodes.values().any(|state| {
                    state.epoch_live
                        && state.sample_materialized
                        && state.missed_samples < 2
                        && state.reducer.needs_sample(state.policy)
                }))
    }

    pub(super) fn clear(&mut self) {
        self.owner = Rc::new(());
        self.retire_all_targets();
        self.nodes.clear();
    }

    #[cfg(test)]
    pub(super) fn queued_len(&self) -> usize {
        self.queued.len()
    }

    #[cfg(test)]
    pub(super) fn pending_len(&self) -> usize {
        self.pending.len()
    }

    #[cfg(test)]
    pub(super) fn has_capacity_wait(&self) -> bool {
        self.capacity_wait.is_some()
    }

    #[cfg(test)]
    pub(super) fn has_targets(&self) -> bool {
        !self.queued.is_empty() || !self.pending.is_empty()
    }

    #[cfg(test)]
    pub(super) fn issue_stable_height_for_test(
        &mut self,
        instance: &NodeInstanceKey,
        height: f32,
    ) -> ContentSizeEffects {
        let mut effects = ContentSizeEffects::default();
        let state = self
            .nodes
            .get_mut(instance)
            .expect("current content size instance");
        let desired = CanvasSize {
            width: state.canonical_size.width,
            height,
        };
        let samples = state
            .policy
            .convergence()
            .expect("content size policy")
            .stable_samples();
        let mut updates = Vec::new();
        for _ in 0..samples {
            updates.push(state.reducer.observe(
                state.policy,
                state.epoch(self.environment_epoch),
                state.canonical_size,
                desired,
            ));
        }
        for update in updates {
            self.queue_update(instance.clone(), update, &mut effects);
        }
        effects.request_next_frame |= self.needs_frame();
        effects
    }

    fn target_is_current(&self, instance: &NodeInstanceKey, target: &ContentSizeTarget) -> bool {
        self.nodes.get(instance).is_some_and(|state| {
            self.environment_live
                && state.epoch_live
                && state.mount.is_same_mount(&target.mount)
                && state.binding_revision == target.binding_revision
                && state.policy == target.policy
                && state.epoch(self.environment_epoch) == target.command.epoch()
        })
    }

    fn queue_update(
        &mut self,
        instance: NodeInstanceKey,
        update: OpenGpuiNodeSizeUpdate,
        effects: &mut ContentSizeEffects,
    ) {
        if let Some(diagnostic) = update.diagnostic() {
            effects.diagnostics.push(format!(
                "content size convergence froze for node {:?}: reason={:?}, attempts={}, last_applied={:?}, suppressed={:?}",
                instance.node(), diagnostic.reason(), diagnostic.attempts(), diagnostic.last_applied_size(), diagnostic.suppressed_size(),
            ));
        }
        if let Some(command) = update.command()
            && let Some(state) = self.nodes.get(&instance)
        {
            self.queued.insert(
                instance,
                ContentSizeTarget {
                    mount: state.mount.clone(),
                    binding_revision: state.binding_revision,
                    policy: state.policy,
                    command,
                    staging_retried: false,
                },
            );
        }
    }

    fn retire_target(&mut self, instance: &NodeInstanceKey) {
        if let Some(target) = self.queued.remove(instance) {
            self.retire_ticket(instance, target);
        }
        if let Some(pending) = self.pending.remove(instance) {
            self.retire_ticket(instance, pending.target);
        }
    }

    fn retire_ticket(&mut self, instance: &NodeInstanceKey, target: ContentSizeTarget) {
        if let Some(state) = self.nodes.get_mut(instance) {
            let _ = state.reducer.retire(target.command.ticket());
        }
    }

    fn fail_target(
        &mut self,
        instance: NodeInstanceKey,
        target: ContentSizeTarget,
        effects: &mut ContentSizeEffects,
    ) {
        if let Some(state) = self.nodes.get_mut(&instance) {
            let update = state
                .reducer
                .complete_definitive_failure(state.policy, target.command.ticket());
            self.queue_update(instance, update, effects);
        }
    }

    fn retire_all_targets(&mut self) {
        self.capacity_wait = None;
        self.capacity_ready = false;
        let instances = self
            .queued
            .keys()
            .chain(self.pending.keys())
            .cloned()
            .collect::<BTreeSet<_>>();
        for instance in instances {
            self.retire_target(&instance);
        }
    }
}

fn advance_epoch(epoch: &mut u64, live: &mut bool) -> bool {
    if !*live {
        return false;
    }
    let Some(next) = epoch.checked_add(1) else {
        *live = false;
        return false;
    };
    *epoch = next;
    true
}

impl OpenGpuiSceneHost {
    pub(super) fn apply_content_size_effects(&mut self, effects: ContentSizeEffects) -> bool {
        let request = effects.requests_next_frame();
        for diagnostic in effects.diagnostics() {
            self.record_command_diagnostic(diagnostic);
        }
        request
    }

    pub(super) fn synchronize_content_size_mounts(&mut self) -> bool {
        let Ok(snapshot) = self.view.graph_snapshot() else {
            return false;
        };
        let sources = self
            .retained_nodes
            .content_size_sources()
            .into_iter()
            .filter(|source| {
                snapshot.node_lifetime_key(source.instance.node())
                    == Some(source.instance.lifetime())
                    && snapshot
                        .graph()
                        .node(&source.instance.node())
                        .is_some_and(|node| !node.hidden)
            })
            .collect();
        let effects = self.content_sizes.synchronize_retained(sources);
        self.apply_content_size_effects(effects)
    }

    pub(super) fn activate_content_size_measurements(
        &mut self,
        measurements: &Rc<OpenGpuiPendingMeasurements>,
    ) {
        for error in self.content_sizes.activate_measurements(
            self.retained_nodes.active_content_size_sources(),
            measurements,
        ) {
            self.record_measurement_failure(error);
        }
    }

    pub(super) fn observe_content_measurements(
        &mut self,
        measurements: &OpenGpuiPendingMeasurements,
        accepted: &BTreeSet<NodeId>,
    ) -> bool {
        let effects = self
            .content_sizes
            .observe_measurements(measurements, accepted);
        self.apply_content_size_effects(effects)
    }

    pub(super) fn observe_content_size_publication_after_feedback(
        &mut self,
        stale: &BTreeSet<NodeId>,
        measurements: &OpenGpuiPendingMeasurements,
    ) -> bool {
        let effects = self.content_sizes.observe_publication_after_feedback(
            &self.retained_nodes,
            &self.view,
            &self.materialized_frame_instances,
            stale,
            measurements,
        );
        self.apply_content_size_effects(effects)
    }

    pub(super) fn stage_content_size_layouts(&mut self, cx: &mut Context<Self>) -> bool {
        let effects = self
            .content_sizes
            .stage_layouts(&self.retained_nodes, &self.view, cx);
        self.apply_content_size_effects(effects)
    }
}
