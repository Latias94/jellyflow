use std::collections::BTreeSet;

use jellyflow_core::core::{
    CanvasPoint, Edge, EdgeId, Graph, GraphElements, GraphImport, Group, Node, NodeId, Port,
    PortId, StickyNote, Symbol,
};

use super::super::patch::{
    FactChange, FactChangeMask, GeometryImpact, NodeTranslation, RuntimeFactDelta, RuntimeFactKey,
    SessionImpact,
};

pub(super) fn publication_impact(
    before: &Graph,
    after: &Graph,
    changed_node_lifetimes: &BTreeSet<NodeId>,
    changed_port_lifetimes: &BTreeSet<PortId>,
    changed_edge_lifetimes: &BTreeSet<EdgeId>,
) -> (Vec<RuntimeFactDelta>, SessionImpact) {
    let mut facts = collection_changes(
        before.nodes(),
        after.nodes(),
        changed_node_lifetimes,
        RuntimeFactKey::Node,
        nodes_equal,
    );
    facts.extend(collection_changes(
        before.ports(),
        after.ports(),
        changed_port_lifetimes,
        RuntimeFactKey::Port,
        ports_equal,
    ));
    facts.extend(collection_changes(
        before.edges(),
        after.edges(),
        changed_edge_lifetimes,
        RuntimeFactKey::Edge,
        edges_equal,
    ));
    facts.extend(collection_changes(
        before.groups(),
        after.groups(),
        &BTreeSet::new(),
        RuntimeFactKey::Group,
        groups_equal,
    ));
    facts.extend(collection_changes(
        before.sticky_notes(),
        after.sticky_notes(),
        &BTreeSet::new(),
        RuntimeFactKey::StickyNote,
        sticky_notes_equal,
    ));
    facts.extend(collection_changes(
        before.bindings(),
        after.bindings(),
        &BTreeSet::new(),
        RuntimeFactKey::Binding,
        PartialEq::eq,
    ));
    facts.extend(collection_changes(
        before.symbols(),
        after.symbols(),
        &BTreeSet::new(),
        RuntimeFactKey::Symbol,
        symbols_equal,
    ));
    facts.extend(collection_changes(
        before.imports(),
        after.imports(),
        &BTreeSet::new(),
        RuntimeFactKey::Import,
        imports_equal,
    ));
    facts.sort_by_key(|fact| fact.key());

    let mut affected_nodes = BTreeSet::new();
    let mut retired_nodes = BTreeSet::new();
    let mut changed_ports = BTreeSet::new();
    let mut route_edges = BTreeSet::new();
    let mut global =
        before.graph_id() != after.graph_id() || before.graph_version() != after.graph_version();
    for fact in &facts {
        match fact.key() {
            RuntimeFactKey::Node(node) => {
                affected_nodes.insert(node);
                if before.node(&node).is_some()
                    && (after.node(&node).is_none() || changed_node_lifetimes.contains(&node))
                {
                    retired_nodes.insert(node);
                }
            }
            RuntimeFactKey::Port(port) => {
                changed_ports.insert(port);
                for graph in [before, after] {
                    if let Some(port) = graph.port(&port) {
                        affected_nodes.insert(port.node);
                    }
                }
            }
            RuntimeFactKey::Edge(edge) => {
                route_edges.insert(edge);
            }
            RuntimeFactKey::Import(_)
            | RuntimeFactKey::Symbol(_)
            | RuntimeFactKey::Group(_)
            | RuntimeFactKey::StickyNote(_)
            | RuntimeFactKey::Binding(_) => global = true,
        }
    }

    if global {
        affected_nodes.extend(before.nodes().keys().chain(after.nodes().keys()).copied());
        route_edges.extend(before.edges().keys().chain(after.edges().keys()).copied());
    } else {
        for graph in [before, after] {
            for (id, edge) in graph.edges() {
                if route_edges.contains(id)
                    || changed_ports.contains(&edge.from)
                    || changed_ports.contains(&edge.to)
                {
                    include_edge_nodes(graph, edge, &mut affected_nodes);
                }
            }
        }
        for graph in [before, after] {
            for (id, edge) in graph.edges() {
                if [edge.from, edge.to].into_iter().any(|port| {
                    graph
                        .port(&port)
                        .is_some_and(|port| affected_nodes.contains(&port.node))
                }) {
                    route_edges.insert(*id);
                }
            }
        }
    }

    let only_node_facts = !global
        && facts
            .iter()
            .all(|fact| matches!(fact.key(), RuntimeFactKey::Node(_)));
    let mut position_only_nodes = BTreeSet::new();
    let mut translated_nodes = Vec::new();
    let mut canonical_size_resets = Vec::new();
    for node in &affected_nodes {
        let (Some(previous), Some(current)) = (before.node(node), after.node(node)) else {
            continue;
        };
        if !nodes_equal_except_position_and_data(previous, current) {
            canonical_size_resets.push(*node);
        }
        if !global && !changed_node_lifetimes.contains(node) && previous.pos != current.pos {
            translated_nodes.push(NodeTranslation {
                node: *node,
                delta: CanvasPoint {
                    x: current.pos.x - previous.pos.x,
                    y: current.pos.y - previous.pos.y,
                },
            });
            if only_node_facts && nodes_equal_except_position(previous, current) {
                position_only_nodes.insert(*node);
            }
        }
    }
    let mut geometry = GeometryImpact::default();
    if global {
        geometry.make_global();
    } else {
        geometry.include_nodes(affected_nodes.iter().copied());
        for port in changed_ports {
            geometry.include_port(port);
        }
        if !only_node_facts {
            for edge in &route_edges {
                geometry.include_incident_edge(*edge);
            }
        }
        geometry.mark_translation_only(position_only_nodes.iter().copied());
    }
    let live_affected_nodes = affected_nodes
        .iter()
        .copied()
        .filter(|node| after.node(node).is_some() && !position_only_nodes.contains(node))
        .collect::<Vec<_>>();
    let sanitize_view_state = global || !facts.is_empty();
    (
        facts,
        SessionImpact {
            affected_nodes: affected_nodes.into_iter().collect(),
            retired_nodes: retired_nodes.into_iter().collect(),
            geometry_withdrawals: live_affected_nodes.clone(),
            canonical_size_resets,
            layout_dirty_nodes: live_affected_nodes,
            translated_nodes,
            route_edges: route_edges.into_iter().collect(),
            sanitize_view_state,
            geometry,
            ..SessionImpact::default()
        },
    )
}

