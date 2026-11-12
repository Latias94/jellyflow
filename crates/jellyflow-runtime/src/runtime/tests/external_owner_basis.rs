use std::cell::RefCell;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

use jellyflow_core::core::{Graph, GraphBuilder, GraphId, NodeId};

use crate::runtime::graph_runtime::{
    ExternalGraphDocument, ExternalGraphFacts, GraphRuntime, GraphRuntimeError, GraphRuntimePolicy,
};
use crate::runtime::view_session::{
    ViewCloseReason, ViewSessionError, ViewSessionEvent, ViewSessionOptions,
};
use crate::schema::NodeCatalog;

use super::view_session::fixtures::graph_with_routed_edge;

struct OwnerBasis {
    revision: u64,
}

struct PanickingOwnerBasis(Arc<AtomicUsize>);

impl Drop for PanickingOwnerBasis {
    fn drop(&mut self) {
        self.0.fetch_add(1, Ordering::SeqCst);
        panic!("retired external owner basis");
    }
}

#[test]
fn retiring_owner_basis_panic_preserves_complete_publication_fanout_and_next_admission() {
    for reset in [false, true] {
        let (graph, identities) = graph_with_routed_edge();
        let graph = Arc::new(graph);
        let dropped = Arc::new(AtomicUsize::new(0));
        let document = ExternalGraphDocument::new(
            NodeCatalog::new(),
            GraphRuntimePolicy::default(),
            facts(Arc::clone(&graph))
                .with_owner_basis(Arc::new(PanickingOwnerBasis(Arc::clone(&dropped)))),
        )
        .unwrap();
        let first = document.attach_view(ViewSessionOptions::default()).unwrap();
        let second = document.attach_view(ViewSessionOptions::default()).unwrap();
        let observed = Rc::new(RefCell::new(Vec::new()));
        for (index, view) in [&first, &second].into_iter().enumerate() {
            let observed = Rc::clone(&observed);
            view.subscribe(move |event| {
                if let ViewSessionEvent::RuntimePatched { patch, .. } = event {
                    observed.borrow_mut().push((index, patch.to_revision()));
                }
            })
            .unwrap();
        }
        let before = document.snapshot().unwrap();
        let next_graph = graph_with_label(&graph, identities.source, "accepted before drop panic");
        let next_basis = Arc::new(OwnerBasis { revision: 20 });
        let next_facts = facts(Arc::clone(&next_graph)).with_owner_basis(Arc::clone(&next_basis));
        let panic = catch_unwind(AssertUnwindSafe(|| {
            if reset {
                document.reset(before.version(), next_facts)
            } else {
                document.publish(before.version(), next_facts)
            }
        }))
        .expect_err("the original owner destructor panic is propagated after publication");
        assert_eq!(
            panic.downcast_ref::<&str>(),
            Some(&"retired external owner basis")
        );
        assert_eq!(dropped.load(Ordering::SeqCst), 1);
        let current = document.snapshot().unwrap();
        assert_eq!(current.revision(), before.revision() + 1);
        assert_eq!(
            current.graph().node(&identities.source).unwrap().data["label"],
            "accepted before drop panic"
        );
        assert_eq!(
            *observed.borrow(),
            [(0, current.revision()), (1, current.revision())]
        );
        for view in [&first, &second] {
            let (snapshot, captured) = view.downgrade().mutation_binding_snapshot().unwrap();
            assert!(snapshot.ptr_eq(&current));
            assert!(std::ptr::eq(
                captured.unwrap().owner_basis::<OwnerBasis>().unwrap(),
                next_basis.as_ref(),
            ));
        }
        let previous_owner = current.node_lifetime_key(identities.source).unwrap();
        let successor_facts = ExternalGraphFacts::new(
            Arc::clone(&next_graph),
            next_graph
                .nodes()
                .keys()
                .map(|node| (*node, if *node == identities.source { 101 } else { 1 })),
            next_graph.ports().keys().map(|port| (*port, 1)),
            next_graph.edges().keys().map(|edge| (*edge, 1)),
        )
        .unwrap()
        .with_owner_basis(Arc::clone(&next_basis));
        let successor = document
            .publish(current.version(), successor_facts)
            .unwrap();
        assert_eq!(successor.to_revision(), current.revision() + 1);
        assert!(
            !successor
                .snapshot()
                .node_lifetime_is_current(previous_owner)
        );
        assert_ne!(
            successor.snapshot().node_lifetime_key(identities.source),
            Some(previous_owner)
        );
        assert_eq!(observed.borrow().len(), 4);
        assert_eq!(dropped.load(Ordering::SeqCst), 1);
    }
}

