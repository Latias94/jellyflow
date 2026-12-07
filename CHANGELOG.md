# Changelog

All notable changes to Jellyflow are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this workspace adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.7.0] - 2026-12-07

Live WebAssembly playground: <https://frankorz.com/jellyflow/demo/> (`#study` · `#shader` · `#stress`)

### Added
- **Headless Core (`jellyflow`)**:
  - **Tri-axis orthogonal topology** (ADR-0001): ordered mindmap branch trees (`branch_parent`, `sibling_order`, `branch_side`), spatial canvas containers (`container`, `extent`, `expand_container`), and node-anchored edges (`EdgeAnchor::{Port, NodeSide, Floating}`, `EdgeKind::{Flow, Structural, Reference}`).
  - **Per-axis `NodeSizing`, 3-tier semantic `NodeLod` (`Full`/`Compact`/`Overview`), and two-phase same-frame pipeline** (ADR-0002): `build_render_layout_plan` -> `set_node_geometry` -> `plan_edges_from_layout`, with canonical measurement protection during resize previews, animations, and non-`Full` LOD passes.
  - **Consolidated `CanvasEngine` facade** (`crates/jellyflow/src/engine.rs`): unified headless camera navigation, bookmarks, view-local fold/focus hoist, atomic splice/dissolve/mute/lock orchestration, and `LayoutSnapshot` animation transitions shared across UI adapters.
  - **Container size animation (`LayoutSnapshot`) & keyboard fold spawn**: `LayoutAnimator` smoothly interpolates both node positions and container bounds (`SizeMotion`, `NodeLayoutItem::animating_size`) while protecting canonical measurements; pressing `F` (`CanvasKeyAction::ToggleCollapse`) spawns unfolded descendants cleanly from their parent anchor.
  - **Semantic interaction & precision gestures** (ADR-0003): `DropZoneArbitrator` + external drag-in (`on_external_drag_*`), Knife Cut (`ToolMode::Cut` / `Ctrl+RightDrag`), Lasso (`ToolMode::Lasso`), atomic edge splicing (`splice_node_onto_edge` / `insert_node_onto_edge`) and inverse `dissolve_node`, `Shift` axis-lock drag / aspect-lock resize, `Alt` snap bypass, view-scoped `EmphasisMode` + `O(k)` subgraph queries, `ViewportHistory` + `ViewportBookmark`, dual-layer fold & `focus_root` hoist with proxied cross-links, `OutlineProjection`, and direct touch/trackpad `CanvasInputSession::on_pan`.
- **Headless Layout (`jellyflow-layout`)**:
  - Native zero-dependency `O(N)` variable-size **FlexTree** mindmap layout (`Right`, `Left`, `Bilateral`, `TopDown`, `BottomUp`, `IndentOutline`) with anchor-stable incremental reflow (ADR-0004).
  - Port-ratio-aware **`merman-layout-shoal`** compound DAG layout, swimlanes (`swimlane_order`), `CardGrid`, obstacle-avoiding orthogonal routing (`route_obstacles`), and multi-selection alignment/distribution (`align_nodes`, `distribute_nodes`, `group_bounds_for_nodes`).
  - **`LayoutResult::into_fitted_geometry_changes`** and **`LayoutOptions::group_padding`** for symmetric container framing and idempotent DAG repacking.
- **Unstyled GPUI Adapter (`jellyflow-gpui`)**:
  - Rebuilt unstyled behavioral canvas over `gpui-kit` (`gpui-base`, dual-engine `gpui-pre` / `gpui-fast`) with same-frame prepaint measurement, 1-line presets (`with_mindmap_preset`, `with_shader_graph_preset`, `with_workflow_preset`), `ctx.nodrag` / `ctx.nowheel` / `ctx.selectable_text`, `EdgeStyleResolver` (two-tone gradients, marching-dash flow animation), `MiniMapStyleResolver`, `EdgeSpliceResolver`, Layer 2C unzoomed overlays, `F2` inline edit, and cross-pane `ExternalDragPayload`.
- **Unstyled `egui` Adapter (`jellyflow-egui`, Native + WebAssembly)**:
  - New `egui 0.38` adapter over `CanvasEngine` targeting Native Desktop and `wasm32-unknown-unknown` with same-frame painter-slot edge routing, 3-tier semantic LOD, zoom-invariant canonical measurement, Layer 2C overlays, `F2` inline edit, and strict zero-idle repaints.
  - Exact **`nodrag_response` / `selectable_text` hit arbitration** backed by `egui::InteractionSnapshot` so fuzzy `interact_radius` button clicks never leak selection onto enclosing cards.
  - **Two-finger multi-touch pan & pinch-zoom** (`egui::MultiTouchInfo`) with automatic single-pointer drag cancellation and staggered finger-lift latching.
  - **AccessKit / ARIA semantic accessibility** exposing canvas `Role::Region`, node `Role::Group` state labels via `NodeRenderContext::set_accessible_label`, and `Role::Button` ports via `track_port` / `track_port_labeled`.
  - **`ExternalDragPayload` / `ExternalDrop`** with live drop-zone previews, wire splicing, and floating cursor ghost pill, plus frozen minimap dragging (`ActiveCapture::MiniMap`).
- **Flagship Showcases & GitHub Pages**:
  - `examples/study-canvas`: 3-pane split study & mindmap studio (`gpui-kit`).
  - `examples/shader-graph`: PBR Shader Graph Studio with typed ports, live CPU PBR sphere, WGSL codegen, and non-destructive mute bypass (`gpui-kit`).
  - `examples/egui-studio`: Dual-target Native + WebAssembly studio (`#study` with click-or-drag `+ Card`, `#shader` with click-or-drag `+ Mul`/`+ Inv`, and `#stress` 5,000-node sandbox) hosted on GitHub Pages at <https://frankorz.com/jellyflow/>.

### Changed
- Modularized `jellyflow` (`store/`, `view/`, `interaction/`) and `jellyflow-gpui` (`canvas/`) into focused submodules with zero public API breaks.
- Rewired both `jellyflow-gpui` and `jellyflow-egui` to delegate camera navigation, bookmarks, fold/focus, splice effects, and layout transitions to `CanvasEngine`.

### Fixed
- Eliminated `#study` `Outline` card overlaps and `Synthesis Frame` member clipping using live measured card sizes and symmetric `GroupPadding`.
- Made `#shader` Shoal DAG `Auto Layout` 100% idempotent across zoom levels and added a `Scramble` button to preview auto-layout cleanly.
- Fixed inverted pan signs in `jellyflow-egui` minimap dragging and `#stress` zoom presets (`100% Full LOD`, `38% Compact`, `16% Overview`, `min_zoom = 0.04`).
- Eliminated sub-pixel zoom-quantization drift on canonical node measurements in `jellyflow-egui`.

## [0.4.0] - 2026-08-08

- Added interactive edge midpoint bending, viewport focus/search APIs, Quick Search palette, and zero-dep engine benchmarks.

## [0.3.0] - 2026-07-07

- Expanded layout algorithms, interaction presets, and GPUI showcase workflows.

## [0.2.0] - 2026-06-13

- Added initial layout crate and interactive GPUI canvas adapter.

## [0.1.0] - 2026-06-12

- Initial headless graph core and viewport primitives.
