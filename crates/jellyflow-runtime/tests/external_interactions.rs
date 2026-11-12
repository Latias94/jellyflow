#[path = "external_interactions/fixtures.rs"]
mod fixtures;

use std::sync::Arc;

use jellyflow_runtime::geometry::ViewSize;
use jellyflow_runtime::graph::{GraphRuntime, GraphSnapshot, RuntimePatch};
use jellyflow_runtime::interaction::{
    CanvasInteractionError, CanvasInteractionPhase, ConnectionSettlementPresentation,
    ExternalConnectionIdentity, ExternalCreatedNodeIdentity, ExternalGraphCompletionError,
    ExternalGraphEffect, ExternalGraphRequest, GraphConnectionTarget, GraphMutationIntent,
    InteractionGraphSubmissionBindError, InteractionOwner, InteractionSubmissionSettlementEvidence,
    InteractionSubmissionSettlementResult, InteractionTerminalReason,
};
use jellyflow_runtime::view::ViewSessionOptions;

use fixtures::*;

fn authored_values(snapshot: &GraphSnapshot) -> serde_json::Value {
    let graph = snapshot.graph();
    serde_json::json!({
        "id": graph.graph_id(),
        "version": graph.graph_version(),
        "nodes": graph.nodes().iter().collect::<Vec<_>>(),
        "ports": graph.ports().iter().collect::<Vec<_>>(),
        "edges": graph.edges().iter().collect::<Vec<_>>(),
        "imports": graph.imports().iter().collect::<Vec<_>>(),
        "symbols": graph.symbols().iter().collect::<Vec<_>>(),
        "groups": graph.groups().iter().collect::<Vec<_>>(),
        "sticky_notes": graph.sticky_notes().iter().collect::<Vec<_>>(),
        "bindings": graph.bindings().iter().collect::<Vec<_>>(),
    })
}

fn refused(
    request: ExternalGraphRequest,
    patch: RuntimePatch,
    effect: ExternalGraphEffect,
    connection: Option<ExternalConnectionIdentity>,
    expected: ExternalGraphCompletionError,
) -> ExternalGraphRequest {
    let identity = request.identity().clone();
    let retained_patch = patch.clone();
    let retained_connection = connection.clone();
    let failure = request
        .accept(patch, effect, connection)
        .expect_err("invalid publication evidence must be returned");
    assert_eq!(failure.error(), expected);
    let (request, patch, actual_effect, actual_connection, error) = failure.into_parts();
    assert_eq!(error, expected);
    assert_eq!(request.identity(), &identity);
    assert!(patch.ptr_eq(&retained_patch));
    assert_eq!(actual_effect, effect);
    assert_eq!(actual_connection, retained_connection);
    request
}

#[test]
fn external_move_retains_original_basis_and_publishes_to_two_independent_views() {
    let mut fixture = Fixture::new();
    let mut session = attach(&fixture.first);
    let original = fixture.document.snapshot().expect("original source");
    let original_basis = Arc::clone(&fixture.facts.basis);
    let original_node = original.node_lifetime_key(*SOURCE).expect("original node");
    let (bound, request) = bind_move(&mut session, &fixture.first);
    assert_eq!(request.expected_version(), original.version());
    assert!(std::ptr::eq(
        request
            .owner_basis::<OwnerBasis>()
            .expect("exact domain basis"),
        original_basis.as_ref(),
    ));
    assert!(request.owner_basis::<String>().is_none());
    assert_eq!(fixture.first.selection().unwrap().nodes(), [*SOURCE]);
    assert!(fixture.second.selection().unwrap().nodes().is_empty());

    fixture.facts.apply_move(&request);
    let patch = fixture.publish();
    assert_eq!(request.owner_basis::<OwnerBasis>().unwrap().revision, 7);
    assert_eq!(
        request.owner_basis::<OwnerBasis>().unwrap().label,
        "original domain observation"
    );
    assert_ne!(
        request.owner_basis::<OwnerBasis>().unwrap().revision,
        fixture.facts.basis.revision
    );
    let completion = request
        .accept(patch.clone(), ExternalGraphEffect::Applied, None)
        .expect("original owner accepts the move");
    assert!(completion.publication().unwrap().ptr_eq(&patch));
    assert_eq!(completion.effect(), Some(ExternalGraphEffect::Applied));
    assert!(
        settle(
            &mut session,
            bound,
            InteractionSubmissionSettlementEvidence::External(completion),
        )
        .effects()
        .is_empty()
    );
    assert_eq!(session.presentation().phase(), CanvasInteractionPhase::Idle);
    assert_eq!(
        session.presentation().terminal(),
        Some(InteractionTerminalReason::Applied)
    );
    for view in [&fixture.first, &fixture.second] {
        let snapshot = view.graph_snapshot().expect("published view facts");
        assert_eq!(snapshot.version(), patch.to_version());
        assert_eq!(
            snapshot.graph().node(&SOURCE).unwrap().pos,
            fixture.facts.nodes.get(&*SOURCE).unwrap().0.pos
        );
        assert!(snapshot.node_lifetime_is_current(original_node));
    }
    assert_eq!(original.graph().node(&SOURCE).unwrap().pos.x, 40.0);
}

