# ADR-0009 — Zero-allocation frame pipeline, shared render primitives, projected views, and tactile craft in v0.18.0

**Accepted · 2026-12-23** · Builds on [ADR-0008](0008-v017-production-host-seams.md).

## Context and decision drivers

Custom renderers and first-party adapters (`jellyflow-gpui`, `jellyflow-gpui-kit`, `jellyflow-egui`) previously incurred steady-state frame allocations across `MountPlan`, `FramePlan`, `EdgePaintPlan`, `FrameChrome`, and `HitPlan`, while re-implementing stroke flattening, crossing gaps, ribbons, markers, drop previews, interaction overlays, and 2-phase edge-label placement independently. That duplication created parity drift between GPUI, egui, and SVG export (such as cusp-reversal glitches in cubic subdivision, coarse-segment crossing errors, and divergent marker/halo math).

At the same time, product hosts building split-pane reading, whiteboard, and mindmap apps hit five recurring friction points:
1. Wiring `needs_visual_frame()`, `needs_tick()`, `pending_viewport_settle_wake()`, and ad-hoc `CanvasEffects` merging across multiple engine calls in one host tick.
2. Preventing read-only projected views (right/bilateral mindmaps, outlines) from polluting persisted freeform coordinates or container rects when dragging.
3. Handling rich-media card rasterization cleanly across zoom springs without stalling or flashing, while keeping pen pressure and minimap overlays open to ink layers without pulling a full drawing engine into core.
4. Eliminating visual and hit-target collisions between 8 square resize handles, cardinal connect handles, floating toolbars/occluders, and small zoomed-out cards, while supporting click-to-create vs. drag-to-connect on handles and obstacle-aware label dragging.
5. Customizing keyboard shortcuts per host/user without hardcoding platform key tables inside `CanvasProfile`.

## Decision Outcome

Keep the 6-crate topology (`#![forbid(unsafe_code)]`, zero UI or `serde_json` default deps on headless crates, `wasm32-unknown-unknown` compatible) and lift all reusable frame buffers, stroke/primitive geometry, projected view state, SWR raster caching, tactile handle policies, and keymap overrides into core, with thin native adapters on top.

### 1. Zero-allocation steady-state frame loop and bounded budgets

- **Reusable frame buffers (`begin_frame_into` / `finish_frame_measurements_into` / `finish_frame_into`)**: Callers reuse caller-owned `MountPlan`, `NodeMeasurement` slices (via `finish_frame_measurements_into`) or zero-copy `NodeMeasurementRef<'_>` slices (via `finish_frame_into`), and `FramePlan` buffers across frames (`FinishFrameStatus` distinguishes `Accepted`, `Superseded`, `StaleSource`, `InvalidatedDuringSync`, and `BuffersBusy`). `CanvasEngine` binds every `MountPlan` to its `PaneId` and monotonic `MountToken`.
- **Flat generational arenas and single-owner chrome**: `EdgePaintPlan` stores flattened path commands, anchors, crossing gaps, and labels in reused flat buffers exposed through borrowed `EdgePathView` handles; `FrameChrome` is single-owned on `FramePlan` rather than cloned into `HitPlan`; `HitGeometry` and `FrameHits` recycle bounded pools; Exit Ghosts materialize lazily by version only when exit animations are active.
- **Synchronous budgets and protocol telemetry**: `FrameBudgetPolicy` and `CrossingBudgetPolicy` bound worst-case dense-graph work deterministically without timers or background threads; `FrameProtocolCounters` and `FrameProtocolStatus` expose stale mounts, out-of-order publishes, and budget hits pull-only via `CanvasDiagnostics`.
- **Allocation gate**: `crates/jellyflow/tests/zero_alloc_frame.rs` asserts **0 heap allocations** across 26 steady-state workloads (pan, zoom, drag, resize, idle & active multi-selected group resize, connect, marquee, lasso, bend, label drag, crossing gaps, exit ghosts, minimap, projected view, custom regions, budgets, keymap dispatch, ink/stroke prep, and `finish_frame_measurements_into`).

### 2. Orthogonal wake demand, read-only ticks, and monoid effects

| Host need | v0.18 contract |
| --- | --- |
| Drive event loop repaint / timers | Read `engine.wake_demand() -> CanvasWake { redraw, motion: NeedsTickBreakdown, settle: Option<ViewportSettleWake> }`. All three channels remain orthogonal so a pending settle timer never masks active optical fades or vice versa. |
| Advance animations without write access | Call `engine.tick(&source, dt_secs)` or `engine.tick_with_handlers(...)` on `&S` (`GraphSource`); ticks never mutate the document. |
| Combine multiple engine calls in one turn | Fold effects with `CanvasEffects::merge(&mut self, next)` (preserving ordered events, `ViewportSettled`, strongest cursor/focus/capture transition, and unioned redraw flags) and drain out-of-band engine mutations via `engine.take_pending_effects()`. |
| Read view state inside drop handlers | `on_drop` / `DropHandler` receives `&CanvasView` alongside the target and `DropRequest`; `DropIntent::CustomRegion { region, anchor }` routes drags into host-registered drop zones; `plan_wire_drop_creation` produces a `WireDropPlan` for blank-canvas wire drops. |
| Mixed-anchor wire splicing & brackets | `resolve_splice_anchors` + `commit_resolved_splice_drop` support node-side, floating, and port anchors uniformly; `HitTarget::SummaryBracket` is first-class in picking and selection. |
| Single-delivery events | Programmatic fold, focus-root, and viewport-settle transitions emit `NodeFoldToggled`, `FocusRootChanged`, and `ViewportSettled` exactly once through `CanvasEffects::events`. |

