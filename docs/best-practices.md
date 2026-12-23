# Jellyflow Integration & Best-Practices Guide

Jellyflow is a synchronous, renderer-agnostic Rust engine for **spatial knowledge workspaces, mindmaps, swimlane timelines, compound DAGs, and typed-port node-graph editors**. One headless document and interaction engine powers native official `gpui 0.3`, `gpui-kit 1.1`, `egui 0.38` (desktop & WebAssembly), or custom renderers.

Start with the [v0.18 host recipes](#v018-host-recipes) for zero-allocation custom renderers, `CanvasWake`, projected views, SWR raster caching, tactile handle craft, and customizable keymaps; see the [v0.17 host recipes](#v017-host-recipes) for controlled storage, split panes, camera controls, and localization. Read [ADR-0009](adr/0009-v018-zero-alloc-render-primitives-and-tactile-craft.md) and [ADR-0008](adr/0008-v017-production-host-seams.md) for the ownership decisions.

## 1. Crate Map & Library vs. Host Ownership

### Choosing Your Crates

| Crate | Purpose | Features & Targets |
| --- | --- | --- |
| `jellyflow` | Core document (`Graph`), atomic undo/redo (`GraphStore`), tri-axis topology + container folding, view projection (`CanvasView`, derived layout routes, `extra_content_bounds`), lazy edge routing, zoom-stable LOD (`ZoomMeasurementPolicy`, `EdgeLodPolicy`), cross-edge label de-overlap & drag, `ToolMode::Custom`, `GroupResize`, `SpacingGuide`, safe-area popovers, `HostShortcutPolicy`, `DocumentStamp`, `RevealReturnStack<T>`, headless `export_svg_with`, camera physics (`CanvasEngine`) | `#![forbid(unsafe_code)]`, 0 UI deps, Native + `wasm32`. Optional `json` feature. |
| `jellyflow-layout` | Headless layout solvers: the flextree algorithm, `Radial`, `Timeline` (`TimelineGeometry`, `TimelineLane::with_container`), `Matrix` & 2×2 Quadrant (`MatrixGeometry`), `Shoal` compound DAG with label clearance, `Grid`, `Freeform`, `fit_containers`, `route_edges`, `to_derived_edge_routes`, `to_view_positions`, fallible `try_*` geometry conversion, alignment/distribution | `#![forbid(unsafe_code)]`, 0 UI deps, Native + `wasm32`. `shoal` default; optional `dagre`, `force`. |
| `jellyflow-mindmap` | Ordered-forest editing (`MindmapCommand`), `WrapSelection`, `LocalSlackFirst` reflow, ghost drop slots, atomic fold/peek/snapshot compaction, `pop_reveal_return_compacted`, `BranchSummary`, `MindmapTheme` | `#![forbid(unsafe_code)]`, 0 UI deps, Native + `wasm32`. Optional `shoal`. |
| `jellyflow-egui` | Immediate-mode `egui 0.38` adapter (`FlowCanvasState`, `ime_state`, `sync_host_mutations`, AccessKit, multi-touch, desktop + WASM) | Native + `wasm32`. |
| `jellyflow-gpui` | Retained adapter for official `gpui 0.3` (zero `gpui-kit` dependencies; custom `TextSelectionHost`) | Native desktop. |
| `jellyflow-gpui-kit` | Retained adapter for `gpui-kit 1.1` (`SelectableText`, `ThemeAppearance`, `Root` layer arbitration) | `gpui-pre` default (official `gpui 0.3`); opt-in `gpui-fast`. |

### What Belongs in the Library vs. Your Host App

Avoid re-implementing engine infrastructure in host glue code:

| Responsibility | Owned by Jellyflow Crates | Owned by Your Host App |
| --- | --- | --- |
| Persistent graph topology, undo/redo, clipboard, revision stamps | `GraphStore<N, E, P>` or your `GraphSource` + `GraphCommandTarget` impl | Domain payloads (`N`, `E`, `P`), persistence (SQLite / file / CRDT) |
| Ephemeral view state (selection, hover, fold, focus hoist, measurements, springs) | `CanvasView` / `CanvasEngine` | Never store `selected`, `hovered`, `dragging`, or `measured` on `Node<N>` |
| Fold compaction, auto-height root preservation, peek-reveal, snapshot reflow | `jellyflow-mindmap` (`toggle_fold_compacted`, `sync_and_animate_from_snapshot`, `begin_peek_reveal_compacted`) | Triggering fold/search UI and rendering domain outlines/sidebars |
| Timeline swimlane geometry, year-to-coord & divider lookup | `jellyflow-layout` (`TimelineGeometry::{coord_for_time, time_for_coord, divider_before_time}`) | Era labels, scrubber widget styling, domain milestone metadata |
| Edge curve routing, bend handles, analytic marker orientation, zoom-scaled strokes, semantic hover halos | `jellyflow` + `jellyflow-egui` / `jellyflow-gpui` | Semantic color/dash/marker mapping via `edge_style` callback |
| Post-`show()` discard/repaint guard & CJK IME shortcut guard (`egui`) | `FlowCanvasState::sync_host_mutations`, `jellyflow_egui::ime_state` | App toolbars, context menu items, inspector widgets |
| Card chrome, custom badges, rich text editors, live previews | Native layout slots (`NodeRenderer`, `NodeAdornments`, `ScreenOverlay`, `CanvasPaintLayer`) | Domain card layout, syntax/PBR/PDF rendering, business shortcuts |

---

## 2. Quick Archetype Matrix

| Paradigm | `CanvasProfile` | Structural / Edge Route | Layout Solver | Key Extras |
| --- | --- | --- | --- | --- |
| **Mindmap / Topic Tree** | `CanvasProfile::mindmap()` | Derived `MindmapBranch` / `ForkSpine`; Reference `reference_link()` | the flextree algorithm (`Bilateral`, `Right`, `TopDown`, `IndentOutline`) or `Radial` | `MindmapTheme`, `BranchSummary`, `toggle_fold_compacted` |
| **Spatial Reading & Clusters** | `CanvasProfile::spatial_hypertext()` | Derived `MindmapBranch`; Reference `reference_link()` | `TreeMode::Bilateral` + `fit_containers` (`ExpandOnly` on drag) | `TextDragPolicy::SelectWhenSelected`, `EdgeDropMode::Attach`, `EditSession<T>`, `WrapSelection` |
| **Hierarchical Extraction Tree** | `CanvasProfile::mindmap_derived()` (set orientation to `Right`) | Derived `MindmapBranch` + per-node `BranchAttachment` | `TreeMode::Right` + `ReflowPolicy::LocalSlackFirst` | `CompactionOptions::new(true).with_preserve_measured_roots(true)`, `NodeAdornment` fold badges |
| **Bidirectional Knowledge Graph** | `CanvasProfile::spatial_hypertext()` | Authored `EdgeRoute::arc(±0.16..0.22)` | Manual / `Freeform` + live `RoundedHull` | `with_label_knockout`, `EmphasisMode::custom_nodes`, parallel `Arc` fan-out |
| **Literature Synthesis Matrix / 2×2 Quadrant** | `CanvasProfile::workflow()` | Authored `EdgeRoute::bezier()` / `Straight` | `LayoutAlgorithm::Matrix` (`MatrixOptions::comparison` / `quadrant`) | `MatrixGeometry::{row_dividers, col_dividers, cell_at_point, nearest_cell}`, `set_extra_content_bounds(Some(geom.bounds))` |
| **Argumentation / Causal DAG** | `CanvasProfile::workflow()` | Semantic `EdgeRoute::smooth_step()` + view-owned `DerivedEdgeRoute` | `LayoutAlgorithm::Shoal` (`edge_label_sizes` + `to_derived_edge_routes(14.0)`) | `BehindBackdrop` stage chevrons, `set_extra_content_bounds`, `set_occluders` for floating HUDs |
| **Swimlane Genealogy Timeline** | `CanvasProfile::workflow()` | Authored `EdgeRoute::arc(...)` | `LayoutAlgorithm::Timeline` | `TimelineGeometry::{lanes, coord_for_time, time_for_coord, divider_before_time}` |
| **Shader / Blueprint Node Graph** | `CanvasProfile::shader_graph()` | Typed-port `EdgeRoute::shader_noodle()` / `shader_taut()` | `LayoutAlgorithm::Shoal` (`LeftToRight`) | `Port<P>`, `nc.is_port_hovered(pid)`, `SpliceNodeOntoEdge`, `dissolve_node`, `KnifeCut` |

---

## 3. Document Ownership, Transactions & Revision Safety

### Uncontrolled vs. Controlled Storage

- **Uncontrolled (fastest start):** Use `GraphStore<N, E, P>`. It owns `Graph<N, E, P>`, executes atomic `GraphTransaction`s, tracks delta undo/redo with coalescing keys (`undo_len()`, `redo_len()`, `history_epoch()`), manages clipboard copy/paste (`paste_subgraph_at` + `PastePlacement::{StepOffset, AtPointerOrViewportCenter}`), and exposes typed `O(1)` mutators. Use `DocumentStamp::of(&source)` instead of hand-rolling `(DocumentKey, GraphRevisions)` dirty checks.
- **Controlled (external database / CRDT / app entity):** Implement `GraphSource` and `GraphCommandTarget` directly (or wrap an internal `GraphStore` with `delegate_graph_source!` / `delegate_graph_command_target!`). For read-only previews, wrap any source in `ReadOnly::new(&source)`.
  - **Revision discipline for custom stores:** Expose `Some(GraphRevisions { topology, geometry, content })` whenever possible. Bump **only `content`** on text/payload typing so `CanvasView::sync_graph` stays `O(1)` (`~0.30 µs`) without rescanning topology or invalidating edge routes; bump `geometry` on moves/resizes and `topology` on structural edits. If your source is unversioned (`revisions() == None`), call `canvas.request_resync_discard(ctx, reason)` in `egui` after payload-only host edits.

### Typed Edge Payloads & Revision Stamps

1. **Store edge metadata on `Edge<E>`, never in parallel side-tables:**
   Mutate node payloads with `GraphStore::update_node_data[_coalesced]` and edge payloads with `GraphStore::update_edge_data[_coalesced]` (or `GraphTransaction::update_edge_data`). Both record compact undo entries, bump only `revisions.content`, and skip topology and edge-route invalidation in `CanvasView`.
2. **Use optimistic concurrency stamps on deferred/semantic edits:**
   - Spatial drops and knife cuts stamp `expected_geometry_rev` in `ChangeBatch`.
   - Relation-note and text-dependent edits (`DropIntent::AttachToEdge`) stamp `ChangeBatch::with_expected_content_rev(revisions.content)`. Concurrent text edits fail cleanly with `CommitError::StaleContent` rather than silently overwriting newer text.
3. **Commit compound drop actions in one transaction:**
   In a drop handler (`DropRequest`), read `request.drop_canvas_pos` / `request.drop_view_pos` for exact pointer placement (including inside containers), append your domain changes to `request.default_batch` (or run one `store.transaction(|tx| ...)`) so move + reparent + splice/attach undo as a single atomic step. For typed wire splicing, reuse `resolve_splice_ports` / `build_splice_changes` / `commit_splice_drop` (or attach `with_edge_splice_resolver` on GPUI and `edge_splice` on `egui`). Return `DropCommitOutcome::Unhandled` *only* when you want the engine's default fallback to run.
4. **Protect inline text drafts with `EditSession<T>`:**
   Track live editor buffers with `EditSession<T>` and call `engine.set_editing_node(Some(id))` while active. `EditSession::reconcile` detects external undo/redo or sync changes cleanly so drafts never silently clobber or vanish.

---

## 4. Two-Phase Same-Frame Pipeline, Auto-Height & Semantic LOD

Adapters run a strict same-frame two-phase pipeline:

1. **Phase A (`CanvasEngine::begin_frame`)** returns a frame-tokenized `MountPlan` listing visible backdrop, foreground, and measure-only nodes with assigned `NodeLod::{Full, Compact, Overview}`.
2. **Native Layout & Measurement** renders widgets and reports `NodeMeasurement` (sizes and measured ports).
3. **Phase B (`CanvasEngine::finish_frame`)** flushes resting `Full`-LOD canonical measurements, builds synchronized `FramePlan` and `HitPlan` from updated geometry, and publishes exact hit rectangles for edge labels, adornments, and host parts via `FrameHits`.

### CRITICAL: Choosing the Right `NodeLayoutItem` Predicate

Never conflate **visual rendering detail** with **canonical measurement protection**:

| Method on `NodeLayoutItem` | Exact Meaning | Use It For |
| --- | --- | --- |
| `item.shows_full_detail()` | `matches!(self.lod, NodeLod::Full)` | Choosing full card body vs. `Compact`/`Overview` rendering. **Always use this** so auto-height cards keep their full body during fold/layout springs instead of flashing blank placeholders! |
| `item.accepts_adornments()` | `matches!(self.lod, NodeLod::Full) && !self.resizing` | Showing and retaining fold badges, hover tooltips, and border-straddling `NodeAdornment`s across smooth layout springs. |
| `item.accepts_canonical_measurement()` | `Full && !resizing && !animating_size && !zoom_measurement_frozen && !moving && !container_collapsed` | Internal canonical height writeback protection only (and checking whether a card should measure freely vs. lock to `rect.height()` during an active resize/size-animation). |
| `item.has_structural_underline` | Core already painted a `BottomUnderline` stroke under this node | Avoiding duplicate foreground underlines and suppressing stray underlines when switching `Organic Underline` to `Radial` or `TopDown`. |

### Sizing & LOD Craft Rules

- **Auto-height cards (`NodeSizing::fixed_width(w)`)**: Render full content whenever `item.shows_full_detail()` is true; lock height to `rect.height()` only when `item.resizing || item.animating_size`.
- **Clip `Compact` & container titles**: In `NodeLod::Compact` and container headers, always clip or ellipsize text to the card's inner width (`painter.with_clip_rect(rect.shrink2(vec2(4.0, 0.0)))` in `egui`; `overflow_hidden()` + `truncate()` in GPUI) so titles never bleed across neighboring cards when zoomed out.
- **Tiny Reroute knots**: Use centered `origin = (0.5, 0.5)` (`18–22 px`) and set `profile.scene.min_node_hit_size_px = Some(30.0)` so knots remain effortless to grab without visual bloat.

### Zoom Stability, Host Content Adaptation & Edge LOD

Continuous wheel/pinch zoom changes rasterized font metrics slightly on every tick. Jellyflow solves this in core and exposes uniform helpers on both `NodeRenderContext` types:

- **Default canonical freeze during zoom (`ZoomMeasurementPolicy::FreezeMeasuredDuringZoom`)**: First-time unmeasured cards still measure on frame 0 so new content mounts immediately; already-measured cards freeze canonical size writeback while zooming until `ViewportSettled` fires — eliminating font-hinting height breathing, port invalidation, and `DerivedEdgeRoute` drops mid-zoom. Switch to `ZoomMeasurementPolicy::Live` only when cards dynamically change logical layout mid-zoom, and read `nc.is_measuring_canonical()` when choosing between free measurement and locked bounds.
- **Distinguish panning from zooming (`ViewportMotionKind`)**: Read `nc.is_zooming()`, `nc.is_panning()`, `nc.settled_zoom()`, and `nc.zoom_scale_ratio()` (also on `CanvasEngine` and `InteractionPresentation`). Pure panning keeps raster/PDF/thumbnail caches hot; active zooming can scale existing cached textures by `zoom_scale_ratio()` and re-render crisp bitmaps once `ViewportSettled` arrives.
- **Zoom scaling & per-card pixel LOD**: Use `nc.scale_px(px)`, `nc.scale_clamped(px, min, max)`, `nc.font_px(base, min, max)`, `nc.quantized_zoom(step)` (or `quantize_zoom_step` / `quantize_zoom_levels`), and `nc.fits_screen_px(min_w, min_h)` to hide secondary chrome gracefully as cards shrink. Configure `profile.scene = profile.scene.with_node_min_extent_px(Some(compact_px), Some(overview_px))` to degrade individual small cards earlier than large cards at the same zoom, and query `profile.scene.resolve_lod(zoom)` / `engine.lod_for_zoom(zoom)`.
- **Adaptive edge simplification (`EdgeLodPolicy::adaptive()`)**: Set `profile.scene.edge_lod_policy = EdgeLodPolicy::adaptive()` (or custom `EdgeLodPolicy::SimplifyBelow { simplify_zoom, hide_markers_below, hide_labels_below, fade_non_selected_below }`) on dense multi-thousand-edge graphs to drop markers, bend handles, labels, and subtle background wires cleanly during wide overview zooms.

---

## 5. Mindmaps, Fold Compaction, Snapshots & Peek Reveal (`jellyflow-mindmap`)

### Branch Layout Modes (`BranchLayoutMode`)

Keep `profile.drop.orientation` synchronized with your active layout mode (call `engine.set_branch_layout_mode(mode)` or `policy.sync_profile(&mut profile)` whenever switching layouts):

| `BranchLayoutMode` | Growth & Connector Geometry | Underlines Supported? |
| --- | --- | --- |
| `Bilateral` / `Right` / `Left` | Horizontal Mindmap S-curves or shared `ForkSpine` trunks | Yes (`BottomUnderline`) |
| `TopDown` / `BottomUp` | Vertical org-chart curves or vertical `ForkSpine` trunks | No (degrades to `Borderless`) |
| `IndentOutline` | Rounded L-shaped vertical tree rail exiting `parent.bottom()` inside the indent gutter into `child.left()` (zero text crossing) | Yes (continues along child bottom) |
| `Radial` | 360° `Floating(RectIntersection)` radial curves; suppresses underlines and `ForkSpine` brackets; summary braces orient dynamically to the outer facing side | No (degrades to `Borderless`) |

- **Single-source mindmap layout & reflow policy:** `MindmapPolicy::layout` (`MindmapLayout::{Bilateral, Right, Left, TopDown, BottomUp, IndentOutline, Radial}` with `MindmapRadialOptions` for radial layouts) and `MindmapPolicy::reflow` (`ReflowPolicy::{KeepRoot, KeepEditedNode, LocalSlackFirst}`) make tree-vs-radial and anchor-vs-scope contradictions unrepresentable at compile time (radial spacing is owned solely by `MindmapPolicy.spacing`). Call `policy.sync_profile(&mut profile)` or `engine.set_branch_layout_mode(policy.layout.branch_layout_mode())` (or `canvas.set_branch_layout_mode(...)` in GPUI) whenever switching layouts.
- **`BranchConnectorStyle` semantics:** `branch_connector.route` (e.g., `ForkSpine`) set on node `P` styles **`P`'s outgoing subtree (`P -> children` and descendants)** — never `P`'s own incoming edge from `P`'s parent. `branch_connector.attachment` applies per-node (`from = parent.attachment`, `to = child.attachment`) so mixed card/underline depths (like Extraction Tree's underlined claims feeding boxed excerpts) work cleanly.
- **Layout-aware theme resolution:** Always call `theme.resolve_node_style_in_layout(source, &mut cache, node_id, Some(active_layout))` so switching `Organic Underline` to `Radial` or `TopDown` immediately turns `underlined = false` without mutating the preset (global `Radial` overrides local per-node `branch_layout`, while non-radial `active_layout` preserves local `TopDown` subtrees). Then use `style.fallback_underline_width_px(item.has_structural_underline)` so underlined summary/detached topics paint the exact theme stroke width while normal derived children never double-draw their connector underline.

