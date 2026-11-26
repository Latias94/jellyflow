# jellyflow-layout

Optional headless layout and alignment algorithms for [`jellyflow`](../jellyflow):

- `LayoutAlgorithm::Dag` (`layout_dag`) via `dugong`
- `LayoutAlgorithm::TidyTree` (`layout_tidy_tree`)
- `LayoutAlgorithm::RadialMindMap` (`layout_mind_map`)
- `LayoutAlgorithm::Freeform` (`layout_freeform`)
- Selection & grouping helpers: `align_nodes`, `distribute_nodes`, and `group_bounds_for_nodes`

Accepts any `&(impl jellyflow::GraphSource + ?Sized)` plus measured sizes from `CanvasView::measured_node_sizes()` (skipping backdrop `Node::group` frames automatically during graph layout), and returns `LayoutResult::into_move_change()` without modifying document sizes.
