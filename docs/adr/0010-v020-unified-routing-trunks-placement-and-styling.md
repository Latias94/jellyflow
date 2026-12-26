# ADR-0010 — Unified routing, shared trunks, overlay placement and styling in v0.20

**Accepted · 2026-12-26** · Builds on [ADR-0009](0009-v018-zero-alloc-render-primitives-and-tactile-craft.md).

## Context and decision drivers

A topic can have both a hierarchy connector and an authored reference to the same peer. A drag can change their order, a fold can proxy an endpoint, and a selection can raise just one leg of a shared branch. The resting view, live preview, hit tests and export need to agree on where each wire starts and which parts belong to the group.

Native measurement adds obstacles after routing. A toolbar needs enough contiguous space, a resize band needs unambiguous hits, and an indicator hidden by native layout must stay inert. The frame loop accommodates these late decisions with reusable storage. Hosts also need one way to express visual intent across GPUI, egui and headless SVG while retaining native colors and existing serialized settings.

## Decision Outcome

### 1. Resolve endpoints before distributing peers

- `FloatingStrategy::resolved_cardinal_side` exhaustively maps `NearestSide`, `HorizontalAuto` and `VerticalAuto` to a side. `RectIntersection` returns `None` and keeps its ray intersection. `EdgeAnchor::centered_cardinal_side` and `BranchAttachment::centered_cardinal_side` identify eligible centers. Ports, off-center ratios and active `BottomUnderline` attachments retain their positions. `NodeConnectAnchorMode::Floating(FloatingStrategy)` carries the chosen strategy through preview and commit.
- **Stage one** resolves visible endpoints, proxies, effective branch direction and route eligibility on canonical anchors. A shared stem reserves its origin before peers spread. **Stage two** orders `ViewEdgeId::Authored` and `ViewEdgeId::Structural` peers together on each affected side, keeping distinct slots for a reference and a branch to the same child. The optional `max_span_ratio` field of `SideAnchorFanOutPolicy::SpreadPeers` caps the total occupied fraction. Changed ratios invalidate budgeted authored routes and refresh derived branches. Live drags and resizes reconsider incident peers of both kinds for paint, picking, cutting and region selection.
- `NodeConnectHandleRolePolicy::AvoidBranchAxes` follows connector sides, including the bottom-to-left outline turn. A nested `BranchLayoutMode::Radial` inside a tree inherits the effective tree direction across layout, navigation, styling and local reflow. A radial solve retains radial geometry. The internal `structural_branch_selectable` check applies `GraphPolicy::default_selectable` to clicks, marquee, lasso and `SelectAll`.
- `NodeLayoutItem::branch_depth` distinguishes a tree root or summary (`Some(0)`), descendants and unassociated cards (`None`). `root_branch` identifies the first branch below the root. `MindmapDensity::{Compact, Comfortable, Airy}` set ordinary spacing and `MindmapPolicy::root_rank_gap` together. `TreeOptions::root_rank_gap` controls the first tree rank or indent. Full placement, summary spacing and local edits honor the same override, falling back to ordinary rank spacing when absent.

### 2. Give the shared stem one physical junction

`EdgeRoute::OrganicTrunk` runs from the parent along its outgoing axis to a junction, then leaves tangentially for each child. A shared stem needs a positive offset, distinct endpoint sides, a representable junction and at least `stem_offset + 16` canvas units of forward span. Explicit waypoints retain their own path. Eligibility is independent of the visible sibling count. Both organic legs and `EdgeRoute::MindmapBranch` damp Bézier arms when transverse displacement exceeds twice the axial span. Ordering the controls along the direction of travel bounds their combined run and prevents backtracking on short legs.

`SharedTrunkPart::{ForkStemAndSpine, OrganicStem, OutlineRail}` describes the split explicitly. Outline rails group by actual rail position and finish before the last rounded turn. Each `SharedTrunkPaintItem` addresses the `EdgePaintPlan` arenas `trunk_commands` and `trunk_crossings` for one generation. Read `plan.generation()`, `plan.trunk_commands(item)` and `plan.trunk_crossing_gaps(item)` on the producing plan. Paint the group behind its interactive legs, with one source marker and one crossing participant under `EdgeCrossingPolicy`. An exiting group contributes one `ExitingTrunkItem` when its last member leaves, subject to the ghost budget.

