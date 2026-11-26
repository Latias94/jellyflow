# jellyflow-layout

Optional headless layout algorithms for [`jellyflow`](../jellyflow):

- `LayoutAlgorithm::Dag` (`layout_dag`) via `dugong`
- `LayoutAlgorithm::TidyTree` (`layout_tidy_tree`)
- `LayoutAlgorithm::RadialMindMap` (`layout_mind_map`)
- `LayoutAlgorithm::Freeform` (`layout_freeform`)

Accepts any `&dyn jellyflow::GraphSource` plus measured sizes from `CanvasView::measured_node_sizes()`, and returns `LayoutResult::into_move_change()` without modifying document sizes.
