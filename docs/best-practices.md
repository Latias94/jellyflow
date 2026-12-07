# Jellyflow Integration & Visual Ergonomics Best Practices

Jellyflow separates **topology**, **routing geometry**, **layout**, and **input ergonomics** so one engine can drive wildly different visual paradigms—from organic reading & mindmap notebooks to dense PBR Shader Graphs, AI workflow pipelines, and compound architecture diagrams.

This guide documents proven defaults and presets so host applications get clean, low-crossing, human-readable canvases immediately without hand-tuning dozens of parameters.

---

## 1. Quick Archetype Matrix

| Archetype | `InputPreset` | `InteractionConfig` | Default `EdgeRoute` | Primary Layout | Recommended `NodeLod` |
| --- | --- | --- | --- | --- | --- |
| **Mindmap & Study Canvas** (Reading / Outlining) | `InputPreset::Dify` or `Trackpad` | `InteractionConfig::mindmap()` | Structural: `EdgeRoute::mindmap_branch()`<br>Cross-links: `EdgeRoute::reference_link()` | `layout_mindmap_tree` (`FlexTree` / `Bilateral`) + `fit_containers_in_view` | Compact `0.50`, Overview `0.28` |
| **Shader Graph / Blueprint** (Blender / UE5 / ComfyUI) | `InputPreset::Blueprint` | `InteractionConfig::shader_graph()` | `EdgeRoute::shader_noodle()` (toggleable to `shader_taut()` or `workflow_smooth_step()`) | `LayoutAlgorithm::Dag` (Shoal) with `LayoutOptions::shader_graph(src, view)` | Compact `0.48`, Overview `0.24` |
| **AI Workflow / Automation** (Dify / n8n) | `InputPreset::Dify` | `InteractionConfig::workflow()` | `EdgeRoute::workflow_smooth_step()` or `EdgeRoute::workflow_bezier()` | `LayoutAlgorithm::Dag` (`LeftToRight`) | Compact `0.48`, Overview `0.24` |
| **Architecture & Compound DAG** (Mermaid / ELK) | `InputPreset::Mouse` or `Dify` | `InteractionConfig::workflow()` | `EdgeRoute::workflow_smooth_step()` + `route_obstacles_with_options` | `LayoutAlgorithm::Dag` with `swimlane_order` / containers | Compact `0.45`, Overview `0.22` |

---

## 2. Edge Curvature & Routing Best Practices

Different graph paradigms serve completely different cognitive tasks. Using one generic Bézier formula across every canvas leads to either rigid mind maps or unreadable "spaghetti" shader graphs.

### Shader Graph & Blueprint Dataflow (`EdgeRoute::Bezier` Presets)
* **Use `EdgeRoute::shader_noodle()`** (`Bezier { curvature: 0.48 }`) by default, or **`EdgeRoute::shader_taut()`** (`Bezier { curvature: 0.24 }`) for flatter Blender-style low-curving wires.
* **Why Jellyflow's 2D-aware `Bezier` beats naive 1D curves for multi-port graphs**:
  * Classic 1D Bézier formulas ignore `curvature` on forward edges (`dx > 0`) and collapse tangents to near zero when two nodes sit close horizontally with a steep vertical drop.
  * Jellyflow's `control_offset_2d` scales forward tangent reach continuously with `curvature`, adds gentle lateral lead-out on steep vertical drops (`|dy|`) so sockets never kink, and smoothly loops outward on backward feedback arcs (`dx < 0`).
* **When to switch to `EdgeRoute::workflow_smooth_step()`**: On dense 50+ node graphs or bus-heavy pipelines, rounded orthogonal corridors (`border_radius = 10.0`) let eyes scan horizontal/vertical lanes far more easily than overlapping curves.

### Mind Maps & Knowledge Graphs (`EdgeRoute::MindmapBranch` + `EdgeRoute::Bezier`)
* **Structural branches (`EdgeKind::Structural`)**: Use `EdgeRoute::mindmap_branch()` (`curvature: 0.45`). Its asymmetric control points leave the parent steeply and settle horizontally into the child card, keeping variable-height excerpt cards effortless to scan.
* **Conceptual cross-links (`EdgeKind::Reference`)**: Always separate them from the tree via `EdgeKind::Reference`, attach via `EdgeAnchor::Floating(FloatingStrategy::RectIntersection)`, use `EdgeRoute::reference_link()` (`Bezier { curvature: 0.34 }`), and style with dashed strokes (`(7.0, 5.0)`) so cross-links never compete with structural branches or distort tree layout.

