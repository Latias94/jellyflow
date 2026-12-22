# ADR-0007 — Motion, frame cost, readability and remote synchronization in v0.16.0

**Accepted · 2026-12-22** · Builds on [ADR-0006](0006-v015-derived-routes-container-fold-and-host-seams.md).

## Context and decision drivers

A layout animation could trigger O(N) live edge solves even when a small viewport showed few cards. Panning rebuilt minimap arrays, speculative fold and reveal operations cloned indexed views, and stroke generation allocated vectors per edge. A faster renderer alone would leave these costs in headless callers.

Camera, layout and interaction timings had separate controls. A host could keep polling after motion stopped or miss the last fade. Dense diagrams also made wires hard to trace at shared anchors and crossings. Editors needed predictable grouping, proportional resize, keyboard traversal and accessible labels.

A CRDT update or delayed SQLite result can arrive between pointer down and release, or after a local undo. Replacing the entire document loses gesture continuity. Treating the update as a user command contaminates local history. Hosts also need to identify the work keeping a canvas active, and maintainers need to keep independent CI checks within their time limits.

## Decision

Keep document mutation synchronous. Put speculative state and presentation in the view, supply time from the host, and share geometry across renderers. The following six decisions can be adopted independently by hosts.

### 1. Invalidate only affected frame data

Verify spatial index reuse with `CanvasView::is_spatially_synced_with` or `CanvasEngine::is_spatially_synced_with`. Unknown revisions cannot confirm freshness. Split `ViewRevisions` into geometry, camera, selection and chrome. Cache minimap world data separately from its projected arrays and viewport lens. During motion the internal `LiveRoute` result distinguishes three cases.

| Result | Meaning for the current frame |
| --- | --- |
| `ReuseResting` | The indexed resting route remains valid. |
| `CulledOffscreen` | Suppress the resting route too, even if its old bounds intersect the viewport. |
| `Solved` | Use the live route for presentation and interaction. |

Cull conservatively. Two offscreen endpoints can still have a visible connecting path. When bounds cannot exclude it, pay for a solve. In `jellyflow` and `jellyflow-mindmap` a read-only projection layers candidate folds, focus and geometry over existing data. This zero-clone approach avoids copying a full engine or view while allowing small temporary maps and a separate cold projection on document changes.

Reuse `RibbonScratch` across strokes. The egui adapter batches adjacent compatible meshes in paint order, preserving pixel coverage and breaking batches at intervening shapes or texture changes. GPUI trims eligible solid `Arrow` cubic shafts by arc length using de Casteljau subdivision, retaining native curves. Other strokes can use the sampled path. `ElementId::Uuid` preserves node identity without formatting strings.

### 2. Give the host one motion policy and two distinct scheduling signals

`CanvasProfile::motion` owns a `MotionProfile`. Choose `MotionPreset::Snappy` for spatial, workflow and shader editors, `Fluid` for mindmaps, or `Instant` for immediate updates. `CanvasEngine::set_motion_profile_with_effects` exposes the events and redraw from snapping a running transition to its destination. Reduced motion projects all channels to instant together and preserves the configured defaults. A shared analytic spring kernel computes in `f64`. `exp_decay_factor` handles first-order fades. Simulation steps stay in `0..=0.05` seconds, discarding non-finite and nonpositive samples. A long stall can stretch animation time, which bounds jumps on resume.

- `needs_tick()` covers camera, layout, preview and drag auto-pan. `needs_visual_frame()` includes these plus the sparse `OpticalTracker` and exit fades. Send `CanvasInput::Tick` while the latter is true. Both go idle at rest.
- The first positive finite layout establishes the baseline. Camera motion and later positive-to-positive resizes share a single `ViewportSettleWake`. Deduplicate settlements by transform and size. Replace the host timer on generation change, and deliver its generation even when no frames are running. Stale callbacks are harmless.
- `ExitingScene` retains bounded world-space vector shells for removed or hidden geometry. They reproject with the camera, have no hit targets and never invoke a `NodeRenderer` on a deleted ID. Custom card interiors disappear immediately.
- A folding container uses one displayed `(top_left, size)` rectangle for its header, routing and interaction. `AnimationSource::DropSettle` hands the last drag presentation to the committed position without writing intermediate coordinates to history.

### 3. Separate endpoint readability from crossing paint

`SideAnchorFanOutPolicy::balanced()` spreads eligible centered side and nearest-side anchors. Group connections by peer and order them with four-quadrant `atan2` in the side's local axes. Deltas queue affected endpoints for recomputation. Parallel edges to one peer retain their group and `parallel_edge_spacing` controls separation within it. Explicit ports and authored off-center ratios stay fixed.

`EdgeCrossingPolicy::Gap` runs a visible-only sweep-and-prune over eligible paint items. Strict intersections mark the lower stroke. `stroke::resolve_crossing_arc_gaps` converts gaps into arc intervals for the adapters, preserving continuous hit geometry. The crossing budget caps emitted gaps. Dense overlapping bounds can still produce many candidate pairs, so both policies default to off.

### 4. Keep editing, navigation and semantics headless

