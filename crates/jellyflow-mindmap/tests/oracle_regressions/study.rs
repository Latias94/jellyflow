use super::*;

#[test]
fn palette_tracks_reloads_reorders_and_unversioned_transactions() {
    fn traits<T: Send + Sync + Clone + std::fmt::Debug>() {}
    traits::<BranchPaletteCache>();
    let mut g = graph([
        card(1, 0, Auto),
        card(2, 1, Left),
        card(3, 1, Right),
        card(4, 1, Right),
        card(5, 0, Auto).with_branch_summary(BranchSummary::new(id(1), [id(4), id(3)])),
        card(6, 0, Auto),
        card(7, 6, Right),
    ]);
    let first = GraphStore::new(g.clone());
    let mut cache = BranchPaletteCache::default();
    assert_eq!(cache.index(&first, id(5)), Some(1));
    assert_eq!(cache.index(&first, id(7)), Some(0));
    assert_eq!(cache.index(&first, id(1)), None);
    g.nodes.get_mut(&id(2)).unwrap().sibling_order = 50;
    let mut second = GraphStore::new(g);
    assert_eq!(first.source_id(), second.source_id());
    assert_eq!(first.revisions().topology, second.revisions().topology);
    assert_ne!(first.document_key(), second.document_key());
    assert_eq!(cache.index(&second, id(5)), Some(0));
    assert_eq!(cache.index(&second, id(2)), Some(2));
    second
        .transaction(|tx| {
            tx.reorder_siblings(Some(id(1)), vec![id(2), id(3), id(4)])?;
            assert_eq!(cache.index(&tx.as_source(), id(5)), Some(1));
            Ok(())
        })
        .unwrap();
    assert_eq!(cache.index(&second, id(2)), Some(0));
    assert_eq!(cache.index(&second, id(5)), Some(1));
}

#[test]
fn card_styles_respect_attachments_summaries_and_container_membership() {
    let theme = MindmapTheme::structured_study();
    let mut cache = BranchPaletteCache::default();
    let attachment = |a| BranchConnectorStyle::new().with_attachment(a);
    let g = graph([
        card(1, 0, Auto).with_branch_connector(attachment(BranchAttachment::bottom_underline(2))),
        card(2, 1, Right),
        card(3, 2, Right),
        card(4, 2, Right).with_branch_connector(attachment(BranchAttachment::SideCenter)),
        card(5, 0, Auto).with_is_container(true),
        card(6, 0, Auto).with_container(id(5)),
        card(7, 1, Right),
        card(8, 0, Auto)
            .with_branch_summary(BranchSummary::new(id(1), [id(7)]))
            .with_branch_connector(attachment(BranchAttachment::bottom_underline(1))),
        card(9, 8, Right),
    ]);
    let mut style = |n| theme.resolve_node_style_for_node(&g, &mut cache, id(n));
    assert_eq!(style(2), (theme.resolve_node_style(1, Some(0)), None));
    let (line, stroke) = style(3);
    assert_eq!(stroke, None);
    assert!(line.underlined);
    assert_eq!(line.shape, NodeShape::Underline);
    assert_eq!(
        (
            line.fill.a,
            line.border.a,
            line.border_width_px,
            line.radius_px
        ),
        (0, 0, 0., 0.)
    );
    assert_eq!(style(4), (theme.resolve_node_style(2, Some(0)), None));
    assert_eq!(style(6), (theme.resolve_node_style(2, None), None));
    assert_eq!(
        style(8),
        (theme.resolve_summary_style(1, Some(1)).node, None)
    );
    let organic = MindmapTheme::organic_underline_light();
    let expected = organic.resolve_summary_style(1, Some(1));
    assert_eq!(
        organic.resolve_node_style_for_node(&g, &mut cache, id(8)),
        (expected.node, Some(expected.stroke_width_px))
    );
    assert_eq!(
        organic.resolve_node_style_for_node(&g, &mut cache, id(9)).0,
        organic.resolve_node_style(2, Some(1))
    );
}

