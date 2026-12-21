use super::*;

fn topology() -> (Graph, [NodeId; 6]) {
    let mut graph = Graph::with_id(GraphId::from_u64(99));
    let root = graph.add_node(card(1, 10.0, 10.0));
    let branch = graph.add_node(card(2, 140.0, 10.0).with_branch_parent(root, 0));
    let leaf = graph.add_node(card(3, 270.0, 10.0).with_branch_parent(branch, 0));
    let container = graph.add_node(
        card(4, 140.0, 140.0)
            .with_is_container(true)
            .with_branch_parent(root, 1),
    );
    let member = graph.add_node(
        card(5, 270.0, 140.0)
            .with_container(container)
            .with_branch_parent(container, 0),
    );
    let other = graph.add_node(card(6, 550.0, 10.0));
    (graph, [root, branch, leaf, container, member, other])
}

fn folded_engine(
    store: &GraphStore,
    [root, branch, _, container, _, other]: [NodeId; 6],
) -> CanvasEngine {
    let mut engine = CanvasEngine::new(CanvasProfile::mindmap_derived());
    assert!(engine.set_focus_root(store, Some(root)));
    assert!(engine.set_view_collapsed_with_animation(store, branch, Some(true), false));
    assert!(engine.set_view_container_collapsed_with_animation(
        store,
        container,
        Some(true),
        false
    ));
    assert!(engine.set_view_node_hidden(store, other, true));
    engine
}

fn assert_views_match(warm: &CanvasView, cold: &CanvasView, store: &GraphStore, ids: [NodeId; 6]) {
    assert_eq!(warm.save_state(), cold.save_state());
    for id in ids {
        assert_eq!(
            warm.is_node_effectively_visible(id),
            cold.is_node_effectively_visible(id),
            "{id}"
        );
        assert_eq!(
            warm.visible_endpoint_or_proxy(id),
            cold.visible_endpoint_or_proxy(id)
        );
        assert_eq!(warm.node_rect(store, id), cold.node_rect(store, id));
        assert_eq!(warm.structural_route(id), cold.structural_route(id));
    }
}

#[test]
fn override_mutators_are_safe_before_the_first_sync_of_a_reset_profile() {
    let (graph, ids @ [root, branch, _, container, member, _]) = topology();
    let store = GraphStore::new(graph);
    let mut base = folded_engine(&store, ids);
    base.drain_pending_events();
    let profile = *base.profile();
    for operation in [
        "branch",
        "toggle",
        "focus",
        "container",
        "hide",
        "unhide",
        "header",
    ] {
        let mut warm = base.clone();
        let mut cold = base.clone();
        cold.reset_profile_preserving_view(profile);
        assert_eq!(cold.view().focus_root(), Some(root));
        assert!(!cold.view().is_node_effectively_visible(root));
        let apply = |engine: &mut CanvasEngine| match operation {
            "branch" => engine.set_view_collapsed_with_animation(&store, branch, None, false),
            "toggle" => engine.toggle_view_collapsed_with_animation(&store, branch, false),
            "focus" => engine.set_focus_root(&store, None),
            "container" => {
                engine.set_view_container_collapsed_with_animation(&store, container, None, false)
            }
            "hide" => engine.set_view_hidden_nodes(&store, [member]),
            "unhide" => engine.clear_view_hidden_nodes(&store),
            "header" => engine.set_collapsed_container_size(
                &store,
                container,
                Some(CanvasSize::new(80.0, 22.0)),
            ),
            _ => unreachable!(),
        };
        assert!(apply(&mut warm), "{operation}");
        assert!(apply(&mut cold), "{operation}");
        assert_views_match(warm.view(), cold.view(), &store, ids);
        assert_eq!(warm.drain_pending_events(), cold.drain_pending_events());
    }
    for operation in [
        "clear_branch",
        "set_branch",
        "toggle_branch",
        "focus",
        "clear_container",
        "toggle_container",
        "hide",
    ] {
        let mut reset = base.clone();
        reset.reset_profile_preserving_view(profile);
        let mut cold = reset.view().clone();
        let mut warm = base.view().clone();
        let apply = |view: &mut CanvasView| match operation {
            "clear_branch" => view.clear_view_fold_overrides(&store),
            "set_branch" => view.set_view_collapsed(&store, branch, Some(false)),
            "toggle_branch" => view.toggle_view_collapsed(&store, branch),
            "focus" => view.set_focus_root(&store, None),
            "clear_container" => view.clear_view_container_fold_overrides(&store),
            "toggle_container" => view.toggle_view_container_collapsed(&store, container),
            "hide" => view.set_view_node_hidden(&store, member, true),
            _ => unreachable!(),
        };
        assert!(apply(&mut warm), "{operation}");
        assert!(apply(&mut cold), "{operation}");
        assert_views_match(&warm, &cold, &store, ids);
    }
}

#[test]
fn cold_view_prunes_a_deleted_focus_root_and_missing_fold_owners() {
    let (graph, ids @ [root, branch, ..]) = topology();
    let mut store = GraphStore::new(graph);
    let mut engine = folded_engine(&store, ids);
    engine.reset_profile_preserving_view(*engine.profile());
    store.delete([root, branch], []);
    let mut cold = engine.view().clone();
    assert!(!cold.clear_view_fold_overrides(&store));
    assert_eq!(cold.focus_root(), None);
    assert!(!cold.save_state().fold_overrides.contains_key(&branch));
}

#[test]
fn view_state_round_trips_container_folds_and_hidden_nodes_with_document_scoping() {
    let (graph, ids @ [_, _, _, container, member, other]) = topology();
    let store = GraphStore::new(graph);
    let mut engine = folded_engine(&store, ids);
    engine.set_focus_root(&store, None);
    let mut state = engine.view().save_state();
    let missing = NodeId::from_u64(1234);
    assert_eq!(state.container_fold_overrides.get(&container), Some(&true));
    assert!(state.view_hidden_nodes.contains(&other));
    state.container_fold_overrides.insert(missing, false);
    state.view_hidden_nodes.insert(missing);
    let state: ViewState = serde_json::from_str(&serde_json::to_string(&state).unwrap()).unwrap();

    let mut view = CanvasView::new();
    view.restore_state(state.clone(), &store);
    assert_eq!(view.save_state(), engine.view().save_state());
    assert!(view.is_container_collapsed(container));
    assert!(!view.is_node_effectively_visible(member));
    assert!(!view.is_node_effectively_visible(other));

    let mut foreign = store.graph().clone();
    foreign.id = GraphId::from_u64(200);
    view.set_view_container_collapsed(&foreign, container, Some(true));
    view.set_view_node_hidden(&foreign, other, true);
    view.restore_state(state, &foreign);
    assert!(view.save_state().container_fold_overrides.is_empty());
    assert!(view.save_state().view_hidden_nodes.is_empty());
    assert!(view.is_node_effectively_visible(member));
    assert!(view.is_node_effectively_visible(other));
}