### Structured Workflows & Compound Diagrams (`EdgeRoute::SmoothStep` / Obstacle `Polyline`)
* **Use `EdgeRoute::workflow_smooth_step()`** (`offset: 22.0, border_radius: 12.0`) for Dify/n8n/FigJam-style pipelines.
* For dense compound graphs where edges must avoid intermediate cards, run `jellyflow_layout::route_obstacles_with_options` with measured `CanvasView::port_anchor` positions and apply the resulting `EdgeRoute::Polyline` waypoints.

---

## 3. Eliminating Wire Crossings in Shader & Dataflow Graphs

Even the best spline math cannot save tangled topology. Four small habits keep graphs visually calm:

1. **Order ports deterministically by semantic flow, never by UUID/HashMap iteration**:
   * Store an explicit `slot: u16` (or order ports by declaration sequence) on your port payload rather than sorting by `PortId` (UUID v4 is random across runs).
   * Place high-frequency top-lane feeds (e.g., `UV`, `Base Color`) near the top of the node and secondary/rim feeds (`Metallic`, `Factor`) near the bottom so upstream and downstream heights align naturally.
2. **Pass measured port ratios to Shoal (`LayoutOptions::with_port_ratios`)**:
   * When calling `jellyflow_layout::layout(src, LayoutAlgorithm::Dag, &opts)`, populate `opts.with_port_ratios(...)` from `CanvasView::port_geometry` (normalized `0.0..=1.0` along the port's face). Shoal uses exact `PortSideHint::FixedOffset` coordinates during crossing minimization and placement, preventing X-crossings directly in front of multi-port master nodes.
3. **Use tiny Reroute Knots with `set_min_node_hit_size(Some(28.0..=32.0))`**:
   * Render reroute knots as `18..22px` centered (`origin = (0.5, 0.5)`) circular dots, enable `FlowCanvas::with_min_node_hit_size(Some(30.0))` so they stay effortless to grab, and wire `CanvasEvent::EdgeDoubleClicked` to `GraphStore::insert_node_onto_edge` for single-Undo knot insertion.
4. **Treat Comment Groups as fitted backdrop frames (`z_index = -10`, `is_container = true`)**:
   * Fit groups tightly around measured member heights with `fit_containers_to_members` after `FlowCanvasEvent::GeometryMeasured`.

---

## 4. Recommended Copy-Paste Setup Snippets

### Shader Graph / Blueprint Host

```rust
use jellyflow::{EdgeMarkerKind, EdgeRoute, Graph, GraphPolicy, GraphStore};
use jellyflow_gpui::{FlowCanvas, edge_splice_resolver, edge_style_resolver};
use jellyflow_layout::{LayoutAlgorithm, LayoutOptions, layout};

let store = GraphStore::new(Graph::<(), (), ()>::new())
    .with_policy(GraphPolicy::dag())
    .with_edge_defaults(EdgeRoute::shader_noodle(), EdgeMarkerKind::None);

// 1-line GPUI adapter setup:
// FlowCanvas::new("shader-canvas", store, renderer, cx)
//     .with_shader_graph_preset()
//     .with_context_menu(true)
//     .with_edge_style_resolver(edge_style_resolver(...))
//     .with_edge_splice_resolver(edge_splice_resolver(...))

// 1-line port-aware Shoal auto-layout:
// let opts = LayoutOptions::shader_graph(src, &view);
// let changes = layout(src, LayoutAlgorithm::Dag, &opts)?.into_geometry_changes(src);
```

### Spatial Study / Mindmap Host

```rust
use jellyflow::EdgeRoute;
use jellyflow_gpui::FlowCanvas;
use jellyflow_layout::{GroupPadding, LayoutOptions, MindMapMode, fit_containers_in_view};

let branch_route = EdgeRoute::mindmap_branch();
let cross_link_route = EdgeRoute::reference_link();

// 1-line GPUI adapter setup:
// FlowCanvas::new("study-canvas", store, renderer, cx)
//     .with_mindmap_preset()

// 1-line layout options + container fit from measured view sizes:
// let opts = LayoutOptions::mindmap(src, &view, MindMapMode::Bilateral);
// let fit = fit_containers_in_view(src, &view, GroupPadding::uniform(24.0));
```

---

## 5. Interactive Cards & GPUI Rendering Hygiene (`jellyflow-gpui`)

* **Clickable controls inside cards (`ctx.nodrag(...)`)**: Wrap clickable tags, fold badges, copy buttons, sliders, and inputs in `ctx.nodrag(element)`. Primary pointer presses operate the child without dragging the parent card, while canvas-wide `Space`-pan, Pan, Cut, and Lasso gestures continue working seamlessly over them.
* **Scrollable card bodies (`ctx.nowheel(...)`)**: Wrap scrollable inner containers (long notes, embedded code views) in `ctx.nowheel(element)` so wheel scrolling stays inside the card instead of zooming the canvas.
* **Selectable & copyable card text (`ctx.selectable_text(id, text)`)**: Build selectable excerpts or code snippets with `ctx.selectable_text(...)` inside a `.cursor_text()` container. Dragging or double-clicking selects text without dragging the card, `Cmd/Ctrl+C` copies the highlighted text to the OS clipboard automatically (falling back to node-graph copy when no text is selected), and `Escape` clears the text selection. Render plain text at `Compact`/`Overview` LOD so zoomed-out cards remain effortless to drag.
* **Avoid GPUI rounded-corner bleed**: GPUI's `overflow_hidden()` clips to a rectangle, not to `rounded(r)`. For thin accent bars (`height < radius`), use an inset rounded pill inside card padding (e.g., `mx(px(12.0 * z)).mt(px(6.0 * z)).h(px(3.5 * z)).rounded_full()`). For full-bleed colored headers taller than `2 * radius`, match the card's inner corner radius with `rounded_t(px((radius - 1.0).max(0.0)))`.
* **Unified focus/lineage dimming (`EmphasisMode`)**: Use `FlowCanvas::set_emphasis_mode` (`EmphasisMode::selection_lineage(true, true)` for Shader/Workflow DAGs, `EmphasisMode::selection_neighborhood(1)` or `EmphasisMode::custom_nodes(tag_matches)` for study/search filters). Read `ctx.emphasis()` on cards while `jellyflow-gpui` automatically elevates highlighted wires, dims unrelated wires/labels, and updates the minimap without touching Undo history.
* **Semantic minimap color-coding (`MiniMapStyleResolver`)**: Pass `.with_minimap_style_resolver(minimap_style_resolver(...))` to color minimap tiles by mindmap branch accent or Shader Graph category so large graphs stay spatially legible at a glance.
* **Precision editing & non-destructive node removal**: `Shift+Drag` locks movement to the dominant axis with a visual guide, `Shift` on a corner resize handle locks aspect ratio, `Alt+Drag` temporarily bypasses grid/alignment snap, and `GraphStore::dissolve_node` removes a middle node while bridging compatible upstream→downstream wires (and promoting branch/container children) in 1 atomic Undo step.

---

## 6. Performance & Zero-Idle-Tick Hygiene

* **Use two-phase same-frame planning (`plan_frame` -> layout/flush -> `plan_edges_from_layout`)**: Reuses Phase A's visible edge candidates so Phase B avoids a second full-graph scan and eliminates 1-frame edge lag.
* **Keep `EdgeStyle::animated` opt-in**: `FlowCanvas` automatically stops scheduling `window.on_next_frame` ticks as soon as no visible edge requests `animated = true` (or when OS `reduce_motion` is active) and no viewport/layout/auto-pan animation is running.
* **Compute live port compatibility only while connecting**: Read `ctx.port_compatibility(port_id)` inside `NodeRenderer`; `FlowCanvas` skips compatibility evaluation completely at rest and leverages `CycleReachCache` (`O(1)` per visible port) only during active wire drags.
* **Protect canonical measurements during zoom/resize**: Render `Compact` and `Overview` cards strictly at `ctx.item.screen_size` so zooming out never mutates `Full`-LOD canonical heights.
