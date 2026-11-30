# Jellyflow Architecture

## 1. Data & Ownership

`Graph<N, E, P>` stores serializable `BTreeMap` collections of nodes, ports, and edges with typed payloads. `Node::size` stores an explicit user-authored size, and `None` allows the adapter to measure the node. Measured node bounds and node-local port rectangles belong to the ephemeral `CanvasView` cache, outside the document and undo history. `Node::z_index` and `Node::group` describe layers and spatial groups in canvas coordinates. [Graph model](../crates/jellyflow/src/model.rs) · [View cache](../crates/jellyflow/src/view.rs)

In uncontrolled mode, `GraphStore<N, E, P>` owns the document, incremental adjacency index, `GraphPolicy`, optional connection validator, and subgraph clipboard. `transaction` and `apply_changes` roll back failed batches. History stores compact deltas with coalescing keys. `seal_undo_group` ends the current group. [Store](../crates/jellyflow/src/store.rs)

In controlled mode, the application owns the typed domain, implements `GraphSource` to expose read-only graph facts, and applies the synchronous `GraphChange` batches emitted by interaction. Open GPUI also requires `CanvasDataSource` on the domain type so `GraphCanvas<MyDomain>` and `NodeContext<MyDomain>` can work directly with `Entity<MyDomain>` and borrow typed data without a JSON mirror. [Graph source](../crates/jellyflow/src/store.rs) · [GPUI data source](../crates/jellyflow-open-gpui/src/canvas/data.rs)

## 2. Two-Phase Frame Plan

1. **Phase A builds `RenderLayoutPlan` before measurement.** `GraphCanvas::render` uses the latest known geometry to choose the visible backdrop and foreground nodes, overview mode, and offscreen `measure_only_nodes` needed for first-frame fit. It also positions retained screen-space elements such as edge labels, handles, reconnect knobs, and the selected-node toolbar. During prepaint, `NodeFrameElement` records canonical node bounds and `PortHandle` records node-local port bounds in `SceneGeometryBridge`. `SubtreeTransform` scales the retained node views at the current zoom. [Layout plan](../crates/jellyflow/src/scene.rs) · [GPUI rendering](../crates/jellyflow-open-gpui/src/canvas/render.rs)
2. **Phase B builds `EdgePaintPlan` after measurement.** `GeometryFlushElement::prepaint` flushes those bounds into `CanvasView`, recomputes `InteractionPresentation`, and builds the edge plan in `FrameSceneState` before paint starts. Resting and elevated edges, marker backoff, alignment guides, marquee, preview wire, and minimap paint from the post-flush view and presentation in that same frame. When new geometry affects retained chrome, the flush schedules one follow-up redraw through `window.on_next_frame` to align those elements. [Prepaint barrier](../crates/jellyflow-open-gpui/src/scene.rs) · [Minimap paint](../crates/jellyflow-open-gpui/src/minimap.rs)

Paint runs from the grid and custom background through backdrop nodes, resting edges, foreground nodes, labels, elevated edges, the interaction overlay, screen-space handles, and HUDs. Open GPUI uses native `PathBuilder::stroke` and `dash_array`, reuses stationary edge paths during drags, and backs resting target markers off to the card border. Selected and hovered edges paint in `EdgeAboveNodes`. The minimap uses the core `MiniMapProjection` and freezes it for painting and navigation during a drag. [GPUI scene](../crates/jellyflow-open-gpui/src/scene.rs) · [Minimap](../crates/jellyflow-open-gpui/src/minimap.rs)

`CanvasView::pick_layer` checks ports, foreground nodes (`z_index >= 0`), edges, backdrop nodes, then the background. A left click on unoccupied space inside a `GroupFrame` selects it, and a drag there starts a marquee. Dragging the group header carries contained higher-layer nodes. Hold `Alt` or `Option` to move the group on its own. [Layered picking](../crates/jellyflow/src/view.rs) · [Canvas gestures](../crates/jellyflow/src/interaction/mod.rs)

## 3. Input, Camera, and Keyboard Navigation

`CanvasInputSession` owns `CanvasController`, `InputBindings`, and gesture state. The adapter normalizes native pointer, modifier, wheel, pinch, and key events and passes the current `GraphPolicy` and, where needed, a connection validator. The session arbitrates capture, hover, panning, selection, and editing gestures. With the Blueprint preset, a right drag past the threshold pans, and a right click requests a context menu when menus are enabled. The adapter applies the capture effects, graph changes, menu and wire-drop requests, and redraw or tick requests returned in `SessionEffects`. [Headless input](../crates/jellyflow/src/input.rs)

GPUI dispatches active drags in capture, gates idle hover by the canvas hitbox, and lets embedded scroll areas consume scroll events. `FocusArbiter` records `window.focus_claim_revision()` during capture so plain left clicks on the background or a node body can yield to an embedded focus claim, including `NumberInput` focus changes that bypass `prevent_default()`. Canvas-owned gestures such as right or middle panning, `Space` + left panning, and node or handle drags claim canvas focus. `on_context_menu` and `on_wire_drop` run via `window.defer` after the canvas entity update lease ends. [GPUI input](../crates/jellyflow-open-gpui/src/canvas/input.rs) · [Focus arbiter](../crates/jellyflow-open-gpui/src/canvas/focus.rs)

