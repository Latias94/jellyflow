use std::sync::Arc;
use std::task::Waker;

use jellyflow_core::{
    CanvasPoint, CanvasRect, CanvasSize, GraphBuilder, GraphId, Node, NodeId, NodeKindKey,
};
use jellyflow_runtime::{
    graph::{ExternalGraphDocument, ExternalGraphFacts, GraphRuntimePolicy},
    interaction::{
        BoundInteractionSubmission, CanvasInteractionConfig, CanvasInteractionEffect,
        CanvasInteractionSession, ExternalGraphEffect, GraphMutationIntent, NodeNudgeDirection,
    },
    schema::{NodeCatalog, NodeKindSpec},
    view::{FrameRequest, RendererStamp, ViewSession, ViewSessionOptions},
};

use super::*;

const KIND: &str = "test.external-journal";
const NODE: u128 = 0xe001;

struct Fixture {
    document: ExternalGraphDocument,
    view: ViewSession,
    _session: CanvasInteractionSession,
    journal: Rc<OpenGpuiCommandJournal>,
    _bound: BoundInteractionSubmission,
}

impl Fixture {
    fn new() -> Self {
        Self::with_facts(facts(CanvasPoint { x: 40.0, y: 50.0 }))
    }

    fn with_facts(observation: ExternalGraphFacts) -> Self {
        let mut catalog = NodeCatalog::new();
        catalog
            .register(NodeKindSpec::builder(KIND).build())
            .unwrap();
        let document =
            ExternalGraphDocument::new(catalog, GraphRuntimePolicy::default(), observation)
                .unwrap();
        let view = document.attach_view(ViewSessionOptions::default()).unwrap();
        let snapshot = view.graph_snapshot().unwrap();
        view.set_selection(
            vec![snapshot.node_lifetime_key(NodeId::from_u128(NODE)).unwrap()],
            Vec::new(),
            Vec::new(),
        )
        .unwrap();
        let mut session =
            CanvasInteractionSession::attach(&view, CanvasInteractionConfig::default()).unwrap();
        let update = session
            .nudge_selection(NodeNudgeDirection::Right, false)
            .unwrap();
        let mut effects = update.into_dispatch().effects.into_iter();
        let Some(CanvasInteractionEffect::SubmitGraph { submission }) = effects.next() else {
            panic!("nudge must produce one original submission");
        };
        assert!(effects.next().is_none());
        let ticket = submission.ticket();
        let mut bound = session.bind_external_submission(submission).unwrap();
        let request = bound.take_external_request().unwrap();
        let journal = OpenGpuiCommandJournal::new();
        let mut barrier = journal.capture_prefix_barrier().unwrap();
        let permit = match poll(&mut barrier) {
            Poll::Ready(Ok(permit)) => permit,
            _ => panic!("empty journal prefix must be ready"),
        };
        permit
            .enqueue_external(request, OpenGpuiCommandOrigin::Interaction { ticket })
            .unwrap();
        Self {
            document,
            view,
            _session: session,
            journal,
            _bound: bound,
        }
    }

    fn collector(&self) -> FeedbackCollector {
        self.view
            .frame(FrameRequest::new(
                CanvasRect {
                    origin: CanvasPoint::default(),
                    size: CanvasSize {
                        width: 640.0,
                        height: 480.0,
                    },
                },
                RendererStamp::new(KIND, 1),
            ))
            .unwrap()
            .collector()
    }

    fn prepare(&self) {
        let collector = self.collector();
        let batch = self
            .journal
            .collect_next_batch(&collector)
            .unwrap()
            .unwrap();
        self.journal.mark_submitted(&batch).unwrap();
        let receipt = self
            .view
            .submit_feedback(collector.finish().unwrap())
            .unwrap();
        assert!(
            self.journal
                .complete_submitted(&batch, receipt)
                .unwrap()
                .is_empty()
        );
        drop(batch);
    }

    fn deliver(&self) -> OpenGpuiExternalDelivery {
        self.journal.take_external_delivery().unwrap().unwrap()
    }
}

