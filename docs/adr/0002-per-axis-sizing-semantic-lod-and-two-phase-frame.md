# ADR-0002: Per-Axis Node Sizing, Semantic LOD, and Renderer-Neutral Two-Phase Frame Contract

- **Status**: Accepted
- **Date**: 2026-12-07

## Context & Decision Drivers
- Storing `Node::size` as all-or-nothing `Option<CanvasSize>` locks a card's height the moment a user drags its right border to adjust text wrapping width, breaking rich-text auto-height note cards.
- Upstream GPUI (`gpui-pre` / `gpui-fast` used by `gpui-kit`), `egui`, and `iced` do not provide arbitrary GPU `SubtreeTransform` matrix scaling over retained widget trees. Adapters must support zoom-scaled layout/typography and multi-tier semantic LOD (`Full`, `Compact`, `Overview`).
- Previously, `CanvasView::set_node_geometry` unconditionally overwrote `measured_sizes` during overview/LOD rendering and during live resize previews; cancelling a resize with `Escape` left `measured_sizes`, `node_rects`, and routes permanently stuck at the cancelled preview dimensions, while incident edges failed to follow live resize bounds.
- Exposing `pub` fields on cross-seam structs broke external adapters whenever a new capability was added.

## Decision Outcome
1. **Per-Axis Sizing (`NodeSizing`)**:
   - Replace `Node::size: Option<CanvasSize>` with `NodeSizing { width: AxisSize, height: AxisSize }`, where `AxisSize` supports `Auto`, `Fixed(f32)`, and `Range { min: Option<f32>, max: Option<f32> }`.
   - `ResizeHandle` supports all 4 corners and all 4 edges (`Top`, `Right`, `Bottom`, `Left`, plus corners); horizontal-only handles (`Left`/`Right`) update only `width` while preserving `height: AxisSize::Auto`.
2. **Multi-Tier Semantic LOD & Canonical Measurement Protection**:
   - `RenderLayoutOptions` accepts configurable LOD thresholds (`compact_zoom_threshold`, `overview_zoom_threshold`) and assigns every mounted item a `NodeLod::{Full, Compact, Overview}`.
   - `CanvasView::set_node_geometry` accepts a `MeasurementKind::{Canonical, PresentationOnly}` (or explicit `canonical: bool`). Only `Canonical` (`Full` resting) measurements update `canonical_size`; `Compact`/`Overview` cards and active resize previews never overwrite canonical dimensions.
   - `live_edge_route` resolves incident edges for both `dragging_nodes` and `resizing_node`, so edges follow live resize bounds seamlessly and revert instantaneously on `Escape`.
3. **Renderer-Neutral Two-Phase Frame Contract**:
   - Retain Phase A (`build_render_layout_plan`) -> adapter measurement flush -> Phase B (`build_edge_paint_plan`), sharing a per-frame resolved snapshot so Phase A and Phase B never recompute visible edge sets or `InteractionPresentation` twice.
   - Support progressive/lazy measurement (estimated bounds first, refine as visible cards prepaint) instead of forcing adapters to mount thousands of offscreen hidden widgets on Frame 1.
4. **Seam Stability**:
   - Cross-seam data structs (`NodeFacts`, `EdgeFacts`, `RenderLayoutOptions`, `RenderLayoutPlan`, `NodeLayoutItem`, `SessionEffects`, `InteractionConfig`) carry `#[non_exhaustive]` with ergonomic constructors/builders so additive fields remain source-compatible.

## Consequences & Trade-offs
- **Gains**: Unlocks fixed-width/auto-height study cards, razor-sharp typography in `gpui-kit` without `SubtreeTransform`, bug-free live resize + cancel, and stable adapter seams.
- **Costs**: Slightly richer sizing enum (`AxisSize`) and explicit `MeasurementKind` parameter on geometry flush.

## Considered Options
- **Per-axis `NodeSizing` + multi-tier `NodeLod` + canonical guard (Chosen)**: Works identically for GPU-transform renderers and layout-scaled/semantic-LOD toolkits (`gpui-kit`, `egui`, `iced`).
- **Require `SubtreeTransform` in all adapters**: Rejected because upstream GPUI (`gpui-kit`) and immediate-mode Rust GUIs do not expose arbitrary subtree scale matrices, and semantic LOD yields sharper text and higher FPS on 2k–5k rich-text cards.