fn facts(graph: Arc<Graph>) -> ExternalGraphFacts {
    ExternalGraphFacts::new(
        Arc::clone(&graph),
        graph.nodes().keys().map(|node| (*node, 1)),
        graph.ports().keys().map(|port| (*port, 1)),
        graph.edges().keys().map(|edge| (*edge, 1)),
    )
    .expect("complete external facts")
}

fn graph_with_label(graph: &Graph, node: NodeId, label: &str) -> Arc<Graph> {
    let mut builder = GraphBuilder::from_detached_graph(graph.clone());
    builder.node_mut(&node).expect("source node").data = serde_json::json!({"label": label});
    Arc::new(builder.build().expect("valid labelled graph"))
}

#[test]
fn owner_basis_shares_non_debug_observations_and_replaces_only_the_selected_clone() {
    let (graph, _) = graph_with_routed_edge();
    let original = facts(Arc::new(graph));
    assert!(original.owner_basis::<OwnerBasis>().is_none());

    let basis = Arc::new(OwnerBasis { revision: 1 });
    let observed = original.clone().with_owner_basis(Arc::clone(&basis));
    let retained = observed.clone();
    assert!(Arc::ptr_eq(original.graph(), observed.graph()));
    assert!(std::ptr::eq(
        retained
            .owner_basis::<OwnerBasis>()
            .expect("retained basis"),
        basis.as_ref(),
    ));
    assert!(retained.owner_basis::<u64>().is_none());
    assert!(format!("{retained:?}").contains("<opaque>"));

    let replacement = Arc::new(OwnerBasis { revision: 2 });
    let replaced = observed.with_owner_basis(Arc::clone(&replacement));
    assert!(std::ptr::eq(
        replaced
            .owner_basis::<OwnerBasis>()
            .expect("replacement basis"),
        replacement.as_ref(),
    ));
    assert_eq!(retained.owner_basis::<OwnerBasis>().unwrap().revision, 1);
    assert!(original.owner_basis::<OwnerBasis>().is_none());
}