### Four Atomic `jellyflow-mindmap` Operations (Never Hand-Roll Two-Pass Glue!)

1. **Fold / Unfold with Compaction & Auto-Height Preservation (`toggle_fold_compacted`):**
   ```rust,ignore
   use jellyflow_mindmap::{CompactionOptions, toggle_fold_compacted};

   let options = CompactionOptions::new(true)
       .with_preserve_measured_roots(true); // Keeps auto-height measured trees intact even when the last fold opens!
   toggle_fold_compacted(&store, &mut engine, &policy, &mut scratch, node, options)?;
   ```
   *Why:* Calling `toggle_view_collapsed` followed by `sync_fold_compaction` launches stale pre-compaction springs that fight compaction. `toggle_fold_compacted` flips visibility without premature spawn, solves the final compacted resting targets once, animates shifted siblings, and spawns revealed descendants straight from the parent anchor to their **final** compacted coordinates.

2. **Animated Layout / Theme / Undo Transitions with Folded Branches (`sync_and_animate_from_snapshot`):**
   ```rust,ignore
   use jellyflow_mindmap::sync_and_animate_from_snapshot;

   let before = engine.capture_layout_rect_snapshot(&store);
   // ... apply layout / theme / rename / undo changes to `store` ...
   engine.sync(&store);
   sync_and_animate_from_snapshot(
       &store,
       &mut engine,
       &policy,
       &mut scratch,
       &before,
       preserve_measured_roots,
   )?;
   ```
   *Why:* Calling animated `sync_fold_compaction(..., true)` *before* `animate_layout_from_rect_snapshot(&before)` seeds conflicting motions that cause the animator to retarget from its current presentation. `sync_and_animate_from_snapshot` establishes settled post-compaction resting targets first, then launches one clean spring from `&before`.

3. **Transient Outline / Search Hover Preview (`begin_peek_reveal_compacted` & `end_peek_reveal_compacted`):**
   ```rust,ignore
   use jellyflow::{RevealOptions, RevealTarget, ViewportTransition};
   use jellyflow_mindmap::{
       CompactionOptions, begin_peek_reveal_compacted, end_peek_reveal_compacted,
   };

   let compaction = CompactionOptions::new(true).with_preserve_measured_roots(true);
   // On hover enter (guarded against active drag / text selection):
   begin_peek_reveal_compacted(
       &store,
       &mut engine,
       &policy,
       &mut scratch,
       RevealTarget::Node(id),
       RevealOptions::default().with_restore_selection(true),
       compaction,
       Some(ViewportTransition::FAST),
   )?;

   // On hover leave (important: call when `hovered` transitions back to `None`!):
   end_peek_reveal_compacted(
       &store,
       &mut engine,
       &policy,
       &mut scratch,
       compaction,
       Some(ViewportTransition::FAST),
   )?;
   ```
   *Why:* Stages atomically with automatic rollback, frames settled compacted coordinates (never mid-flight springs), and re-runs measured compaction on cancel so post-edit auto-height cards are never reverted to stale snapshots.

4. **Committed Reveal & `Esc` Return Stack:**
   Use `reveal_node_compacted_with_options` + generic `jellyflow::RevealReturnStack<T>` (`push(restore, payload)` with optional host payload `T` such as document page or outline state, or `()` when payload-free) and `jellyflow_mindmap::pop_reveal_return_compacted` with the same `CompactionOptions`.

---

## 6. Edges, Interactive Curve Shaping, Markers & Custom Layers

### Preventing Hairpin U-Turns & Enabling Curve Bending

- **Floating reference anchors (`ConnectionPolicy::node_connect_anchor_mode`):**
  The default `NodeConnectAnchorMode::AutoByKind` resolves node perimeter connect handles (`HitTarget::Connect`) to `EdgeAnchor::Floating(FloatingStrategy::NearestSide)` for `EdgeKind::Reference` (so dragging from any side handle or relocating mindmap/knowledge cards never creates a backward hairpin U-turn) and pins `EdgeAnchor::side(side)` for `EdgeKind::Flow` / `Structural`. Override with `FloatingNearestSide` or `PinHandleSide` on `profile.connection` if needed.
