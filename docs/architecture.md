# Jellyflow Architecture

## 1. Data & Ownership

Jellyflow separates **graph document facts** from **ephemeral view geometry**:

- **Document (`Graph<N, E>`)**: Plain serializable `BTreeMap` collections for `nodes`, `ports`, and `edges`. `Node::size` holds only explicit user-authored sizes (`None` means auto-sized by the UI framework).
- **Unified Uncontrolled & Controlled Mode**:
  - **Uncontrolled**: Use `GraphStore<N, E>`, which owns `Graph<N, E>`, reverse adjacency indexes, `GraphPolicy`, an optional custom connection validator closure, and snapshot `UndoStack` (with coalescing keys for continuous sliders/typing).
  - **Controlled / External Domain**: Implement `jellyflow::GraphSource` (plus `jellyflow_open_gpui::CanvasDataSource` for Open GPUI) directly on your application's `Entity<MyDomain>`. Interactions emit plain `Vec<GraphChange>` synchronously so your domain remains the single source of truth.

## 2. Same-Frame Zero-Lag Rendering Loop (Open GPUI)

`GraphCanvas` relies on Open GPUI's two-phase `prepaint -> paint` pipeline:

1. **Layout & Prepaint**: Each visible node view lays out in canonical 1:1 canvas units inside `SubtreeTransform` (when `zoom != 1.0`). `NodeFrameElement` records canonical node bounds and `PortHandle` records node-local port bounds into a per-frame `SceneGeometryBridge`.
2. **Paint (Edges Underlay -> Nodes -> Overlay)**: Because all elements finish `prepaint` before any element enters `paint`, the underlying edge canvas flushes this frame's measured node & port geometry straight into `CanvasView` and paints edges behind nodes using Open GPUI's native `PathBuilder::stroke` — zero frame lag and zero resize races.
3. **Interaction**: Native GPUI controls (`TextInput`, `NumberInput`, `Select`, `Button`) inside node bodies naturally isolate mouse/keyboard events via standard event propagation and focus handles. Canvas/header/port events delegate synchronously to headless `CanvasController`, which computes drag snapping, marquee selection, edge picking, magnetic port snapping, wire drop events, and auto-pan ticks.

## 3. Auto Layout

Pass `canvas.measured_node_sizes()` into `jellyflow_layout::LayoutOptions::with_node_sizes(...)`, run `layout_dag` / `layout_tidy_tree` / `layout_mind_map` / `layout_freeform`, and apply `result.into_move_change()` through the canvas or your domain owner. Measured sizes never pollute persistent `Node::size`.
