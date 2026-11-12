use std::sync::Arc;

use jellyflow_core::core::{Graph, Group, GroupId, NodeOrigin};

use crate::runtime::adapter_protocol::{FrameRequest, LayoutNodeStatus, RendererStamp, ViewRect};
use crate::runtime::graph_runtime::{ExternalGraphDocument, ExternalGraphFacts};
use crate::runtime::interaction::{
    CanvasInteractionUpdate, GraphMutationIntent, InteractionGraphSubmission,
};
use crate::runtime::view_session::ViewSession;

use super::*;

#[test]
fn rect_and_parent_extents_use_measured_height_for_nudge_preview_and_commit() {
    for parent in [false, true] {
        let node_id = NodeId::from_u128(1);
        let runtime = GraphRuntime::builder(Default::default())
            .build(bounded_graph(parent))
            .unwrap();
        let view = runtime.attach_view(ViewSessionOptions::default()).unwrap();
        publish_sizes(&view, &[(node_id, size(160.0, 180.0), size(160.0, 180.0))]);
        set_selection_by_id(&view, [node_id], [], Vec::new()).unwrap();
        let original = runtime.snapshot().unwrap();
        let mut session = interaction_for(&view);

        let blocked = session
            .nudge_selection(NodeNudgeDirection::Down, false)
            .unwrap();
        assert!(take_submission(blocked).is_none());
        assert!(original.ptr_eq(&runtime.snapshot().unwrap()));
        assert_eq!(runtime.history_state().unwrap().undo_len(), 0);

        publish_sizes(&view, &[(node_id, size(160.0, 160.0), size(160.0, 160.0))]);
        let release = start_pointer_drag(
            &view,
            &mut session,
            node_id,
            CanvasPoint { x: 0.0, y: 100.0 },
        );
        assert_eq!(
            session.presentation().node_drag().unwrap().delta(),
            CanvasPoint { x: 0.0, y: 20.0 }
        );
        let update = session.release(release).unwrap();
        assert_eq!(
            session.presentation().node_drag().unwrap().delta(),
            CanvasPoint { x: 0.0, y: 20.0 }
        );
        execute_submission(&runtime, &mut session, take_submission(update).unwrap());
        let moved = runtime.snapshot().unwrap();
        assert_eq!(moved.graph().node(&node_id).unwrap().pos.y, 40.0);
        assert_eq!(
            moved.graph().node(&node_id).unwrap().size,
            Some(size(160.0, 96.0))
        );
        assert_eq!(runtime.history_state().unwrap().undo_len(), 1);
        if parent {
            assert_eq!(
                moved.graph().group(&GroupId::from_u128(2)).unwrap().rect,
                extent()
            );
        }
    }
}

#[test]
fn independent_views_constrain_the_same_selection_using_their_own_layouts() {
    let node_id = NodeId::from_u128(1);
    let runtime = GraphRuntime::builder(Default::default())
        .build(bounded_graph(false))
        .unwrap();
    let first = runtime.attach_view(ViewSessionOptions::default()).unwrap();
    let second = runtime.attach_view(ViewSessionOptions::default()).unwrap();
    publish_sizes(&first, &[(node_id, size(160.0, 160.0), size(160.0, 160.0))]);
    publish_sizes(
        &second,
        &[(node_id, size(160.0, 180.0), size(160.0, 180.0))],
    );
    for view in [&first, &second] {
        set_selection_by_id(view, [node_id], [], Vec::new()).unwrap();
    }
    let mut first_session = interaction_for(&first);
    let mut second_session = interaction_for(&second);
    let original = runtime.snapshot().unwrap();
    let first_update = first_session
        .nudge_selection(NodeNudgeDirection::Down, false)
        .unwrap();
    let second_update = second_session
        .nudge_selection(NodeNudgeDirection::Down, false)
        .unwrap();
    let first_submission = take_submission(first_update).expect("shorter first View can move");
    assert!(take_submission(second_update).is_none());
    assert!(original.ptr_eq(&runtime.snapshot().unwrap()));

    execute_submission(&runtime, &mut first_session, first_submission);
    assert_eq!(
        runtime
            .snapshot()
            .unwrap()
            .graph()
            .node(&node_id)
            .unwrap()
            .pos
            .y,
        30.0
    );
    assert_eq!(runtime.history_state().unwrap().undo_len(), 1);
    assert_eq!(
        first
            .geometry_snapshot()
            .unwrap()
            .retained_node(node_id)
            .unwrap()
            .canonical_size(),
        Some(size(160.0, 160.0))
    );
    assert_eq!(
        second
            .geometry_snapshot()
            .unwrap()
            .retained_node(node_id)
            .unwrap()
            .canonical_size(),
        Some(size(160.0, 180.0))
    );
}