fn facts(position: CanvasPoint) -> ExternalGraphFacts {
    let mut builder = GraphBuilder::new(GraphId::from_u128(0xe000));
    builder.insert_node(
        NodeId::from_u128(NODE),
        Node {
            kind: NodeKindKey::new(KIND),
            kind_version: 1,
            pos: position,
            origin: None,
            selectable: None,
            draggable: None,
            connectable: None,
            deletable: None,
            parent: None,
            extent: None,
            expand_parent: None,
            size: Some(CanvasSize {
                width: 160.0,
                height: 90.0,
            }),
            hidden: false,
            collapsed: false,
            ports: Vec::new(),
            data: serde_json::Value::Null,
        },
    );
    ExternalGraphFacts::new(
        Arc::new(builder.build().unwrap()),
        [(NodeId::from_u128(NODE), 1)],
        [],
        [],
    )
    .unwrap()
}

fn poll<Operation: Future + Unpin>(operation: &mut Operation) -> Poll<Operation::Output> {
    let mut context = Context::from_waker(Waker::noop());
    Pin::new(operation).poll(&mut context)
}

fn result(
    journal: &OpenGpuiCommandJournal,
    batch_id: u64,
    result: Result<ExternalGraphCompletion, OpenGpuiCommandTicketFailure>,
) -> Result<ExternalGraphCompletion, OpenGpuiCommandTicketFailure> {
    let mut completed = journal.complete_external(batch_id, result).unwrap();
    assert_eq!(completed.len(), 1);
    completed
        .pop()
        .unwrap()
        .into_external_result()
        .unwrap_or_else(|_| panic!("original external slot must keep its external result"))
}

fn close(fixture: &Fixture) -> Vec<OpenGpuiCompletedCommand> {
    let transaction = fixture.journal.begin_close().unwrap();
    assert!(transaction.command_identities().is_empty());
    let request = transaction.combined_request(&Default::default());
    assert!(request.commands().is_empty());
    let outcome = fixture.view.close_with_request(request).unwrap();
    transaction.finish(outcome.reason(), Vec::new()).unwrap()
}

#[test]
fn original_frame_acceptance_precedes_delivery_and_pending_domain_work_allows_layout_frames() {
    let fixture = Fixture::new();
    let second = fixture
        .document
        .attach_view(ViewSessionOptions::default())
        .unwrap();
    let original = fixture.document.snapshot().unwrap();
    assert!(fixture.journal.take_external_delivery().unwrap().is_none());
    let collector = fixture.collector();
    let batch = fixture
        .journal
        .collect_next_batch(&collector)
        .unwrap()
        .unwrap();
    fixture.journal.mark_submitted(&batch).unwrap();
    assert!(fixture.journal.take_external_delivery().unwrap().is_none());
    let receipt = fixture
        .view
        .submit_feedback(collector.finish().unwrap())
        .unwrap();
    assert!(
        fixture
            .journal
            .complete_submitted(&batch, receipt)
            .unwrap()
            .is_empty()
    );
    drop(batch);
    let mut delivery = fixture.deliver();
    assert!(fixture.journal.take_external_delivery().unwrap().is_none());
    assert!(matches!(poll(&mut delivery.result), Poll::Pending));
    let collector = fixture.collector();
    assert!(
        fixture
            .journal
            .collect_next_batch(&collector)
            .unwrap()
            .is_none()
    );
    fixture
        .view
        .submit_feedback(collector.finish().unwrap())
        .unwrap();
    assert_eq!(
        fixture.document.snapshot().unwrap().version(),
        original.version()
    );
    assert!(second.selection().unwrap().nodes().is_empty());
    let completion = delivery.request.reject("original domain refusal");
    delivery.completion.complete(completion).unwrap();
    let Poll::Ready(completion) = poll(&mut delivery.result) else {
        panic!("explicit domain result must wake the original waiter");
    };
    assert!(fixture.journal.has_pending());
    let completion = result(&fixture.journal, delivery.batch_id, completion).unwrap();
    assert_eq!(completion.rejection(), Some("original domain refusal"));
    assert!(!fixture.journal.has_pending());
}

