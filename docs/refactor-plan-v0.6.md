# Jellyflow v0.6 Fearless Refactor & Multi-UI Adapter Architecture Plan

> **Target audience**: Autonomous coding agents (Codex) and core maintainers executing the v0.6 structural refactor of `jellyflow` and `jellyflow-open-gpui`.
>
> **Prerequisite baseline**: Start from a clean commit that includes all post-review regression fixes on `fix/post-review-regressions` (workspace 60/60 tests green, showcase 4/4 tests green, zero clippy/rustdoc warnings across `--all-features` and `--no-default-features`).

---

## 1. Executive Summary & Architectural Diagnosis

### 1.1 Measured Baseline Footprint

| Crate / Area | Current Source Size | Health Assessment |
|---|---:|---|
| `crates/jellyflow/src` | 9,002 LOC (12 files) | **Healthy core**: 0 `unsafe`, 0 UI deps, 0 mandatory `serde_json`, microsecond spatial/routing/drag hot paths. Do **not** rewrite from scratch. |
| `crates/jellyflow-layout/src` | 1,656 LOC (7 files) | **Healthy**: deterministic `Dag` / `TidyTree` / `RadialMindMap` / `Freeform` + align/distribute/group wrap. Keep intact. |
| `crates/jellyflow-open-gpui/src` | 5,711 LOC (10 files) | **Overloaded adapter**: `canvas.rs` alone is **2,014 LOC** (`node.rs` 981 LOC, `scene.rs` 757 LOC, `minimap.rs` 547 LOC). Absorbs ~40-50% framework-agnostic logic. |
| `examples/canvas-jellyflow/src` | 2,288 LOC (5 files) | **Clean showcase** (`app.rs` 1,478 LOC); needs upgrades to exercise new v0.6 extension slots. |

### 1.2 Root Causes Motivating This Refactor

Four rounds of adversarial review revealed three structural bottlenecks rather than isolated bugs:

1. **Two-State-Machine Split-Brain (Source of ~80% of Recent P1/P2 Bugs)**
   - Low-level interaction state lives in `jellyflow::CanvasController`, while button disambiguation, capture ownership, and mode gating (`pending_right_click`, `space_held`, `pointer_capture`, `auto_pan_active`) live as ad-hoc fields on `jellyflow_open_gpui::GraphCanvas`.
   - Every subtle bug (`pending_right_click` leaking across mouse chords, `Space` latching on window deactivation or modified chords, `on_blur` cancelling Blueprint right-drag over `TextInput`, host-eaten `mouse_up`, `Blueprint` vs `connect_on_click` drift) occurred in the seam between those two state machines.
2. **Framework-Agnostic Scene & MiniMap Math Trapped Inside Open GPUI**
   - `canvas.rs` (lines 1512-1865) manually computes node culling, startup `measuring_for_fit` offscreen discovery, live drag/resize projection, normalized origin transforms, backdrop vs foreground partitioning, `28px` resize-handle collision guards, visible edge filtering, bend-handle projection, and `48px`/`14px` tangent-inset reconnect knobs.
   - `scene.rs` independently re-iterates visible edges to classify resting vs `EdgeAboveNodes` and compute target arrowhead backoff from measured port bounds vs node rectangles.
   - `minimap.rs` implements `MiniMapProjection` (world bounds union, aspect-preserving scale, centering offset, frozen-projection drag inverse) tied only to `open_gpui::Bounds<Pixels>`.
   - `canvas.rs::emit_context_menu` duplicates the visual layer picking order (`Port -> Foreground node -> Edge -> Backdrop node -> Background`) already implicit in `CanvasController`.
   - Building a second native adapter (`jellyflow-egui`, `jellyflow-iced`, `jellyflow-web`) today would force copying 2,000+ LOC of error-prone geometry and gesture logic.
3. **Hardcoded Product Chrome vs Composable `xyflow`-Grade Primitives**
   - Compared against `xyflow` (`@xyflow/system` + `@xyflow/react`), `jellyflow` already wins decisively on core cleanliness and large-graph performance, but trails in composable UI extension slots:
     - Edge labels are hardcoded to plain-text pills (no interactive `EdgeLabelRenderer`).
     - Selected nodes have no floating `NodeToolbar` / overlay slot.
     - Background rendering is hardcoded to minor/major lines (no `Dots` / `Cross` / `None` / custom background).
     - Camera transitions (`fit_view`, `focus_node`, `focus_nodes`, `zoom_by`) are instant jumps only (no smooth `ViewportAnimator`).
     - No keyboard node-focus traversal (`Tab` / `Shift+Tab` / directional focus) or basic accessibility semantics on mounted node frames.

### 1.3 Target v0.6 Architecture

```
+-----------------------------------------------------------------------------+
|  Headless Engine: `crates/jellyflow` (0 unsafe, 0 UI deps, 0 serde_json)    |
|  - Document & Store: Graph<N,E,P>, GraphSource, GraphStore, GraphChange     |
|  - Spatial View: CanvasView, HierarchicalSpatialIndex, Routing              |
|  - [NEW] Scene & Projection (`scene.rs`):                                   |
|      CanvasHitTarget + pick_layer, RenderLayoutPlan, EdgePaintPlan,         |
|      MiniMapProjection + MiniMapScene                                       |
|  - [NEW] Input & Arbitration (`input.rs`):                                  |
|      InputPreset, WheelMode, InputBindings, PointerButton, ModifiersState,  |
|      CanvasInputSession (single authoritative gesture state machine)        |
|  - [NEW] Camera Transitions (`viewport.rs` / `animation.rs`):               |
|      ViewportTransition, ViewportAnimator (cubic ease-out, zero idle ticks) |
|  - [NEW] Keyboard Navigation (`view.rs`):                                   |
|      focus_next_node, focus_directional_node                                |
+-------------------------------------+---------------------------------------+
                                      |
          Thin, strictly idiomatic UI adapter contract (<2,500 LOC)
                                      v
+-----------------------------------------------------------------------------+
|  Native Adapter: `crates/jellyflow-open-gpui` (modular, <500 LOC/file)      |
|  - `canvas/mod.rs`: GraphCanvas<S> facade, builders, public commands        |
|  - `canvas/focus.rs`: FocusArbiter (`focus_claim_revision` + yield rules)   |
|  - `canvas/input.rs`: GPUI event -> CanvasInputSession -> SessionEffects    |
|  - `canvas/render.rs`: Two-phase RenderLayoutPlan + GeometryFlushElement    |
|  - `canvas/chrome.rs`: BackgroundVariant, EdgeLabelRenderer, NodeToolbar,   |
|                        HUD/Overlay slots, MiniMap & CanvasControls mounting |
|  - `node/{mod.rs, registry.rs, card.rs, group_frame.rs}`                    |
+-----------------------------------------------------------------------------+
```

