# ADR-0011 — Cross-platform parity and headless ergonomics in v0.21

**Accepted · 2026-12-27** · Builds on [ADR-0010](0010-v020-unified-routing-trunks-placement-and-styling.md).

## Context and decision drivers

A pane can lose a branch while its exit is still visible, release one fixed dimension before the next measurement, or hand a frame to a renderer that outlives the view. A headless export needs the same branch order, attachment baselines and junction widths as the live canvas. Hosts also need to preview an external topic before creating its payload and turn a second touch into a pinch during a press.

Keep the engine synchronous and host-timed. Let the pane own reusable paint state, the document supply stable identities and the host choose when to pay for an independent snapshot.

## Decision Outcome

### 1. Resolve ink by pane and retain the previous junction

- `EdgeInkPlan<C>::resolve_frame_into` resolves host styles once per target. It retains exits, aggregates resting leg styles across both live layers, resolves stems and joins each leg to its group. `EdgePaintPlan::draw_order()` indexes shared trunks, resting edges, resting brackets, elevated edges and elevated brackets in that order. Both bracket layers share one index space. Missing ink preserves its slot. Exits and the connection preview have separate accessors.
- `TrunkStyleAccumulator<C>` stays lock-free under exclusive pane ownership. Its `edge_groups` map records the live `ViewEdgeId` to `TrunkGroupKey` association. Before clearing live groups, `retain_frame_exits` copies the departing leg's previous junction width and backoff. Surviving siblings can restyle their stem independently.
- `document_root_branch_indices` numbers first-level children in document order across both wings of each root. `MindmapTheme::to_edge_style_with_index` uses that lookup for live and exported branches. `SharedTrunkPaintItem::is_root_trunk()` identifies a structural, non-summary parent at depth zero with no root branch. Only that trunk receives the explicit `neutral_trunk` override. Nested and summary trunks inherit accumulator consensus, including when focus moves into a subtree.
- `resolve_minimap_node_ink` borrows `&MiniMapPalette<C>`. A complete palette makes fallback resolution panic-free. Explicit fill wins, followed by selection, container and ordinary node colors. Border resolution is independent. Adapters apply dimming and accent bars afterward.

### 2. Separate live route access from snapshot ownership

`FramePlan::detach` delegates to `EdgePaintPlan::detach`. For each resting and elevated edge, copy cached authored or structural commands and flattened query segments into the current generation. `Arc::make_mut` gives the command arena copy-on-write ownership when another plan shares it. Existing dynamic paths stay in place.

The returned `bool` reports completeness. A missing route or generation mismatch yields `false`. Successful copies survive a retry. Publish a complete snapshot and read `path_detached` through its owning plan. The returned path borrows that arena. Hosts keep the plan alive across asynchronous rendering or copy the commands into their own FFI buffers.

`build_bridge_path_into` produces canvas commands for raised crossings. `prepare_crossing_fades_into` retains the full screen arc intervals for coverage while cutting the clear centers. `walk_tapered_stroke_outlines_into` emits screen polygons with cumulative taper and independent caps at each move. `tapered_stroke_outlines` collects the unit-zoom, round-capped form. SVG defaults to `LabelKnockoutScope::AllIntersectingInk` and offers `OwnEdge` for authored label ownership.

### 3. Resolve measurements and attachments in their own coordinate spaces

`NodeSizing::resolve_axes` takes independent optional measurements. Fixed extents win. Each flexible axis uses its valid measurement, then the node fallback, then the pane default, with range limits applied last. `LayoutGeometry::sizes_from_view` preserves a lone canonical measurement until the node's sizing is available. Filling the missing axis with a global default at capture time would mask `NodeSizing::with_fallback`. A measured port contact supersedes `Port::with_fallback_ratio`.

`BranchAttachment::underline_y` defines the canvas baseline for structural anchors, outline rails and summary brackets. Apply the normalized ratio from the top, subtract the nonnegative inset and clamp to the card. `MindmapTheme::resolve_fallback_underline` returns a screen-space `ResolvedUnderline` only for eligible cards lacking a structural underline. The inset scales with zoom and the stroke width with its square root, subject to stroke limits.

### 4. Translate contacts and stage edits at the host boundary

`TouchGestureTranslator` keeps contact identity outside the single-pointer engine. The first contact emits pointer input. A second emits `PointerCancel` before pinch start. Updates scale around the previous centroid and then pan. The remaining finger can begin another pinch and lifts silently. `CanvasProfile::with_touch_defaults` adjusts targets and tolerances. `GestureSettings` owns double-click timing and slop. `FitGeometry::Resting` fits synchronized destinations including projections during live motion.

`plan_ghost_slot_with_spec` stages an external `PendingNodeSpec` under a temporary identity and returns positions for existing topics. `ContainerDropPlacement` shares release clamping or preservation of a finite document anchor across controlled and factory drops. `apply_mindmap_command_to_engine` plans once with the host factory and synchronizes the local receipt for an applied edit. Planning errors return directly. Pane and transaction rejections reach the host through `MindmapCommitReport::apply_outcome`.

## Considered Options

- A shared junction cache would require synchronization between independent panes. Recomputing exits from the new group would change departing legs when siblings restyle.
- Eagerly copying every route would charge synchronous renderers for every snapshot. Cloning a live plan alone leaves cached paths dependent on the view.
- A single measured size loses the valid axis when a fixed dimension is released. A blanket neutral override erases nested branch colors.
- Tracking contacts inside the engine would spread touch-specific cancellation and remaining-finger state across pointer gestures.

## Consequences and Verification

Hosts retain ink and scratch buffers per pane, refresh color indices on topology changes and check snapshot completeness before handoff. Node factories can run before a pane rejection. Publish external side effects after the commit succeeds.

Verify [ink, exits and SVG](../../crates/jellyflow/tests/core_contracts/wave_1a.rs), [stroke primitives](../../crates/jellyflow/tests/stroke_primitives_v021.rs), [snapshots and touch](../../crates/jellyflow/tests/wave_0a.rs), [partial measurements](../../crates/jellyflow-layout/tests/request_regressions.rs), [trunk colors and baselines](../../crates/jellyflow-mindmap/tests/wave_2_theme.rs) and [placement and receipts](../../crates/jellyflow-mindmap/tests/wave_2_placement.rs). The [host recipes](../best-practices.md#cross-platform--headless-parity-recipes) have [executable counterparts](../../crates/jellyflow-mindmap/tests/best_practices_v020.rs).