#[test]
fn connector_cycles_from_inherited_route_and_both_walks_stop_on_cycles() {
    assert_eq!(
        MindmapTheme::organic_trunk_rainbow().skeleton.branch.route,
        EdgeRoute::organic_trunk()
    );
    let theme = MindmapTheme::structured_study();
    let underline = BranchConnectorStyle::new()
        .with_route(EdgeRoute::mindmap_branch())
        .with_attachment(BranchAttachment::bottom_underline(1));
    let fork = BranchConnectorStyle::new()
        .with_route(EdgeRoute::fork_spine())
        .with_attachment(BranchAttachment::SideCenter);
    let mut g = graph([card(1, 0, Auto), card(2, 1, Right), card(3, 2, Right)]);
    let organic = BranchConnectorStyle::new()
        .with_route(EdgeRoute::organic_trunk())
        .with_attachment(BranchAttachment::SideCenter);
    for (inherited, first, second) in [(None, underline, fork), (Some(underline), fork, underline)]
    {
        g.nodes.get_mut(&id(1)).unwrap().branch_connector = inherited;
        for (current, next) in [
            (None, Some(first)),
            (Some(first), Some(second)),
            (Some(second), Some(organic)),
            (Some(organic), None),
        ] {
            g.nodes.get_mut(&id(3)).unwrap().branch_connector = current;
            assert_eq!(theme.cycle_branch_connector_style(&g, id(3)), next);
        }
    }
    assert_eq!(theme.cycle_branch_connector_style(&g, id(99)), None);
    g.nodes.get_mut(&id(2)).unwrap().branch_parent = Some(id(3));
    g.nodes.get_mut(&id(3)).unwrap().branch_connector = None;
    assert_eq!(
        theme.cycle_branch_connector_style(&g, id(3)),
        Some(underline)
    );
    assert_eq!(
        theme
            .resolve_node_style_for_node(&g, &mut BranchPaletteCache::default(), id(3))
            .0,
        theme.resolve_node_style(2, None)
    );
}

#[test]
fn summary_selection_rejects_invalid_targets_and_orders_ties() {
    let mut hidden = card(8, 1, Right);
    hidden.hidden = true;
    let g = graph([
        card(1, 0, Auto),
        card(2, 1, Right).with_sibling_order(30),
        card(3, 1, Right),
        card(4, 1, Right)
            .with_sibling_order(-1)
            .with_container(id(5))
            .with_extent(NodeExtent::Container),
        card(5, 1, Right).with_is_container(true),
        card(6, 2, Right),
        card(7, 0, Auto).with_branch_summary(BranchSummary::new(id(1), [id(2)])),
        hidden,
        card(9, 99, Right),
    ]);
    for ids in [
        vec![],
        vec![1],
        vec![2, 6],
        vec![5],
        vec![7],
        vec![8],
        vec![9],
        vec![2, 99],
    ] {
        assert!(
            Cmd::add_summary_from_selection(&g, ids.iter().copied().map(id)).is_none(),
            "{ids:?}"
        );
    }
    let ids = [3, 2, 4, 3, 2].map(id);
    assert_eq!(
        Cmd::add_summary_from_selection_with_spec(&g, ids, spec(10)),
        Some(Cmd::AddSummary {
            parent: id(1),
            targets: vec![id(4), id(2), id(3)],
            node: spec(10),
        })
    );
    let Some(Cmd::AddSummary {
        parent,
        targets,
        node,
    }) = Cmd::add_summary_from_selection(&g, [id(2)])
    else {
        panic!()
    };
    assert_eq!((parent, targets), (id(1), vec![id(2)]));
    assert!(g.node(node.id).is_none());
    assert_eq!(node.size_hint, MindmapPolicy::default().default_card_size);
}

#[test]
fn root_insert_walks_measured_intervals_in_both_directions_on_either_axis() {
    for horizontal in [false, true] {
        let point = |cross, along| {
            if horizontal {
                CanvasPoint::new(along, cross)
            } else {
                CanvasPoint::new(cross, along)
            }
        };
        let mut g = graph([]);
        for (i, offset) in [
            (1, 105.),
            (2, 130.),
            (3, 75.),
            (4, 50.),
            (5, 155.),
            (6, 155.),
        ] {
            let mut node = card(i, 0, Auto).with_sizing(NodeSizing::default());
            node.pos = point(if i == 6 { 50. } else { 10. }, offset);
            node.hidden = i == 5;
            g.add_node(node);
        }
        let size = CanvasSize::new(20., 20.);
        let geometry = LayoutGeometry::default()
            .with_node_sizes(g.nodes.keys().map(|&id| (id, size)).collect());
        let position = |preview: DropPreview| {
            root_drop_position(&g, &preview, &geometry, CanvasSize::new(70., 70.), size, 5.)
        };
        let preview = |target, parent| {
            DropPreview::new(
                DropIntent::InsertSibling {
                    side: None,
                    parent,
                    before_node: Some(id(3)),
                    after_node: Some(id(1)),
                    sibling_order: 0,
                    indicator_start: point(10., 100.),
                    indicator_end: point(30., 100.),
                },
                target,
                None,
            )
        };
        assert_eq!(position(preview(Some(id(1)), None)), Some(point(10., 25.)));
        assert_eq!(position(preview(None, None)), Some(point(10., 25.)));
        assert_eq!(position(preview(Some(id(3)), None)), Some(point(10., 155.)));
        assert_eq!(position(preview(Some(id(1)), Some(id(2)))), None);
        assert_eq!(position(DropPreview::canvas(CanvasPoint::default())), None);
    }
}