`store/arrange.rs` plans alignment, distribution, size matching and ungrouping as stamped batches. `GraphStore::group_into_container` creates the frame and attaches its direct members atomically. `GraphStore::ungroup_container` promotes those members and removes the frame atomically. Shift-resize constrains one scale factor across both axes for edge and corner handles, including group constraints.

`ArrowKeyMode` selects branch-aware navigation, spatial navigation or nudging. Spatial search favors facing-edge gaps in a 60° cone before falling back to the forward half-plane. `NavigateUpstream`, `NavigateDownstream` and `CycleLineagePeer` follow graph relationships independently of screen direction. Optional `OffscreenIndicatorPolicy` clusters directions near the safe boundary.

The adapters offer WCAG AAA high-contrast semantic palettes. `format_node_item_a11y_label` and `format_selection_announcement_for` provide consistent English descriptions across adapters. `keyboard_focus_visible` distinguishes keyboard focus from ordinary selection. Hosts supply meaningful titles, localization and contrast checks for custom content.

### 5. Preserve local history across trusted remote writes

Apply authorized changes via `remote_transaction`, `try_remote_transaction_receipt`, `apply_remote_changes` or `apply_remote_batch`. `GraphTransaction::add_edge` can preserve a supplied edge ID. Remote commits bypass interactive locks, validate graph invariants, close local coalescing boundaries and retain both history stacks. The batch entry point checks supplied revision guards. The host owns authorization, ordering and conflict resolution across replicas.

`undo_receipt` and `redo_receipt` take the fast path when the entry's internal `remote_rev` matches. Otherwise `store/history/guarded.rs` reconciles against live fields, rebuilds the inverse and skips conflicts. `UndoOutcome` reports skipped entries even when the stack is exhausted. A surviving local field edit can overwrite the same field remotely changed since its creation. This is local replay semantics, with no guarantee of distributed convergence.

Before another input or observer refresh, pass the updated source and receipt to `CanvasEngine::sync_remote_receipt` or `sync_remote_receipt_animated`. Advance valid gesture stamps, keep active overrides under the pointer, and cancel invalid targets with capture cleanup. Animate eligible peers only on a continuous receipt. A document switch or broken revision chain requires reconciliation against current state.

### 6. Keep inspection optional and CI parallel

Pull `CanvasDiagnostics` through `engine.diagnostics()` when a host wants counters or tick reasons. `DebugOverlayOptions` defaults to `Off`. `CanvasEngine::build_debug_overlay_scene` gathers the requested geometry and counters in a `DebugOverlayScene` after host hit registration. The HUD and geometry layers are click-through and schedule no idle polling. The `egui-studio` integration reserves a bottom-bar **Lab** drawer for these controls.

Scope development optimization to `proptest`, `dugong`, `manatee` and `merman-layout-shoal`. Split CI into four independently scheduled groups for lint/wasm, workspace, GPUI Kit and examples. This reduces timeout exposure at the cost of some duplicate build work across jobs.

## Deferred alternative

Defer `RubberBand` soft camera bounds. Overscroll would require separate displayed and constrained positions and a rule for when a reveal counts as visible. Hard `ViewportConstraints` keep `RevealOutcome` deterministic throughout a transition.

## Measured benchmark impact

Release measurements from `cargo bench -p jellyflow --bench engine_bench --locked`. The large graph has 5,000 nodes and 9,850 edges. Counts in parentheses identify the workload or visible subset. These are headless engine timings, excluding native widget layout and GPU paint.

| Workload | v0.15.0 | v0.16.0 | Speedup |
| --- | ---: | ---: | ---: |
| `plan_reveal` folded (1001n) | 2,927.1 µs | 1.7 µs | 1,722× |
| `full_frame` layout-anim (5000n) | 41.4 ms (41,377 µs) | 6.85 ms (5.5–6.9 ms) | 6.0–7.5× |
| `full_frame` layout-anim (1000n) | 6,791.4 µs | 1,040.4 µs | 6.5× |
| `full_frame` zoomed-out (1000n / 1935e) | 1,276.4 µs | 548.6 µs | 2.3× |
| `full_frame` zoomed-out (2850n / 5246e) | 4,666.6 µs | 2,387–3,618 µs | 1.3–2.0× |
| `full_frame` pan (~42n/66e on 5000n) | 34.7 µs | 24.1 µs | 1.44× |
| `full_frame` 120Hz hover (42n on 5000n) | 39.7 µs | 27.4 µs | 1.45× |
| `full_frame` unchanged-meas (42n on 5000n) | 49.7 µs | 39.6 µs | 1.26× |
| fold+unfold toggle (1001n) | 2,683.6 µs | 1,569.2 µs | 1.71× |
| `pick_node` (5000n) | 0.40 µs | 0.20 µs | 2.0× |
| `pick_edge` (5000n) | 1.60 µs | 0.80 µs | 2.0× |
| `drag_frame` with snap+drop (5000n) | 9.90 µs | 7.80 µs | 1.27× |
| Minimap pan/zoom (5000n) | 511.8 µs uncached | 0.12 µs cached | ~4,000× |

The minimap row compares uncached projection with a `build_minimap_scene_cached` hit. With stable world geometry and projection, only the viewport lens changes in O(1).

See the [integration recipes](../best-practices.md#v016-host-recipes) and [executable contracts](../../crates/jellyflow/tests/core_contracts/best_practices_v016.rs).