fn collection_changes<Id: Copy + Ord, Value>(
    before: GraphElements<'_, Id, Value>,
    after: GraphElements<'_, Id, Value>,
    changed_lifetimes: &BTreeSet<Id>,
    key: impl Fn(Id) -> RuntimeFactKey,
    equal: impl Fn(&Value, &Value) -> bool,
) -> Vec<RuntimeFactDelta> {
    let ids = before
        .keys()
        .chain(after.keys())
        .copied()
        .collect::<BTreeSet<_>>();
    let mut facts = Vec::new();
    for id in ids {
        let (change, mask) = match (before.get(&id), after.get(&id)) {
            (None, Some(_)) => (FactChange::Added, FactChangeMask::IDENTITY),
            (Some(_), None) => (FactChange::Removed, FactChangeMask::IDENTITY),
            (Some(before), Some(after)) => {
                let mut mask = if equal(before, after) {
                    FactChangeMask::default()
                } else {
                    value_change_mask()
                };
                if changed_lifetimes.contains(&id) {
                    mask.merge(FactChangeMask::IDENTITY);
                }
                if mask == FactChangeMask::default() {
                    continue;
                }
                (FactChange::Updated, mask)
            }
            (None, None) => continue,
        };
        facts.push(RuntimeFactDelta::new(key(id), change, mask));
    }
    facts
}

fn value_change_mask() -> FactChangeMask {
    let mut mask = FactChangeMask::default();
    for field in [
        FactChangeMask::POSITION,
        FactChangeMask::LAYOUT,
        FactChangeMask::VISIBILITY,
        FactChangeMask::STRUCTURE,
        FactChangeMask::PAYLOAD,
        FactChangeMask::PRESENTATION,
    ] {
        mask.merge(field);
    }
    mask
}

fn include_edge_nodes(graph: &Graph, edge: &Edge, nodes: &mut BTreeSet<NodeId>) {
    for endpoint in [edge.from, edge.to] {
        if let Some(port) = graph.port(&endpoint) {
            nodes.insert(port.node);
        }
    }
}

fn nodes_equal(before: &Node, after: &Node) -> bool {
    before.pos == after.pos && nodes_equal_except_position(before, after)
}