#[test]
fn mixed_deletion_uses_original_lifetimes_and_restoration_renews_only_removed_entities() {
    let mut facts = Facts::new();
    facts.connect(*CANONICAL_EDGE, *OUTPUT, *INPUT);
    facts.connect(*OTHER_EDGE, *OUTPUT, *SPARE_INPUT);
    let mut fixture = Fixture::with_facts(facts);
    let original_facts = fixture.facts.clone();
    let before = fixture.document.snapshot().unwrap();
    let target = before.node_lifetime_key(*TARGET).unwrap();
    let source = before.node_lifetime_key(*SOURCE).unwrap();
    select(&fixture.first, &[*TARGET], &[*OTHER_EDGE]);
    select(&fixture.second, &[*SOURCE], &[]);
    let mut session = attach(&fixture.first);
    let submission = take_submission(session.delete_selection().expect("mixed removal"));
    let (bound, request) = bind(&mut session, submission);
    let GraphMutationIntent::DeleteSelection { nodes, edges } = request.intent() else {
        panic!("mixed deletion must retain typed entity identities");
    };
    assert_eq!(nodes, &[target]);
    assert_eq!(edges, &[before.edge_instance_key(*OTHER_EDGE).unwrap()]);

    fixture.facts.nodes.remove(&*TARGET);
    fixture.facts.ports.remove(&*INPUT);
    fixture.facts.edges.clear();
    fixture.facts.next_basis();
    let patch = fixture.publish();
    let completion = request
        .accept(patch, ExternalGraphEffect::Applied, None)
        .expect("atomic external removal");
    settle(
        &mut session,
        bound,
        InteractionSubmissionSettlementEvidence::External(completion),
    );
    assert!(fixture.first.selection().unwrap().nodes().is_empty());
    assert_eq!(fixture.second.selection().unwrap().nodes(), [*SOURCE]);
    assert!(
        fixture
            .second
            .graph_snapshot()
            .unwrap()
            .graph()
            .edges()
            .is_empty()
    );

    fixture.facts = original_facts;
    fixture.facts.nodes.get_mut(&*TARGET).unwrap().1 += 100;
    fixture.facts.ports.get_mut(&*INPUT).unwrap().1 += 100;
    for (_, incarnation) in fixture.facts.edges.values_mut() {
        *incarnation += 100;
    }
    fixture.facts.next_basis();
    fixture.publish();
    let restored = fixture.second.graph_snapshot().unwrap();
    assert!(!restored.node_lifetime_is_current(target));
    assert!(restored.node_lifetime_is_current(source));
    assert_ne!(restored.node_lifetime_key(*TARGET), Some(target));
    assert_eq!(authored_values(&before), authored_values(&restored));
    assert!(fixture.first.selection().unwrap().nodes().is_empty());
}

#[test]
fn wrong_transport_bind_returns_the_original_submission_for_correct_transport() {
    let fixture = Fixture::new();
    let mut external_session = attach(&fixture.first);
    let submission = move_submission(&mut external_session, &fixture.first);
    let ticket = submission.ticket();
    let failure = external_session
        .bind_submission(submission)
        .expect_err("an external source cannot mint a standalone command");
    assert_eq!(
        failure.error(),
        InteractionGraphSubmissionBindError::ExternalTransportRequired
    );
    let (submission, _) = failure.into_parts();
    assert_eq!(submission.ticket(), ticket);
    let (bound, request) = bind(&mut external_session, submission);
    settle(
        &mut external_session,
        bound,
        InteractionSubmissionSettlementEvidence::External(request.reject("domain refused")),
    );
    assert_eq!(
        external_session.presentation().terminal(),
        Some(InteractionTerminalReason::Rejected)
    );

    let runtime = GraphRuntime::builder(Default::default())
        .build(fixture.document.snapshot().unwrap().graph().clone())
        .expect("standalone control");
    let view = runtime.attach_view(ViewSessionOptions::default()).unwrap();
    let mut standalone_session = attach(&view);
    let submission = move_submission(&mut standalone_session, &view);
    let ticket = submission.ticket();
    let failure = standalone_session
        .bind_external_submission(submission)
        .expect_err("a standalone source cannot mint an external request");
    assert_eq!(
        failure.error(),
        InteractionGraphSubmissionBindError::RuntimeTransportRequired
    );
    let (submission, _) = failure.into_parts();
    assert_eq!(submission.ticket(), ticket);
    let mut bound = standalone_session.bind_submission(submission).unwrap();
    assert!(bound.take_external_request().is_none());
    let completion = runtime.execute(bound.take_command().expect("original standalone command"));
    assert!(completion.result().unwrap().applied().is_some());
    settle(
        &mut standalone_session,
        bound,
        InteractionSubmissionSettlementEvidence::Command(completion),
    );
    assert_eq!(
        standalone_session.presentation().terminal(),
        Some(InteractionTerminalReason::Applied)
    );
}

