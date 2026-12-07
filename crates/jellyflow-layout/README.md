# jellyflow-layout

Headless graph layout, alignment, and edge routing for [`jellyflow`](../jellyflow).
Layout accepts any `GraphSource` and can use measured card sizes from
`CanvasView::measured_node_sizes()`.

| Cargo feature | Layouts and helpers |
| --- | --- |
| None required | Variable-size `FlexTree` and `MindMap`, directional `TidyTree`, `RadialMindMap`, `Freeform`, alignment, distribution, and frame fitting |
| `shoal` (default) | Compound `Dag` with swimlanes, `CardGrid`, and orthogonal obstacle routing |
| `dagre` (opt-in) | `Dagre` via `dugong`, also the `Dag` fallback when `shoal` is disabled |
| `force` (opt-in) | Compound `Force` via Manatee's fCoSE |

Use `LayoutOptions::with_scope` to reflow one island in canvas coordinates and
`with_anchor_node` to keep an edited card at its authored position. `MindMapMode`
supports one-sided and bilateral trees, vertical trees, and an indented outline.
Use `with_swimlane_order` to order Shoal DAG lanes across the flow axis. Each
laid-out card must belong to one of the listed root containers.

`LayoutResult` contains geometry without mutating the document. Use
`into_move_change` to apply positions or `into_geometry_changes` to also persist
container sizes solved by the backend. `fit_containers_to_members` fits affected
frames around moved and stationary members, from the innermost frame outward.

On a pre-placed canvas, `route_obstacles_into_changes` produces polyline edits.
Use `route_obstacles_into_changes_with_options` with `ObstacleRoutingOptions`
to attach the paths to measured ports and exclude cards hidden by view-local folding.
