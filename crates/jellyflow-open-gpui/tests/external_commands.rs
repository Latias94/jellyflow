#[path = "external_commands/support.rs"]
mod support;

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use jellyflow_core::CanvasPoint;
use jellyflow_open_gpui::host::OpenGpuiExternalGraphCompletionError;
use jellyflow_runtime::interaction::{
    CanvasInteractionPhase, ExternalGraphEffect, GraphMutationIntent, InteractionTerminalReason,
};
use jellyflow_runtime::view::{ViewCloseReason, ViewSessionError};
use jellyflow_runtime::viewport::ViewportTransform;
use open_gpui::{AppContext, MouseButton, point, px};

use support::{
    Delivery, Fixture, OwnerBasis, assert_measured, drag_selector, first_node, nudge_view,
    second_node, settle,
};

#[open_gpui::test]
fn synchronous_refusal_survives_source_retirement_before_waiter_delivery(
    cx: &mut open_gpui::TestAppContext,
) {
    assert_synchronous_completion_and_source_retirement(cx, false);
}

#[open_gpui::test]
fn synchronous_acceptance_survives_source_retirement_before_waiter_delivery(
    cx: &mut open_gpui::TestAppContext,
) {
    assert_synchronous_completion_and_source_retirement(cx, true);
}

fn assert_synchronous_completion_and_source_retirement(
    cx: &mut open_gpui::TestAppContext,
    accepted: bool,
) {
    const REFUSAL: &str = "the original domain refused before retiring its source";
    let (fixture, cx) = Fixture::mount(cx);
    let original = fixture.document.snapshot().expect("original source");
    let original_version = original.version();
    let source = Rc::new(RefCell::new(Some((fixture.document, fixture.facts))));
    let provider_source = Rc::clone(&source);
    let executions = Rc::new(Cell::new(0));
    let provider_executions = Rc::clone(&executions);
    let observed_source = Rc::new(RefCell::new(None));
    let provider_observed_source = Rc::clone(&observed_source);
    let retired_before_waiter = Rc::new(Cell::new(false));
    let provider_retired_before_waiter = Rc::clone(&retired_before_waiter);
    let view = fixture.views[0].view.clone();
    let host = fixture.views[0].host.clone();
    cx.read_entity(&host, |host, _| assert!(host.last_diagnostic().is_none()));

    *fixture.provider.borrow_mut() = Some(Rc::new(move |request, port| {
        let (document, mut facts) = provider_source
            .borrow_mut()
            .take()
            .expect("the original domain operation must run only once");
        assert_eq!(request.expected_version(), original_version);
        let identity = request.identity().clone();
        let completion = if accepted {
            facts.apply_move(&request);
            let publication = document
                .publish(original_version, facts.observation())
                .expect("the actual original domain publication");
            request
                .accept(publication, ExternalGraphEffect::Applied, None)
                .expect("the original request accepts its exact publication")
        } else {
            request.reject(REFUSAL)
        };
        assert_eq!(completion.identity(), &identity);
        assert_eq!(completion.expected_version(), original_version);
        assert_eq!(
            completion.effect(),
            accepted.then_some(ExternalGraphEffect::Applied)
        );
        assert_eq!(completion.rejection(), (!accepted).then_some(REFUSAL));
        *provider_observed_source.borrow_mut() =
            Some(document.snapshot().expect("actual post-operation source"));
        port.complete(completion)
            .expect("complete the original slot synchronously");
        provider_executions.set(provider_executions.get() + 1);
        drop(document);
        assert!(matches!(
            view.graph_snapshot(),
            Err(ViewSessionError::Closed {
                reason: ViewCloseReason::RuntimeDropped
            })
        ));
        provider_retired_before_waiter.set(true);
    }));

    nudge_view(&fixture.views[0], first_node(), "right", cx);
    assert!(retired_before_waiter.get());
    assert_eq!(executions.get(), 1);
    assert_eq!(fixture.delivery_count.get(), 1);
    assert_eq!(fixture.host_reentries.get(), 1);
    assert!(fixture.deliveries.borrow().is_empty());
    assert!(source.borrow().is_none());
    let observation = observed_source.borrow();
    let observation = observation.as_ref().expect("domain kept its actual result");
    assert_eq!(
        observation.graph().node(&first_node()).unwrap().pos,
        CanvasPoint {
            x: if accepted { 30.0 } else { 20.0 },
            y: 30.0,
        }
    );
    assert_eq!(observation.ptr_eq(&original), !accepted);
    for mounted in &fixture.views {
        assert!(matches!(
            mounted.view.graph_snapshot(),
            Err(ViewSessionError::Closed {
                reason: ViewCloseReason::RuntimeDropped
            })
        ));
        cx.read_entity(&mounted.host, |host, _| {
            assert_eq!(host.close_reason(), Some(ViewCloseReason::RuntimeDropped));
            assert_eq!(
                host.interaction_presentation().phase(),
                CanvasInteractionPhase::Closed
            );
            let resources = host.resource_snapshot();
            assert!(!resources.interaction_submission_pending());
            assert!(!resources.interaction_tick_scheduled());
            assert_eq!(resources.strong_instances(), 0);
        });
    }
    cx.read_entity(&host, |host, _| {
        assert_eq!(
            host.last_diagnostic().map(|diagnostic| diagnostic.message()),
            (!accepted).then_some(REFUSAL),
            "source retirement must preserve the exact domain result, without unknown execution or a closed-View retry diagnostic"
        );
    });
    settle(cx);
    assert_eq!(executions.get(), 1);
    assert_eq!(fixture.delivery_count.get(), 1);
    assert!(fixture.deliveries.borrow().is_empty());
}

