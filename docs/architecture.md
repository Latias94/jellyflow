# Jellyflow Architecture

## 1. Data & Ownership

Jellyflow separates **graph document facts** from **ephemeral view geometry**:

- **Document (`Graph<N, E, P>`)**: Plain serializable `BTreeMap` collections for `nodes`, `ports`, and `edges` with strongly typed payloads `N`, `E`, `P` (defaulting to `()`, with zero mandatory `serde_json` dependency). `Node::size` holds only explicit user-authored sizes (`None` means auto-sized by the UI framework).
- **Unified Uncontrolled & Controlled Mode**:
  - **Uncontrolled**: Use `GraphStore<N, E, P>`, which owns `Graph<N, E, P>`, an incrementally maintained `GraphIndex`, `GraphPolicy`, an optional custom connection validator closure, atomic transactions (`transaction` / `apply_changes` with rollback), and a compact delta `UndoOp` stack (with coalescing keys and `seal_undo_group`).
  - **Controlled / External Domain**: Implement `jellyflow::GraphSource` (plus the minimal 5-method `jellyflow_open_gpui::CanvasDataSource` for Open GPUI) directly on your application's `Entity<MyDomain>`. `GraphCanvas<MyDomain>` and `NodeContext<MyDomain>` expose `&MyDomain` with zero copying and zero JSON overhead, while interactions emit plain `Vec<GraphChange>` synchronously.

## 2. Same-Frame Zero-Lag Rendering Loop (Open GPUI)

`GraphCanvas<S>` relies on Open GPUI's `prepaint -> paint` pipeline with zero entity updates during `paint`:

1. **Prepaint & Barrier Flush**: Each visible node view lays out in canonical 1:1 canvas units inside `SubtreeTransform` (when `zoom != 1.0`). `NodeFrameElement` records canonical node bounds and `PortHandle` records node-local port bounds (with zoom-invariant screen-space hit targets) into `SceneGeometryBridge`. A post-nodes `GeometryFlushElement` flushes all measured bounds into `CanvasView` and computes fresh post-flush `InteractionPresentation` right at the end of `prepaint` (before `paint` begins).
2. **Paint (Underlay -> Nodes -> Edge Labels -> Overlay)**:
   - `underlay` paints the cached background grid and resting edges behind nodes using Open GPUI's native `PathBuilder::stroke` + `dash_array`, backing target arrowheads off cleanly to outer card borders when ports sit inside padding.
   - `nodes` paint real retained Open GPUI views (`TextInput`, `NumberInput`, `Select`, `Button`, `ScrollArea`).
   - `overlay` paints `EdgeAboveNodes` (selected and hovered edges above nodes), post-flush alignment guides, marquee selection box, and live connection preview wire, while registering Capture-phase active drag listeners, hitbox-gated Bubble hover listeners, and `window.on_pointer_cancel`.
3. **Event Isolation & Input**: `NodeFrameElement` selects and raises a node on body click without stealing focus from inner inputs or starting a card drag; only `NodeContext::drag_handle` initiates dragging. `GraphCanvas::on_scroll` honors `window.default_prevented()` so inner `ScrollArea`s scroll without zooming the canvas, and `on_pinch` supports native trackpad pinch-to-zoom.
4. **Dynamic Theming**: `ThemeProvider` supports `Fixed`, `SystemAppearance`, custom `Dynamic`, and `ThemeProvider::ui_components()` (tracking `open-gpui-ui-components`'s `ThemeResolver::current_snapshot`).

## 3. Auto Layout

Pass `canvas.measured_node_sizes()` into `jellyflow_layout::LayoutOptions::with_node_sizes(...)`, run `layout_dag` / `layout_tidy_tree` / `layout_mind_map` / `layout_freeform`, and apply `result.into_move_change()` through the canvas or your domain owner. Measured sizes never pollute persistent `Node::size`.