`TrunkStyleAccumulator<C>` aggregates resting styles by group and applies the shared override before resolving widths. For organic stem length $s$, use $\tau=\min(0.45,s/(s+96))$. The group owns the zoom-adjusted, clamped junction width. With resting start width $W_0$ and reference end width $W_{\mathrm{ref}}$, the join is

$$W_J=(1-\tau)W_0+\tau W_{\mathrm{ref}}.$$

The stem ends at $W_J$ and every leg starts there, regardless of child length. A leg interpolates toward its own end width. Role widening ramps in with smoothstep over the first 15% of leg progress. GPUI, egui and SVG share the split and group width contract. Selection export aggregates the retained members again so omitted siblings contribute neither extent nor ink.

### 3. Place measured chrome before publishing hits

| Need | Geometry and lifetime |
| --- | --- |
| Clip resize hits | `subtract_disjoint_rects_into` produces mutually exclusive fragments. |
| Fit a contiguous rectangle | `maximal_free_rects_into` retains overlapping maximal candidates. Clip expanded obstacles in `f64` before conversion and round free extents inward to preserve clearance even at extreme margins. |
| Place outside a frame | `CanvasEngine` uses current safe insets, occluders and minimap geometry. Reuse `PlacementScratch` with `place_popover_for_node_with_scratch`, `place_popover_at_point_with_scratch` and `clamp_overlay_pos_with_scratch`. |
| Place inside a frame | `FramePlan::place_anchored_overlay` borrows the current plan, unpublished `FrameHits` and earlier floating rectangles. Reuse pane-local `PlacementScratch` for zero steady-state allocations. Custom hosts can pass an `OverlayPlacementRequest` to the pure `place_overlay_avoiding_obstacles` solver. |

Reject candidates covering the anchor, cards, headers, HUD, measured labels, prior overlays, resize bands, handles or active inline editor. Slide along obstacle boundaries and score remaining positions against a bounded `EdgeCorridorCache` including shared trunks. `OverlayPlacementOutcome::DockSuggested { fallback }` lets the host dock or hide the control when floating fails. The fallback is a hint and can overlap content.

Use `RoundedHull::top_left_anchor` and `semantic_zoom_size` for an external title. Adapters expose the projected point as `NodeAdornmentContext::hull_top_left`. Register its measured bounds with `AdornmentRole::GroupHeader`. Stage `OverlayPlacementMemory` per pane and promote it after successful hit publication. A previous rectangle must still be attached to its anchor, valid for the document, focus and owner, and within the cost threshold. Bounded hover bridges preserve edge hover without capturing clicks. Deferred `HitPlan` construction recovers the geometric midpoint independently of displaced labels.

An absent indicator override uses planned geometry. `IndicatorOverride::Visible(rect)` replaces it and `IndicatorOverride::Suppressed` removes its hit. Native suppression survives `CanvasEngine::sync` until fresh publication.

### 4. Resolve semantic color once and share stroke preparation