---

## 2. Non-Negotiable Architectural Invariants

Codex **must preserve every invariant below** across all waves. Any violation is a P0 regression.

1. **Synchronous, UI-Free Core**
   - `crates/jellyflow` (`--no-default-features`) and `crates/jellyflow-layout` must remain `#![deny(unsafe_code)]`, strictly synchronous (`&self` / `&mut self`, zero `Rc<RefCell>`), and free of `open-gpui`, `egui`, `iced`, `winit`, or `serde_json`.
2. **Same-Frame Zero-Lag Prepaint Flush (Two-Phase Frame Plan)**
   - **CRITICAL**: Never compute final painted edge paths only during `GraphCanvas::render()`!
   - Open GPUI executes `render()` -> `prepaint()` (nodes and ports measure into `SceneGeometryBridge`) -> `GeometryFlushElement::prepaint()` (flushes measurements into `CanvasView` and refreshes post-flush `InteractionPresentation`) -> `paint()` (grid, backdrop, edges, foreground, labels, overlay, handles, minimap).
   - Therefore scene planning MUST be split into **two explicit phases**:
     - **Phase A (`RenderLayoutPlan`)**: computed in `render()` to decide which retained nodes to mount (including `measure_only` nodes for first-frame fit), overview mode, backdrop vs foreground split, and screen-space DOM/element chrome (`edge_labels`, `resize_handles`, `bend_handles`, `reconnect_knobs`, `node_toolbar`).
     - **Phase B (`EdgePaintPlan`)**: computed **after** `GeometryFlushElement::prepaint()` (or during `edge_layer` paint from the post-flush `CanvasView` + `FrameSceneState::presentation`) so resting edges, `EdgeAboveNodes`, target marker backoff, alignment guides, marquee, preview wire, and `MiniMap` all render with **zero 1-frame lag** from post-flush geometry.
   - Whenever `GeometryFlushElement::prepaint()` detects that measured sizes changed while element-level chrome (labels, handles, knobs, or node toolbar) is visible, schedule exactly one `window.on_next_frame` redraw so chrome aligns cleanly without spinning.
3. **Zero Idle Frame Scheduling**
   - Static canvases must settle to `!visual.frame_scheduled()` within at most 2 frames.
   - `ViewportAnimator` and auto-pan must ONLY schedule `on_next_frame` while active, and stop immediately upon completion, cancellation, or user input interruption.
4. **Backwards-Compatible Synchronous Camera Defaults**
   - Existing methods (`fit_view`, `focus_node`, `focus_nodes`, `zoom_by`, `reset_zoom`, `set_viewport`) must remain **synchronous/instant by default** so existing callers and deterministic unit tests do not break.
   - Smooth transitions are opt-in via dedicated animated APIs (`fit_view_animated`, `focus_node_animated`, `focus_nodes_animated`, `zoom_by_animated`) and an opt-in `with_default_transition(Option<ViewportTransition>)` builder (default `None`).
5. **Re-Entrancy-Safe Callbacks**
   - All user callbacks (`on_context_menu`, `on_wire_drop`, custom overlay/toolbar callbacks) that may inspect or mutate `GraphCanvas` must continue to dispatch safely outside `GraphCanvas`'s entity update lease (via `window.defer` or standalone element listeners).
6. **Zero-JSON Strongly Typed Controlled & Uncontrolled Modes**
   - `GraphCanvas<S: CanvasDataSource>` must continue to work directly over `GraphStore<N, E, P>` and custom external domain entities without `serde_json::Value` mirrors.
7. **Open GPUI Focus & Multi-Button Contract**
   - Remember `open_gpui::Div::paint_mouse_listeners` auto-focuses `.track_focus` children and sets `window.prevent_default()` on **any** `MouseButton` (including Right and Middle), while `open_gpui_ui_components::NumberInput` outer containers call `window.focus(&input, cx)` **without** calling `prevent_default()` or `stop_propagation()`.
   - Preserve `pre_bubble_focus_rev = window.focus_claim_revision()` in `capture_any_mouse_down`, `yield_to_child_focus = false` for all canvas-owned gestures (Right/Middle/Space+Left/drag/port/resize/reconnect/bend), and `yield_to_child_focus = true` for `NodeCard` body select and plain Left background clicks.

---

## 3. Wave-by-Wave Implementation Plan

Execute Waves 1 through 6 sequentially. Commit each wave independently with Conventional Commits only after **all verification gates in Section 5 pass**.

---

### Wave 1: Framework-Neutral Scene Planning, Layered Picking & MiniMap Projection (`crates/jellyflow`)

**Goal**: Move all framework-independent geometry projection, layer picking, render/paint planning, and minimap math into `crates/jellyflow` so every UI adapter shares one authoritative implementation.

#### Files to Create / Modify
- **Create** `crates/jellyflow/src/scene.rs`
- **Modify** `crates/jellyflow/src/view.rs` (add `pick_layer`, helper hooks if needed)
- **Modify** `crates/jellyflow/src/lib.rs` (declare `pub mod scene;` and re-export public types)
- **Modify** `crates/jellyflow/tests/headless_engine.rs` (comprehensive unit tests)

#### Detailed Specifications

1. **Authoritative Layered Hit Picking (`CanvasHitTarget` & `CanvasView::pick_layer`)**
   ```rust
   #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
   pub enum CanvasHitTarget {
       Port(PortId),
       ForegroundNode(NodeId),
       Edge(EdgeId),
       BackdropNode(NodeId),
       Background,
   }
   ```
   - Add `CanvasView::pick_layer<S: GraphSource + ?Sized>(&self, source: &S, view_point: ViewPoint, port_radius_px: f32, edge_radius_px: f32) -> CanvasHitTarget`.
   - Exact priority order matching visual paint layering:
     `Port (within port_radius_px or measured hit box) -> ForegroundNode (z_index >= 0) -> Edge (within edge_radius_px) -> BackdropNode (z_index < 0) -> Background`.
   - Also expose `pick_layer_with_port_filter(...)` if needed by custom callers.
   - Update `CanvasController` idle hover picking to use the exact same priority semantics (or reuse `pick_layer`).