fn nodes_equal_except_position(before: &Node, after: &Node) -> bool {
    before.data == after.data && nodes_equal_except_position_and_data(before, after)
}

fn nodes_equal_except_position_and_data(before: &Node, after: &Node) -> bool {
    let Node {
        kind,
        kind_version,
        pos: _,
        origin,
        selectable,
        draggable,
        connectable,
        deletable,
        parent,
        extent,
        expand_parent,
        size,
        hidden,
        collapsed,
        ports,
        data: _,
    } = before;
    kind == &after.kind
        && kind_version == &after.kind_version
        && origin == &after.origin
        && selectable == &after.selectable
        && draggable == &after.draggable
        && connectable == &after.connectable
        && deletable == &after.deletable
        && parent == &after.parent
        && extent == &after.extent
        && expand_parent == &after.expand_parent
        && size == &after.size
        && hidden == &after.hidden
        && collapsed == &after.collapsed
        && ports == &after.ports
}

fn ports_equal(before: &Port, after: &Port) -> bool {
    let Port {
        node,
        key,
        dir,
        kind,
        capacity,
        connectable,
        connectable_start,
        connectable_end,
        ty,
        data,
    } = before;
    node == &after.node
        && key == &after.key
        && dir == &after.dir
        && kind == &after.kind
        && capacity == &after.capacity
        && connectable == &after.connectable
        && connectable_start == &after.connectable_start
        && connectable_end == &after.connectable_end
        && ty == &after.ty
        && data == &after.data
}

fn edges_equal(before: &Edge, after: &Edge) -> bool {
    let Edge {
        kind,
        from,
        to,
        hidden,
        selectable,
        interaction_width,
        deletable,
        reconnectable,
        data,
        view,
    } = before;
    kind == &after.kind
        && from == &after.from
        && to == &after.to
        && hidden == &after.hidden
        && selectable == &after.selectable
        && interaction_width == &after.interaction_width
        && deletable == &after.deletable
        && reconnectable == &after.reconnectable
        && data == &after.data
        && view == &after.view
}

fn groups_equal(before: &Group, after: &Group) -> bool {
    let Group { title, rect, color } = before;
    title == &after.title && rect == &after.rect && color == &after.color
}

fn sticky_notes_equal(before: &StickyNote, after: &StickyNote) -> bool {
    let StickyNote { text, rect, color } = before;
    text == &after.text && rect == &after.rect && color == &after.color
}

fn symbols_equal(before: &Symbol, after: &Symbol) -> bool {
    let Symbol {
        name,
        ty,
        default_value,
        meta,
    } = before;
    name == &after.name
        && ty == &after.ty
        && default_value == &after.default_value
        && meta == &after.meta
}

fn imports_equal(before: &GraphImport, after: &GraphImport) -> bool {
    let GraphImport { alias } = before;
    alias == &after.alias
}

#[cfg(test)]
mod tests {
    use jellyflow_core::core::{
        Binding, BindingId, CanvasPoint, CanvasRect, CanvasSize, EdgeKind, EdgeViewDescriptor,
        GraphBuilder, GraphId, GroupId, NodeExtent, NodeKindKey, PortCapacity, PortDirection,
        PortKey, PortKind, StickyNoteId, SymbolId,
    };
    use jellyflow_core::types::TypeDesc;
    use serde_json::json;

    use super::*;

    fn node_id(value: u128) -> NodeId {
        NodeId::from_u128(value)
    }

    fn port_id(value: u128) -> PortId {
        PortId::from_u128(value)
    }

    fn edge_id(value: u128) -> EdgeId {
        EdgeId::from_u128(value)
    }

    fn node(position: f32, ports: Vec<PortId>) -> Node {
        Node {
            kind: NodeKindKey::new("test.external"),
            kind_version: 1,
            pos: CanvasPoint {
                x: position,
                y: 0.0,
            },
            origin: None,
            selectable: None,
            draggable: None,
            connectable: None,
            deletable: None,
            parent: None,
            extent: None,
            expand_parent: None,
            size: None,
            hidden: false,
            collapsed: false,
            ports,
            data: json!({"label": "retained"}),
        }
    }

    fn port(node: NodeId, direction: PortDirection) -> Port {
        Port {
            node,
            key: PortKey::new("flow"),
            dir: direction,
            kind: PortKind::Exec,
            capacity: PortCapacity::Multi,
            connectable: None,
            connectable_start: None,
            connectable_end: None,
            ty: None,
            data: json!(null),
        }
    }

