//! Host recipes for framing, scheduling and localized output.
use super::v017_blackbox_host::ControlledHostDoc;
use jellyflow::*;
use std::cell::Cell;

const SIZE: ViewSize = ViewSize::new(800., 600.);
fn topic(x: f32) -> Node {
    Node::new("topic", CanvasPoint::new(x, 100.), ()).with_sizing(NodeSizing::fixed(100., 60.))
}

#[test]
fn focus_inside_a_folded_frame_then_fit_one_generation() {
    let mut graph = Graph::new();
    let group = graph.add_node(
        topic(900.)
            .with_is_container(true)
            .with_container_collapsed(true),
    );
    let root = graph.add_node(topic(950.).with_container(group));
    let child = graph.add_node(
        topic(1200.)
            .with_branch_parent(root, 0)
            .with_container(group),
    );
    let leaf = graph.add_node(topic(3100.).with_branch_parent(child, 0));
    let doc = ControlledHostDoc::new(graph);
    let mut canvas = CanvasEngine::default();
    canvas.set_minimap_override(Some(None), None);
    let mount = canvas.begin_frame(&doc, SIZE);
    canvas.finish_frame(&doc, mount, []);
    assert!(canvas.zoom_at(SIZE, ViewPoint::default(), 0.58, None));
    let anchor = ViewportAnchor::new(0.22, 0.5);
    let options = FocusOptions::default()
        .with_viewport_anchor(anchor)
        .with_select(true)
        .with_transition(ViewportTransition::SPRING);
    let effects = canvas.focus_node_with(&doc, root, options);
    assert!(effects.needs_visual_frame && canvas.is_camera_active());
    assert!(!canvas.is_viewport_settling());
    canvas.settle_animations();
    assert!(!canvas.view().is_container_collapsed(group));
    assert!(doc.node(group).unwrap().container_collapsed);
    assert_eq!(canvas.viewport().zoom, 0.58);
    let center = canvas.presented_rect(&doc, root).unwrap().center().unwrap();
    let point = canvas.viewport().screen_point_for_canvas(center).unwrap();
    assert!(point.distance_to(ViewPoint::new(176., 300.)) < 0.01);
    let target = RevealTarget::BranchSubtree {
        root,
        max_depth: Some(1),
    };
    let plan = canvas
        .plan_reveal(&doc, target, SIZE, RevealOptions::default())
        .unwrap();
    assert!(plan.target_viewport.zoom > 0.);
    canvas.set_safe_insets(ViewInsets::all(20.));
    canvas.fit_subtree(&doc, root, Some(1), None, Some(ViewportTransition::SPRING));
    canvas.settle_animations();
    let safe = canvas.safe_canvas_rect(SIZE).unwrap();
    assert!(safe.size.width < canvas.visible_canvas_rect(SIZE).unwrap().size.width);
    assert!(safe.intersects(canvas.presented_rect(&doc, child).unwrap()));
    assert!(!safe.intersects(canvas.presented_rect(&doc, leaf).unwrap()));
    canvas.select_all(&doc);
    assert_eq!(canvas.view().selection().nodes.len(), 4);
    canvas.select_subtree(&doc, root);
    assert_eq!(canvas.view().selection().nodes.len(), 3);
    canvas.select_container_members(&doc, group);
    assert_eq!(canvas.view().selection().nodes.len(), 2);
    canvas.set_view_collapsed_to_depth(&doc, 0, false);
    assert!(canvas.view().is_collapsed(root));
    canvas.expand_all_view_folds(&doc, false);
    assert!(canvas.view().is_node_effectively_visible(leaf));
    canvas.clear_view_fold_overrides(&doc, false);
    assert!(canvas.view().is_container_collapsed(group));
}

#[test]
fn schedule_only_active_channels_and_cancel_capture_explicitly() {
    let mut graph = Graph::new();
    let a = graph.add_node(topic(40.));
    let b = graph.add_node(topic(260.));
    let mut doc = ControlledHostDoc::new(graph);
    let mut canvas = CanvasEngine::default();
    let mount = canvas.begin_frame(&doc, SIZE);
    canvas.finish_frame(&doc, mount, []);
    let down = PointerSample::new(
        ViewPoint::new(80., 120.),
        PointerButton::Left,
        ModifiersState::default(),
        SIZE,
        1.,
        1,
    );
    canvas.dispatch(
        &mut doc,
        CanvasInput::PointerDown(down),
        InputContext::default(),
    );
    assert!(canvas.has_active_gesture());
    canvas.cancel_active_gesture();
    assert!(!canvas.has_active_gesture());
    canvas.set_view_layout_overrides(a, [(a, CanvasPoint::new(120., 150.))], true);
    assert!(canvas.is_layout_transition_active() && !canvas.is_drag_preview_animating());
    canvas.settle_animations();
    canvas.set_drag_preview_overrides([(b, CanvasPoint::new(390., 130.))], true);
    assert!(!canvas.is_layout_transition_active() && canvas.is_drag_preview_animating());
    canvas.settle_animations();
    let mount = canvas.begin_frame(&doc, ViewSize::new(720., 600.));
    canvas.finish_frame(&doc, mount, []);
    assert!(!canvas.is_camera_active() && canvas.is_viewport_settling());
    for (host, system) in [(true, false), (true, true), (false, true), (false, false)] {
        canvas.set_host_reduce_motion(host);
        canvas.set_reduce_motion(system);
        assert_eq!(canvas.host_reduce_motion(), host);
        assert_eq!(canvas.system_reduce_motion(), system);
        assert_eq!(canvas.is_motion_disabled(), host || system);
    }
}