#[test]
fn nonunit_zoom_and_center_origin_use_displayed_canvas_bounds_not_canonical_size() {
    let node_id = NodeId::from_u128(1);
    let mut graph = GraphBuilder::from_detached_graph(bounded_graph(false));
    let record = graph.node_mut(&node_id).unwrap();
    record.pos = CanvasPoint { x: 100.0, y: 80.0 };
    record.origin = Some(NodeOrigin { x: 0.5, y: 0.5 });
    let runtime = GraphRuntime::builder(Default::default())
        .build(graph.build().unwrap())
        .unwrap();
    let view = runtime.attach_view(ViewSessionOptions::default()).unwrap();
    view.apply_viewport_intent(ViewportIntent::zoom(ViewportZoomRequest::new(
        ViewPoint::default(),
        2.0,
        0.25,
        4.0,
    )))
    .unwrap();
    publish_sizes(&view, &[(node_id, size(160.0, 160.0), size(320.0, 320.0))]);
    let mut session = interaction_for(&view);
    let release = start_pointer_drag(
        &view,
        &mut session,
        node_id,
        CanvasPoint { x: 0.0, y: 100.0 },
    );
    assert_eq!(
        session.presentation().node_drag().unwrap().delta(),
        CanvasPoint { x: 0.0, y: 40.0 }
    );
    let update = session.release(release).unwrap();
    execute_submission(&runtime, &mut session, take_submission(update).unwrap());
    let moved = runtime.snapshot().unwrap();
    assert_eq!(
        moved.graph().node(&node_id).unwrap().pos,
        CanvasPoint { x: 100.0, y: 120.0 }
    );
    assert_eq!(
        moved.graph().node(&node_id).unwrap().size,
        Some(size(160.0, 96.0))
    );
    assert_eq!(runtime.history_state().unwrap().undo_len(), 1);
}

#[test]
fn every_cohort_member_contributes_its_measured_extent_limit_to_one_delta() {
    let first = NodeId::from_u128(1);
    let second = NodeId::from_u128(3);
    let mut graph = GraphBuilder::from_detached_graph(bounded_graph(false));
    let mut second_node = node("test.node", 220.0);
    second_node.pos.y = 20.0;
    second_node.extent = Some(NodeExtent::Rect { rect: extent() });
    graph.insert_node(second, second_node);
    let runtime = GraphRuntime::builder(Default::default())
        .build(graph.build().unwrap())
        .unwrap();
    let view = runtime.attach_view(ViewSessionOptions::default()).unwrap();
    publish_sizes(
        &view,
        &[
            (first, size(160.0, 120.0), size(160.0, 120.0)),
            (second, size(160.0, 170.0), size(160.0, 170.0)),
        ],
    );
    set_selection_by_id(&view, [first, second], [], Vec::new()).unwrap();
    let mut session = interaction_for(&view);
    let release = start_pointer_drag(&view, &mut session, first, CanvasPoint { x: 0.0, y: 100.0 });
    assert_eq!(
        session.presentation().node_drag().unwrap().delta(),
        CanvasPoint { x: 0.0, y: 10.0 }
    );
    let update = session.release(release).unwrap();
    execute_submission(&runtime, &mut session, take_submission(update).unwrap());
    for node_id in [first, second] {
        assert_eq!(
            runtime
                .snapshot()
                .unwrap()
                .graph()
                .node(&node_id)
                .unwrap()
                .pos
                .y,
            30.0
        );
    }
    assert_eq!(runtime.history_state().unwrap().undo_len(), 1);
}

#[test]
fn final_bind_rebases_queued_move_on_current_position_and_current_view_height() {
    let node_id = NodeId::from_u128(1);
    let runtime = GraphRuntime::builder(Default::default())
        .build(bounded_graph(true))
        .unwrap();
    let view = runtime.attach_view(ViewSessionOptions::default()).unwrap();
    publish_sizes(&view, &[(node_id, size(160.0, 100.0), size(160.0, 100.0))]);
    let mut session = interaction_for(&view);
    let release = start_pointer_drag(
        &view,
        &mut session,
        node_id,
        CanvasPoint { x: 0.0, y: 80.0 },
    );
    let update = session.release(release).unwrap();
    let submission = take_submission(update).unwrap();
    runtime
        .execute(GraphCommand::set_node_position(
            runtime.snapshot().unwrap().version(),
            node_id,
            CanvasPoint { x: 40.0, y: 60.0 },
        ))
        .into_result()
        .unwrap();
    publish_sizes(&view, &[(node_id, size(160.0, 130.0), size(160.0, 130.0))]);

    execute_submission(&runtime, &mut session, submission);
    let current = runtime.snapshot().unwrap();
    assert_eq!(
        current.graph().node(&node_id).unwrap().pos,
        CanvasPoint { x: 40.0, y: 70.0 }
    );
    assert_eq!(
        current.graph().node(&node_id).unwrap().size,
        Some(size(160.0, 96.0))
    );
    assert_eq!(runtime.history_state().unwrap().undo_len(), 2);
}