#[open_gpui::test]
fn captured_drag_parks_while_external_result_is_pending_and_resumes_after_ack(
    cx: &mut open_gpui::TestAppContext,
) {
    let (mut fixture, cx) = Fixture::mount(cx);
    let original = fixture.document.snapshot().expect("source before drag");
    let other_selection = fixture.views[1].view.selection().unwrap();
    let other_viewport = fixture.views[1].view.viewport_snapshot().unwrap();
    let start = cx
        .debug_bounds(&drag_selector(0, first_node()))
        .expect("the actual native drag surface")
        .center();
    let end = point(start.x + px(52.0), start.y + px(36.0));
    cx.simulate_mouse_down(start, MouseButton::Left, Default::default());
    assert!(cx.update(|window, _| window.captured_pointer()).is_some());
    cx.read_entity(&fixture.views[0].host, |host, _| {
        assert_eq!(
            host.interaction_presentation().phase(),
            CanvasInteractionPhase::Armed
        );
    });
    cx.simulate_mouse_move(end, Some(MouseButton::Left), Default::default());
    assert!(cx.update(|window, _| window.captured_pointer()).is_some());
    cx.read_entity(&fixture.views[0].host, |host, _| {
        assert_eq!(
            host.interaction_presentation().phase(),
            CanvasInteractionPhase::NodeDrag
        );
        assert!(host.resource_snapshot().interaction_tick_scheduled());
    });
    cx.simulate_mouse_up(end, MouseButton::Left, Default::default());
    assert!(cx.update(|window, _| window.captured_pointer()).is_none());
    settle(cx);

    let Delivery { request, port, .. } = fixture.take_delivery(0);
    let identity = request.identity().clone();
    let GraphMutationIntent::MoveNodes(edits) = request.intent() else {
        panic!("the captured drag must deliver its original semantic node move");
    };
    assert_eq!(edits.len(), 1);
    assert_eq!(edits[0].node(), first_node());
    assert_eq!(edits[0].size(), None);
    let moved_position = edits[0].position().expect("captured drag target");
    assert_ne!(
        moved_position,
        original.graph().node(&first_node()).unwrap().pos
    );
    fixture.assert_pending(0, cx);
    fixture.assert_parked(cx);
    assert!(original.ptr_eq(&fixture.document.snapshot().unwrap()));
    assert_eq!(fixture.views[1].view.selection().unwrap(), other_selection);
    assert_eq!(
        fixture.views[1].view.viewport_snapshot().unwrap(),
        other_viewport
    );

    fixture.facts.apply_move(&request);
    let publication = fixture.publish();
    settle(cx);
    fixture.assert_pending(0, cx);
    fixture.assert_parked(cx);
    assert_eq!(fixture.delivery_count.get(), 1);
    let completion = request
        .accept(publication, ExternalGraphEffect::Applied, None)
        .expect("the drag's actual domain publication");
    port.complete(completion)
        .expect("the original delayed drag ACK");
    settle(cx);
    fixture.assert_terminal(0, InteractionTerminalReason::Applied, cx);
    fixture.assert_parked(cx);
    for mounted in &fixture.views {
        assert_measured(&mounted.view);
        let geometry = mounted.view.geometry_snapshot().unwrap();
        assert_eq!(
            geometry.node(first_node()).unwrap().bounds().origin,
            moved_position
        );
        cx.read_entity(&mounted.host, |host, _| {
            assert_eq!(host.resource_snapshot().protected_instances(), 0);
        });
    }
    assert_eq!(fixture.views[1].view.selection().unwrap(), other_selection);
    assert_eq!(
        fixture.views[1].view.viewport_snapshot().unwrap(),
        other_viewport
    );

    let start = cx
        .debug_bounds(&drag_selector(0, first_node()))
        .expect("the same original drag surface after ACK")
        .center();
    let end = point(start.x - px(20.0), start.y + px(24.0));
    cx.simulate_mouse_down(start, MouseButton::Left, Default::default());
    assert!(cx.update(|window, _| window.captured_pointer()).is_some());
    cx.simulate_mouse_move(end, Some(MouseButton::Left), Default::default());
    cx.read_entity(&fixture.views[0].host, |host, _| {
        assert_eq!(
            host.interaction_presentation().phase(),
            CanvasInteractionPhase::NodeDrag
        );
        assert!(host.resource_snapshot().interaction_tick_scheduled());
    });
    cx.simulate_mouse_up(end, MouseButton::Left, Default::default());
    assert!(cx.update(|window, _| window.captured_pointer()).is_none());
    settle(cx);
    let Delivery { request, port, .. } = fixture.take_delivery(0);
    assert_ne!(request.identity(), &identity);
    fixture.assert_pending(0, cx);
    fixture.assert_parked(cx);
    port.complete(request.reject("the next captured drag has its own domain result"))
        .expect("the next real gesture still wakes its original result owner");
    settle(cx);
    fixture.assert_terminal(0, InteractionTerminalReason::Rejected, cx);
    fixture.assert_parked(cx);
    assert_eq!(fixture.delivery_count.get(), 2);
    assert!(fixture.deliveries.borrow().is_empty());
    assert_eq!(
        fixture
            .document
            .snapshot()
            .unwrap()
            .graph()
            .node(&first_node())
            .unwrap()
            .pos,
        moved_position
    );
}