#[test]
fn keyboard_connection_adopts_canonical_edge_and_waits_for_its_own_published_route() {
    let mut fixture = Fixture::new();
    let mut session = attach(&fixture.first);
    let submission = keyboard_submission(&mut session, &fixture.first);
    let (bound, request) = bind(&mut session, submission);
    let GraphMutationIntent::Connection { binding, target } = request.intent() else {
        panic!("real keyboard input must issue a typed connection");
    };
    assert_eq!(binding.fixed_port_instance().port(), *OUTPUT);
    assert!(matches!(
        target,
        GraphConnectionTarget::Existing(port) if port.port() == *INPUT
    ));
    fixture.facts.connect(*CANONICAL_EDGE, *OUTPUT, *INPUT);
    fixture.facts.next_basis();
    let patch = fixture.publish();
    let connection = ExternalConnectionIdentity {
        edge: *CANONICAL_EDGE,
        target: *INPUT,
        created_node: None,
    };
    let request = refused(
        request,
        patch.clone(),
        ExternalGraphEffect::Applied,
        None,
        ExternalGraphCompletionError::ConnectionIdentityRequired,
    );
    let request = refused(
        request,
        patch.clone(),
        ExternalGraphEffect::Applied,
        Some(ExternalConnectionIdentity {
            edge: *PROPOSED_EDGE,
            ..connection.clone()
        }),
        ExternalGraphCompletionError::InvalidConnectionIdentity,
    );
    let completion = request
        .accept(patch, ExternalGraphEffect::Applied, Some(connection))
        .expect("canonical identity repairs the same request");
    settle(
        &mut session,
        bound,
        InteractionSubmissionSettlementEvidence::External(completion),
    );
    assert_eq!(
        session.presentation().connection_settlement(),
        Some(ConnectionSettlementPresentation::AwaitingPublication)
    );
    assert!(session.retained_keyboard_connection_source().is_some());
    assert!(
        fixture
            .document
            .snapshot()
            .unwrap()
            .graph()
            .edge(&PROPOSED_EDGE)
            .is_none()
    );

    fixture
        .second
        .submit_feedback(layout_feedback(&fixture.second))
        .unwrap();
    assert!(
        fixture
            .second
            .geometry_snapshot()
            .unwrap()
            .route(*CANONICAL_EDGE)
            .is_some()
    );
    session.reconcile_authoritative_state().unwrap();
    assert_eq!(
        session.presentation().connection_settlement(),
        Some(ConnectionSettlementPresentation::AwaitingPublication)
    );
    let feedback = layout_feedback(&fixture.first);
    session.reconcile_authoritative_state().unwrap();
    assert_eq!(
        session.presentation().phase(),
        CanvasInteractionPhase::Committing
    );
    fixture
        .first
        .submit_feedback(feedback)
        .expect("original view admits actual layout");
    assert!(
        fixture
            .first
            .geometry_snapshot()
            .unwrap()
            .route(*CANONICAL_EDGE)
            .is_some()
    );
    session.reconcile_authoritative_state().unwrap();
    assert_eq!(session.presentation().phase(), CanvasInteractionPhase::Idle);
    assert!(session.retained_keyboard_connection_source().is_none());
}