#[test]
fn fresh_geometry_change_during_drag_restricts_release_and_stale_geometry_uses_authored_fallback() {
    let node_id = NodeId::from_u128(1);
    let runtime = GraphRuntime::builder(Default::default())
        .build(bounded_graph(false))
        .unwrap();
    let view = runtime.attach_view(ViewSessionOptions::default()).unwrap();
    publish_sizes(&view, &[(node_id, size(160.0, 100.0), size(160.0, 100.0))]);
    let mut session = interaction_for(&view);
    let release = start_pointer_drag(
        &view,
        &mut session,
        node_id,
        CanvasPoint { x: 0.0, y: 80.0 },
    );
    assert_eq!(session.presentation().node_drag().unwrap().delta().y, 80.0);
    publish_sizes(&view, &[(node_id, size(160.0, 160.0), size(160.0, 160.0))]);
    let update = session.release(release).unwrap();
    assert_eq!(session.presentation().node_drag().unwrap().delta().y, 20.0);
    execute_submission(&runtime, &mut session, take_submission(update).unwrap());

    runtime
        .execute(GraphCommand::set_node_data(
            runtime.snapshot().unwrap().version(),
            node_id,
            serde_json::json!({"content": "changed"}),
        ))
        .into_result()
        .unwrap();
    assert!(
        view.geometry_snapshot()
            .unwrap()
            .retained_node(node_id)
            .is_none_or(|node| !node.is_fresh())
    );
    let update = session
        .nudge_selection(NodeNudgeDirection::Down, false)
        .unwrap();
    execute_submission(&runtime, &mut session, take_submission(update).unwrap());
    assert_eq!(
        runtime
            .snapshot()
            .unwrap()
            .graph()
            .node(&node_id)
            .unwrap()
            .pos
            .y,
        50.0
    );
}

#[test]
fn external_bind_preserves_current_domain_basis_and_original_view_bounds() {
    let node_id = NodeId::from_u128(1);
    let facts = |graph, basis| {
        ExternalGraphFacts::new(Arc::new(graph), [(node_id, 1)], [], [])
            .unwrap()
            .with_owner_basis(Arc::new(basis))
    };
    let document = ExternalGraphDocument::new(
        Default::default(),
        Default::default(),
        facts(bounded_graph(false), 11usize),
    )
    .unwrap();
    let view = document.attach_view(ViewSessionOptions::default()).unwrap();
    publish_sizes(&view, &[(node_id, size(160.0, 100.0), size(160.0, 100.0))]);
    let mut session = interaction_for(&view);
    let release = start_pointer_drag(
        &view,
        &mut session,
        node_id,
        CanvasPoint { x: 0.0, y: 80.0 },
    );
    let update = session.release(release).unwrap();
    let submission = take_submission(update).unwrap();
    let previous = document.snapshot().unwrap();
    let mut authored = GraphBuilder::from_detached_graph(previous.graph().clone());
    authored.node_mut(&node_id).unwrap().pos.y = 60.0;
    document
        .publish(
            previous.version(),
            facts(authored.build().unwrap(), 22usize),
        )
        .unwrap();
    publish_sizes(&view, &[(node_id, size(160.0, 130.0), size(160.0, 130.0))]);
    let current = document.snapshot().unwrap();

    let mut bound = session.bind_external_submission(submission).unwrap();
    let request = bound
        .take_external_request()
        .expect("external move request");
    assert_eq!(request.expected_version(), current.version());
    assert!(request.snapshot().ptr_eq(&current));
    assert_eq!(request.owner_basis::<usize>(), Some(&22));
    let GraphMutationIntent::MoveNodes(edits) = request.intent() else {
        panic!("external movement must retain its normalized geometry");
    };
    assert_eq!(edits.len(), 1);
    assert_eq!(edits[0].position(), Some(CanvasPoint { x: 40.0, y: 70.0 }));
    assert!(edits[0].size().is_none());
    assert!(matches!(
        session.settle_submission(
            bound,
            InteractionSubmissionSettlementEvidence::External(request.reject("domain refusal")),
        ),
        InteractionSubmissionSettlementResult::Settled(_)
    ));
    assert!(current.ptr_eq(&document.snapshot().unwrap()));
}