#[test]
fn prefix_remains_pending_until_exact_external_completion() {
    let fixture = Fixture::new();
    let mut barrier = fixture.journal.capture_prefix_barrier().unwrap();
    assert!(matches!(poll(&mut barrier), Poll::Pending));
    fixture.prepare();
    assert!(matches!(poll(&mut barrier), Poll::Pending));
    let mut delivery = fixture.deliver();
    delivery
        .completion
        .complete(delivery.request.reject("refused"))
        .unwrap();
    assert!(matches!(poll(&mut barrier), Poll::Pending));
    let Poll::Ready(completion) = poll(&mut delivery.result) else {
        panic!("completion must be ready");
    };
    result(&fixture.journal, delivery.batch_id, completion).unwrap();
    let Poll::Ready(Ok(permit)) = poll(&mut barrier) else {
        panic!("only terminal original journal settlement releases the suffix");
    };
    permit.abandon();
    assert!(!fixture.journal.has_pending());
}

#[test]
fn wrong_domain_completion_returns_both_original_capabilities_for_repair() {
    let first = Fixture::new();
    let second = Fixture::new();
    first.prepare();
    second.prepare();
    let mut first_delivery = first.deliver();
    let mut second_delivery = second.deliver();
    let first_identity = first_delivery.request.identity().clone();
    let second_identity = second_delivery.request.identity().clone();
    let failure = first_delivery
        .completion
        .complete(second_delivery.request.reject("second refusal"))
        .unwrap_err();
    assert_eq!(
        failure.error(),
        OpenGpuiExternalGraphCompletionError::RequestMismatch
    );
    let (first_port, second_completion, _) = failure.into_parts();
    assert_eq!(second_completion.identity(), &second_identity);
    assert!(matches!(poll(&mut first_delivery.result), Poll::Pending));
    first_port
        .complete(first_delivery.request.reject("first refusal"))
        .unwrap();
    second_delivery
        .completion
        .complete(second_completion)
        .unwrap();
    for (fixture, delivery, identity) in [
        (&first, &mut first_delivery.result, first_identity),
        (&second, &mut second_delivery.result, second_identity),
    ] {
        let Poll::Ready(Ok(completion)) = poll(delivery) else {
            panic!("repaired original completion must be ready");
        };
        assert_eq!(completion.identity(), &identity);
        let batch_id = fixture
            .journal
            .state
            .borrow()
            .in_flight
            .as_ref()
            .unwrap()
            .id;
        result(&fixture.journal, batch_id, Ok(completion)).unwrap();
    }
}

#[test]
fn dropping_a_delivered_port_is_unknown_and_never_replays_the_request() {
    let fixture = Fixture::new();
    fixture.prepare();
    let delivery = fixture.deliver();
    let OpenGpuiExternalDelivery {
        completion,
        result: mut waiting,
        batch_id,
        request,
    } = delivery;
    drop(completion);
    let Poll::Ready(completion) = poll(&mut waiting) else {
        panic!("provider drop must settle the waiter");
    };
    assert!(matches!(
        result(&fixture.journal, batch_id, completion),
        Err(OpenGpuiCommandTicketFailure::ExecutionUnknown(
            OpenGpuiCommandTicketError::ExternalResultDropped
        ))
    ));
    assert!(fixture.journal.take_external_delivery().unwrap().is_none());
    assert!(!fixture.journal.has_pending());
    drop(request);
}

#[test]
fn closing_an_undelivered_request_never_forwards_it_as_a_runtime_command() {
    for prepared in [false, true] {
        let fixture = Fixture::new();
        if prepared {
            fixture.prepare();
        }
        let mut completed = close(&fixture);
        assert_eq!(completed.len(), 1);
        assert!(matches!(
            completed
                .pop()
                .unwrap()
                .into_external_result()
                .ok()
                .unwrap(),
            Err(OpenGpuiCommandTicketFailure::DefinitelyNotExecuted(_))
        ));
        assert!(fixture.journal.take_external_delivery().unwrap().is_none());
    }
}

#[test]
fn closing_delivered_work_preserves_unknown_and_returns_late_exact_evidence() {
    let fixture = Fixture::new();
    fixture.prepare();
    let delivery = fixture.deliver();
    let identity = delivery.request.identity().clone();
    let mut completed = close(&fixture);
    assert!(matches!(
        completed
            .pop()
            .unwrap()
            .into_external_result()
            .ok()
            .unwrap(),
        Err(OpenGpuiCommandTicketFailure::ExecutionUnknown(_))
    ));
    let failure = delivery
        .completion
        .complete(delivery.request.reject("late original refusal"))
        .unwrap_err();
    assert_eq!(
        failure.error(),
        OpenGpuiExternalGraphCompletionError::Retired
    );
    let (port, completion, _) = failure.into_parts();
    assert_eq!(completion.identity(), &identity);
    assert_eq!(completion.rejection(), Some("late original refusal"));
    drop((port, delivery.result));
}