#[test]
fn pointer_wire_creation_adopts_canonical_node_port_and_edge_after_mapping_repair() {
    let mut fixture = Fixture::new();
    let mut session = attach(&fixture.first);
    let submission = output_creation_submission(&mut session, &fixture.first);
    let (bound, request) = bind(&mut session, submission);
    let GraphMutationIntent::Connection {
        binding,
        target: GraphConnectionTarget::CreateFromWire { target, creation },
    } = request.intent()
    else {
        panic!("pointer search must preserve the concrete creation recipe");
    };
    assert_eq!(binding.fixed_port_instance().port(), *INPUT);
    assert_eq!(*target, *PROPOSED_PORT);
    assert_eq!(creation.node_id(), *PROPOSED_NODE);
    let port_mapping = vec![
        (*PROPOSED_PORT, *CANONICAL_PORT),
        (*PROPOSED_OTHER_PORT, *CANONICAL_OTHER_PORT),
    ];
    fixture
        .facts
        .add_mapped_creation(creation, *CANONICAL_NODE, &port_mapping);
    fixture
        .facts
        .connect(*CANONICAL_EDGE, *CANONICAL_PORT, *INPUT);
    fixture.facts.next_basis();
    let patch = fixture.publish();
    let canonical = ExternalConnectionIdentity {
        edge: *CANONICAL_EDGE,
        target: *CANONICAL_PORT,
        created_node: Some(ExternalCreatedNodeIdentity {
            node: *CANONICAL_NODE,
            port_mapping,
        }),
    };
    let request = refused(
        request,
        patch.clone(),
        ExternalGraphEffect::Applied,
        Some(ExternalConnectionIdentity {
            created_node: None,
            ..canonical.clone()
        }),
        ExternalGraphCompletionError::InvalidCreatedIdentity,
    );
    let request = refused(
        request,
        patch.clone(),
        ExternalGraphEffect::Applied,
        Some(ExternalConnectionIdentity {
            created_node: Some(ExternalCreatedNodeIdentity {
                node: *TARGET,
                port_mapping: canonical
                    .created_node
                    .as_ref()
                    .unwrap()
                    .port_mapping
                    .clone(),
            }),
            ..canonical.clone()
        }),
        ExternalGraphCompletionError::InvalidCreatedIdentity,
    );
    let request = refused(
        request,
        patch.clone(),
        ExternalGraphEffect::Applied,
        Some(ExternalConnectionIdentity {
            target: *CANONICAL_OTHER_PORT,
            ..canonical.clone()
        }),
        ExternalGraphCompletionError::InvalidCreatedIdentity,
    );
    let completion = request
        .accept(patch, ExternalGraphEffect::Applied, Some(canonical))
        .expect("exact canonical creation succeeds");
    settle(
        &mut session,
        bound,
        InteractionSubmissionSettlementEvidence::External(completion),
    );
    assert_eq!(
        session.presentation().connection_settlement(),
        Some(ConnectionSettlementPresentation::AwaitingPublication)
    );
    assert!(
        session
            .required_connection_nodes(&fixture.document.snapshot().unwrap())
            .contains(&*CANONICAL_NODE)
    );
    let snapshot = fixture.second.graph_snapshot().unwrap();
    assert!(snapshot.graph().node(&PROPOSED_NODE).is_none());
    assert!(snapshot.graph().port(&PROPOSED_PORT).is_none());
    assert!(snapshot.graph().edge(&PROPOSED_EDGE).is_none());
    assert_eq!(
        snapshot.graph().port(&CANONICAL_PORT).unwrap().node,
        *CANONICAL_NODE
    );
    let feedback = layout_feedback(&fixture.first);
    session.reconcile_authoritative_state().unwrap();
    assert_eq!(
        session.presentation().phase(),
        CanvasInteractionPhase::Committing
    );
    fixture.first.submit_feedback(feedback).unwrap();
    session.reconcile_authoritative_state().unwrap();
    assert_eq!(session.presentation().phase(), CanvasInteractionPhase::Idle);
}

#[test]
fn external_reconnect_survives_old_owner_retirement_before_and_after_canonical_ack() {
    for canonical_edge in [*CANONICAL_EDGE, *PROPOSED_EDGE] {
        let mut facts = Facts::new();
        facts.connect(*PROPOSED_EDGE, *OUTPUT, *INPUT);
        let mut fixture = Fixture::with_facts(facts);
        let before = fixture.document.snapshot().unwrap();
        let old_edge = before.edge_instance_key(*PROPOSED_EDGE).unwrap();
        let detached = before.node_lifetime_key(*TARGET).unwrap();
        let source = before.node_lifetime_key(*SOURCE).unwrap();
        let new_target = before.node_lifetime_key(*SPARE).unwrap();
        let mut session = attach(&fixture.first);
        let submission = reconnect_submission(&mut session, &fixture.first);
        let (bound, request) = bind(&mut session, submission);
        let GraphMutationIntent::Connection { binding, target } = request.intent() else {
            panic!("a public route reconnect must preserve its original binding");
        };
        assert_eq!(binding.reconnect_edge(), Some(old_edge));
        assert!(matches!(
            target,
            GraphConnectionTarget::Existing(port) if port.port() == *SPARE_INPUT
        ));

        fixture.facts.edges.remove(&*PROPOSED_EDGE);
        fixture.facts.connect(canonical_edge, *OUTPUT, *SPARE_INPUT);
        fixture.facts.edges.get_mut(&canonical_edge).unwrap().1 += 100;
        fixture.facts.next_basis();
        let receipt_a = fixture.publish();
        let canonical = receipt_a
            .snapshot()
            .edge_instance_key(canonical_edge)
            .unwrap();
        assert_ne!(canonical, old_edge);
        assert!(session.reconcile_graph().unwrap().effects().is_empty());
        assert!(
            session
                .owner_retired(InteractionOwner::Edge(old_edge))
                .effects()
                .is_empty()
        );
        assert_eq!(
            session.presentation().phase(),
            CanvasInteractionPhase::Committing
        );

        fixture.facts.nodes.remove(&*TARGET);
        fixture.facts.ports.remove(&*INPUT);
        fixture.facts.next_basis();
        let receipt_b = fixture.publish();
        assert!(session.reconcile_graph().unwrap().effects().is_empty());
        assert!(
            session
                .owner_retired(InteractionOwner::Node(detached))
                .effects()
                .is_empty()
        );
        assert_eq!(
            session.presentation().phase(),
            CanvasInteractionPhase::Committing
        );
        let completion = request
            .accept(
                receipt_a,
                ExternalGraphEffect::Applied,
                Some(ExternalConnectionIdentity {
                    edge: canonical_edge,
                    target: *SPARE_INPUT,
                    created_node: None,
                }),
            )
            .expect("original reconnect publication survives observation and retirement callbacks");
        settle(
            &mut session,
            bound,
            InteractionSubmissionSettlementEvidence::External(completion),
        );
        assert_eq!(
            session.presentation().connection_settlement(),
            Some(ConnectionSettlementPresentation::AwaitingPublication)
        );
        assert!(!session.uses_owner(InteractionOwner::Edge(old_edge)));
        assert!(!session.uses_owner(InteractionOwner::Node(detached)));
        assert!(session.uses_owner(InteractionOwner::Edge(canonical)));
        assert!(session.uses_owner(InteractionOwner::Node(source)));
        assert!(session.uses_owner(InteractionOwner::Node(new_target)));
        assert!(
            session
                .owner_retired(InteractionOwner::Edge(old_edge))
                .effects()
                .is_empty()
        );
        assert!(
            session
                .owner_retired(InteractionOwner::Node(detached))
                .effects()
                .is_empty()
        );
        assert!(
            session
                .reconcile_authoritative_state()
                .unwrap()
                .effects()
                .is_empty()
        );
        assert_eq!(
            session.presentation().connection_settlement(),
            Some(ConnectionSettlementPresentation::AwaitingPublication)
        );
        assert_eq!(
            fixture.second.graph_snapshot().unwrap().version(),
            receipt_b.to_version()
        );

        if canonical_edge == *CANONICAL_EDGE {
            let feedback = layout_feedback(&fixture.first);
            assert_eq!(
                session.presentation().phase(),
                CanvasInteractionPhase::Committing
            );
            fixture.first.submit_feedback(feedback).unwrap();
            session.reconcile_authoritative_state().unwrap();
            assert_eq!(session.presentation().phase(), CanvasInteractionPhase::Idle);
            assert_eq!(
                session.presentation().terminal(),
                Some(InteractionTerminalReason::Applied)
            );
        } else {
            fixture.facts.edges.remove(&canonical_edge);
            fixture.facts.next_basis();
            fixture.publish();
            assert!(
                session
                    .owner_retired(InteractionOwner::Edge(canonical))
                    .effects()
                    .is_empty()
            );
            assert_eq!(session.presentation().phase(), CanvasInteractionPhase::Idle);
            assert_eq!(
                session.presentation().terminal(),
                Some(InteractionTerminalReason::OwnerRetired)
            );
        }
    }
}