2. **Phase A: `RenderLayoutPlan` (`CanvasView::build_render_layout_plan`)**
   - Input config struct:
     ```rust
     #[derive(Debug, Clone, Copy, PartialEq)]
     pub struct RenderLayoutOptions {
         pub viewport_size: ViewSize,
         pub cull_margin_px: f32,               // default 128.0
         pub include_unmeasured_offscreen: bool,// true when fit_on_first_frame is armed
         pub overview_zoom_threshold: Option<f32>,
         pub min_resize_handle_extent_px: f32,  // default 28.0
         pub reconnect_knob_min_span_px: f32,   // default 48.0
         pub reconnect_knob_inset_px: f32,      // default 14.0
     }
     ```
   - Output structs (plain, cloneable, UI-agnostic):
     - `NodeLayer`: `Backdrop` (`z_index < 0`) | `Foreground` (`z_index >= 0`) | `MeasureOnly`.
     - `NodeLayoutItem`:
       - `id: NodeId`
       - `layer: NodeLayer`
       - `pos: CanvasPoint` (display pos with live drag/resize applied)
       - `canonical_pos: CanvasPoint` (pre-drag canonical pos for measurement registration, or live resize pos)
       - `origin: (f32, f32)` (already sanitized/normalized)
       - `explicit_size: Option<CanvasSize>` (live resize size or `node.size`)
       - `known_size: CanvasSize` (live resize / explicit / measured / default)
       - `screen_top_left: ViewPoint`
       - `screen_size: ViewSize` (`known_size * zoom`)
       - `z_index: i32`
       - `selected: bool`
       - `resizable: bool`
       - `group: bool`
     - `ResizeHandleItem { node: NodeId, handle: ResizeHandle, screen_pos: ViewPoint }` (4 corners when `selected && resizable && !overview_mode && screen_size >= min_resize_handle_extent_px`).
     - `EdgeLabelItem { edge: EdgeId, screen_pos: ViewPoint, selected: bool, hovered: bool, has_bend_handle: bool }` (note: keep `edge: EdgeId` so adapters can look up label/data without cloning strings prematurely if using a custom renderer, plus optional `label: Option<String>` or look up from `source`!).
     - `BendHandleItem { edge: EdgeId, screen_pos: ViewPoint, has_custom_center: bool }`.
     - `ReconnectKnobItem { edge: EdgeId, endpoint: EdgeEndpoint, screen_pos: ViewPoint }`.
     - `RenderLayoutPlan`:
       - `viewport: ViewportTransform`
       - `overview_mode: bool`
       - `backdrop_nodes: Vec<NodeLayoutItem>`
       - `foreground_nodes: Vec<NodeLayoutItem>`
       - `measure_only_nodes: Vec<NodeLayoutItem>`
       - `resize_handles: Vec<ResizeHandleItem>`
       - `edge_labels: Vec<EdgeLabelItem>`
       - `bend_handles: Vec<BendHandleItem>`
       - `reconnect_knobs: Vec<ReconnectKnobItem>`
       - Helper `has_edge_chrome(&self) -> bool`.
   - Note on `normalized_origin`: move the NaN/clamping origin normalizer cleanly into `jellyflow` (single source of truth instead of duplicating it in `canvas.rs` and `view.rs`).

3. **Phase B: `EdgePaintPlan` (`CanvasView::build_edge_paint_plan`)**
   - Called **after** `prepaint` flush using fresh `CanvasView` + `InteractionPresentation`.
   - Computes visible edges, skips `presentation.connection_preview.reconnecting_edge`, resolves stationary vs moved/bending route cleanly (reusing `resolve_edge_if_moved` / `resolve_edge_with_route`), computes `target_marker_backoff_px` (when target port bounds sit strictly inside target node rect, identical to current `scene.rs` logic!), and partitions into:
     - `resting_edges: Vec<EdgePaintItem>` (painted below foreground nodes)
     - `elevated_edges: Vec<EdgePaintItem>` (selected or hovered — `EdgeAboveNodes`, painted above foreground nodes)
   - Each `EdgePaintItem` contains: `edge: EdgeId`, `selected: bool`, `hovered: bool`, `target_marker_backoff_px: f32`, `path: Cow<'a, EdgePath>` (or `CachedEdgeRoute` / `EdgePath` clone only for dynamically moved edges — **critical perf note**: avoid cloning `EdgePath` for stationary edges! Either return `EdgePaintPlan` referencing `&CanvasView` via an iterator/closure `for_each_paint_edge` OR store `EdgePathSource::Cached(EdgeId)` vs `EdgePathSource::Dynamic(EdgePath)` so stationary edges do **zero allocations**!).
   - **Performance requirement**: Prefer `EdgePathRef::Cached(EdgeId)` + `EdgePathRef::Dynamic(EdgePath)` inside `EdgePaintItem` so large graphs with 2,000+ stationary edges incur **zero path clones per frame**!

4. **Framework-Neutral MiniMap Projection (`MiniMapProjection` & `MiniMapScene`)**
   - Plain structs in `crates/jellyflow/src/scene.rs`:
     - `MiniMapProjection`: `world: CanvasRect`, `panel_rect: ViewRect`, `scale: f32`, `offset_x: f32`, `offset_y: f32`.
     - `MiniMapProjection::build(world: CanvasRect, panel_rect: ViewRect, padding_px: f32) -> Option<Self>`
     - `world_bounds<S: GraphSource + ?Sized>(source: &S, view: &CanvasView, presentation: &InteractionPresentation, canvas_viewport_size: ViewSize) -> Option<CanvasRect>` (union of all non-hidden node rects with live drag/resize + visible canvas viewport rect, expanded with sensible margin).
     - `canvas_to_minimap(&self, pt: CanvasPoint) -> ViewPoint`
     - `canvas_rect_to_minimap(&self, rect: CanvasRect) -> ViewRect`
     - `minimap_to_canvas(&self, pt: ViewPoint) -> CanvasPoint`
     - `viewport_pan_for_center(&self, target_canvas_center: CanvasPoint, viewport: ViewportTransform, canvas_viewport_size: ViewSize) -> CanvasPoint`
     - `MiniMapScene`: pre-projected `groups: Vec<MiniMapNodeRect>`, `nodes: Vec<MiniMapNodeRect>`, `edges: Vec<(ViewPoint, ViewPoint)>`, `viewport_rect: ViewRect` computed via `build_minimap_scene(...)`.

