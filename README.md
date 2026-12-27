# Jellyflow

[![CI](https://github.com/Latias94/jellyflow/actions/workflows/ci.yml/badge.svg)](https://github.com/Latias94/jellyflow/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/Latias94/jellyflow?label=release)](https://github.com/Latias94/jellyflow/releases)
[![Live Demo](https://img.shields.io/badge/demo-WebAssembly-7c6cf6?logo=webassembly&logoColor=white)](https://frankorz.com/jellyflow/demo/#research)
[![crates.io](https://img.shields.io/crates/v/jellyflow.svg)](https://crates.io/crates/jellyflow)
[![docs.rs](https://docs.rs/jellyflow/badge.svg)](https://docs.rs/jellyflow)
[![MSRV](https://img.shields.io/badge/rustc-1.95+-orange.svg?logo=rust)](https://www.rust-lang.org)
[![License](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](#license)

Jellyflow is a synchronous, renderer-agnostic Rust engine for **spatial graph canvases, visual research workspaces, mindmaps, comparison matrices, swimlane timelines and node-graph editors**. One headless document model powers completely different visual paradigms—from extraction trees and knowledge graphs to compound DAGs, 2D synthesis matrices & quadrants, automatic swimlane timelines and typed-port shader editors—rendered natively with official GPUI `0.3`, `gpui-kit 1.1`, `egui 0.38` (desktop & WebAssembly), headless SVG, or custom mobile/FFI hosts.

[**Overview & Benchmarks**](https://frankorz.com/jellyflow/#benchmarks) · [**Live WASM Demo**](https://frankorz.com/jellyflow/demo/#research) ([Research](https://frankorz.com/jellyflow/demo/#research) · [Mindmap](https://frankorz.com/jellyflow/demo/#mindmap) · [Study](https://frankorz.com/jellyflow/demo/#study) · [Shader](https://frankorz.com/jellyflow/demo/#shader) · [5K Stress](https://frankorz.com/jellyflow/demo/#stress)) · [**Architecture**](ARCHITECTURE.md) · [**Best Practices**](docs/best-practices.md) · [**Changelog**](CHANGELOG.md)

![Jellyflow Multi-Paradigm Spatial Canvas Engine — Extraction Tree, Bidirectional Knowledge Graph, Academic Genealogy Timeline, and PBR Shader Graph](https://raw.githubusercontent.com/Latias94/jellyflow/main/docs/assets/jellyflow-hero.png)

## What's new in v0.21.0

- **Shared edge ink & pure-math tapered stroke outlines**: Lift pane-owned, zero-allocation `EdgeInkPlan<C>` (`resolve_frame_into`, lock-free `TrunkStyleAccumulator<C>` exit junction retention), canonical `EdgePaintPlan::draw_order()`, and pure-math geometry (`tapered_stroke_outlines`, `walk_tapered_stroke_outlines_into`, `build_bridge_path_into`, `prepare_crossing_fades_into`, plus shared exiting/indicator/minimap visual helpers) into core so GPUI, `gpui-kit`, `egui`, SVG, and mobile/FFI renderers share identical tapered brushes, crossings, and layer order.
- **Pre-measurement sizing, underline baselines & port fallback anchors**: Carry node-level estimates on `NodeSizing::with_fallback` with per-axis canonical measurement preservation (`resolve_axes`, `LayoutGeometry::sizes_from_view` / `sizes_only`), align structural/outline/bracket ink via `BranchAttachment::bottom_underline_ratio` (`underline_y`), and place unmeasured sockets consistently across routing, Shoal layout, hits, and live previews with `Port::with_fallback_ratio`.
- **Detached render snapshots, root-only neutral trunks & touch translation**: Hand off self-contained `FramePlan::detach()` / `EdgePaintPlan::detach()` snapshots across async or FFI boundaries, gate root-level neutral trunk styling on `SharedTrunkPaintItem::is_root_trunk()` (preserving nested branch colors across focus hoisting and SVG export), and translate multi-touch streams into single-pointer + pinch input via `TouchGestureTranslator` and `CanvasProfile::with_touch_defaults()`.
- **Mindmap, layout & SVG parity**: Add `apply_mindmap_command_to_engine`, `plan_ghost_slot_with_spec`, `ContainerDropPlacement`, `MindmapTheme::{apply_to_profile, resolve_fallback_underline}`, JSON-safe `LayoutGeometry::edge_label_slot_sizes`, `LayoutApplyOptions::size_epsilon`, `LabelKnockoutScope`, and `BackgroundVignette` SVG export.

[Cross-platform & headless recipes](docs/best-practices.md#cross-platform--headless-parity-recipes) · [Architecture decisions](docs/adr/0011-v021-cross-platform-parity-and-headless-ergonomics.md) · [Full changelog](CHANGELOG.md#0210---2026-12-27)

## What's new in v0.20.0

- **Unified anchor fan-out, branch context & mindmap density**: Exhaustive `FloatingStrategy::resolved_cardinal_side` fixes `HorizontalAuto`/`VerticalAuto` fan-out and spreads authored and derived `ViewEdgeId` peers together; `NodeLayoutItem::{branch_depth, root_branch}`, `TreeOptions::root_rank_gap`, and `MindmapDensity::{Compact, Comfortable, Airy}` keep mindmaps balanced across full solves and local reflows.
- **Organic shared trunks & C⁰ junction width continuity**: `EdgeRoute::OrganicTrunk` and arena-backed `SharedTrunkPaintItem` render tapered multi-branch stems with group-owned junction widths, steep-aspect Bézier damping, `TrunkStyleAccumulator<C>`, crossings, and per-group exit ghosts identically across GPUI, GPUI Kit, egui, and SVG.
- **Zero-alloc obstacle-aware placement & tri-state indicators**: Split `subtract_disjoint_rects_into` from `maximal_free_rects_into`, upgrade `CanvasEngine` out-of-frame popovers/fits to avoid all occluders and minimaps, add `FramePlan::place_anchored_overlay` (`OverlayPlacementOutcome::DockSuggested`, bounded `EdgeCorridorCache`, anchor-attached hysteresis, `RoundedHull::top_left_anchor`, `AdornmentRole::GroupHeader`), and enforce tri-state `IndicatorOverride::{Visible, Suppressed}`.
- **Unified styling system & full SVG stroke parity**: Core `Rgba8` (`ThemeColor = Rgba8`), `SemanticPalette` (with AAA high-contrast presets), grouped `CanvasPalette<C>` wrapped in adapter `CanvasTheme` newtypes (`light()` on GPUI, `dark()` on egui, real `gpui-kit` token mapping), one `Copy` `EdgeStyleTarget<'a>` / `EdgeStyleResolver` + `EdgeEmphasisMode`, `SceneSettings::minimap` SSOT, `CanvasBackground`, `ContainerHullOverride`, frame-local `NodeChromeHint` concentric corners, `SummaryBracketShape`, built-in `jellyflow-egui` edge labels, and modular-dash / arc-length-Halo / gradient-band SVG export.

[Host recipes](docs/best-practices.md#v020-host-recipes) · [Architecture decisions](docs/adr/0010-v020-unified-routing-trunks-placement-and-styling.md) · [Full changelog](CHANGELOG.md#0200---2026-12-26)

<details>
<summary>Earlier releases (v0.19, v0.18.0)</summary>

### What's new in v0.19

- **Large-scene zero-alloc closure, projection lock guards & adapter hardening (`v0.19.2`)**: Eliminated >200-node driftsort allocations and bounded crossing work (`O(E^2 * S^2)` guard) with dyn-compatible early-exit `GraphSource::try_for_each_*`; separated host projections from fold compaction with pane/lock-rev write guards across `jellyflow-layout` and `jellyflow-mindmap`; added `GraphStore::for_profile` edge defaults; hardened guarded history & cross-document clipboard isolation; and fixed egui `KeyResolver` deadlock, multi-viewport IME teardown, GPUI `on_focus_out` child-editor focus, and full cross-adapter SVG/a11y parity.
- **Tactile craft suite & reconnect metadata (`v0.19.1`)**: Hold `Space` to pan mid-gesture without losing drags, wires, marquees, or resizes; all active gestures reproject live during wheel/pinch/animated/programmatic camera moves; camera motion suppresses noisy idle hover by default while keeping continuous hover zero-alloc; `ResizeHandleItem`/`BendHandleItem`/`ReconnectKnobItem` share optical `hover_progress`; opt into `ZoomDetent::hundred_percent()`, `MotionProfile::with_overscroll_resistance`, `MarqueeSelectionMode::{Intersects, Contains, Directional}`, and inspect `WireDrop::reconnecting_edge` on empty-space drops.
- **Focus hoist & projected-view orthogonality (`v0.19.0`)**: Entering, switching, or exiting `set_focus_root`, Undo/Redo, and compacted mindmap reveals preserve projected positions, container rects, hulls, and derived routes; `LayoutCoordinatePolicy::ProjectedNodesOnly` protects projected trees/frames alongside freeform cards; accessibility localization collapsed into `CanvasA11yElement<'a>`, `CanvasA11yFormatter`, and `default_a11y_label`.

[Migration notes](docs/best-practices.md#migrating-from-v018-to-v019) · [Full changelog](CHANGELOG.md#0192---2026-12-25)

### What's new in v0.18.0

- **Zero-allocation frame loop & orthogonal wake demand**: Reuse caller-owned `MountPlan`, `FramePlan`, and `StrokeWalkScratch` buffers via `begin_frame_into` / `finish_frame_measurements_into` / `finish_frame_into` (gated at 0 steady-state allocations across 27 workloads), drive repaints and settle timers from orthogonal `engine.wake_demand() -> CanvasWake`, advance animations read-only via `engine.tick(&source, dt)`, and fold turns with `CanvasEffects::merge` / `take_pending_effects()`.
- **Shared render primitives, projected views & tactile craft**: Core `jellyflow::{paint, stroke, routing, grid}` primitives, zoom-frozen `SwrRasterCache` / `RasterSlot` / `CachedRasterSlot`, `LayoutCoordinatePolicy::ProjectedView` with atomic stamped apply helpers, `ResizeHandleStyle::CornersWithEdgeHit`, progressive connect handles, and engine-owned `KeymapOverrides`.

[Host recipes](docs/best-practices.md#v018-host-recipes) · [Migration notes](CHANGELOG.md#0180---2026-12-23) · [Architecture decisions](docs/adr/0009-v018-zero-alloc-render-primitives-and-tactile-craft.md)

</details>

### [v0.16.0 release benchmarks](docs/adr/0007-v016-motion-perf-readability-remote-sync.md#measured-benchmark-impact)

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

## One Engine, Eight Diagram Paradigms (Reference Cookbook)

Every diagram paradigm below ships as a **self-contained, runnable reference module** so you can inspect how layout solvers, custom world-space layers, edge styling, and calm desktop interactions compose together:

| Paradigm | Core APIs & Styling Freedom Used | Live Web Demo | Native GPUI Reference | `egui` / WASM Reference |
| --- | --- | --- | --- | --- |
| **Hierarchical Extraction Tree** | `TreeMode::Right`, border-straddling `NodeAdornment` fold badges + `hovered_adornment_slot`, `LocalSlackFirst` reflow, peek reveal | [`#research/tree`](https://frankorz.com/jellyflow/demo/#research/tree) | [`workspaces/tree.rs`](examples/study-canvas/src/workspaces/tree.rs) | [`research/tree.rs`](examples/egui-studio/src/research/tree.rs) |
| **Bidirectional Knowledge Graph** | Live `RoundedHull` organic cluster, `EdgeRoute::Arc` parallel fan-out, same-frame `with_label_knockout`, `EmphasisMode::Custom` | [`#research/graph`](https://frankorz.com/jellyflow/demo/#research/graph) | [`workspaces/graph.rs`](examples/study-canvas/src/workspaces/graph.rs) | [`research/graph.rs`](examples/egui-studio/src/research/graph.rs) |
| **Argumentation / Causal DAG** | `Shoal 0.13.1` compound containers, view-owned `DerivedEdgeRoute` + rounded polylines, stage chevrons (`set_extra_content_bounds`), occluder HUDs | [`#research/argument`](https://frankorz.com/jellyflow/demo/#research/argument) | [`workspaces/argument.rs`](examples/study-canvas/src/workspaces/argument.rs) | [`research/argument.rs`](examples/egui-studio/src/research/argument.rs) |
| **Literature Synthesis Matrix** | 2×3 cross-paper matrix (`LayoutAlgorithm::Matrix` + `MatrixGeometry` dividers), inset `Circle` / `CircleOpen` / `Bar`, per-endpoint marker colors | [`#research/matrix`](https://frankorz.com/jellyflow/demo/#research/matrix) | [`workspaces/matrix.rs`](examples/study-canvas/src/workspaces/matrix.rs) | [`research/matrix.rs`](examples/egui-studio/src/research/matrix.rs) |
| **Swimlane Genealogy Timeline** | First-class `LayoutAlgorithm::Timeline`, automatic sub-track packing, `LayoutResult::timeline_bands()`, `EdgeRoute::Arc` citations, era scrubber | [`#research/timeline`](https://frankorz.com/jellyflow/demo/#research/timeline) | [`workspaces/timeline.rs`](examples/study-canvas/src/workspaces/timeline.rs) | [`research/timeline.rs`](examples/egui-studio/src/research/timeline.rs) |
| **Spatial Reading & Clusters Studio** | Tri-axis clusters, `WrapSelection`, `AttachToEdge` relation notes, `EditSession<T>` draft protection, peek reveal + `Esc` return, `with_min_hit_size` | [`#study`](https://frankorz.com/jellyflow/demo/#study) | [`examples/study-canvas`](examples/study-canvas/src/app/mod.rs) | [`examples/egui-studio`](examples/egui-studio/src/study/mod.rs) |
| **Mindmap Theme Studio** | `MindmapTheme` presets (Organic, Balanced, Radial, Org, Midnight), `ForkSpine`, curly `BranchSummary`, `WrapSelection` | [`#mindmap`](https://frankorz.com/jellyflow/demo/#mindmap) | [`study-canvas --preset`](examples/study-canvas/src/model/theme.rs) | [`examples/egui-studio`](examples/egui-studio/src/mindmap.rs) |
| **Typed-Port Shader / Node Graph** | Typed `Port<P>`, live compatibility feedback, two-tone gradients, Reroute knots, Knife Cut, Shoal DAG, live PBR & WGSL | [`#shader`](https://frankorz.com/jellyflow/demo/#shader) | [`examples/shader-graph`](examples/shader-graph/src/main.rs) | [`examples/egui-studio`](examples/egui-studio/src/shader/mod.rs) |

## Why Jellyflow?

- **Tri-axis orthogonal topology & first-class container folding.** Ordered branch hierarchies, spatial containers, and conceptual reference links remain completely independent—now with first-class container/frame folding (`Node::container_collapsed`, top-left anchored headers, automatic cross-container proxy edges, atomic hidden-member drag/layout propagation) and non-destructive `set_view_hidden_nodes` filtering.
- **Unrestricted visual styling freedom & view-owned derived routes.** Paint custom world-space layers (`CanvasPaintLayer::{BehindBackdrop, AboveBackdrop, AboveForeground}`), fold world overlays natively into `fit_view` / `back_to_content` / minimap bounds via `set_extra_content_bounds` + `MiniMapPaintContext` overlays, keep DAG corridors kink-free with view-owned `DerivedEdgeRoute`s and native rounded `EdgeRoute::Polyline`, fan parallel edges with `EdgeRoute::Arc`, drag the bend handle to reshape curves 1:1 or drag edge labels along paths (`resolve_edge_label_rects` auto-staggers paired bidirectional labels and clears obstacles), keep mindmap handles uncluttered with `NodeConnectHandleRolePolicy::AvoidBranchAxes` + `NearestSideOnHover`, and export any scene headlessly via pure-Rust `export_svg`.
- **First-class layout solvers & one-source multi-view projection.** Pack variable-height trees in `O(N)` with `LayoutAlgorithm::Tree` (`Bilateral`, `Right`, `Left`, `TopDown`, `IndentOutline`) and `ReflowPolicy::LocalSlackFirst`, arrange 360° `Radial` trees, solve collision-free swimlane timelines (`LayoutAlgorithm::Timeline` + `TimelineGeometry`), align variable-size cards into 2D comparison matrices & 2×2 quadrants (`LayoutAlgorithm::Matrix` + `MatrixGeometry`), or route compound DAGs with `Shoal 0.13.1`. Project any `LayoutResult` non-destructively with `to_view_positions` without overwriting manual whiteboard coordinates.
- **Fluid, non-disruptive desktop interactions.** Keep native camera physics (pan inertia, `WheelMode::AUTO`, pinch, Space-pan) while delegating primary pointer input to host drawing/lasso tools via `ToolMode::Custom`; fence inline host text editors with `set_external_text_editing(bool)`; keep narrow split-pane `ExternalSideBadge` targets inside the safe area; resize multi-node selections atomically with `GroupResize` and equal-gap `SpacingGuide`s; attach excerpts onto authored relation edges with exact arc-length `DropIntent::AttachToEdge.progress`; and preview search/outline hits via peek reveal + truthful `RevealOutcome`.
- **Zoom-stable measurement, adaptive edge LOD & same-frame two-phase picking.** Measure wrapped cards, typed ports, and multi-anchor edge labels in Phase A/B with `ZoomMeasurementPolicy::FreezeMeasuredDuringZoom` (default: eliminates font-hinting height jitter during active zoom while measuring unmeasured cards on frame 0), optional per-card pixel LOD (`compact_min_extent_px`/`overview_min_extent_px`), `EdgeLodPolicy::adaptive()`, zoom-aware `NodeRenderContext` helpers, safe-area auto-flipping popovers (`place_popover_in_safe_area`), accessible minimum hit targets (`with_min_hit_size`), and `CanvasPart` + `HitDetail` picking—zero 1-frame lag, zero missed clicks on small fold buttons or narrow pills.
- **Lazy edge routing, safety & zero-idle ticks.** Two-stage coarse-indexed edge routing cuts 5,000-node / 9,850-edge cold first-frame route solves by **98.8%** (`9,850 → 119` routes). All headless crates enforce `#![forbid(unsafe_code)]`, compile cleanly on `wasm32-unknown-unknown` (including `--no-default-features`), accept host-supplied `dt_secs`, and stop ticking completely once motion settles.

### Text selection and editing

- **`jellyflow-gpui`** accepts a custom `TextSelectionHost` (defaulting to a no-op so hosts keep full control).
- **`jellyflow-gpui-kit`** integrates `SelectableText` and the host text selection layer with canvas drag/selection arbitration.
- **`jellyflow-egui`** uses native `egui::Label` selection and clipboard integration with IME preedit protection.
- [`study-canvas`](examples/study-canvas) and [`egui-studio`](examples/egui-studio) demonstrate full draft-conflict protection (`EditSession<T>`) across Undo/Redo, theme swaps, and IME composition.

## Flagship Showcases

### Research & Analytical Workspaces

Four distinct analytical paradigms built on the same engine: a **Bidirectional Knowledge Graph** with live `RoundedHull` clusters, parallel `Arc` curves and frameless knocked-out labels; an **Argumentation Flow DAG** with world-space stage chevrons, Shoal pills and floating HUDs; a **2×3 Literature Synthesis Matrix** with vertical dot-links, corner ribbons and inset socket/ring/bar markers; and an **Academic Genealogy Timeline** driven by the built-in `Timeline` solver with vertical track strips, star breakthrough adornments and an interactive era scrubber.

[Launch `#research`](https://frankorz.com/jellyflow/demo/#research) · [`examples/study-canvas/src/workspaces`](examples/study-canvas/src/workspaces) · [`examples/egui-studio/src/research`](examples/egui-studio/src/research)

![Four research workspace paradigms: Knowledge Graph, Argumentation DAG, Synthesis Matrix, and Academic Genealogy Timeline](https://raw.githubusercontent.com/Latias94/jellyflow/main/docs/assets/research-workspaces.png)

### Spatial Interaction & Layout Primitives

Built-in primitives shared cleanly across native GPUI, `gpui-kit`, and `egui` / WebAssembly:

- **Automatic `Timeline` & Swimlane Layout**: `LayoutAlgorithm::Timeline` computes horizontal or vertical swimlanes, collision-free same-date sub-tracks, undated buckets, and shared `TimelineGeometry` bands/ticks for backdrops and scrubbers.
- **Relation Edge & Label-Slot Attachment (`AttachToEdge`)**: Drop notes or excerpts directly onto an authored edge or a specific label slot without splitting the wire, complete with slot-targeted highlights and distinct attach badges.
- **Zero-Drift `WrapSelection` & `LocalSlackFirst` Reflow**: Group selected freeform cards into a tree while unselected freeform cards stay at `0.0 px` displacement, and absorb single-card inserts or height edits into local slack without shifting unrelated branches.
- **Ephemeral peek reveal & Accessible Hit Targets**: Hover or step through outline/search matches transiently without mutating camera history (`Esc` restores view, folds, focus, and selection; `Enter` commits), backed by configurable minimum logical hit sizes (`with_min_hit_size`).

![Jellyflow Spatial Interaction and Layout Primitives — Timeline Swimlane Solver, AttachToEdge WGPU Preview, Unlabeled Edge Notes, and WrapSelection with LocalSlackFirst Reflow](https://raw.githubusercontent.com/Latias94/jellyflow/main/docs/assets/interaction-primitives.png)

### Spatial Reading & Close-Study Studio

Drag clipped excerpts from a paper document reader into color-coded spatial clusters around a central topic. Features `EditSession<T>` draft-protected inline editing, `WrapSelection`, `AttachToEdge` relation notes, a decoupled pinned `CollectorTarget`, single-ID pre-measured ghost previews, many-to-many passage occurrences, peek reveal + `Esc` return stack, pure palette swaps, and a synchronized outline.

[Launch `#study`](https://frankorz.com/jellyflow/demo/#study) · [`examples/study-canvas`](examples/study-canvas)

![Study Studio with a document reader, spatial topic clusters, labeled curves and a synchronized outline](https://raw.githubusercontent.com/Latias94/jellyflow/main/docs/assets/study-canvas.png)

### Mindmap Theme Studio

Switch between Organic Underline, Balanced Rainbow with `ForkSpine` and curly `BranchSummary` brackets, 360° Radial Bloom, Org Chart and Midnight Dark. Drag branches with live ghost-slot previews, wrap freeform selections into branches, or edit rapidly from the keyboard with single-step atomic undo.

[Launch `#mindmap`](https://frankorz.com/jellyflow/demo/#mindmap) · [`examples/egui-studio`](examples/egui-studio)

![Jellyflow Mindmap Styles — Organic Underline, Balanced Rainbow, Radial Bloom, and Midnight Dark](https://raw.githubusercontent.com/Latias94/jellyflow/main/docs/assets/mindmap-styles.png)

### PBR Shader Graph Studio

Wire typed sockets with live compatibility feedback, follow two-tone type-cast gradients, splice nodes into live wires, insert Reroute knots, slice edges with Knife Cut, mute nodes with type-aware bypass, or run Shoal DAG layout alongside a live CPU PBR sphere and graph-driven WGSL codegen.

[Launch `#shader`](https://frankorz.com/jellyflow/demo/#shader) · [`examples/shader-graph`](examples/shader-graph)

![Shader Graph Studio with typed sockets, a live PBR sphere and generated WGSL](https://raw.githubusercontent.com/Latias94/jellyflow/main/docs/assets/shader-graph-studio.png)

### 5,000-Node Spatial Stress Sandbox

Pan, zoom, and drag across eight clusters of cards. On a 5,000-node grid with 9,850 edges:

- **Two-stage lazy edge routing** reduces cold first-frame exact route computation from **9,850 → 119 routes (`-98.8%`, `~1.12 ms`)** while keeping visible paths, picking, marquee, and knife cuts byte-identical to eager routing.
- Steady-state native release benchmarks measure **`0.10 µs`** for content typing sync, **`3.30 µs`** for viewport culling, **`0.20 µs`** for node picking, **`0.80 µs`** for edge picking, and **`7.80 µs`** per drag frame, with **`0` idle ticks**.

[Launch `#stress`](https://frankorz.com/jellyflow/demo/#stress) · [`examples/egui-studio`](examples/egui-studio) · [Benchmark harness](crates/jellyflow/benches/engine_bench.rs)

## Architecture at a Glance

`Graph<N, E, P>` owns persistent topology and payloads. `GraphStore` commits atomic delta transactions and tracks undo/redo history; hosts with their own domain store can implement `GraphSource` and `GraphCommandTarget` (with `delegate_graph_source!` / `delegate_graph_command_target!` macros to eliminate forwarding boilerplate, or `ReadOnly<S>` for read-only views). Each viewport maintains its own `CanvasView` for measurements, spatial indexes, routed paths, scope-layered projected overrides, selection, hover, folding, focus, and LOD state.

1. **`CanvasEngine::begin_frame_into`** populates a reused, frame-tokenized `MountPlan` for the visible nodes (with `begin_frame` as an allocating convenience wrapper).
2. **Host native layout** lays out widgets and reports `NodeMeasurement` (or zero-copy `NodeMeasurementRef`) sizes and measured ports. Only resting `NodeLod::Full` passes update canonical sizes.
3. **`CanvasEngine::finish_frame_measurements_into` / `finish_frame_into`** builds a reused `FramePlan` and synchronized `HitPlan` with 0 steady-state allocations; adapters resolve ink once per pane via `EdgeInkPlan<C>::resolve_frame_into`, place measured chrome, publish hits atomically via `publish_frame_hits_reusing`, render strokes/overlays through shared `jellyflow::{paint, stroke, routing, grid}` primitives (or hand off `FramePlan::detach()` to async/FFI renderers), and drive repaints/timers from orthogonal `engine.wake_demand() -> CanvasWake`.

[Architecture overview](ARCHITECTURE.md) · [Architecture Decision Records](docs/adr/) · [**Integration & Best-Practices Guide**](docs/best-practices.md) (complete crate map, library-vs-host boundary, 8-paradigm recipes, `egui` & GPUI wiring, and anti-patterns)

## Workspace & Feature Matrix

The three headless crates enforce `#![forbid(unsafe_code)]`, carry zero UI dependencies, and work on both native desktop and `wasm32-unknown-unknown`. `jellyflow-gpui-kit` and the examples maintain standalone manifests and lockfiles for clean backend isolation.

| Crate | Responsibility | Defaults and options |
| --- | --- | --- |
| [`jellyflow`](crates/jellyflow) | Graph, atomic transactions, container folding, organic shared trunks, `EdgeInkPlan`, pure-math tapered outlines, `FramePlan::detach`, `TouchGestureTranslator`, obstacle-aware placement, headless SVG export, LOD & springs | No default features. Enable `json` for persistence. |
| [`jellyflow-layout`](crates/jellyflow-layout) | `LayoutAlgorithm::Tree` (`root_rank_gap`), `Radial`, `Timeline` (`TimelineGeometry`), `Matrix` & 2×2 Quadrant (`MatrixGeometry`), `Shoal 0.13.1` compound DAG, per-axis `LayoutGeometry`, multi-slot edge labels, `to_derived_edge_routes`, container fit & routing | `shoal` by default. Optional `dagre` and `force`. |
| [`jellyflow-mindmap`](crates/jellyflow-mindmap) | Forest editing, `apply_mindmap_command_to_engine`, `WrapSelection`, `LocalSlackFirst` reflow, `MindmapDensity`, ghost slots, `ContainerDropPlacement`, fold compaction, `RevealReturnStack`, `BranchSummary` & `MindmapTheme` | No default features. Optional `shoal`. |
| [`jellyflow-gpui`](crates/jellyflow-gpui) | Official `gpui 0.3` adapter with `CanvasPaintLayer`, `AttachToEdge`, peek reveal, `with_min_hit_size` & custom `TextSelectionHost` | No default features. |
| [`jellyflow-gpui-kit`](crates/jellyflow-gpui-kit) | `gpui-kit 1.1` adapter (mirrored canonically from `jellyflow-gpui/src/shared/`) with `SelectableText` and theme integration | `gpui-pre` by default (official `gpui 0.3`). Opt-in `gpui-fast` (`0.1.24`). |
| [`jellyflow-egui`](crates/jellyflow-egui) | `egui 0.38` adapter for native desktop & WASM with full `CanvasPaintLayer`, `AttachToEdge`, peek reveal, `with_comfortable_hit_targets` & AccessKit parity | No default features. |

| Example | Host | Entry point |
| --- | --- | --- |
| [`gpui-minimal`](examples/gpui-minimal) | Official GPUI `0.3` | Minimal desktop canvas |
| [`study-canvas`](examples/study-canvas) | `gpui-kit 1.1` • `gpui-pre` or `gpui-fast` | Spatial clusters + Types 1–5 research workspaces + 6 mindmap themes |
| [`shader-graph`](examples/shader-graph) | `gpui-kit 1.1` • `gpui-pre` or `gpui-fast` | Typed-port material editor, live PBR preview & WGSL generation |
| [`egui-studio`](examples/egui-studio) | `egui 0.38` • native binary or web `cdylib` | Research (5 archetypes), mindmap, study, shader & 5K stress scenes |

## Quickstarts

The first two snippets run headlessly with zero UI toolkit. The adapter snippets plug directly into an existing GPUI or `egui` application.

### 1. Headless Mindmap Editing, `LocalSlackFirst` & Themes

Use `jellyflow`, `jellyflow-layout`, and `jellyflow-mindmap`. Structural connectors derive from `branch_parent`, so inserting a child or wrapping a freeform selection takes one atomic undoable command.

```rust
use jellyflow::{CanvasEngine, CanvasPoint, CanvasProfile, Graph, GraphStore, Node, NodeId};
use jellyflow_layout::{LayoutGeometry, LayoutScratch};
use jellyflow_mindmap::{
    MindmapCommand, MindmapPolicy, MindmapTheme, PendingNodeSpec, ReflowPolicy,
    apply_mindmap_command,
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut graph = Graph::<&str>::new();
    let root = graph.add_node(Node::new("topic", CanvasPoint::default(), "Research"));
    let mut store = GraphStore::new(graph);
    let policy = MindmapPolicy::default().with_reflow(ReflowPolicy::LocalSlackFirst);

    let command = MindmapCommand::InsertChild {
        parent: root,
        new_node: PendingNodeSpec::new(NodeId::new(), policy.default_card_size),
        side: None,
    };
    apply_mindmap_command(
        &mut store,
        &policy,
        &LayoutGeometry::default(),
        &mut LayoutScratch::default(),
        &command,
        |_| Node::new("topic", CanvasPoint::default(), "Evidence"),
    )?;

    let theme = MindmapTheme::organic_underline_light();
    let mut profile = CanvasProfile::mindmap();
    profile.scene.structural_connectors = theme.structural_connector_mode();
    let mut engine = CanvasEngine::new(profile);
    engine.sync(&store);
    assert!(store.undo());
    engine.sync(&store);
    Ok(())
}
```

### 2. Direct Layout Engine (`LayoutAlgorithm::Tree` & `Timeline` Swimlanes)

Use `jellyflow` and `jellyflow-layout` for explicit control over layout scope, measured geometry, and atomic application. Both `LayoutAlgorithm::Tree` and `Timeline` work in every build with zero optional features.

```rust
use jellyflow::{CanvasPoint, CanvasView, Graph, GraphStore, Node};
use jellyflow_layout::{
    LayoutApplyOptions, LayoutGeometry, LayoutRequest, LayoutScope, TimelineAxis,
    TimelineItemSpec, TimelineOptions, TimelinePosition, TimelineScale, layout,
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut graph = Graph::<&str>::new();
    let a = graph.add_node(Node::new("paper", CanvasPoint::default(), "Word2Vec (2013)"));
    let b = graph.add_node(Node::new("paper", CanvasPoint::default(), "Transformer (2017)"));
    let c = graph.add_node(Node::new("paper", CanvasPoint::default(), "BERT (2018)"));

    let mut store = GraphStore::new(graph);
    let mut view = CanvasView::new();
    view.sync_graph(&store);

    let mut timeline = TimelineOptions::default();
    timeline.axis = TimelineAxis::Horizontal;
    timeline.scale = TimelineScale::Compressed;
    timeline.lane_count = Some(3);
    timeline.items = vec![
        TimelineItemSpec::new(a, 0, TimelinePosition::Point(2013.0)),
        TimelineItemSpec::new(b, 1, TimelinePosition::Point(2017.0)),
        TimelineItemSpec::new(c, 2, TimelinePosition::Point(2018.0)),
    ];

    let request = LayoutRequest::timeline(timeline)
        .with_scope(LayoutScope::Nodes(vec![a, b, c]))
        .with_geometry(LayoutGeometry::from_view(&store, &view));
    let result = layout(&store, &request)?;
    let _lane_bands = result.timeline_bands().unwrap_or_default();
    let changes = result.into_changes(&store, &LayoutApplyOptions::moves_only());
    store.apply_changes(&changes)?;
    Ok(())
}
```

### 3. Official GPUI 0.3

Add `gpui`, `jellyflow`, and `jellyflow-gpui`. Mount `FlowCanvas` in a window builder and attach `.with_layer_painter(...)` to draw world-space cluster hulls, stage chevrons, matrix hairlines, or swimlane bands cleanly behind or above cards.

```rust
use gpui::{App, AppContext as _, Entity, ParentElement as _, Styled as _, div, px};
use jellyflow::{Graph, GraphStore};
use jellyflow_gpui::{FlowCanvas, node_renderer};

pub fn mount(graph: Graph<String>, cx: &mut App) -> Entity<FlowCanvas<GraphStore<String>>> {
    let store = cx.new(|_| GraphStore::new(graph));
    let renderer = node_renderer(|store: &Entity<GraphStore<String>>, node, _, cx| {
        let title = store.read(cx).graph().nodes[&node.id()].data.clone();
        div().p(px(12.0)).child(title)
    });
    cx.new(|cx| FlowCanvas::new("study", store, renderer, cx).with_mindmap_preset())
}
```

### 4. `egui` Native + WebAssembly

Use `egui 0.38`, `jellyflow`, and `jellyflow-egui`. Retain `FlowCanvasState` alongside your store, render each frame via `canvas.show(...)`, and end the block with `canvas.sync_host_mutations(...)` (guard host shortcuts with `jellyflow_egui::ime_state(ui.ctx())`).

```rust
use jellyflow::{CanvasProfile, GraphStore, TextDragPolicy};
use jellyflow_egui::{FlowCanvasCallbacks, FlowCanvasState, NodeRenderContext};

pub fn new_canvas() -> FlowCanvasState {
    let mut profile = CanvasProfile::mindmap();
    // Dragging selectable_text on an already selected card selects text instead of dragging.
    profile.text = TextDragPolicy::SelectWhenSelected;
    FlowCanvasState::new(profile)
}

pub fn draw(ui: &mut egui::Ui, canvas: &mut FlowCanvasState, store: &mut GraphStore<String>) {
    let mut card = |ui: &mut egui::Ui, graph: &GraphStore<String>, node: &mut NodeRenderContext<'_>| {
        let title = &graph.graph().nodes[&node.item.id].data;
        node.set_accessible_label(title.as_str());
        node.selectable_text(ui, title.as_str());
    };
    let mut callbacks = FlowCanvasCallbacks::new(&mut card);
    let _response = canvas.show(ui, store, &mut callbacks);
    canvas.sync_host_mutations(ui.ctx(), store, "Sync canvas mutations");
}
```

Build the web studio from the repository root with `wasm-pack`, serve `site/` over HTTP, and open `demo/#research`:

```sh
wasm-pack build examples/egui-studio --release --target web --out-dir ../../site/demo/pkg --out-name egui_studio
```

## Run the Showcases Locally

With Rust 1.95 or later, launch any paradigm directly from the repository root:

```sh
# Multi-paradigm Research & Study Workspaces (native GPUI / gpui-kit)
cargo run --manifest-path examples/study-canvas/Cargo.toml -- --workspace clusters
cargo run --manifest-path examples/study-canvas/Cargo.toml -- --workspace tree
cargo run --manifest-path examples/study-canvas/Cargo.toml -- --workspace graph
cargo run --manifest-path examples/study-canvas/Cargo.toml -- --workspace argument
cargo run --manifest-path examples/study-canvas/Cargo.toml -- --workspace matrix
cargo run --manifest-path examples/study-canvas/Cargo.toml -- --workspace timeline

# Mindmap theme presets (study|organic|balanced|org|midnight|radial)
cargo run --manifest-path examples/study-canvas/Cargo.toml -- --preset organic
cargo run --manifest-path examples/study-canvas/Cargo.toml -- --preset balanced
cargo run --manifest-path examples/study-canvas/Cargo.toml -- --preset radial

# Shader Graph Studio, egui Studio & minimal GPUI host
cargo run --manifest-path examples/shader-graph/Cargo.toml
cargo run --manifest-path examples/egui-studio/Cargo.toml
cargo run --manifest-path examples/gpui-minimal/Cargo.toml
```

## Development & Verification

<details>
<summary>Full repository verification gates, GPUI mirror check & dependency boundaries</summary>

```sh
python3 tools/sync_gpui_sources.py --check
python3 tools/check_boundaries.py
cargo fmt --all --check
cargo fmt --manifest-path crates/jellyflow-gpui-kit/Cargo.toml --check
cargo fmt --manifest-path examples/study-canvas/Cargo.toml --check
cargo fmt --manifest-path examples/shader-graph/Cargo.toml --check
cargo fmt --manifest-path examples/egui-studio/Cargo.toml --check
cargo fmt --manifest-path examples/gpui-minimal/Cargo.toml --check
cargo nextest run --workspace --all-features --locked
cargo nextest run --manifest-path crates/jellyflow-gpui-kit/Cargo.toml --no-default-features --features gpui-pre --locked
cargo nextest run --manifest-path crates/jellyflow-gpui-kit/Cargo.toml --no-default-features --features gpui-fast --locked
cargo nextest run -p jellyflow -p jellyflow-layout -p jellyflow-mindmap --no-default-features --locked
cargo test --workspace --doc --all-features --locked
cargo test --manifest-path crates/jellyflow-gpui-kit/Cargo.toml --doc --locked
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --all-features --locked
RUSTDOCFLAGS="-D warnings" cargo doc --manifest-path crates/jellyflow-gpui-kit/Cargo.toml --no-deps --locked
cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
cargo clippy --manifest-path crates/jellyflow-gpui-kit/Cargo.toml --all-targets --no-default-features --features gpui-pre --locked -- -D warnings
cargo clippy --manifest-path crates/jellyflow-gpui-kit/Cargo.toml --all-targets --no-default-features --features gpui-fast --locked -- -D warnings
cargo clippy -p jellyflow -p jellyflow-layout -p jellyflow-mindmap --all-targets --no-default-features --locked -- -D warnings
cargo check -p jellyflow --target wasm32-unknown-unknown --no-default-features --locked
cargo check -p jellyflow --target wasm32-unknown-unknown --features json --locked
cargo check -p jellyflow-layout --target wasm32-unknown-unknown --locked
cargo check -p jellyflow-layout --target wasm32-unknown-unknown --no-default-features --locked
cargo check -p jellyflow-layout --target wasm32-unknown-unknown --all-features --locked
cargo check -p jellyflow-mindmap --target wasm32-unknown-unknown --no-default-features --locked
cargo check -p jellyflow-mindmap --target wasm32-unknown-unknown --features shoal --locked
cargo check -p jellyflow-egui --target wasm32-unknown-unknown --locked
cargo clippy --manifest-path examples/study-canvas/Cargo.toml --all-targets --locked -- -D warnings
cargo clippy --manifest-path examples/study-canvas/Cargo.toml --all-targets --no-default-features --features gpui-fast --locked -- -D warnings
cargo nextest run --config-file .config/nextest.toml --manifest-path examples/study-canvas/Cargo.toml --locked
cargo clippy --manifest-path examples/shader-graph/Cargo.toml --all-targets --locked -- -D warnings
cargo clippy --manifest-path examples/shader-graph/Cargo.toml --all-targets --no-default-features --features gpui-fast --locked -- -D warnings
cargo nextest run --config-file .config/nextest.toml --manifest-path examples/shader-graph/Cargo.toml --locked
cargo clippy --manifest-path examples/egui-studio/Cargo.toml --all-targets --locked -- -D warnings
cargo nextest run --config-file .config/nextest.toml --manifest-path examples/egui-studio/Cargo.toml --locked
cargo check --manifest-path examples/egui-studio/Cargo.toml --target wasm32-unknown-unknown --lib --locked
cargo clippy --manifest-path examples/gpui-minimal/Cargo.toml --all-targets --locked -- -D warnings
cargo nextest run --config-file .config/nextest.toml --manifest-path examples/gpui-minimal/Cargo.toml --locked
cargo bench -p jellyflow --no-run --locked
```

</details>

## License

Dual-licensed under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option.