#[test]
fn close_recovers_an_exact_domain_result_before_the_waiter_has_run() {
    let fixture = Fixture::new();
    fixture.prepare();
    let delivery = fixture.deliver();
    let GraphMutationIntent::MoveNodes(edits) = delivery.request.intent() else {
        panic!("original nudge intent");
    };
    let position = edits[0].position().unwrap();
    let patch = fixture
        .document
        .publish(delivery.request.expected_version(), facts(position))
        .unwrap();
    let completion = delivery
        .request
        .accept(patch.clone(), ExternalGraphEffect::Applied, None)
        .unwrap();
    delivery.completion.complete(completion).unwrap();
    let mut completed = close(&fixture);
    let completion = completed
        .pop()
        .unwrap()
        .into_external_result()
        .ok()
        .unwrap()
        .unwrap();
    assert!(completion.publication().unwrap().ptr_eq(&patch));
    assert_eq!(completion.effect(), Some(ExternalGraphEffect::Applied));
}

#[test]
fn aborted_close_restores_the_original_prepared_request_once() {
    let fixture = Fixture::new();
    fixture.prepare();
    let transaction = fixture.journal.begin_close().unwrap();
    assert!(fixture.journal.take_external_delivery().unwrap().is_none());
    transaction.abort().unwrap();
    let delivery = fixture.deliver();
    assert!(fixture.journal.take_external_delivery().unwrap().is_none());
    drop(delivery);
}

#[test]
fn failed_feedback_before_provider_delivery_is_definitely_unexecuted() {
    let fixture = Fixture::new();
    let collector = fixture.collector();
    let batch = fixture
        .journal
        .collect_next_batch(&collector)
        .unwrap()
        .unwrap();
    fixture.journal.mark_submitted(&batch).unwrap();
    let mut completed = fixture
        .journal
        .fail_batch_from_phase(batch, || OpenGpuiCommandTicketError::FeedbackOutcomeUnknown)
        .unwrap();
    assert!(matches!(
        completed
            .pop()
            .unwrap()
            .into_external_result()
            .ok()
            .unwrap(),
        Err(OpenGpuiCommandTicketFailure::DefinitelyNotExecuted(_))
    ));
    assert!(fixture.journal.take_external_delivery().unwrap().is_none());
}

#[test]
fn another_views_empty_receipt_cannot_admit_the_original_external_request() {
    let fixture = Fixture::new();
    let other = Fixture::new();
    let collector = fixture.collector();
    let batch = fixture
        .journal
        .collect_next_batch(&collector)
        .unwrap()
        .unwrap();
    fixture.journal.mark_submitted(&batch).unwrap();
    let other_receipt = other
        .view
        .submit_feedback(other.collector().finish().unwrap())
        .unwrap();
    assert!(
        fixture
            .journal
            .complete_submitted(&batch, other_receipt)
            .is_err()
    );
    assert!(fixture.journal.take_external_delivery().unwrap().is_none());
    let original_receipt = fixture
        .view
        .submit_feedback(collector.finish().unwrap())
        .unwrap();
    fixture
        .journal
        .complete_submitted(&batch, original_receipt)
        .unwrap();
    assert!(fixture.journal.take_external_delivery().unwrap().is_some());
}

#[test]
fn an_earlier_empty_receipt_from_the_same_view_cannot_admit_a_successor() {
    let fixture = Fixture::new();
    let old_collector = fixture.collector();
    let old_receipt = fixture
        .view
        .submit_feedback(old_collector.finish().unwrap())
        .unwrap();
    assert!(old_collector.matches_receipt(&old_receipt));
    let collector = fixture.collector();
    assert!(!collector.matches_receipt(&old_receipt));
    let batch = fixture
        .journal
        .collect_next_batch(&collector)
        .unwrap()
        .unwrap();
    fixture.journal.mark_submitted(&batch).unwrap();
    assert!(
        fixture
            .journal
            .complete_submitted(&batch, old_receipt)
            .is_err()
    );
    assert!(fixture.journal.take_external_delivery().unwrap().is_none());
    let receipt = fixture
        .view
        .submit_feedback(collector.finish().unwrap())
        .unwrap();
    assert!(collector.clone().matches_receipt(&receipt));
    fixture.journal.complete_submitted(&batch, receipt).unwrap();
    assert!(fixture.journal.take_external_delivery().unwrap().is_some());
}