    fn graph() -> Graph {
        GraphBuilder::new(GraphId::from_u128(100))
            .with_node(node_id(1), node(0.0, vec![port_id(1)]))
            .with_node(node_id(2), node(200.0, vec![port_id(2)]))
            .with_node(node_id(3), node(400.0, vec![port_id(3)]))
            .with_node(node_id(4), node(600.0, vec![port_id(4)]))
            .with_port(port_id(1), port(node_id(1), PortDirection::Out))
            .with_port(port_id(2), port(node_id(2), PortDirection::In))
            .with_port(port_id(3), port(node_id(3), PortDirection::In))
            .with_port(port_id(4), port(node_id(4), PortDirection::Out))
            .with_edge(
                edge_id(1),
                Edge::new(EdgeKind::Exec, port_id(1), port_id(2)),
            )
            .with_edge(
                edge_id(2),
                Edge::new(EdgeKind::Exec, port_id(4), port_id(3)),
            )
            .build()
            .expect("valid graph")
    }

    fn with_all_fact_kinds(graph: Graph) -> Graph {
        let rect = CanvasRect {
            origin: CanvasPoint { x: 0.0, y: 0.0 },
            size: CanvasSize {
                width: 100.0,
                height: 100.0,
            },
        };
        GraphBuilder::from_detached_graph(graph)
            .with_import(GraphId::from_u128(101), GraphImport::default())
            .with_symbol(
                SymbolId::from_u128(1),
                Symbol {
                    name: "counter".into(),
                    ty: Some(TypeDesc::Int),
                    default_value: Some(json!(0)),
                    meta: json!(null),
                },
            )
            .with_group(
                GroupId::from_u128(1),
                Group {
                    title: "group".into(),
                    rect,
                    color: None,
                },
            )
            .with_sticky_note(
                StickyNoteId::from_u128(1),
                StickyNote {
                    text: "note".into(),
                    rect,
                    color: None,
                },
            )
            .with_binding(
                BindingId::from_u128(1),
                Binding::node_to_source(node_id(1), "document", json!({"line": 1})),
            )
            .build()
            .expect("valid graph with every fact kind")
    }

    fn derive(before: &Graph, after: &Graph) -> (Vec<RuntimeFactDelta>, SessionImpact) {
        publication_impact(
            before,
            after,
            &BTreeSet::new(),
            &BTreeSet::new(),
            &BTreeSet::new(),
        )
    }

    #[test]
    fn equal_facts_do_not_invalidate_or_revive_absent_lifetimes() {
        let before = with_all_fact_kinds(graph());
        let after = before.clone();
        let (facts, impact) = publication_impact(
            &before,
            &after,
            &BTreeSet::from([node_id(99)]),
            &BTreeSet::from([port_id(99)]),
            &BTreeSet::from([edge_id(99)]),
        );
        assert!(facts.is_empty());
        assert!(impact.affected_nodes.is_empty());
        assert!(impact.retired_nodes.is_empty());
        assert!(impact.geometry_withdrawals.is_empty());
        assert!(impact.layout_dirty_nodes.is_empty());
        assert!(impact.route_edges.is_empty());
        assert!(impact.translated_nodes.is_empty());
        assert!(!impact.sanitize_view_state);
        assert_eq!(impact.geometry, GeometryImpact::default());
    }

    #[test]
    fn same_value_lifetime_replacement_invalidates_original_capabilities_and_routes() {
        let before = graph();
        let after = before.clone();
        let (facts, impact) = publication_impact(
            &before,
            &after,
            &BTreeSet::from([node_id(1)]),
            &BTreeSet::from([port_id(2)]),
            &BTreeSet::from([edge_id(2)]),
        );
        assert_eq!(
            facts.iter().map(|fact| fact.key()).collect::<Vec<_>>(),
            vec![
                RuntimeFactKey::Node(node_id(1)),
                RuntimeFactKey::Port(port_id(2)),
                RuntimeFactKey::Edge(edge_id(2)),
            ]
        );
        for fact in facts {
            assert_eq!(fact.change(), FactChange::Updated);
            assert_eq!(fact.change_mask(), FactChangeMask::IDENTITY);
        }
        let all_nodes = vec![node_id(1), node_id(2), node_id(3), node_id(4)];
        assert_eq!(impact.affected_nodes, all_nodes);
        assert_eq!(impact.retired_nodes, vec![node_id(1)]);
        assert_eq!(impact.geometry_withdrawals, all_nodes);
        assert_eq!(impact.layout_dirty_nodes, all_nodes);
        assert_eq!(impact.route_edges, vec![edge_id(1), edge_id(2)]);
        assert_eq!(impact.geometry.ports(), &BTreeSet::from([port_id(2)]));
        assert_eq!(
            impact.geometry.incident_edges(),
            &BTreeSet::from([edge_id(1), edge_id(2)])
        );
        assert!(!impact.geometry.is_global());
        assert!(impact.sanitize_view_state);
    }