#### Wave 1 Acceptance Criteria
- All new types live in `crates/jellyflow/src/scene.rs` with 0 UI deps.
- Unit tests verify:
  - `pick_layer` exact 5-tier precedence (`Port > Foreground > Edge > Backdrop > Background`).
  - `RenderLayoutPlan` partitions backdrop/foreground/measure-only, applies live drag & resize deltas, respects `min_resize_handle_extent_px`, and computes tangent-inset reconnect knobs accurately.
  - `EdgePaintPlan` classifies `resting_edges` vs `elevated_edges`, hides `reconnecting_edge`, computes target arrowhead backoff identically to existing behavior, and uses `EdgePathRef::Cached` for stationary edges.
  - `MiniMapProjection` round-trips `canvas_to_minimap` <-> `minimap_to_canvas` within `< 1e-3` and computes exact viewport pan offsets during frozen-projection drag.
- Existing `crates/jellyflow/benches/engine_bench.rs` builds and runs with no hot-path regression.

---

### Wave 2: Unified Headless Input Policy & Gesture Arbitrator (`crates/jellyflow`)

**Goal**: Eliminate the two-state-machine split-brain by lifting `InputPreset`, `WheelMode`, `InputBindings`, and pointer/button/keyboard gesture arbitration into a single pure-Rust `CanvasInputSession` inside `crates/jellyflow`.

#### Files to Create / Modify
- **Create** `crates/jellyflow/src/input.rs`
- **Modify** `crates/jellyflow/src/lib.rs` (export `pub mod input;` and re-export types)
- **Modify** `crates/jellyflow/tests/headless_engine.rs` (plus add adversarial state-machine invariant test suite)

#### Detailed Specifications

1. **Framework-Neutral Input Primitives (`crates/jellyflow/src/input.rs`)**
   ```rust
   #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
   pub enum PointerButton { Left, Middle, Right }

   #[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
   pub struct ModifiersState {
       pub shift: bool,
       pub alt: bool,
       pub control: bool,
       pub meta: bool,
       /// Platform command modifier (`Cmd` on macOS, `Ctrl` elsewhere).
       pub secondary: bool,
   }

   impl ModifiersState {
       #[must_use]
       pub const fn any(&self) -> bool {
           self.shift || self.alt || self.control || self.meta || self.secondary
       }

       /// True when ONLY the platform secondary modifier is pressed (no Shift/Alt/opposite Ctrl|Meta).
       #[must_use]
       pub const fn only_secondary(&self) -> bool {
           self.secondary && !self.shift && !self.alt && !(self.control && self.meta)
       }
   }
   ```
   - Move `InputPreset` (`Mouse`, `Trackpad`, `Dify`, `Blueprint`), `WheelMode` (`Zoom`, `Pan`), and `InputBindings` from `jellyflow-open-gpui/src/theme.rs` into `crates/jellyflow/src/input.rs`.
   - `InputBindings::selection_mode(&self, mods: ModifiersState) -> SelectionMode`.
   - `InputBindings::sync_interaction_config(&self, config: &mut InteractionConfig)` so `connect_on_click` never drifts out of sync with `InputPreset` (preserving the Wave 7 invariant that `with_input_preset` / `with_input_bindings` overrides `connect_on_click` unless explicitly configured afterward!).

2. **Typed Gesture Arbitrator: `CanvasInputSession`**
   - Owns (or composes with) `CanvasController` so callers have ONE authoritative state machine:
     ```rust
     #[derive(Debug, Clone)]
     pub struct CanvasInputSession {
         controller: CanvasController,
         bindings: InputBindings,
         has_custom_bindings: bool,
         space_held: bool,
         right_press: Option<PendingRightPress>,
         captured_button: Option<PointerButton>,
         context_menu_enabled: bool,
         // Optional Wave 3: viewport_animator: ViewportAnimator
     }
     ```
   - Exposes clean, deterministic methods corresponding to every UI framework event:
     - `on_canvas_pointer_down(source, view, button, pos, mods, policy) -> SessionEffects`
     - `on_node_select_down(source, view, node_id, mods, policy) -> SessionEffects`
     - `on_node_drag_down(source, view, node_id, pos, mods, policy) -> SessionEffects`
     - `on_port_pointer_down(source, view, port_id, pos, policy, validator) -> SessionEffects`
     - `on_resize_handle_down(source, view, node_id, handle, pos, policy) -> SessionEffects`
     - `on_edge_reconnect_down(source, view, edge_id, endpoint, pos, policy) -> SessionEffects`
     - `on_edge_bend_down(source, view, edge_id, pos, policy) -> SessionEffects`
     - `on_pointer_move(source, view, pos, viewport_size, policy, validator) -> SessionEffects`
     - `on_pointer_up(source, view, button: Option<PointerButton>, pos, policy, validator) -> SessionEffects`
     - `on_pointer_leave() -> SessionEffects`
     - `on_cancel() -> SessionEffects` (window blur / deactivation / OS pointer cancel / capture lost)
     - `on_wheel(view, delta_px: ViewDelta, pos: ViewPoint, mods: ModifiersState) -> SessionEffects`
     - `on_pinch(view, scale_factor: f32, pos: ViewPoint) -> SessionEffects`
     - `on_space_key_down(mods: ModifiersState) -> bool` (latches `space_held` ONLY when `!mods.any()` and `bindings.space_left_pan`)
     - `on_space_key_up()`
     - `should_intercept_canvas_left_down(&self) -> bool` (`self.space_held && self.bindings.space_left_pan`)
     - `on_key_action(source, view, action: CanvasKeyAction, policy) -> SessionEffects`
     - `on_tick(source, view, dt_secs, viewport_size, policy, validator) -> SessionEffects`
   - Typed `SessionEffects`:
     ```rust
     #[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
     pub enum PointerCaptureEffect {
         #[default]
         NoChange,
         Capture(PointerButton),
         Release,
     }

     #[derive(Debug, Clone, Copy, PartialEq)]
     pub struct ContextMenuRequest {
         pub target: CanvasHitTarget,
         pub canvas_pos: CanvasPoint,
         pub view_pos: ViewPoint,
     }

     #[derive(Debug, Default)]
     pub struct SessionEffects {
         pub capture: PointerCaptureEffect,
         pub changes: Vec<GraphChange>,
         pub dropped_wire: Option<WireDrop>,
         pub context_menu: Option<ContextMenuRequest>,
         pub needs_tick: bool,
         pub needs_redraw: bool,
     }
     ```
   - **Invariant rules encoded directly inside `CanvasInputSession`**:
     - **Single-owner pointer capture**: If `self.captured_button.is_some()` (a held gesture is already active), secondary button presses (e.g., Right while Left-dragging, Left while Right-panning) NEVER clobber or hijack ownership; `on_pointer_up` only releases when `button` is `None` or matches `self.captured_button`!
     - **Blueprint Right-Click vs Right-Drag Pan**: When `bindings.right_button_pan && context_menu_enabled`, `Right` down captures `PointerButton::Right` and arms `right_press = Some(start_pos)`. Once `on_pointer_move` exceeds `config.canvas_drag_threshold_px`, promote seamlessly into `CanvasController::on_canvas_pointer_down(..., CanvasPressAction::Pan, ...)` + immediately apply move delta so there is zero jump; if released before threshold, emit `ContextMenuRequest` resolved via `CanvasView::pick_layer(...)` and release capture!
     - **Click-to-Connect Right-Click Cancel**: If `controller.is_connecting()` in `ClickArmed` phase (not pointer-captured) and user right-clicks, cancel click-to-connect cleanly BEFORE starting Blueprint right-drag / context menu!
     - **Escape Semantics**: Cancels `right_press` if armed, otherwise forwards `CanvasKeyAction::Escape` to `CanvasController` and emits `PointerCaptureEffect::Release` if anything was captured.
     - **`on_cancel()`**: Clears `right_press`, `space_held`, `captured_button`, cancels `CanvasController`, and emits `PointerCaptureEffect::Release`.
     - **Backward compatibility**: Keep `CanvasController` public and unchanged for low-level direct callers! `CanvasInputSession` wraps `CanvasController` and exposes `controller()` / `controller_mut()` accessors.