#[test]
fn deliver_a_storage_receipt_to_each_pane_before_refreshing_widgets() {
    let mut rows = Graph::new();
    let node = rows.add_node(topic(40.));
    let mut doc = ControlledHostDoc::new(rows);
    let mut panes = [CanvasEngine::default(), CanvasEngine::default()];
    for pane in &mut panes {
        pane.sync(&doc);
    }
    panes[0].select_node(&doc, Some(node));

    // Save the stamp at read time, before handing the edit to the storage layer.
    let destination = CanvasPoint::new(240., 130.);
    let batch = ChangeBatch::new(vec![GraphChange::MoveNodes(vec![(node, destination)])])
        .with_geometry_stamp(DocumentStamp::of(&doc));
    let ApplyOutcome::Applied(receipt) = doc.apply_change_batch(&batch) else {
        panic!("expected one storage transaction");
    };
    for pane in &mut panes {
        assert!(!pane.is_spatially_synced_with(&doc));
        let effects = pane.sync_remote_receipt(&doc, &receipt);
        assert!(effects.redraw && pane.is_spatially_synced_with(&doc));
        assert_eq!(pane.presented_rect(&doc, node).unwrap().origin, destination);
    }
    assert!(panes[0].view().selection().nodes.contains(&node));
    assert!(panes[1].view().selection().nodes.is_empty());
    assert!(matches!(
        batch.validate(&doc),
        Err(CommitError::StaleRevision { .. })
    ));
}

struct Chinese;
impl CanvasA11yFormatter for Chinese {
    fn format(&self, element: CanvasA11yElement<'_>) -> String {
        use CanvasA11yElement::*;
        match element {
            Canvas { total_nodes, .. } => format!("画布，共{total_nodes}个节点"),
            Node { title, .. } => format!("节点{}", title.unwrap_or("未命名")),
            Selection { selection, .. } => format!("已选{}项", selection.nodes.len()),
            MiniMap { visible_nodes, .. } => format!("缩略图，可见{visible_nodes}项"),
            Connection {
                source_title,
                target_title,
                ..
            } => format!(
                "从{}到{}",
                source_title.unwrap_or_default(),
                target_title.unwrap_or_default()
            ),
            Port { label, .. } => format!("端口{}", label.unwrap_or_default()),
            SummaryBracket(item) => format!("概要{}", item.summary_node),
            OffscreenIndicator(item) => format!("屏幕外{}项", item.count),
            _ => default_a11y_label(element),
        }
    }
}

#[test]
fn use_the_same_titles_for_assistive_technology_and_vector_export() {
    let mut graph: Graph = Graph::new();
    let root = graph.add_node(topic(60.));
    let child = graph.add_node(topic(380.).with_branch_parent(root, 0));
    let port = graph.add_port(Port::new(root, "out", PortDirection::Out));
    let mut canvas = CanvasEngine::default();
    canvas.select_node(&graph, Some(root));
    let mount = canvas.begin_frame(&graph, SIZE);
    let item = mount
        .foreground_nodes
        .iter()
        .find(|item| item.id == root)
        .unwrap();
    let labels: &dyn CanvasA11yFormatter = &Chinese;
    use CanvasA11yElement as E;
    assert_eq!(
        labels.format(E::Canvas {
            total_nodes: 2,
            selected_nodes: 1,
            total_edges: 0,
            zoom: 1.
        }),
        "画布，共2个节点"
    );
    assert_eq!(
        labels.format(E::Node {
            item,
            title: Some("主题"),
            kind_label: None
        }),
        "节点主题"
    );
    assert_eq!(
        labels.format(E::Selection {
            selection: canvas.view().selection(),
            focused_title: None
        }),
        "已选1项"
    );
    assert_eq!(
        labels.format(E::MiniMap {
            visible_nodes: 2,
            total_nodes: 2,
            zoom: 1.
        }),
        "缩略图，可见2项"
    );
    assert_eq!(
        labels.format(E::Connection {
            structural: true,
            source: root,
            target: child,
            source_title: Some("主题"),
            target_title: Some("分支"),
            selected: false
        }),
        "从主题到分支"
    );
    assert_eq!(
        labels.format(E::Port {
            side: None,
            port,
            label: Some("输出"),
            enabled: true
        }),
        "端口输出"
    );
    canvas.finish_frame(&graph, mount, []);
    let measured = Cell::new(false);
    let measure: &SvgTextMeasurer<'_> = &|text, size| {
        measured.set(true);
        text.chars().count() as f32 * size
    };
    let title = |id, _: &NodeFacts<'_>| String::from(if id == root { "主题" } else { "分支" });
    let callbacks = SvgExportCallbacks::new()
        .with_measure_text(measure)
        .with_node_label(&title);
    let options = SvgExportOptions::default()
        .with_lang("zh-CN")
        .with_direction(SvgTextDirection::Ltr);
    let svg = export_svg_with(&graph, canvas.view(), &options, &callbacks);
    assert!(measured.get());
    for token in ["主题", "分支", r#"lang="zh-CN""#, r#"direction="ltr""#] {
        assert!(svg.contains(token), "{svg}");
    }
}