fn bounded_graph(parent: bool) -> Graph {
    let node_id = NodeId::from_u128(1);
    let group = GroupId::from_u128(2);
    let mut bounded = node("test.node", 40.0);
    bounded.pos.y = 20.0;
    bounded.extent = Some(if parent {
        bounded.parent = Some(group);
        NodeExtent::Parent
    } else {
        NodeExtent::Rect { rect: extent() }
    });
    let mut graph = GraphBuilder::new(GraphId::from_u128(0x255)).with_node(node_id, bounded);
    if parent {
        graph.insert_group(
            group,
            Group {
                title: "Parent".into(),
                rect: extent(),
                color: None,
            },
        );
    }
    graph.build().unwrap()
}

fn publish_sizes(view: &ViewSession, measurements: &[(NodeId, CanvasSize, CanvasSize)]) {
    let frame = view
        .frame(FrameRequest::new(
            CanvasRect {
                origin: CanvasPoint::default(),
                size: size(1_000.0, 1_000.0),
            },
            RendererStamp::new("test.measured-extents", 1),
        ))
        .unwrap();
    let collector = frame.collector();
    for (node_id, displayed_size, canonical_size) in measurements {
        let record = frame
            .nodes()
            .iter()
            .find(|node| node.id() == *node_id)
            .unwrap();
        assert!(record.ports().is_empty());
        let bounds = record
            .node()
            .unwrap()
            .bounds_for_size(*displayed_size)
            .unwrap();
        let transform = frame.transform();
        let origin = transform.screen_point_for_canvas(bounds.origin).unwrap();
        let layout = record
            .begin_layout(ViewRect::new(
                ViewPoint::new(origin.x, origin.y),
                ViewSize::new(
                    bounds.size.width * transform.zoom,
                    bounds.size.height * transform.zoom,
                ),
            ))
            .with_canonical_size(*canonical_size)
            .finish()
            .unwrap();
        collector.layout(layout).unwrap();
    }
    let receipt = view.submit_feedback(collector.finish().unwrap()).unwrap();
    assert_eq!(receipt.layout_receipts().count(), measurements.len());
    assert!(receipt.layout_receipts().all(|receipt| matches!(
        receipt.status(),
        Some(LayoutNodeStatus::Published | LayoutNodeStatus::Unchanged)
    )));
}

fn start_pointer_drag(
    view: &ViewSession,
    session: &mut CanvasInteractionSession,
    node_id: NodeId,
    delta: CanvasPoint,
) -> ViewportPointerSample {
    let start = node_drag_start_by_id(view, node_id, SelectionMode::Replace)
        .unwrap()
        .unwrap();
    let origin = view
        .graph_snapshot()
        .unwrap()
        .graph()
        .node(&node_id)
        .unwrap()
        .pos;
    let pointer = sample_at_canvas(
        view,
        CanvasPoint {
            x: origin.x + delta.x,
            y: origin.y + delta.y,
        },
    );
    session
        .press(
            CanvasPressTarget::NodeDrag(start),
            sample_at_canvas(view, origin),
        )
        .unwrap();
    session.move_to(pointer).unwrap();
    pointer
}

fn sample_at_canvas(view: &ViewSession, position: CanvasPoint) -> ViewportPointerSample {
    let origin = view
        .viewport_snapshot()
        .unwrap()
        .transform()
        .screen_point_for_canvas(position)
        .unwrap();
    view.viewport_pointer_sample(ViewPoint::new(origin.x, origin.y))
        .unwrap()
}

fn take_submission(update: CanvasInteractionUpdate) -> Option<InteractionGraphSubmission> {
    let mut submissions = update
        .into_dispatch()
        .effects
        .into_iter()
        .filter_map(|effect| match effect {
            CanvasInteractionEffect::SubmitGraph { submission } => Some(submission),
            _ => None,
        });
    let submission = submissions.next();
    assert!(submissions.next().is_none());
    submission
}

fn execute_submission(
    runtime: &GraphRuntime,
    session: &mut CanvasInteractionSession,
    submission: InteractionGraphSubmission,
) {
    let mut bound = session.bind_submission(submission).unwrap();
    let completion = runtime.execute(bound.take_command().expect("nonempty constrained move"));
    assert!(completion.result().unwrap().applied().is_some());
    assert!(matches!(
        session.settle_submission(
            bound,
            InteractionSubmissionSettlementEvidence::Command(completion)
        ),
        InteractionSubmissionSettlementResult::Settled(_)
    ));
}

fn extent() -> CanvasRect {
    CanvasRect {
        origin: CanvasPoint::default(),
        size: size(400.0, 200.0),
    }
}

fn size(width: f32, height: f32) -> CanvasSize {
    CanvasSize { width, height }
}
