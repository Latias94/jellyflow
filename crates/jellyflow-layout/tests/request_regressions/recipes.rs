use super::*;
use jellyflow::{CanvasEngine, SvgExportOptions, export_svg};

#[test]
fn best_practices_derived_routes_recipe() -> Result<(), Box<dyn std::error::Error>> {
    for (name, request) in [
        ("tree", LayoutRequest::tree(TreeMode::Right)),
        #[cfg(feature = "shoal")]
        ("shoal", LayoutRequest::shoal()),
    ] {
        let mut graph: Graph = Graph::new();
        let parent = graph.add_node(
            Node::new("Source", CanvasPoint::new(320., 180.), ())
                .with_fixed_size(CanvasSize::new(140., 64.)),
        );
        let child = graph.add_node(
            Node::new("Target", CanvasPoint::new(320., 180.), ())
                .with_fixed_size(CanvasSize::new(140., 64.))
                .with_branch_parent(parent, 0),
        );
        let edge =
            graph.add_edge(Edge::between_nodes(parent, child).with_route(EdgeRoute::smooth_step()));
        let mut store = GraphStore::new(graph);
        let before = store.graph().clone();
        let mut engine = CanvasEngine::default();
        let result = jellyflow_layout::layout(&store, &request)?;
        let placements = result.nodes.clone();
        let derived = result.to_derived_edge_routes(14.0);
        assert_eq!(derived.len(), 1);
        assert_eq!(derived[0].edge, edge);
        assert_eq!(derived[0].border_radius, 14.);
        let changes = result.into_changes(&store, &LayoutApplyOptions::geometry());
        assert!(!changes.is_empty());
        assert!(
            changes
                .iter()
                .all(|change| !matches!(change, GraphChange::SetEdgeRoute { .. }))
        );
        store.apply_changes(&changes)?;
        assert!(engine.set_derived_edge_routes(&store, derived));
        assert_eq!(store.graph().edges[&edge], before.edges[&edge]);
        for placed in placements {
            assert_eq!(store.graph().nodes[&placed.node].pos, placed.pos);
        }
        let mut rendered = engine.view().clone();
        assert!(rendered.resolve_edge_route(&store, edge).is_some());
        let svg = export_svg(&store, engine.view(), &SvgExportOptions::default());
        assert!(svg.contains("Source") && svg.contains("Target"));
        if let Some(directory) = std::env::var_os("JELLYFLOW_LAYOUT_ARTIFACT_DIR") {
            std::fs::write(
                std::path::Path::new(&directory).join(format!("derived-{name}.svg")),
                svg,
            )?;
        }
        assert!(store.undo());
        assert_eq!(store.graph(), &before);
    }
    Ok(())
}