#[test]
fn equal_batch_numbers_do_not_authorize_another_journal() {
    let first = Fixture::new();
    let second = Fixture::new();
    let first_collector = first.collector();
    let first_batch = first
        .journal
        .collect_next_batch(&first_collector)
        .unwrap()
        .unwrap();
    let second_collector = second.collector();
    let second_batch = second
        .journal
        .collect_next_batch(&second_collector)
        .unwrap()
        .unwrap();
    assert_eq!(first_batch.id, second_batch.id);
    assert!(first.journal.mark_submitted(&second_batch).is_err());
    first.journal.mark_submitted(&first_batch).unwrap();
    second.journal.mark_submitted(&second_batch).unwrap();
}

struct PanickingWake;

impl std::task::Wake for PanickingWake {
    fn wake(self: Arc<Self>) {
        panic!("external journal prefix wake");
    }
}

#[test]
fn terminal_prefix_wake_panic_keeps_the_original_external_result_in_journal_custody() {
    for dropped in [false, true] {
        let fixture = Fixture::new();
        let mut barrier = fixture.journal.capture_prefix_barrier().unwrap();
        let waker = Waker::from(Arc::new(PanickingWake));
        let mut context = Context::from_waker(&waker);
        assert!(matches!(
            Pin::new(&mut barrier).poll(&mut context),
            Poll::Pending
        ));
        let panic = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            if dropped {
                fixture.journal.terminate_dropped()
            } else {
                fixture
                    .journal
                    .terminate(jellyflow_runtime::view::ViewCloseReason::HostClosed)
            }
        }));
        assert!(panic.is_err());
        let mut completed = fixture.journal.take_deferred_completions();
        assert_eq!(completed.len(), 1);
        assert!(matches!(
            completed
                .pop()
                .unwrap()
                .into_external_result()
                .ok()
                .unwrap(),
            Err(OpenGpuiCommandTicketFailure::DefinitelyNotExecuted(_))
        ));
    }
}

struct PanickingBasis(Arc<std::sync::atomic::AtomicUsize>);

impl Drop for PanickingBasis {
    fn drop(&mut self) {
        self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        panic!("retired external journal owner basis");
    }
}

#[test]
fn panicking_prefix_and_owner_retirement_preserve_terminal_journal_state() {
    let retired = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let fixture = Fixture::with_facts(
        facts(CanvasPoint { x: 40.0, y: 50.0 })
            .with_owner_basis(Arc::new(PanickingBasis(Arc::clone(&retired)))),
    );
    let Fixture {
        document,
        view,
        _session: mut session,
        journal,
        _bound: bound,
    } = fixture;
    session.close();
    drop((bound, session));
    document
        .publish(
            document.snapshot().unwrap().version(),
            facts(CanvasPoint { x: 80.0, y: 50.0 }),
        )
        .unwrap();
    assert_eq!(retired.load(std::sync::atomic::Ordering::SeqCst), 0);
    let mut barrier = journal.capture_prefix_barrier().unwrap();
    let waker = Waker::from(Arc::new(PanickingWake));
    let mut context = Context::from_waker(&waker);
    assert!(matches!(
        Pin::new(&mut barrier).poll(&mut context),
        Poll::Pending
    ));
    let panic = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        journal.terminate(jellyflow_runtime::view::ViewCloseReason::HostClosed)
    }));
    assert!(panic.is_err());
    assert_eq!(retired.load(std::sync::atomic::Ordering::SeqCst), 0);
    let completed = journal.take_deferred_completions();
    assert_eq!(completed.len(), 1);
    drop(completed);
    assert_eq!(retired.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert!(!journal.has_pending());
    assert!(matches!(
        journal.begin_close(),
        Err(OpenGpuiCommandCloseError::Closed { .. })
    ));
    drop((view, document));
}