### 3. Shared geometry and backend-agnostic `jellyflow::paint` primitives

- **Exact curve, crossing & halo geometry (`jellyflow::stroke`, `jellyflow::routing`)**:
  - `jellyflow::stroke::ScreenCubic` pre-splits cubics at quadratic derivative extrema before adaptive subdivision, eliminating cusp-reversal loops.
  - Crossing gaps run exact two-curve narrow-phase intersection tests and feed `prepare_edge_stroke_into` / `FramePlan::prepare_edge_stroke_into` (`PreparedEdgeStroke`, `EdgeStrokePrepareOptions`), `flatten_edge_path_to_screen_into`, and `for_each_shaft_segment` using a reusable `StrokeWalkScratch` (unifying flattening, crossing gaps, label knockouts, stroke intervals, and endpoint marker pose computation into one pass), alongside unified halo sizing (`halo_total_extra_width_px`, `halo_per_side_spread_px`).
  - `jellyflow::routing::{MarkerShape, resolve_marker_shape, resolve_edge_marker_poses}` are shared across GPUI, egui, and zoom=1 world-space SVG export (`export.rs`).
- **Primitive builders & shared config types (`jellyflow::paint`, `jellyflow::grid`, `jellyflow::scene`)**: `jellyflow::paint` provides `resolve_edge_ink` (`ResolvedEdgeInk<C>`, `EdgeInkPalette<C>`, `EdgeInkInput<C>`), `RibbonMeshBuilder` (with optional per-point half-width and independent `cap_fringe_px` for flush `Butt` crossing cuts), `GradientBandBuilder`, `DropPreviewScene`, `DropPreviewLabels`, `InteractionOverlayScene`, 2-phase `EdgeLabelPass`, `build_vignette_trapezoids` (`VignetteTrapezoid`), `walk_even_odd_scanlines`, and generic color-parameterized style types (`CanvasChromeStyle`, `MiniMapStyle<C>`, `MiniMapShadow<C>`, `MiniMapNodeStyle<C>`, `EdgeStyle<C>`, `EdgeHalo<C>`, `EdgeStyleTarget`). `jellyflow::grid` provides `BackgroundPattern::sanitized()`, `CanvasBackground<C>`, and `BackgroundVignette<C>`; `jellyflow::scene` provides `FramePlan::place_offscreen_indicators_into`. All symbols are re-exported at the `jellyflow` crate root to eliminate adapter duplication across GPUI, egui, and SVG export.
- **Shared input & overlay helpers (`jellyflow::input_helpers`, `jellyflow::scene`)**: `ImeState`, `ClipboardOwnershipTracker`, `resolve_clipboard_shortcut`, `OverlayOwner::Edge(EdgeId)`, and `CanvasEngine::{place_popover_for_node, place_popover_at_point, clamp_overlay_pos, fit_selection, sync_minimap_override}` unify input and overlay choreography across adapters.

### 4. Projected views, SWR raster caching, and ink-ready seams

- **Read-only projected view mode**: Setting `LayoutCoordinatePolicy::ProjectedView` (or presets `CanvasProfile::projected_mindmap()` / `CanvasProfile::projected_outline()`) routes node drags strictly to semantic reparent/reorder intents without writing freeform `MoveNodes` back to the document. Scope-layered projected positions, container rects, derived routes, and transient projected hulls live directly inside `CanvasView` (`apply_projected_scope_patch` / `clear_projected_scope`), resetting cleanly on document switch, cloning with the pane, and dropping automatically with `CanvasEngine`.
- **Unified layout & mindmap application**: `jellyflow-layout` provides `PreparedLayoutApply`, `LayoutApplyReport`, `RouteInstallationStatus`, and `apply_stamped_layout_to_engine`; `jellyflow-mindmap` provides `MindmapCommitReport` and `apply_mindmap_plan_to_engine` (using `sync_local_receipt_selecting`), preserving projected container rects across consecutive re-solves.
- **SWR raster cache & ink seams**: `jellyflow::SwrRasterCache<K, V>` and `jellyflow::RasterSlot<K, V>` provide read-only freeze `peek`, single-source `in_flight` deduplication, and `cancel()` generation invalidation for all backends; `jellyflow-gpui` / `jellyflow-gpui-kit` expose a thin `CachedRasterSlot` wrapper over `RasterSlot`. `PointerSample` and `CustomPointerEvent` carry `pressure: Option<f32>`, `RibbonMeshBuilder` supports variable half-widths, and both GPUI and egui expose symmetric `with_minimap_overlay_painter` hooks so hosts can build rich ink or timeline layers outside core.

