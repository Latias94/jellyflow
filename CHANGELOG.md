# Changelog

All notable changes to Jellyflow are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this workspace adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

---

## [0.21.0] - 2026-12-27

Cross-platform rendering parity and headless ergonomics release lifting shared trunk width resolution, unified frame edge ink, pure-math tapered stroke outlines, detached render snapshots, per-axis auto-sizing fallbacks, underline baseline alignment, touch gesture translation, and SVG/adapter parity into core across all six crates. See [ADR-0011](https://github.com/Latias94/jellyflow/blob/v0.21.0/docs/adr/0011-v021-cross-platform-parity-and-headless-ergonomics.md) and the [v0.21 cross-platform & headless parity recipes](https://github.com/Latias94/jellyflow/blob/v0.21.0/docs/best-practices.md#cross-platform--headless-parity-recipes).

### Added

- Shared edge ink and pure-math stroke primitives (`jellyflow`): Added pane-owned, zero-allocation `EdgeInkPlan<C>` (`EdgeInkPlanOptions`, `resolve_frame_into`) with lock-free `TrunkStyleAccumulator<C>` exiting-leg junction retention, canonical `EdgePaintPlan::draw_order()` (`EdgePaintOrderItem`), `EdgeStyleTarget::ports()`, pure-math tapered ribbons and crossing geometry (`tapered_stroke_outlines`, `walk_tapered_stroke_outlines_into`, `build_bridge_path_into`, `prepare_crossing_fades_into`, `EdgeCrossingGap::fraction`), and shared visual helpers (`resolve_exiting_node_style`, `resolve_indicator_geometry`, panic-free `resolve_minimap_node_ink`, `rounded_rect_outline_into`).
- Pre-measurement sizing, underline baselines, and port fallback anchors (`jellyflow`, `jellyflow-layout`): Added `NodeSizing::with_fallback` (`fallback: Option<CanvasSize>`, `resolve_axes`), `CanvasEngine::{default_node_size, set_default_node_size}`, `BranchAttachment::bottom_underline_ratio` (`baseline_ratio`, `with_baseline_ratio`, `with_inset_px`, `underline_y`), `Port::with_fallback_ratio` (`fallback_ratio`, `PortFacts::fallback_ratio`, `GraphValidationError::InvalidPortFallbackRatio`, honored across routing, hit testing, Shoal layout, and live connection previews), `MeasuredPort::from_view_rect`, `GraphStore::node_ports`, `LayoutGeometry::{sizes_only, resolve_node_size, edge_label_slot_sizes, resolved_edge_label_size}`, and `LayoutApplyOptions::size_epsilon`.
- Detached render snapshots, hierarchy/trunk metadata, and touch helpers (`jellyflow`): Added `EdgePaintPlan::{detach, path_detached, structural_underline_segment, edge_crossings}`, `FramePlan::detach`, `build_edge_paint_plan_with_options`, `SharedTrunkPaintItem::{parent_branch_depth, parent_is_summary, root_branch, is_root_trunk}`, `NodeLayoutItem::{hierarchy_depth, is_summary, measured, fold_badge_count}`, `EdgePaintItem::{target_side, has_underline_segment}`, `ExitingEdgeItem::trunk_group`, `CanvasView::branch_metadata`, `TouchGestureTranslator` (`TouchId`, `TouchPhase`), `CanvasProfile::with_touch_defaults`, `FitGeometry::{Presented, Resting}`, `GestureSettings::{double_click_timeout_secs, double_click_slop_px}`, `SceneSettings::{reconnect_knob_min_span_px, reconnect_knob_inset_px}`, and SVG `LabelKnockoutScope::{AllIntersectingInk, OwnEdge}`.
- Mindmap styling, atomic factory commits, and external drop placement (`jellyflow-mindmap`): Added `ResolvedUnderline` / `MindmapTheme::resolve_fallback_underline`, `resolve_node_style_from_view`, `MindmapSkeleton::summary_bracket_shape`, `MindmapTheme::apply_to_profile`, `MindmapPolicy::layout_algorithm`, `PendingNodePlacement::apply_to_node`, `PendingNodeSpec::with_fallback_from_hint`, `apply_mindmap_command_to_engine`, `plan_ghost_slot_with_spec`, and `ContainerDropPlacement::{ClampToRelease, PreserveProvidedPosition}` (`try_plan_external_mindmap_drop_with_position`).

### Changed

- Unified `jellyflow-gpui`, `jellyflow-gpui-kit`, `jellyflow-egui`, and headless SVG export onto `EdgeInkPlan<C>`, `EdgePaintPlan::draw_order()`, core bridge/fade stroke builders, and shared exiting/indicator/minimap visual helpers, removing duplicated adapter-local ink and crossing pipelines across all backends and showcase examples (`study-canvas`, `shader-graph`, `egui-studio`).
- Per-axis `NodeSizing` resolution now prefers valid canonical axis measurements before node-level `fallback` and pane `default_node_size` without marking fallback estimates as measured; `LayoutGeometry::sizes_from_view` preserves lone single-axis measurements across document edits, local mindmap reflows, wrap solves, and timeline container checks.
- `MindmapTheme::to_edge_style_with_index` now applies `neutral_trunk` exclusively when `SharedTrunkPaintItem::is_root_trunk()` is true (non-summary document root at depth `0` with at least one structural member), so nested and summary trunks inherit branch colors consistently across focus hoisting and headless SVG export.

### Fixed

- Fixed `BranchLayoutMode::Radial` downgrading `EdgeRoute::OrganicTrunk { underline: true }` emitting a stray 16-unit horizontal target stub instead of terminating cleanly at the target anchor.
- Fixed `export_svg_with` ignoring `EdgeStyle` reset bits and explicit marker backoff overrides on merged shared trunks, drawing summary brackets out of order relative to elevated edges, and omitting `BackgroundVignette`, and updated the rainbow SVG export recipe in `docs/best-practices.md` to use `document_root_branch_indices` and `to_edge_style_with_index`.
- Fixed departing shared-trunk legs losing junction width continuity when surviving siblings restyle on the same frame by retaining prior leg junctions per pane in `TrunkStyleAccumulator<C>`.
- Fixed `jellyflow-gpui` / `jellyflow-gpui-kit` exiting-edge layer ordering and group-resize outline dash parity, and aligned `jellyflow-egui` `DropIntent::AsChild` drop preview styling with attach targets.

### Breaking Changes

- Added `baseline_ratio: Option<f32>` to `BranchAttachment::BottomUnderline`; destructuring patterns without `..` should add `..` or construct the variant with `BranchAttachment::bottom_underline` / `BranchAttachment::bottom_underline_ratio`.
- Added `pub fallback: Option<CanvasSize>` to `NodeSizing` and `pub fallback_ratio: Option<f32>` to `Port<P>` (both `#[serde(default)]` and JSON-compatible); exhaustive struct literals should include `fallback: None` / `fallback_ratio: None` or use the builder constructors (`NodeSizing::auto()`, `Port::new(...)`).

---

## [0.20.0] - 2026-12-26

Major architecture release unifying endpoint fan-out across authored and derived branches, adding organic shared trunks with continuous junction widths, introducing zero-allocation obstacle-aware overlay placement with docking fallbacks and tri-state offscreen indicators, and consolidating the cross-backend styling and SVG stroke pipeline across all six crates. See [ADR-0010](docs/adr/0010-v020-unified-routing-trunks-placement-and-styling.md) and the [v0.20 host recipes](docs/best-practices.md#v020-host-recipes).

### Added

- Exhaustive cardinal anchor resolution and unified peer fan-out (`FloatingStrategy::resolved_cardinal_side`, `EdgeAnchor::centered_cardinal_side`, `BranchAttachment::centered_cardinal_side`, `SideAnchorFanOutPolicy::SpreadPeers::max_span_ratio`, and `NodeConnectAnchorMode::Floating(FloatingStrategy)`), paired with `NodeLayoutItem::{branch_depth, root_branch}`, `TreeOptions::root_rank_gap`, `MindmapPolicy::root_rank_gap`, and `MindmapDensity::{Compact, Comfortable, Airy}` presets.
- Organic shared trunks and continuous junction geometry (`EdgeRoute::OrganicTrunk`, `SharedTrunkPart::{ForkStemAndSpine, OrganicStem, OutlineRail}`, arena-backed `SharedTrunkPaintItem` via `EdgePaintPlan::{generation, trunk_commands, trunk_crossing_gaps}`, `ExitingTrunkItem`, `TrunkStyleAccumulator<C>`, steep aspect-ratio Bézier damping with non-backtracking controls on `OrganicTrunk` and `MindmapBranch`, and group-owned junction widths across GPUI, GPUI Kit, egui, and SVG).
- Dual rectangle-subtraction primitives (`subtract_disjoint_rects_into` and `maximal_free_rects_into`), zero-allocation obstacle-aware overlay placement (`place_overlay_avoiding_obstacles`, `OverlayPlacementRequest`, `OverlayObstacle`, `OverlayObstacleKind`, `OverlayPlacementOutcome::{Floating, DockSuggested}`, `FramePlan::{place_anchored_overlay, place_selection_overlay_avoiding, place_node_hover_chrome_avoiding, place_edge_hover_action_avoiding}`, `PlacementScratch`, `EdgeCorridorCache`, `OverlayPlacementMemory`, and `CanvasEngine::{clamp_overlay_pos_with_scratch, place_popover_for_node_with_scratch, place_popover_at_point_with_scratch}`), external hull header helpers (`RoundedHull::top_left_anchor`, `semantic_zoom_size`, `AdornmentRole::GroupHeader`, `NodeAdornmentContext::hull_top_left`), and explicit tri-state offscreen indicator overrides (`IndicatorOverride::{Visible, Suppressed}`).
- Core styling primitives and bridges (`Rgba8`, `SemanticPalette<Rgba8>` with dedicated `merge`, `lasso`, and `external_drop` tokens plus WCAG AAA high-contrast presets, grouped `CanvasPalette<C>`, `CanvasTheme::for_kit_theme` foreground-contrast mapping in `jellyflow-gpui-kit`, `EdgeEmphasisMode`, `EdgeStyle::merge_over_retained`, tri-state `LabelKnockout::{Inherit, Disabled, Padding}`, `MiniMapLayout` on `SceneSettings::minimap`, `DropPreviewStyle` + `DropPreviewFrameInputs`, `MinHitSizes`, `ContainerHullStyle<C>` + `ContainerHullOverride::{Inherit, Hide, Style}`, frame-local `NodeChromeHint` + `concentric_radius_for_rect`, `SummaryBracketShape::{CurlyBrace, SquareBracket, StraightBar}` with optional `BranchSummary::shape`, `OffscreenIndicatorStyle`, `CanvasBackground::legacy_dots`, `ThemeGridKind::Cross`, and `MindmapTheme::{to_canvas_palette, to_canvas_background, to_edge_style, to_edge_style_with_index}`).
- Built-in default edge-label renderer in `jellyflow-egui` (with `CanvasAppearance::default_edge_labels` opt-out across GPUI and egui) and full SVG stroke parity in `export.rs` (visible-window modular dashes, arc-length `Halo` cuts and gradient bands, `EdgeCrossingPolicy::{Off, Gap, Bridge, Halo}`, `ExportScope::Selection` trunk re-aggregation, dashed convex `ContainerHullStyle` hulls, and mutually exclusive major/minor `CanvasBackground` patterns).

### Changed

- Two-stage unified `ViewEdgeId` peer fan-out now distributes authored and derived structural edges together on shared sides (including live drag and resize previews) after resolving shared stems, while preserving `root_rank_gap` during local mindmap reflows.
- Adapters place measured chrome sequentially (`EdgeLabelPass`, selection overlay, node hover chrome, edge hover action, and offscreen indicators) before publishing `FrameHits`, avoiding cards, container headers, `GroupHeader` adornments, HUD occluders, minimaps, resize bands, handles, active inline editors, and bounded edge corridors; `CanvasEngine` out-of-frame popover and multi-panel fit helpers now avoid all `engine.occluders()` and minimaps and rank constrained fits by actual visibility inside free areas.
- `jellyflow-mindmap::ThemeColor` is now a type alias for `jellyflow::Rgba8` (preserving `{r, g, b, a}` JSON wire compatibility with `v0_14_theme.json`), `SceneSettings::minimap` resolves explicit nested fields first before falling back to legacy flat minimap fields, and `jellyflow-gpui` retains `CanvasTheme::default()` as `light()` while `jellyflow-egui` retains `dark()`.
- Refactored the `study-canvas`, `shader-graph`, and `egui-studio` showcases onto the unified v0.20 styling APIs with branch-harmonized chapter frames, centered hero root pills, balanced fan-out, and compiled v0.20 recipes in `docs/best-practices.md`.

### Fixed

- Fixed `SideAnchorFanOutPolicy::balanced()` silently skipping `FloatingStrategy::HorizontalAuto` and `FloatingStrategy::VerticalAuto` edges so multi-branch freeform connectors fan out cleanly instead of stacking on one midpoint.
- Fixed `NodeConnectHandleRolePolicy::AvoidBranchAxes` missing the bottom-to-left outline turn and single-wing `Bilateral` roots, fixed nested `BranchLayoutMode::Radial` losing inherited tree direction across layout/navigation/reflow, enforced `structural_branch_selectable` consistently on `SelectAll`, and kept standalone focused cards at `branch_depth: None`.
- Fixed `resolve_edge_ink` enabling gradient paths when start and target colors are identical, fixed `jellyflow-egui` `MergeInto`, `Lasso`, and light-surface external drop colors, and eliminated double-thickening of selected and hovered wires in `shader-graph` and `egui-studio`.
- Fixed `Compact` LOD hover chrome hit/paint divergence between GPUI and egui, fixed `Suppressed` offscreen indicators reverting to invisible clickable hits across `CanvasEngine::sync`, and removed manual toolbar offset shims from `study-canvas` and `shader-graph`.

### Breaking Changes

- Unified edge styling onto one `EdgeStyleResolver` taking `#[derive(Clone, Copy)] EdgeStyleTarget<'a>` (`Edge { item, role }`, `SharedTrunk`, `ExitingEdge`, `ExitingTrunk`, `SummaryBracket`, `ConnectionPreview`); removed `EdgeVisualStyleResolver` and the duplicate `attach_target` field.
- Replaced flat `CanvasTheme` structs with grouped `CanvasPalette<C>` wrapped in local `CanvasTheme` newtypes (`Deref<Target = CanvasPalette<NativeColor>>`; borrow themes and appearances instead of copying), embedded `OverlayRenderHints` in `CanvasChromeStyle::overlay`, and replaced legacy `CanvasAppearance::{grid, grid_spacing}` with a single `background: CanvasBackground` (migrate with `CanvasBackground::legacy_dots(spacing)`).
- Made `SceneSettings::minimap: MiniMapLayout` the single geometric source of truth across GPUI, GPUI Kit, and egui (removing `egui` `CanvasAppearance::minimap`), aligned `CanvasAppearance` fields (`edge_width`, `edge_emphasis`, `drop_preview`, `minimap_style`, `hull_style`, `indicator_style`, `default_edge_labels`, and `min_hit_sizes` defaulting to `MinHitSizes::ZERO`), and split `DropPreviewOptions` into `DropPreviewStyle` plus `DropPreviewFrameInputs`.
- Upgraded label knockout and container hull callbacks to explicit tri-state `LabelKnockout::{Inherit, Disabled, Padding}` and `ContainerHullOverride::{Inherit, Hide, Style}`, and changed `FramePlan::place_*_avoiding` overlay helpers to return `OverlayPlacementOutcome::{Floating, DockSuggested}`.

---

## [0.19.2] - 2026-12-25

SemVer-compatible hardening, performance, and cross-adapter parity release across all six crates: large-scene zero-allocation closure, bounded crossing detection and early-exit `GraphSource` traversal, separated host-projection vs fold-compaction ownership with unified coordinate-lock guards, safer guarded history and clipboard isolation, and critical GPUI/GPUI Kit/egui focus, IME, deadlock, and accessibility fixes.

### Added

- `ConnectionPolicy::{default_edge_route, default_edge_source_marker, default_edge_target_marker}` (`with_default_edge_source_marker`) and `GraphStore::{for_profile, with_profile_edge_defaults, try_with_edge_defaults, try_set_default_edge_route}` let hosts construct profile-aligned stores in one call (with `CanvasProfile::shader_graph()` defaulting new edges to `EdgeRoute::shader_noodle()` and `EdgeMarkerKind::None`).
- Dyn-compatible early-exit traversal and constant-time cardinality hints on `GraphSource` (`try_for_each_node`, `try_for_each_edge`, `exact_node_count`, `exact_edge_count`), implemented for `Graph` and `GraphStore` so minimap edge limits and `jellyflow-layout` `WorkBudget` stop in `O(1)` when exhausted.
- Separated host-projection vs ephemeral fold-compaction layering and coordinate-lock inspection (`CanvasView::{coordinate_lock_rev, first_locked_coordinate_write, pane_id, canonical_axis_measured_size, fold_compaction_overrides}`, `PaneId::as_u64`, `CanvasEngine::{replace_fold_compaction_overrides, edit_generation}`, `LayoutGeometry::view_origin`, `MountPlan::set_edge_paint_margin_px`, `RenderLayoutOptions::edge_paint_margin_px`, and `EdgeInkInput`/`EdgePaintItem` `source_marker_backoff_px`).
- Adapter edit-session and timer seams on GPUI / GPUI Kit (`FlowCanvas::{active_edit_generation, end_edit_if_current, set_active_editor_focus_handle, set_viewport_settle_delay_now}`) and shared `CanvasA11yFormatter` publication for visible connections, ports, summary brackets, and offscreen indicators.

### Fixed

- **Large-scene zero-allocation & performance bounds (`jellyflow`)**: Eliminated hidden std driftsort heap allocations on >200-node scenes across all 6 crates (replacing `build_node_layout_into` dragged-node elevation with an `O(N)` reused `NodeScratch::dragged_foreground` partition), reused live-route buffers for waypoint/parallel/`Polyline`/`ForkSpine`/`MindmapBranch` drags, eliminated per-edge allocations in `visible_endpoint_or_proxy`, scoped `summary_bounds` caching to affected summary subtrees, bounded `add_crossings` with deterministic pair/segment work budgets plus per-frame visible-segment caching (preventing `O(E^2 * S^2)` stalls on non-intersecting oblique or long zigzag edges), and eliminated secondary quadratic hotspots in offscreen indicator placement, dense auto-labels, long lassos, multi-label sampling, resize-band clipping, overlay indexing, and projected container fitting.
- **Budgeted preview, interaction & rendering SSOT (`jellyflow`, `export`)**: Unified budgeted straight previews (`max_dirty_routes_per_frame`) across formal frames, pointer hit plans, marquee selection, knife cuts, and edge-label drags without draining dirty queues on passive input or spinning `wake_demand()` when budget is `Some(0)`; fixed click-to-reconnect deleting edges on magnetically snapped rejected targets, stale `ClickArmed` port reuse, `Strict` `In`-port direction consistency, active bend gestures overwriting remote route changes, occluded `PendingClick` collapsing multi-selection, overflowing waypoint truncation, non-finite pinch detent pollution, infinite low-decay `PanInertia` coasting, `CanvasEffects::merge` redraw preservation, `SummaryBoundsCache` lock-poison recovery, and extreme-coordinate (`±2e38`) `NaN`/`Inf` routing and ribbon guards; aligned native edge `z_index` ordering, separate source/target folded-proxy marker backoffs, SVG arc-length segmented gradients, semi-transparent `ForkSpine` opacity grouping, SVG crop obstacle ordering, and `BottomUnderline` label masks.
- **Store, guarded history & arrange integrity (`jellyflow`)**: Compacts net-no-op intra-transaction structural edits while preserving replay-index integrity across same-ID port/node recreations without clobbering newer remote edits during guarded undo/redo; verifies endpoint direction in `StagedPolicyGate`, dependency ownership on cascaded delete redo, and label identity on extra-label undo; clears internal `GraphStore` clipboard on `reload_graph`/`replace_graph`; rejects stale `CanvasView` inputs and respects fixed anchors and multi-ULP extent bounds in `plan_align_nodes`/`plan_distribute_nodes`/`plan_match_size`.
- **Projection locks, layout & mindmap accuracy (`jellyflow-layout`, `jellyflow-mindmap`)**: Kept host projections intact across `restore_state` fold changes, `begin_peek_reveal`/`end_peek_reveal`, and `toggle_fold_compacted`/`sync_fold_compaction`; enforced pane and `coordinate_lock_rev` write-set guards on `PreparedLayoutApply`, `MindmapPlan`, `MindmapCommitReport::after_drop`, and `align_nodes_in_view`; respected `LayoutScope` in `Timeline` container binding, opposite-wing grandchildren in `Radial` cross-wing summaries, single-component non-root `Radial` pin avoidance, collapsed constrained child containers in `Shoal`/`Grid`, single-axis canonical measurements in `LayoutGeometry::from_view`, folded hidden self-loop suppression, `FlexTree` `Radial` ancestor inheritance, large-coordinate `Freeform`/`Matrix`/`Timeline` precision, unified projected external drops with persisted `NodeExtent` validation, `CustomRegion` `Unhandled` fallback, and `SetBranchConnector` non-geometric preview preservation.
- **GPUI, GPUI Kit & egui adapter safety (`jellyflow-gpui`, `jellyflow-gpui-kit`, `jellyflow-egui`)**: Eliminated re-entrant UI deadlock calling host `KeyResolver` inside `egui::Context::input` write lock; unified multi-viewport `ImeTracker` teardown across non-explicit edit exits, custom `SpacePan` key release during IME, same-batch wheel `End` ownership, native `Paste` keymap/gesture correlation, and keyboard/AccessKit offscreen indicator activation; switched GPUI/Kit to `on_focus_out` subtree blur (preventing child inline editors from triggering `WindowBlur`), fixed out-of-bounds pinch completion, `A -> B -> A` `ViewportSettled` delivery, sub-unit high-zoom port measurements, per-contour `MoveTo` dash phase resets, and Kit `Root` `Tab`/`Copy` repeat & focus handoff.

---

## [0.19.1] - 2026-12-24

SemVer-compatible tactile craft release adding live camera-sync across all active gestures, mid-gesture `Space` panning, camera-motion hover suppression with zero-allocation continuous fallback, unified optical handle `hover_progress`, opt-in 100% zoom detents and bounded rubber-band overscroll, configurable marquee selection modes, and `WireDrop::reconnecting_edge`.

### Added

- Live camera-sync across all active gestures (`DraggingNodes`, `ExternalDragging`, `Connecting` including `ClickArmed`, `Marquee`, `Lasso`, `Cut`, `ResizingNode`, `ResizingGroup`, `BendingEdge`, `DraggingEdgeLabel`, and `HeldPointer::Branch`) on wheel, pinch, smooth-zoom ticks, instant camera commands, and programmatic viewport updates, backed by `GraphSource::validate_connection_preview` on read-only ticks while preserving zero-allocation steady-state loops.
- Mid-gesture `Space` temporary panning: hold `Space` during an active canvas gesture to pan directly (suspending edge auto-pan and showing grab/grabbing cursors), release `Space` to resume seamlessly, or release the pointer first to commit under the displayed camera transform before snapping back from overscroll.
- Live `ModifiersChanged` recomputation for marquee and lasso selection (including pre-threshold `PendingMarquee` and `PendingLasso` mode updates while preserving the press baseline), instant `CursorHint::Crosshair` hover feedback for configured `NodeBodyConnectModifier` shortcuts honoring press ownership, plus `MarqueeSelectionMode::{Intersects, Contains, Directional}`, `InteractionSettings::marquee_select_edges`, and `InteractionPresentation::marquee_contains_mode`.
- Default idle hover suppression during active camera motion (`InteractionSettings::suppress_hover_during_camera_motion`, default `true`) with deterministic post-settle restoration, zero-allocation steady-state hover refresh when disabled (including simultaneous layout and camera animations), and unified optical `hover_progress` on `ResizeHandleItem`, `BendHandleItem`, and `ReconnectKnobItem` across core and shared overlays.
- Opt-in 100% zoom detent (`ZoomDetent::hundred_percent()` via `CameraSettings::with_zoom_detent` / `set_zoom_detent`, plus GPUI / GPUI Kit / egui builder and live setter parity) with non-sticky breakout physics across GPUI and egui move-only scroll streams, and opt-in bounded-canvas rubber-band panning (`MotionProfile::with_overscroll_resistance`) with spring return (instant under `reduce_motion`).
- `WireDrop::reconnecting_edge: Option<(EdgeId, EdgeEndpoint)>` identifying the existing edge and moved endpoint when an empty-space `CanvasEvent::WireDropped` came from reconnecting an edge (via a reconnect knob or single-capacity port), letting hosts cleanly distinguish reconnect cancel/disconnect from brand-new wire card creation (`None`).

### Fixed

- Qualified standard library paths in `delegate_graph_source!` and `delegate_graph_command_target!` via `::core` and `$crate::__private` so downstream crates shadowing `Result`/`String`/`Option`/`Vec` or compiling under `#![no_std]` with `alloc` expand cleanly without compile errors.

---

## [0.19.0] - 2026-12-24

Focus hoisting now stays orthogonal to read-only projected views, mixed canvases gain per-node coordinate protection (`ProjectedNodesOnly`) backed by unified drag/resize/planner guards, and accessibility localization shrinks from 14 root exports to a single `CanvasA11yElement` enum with closure-friendly fallback and zero English leaks. See the [migration guide](docs/best-practices.md#migrating-from-v018-to-v019).

### Added

- `LayoutCoordinatePolicy::ProjectedNodesOnly` (`#[non_exhaustive]`) lets hybrid panes protect projected nodes and scopes from coordinate writes while keeping unprojected freeform cards and containers freely draggable, nudgeable, resizable, and auto-expanding.
- Single-source projection and interaction predicates on `CanvasView` (`layout_coordinate_policy()`, `is_node_projected(id)`, `locks_node_coordinates(id)`, `can_drag_node(policy, node)`, and `can_resize_node(policy, node)`) plus `DropPolicy::allows_internal_drop()`.
- Slim 3-export accessibility localization surface: `CanvasA11yElement<'a>` (including `Connection { structural, .. }` and `Port { port, label, side, enabled }`), single-method `CanvasA11yFormatter` (with blanket impls for partial fallback closures `Fn(CanvasA11yElement<'_>) -> Option<String>`, `Rc<T>`, and `Arc<T>`), and `default_a11y_label`.

### Changed

- `FlowCanvas::set_focus_root(root, window, cx) -> bool` (GPUI and GPUI Kit) drops the bare `fit_after: bool` parameter and implicit camera fit, matching `CanvasEngine` and `EguiCanvas`; call `fit_view` or `fit_content_avoiding_minimap` explicitly when framing is desired.
- Coordinate-locked nodes under `ProjectedView` or `ProjectedNodesOnly` are draggable only when at least one internal drop rule or valid `CustomDropRegion` is active, preventing ghost drags with no legal commit target.
- `jellyflow-gpui`, `jellyflow-gpui-kit`, and `jellyflow-egui` store `Option<Rc<dyn CanvasA11yFormatter>>` with zero default allocation, accept `impl CanvasA11yFormatter + 'static` in `with_a11y_formatter`, clear back to English via `set_a11y_formatter(None, ...)`, and pass raw optional titles and port sides into host formatters without pre-baked English placeholder strings.

### Fixed

- Preserved projected positions, scope container frames, projected hulls, and derived routes across `set_focus_root` transitions, focus-root deletion, Undo/Redo, and all compacted `jellyflow-mindmap` reveal/peek/return flows while suspending projected overrides cleanly when switching back to `PersistentDocument`.
- Aligned mixed-selection drags, container extent clamping (`NodeExtent::Container`), left/top locked-card resizes, arrangement planners (`plan_align_nodes`, `plan_distribute_nodes`, `plan_match_size`), and `jellyflow-mindmap` planners/commits (`handle_mindmap_drop_detailed`, `apply_mindmap_plan_to_engine`, pure-view projected reflows) with `CanvasView::locks_node_coordinates`.
- Eliminated the `branch_label().replacen("Branch", "Edge", 1)` localization bug for non-English formatters and fixed `spatial_projection` parity for valid `CustomDropRegion` entries and route-only projected scopes.

### Breaking Changes

- `FlowCanvas::set_focus_root` now takes `(root, window, cx) -> bool` without `fit_after: bool`; remove the boolean argument and call `fit_view` explicitly if you want a camera move.
- `LayoutCoordinatePolicy` is now `#[non_exhaustive]` with the added `ProjectedNodesOnly` variant; add a wildcard arm when matching exhaustively.
- Removed the legacy v0.16 standalone `format_*_a11y*` helpers, the 6 per-surface `*A11yContext`/`*A11ySummary` structs, `DefaultCanvasA11yFormatter`, and the 9 per-surface methods on `CanvasA11yFormatter`; implement `CanvasA11yFormatter::format(&self, element: CanvasA11yElement<'_>) -> String` or pass a closure returning `Option<String>` to `with_a11y_formatter`.

---

## [0.18.0] - 2026-12-23

Steady-state frames now run with zero heap allocations across reused scene buffers while sharing edge ink, stroke preparation, crossing cuts, markers, overlays, and SWR raster caching directly from core across GPUI, `gpui-kit 1.1`, `egui`, and SVG export. Read-only projected views, decoupled tactile handles, and customizable keymaps simplify split-pane and knowledge-canvas hosts. See [ADR-0009](docs/adr/0009-v018-zero-alloc-render-primitives-and-tactile-craft.md) and the [host recipes](docs/best-practices.md#v018-host-recipes).

### Added

- Zero-allocation frame pipeline (`begin_frame_into`, `finish_frame_into`, `finish_frame_measurements_into`, `FinishFrameStatus`, flat `EdgePaintPlan` arena with `EdgePathView`, single-owner `FrameChrome`, bounded `HitGeometry`/`FrameHits` pools, lazy exit ghosts, and a 27-workload zero-allocation gate in `tests/zero_alloc_frame.rs`) alongside deterministic `FrameBudgetPolicy::{unbounded(), balanced(), strict()}`, `CrossingBudgetPolicy`, and pull-only `FrameProtocolCounters`.
- Orthogonal event-loop wake demand and monoid effects (`engine.wake_demand() -> CanvasWake { redraw, motion, settle }`, read-only `engine.tick(&source, dt)` / `tick_with_handlers`, `CanvasEffects::merge`, `take_pending_effects()`, single-delivery `NodeFoldToggled` / `FocusRootChanged` / `ViewportSettled` events, and `hide_minimap_override()` / `clear_minimap_override()`).
- Shared backend-agnostic rendering, stroke, routing, grid, raster-cache, and input primitives in core (`resolve_edge_ink`, `prepare_edge_stroke_into` & `FramePlan::prepare_edge_stroke_into`, cusp-safe `ScreenCubic`, `RibbonMeshBuilder` with variable-width ink & `PointerSample::pressure`, `GradientBandBuilder`, 2-phase `EdgeLabelPass`, `InteractionOverlayScene`, `DropPreviewScene`, `DropPreviewLabels`, `build_vignette_trapezoids`, `walk_even_odd_scanlines`, `resolve_marker_shape`, `resolve_edge_marker_poses`, `halo_total_extra_width_px` / `halo_per_side_spread_px`, `BackgroundPattern::sanitized()`, `FramePlan::place_offscreen_indicators_into`, `SwrRasterCache` / `RasterSlot` / GPUI `CachedRasterSlot` + `is_raster_frozen()`, `ImeState`, `ClipboardOwnershipTracker`, and `resolve_clipboard_shortcut`).
- Read-only projected views and unified stamped application (`LayoutCoordinatePolicy::ProjectedView`, `CanvasProfile::projected_mindmap()` / `projected_outline()`, scope-layered projected positions, pane-local `view_container_rect_overrides`, routes, and transient hulls in `CanvasView`, `StampedLayoutResult::try_apply_view_patch`, `apply_stamped_layout_to_engine` with `PreparedLayoutApply` / `LayoutApplyReport`, `GroupPadding::into_container_padding` / `From<GroupPadding> for ContainerPadding`, `apply_mindmap_plan_to_engine` with `MindmapCommitReport`, public `MindmapPlan::validate_for`, and adapter seams `FlowCanvas::with_engine_and_source_mut` and `FlowCanvasState::with_engine_effects`).
- Tactile handle craft, zero-handle connection flows, semantic drop extensions, and customizable keymaps (`ResizeHandleStyle::{CornersWithEdgeHit, EdgeHitOnly, EightHandles}`, `ConnectTriggerMode::ClickEmitOrDrag` + `CanvasEvent::ConnectHandleClicked`, calm progressive connect handles via `ConnectHandleVisualStyle` & `ConnectHandleGlyph`, programmatic `begin_connect_from_node` / `begin_connect_from_port` + `is_connecting()`, opt-in `NodeBodyConnectModifier::{AltShift, Alt, Secondary}`, in-place `set_show_node_connect_handles` / `set_node_connect_handle_visibility` / `set_node_body_connect_modifier`, universal occluder/minimap/LOD/small-card handle culling, `WireDropPlan` / `plan_wire_drop_creation`, `CustomDropRegion` / `DropIntent::CustomRegion`, mixed-anchor `resolve_splice_anchors` / `commit_resolved_splice_drop`, `HitTarget::SummaryBracket`, `KeymapOverrides` with portable `KeyChord::secondary` / `ModifiersState::SECONDARY`, `CanvasInput::KeyBinding` / `dispatch_key_binding`, and cross-adapter `with_key_resolver`, `with_comfortable_hit_targets`, and re-export parity).

### Changed

- Thinned `jellyflow-gpui`, `jellyflow-gpui-kit`, and `jellyflow-egui` onto shared core style, edge-ink, stroke-preparation, grid, marker, overlay, label-pass, IME, and clipboard primitives so all native backends and SVG export share one geometric source of truth.
- Upgraded `jellyflow-gpui-kit` and the GPUI showcase examples (`study-canvas`, `shader-graph`) to `gpui-kit 1.1.0` and `gpui-fast 0.1.24`.
- Made `ResizeHandleStyle::CornersWithEdgeHit` (4 visible corner dots plus invisible `±4 px` edge hit bands), calm hollow resting `ConnectHandleVisualStyle::Progressive` dots, and `NodeConnectHandleVisibility::NearestSideOnHover` on `CanvasProfile::spatial_hypertext()` the defaults, with `Alt` centered resize, continuous diagonal `Shift` uniform resize, double-click auto-fit resize reset, and HUD-safe cursor suppression.
- Upgraded `FramePlan` edge crossings to exact two-curve narrow-phase cuts governed by `CrossingBudgetPolicy` and deferred exit-ghost materialization lazily by version.

### Fixed

- Anchored obstacle-displaced edge-label drags to their published `FrameHits` visual center to prevent grab jumps, kept sharp-corner backed-off arrowheads axially aligned in `walk_corner_safe_chord_back`, and fixed coarse bounds for bent `Bezier { center: Some(_) }` routes.
- Preserved pane-local host settings across `reset_profile_preserving_view`, reconciled `edit.focus_root` in `sync_receipt_effects` when the focused node is deleted, and cleared `PointerLeave` occlusion latches cleanly.
- Guarded `UndoOp::{Connect, Reconnect}` replay against deleting remotely reconnected edges, made `replace_on_single_capacity` respect non-deletable and hidden edges, and fixed `ConnectionMode::Loose` splice backtracking when a custom validator rejects an anchor pair.
- Fixed GPUI literal `+`, `=`, and `-` keystroke mapping, flushed deferred minimap overrides cleanly on drag end or cancellation, and preserved hidden members of pinned inner containers inside unpinned collapsed outer containers during mindmap fold compaction.

### Breaking Changes

- `DropHandler` and `on_drop_handler` now receive `(target, view: &CanvasView, request)`, and only `DropCommitOutcome::Unhandled` allows fallback; add the `&CanvasView` parameter to custom drop closures.
- Removed `CanvasChromeStyle::connect_handle_show_plus`; configure connect-handle visuals with `with_connect_handle_visual_style(ConnectHandleVisualStyle::*)` and `with_connect_handle_hover_glyph(ConnectHandleGlyph::{Plus, DirectionalArrow, None})`.
- `ResizeHandleStyle::CornersWithEdgeHit` and `NodeConnectHandleVisibility::NearestSideOnHover` on `CanvasProfile::spatial_hypertext()` replace 8 always-visible resize squares and 4 simultaneous connect dots by default; restore the previous chrome with `ResizeHandleStyle::EightHandles` and `NodeConnectHandleVisibility::HoveredOrSelected`.
- `EdgePaintPlan` stores flattened paths and crossing gaps in borrowed arenas (`frame.edge_plan.path(item, view)` / `crossing_gaps(item)`), `FrameChrome` is single-owned on `FramePlan` (`frame.resize_handles()`, `connect_handles()`, `edge_labels()`), adapters re-alias generic core style types (`CanvasBackground<C>`, `MiniMapStyle<C>`, `EdgeStyle<C>` with `with_dash`), and `jellyflow-gpui-kit` now requires `gpui-kit 1.1`.

---

## [0.17.0] - 2026-12-23

Several panes can now edit one document while keeping independent cameras, folds and layouts. Controlled stores can report exactly what each command changed. See [ADR-0008](docs/adr/0008-v017-production-host-seams.md) and the [host recipes](docs/best-practices.md#v017-host-recipes).

### Added

- Controlled stores can build precise receipts with `ChangeReceipt::from_transition` and `ContentDelta`, return `PasteOutcome::Committed`, and surface skipped history entries through `CanvasEvent::UndoConflict`. `GraphFragment` and `UngroupContainerPlan` support compound edits.
- `StampedLayoutResult` and `StampedEdgeRouteResult` let hosts reject stale work. `ViewLayoutPatch` projects a solve into one pane. `MindmapCommitTarget` supports atomic external mindmap drops with host payloads.
- Direct editing, selection, fold and SVG export commands support menus and toolbars. GPUI publishes `DocumentCommitted` and egui returns `committed_receipts`. Both report canonical geometry changes through `MeasurementDelta`.
- `ViewportAnchor`, `FocusOptions`, `fit_subtree` and interactive offscreen indicators help users navigate narrow panes. `settle_animations` and `cancel_active_gesture` give hosts explicit lifecycle controls.
- `CanvasA11yFormatter` localizes accessible labels, including the minimap group. egui adds `DropPreviewLabels`. SVG export accepts host text measurements, language and direction.

### Changed

- Camera activity, viewport settlement, layout transitions and drag previews have separate queries. System and host reduced-motion preferences combine independently. Pan inertia separates launch and stop speeds.
- Graph clipboard ownership follows the loaded document across panes. Controlled targets can override `cut_selection` to publish a copy only on successful deletion. `TabNavigationPolicy` and `EndEditFocusPolicy` let hosts coordinate keyboard traversal and editor focus.
- Simplified cards keep their routed bounds by default. Full-detail egui cards wrap CJK text within bounded widths before measuring height. Renderers can distinguish a stored lock from drag and resize permissions.

### Fixed

- Paste and duplicate respect `HostShortcutPolicy::EmitEvent`. Graph copies in egui leave the system clipboard untouched. An unhandled splice can reach the adapter resolver, and completion checks both replacement edges.
- GPUI recovers missed frame callbacks, resumes animation when a window becomes visible and moves subscriptions with the canvas. GPUI Kit confines native text selection to the owning pane.
- Resizing a stationary viewport keeps its motion kind idle. Smooth wheel zoom brakes an interrupted pan without reversing direction.

### Breaking Changes

- `LayoutResult::timeline_bands()` returns `Option<&[TimelineBand]>`. Use `timeline_bands().unwrap_or_default()` for the previous empty-slice behavior.
- Pass position maps or iterators directly to `set_view_layout_overrides` and `replace_all_resting_overrides`. Remove ambiguous trailing `.collect()` calls or specify the collection type.
- GPUI `FlowCanvas::delete_selection` now returns `bool`. Discard the result in callbacks that return `()`.
- When constructing `OffscreenIndicatorPolicy::Active`, set `include_containers` to `false` to skip expanded backdrops or `true` to include them.
- `LayoutConstraints::with_group_padding` now accepts `impl Into<GroupPadding>`. Move calls out of constant expressions.

---

## [0.16.0] - 2026-12-22

This release reduces the cost of animated layouts and folded reveals, gives hosts a single motion policy, and keeps local editing usable while remote changes arrive. See [ADR-0007](docs/adr/0007-v016-motion-perf-readability-remote-sync.md) and the [compile-checked integration recipes](docs/best-practices.md#v016-host-recipes).

### Added

- `MotionProfile` coordinates camera transitions, wheel smoothing, pan inertia, layout, preview, container folds, drop settling, optical fades and exit snapshots. `MotionPreset` offers `Snappy`, `Fluid` and `Instant`. `CanvasEngine::set_motion_profile_with_effects` and `set_reduce_motion_with_effects` report events and redraws when motion snaps.
- `SideAnchorFanOutPolicy::balanced()` spreads distinct peers on a shared side. `EdgeCrossingPolicy::subtle()` opens gaps in lower strokes at visible crossings. `OffscreenIndicatorPolicy::standard()` clusters directions along the safe viewport boundary. All three are opt-in.
- `plan_align_nodes`, `plan_distribute_nodes`, `plan_match_size` and `plan_ungroup_container` produce stamped batches. `plan_group_into_container` supports controlled hosts. `GraphStore::group_into_container` commits frame creation and membership as one undoable edit. `GraphStore::ungroup_container` atomically promotes direct members and removes the frame.
- `ArrowKeyMode` adds branch-aware, spatial and nudge modes. `NavigateUpstream`, `NavigateDownstream` and `CycleLineagePeer` support directed traversal. `auto_reveal_keyboard_selection` and `keyboard_focus_visible` connect keyboard navigation to the viewport and focus ring.
- Both adapters provide WCAG AAA high-contrast semantic palettes. GPUI adds `node_renderer_mut` for accessible titles. `format_node_item_a11y_label` and `format_selection_announcement_for` unify fallback titles, node states and structural edge counts.
- `GraphStore` accepts trusted non-history writes via `remote_transaction`, `try_remote_transaction_receipt`, `apply_remote_changes` and `apply_remote_batch`. `GraphTransaction::add_edge` accepts an explicit edge. `undo_receipt` and `redo_receipt` return `UndoOutcome` with conflict counts. `sync_remote_receipt` and `sync_remote_receipt_animated` reconcile engine state and surface changes with `ChangeOrigin::Remote`.
- `CanvasDiagnostics` exposes revisions, last-frame statistics, spatial and route counts, and tick reasons on demand. `CanvasEngine::build_debug_overlay_scene` collects click-through geometry and counters in a shared `DebugOverlayScene` according to `DebugOverlayOptions`. The `egui-studio` Lab integration reserves Alt+L or F12 for the drawer and Shift+F12 for the HUD.
- `CanvasView::is_spatially_synced_with` and `CanvasEngine::is_spatially_synced_with` verify document identity and known topology and geometry revisions before index reuse.

### Changed

- Mindmap profiles start with fluid motion. Spatial hypertext, workflow and shader profiles use snappy motion. Reduced motion snaps all channels together. The shared analytic spring response uses `f64` and engine simulation advances at most 50 ms per tick.
- `needs_tick()` describes physical work. `needs_visual_frame()` includes optical fades and vector exit shells. Camera motion and positive-to-positive viewport resizes share one generation-checked `ViewportSettleWake`. The first valid layout establishes a silent baseline.
- Shift-resize uses a single scale for corner and edge handles, including group resize. Spatial navigation prefers facing edges in a 60° cone, then falls back to the forward half-plane.
- Development optimization is scoped to selected dependencies. CI splits lint/wasm, workspace, GPUI Kit and examples into four parallel groups.

### Performance

- Separate `ViewRevisions` and conservative live routing reduce a 5,000-node layout-animation frame from 41.4 ms to 6.85 ms (6.0–7.5× across runs). Reusing the minimap projection cuts a pan/zoom lens update from 511.8 µs uncached to 0.12 µs cached.
- Borrowed speculative projections in core and mindmap avoid cloning the full view. Folded `plan_reveal` on 1,001 nodes falls from 2,927.1 µs to 1.7 µs (1,722×). See the [release benchmark table](docs/adr/0007-v016-motion-perf-readability-remote-sync.md#measured-benchmark-impact) for picking, hover, drag, zoom and folding.
- Layout uses faster internal hash collections. `RibbonScratch` reuses stroke buffers, egui batches adjacent compatible meshes in paint order, and GPUI uses `ElementId::Uuid` for card identity.

### Fixed

- Offscreen live routes suppress stale resting wires. Folded containers use one displayed rectangle for header geometry, anchors and interaction. `AnimationSource::DropSettle` carries the final drag presentation into committed geometry.
- Deleted cards leave non-interactive world-space vector shells, keeping deleted IDs out of host renderers. Stale settle callbacks cannot finish a newer zoom. `WheelSample::with_pre_smoothed` avoids smoothing an already filtered input stream twice.
- GPUI trims eligible solid cubic `Arrow` shafts by arc length with de Casteljau subdivision. Collapsed marker chords use endpoint tangents. Dimmed backdrop containers paint their wash below edges and foreground cards. Crossing gaps preserve underlying hit geometry.
- Remote writes preserve local redo. Valid drags advance their revision guards so unrelated moves no longer cause false `StaleRevision` failures. Guarded replay skips unsafe entries and reports conflicts even when no entry remains.

### Breaking Changes

- Migrate the v0.15 `CameraSettings` motion fields and builders to `CanvasProfile::motion`. Move `camera.pan_inertia` to `motion.pan_inertia`. Replace `with_pan_inertia` and `with_wheel_zoom_smoothing` on the old camera settings by configuring the corresponding fields on `MotionProfile`. Replace `camera.wheel_zoom_smoothing_secs` with `motion.wheel_zoom_smoothing` using `Some(ViewportTransition::spring(response_secs, damping_ratio))` or `None`. Replace `camera.with_fluid_motion()` with `profile.with_motion_preset(MotionPreset::Fluid)`. `with_fluid_camera()` now selects the entire fluid profile. Keep zoom range, constraints, fit padding and safe insets on `CameraSettings`.
- Custom render loops should schedule `CanvasInput::Tick` from `needs_visual_frame()` and forward `pending_viewport_settle_wake()` generations to `on_viewport_settle_timer_elapsed_for`. Handle final redraws independently of future tick requests.

---

## [0.15.0] - 2026-12-22

View-owned derived layout routes with native rounded polylines, first-class container/frame folding, 2D Comparison Matrix & 2×2 Quadrant layout, zoom-stable measurement freeze & adaptive edge LOD, Tier-1 product-host ergonomics (safe-area popovers, `DocumentStamp`, generic `RevealReturnStack<T>`, `HostShortcutPolicy`, `paste_subgraph_at`, `FrameStats`), unified cross-adapter stroke/hit/API convergence (zero legacy aliases), world-space extra content bounds & custom minimap overlays, `ToolMode::Custom`, role-aware & proximity mindmap connect handles, paired/adjacent edge-label de-overlap & interactive label drag, unified external text-editing fences, multi-node group resize & equal-spacing guides, full headless SVG export (`export_svg_with`), and workspace packaging/CI/test hardening across all 6 crates (`jellyflow`, `jellyflow-layout`, `jellyflow-mindmap`, `jellyflow-gpui`, `jellyflow-gpui-kit`, `jellyflow-egui`).

### Breaking Changes
- **`EdgeRoute::Polyline { border_radius }` (`jellyflow`)**:
  - Extended `EdgeRoute::Polyline` from a unit variant to `EdgeRoute::Polyline { #[serde(default, skip_serializing_if = "is_zero_f32")] border_radius: f32 }` with constructors `EdgeRoute::polyline()` and `EdgeRoute::polyline_rounded(radius)`. Serialized zero-radius JSON remains backward-compatible (`{"kind":"polyline"}`).
- **`DropIntent::AttachToEdge.progress` & document-bound `LayoutSnapshot` (`jellyflow`)**:
  - Added `progress: f32` (exact arc-length projection along the resolved route in `[0.0, 1.0]`) to `DropIntent::AttachToEdge`, removing the need for host straight-line center interpolation.
  - Changed `CanvasEngine::capture_layout_snapshot` to return document-bound `LayoutSnapshot` (constructed via `LayoutSnapshot::new`, rejecting cross-document replays cleanly) instead of a raw `FxHashMap<NodeId, CanvasPoint>`.
- **Mindmap connect handles, radial options & `RevealReturnStack<T>` (`jellyflow`, `jellyflow-mindmap`)**:
  - `CanvasProfile::mindmap()` now defaults `connection.node_connect_handle_role_policy` to `NodeConnectHandleRolePolicy::AvoidBranchAxes` and `connection.node_connect_handle_visibility` to `NodeConnectHandleVisibility::NearestSideOnHover` (freeform cards retain all 4 sides; restore legacy behavior via `AllNodes` + `HoveredOrSelected`).
  - Replaced `MindmapLayout::Radial(RadialOptions)` with `MindmapLayout::Radial(MindmapRadialOptions)` so radial spacing is owned solely by `MindmapPolicy.spacing` without silent override.
  - Moved `RevealReturnStack<T = ()>` into `jellyflow` core (re-exported by `jellyflow-mindmap`) and replaced `pop_and_restore_with_options` with `jellyflow_mindmap::pop_reveal_return_compacted`.
- **Cross-adapter API consolidation with zero legacy aliases (`jellyflow-egui`, `jellyflow-gpui`, `jellyflow-gpui-kit`)**:
  - Unified `EdgeStyle` (`{ color, width, speed, opacity, cap }` + `with_cap`), `EdgeHalo::with_width`, `EdgeStyleTarget::ConnectionPreview` (replacing `egui`'s `Wire`), `with_minimap_overlay_painter` (replacing `egui`'s `with_minimap_overlay`), `FlowCanvas::{toggle_view_collapsed, toggle_view_container_collapsed}`, and core `jellyflow::ExternalDragPayload` (re-exported by both adapters).
  - Removed the redundant `viewport_size` parameter from `jellyflow_egui::FlowCanvasState::fit_content_avoiding_panel`.
- **Zoom measurement freeze & `export_svg` custom node label defaults (`jellyflow`)**:
  - `SceneSettings::zoom_measurement_policy` now defaults to `ZoomMeasurementPolicy::FreezeMeasuredDuringZoom` (first-time unmeasured cards still measure on frame 0; already-measured cards freeze canonical writebacks while zooming until `ViewportSettled`; opt back into live writebacks with `ZoomMeasurementPolicy::Live`).
  - Custom node bodies supplied to `export_svg_with` / `export_svg_with_callbacks` now replace the default `<text>` label automatically unless opted back in via `SvgNodeOverride::with_default_label(...)` or `SvgExportOptions::with_custom_node_labels(true)`.

### Added
- **View-owned derived layout routes & native rounded polylines (`jellyflow`, `jellyflow-layout`, all adapters)**:
  - Added `DerivedEdgeRoute`, `CanvasView`/`CanvasEngine::{set_derived_edge_routes, replace_derived_edge_routes, clear_derived_edge_routes, has_active_derived_route}`, `LayoutResult::to_derived_edge_routes(border_radius)`, and `LayoutApplyOptions::{with_edge_route_border_radius, with_position_epsilon}`.
  - Stamped derived corridors preserve rigid equal-delta drags and auto-invalidate cleanly whenever either endpoint moves independently, resizes, changes semantic route/waypoints, shifts measured ports, or folds/unfolds, falling back to live semantic routing (`EdgeRoute::SmoothStep` / `Bezier`) with zero wall-pin kinks or stranded `CanvasPoint` labels.
- **First-class container / frame folding & view-local node filtering (`jellyflow`, `jellyflow-layout`, all adapters)**:
  - Added `Node::container_collapsed`, `GraphChange::SetContainerCollapsed`, `CollapsedContainerSizing::{HeaderHeight { height }, Fixed { width, height }}`, `CanvasEngine::{set_view_container_collapsed, set_view_container_collapsed_with_animation, set_collapsed_container_size}`, `CanvasView::expanded_node_rect`, `CanvasEvent::ContainerFoldChanged`, and symmetric `FlowCanvas` / `FlowCanvasState` wrappers (`set_view_container_collapsed_with_animation`, `toggle_view_container_collapsed`).
  - Folded containers anchor headers at expanded top-left regardless of `Node::origin`, hide container descendants, proxy cross-container edges to the visible header (`CachedEdgeRoute::proxied`, `CanvasView::is_edge_proxied`), and carry hidden descendants atomically across drags and `LayoutGeometry::{collapsed_containers, endpoint_proxies}`.
  - Added `set_view_hidden_nodes` / `clear_view_hidden_nodes`, `OutlineOptions { include_containers }` (`CanvasView::build_outline_projection_with_options`), and `CanvasView::visible_descendant_count`.
- **First-class 2D Comparison Matrix & 2×2 Quadrant layout + non-destructive view projection (`jellyflow-layout`)**:
  - Added `LayoutAlgorithm::Matrix(MatrixOptions)`, `LayoutRequest::{matrix, quadrant}`, `MatrixOptions::{comparison, quadrant}`, `MatrixCellSpec`, `MatrixCellPacking::{VerticalStack, HorizontalStack, WrapGrid}`, `MatrixGeometry::{bounds, cells_bounds, corner_header_rect, rows, cols, cells, row_dividers, col_dividers, cell, cell_at_point, nearest_cell}`, and `compute_matrix_geometry` (available with `--no-default-features` and on `wasm32`).
  - Added `LayoutResult::to_view_positions(&source)` for non-destructive single-source multi-view layout projection without overwriting manual document coordinates.
- **World-space extra content bounds, custom minimap overlays & `ToolMode::Custom` (`jellyflow`, all adapters)**:
  - Added `set_extra_content_bounds(Option<CanvasRect>)` across core and both adapters so world-space ink, timeline epochs, and matrix headers participate natively in `fit_view`, `back_to_content`, `is_content_offscreen`, and `MiniMapProjection`, plus `MiniMapPaintContext` and unified `with_minimap_overlay_painter` hooks.
  - Added `ToolMode::Custom` and `CanvasEvent::CustomPointer(CustomPointerEvent)` (`Down`, `Move`, `Up`, `Cancel`) with guaranteed single terminal cancellation while keeping wheel, pinch, Space-pan, middle-drag, minimap, and overlay priority native.
- **Zoom motion decoupling, host content adaptation & adaptive edge LOD (`jellyflow`, all adapters)**:
  - Added `ViewportMotionKind::{Idle, Panning, Zooming}` (`is_zooming()`, `is_panning()`, `settled_zoom()`, `zoom_scale_ratio()`), `ZoomMeasurementPolicy::{FreezeMeasuredDuringZoom, Live}`, per-card pixel LOD thresholds (`SceneSettings::with_node_min_extent_px`, `resolve_lod`, `CanvasEngine::lod_for_zoom`), `quantize_zoom_step` / `quantize_zoom_levels`, and `EdgeLodPolicy::{Full, SimplifyBelow}` (`EdgeLodPolicy::adaptive()`).
  - Exposed matching zoom/rendering helpers on both GPUI and `egui` `NodeRenderContext` (`is_zooming`, `is_panning`, `settled_zoom`, `zoom_scale_ratio`, `is_measuring_canonical`, `scale_px`, `scale_clamped`, `font_px`, `quantized_zoom`, `fits_screen_px`, `selected_count`, `is_drop_target`, `drop_intent`, `active_connection`, `is_connecting`).
- **Tier-1 product-host ergonomics & full cross-adapter parity (`jellyflow`, `jellyflow-layout`, all adapters)**:
  - Added `PopoverPlacement` + `place_popover_in_safe_area` (and adapter `place_popover_for_node`, `place_popover_at_point`, `clamp_overlay_pos`), `HitTarget::owner_node` / `ContextMenuRequest::owner_node`, `GraphStore::{undo_len, redo_len, history_epoch}`, `DocumentStamp`, `NodeEmphasis::Primary` (`EmphasisMode::custom_with_primary`), `DropRequest::{drop_canvas_pos, drop_view_pos}`, `paste_subgraph_at` + `PastePlacement`, `resolve_splice_ports` / `build_splice_changes` / `commit_splice_drop`, `HostShortcut` / `HostShortcutPolicy` / `CanvasEvent::ShortcutRequested`, `CanvasEngine::{has_active_modal_state, hovered_part}`, `FrameStats`, `TimelineLane::with_container`, and fallible `LayoutResult::{try_to_view_positions, try_into_changes}`.
  - Added `key_sample_from_event` (`egui`) / `key_sample_from_keystroke` (GPUI), GPUI `with_edge_splice_resolver`, `with_tool_mode`, `CanvasPaintContext::paint_path_commands`, and `egui` `canvas_id` / `has_focus` / `request_focus` / `begin_edit` / `end_edit` / `apply_layout_animated` / `fit_nodes` / `fit_selection` / `fit_content_avoiding_minimap`.
  - Upgraded pure-Rust `export_svg_with` with `SvgExportCallbacks`, `SvgNodeOverride`, `SvgEdgeStyle` (color, width, gradient, dash, opacity), `backdrop_svg` / `foreground_svg` layers, `SvgExportScope` (`AllVisible`, `Selection`, `CanvasRect`, `Viewport`), `SvgExportOptions::dark()`, and core `resolve_edge_label_rects` de-overlap/knockout.
- **Paired/adjacent edge-label de-overlap, interactive label drag & narrow split-pane badges (`jellyflow`, all adapters)**:
  - Added `EdgeLabelCandidate`, `resolve_edge_label_rects(...)` (canonical-direction bidirectional staggering + closer-side obstacle avoidance), `EdgePathProjection`, interactive edge-label dragging (`EdgeLabelDragPreview` / `InteractionPresentation::dragging_edge_label` committing `EdgeLabelPlacement::AlongPath`), and visual-vs-expanded hit separation in `FrameHits`.
  - Added `SideBadgeOverflowPolicy::ClampInsideSafeArea` (`DropPolicy::side_badge_overflow`) and per-axis drag auto-pan so narrow split-pane `ExternalSideBadge` drop targets remain visible and reachable.
- **Unified external text-editing fence, role-aware connect handles, group resize, spacing guides & SVG export (`jellyflow`, all adapters)**:
  - Added `set_external_text_editing(bool)` / `is_text_editing()` across core, `jellyflow-gpui`, `jellyflow-gpui-kit`, and `jellyflow-egui`.
  - Added `NodeConnectHandleRolePolicy`, `NodeConnectHandleVisibility`, and `NodeFacts::connect_handle_sides`.
  - Added multi-node `HitTarget::GroupResize(ResizeHandle)` with atomic `ChangeBatch` scaling, equal-gap `SpacingGuide` alignment indicators, `GraphChange::SetNodesZIndex` + z-order helpers, `GraphPolicy::default_bendable` + `Edge::bendable`, and pure-Rust headless `export_svg` / `export_svg_with_callbacks` (`SvgExportOptions`).
  - Added `ViewportMetrics`, symmetric `Canvas*` / `View*` / window-or-screen coordinate helpers, camera helpers (`pan_by`, `viewport_centered_on`, `is_rect_in_safe_viewport`), document-bound `LayoutSnapshot`, non-destructive policy setters (`set_safe_insets`, `set_input_bindings`, `set_input_preset`, `set_context_menu_enabled`, `set_grid_snap`, `set_alignment_snap`, `set_show_bend_handles`), and window/context-aware async-host layout animation wrappers (`animate_layout_from_rect_snapshot`, `spawn_layout_from`, `set_view_collapsed_with_animation`).

### Changed
- **Core stroke/hit hoisting, packaging hygiene & test architecture (`jellyflow`, all crates, CI)**:
  - Hoisted `resolve_marker_stroke_width` (fixing GPUI `Bar` border encroachment), `StrokeCap`, `resolve_edge_stroke_interval_with_cap`, `resolve_edge_visual_spec`, `resolve_summary_bracket_visual_state`, `clip_hit_rect`, `FramePlan::active_connect_handle`, and `DEFAULT_PASTE_OFFSET` into `jellyflow` core so GPUI, `gpui-kit`, and `egui` share identical visual and hit geometry.
  - Bundled `LICENSE-APACHE` and `LICENSE-MIT` in all 6 published crates, added `[package.metadata.docs.rs]`, added `.config/nextest.toml` (`default`, `fast`, `ci`), banned `SystemTime::now`/`Instant::now`/`thread::sleep` in headless crates via `clippy.toml`, consolidated `crates/jellyflow/tests/` from 29 fragmented binaries into 4 thematic binaries (`core_contracts`, `interaction`, `adversarial`, `scale_stress`), modularized oversized integration test suites, and upgraded `tools/check_boundaries.py`, `tools/ci_cache.py`, `tools/publish_workspace.py`, and `.github/workflows/{ci,release,update-caches,pages}.yml`.
- **Upgraded flagship showcases (`examples/egui-studio`, `examples/study-canvas`, `examples/shader-graph`, `examples/gpui-minimal`)**:
  - Migrated `Argument Flow` (`egui-studio` & `study-canvas`) to semantic `EdgeRoute::smooth_step()` + view-owned `DerivedEdgeRoute`s (`to_derived_edge_routes(14.0)`), fixing `Rapid feedback` wall-pin kinking on drag and removing manual quadratic corner resampling.
  - Powered `Synthesis Matrix` (`egui-studio`) with `LayoutAlgorithm::Matrix` and `MatrixGeometry` dividers; adopted `set_extra_content_bounds`, `LayoutApplyOptions::with_position_epsilon`, `DropIntent::AttachToEdge.progress`, window-aware snapshot animations, and unified v0.15 ergonomics; removed live-path `.unwrap()`/`.expect()` hazards and unified `#mindmap` initial seed connectors to organic curves (retaining `Subtree Connector` / `Shift+C` and `Org Chart` for `ForkSpine`).

### Fixed
- **Zoom, camera, persistence & cross-adapter correctness (`jellyflow`, `jellyflow-gpui`, `jellyflow-gpui-kit`, `jellyflow-egui`)**:
  - Fixed P1 quadratic zoom explosion in `FlowCanvas::set_zoom` / `zoom_by` / `reset_zoom` under non-zero `safe_insets` and aligned `focus_node`, `back_to_content`, and `egui` `set_zoom` / `reset_zoom` with `viewport_destination()` and single camera-writer tick arbitration.
  - Fixed `DropPolicy` v0.13 JSON deserialization migration via a private wire DTO (preserving conflict arbitration truth table), cold-view `sync_if_cold_or_stale` panic prevention after `reset_profile_preserving_view`, core `apply_reveal_checked` / `restore_reveal` `FocusRootChanged` emission, and `ViewState` persistence & cross-document clearing of `container_fold_overrides` and `view_hidden_nodes`.
  - Fixed `jellyflow-egui` programmatic camera/layout animation timebase clearing & `ViewportChanged` emission across all 25 entry points, `BehindBackdrop` live `container_hull` visibility via reserved paint slot, safe slice rotation in `BackdropOrder::output_hook`, and invalid-target connection preview dash animation.
  - Fixed `jellyflow-gpui` / `jellyflow-gpui-kit` `reduce_motion` edge animation suppression, deterministic executor clock (`cx.background_executor().now()`), collapsed container `.overflow_hidden()`, `prepaint_labels` `content_mask()` clipping, narrowed `RefCell` borrows before `cx.emit`/`cx.notify`, `AsChild`/role drop-preview parity, and `engine.is_minimap_dragging()` wiring.
  - Fixed `ViewportConstraints::with_world_extent` dynamic resize clamping, `reveal_node` resting-target geometry (`RevealGeometrySource`), `focus_node` rejection of hidden nodes, deferred implicit `BranchSummary` pruning to outer transaction commit, `pointer_down` press ownership before animator cancel/edit close, live bend-handle policy revocation, nested collapsed-container linear `expand_drag_carry`, `EmphasisCache` geometry-only preservation, `summary_brackets` subtree caching, and `MAX_GRID_TICKS` safety bound.
  - Fixed `egui` idle-to-active camera first-tick `dt`, deleted `focus_root` bookmark navigation returning `false`, and `ScreenOverlay::with_size_resolver` support on selection/node-hover/edge-hover chrome; exposed `DropPreviewRenderContext::attach_label_rect` in GPUI.
- **Layout & mindmap solver correctness (`jellyflow-layout`, `jellyflow-mindmap`)**:
  - Fixed external container drops bypassing final `validate_extents` in `handle_mindmap_drop`, pre-solve hidden-member pin/anchor projection onto visible collapsed headers, `f64` collapsed-member translation checks, linear `plan_fold_compaction` root memoization, unified `WorkBudget` charging across Timeline & post-processing, `LocalSlackFirst` reflow slack propagation & internalized container-fit checks, vacated container chain fitting across all `Editor::set_container` branches, `force::run` empty/collapsed container proxies before edge ingestion, `Radial` spacing propagation & multi-root sibling navigation, `shoal::card_grid` empty-graph guard, and `align_nodes_in_view` collapsed-header / visibility bounds.

---

## [0.14.0] - 2026-12-21

Type-driven API closure, interactive 1:1 curve bending, hairpin-free mindmap cross-links, atomic fold/snapshot/peek compaction, strictly monotonic swimlane timelines, cross-adapter edge-label clearance, and a comprehensive integration & best-practices guide across all 6 workspace crates (`jellyflow`, `jellyflow-layout`, `jellyflow-mindmap`, `jellyflow-gpui`, `jellyflow-gpui-kit`, `jellyflow-egui`).

### Breaking Changes
- **Single-source algebraic policy enums (`jellyflow`, `jellyflow-mindmap`)**:
  - Replaced legacy `DropPolicy::{enable_edge_splice, preset_splice, effective_edge_drop_mode}` with single-source `DropPolicy::edge_drop_mode: EdgeDropMode` (legacy serialized keys remain safely ignored on `serde` deserialization).
  - Replaced `WheelMode` + implicit `WheelSource` overrides with `WheelAction` and `WheelMode::{Zoom, Pan, Auto { unknown }}` + `InputPreset::Auto`. Physical wheel/trackpad streams now strictly honor explicit `WheelMode::Zoom` / `WheelMode::Pan` preferences without silent override, while `WheelMode::AUTO` keeps automatic mouse-zoom / trackpad-pan routing and skips discrete wheel smoothing on 120 Hz continuous precision/touch streams.
  - Collapsed `MindmapPolicy::{default_layout, layout_strategy}` and `MindmapSkeleton::{default_layout, layout_strategy}` into one `MindmapLayout::{Bilateral, Right, Left, TopDown, BottomUp, IndentOutline, Radial(RadialOptions)}` enum (`policy.layout` / `theme.layout()` / `policy.sync_profile`).
  - Collapsed `EditAnchorMode`, `ReflowAnchorPolicy`, and `ReflowScopePolicy` into one `ReflowPolicy::{KeepRoot, KeepEditedNode, LocalSlackFirst}` enum (`policy.reflow` / `with_reflow`).
- **Truthful `RevealOutcome` & cleaned `RevealPlan` (`jellyflow`)**:
  - Reserved `RevealOutcome::Blocked` strictly for `0 px` visible targets; visible-but-clipped targets (including oversized cards already at their optimal split-pane edge) now return `RevealOutcome::Partial` (`outcome.is_visible() == true`), with `RevealPlan::is_constrained()` flagging viewport-constraint clamping.
  - Removed duplicate legacy field `RevealPlan::pan_delta_view` (use `RevealPlan::requested_delta_view`).
- **Strictly monotonic `TimelineGeometry` (`jellyflow-layout`)**:
  - `TimelineGeometry::coord_for_time` and `time_for_coord` now interpolate strictly increasing tick **start** coordinates across both `Linear` and `Compressed` scales and both `Horizontal` and `Vertical` axes, preventing wide-then-narrow lane cards from inverting tick order or dividers. Read `TimelineTickSpan::{start, end, center(), width()}` for card intervals.
- **Route constructors & `EdgeRoute::center` (`jellyflow`)**:
  - Added `center: Option<CanvasPoint>` to `EdgeRoute::{Bezier, Arc}` alongside `Orthogonal` / `SmoothStep`. Prefer constructors (`EdgeRoute::bezier()`, `EdgeRoute::bezier_with_curvature(c)`, `EdgeRoute::arc(c)`, `EdgeRoute::reference_link()`, `EdgeRoute::shader_noodle()`, `EdgeRoute::workflow_smooth_step()`) over raw struct literals.

### Added
- **Direct 1:1 curve shaping & hairpin-free mindmap cross-links (`jellyflow`, all adapters)**:
  - Enabled midpoint `BendHandle` dragging on `Bezier`, `Arc`, `Orthogonal`, and `SmoothStep` edges with 1:1 cursor tracking, fixed-port two-segment `C1` spline guarding against backward port piercing, automatic `center` translation when both endpoints move together, clean `center` reset on `insert_node_onto_edge`, and single-undo **double-click reset** on the bend handle.
  - Added `ConnectionPolicy::node_connect_anchor_mode` (`NodeConnectAnchorMode::{AutoByKind, FloatingNearestSide, PinHandleSide}`), defaulting `EdgeKind::Reference` perimeter connections to `Floating(NearestSide)` so cross-links stay hairpin-free across layout changes and card drags.
  - Exported single-source `jellyflow::resolve_edge_label_rect(...)` used by both `jellyflow-egui` and `jellyflow-gpui` / `jellyflow-gpui-kit` to keep midpoint labels clear of `handle_hit_radius_px`, automatically flip below near the top viewport edge, and stack colliding sibling labels on the same edge cleanly across paint, knockout, and hit testing.
- **Canonical LOD predicates, fluid camera preset & analytic marker tangents (`jellyflow`)**:
  - Added `NodeLayoutItem::{shows_full_detail(), accepts_adornments()}` to separate full-body/adornment rendering from canonical measurement writeback protection (`accepts_canonical_measurement()`), plus `CanvasProfile::with_fluid_camera()`, `CanvasEngine::set_branch_layout_mode`, `CanvasView::scene_rev()`, and `sample_polyline_marker_pose_with_tangent` for `0.00°` border-parallel `Bar` alignment and corner-safe chords.
- **Atomic `jellyflow-mindmap` operations & layout-aware theme resolution (`jellyflow-mindmap`)**:
  - Added `CompactionOptions::with_preserve_measured_roots(true)`, `toggle_fold_compacted`, `sync_and_animate_from_snapshot`, `begin_peek_reveal_compacted`, `end_peek_reveal_compacted`, `reveal_node_compacted_with_options`, `RevealReturnStack::pop_and_restore_with_options`, `MindmapTheme::resolve_node_style_in_layout`, and `ResolvedNodeTheme::{underline_width_px, fallback_underline_width_px}`.
- **First-class `TimelineGeometry` coordinate transforms (`jellyflow-layout`)**:
  - Added `TimelineGeometry::{ticks, tick_spans, undated_start, axis_bounds, coord_for_time, time_for_coord, divider_before_time}` and `TimelineTickSpan` so hosts render era dividers and interactive scrubbers directly from solved layout geometry.
- **Adapter ergonomics & host synchronization (`jellyflow-egui`, `jellyflow-gpui`, `jellyflow-gpui-kit`)**:
  - Added `FlowCanvasState::{sync_host_mutations, request_resync_discard, request_repaint_if_needed, fit_content_avoiding_panel}`, unified viewport-scoped `jellyflow_egui::ime_state(ctx)`, and `NodeRenderContext::is_port_hovered(port_id)` in both backends.
  - Added `FlowCanvas::{set_branch_layout_mode, fit_content_avoiding_minimap, with_engine_mut}` with automatic OS `reduce_motion` synchronization in `jellyflow-gpui` and `jellyflow-gpui-kit`.
- **Integration guide & contract-driven gate test suites (`docs/`, `crates/`)**:
  - Authored [docs/best-practices.md](docs/best-practices.md) covering crate boundaries, 8 diagram paradigms, two-phase LOD predicates, atomic mindmap operations, curve shaping/markers, adapter recipes, and a `v0.13 → v0.14` migration table, backed by compile-checked `best_practices_*` recipe tests across `jellyflow-egui`, `jellyflow-gpui`, and `jellyflow-mindmap`.
  - Added 4 high-leverage regression layers: policy truth tables (`invariants_matrix`, 30-cell `6 Themes × 5 Layouts` matrix), deterministic `SplitMix64` state-machine fuzzing (`engine_state_machine_fuzz`), degenerate geometry torture tests (`degenerate_geometry`), and frozen prior-version `serde` compatibility tests (`serde_compat`), plus an opt-in 24 fps `egui-studio` showcase GIF recorder (`JELLYFLOW_RECORD_GIFS_DIR`).

### Changed
- **Organic mindmap routing across all layouts (`jellyflow`, `jellyflow-mindmap`, `examples/`)**:
  - Adapted `Organic Underline` seamlessly across `Bilateral`, `Right`, `Left`, `TopDown`, `IndentOutline` (rounded descending L-rail flowing into bottom underlines with clamped rail bounds), and `Radial` (360° `Floating(RectIntersection)` curves, automatic underline/fork-spine suppression, and outer-gap summary bracket orientation).
  - Updated all flagship examples (`study-canvas`, `shader-graph`, `egui-studio`, `gpui-minimal`) to adopt the unified Wave 20/21 abstractions (`MindmapLayout`, `ReflowPolicy`, `with_fluid_camera`, `fallback_underline_width_px`, `toggle_fold_compacted`, `sync_and_animate_from_snapshot`, `sync_host_mutations`, and `fit_content_avoiding_minimap`).

### Fixed
- **Core engine & interaction correctness (`jellyflow`)**:
  - Eliminated split-brain `CanvasEngine::last_click_part` so double-clicking an unselected midpoint `EdgeLabel` works consistently on the first double-click.
  - Fixed keyboard `ZoomIn`/`ZoomOut` and `zoom_by` to accumulate from `viewport_destination()`, widened coarse culling bounds for bent `Bezier` routes, checked real polyline endpoints for `Bar` markers past 90° corners, propagated `AutoByKind` symmetry to target card bodies, marked `drop_probe_dirty` on `set_branch_layout_mode`, and tracked motion cancellation in `replace_all_resting_overrides(..., false)`.
  - Fixed `RevealCandidate::compare` preference ordering (`visible` -> unclipped -> min total clip -> zoom -> distance) and preserved Phase 1 `Revealed` status in `RevealPlan::compose_two_phase`.
- **Layout, mindmap & adapter parity (`jellyflow-layout`, `jellyflow-mindmap`, `jellyflow-egui`, `jellyflow-gpui`, `jellyflow-gpui-kit`)**:
  - Preserved Phase A `PendingFrame` mount tokens on no-op compacted peek/reveal calls in `jellyflow-mindmap`.
  - Fixed `Extraction Tree` auto-height card fold/unfold reflow lag (`Sperling's Partial Report Paradigm`), `Synthesis Matrix` border-parallel `Bar` alignment, and thick `Bar` stroke clamping inside canonical insets in `jellyflow-egui`.
  - Unified `jellyflow-egui` `ime_state` across `Preedit("")`, `Disabled`, `Commit`, and temporarily unmounted frames; guarded `sync_host_mutations` by `(viewport_id, frame_nr, pass_nr)` with `request_repaint()` fallback when `egui` declines discard; paused motion repaints while the window is unfocused.
  - Restored un-hovered non-fork sibling anti-pollution coverage in GPUI fork-trunk tests.

---

## [0.13.0] - 2026-12-21

Major multi-paradigm expansion, first-class mindmap & timeline engines, lazy edge routing, fluid spatial interaction primitives, and a full-workspace architectural modularization across all 6 crates (`jellyflow`, `jellyflow-layout`, `jellyflow-mindmap`, `jellyflow-gpui`, `jellyflow-gpui-kit`, `jellyflow-egui`) and all flagship studios.

![Jellyflow Multi-Paradigm Spatial Canvas Engine — Extraction Tree, Bidirectional Knowledge Graph, Academic Genealogy Timeline, and PBR Shader Graph](https://raw.githubusercontent.com/Latias94/jellyflow/main/docs/assets/jellyflow-hero.png)

![Jellyflow Mindmap Styles — Organic Underline, Balanced Rainbow, Radial Bloom, and Midnight Dark](https://raw.githubusercontent.com/Latias94/jellyflow/main/docs/assets/mindmap-styles.png)

![Jellyflow Spatial Interaction and Layout Primitives — Timeline Swimlane Solver, AttachToEdge WGPU Preview, Unlabeled Edge Notes, and WrapSelection with LocalSlackFirst Reflow](https://raw.githubusercontent.com/Latias94/jellyflow/main/docs/assets/interaction-primitives.png)

### Breaking Changes
- **Atomic drop handler & derived structural connector contracts (`jellyflow`, all adapters)**:
  - Replaced legacy drop hooks and placeholder `EdgeId`s with single-transaction `DropHandler` + `DropCommitOutcome` (`Committed`, `Noop`, `Rejected`, `Unhandled`) and `ViewEdgeId::{Authored(EdgeId), Structural(NodeId)}` under `StructuralConnectorMode::DerivedFromBranchHierarchy` (ADR-0005).
- **Unified `CanvasPaintLayer` & `GraphSource::for_each_port` (`jellyflow`, `jellyflow-layout`, all adapters)**:
  - Standardized custom world-space layer hooks on `jellyflow::CanvasPaintLayer::{BehindBackdrop, AboveBackdrop, AboveForeground}` across both GPUI and `egui` adapters.
  - Replaced `jellyflow-layout::LayoutPortSource` with `GraphSource::for_each_port` (shipping a default per-node fallback alongside fast bulk overrides on `Graph`, `GraphStore`, and `TransactionSource`).

### Added
- **New `jellyflow-mindmap` crate (`crates/jellyflow-mindmap`)**:
  - Headless, synchronous, `#![forbid(unsafe_code)]`, `wasm32`-ready ordered forest editing engine with `MindmapCommand`, `MindmapPolicy`, `PendingNodeSpec`, `plan_mindmap_command`, `apply_mindmap_command`, synchronous `plan_ghost_slot` / `handle_mindmap_drop`, and `BranchSummary` curly summary brackets (`add_summary_from_selection[_with_spec]`).
  - Added pure-data `MindmapTheme` presets (Study Cards, Organic Underline, Balanced Rainbow, Radial Bloom, Org Chart, Midnight Dark), `BranchPaletteCache` keyed on `(DocumentKey, topology_rev)`, `sync_fold_compaction`, `reveal_node_compacted`, and `RevealReturnStack`.
  - Added `MindmapCommand::WrapSelection` to group freeform or mixed-selection cards into a structured branch in one atomic Undo step while keeping unselected freeform cards at `0.0 px` displacement.
  - Added `ReflowAnchorPolicy::{Auto, KeepRoot, KeepEditedNode, LocalSlackFirst}`, `ReflowScopePolicy`, and `MindmapPlan::reflow_impact` so height edits and single-card `InsertSibling` / `InsertChild` absorb into local contour slack without shifting unrelated subtrees.
- **First-class `Timeline` / Swimlane layout & `Shoal 0.13.1` (`jellyflow-layout`)**:
  - Added `LayoutAlgorithm::Timeline(TimelineOptions)` and `LayoutRequest::timeline(...)` available in every build (`--no-default-features` & `wasm32`, zero new dependencies): horizontal or vertical axes (`TimelineAxis`), `TimelineScale::{Linear, Compressed}`, `TimelinePosition::{Point, Span, Undated}`, deterministic collision-free per-lane sub-track packing, separated undated bucket, bounded dense lanes (up to `65,536`), `LayoutResult::timeline_bands()`, and `compute_timeline_bands`.
  - Upgraded `merman-layout-shoal`, `dugong`, and `manatee` to `0.13.1` with native `edge_label_sizes` / `label_center` clearance routing, plus `O(N)` mixed-mode `FlexTree` (`Right`, `Left`, `Bilateral`, `TopDown`, `BottomUp`, `IndentOutline`) and radial summary packing.
- **Unrestricted visual styling freedom (`jellyflow`, `jellyflow-gpui`, `jellyflow-gpui-kit`, `jellyflow-egui`)**:
  - Added `EdgeRoute::Arc` + `parallel_edge_spacing` fan-out, multi-anchor `Edge::extra_labels` with same-frame `with_label_knockout`, world-space `CanvasPaintLayer` painters, live-morphing `RoundedHull` organic cluster contours, border-straddling `NodeAdornment`s with `hovered_adornment_slot` propagation, `BranchAttachment::{Center, Underline, Floating}`, `ForkSpine` shared branch trunks, and single-source `MarkerMetrics` / `MarkerPose` / `sample_polyline_marker_pose` (fixing curved arrowheads and inset `Circle` / `CircleOpen` / `Bar` markers).
- **Fluid spatial interactions, `AttachToEdge`, `PeekReveal` & `CanvasPart` (`jellyflow`, all adapters)**:
  - Added `EdgeDropMode::{Disabled, Splice, Attach, AttachOnLabelSpliceOnWire}` and `DropIntent::AttachToEdge { edge, label_slot, position }` with slot-targeted highlights and distinct attach badges in both GPUI and `egui`.
  - Added symmetric `O(1)` typed edge-payload editing (`GraphStore::update_edge_data`, `GraphStore::update_edge_data_coalesced`, `GraphTransaction::update_edge_data`) with content-only revision bumps, plus optional `ChangeBatch::expected_content_rev` / `CommitError::StaleContent` optimistic concurrency (auto-stamped on `DropIntent::AttachToEdge`) and `ReflowImpact::{focal,max}_displacement_screen_px`.
  - Added ephemeral `PeekReveal` (`begin_peek_reveal`, `end_peek_reveal`, `commit_peek_reveal`, `is_peek_reveal_active`) isolated from `ViewportHistory` and preserving folds, focus, selection, and view-local layout overrides.
  - Added truthful `RevealOutcome::{Unchanged, Revealed, Partial, Blocked, Stale}` with per-candidate free-rect zoom, stale-plan validation (`apply_reveal_checked`), and `RevealPlan::compose_two_phase`.
  - Added atomic gesture ownership (`WheelSource`, `GesturePhase`, `PinchSample::with_pan_delta`, per-axis `InputContext`), `CanvasPart` / `HostPartId` / `HitDetail` / `HitPlan::pick_detail`, and configurable accessible hit targets (`ViewRect::expand_to_min_size`, `FrameHits::push_{label,adornment,host_part}_with_min_hit`, `CanvasAppearance::with_min_hit_size`).
  - Added `TextDragPolicy::SelectWhenSelected` + `TextSelectionHost`, `ReadOnly<S>`, `EditSession<T>` draft conflict lifecycle, `ViewportSettleTracker`, camera preview-commit sessions, `ExternalDragSession<I>`, and `delegate_graph_source!` / `delegate_graph_command_target!` store macros.
- **Multi-paradigm showcases (`examples/study-canvas`, `examples/egui-studio`, `examples/shader-graph`)**:
  - Added five reference research workspaces (**Extraction Tree**, **Bidirectional Knowledge Graph**, **Argumentation Flow DAG**, **2×3 Literature Synthesis Matrix**, and **Swimlane Genealogy Timeline** powered by `jellyflow-layout::Timeline`) alongside the Mindmap Theme Studio, Study Studio (`WrapSelection`, `AttachToEdge` relation notes, `PeekReveal`, `min_hit`), and graph-driven WGSL PBR Shader Studio.

### Performance
- **Two-stage lazy edge routing (`jellyflow`)**: indexed edges via conservative coarse AABBs and resolved exact routes strictly on demand for visible, hovered, selected, or queried edges — cutting cold first-frame route solves on a 5,000-node / 9,850-edge graph from **9,850 → 119 (`-98.8%`, `~1.12 ms`)** with byte-identical visible geometry and decoupled `JELLYFLOW_ENFORCE_PERF_BUDGET=1` gating.
- **Eliminated quadratic cliffs across core, layout & mindmap**:
  - `LocalSlackFirst` reflows 4,095-node trees with slack in `0` unrelated node moves (`0.0 px` drift).
  - Deduplicated repeated summary parity links (`FlexTree`), batched summary pruning & undo history on bulk reparent / `WrapSelection` (`Θ(N²) → O(N)`), batched compatible normal edges in `Shoal` (`Θ(E²) → O(E)`), switched unindexed container validation & `sync_fold_compaction` to single-pass snapshots with `WorkBudget` charging, added `CanvasEngine::replace_all_resting_overrides` reverse indexing, and deferred `document_sizes` cloning on metadata-only mindmap edits.

### Changed
- **Core consolidation & cross-adapter convergence**: sank unified `f64` Liang-Barsky clipping, `walk_visible_stroke_runs`, multi-segment ribbon joins, adaptive `GridOctave::axis_ticks`, `ForkWingAccumulator`, `EdgeVisualRole` / `resolve_edge_visual_state`, `EdgeStrokeInterval` / `resolve_edge_stroke_interval`, `NodeFacts::bounds_checked`, `BranchAttachment::applies_underline_at`, and `FramePlan` chrome/minimap layout into `crates/jellyflow` so GPUI, `gpui-kit`, and `egui` share one geometric source of truth.
- **Full-workspace modularization (0 god production files)**: split all 15 oversized production files (`≥ 1,500 LOC`) into focused submodules across `jellyflow` (`routing/`, `model/`, `scene/`, `store/transaction/`), `jellyflow-layout` (`flextree/`), `jellyflow-mindmap` (`planner/`), `jellyflow-gpui` & `jellyflow-gpui-kit` (`shared/paint/`), `jellyflow-egui` (`canvas/`, `paint/`), `examples/study-canvas`, `examples/egui-studio`, and `examples/shader-graph` while preserving every public re-export and rustdoc symbol (`944` core workspace tests / `1,269` total tests passing).

### Fixed
- **Core engine & transaction invariants (`jellyflow`)**:
  - Isolated late or cross-engine `MountPlan`s via unforgeable `FrameToken`s before syncing, fixed `RevealPlan` freshness checks across window/safe-inset/constraint/dynamic-layout changes, separated Wheel vs. Pinch ownership locks, honored `InputContext.over_occluder` during captured/external drags, protected `AttachToEdge` previews across label-republish gaps, hardened `ContextMenuRequest` per-`CanvasPart` validation, indexed distant measured ports, fixed hidden-summary `doc_hidden` incremental proxy sync, removed global `last_edge_query` leakage, made same-transaction summary edits & reparenting order-independent, pre-validated clipboard summaries before `cut_selection`, made coalesced payload edits unwind-safe, outward-rounded `PathBounds::finish`, switched marquee clipping to `f64`, added local curve refinement on flatten budget exhaustion, guarded `sample_polyline_marker_pose` against NaN/Inf, and made `emphasis_cache` lock poison-safe (`if let Ok(guard) = cache.read()` + `clear_poison()`).
- **Layout & mindmap correctness (`jellyflow-layout`, `jellyflow-mindmap`)**:
  - Bounded dense `Timeline` lane allocation (`≤ 65,536`) with fallible `try_reserve_exact` in both `prepare` and `finish`, verified post-`f32` card/tick/undated separation (including explicit `0.0` gap support), rejected dual-parent summaries cleanly via `LayoutError::InvalidOptions`, preserved out-of-scope summary wing constraints on scoped bilateral rebalances, preserved independent roots on anchored radial layouts, fixed `WrapSelection` multi-tree collision & `NodeExtent` validation, guarded `LocalSlackFirst` sibling order & fallback clearance with manual `branch_offset`, fixed `root_drop_position` non-zero `origin` & NaN guards, preserved resting overrides on cross-focus `reveal_node_compacted` failure without dropping in-flight `PendingFrame`s, and moved `draft` unit tests inside `src/draft/tests.rs` to eliminate cross-directory `#[path]` packaging escapes.
- **Adapter parity & showcase UX (`jellyflow-gpui`, `jellyflow-gpui-kit`, `jellyflow-egui`, `examples/`)**:
  - Fixed GPUI discrete mouse-wheel `TouchPhase::Moved` ownership leaks, `ScrollSource::Touch` detection, off-canvas `min_hit` clipping, and static-edge implicit dash synthesis; fixed `egui` modifier-wheel (`Ctrl+wheel`) Pinch ownership leaks, overlay stacking priority, animated edge hover action midpoint tracking, `marker_scale` validation parity, and external-drag cleanup on tool/focus changes.
  - Fixed `Shader Graph` empty-selection Dissolve, delayed `settle_initial_state` history wiping, Undo-boundary parameter coalescing, and Float muted-node bypass parity; fixed `Study` root `StudyPresentation` delete/cut/merge protection, same-frame `Delete` + `Undo` ordering, same-frame IME `Commit` + `Preedit` draft recovery, edge-attached annotation migration across card/topic merges & source reconnects, and `Suspended` draft preservation on external Escape.

---

## [0.12.0] - 2026-12-19

Major visual-craft, safe-area camera, and customizability release across `jellyflow`, `jellyflow-gpui`, `jellyflow-gpui-kit`, and `jellyflow-egui` — bringing first-class 4-side safe-area insets & HUD occluders, interruptible spring & pan-inertia camera physics, fully styled native minimaps with exposed bounds, tapered/halo/round-cap edges with dynamic markers, multi-tier canvas backgrounds with vignette, and configurable chrome micro-interactions.

### Breaking Changes
- **`ViewportTransition` seam evolution (`jellyflow`)**:
  - Added `#[non_exhaustive]` and `curve: CameraCurve` to `ViewportTransition` so camera transitions can choose between `CameraCurve::CubicEaseOut` and critically/under-damped `CameraCurve::Spring`. Downstream code previously using struct literals (`ViewportTransition { duration_secs: 0.25 }`) should migrate to `ViewportTransition::seconds(0.25)`, `ViewportTransition::millis(250)`, `ViewportTransition::SPRING`, or `ViewportTransition::spring(response_secs, damping_ratio)`.

### Added
- **Safe-area camera, interruptible springs, pan inertia & HUD occluders (`jellyflow`)**:
  - Added `#[non_exhaustive]` `ViewInsets` (`ZERO`, `new`, `all`, `symmetric`) and `fit_viewport_with_insets` alongside `CanvasEngine::{fit_bounds, fit_bounds_with_insets, fit_view_with_insets, fit_selection_with_insets, fit_nodes_with_insets, safe_viewport_rect}` and `CameraSettings::safe_insets`.
  - Added analytical `CameraCurve::Spring`, `ViewportTransition::{SPRING, SPRING_SNAPPY, spring, seconds}`, velocity-preserving retargeting on `ViewportAnimator`, optional `PanInertia` coasting (`CameraSettings::pan_inertia`), and optional smooth wheel zooming (`CameraSettings::wheel_zoom_smoothing_secs`) with strict zero-idle-tick convergence and `set_reduce_motion_with_effects`.
  - Added first-class HUD occlusion (`CanvasEngine::{set_occluders, occluders}`, `HitTarget::Occluder`), unified minimap overrides (`CanvasEngine::{set_minimap_override, minimap_panel_rect}`, `SceneSettings::minimap_insets`), `SideMask` (`ConnectionPolicy::node_connect_handle_sides`), `InteractionPresentation::hovered_target`, and `EdgeLabelItem::{tangent, kind}`.
- **Customizable native minimap & read-only bounds (`jellyflow-gpui`, `jellyflow-gpui-kit`, `jellyflow-egui`)**:
  - Added `MiniMapStyle` (`insets`, `size`, `min_viewport`, `inner_padding_px`, `corner_radius`, `border_width`, `shadow`, `top_rim`, `viewport_corner_radius`, `viewport_border_width`, `show_edges`, `edge_width`, `node_corner_radius`), `MiniMapShadow`, and `MiniMapNodeStyle::accent_bar` (horizontal top accent strip).
  - Exposed read-only `FlowCanvas::{minimap_bounds, minimap_window_bounds, fit_bounds, fit_bounds_with_insets, fit_view_with_insets, fit_selection_with_insets, fit_nodes_with_insets, set_safe_insets, safe_insets, set_occluders, occluders}` (GPUI / GPUI-Kit) and `FlowCanvasState::{minimap_bounds, minimap_screen_rect, fit_bounds*, *_with_insets, set_safe_insets, safe_insets, set_occluders, occluders}` (egui), backed by core `set_minimap_override` as a single source of truth for painting, hit-testing, and clicks.
- **Tapered, haloed, round-cap edges with dynamic markers & backoff (`jellyflow-gpui`, `jellyflow-gpui-kit`, `jellyflow-egui`)**:
  - Extended `EdgeStyle` with tapered branch widths (`end_width` / `with_taper`), configurable soft outer glow (`EdgeHalo` / `with_halo`), stroke caps (`StrokeCap::{Round, Butt, Square}`), dynamic `source_marker` / `target_marker` / `marker_scale` / `marker_color` overrides, and explicit `source_backoff_px` / `target_backoff_px`.
  - Split sharp 180° foldback ribbons cleanly while preserving cumulative arc-length tapering and gradients, used `FillRule::NonZero` in GPUI to avoid EvenOdd holes on overlapping round tapered dashes, and aligned auto port backoff with target markers across both backends.
- **Multi-tier `CanvasBackground` & `CanvasChromeStyle` (`jellyflow-gpui`, `jellyflow-gpui-kit`, `jellyflow-egui`)**:
  - Added `CanvasBackground` (`BackgroundPattern::{None, Dots, Lines, Cross}` with `major_every` dual-tier grid + `CanvasTheme::grid_major`, C¹ cross-octave `fade_at_low_zoom`, and non-overlapping `BackgroundVignette`).
  - Added `CanvasChromeStyle` (configurable connect/resize/bend/reconnect handle geometry, `handle_hover_scale`, `connect_handle_show_plus`, marquee & drop-ring radii/borders, dimmed opacities, and default edge label chrome), `NodeRenderContext::{hovered_connect_side, is_connection_target}`, and `EdgeLabelRenderContext` / `EdgeLabelContext` `{tangent, kind}`.

### Fixed
- **Occlusion & external/internal gesture safety (`jellyflow`, `jellyflow-gpui`, `jellyflow-gpui-kit`, `jellyflow-egui`)**:
  - Prevented paused external drags entered over an occluder or minimap from wedging pointer input after release/cancel; blocked wheel/pinch/pointer-down side effects and captured wire-drop or internal node-drop commits over HUD occluders and minimaps.
- **Camera boundary & motion fidelity (`jellyflow`, `jellyflow-gpui`, `jellyflow-gpui-kit`, `jellyflow-egui`)**:
  - Clamped zoom to `zoom_range` before deriving anchor pan during underdamped springs (eliminating anchor drift), zeroed outward velocity on `TranslateExtent`/zoom walls, guarded extreme spring parameters and sub-ULP `f64` coast deltas, isolated smooth wheel zoom from unrelated flights, and preserved `ViewportSettled` when toggling `reduce_motion` mid-flight.
- **Rendering & animation parity (`jellyflow-gpui`, `jellyflow-gpui-kit`, `jellyflow-egui`)**:
  - Clipped GPUI minimap interior drawing to `panel_bounds` via `ContentMask`, restored arc-length gradient progression on GPUI edges, sanitized non-finite opacity/vignette/taper/corner-radius inputs in egui, fixed short animated dashed edges stalling inside gaps, and added animated `EdgeStyleTarget::Wire` previews suppressed cleanly under `reduce_motion`.

---

## [0.11.1] - 2026-12-16

100% backward-compatible additive release adding first-class camera quiescence (`ViewportSettled`), live viewport/layout motion queries, and semantic `NodeLod` inspection across `jellyflow`, `jellyflow-gpui`, `jellyflow-gpui-kit`, and `jellyflow-egui` — letting hosts defer expensive post-pan/zoom work (high-res thumbnails, plugin refreshes, heavy card re-renders) with zero custom debounce timers and zero idle frame ticks.

### Added
- **Clock-free camera/layout motion & LOD signals (`jellyflow`)**:
  - Added `CanvasEngine::is_viewport_moving`, `CanvasEngine::is_layout_animating`, and `CanvasEngine::lod` (derived from the active zoom and `SceneSettings` thresholds).
  - Added `InteractionPresentation::is_viewport_moving` and `InteractionPresentation::is_layout_animating` so renderers see live motion state directly on every frame without querying input modes.
  - Added `CanvasEvent::LayoutAnimationSettled`, emitted once on the exact tick where a layout transition finishes settling while preserving strictly zero idle frame ticks (`needs_tick() == false`).
- **Zero-intermediate-redraw `ViewportSettled` & motion context (`jellyflow-gpui`, `jellyflow-gpui-kit`)**:
  - Added `FlowCanvasEvent::ViewportSettled { viewport, viewport_size, lod }`: emits at 0ms on pan drag release, minimap drag release, smooth camera animation completion, and immediate programmatic camera moves, and debounces wheel/pinch/viewport-resize bursts (default `150ms`, configurable via `with_viewport_settle_delay` / `set_viewport_settle_delay` / `viewport_settle_delay`) with a cancellable background timer and zero intermediate redraws.
  - Added `FlowCanvas::is_viewport_moving`, `FlowCanvas::is_layout_animating`, `FlowCanvas::lod`, and `NodeRenderContext::is_viewport_moving` (true during active pan/minimap/auto-pan/camera animation or pending wheel/pinch/resize settle debounce).
  - Document swaps (`sync_now`) and zero-pixel pan clicks cancel or skip settle notifications cleanly, and unrelated hover moves never prematurely fire an active debounce timer.
- **Zero-idle-repaint `ViewportSettled` parity (`jellyflow-egui`)**:
  - Added `ViewportSettled { viewport, viewport_size, lod }` and `FlowCanvasResponse::viewport_settled()`, backed by `request_repaint_after` for wheel/pinch/resize quiescence (preserving zero idle repaints) and 0ms immediate settle on pan release, camera animation finish, and immediate programmatic moves.
  - Added `FlowCanvasState::{with_viewport_settle_delay, set_viewport_settle_delay, viewport_settle_delay, is_viewport_moving, is_layout_animating, lod}` and `NodeRenderContext::is_viewport_moving()`.

---

## [0.11.0] - 2026-12-16

First-principles drag/drop ergonomics and live modifier overhaul across `jellyflow`, `jellyflow-gpui`, `jellyflow-gpui-kit`, and `jellyflow-egui`, plus across-the-board dependency refreshes (`dugong`/`manatee`/`merman-layout-shoal 0.12.4`, `egui`/`eframe 0.38.1`).

### Breaking Changes
- **Explicit `drag_roots` vs. `dragging_nodes` split (`jellyflow`, all adapters)**:
  - Renamed `dragged_nodes` on `CanvasEvent::DropRequested` and `CanvasEvent::DropCommitted` to **`drag_roots`** (explicitly dragged root nodes only — never containing carried branch descendants, carried container members, or locked cards) and added **`dragging_nodes`** (deterministic sorted list of all visually translated nodes, including carried subtrees and container members).
  - Added `InteractionPresentation::drag_roots` and `InteractionPresentation::external_payload_id` alongside `InteractionPresentation::dragging_nodes`, and added `NodeRenderContext::is_drag_root` on `jellyflow-gpui`, `jellyflow-gpui-kit`, and `jellyflow-egui` (plus `is_dragged` on `jellyflow-egui`).
  - When `carry_branch_subtree = true`, selecting both an ancestor and its branch descendant now collapses the descendant out of `drag_roots` (keeping it in `dragging_nodes`) so semantic reparenting, `single_node_*` guards, and `Alt`-Merge never flatten or swallow unselected/carried subtrees.
- **Full `DropPreview` context on external drops (`jellyflow-gpui`, `jellyflow-gpui-kit`, `jellyflow-egui`)**:
  - Added `preview: DropPreview` to `FlowCanvasEvent::ExternalDrop` (GPUI / GPUI-Kit) and `ExternalDrop` (egui) so hosts receive target bounds, active side badges, and target edge/node metadata directly.

### Added
- **Live stationary modifier updates (`jellyflow`, `jellyflow-gpui`, `jellyflow-gpui-kit`, `jellyflow-egui`)**:
  - Added `CanvasInput::ModifiersChanged(ModifiersState)` to refresh all modifier-sensitive gestures in place without requiring pointer motion: `DropMergeMode::AltOnly` card/external merge preview, `Shift` drag axis-lock, `Alt` drag/resize/bend snap bypass, and `Shift` resize aspect-ratio lock.
  - Wired `.on_modifiers_changed` directly on `FlowCanvas`, added `FlowCanvas::sync_modifiers(...)` for split-pane hosts keeping focus in a sibling pane during cross-pane drags, and wired `Event::ModifiersChanged` in `jellyflow-egui`.
- **Imperative external drag API & custom drop preview renderer (`jellyflow-gpui`, `jellyflow-gpui-kit`)**:
  - Added `FlowCanvas::update_external_drag`, `commit_external_drag`, `cancel_external_drag`, `current_presentation`, `drop_preview`, `drag_roots`, and `active_external_drag_id` so host apps with custom drag gestures (such as PDF text-selection drags or non-`ExternalDragPayload` pointers) reuse Jellyflow's native `DropPolicy`, `drop_hook`, and `ExternalDrop` pipeline directly without custom hit-test or release-capture glue.
  - Added `DropPreviewRenderContext`, `DropPreviewOverlay::{augment, replace}`, `DropPreviewRenderer<S>`, `drop_preview_renderer`, and `FlowCanvas::with_drop_preview_renderer` / `set_drop_preview_renderer` to customize or augment live semantic drop overlays during both internal and external drags.
- **Armed & active `ExternalSideBadge` discovery (`jellyflow`, `jellyflow-gpui`, `jellyflow-gpui-kit`, `jellyflow-egui`)**:
  - Added `DropSideBadge` and `DropPreview::side_badges` (`side_badges_iter`) so hovering a card body or crossing the `gap_px` bridge toward its left/right side badges surfaces both badges in an armed discovery state without prematurely committing `AsChild` or flickering across the gap; built-in GPUI and egui painters now render distinct armed vs. active side-badge visuals out of the box.
- **Configurable `Alt`-drag carry override (`jellyflow`)**:
  - Added `GestureSettings::alt_disables_drag_carry` (default `true`) so hosts using `DropMergeMode::AltOnly` can opt into keeping subtree/container carry active even when `Alt` is already held at pointer-down.

### Changed
- **Dependency upgrades across all workspaces and examples**:
  - Upgraded `dugong`, `manatee`, and `merman-layout-shoal` to `0.12.4`, `egui` and `eframe` to `0.38.1`, and refreshed all 6 lockfiles (`rustc-hash 2.1.5`, `serde 1.0.230`, `serde_json 1.0.157`, `thiserror 2.0.21`, `uuid 1.29.3`, `wasm-bindgen 0.2.130`, etc.).
- **Showcases (`examples/study-canvas`, `examples/shader-graph`, `examples/egui-studio`)**:
  - Migrated drop hooks and tests to `drag_roots` and wired `StudyCanvasWorkspace` root `.on_modifiers_changed` -> `canvas.sync_modifiers(...)` for live cross-pane `Alt`-merge previews.

### Fixed
- **`DropMergeMode::AltOnly` body priority (`jellyflow`)**: holding `Alt` over any part of a target card body under `DropMergeMode::AltOnly` now immediately resolves to `DropIntent::MergeInto` instead of being shadowed on the outer 72% of the card by `ChildDropZoneMode::BodyEdgeRatio`.
- **Window-exit external drag recovery (`jellyflow-gpui`, `jellyflow-gpui-kit`)**: leaving the window briefly during an active external drag (`MouseExitEvent`) now pauses the drop preview cleanly instead of permanently suppressing that drag session upon re-entry.
- **Smaller idle `CanvasController` footprint (`jellyflow`)**: boxed `NodeDrag` inside `InteractionMode::DraggingNodes` to eliminate enum variant bloat when idle or connecting.

---

## [0.10.0] - 2026-12-14

Upgrades `jellyflow-gpui-kit` and the GPUI Kit showcases to **`gpui-kit 1.0.0`** (which moves its default backend from `gpui-pre` snapshots to the official standalone **`gpui 0.3.0`** crate and bumps `gpui-fast` to `0.1.23`), and adopts 4-tier CI caching with shared `CARGO_TARGET_DIR`.

### Breaking Changes
- **`gpui-kit 1.0.0` public dependency upgrade (`jellyflow-gpui-kit`)**: upgraded `gpui-kit` from `0.13.0` to `1.0.0` (`gpui-base 1.0`, `gpui-component 1.0`, `gpui-kit-assets 1.0`). The default `gpui-pre` feature now resolves directly to the official standalone **`gpui = "=0.3.0"`** runtime (sharing one runtime with `jellyflow-gpui` and plain GPUI apps), while `--no-default-features --features gpui-fast` targets `gpui-fast 0.1.23`. Downstream apps using `jellyflow-gpui-kit` should upgrade their `gpui-kit` dependency to `1.0` and drop any direct `gpui-pre` runtime dependency in favor of official `gpui = "0.3.0"` or `gpui_kit::*`.

### Changed
- **Standalone lockfile for `jellyflow-gpui-kit`**: isolated `crates/jellyflow-gpui-kit` with its own `[workspace]` and `Cargo.lock` so `gpui-kit 1.0.0` (`gpui_platform_web 0.3.0`, which pins `unicode-properties = "=0.1.3"`) and `jellyflow-egui` (`egui 0.38` / `epaint 0.38`, requiring `unicode-properties = "^0.1.5"`) coexist cleanly in the repository with zero compromises to either adapter.
- **GPUI Kit showcases (`examples/study-canvas`, `examples/shader-graph`)**: upgraded to `gpui-kit 1.0.0` (`component`, `assets`).
- **CI, caching, and release tooling (`.github/workflows/`, `tools/`)**:
  - Updated `tools/check_boundaries.py` to enforce that `jellyflow-gpui-kit --features gpui-pre` resolves to `gpui-kit v1.x` + official `gpui v0.3.x` with zero `gpui-pre` runtime snapshots.
  - Added 4-tier read/write separated caching (`tools/ci_cache.py`, `actions/cache@v5`), shared `CARGO_TARGET_DIR`, parallel `lint & wasm32` job, idempotent sparse-index publishing (`tools/publish_workspace.py` covering both root workspace and standalone `crates/jellyflow-gpui-kit`), and deduplicated `release-preflight` packaging.

---

## [0.9.0] - 2026-12-13

Major architectural refinement introducing standalone official `gpui 0.3` support (`jellyflow-gpui`) alongside a dedicated `gpui-kit 0.13` adapter (`jellyflow-gpui-kit`), a consolidated single-entry `CanvasEngine` + `CanvasProfile` core, spatial-hypertext-first interaction presets, outside-card connect handles, unified `jellyflow-layout` request/routing APIs, and hardened CI/release automation.

### Breaking Changes
- **Official `gpui 0.3` vs. `gpui-kit 0.13` crate split**:
  - `jellyflow-gpui` now targets **official `gpui = "0.3.0"`** directly with zero `gpui-kit` dependencies (re-exporting `gpui` and `jellyflow`), accompanied by the new `examples/gpui-minimal` desktop example.
  - Applications built on `gpui-kit` (`gpui-pre` / `gpui-fast`) should migrate from `jellyflow-gpui` to the new **`jellyflow-gpui-kit`** crate (`gpui-kit 0.13.0`, `gpui-pre` default, `gpui-fast` opt-in), which preserves `NodeRenderContext::selectable_text`, `CanvasTheme::for_appearance`, and `gpui_kit::base::Root` text-selection arbitration.
- **Consolidated core facade (`jellyflow`)**:
  - Collapsed `CanvasController` + `CanvasInputSession` into **`CanvasEngine`**, configured by a single-source **`CanvasProfile`** (`spatial_hypertext`, `mindmap`, `workflow`, `shader_graph`), and removed `InteractionOutput` and `CanvasDataSource`.
  - Replaced legacy controlled-mode mutations with **`GraphCommandTarget`**, revision-stamped **`ChangeBatch`**, and explicit **`ApplyOutcome`** / **`ChangeReceipt`** / **`CommitError`** reporting.
  - Unified the two-phase frame pipeline around `CanvasEngine::begin_frame` (`MountPlan`) -> `finish_frame` (`FramePlan` + `HitPlan`), `PortMeasurement::{Measured, Empty, Unreported}`, `PointerSample`, `FocusLost`, `PendingResize`, `EditState`, and `ZoomRange`.
- **Unified layout & routing API (`jellyflow-layout`)**:
  - Replaced per-algorithm entry points (`layout_mindmap_tree`, `layout_shoal`, `fit_containers_*`, `route_obstacles*`, `LayoutResult::into_*_changes`) with **`LayoutRequest`** + **`LayoutAlgorithm::{Tree, Shoal, Dagre, Radial, Freeform, Grid, Force}`**, **`LayoutGeometry::from_view`**, **`LayoutScope::Branches`**, **`LayoutResult::into_changes`**, **`fit_containers`**, and **`route_edges`**.
- **Unified GPUI drop hooks (`jellyflow-gpui`, `jellyflow-gpui-kit`)**:
  - Replaced `EdgeSpliceResolver` on GPUI adapters with **`FlowCanvas::with_drop_hook`**, allowing hosts to append atomic domain edits (including `GraphChange::SpliceNodeOntoEdge` or branch merges) or reject drops before commit in one undo step.

### Added
- **5-crate workspace with standalone official GPUI (`jellyflow-gpui`, `jellyflow-gpui-kit`, `examples/gpui-minimal`)**:
  - Canonical shared GPUI canvas implementation maintained under `crates/jellyflow-gpui/src/shared/` and deterministically mirrored into `crates/jellyflow-gpui-kit/src/shared/` via `tools/sync_gpui_sources.py --check`.
  - Added `examples/gpui-minimal` demonstrating official `gpui 0.3` + `gpui_platform::application()`, and migrated `examples/study-canvas` and `examples/shader-graph` to `jellyflow-gpui-kit`.
- **Spatial-hypertext-first preset & explicit side drop badge (`jellyflow`, `jellyflow-gpui`, `jellyflow-gpui-kit`, `jellyflow-egui`)**:
  - Added `CanvasProfile::spatial_hypertext()` (`with_spatial_preset()` on all adapters): `carry_branch_subtree: false`, `DropMergeMode::Disabled`, single-node reparent guard (multi-node drags never reparent or merge), and zoom-invariant screen-space `ExternalSideBadge` drop targets.
- **Text-selection vs. card-drag arbitration (`jellyflow`, `jellyflow-gpui-kit`, `jellyflow-egui`)**:
  - Added `TextDragPolicy::{DragCardUnlessEditing, SelectText}` and explicit `set_editing_node` state so selected non-editing cards drag cleanly over body text while active editors select text smoothly.
  - Added root-cause `GlobalState::suppress_text_selection` + `TextSelection::end` coordination in `jellyflow-gpui-kit` on all canvas-owned left presses (both standalone and inside `gpui_kit::base::Root`).
- **First-class outside-card edge connect handles (`jellyflow`, `jellyflow-gpui`, `jellyflow-gpui-kit`, `jellyflow-egui`)**:
  - Rendered hover/selected 4-side external connection handles (`NodeConnectHandleItem`) outside card bounds with hover-bridge gap protection (including cards over backdrop frames), live drag-out wire preview, and clean empty-canvas cancellation.
- **Zero-allocation off-screen viewport helpers (`jellyflow`, all adapters)**:
  - Added `CanvasEngine::has_visible_nodes`, `is_content_offscreen`, and `back_to_content` (mirrored on `FlowCanvas` and `FlowCanvasState`) so hosts can surface a "Back to content" control without duplicating bounds math.
- **Hardened CI & Release automation (`.github/workflows/`, `tools/`)**:
  - Added `tools/release_changelog.py` (`--verify` and `--extract`) so release automation validates and publishes the matching `CHANGELOG.md` section and compare link instead of empty release notes.
  - Added `tools/check_boundaries.py` enforcing all 4 headless SPDX/dependency trees plus 3 GPUI backend isolation trees.
  - Added a `preflight` job to `.github/workflows/release.yml`, Linux `lld` + `DEBUG=0` + pooled `Swatinem/rust-cache@v2` across workspace and examples in `.github/workflows/ci.yml`, GPUI Kit `gpui-pre` & `gpui-fast` test coverage, and `.github/workflows/update-caches.yml`.

### Fixed
- **Cross-document external drag safety (`jellyflow`, `jellyflow-gpui`, `jellyflow-gpui-kit`)**: suppressed cancelled or swapped-document external drags so native `on_drag_move` / `on_drop` callbacks can never revive a stale drag onto a replacement document.
- **Transaction, policy, and atomic graph invariants (`jellyflow`)**: enforced strict `SpliceNodeOntoEdge` validation, true `GraphPolicy::read_only()` enforcement, `policy.edge_deletable` checks on `GraphChange::Disconnect`, non-evicting multi-bridge `DissolveNode`, unified cycle detection, authoritative `SelectionChanged` pruning inside `CanvasEngine`, and restored keyboard clipboard events (`ClipboardCopied` / `ClipboardPasted`).
- **Spatial revision & live animation fidelity (`jellyflow`)**: preserved `expected_geometry_rev` across all spatial drops and cuts (including `MergeInto`) before pre-commit hooks, aligned knife cut and drop-zone picking with live layout animation overrides, filtered hidden resize/bend/reconnect chrome in both `FramePlan` and `HitPlan`, invalidated cached drag samples when `view.scene_rev` advances, prioritized `Cut`/`Lasso` over `nodrag` children, and scaled `min_measured_port_hit_size_px` by `1 / zoom`.
- **GPUI & egui adapter ergonomics (`jellyflow-gpui`, `jellyflow-gpui-kit`, `jellyflow-egui`, `examples/egui-studio`)**:
  - Fixed middle/right-button pan focus capture and restored capture-phase `focus_before_press` so embedded focusable editors receive Backspace/Delete cleanly in GPUI.
  - Scoped egui `Ctrl+V` empty-clipboard key-up fallback to `(Context, viewport, canvas_id, doc_id)`, isolated multi-touch ownership per `(Context, viewport)` without unfocused repaint busy-loops, synced appearance handle flags into `SceneSettings`, computed current-frame `minimap_rect` before input dispatch, and normalized sibling ordering on Study drops.
- **Layout precision (`jellyflow-layout`)**: preferred measured non-container sizes in `LayoutApplyOptions::fitted`, restored pinned container positions under `after_moves`, and added scale-aware `f32` boundary tolerance in `force.rs` for flush pinned members.

---

## [0.8.0] - 2026-12-09

Upgrades the GPUI stack to `gpui-kit 0.13.0` (`gpui-pre 0.3.16` and `gpui-fast 0.1.22`) across `jellyflow-gpui` and the GPUI showcases.

### Breaking Changes
- **`gpui-kit 0.13.0` public dependency upgrade** (`jellyflow-gpui`): upgraded `gpui-kit` from `0.12.0` to `0.13.0` (`gpui-pre 0.3.16` / `gpui-fast 0.1.22`). Downstream apps using `jellyflow-gpui` should upgrade their `gpui-kit` dependency to `0.13` (notably adapting `gpui_kit::open_window` calls to its new async `Task` API).

### Changed
- **Async window startup in GPUI showcases** (`examples/study-canvas`, `examples/shader-graph`): updated `gpui_kit::open_window` callers to await the returned `Task` and activate the window asynchronously.
- **Headless GPUI test mounting** (`jellyflow-gpui`): migrated `adapter_smoke` window setup to synchronous `TestAppContext::open_window` for parity across `gpui-pre 0.3.16` and `gpui-fast 0.1.22`.

---

## [0.7.1] - 2026-12-08

Backward-compatible interaction polish and layout ergonomics across `jellyflow`, `jellyflow-layout`, `jellyflow-gpui`, and `jellyflow-egui`.

### Added
- **Header/border frame drag & interior marquee** (`jellyflow`):
  - Added `InteractionConfig::container_drag_header_height` (default `Some(36.0)`), `container_drag_border_px` (default `8.0`), builders `with_container_drag_header_height` / `with_container_drag_border_px`, `hits_container_drag_handle`, and `CanvasRect::contains_rect`.
  - Dragging a container frame's header or outer border moves the frame and its members; clicking empty interior space selects the frame while dragging starts Marquee selection excluding the enclosing frame; `Shift+Drag` forces marquee even when header-only drag is disabled.
- **Modifier-aware drop-zone merging** (`jellyflow`, `jellyflow-gpui`, `jellyflow-egui`):
  - Added `DropMergeMode::{CenterZone, AltOnly, Disabled}`, `DropZoneConfig` builders (`with_merge_mode`, `with_sibling_band_ratio`, `with_child_edge_ratio`, `with_gap_probe_margin`), `evaluate_drop_zone_with_modifiers`, and `on_external_drag_move_with_modifiers` / `on_external_drag_drop_with_modifiers` with live modifier forwarding in both GPUI and egui adapters.
- **Expand-only container fitting** (`jellyflow-layout`):
  - Added `ContainerFitMode::{Tight, ExpandOnly}`, `fit_containers_{in_view,after_moves,with_sizes,to_members}_with_mode`, and `LayoutOptions::with_container_fit_mode` so user-resized non-empty frames expand only along protruding edges without snapping back.
- **Configurable minimap narrow-viewport auto-hide** (`jellyflow-gpui`, `jellyflow-egui`):
  - Added `CanvasAppearance::minimap_min_viewport` (default `420x260`) and `.with_minimap_min_viewport(...)` in both adapters.
- **Explicit right-ctrl cut toggle** (`jellyflow`):
  - Added `CanvasInputSession::set_right_ctrl_cut(bool)` so hosts can enable or disable `Ctrl+RightDrag` knife cutting independently of input presets.

### Changed
- **Higher default drag thresholds** (`jellyflow`): raised `InteractionConfig::default()` thresholds to `4.0px` (`node_drag_threshold_px`, `connection_drag_threshold_px`) and `5.0px` (`canvas_drag_threshold_px`) to prevent jitter-induced accidental drags.
- **Tighter `DropZoneConfig::mindmap()` merge target** (`jellyflow`): increased default `child_edge_ratio` from `0.28` to `0.36`, narrowing the center `MergeInto` zone from `44%x52%` to `28%x52%` so child-reparent drops rarely mis-trigger card merges; differentiated `AsChild` vs. `MergeInto` drop preview visuals in `jellyflow-egui`.
- **Safer right-drag default** (`jellyflow`) — The preset combining wheel pan and middle-button pan now defaults `right_ctrl_cut` to `false`. `InputPreset::Blueprint` retains `true`.

### Fixed
- **Release-confirmed double-click** (`jellyflow-gpui`, `jellyflow-egui`): deferred `NodeDoubleClicked` and `CanvasDoubleClicked` dispatch from `mouse_down` to `mouse_up` after verifying no drag, multi-touch, or gesture cancellation occurred, eliminating false double-clicks on rapid click-then-drag gestures.

---

## [0.7.0] - 2026-12-07

Major architectural generation introducing tri-axis topology, native `O(N)` `FlexTree` + `Shoal` layout, unstyled `jellyflow-gpui` (`gpui-kit`) and `jellyflow-egui` (`egui 0.38`, Native + WebAssembly) adapters, and the live WebAssembly playground at <https://frankorz.com/jellyflow/demo/>.

### Breaking Changes
- **Consolidated headless engine**: Replaced the multi-crate `jellyflow-core` / `jellyflow-runtime` split with a single synchronous, `#![forbid(unsafe_code)]` `jellyflow` crate built around `Graph<N, E, P>`, `GraphSource`, `GraphStore`, `CanvasView`, `CanvasInputSession`, and the `CanvasEngine` facade.
- **Unstyled GPUI adapter**: Replaced `jellyflow-open-gpui` with `jellyflow-gpui` over `gpui-kit` (`gpui-pre` / `gpui-fast`) using the two-phase same-frame prepaint pipeline.
- **Rebuilt `jellyflow-egui`**: Rebuilt on `egui 0.38` directly over `CanvasEngine` for full Native Desktop and `wasm32-unknown-unknown` parity.
- **Layout stack**: Replaced legacy layout wrappers with native zero-dep `FlexTree` mindmap layout and default `merman-layout-shoal` compound DAGs (keeping `dugong` and `manatee` behind opt-in `dagre` / `force` feature flags).

### Added
- **Headless Core (`jellyflow`)**:
  - **Tri-axis orthogonal topology** (ADR-0001): ordered mindmap branch trees (`branch_parent`, `sibling_order`, `branch_side`), spatial containers (`container`, `extent`, `expand_container`), and node-anchored edges (`EdgeAnchor::{Port, NodeSide, Floating}`, `EdgeKind::{Flow, Structural, Reference}`).
  - **Per-axis `NodeSizing`, 3-tier semantic `NodeLod` (`Full` / `Compact` / `Overview`), and two-phase same-frame planning** (ADR-0002): `build_render_layout_plan` -> `set_node_geometry` -> `plan_edges_from_layout`, protecting canonical measurements during resize previews, animations, and non-`Full` LOD passes.
  - **Consolidated `CanvasEngine` facade**: unified camera navigation (`fit_view`, `center_on`, `zoom_by`, `ViewportHistory`, `ViewportBookmark`), view-local fold & `focus_root` hoist with proxied cross-links, atomic splice/dissolve/mute/lock, and `LayoutSnapshot` transitions.
  - **Container size animation & keyboard unfold spawn**: `LayoutAnimator` smoothly interpolates both node positions and container bounds (`LayoutSnapshot` / `SizeMotion`) while guarding canonical measurements; pressing `F` (`CanvasKeyAction::ToggleCollapse`) spawns unfolded descendants from their parent anchor.
  - **Precision interactions & external drag-in** (ADR-0003): `DropZoneArbitrator` + `on_external_drag_*`, Knife Cut (`ToolMode::Cut` / `Ctrl+RightDrag`), Lasso (`ToolMode::Lasso`), atomic edge splicing (`splice_node_onto_edge` / `insert_node_onto_edge`) and inverse `dissolve_node`, `Shift` axis/aspect lock, `Alt` snap bypass, view-scoped `EmphasisMode` + `O(k)` subgraph queries, `OutlineProjection`, and preset-independent `CanvasInputSession::on_pan`.
- **Headless Layout (`jellyflow-layout`)**:
  - Zero-dependency `O(N)` variable-size **`FlexTree`** mindmaps (`Right`, `Left`, `Bilateral`, `TopDown`, `BottomUp`, `IndentOutline`) with anchor-stable incremental reflow (ADR-0004).
  - Port-ratio-aware **`merman-layout-shoal`** compound DAGs, swimlanes (`swimlane_order`), `CardGrid`, obstacle-avoiding orthogonal routing (`route_obstacles`), and multi-selection `align_nodes` / `distribute_nodes` / `group_bounds_for_nodes`.
  - **`LayoutResult::into_fitted_geometry_changes`** and **`LayoutOptions::group_padding`** for symmetric container framing and idempotent DAG repacking.
- **GPUI Adapter (`jellyflow-gpui`)**:
  - Unstyled behavioral `FlowCanvas` over `gpui-kit` (`gpui-pre` default, opt-in `gpui-fast`) with 1-line presets (`with_mindmap_preset`, `with_shader_graph_preset`, `with_workflow_preset`), same-frame prepaint measurement, `ctx.nodrag` / `ctx.nowheel` / `ctx.selectable_text`, `EdgeStyleResolver` (typed colors, two-tone cast gradients, marching-dash animation), `MiniMapStyleResolver`, `EdgeSpliceResolver`, Layer 2C unzoomed chrome, `F2` inline edit, and cross-pane `ExternalDragPayload`.
- **Immediate-Mode `egui` Adapter (`jellyflow-egui`, Native + WASM)**:
  - Same-frame painter-slot edge routing, 3-tier semantic LOD with zoom-invariant canonical measurement, Layer 2C overlays, `F2` inline edit, frozen minimap dragging (`ActiveCapture::MiniMap`), and strict zero-idle repaints.
  - **`InteractionSnapshot`-aligned `nodrag_response` / `selectable_text`**: matches egui's fuzzy `interact_radius` hit-testing so edge clicks on buttons never leak selection onto enclosing cards.
  - **Two-finger multi-touch pan & pinch-zoom** (`egui::MultiTouchInfo`) with automatic single-pointer drag cancellation and staggered finger-lift latching.
  - **AccessKit / ARIA semantic accessibility**: canvas `Role::Region`, node `Role::Group` state labels via `NodeRenderContext::set_accessible_label`, and `Role::Button` ports via `track_port` / `track_port_labeled`.
  - **`ExternalDragPayload` / `ExternalDrop`**: live drop-zone previews, wire splicing, and floating cursor ghost pill.
- **Flagship Showcases & Hosted Demos**:
  - `examples/study-canvas`: 3-pane GPUI Study & Mindmap Studio.
  - `examples/shader-graph`: GPUI PBR Shader Graph Studio with live CPU PBR sphere, WGSL codegen, and non-destructive mute bypass.
  - `examples/egui-studio`: Dual-target Native + WebAssembly studio hosting `#study` (with click-or-drag `+ Card` drop-zone previews), `#shader` (with click-or-drag `+ Mul` / `+ Inv` wire splicing), and `#stress` (5,000-node spatial culling sandbox), deployed automatically to <https://frankorz.com/jellyflow/>.

### Changed
- Split `jellyflow` (`store/`, `view/`, `interaction/`) and `jellyflow-gpui` (`canvas/`) into focused submodules with zero public API breaks.
- Unified both `jellyflow-gpui` and `jellyflow-egui` on the shared `CanvasEngine` facade.

### Fixed
- Eliminated `#study` `Outline` card overlaps and `Synthesis Frame` member clipping using live measured card bounds and symmetric `GroupPadding`.
- Made `#shader` Shoal DAG `Auto Layout` idempotent across zoom levels and added a `Scramble` button to preview auto-layout.
- Fixed inverted pan signs in `jellyflow-egui` minimap dragging and `#stress` zoom presets (`100% Full LOD`, `38% Compact`, `16% Overview`, `min_zoom = 0.04`).
- Eliminated sub-pixel zoom-quantization drift in `jellyflow-egui` canonical measurements.

---

## [0.4.0] - 2026-08-08

### Breaking Changes
- Replaced the single-view `NodeGraphStore` and portable node UI descriptor stack with `GraphRuntime`, independently revocable `ViewSession`s, owned render frames, and expected-version graph commands.
- Removed the legacy portable UI DSL, projection facades, and superseded examples so native controls, focus, IME, menus, accessibility, and local component state belong to each UI framework.
- Advanced the graph-file envelope to V2 under the unversioned `GraphFile` facade (rejecting V1 files with `UnsupportedEnvelopeVersion`).

### Added
- Added `jellyflow-open-gpui` retained native adapter with sealed renderer registry, record-ordered scene host, selective bindings, native measurement, input arbitration, and revision-aware drafts.
- Added multi-view graph fan-out, atomic save recovery, dynamic topology commands, typed connection queries, and bounded lifecycle instrumentation in `jellyflow-runtime`.
- Added the `canvas-jellyflow` Open GPUI showcase and an independent `egui` native adapter witness.
- Added deterministic scale, LRU capacity, and 1,000-cycle framework-resource release gates.

---

## [0.3.0] - 2026-07-07

### Added
- Added the initial `jellyflow-egui` immediate-mode adapter crate with toolbar modes, handle connections, resize handles, keyboard nudging, and workflow/mind-map/ERD/org-chart sample galleries.
- Added `GraphMutationFootprint`, cached patch footprints, and footprint-derived `LayoutScope::Nodes` dirty-scope helpers.
- Added `NodeSchemaBuilder`, `PortDecl`, `EdgeViewDescriptor`, `PortViewDescriptor`, `NodeSurfaceSlotDescriptor`, and graph profile metadata.

### Changed
- Changed default marquee selection to intersection mode while keeping strict containment available via `NodeGraphSelectionMode::Full`.
- Switched `Graph`, `NodeGraphPatch`, and `DispatchOutcome` to accessor-based read-only views for cache-safe invalidation.

---

## [0.2.0] - 2026-06-13

### Added
- Added the built-in `tidy_tree` layout engine and `LayoutPresetBuilder` presets for workflow, tree, radial mind-map, and freeform mind-map layouts.
- Added Criterion benchmarks for built-in layout engines.

### Changed
- Consolidated native layout projection and result-building helpers.

---

## [0.1.0] - 2026-06-12

Initial public release establishing the headless graph engine, adapter boundary, layout extension point, and release automation.

### Added
- Added the top-level `jellyflow` facade crate, runtime benchmark smoke coverage, external consumer smoke tests, and release CI workflows.
- Committed the workspace `Cargo.lock` and aligned CI/tooling with Rust `1.95`.

---

[Unreleased]: https://github.com/Latias94/jellyflow/compare/v0.21.0...HEAD
[0.21.0]: https://github.com/Latias94/jellyflow/compare/v0.20.0...v0.21.0
[0.20.0]: https://github.com/Latias94/jellyflow/compare/v0.19.2...v0.20.0
[0.19.2]: https://github.com/Latias94/jellyflow/compare/v0.19.1...v0.19.2
[0.19.1]: https://github.com/Latias94/jellyflow/compare/v0.19.0...v0.19.1
[0.19.0]: https://github.com/Latias94/jellyflow/compare/v0.18.0...v0.19.0
[0.18.0]: https://github.com/Latias94/jellyflow/compare/v0.17.0...v0.18.0
[0.17.0]: https://github.com/Latias94/jellyflow/compare/v0.16.0...v0.17.0
[0.16.0]: https://github.com/Latias94/jellyflow/compare/v0.15.0...v0.16.0
[0.15.0]: https://github.com/Latias94/jellyflow/compare/v0.14.0...v0.15.0
[0.14.0]: https://github.com/Latias94/jellyflow/compare/v0.13.0...v0.14.0
[0.13.0]: https://github.com/Latias94/jellyflow/compare/v0.12.0...v0.13.0
[0.12.0]: https://github.com/Latias94/jellyflow/compare/v0.11.1...v0.12.0
[0.11.1]: https://github.com/Latias94/jellyflow/compare/v0.11.0...v0.11.1
[0.11.0]: https://github.com/Latias94/jellyflow/compare/v0.10.0...v0.11.0
[0.10.0]: https://github.com/Latias94/jellyflow/compare/v0.9.0...v0.10.0
[0.9.0]: https://github.com/Latias94/jellyflow/compare/v0.8.0...v0.9.0
[0.8.0]: https://github.com/Latias94/jellyflow/compare/v0.7.1...v0.8.0
[0.7.1]: https://github.com/Latias94/jellyflow/compare/v0.7.0...v0.7.1
[0.7.0]: https://github.com/Latias94/jellyflow/compare/v0.4.0...v0.7.0
[0.4.0]: https://github.com/Latias94/jellyflow/compare/v0.3.0...v0.4.0
[0.3.0]: https://github.com/Latias94/jellyflow/compare/v0.2.0...v0.3.0
[0.2.0]: https://github.com/Latias94/jellyflow/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/Latias94/jellyflow/releases/tag/v0.1.0