#[test]
fn wrong_source_predecessor_and_reset_return_original_evidence_for_historical_repair() {
    let mut fixture = Fixture::new();
    let mut session = attach(&fixture.first);
    let (bound, request) = bind_move(&mut session, &fixture.first);
    fixture.facts.apply_move(&request);
    let original_patch = fixture.publish();
    let mut foreign = Fixture::new();
    foreign.facts.apply_move(&request);
    let foreign_patch = foreign.publish();
    let request = refused(
        request,
        foreign_patch,
        ExternalGraphEffect::Applied,
        None,
        ExternalGraphCompletionError::ForeignPublication,
    );
    fixture.facts.next_basis();
    let successor_patch = fixture.publish();
    let request = refused(
        request,
        successor_patch,
        ExternalGraphEffect::Applied,
        None,
        ExternalGraphCompletionError::PredecessorMismatch,
    );
    let reset = fixture
        .document
        .reset(
            fixture.document.snapshot().unwrap().version(),
            fixture.facts.observation(),
        )
        .unwrap();
    let request = refused(
        request,
        reset.clone(),
        ExternalGraphEffect::Applied,
        None,
        ExternalGraphCompletionError::DocumentReplaced,
    );
    let completion = request
        .accept(original_patch.clone(), ExternalGraphEffect::Applied, None)
        .expect("original publication remains valid historical evidence");
    assert!(completion.publication().unwrap().ptr_eq(&original_patch));
    assert!(matches!(
        session.settle_submission(
            bound,
            InteractionSubmissionSettlementEvidence::External(completion),
        ),
        InteractionSubmissionSettlementResult::Stale(_)
    ));
    assert_eq!(
        fixture.document.snapshot().unwrap().version(),
        reset.to_version()
    );
    assert_eq!(
        session.presentation().terminal(),
        Some(InteractionTerminalReason::OwnerRetired)
    );
}

#[test]
fn applied_effect_and_unexpected_connection_refusals_preserve_request_for_noop_repair() {
    let fixture = Fixture::new();
    let mut session = attach(&fixture.first);
    let (bound, request) = bind_move(&mut session, &fixture.first);
    let patch = fixture.publish();
    let request = refused(
        request,
        patch.clone(),
        ExternalGraphEffect::Applied,
        Some(ExternalConnectionIdentity {
            edge: *CANONICAL_EDGE,
            target: *INPUT,
            created_node: None,
        }),
        ExternalGraphCompletionError::UnexpectedConnectionIdentity,
    );
    let request = refused(
        request,
        patch.clone(),
        ExternalGraphEffect::Applied,
        None,
        ExternalGraphCompletionError::EffectMismatch,
    );
    let completion = request
        .accept(patch, ExternalGraphEffect::Noop, None)
        .expect("owner explicitly reports an unchanged successful operation");
    settle(
        &mut session,
        bound,
        InteractionSubmissionSettlementEvidence::External(completion),
    );
    assert_eq!(
        session.presentation().terminal(),
        Some(InteractionTerminalReason::Noop)
    );
    assert_eq!(
        fixture
            .second
            .graph_snapshot()
            .unwrap()
            .graph()
            .node(&SOURCE)
            .unwrap()
            .pos
            .x,
        40.0
    );
}