- **Direct 1:1 curve shaping on `Bezier`, `Arc`, `Orthogonal`, and `SmoothStep`:**
  All four routes carry `center: Option<CanvasPoint>` and expose `BendHandleItem` when selected (`profile.scene.show_bend_handles = true`). Dragging the midpoint dot bends the curve 1:1 through the cursor (quadratic midpoint elevation for `Arc`, shifted cubic controls with automatic fixed-port `C1` two-segment guard for `Bezier`), translates automatically when both endpoints drag together, clears cleanly when splicing a node onto the edge, and **double-clicking the bend handle resets `center` to `None`** in a single undo step. Both adapters drive measured label layout through core's 2-phase `jellyflow::paint::EdgeLabelPass` (built on `resolve_edge_label_rects`, which SVG export also calls), automatically lifting colliding midpoint labels clear of `handle_hit_radius_px`, flipping below near the top viewport edge, and stacking multiple labels on the same edge without collision.
  - Prefer constructors `EdgeRoute::bezier_with_curvature(c)`, `EdgeRoute::arc(c)`, `EdgeRoute::reference_link()`, `EdgeRoute::shader_noodle()`, `EdgeRoute::shader_taut()`, `EdgeRoute::workflow_smooth_step()` over raw struct literals.

### Markers, Backoff & Arrival Angles

- **Analytic endpoint tangents & corner-safe chords:** Core's `sample_polyline_marker_pose_with_tangent` aligns zero-chord markers (`EdgeMarkerKind::Bar`) with the path's exact analytic endpoint tangent (`0.00°` parallel to vertical/horizontal borders), stops chord walks before sharp corners (`> 45°`) so `Orthogonal` / `SmoothStep` / Shoal markers stay strictly axial, and accounts for shaft round-cap half-widths.
- **Zero manual endpoint backoff for standard cards:** `MarkerMetrics` already insets `Circle`, `CircleOpen`, and `Bar` outside card borders (`center_inset_px`). Do **not** add arbitrary `with_endpoint_backoff(2.0, 6.0)` on top — pushing `Bar` back onto a curved Bezier body tilts it visibly against the border.
- **Markerless port wires:** Both adapters automatically skip `target_marker_backoff` whenever resolved `target_marker == EdgeMarkerKind::None`, so Shader Graph wires land flush inside port sockets without floating or jumping on hover.
- **Steep `Arc` arrival angles:** `ArrowClosed` has a ~`25°` wing half-angle, so aim for arrival angles `< 55°` off the target border normal (on tall vertical jumps between timeline lanes, target `Top`/`Bottom` or use `Bottom -> Left` with positive curvature instead of forcing `Right -> Left` with negative curvature).

### Multi-Labels, Knockouts, Live Hulls & Timelines

- **Frameless labels over grids:** Attach multiple labels via `Edge::extra_labels` and `EdgeLabelPlacement::along_path(progress).with_normal_offset(n).with_tangent_offset(t)`, and enable `EdgeStyle::with_label_knockout(padding_px)` so wires cleanly gap behind labels while canvas dot/line grids remain visible.
- **Live organic clusters:** Mark a container with `HullOptions` to render live-morphing `RoundedHull`s that recompute smoothly as members drag.
- **World-space custom layers:** Register `CanvasPaintLayer::{BehindBackdrop, AboveBackdrop, AboveForeground}` callbacks for stage chevrons, matrix hairlines, epoch bands, or custom annotations.
- **Swimlane timelines:** Read `LayoutResult::timeline` (`TimelineGeometry`) for `lanes`, `tick_spans`, `coord_for_time`, `time_for_coord`, and `divider_before_time` — never re-derive column widths or era dividers from raw node positions. `coord_for_time` / `time_for_coord` form a strictly monotonic bijection over tick **start** coordinates across both `Linear` and `Compressed` scales and both axes; read `TimelineTickSpan::{start, end, center(), width()}` when you need the full occupied card span at a tick. Use `TimelineLane::default().with_container(container_id)` when you want a solved lane band to size and position an expanded container atomically via `LayoutApplyOptions::geometry()`.

### View-Owned Derived Layout Routes vs. Persisted Routes

- **Keep semantic routes in the document; put solver corridors in `CanvasView`:**
  Compound DAG (`Shoal`) and obstacle routers compute orthogonal corridors tailored to the *current* positions of containers and obstacles. Persisting those waypoints into `Graph` (`with_edge_routes(true)`) pins edges to old container walls if a user later drags a card. Instead, keep a semantic route (`EdgeRoute::smooth_step()` or `EdgeRoute::bezier()`) on the stored `Edge`, apply node geometry with `LayoutApplyOptions::geometry()`, and install solver corridors as view-owned `DerivedEdgeRoute`s:
  ```rust,ignore
  let result = jellyflow_layout::layout(&store, &request)?;
  let derived = result.to_derived_edge_routes(14.0); // native quadratic corner radius
  let changes = result.into_changes(&store, &LayoutApplyOptions::geometry());
  store.apply_changes(&changes)?;
  engine.set_derived_edge_routes(&store, derived);
  ```
  Whenever either endpoint moves or resizes, `CanvasView` detects the geometry mismatch and automatically drops the stale corridor back to live semantic routing—zero wall-pin kinks, zero stranded `CanvasPoint` labels, and zero manual polyline corner resampling.

### Bend Handles, Role-Aware Connect Handles & Label De-Overlap

- **Guard bend handles when your model does not persist `Bezier.center`:**
  Set `GraphPolicy::default_bendable = false` (or `Edge::with_bendable(Some(false))`, or `profile.scene.show_bend_handles = false`) if your host only persists `Polyline` waypoints, preventing dead handles that reject `SetEdgeRoute`.
- **Role-aware & proximity node connect handles:**
  Configure `profile.connection.node_connect_handle_role_policy` (`AllNodes`, `AvoidBranchAxes`, `FreeNodesOnly`) and `node_connect_handle_visibility` (`HoveredOrSelected`, `SelectedOnly`, `NearestSideOnHover`), or override individual cards via `NodeFacts::connect_handle_sides`. `CanvasProfile::mindmap()` defaults to `AvoidBranchAxes + NearestSideOnHover` so mindmap branches never show redundant dots on their parent/growth sides while freeform cards expose all 4 sides cleanly.
- **Cross-edge label de-overlap & interactive drag-to-reposition:**
  Both adapters batch measured edge labels through `jellyflow::paint::EdgeLabelPass` (which wraps `resolve_edge_label_rects`), staggering paired bidirectional `Auto` labels along canonical direction order, avoiding card obstacles by choosing the closer vertical side, separating visual label bounds from expanded minimum hit boxes in `FrameHits`, and supporting dragging any label directly along its edge (`EdgeLabelDragPreview` / `InteractionPresentation::dragging_edge_label` committing `EdgeLabelPlacement::AlongPath`, anchored to the published obstacle-avoided visual center). On bare-wire drops, read `DropIntent::AttachToEdge.progress` directly for exact arc-length curve placement.

### Container Folding, World Overlays, Custom Tools, 2D Matrices & Multi-View Projection

- **First-class container folding (`Node::container_collapsed`):**
  Toggle persistent folds with `GraphChange::SetContainerCollapsed { node, collapsed }` or view-local folds with `set_view_container_collapsed_with_animation` / `set_collapsed_container_size`. Collapsed containers anchor their header bar at `expanded_rect.origin`, proxy cross-container edges automatically (`EdgeStyleTarget::Edge { proxied, effective_source, effective_target, .. }`), and propagate drag/layout deltas atomically to hidden members.
- **World-space overlays & custom minimap painters:**
  Call `set_extra_content_bounds(Some(rect))` whenever you paint world-space ink strokes, timeline epochs, or matrix headers outside graph nodes so `fit_view`, `back_to_content`, `is_content_offscreen`, and `MiniMapProjection` frame them natively. Register `with_minimap_overlay_painter` (unified name in both `egui` and GPUI) using `MiniMapPaintContext` to mirror custom world artwork inside the minimap panel below the safe-viewport lens.
- **Custom pointer tools (`ToolMode::Custom`):**
  Switch to `ToolMode::Custom` for freehand ink, laser pointers, or custom lasso tools: wheel zoom, trackpad pan, pinch, Space-pan, middle-drag, minimap, and overlays continue working natively while primary-button presses emit `CanvasEvent::CustomPointer(CustomPointerEvent)` (`Down`, `Move`, `Up`, `Cancel`) in canvas coordinates with guaranteed single terminal cancellation.
- **External text-editing fence, shortcut delegation & modal queries:**
  Call `canvas.set_external_text_editing(true)` in egui or `canvas.set_external_text_editing(true, cx)` in GPUI whenever an inline card editor, edge-label input, or sidebar search box holds text focus so Delete/Backspace/Escape/arrow keys/Cmd+Z never leak into canvas mutations while camera scroll/zoom stays responsive. When the host owns global Undo/Redo/Copy/Cut/Paste/Duplicate routing, set `profile.bindings.host_shortcut_policy = HostShortcutPolicy::EmitEvent` so the engine emits `CanvasEvent::ShortcutRequested(HostShortcut)` instead of mutating directly. Poll `engine.has_active_modal_state()` before letting global `Esc` close sidebars or dialogs, and translate native key events via public `key_sample_from_event` (`egui`) / `key_sample_from_keystroke` (GPUI).
- **Safe-area Popovers, owner resolution, dual-tier search emphasis & telemetry:**
  Position floating inspectors and context menus inside `safe_insets` without clipping using `place_popover_in_safe_area` (core) or `place_popover_for_node` / `place_popover_at_point` / `clamp_overlay_pos` on both adapters (auto-flips across the primary axis when overflowing and clamps the cross axis). Map any `HitTarget` or `ContextMenuRequest` back to its owning card via `.owner_node(&store)`. Highlight search results with both a current primary match and secondary matches via `EmphasisMode::custom_with_primary(highlighted, [], Some(primary))` (`NodeEmphasis::Primary`). Read per-frame `FrameStats` (`mounted_nodes`, `visible_edges`, `routed_edges`, `lod`) from `FramePlan::stats`, `FlowCanvasResponse::stats`, or `FlowCanvas::frame_stats()`.
- **2D Comparison Matrix / 2×2 Quadrant & One-Source Multi-View switching:**
  Use `LayoutRequest::matrix(MatrixOptions::comparison(rows, cols))` or `LayoutRequest::quadrant(items)` and read `LayoutResult::matrix` (`MatrixGeometry::{bounds, row_dividers, col_dividers, cell_at_point, nearest_cell}`) to render headers, grid hairlines, and drag-drop cell reassignment. To project any `LayoutResult` (Tree, Timeline, Matrix, Force) onto a single document *without* overwriting manual whiteboard coordinates, sync the engine first (`engine.sync(&store)`), pick an existing synced node ID as `anchor`, call `engine.set_view_layout_overrides(anchor, result.try_to_view_positions(&store)?, true)`, and restore manual positions anytime with `engine.clear_view_layout_overrides(None, true)`. Prefer `try_to_view_positions` / `try_into_changes` on untrusted or extreme coordinates so collapsed-member translation overflow returns `Err(LayoutError::InvalidGeometry)`.
- **Headless SVG export (`export_svg` / `export_svg_with`):**
  Call `jellyflow::export_svg(&store, engine.view(), &SvgExportOptions::default())` (or `SvgExportOptions::dark()`, `with_scope(SvgExportScope::{AllVisible, Selection, CanvasRect, Viewport})`, and `export_svg_with` with `SvgExportCallbacks` for `SvgNodeOverride`, `SvgEdgeStyle`, `backdrop_svg`, and `foreground_svg`) on native or `wasm32`. Custom node SVG bodies replace the default `<text>` label unless you opt back in via `SvgNodeOverride::with_default_label(...)` or `with_custom_node_labels(true)`, and edge labels reuse core `resolve_edge_label_rects` de-overlap and knockout.
- **Non-destructive setters & async-host animation wrappers:**
  Prefer `set_safe_insets`, `set_input_bindings`, `set_input_preset`, `set_branch_layout_mode`, `set_grid_snap`, `set_alignment_snap`, and `set_show_bend_handles` over replacing `CanvasProfile` so active springs and drags continue smoothly. For asynchronous/SQLite-backed GPUI hosts, call the window-aware `canvas.animate_layout_from_rect_snapshot(&snapshot, window, cx)`, `canvas.spawn_layout_from(parent, nodes, window, cx)`, and `canvas.set_view_collapsed_with_animation(...)` so ticks schedule on the exact call frame.