#[open_gpui::test]
fn native_nudge_is_delivered_once_after_layout_and_waits_for_explicit_refusal(
    cx: &mut open_gpui::TestAppContext,
) {
    let (fixture, cx) = Fixture::mount(cx);
    let original = fixture
        .document
        .snapshot()
        .expect("original external document");
    let second_selection = fixture.views[1].view.selection().expect("second selection");
    let second_viewport = fixture.views[1]
        .view
        .viewport_snapshot()
        .expect("second viewport");

    fixture.nudge(0, "right", cx);
    let Delivery { request, port, .. } = fixture.take_delivery(0);
    assert_eq!(fixture.delivery_count.get(), 1);
    assert!(request.snapshot().ptr_eq(&original));
    assert_eq!(request.expected_version(), original.version());
    assert_eq!(
        request
            .owner_basis::<OwnerBasis>()
            .expect("original domain basis")
            .revision,
        0
    );
    let GraphMutationIntent::MoveNodes(edits) = request.intent() else {
        panic!("native Right must capture a semantic move");
    };
    assert_eq!(edits.len(), 1);
    assert_eq!(edits[0].node(), first_node());
    assert_eq!(edits[0].position(), Some(CanvasPoint { x: 30.0, y: 30.0 }));
    assert_eq!(edits[0].size(), None);
    fixture.assert_pending(0, cx);
    fixture.assert_parked(cx);
    assert!(original.ptr_eq(&fixture.document.snapshot().expect("unmodified source")));

    let identity = request.identity().clone();
    let completion = request.reject("the original domain refused this nudge");
    assert_eq!(completion.identity(), &identity);
    port.complete(completion).expect("exact delayed refusal");
    settle(cx);

    fixture.assert_terminal(0, InteractionTerminalReason::Rejected, cx);
    assert!(fixture.deliveries.borrow().is_empty());
    assert_eq!(fixture.delivery_count.get(), 1);
    assert!(original.ptr_eq(&fixture.document.snapshot().expect("refused source")));
    assert_eq!(
        fixture.views[1]
            .view
            .selection()
            .expect("independent selection"),
        second_selection
    );
    assert_eq!(
        fixture.views[1]
            .view
            .viewport_snapshot()
            .expect("independent viewport"),
        second_viewport
    );
    cx.read_entity(&fixture.views[1].host, |host, _| {
        assert_eq!(
            host.interaction_presentation().phase(),
            CanvasInteractionPhase::Idle
        );
        assert!(!host.resource_snapshot().interaction_submission_pending());
    });
}