#[test]
fn noop_cannot_hide_changed_values_or_retired_entity_incarnations() {
    let mut fixture = Fixture::new();
    let mut session = attach(&fixture.first);
    let (bound, request) = bind_move(&mut session, &fixture.first);
    fixture.facts.apply_move(&request);
    let patch = fixture.publish();
    let request = refused(
        request,
        patch.clone(),
        ExternalGraphEffect::Noop,
        None,
        ExternalGraphCompletionError::NoopChangedSource,
    );
    let completion = request
        .accept(patch, ExternalGraphEffect::Applied, None)
        .unwrap();
    settle(
        &mut session,
        bound,
        InteractionSubmissionSettlementEvidence::External(completion),
    );

    let (bound, request) = bind_move(&mut session, &fixture.first);
    let old = request.snapshot().node_lifetime_key(*SOURCE).unwrap();
    fixture.facts.nodes.get_mut(&*SOURCE).unwrap().1 += 100;
    let patch = fixture.publish();
    assert!(!patch.snapshot().node_lifetime_is_current(old));
    let request = refused(
        request,
        patch,
        ExternalGraphEffect::Noop,
        None,
        ExternalGraphCompletionError::NoopChangedSource,
    );
    let completion = request.reject("domain owner was replaced");
    assert_eq!(completion.rejection(), Some("domain owner was replaced"));
    assert!(completion.publication().is_none());
    settle(
        &mut session,
        bound,
        InteractionSubmissionSettlementEvidence::External(completion),
    );
    assert_ne!(
        session.presentation().terminal(),
        Some(InteractionTerminalReason::Applied)
    );
}

#[test]
fn another_bound_session_returns_original_completion_then_original_callback_can_settle() {
    let fixture = Fixture::new();
    let mut first = attach(&fixture.first);
    let mut second = attach(&fixture.second);
    let submission = move_submission(&mut first, &fixture.first);
    let ticket = submission.ticket();
    let failure = second
        .bind_external_submission(submission)
        .expect_err("another canvas cannot bind the original submission");
    assert!(matches!(
        failure.error(),
        InteractionGraphSubmissionBindError::ForeignInteractionSession { .. }
    ));
    let (submission, _) = failure.into_parts();
    assert_eq!(submission.ticket(), ticket);
    let (first_bound, first_request) = bind(&mut first, submission);
    let (second_bound, second_request) = bind_move(&mut second, &fixture.second);
    let first_identity = first_request.identity().clone();
    let second_identity = second_request.identity().clone();
    assert_ne!(first_identity, second_identity);
    let first_completion = first_request.reject("first owner refusal");
    let second_completion = second_request.reject("second owner refusal");
    let failure = match second.settle_submission(
        second_bound,
        InteractionSubmissionSettlementEvidence::External(first_completion),
    ) {
        InteractionSubmissionSettlementResult::StillBound(failure) => failure,
        other => panic!("wrong evidence must remain repairable: {other:?}"),
    };
    assert_eq!(
        failure.error(),
        CanvasInteractionError::CommandCompletionIdentityMismatch
    );
    let (second_bound, evidence, _) = failure.into_parts();
    let InteractionSubmissionSettlementEvidence::External(completion) = &evidence else {
        panic!("original external evidence must be retained");
    };
    assert_eq!(completion.identity(), &first_identity);
    settle(&mut first, first_bound, evidence);
    assert_eq!(
        first.presentation().terminal(),
        Some(InteractionTerminalReason::Rejected)
    );
    assert_eq!(
        second.presentation().phase(),
        CanvasInteractionPhase::Committing
    );
    assert_eq!(second_completion.identity(), &second_identity);
    settle(
        &mut second,
        second_bound,
        InteractionSubmissionSettlementEvidence::External(second_completion),
    );
    assert_eq!(
        second.presentation().terminal(),
        Some(InteractionTerminalReason::Rejected)
    );
}

