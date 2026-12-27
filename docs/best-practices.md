# Jellyflow Integration & Best-Practices Guide

Jellyflow is a synchronous, renderer-agnostic Rust engine for **spatial knowledge workspaces, mindmaps, swimlane timelines, compound DAGs, and typed-port node-graph editors**. One headless document and interaction engine powers native official `gpui 0.3`, `gpui-kit 1.1`, `egui 0.38` (desktop & WebAssembly), or custom renderers.

Start with the [v0.20 host recipes](#v020-host-recipes) for routing, placement and styling or the [v0.21 parity recipes](#cross-platform--headless-parity-recipes) for custom renderers, touch and headless editing. For the full integration, follow the [frame loop and motion pipeline](#v018-host-recipes), check [custom renderer primitives & SWR caching](#3-custom-renderers-shared-paintstroke-primitives--swr-raster-caching), wire [projected views & mindmaps](#4-projected-views-layout-solvers--mindmaps) or [adapter recipes](#5-interaction-tactile-craft-keymaps--adapter-recipes-egui--gpui--gpui-kit), and consult [controlled stores & remote sync](#v017-host-recipes) for split-pane apps. Read [ADR-0009](adr/0009-v018-zero-alloc-render-primitives-and-tactile-craft.md) and [ADR-0008](adr/0008-v017-production-host-seams.md) for the ownership decisions.

---

## 1. Quick Decision Map

### Choosing Your Crates

| Crate | Purpose | Features & Targets |
| --- | --- | --- |
| `jellyflow` | Core document (`Graph`), atomic undo/redo (`GraphStore`), tri-axis topology + container folding, view projection (`CanvasView`, scope-layered projected views, derived layout routes, `extra_content_bounds`), zero-alloc two-phase frame loop (`begin_frame_into`, `finish_frame_measurements_into`, `finish_frame_into`), `CanvasWake`, shared `paint`/`stroke`/`routing`/`grid` primitives, `SwrRasterCache`/`RasterSlot`, `KeymapOverrides`, tactile handle policies, `ToolMode::Custom`, `GroupResize`, `SpacingGuide`, safe-area popovers, `DocumentStamp`, `RevealReturnStack<T>`, headless `export_svg_with`, and `CanvasEngine` | `#![forbid(unsafe_code)]`, 0 UI deps, Native + `wasm32`. Optional `json` feature. |
| `jellyflow-layout` | Headless layout solvers: `Tree` (flextree), `Radial`, `Timeline` (`TimelineGeometry`, `TimelineLane::with_container`), `Matrix` & 2×2 Quadrant (`MatrixGeometry`), `Shoal` compound DAG with label clearance, `Grid`, `Freeform`, `fit_containers`, `route_edges`, `StampedLayoutResult::try_apply_view_patch`, `apply_stamped_layout_to_engine`, `to_derived_edge_routes`, fallible `try_*` geometry conversion, alignment/distribution | `#![forbid(unsafe_code)]`, 0 UI deps, Native + `wasm32`. `shoal` default; optional `dagre`, `force`. |
| `jellyflow-mindmap` | Ordered-forest editing (`MindmapCommand`), `WrapSelection`, `LocalSlackFirst` reflow, ghost drop slots, `apply_mindmap_plan_to_engine`, atomic fold/peek/snapshot compaction, `pop_reveal_return_compacted`, `BranchSummary`, `MindmapTheme` | `#![forbid(unsafe_code)]`, 0 UI deps, Native + `wasm32`. Optional `shoal`. |
| `jellyflow-egui` | Immediate-mode `egui 0.38` adapter (`FlowCanvasState`, `ime_state`, `sync_host_mutations`, `with_key_resolver`, `RasterSlot` support, AccessKit, multi-touch, desktop + WASM) | Native + `wasm32`. |
| `jellyflow-gpui` | Retained adapter for official `gpui 0.3` (zero `gpui-kit` deps; `CachedRasterSlot`, `with_key_resolver`, custom `TextSelectionHost`) | Native desktop. |
| `jellyflow-gpui-kit` | Retained adapter for `gpui-kit 1.1` (`SelectableText`, `ThemeAppearance`, `Root` layer arbitration, `CachedRasterSlot`) | `gpui-pre` default (official `gpui 0.3`); opt-in `gpui-fast` (`0.1.24`). |

### What Belongs in the Library vs. Your Host App

| Responsibility | Owned by Jellyflow Crates | Owned by Your Host App |
| --- | --- | --- |
| Persistent graph topology, undo/redo, clipboard, revision stamps | `GraphStore<N, E, P>` or your `GraphSource` + `GraphCommandTarget` impl | Domain payloads (`N`, `E`, `P`), persistence (SQLite / file / CRDT) |
| Ephemeral view state (selection, hover, fold, focus hoist, projected overrides, measurements, springs) | `CanvasView` / `CanvasEngine` | Never store `selected`, `hovered`, `dragging`, or `measured` on `Node<N>` |
| Fold compaction, auto-height root preservation, peek-reveal, snapshot reflow | `jellyflow-mindmap` (`toggle_fold_compacted`, `sync_and_animate_from_snapshot`, `begin_peek_reveal_compacted`, `apply_mindmap_plan_to_engine`) | Triggering fold/search UI and rendering domain outlines/sidebars |
| Timeline & matrix geometry, year-to-coord & divider lookup | `jellyflow-layout` (`TimelineGeometry`, `MatrixGeometry`, `apply_stamped_layout_to_engine`) | Era labels, scrubber widget styling, domain milestone metadata |
| Edge curve routing, bend handles, stroke preparation, ink, markers, crossing gaps, zoom-scaled strokes, halos | `jellyflow::{paint, stroke, routing, grid}` + `jellyflow-egui` / `jellyflow-gpui` | Semantic color/dash/marker mapping via `edge_style` callback |
| Zoom-frozen raster scheduling, IME guards & post-`show()` repaint/discard (`egui`) | `RasterSlot` / `CachedRasterSlot` + `is_raster_frozen()`, `ImeState`, `FlowCanvasState::sync_host_mutations` | Async PDF/thumbnail rasterizers, app toolbars, context menus, inspector widgets |
| Card chrome, custom badges, rich text editors, live previews | Native layout slots (`NodeRenderer`, `NodeAdornments`, `ScreenOverlay`, `CanvasPaintLayer`) | Domain card layout, syntax/PBR/PDF rendering, business shortcuts |

### 8-Paradigm Reference Matrix

| Paradigm | `CanvasProfile` | Structural / Edge Route | Layout Solver | Key Extras |
| --- | --- | --- | --- | --- |
| **Mindmap / Topic Tree** | `CanvasProfile::mindmap_derived()` or `projected_mindmap()` | Derived `MindmapBranch` / `ForkSpine` / `OrganicTrunk`; Reference `reference_link()` | `Tree` (`Bilateral`, `Right`, `TopDown`, `IndentOutline`) or `Radial` | `MindmapTheme`, `BranchSummary`, `toggle_fold_compacted`, `apply_mindmap_plan_to_engine` |
| **Spatial Reading & Clusters** | `CanvasProfile::spatial_hypertext()` | `with_derived_structural_connectors(EdgeRoute::mindmap_branch())` and `EdgeRoute::reference_link()` | `TreeMode::Bilateral` + `fit_containers` (`ExpandOnly` on drag) | `TextDragPolicy::SelectWhenSelected`, `EdgeDropMode::Attach`, `EditSession<T>`, `WrapSelection` |
| **Hierarchical Extraction Tree** | `CanvasProfile::mindmap_derived()` with `BranchLayoutMode::Right` or `projected_outline()` | Derived `MindmapBranch` + per-node `BranchAttachment` | `TreeMode::Right` + `ReflowPolicy::LocalSlackFirst` | `CompactionOptions::new(true).with_preserve_measured_roots(true)`, `NodeAdornment` fold badges |
| **Bidirectional Knowledge Graph** | `CanvasProfile::spatial_hypertext()` | Authored `EdgeRoute::arc(0.18)` | Manual / `Freeform` + live `RoundedHull` | `with_label_knockout`, `EmphasisMode::custom_nodes`, parallel `Arc` fan-out |
| **Literature Synthesis Matrix / 2×2 Quadrant** | `CanvasProfile::workflow()` | Authored `EdgeRoute::bezier()` / `Straight` | `LayoutAlgorithm::Matrix` (`MatrixOptions::comparison` / `quadrant`) | `MatrixGeometry::{row_dividers, col_dividers, cell_at_point, nearest_cell}`, `set_extra_content_bounds` |
| **Argumentation / Causal DAG** | `CanvasProfile::workflow()` | Semantic `EdgeRoute::smooth_step()` + view-owned `DerivedEdgeRoute` | `LayoutAlgorithm::Shoal` (`edge_label_sizes` + `to_derived_edge_routes(14.0)`) | `BehindBackdrop` stage chevrons, `set_extra_content_bounds`, `set_occluders` for floating HUDs |
| **Swimlane Genealogy Timeline** | `CanvasProfile::workflow()` | Authored `EdgeRoute::arc(...)` | `LayoutAlgorithm::Timeline` | `TimelineGeometry::{lanes, coord_for_time, time_for_coord, divider_before_time}` |
| **Shader / Blueprint Node Graph** | `CanvasProfile::shader_graph()` + `GraphStore::for_profile` | Typed-port `EdgeRoute::shader_noodle()` / `shader_taut()` (no arrows) | `LayoutAlgorithm::Shoal` (`LeftToRight`) | `Port<P>`, `nc.is_port_hovered(pid)`, `SpliceNodeOntoEdge`, `dissolve_node`, `KnifeCut` |

---

## v0.20 host recipes

Run the [core recipes](../crates/jellyflow/tests/best_practices_v020.rs) and [mindmap recipe](../crates/jellyflow-mindmap/tests/best_practices_v020.rs) with `cargo nextest run -p jellyflow -p jellyflow-mindmap --all-features --locked -E 'test(best_practices)'`. [ADR-0010](adr/0010-v020-unified-routing-trunks-placement-and-styling.md) explains the geometry and ownership decisions.

### Spread references and share a branch stem

```rust
use jellyflow::*;
use jellyflow_mindmap::{MindmapDensity, MindmapPolicy};

fn topic_tree() -> (CanvasProfile, MindmapPolicy) {
    let mut profile =
        CanvasProfile::mindmap().with_derived_structural_connectors(EdgeRoute::organic_trunk());
    profile.connection.node_connect_anchor_mode =
        NodeConnectAnchorMode::Floating(FloatingStrategy::HorizontalAuto);
    profile.scene.side_anchor_fan_out =
        SideAnchorFanOutPolicy::balanced().with_max_span_ratio(0.45);
    profile.scene.summary_bracket_shape = SummaryBracketShape::SquareBracket;
    let policy = MindmapPolicy::default().with_density(MindmapDensity::Comfortable);
    policy.sync_profile(&mut profile);
    (profile, policy)
}
```

The connection mode applies to new node connections. For authored links built directly, pass `EdgeAnchor::Floating(FloatingStrategy::HorizontalAuto)` at both ends of `Edge::with_anchors`. Eligible `OrganicTrunk` siblings keep a common origin while references spread over at most 45% of the side. Read `NodeLayoutItem::branch_depth` and `root_branch` for card styling. Paint each `shared_trunks` entry once behind its legs using `trunk_commands` and `trunk_crossing_gaps` from the same plan.

`MindmapDensity::Comfortable` sets `spacing.ranksep` to 120 and `root_rank_gap` to `Some(148.)` in canvas units. Pick `Compact` or `Airy` for tighter or looser trees. Apply `with_root_rank_gap` **after** `with_density` for a custom first rank. Pass the same policy to local reflow. A direct tree solver uses `TreeOptions::root_rank_gap`.

### Place a toolbar around a measured group title

Keep one `PlacementScratch` per pane. After measuring the title and labels, pass unpublished hits and earlier floating rectangles in pane-local logical pixels. This example places the first toolbar.

```rust
use jellyflow::*;

fn place_toolbar(
    frame: &FramePlan,
    hits: &mut FrameHits,
    scratch: &mut PlacementScratch,
    group: NodeId,
    header: ViewRect,
    anchor: ViewRect,
) -> Option<ViewRect> {
    hits.push_adornment_with_role(group, 0, header, AdornmentRole::GroupHeader);
    let outcome = frame.place_anchored_overlay(
        frame.effective_safe_view_rect()?,
        anchor,
        ViewSize::new(120., 32.),
        OverlayPlacementOptions::default(),
        hits,
        &[],
        scratch,
    );
    match outcome {
        OverlayPlacementOutcome::Floating(placed) => Some(placed.rect),
        OverlayPlacementOutcome::DockSuggested { .. } => None,
        _ => None,
    }
}
```

On `None`, move actions into a host toolbar or sheet. The suggested fallback can overlap a card. For multiple controls, stage an `OverlayPlacementMemory` for this frame. Pass `staged.placed()` to the next call and set `OverlayPlacementOptions::previous` from the last published frame for the same document, focus and owner. Record outcomes in order and promote staged memory only on `PublishHitsOutcome::Published`. Without a frame, use `place_overlay_avoiding_obstacles` with `OverlayPlacementRequest::new(anchor, size, safe_area, obstacles)` or the engine's `place_popover_for_node_with_scratch` for current panel and minimap clearance.

### Share styling between native views and SVG

Start with `CanvasPalette::from_semantic(SemanticPalette::light())` or take the palette and background from a mindmap theme. Both adapters accept `CanvasTheme::from_palette(&palette)`. Build it when colors change. Borrow `&canvas.appearance` in egui or `canvas.appearance()` in GPUI. Both `CanvasAppearance` and `CanvasTheme` require an explicit `clone()` for a second owned value. Move them into builders when possible.

```rust
use jellyflow::*;
use jellyflow_mindmap::{MindmapTheme, document_root_branch_indices};

fn export_topics(source: &Graph, view: &CanvasView, theme: &MindmapTheme) -> String {
    let indices = document_root_branch_indices(source);
    let palette = theme.to_canvas_palette();
    let options = SvgExportOptions::default()
        .with_label_knockout_scope(LabelKnockoutScope::AllIntersectingInk)
        .with_edge_crossings(EdgeCrossingPolicy::subtle())
        .with_canvas_background(theme.to_canvas_background());
    let resolve = |target: EdgeStyleTarget<'_>| {
        let mut ink = theme.to_edge_style_with_index(target, 2., |id| indices.get(&id).copied());
        if let EdgeStyleTarget::Edge { item, role } = target
            && item.proxied
            && role != EdgeVisualRole::Selected
        {
            ink = ink.with_color(palette.edges.proxied);
        }
        SvgEdgeStyle::from(ink)
    };
    let callbacks = SvgExportCallbacks::new()
        .with_style_resolver(&resolve)
        .with_hull_style(&|_| ContainerHullOverride::Inherit);
    export_svg_with(source, view, &options, &callbacks)
}
```

- **Edges** — Supply one `EdgeStyleResolver` via `with_edge_style_resolver` on GPUI `FlowCanvas` or egui `FlowCanvasCallbacks`. Return resting widths with `EdgeEmphasisMode::Default`. Choose `EdgeEmphasisMode::None` if your resolver already widens selected wires. Use `MindmapTheme::to_edge_style_with_index` for cached rainbow branch order. Exits use retained facts and can outlive the source row.
- **Labels and hulls** — `LabelKnockout::Inherit` preserves retained padding, `Padding(px)` sets it and `Disabled` clears it. Use `with_label_knockout` or `without_label_knockout`. `ContainerHullOverride::Inherit` uses the global hull style, `Hide` suppresses it and `Style(style)` replaces it. `BranchSummary::with_shape` overrides the scene bracket for one summary.
- **Scene and appearance** — Set `profile.scene.minimap.placement` and other geometry on `SceneSettings::minimap` (`MiniMapLayout`). Tune edge work with `minimap_show_edges` and `minimap_max_edges` on the appearance, paint with `minimap_style`, and choose one `CanvasBackground` via `with_background`. `CanvasBackground::legacy_dots(28.)` preserves zoom-reactive dots. Configure `drop_preview` separately from `chrome.overlay` and `indicator_style`.
- **Native hit areas** — `min_hit_sizes` starts at `MinHitSizes::ZERO`. On both adapters, `with_comfortable_hit_targets()` sets 28 × 28 logical units for labels, adornments and host parts. The core constant `MinHitSizes::COMFORTABLE` sets 24 × 24. Set `with_min_hit_sizes` to tune them independently. Both adapters enable `default_edge_labels`. In egui, provide `FlowCanvasCallbacks::edge_label` for custom content or use `with_default_edge_labels(false)` to disable the built-in renderer.

---

## Cross-platform & headless parity recipes

The [v0.21 recipes](../crates/jellyflow-mindmap/tests/best_practices_v020.rs) exercise these paths with `cargo nextest run -p jellyflow-mindmap --test best_practices_v020 --all-features --locked`. See [ADR-0011](adr/0011-v021-cross-platform-parity-and-headless-ergonomics.md) for ownership and lifetime decisions.

### Match native ink and SVG

Build `document_root_branch_indices(source)` once per topology revision. Each root starts at zero across both wings. Share the lookup from `export_topics` with the live renderer. A rainbow theme sets `neutral_trunk` only when `SharedTrunkPaintItem::is_root_trunk()` is true. Leave nested trunks free to inherit the common color of their legs.

Keep one `EdgeInkPlan<C>` per pane. For `Rgba8`, resolve the finished frame with the theme's canvas palette and the same branch indices.

```rust
let resolve = |target: EdgeStyleTarget<'_>| {
    theme.to_edge_style_with_index(target, 2., |id| indices.get(&id).copied())
};
ink.resolve_frame_into(
    &frame,
    &palette.edges,
    EdgeInkPlanOptions::default(),
    |c, alpha| c.with_alpha_f32(f32::from(c.a) / 255. * alpha),
    |c| c.a != 0,
    resolve,
);
```

Walk `EdgePaintPlan::draw_order()` from back to front. Use each index with the matching ink accessor, skipping `None`. Both bracket variants use `summary_bracket(i)`. Paint exits and the connection preview separately. Measured SVG labels default to `LabelKnockoutScope::AllIntersectingInk`, including trunks and brackets. Use `SvgExportOptions::with_label_knockout_scope` with `LabelKnockoutScope::OwnEdge` to cut only the owning authored edge.

| Renderer task | Recipe |
| --- | --- |
| Bridge a crossing | Call `build_bridge_path_into(commands, viewport, gaps, &mut walk, &mut bridge)`. Use `bridge` on `true` and the original canvas commands on `false`. |
| Feather a halo | Start with sorted screen arc-length cuts. `prepare_crossing_fades_into(true, &mut cuts, &mut fades, &mut stops)` narrows cuts to their clear centers. Sample `crossing_coverage(&fades, distance)` at the stops and along the stroke. |
| Fill a tapered stroke | `tapered_stroke_outlines(commands, 6., 2.)` collects round-capped polygons at unit zoom and zero pan. For live zoom, call `walk_tapered_stroke_outlines_into` with the viewport, pixel widths, cap, reusable `StrokeWalkScratch`, `RibbonScratch` and outline buffer. Fill each screen-space polygon in the callback. |
| Hand off an async, FFI or mobile snapshot | Call `FramePlan::detach` on the finished frame or `EdgePaintPlan::detach` on an edge-only copy with the producing `engine.view()`. Publish on `true`. On `false` retry missing routes against the matching view or rebuild. Read `plan.path_detached(item)` from the retained plan and keep it alive while consuming borrowed commands. |

### Size cards and place underlines before native measurement

Set the pane default with `engine.set_default_node_size(&source, size)`. Author `NodeSizing::auto().with_fallback(CanvasSize::new(160., 80.))` on a card. With only height measured, `sizing.resolve_axes([None, Some(48.)], size)` gives 160 × 48. Capture `LayoutGeometry::from_view` after synchronization. `Port::with_fallback_ratio(0.25)` places an unmeasured port a quarter of the way from the top or left of its side.

Use `BranchAttachment::bottom_underline_ratio(1, 0.75).with_inset_px(3.)` for a baseline three canvas units above the 75% mark. Read `attachment.underline_y(rect)` in canvas space. For a card renderer, pass `&style`, `item.has_structural_underline`, `item.screen_rect()`, zoom and the optional attachment override to `MindmapTheme::resolve_fallback_underline`. Draw the returned `ResolvedUnderline` once using its screen endpoints, width, color and cap. `None` leaves the card clear of extra ink.

### Translate touch and fit the destination

Start with `CanvasProfile::mindmap().with_touch_defaults()`. Tune `GestureSettings` through `profile.gestures.double_click_timeout_secs` and `double_click_slop_px` in seconds and logical pixels. Keep a `TouchGestureTranslator` per pane and dispatch the populated slots of `translate(TouchId(id), phase, pos, size, time_secs)` in order. The second contact cancels the pointer before pinch start. Lifting the remaining finger ends the sequence silently.

Use `engine.fit_content_avoiding_panel_with_geometry(&store, size, None, 24., None, FitGeometry::Resting)` to frame synchronized destinations, including pane projections, during a drag or animation.

### Preview and commit an external topic

1. For an external child or non-root sibling, create a `PendingNodeSpec` and call `with_fallback_from_hint()` when the estimate should persist. Pass it to `plan_ghost_slot_with_spec(&store, engine.view(), &policy, &preview, &[], Some(&spec), &mut scratch)` and reuse it for insertion. The returned positions cover existing topics.
2. For a container, choose `MindmapPolicy::with_container_drop_placement`. `ContainerDropPlacement::ClampToRelease` clamps the release by default. `PreserveProvidedPosition` keeps a finite document anchor supplied to `try_plan_external_mindmap_drop_with_position` or by the node factory before container fitting.
3. For a factory-backed command such as `MindmapCommand::InsertChild`, capture `geometry` from the synchronized pane. Call `apply_mindmap_command_to_engine(&mut engine, &mut store, &policy, &geometry, &mut scratch, &command, make_node, false)`. Handle planning errors, check `report.apply_outcome` for rejection and deliver `report.effects.committed_receipts()` in order.

---

<a id="v018-host-recipes"></a>

## 2. Frame Loop, Zero-Alloc Pipeline & Motion

The [executable v0.18 recipes](../crates/jellyflow/tests/core_contracts/best_practices_v018.rs), [zero-alloc frame gate](../crates/jellyflow/tests/zero_alloc_frame.rs) (including 500-visible-node / 1,000-edge pan & live-drag workloads), [tactile craft suite](../crates/jellyflow/tests/core_contracts/handle_craft.rs), and v0.18 adapter suites ([layout](../crates/jellyflow-layout/tests/blackbox_v018.rs), [GPUI](../crates/jellyflow-gpui/src/shared/canvas/tests/v018.rs), [egui](../crates/jellyflow-egui/tests/adapter_smoke/v018.rs)) exercise these integration paths.

### Zero-Allocation Two-Phase Frame Loop & Orthogonal `CanvasWake`

Adapters and custom render loops run a strict same-frame two-phase pipeline without steady-state heap allocations:

1. **Drain & advance read-only (`take_pending_effects` + `tick`)**: Drain out-of-band transitions with `engine.take_pending_effects()`, check `engine.wake_demand().motion.needs_visual_frame()`, and advance animations read-only via `engine.tick(source, dt_secs)` (or `tick_with_handlers`), folding turns with `CanvasEffects::merge`. Positive finite steps are capped at 50 ms.
2. **Phase A (`begin_frame_into`)**: Populates a caller-owned `MountPlan` (bound to `PaneId` and a monotonically increasing internal mount token) listing visible backdrop, foreground, and measure-only nodes with assigned `NodeLod::{Full, Compact, Overview}`.
3. **Native layout & measurement**: Render widgets and collect measurements into a reused `Vec<NodeMeasurement>` (or borrowed `&[NodeMeasurementRef<'_>]`).
4. **Phase B (`finish_frame_measurements_into` or `finish_frame_into`)**: Flushes resting `Full`-LOD canonical measurements, builds synchronized `FramePlan` and `HitPlan` in caller-owned storage, and returns `FinishFrameStatus` (`Accepted`, `Superseded`, `StaleSource`, `InvalidatedDuringSync`, or `BuffersBusy`). Use `finish_frame_measurements_into` for reused `&[NodeMeasurement]` buffers or `finish_frame_into` for zero-copy `&[NodeMeasurementRef<'_>]` slices.
5. **Measured labels & atomic hit publication (`EdgeLabelPass` + `publish_frame_hits_reusing`)**: Lay out measured edge labels with `EdgeLabelPass`, collect knockouts and hit rects into `engine.take_frame_hits_scratch()`, and publish atomically via `engine.publish_frame_hits_reusing(&mut frame, &mut frame_hits)` (`PublishHitsOutcome::Published`).
6. **Orthogonal wake scheduling (`wake_demand()`)**: Read `engine.wake_demand() -> CanvasWake { redraw, motion, settle }`:
   - Repaint immediately when `wake.redraw || wake.motion.needs_visual_frame()` (honor a final `redraw` even after `motion` settles).
   - Independently manage one timer whenever `wake.settle` returns `Some(ViewportSettleWake { generation, delay_secs, .. })`: deliver zero-delay wakes immediately, arm/replace a single timer on generation changes (preserving deadlines across unrelated paints), cancel on `None`, and forward the captured generation to `engine.on_viewport_settle_timer_elapsed_for(wake.generation)` even when frames are idle.

> **Convenience shorthands**: `begin_frame` / `finish_frame` remain available as allocating wrappers for tests and simple scripts, and `needs_visual_frame()`, `needs_tick()`, and `pending_viewport_settle_wake()` remain single-channel shorthands over `wake_demand()`. Production host loops should drive all scheduling from `wake_demand()` and reuse buffers via `*_into`.

```rust
use jellyflow::{
    CanvasChromeStyle, CanvasEffects, CanvasEngine, CanvasSize, CanvasWake, EdgeInkInput,
    EdgeInkPalette, EdgeLabelFeedback, EdgeLabelPass, EdgeLabelPassScratch, EdgeMarkerKind,
    EdgeStyle, FinishFrameStatus, FramePlan, GraphSource, MountPlan, NodeMeasurement,
    PortMeasurement, PublishHitsOutcome, StrokeWalkScratch, ViewSize, for_each_shaft_segment,
    resolve_edge_ink,
};

#[derive(Debug, Clone, Copy, PartialEq)]
struct Rgba(f32, f32, f32, f32);

#[derive(Default)]
struct HostFrameLoop {
    mount: MountPlan,
    frame: FramePlan,
    stroke_scratch: StrokeWalkScratch,
    label_pass: EdgeLabelPass,
    label_scratch: EdgeLabelPassScratch,
    measurements: Vec<NodeMeasurement>,
}

impl HostFrameLoop {
    fn step<S: GraphSource + ?Sized>(
        &mut self,
        engine: &mut CanvasEngine,
        source: &S,
        viewport_size: ViewSize,
        dt_secs: f32,
        chrome: &CanvasChromeStyle,
    ) -> (CanvasEffects, CanvasWake, FinishFrameStatus, usize) {
        let mut effects = engine.take_pending_effects();
        if engine.wake_demand().motion.needs_visual_frame() && dt_secs > 0.0 {
            effects.merge(engine.tick(source, dt_secs));
        }

        engine.begin_frame_into(source, viewport_size, &mut self.mount);
        self.measurements.clear();
        for node in self
            .mount
            .foreground_nodes
            .iter()
            .chain(&self.mount.backdrop_nodes)
        {
            self.measurements.push(NodeMeasurement::new(
                node.id,
                CanvasSize::new(140.0, 64.0),
                PortMeasurement::Unreported,
            ));
        }
        let status = engine.finish_frame_measurements_into(
            source,
            &mut self.mount,
            &self.measurements,
            &mut self.frame,
        );

        if status != FinishFrameStatus::Accepted {
            return (effects, engine.wake_demand(), status, 0);
        }

        // Two-phase edge label layout + knockout registration + atomic FrameHits publication.
        let candidates = self.label_pass.prepare_candidates(
            &self.frame,
            source,
            chrome,
            &mut self.label_scratch,
        );
        for candidate in candidates {
            candidate.size = ViewSize::new(56.0, 22.0);
        }
        let resolved_count = self
            .label_pass
            .resolve_layout(&self.frame, &mut self.label_scratch)
            .len();
        for i in 0..resolved_count {
            if let Some(rect) = self.label_pass.rect(i) {
                self.label_pass.report_feedback(
                    i,
                    EdgeLabelFeedback::Visible {
                        visual: rect,
                        hit: rect,
                    },
                );
            }
        }
        let mut frame_hits = engine.take_frame_hits_scratch();
        self.label_pass
            .finalize(&mut self.label_scratch, &mut frame_hits);
        let published = engine.publish_frame_hits_reusing(&mut self.frame, &mut frame_hits);
        assert_eq!(published, PublishHitsOutcome::Published);

        // Resolve ink & prepare zero-alloc edge strokes reusing cached paint spans + label knockouts.
        let palette = EdgeInkPalette::new(Rgba(0.05, 0.05, 0.05, 1.0), Rgba(0.6, 0.6, 0.6, 1.0))
            .with_flow(Rgba(0.2, 0.55, 0.9, 1.0))
            .with_selected(Rgba(0.1, 0.75, 0.95, 1.0));
        let style = EdgeStyle::new()
            .with_markers(EdgeMarkerKind::None, EdgeMarkerKind::ArrowClosed)
            .with_label_knockout(4.0);
        let mut emitted = 0usize;
        for edge in self
            .frame
            .edge_plan
            .resting_edges
            .iter()
            .chain(&self.frame.edge_plan.elevated_edges)
        {
            let input = EdgeInkInput::from_edge_item(
                edge,
                &self.frame.presentation,
                style,
                self.frame.viewport.zoom,
                2.0,
            );
            let Some(ink) = resolve_edge_ink(
                input,
                &palette,
                |c, a| Rgba(c.0, c.1, c.2, c.3 * a),
                |c| c.3 > 0.0,
            ) else {
                continue;
            };
            let knockouts = edge
                .authored_edge()
                .map_or(&[][..], |id| self.label_scratch.knockouts_for_edge(id));
            if let Some(prepared) = self.frame.prepare_edge_stroke_into(
                edge,
                engine.view(),
                knockouts,
                ink.stroke_prepare_options(),
                &mut self.stroke_scratch,
            ) {
                for_each_shaft_segment(prepared.interval.shaft, &self.stroke_scratch.gaps, |_| {
                    emitted += 1;
                });
            }
        }

        (effects, engine.wake_demand(), status, emitted)
    }
}
```

- **Deterministic frame budgets & pull-only telemetry**: Configure `engine.set_frame_budget_policy(...)` using the named `FrameBudgetPolicy::{unbounded(), balanced(), strict()}` presets (or custom `CrossingBudgetPolicy` values) to bound worst-case dense-graph work synchronously. Pull `engine.diagnostics()` (`CanvasDiagnostics` including `frame_protocol: FrameProtocolCounters`, `last_frame: Option<FrameStats>`, `last_sync_kind`, `cached_routes`, `dirty_edges`, and `needs_tick`) only when an inspector is open. Enable click-through overlays with `DebugOverlayOptions::{hud(), all(), Off}` (`canvas.set_debug_overlay(...)` or `engine.build_debug_overlay_scene(...)` after hit publication — never register hit targets for debug geometry).

### Choosing the Right `NodeLayoutItem` Predicate & Zoom-Stable LOD

Never conflate **visual rendering detail** with **canonical measurement protection**:

| Method on `NodeLayoutItem` | Exact Meaning | Use It For |
| --- | --- | --- |
| `item.shows_full_detail()` | `matches!(self.lod, NodeLod::Full)` | Choosing full card body vs. `Compact`/`Overview` rendering. **Always use this** so auto-height cards keep their full body during fold/layout springs instead of flashing blank placeholders. |
| `item.accepts_adornments()` | `matches!(self.lod, NodeLod::Full) && !self.resizing` | Showing and retaining fold badges, hover tooltips, and border-straddling `NodeAdornment`s across smooth layout springs. |
| `item.accepts_canonical_measurement()` | `Full && !resizing && !animating_size && !zoom_measurement_frozen && !moving && !container_collapsed` | Internal canonical height writeback protection (and checking whether a card should measure freely vs. lock to `rect.height()` during an active resize or size animation). |
| `item.has_structural_underline` | Core already painted a `BottomUnderline` stroke under this node | Avoiding duplicate foreground underlines and suppressing stray underlines when switching `Organic Underline` to `Radial` or `TopDown`. |

- **Auto-height & compact cards**: Render full content whenever `item.shows_full_detail()` is true; lock height to `rect.height()` only when `item.resizing || item.animating_size`. In `NodeLod::Compact` and container headers, always clip or ellipsize text to the card's inner width (`painter.with_clip_rect(...)` in `egui`; `overflow_hidden()` + `truncate()` in GPUI). For tiny Reroute knots (`18–22 px`, centered `origin = (0.5, 0.5)`), set `profile.scene.min_node_hit_size_px = Some(30.0)`.
- **Zoom measurement freeze & per-card LOD**: `ZoomMeasurementPolicy::FreezeMeasuredDuringZoom` (default) lets first-time unmeasured cards measure on frame 0 while freezing canonical writebacks on already-measured cards during active zoom until `ViewportSettled` fires (opt into `ZoomMeasurementPolicy::Live` only for zoom-dependent layouts). Use `NodeRenderContext` helpers (`is_zooming()`, `is_panning()`, `settled_zoom()`, `zoom_scale_ratio()`, `is_measuring_canonical()`, `scale_px()`, `scale_clamped()`, `font_px()`, `quantized_zoom()`, `fits_screen_px()`) and `profile.scene = profile.scene.with_node_min_extent_px(Some(compact_px), Some(overview_px))` / `EdgeLodPolicy::adaptive()` to degrade dense scenes cleanly.

<a id="motion-and-the-last-frame"></a>

### Motion Presets, Reduced Motion, Narrow-Pane Framing & Exit Ghosts

| Start with | Default `MotionPreset` | Typical use |
| --- | --- | --- |
| `CanvasProfile::mindmap()`, `mindmap_derived()`, `projected_mindmap()`, `projected_outline()` | `Fluid` | Follow a branch through reflow |
| `spatial_hypertext()`, `workflow()`, or `shader_graph()` | `Snappy` | Keep frequent edits responsive |
| Any profile with `with_motion_preset(MotionPreset::Instant)` | `Instant` | Immediate presentation or deterministic capture |

- **Motion & reduced motion**: Keep zoom range, constraints, fit padding, and safe insets on `CameraSettings`. Configure `profile.motion.pan_inertia` (`PanInertia::default().with_launch_speed(240.0).with_stop_speed(12.0)` ignores small releases while preserving long glides) and `profile.motion.wheel_zoom_smoothing` (`Option<ViewportTransition>`), marking pre-smoothed wheel streams with `WheelSample::with_pre_smoothed(true)`. Apply live updates with `set_motion_profile_with_effects`. Keep OS reduced motion (`set_reduce_motion_with_effects`) and host preference (`set_host_reduce_motion_with_effects`) separate—`is_motion_disabled()` combines both (`effective_motion()` returns `MotionProfile::instant()` while either is set).
- **Explicit scroll-wheel routing (`WheelMode`)**: `InputBindings::wheel_mode` is the single source of truth: `WheelMode::AUTO` (`InputPreset::Auto`, mouse wheel zooms, trackpad/touch pans), `WheelMode::Zoom` (`InputPreset::Mouse` / `Blueprint`), or `WheelMode::Pan` (`InputPreset::Trackpad`).
- **Separate activity queries & lifecycle controls**: Query `is_camera_active()` (active camera motion), `is_viewport_settling()` (pending settle wake after motion stops; a divider resize alone keeps `viewport_motion_kind()` idle), `is_layout_transition_active()`, and `is_drag_preview_animating()` separately. Call `settle_animations()` before deterministic captures and `cancel_active_gesture()` when abandoning a drag.
- **Narrow-pane framing, truthful reveals & lost-viewport recovery**: Pass `transition = None` on the initial layout frame so the canvas opens settled, and `Some(ViewportTransition::SPRING)` for user-triggered fits. `RevealOutcome::Unchanged` / `Revealed` indicate `0 px` clip; `RevealOutcome::Partial` indicates visible-with-clip (`outcome.is_visible() == true`); `RevealOutcome::Blocked` is strictly `0 px` visible; `plan.is_constrained()` flags `ViewportConstraints` clamping. Poll zero-alloc `is_content_offscreen()` to reveal a `"Back to content"` pill wired to `back_to_content(...)`.

```rust
use jellyflow::{
    CanvasEffects, CanvasEngine, FocusOptions, GraphSource, NodeId, PanInertia,
    ViewportAnchor, ViewportTransition,
};

fn configure_motion(engine: &mut CanvasEngine, host_reduce: bool) -> CanvasEffects {
    let mut motion = engine.profile().motion;
    motion.pan_inertia = Some(PanInertia::default().with_launch_speed(240.0).with_stop_speed(12.0));
    let mut effects = engine.set_motion_profile_with_effects(motion);
    effects.merge(engine.set_host_reduce_motion_with_effects(host_reduce));
    effects
}

fn frame_branch<S: GraphSource + ?Sized>(
    engine: &mut CanvasEngine,
    source: &S,
    root: NodeId,
    show_children: bool,
) -> CanvasEffects {
    let transition = Some(ViewportTransition::SPRING);
    if show_children {
        return engine.fit_subtree(source, root, Some(1), None, transition);
    }
    let options = FocusOptions::default()
        .with_viewport_anchor(ViewportAnchor::new(0.25, 0.5))
        .with_select(true)
        .with_transition(transition);
    engine.focus_node_with(source, root, options)
}
```

- **Exit ghosts**: Paint `FramePlan::exiting_nodes`, `exiting_edges` and `exiting_trunks` as non-interactive vector shells. Core materializes exit snapshots lazily by version and reprojects world geometry during camera movement without invoking the host `NodeRenderer` on deleted IDs.

---

## 3. Custom Renderers, Shared `paint`/`stroke` Primitives & SWR Raster Caching

The native adapters and SVG exporter share geometry in core. Import these primitives from `jellyflow` or their owning modules. The frame loop above illustrates ordinary edge shafts. For shared paths, resolve stems through `TrunkStyleAccumulator::finish_stem` before calling `join_leg` on each member.

| Module (and crate root) | Shared Primitives | Purpose |
| --- | --- | --- |
| `jellyflow::paint` | `resolve_edge_ink` (`ResolvedEdgeInk<C>`, `EdgeInkPalette<C>`, `EdgeInkInput<C>`), `RibbonMeshBuilder` (supports optional per-point half-width for variable-width ink and `cap_fringe_px`), `GradientBandBuilder`, `EdgeLabelPass` / `EdgeLabelPassScratch`, `InteractionOverlayScene`, `DropPreviewScene`, `DropPreviewLabels`, `build_vignette_trapezoids` (`VignetteTrapezoid`), `walk_even_odd_scanlines`, plus generic style types (`CanvasChromeStyle`, `EdgeStyle<C>`, `EdgeHalo<C>`, `EdgeStyleTarget<'_>`, `MiniMapStyle<C>`, `MiniMapShadow<C>`, `MiniMapNodeStyle<C>`) | Backend-agnostic edge ink resolution, ribbon/gradient tessellation, 2-phase label layout + knockouts, drop/interaction overlay scenes, vignette & even-odd polygon scanlines, and unified style configs |
| `jellyflow::stroke` | `prepare_edge_stroke_into` & `FramePlan::prepare_edge_stroke_into` (`PreparedEdgeStroke`, `EdgeStrokePrepareOptions`, `StrokeWalkScratch`), `ScreenCubic` (cusp-split subdivision), `flatten_edge_path_to_screen_into`, `for_each_shaft_segment`, `resolve_crossing_arc_gaps_into`, `halo_total_extra_width_px`, `halo_per_side_spread_px`, `resolve_marker_stroke_width` | Zero-alloc edge flattening, crossing gaps, label knockout intervals, unified halo widths, and marker stroke caps |
| `jellyflow::routing` | `resolve_marker_shape` (`MarkerShape`), `resolve_edge_marker_poses`, `sample_polyline_marker_pose_with_tangent`, `MarkerMetrics` | Analytic endpoint tangents, corner-safe chords, and canonical marker polygons shared with zoom=1 SVG export |
| `jellyflow::grid` | `BackgroundPattern::sanitized()`, `CanvasBackground<C>`, `BackgroundVignette<C>`, `compute_grid_octaves`, `grid_axis_ticks` | Safe finite grid pattern spacing/opacity clamping and adaptive octave grids |
| `jellyflow::scene` | `FramePlan::place_offscreen_indicators_into`, `FramePlan::edge_plan` (`EdgePathView`), `FrameHits` | Zero-alloc offscreen indicator placement, borrowed flat edge geometry, and atomic hit publication |

### SWR Raster Caching (`RasterSlot` / `CachedRasterSlot` / `SwrRasterCache`) & Ink Seams

Keep heavy rasterized card payloads (PDF pages, math/diagram bitmaps, thumbnails) responsive across smooth zoom springs by freezing new raster jobs while `engine.is_raster_frozen()` (`is_zooming() || is_camera_active()`) and rendering crisp DPI bitmaps once `ViewportSettled` fires:

```rust
use jellyflow::{CanvasEngine, RasterSlot};

fn request_card_raster<'a>(
    engine: &CanvasEngine,
    slot: &'a mut RasterSlot<&'static str, String>,
    content_rev: u64,
    scale_factor: f32,
    schedule: impl FnOnce(jellyflow::RasterRequest<&'static str>),
) -> Option<&'a str> {
    // Serves exact hits, or falls back to stale textures without scheduling while frozen.
    slot.request(
        "card",
        content_rev,
        engine.viewport().zoom,
        scale_factor,
        engine.is_raster_frozen(),
        schedule,
    )
    .map(String::as_str)
}
```

- **GPUI / GPUI Kit**: Use `slot.for_canvas(key, content_rev, canvas, scale_factor, render)` on a `CachedRasterSlot<K, V>`. It returns `Option<Arc<V>>` with `RenderImage` as the default value type. It reads `canvas.viewport().zoom` and `canvas.is_raster_frozen()`, deduplicates `in_flight` jobs, and invalidates canceled generations via `cancel()` so stale retries never clobber fresh commits.
- **Low-level `SwrRasterCache::peek` vs. `lookup(..., allow_stale)`**: Use `cache.peek(&key, content_rev, scale)` while zoom-frozen so warm entries are never evicted and no new jobs are minted; call `cache.lookup(key, content_rev, scale, allow_stale)` / `lookup_or_schedule(..., allow_stale)` when settled (`allow_stale = true` returns `SwrLookup::StaleFallback` alongside a fresh generation token while scheduling the new bucket).
- **Ink / pen & minimap overlays**: Forward stylus pressure via `PointerSample::pressure` (`Some(p)`) into `ToolMode::Custom` (`CustomPointerEvent::pressure`), triangulate variable-width strokes with `RibbonMeshBuilder`, expand camera/minimap bounds with `set_extra_content_bounds(Some(bounds))`, and mirror world-space ink or timeline backdrops inside the minimap with `with_minimap_overlay_painter` (`MiniMapPaintContext`, symmetric in both GPUI and `egui`).

### Edges, Curve Shaping, Markers, Crossings & Headless SVG Export

- **Hairpin-free links & 1:1 curve bending**: Keep default `NodeConnectAnchorMode::AutoByKind` (`Floating(NearestSide)` for `EdgeKind::Reference`, pinned side for `Flow`/`Structural`). `Bezier`, `Arc`, `Orthogonal`, and `SmoothStep` carry `center: Option<CanvasPoint>` and expose `BendHandleItem` when selected (`show_bend_handles = true`, double-click resets `center` to `None`). Guard bend handles with `policy.default_bendable = false` (or `edge.with_bendable(Some(false))`) if your store only persists `Polyline` waypoints. Prefer route constructors (`EdgeRoute::bezier_with_curvature`, `arc`, `reference_link`, `shader_noodle`, `shader_taut`, `workflow_smooth_step`) over raw struct literals.
- **Analytic markers & zero extra backoff**: `MarkerMetrics` insets `Circle`, `CircleOpen`, and `Bar` outside card borders and aligns `Bar` at `0.00°` to analytic endpoint tangents (stopping chord walks before sharp `> 45°` corners). Do not stack manual `with_endpoint_backoff` on standard cards; markerless port wires automatically skip backoff. On steep `Arc` jumps, target `Top`/`Bottom` or keep arrival angles `< 55°`.
- **Dense graphs** — Tune `profile.scene.parallel_edge_spacing` for parallel wires. Opt into `SideAnchorFanOutPolicy::balanced()`, `EdgeCrossingPolicy::subtle()` and `OffscreenIndicatorPolicy::standard()` independently. `CrossingBudgetPolicy` bounds crossing work and picking retains the continuous wire.
- **Multi-labels, knockouts, hulls & world layers**: Attach extra labels via `Edge::extra_labels` + `EdgeLabelPlacement::along_path`, enable `style.with_label_knockout(padding_px)`, drag labels along paths anchored to the published obstacle-avoided `FrameHits` visual center, wrap organic clusters with `HullOptions` (`RoundedHull`), and paint world layers via `CanvasPaintLayer::{BehindBackdrop, AboveBackdrop, AboveForeground}`. Keep `style.with_animated(true)` opt-in so idle frames require zero ticks.
- **Headless SVG export**: Use `export_svg` or `export_svg_with` (`SvgExportOptions::dark()`, `with_lang`, `with_direction`, `with_scope(SvgExportScope::{AllVisible, Selection, CanvasRect, Viewport})`, `SvgExportCallbacks` with `SvgTextMeasurer`, `SvgNodeOverride`, `SvgEdgeStyle`, `backdrop_svg`, `foreground_svg`). Custom node bodies replace default `<text>` labels unless opted back in via `SvgNodeOverride::with_default_label(...)` or `with_custom_node_labels(true)`. Use `export_svg_with_fonts` in `egui` or `export_svg_in_window` in GPUI for native font metrics.

---

## 4. Projected Views, Layout Solvers & Mindmaps

### Read-Only Projected Views (`ProjectedView`) & Stamped Layout Application

Choose a coordinate policy per pane. `PersistentDocument` stores gesture coordinates in the document. `ProjectedNodesOnly` protects projected positions, scope roots and container frames while freeform siblings remain movable, nudgeable and resizable. A mixed drag persists only free nodes. Group resize requires every selected node to have editable coordinates. Use `CanvasView::locks_node_coordinates` for coordinate writes and `can_drag_node` / `can_resize_node` for affordances. A protected card can still participate in a semantic drag when `DropPolicy::allows_internal_drop()` is true or a custom region exists. A blank release returns it to its resting position.

When a pane renders a read-only projected tree or outline over shared freeform cards, set `LayoutCoordinatePolicy::ProjectedView` (or start from `CanvasProfile::projected_mindmap()` / `CanvasProfile::projected_outline()`). Node drags emit semantic reparent/reorder intents without persisting `GraphChange::MoveNodes`, while scope-layered positions, pane-local container overrides, derived routes, and transient projected hulls live directly inside `CanvasView` (resetting on document switch, cloning with the pane, and dropping automatically with `CanvasEngine`).

```rust
use jellyflow::{CanvasEffects, CanvasEngine, GraphSource, NodeId};
use jellyflow_layout::{
    LayoutError, LayoutGeometry, LayoutRequest, LayoutScratch, PatchMode, TreeMode,
    ViewLayoutScope, layout_stamped_with_scratch,
};

fn refresh_projected_pane<S: GraphSource + ?Sized>(
    source: &S,
    engine: &mut CanvasEngine,
    root: NodeId,
    scratch: &mut LayoutScratch,
) -> Result<CanvasEffects, LayoutError> {
    engine.sync(source);
    let geometry = LayoutGeometry::from_view(source, engine.view());
    let request = LayoutRequest::tree(TreeMode::Right).with_geometry(geometry);
    let stamped = layout_stamped_with_scratch(source, &request, Some(engine), scratch)?;
    stamped.try_apply_view_patch(
        engine,
        source,
        ViewLayoutScope { root },
        PatchMode::ReplaceScope,
        true,
    )
}
```

- **Background worker solves**: Capture `DocumentStamp::of(source)`, `pane.view().revisions().geometry`, `pane.pane_id()`, and `LayoutGeometry::from_view(source, pane.view())` alongside an immutable source snapshot. Wrap the result with `StampedLayoutResult::new(result, stamp, Some(generation), Some(pane_id), geometry)` and install via `try_apply_view_patch` (projected) or `apply_stamped_layout_to_engine(engine, target, stamped, animate)` (persistent; returns `LayoutApplyReport` with `RouteInstallationStatus`; accepts `PreparedLayoutApply` for custom pre-flight checks). Recompute on `Err(LayoutError::StaleView)`. On smooth-curve graphs (such as shader noodles or curved reference graphs), pass `.with_edge_routes(false)` on `LayoutRequest` (or `LayoutApplyOptions::geometry()`) so solver polyline routes do not override authored bezier/arc curves. For edge-only solves, use `StampedEdgeRouteResult::try_install_routes`.
- **Persistent mindmap commits**: Call `jellyflow_mindmap::apply_mindmap_plan_to_engine(engine, target, &plan, animate)` to commit a `MindmapPlan`, sync locally via `sync_local_receipt_selecting`, compensate world shift, animate, and return `MindmapCommitReport` (including `CanvasEffects`) in one call. Note that `plan.edit_target` automatically enters inline edit (`engine.begin_edit(id)`); set `plan.edit_target = None` beforehand when the host wants to suppress automatic editing (for example `WrapSelection`, `AddSummary`, or batch collectors). Custom `MindmapCommitTarget` implementations can pre-validate document stamps via `plan.validate_for(self)` without cloning `plan.changes`.
- **Adapter seams for atomic commits**: Run `apply_stamped_layout_to_engine` and `apply_mindmap_plan_to_engine` through `FlowCanvas::with_engine_and_source_mut` (GPUI / `gpui-kit`) or `FlowCanvasState::with_engine_effects` (egui). Return `(result, effects)` from the closure so the adapter can publish receipts, selection and focus events, reconcile the minimap and schedule animation.

### Derived Routes, Container Folding, Timelines & Matrices

- **View-owned derived corridors**: Keep semantic routes (`EdgeRoute::smooth_step()` / `bezier()`) in the document, apply node geometry with `LayoutApplyOptions::geometry()`, and install solver corridors as `DerivedEdgeRoute`s (`engine.set_derived_edge_routes(&store, result.to_derived_edge_routes(14.0))`). Moving or resizing an endpoint drops stale wall-pinned corridors back to live semantic routing automatically.
- **Container folding & view filters**: Toggle persistent folds via `GraphChange::SetContainerCollapsed` or view-local folds via `set_view_container_collapsed_with_animation` / `set_collapsed_container_size`. Folded containers anchor headers at the expanded top-left corner, proxy cross-container edges (match `EdgeStyleTarget::Edge { item, role }` and read `item.proxied`), and propagate moves atomically to hidden members. Use `set_view_hidden_nodes`, `set_view_collapsed_to_depth`, `expand_all_view_folds`, and `clear_view_fold_overrides` for non-destructive view filtering.
- **Swimlane Timelines & 2D Matrices**: Read `LayoutResult::timeline` (`TimelineGeometry::{lanes, tick_spans, coord_for_time, time_for_coord, divider_before_time}`) for strictly monotonic tick-start bijections (bind expanded containers via `TimelineLane::default().with_container(id)`). Read `LayoutResult::matrix` (`MatrixGeometry::{bounds, row_dividers, col_dividers, cell_at_point, nearest_cell}`) for comparison matrices and 2×2 quadrants, and call `set_extra_content_bounds(Some(geom.bounds))`. Prefer fallible `try_to_view_positions` / `try_into_changes` on untrusted or extreme coordinates.

### Mindmap Modes, Themes & Four Atomic Operations (`jellyflow-mindmap`)

Keep `profile.drop.orientation` synchronized with the active layout mode (`engine.set_branch_layout_mode(mode)` or `policy.sync_profile(&mut profile)`):

| `BranchLayoutMode` | Growth & Connector Geometry | Underlines Supported? |
| --- | --- | --- |
| `Bilateral` / `Right` / `Left` | Horizontal Mindmap S-curves or shared `ForkSpine` / `OrganicTrunk` trunks | Yes (`BottomUnderline`) |
| `TopDown` / `BottomUp` | Vertical org-chart curves or vertical `ForkSpine` trunks | No (degrades to `Borderless`) |
| `IndentOutline` | Rounded L-shaped vertical tree rail inside the indent gutter (zero text crossing) | Yes (continues along child bottom) |
| `Radial` (whole layout) | 360° `Floating(RectIntersection)` radial curves; suppresses underlines and `ForkSpine` brackets | No (degrades to `Borderless`) |

- Within a tree, nested `Radial` nodes inherit the effective tree direction. `AvoidBranchAxes` uses actual connector sides, including the outline rail. Derived selection follows `GraphPolicy::default_selectable` even for `SelectAll`.
- Use `MindmapPolicy::layout` (`MindmapLayout`, with `MindmapRadialOptions` for radial spacing owned solely by `MindmapPolicy.spacing`) and `MindmapPolicy::reflow` (`ReflowPolicy::{KeepRoot, KeepEditedNode, LocalSlackFirst}`). Destructure `let (style, _) = theme.resolve_node_style_in_layout(source, &mut cache, node_id, Some(policy.layout.branch_layout_mode()))` and pass the style to [`theme.resolve_fallback_underline`](#size-cards-and-place-underlines-before-native-measurement) to respect the active layout and structural stroke ownership.
- **Multi-window tight-tree reflow**: Opt in to `ReflowPolicy::LocalSlackFirst` to absorb card growth in local sibling slack; inspect `plan.reflow_impact.max_displacement_screen_px(zoom)` and call `compensate_world_shift` across sibling windows when needed.

Never hand-roll two-pass fold or snapshot glue—use the four atomic `jellyflow-mindmap` operations:

1. **Fold / unfold (`toggle_fold_compacted`)**: `toggle_fold_compacted(&store, &mut engine, &policy, &mut scratch, node, CompactionOptions::new(true).with_preserve_measured_roots(true))?` solves final compacted targets once and spawns revealed children straight from the parent anchor without fighting pre-compaction springs.
2. **Animated layout / theme / undo transitions (`sync_and_animate_from_snapshot`)**: Capture `let before = engine.capture_layout_rect_snapshot(&store);`, apply edits, `engine.sync(&store)`, then call `sync_and_animate_from_snapshot(&store, &mut engine, &policy, &mut scratch, &before, preserve_measured_roots)?`.
3. **Transient outline / search hover preview (`begin_peek_reveal_compacted` & `end_peek_reveal_compacted`)**: Guard against active drag/text selection on hover enter, and always call `end_peek_reveal_compacted(...)` when hover returns to `None`.
4. **Committed reveal & `Esc` return stack**: Pair `reveal_node_compacted_with_options` with generic `jellyflow::RevealReturnStack<T>` (`push(restore, payload)`) and `jellyflow_mindmap::pop_reveal_return_compacted`.

---

<a id="localize-accesskit-cjk-cards-and-svg"></a>

## 5. Interaction, Tactile Craft, Keymaps & Adapter Recipes (`egui` & `GPUI` / `gpui-kit`)

### Tactile Handles, Click-to-Create Wires, Drop Zones & Customizable Keymaps

```rust
use jellyflow::{
    CanvasChromeStyle, CanvasEngine, CanvasKeyAction, CanvasProfile, ConnectHandleGlyph,
    ConnectHandleVisualStyle, ConnectTriggerMode, KeyBinding, KeyChord, KeymapMode,
    KeymapOverrides, LogicalKey, NodeBodyConnectModifier, ResizeHandleStyle,
};

fn configure_ergonomics() -> (CanvasEngine, CanvasChromeStyle) {
    let mut profile = CanvasProfile::spatial_hypertext();
    // 4 visible corner dots + invisible +-4 px edge hit bands (default in v0.18).
    profile.scene.resize_handle_style = ResizeHandleStyle::CornersWithEdgeHit;
    // Short click emits CanvasEvent::ConnectHandleClicked; drag wires normally.
    profile.connection.node_handle_trigger = ConnectTriggerMode::ClickEmitOrDrag;
    // Optional zero-handle drag-connect directly from any card body (non-conflicting Alt+Shift).
    profile.connection.node_body_connect_modifier = NodeBodyConnectModifier::AltShift;

    let mut engine = CanvasEngine::new(profile);
    // Portable Ctrl+K (Win/Linux) / Cmd+K (macOS) via KeyChord::secondary without breaking Copy on CanvasProfile.
    let overrides = KeymapOverrides::new()
        .with_mode(KeymapMode::Default) // or KeymapMode::HostOnly to delegate all chords
        .with_bind(
            KeyChord::secondary(LogicalKey::Char('k')),
            KeyBinding::Action(CanvasKeyAction::ToggleCollapse),
        );
    engine.set_keymap_overrides(overrides);

    let chrome = CanvasChromeStyle::gpui_defaults()
        .with_connect_handle_visual_style(ConnectHandleVisualStyle::Progressive)
        .with_connect_handle_hover_glyph(ConnectHandleGlyph::DirectionalArrow);
    (engine, chrome)
}
```

- **Decoupled resize, calm progressive handles & zero-handle connection**: `ResizeHandleStyle::CornersWithEdgeHit` (default; `EdgeHitOnly` and `EightHandles` remain selectable) separates corner resize visuals from cardinal connect dots while exposing invisible `±4 px` edge hit bands (supporting `Shift` uniform diagonal resize, `Alt` centered resize, and double-click auto-fit reset). `CanvasProfile::spatial_hypertext()` and `mindmap()` default to `NodeConnectHandleVisibility::NearestSideOnHover` with calm translucent hollow resting dots under `ConnectHandleVisualStyle::Progressive` that bloom into solid accent `+` / directional-arrow handles only on direct hover (`ConnectHandleGlyph::{Plus, DirectionalArrow, None}`, `NodeConnectHandleRolePolicy`, `set_show_node_connect_handles`, `set_node_connect_handle_visibility`). Hosts that prefer zero external handle chrome (`show_node_connect_handles = false`) can launch click-armed elastic wires directly from floating toolbars, context menus, or shortcuts via `begin_connect_from_node(source, node, side)` / `begin_connect_from_port(source, port)` in core and egui (GPUI takes `node, side, window, cx` or `port, window, cx`) and optionally enable card-body drag-wiring via `NodeBodyConnectModifier::{AltShift, Alt, Secondary}` (`set_node_body_connect_modifier`). All handles and offscreen indicators cull automatically against `occluders`, the minimap rect, LOD, and `< 72 px` small-card retreat thresholds (`small_card_retreat_extent_px`).
- **Blank-canvas wire drops, custom drop regions & mixed-anchor splices**: Inspect `wire_drop.reconnecting_edge: Option<(EdgeId, EdgeEndpoint)>` to distinguish reconnecting an existing edge endpoint (`Some((edge, endpoint))` — cancel, disconnect, or reconnect to a spawned node) from a brand-new wire (`None`), then pass a `WireDrop` to `plan_wire_drop_creation(source, view, &wire_drop, WireDropPlanOptions::default())` for collision-free `WireDropPlan` node placement and connection. Register host drop zones as `CustomDropRegion`s to receive `DropIntent::CustomRegion { region, anchor }` inside `DropHandler` (which receives `(target, view: &CanvasView, request)` — return `DropCommitOutcome::Unhandled` *only* to allow fallback). For mixed-anchor (node-side, floating, or port) wire splicing, reuse `resolve_splice_anchors` / `commit_resolved_splice_drop` / `verify_splice_commit`.
- **Customizable keymaps & direct semantic dispatch**: `KeymapOverrides` (`KeyChord::secondary(...)` / `ModifiersState::SECONDARY`, serde-ready for JSON/TOML, `KeymapMode::{Default, HostOnly}`) lives on `CanvasEngine` so `CanvasProfile` stays `Copy`. Dispatch semantic bindings directly via `CanvasInput::KeyBinding` / `dispatch_key_binding`, or attach dynamic resolvers via `with_key_resolver` on **both** `jellyflow-gpui`/`jellyflow-gpui-kit` and `jellyflow-egui` (or `engine.dispatch_with_key_resolver`).
- **Keyboard navigation, modal fences & minimap overrides**: Choose `ArrowKeyMode::{BranchOrSpatial, SpatialOnly, NudgeSelection}`, `NavigateUpstream`/`NavigateDownstream` (`Alt+Up`/`Alt+Down`), `CycleLineagePeer` (`[`/`]`), `auto_reveal_keyboard_selection`, and `keyboard_focus_visible()`. Fence inline editors with `set_external_text_editing(true)`, delegate global Undo/Redo/Clipboard with `HostShortcutPolicy::EmitEvent`, check `engine.has_active_modal_state()` before closing sidebars on `Esc`, toggle engine minimap visibility cleanly with `hide_minimap_override()` / `clear_minimap_override()`, and prefer non-destructive setters (`set_safe_insets`, `set_input_bindings`, `set_input_preset`, `set_branch_layout_mode`, `set_grid_snap`, `set_alignment_snap`, `set_show_bend_handles`) over replacing `CanvasProfile`.
- **Safe-area popovers, selection queries & deterministic ports**: Anchor popovers via `place_popover_in_safe_area` / `place_popover_for_node` / `place_popover_at_point` / `clamp_overlay_pos`, map hit targets back to cards with `.owner_node(&store)`, highlight primary + secondary search matches with `EmphasisMode::custom_with_primary`, order ports by explicit `slot: u16` (never `PortId` UUID order), and read `ctx.port_compatibility(port_id)` during wire drags.

### Camera motion during editing gestures

Keep forwarding wheel, pinch, modifier changes and Space key-up while the canvas owns a gesture. The engine reprojects the last pointer on camera changes, including smooth zoom ticks. Pending clicks still require pointer travel. Holding Space temporarily replaces edge auto-pan with direct pan. Releasing the pointer first completes the gesture. Send `PointerCancel` or `FocusLost` when capture ends unexpectedly.

Use `tick_with_handlers` with your connection validator, or dispatch `CanvasInput::Tick` to the command target, when preview decisions depend on application rules. Plain `tick` takes a read-only `GraphSource` and uses its `validate_connection_preview` hook after structural checks. `GraphStore` forwards this to its custom validator. GPUI and egui forward the command target validator. Use `dispatch_into` and `tick_into` to reuse event buffers.

```rust
use jellyflow::{CanvasEngine, CanvasProfile, MarqueeSelectionMode, ZoomDetent};

fn editing_camera() -> CanvasEngine {
    let mut profile = CanvasProfile::workflow();
    profile.camera = profile.camera.with_zoom_detent(Some(ZoomDetent::hundred_percent()));
    profile.motion = profile.motion.with_overscroll_resistance(0.55);
    let mut engine = CanvasEngine::new(profile);
    engine.set_marquee_selection_mode(MarqueeSelectionMode::Directional);
    engine.set_marquee_select_edges(false);
    engine
}
```

The zoom stop catches crossings and entry into a ±3.5% band around 100%. Continue in one direction for 0.08 log-zoom units to leave the stop. Programmatic camera commands bypass it. Overscroll requires finite camera bounds. Send a final `GesturePhase::End` or `Cancel` even with zero wheel delta. Reduced motion returns to the wall immediately. Both effects are opt-in.

By default a marquee intersects nodes and includes edges and branches. Directional selection requires containment from left to right and intersects from right to left. A custom renderer can read `marquee_contains_mode` to distinguish these cases. Shift adds to the selection captured on press and Ctrl/Cmd toggles against it. Both shortcuts work for lasso too.

Idle hover clears during camera motion. Use `set_suppress_hover_during_camera_motion(false)` for continuous hover. Active wires keep snapping in either mode. For custom chrome, interpolate resize, group resize, bend and reconnect radii using each item's `hover_progress`, with full scale on press. Keep hit geometry fixed. `EguiCanvas` (also exported as `FlowCanvasState`) and GPUI `FlowCanvas` expose matching `with_*` builders and live setters for the zoom stop, hover suppression and both marquee options.

### Localize AccessKit, CJK Cards & SVG

Both adapters accept a closure, a formatter struct or a shared `Rc<dyn CanvasA11yFormatter>` through `with_a11y_formatter`. A closure can return `None` for any element to use `default_a11y_label`. For full localization, implement `CanvasA11yFormatter::format(&self, element: CanvasA11yElement<'_>) -> String` and handle future variants with a wildcard. Unnamed cards and connection endpoints pass `None`. The egui port formatter receives the original optional label and the handle side separately. The default formatter supplies English side names. Use `Connection { structural, .. }` to distinguish branches from authored edges. Clear a custom formatter with `set_a11y_formatter(None)` in egui or `set_a11y_formatter(None, cx)` in GPUI.

Both adapters offer `CanvasTheme::high_contrast_light()` and `CanvasTheme::high_contrast_dark()` for WCAG AAA text contrast. Select the locale's static `child` and `detach` strings for `DropPreviewLabels` before building the owned `CanvasAppearance`. Borrow the appearance during rendering.

```rust
use jellyflow::{AxisSize, CanvasA11yElement, NodeSizing};
use jellyflow_egui::{CanvasAppearance, DropPreviewLabels, FlowCanvasState};

fn reading_pane() -> (FlowCanvasState, NodeSizing) {
    let appearance = CanvasAppearance::default()
        .with_comfortable_hit_targets()
        .with_lock_simplified_lod_size(true)
        .with_drop_preview_labels(DropPreviewLabels { child: "Add child", detach: "Detach" });
    let state = FlowCanvasState::default()
        .with_appearance(appearance)
        .with_a11y_formatter(|element: CanvasA11yElement<'_>| match element {
            CanvasA11yElement::MiniMap { total_nodes, zoom, .. } =>
                Some(format!("Overview, {total_nodes} nodes, {:.0}% zoom", zoom * 100.0)),
            _ => None,
        });
    let mut sizing = NodeSizing::auto();
    sizing.width = AxisSize::range(Some(180.0), Some(320.0));
    (state, sizing)
}
```

- Apply `AxisSize::range(...)` on full-detail cards and install fonts covering document languages so `egui` wraps CJK text within bounded widths before measuring height. Keep `lock_simplified_lod_size` enabled and call `skip_port_measurement()` when a placeholder omits ports.
- The minimap exposes `Role::Group` (GPUI exposes `minimap_focus_handle()`). Use stored `node.locked` for accessible lock state and `can_drag` / `can_resize` for interactive affordances. In GPUI, use `node_renderer_mut` and call `ctx.set_accessible_label(title)` on each mount.
- For localized headless SVG export, supply `SvgExportOptions::default().with_lang(...).with_direction(...)` and `SvgExportCallbacks::new().with_measure_text(measure)` using the same font metrics as your card renderer.

### A. `jellyflow-egui` Recipe (Native Desktop & WebAssembly)

```rust
use jellyflow::{CanvasPalette, CanvasProfile, EdgeEmphasisMode, GraphStore, MiniMapPlacement,
                SemanticPalette};
use jellyflow_egui::{CanvasAppearance, CanvasTheme, EdgeStyle, EdgeStyleTarget,
    FlowCanvasCallbacks, FlowCanvasState, MiniMapNodeStyle, MiniMapNodeTarget, NodeRenderContext};

// Keep the state across frames.
fn create_canvas() -> FlowCanvasState {
    let mut profile = CanvasProfile::mindmap();
    profile.scene.minimap.placement = MiniMapPlacement::BottomRight;
    let palette = CanvasPalette::from_semantic(SemanticPalette::light());
    let theme = CanvasTheme::from_palette(&palette);
    let appearance = CanvasAppearance::default()
        .with_comfortable_hit_targets()
        .with_edge_emphasis(EdgeEmphasisMode::Default)
        .with_default_edge_labels(true)
        .with_minimap_style(theme.minimap_style())
        .with_theme(theme);
    FlowCanvasState::new(profile).with_context_menu(true).with_appearance(appearance)
}

fn show_canvas(ui: &mut egui::Ui, canvas: &mut FlowCanvasState, store: &mut GraphStore) {
    let accent = canvas.appearance.theme.edges.reference;
    let mut draw = |ui: &mut egui::Ui, _: &GraphStore, nc: &mut NodeRenderContext<'_>| {
        let (rect, _) = ui.allocate_exact_size(nc.rect.size(), egui::Sense::hover());
        if nc.item.shows_full_detail() {
            let button = ui.put(rect.shrink(4.), egui::Button::new("Details"))
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            nc.nodrag_response(&button);
        }
    };
    let mut style = |_: &GraphStore, target: EdgeStyleTarget<'_>| match target {
        EdgeStyleTarget::Edge { item, .. } if item.proxied => EdgeStyle::new().with_dash(6., 4.),
        _ => EdgeStyle::new(),
    };
    let mut mini = |_: &GraphStore, target: MiniMapNodeTarget| {
        let fill = if target.is_container { accent.gamma_multiply(0.18) } else { accent };
        MiniMapNodeStyle::new().with_fill(fill)
    };
    let mut cb = FlowCanvasCallbacks::new(&mut draw).with_edge_style_resolver(&mut style);
    cb.minimap_style = Some(&mut mini);
    let _response = canvas.show(ui, store, &mut cb);
    // Handle the response and any host commands before this final synchronization.
    canvas.sync_host_mutations(ui.ctx(), store, "Sync host canvas mutations");
}
```

#### `jellyflow-egui` Checklist
- **Always call `canvas.sync_host_mutations(ctx, &store, reason)`** after handling `FlowCanvasResponse`, overlays, context menus, or HUD scrubbers (checks `(viewport_id, frame_nr, pass_nr)`, falls back to `request_repaint()` if discard is declined, and pauses motion repaints while unfocused). Call `canvas.request_resync_discard(ctx, reason)` after payload-only edits on unversioned (`revisions() == None`) sources.
- **Use `jellyflow_egui::ime_state(ctx)`** instead of scanning `i.raw.events` by hand.
- **Render hover captions outside labels via `egui::Tooltip::always_open(...)`**: `ScreenOverlay` child `Ui`s clip tightly to `ctx.rect`.
- **Use `canvas.fit_content_avoiding_minimap(&store, padding, Some(ViewportTransition::SPRING))`** (or `fit_content_avoiding_panel`, `fit_nodes`, `fit_selection`, `apply_layout_animated`), focus/edit helpers (`canvas_id`, `has_focus`, `request_focus`, `begin_edit`, `end_edit`), and `key_sample_from_event`.
- **Pair `nc.nodrag_response(&resp)` with `.on_hover_cursor(CursorIcon::PointingHand)`**, do not manually scale edge widths by zoom (core applies `zoom.sqrt()` + halos uniformly), and use asymmetric `egui::CornerRadius` on header banners.

### B. `jellyflow-gpui` & `jellyflow-gpui-kit` Recipe (Native Desktop)

- **Official `gpui 0.3`:** Depend on `jellyflow-gpui` (zero `gpui-kit` deps; theme via `CanvasTheme::for_window_appearance`).
- **`gpui-kit 1.1`:** Depend on `jellyflow-gpui-kit` (`gpui-pre` default for official `gpui 0.3`, or `--no-default-features --features gpui-fast` for `gpui-fast 0.1.24`). Adds `NodeRenderContext::selectable_text` and `Root` layer arbitration. Use `CanvasTheme::for_kit_theme(theme)` for a borrowed `gpui_kit::base::Theme`, or `CanvasTheme::for_appearance` when only polarity is available. GPUI defaults to `CanvasTheme::light()` and egui to `CanvasTheme::dark()`.

```rust
use jellyflow::{GraphStore, KeyBindingOverride, SpliceAnchorPolicy, commit_resolved_splice_drop};
use jellyflow_gpui::{CanvasAppearance, FlowCanvas, NodeRenderer, gpui::{Context, Entity}};

fn workflow(
    store: Entity<GraphStore>, renderer: NodeRenderer<GraphStore>,
    cx: &mut Context<FlowCanvas<GraphStore>>,
) -> FlowCanvas<GraphStore> {
    FlowCanvas::new("my-canvas", store, renderer, cx)
        .with_workflow_preset()
        .with_appearance(CanvasAppearance::default().with_comfortable_hit_targets())
        .with_key_resolver(|_sample| KeyBindingOverride::Inherit)
        .with_drop_handler(|target, _view, request| {
            commit_resolved_splice_drop(
                target, request, SpliceAnchorPolicy::AutoCompatible,
                |_source, _out_port, _in_port| true,
            )
        })
}
```

The example accepts all port type pairs. Supply your compatibility check for typed ports. `commit_resolved_splice_drop` validates the stamped request and resolves the anchors internally. Only `DropCommitOutcome::Unhandled` lets fallback handling proceed. For the built-in splice path, install `with_edge_splice_resolver` directly.

#### `jellyflow-gpui` / `jellyflow-gpui-kit` Checklist
- **Occlude every floating popup, menu, and HUD**: Attach `.occlude()` and `.on_mouse_down_out(...)` so wheel zoom, hover picking, and clicks never bleed through.
- **Subscribe to blur events on inline node editors** so clicking the same node body commits or suspends your `EditSession` immediately.
- **Avoid GPUI rounded-corner bleed**: Use inset pills for thin top stripes (`height < radius`) and `rounded_t(px((radius - 1.0).max(0.0)))` for header bands.
- **Wrap card controls in `ctx.nodrag(...)` and scrollable card bodies in `ctx.nowheel(...)`**, use `ctx.is_port_hovered(pid)` for idle port hover rings, and pair `CachedRasterSlot::for_canvas(...)` (which checks `canvas.is_raster_frozen()`) for rich-media card bitmaps.
- **Split-pane external drags**: Forward the parent container's `.on_modifiers_changed` into `canvas.sync_modifiers(...)` so stationary `Alt` toggles merge/detach previews while a sibling pane holds focus.
- **Focus hoist** changes visibility and returns whether the scope changed. Call `canvas.set_focus_root(root, window, cx)` in GPUI or `set_focus_root(source, root)` in core and egui. Both projected policies preserve pane layouts, container frames, hulls and routes across focus changes. Freeform focus changes clear local compaction offsets. To reframe, run any fold compaction first, then call `canvas.fit_view(padding, transition, window, cx)` or `canvas.fit_content_avoiding_minimap(padding, transition, window, cx)` explicitly.
- **Drop previews** can keep the built-in vector highlight under a host element with `DropPreviewOverlay::augment(element)`. Use `DropPreviewOverlay::replace(element)` when the host draws the entire preview. Both work for internal and external drags.
- **Window-aware helpers**: Use `canvas.set_branch_layout_mode`, `canvas.animate_layout_from_rect_snapshot`, `canvas.spawn_layout_from`, `canvas.set_view_collapsed_with_animation`, `CanvasPaintContext::paint_path_commands`, `key_sample_from_keystroke`, `canvas.with_engine_mut(cx, ...)` (keeps OS `reduce_motion` synced), and `canvas.with_engine_and_source_mut(window, cx, ...)` (publishes receipts, events, and ticks for combined engine + store commits).

---

<a id="v017-host-recipes"></a>
<a id="v016-host-recipes"></a>
<a id="frame-scheduling-editing-and-remote-synchronization"></a>

## 6. Controlled Stores, Split Panes, Remote Sync & Arrangement

The [v0.17 recipes](../crates/jellyflow/tests/core_contracts/best_practices_v017.rs), [v0.16 recipes](../crates/jellyflow/tests/core_contracts/best_practices_v016.rs), and external-host black-box suites ([core](../crates/jellyflow/tests/core_contracts/v017_blackbox_host.rs), [layout](../crates/jellyflow-layout/tests/blackbox_v017.rs), [mindmap](../crates/jellyflow-mindmap/tests/blackbox_v017.rs), [GPUI](../crates/jellyflow-gpui/src/shared/canvas/tests/blackbox_v017.rs), [egui](../crates/jellyflow-egui/tests/adapter_smoke/blackbox_v017.rs), [egui wave2b](../crates/jellyflow-egui/tests/adapter_smoke/wave2b.rs), [GPUI tests](../crates/jellyflow-gpui/src/shared/canvas/tests.rs)) exercise these integration paths.

### Uncontrolled vs. Controlled Storage & Revision Discipline

- **Uncontrolled (`GraphStore<N, E, P>`)**: Owns `Graph<N, E, P>`, atomic `GraphTransaction`s, delta undo/redo with coalescing (`undo_len()`, `redo_len()`, `history_epoch()`), clipboard (`paste_subgraph_at` + `PastePlacement`), and `O(1)` payload updates (`update_node_data[_coalesced]`, `update_edge_data[_coalesced]`). Store edge metadata on `Edge<E>`, never in parallel side-tables, and protect inline text drafts with `EditSession<T>` + `set_editing_node(Some(id))`.
- **Controlled (`GraphSource` + `GraphCommandTarget` + `MindmapCommitTarget`)**: Expose a synchronous snapshot over your SQLite/CRDT store (or wrap with `delegate_graph_source!` / `delegate_graph_command_target!`, or `ReadOnly::new(&source)` for previews). Return a stable `source_id()` and a fresh `instance_id()` per load so panes editing one loading share a `DocumentKey`. Bump **only `content`** on typing for payload-only changes, `geometry` on moves/resizes, and `topology` on structural edits. Stamp batches at planning time with `batch.with_stamp(DocumentStamp::of(source))` (`with_geometry_stamp` / `with_expected_content_rev` for spatial or text-dependent edits) and validate via `batch.validate(self)` (or `validate_preconditions` for authorized remote writes).

```rust
use jellyflow::{
    ApplyOutcome, ChangeBatch, ChangeReceipt, CommitError, ContentDelta, DocumentKey,
    GraphCommandTarget, GraphDelta, GraphRevisions, GraphSource, Node, UndoOutcome,
    delegate_graph_source,
};
use jellyflow_mindmap::{MindmapCommitTarget, MindmapPlan};

type Changes = (GraphRevisions, GraphDelta, ContentDelta);
trait Records: GraphSource {
    fn write(&mut self, batch: &ChangeBatch, new_nodes: Vec<Node<String>>)
        -> Result<Option<Changes>, CommitError>;
    fn replay(&mut self, undo: bool) -> UndoOutcome;
}

struct Document<R>(R);
delegate_graph_source!(impl<R: Records> for Document<R> => |doc| &doc.0;);

impl<R: Records> Document<R> {
    fn commit(&mut self, batch: &ChangeBatch, nodes: Vec<Node<String>>) -> ApplyOutcome {
        if let Err(error) = batch.validate(self) {
            return ApplyOutcome::Rejected(error);
        }
        let key: DocumentKey = self.document_key();
        let Some(base) = self.revisions() else {
            return ApplyOutcome::Rejected(CommitError::Validation("Missing revisions".into()));
        };
        match self.0.write(batch, nodes) {
            Ok(Some((after, delta, content))) => ApplyOutcome::Applied(
                ChangeReceipt::from_transition(key, base, after, delta)
                    .with_content_delta(content),
            ),
            Ok(None) => ApplyOutcome::Noop,
            Err(error) => ApplyOutcome::Rejected(error),
        }
    }
}

impl<R: Records> GraphCommandTarget for Document<R> {
    fn apply_change_batch(&mut self, batch: &ChangeBatch) -> ApplyOutcome {
        self.commit(batch, Vec::new())
    }
    fn undo_outcome(&mut self) -> UndoOutcome { self.0.replay(true) }
    fn redo_outcome(&mut self) -> UndoOutcome { self.0.replay(false) }
}

impl<R: Records> MindmapCommitTarget for Document<R> {
    fn commit_mindmap_plan(&mut self, plan: &MindmapPlan) -> ApplyOutcome {
        let nodes = plan.create_nodes.iter().map(|p| p.into_node(String::new())).collect();
        self.commit(&plan.into_stamped_batch(), nodes)
    }
}
```

- **Payloads, history & clipboard**: Populate `ContentDelta::{nodes, edges, port_nodes}` (or `with_full_resync(true)`). Return `UndoOutcome::Applied` / `Empty` with `skipped_conflicted` and handle `CanvasEvent::UndoConflict`. Override `cut_selection` to stage a `GraphFragment` and publish only after deletion succeeds. Return `PasteOutcome::Committed { receipt, nodes, edges }` when paste also updates existing records (`PasteOutcome::Unhandled` allows native fallback). For external mindmap drops, call `try_plan_external_mindmap_drop` and delegate fallback only on `Ok(None)`.

### Share a Document Across Split Panes

- Keep one `CanvasEngine` / `FlowCanvasState` per pane with a stable `with_id_salt` (`egui`) and call `NodeViewCache::sync_document(source.document_key())` after reloads (GPUI). Share graph clipboard data by `DocumentKey`.
- Configure `TabNavigationPolicy::{CycleNodes, ExitAtBoundary, Host}` and end delayed inline edits safely with `end_edit_with_policy(..., EndEditFocusPolicy::{Preserve, RestoreIfOwned})`.
- Deliver every committed transition in order before refreshing widgets: observe `FlowCanvasEvent::DocumentCommitted` in GPUI and drain `FlowCanvasResponse::committed_receipts` in `egui`. Forward each matching receipt to sibling engines with `sync_remote_receipt` / `sync_remote_receipt_animated` while the source reflects that revision, and process `MeasurementDelta` separately for pane-local reflow.

### Apply Asynchronous SQLite or CRDT Deltas During an Active Drag

Check `is_spatially_synced_with` before reusing spatial indexes. Apply trusted remote deltas outside local history so local undo/redo survives, then forward the receipt to `sync_remote_receipt_animated` before observer refreshes or further input:

```rust
use jellyflow::*;

enum RemoteDelta {
    Move(NodeId, CanvasPoint),
    Batch(ChangeBatch),
}

fn receive(
    store: &mut GraphStore,
    engine: &mut CanvasEngine,
    delta: RemoteDelta,
) -> Result<Option<CanvasEffects>, Box<dyn std::error::Error>> {
    let outcome = match delta {
        RemoteDelta::Move(id, pos) => store.try_remote_transaction_receipt::<StoreError>(|tx| {
            tx.move_nodes([(id, pos)])?;
            Ok(())
        })?,
        RemoteDelta::Batch(batch) => store.apply_remote_batch(&batch),
    };
    match outcome {
        ApplyOutcome::Applied(receipt) => {
            Ok(Some(engine.sync_remote_receipt_animated(store, &receipt)))
        }
        ApplyOutcome::Noop => Ok(None),
        ApplyOutcome::Rejected(error) => Err(error.into()),
        _ => Err("Unknown remote outcome".into()),
    }
}

fn replay(store: &mut GraphStore, engine: &mut CanvasEngine, redo: bool) -> String {
    let outcome = if redo { store.redo_receipt() } else { store.undo_receipt() };
    match outcome {
        UndoOutcome::Applied { skipped_conflicted, .. } => {
            engine.sync(store);
            format!("Replayed one edit, skipped {skipped_conflicted}")
        }
        UndoOutcome::Empty { skipped_conflicted } => {
            format!("No edits left, skipped {skipped_conflicted}")
        }
        UndoOutcome::ReadOnly => "Read-only document".into(),
        _ => "Unknown history outcome".into(),
    }
}
```

- `sync_remote_receipt_animated` advances revision guards on valid active drags and animates eligible peers (use `sync_remote_receipt` for immediate presentation, or adapter wrappers on `FlowCanvasState` / `FlowCanvas`). Guarded replay skips conflicting entries safely and reports `skipped_conflicted` even on `UndoOutcome::Empty`.

### Selection Arrangement & Grouping

Plan from a synchronized view and re-sync after each commit so subsequent planners observe updated bounds and stamps:

```rust
use jellyflow::*;

fn apply_plan(
    store: &mut GraphStore,
    view: &mut CanvasView,
    plan: Option<ChangeBatch>,
) -> Result<(), CommitError> {
    if let Some(batch) = plan {
        if let ApplyOutcome::Rejected(error) = store.apply_change_batch(&batch) {
            return Err(error);
        }
        view.sync_graph(store);
    }
    Ok(())
}

fn arrange(
    store: &mut GraphStore,
    view: &mut CanvasView,
    ids: [NodeId; 3],
) -> Result<Option<NodeId>, Box<dyn std::error::Error>> {
    let policy = store.policy();
    view.sync_graph(store);
    apply_plan(
        store,
        view,
        plan_match_size(store, view, &policy, ids, MatchSizeAxis::Width, MatchSizeTarget::Max),
    )?;
    apply_plan(store, view, plan_align_nodes(store, view, &policy, ids, AlignAxis::Top))?;
    apply_plan(
        store,
        view,
        plan_distribute_nodes(store, view, &policy, ids, DistributeAxis::Horizontal),
    )?;
    Ok(store.group_into_container(view, ids, [12.0; 4], |plan| {
        Node::container_frame("group", plan.bounds, ())
    })?)
}
```

Use `GraphStore::ungroup_container` (or stamped `plan_ungroup_container` for controlled hosts) to promote direct members and remove the frame in one undo step. Forward `Shift` on resize samples so corner, edge, and group resizes maintain a single feasible aspect scale without host clamping distortion.

---

## 7. Common Pitfalls & Migration Guides

### Anti-Patterns

| Don't | Do Instead |
| --- | --- |
| Check `!item.accepts_canonical_measurement()` to hide card bodies or fold buttons | Use `item.shows_full_detail()` for card bodies and `item.accepts_adornments()` for fold buttons/tooltips |
| Call `SwrRasterCache::lookup(...)` while zooming | Use `RasterSlot::request(..., engine.is_raster_frozen(), ...)` (GPUI: `CachedRasterSlot::for_canvas`) or read-only `SwrRasterCache::peek` during zoom freeze |
| Poll `needs_visual_frame()`, `needs_tick()`, and `pending_viewport_settle_wake()` ad hoc or loop `request_repaint()` | Drive repaints and the settle timer from orthogonal `engine.wake_demand() -> CanvasWake`, advancing read-only via `engine.tick(&source, dt)` |
| Call `toggle_view_collapsed` then `sync_fold_compaction` manually (or animated `sync_fold_compaction` before `animate_layout_from_rect_snapshot`) | Call atomic `jellyflow_mindmap::toggle_fold_compacted` / `sync_and_animate_from_snapshot` |
| Forget `end_peek_reveal_compacted` when outline hover returns to `None` | Cancel peek whenever hover leaves all outline rows (and guard peek during drags/text selection) |
| Mutate graph/fold/camera state after `FlowCanvasState::show` without discarding/repainting (`egui`) | End the canvas block with `canvas.sync_host_mutations(ctx, &store, reason)` |
| Hardcode `EdgeAnchor::side(...)` on mindmap cross-links or stack `with_endpoint_backoff` on `Bar`/`CircleOpen` markers | Keep default `NodeConnectAnchorMode::AutoByKind` and `0.0` backoff; core `MarkerMetrics` aligns `Bar` at `0.00°` |
| Switch mindmap layout to `Radial` or `IndentOutline` without updating `profile.drop.orientation` | Call `engine.set_branch_layout_mode(mode)` (or `policy.sync_profile(&mut profile)`) and `theme.resolve_node_style_in_layout(..., Some(policy.layout.branch_layout_mode()))` |
| Re-implement timeline tick width / divider interpolation from raw node positions | Call `TimelineGeometry::{coord_for_time, time_for_coord, divider_before_time}` |
| Paint hover tooltips inside `ScreenOverlay` below `ctx.rect.bottom()` (`egui`) | Render tooltips with `egui::Tooltip::always_open(...)` |
| Render floating GPUI popups without `.occlude()` or `.on_mouse_down_out(...)` | Always attach both `.occlude()` and `.on_mouse_down_out(...)` on canvas overlays |
| Return opaque solid fills for container frames in `minimap_style` | Check `target.is_container` and return translucent tints so interior cards stay visible |

### Migrating from `v0.19` to `v0.20`

Use the [v0.20 recipes](#v020-host-recipes) for replacement calls. Move minimap geometry to `profile.scene.minimap`, combine grid options into `appearance.background`, and borrow the native theme. Consolidate role and edge callbacks into one resolver. Inspect `item.proxied` on edge targets and keep a wildcard for future variants. Use `NodeConnectAnchorMode::Floating(FloatingStrategy::NearestSide)` for explicit nearest-side wiring.

### Migrating from `v0.18` to `v0.19`

| Changed in `v0.19` | Replacement in `v0.19` |
| --- | --- |
| Implicit camera fitting on focus changes in GPUI / GPUI Kit | Call `canvas.set_focus_root(root, window, cx) -> bool` and invoke `fit_view` / `fit_content_avoiding_minimap` explicitly when framing is needed |
| `LayoutCoordinatePolicy` exhaustive `match` | Enum is now `#[non_exhaustive]` with `ProjectedNodesOnly` for mixed projected + freeform panes; add a wildcard arm or handle `ProjectedNodesOnly` |
| Legacy multi-method accessibility formatters | Implement `CanvasA11yFormatter::format(&self, element: CanvasA11yElement<'_>) -> String` or pass a partial-override closure returning `Option<String>` to `with_a11y_formatter` (`default_a11y_label` provides the English fallback; `set_a11y_formatter(None, ...)` resets to default) |
| Customizing drop preview badges via `DropPreviewOverlay::replace(...)` | Prefer `DropPreviewOverlay::augment(element)` to keep Jellyflow's orientation-aware vector sibling/child guides underneath your custom semantic badge |

### Migrating from `v0.17` to `v0.18`

| Changed in `v0.18` | Replacement in `v0.18` |
| --- | --- |
| `DropHandler` / `on_drop_handler` taking `(target, request)` | Now passes `(target, view: &CanvasView, request)` so handlers inspect live view geometry and folds directly; only `DropCommitOutcome::Unhandled` allows fallback |
| Legacy plus-glyph toggle | Configure two-stage progressive hover via `CanvasChromeStyle::with_connect_handle_visual_style(ConnectHandleVisualStyle::{Progressive, AlwaysPlus, DotOnly})` and `with_connect_handle_hover_glyph(ConnectHandleGlyph::{Plus, DirectionalArrow, None})` |
| `SwrRasterCache::lookup` freeze flag | Parameter renamed to `allow_stale: bool`; use read-only `SwrRasterCache::peek` or `RasterSlot::request(..., engine.is_raster_frozen(), ...)` (GPUI: `CachedRasterSlot::for_canvas`) while zoom-frozen |
| 8 always-visible square resize handles colliding with cardinal connect dots | Defaults to `ResizeHandleStyle::CornersWithEdgeHit` (4 visible corners + invisible `±4 px` edge hit bands); select `EightHandles` or `EdgeHitOnly` via `set_resize_handle_style` |
| `CanvasProfile::spatial_hypertext()` showing 4 connect dots on hover/select | Now defaults to `NodeConnectHandleVisibility::NearestSideOnHover` with calm translucent hollow resting `Progressive` dots; restore all 4 sides via `set_node_connect_handle_visibility(NodeConnectHandleVisibility::HoveredOrSelected)` or hide dots completely with `set_show_node_connect_handles(false)` + `begin_connect_from_node` / `NodeBodyConnectModifier` |
| Connect handles always starting a wire drag on click | Configure `profile.connection.node_handle_trigger = ConnectTriggerMode::ClickEmitOrDrag` to emit `CanvasEvent::ConnectHandleClicked` on short clicks and wire on drags |
| Per-frame allocating `begin_frame` / `finish_frame` in custom host loops | Reuse caller-owned `MountPlan` + `FramePlan` via `begin_frame_into` and `finish_frame_measurements_into` (or `finish_frame_into` for `NodeMeasurementRef`), checking `FinishFrameStatus` |
| Polling `needs_visual_frame()`, `needs_tick()`, and `pending_viewport_settle_wake()` separately | Read orthogonal `engine.wake_demand() -> CanvasWake { redraw, motion, settle }`, advance with read-only `engine.tick(&source, dt)`, fold via `CanvasEffects::merge`, and drain with `take_pending_effects()` |
| Direct owned vectors on `EdgePaintItem` and cloned internal chrome on `HitPlan` | Borrow flat paths/gaps via `frame.edge_plan.path(item, view)` (`EdgePathView`) / `crossing_gaps(item)`, and read single-owner chrome via `frame.resize_handles()`, `connect_handles()`, `edge_labels()`, etc. |
| Adapter-duplicated style configs & stroke/ink/grid/overlay builders | Use adapter exports `CanvasBackground`, `EdgeStyle`, `MiniMapStyle`, `CanvasChromeStyle`, `BackgroundPattern` and `DropPreviewLabels`. Obtain minimap and vignette presets from `CanvasTheme::{floating_minimap_dark, floating_minimap_light, minimap_style, subtle_vignette_dark, subtle_vignette_light}` and reuse `jellyflow::{paint, stroke, routing, grid}` primitives |
| Filtering `GraphChange::MoveNodes` manually in read-only projected views | Set `LayoutCoordinatePolicy::ProjectedView` (or `CanvasProfile::projected_mindmap()` / `projected_outline()`) and install solves via `StampedLayoutResult::try_apply_view_patch` or `apply_stamped_layout_to_engine` |
| Platform-specific shortcut tables inside `CanvasProfile` | Configure engine-owned `KeymapOverrides` with portable `KeyChord::secondary(...)` / `ModifiersState::SECONDARY`, `KeymapMode::HostOnly`, `CanvasInput::KeyBinding`, or adapter `with_key_resolver` |
| `jellyflow-gpui-kit` on `gpui-kit 1.0` | Requires `gpui-kit 1.1.0` (official `gpui 0.3` default `gpui-pre`, or `gpui-fast 0.1.24` with `--no-default-features --features gpui-fast`) |

<details>
<summary>Migrating from v0.14 to v0.15</summary>

| Changed in `v0.15` | Replacement in `v0.15` |
| --- | --- |
| Unit variant `EdgeRoute::Polyline` | Struct variant `EdgeRoute::Polyline { border_radius }`; use `EdgeRoute::polyline()` or `EdgeRoute::polyline_rounded(radius)` (zero-radius JSON `{"kind":"polyline"}` stays unchanged) |
| `DropIntent::AttachToEdge { edge, label_slot, position }` | Now includes `progress: f32` (exact arc-length curve projection in `[0.0, 1.0]`); match with `..` or read `progress` directly |
| Raw position maps and rectangle snapshot literals | Returns document-bound `LayoutSnapshot` (`LayoutSnapshot::new(positions, sizes).with_document_key(doc_key)` / read `.positions`); cross-document snapshots are ignored cleanly |
| Earlier mindmap presets showing 4 connect dots on every hovered branch | Defaults to `NodeConnectHandleRolePolicy::AvoidBranchAxes` + `NodeConnectHandleVisibility::NearestSideOnHover`; set `AllNodes` / `HoveredOrSelected` on `profile.connection` to restore legacy 4-dot behavior |
| Persisting Shoal routes with `LayoutApplyOptions::with_edge_routes(true)` + manual corner resampling | Keep semantic `EdgeRoute::smooth_step()` in the document, apply `LayoutApplyOptions::geometry()`, and call `set_derived_edge_routes(&store, result.to_derived_edge_routes(14.0))` |
| Rebuilding full `CanvasProfile` on safe-insets / bindings / snap changes | Call non-destructive setters (`set_safe_insets`, `set_input_bindings`, `set_grid_snap`, `set_alignment_snap`, `set_show_bend_handles`) |
| Manual `fit_view` bounds union for world-space headers/ink | Call `set_extra_content_bounds(Some(rect))` once; `fit_view`, `back_to_content`, `is_content_offscreen`, and minimap honor it natively |
| Adapter-specific wire previews, styles and drag payloads | Unified across GPUI and `egui`: `EdgeStyle::{color, width, speed, opacity, cap}`, `EdgeHalo::with_width`, `EdgeStyleTarget::ConnectionPreview`, `jellyflow::ExternalDragPayload`, `with_minimap_overlay_painter`, `FlowCanvas::toggle_view_collapsed` |
| Explicit viewport size for egui panel fits | Dropped redundant `viewport_size` parameter (`fit_content_avoiding_panel(&store, panel, pad, tr)`); prefer `fit_content_avoiding_minimap(&store, pad, tr)` |
| Using general layout options for radial mindmaps | `MindmapLayout::Radial(MindmapRadialOptions)` (radial gaps come solely from `MindmapPolicy.spacing`) |
| Mindmap-specific reveal history helpers | Generic `jellyflow::RevealReturnStack<T = ()>` (re-exported by `jellyflow-mindmap`) + `jellyflow_mindmap::pop_reveal_return_compacted` |
| Canonical size writebacks firing during active zoom | `SceneSettings::zoom_measurement_policy` defaults to `ZoomMeasurementPolicy::FreezeMeasuredDuringZoom` (opt back in with `ZoomMeasurementPolicy::Live`) |
| `export_svg_with_callbacks` overlaying default `<text>` over custom node SVG | Custom node bodies replace the default `<text>` label automatically; opt back in via `SvgNodeOverride::with_default_label(...)` or `SvgExportOptions::with_custom_node_labels(true)` |

</details>

<details>
<summary>Migrating from v0.13 to v0.14</summary>

| Removed / Changed in `v0.14` | Replacement in `v0.14` |
| --- | --- |
| Separate splice enablement and preset flags | Read/set single-source `profile.drop.edge_drop_mode` (`EdgeDropMode`) or `set_edge_drop_mode(...)` |
| Implicit wheel source overrides | Set `profile.bindings.wheel_mode` to `WheelMode::AUTO` (`InputPreset::Auto`), explicit `WheelMode::Zoom` (`InputPreset::Mouse`), or explicit `WheelMode::Pan` (`InputPreset::Trackpad`) |
| Clipped stationary cards reported as blocked and legacy pan deltas | Check `outcome.is_visible()` (`Unchanged \| Revealed \| Partial`), `plan.is_constrained()`, and `plan.requested_delta_view` |
| Separate defaults and layout strategies on policy and skeleton | Single `policy.layout: MindmapLayout` (`with_layout`, `policy.sync_profile(&mut profile)`) and `theme.layout()` / `theme.skeleton.layout` |
| Separate edit anchor and reflow policies | Single `policy.reflow: ReflowPolicy` (`KeepRoot`, `KeepEditedNode`, `LocalSlackFirst`) via `with_reflow(...)` |
| `TimelineGeometry::coord_for_time` returning card centers | `coord_for_time` / `time_for_coord` interpolate strictly monotonic tick **starts**; read `TimelineTickSpan::{start, end, center(), width()}` for card intervals |
| Raw `EdgeRoute::Bezier { .. }` / `EdgeRoute::Arc { .. }` struct literals | Use constructors (`EdgeRoute::bezier()`, `EdgeRoute::bezier_with_curvature(c)`, `EdgeRoute::arc(c)`, `EdgeRoute::reference_link()`) |
| `canvas.fit_content_avoiding_panel(canvas.minimap_bounds(), ...)` (GPUI) | `canvas.fit_content_avoiding_minimap(padding, transition, window, cx)` |

</details>