---

## 7. Adapter Integration Recipes

### A. `jellyflow-egui` (Native Desktop & WebAssembly)

```rust,ignore
use jellyflow::{CanvasProfile, GraphStore, MiniMapPlacement};
use jellyflow_egui::{
    CanvasAppearance, CanvasTheme, EdgeStyle, EdgeStyleTarget, FlowCanvasCallbacks,
    FlowCanvasState, MiniMapNodeStyle, MiniMapNodeTarget, NodeRenderContext, ime_state,
};

// 1. Setup once (in app state):
let profile = CanvasProfile::mindmap();

let appearance = CanvasAppearance::default()
    .with_comfortable_hit_targets() // 28x28 logical min hit area on adornments, labels & host parts
    .with_minimap(MiniMapPlacement::BottomRight)
    .with_minimap_style(CanvasTheme::floating_minimap_light());

let mut canvas = FlowCanvasState::new(profile)
    .with_context_menu(true)
    .with_appearance(appearance);

// 2. Per-frame UI pass:
let ime = ime_state(ui.ctx());
if !ime.blocked {
    // Handle host-level shortcuts safely without breaking CJK composition.
}

let mut draw_node = |ui: &mut egui::Ui, store: &GraphStore<MyCard>, nc: &mut NodeRenderContext<'_>| {
    if !nc.item.shows_full_detail() {
        // Compact / Overview LOD: ALWAYS clip titles to the card width!
        let (rect, _) = ui.allocate_exact_size(nc.rect.size(), egui::Sense::hover());
        let clipped = ui.painter().with_clip_rect(rect.shrink2(egui::vec2(4.0, 0.0)));
        // ... paint compact label ...
        return;
    }
    // Full LOD card rendering:
    let (rect, _) = ui.allocate_exact_size(nc.rect.size(), egui::Sense::hover());
    let btn = ui.interact(button_rect, ui.scope_id().with(("fold", nc.id())), egui::Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    nc.nodrag_response(&btn); // Prevents starting a card drag while keeping Space-pan/Lasso working

    // Idle port hover highlight (works even when not dragging a wire):
    for port in &ports {
        let hovered = nc.is_port_hovered(port.id);
        // ... paint port dot with hover ring ...
    }
};

let mut edge_style = |_s: &GraphStore<MyCard>, _target: EdgeStyleTarget| EdgeStyle::default();

let mut minimap_style = |_s: &GraphStore<MyCard>, target: MiniMapNodeTarget| {
    if target.is_container {
        // Keep backdrop frames translucent so interior cards stay visible in the minimap!
        MiniMapNodeStyle::default()
            .with_fill(accent.gamma_multiply(0.18))
            .with_border(accent.gamma_multiply(0.45))
    } else {
        MiniMapNodeStyle::default().with_fill(accent)
    }
};

let mut cb = FlowCanvasCallbacks::new(&mut draw_node);
cb.edge_style = Some(&mut edge_style);
cb.minimap_style = Some(&mut minimap_style);
let response = canvas.show(ui, &mut store, &mut cb);

// 3. Handle response.events, context menus, selection overlays, side-panel scrubbers...
// ...

// 4. ALWAYS end the canvas block with one line:
//    - Calls `ctx.request_discard` (with repaint fallback if declined) when document/view mutated
//      after `show()` on the current frame
//    - Calls `ctx.request_repaint` while `engine.needs_visual_frame()` is active on a focused window
canvas.sync_host_mutations(ui.ctx(), &store, "Sync host canvas mutations");
```

#### `jellyflow-egui` Checklist
- **Always call `canvas.sync_host_mutations(ctx, &store, reason)`** after handling `FlowCanvasResponse`, overlays, context menus, or HUD scrubbers — checks `(viewport_id, frame_nr, pass_nr)` so it never loops on unrendered passes, falls back to `request_repaint()` if `egui` declines discard, and pauses motion repaints automatically while the window is unfocused. For payload-only edits on unversioned (`revisions() == None`) sources, call `canvas.request_resync_discard(ctx, reason)`.
- **Use `jellyflow_egui::ime_state(ctx)`** instead of scanning `i.raw.events` by hand — shares the exact same viewport-scoped IME tracker as internal canvas suppression across `Preedit`, `Commit`, `Disabled`, and temporarily unmounted frames.
- **Render hover captions outside labels via `egui::Tooltip::always_open(...)`**: `ScreenOverlay` child `Ui`s are clipped tightly to `ctx.rect`, so anything painted below `ctx.rect.bottom()` is clipped invisible.
- **Use `canvas.fit_content_avoiding_minimap(&store, padding, Some(ViewportTransition::SPRING))`** (or `fit_content_avoiding_panel(&store, panel_rect, padding, transition)`, `fit_nodes`, `fit_selection`, and `apply_layout_animated`) so fitted content stays clear of the minimap and springs start cleanly without first-frame timebase jumps.
- **Use focus & edit helpers (`canvas_id`, `has_focus`, `request_focus`, `begin_edit`, `end_edit`) and `key_sample_from_event`**: Manage inline card rename focus cleanly without reaching into private `egui::Memory` IDs, and anchor popovers safely via `place_popover_for_node` / `place_popover_at_point` / `clamp_overlay_pos`.
- **Pair `nc.nodrag_response(&resp)` with `.on_hover_cursor(CursorIcon::PointingHand)`** on interactive buttons inside cards; read `nc.is_zooming()`, `nc.is_drop_target()`, `nc.drop_intent()`, `nc.is_connecting()`, and `nc.selected_count()` for responsive card styling.
- **Do not manually scale edge widths by zoom**: `jellyflow-egui` natively applies `zoom.sqrt()` stroke scaling and semantic-preserving hover/select halos (matching `jellyflow-gpui`).
- **Use asymmetric `egui::CornerRadius`** (`{ nw: r, ne: r, sw: 0, se: 0 }`) on card header banners so top corners match the card border and bottom seams stay flush.

---

### B. `jellyflow-gpui` & `jellyflow-gpui-kit` (Native Desktop)

- **Official `gpui 0.3`:** Depend on `jellyflow-gpui` (zero `gpui-kit` deps; theme via `CanvasTheme::for_window_appearance`).
- **`gpui-kit 1.1`:** Depend on `jellyflow-gpui-kit` (`gpui-pre` default for official `gpui 0.3`, or `--no-default-features --features gpui-fast` for `gpui-fast 0.1.24`). Adds `NodeRenderContext::selectable_text`, `CanvasTheme::for_appearance(ThemeAppearance)`, and automatic text-selection arbitration with `Root`.

```rust,ignore
use jellyflow::{
    ApplyOutcome, DropCommitOutcome, DropIntent, EdgeAnchor, GraphChange,
    SpliceExpectation, verify_splice_commit,
};
use jellyflow_gpui_kit::FlowCanvas; // or `jellyflow_gpui::FlowCanvas`

// Workflow / Shader Graph presets enable `EdgeDropMode::Splice` out of the box.
// (For typed-port graphs, supply compatible `EdgeAnchor::Port(in_port)` / `out_port`!)
let canvas = FlowCanvas::new("my-canvas", store, renderer, cx)
    .with_workflow_preset() // or `.with_shader_graph_preset()`
    .with_drop_handler(|target, _view, request| {
        if let (DropIntent::SpliceEdge { edge, .. }, [node]) =
            (request.preview.intent, request.drag_roots.as_slice())
        {
            let mut batch = request.default_batch;
            batch.changes.push(GraphChange::SpliceNodeOntoEdge {
                edge,
                node: *node,
                in_anchor: EdgeAnchor::default(),
                out_anchor: EdgeAnchor::default(),
                allow_replace_existing: false,
            });
            let expected = SpliceExpectation::from_batch(target, &batch, edge);
            let outcome = target.apply_change_batch(&batch);
            let completed = matches!((&outcome, expected),
                (ApplyOutcome::Applied(receipt), Some(expected))
                    if verify_splice_commit(target, receipt, &expected));
            return DropCommitOutcome::from_apply(outcome, completed);
        }
        DropCommitOutcome::Unhandled
    });
```

#### `jellyflow-gpui` / `jellyflow-gpui-kit` Checklist
- **Occlude every floating popup, menu, and HUD:** Attach `.occlude()` and `.on_mouse_down_out(...)` to every overlay rendered above `FlowCanvas` (Quick-Add popups, context menus, floating search bars) so wheel zoom, hover picking, and clicks never bleed through to the canvas beneath.
- **Subscribe to `InputEvent::Blur` on inline node editors:** Clicking the same node's body outside a title `Input` clears `editing_node` without firing `SelectionChanged`; subscribing to `Blur` guarantees your host `rename_target` / `EditSession` suspends or commits immediately.
- **Avoid GPUI rounded-corner bleed:** GPUI `overflow_hidden()` clips to a rectangle, not `rounded(r)`. Use inset pills for thin top accent stripes (`height < radius`), and `rounded_t(px((radius - 1.0).max(0.0)))` for full-bleed header bands.
- **Wrap card controls in `ctx.nodrag(...)` and scrollable card bodies in `ctx.nowheel(...)`**, and use `ctx.is_port_hovered(pid)` for idle port hover rings.
- **Split-pane external drags:** Forward the parent container's `.on_modifiers_changed` into `canvas.sync_modifiers(...)` so stationary `Alt` toggles live merge/detach previews while a sibling pane (e.g., document reader) holds focus.
- **Focus hoist with fold compaction:** Pass `fit_after = false` to `canvas.set_focus_root(...)`, run fold compaction first, then call `canvas.fit_content_avoiding_minimap(padding, transition, window, cx)` (or `canvas.fit_view(...)`) so the camera frames compacted bounds rather than uncompacted `doc_pos`.
- **Switch branch layouts, splice wires & paint world paths cleanly:** Use `canvas.set_branch_layout_mode(orientation, cx)` instead of replacing the entire `CanvasProfile` (preserves active animations), attach `.with_edge_splice_resolver(...)` for typed wire splicing, paint `PathCommand` slices via `CanvasPaintContext::paint_path_commands(...)`, call `canvas.toggle_view_collapsed(...)`, anchor floating overlays via `place_popover_for_node` / `place_popover_at_point` / `clamp_overlay_pos`, translate keystrokes with `key_sample_from_keystroke`, and prefer `canvas.with_engine_mut(cx, |engine, source| ...)` when invoking `jellyflow-mindmap` helpers so OS `reduce_motion` stays synced automatically.

---

## 8. Fluid Camera Physics, Wheel Routing, Reveal Outcomes & Performance