#### Wave 2 Acceptance Criteria
- All Blueprint / Trackpad / Mouse / Dify input policies and pointer chording rules live in `crates/jellyflow/src/input.rs`.
- Add a deterministic adversarial state-machine test in `crates/jellyflow/tests/headless_engine.rs` running at least 500 pseudo-random (fixed-seed LCG, zero external crate needed) gesture sequences across all 4 `InputPreset`s verifying:
  - `session.captured_button().is_some() == (session.has_pending_right_click() || session.controller().is_pointer_captured())` after every event.
  - `on_cancel()` always leaves `captured_button == None`, `space_held == false`, `controller.is_idle()`.
  - Multi-button chord sequences (Left down -> Right down -> Right up -> Left up, Right down -> Left down -> Left up -> Right move/up, Space+Alt down -> Space up) preserve ownership identically to Wave 7 GPUI tests.

---

### Wave 3: Smooth Camera Transitions (`ViewportAnimator`) & Keyboard Focus Navigation (`crates/jellyflow`)

**Goal**: Close two key product-polish gaps vs `xyflow` directly inside the headless engine so every UI adapter gets smooth eased camera motion and keyboard node navigation for free.

#### Files to Create / Modify
- **Modify** `crates/jellyflow/src/viewport.rs` (add `ViewportTransition`, `ViewportAnimator`)
- **Modify** `crates/jellyflow/src/view.rs` (add `focus_next_node`, `focus_directional_node`)
- **Modify** `crates/jellyflow/src/input.rs` (wire `ViewportAnimator` into `CanvasInputSession::on_tick`, auto-cancel animation on user pan/zoom/wheel/pinch)
- **Modify** `crates/jellyflow/src/lib.rs` (re-export `ViewportTransition`, `ViewportAnimator`)
- **Modify** `crates/jellyflow/tests/headless_engine.rs` (unit tests)

#### Detailed Specifications

1. **Smooth Camera Transitions (`ViewportTransition` & `ViewportAnimator`)**
   ```rust
   #[derive(Debug, Clone, Copy, PartialEq)]
   pub struct ViewportTransition {
       pub duration_secs: f32,
   }

   impl ViewportTransition {
       pub const INSTANT: Self = Self { duration_secs: 0.0 };
       pub const FAST: Self = Self { duration_secs: 0.18 };
       pub const SMOOTH: Self = Self { duration_secs: 0.28 };

       #[must_use]
       pub const fn millis(ms: u32) -> Self {
           Self { duration_secs: (ms as f32) * 0.001 }
       }
   }
   ```
   - `ViewportAnimator`:
     - Uses **log-zoom interpolation** (`zoom(t) = z0 * (z1 / z0).powf(eased)`) and **cubic ease-out** (`1.0 - (1.0 - t).powi(3)`) while interpolating the **canvas-space viewport center** linearly (this avoids the curved "swoop" artifact of naive pan+zoom linear interpolation!).
     - Clamps final viewport through `ViewportConstraints` on every step and snaps cleanly to exact `target` when `elapsed >= duration_secs`.
     - If `duration_secs <= 0.0` or `!duration_secs.is_finite()` or `from == to`, snaps immediately without becoming active (`is_active() == false`, zero animation frames scheduled).
     - `CanvasInputSession::animate_viewport_to(view, target, transition) -> SessionEffects`: starts animation and sets `needs_tick = animator.is_active()`, `needs_redraw = true`.
     - **Interrupt-on-input**: Any user pan start, wheel zoom/pan, pinch zoom, or explicit instant `set_viewport` cancels the active `ViewportAnimator` immediately.
     - `CanvasInputSession::on_tick(...)` advances both edge auto-pan AND `ViewportAnimator`, returning `needs_tick = auto_pan_active || animator.is_active()`.

2. **Keyboard Node Navigation (`CanvasView`)**
   - `CanvasView::focus_next_node<S: GraphSource + ?Sized>(&self, source: &S, policy: &GraphPolicy, reverse: bool) -> Option<NodeId>`:
     - Deterministic reading order: non-hidden, selectable foreground nodes first sorted by `(quantized_row_y, x, id)` (or backdrop groups if no foreground nodes exist).
     - Cycles cleanly from currently focused/selected node forward (`reverse = false`) or backward (`reverse = true`).
   - `CanvasView::focus_directional_node<S: GraphSource + ?Sized>(&self, source: &S, policy: &GraphPolicy, dx: f32, dy: f32) -> Option<NodeId>`:
     - Picks nearest selectable node in the directional half-plane/cone `(dx, dy)` from the current selected node's center (for Arrow-key / keyboard spatial navigation).

#### Wave 3 Acceptance Criteria
- Tests verify:
  - `ViewportAnimator` log-zoom + center interpolation starts at `from`, stays monotonic, respects `ViewportConstraints`, finishes at exact `to`, and sets `is_active() == false` on completion.
  - Non-finite / zero durations snap immediately with `needs_tick == false`.
  - User wheel/pan/pinch interrupts an active transition immediately.
  - `focus_next_node` cycles deterministically through all selectable nodes (forward & reverse) skipping hidden/unselectable nodes; `focus_directional_node` selects the geometrically nearest neighbor in each cardinal direction.

---

### Wave 4: Fearless Decomposition of `jellyflow-open-gpui`