#[open_gpui::test]
fn delivery_observes_fresh_native_geometry_after_external_source_changes(
    cx: &mut open_gpui::TestAppContext,
) {
    let (mut fixture, cx) = Fixture::mount(cx);
    let original_bounds = fixture.views[0]
        .view
        .geometry_snapshot()
        .unwrap()
        .node(second_node())
        .unwrap()
        .bounds();
    let position = CanvasPoint { x: 218.0, y: 58.0 };
    fixture.facts.move_second_node(position);
    fixture.publish();
    let source = fixture.document.snapshot().expect("new source observation");

    fixture.nudge(0, "right", cx);
    let Delivery { request, port, .. } = fixture.take_delivery(0);
    assert!(request.snapshot().ptr_eq(&source));
    let geometry = fixture.views[0].view.geometry_snapshot().unwrap();
    let measured = geometry
        .node(second_node())
        .expect("current native geometry");
    assert!(measured.is_fresh());
    assert_ne!(measured.bounds(), original_bounds);
    assert_eq!(measured.bounds().origin, position);
    assert_eq!(fixture.delivery_count.get(), 1);

    port.complete(request.reject("refuse only the captured nudge"))
        .expect("current native delivery");
    settle(cx);
    fixture.assert_terminal(0, InteractionTerminalReason::Rejected, cx);
    assert!(source.ptr_eq(&fixture.document.snapshot().unwrap()));
}

#[open_gpui::test]
fn actual_publication_does_not_replace_the_original_ack_or_other_views_local_state(
    cx: &mut open_gpui::TestAppContext,
) {
    let (mut fixture, cx) = Fixture::mount(cx);
    let second = &fixture.views[1].view;
    let snapshot = second.graph_snapshot().expect("second selection basis");
    second
        .set_selection(
            vec![
                snapshot
                    .node_lifetime_key(second_node())
                    .expect("second node lifetime"),
            ],
            Vec::new(),
            Vec::new(),
        )
        .expect("second View owns its selection");
    second
        .set_viewport(
            ViewportTransform::new(CanvasPoint { x: 8.0, y: 16.0 }, 0.8)
                .expect("second View transform"),
        )
        .expect("second View owns its viewport");
    settle(cx);
    let second_selection = second.selection().expect("retained second selection");
    let second_viewport = second
        .viewport_snapshot()
        .expect("retained second viewport");

    fixture.nudge(0, "right", cx);
    let Delivery { request, port, .. } = fixture.take_delivery(0);
    let identity = request.identity().clone();
    fixture.facts.apply_move(&request);
    let original_publication = fixture.publish();
    settle(cx);
    fixture.assert_pending(0, cx);
    assert_eq!(
        fixture
            .document
            .snapshot()
            .expect("published move")
            .graph()
            .node(&first_node())
            .unwrap()
            .pos,
        CanvasPoint { x: 30.0, y: 30.0 }
    );

    let newer_position = CanvasPoint { x: 210.0, y: 42.0 };
    fixture.facts.move_second_node(newer_position);
    fixture.publish();
    settle(cx);
    let latest = fixture
        .document
        .snapshot()
        .expect("later domain publication");
    fixture.assert_pending(0, cx);
    fixture.assert_parked(cx);
    assert_eq!(fixture.views[1].view.selection().unwrap(), second_selection);
    assert_eq!(
        fixture.views[1].view.viewport_snapshot().unwrap(),
        second_viewport
    );

    let completion = request
        .accept(original_publication, ExternalGraphEffect::Applied, None)
        .expect("the actual original domain publication acknowledges its own move");
    assert_eq!(completion.identity(), &identity);
    assert_eq!(completion.effect(), Some(ExternalGraphEffect::Applied));
    port.complete(completion).expect("exact original ACK");
    settle(cx);

    fixture.assert_terminal(0, InteractionTerminalReason::Applied, cx);
    assert!(
        latest.ptr_eq(
            &fixture
                .document
                .snapshot()
                .expect("ACK preserves latest source")
        )
    );
    assert_eq!(
        fixture.views[1]
            .view
            .graph_snapshot()
            .unwrap()
            .graph()
            .node(&second_node())
            .unwrap()
            .pos,
        newer_position
    );
    assert_eq!(fixture.views[1].view.selection().unwrap(), second_selection);
    assert_eq!(
        fixture.views[1].view.viewport_snapshot().unwrap(),
        second_viewport
    );
    assert_measured(&fixture.views[0].view);
    assert_measured(&fixture.views[1].view);
    assert_eq!(fixture.delivery_count.get(), 1);
    assert!(fixture.deliveries.borrow().is_empty());

    fixture.nudge(0, "down", cx);
    let Delivery { request, port, .. } = fixture.take_delivery(0);
    assert_ne!(request.identity(), &identity);
    assert_eq!(request.expected_version(), latest.version());
    let GraphMutationIntent::MoveNodes(edits) = request.intent() else {
        panic!("a new gesture after ACK must use the original interaction owner");
    };
    assert_eq!(edits.len(), 1);
    assert_eq!(edits[0].node(), first_node());
    assert_eq!(edits[0].position(), Some(CanvasPoint { x: 30.0, y: 40.0 }));
    fixture.assert_pending(0, cx);
    port.complete(request.reject("the next gesture has its own result"))
        .expect("the first completion task released its original journal slot");
    settle(cx);
    fixture.assert_terminal(0, InteractionTerminalReason::Rejected, cx);
    assert_eq!(fixture.delivery_count.get(), 2);
    assert!(fixture.deliveries.borrow().is_empty());
    assert!(latest.ptr_eq(&fixture.document.snapshot().unwrap()));
}