### 5. Tactile handle craft, interaction physics, and customizable keymaps

- **Decoupled resize visuals & hit bands (`ResizeHandleStyle`)**: `CornersWithEdgeHit` (new default) paints 4 corner dots while exposing invisible `±4 px` edge resize hit bands with `ew`/`ns` cursors, eliminating overlap with cardinal connect handles. `EightHandles` and `EdgeHitOnly` remain selectable; `SceneSettings` JSON stays backwards-compatible.
- **Click-to-create vs. drag-to-connect (`ConnectTriggerMode::ClickEmitOrDrag`)**: Short clicks below drag threshold emit `CanvasEvent::ConnectHandleClicked { node, side }`, while drags launch normal wire connections or `WireDrop`.
- **Progressive connect visuals & universal occluder culling**: Connect handles render as calm `3.5 px` resting dots and expand on direct hover to `7.5 px` filled circles with `+`, directional arrow, or no symbol (`CanvasChromeStyle` / `ConnectHandleVisualStyle` / `ConnectHandleGlyph::{Plus, DirectionalArrow, None}`, replacing the removed `connect_handle_show_plus` toggle). All handle sets and `offscreen_indicators` clip against `occluders`, the minimap rect, view bounds, LOD, and small-card `< 72 px` retreat thresholds.
- **Refined gesture physics & HUD-safe cursors**:
  - Edge-label dragging anchors its grab offset to the published obstacle-avoided `FrameHits` visual center (preventing vertical jump on displaced labels) and applies center-snap hysteresis.
  - Resize honors `AxisSize::Range` / `NodeExtent` (`effective_min_len`), `Alt` centered resize, continuous diagonal projection under `Shift` uniform resize, and double-click resize reset to auto-fit.
  - Alignment snap uses hysteresis; edge auto-pan scales quadratically with a hard speed cap; pan inertia averages a 12-sample velocity window; cursors cover `Space` `Grab`, `NotAllowed` rejections, `MiniMap` `Grab`/`Grabbing`, post-wheel stationary repick, and suppress canvas cursors over HUD occluders/overlays.
- **Decoupled customizable keymaps**: `KeymapOverrides` (`KeyChord`, portable `KeyChord::secondary` / `ModifiersState::SECONDARY`, `KeyBindingOverride`, `KeymapMode`, serde-ready for JSON/TOML) lives on `CanvasEngine` (keeping `CanvasProfile: Copy`). Hosts can bind chords via `set_keymap_overrides`, dispatch semantic bindings directly via `CanvasInput::KeyBinding` / `dispatch_key_binding`, or supply a dynamic resolver via `dispatch_with_key_resolver` (and adapter `with_key_resolver`).

## Considered Options

- **Mutually exclusive `CanvasWake` enum**: Rejected because a pending `ViewportSettleWake` timer coexists with active optical hover/exit frames; an orthogonal struct prevents hosts from dropping either wake.
- **Embedding a full freehand ink/eraser document engine in `jellyflow`**: Rejected to preserve the zero-bloat core boundary; supplying `pressure`, variable-width `RibbonMeshBuilder`, `ToolMode::Custom`, `extra_content_bounds`, and symmetric minimap overlays lets hosts own ink persistence cleanly.
- **Storing `KeymapOverrides` inside `CanvasProfile`**: Rejected because `CanvasProfile` is `Copy` and frequently passed by value; keeping `KeymapOverrides` on `CanvasEngine` keeps profile copies cheap while supporting arbitrary override tables.

## Consequences and Verification

- **Gains**: Zero steady-state heap allocations in the frame loop, net code reduction across `jellyflow-gpui` and `jellyflow-egui` via shared `jellyflow::paint` primitives, consistent visual/crossing/marker geometry across all backends and SVG export, dramatically thinner host code for projected mindmaps and rich-media cards, and significantly calmer, conflict-free handle ergonomics.
- **Costs**: Breaking signature upgrades for `on_drop` (adds `&CanvasView`), `EdgePaintPlan` arena accessors (`EdgePathView`), `ResizeHandleStyle::CornersWithEdgeHit` default, and `FramePlan` single-owner `FrameChrome`.
- **Verification**: Enforced by the 26-workload zero-alloc gate ([`zero_alloc_frame.rs`](../../crates/jellyflow/tests/zero_alloc_frame.rs)), tactile craft suite ([`handle_craft.rs`](../../crates/jellyflow/tests/core_contracts/handle_craft.rs)), v0.18 audit regression suite ([`v018_audit_regressions.rs`](../../crates/jellyflow/tests/v018_audit_regressions.rs)), v0.18 black-box layout/adapter suites ([`blackbox_v018.rs`](../../crates/jellyflow-layout/tests/blackbox_v018.rs), [`gpui v018.rs`](../../crates/jellyflow-gpui/src/shared/canvas/tests/v018.rs), [`egui v018.rs`](../../crates/jellyflow-egui/tests/adapter_smoke/v018.rs)), and executable recipes ([`best-practices.md#v018-host-recipes`](../best-practices.md#v018-host-recipes)).