**Goal**: Eliminate the 2,014-line `canvas.rs` God View and 981-line `node.rs`, replace all duplicated GPUI scene/input/minimap code with Wave 1-3 headless primitives, and enforce a strict `<500 LOC` readability budget per file.

#### Target Module Layout (`crates/jellyflow-open-gpui/src/`)
- `lib.rs`: unchanged public crate surface (+ re-exports of `jellyflow::{InputBindings, InputPreset, WheelMode, ViewportTransition}` so downstream imports stay seamless).
- `canvas/mod.rs` (~300-400 LOC):
  - `GraphCanvas<S>` struct definition (now holds `session: Rc<RefCell<CanvasInputSession>>` instead of `controller` + `input` + `has_custom_input_bindings` + `pending_right_click` + `space_held`!).
  - Constructors, builders (`with_theme_provider`, `with_input_preset`, `with_input_bindings`, `with_interaction_config`, `with_viewport_constraints`, `with_minimap`, `with_controls`, `with_overview_zoom_threshold`, `with_on_wire_drop`, `with_on_context_menu`, `with_edge_style`, `with_default_transition`, etc.).
  - Public imperative API (`viewport`, `set_viewport`, `fit_view`, `fit_view_animated`, `focus_node`, `focus_node_animated`, `focus_nodes`, `focus_nodes_animated`, `zoom_by`, `zoom_by_animated`, `reset_zoom`, `apply_changes`, `undo`, `redo`, `copy_selection`, `paste_clipboard`, `duplicate_selection`, `select_all`, `clear_selection`, `node_port_state`, etc.).
  - `CanvasDataSource` trait & blanket impl for `GraphStore<N, E, P>`.
- `canvas/focus.rs` (~100-140 LOC):
  - `FocusArbiter` struct owning `focus_handle: FocusHandle` and `pre_bubble_focus_rev: u64`.
  - Methods: `record_capture_revision(window)`, `child_claimed_focus(window) -> bool`, `prepare_pointer_down(yield_to_child_focus, window, cx) -> bool` (exact verified Open GPUI invariant!).
- `canvas/input.rs` (~300-350 LOC):
  - Translates Open GPUI events (`MouseButton` -> `jellyflow::PointerButton`, `Modifiers` + `&App` -> `jellyflow::ModifiersState`, `ScrollEvent`, `PinchEvent`, `KeyDownEvent`, `KeyUpEvent`, `PointerCancelEvent`) into `CanvasInputSession`.
  - Single `apply_session_effects(effects, window, cx)` executor handling:
    - `PointerCaptureEffect::Capture(btn)` / `Release` via `PointerCaptureHandle`
    - `self.source.update(cx, ...)` for `effects.changes`
    - `window.defer` dispatch for `effects.dropped_wire` and `effects.context_menu`
    - Unified `on_next_frame` tick scheduling (`auto_pan` + `ViewportAnimator`)
    - `cx.notify()` when `effects.needs_redraw || !effects.changes.is_empty()`
  - Shortcut dispatch (`Cmd/Ctrl+Z`, `Cmd/Ctrl+Shift+Z`/`Y`, `Cmd/Ctrl+C/V/D/A/0/+/-`, `Delete`/`Backspace`, `Escape`, Arrow nudge, `Tab`/`Shift+Tab` node focus traversal) guarded strictly by `window.default_prevented() || ev.prefer_character_input || !focus_handle.is_focused(window)`.
- `canvas/render.rs` (~300-380 LOC):
  - Calls `view.build_render_layout_plan(...)` (Phase A) to mount `backdrop_nodes`, `foreground_nodes`, `measure_only_nodes`, `edge_labels`, `resize_handles`, `reconnect_knobs`, `bend_handles`.
  - Mounts `GeometryFlushElement` (Phase B barrier) which flushes `SceneGeometryBridge`, computes post-flush `InteractionPresentation` + `EdgePaintPlan` into `FrameSceneState`, and schedules 1-frame follow-up notify only when needed.
  - Composes final layered `div()` cleanly via `canvas/chrome.rs` helpers.
- `canvas/chrome.rs` (~150-220 LOC):
  - Mounting built-in & custom HUD overlays, `NodeToolbar`, `EdgeLabel`, rejection badge, resize/reconnect/bend handles.
- `scene.rs` (~350-450 LOC, shrunk from 757 LOC):
  - Pure Open GPUI `Element` / `canvas` painters consuming `FrameSceneState` (`EdgePaintPlan` + `InteractionPresentation`): `GeometryFlushElement`, `render_grid_layer`, `render_edge_layer`, `render_overlay`, and handle/badge elements.
- `minimap.rs` (~280-350 LOC, shrunk from 547 LOC):
  - Deletes local `MiniMapProjection` math; delegates entirely to `jellyflow::MiniMapProjection` + `jellyflow::build_minimap_scene`.
- `node/` (split 981-line `node.rs` cleanly):
  - `node/mod.rs` (re-exports + `NodeFrameElement`)
  - `node/registry.rs` (`PortDef`, `NodeDef`, `NodeRegistry` + ranked `search()`)
  - `node/context.rs` (`NodeContext<S>`)
  - `node/widgets.rs` (`NodeCard`, `GroupFrame`)
- `theme.rs`:
  - Removes duplicate `InputPreset`, `WheelMode`, `InputBindings` definitions and `pub use jellyflow::{InputBindings, InputPreset, WheelMode};` instead!

#### Wave 4 Acceptance Criteria
- Every source file under `crates/jellyflow-open-gpui/src/` is cleanly scoped and maintainable (target `<500 LOC` per file; no file >600 LOC).
- Zero duplicated `pending_right_click`, `space_held`, `MiniMapProjection`, `normalized_origin`, or `pick_layer` logic inside `jellyflow-open-gpui`.
- **100% of existing 60 workspace tests and 4 showcase tests pass unchanged** (proving zero behavioral regression!).

---

### Wave 5: Composable Product Extension Slots (`xyflow`-Grade Ergonomics in `jellyflow-open-gpui`)

**Goal**: Add the high-leverage composable extension primitives that close the remaining DX/product gap vs `xyflow`, without breaking zero-config defaults.

#### Features & APIs to Implement

1. **Background Variants (`BackgroundVariant` & Custom Background Slot)**
   - In `crates/jellyflow-open-gpui/src/theme.rs` (and `edge.rs` / `scene.rs`):
     ```rust
     #[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
     pub enum BackgroundVariant {
         #[default]
         Lines,
         Dots,
         Cross,
         None,
     }
     ```
   - Add `pub background_variant: BackgroundVariant` to `GraphTheme` (default `Lines`, preserving existing visual appearance!).
   - Extend `GridPathCache` to cache GPU paths for `Lines`, `Dots` (filled circles/rects with zoom-adaptive LOD), and `Cross` (plus-sign crosshairs at grid intersections), keyed by `(viewport_sig, variant)`.
   - Optionally add `GraphCanvas::with_background_variant(BackgroundVariant)` override builder.

