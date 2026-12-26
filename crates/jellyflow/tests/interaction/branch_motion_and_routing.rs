use jellyflow::*;

#[test]
fn view_edge_ids_disambiguate_matching_uuids_and_input_keeps_ime_state() {
    let edge = EdgeId::from_u64(3);
    let child = NodeId::from_u64(3);
    let authored = ViewEdgeId::Authored(edge);
    let derived = ViewEdgeId::Structural(child);
    assert_ne!(authored, derived);
    assert_eq!(
        (authored.authored_edge(), authored.structural_child()),
        (Some(edge), None)
    );
    assert_eq!(
        (derived.authored_edge(), derived.structural_child()),
        (None, Some(child))
    );
    assert_eq!(
        serde_json::to_value(derived).unwrap(),
        serde_json::json!({"kind":"structural","id":child})
    );
    let key = KeySample::new(LogicalKey::Enter, ModifiersState::default());
    assert!(!key.composing && !key.repeat);
    let key = key.with_composing(true).with_repeat(true);
    assert!(key.composing && key.repeat && key.pressed);
}

#[test]
fn fork_spines_share_only_the_parent_stem_in_each_orientation() {
    use BranchLayoutMode::*;
    use HandlePosition as H;
    let route = EdgeRoute::fork_spine();
    assert_eq!(
        serde_json::from_str::<EdgeRoute>(r#"{"kind":"fork_spine"}"#).unwrap(),
        route
    );
    assert_eq!(route.center(), None);
    assert!(route.is_valid() && !route.supports_bend_handle());
    let mode = StructuralConnectorMode::derived(route);
    assert_eq!(
        serde_json::from_value::<StructuralConnectorMode>(serde_json::to_value(mode).unwrap())
            .unwrap(),
        mode
    );
    assert_eq!(
        StructuralConnectorMode::default(),
        StructuralConnectorMode::ExplicitEdges
    );
    for (layout, direction, x, y) in [
        (Right, H::Right, 28.0, 0.0),
        (Left, H::Left, -28.0, 0.0),
        (TopDown, H::Bottom, 0.0, 28.0),
        (BottomUp, H::Top, 0.0, -28.0),
    ] {
        let axes = layout.resolve_axes(None);
        assert_eq!(axes.growth_handle, direction);
        assert_eq!(axes.incoming_handle, direction.opposite());
        assert_eq!(
            axes.sibling_axis,
            if x == 0.0 {
                BranchAxis::Horizontal
            } else {
                BranchAxis::Vertical
            }
        );
        let origin = CanvasPoint::new(15.0, 25.0);
        let junction = origin.offset(CanvasPoint::new(x, y));
        let source = EdgeEndpointPosition {
            point: origin,
            position: direction,
        };
        for sign in [-1.0, 1.0] {
            let point = origin.offset(CanvasPoint::new(5.0 * x + sign * y, 5.0 * y + sign * x));
            let target = EdgeEndpointPosition {
                point,
                position: axes.incoming_handle,
            };
            let split = fork_spine_segments(source, target, 28.0, 10.0).unwrap();
            assert_eq!(
                split.trunk_segment,
                Some(jellyflow::SharedTrunkPart::ForkStemAndSpine {
                    stem: Some((origin, junction)),
                    junction,
                    spine_end: None
                })
            );
            assert_eq!(split.branch_path.commands[0], PathCommand::MoveTo(junction));
            assert!(
                split
                    .branch_path
                    .commands
                    .iter()
                    .any(|cmd| matches!(cmd, PathCommand::CubicTo { .. }))
            );
            assert_eq!(
                split.branch_path.commands.last(),
                Some(&PathCommand::LineTo(point))
            );
            let path = resolve_edge_path(route, EdgePosition { source, target }).unwrap();
            assert_eq!(
                path,
                fork_spine_edge_path(source, target, 28.0, 10.0).unwrap()
            );
            assert_eq!(path.commands[0], PathCommand::MoveTo(origin));
            assert_eq!(path.commands[1], PathCommand::LineTo(junction));
            assert_eq!(path.commands[2..], split.branch_path.commands[1..]);
        }
    }
    assert_eq!(
        Bilateral.resolve_axes(Some(BranchSide::Left)),
        Left.resolve_axes(None)
    );
    assert_eq!(Bilateral.resolve_axes(None), Right.resolve_axes(None));
    assert_eq!(
        IndentOutline.resolve_axes(None).sibling_axis,
        BranchAxis::Vertical
    );
}

#[test]
fn fork_spine_zero_and_invalid_parameters() {
    let source = EdgeEndpointPosition {
        point: CanvasPoint::default(),
        position: HandlePosition::Right,
    };
    let target = EdgeEndpointPosition {
        point: CanvasPoint::new(90.0, 30.0),
        position: HandlePosition::Left,
    };
    let split = fork_spine_segments(source, target, 0.0, 0.0).unwrap();
    assert_eq!(split.trunk_segment, None);
    assert_eq!(split.branch_path.commands.len(), 3);
    for value in [f32::NAN, f32::INFINITY, -1.0] {
        for (spine_offset, border_radius) in [(value, 10.0), (28.0, value)] {
            let route = EdgeRoute::ForkSpine {
                spine_offset,
                border_radius,
            };
            assert!(!route.is_valid());
            assert!(fork_spine_segments(source, target, spine_offset, border_radius).is_none());
            assert!(resolve_edge_path(route, EdgePosition { source, target }).is_none());
        }
    }
    let invalid = EdgeEndpointPosition {
        point: CanvasPoint::new(f32::NAN, 0.0),
        ..source
    };
    assert!(fork_spine_segments(invalid, target, 28.0, 10.0).is_none());
    assert!(fork_spine_segments(source, invalid, 28.0, 10.0).is_none());
}

#[test]
fn spring_keeps_momentum_on_reversal_and_matches_analytic_trajectory() {
    let id = NodeId::from_u64(1);
    let mut animator = LayoutAnimator::default();
    let from = CanvasPoint::default();
    let to = CanvasPoint::new(100.0, 0.0);
    animator.animate_node(id, from, to);
    animator.advance(0.04);
    let mid = animator.visual_pos(id, to);
    let t = std::f64::consts::TAU * 0.04 / 0.20;
    assert!((f64::from(mid.x) - 100.0 * (1.0 - (1.0 + t) * (-t).exp())).abs() < 0.0001);
    animator.animate_node(id, to, from);
    assert_eq!(animator.visual_pos(id, from), mid);
    animator.advance(0.001);
    assert!(animator.visual_pos(id, from).x > mid.x);
    animator.advance(f32::MAX);
    assert!(!animator.is_active());
    assert_eq!(animator.visual_pos(id, from), from);
    let mut legacy = LayoutAnimator::new(1.0);
    legacy.animate_node(id, from, to);
    legacy.advance(0.5);
    assert_eq!(legacy.visual_pos(id, to).x, 87.5);
}

#[test]
fn small_damping_can_overshoot_positions_but_sizes_remain_monotonic() {
    let id = NodeId::from_u64(2);
    let mut animator = LayoutAnimator::default().with_curve(LayoutMotionCurve::Spring {
        response_secs: 0.2,
        damping_ratio: 0.2,
    });
    let target = CanvasSize::new(20.0, 30.0);
    let point = CanvasPoint::new(40.0, 80.0);
    let mut prev = CanvasSize::new(240.0, 2.0);
    animator.animate_size(id, prev, target);
    animator.animate_node(id, CanvasPoint::default(), point);
    let mut overshot = false;
    for _ in 0..240 {
        animator.advance(1.0 / 120.0);
        let size = animator.visual_size(id, target);
        assert!((target.width..=prev.width).contains(&size.width));
        assert!((prev.height..=target.height).contains(&size.height));
        prev = size;
        overshot |= animator.visual_pos(id, point).x > point.x;
    }
    assert!(overshot && !animator.is_active());
    assert_eq!(prev, target);
    animator.animate_size(id, CanvasSize::new(240.0, 2.0), target);
    animator.advance(0.03);
    let current = animator.visual_size(id, target);
    let closer = CanvasSize::new(current.width - 1.0, 0.5);
    animator.animate_size(id, target, closer);
    for _ in 0..10 {
        animator.advance(0.01);
        let size = animator.visual_size(id, closer);
        assert!(size.width >= closer.width && size.height >= closer.height);
    }
}

#[test]
fn motion_sources_filter_prune_reduce_and_force_settle_slow_springs() {
    let mut graph: Graph = Graph::new();
    let id = graph.add_node(Node::new("topic", CanvasPoint::default(), ()));
    let ghost = NodeId::from_u64(2);
    let mut animator = LayoutAnimator::default().with_curve(LayoutMotionCurve::Spring {
        response_secs: 1e6,
        damping_ratio: 2.5,
    });
    let from = CanvasPoint::default();
    let to = CanvasPoint::new(100.0, 0.0);
    let preview = AnimationSource::DragPreview;
    animator.animate_node(id, from, to);
    animator.animate_node_with_source(ghost, from, to, preview);
    animator.animate_size_with_source(
        id,
        CanvasSize::new(2.0, 3.0),
        CanvasSize::new(30.0, 20.0),
        preview,
    );
    assert!(animator.has_active_source(preview));
    assert_eq!(
        animator
            .visual_overrides_excluding(preview)
            .keys()
            .copied()
            .collect::<Vec<_>>(),
        [id]
    );
    animator.prune_missing(&graph);
    assert!(!animator.has_node_override(ghost));
    assert!(animator.has_active_source(preview));
    animator.cancel_source(preview);
    assert!(animator.size_overrides().is_empty());
    assert!(!animator.has_active_source(preview));
    assert!(animator.has_active_source(AnimationSource::Layout));
    animator.advance(1.0);
    assert!(animator.is_active());
    // Reapplying the same layout must not restart the settlement timeout.
    animator.animate_node(id, from, to);
    animator.advance(1.0);
    assert!(!animator.is_active());
    animator.animate_node(id, from, to);
    animator.reduce_motion = true;
    assert!(animator.advance(0.02));
    assert!(!animator.is_active());
    assert!(!animator.animate_node(id, from, to));
}

#[test]
fn subpixel_spring_preserves_positive_sizes() {
    let mut motion = LayoutAnimator::default();
    let id = NodeId::from_u64(1);
    let from = CanvasSize::new(0.25, 10.0);
    let to = CanvasSize::new(0.5, 100.0);
    assert!(motion.animate_size(id, from, to));
    assert_eq!(motion.visual_size(id, to), from);
    let mut prev = from;
    for _ in 0..121 {
        motion.advance(1.0 / 60.0);
        let size = motion.visual_size(id, to);
        assert!((prev.width..=to.width).contains(&size.width));
        assert!((prev.height..=to.height).contains(&size.height));
        prev = size;
    }
    assert_eq!(prev, to);
    assert!(!motion.is_active());
}

#[test]
fn branch_connector_route_styles_outgoing_subtree_not_incoming_edge() {
    let mut graph: Graph = Graph::new();
    let root = graph.add_node(
        Node::new("root", CanvasPoint::new(200.0, 40.0), ())
            .with_fixed_size(CanvasSize::new(120.0, 40.0)),
    );
    let reefs = graph.add_node(
        Node::new("branch", CanvasPoint::new(200.0, 160.0), ())
            .with_fixed_size(CanvasSize::new(100.0, 36.0))
            .with_branch_parent(root, 0)
            .with_branch_connector(BranchConnectorStyle::new().with_route(EdgeRoute::fork_spine())),
    );
    let coral = graph.add_node(
        Node::new("leaf", CanvasPoint::new(120.0, 280.0), ())
            .with_fixed_size(CanvasSize::new(90.0, 32.0))
            .with_branch_parent(reefs, 0),
    );
    let mut profile = CanvasProfile::mindmap_derived();
    profile.drop.orientation = BranchLayoutMode::TopDown;
    let mut engine = CanvasEngine::new(profile);
    engine.sync(&graph);
    let root_to_reefs = engine.view().structural_route(reefs).unwrap();
    let reefs_to_coral = engine.view().structural_route(coral).unwrap();
    assert!(
        root_to_reefs.trunk_segment.is_none(),
        "branch_connector.route on Reefs must not turn Root -> Reefs into a ForkSpine"
    );
    assert!(
        reefs_to_coral.trunk_segment.is_some(),
        "branch_connector.route on Reefs must apply to Reefs's outgoing children"
    );
}

#[test]
fn radial_layout_suppresses_underlines_and_fork_spines() {
    let mut graph: Graph = Graph::new();
    let root = graph.add_node(
        Node::new("root", CanvasPoint::new(300.0, 300.0), ())
            .with_fixed_size(CanvasSize::new(120.0, 44.0)),
    );
    let top_branch = graph.add_node(
        Node::new("branch", CanvasPoint::new(310.0, 120.0), ())
            .with_fixed_size(CanvasSize::new(100.0, 36.0))
            .with_branch_parent(root, 0)
            .with_branch_connector(BranchConnectorStyle::new().with_route(EdgeRoute::fork_spine())),
    );
    let leaf = graph.add_node(
        Node::new("leaf", CanvasPoint::new(320.0, 20.0), ())
            .with_fixed_size(CanvasSize::new(90.0, 32.0))
            .with_branch_parent(top_branch, 0),
    );
    let mut profile = CanvasProfile::mindmap_derived();
    profile.scene.structural_connectors = StructuralConnectorMode::derived_with_attachment(
        EdgeRoute::mindmap_branch(),
        BranchAttachment::bottom_underline(1),
    );
    profile.drop.orientation = BranchLayoutMode::Radial;
    let mut engine = CanvasEngine::new(profile);
    engine.sync(&graph);
    assert!(!engine.view().has_structural_underline(top_branch));
    assert!(!engine.view().has_structural_underline(leaf));
    let route = engine.view().structural_route(leaf).unwrap();
    assert!(route.trunk_segment.is_none());
    assert_eq!(route.endpoints.source.position, HandlePosition::Top);
    assert_eq!(route.endpoints.target.position, HandlePosition::Bottom);
}

#[test]
fn indent_outline_routes_clean_vertical_rail_from_bottom_to_child_left() {
    let mut graph: Graph = Graph::new();
    let root = graph.add_node(
        Node::new("root", CanvasPoint::new(100.0, 40.0), ())
            .with_fixed_size(CanvasSize::new(160.0, 40.0)),
    );
    let child = graph.add_node(
        Node::new("child", CanvasPoint::new(136.0, 110.0), ())
            .with_fixed_size(CanvasSize::new(120.0, 32.0))
            .with_branch_parent(root, 0),
    );
    let mut profile = CanvasProfile::mindmap_derived();
    profile.drop.orientation = BranchLayoutMode::IndentOutline;
    let mut engine = CanvasEngine::new(profile);
    engine.sync(&graph);
    let route = engine.view().structural_route(child).unwrap();
    assert_eq!(route.endpoints.source.position, HandlePosition::Bottom);
    assert_eq!(route.endpoints.target.position, HandlePosition::Left);
    assert!(
        route.endpoints.source.point.x > 100.0 && route.endpoints.source.point.x < 136.0,
        "rail_x should sit inside the indent gutter between parent.left and child.left, got {}",
        route.endpoints.source.point.x
    );
    assert_eq!(route.endpoints.source.point.y, 80.0);
    assert_eq!(route.endpoints.target.point.x, 136.0);
}

#[test]
fn bezier_and_arc_routes_pass_directly_through_custom_bend_center() {
    let endpoints = EdgePosition {
        source: EdgeEndpointPosition {
            point: CanvasPoint::new(100.0, 200.0),
            position: HandlePosition::Right,
        },
        target: EdgeEndpointPosition {
            point: CanvasPoint::new(360.0, 200.0),
            position: HandlePosition::Left,
        },
    };
    let dragged_mid = CanvasPoint::new(230.0, 95.0);
    for route in [
        EdgeRoute::reference_link().with_center(Some(dragged_mid)),
        EdgeRoute::arc(0.22).with_center(Some(dragged_mid)),
    ] {
        assert!(route.supports_bend_handle());
        assert_eq!(route.center(), Some(dragged_mid));
        let path = resolve_edge_path(route, endpoints).unwrap();
        assert!((path.label.point.x - dragged_mid.x).abs() < 1e-3);
        assert!((path.label.point.y - dragged_mid.y).abs() < 1e-3);
        let PathCommand::CubicTo {
            control1,
            control2,
            to,
        } = path.commands[1]
        else {
            panic!("expected cubic curve");
        };
        let b_half = CanvasPoint::new(
            0.125 * endpoints.source.point.x
                + 0.375 * control1.x
                + 0.375 * control2.x
                + 0.125 * to.x,
            0.125 * endpoints.source.point.y
                + 0.375 * control1.y
                + 0.375 * control2.y
                + 0.125 * to.y,
        );
        assert!(
            (b_half.x - dragged_mid.x).abs() < 1e-3 && (b_half.y - dragged_mid.y).abs() < 1e-3,
            "curve B(0.5) = {b_half:?} must match dragged center {dragged_mid:?}"
        );
    }
}