#[open_gpui::test]
fn simultaneous_views_preserve_wrong_completion_and_port_for_exact_repair(
    cx: &mut open_gpui::TestAppContext,
) {
    let (fixture, cx) = Fixture::mount(cx);
    let original = fixture.document.snapshot().expect("original source");
    fixture.nudge(0, "right", cx);
    let first = fixture.take_delivery(0);
    fixture.nudge(1, "down", cx);
    let second = fixture.take_delivery(1);
    assert_eq!(
        first.request.expected_version(),
        second.request.expected_version()
    );
    assert_ne!(first.request.identity(), second.request.identity());
    let first_identity = first.request.identity().clone();
    let second_identity = second.request.identity().clone();
    fixture.assert_pending(0, cx);
    fixture.assert_pending(1, cx);

    let first_completion = first.request.reject("first domain result");
    let second_completion = second.request.reject("second domain result");
    let failure = second
        .port
        .complete(first_completion)
        .expect_err("another request's result");
    assert_eq!(
        failure.error(),
        OpenGpuiExternalGraphCompletionError::RequestMismatch
    );
    let (second_port, first_completion, error) = failure.into_parts();
    assert_eq!(error, OpenGpuiExternalGraphCompletionError::RequestMismatch);
    assert_eq!(first_completion.identity(), &first_identity);
    assert_eq!(first_completion.expected_version(), original.version());
    assert_eq!(first_completion.rejection(), Some("first domain result"));
    assert_eq!(second_completion.identity(), &second_identity);
    settle(cx);
    fixture.assert_pending(0, cx);
    fixture.assert_pending(1, cx);
    fixture.assert_parked(cx);

    first
        .port
        .complete(first_completion)
        .expect("repair the exact first request");
    settle(cx);
    fixture.assert_terminal(0, InteractionTerminalReason::Rejected, cx);
    fixture.assert_pending(1, cx);
    second_port
        .complete(second_completion)
        .expect("retain and repair the second port");
    settle(cx);

    fixture.assert_terminal(1, InteractionTerminalReason::Rejected, cx);
    assert!(
        original.ptr_eq(
            &fixture
                .document
                .snapshot()
                .expect("both refusals preserve source")
        )
    );
    assert_eq!(fixture.delivery_count.get(), 2);
    assert!(fixture.deliveries.borrow().is_empty());
}