#[test]
fn original_a_receipt_settles_after_b_observation_without_rolling_either_view_backward() {
    let mut fixture = Fixture::new();
    let mut session = attach(&fixture.first);
    let (bound, request) = bind_move(&mut session, &fixture.first);
    let original_basis = Arc::clone(&fixture.facts.basis);
    fixture.facts.apply_move(&request);
    let receipt_a = fixture.publish();
    let accepted_position = receipt_a.snapshot().graph().node(&SOURCE).unwrap().pos;
    fixture.facts.nodes.get_mut(&*SOURCE).unwrap().0.pos.x += 80.0;
    fixture.facts.next_basis();
    let receipt_b = fixture.publish();
    let current_position = receipt_b.snapshot().graph().node(&SOURCE).unwrap().pos;
    assert_ne!(accepted_position, current_position);
    assert!(std::ptr::eq(
        request.owner_basis::<OwnerBasis>().unwrap(),
        original_basis.as_ref()
    ));
    let completion = request
        .accept(receipt_a.clone(), ExternalGraphEffect::Applied, None)
        .expect("exact A receipt after observing B");
    assert_eq!(
        completion.publication().unwrap().to_version(),
        receipt_a.to_version()
    );
    settle(
        &mut session,
        bound,
        InteractionSubmissionSettlementEvidence::External(completion),
    );
    for view in [&fixture.first, &fixture.second] {
        let current = view.graph_snapshot().unwrap();
        assert_eq!(current.version(), receipt_b.to_version());
        assert_eq!(current.graph().node(&SOURCE).unwrap().pos, current_position);
    }
    assert_eq!(
        receipt_a.snapshot().graph().node(&SOURCE).unwrap().pos,
        accepted_position
    );
    assert_eq!(session.presentation().phase(), CanvasInteractionPhase::Idle);
}

#[test]
fn delayed_connection_ack_reconciles_current_b_before_returning_without_another_tick() {
    for retain_connection in [true, false] {
        let mut fixture = Fixture::new();
        let mut session = attach(&fixture.first);
        let submission = keyboard_submission(&mut session, &fixture.first);
        let (bound, request) = bind(&mut session, submission);
        fixture.facts.connect(*CANONICAL_EDGE, *OUTPUT, *INPUT);
        fixture.facts.next_basis();
        let receipt_a = fixture.publish();
        if retain_connection {
            fixture.facts.nodes.get_mut(&*SOURCE).unwrap().0.pos.x += 30.0;
        } else {
            fixture.facts.edges.remove(&*CANONICAL_EDGE);
        }
        fixture.facts.next_basis();
        let receipt_b = fixture.publish();
        session.reconcile_graph().unwrap();
        assert_eq!(
            session.presentation().phase(),
            CanvasInteractionPhase::Committing
        );
        let completion = request
            .accept(
                receipt_a.clone(),
                ExternalGraphEffect::Applied,
                Some(ExternalConnectionIdentity {
                    edge: *CANONICAL_EDGE,
                    target: *INPUT,
                    created_node: None,
                }),
            )
            .unwrap();
        assert_eq!(completion.effect(), Some(ExternalGraphEffect::Applied));
        settle(
            &mut session,
            bound,
            InteractionSubmissionSettlementEvidence::External(completion),
        );
        assert_eq!(
            fixture.first.graph_snapshot().unwrap().version(),
            receipt_b.to_version()
        );
        assert!(receipt_a.snapshot().graph().edge(&CANONICAL_EDGE).is_some());
        if retain_connection {
            assert_eq!(
                session.presentation().connection_settlement(),
                Some(ConnectionSettlementPresentation::AwaitingPublication),
            );
        } else {
            assert_eq!(session.presentation().phase(), CanvasInteractionPhase::Idle);
            assert_eq!(
                session.presentation().terminal(),
                Some(InteractionTerminalReason::OwnerRetired)
            );
            assert!(session.retained_keyboard_connection_source().is_none());
        }
    }
}

#[test]
fn reset_retires_exact_pending_authority_even_when_authored_values_and_ids_are_equal() {
    let fixture = Fixture::new();
    let mut session = attach(&fixture.first);
    let (bound, request) = bind_move(&mut session, &fixture.first);
    let old_snapshot = request.snapshot().clone();
    let completion = request.reject("original operation cancelled by reopen");
    let patch = fixture
        .document
        .reset(old_snapshot.version(), fixture.facts.observation())
        .unwrap();
    assert_eq!(
        authored_values(patch.snapshot()),
        authored_values(&old_snapshot)
    );
    assert_ne!(
        patch.snapshot().node_lifetime_key(*SOURCE),
        old_snapshot.node_lifetime_key(*SOURCE)
    );
    assert!(matches!(
        session.settle_submission(
            bound,
            InteractionSubmissionSettlementEvidence::External(completion),
        ),
        InteractionSubmissionSettlementResult::Stale(_)
    ));
    assert_eq!(session.presentation().phase(), CanvasInteractionPhase::Idle);
    assert_eq!(
        session.presentation().terminal(),
        Some(InteractionTerminalReason::OwnerRetired)
    );
    assert!(
        session
            .reconcile_authoritative_state()
            .unwrap()
            .effects()
            .is_empty()
    );
    assert_eq!(
        fixture.second.graph_snapshot().unwrap().version(),
        patch.to_version()
    );
}