`ViewportAnimator` uses cubic ease-out for the canvas-space viewport center and logarithmic zoom. It applies viewport constraints on every step and lands on the exact constrained target. A nonpositive or non-finite duration applies the target immediately. `CanvasInputSession::on_tick` advances the animator and auto-pan from the host's frame clock. Pan, wheel, pinch, and an explicit `set_viewport` interrupt camera motion. Request another tick only while `needs_tick` is true. [Viewport animation](../crates/jellyflow/src/viewport.rs) · [Session ticks](../crates/jellyflow/src/input.rs)

The GPUI camera commands `fit_view`, `focus_node`, `focus_nodes`, `zoom_by`, and `reset_zoom` are synchronous by default. Use `fit_view_animated`, `focus_node_animated`, `focus_nodes_animated`, or `zoom_by_animated` for an individual transition. Use `with_default_transition(Some(transition))` to opt into a canvas-wide default. `set_viewport` always sets the camera immediately. [Camera commands](../crates/jellyflow-open-gpui/src/canvas/camera.rs) · [Canvas builder](../crates/jellyflow-open-gpui/src/canvas/mod.rs)

`CanvasView::focus_next_node` cycles selectable nodes in reading order, using backdrop groups when foreground candidates are absent. `focus_directional_node` finds the nearest selectable node within 45 degrees of the requested direction. GPUI uses `Tab` and `Shift+Tab` to select and bring nodes into view only when the canvas owns keyboard focus. Arrow keys nudge the selection. Embedded editors keep keyboard handling when they have focus. [Navigation queries](../crates/jellyflow/src/view.rs) · [GPUI shortcuts](../crates/jellyflow-open-gpui/src/canvas/keyboard.rs)

## 4. Composable Open GPUI Extensions

| `GraphCanvas<S>` API | Purpose |
| --- | --- |
| `with_background_variant`, `set_background_variant` | Choose `Lines` (default), `Dots`, `Cross`, or `None`. |
| `with_background_renderer` | Add a custom element above the grid and behind the graph. |
| `with_edge_label_renderer` | Mount interactive edge labels via `EdgeLabelRenderer<S>`. Returning `None` falls back to the text pill for a labeled edge. |
| `with_node_toolbar` | Mount a zoom-invariant `NodeToolbarRenderer<S>` on one selected visible node, with a `ToolbarPlacement` and pixel offset. The canvas hides it during node drag, resize, and overview mode. |
| `with_hud_overlay` | Add a custom `CanvasOverlayRenderer<S>` at a `HudCorner`, alongside built-in `MiniMap` and `CanvasControls`. |
| `with_connection_style` | Style the live connection preview using its origin, snapped target, and connection decision. |

Element renderers receive an `Entity<S>` and a `WeakEntity<GraphCanvas<S>>`. They run during child layout after `GraphCanvas::render` releases its entity update lease. Use element event listeners for actions such as deleting an edge or updating the canvas. Custom labels isolate left clicks and scrolls. Toolbar and HUD wrappers isolate all mouse buttons and scrolls. [Extension slots](../crates/jellyflow-open-gpui/src/canvas/slots.rs)

`ThemeProvider` supports fixed, system-appearance, and custom dynamic palettes. With `ui-components`, `ThemeProvider::ui_components()` tracks the active Open GPUI component theme. Standalone `MiniMap` and `CanvasControls` observe their bound canvas. [Themes](../crates/jellyflow-open-gpui/src/theme.rs) · [Minimap](../crates/jellyflow-open-gpui/src/minimap.rs) · [Controls](../crates/jellyflow-open-gpui/src/controls.rs)

## 5. Auto Layout & Alignment

Pass `canvas.measured_node_sizes()` into `LayoutOptions::with_node_sizes(...)`, run `layout_dag`, `layout_tidy_tree`, `layout_mind_map`, or `layout_freeform`, and apply `result.into_move_change()` through the canvas or your domain owner. These layouts skip backdrop groups by default. Use `align_nodes`, `distribute_nodes`, and `group_bounds_for_nodes` to align selections or recompute group bounds after layout. [Layout crate](../crates/jellyflow-layout/src/lib.rs)

## 6. Building a New UI Adapter

1. Use `GraphStore<N, E, P>` for built-in storage and history, or implement `GraphSource` on the typed application domain and apply `GraphChange` batches there. If you supply a source revision, increment it when graph facts change. [Source contract](../crates/jellyflow/src/store.rs)
2. Keep a `CanvasView` and a `CanvasInputSession` per canvas. Call `sync_graph` and `build_render_layout_plan` to select what to measure. Record canonical node bounds and node-local port rectangles with `set_node_geometry`. Refresh `InteractionPresentation` through the session's controller, then call `build_edge_paint_plan` for the current frame. Use `MiniMapProjection` and `build_minimap_scene` for the minimap. [View API](../crates/jellyflow/src/view.rs) · [Scene API](../crates/jellyflow/src/scene.rs)
3. Translate native events into session calls, implement the capture and release effects, and call `on_cancel` on capture failure or loss. Apply emitted changes synchronously and dispatch menu and wire-drop requests after releasing mutable canvas state. Pass elapsed seconds to `on_tick` while the session requests another frame. Use `animate_viewport_to` to opt into camera motion. [Input API](../crates/jellyflow/src/input.rs)

The immediate-mode mock drives these public APIs with both a `GraphStore` and a controlled typed source. Its frame loop shows how to measure nodes, paint from the new geometry, and handle camera motion, gesture effects, and minimap navigation. [Adapter contract test](../crates/jellyflow/tests/adapter_contract.rs)