    #[test]
    fn opaque_and_presentation_changes_keep_node_lifetimes_but_withdraw_live_layouts() {
        let before = graph();
        let mut after = GraphBuilder::from_detached_graph(before.clone());
        after.node_mut(&node_id(1)).expect("node").extent = Some(NodeExtent::Rect {
            rect: CanvasRect {
                origin: CanvasPoint { x: -10.0, y: -10.0 },
                size: CanvasSize {
                    width: 100.0,
                    height: 100.0,
                },
            },
        });
        after.port_mut(&port_id(1)).expect("port").data =
            json!({"description": {"arbitrary": ["nested", "facts"]}});
        after.edge_mut(&edge_id(1)).expect("edge").view =
            EdgeViewDescriptor::new().with_label("new label");
        let after = after.build().expect("valid changed graph");
        let (facts, impact) = derive(&before, &after);
        assert_eq!(
            facts.iter().map(|fact| fact.key()).collect::<Vec<_>>(),
            vec![
                RuntimeFactKey::Node(node_id(1)),
                RuntimeFactKey::Port(port_id(1)),
                RuntimeFactKey::Edge(edge_id(1)),
            ]
        );
        for fact in facts {
            assert_eq!(fact.change(), FactChange::Updated);
            assert!(!fact.change_mask().contains(FactChangeMask::IDENTITY));
            assert!(fact.change_mask().contains(FactChangeMask::LAYOUT));
        }
        assert!(impact.retired_nodes.is_empty());
        assert_eq!(impact.affected_nodes, vec![node_id(1), node_id(2)]);
        assert_eq!(impact.geometry_withdrawals, vec![node_id(1), node_id(2)]);
        assert_eq!(impact.layout_dirty_nodes, vec![node_id(1), node_id(2)]);
        assert_eq!(impact.route_edges, vec![edge_id(1)]);
        assert!(!impact.geometry.is_global());
        assert!(impact.translated_nodes.is_empty());
    }

    #[test]
    fn port_reownership_and_edge_retarget_include_both_graphs_and_other_incident_edges() {
        let before = graph();
        let mut after = GraphBuilder::from_detached_graph(before.clone());
        after
            .node_mut(&node_id(1))
            .expect("old owner")
            .clear_ports();
        after
            .node_mut(&node_id(4))
            .expect("new owner")
            .ports
            .push(port_id(1));
        after.port_mut(&port_id(1)).expect("port").node = node_id(4);
        after.port_mut(&port_id(1)).expect("port").key = PortKey::new("moved");
        after.edge_mut(&edge_id(1)).expect("edge").to = port_id(3);
        let after = after.build().expect("valid retargeted graph");
        let (facts, impact) = derive(&before, &after);
        let keys = facts.iter().map(|fact| fact.key()).collect::<BTreeSet<_>>();
        assert_eq!(
            keys,
            BTreeSet::from([
                RuntimeFactKey::Node(node_id(1)),
                RuntimeFactKey::Node(node_id(4)),
                RuntimeFactKey::Port(port_id(1)),
                RuntimeFactKey::Edge(edge_id(1)),
            ])
        );
        assert_eq!(
            impact.affected_nodes,
            vec![node_id(1), node_id(2), node_id(3), node_id(4)]
        );
        assert_eq!(impact.route_edges, vec![edge_id(1), edge_id(2)]);
        assert!(impact.retired_nodes.is_empty());
        assert_eq!(impact.geometry_withdrawals, impact.affected_nodes);
        assert_eq!(impact.layout_dirty_nodes, impact.affected_nodes);
    }