1. **Start with the scenario defaults**
   `CanvasProfile::mindmap()` already uses fluid motion. Use `with_motion_preset(MotionPreset::Fluid)` to give another profile the same response. Mark pre-smoothed wheel input with `WheelSample::with_pre_smoothed(true)`. See [motion and the last frame](#motion-and-the-last-frame) for timer and repaint ownership.
2. **Explicit scroll-wheel preferences (`WheelMode`):**
   `InputBindings::wheel_mode` is the single source of truth — physical `WheelSource` never silently overrides an explicit user preference:
   - `WheelMode::AUTO` (`InputPreset::Auto`, default for spatial/mindmap/workflow profiles): mouse wheels zoom, precision trackpads/touch pan, unknown sources pan (`WheelMode::auto_prefer_zoom()` falls back to zoom).
   - `WheelMode::Zoom` (`InputPreset::Mouse` / `Blueprint`): scroll always zooms regardless of device (`Shift+scroll` pans).
   - `WheelMode::Pan` (`InputPreset::Trackpad`): scroll always pans regardless of device (`Ctrl/Cmd+scroll` zooms).
3. **Truthful reveal outcomes (`RevealOutcome` & `RevealPlan`):**
   `RevealOutcome::Unchanged` / `Revealed` indicate `0 px` remaining clip; `RevealOutcome::Partial` indicates the target **is visible** (`outcome.is_visible() == true`) with some remaining clip (including oversized cards already at their optimal split-pane edge); `RevealOutcome::Blocked` is reserved strictly for `0 px` visible / fully occluded targets; `plan.is_constrained()` reports whether `ViewportConstraints` clipped the requested pan.
4. **Distinguish initial silent fit from user-triggered Fit View:**
   Pass `transition = None` on the very first layout frame so the canvas opens settled, and `Some(ViewportTransition::SPRING)` when the user clicks **Fit View** or switches layout modes.
5. **Lost-viewport recovery:**
   Poll `canvas.is_content_offscreen()` in GPUI (or `canvas.is_content_offscreen(&store)` in `egui`, both zero allocation) to reveal a calm `"Back to content"` pill wired to `canvas.back_to_content(...)`.
6. **Deterministic port ordering & live compatibility:**
   Order ports by explicit `slot: u16` (never `PortId` UUID order). Read `ctx.port_compatibility(port_id)` during drags; core skips compatibility work at rest and reuses cached cycle reachability while connecting.
7. **Keep `EdgeStyle::animated` opt-in & verify zero idle ticks:**
   `CanvasEngine::needs_tick()` returns `false` the instant springs, inertia, and drag auto-pan settle. Never call `request_repaint()` unconditionally in a loop.
8. **Multi-window tight-tree reflow:**
   Opt in to `ReflowPolicy::LocalSlackFirst` (`policy.with_reflow(ReflowPolicy::LocalSlackFirst)`) when you want local sibling slack to absorb card growth with zero unrelated branch drift (`ReflowPolicy::default()` is `KeepRoot`). Inspect `MindmapPlan::reflow_impact` (`max_displacement_screen_px(zoom)`) when coordinating sibling windows, falling back to `ReflowPolicy::KeepRoot` + per-window `compensate_world_shift` (`CanvasEngine::compensate_world_shift` / `FlowCanvas::compensate_world_shift` / `FlowCanvasState::compensate_world_shift`) if needed.

---

<a id="v018-host-recipes"></a>

## v0.18 host recipes

The [executable v0.18 recipes](../crates/jellyflow/tests/core_contracts/best_practices_v018.rs), 19-workload [zero-alloc frame gate](../crates/jellyflow/tests/zero_alloc_frame.rs), [tactile craft suite](../crates/jellyflow/tests/core_contracts/handle_craft.rs), and v0.18 adapter suites ([layout](../crates/jellyflow-layout/tests/blackbox_v018.rs), [GPUI](../crates/jellyflow-gpui/src/shared/canvas/tests/v018.rs), [egui](../crates/jellyflow-egui/tests/adapter_smoke/v018.rs)) verify every contract below against the public crate boundary.

### Zero-allocation frame loop, `CanvasWake`, and shared `jellyflow::paint` primitives

Custom renderers and host event loops reuse caller-owned `MountPlan`, `FramePlan`, and `StrokeWalkScratch` buffers across frames, advance animations read-only via `engine.tick(&source, dt)`, fold multiple turns with `CanvasEffects::merge`, and drive repaint/timers from the single orthogonal `engine.wake_demand() -> CanvasWake`.

```rust
use jellyflow::{
    CanvasEffects, CanvasEngine, CanvasWake, EdgeMarkerKind, FinishFrameStatus, FramePlan,
    GraphSource, MountPlan, NodeMeasurementRef, StrokeWalkScratch, ViewSize,
    for_each_shaft_segment, resolve_edge_stroke_interval,
};

struct HostFrameLoop {
    mount: MountPlan,
    frame: FramePlan,
    scratch: StrokeWalkScratch,
}

impl HostFrameLoop {
    fn step<'m, S: GraphSource + ?Sized>(
        &mut self,
        engine: &mut CanvasEngine,
        source: &S,
        viewport_size: ViewSize,
        dt_secs: f32,
        measurements: &[NodeMeasurementRef<'m>],
    ) -> (CanvasEffects, CanvasWake, FinishFrameStatus) {
        let mut effects = engine.take_pending_effects();
        if engine.wake_demand().motion.needs_visual_frame() && dt_secs > 0.0 {
            effects.merge(engine.tick(source, dt_secs));
        }

        engine.begin_frame_into(source, viewport_size, &mut self.mount);
        let status = engine.finish_frame_into(
            source,
            &mut self.mount,
            measurements,
            &mut self.frame,
        );

        // Project each pre-refined edge polyline and walk visible shaft spans with 0 allocations.
        let zoom = self.frame.viewport.zoom;
        for edge in self
            .frame
            .edge_plan
            .resting_edges
            .iter()
            .chain(&self.frame.edge_plan.elevated_edges)
        {
            if let Some(total_len) = self.frame.project_edge_stroke_into(edge, &mut self.scratch)
                && let Some(interval) = resolve_edge_stroke_interval(
                    total_len,
                    0.0,
                    0.0,
                    zoom,
                    1.0,
                    EdgeMarkerKind::None,
                    EdgeMarkerKind::ArrowClosed,
                )
            {
                for_each_shaft_segment(interval.shaft, &self.scratch.gaps, |_span| {
                    // Emit arc-length span from `self.scratch.screen_segments` to your renderer.
                });
            }
        }

        (effects, engine.wake_demand(), status)
    }
}
```

- **Orthogonal wake handling**: Repaint immediately when `wake.redraw || wake.motion.needs_visual_frame()`, and independently arm/update a single timer whenever `wake.settle` returns `Some(ViewportSettleWake { generation, delay_secs, .. })`.
- **Shared primitives**: Reuse `resolve_edge_ink` (`ResolvedEdgeInk<C>`, `EdgeInkPalette<C>`, `EdgeInkInput<C>`), `prepare_edge_stroke_into` (`PreparedEdgeStroke`, `EdgeStrokePrepareOptions`), `BackgroundPattern::sanitized()`, `RibbonMeshBuilder` (with optional per-point half-width), `GradientBandBuilder`, `DropPreviewScene`, `InteractionOverlayScene`, `EdgeLabelPass` (2-phase measurement + de-overlap + `FrameHits` registration), `build_vignette_trapezoids`, and `walk_even_odd_scanlines` from `jellyflow::paint`, `jellyflow::stroke`, and `jellyflow::grid`, alongside crate-root `jellyflow::resolve_marker_shape`, so custom backends match GPUI, egui, and SVG export pixel-for-pixel.
- **Deterministic frame budgets**: Configure `engine.set_frame_budget_policy(FrameBudgetPolicy::default())` and inspect `engine.diagnostics().frame_protocol` (`FrameProtocolCounters`) on demand to catch stale mounts or budget hits during profiling.

### Read-only projected views (`ProjectedView`) and stamped layout installation

When a pane renders a read-only projected tree or outline over shared freeform cards, enable `LayoutCoordinatePolicy::ProjectedView` (or start from `CanvasProfile::projected_mindmap()` / `CanvasProfile::projected_outline()`). Dragging dispatches semantic reparent/reorder intents without emitting `GraphChange::MoveNodes` to the document, while container framing stays pane-local in `view_container_rect_overrides`.

```rust
use jellyflow::{CanvasEffects, CanvasEngine, GraphSource, NodeId};
use jellyflow_layout::{
    LayoutGeometry, LayoutRequest, LayoutScratch, PatchMode, TreeMode, ViewLayoutScope,
    layout_stamped_with_scratch,
};

fn refresh_projected_pane<S: GraphSource + ?Sized>(
    source: &S,
    engine: &mut CanvasEngine,
    root: NodeId,
    scratch: &mut LayoutScratch,
) -> Result<CanvasEffects, jellyflow_layout::LayoutError> {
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

- Start from `CanvasProfile::projected_mindmap()` or `CanvasProfile::projected_outline()` to bundle `LayoutCoordinatePolicy::ProjectedView`, derived branch routing, and sensible mindmap defaults. Scope-layered projected container rects, routes, and transient hulls live inside `CanvasView`, so they reset on document switch, clone cleanly with the pane, and drop automatically with `CanvasEngine`.
- For persistent layout edits, call `jellyflow_layout::apply_stamped_layout_to_engine(engine, target, stamped, animate)`. For mindmap edits, prefer `jellyflow_mindmap::apply_mindmap_plan_to_engine` to commit the `MindmapPlan`, sync locally via `sync_local_receipt_selecting`, compensate world shift, animate, and drain returned `MindmapCommitReport` effects in one call.

### SWR raster caching (`SwrRasterCache` / `RasterSlot` / `CachedRasterSlot`) and ink-ready seams

Keep heavy rasterized node payloads (PDF snippets, math/diagram bitmaps, thumbnails) responsive across smooth zoom springs by freezing live re-rasterization while zooming and re-rendering at crisp DPI once `ViewportSettled` arrives:

- **Headless / custom renderer / egui**: Use `jellyflow::RasterSlot<K, V>` (built on `SwrRasterCache<K, V>`). It exposes read-only `peek` during camera/zoom freeze (never evicting warm entries), single-source `in_flight` deduplication, `cancel()` generation invalidation so late completions cannot clobber retries, and `complete()` commits.
- **GPUI / GPUI Kit**: Use `CachedRasterSlot` (`CachedRasterSlot::for_canvas(...)`, a thin wrapper over `jellyflow::RasterSlot`) directly inside your `NodeRenderer`; it reads `canvas.viewport().zoom`, freezes requests while `canvas.is_zooming() || canvas.is_camera_active()`, preserves stale textures on `cancel()`, and returns a `RasterRequest` for your async task to complete and trigger `cx.notify()`.
- **Ink / pen & minimap overlays**: Set `PointerSample::pressure` (`Some(p)`) when forwarding stylus input into `ToolMode::Custom` (`CustomPointerEvent::pressure`), triangulate variable-width strokes with `RibbonMeshBuilder`, expand camera/minimap bounds via `set_extra_content_bounds(Some(bounds))`, and paint world-space ink or timeline overlays into the minimap via `with_minimap_overlay_painter` (both GPUI and egui).

### Tactile handles, click-to-create wires, custom drop zones, and `KeymapOverrides`

```rust
use jellyflow::{
    CanvasEngine, CanvasKeyAction, CanvasProfile, ConnectTriggerMode, KeyBinding, KeyChord,
    KeymapMode, KeymapOverrides, LogicalKey, ModifiersState, ResizeHandleStyle,
};

fn configure_ergonomics() -> CanvasEngine {
    let mut profile = CanvasProfile::spatial_hypertext();
    // 4 visible corners + invisible +-4 px edge resize bands (default in v0.18).
    profile.scene.resize_handle_style = ResizeHandleStyle::CornersWithEdgeHit;
    // Short click on a connect handle emits CanvasEvent::ConnectHandleClicked; drag wires normally.
    profile.connection.node_handle_trigger = ConnectTriggerMode::ClickEmitOrDrag;

    let mut engine = CanvasEngine::new(profile);
    // Customize shortcuts on the engine without breaking Copy on CanvasProfile.
    let mut overrides = KeymapOverrides::new().with_mode(KeymapMode::Default);
    overrides.bind(
        KeyChord::new(
            LogicalKey::Char('k'),
            ModifiersState::new(false, false, false, false, true),
        ),
        KeyBinding::Action(CanvasKeyAction::ToggleCollapse),
    );
    engine.set_keymap_overrides(overrides);
    engine
}
```

- **Connect handle visuals**: Both adapters default to two-stage progressive handles (`3.5 px` resting dot -> `7.5 px` filled hover circle with `+` or directional arrow via `CanvasChromeStyle::with_connect_handle_visual_style` and `with_connect_handle_hover_glyph`). All handles and offscreen indicators automatically cull against `occluders`, the minimap rect, LOD, and `< 72 px` small-card thresholds.
- **Blank-canvas wire drops & custom drop zones**: Pass a `WireDrop` to `plan_wire_drop_creation(source, view, &wire_drop, WireDropPlanOptions::default())` to get a collision-free placement + stamped connection `WireDropPlan`. Register host drop targets as `CustomDropRegion`s to receive `DropIntent::CustomRegion { region, anchor }` inside `DropHandler`.
- **Direct semantic dispatch**: Route menu items or custom host key resolvers directly through `CanvasInput::KeyBinding(...)`, `engine.dispatch_key_binding(...)`, or `engine.dispatch_with_key_resolver(...)`.

---

## v0.17 host recipes

The [executable v0.17 recipes](../crates/jellyflow/tests/core_contracts/best_practices_v017.rs) and black-box external-host contract suites ([core](../crates/jellyflow/tests/core_contracts/v017_blackbox_host.rs), [layout](../crates/jellyflow-layout/tests/blackbox_v017.rs), [mindmap](../crates/jellyflow-mindmap/tests/blackbox_v017.rs), [GPUI](../crates/jellyflow-gpui/src/shared/canvas/tests/blackbox_v017.rs), [egui](../crates/jellyflow-egui/tests/adapter_smoke/blackbox_v017.rs)) compile and run against the public crate boundary without `GraphStore` or a direct `rustc-hash` dependency.

### Implement a controlled store

Keep your SQLite or CRDT model authoritative. Expose a synchronous `GraphSource` over a consistent snapshot. Return a stable `source_id()` and supply a fresh value from `instance_id()` for each loading. All panes editing that loading share the same `DocumentKey`. Publish `GraphRevisions` for topology, geometry and content. For a flat port table, implement `for_each_port` including disconnected ports. Advertise `index_capabilities().node_ports` only with an efficient `for_each_node_port`. Consumers call `visit_node_ports` in either case.

Capture `ChangeBatch::new(changes).with_stamp(DocumentStamp::of(source))` when planning. Use `with_geometry_stamp` or `with_content_stamp` for additional inputs the planner read. At commit, `validate` checks the editing policy and revision guards. For authorized remote updates, `validate_preconditions` checks identity and revisions independently of local edit permissions.

The following wrapper adapts a versioned backend. Implement `Records` on your source. Its `write` method must recheck the guards in the transaction, insert any pending nodes, apply the batch and publish the new snapshot atomically. Return `Ok(None)` for a no-op and roll back on error. This example uses string payloads for new mindmap nodes.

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

- **Payloads and history.** Populate `ContentDelta::nodes`, `edges` and `port_nodes` with the affected IDs. The last list holds node IDs. Use `with_full_resync(true)` if precise changes are unavailable. Return `UndoOutcome::Applied` with the replay receipt or `UndoOutcome::Empty` when exhausted. Include `skipped_conflicted` in either case and handle `CanvasEvent::UndoConflict` even after a successful replay.
- **Clipboard.** Add clipboard methods to the `GraphCommandTarget` implementation when enabling these commands. Override `cut_selection` to stage a `GraphFragment`, validate and delete all selected nodes, then publish the fragment only on success. The default implementation copies first. Return `PasteOutcome::Committed { receipt, nodes, edges }` from paste or duplication when existing records also change. List the inserted nodes and edges for `ClipboardPasted`. The engine selects the inserted nodes. Include all changes in the receipt. Return `PasteOutcome::Unhandled` to allow native fallback.
- **Drops.** Call `try_plan_external_mindmap_drop(source, view, request, policy, scratch, external)`. Pass a returned plan to `apply_mindmap_plan_to(target, &plan)`. Propagate errors and delegate only on `Ok(None)`. The simpler `plan_external_mindmap_drop` maps errors to `None` too.
- **Notifications.** In GPUI, observe `FlowCanvasEvent::DocumentCommitted { document, receipt, origin }` before source refresh. In egui, drain `FlowCanvasResponse::committed_receipts` in order, including commands issued between frames. Deliver each matching transition to sibling engines with `sync_remote_receipt` or its animated variant while the source reflects that revision. If the source has advanced past the chain, synchronize current state. Process `MeasurementDelta` separately for pane-local reflow.

### Share a document across panes

Keep the following egui states for the lifetime of the split. Pass the same target to each pane in turn. Use a stable salt even when sibling controls appear or disappear.

```rust
use jellyflow::TabNavigationPolicy;
use jellyflow_egui::FlowCanvasState;

fn split() -> [FlowCanvasState; 2] {
    ["board", "outline"].map(|pane| {
        let mut state = FlowCanvasState::default().with_id_salt(pane);
        state.set_tab_navigation_policy(TabNavigationPolicy::ExitAtBoundary);
        state
    })
}
```

`CycleNodes` keeps Tab inside the canvas. `ExitAtBoundary` lets it leave at the ends. `Host` delegates traversal. If a delayed edit completes while another input owns composition, call `state.end_edit_with_policy(ctx, EndEditFocusPolicy::Preserve)` in egui or `canvas.end_edit_with_policy(EndEditFocusPolicy::Preserve, window, cx)` in GPUI. Use `RestoreIfOwned` for conditional focus restoration. Call `cache.sync_document(source.document_key())` before reusing a GPUI `NodeViewCache` after a reload.

Use `CanvasEngine::undo`, `cut_selection`, `paste_graph_clipboard` and `duplicate_selection` for explicit commands. With `HostShortcutPolicy::EmitEvent`, route each `ShortcutRequested` once. GPUI's `paste_clipboard` and `duplicate_selection` also honor this policy, so dispatch the delegated action directly to the engine or store. Share graph clipboard data by document. egui tracks native copy generations internally and GPUI compares native fingerprints across panes.

For a local solve, synchronize the pane before capturing geometry. Keep a separate job ID per pane when requests can overtake one another. A document stamp alone cannot distinguish two panes or two solver configurations.

```rust
use jellyflow::{CanvasEngine, GraphSource, NodeId};
use jellyflow_layout::{
    LayoutError, LayoutGeometry, LayoutRequest, PatchMode, StampedLayoutResult, ViewLayoutPatch,
    ViewLayoutScope, layout_stamped,
};

fn solve<S: GraphSource + ?Sized>(
    source: &S, pane: &mut CanvasEngine, request: LayoutRequest,
) -> Result<StampedLayoutResult, LayoutError> {
    pane.sync(source);
    let geometry = LayoutGeometry::from_view(source, pane.view());
    layout_stamped(source, &request.with_geometry(geometry), Some(pane))
}

fn install<S: GraphSource + ?Sized>(
    source: &S,
    pane: &mut CanvasEngine,
    root: NodeId,
    solved: &StampedLayoutResult,
) -> Result<bool, LayoutError> {
    if !solved.is_fresh_for(source, Some(pane)) {
        return Ok(false);
    }
    let patch: ViewLayoutPatch = solved.result.to_view_layout_patch(source)?;
    patch.apply_to(pane, source, ViewLayoutScope { root }, PatchMode::ReplaceScope, true);
    Ok(true)
}
```

For worker execution, capture `DocumentStamp::of(source)`, `pane.view().revisions().geometry`, `pane.pane_id()`, and `LayoutGeometry::from_view(source, pane.view())` alongside an immutable source snapshot and the request. Wrap the returned solve with `StampedLayoutResult::new(result, stamp, Some(generation), Some(pane_id), geometry)` using those original values. Recompute on `Ok(false)`. Track any extra content dependencies yourself. Use `try_into_batch(source)` for a persistent change after the pane check. For routing alone, `StampedEdgeRouteResult::try_install_routes` validates and installs the routes together.

### Tune motion and frame a narrow mindmap

Apply the host preference through `set_host_reduce_motion_with_effects`. Keep `set_reduce_motion_with_effects` for the system setting. Clearing `host_reduce_motion` leaves `system_reduce_motion` intact. Use `is_motion_disabled()` for custom animated paint. To ignore small releases while keeping a long glide, raise the launch speed and keep the stop speed low. Both are in logical pixels per second.

```rust
use jellyflow::{
    CanvasEffects, CanvasEngine, FocusOptions, GraphSource, NodeId, PanInertia,
    ViewportAnchor, ViewportTransition,
};

fn configure(engine: &mut CanvasEngine, reduce: bool) -> CanvasEffects {
    let mut motion = engine.profile().motion;
    motion.pan_inertia = Some(PanInertia::default().with_launch_speed(240.0).with_stop_speed(12.0));
    let mut effects = engine.set_motion_profile_with_effects(motion);
    effects.merge(engine.set_host_reduce_motion_with_effects(reduce));
    effects
}

fn frame_branch<S: GraphSource + ?Sized>(
    engine: &mut CanvasEngine, source: &S, root: NodeId, show_children: bool,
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

Set the current viewport size and safe insets before framing. The example fits the root and visible children or puts the selected root one quarter across the safe area. Set `CameraSettings::default_focus_min_zoom` for a profile-wide floor or `FocusOptions::with_min_zoom` for one request. With both unset, focus keeps the current zoom within camera limits. For a preview, plan `RevealTarget::BranchSubtree { root, max_depth: Some(1) }`.

- Check `is_camera_active()` for movement and `is_viewport_settling()` for a pending wake after movement stops. A divider resize alone leaves `viewport_motion_kind()` idle. Use `is_layout_transition_active()` and `is_drag_preview_animating()` to distinguish reflow from a provisional drop.
- Honor `needs_visual_frame()` and the [settle timer](#motion-and-the-last-frame) independently. GPUI suspends hidden-window callbacks and resumes on visibility changes. Use `settle_animations()` before a stable capture and `cancel_active_gesture()` when abandoning a drag. Process capture changes, events and the final redraw from the returned effects.
- Use `set_view_collapsed_to_depth` to limit branch detail, `expand_all_view_folds` to open branches and containers, and `clear_view_fold_overrides` to restore authored folds. Use `select_subtree` for descendants or `select_container_members` for nested members. Both respect visibility and selection permissions. Use `select_all` for every selectable node in the view.

### Localize AccessKit, CJK cards and SVG

Both adapters accept an `Rc<dyn CanvasA11yFormatter>` through `with_a11y_formatter`. Override the messages your host localizes. This egui example supplies a minimap announcement and two static drop captions. Replace the English strings with catalog entries for the active locale.

```rust
use jellyflow::{AxisSize, CanvasA11yFormatter, MiniMapA11ySummary, NodeSizing};
use jellyflow_egui::{CanvasAppearance, DropPreviewLabels, FlowCanvasState};
use std::rc::Rc;

struct Labels;
impl CanvasA11yFormatter for Labels {
    fn minimap_label(&self, s: MiniMapA11ySummary) -> String {
        format!("Overview, {} nodes, {:.0}% zoom", s.total_nodes, s.zoom * 100.0)
    }
}

fn reading_pane() -> (FlowCanvasState, NodeSizing) {
    let appearance = CanvasAppearance::default()
        .with_lock_simplified_lod_size(true)
        .with_drop_preview_labels(DropPreviewLabels { child: "Add child", detach: "Detach" });
    let state = FlowCanvasState::default()
        .with_appearance(appearance)
        .with_a11y_formatter(Rc::new(Labels));
    let mut sizing = NodeSizing::auto();
    sizing.width = AxisSize::range(Some(180.0), Some(320.0));
    (state, sizing)
}
```

Apply `node.with_sizing(sizing)` to full-detail cards and install fonts covering the document languages. egui wraps CJK text within `AxisSize::Range` before measuring automatic height. Keep `CanvasAppearance::lock_simplified_lod_size` enabled for compact and overview cards. Call `skip_port_measurement()` when a placeholder omits ports so the last complete measurement survives.

The visible minimap exposes a named `Role::Group`. GPUI exposes `minimap_focus_handle()` for keyboard focus. For accessible lock labels use the stored `node.locked` value. Read `can_drag` and `can_resize` separately for available actions.

Use `export_svg_with_fonts` in egui or `export_svg_in_window` in GPUI for native metrics. For headless export, supply an `SvgTextMeasurer` that returns the width of one line in canvas units. Use the same font and fallback families as the card renderer.

```rust
use jellyflow::{
    CanvasView, GraphSource, SvgExportCallbacks, SvgExportOptions, SvgTextDirection,
    SvgTextMeasurer, export_svg_with,
};

fn snapshot<S: GraphSource + ?Sized>(
    source: &S, view: &CanvasView, measure: &SvgTextMeasurer<'_>,
) -> String {
    let options = SvgExportOptions::default()
        .with_lang("ja")
        .with_direction(SvgTextDirection::Auto);
    let callbacks = SvgExportCallbacks::new().with_measure_text(measure);
    export_svg_with(source, view, &options, &callbacks)
}
```

<a id="v016-host-recipes"></a>

## Frame scheduling, editing and remote synchronization

The [executable recipes](../crates/jellyflow/tests/core_contracts/best_practices_v016.rs) use the crate-root imports shown below and the default unit payloads. Run `cargo nextest run -p jellyflow --all-features --locked --test core_contracts best_practices_v016`. The adapters already drive their engines. Their [egui contracts](../crates/jellyflow-egui/tests/adapter_smoke/wave2b.rs) and [GPUI contracts](../crates/jellyflow-gpui/src/shared/canvas/tests.rs) exercise accessibility, remote sync and click-through overlays. Use the scheduling code below when you own the event loop.

### Motion and the last frame

| Start with | Default `MotionPreset` | Typical use |
| --- | --- | --- |
| `CanvasProfile::mindmap()` or `mindmap_derived()` | `Fluid` | Follow a branch through reflow |
| `spatial_hypertext()`, `workflow()` or `shader_graph()` | `Snappy` | Keep frequent edits responsive |
| Any profile with `with_motion_preset(MotionPreset::Instant)` | `Instant` | Immediate presentation or deterministic capture |

Keep constraints, zoom range, fit padding and safe insets on `CameraSettings`. Configure inertia with `profile.motion.pan_inertia` and wheel smoothing with `profile.motion.wheel_zoom_smoothing`, an `Option<ViewportTransition>`. Start with `MotionProfile::snappy()` or `MotionProfile::fluid()`, customize the channels, then call `CanvasEngine::set_motion_profile_with_effects`. Forward its events and redraw so an instant profile can finish an in-flight camera move. Forward OS preference changes through `set_reduce_motion_with_effects` and process the returned redraw. Enabling reduced motion snaps active motion and clears fades together. `effective_motion()` returns the instant projection until the preference clears.

1. After dispatch, honor `redraw` even on the last frame. Request another animation callback while `needs_visual_frame()` is true. `needs_tick()` covers camera, layout, preview and drag auto-pan only. Hover and exit fades can still need time after it goes false.
2. On a callback, advance once using elapsed seconds, apply the effects, then mount, measure and finish the frame. Positive finite steps are capped at 50 ms. The sample uses the default input context for headless ticks.
3. Call `set_viewport_size` before checking `pending_viewport_settle_wake()`. The first positive finite size establishes the baseline. Later positive-to-positive resizes share the camera debounce, even with unchanged pan and zoom. Deliver zero-delay wakes immediately. For a positive delay, arm one timer for `wake.delay_secs`, replace it when the generation changes and cancel it on `None`. Preserve the original deadline across unrelated paints. Deliver the captured wake even if animation is idle. Handle `CanvasEvent::ViewportSettled` returned by `on_viewport_settle_timer_elapsed_for` and repaint when requested so frozen measurements can resume.

```rust
use jellyflow::*;

fn advance(
    engine: &mut CanvasEngine,
    store: &mut GraphStore,
    dt_secs: f32,
) -> Option<CanvasEffects> {
    engine.needs_visual_frame().then(|| {
        engine.dispatch(
            store,
            CanvasInput::Tick { dt_secs },
            InputContext::default(),
        )
    })
}

fn timer_fired(engine: &mut CanvasEngine, wake: ViewportSettleWake) -> CanvasEffects {
    engine.on_viewport_settle_timer_elapsed_for(wake.generation)
}
```

Paint `FramePlan::exiting_nodes` and `exiting_edges` as non-interactive vector shells. The internal `ExitingScene` reprojects world geometry during camera movement. Only mounted live cards go to the host `NodeRenderer`, so a deleted ID needs no payload lookup or placeholder widget.

### Dense workflows and keyboard navigation

```rust
use jellyflow::*;

fn workflow() -> CanvasProfile {
    let mut profile = CanvasProfile::workflow();
    profile.scene.side_anchor_fan_out = SideAnchorFanOutPolicy::balanced();
    profile.scene.parallel_edge_spacing = 12.0;
    profile.scene.edge_crossings = EdgeCrossingPolicy::subtle();
    profile.scene.offscreen_indicators = OffscreenIndicatorPolicy::standard();
    profile.bindings.arrow_key_mode = ArrowKeyMode::SpatialOnly;
    profile.bindings.auto_reveal_keyboard_selection = true;
    profile
}
```

All three scene policies default to off. Enable them independently.

- **Fan-out** helps when several peers share a centered side anchor or nearest-side floating anchor. `SideAnchorFanOutPolicy::balanced()` assigns a slot per peer. `parallel_edge_spacing` separates wires within a parallel group in canvas units. Ports and explicit off-center ratios keep their locations.
- **Crossings** help distinguish overlapping wires from junctions. `EdgeCrossingPolicy::subtle()` requests 10 px gaps on lower strokes, capped at 256 crossings. Picking follows the continuous route. Leave gaps off when tracing is unnecessary or many visible bounds overlap.
- **Indicators** help recover distant cards on large boards. `OffscreenIndicatorPolicy::standard()` clusters directions within 48 px and shows up to eight indicators. Use the `Active` variant with `selected_only` for selection recovery.

Choose `ArrowKeyMode::BranchOrSpatial` for tree navigation with spatial fallback on cards outside the branch hierarchy, `SpatialOnly` for a geometric search, or `NudgeSelection` for editing with plain arrows. Spatial search favors short facing-edge gaps inside a 60° cone, then tries the forward half-plane. Shift+Arrow nudges quickly. Alt+Up and Alt+Down invoke `CanvasKeyAction::NavigateUpstream` and `NavigateDownstream`. Use `[` and `]` for `CycleLineagePeer` in reverse and forward order. `auto_reveal_keyboard_selection` brings the destination into view. Show the focus ring when `engine.keyboard_focus_visible()` is true.

For WCAG AAA semantic colors, choose the adapter's `CanvasTheme::high_contrast_light()` or `CanvasTheme::high_contrast_dark()` and pass the palette to `CanvasAppearance::with_theme`. Verify custom card text against its actual background. In GPUI use `node_renderer_mut` and call `ctx.set_accessible_label(title)` on each mount. Use `format_node_item_a11y_label` for mounted items. Blank titles fall back to `Node {id}` and the label includes fold, selection, muted and locked state. Use `format_selection_announcement_for` to count structural and authored edges together. Announce selection changes once per event. Customize announcements with [`CanvasA11yFormatter`](#localize-accesskit-cjk-cards-and-svg).

### Arrange a selection and group it

Plan from a synchronized view. Each successful batch below creates its own undo step. Recompute after each commit so the next operation sees current sizes and stamps. A planner can return `None` when nothing is eligible or needs to change. Size matching respects minimum sizes and axis constraints.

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
    let widths = plan_match_size(
        store,
        view,
        &policy,
        ids,
        MatchSizeAxis::Width,
        MatchSizeTarget::Max,
    );
    apply_plan(store, view, widths)?;
    let top = plan_align_nodes(store, view, &policy, ids, AlignAxis::Top);
    apply_plan(store, view, top)?;
    let gaps = plan_distribute_nodes(store, view, &policy, ids, DistributeAxis::Horizontal);
    apply_plan(store, view, gaps)?;
    Ok(store.group_into_container(view, ids, [12.0; 4], |plan| {
        Node::container_frame("group", plan.bounds, ())
    })?)
}
```

`GraphStore::group_into_container` creates the frame and attaches its direct members in one additional undo step. Padding is left, top, right, bottom in canvas units. Use `GraphStore::ungroup_container` to promote direct members and remove the frame in one undo step. Controlled hosts can apply the stamped `plan_ungroup_container` batch instead. Nested descendants retain their immediate parents.

Forward Shift on resize pointer samples. For both corner and edge handles the engine constrains a single proportional scale, including during group resize. Use the presented rectangles for previews and let the engine commit once on release. Independent width and height clamps in the host would distort the aspect ratio.

### Apply an asynchronous SQLite or CRDT delta during a drag

Resolve authorization, replica ordering and conflicts in the host. Send the accepted delta to the thread owning the store. Keep the same store and engine, already synchronized to the preceding revision. The following functions are ready to copy together. The move represents an accepted absolute position for the current document. For a delayed conditional edit, carry the original stamped batch from planning time. Use `with_source_id` and `with_expected_instance_id` to protect against document replacement, and `with_expected_geometry_rev` for a move based on observed geometry.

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
    let outcome = if redo {
        store.redo_receipt()
    } else {
        store.undo_receipt()
    };
    match outcome {
        UndoOutcome::Applied {
            skipped_conflicted, ..
        } => {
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

- Call `receive` once per delta, before ordinary observer refreshes or the next pointer event. Process returned `CanvasEffects`, including capture release, events and redraw. `None` means no write. On a genuine `CommitError::StaleRevision` reload or replan against current data. Preserve the original guards until then.
- `try_remote_transaction_receipt` supports compound updates including `GraphTransaction::add_edge` with a supplied ID. `apply_remote_batch` checks supplied stamps. Both bypass interactive permissions and preserve local undo and redo stacks. Reserve them for trusted input.
- `sync_remote_receipt_animated` advances valid gesture stamps and animates eligible peers. A disjoint move leaves the dragged node under the pointer. Removing or hiding its target can cancel capture. Use `sync_remote_receipt` for immediate presentation. With adapter-owned engines use `FlowCanvasState::sync_remote_receipt_animated` with source and receipt, or GPUI `FlowCanvas::sync_remote_receipt_animated` with receipt, window and context.
- Invoke `replay` for a **local** history command after ending the gesture. Refresh the view and display its message. `UndoOutcome::Applied` can skip newer conflicting entries before replaying an older one. `Empty` can also report skips. A surviving field can be restored over a newer remote value. Applications requiring replica-wide undo should coordinate that policy upstream.

### Inspect frame cost on demand

Before reusing spatial indexes, check `CanvasView::is_spatially_synced_with` or `CanvasEngine::is_spatially_synced_with`. A different document, unknown revisions or changed topology or geometry require synchronization. Content-only changes preserve spatial freshness.

Pull `engine.diagnostics()` only when the inspector is open. `CanvasDiagnostics::last_frame` describes the last completed frame, while `needs_tick` on the snapshot breaks down current physical and optical work. Inspect `last_sync_kind`, `cached_routes` and `dirty_edges` when a pan appears to trigger routing. Leave the overlay off and skip polling for zero idle work.

```rust
use jellyflow::*;

#[test]
fn diagnostics_are_pull_only() {
    let engine = CanvasEngine::default();
    let snapshot: CanvasDiagnostics = engine.diagnostics();
    assert!(snapshot.last_frame.is_none());
    assert!(!snapshot.needs_tick.needs_visual_frame());
    assert!(DebugOverlayOptions::hud().is_active());
    assert!(DebugOverlayOptions::all().is_active());
    assert!(!DebugOverlayOptions::Off.is_active());
    assert_eq!(snapshot, engine.diagnostics());
}
```

Pass `DebugOverlayOptions::hud()` for counters, `DebugOverlayOptions::all()` for geometry and hit regions, or `DebugOverlayOptions::Off` to disable the pass. Use `canvas.set_debug_overlay(options)` on egui's `FlowCanvasState` and `canvas.set_debug_overlay(options, cx)` on GPUI's `FlowCanvas`. For a custom adapter, call `CanvasEngine::build_debug_overlay_scene` after registering host hits. Supply the measured label rectangles and paint the resulting `DebugOverlayScene` without layout or hit targets. The `egui-studio` playground reserves Alt+L or F12 for the bottom-bar **Lab** drawer and Shift+F12 for the HUD. These shortcuts belong to the example host.

---

## 9. Common Pitfalls & Anti-Patterns

| Don't | Do Instead |
| --- | --- |
| Check `!item.accepts_canonical_measurement()` to hide card bodies or fold buttons | Use `item.shows_full_detail()` for card bodies and `item.accepts_adornments()` for fold buttons/tooltips |
| Call `toggle_view_collapsed` then `sync_fold_compaction` manually | Call `jellyflow_mindmap::toggle_fold_compacted` with `CompactionOptions` |
| Call animated `sync_fold_compaction(..., true)` before `animate_layout_from_rect_snapshot(&before)` | Call `jellyflow_mindmap::sync_and_animate_from_snapshot(..., &before, preserve_measured_roots)` |
| Forget to call `end_peek_reveal_compacted` when outline hover returns to `None` | Cancel peek whenever `hovered` leaves all outline rows (and guard peek during drags/text selection) |
| Mutate graph/fold/camera state after `FlowCanvasState::show` without discarding/repainting (`egui`) | End the canvas block with `canvas.sync_host_mutations(ctx, &store, reason)` |
| Hardcode `EdgeAnchor::side(...)` on mindmap cross-link handles | Keep default `NodeConnectAnchorMode::AutoByKind` (`Floating(NearestSide)` for `Reference`) and let users drag the bend handle to arch curves |
| Stack `with_endpoint_backoff(2., 6.)` on `Bar` / `CircleOpen` markers | Leave backoff at `0.0`; core `MarkerMetrics` and analytic endpoint tangents align `Bar` at `0.00°` |
| Switch mindmap layout to `Radial` or `IndentOutline` without updating `profile.drop.orientation` | Call `engine.set_branch_layout_mode(mode)` (or `policy.sync_profile(&mut profile)`) and `theme.resolve_node_style_in_layout(..., Some(active_layout))` |
| Re-implement timeline tick width / divider interpolation from raw node positions | Call `TimelineGeometry::{coord_for_time, time_for_coord, divider_before_time}` |
| Paint hover tooltips inside `ScreenOverlay` below `ctx.rect.bottom()` (`egui`) | Render tooltips with `egui::Tooltip::always_open(...)` |
| Render floating GPUI popups without `.occlude()` or `.on_mouse_down_out(...)` | Always add both `.occlude()` and `.on_mouse_down_out(...)` on canvas overlays |
| Return opaque solid fills for container frames in `minimap_style` | Check `target.is_container` and return translucent tints so interior cards remain readable |

---

## 10. Migrating from `v0.17` to `v0.18`

| Changed in `v0.18` | Replacement in `v0.18` |
| --- | --- |
| `DropHandler` / `on_drop_handler` taking `(target, request)` | Now passes `(target, view: &CanvasView, request)` so handlers inspect live view bounds/folds without extra plumbing |
| Per-frame allocating `begin_frame` / `finish_frame` in tight host loops | Reuse caller-owned `MountPlan` + `FramePlan` via `begin_frame_into` / `finish_frame_into` (`FinishFrameStatus`) for 0 steady-state allocations |
| Polling `needs_visual_frame()` + `needs_tick()` + `pending_viewport_settle_wake()` separately | Read orthogonal `engine.wake_demand() -> CanvasWake { redraw, motion, settle }` and advance with read-only `engine.tick(&source, dt)` |
| Hand-rolled `CanvasEffects` field-by-field merging | Call `effects.merge(next)` and drain out-of-band engine transitions with `engine.take_pending_effects()` |
| Direct owned slices/vecs on `EdgePaintItem` and cloned `FrameChrome` on `HitPlan` | Read flattened paths and crossing gaps through `frame.edge_plan.path(item, view)` (`EdgePathView`) / `crossing_gaps(item)`, and read single-owner chrome via `frame.resize_handles()`, `connect_handles()`, `edge_labels()`, etc. |
| Adapter-duplicated `EdgeStyle` (`with_dashed`), `MiniMapStyle::floating_dark/light()`, `CanvasChromeStyle`, `BackgroundPattern` | Adapters re-export core generic style types (`EdgeStyle<C>` with unified `with_dash`, `MiniMapStyle<C>`, `CanvasChromeStyle`, `BackgroundPattern`, `DropPreviewLabels`); obtain dark/light minimap & vignette palettes from `CanvasTheme::{floating_minimap_dark, floating_minimap_light, minimap_style, subtle_vignette_dark, subtle_vignette_light}` |
| Adapter-local edge ink, stroke prep, grid sanitization, ribbons, markers, drop/overlay builders | Use `jellyflow::paint`, `jellyflow::stroke`, and `jellyflow::grid` (`resolve_edge_ink`, `prepare_edge_stroke_into`, `BackgroundPattern::sanitized()`, `flatten_edge_path_to_screen_into`, `for_each_shaft_segment`, `RibbonMeshBuilder`, `GradientBandBuilder`, `DropPreviewScene`, `InteractionOverlayScene`, `EdgeLabelPass`, `VignetteTrapezoid`, `walk_even_odd_scanlines`) alongside crate-root `jellyflow::resolve_marker_shape` |
| 8 always-visible square resize handles colliding with cardinal connect dots | Defaults to `ResizeHandleStyle::CornersWithEdgeHit` (4 visible corners + invisible `±4 px` edge hit bands); select `EightHandles` or `EdgeHitOnly` via `set_resize_handle_style` |
| Static `connect_handle_show_plus` styling | Configure two-stage progressive hover via `CanvasChromeStyle::{with_connect_handle_visual_style, with_connect_handle_hover_glyph}` and `ConnectTriggerMode::ClickEmitOrDrag` |
| Filtering `GraphChange::MoveNodes` manually in read-only projected tree/outline views | Set `LayoutCoordinatePolicy::ProjectedView` (or `CanvasProfile::projected_mindmap()` / `projected_outline()`) and install solves via `apply_stamped_layout_to_engine` |
| Duplicate `NodeFoldToggled` / `FocusRootChanged` / `ViewportSettled` host bookkeeping | Core emits each transition once via `CanvasEffects::events`; adapters forward all `committed_receipts()` in order |

## 11. Migrating from `v0.14` to `v0.15`

| Changed in `v0.15` | Replacement in `v0.15` |
| --- | --- |
| Unit variant `EdgeRoute::Polyline` | Struct variant `EdgeRoute::Polyline { border_radius }`; use `EdgeRoute::polyline()` or `EdgeRoute::polyline_rounded(radius)` (zero-radius JSON `{"kind":"polyline"}` stays unchanged) |
| `DropIntent::AttachToEdge { edge, label_slot, position }` | Now includes `progress: f32` (exact arc-length curve projection in `[0.0, 1.0]`); match with `..` or read `progress` directly |
| `capture_layout_snapshot` returning `FxHashMap<NodeId, CanvasPoint>` & raw `LayoutRectSnapshot` literals | Returns document-bound `LayoutSnapshot` (construct via `LayoutSnapshot::new(positions, sizes).with_document_key(doc_key)` / read `.positions`); cross-document snapshots are ignored cleanly |
| `CanvasProfile::mindmap()` showing 4 connect dots on every hovered branch | Defaults to `NodeConnectHandleRolePolicy::AvoidBranchAxes` + `NodeConnectHandleVisibility::NearestSideOnHover`; set `AllNodes` / `HoveredOrSelected` on `profile.connection` to restore legacy 4-dot behavior |
| Persisting Shoal routes with `LayoutApplyOptions::with_edge_routes(true)` + manual corner resampling | Keep semantic `EdgeRoute::smooth_step()` in the document, apply `LayoutApplyOptions::geometry()`, and call `set_derived_edge_routes(&store, result.to_derived_edge_routes(14.0))` |
| Rebuilding full `CanvasProfile` on safe-insets / bindings / snap changes | Call non-destructive setters (`set_safe_insets`, `set_input_bindings`, `set_grid_snap`, `set_alignment_snap`, `set_show_bend_handles`) |
| Manual `fit_view` bounds union for world-space headers/ink | Call `set_extra_content_bounds(Some(rect))` once; `fit_view`, `back_to_content`, `is_content_offscreen`, and minimap honor it natively |
| Divergent adapter `EdgeStyle` / `EdgeHalo` / `EdgeStyleTarget::Wire` / `ExternalDragPayload` | Unified across both GPUI and `egui`: `EdgeStyle::{color, width, speed, opacity, cap}`, `EdgeHalo::with_width`, `EdgeStyleTarget::ConnectionPreview`, `jellyflow::ExternalDragPayload`, `with_minimap_overlay_painter`, `FlowCanvas::toggle_view_collapsed` |
| `FlowCanvasState::fit_content_avoiding_panel(&store, viewport_size, panel, pad, tr)` (`egui`) | Dropped redundant `viewport_size` parameter (`fit_content_avoiding_panel(&store, panel, pad, tr)`); prefer `fit_content_avoiding_minimap(&store, pad, tr)` |
| `MindmapLayout::Radial(RadialOptions)` (`jellyflow-mindmap`) | `MindmapLayout::Radial(MindmapRadialOptions)` (radial gaps come solely from `MindmapPolicy.spacing`) |
| `jellyflow_mindmap::RevealReturnStack` + `pop_and_restore_with_options` | Generic `jellyflow::RevealReturnStack<T = ()>` (re-exported by `jellyflow-mindmap`) + `jellyflow_mindmap::pop_reveal_return_compacted` |
| Canonical size writebacks firing during active zoom | `SceneSettings::zoom_measurement_policy` now defaults to `ZoomMeasurementPolicy::FreezeMeasuredDuringZoom` (first-time unmeasured cards still measure on frame 0; opt back in with `ZoomMeasurementPolicy::Live`) |
| `export_svg_with_callbacks` overlaying default `<text>` over custom node SVG | Custom node bodies now replace the default `<text>` label automatically; opt back in via `SvgNodeOverride::with_default_label(...)` or `SvgExportOptions::with_custom_node_labels(true)` |

## 12. Migrating from `v0.13` to `v0.14`

| Removed / Changed in `v0.14` | Replacement in `v0.14` |
| --- | --- |
| `DropPolicy::enable_edge_splice` / `preset_splice` / `effective_edge_drop_mode()` | Read/set single-source `profile.drop.edge_drop_mode` (`EdgeDropMode`) or `set_edge_drop_mode(...)` |
| Implicit `WheelSource` override in `on_wheel` | Set `profile.bindings.wheel_mode` to `WheelMode::AUTO` (`InputPreset::Auto`), explicit `WheelMode::Zoom` (`InputPreset::Mouse`), or explicit `WheelMode::Pan` (`InputPreset::Trackpad`) |
| `RevealOutcome::Blocked` on visible-but-clipped stationary cards & `RevealPlan::pan_delta_view` | Check `outcome.is_visible()` (`Unchanged \| Revealed \| Partial`), `plan.is_constrained()`, and `plan.requested_delta_view` |
| `MindmapPolicy::{default_layout, layout_strategy}` & `MindmapSkeleton::{default_layout, layout_strategy}` | Single `policy.layout: MindmapLayout` (`with_layout`, `policy.sync_profile(&mut profile)`) and `theme.layout()` / `theme.skeleton.layout` |
| `EditAnchorMode`, `ReflowAnchorPolicy`, `ReflowScopePolicy` | Single `policy.reflow: ReflowPolicy` (`KeepRoot`, `KeepEditedNode`, `LocalSlackFirst`) via `with_reflow(...)` |
| `TimelineGeometry::coord_for_time` returning card centers | `coord_for_time` / `time_for_coord` now interpolate strictly monotonic tick **starts**; read `TimelineTickSpan::{start, end, center(), width()}` for card intervals |
| Raw `EdgeRoute::Bezier { .. }` / `EdgeRoute::Arc { .. }` struct literals | Use constructors (`EdgeRoute::bezier()`, `EdgeRoute::bezier_with_curvature(c)`, `EdgeRoute::arc(c)`, `EdgeRoute::reference_link()`) |
| `canvas.fit_content_avoiding_panel(canvas.minimap_bounds(), ...)` (GPUI) | `canvas.fit_content_avoiding_minimap(padding, transition, window, cx)` |
