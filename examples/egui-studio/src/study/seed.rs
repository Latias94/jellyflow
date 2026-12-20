use super::*;
pub(super) fn build_seed_study_store() -> StudyStore {
    let mut graph = StudyGraph::new();

    let add_card = |g: &mut StudyGraph,
                    parent: Option<NodeId>,
                    side: BranchSide,
                    order: i64,
                    width: f32,
                    _est_h: f32,
                    card: StudyCard|
     -> NodeId {
        let mut n = Node::new("card", CanvasPoint::default(), card)
            .with_sizing(NodeSizing::fixed_width(width));
        n.branch_parent = parent;
        n.branch_side = side;
        n.sibling_order = order;
        g.add_node(n)
    };

    let root = add_card(
        &mut graph,
        None,
        BranchSide::Right,
        0,
        240.0,
        104.0,
        StudyCard {
            title: "Spatial Knowledge Engine".to_owned(),
            citation: "v0.7".to_owned(),
            excerpt: "Tri-axis mindmap + spatial frames + renderer-agnostic zero-lag canvas."
                .to_owned(),
            tags: vec!["Core".to_owned()],
            accent: StudyAccent::Indigo,
            is_frame: false,
            attachments: Vec::new(),
        },
    );

    let left_branch = add_card(
        &mut graph,
        Some(root),
        BranchSide::Left,
        0,
        235.0,
        106.0,
        StudyCard {
            title: "Tri-Axis Topology".to_owned(),
            citation: "ADR-0001".to_owned(),
            excerpt:
                "Ordered branches, spatial containers, and reference cross-links stay orthogonal."
                    .to_owned(),
            tags: vec!["Topology".to_owned()],
            accent: StudyAccent::Cyan,
            is_frame: false,
            attachments: Vec::new(),
        },
    );

    let _l1 = add_card(
        &mut graph,
        Some(left_branch),
        BranchSide::Left,
        0,
        245.0,
        118.0,
        StudyCard {
            title: "Drop-Zone Arbitration".to_owned(),
            citation: "p. 4".to_owned(),
            excerpt:
                "Edge bands insert siblings, outer flanks attach children, centers merge cards."
                    .to_owned(),
            tags: vec!["DnD".to_owned(), "UX".to_owned()],
            accent: StudyAccent::Cyan,
            is_frame: false,
            attachments: Vec::new(),
        },
    );
    let l2 = add_card(
        &mut graph,
        Some(left_branch),
        BranchSide::Left,
        1,
        245.0,
        118.0,
        StudyCard {
            title: "Card Synthesis & Undo".to_owned(),
            citation: "p. 5".to_owned(),
            excerpt: "Atomic delta transactions keep multi-card edits reversible in one Undo step."
                .to_owned(),
            tags: vec!["Undo".to_owned()],
            accent: StudyAccent::Amber,
            is_frame: false,
            attachments: Vec::new(),
        },
    );

    let right_top = add_card(
        &mut graph,
        Some(root),
        BranchSide::Right,
        1,
        235.0,
        106.0,
        StudyCard {
            title: "FlexTree & Semantic LOD".to_owned(),
            citation: "ADR-0002".to_owned(),
            excerpt: "O(N) contour-threaded variable-height packing + 3-tier LOD protection."
                .to_owned(),
            tags: vec!["Layout".to_owned(), "LOD".to_owned()],
            accent: StudyAccent::Emerald,
            is_frame: false,
            attachments: Vec::new(),
        },
    );
    let _r1 = add_card(
        &mut graph,
        Some(right_top),
        BranchSide::Right,
        0,
        245.0,
        116.0,
        StudyCard {
            title: "Non-Layered FlexTree".to_owned(),
            citation: "p. 8".to_owned(),
            excerpt: "Packs compact pills beside tall excerpts in linear O(N) time with anchor stability."
                .to_owned(),
            tags: vec!["FlexTree".to_owned()],
            accent: StudyAccent::Emerald,
            is_frame: false,
            attachments: Vec::new(),
        },
    );
    let r2 = add_card(
        &mut graph,
        Some(right_top),
        BranchSide::Right,
        1,
        245.0,
        118.0,
        StudyCard {
            title: "Two-Phase Same-Frame".to_owned(),
            citation: "p. 9".to_owned(),
            excerpt:
                "Flushing card & port bounds before Phase B routes wires with zero 1-frame lag."
                    .to_owned(),
            tags: vec!["ZeroLag".to_owned()],
            accent: StudyAccent::Violet,
            is_frame: false,
            attachments: Vec::new(),
        },
    );

    let right_bot = add_card(
        &mut graph,
        Some(root),
        BranchSide::Right,
        2,
        235.0,
        106.0,
        StudyCard {
            title: "Fold, Hoist & Cross-Links".to_owned(),
            citation: "ADR-0003".to_owned(),
            excerpt: "View-local fold + focus hoist proxy cross-links onto collapsed ancestors."
                .to_owned(),
            tags: vec!["Fold".to_owned()],
            accent: StudyAccent::Rose,
            is_frame: false,
            attachments: Vec::new(),
        },
    );
    let r3 = add_card(
        &mut graph,
        Some(right_bot),
        BranchSide::Right,
        0,
        245.0,
        118.0,
        StudyCard {
            title: "Proxied Collapse Edges".to_owned(),
            citation: "p. 12".to_owned(),
            excerpt: "Fold the parent branch to watch the violet cross-link reroute live."
                .to_owned(),
            tags: vec!["Fold".to_owned(), "Proxy".to_owned()],
            accent: StudyAccent::Rose,
            is_frame: false,
            attachments: Vec::new(),
        },
    );

    // Keep the frame above the root and clear of the first right-facing rank.
    let frame_pos = CanvasPoint::new(-216.0, -280.0);
    let mut frame = Node::new(
        "frame",
        frame_pos,
        StudyCard {
            title: "Synthesis Frame".to_owned(),
            citation: String::new(),
            excerpt: String::new(),
            tags: Vec::new(),
            accent: StudyAccent::Violet,
            is_frame: true,
            attachments: Vec::new(),
        },
    )
    .with_fixed_size(CanvasSize::new(500.0, 188.0))
    .with_z_index(-1);
    frame.is_container = true;
    let frame_id = graph.add_node(frame);

    let mut s1 = Node::new(
        "card",
        frame_pos + CanvasPoint::new(24.0, 42.0),
        StudyCard {
            title: "Core Synthesis".to_owned(),
            citation: String::new(),
            excerpt: "Zero-lag prepaint + O(N) FlexTree runs smoothly on Native and WebAssembly."
                .to_owned(),
            tags: vec!["WASM".to_owned()],
            accent: StudyAccent::Indigo,
            is_frame: false,
            attachments: Vec::new(),
        },
    )
    .with_sizing(NodeSizing::fixed_width(215.0));
    s1.container = Some(frame_id);
    let s1_id = graph.add_node(s1);

    let mut s2 = Node::new(
        "card",
        frame_pos + CanvasPoint::new(262.0, 42.0),
        StudyCard {
            title: "Cross-Link Graph".to_owned(),
            citation: String::new(),
            excerpt: "Dashed violet reference links connect ideas across branches without cycles."
                .to_owned(),
            tags: vec!["Graph".to_owned()],
            accent: StudyAccent::Amber,
            is_frame: false,
            attachments: Vec::new(),
        },
    )
    .with_sizing(NodeSizing::fixed_width(215.0));
    s2.container = Some(frame_id);
    let s2_id = graph.add_node(s2);

    // Reference cross-links.
    for (src, dst, label, progress) in [
        (l2, s1_id, "synthesizes", 0.5),
        (r2, s1_id, "powers", 0.61),
        (r3, s2_id, "proxies on fold", 0.73),
    ] {
        let mut e = Edge::between_nodes(src, dst)
            .with_label(label)
            .with_label_progress(progress);
        e.kind = EdgeKind::Reference;
        e.route = EdgeRoute::reference_link();
        graph.add_edge(e);
    }

    StudyStore(
        GraphStore::new(graph)
            .with_policy(GraphPolicy::default().with_self_loops(true))
            .with_edge_defaults(EdgeRoute::reference_link(), jellyflow::EdgeMarkerKind::None),
    )
}