- **Color.** Core `Rgba8` stores straight-alpha sRGB bytes. The mindmap alias `ThemeColor = Rgba8` preserves the wire format. `SemanticPalette<Rgba8>` distinguishes `merge`, `lasso` and `external_drop` and supplies light and dark high-contrast presets for WCAG AAA text contrast. `CanvasPalette<C>` groups `surface`, `edges`, `labels`, `interaction`, `drop` and `minimap`. GPUI wraps `CanvasPalette<Hsla>` in its local `CanvasTheme` and defaults to `light()`. egui wraps `CanvasPalette<Color32>` and defaults to `dark()`. `CanvasTheme::for_kit_theme` reads `gpui_kit::base::Theme` tokens, including primary ink, accent foreground and surface foreground for contrast. Borrow themes and appearances during rendering.
- **Ink.** Each adapter exposes one `EdgeStyleResolver` over a `Copy` `EdgeStyleTarget<'a>` for edges, trunks, exits, connection previews and summary brackets. `EdgeEmphasisMode` controls automatic width multipliers. `EdgeStyle::merge_over_retained` combines retained values and explicit overrides. Identical gradient endpoints take the solid path. `LabelKnockout::{Inherit, Disabled, Padding}` preserves explicit removal during merging.
- **Chrome.** `CanvasChromeStyle` embeds `OverlayRenderHints` in `overlay` and shares `edge_label_padding_x` and `edge_label_padding_y`. egui's default edge labels participate in measurement, placement, knockouts and hit registration. `DropPreviewStyle` holds configuration and `DropPreviewFrameInputs` carries measured geometry. `MinHitSizes::ZERO` is the default. Both adapters opt into larger targets with `with_comfortable_hit_targets()`. `OffscreenIndicatorStyle` controls pill typography, corners and single counts.
- **Scene.** One `CanvasBackground` controls the pattern, including zoom-reactive `CanvasBackground::legacy_dots`. `SceneSettings::minimap` owns `MiniMapLayout`. Deserialization resolves each nested value first, then legacy flat values, then defaults. Serialization writes the nested form. `MiniMapOptions` bounds edge work and `MiniMapStyle<C>` controls appearance. `ContainerHullOverride::{Inherit, Hide, Style}` resolves per container. A frame-local `NodeChromeHint` feeds `concentric_radius_for_rect` without invalidating canonical measurements. `SceneSettings::summary_bracket_shape` selects `SummaryBracketShape::{CurlyBrace, SquareBracket, StraightBar}` with optional `BranchSummary::shape` overrides.
- **SVG.** `SvgExportCallbacks::with_style_resolver` consumes the same targets and preserves `SvgEdgeStyle` for CSS. The vector pipeline respects marker backoff, label cuts and crossing intervals. Modular dash phase jumps to the visible window. Arc-length halo cuts and gradient bands follow the intended run through turns. Uniform shafts can use native strokes and tapered runs use filled outlines. Export supports `EdgeCrossingPolicy::{Off, Gap, Bridge, Halo}`, dashed convex hulls and mutually exclusive major and minor grid marks.

## Considered Options

- A parallel `OrganicBranchOptions` would duplicate peer spacing and corner inset on the fan-out policy and curvature and stem length on the route.
- Per-edge `taper_start` interpolation gives different widths at the same junction for unequal child lengths. A group width keeps the join continuous under selection.
- One rectangle subtraction algorithm would either duplicate hit regions or split a valid wide toolbar slot across fragments.
- A cross-crate alias such as `type CanvasTheme = CanvasPalette<Hsla>` cannot own inherent adapter methods (Rust E0116). Local newtypes preserve those constructors. The proposed `Copy` design risked moving an estimated 672 bytes per call on hot paths. The native palette size varies with its color type and fields, so adapters borrow it.
- Concave hull triangulation would add dependencies and work for geometry already guaranteed convex by `RoundedHull`.

## Consequences and Verification

The host owns scratch capacity, publication order and docking policy. Arena handles expire with their plan generation. Native theme changes require deliberate ownership transfer or cloning. Persisted settings keep their legacy read paths.

Verify [peer invalidation](../../crates/jellyflow/tests/core_contracts/branch_fan_out.rs), [junction continuity](../../crates/jellyflow/tests/core_contracts/shared_trunks.rs), [placement and suppression](../../crates/jellyflow/tests/core_contracts/placement.rs), [styling and SVG](../../crates/jellyflow/tests/core_contracts/styling.rs), [steady-state allocations](../../crates/jellyflow/tests/zero_alloc_frame.rs) and [mindmap compatibility](../../crates/jellyflow-mindmap/tests/serde_compat.rs). The [v0.20 host recipes](../best-practices.md#v020-host-recipes) exercise the public integration points.