#[open_gpui::test]
fn dropping_a_delivered_provider_settles_unknown_without_replaying_the_request(
    cx: &mut open_gpui::TestAppContext,
) {
    let (fixture, cx) = Fixture::mount(cx);
    let original = fixture.document.snapshot().expect("original source");
    fixture.nudge(0, "right", cx);
    let delivery = fixture.take_delivery(0);
    let original_identity = delivery.request.identity().clone();
    fixture.assert_pending(0, cx);
    drop(delivery);
    settle(cx);

    fixture.assert_terminal(0, InteractionTerminalReason::Uncertain, cx);
    fixture.assert_parked(cx);
    assert!(
        original.ptr_eq(
            &fixture
                .document
                .snapshot()
                .expect("unknown result cannot write source")
        )
    );
    assert_eq!(fixture.delivery_count.get(), 1);
    assert!(fixture.deliveries.borrow().is_empty());

    fixture.nudge(0, "right", cx);
    let Delivery { request, port, .. } = fixture.take_delivery(0);
    assert_ne!(request.identity(), &original_identity);
    assert_eq!(request.expected_version(), original.version());
    assert_eq!(fixture.delivery_count.get(), 2);
    port.complete(request.reject("explicitly refuse the new user operation"))
        .expect("a new operation remains usable after unknown settlement");
    settle(cx);
    fixture.assert_terminal(0, InteractionTerminalReason::Rejected, cx);
    assert!(fixture.deliveries.borrow().is_empty());
}

#[open_gpui::test]
fn closing_a_delivered_view_does_not_replay_domain_work_and_returns_retired_evidence(
    cx: &mut open_gpui::TestAppContext,
) {
    let (mut fixture, cx) = Fixture::mount(cx);
    fixture.nudge(0, "right", cx);
    let Delivery { request, port, .. } = fixture.take_delivery(0);
    let identity = request.identity().clone();
    fixture.assert_pending(0, cx);
    let host = fixture.views[0].host.clone();
    cx.update(|window, cx| {
        let closed = host
            .update(cx, |host, cx| host.close_in_window(window, cx))
            .expect("close the originating native View");
        assert_eq!(closed.reason(), ViewCloseReason::HostClosed);
        assert!(window.captured_pointer().is_none());
    });
    settle(cx);
    assert_eq!(fixture.document.live_view_count(), 1);
    cx.read_entity(&host, |host, _| {
        assert_eq!(host.close_reason(), Some(ViewCloseReason::HostClosed));
        assert_eq!(
            host.interaction_presentation().phase(),
            CanvasInteractionPhase::Closed
        );
        assert!(!host.resource_snapshot().interaction_submission_pending());
        assert_eq!(host.resource_snapshot().strong_instances(), 0);
    });

    fixture.facts.apply_move(&request);
    let publication = fixture.publish();
    let completion = request
        .accept(publication, ExternalGraphEffect::Applied, None)
        .expect("the original domain may finish after its requesting View closes");
    let accepted_revision = completion.publication().unwrap().to_revision();
    let failure = port
        .complete(completion)
        .expect_err("the original native port is retired");
    assert_eq!(
        failure.error(),
        OpenGpuiExternalGraphCompletionError::Retired
    );
    let (port, completion, error) = failure.into_parts();
    assert_eq!(error, OpenGpuiExternalGraphCompletionError::Retired);
    assert_eq!(completion.identity(), &identity);
    assert_eq!(completion.effect(), Some(ExternalGraphEffect::Applied));
    assert_eq!(
        completion.publication().unwrap().to_revision(),
        accepted_revision
    );
    assert_eq!(
        port.complete(completion)
            .expect_err("retired result cannot be applied to a newer owner")
            .error(),
        OpenGpuiExternalGraphCompletionError::Retired
    );
    settle(cx);

    assert_eq!(
        fixture.views[1]
            .view
            .graph_snapshot()
            .unwrap()
            .graph()
            .node(&first_node())
            .unwrap()
            .pos,
        CanvasPoint { x: 30.0, y: 30.0 }
    );
    assert_measured(&fixture.views[1].view);
    assert_eq!(fixture.delivery_count.get(), 1);
    assert!(fixture.deliveries.borrow().is_empty());

    fixture.nudge(1, "down", cx);
    let Delivery { request, port, .. } = fixture.take_delivery(1);
    port.complete(request.reject("the surviving View remains independent"))
        .expect("surviving View completion");
    settle(cx);
    fixture.assert_terminal(1, InteractionTerminalReason::Rejected, cx);
    assert_eq!(fixture.delivery_count.get(), 2);
}
