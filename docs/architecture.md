# Jellyflow Architecture

## 1. Data & Ownership

Jellyflow separates **graph document facts** from **ephemeral view geometry**:

- **Document (`Graph<N, E, P>`)**: Plain serializable `BTreeMap` collections for `nodes`, `ports`, and `edges` with strongly typed payloads `N`, `E`, `P` (defaulting to `()`, with zero mandatory `serde_json` dependency). `Node::size` holds only explicit user-authored sizes (`None` means auto-sized by the UI framework). `Node::z_index` and `Node::group` express layering and spatial backdrop containers without parent-relative coordinate complexity.
- **Unified Uncontrolled & Controlled Mode**:
  - **Uncontrolled**: Use `GraphStore<N, E, P>`, which owns `Graph<N, E, P>`, an incrementally maintained `GraphIndex`, `GraphPolicy`, an optional custom connection validator closure, atomic transactions (`transaction` / `apply_changes` with rollback), a subgraph `GraphClipboard`, and a compact delta `UndoOp` stack (with coalescing keys and `seal_undo_group`).
  - **Controlled / External Domain**: Implement `jellyflow::GraphSource` (plus the minimal `jellyflow_open_gpui::CanvasDataSource` for Open GPUI) directly on your application's `Entity<MyDomain>`. `GraphCanvas<MyDomain>` and `NodeContext<MyDomain>` expose `&MyDomain` with zero copying and zero JSON overhead, while interactions emit plain `Vec<GraphChange>` synchronously.

## 2. Same-Frame Zero-Lag Rendering Loop (Open GPUI)

`GraphCanvas<S>` relies on Open GPUI's `prepaint -> paint` pipeline with zero entity updates during `paint`:

1. **Prepaint & Barrier Flush**: Each visible node view lays out in canonical 1:1 canvas units inside `SubtreeTransform` (when `zoom != 1.0`). `NodeFrameElement` records canonical node bounds and `PortHandle` records node-local port bounds (with bounded zoom-invariant hit targets) into `SceneGeometryBridge`. A post-nodes `GeometryFlushElement` flushes all measured bounds into `CanvasView` and computes fresh post-flush `InteractionPresentation` right at the end of `prepaint` (before `paint` begins).
2. **Layered Paint (`grid -> backdrop -> edges -> foreground -> labels -> overlay -> handles -> HUDs`)**:
   - `grid_layer` paints the cached background grid and captures canvas `ElementGeometry`.
   - `backdrop_nodes` (`z_index < 0`, e.g., `GroupFrame`) paint behind resting edges and let empty-interior left clicks pass through so edge picking and marquee selection work naturally inside groups (zero-drag empty-interior click selects the backdrop group; dragging its header carries contained higher-`z_index` nodes, or hold `Alt`/`Option` to detach).
   - `edge_layer` paints resting edges using Open GPUI's native `PathBuilder::stroke` + `dash_array` (backed by an `EdgeId`-keyed `EdgePathCache` kept hot for stationary edges during drags), backing target arrowheads off cleanly to outer card borders when ports sit inside padding.
   - `foreground_nodes` (`z_index >= 0`) paint real retained Open GPUI views (`TextInput`, `NumberInput`, `Select`, `Button`, `ScrollArea`).
   - `overlay` paints `EdgeAboveNodes` (selected and hovered edges above nodes), post-flush alignment guides, marquee selection box, and live connection preview wire with arrowhead, while registering Capture-phase active drag listeners, hitbox-gated Bubble hover + `MouseExitEvent`, and `window.on_pointer_cancel`.
   - Screen-space interactive handles (4-corner resize handles, floating edge reconnect knobs, orthogonal/smooth-step midpoint bend handles, rejection-reason badges) and floating `MiniMap` / `CanvasControls` HUDs paint above the overlay.
3. **Event Isolation, Callbacks & Input**:
   - Clicking a foreground node body selects and raises the node and focuses the canvas when the child leaves the mouse-down default enabled. Inner inputs can retain focus by preventing that default. In the full node view, `NodeContext::drag_handle` starts card dragging.
   - `Space + Left` pan intercepts in Capture phase so panning works even when starting over a node.
   - In `InputPreset::Blueprint` (`right_button_pan: true`), right-button drag past threshold pans while zero-drag right-click emits `on_context_menu`.
   - `on_context_menu` and `on_wire_drop` are dispatched via `window.defer` outside `GraphCanvas`'s entity update lease, so callbacks may safely read or update `GraphCanvas` without re-entrant borrow panics.
   - Context-menu and idle hover picking match visual layer order: `Port -> Foreground node (z >= 0) -> Edge -> Backdrop node (z < 0) -> Background`.
   - `GraphCanvas::on_scroll` honors `window.default_prevented()` so inner `ScrollArea`s scroll without zooming the canvas, and `on_pinch` supports native trackpad pinch-to-zoom.
4. **Dynamic Theming**: `ThemeProvider` supports `Fixed`, `SystemAppearance` (subscribing via `observe_window_appearance`), custom `Dynamic`, and `ThemeProvider::ui_components()` (tracking `open-gpui-ui-components`'s `ThemeResolver::current` during rendering). Standalone `MiniMap` and `CanvasControls` views observe their bound `GraphCanvas` entity reactively.

## 3. Auto Layout & Alignment

Pass `canvas.measured_node_sizes()` into `jellyflow_layout::LayoutOptions::with_node_sizes(...)`, run `layout_dag` / `layout_tidy_tree` / `layout_mind_map` / `layout_freeform` (which skip backdrop `Node::group` frames by default), and apply `result.into_move_change()` through the canvas or your domain owner. Use `align_nodes`, `distribute_nodes`, and `group_bounds_for_nodes` to align selections or re-wrap group frames after layout. Measured sizes never pollute persistent `Node::size`.