#[test]
fn closing_original_interaction_and_view_leaves_other_view_live_and_old_callback_stale() {
    let fixture = Fixture::new();
    let mut session = attach(&fixture.first);
    let (bound, request) = bind_move(&mut session, &fixture.first);
    let original_version = request.expected_version();
    let completion = request.reject("view closed before response");
    assert!(session.close().effects().is_empty());
    fixture.first.close().unwrap();
    assert!(matches!(
        session.settle_submission(
            bound,
            InteractionSubmissionSettlementEvidence::External(completion),
        ),
        InteractionSubmissionSettlementResult::Stale(_)
    ));
    assert_eq!(
        session.presentation().phase(),
        CanvasInteractionPhase::Closed
    );
    assert_eq!(fixture.document.live_view_count(), 1);
    assert_eq!(
        fixture.second.graph_snapshot().unwrap().version(),
        original_version
    );
    let mut successor = attach(&fixture.second);
    let (bound, request) = bind_move(&mut successor, &fixture.second);
    settle(
        &mut successor,
        bound,
        InteractionSubmissionSettlementEvidence::External(request.reject("independent refusal")),
    );
    assert_eq!(
        successor.presentation().terminal(),
        Some(InteractionTerminalReason::Rejected)
    );
}

#[test]
fn unknown_creation_never_infers_success_from_proposed_ids_or_automatically_retries() {
    let mut fixture = Fixture::new();
    let mut session = attach(&fixture.first);
    let submission = creation_submission(&mut session, &fixture.first);
    let (bound, request) = bind(&mut session, submission);
    let GraphMutationIntent::Connection {
        target: GraphConnectionTarget::CreateFromWire { creation, .. },
        ..
    } = request.intent()
    else {
        panic!("wire creation request");
    };
    fixture
        .facts
        .add_creation(creation, *PROPOSED_NODE, *PROPOSED_PORT);
    fixture
        .facts
        .connect(*PROPOSED_EDGE, *OUTPUT, *PROPOSED_PORT);
    fixture.facts.next_basis();
    let patch = fixture.publish();
    settle(
        &mut session,
        bound,
        InteractionSubmissionSettlementEvidence::OutcomeUnknown,
    );
    assert_ne!(
        session.presentation().terminal(),
        Some(InteractionTerminalReason::Applied)
    );
    fixture
        .first
        .submit_feedback(layout_feedback(&fixture.first))
        .unwrap();
    for _ in 0..3 {
        let update = session.reconcile_authoritative_state().unwrap();
        assert!(update.effects().is_empty());
        assert_ne!(
            session.presentation().terminal(),
            Some(InteractionTerminalReason::Applied)
        );
        assert_ne!(
            session.presentation().connection_settlement(),
            Some(ConnectionSettlementPresentation::AwaitingPublication)
        );
        assert_eq!(
            fixture.document.snapshot().unwrap().version(),
            patch.to_version()
        );
    }
    assert_eq!(request.owner_basis::<OwnerBasis>().unwrap().revision, 7);
    drop(request);
}

#[test]
fn dropping_a_delivered_creation_preserves_uncertainty_without_reexecution() {
    let mut fixture = Fixture::new();
    let mut session = attach(&fixture.first);
    let submission = creation_submission(&mut session, &fixture.first);
    let (bound, request) = bind(&mut session, submission);
    let GraphMutationIntent::Connection {
        target: GraphConnectionTarget::CreateFromWire { creation, .. },
        ..
    } = request.intent()
    else {
        panic!("wire creation request");
    };
    fixture
        .facts
        .add_creation(creation, *CANONICAL_NODE, *CANONICAL_PORT);
    fixture
        .facts
        .connect(*CANONICAL_EDGE, *OUTPUT, *CANONICAL_PORT);
    drop(request);
    drop(bound);
    let update = session.tick(0.016, ViewSize::new(1200.0, 800.0)).unwrap();
    assert!(update.effects().is_empty());
    assert_eq!(
        session.presentation().terminal(),
        Some(InteractionTerminalReason::Uncertain)
    );
    fixture.facts.next_basis();
    let patch = fixture.publish();
    fixture
        .first
        .submit_feedback(layout_feedback(&fixture.first))
        .unwrap();
    assert!(
        session
            .reconcile_authoritative_state()
            .unwrap()
            .effects()
            .is_empty()
    );
    let capability = match session.presentation().connection_settlement() {
        Some(ConnectionSettlementPresentation::Uncertain {
            capability,
            can_retry,
        })
        | Some(ConnectionSettlementPresentation::Retryable {
            capability,
            can_retry,
        }) => {
            assert!(!can_retry);
            capability
        }
        other => panic!("unacknowledged canonical creation remains unresolved: {other:?}"),
    };
    assert!(matches!(
        session.retry_connection_settlement(capability),
        Err(CanvasInteractionError::ConnectionSettlementRetryNotReady)
    ));
    assert_eq!(
        fixture.document.snapshot().unwrap().version(),
        patch.to_version()
    );
    session.cancel_connection_settlement(capability).unwrap();
    assert_eq!(
        session.presentation().terminal(),
        Some(InteractionTerminalReason::Cancelled)
    );
    assert!(
        fixture
            .second
            .graph_snapshot()
            .unwrap()
            .graph()
            .node(&CANONICAL_NODE)
            .is_some()
    );
}