#[test]
fn external_bindings_retain_exact_graph_and_owner_observations_across_publish_and_reset() {
    let (graph, identities) = graph_with_routed_edge();
    let graph = Arc::new(graph);
    let original_basis = Arc::new(OwnerBasis { revision: 10 });
    let document = ExternalGraphDocument::new(
        NodeCatalog::new(),
        GraphRuntimePolicy::default(),
        facts(Arc::clone(&graph)).with_owner_basis(Arc::clone(&original_basis)),
    )
    .expect("external document");
    let view = document.attach_view(ViewSessionOptions::default()).unwrap();
    let weak = view.downgrade();
    assert!(weak.uses_external_document());
    let (first, first_facts) = weak.mutation_binding_snapshot().unwrap();
    let first_facts = first_facts.expect("external facts");
    assert!(std::ptr::eq(first.graph(), first_facts.graph().as_ref()));
    assert!(std::ptr::eq(
        first_facts.owner_basis::<OwnerBasis>().unwrap(),
        original_basis.as_ref(),
    ));

    let second_graph = graph_with_label(&graph, identities.source, "second");
    let second_basis = Arc::new(OwnerBasis { revision: 20 });
    let publication = document
        .publish(
            first.version(),
            facts(Arc::clone(&second_graph)).with_owner_basis(Arc::clone(&second_basis)),
        )
        .unwrap();
    let (second, second_facts) = weak.mutation_binding_snapshot().unwrap();
    let second_facts = second_facts.expect("external facts");
    assert_eq!(second.version(), publication.snapshot().version());
    assert_ne!(second.version(), first.version());
    assert!(std::ptr::eq(second.graph(), second_graph.as_ref()));
    assert!(std::ptr::eq(second.graph(), second_facts.graph().as_ref()));
    assert!(std::ptr::eq(
        second_facts.owner_basis::<OwnerBasis>().unwrap(),
        second_basis.as_ref(),
    ));
    assert_eq!(
        second.node_lifetime_key(identities.source),
        first.node_lifetime_key(identities.source),
    );
    assert_eq!(
        second.port_instance_key(identities.source_port),
        first.port_instance_key(identities.source_port),
    );
    assert_eq!(
        second.edge_instance_key(identities.edge),
        first.edge_instance_key(identities.edge),
    );

    let replacement_graph = graph_with_label(&graph, identities.source, "replacement");
    let replacement_basis = Arc::new(OwnerBasis { revision: 30 });
    let reset = document
        .reset(
            second.version(),
            facts(Arc::clone(&replacement_graph)).with_owner_basis(Arc::clone(&replacement_basis)),
        )
        .unwrap();
    let (replacement, replacement_facts) = weak.mutation_binding_snapshot().unwrap();
    let replacement_facts = replacement_facts.expect("replacement facts");
    assert_eq!(replacement.version(), reset.snapshot().version());
    assert_ne!(replacement.document_epoch(), second.document_epoch());
    assert!(std::ptr::eq(
        replacement.graph(),
        replacement_facts.graph().as_ref(),
    ));
    assert!(std::ptr::eq(
        replacement_facts.owner_basis::<OwnerBasis>().unwrap(),
        replacement_basis.as_ref(),
    ));
    assert_ne!(
        replacement.node_lifetime_key(identities.source),
        second.node_lifetime_key(identities.source),
    );
    assert_ne!(
        replacement.port_instance_key(identities.source_port),
        second.port_instance_key(identities.source_port),
    );
    assert_ne!(
        replacement.edge_instance_key(identities.edge),
        second.edge_instance_key(identities.edge),
    );
    assert!(std::ptr::eq(first.graph(), graph.as_ref()));
    assert!(std::ptr::eq(second.graph(), second_graph.as_ref()));
    assert_eq!(
        first_facts.owner_basis::<OwnerBasis>().unwrap().revision,
        10
    );
    assert_eq!(
        second_facts.owner_basis::<OwnerBasis>().unwrap().revision,
        20
    );

    document
        .publish(replacement.version(), facts(Arc::clone(&replacement_graph)))
        .unwrap();
    let (_, unobserved) = weak.mutation_binding_snapshot().unwrap();
    assert!(
        unobserved
            .expect("external source even without an owner observation")
            .owner_basis::<OwnerBasis>()
            .is_none()
    );
    assert_eq!(
        replacement_facts
            .owner_basis::<OwnerBasis>()
            .unwrap()
            .revision,
        30,
    );
}

#[test]
fn binding_capture_preserves_runtime_selection_and_existing_view_lifetimes() {
    let graph = Graph::new(GraphId::from_u128(0xeda1));
    let runtime = GraphRuntime::builder(NodeCatalog::new())
        .build(graph)
        .unwrap();
    let view = runtime.attach_view(ViewSessionOptions::default()).unwrap();
    let weak = view.downgrade();
    assert!(!weak.uses_external_document());
    let (snapshot, external) = weak.mutation_binding_snapshot().unwrap();
    assert_eq!(snapshot.version(), runtime.snapshot().unwrap().version());
    assert!(external.is_none());
    view.close().unwrap();
    assert!(!weak.uses_external_document());
    assert!(matches!(
        weak.mutation_binding_snapshot(),
        Err(ViewSessionError::Closed {
            reason: ViewCloseReason::HostClosed
        }),
    ));

    let graph = Arc::new(Graph::new(GraphId::from_u128(0xeda2)));
    let document = ExternalGraphDocument::new(
        NodeCatalog::new(),
        GraphRuntimePolicy::default(),
        facts(graph).with_owner_basis(Arc::new(OwnerBasis { revision: 1 })),
    )
    .unwrap();
    let view = document.attach_view(ViewSessionOptions::default()).unwrap();
    let weak = view.downgrade();
    let source = view.source().unwrap();
    drop(document);
    assert!(weak.uses_external_document());
    assert!(matches!(
        weak.mutation_binding_snapshot(),
        Err(ViewSessionError::Closed {
            reason: ViewCloseReason::RuntimeDropped
        }),
    ));
    assert!(matches!(
        source.mutation_binding_snapshot(),
        Err(GraphRuntimeError::RuntimeUnavailable),
    ));
}