    #[test]
    fn every_fact_kind_is_added_and_removed_with_deterministic_identity_deltas() {
        let full = with_all_fact_kinds(graph());
        let empty = Graph::new(full.graph_id());
        let expected = vec![
            RuntimeFactKey::Import(GraphId::from_u128(101)),
            RuntimeFactKey::Symbol(SymbolId::from_u128(1)),
            RuntimeFactKey::Node(node_id(1)),
            RuntimeFactKey::Node(node_id(2)),
            RuntimeFactKey::Node(node_id(3)),
            RuntimeFactKey::Node(node_id(4)),
            RuntimeFactKey::Port(port_id(1)),
            RuntimeFactKey::Port(port_id(2)),
            RuntimeFactKey::Port(port_id(3)),
            RuntimeFactKey::Port(port_id(4)),
            RuntimeFactKey::Edge(edge_id(1)),
            RuntimeFactKey::Edge(edge_id(2)),
            RuntimeFactKey::Group(GroupId::from_u128(1)),
            RuntimeFactKey::StickyNote(StickyNoteId::from_u128(1)),
            RuntimeFactKey::Binding(BindingId::from_u128(1)),
        ];
        for (before, after, change) in [
            (&empty, &full, FactChange::Added),
            (&full, &empty, FactChange::Removed),
        ] {
            let (facts, impact) = derive(before, after);
            assert_eq!(
                facts.iter().map(|fact| fact.key()).collect::<Vec<_>>(),
                expected
            );
            for fact in facts {
                assert_eq!(fact.change(), change);
                assert_eq!(fact.change_mask(), FactChangeMask::IDENTITY);
            }
            let all_nodes = vec![node_id(1), node_id(2), node_id(3), node_id(4)];
            assert_eq!(impact.affected_nodes, all_nodes);
            assert_eq!(impact.route_edges, vec![edge_id(1), edge_id(2)]);
            if change == FactChange::Removed {
                assert_eq!(impact.retired_nodes, all_nodes);
                assert!(impact.geometry_withdrawals.is_empty());
                assert!(impact.layout_dirty_nodes.is_empty());
            } else {
                assert!(impact.retired_nodes.is_empty());
                assert_eq!(impact.geometry_withdrawals, all_nodes);
                assert_eq!(impact.layout_dirty_nodes, all_nodes);
            }
            assert!(impact.geometry.is_global());
            assert!(impact.sanitize_view_state);
        }
    }

    #[test]
    fn every_non_canvas_fact_update_invalidates_all_live_geometry() {
        let before = with_all_fact_kinds(graph());
        let mut after = GraphBuilder::from_detached_graph(before.clone());
        after
            .import_mut(&GraphId::from_u128(101))
            .expect("import")
            .alias = Some("library".into());
        after
            .symbol_mut(&SymbolId::from_u128(1))
            .expect("symbol")
            .default_value = Some(json!(5));
        after
            .group_mut(&GroupId::from_u128(1))
            .expect("group")
            .color = Some("blue".into());
        after
            .sticky_note_mut(&StickyNoteId::from_u128(1))
            .expect("note")
            .text = "new note".into();
        after
            .binding_mut(&BindingId::from_u128(1))
            .expect("binding")
            .meta = json!({"domain": "updated"});
        let after = after.build().expect("valid updated facts");
        let (facts, impact) = derive(&before, &after);
        assert_eq!(
            facts.iter().map(|fact| fact.key()).collect::<Vec<_>>(),
            vec![
                RuntimeFactKey::Import(GraphId::from_u128(101)),
                RuntimeFactKey::Symbol(SymbolId::from_u128(1)),
                RuntimeFactKey::Group(GroupId::from_u128(1)),
                RuntimeFactKey::StickyNote(StickyNoteId::from_u128(1)),
                RuntimeFactKey::Binding(BindingId::from_u128(1)),
            ]
        );
        assert!(
            facts
                .iter()
                .all(|fact| fact.change() == FactChange::Updated)
        );
        assert_eq!(
            impact.affected_nodes,
            vec![node_id(1), node_id(2), node_id(3), node_id(4)]
        );
        assert_eq!(impact.geometry_withdrawals, impact.affected_nodes);
        assert_eq!(impact.layout_dirty_nodes, impact.affected_nodes);
        assert_eq!(impact.route_edges, vec![edge_id(1), edge_id(2)]);
        assert!(impact.retired_nodes.is_empty());
        assert!(impact.geometry.is_global());
        assert!(impact.sanitize_view_state);
    }
}