2. **Custom `EdgeLabelRenderer` Slot**
   - Expose:
     ```rust
     pub struct EdgeLabelContext<S: CanvasDataSource + 'static> {
         pub edge: EdgeId,
         pub label: Option<String>,
         pub selected: bool,
         pub hovered: bool,
         pub has_bend_handle: bool,
         pub screen_pos: ViewPoint,
         pub zoom: f32,
         pub source: Entity<S>,
         pub canvas: WeakEntity<GraphCanvas<S>>,
     }
     pub type EdgeLabelRenderer<S> =
         Rc<dyn Fn(EdgeLabelContext<S>, &mut Window, &mut App) -> Option<AnyElement>>;
     ```
   - `GraphCanvas::with_edge_label_renderer(renderer)` lets hosts replace or augment the default plain-text label pill with rich interactive Open GPUI elements (buttons, condition chips, inline badges).
   - Default wrapper isolates `MouseButton::Left` / `Scroll` from canvas background marquee/zoom when the custom element handles interaction, while preserving non-interactive pass-through for the default text pill!

3. **Composable `NodeToolbar` / `NodeOverlayRenderer` Slot**
   - Expose:
     ```rust
     #[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
     pub enum ToolbarPlacement {
         #[default]
         Top,
         Bottom,
         Left,
         Right,
     }

     pub struct NodeToolbarContext<S: CanvasDataSource + 'static> {
         pub node: NodeId,
         pub screen_rect: ViewRect,
         pub zoom: f32,
         pub source: Entity<S>,
         pub canvas: WeakEntity<GraphCanvas<S>>,
     }
     pub type NodeToolbarRenderer<S> =
         Rc<dyn Fn(NodeToolbarContext<S>, &mut Window, &mut App) -> Option<AnyElement>>;
     ```
   - `GraphCanvas::with_node_toolbar(placement, offset_px, renderer)`:
     - Renders automatically for the active single-selected node (hidden during active node drag/resize and in overview mode so it never flickers or obstructs dragging).
     - Anchors cleanly above/below/beside `screen_rect` in screen space (zoom-invariant crisp UI, just like `xyflow`'s `<NodeToolbar />`), with automatic `on_mouse_down` / `on_scroll` propagation isolation so clicking toolbar buttons never deselects the node or starts a marquee!

4. **Custom `CanvasOverlay` / Corner HUD Slot & `ConnectionStyleResolver`**
   - `GraphCanvas::with_hud_overlay(corner: HudCorner, margin_px: f32, renderer)`: mounts arbitrary host HUD elements (status pills, floating palette triggers, mode indicators) cleanly inside `GraphCanvas` with corner anchoring and event isolation.
   - `GraphCanvas::with_connection_style(resolver)` (optional): lets hosts customize the live preview wire's stroke width, dash pattern, and color based on `(from_port, snapped_target, decision)`.

5. **Smooth Camera API on `GraphCanvas<S>`**
   - Add `with_default_transition(Option<ViewportTransition>)` (default `None` = instant).
   - Add explicit animated methods:
     - `fit_view_animated(&mut self, only_selected: bool, transition: ViewportTransition, window: &mut Window, cx: &mut Context<Self>) -> bool`
     - `focus_node_animated(&mut self, node: NodeId, padding_px: f32, transition: ViewportTransition, window: &mut Window, cx: &mut Context<Self>) -> bool`
     - `focus_nodes_animated(&mut self, nodes: &[NodeId], select: bool, padding_px: f32, transition: ViewportTransition, window: &mut Window, cx: &mut Context<Self>) -> bool`
     - `zoom_by_animated(&mut self, factor: f32, transition: ViewportTransition, window: &mut Window, cx: &mut Context<Self>)`
   - Keep existing `fit_view` / `focus_node` / `focus_nodes` / `zoom_by` / `reset_zoom` signatures 100% compatible and synchronous when `default_transition` is `None`.

6. **Basic Accessibility & Keyboard Focus Traversal**
   - Wire `Tab` / `Shift+Tab` in `canvas/input.rs` (only when `GraphCanvas` itself is focused — never stealing `Tab` from focused child inputs!) to select and bring into view `CanvasView::focus_next_node(...)`.
   - Ensure mounted node wrappers expose clean accessible metadata where supported by Open GPUI without breaking existing `showcase_smoke.rs` AccessKit assertions.

#### Wave 5 Acceptance Criteria
- Add focused GPUI integration tests in `crates/jellyflow-open-gpui/tests/canvas_interactions.rs` covering:
  - `BackgroundVariant::{Lines, Dots, Cross, None}` all render cleanly with zero panics and settle to zero scheduled frames.
  - Custom `EdgeLabelRenderer` renders interactive elements at the resolved edge midpoint and clicks inside the custom label fire the host button without deselecting or starting a marquee.
  - `NodeToolbar` mounts when a node is selected, hides during active node drag and overview mode, isolates button clicks from canvas marquee, and updates position on pan/zoom.
  - `fit_view_animated` / `focus_node_animated` progress smoothly across simulated frames, settle cleanly (`!visual.frame_scheduled()`), and immediately cancel upon user wheel/drag input.
  - `Tab` / `Shift+Tab` cycles node selection when `GraphCanvas` owns focus, while leaving `Tab` untouched when an embedded `TextInput` owns focus.

---

### Wave 6: Multi-UI Adapter Contract Proof, Showcase Upgrade & Docs Sync

**Goal**: Prove the multi-UI boundary empirically (without bloating workspace dependencies), showcase the new v0.6 capabilities in `examples/canvas-jellyflow`, and synchronize all project documentation.

#### Deliverables

1. **Second-Adapter Contract Test (`crates/jellyflow/tests/adapter_contract.rs`)**
   - Implement a minimal, self-contained **immediate-mode mock UI adapter** (~150-250 LOC, modeling `egui`/`iced` style frame loops) consuming ONLY public `jellyflow` APIs:
     - `GraphStore` (uncontrolled) + a custom typed `GraphSource` (controlled)
     - `CanvasView` + `RenderLayoutPlan` + `EdgePaintPlan` + `MiniMapProjection`
     - `CanvasInputSession` + `ViewportAnimator`
   - Drive a full end-to-end user session (mount/measure -> `fit_view_animated` -> drag node with snap -> wire connect with policy rejection -> Blueprint right-click menu vs right-drag pan -> minimap drag -> undo/redo) through the mock adapter and assert every single visual output and invariant.
   - **Purpose**: Permanently guards against accidental logic drift back into `jellyflow-open-gpui` and serves as the canonical template for future `jellyflow-egui` / `jellyflow-iced` crates.

2. **Flagship Showcase Upgrade (`examples/canvas-jellyflow`)**
   - Add a **Background cycle button** (`Lines` / `Dots` / `Cross`) in the showcase toolbar.
   - Wire `Cmd/Ctrl+K` Quick Search jump and toolbar `Fit View` to smooth `ViewportTransition::FAST` animation (while keeping existing smoke test assertions deterministic — ensure smoke tests either step animation frames or assert converged state cleanly!).
   - Register a lightweight **`NodeToolbar`** on selected nodes (Duplicate, Wrap in Group, Delete) demonstrating zero-fork extensibility.
   - Register an interactive **`EdgeLabelRenderer`** on Workflow mode edges (displaying condition chip + hover/selected quick-delete or bend-reset button).
   - Add regression tests in `examples/canvas-jellyflow/tests/showcase_smoke.rs` exercising the background switcher, `NodeToolbar`, and custom `EdgeLabelRenderer`.

3. **Documentation & Benchmark Verification**
   - Update `docs/architecture.md` with the Two-Phase Frame Plan, `CanvasInputSession`, `ViewportAnimator`, composable extension slots, and a short "Building a New UI Adapter" guide pointing to `crates/jellyflow/tests/adapter_contract.rs`.
   - Update `CONTEXT.md` and `README.md` to reflect the v0.6 modules, feature matrix, and test counts.
   - Run `cargo bench --no-run` and verify `crates/jellyflow/benches/engine_bench.rs` shows no regression on 5,000-node `pick_node` / `visible_nodes` / `drag_frame`.

---

## 4. Known Pitfalls Checklist (Lessons from Reviews 1-4)

Codex should actively check every commit against these 6 traps before marking a wave done:

1. **Never break zero-lag same-frame edges**: `EdgePaintPlan` MUST read post-flush `CanvasView` inside/after `GeometryFlushElement::prepaint()`, NEVER pre-flush inside `render()`.
2. **Never break focus arbitration over embedded inputs**: `Div::paint_mouse_listeners` auto-focuses `.track_focus` children on Right and Middle clicks too; `NumberInput` calls `window.focus()` without `prevent_default()`/`stop_propagation()`. Keep `FocusArbiter` (`pre_bubble_focus_rev` + `yield_to_child_focus`) intact and covered by `right_and_middle_gestures_over_text_input_and_unprevented_child_focus_claim`.
3. **Never introduce `NaN` comparison bugs**: Always guard floating tolerances and durations with positive finite checks (`distance <= tolerance` instead of `!(distance > tolerance)` or `if !(distance <= tolerance)` which triggers `clippy::neg_cmp_op_on_partial_ord`).
4. **Never leave `--no-default-features` broken**: Always run `cargo clippy --workspace --all-targets --no-default-features --locked -- -D warnings`; keep `#[cfg(feature = "ui-components")]` imports scoped cleanly.
5. **Never leave animation or auto-pan spinning on idle**: Every animation test must assert `!visual.frame_scheduled()` after settling.
6. **Never invoke user callbacks inside `GraphCanvas` entity update leases**: Keep `window.defer` for `on_context_menu` and `on_wire_drop`, and pass `WeakEntity<GraphCanvas<S>>` into `NodeToolbar` / `EdgeLabel` / `HudOverlay` elements.

---

## 5. Verification Gates (Required After Every Wave)

Run every command below and confirm **0 errors, 0 warnings, 0 skipped tests**:

```sh
set -euo pipefail
cargo fmt --all --check
cargo fmt --manifest-path examples/canvas-jellyflow/Cargo.toml --check
cargo nextest run --workspace --all-features --locked
cargo test --workspace --doc --all-features --locked
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --all-features --locked
cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
cargo clippy --workspace --all-targets --no-default-features --locked -- -D warnings
cargo nextest run --manifest-path examples/canvas-jellyflow/Cargo.toml --all-features --locked
cargo clippy --manifest-path examples/canvas-jellyflow/Cargo.toml --all-targets --all-features --locked -- -D warnings
! cargo tree -p jellyflow --no-default-features -e normal | grep -Eq 'open-gpui|egui|iced|winit|serde_json'
! cargo tree -p jellyflow-layout -e normal | grep -Eq 'open-gpui|egui|iced|winit|serde_json'
```

On a machine with an active display / window server (skip on headless runners), also run the real-window GUI smoke binaries after Wave 4, Wave 5, and Wave 6:

```sh
cargo build --manifest-path examples/canvas-jellyflow/Cargo.toml --bin open-gpui-real-window-smoke --locked --features real-window-smoke
examples/canvas-jellyflow/target/debug/open-gpui-real-window-smoke
examples/canvas-jellyflow/target/debug/open-gpui-real-window-smoke --workflow
```

---

## 6. Explicit Non-Goals & Future ADR (Out of Scope for v0.6)

To keep v0.6 razor-focused and shippable, Codex **must NOT** include the following in this refactor:

- **No rewrite of `GraphStore`, `HierarchicalSpatialIndex`, `routing.rs`, or `jellyflow-layout`**: These modules are already clean, fast, and heavily tested.
- **No `egui` / `iced` crate dependencies in workspace**: Validate the multi-UI boundary via the zero-dependency `adapter_contract.rs` test first; real second-framework crates belong in v0.7+.
- **No `parent_id` relative-coordinate Sub-Flows schema change in v0.6**:
  - *Future ADR note*: Adding true parent-child nested sub-flows (`Node::parent: Option<NodeId>`, `extent: NodeExtent`, `expand_parent`) alters coordinate frames, cycle validation, spatial indexing, layout projection, clipboard sub-tree cloning, and JSON document schema. Keep v0.6 backwards-compatible with existing `Graph<N, E, P>` documents and `GroupFrame` spatial groups; treat hierarchical sub-flows as a standalone v0.7 RFC once product demand (e.g., nested Loop/Iteration workflow containers) requires it.
- **No touch multi-finger gesture synthesizer yet**: `PinchEvent` and wheel/trackpad pan are already supported; full touch-screen multi-touch state belongs in a later mobile/tablet pass once upstream `open-gpui` exposes native touch point streams.
