# Jellyflow Integration & Visual Ergonomics Best Practices

Jellyflow separates **topology**, **routing geometry**, **layout**, and **input ergonomics** so one engine can drive wildly different visual paradigms—from spatial hypertext & mindmap notebooks to dense PBR Shader Graphs, AI workflow pipelines, and compound architecture diagrams.

This guide documents proven defaults and presets so host applications get clean, low-crossing, human-readable canvases immediately without hand-tuning dozens of parameters.

---

## 1. Quick Archetype Matrix

| Archetype | `CanvasProfile` Preset | Default `EdgeRoute` | Primary Layout (`jellyflow-layout`) | Text vs. Drag Policy |
| --- | --- | --- | --- | --- |
| **Spatial Hypertext / Reading Canvas** (Side-by-side cards, explicit child badge) | `CanvasProfile::spatial_hypertext()` | Structural: `EdgeRoute::mindmap_branch()`<br>Cross-links: `EdgeRoute::reference_link()` | `LayoutRequest::tree(TreeMode::Bilateral)` + `fit_containers` (`ExpandOnly` on resize) | `TextDragPolicy::DragCardUnlessEditing` |
| **Mindmap & Outlining** (Subtree carry, optional `Alt`-merge) | `CanvasProfile::mindmap()` | Structural: `EdgeRoute::mindmap_branch()`<br>Cross-links: `EdgeRoute::reference_link()` | `LayoutRequest::tree(TreeMode::Bilateral)` + `fit_containers` | `TextDragPolicy::DragCardUnlessEditing` |
| **Shader Graph / Blueprint** (Blender / UE5 / ComfyUI) | `CanvasProfile::shader_graph()` | `EdgeRoute::shader_noodle()` (or `shader_taut()` / `workflow_smooth_step()`) | `LayoutRequest::shoal(...)` with `LayoutGeometry::from_view` | `TextDragPolicy::DragCardUnlessEditing` |
| **AI Workflow / Automation** (Dify / n8n) | `CanvasProfile::workflow()` | `EdgeRoute::workflow_smooth_step()` or `EdgeRoute::workflow_bezier()` | `LayoutRequest::shoal(...)` (`LeftToRight`) | `TextDragPolicy::DragCardUnlessEditing` |
| **Architecture & Compound DAG** | `CanvasProfile::workflow()` | `EdgeRoute::workflow_smooth_step()` + `route_edges` | `LayoutRequest::shoal(...)` with `swimlane_order` / containers | `TextDragPolicy::DragCardUnlessEditing` |

---

## 2. Edge Curvature & Routing Best Practices

Different graph paradigms serve completely different cognitive tasks. Using one generic Bézier formula across every canvas leads to either rigid mind maps or unreadable "spaghetti" shader graphs.

### Shader Graph & Blueprint Dataflow (`EdgeRoute::Bezier` Presets)
- **Use `EdgeRoute::shader_noodle()`** (`Bezier { curvature: 0.48 }`) by default, or **`EdgeRoute::shader_taut()`** (`Bezier { curvature: 0.24 }`) for flatter Blender-style low-curving wires.
- **Why Jellyflow's 2D-aware `Bezier` beats naive 1D curves for multi-port graphs**:
  - Classic 1D Bézier formulas ignore `curvature` on forward edges (`dx > 0`) and collapse tangents to near zero when two nodes sit close horizontally with a steep vertical drop.
  - Jellyflow's `control_offset_2d` scales forward tangent reach continuously with `curvature`, adds gentle lateral lead-out on steep vertical drops (`|dy|`) so sockets never kink, and smoothly loops outward on backward feedback arcs (`dx < 0`).
- **When to switch to `EdgeRoute::workflow_smooth_step()`**: On dense 50+ node graphs or bus-heavy pipelines, rounded orthogonal corridors (`border_radius = 12.0`) let eyes scan horizontal/vertical lanes far more easily than overlapping curves.

### Mind Maps & Spatial Knowledge Graphs (`EdgeRoute::MindmapBranch` + `EdgeRoute::Bezier`)
- **Structural branches (`EdgeKind::Structural`)**: Use `EdgeRoute::mindmap_branch()` (`curvature: 0.45`). Its asymmetric control points leave the parent steeply and settle horizontally into the child card, keeping variable-height excerpt cards effortless to scan.
- **Conceptual cross-links (`EdgeKind::Reference`)**: Always separate them from the tree via `EdgeKind::Reference`, attach via `EdgeAnchor::Floating(FloatingStrategy::RectIntersection)` or `NodeSide` (the default emitted by Jellyflow's 4-side outside-card connect handles), use `EdgeRoute::reference_link()` (`Bezier { curvature: 0.34 }`), and style with dashed strokes (`(7.0, 5.0)`) so cross-links never compete with structural branches or distort tree layout.

### Structured Workflows & Compound Diagrams (`EdgeRoute::SmoothStep` / `route_edges`)
- **Use `EdgeRoute::workflow_smooth_step()`** (`offset: 22.0, border_radius: 12.0`) for Dify/n8n/FigJam-style pipelines.
- For dense compound graphs where edges must avoid intermediate cards, run `jellyflow_layout::route_edges` with `EdgeRouteRequest::new(...).with_geometry(LayoutGeometry::from_view(src, view))` and apply the returned `EdgeRouteResult::into_changes()`.

---

## 3. Eliminating Wire Crossings in Shader & Dataflow Graphs

Even the best spline math cannot save tangled topology. Four small habits keep graphs visually calm:

1. **Order ports deterministically by semantic flow, never by UUID/HashMap iteration**:
   - Store an explicit `slot: u16` (or order ports by declaration sequence) on your port payload rather than sorting by `PortId` (UUID v4 is random across runs).
   - Place high-frequency top-lane feeds (e.g., `UV`, `Base Color`) near the top of the node and secondary/rim feeds (`Metallic`, `Factor`) near the bottom so upstream and downstream heights align naturally.
2. **Pass live view geometry to Shoal (`LayoutGeometry::from_view`)**:
   - When calling `jellyflow_layout::layout(src, &LayoutRequest::shoal(...).with_geometry(LayoutGeometry::from_view(src, view)))`, `LayoutGeometry::from_view` automatically feeds measured card sizes, exact port contact ratios, and effective fold/focus visibility into Shoal's crossing minimization and placement stages.
3. **Use tiny Reroute Knots with `min_node_hit_size_px` (`28.0..=32.0`)**:
   - Render reroute knots as `18..22px` centered (`origin = (0.5, 0.5)`) circular dots, configure `profile.scene.min_node_hit_size_px = Some(30.0)` so they stay effortless to grab, and wire `CanvasEvent::EdgeDoubleClicked` to `GraphStore::insert_node_onto_edge` for single-Undo knot insertion.
4. **Treat Comment Groups as fitted backdrop frames (`z_index = -10`, `is_container = true`)**:
   - Fit groups around measured member heights with `fit_containers` (`ContainerFitMode::Tight` after auto-layout, `ContainerFitMode::ExpandOnly` when fitting after user drag/resize so manually enlarged frames never snap back).

---

## 4. Recommended Copy-Paste Setup Snippets

### Spatial Hypertext / Study Canvas (`jellyflow-gpui` or `jellyflow-gpui-kit`)

```rust,ignore
use jellyflow::{EdgeRoute, Graph, GraphStore};
use jellyflow_gpui_kit::FlowCanvas; // or `jellyflow_gpui::FlowCanvas` for official Zed gpui 0.3
use jellyflow_layout::{
    ContainerFitGeometry, ContainerFitMode, ContainerFitOptions, GroupPadding, LayoutApplyOptions,
    LayoutGeometry, LayoutRequest, TreeMode, fit_containers, layout,
};

// 1-line spatial-hypertext adapter setup:
// - `carry_branch_subtree = false`, `DropMergeMode::Disabled` (or `DropMergeMode::AltOnly`)
// - zoom-invariant outside side drop badges (`ExternalSideBadge` armed on hover + active on hit)
// - `TextDragPolicy::DragCardUnlessEditing` & 4-side outside-card connect handles
// - optional `with_drop_preview_renderer` for custom semantic drop pills during card & external drags
let canvas = FlowCanvas::new("study-canvas", store, renderer, cx)
    .with_spatial_preset()
    .with_drop_handler(|_target, request| {
        // Use request.drag_roots for reparenting. Descendants travel in dragging_nodes.
        if request.drag_roots.len() > 1 {
            return jellyflow::DropCommitOutcome::Rejected(
                jellyflow::CommitError::Validation("Move one branch at a time".into()),
            );
        }
        jellyflow::DropCommitOutcome::Unhandled
    });

// For split-pane apps where a sibling pane (e.g. PDF reader) keeps focus during external drags,
// forward the parent container's `.on_modifiers_changed` so stationary Alt toggles live previews:
//   .on_modifiers_changed(cx.listener(|this, ev: &ModifiersChangedEvent, window, cx| {
//       this.canvas.update(cx, |c, cx| c.sync_modifiers(ev.modifiers, window, cx));
//   }))
// Non-native drag gestures can drive the exact same DropPolicy via `update_external_drag`,
// `commit_external_drag`, and `cancel_external_drag`.

// Bilateral FlexTree layout + tight frame fitting from measured view geometry:
let request = LayoutRequest::tree(TreeMode::Bilateral)
    .with_geometry(LayoutGeometry::from_view(src, view));
let result = layout(src, &request)?;
let padding = GroupPadding::new(24.0, 24.0, 24.0, 24.0);
let changes = result.into_changes(
    src,
    &LayoutApplyOptions::fitted(
        &request.geometry,
        ContainerFitOptions::new(ContainerFitMode::Tight, padding),
    ),
);

// Non-shrinking frame refit after a user drags/resizes a card:
let fit = fit_containers(
    src,
    &ContainerFitGeometry::from_view(src, view),
    &ContainerFitOptions::new(ContainerFitMode::ExpandOnly, padding),
);
```

### Shader Graph / Blueprint Host (`jellyflow-gpui` or `jellyflow-gpui-kit`)

```rust,ignore
use jellyflow::{EdgeMarkerKind, EdgeRoute, Graph, GraphChange, GraphPolicy, GraphStore};
use jellyflow_gpui_kit::{FlowCanvas, edge_style_resolver};
use jellyflow_layout::{
    LayoutApplyOptions, LayoutDirection, LayoutGeometry, LayoutRequest, ShoalOptions, layout,
};

let store = GraphStore::new(Graph::<(), (), ()>::new())
    .with_policy(GraphPolicy::dag())
    .with_edge_defaults(EdgeRoute::shader_noodle(), EdgeMarkerKind::None);

// Commit the move and wire splice in one undo step.
let canvas = FlowCanvas::new("shader-canvas", store, renderer, cx)
    .with_shader_graph_preset()
    .with_edge_style_resolver(edge_style_resolver(...))
    .with_drop_handler(|target, request| {
        use jellyflow::{DropCommitOutcome, DropIntent};
        let (DropIntent::SpliceEdge { edge, .. }, [node]) =
            (request.preview.intent, request.drag_roots.as_slice())
        else {
            return DropCommitOutcome::Unhandled;
        };
        let mut batch = request.default_batch;
        batch.changes.push(GraphChange::SpliceNodeOntoEdge {
            edge,
            node: *node,
            in_anchor: Default::default(),
            out_anchor: Default::default(),
            allow_replace_existing: false,
        });
        DropCommitOutcome::from_apply(target.apply_change_batch(&batch), true)
    });

// Port-aware Shoal DAG auto-layout:
let request = LayoutRequest::shoal(ShoalOptions::default().with_direction(LayoutDirection::LeftToRight))
    .with_geometry(LayoutGeometry::from_view(src, view));
let changes = layout(src, &request)?
    .into_changes(src, &LayoutApplyOptions::moves_only());
```

---

## 5. Choosing Between `jellyflow-gpui` and `jellyflow-gpui-kit`

- **Use `jellyflow-gpui`** when your app depends directly on **official Zed `gpui 0.3`** (`gpui_platform::application()`). It brings zero `gpui-kit` dependencies and derives themes from native window appearance via `CanvasTheme::for_window_appearance`.
- **Use `jellyflow-gpui-kit`** when your app is built on **`gpui-kit 1.0`** (`gpui-pre` default over official `gpui 0.3`, or `--no-default-features --features gpui-fast`). It adds `NodeRenderContext::selectable_text`, `CanvasTheme::for_appearance(ThemeAppearance)`, and automatic text-selection arbitration with `gpui_kit::base::Root`.

---

## 6. Interactive Cards & Rendering Hygiene

- **Clickable controls inside cards (`ctx.nodrag(...)` / `nc.nodrag_response(&resp)`)**: Wrap clickable tags, fold badges, copy buttons, sliders, and inputs so primary presses operate the child without dragging the parent card, while canvas-wide `Space`-pan, Pan, Cut, and Lasso gestures still work over them.
- **Scrollable card bodies (`ctx.nowheel(...)`)**: Wrap scrollable inner containers (long notes, embedded code views) so wheel scrolling stays inside the card instead of zooming the canvas.
- **Text selection vs. card dragging (`TextDragPolicy` + `set_editing_node`)**: Keep the default `TextDragPolicy::DragCardUnlessEditing` so selected cards remain draggable anywhere over their body text; call `set_editing_node(Some(node))` when entering an inline editor (on `F2` / double-click) so the editor owns text selection, Backspace/Delete, and clipboard shortcuts cleanly.
- **Outside-card edge connect handles**: Hovering or selecting a card in spatial/mindmap profiles surfaces 4-side external connect dots outside the card bounds (zero collision with scrollbars or card chrome), protected by a hover bridge so crossing gaps—even over backdrop frames—never drops hover.
- **Lost-viewport recovery (`is_content_offscreen` / `back_to_content`)**: Check `canvas.is_content_offscreen()` (zero allocation) to conditionally show a floating "Back to content" pill wired to `canvas.back_to_content(...)`.
- **Avoid GPUI rounded-corner bleed**: GPUI's `overflow_hidden()` clips to a rectangle, not to `rounded(r)`. For thin accent bars (`height < radius`), use an inset rounded pill inside card padding. For full-bleed colored headers taller than `2 * radius`, match the card's inner corner radius with `rounded_t(px((radius - 1.0).max(0.0)))`.
- **Unified focus/lineage dimming (`EmphasisMode`)**: Use `set_emphasis_mode` (`EmphasisMode::selection_lineage(true, true)` for Shader/Workflow DAGs, `EmphasisMode::selection_neighborhood(1)` or `EmphasisMode::custom_nodes(tag_matches)` for study/search filters) without touching Undo history.

---

## 7. Performance & Zero-Idle-Tick Hygiene

- **Two-phase same-frame planning (`begin_frame` -> layout/measure -> `finish_frame`)**: Flushes resting `NodeLod::Full` measurements before building `FramePlan` and `HitPlan`, eliminating 1-frame edge lag and keeping paint and hit testing strictly identical.
- **Keep `EdgeStyle::animated` opt-in**: Adapters automatically stop scheduling frame ticks/repaints as soon as no visible edge requests `animated = true` (or when OS `reduce_motion` is active) and `CanvasEngine::needs_tick()` is `false`.
- **Compute live port compatibility only while connecting**: Read `ctx.port_compatibility(port_id)` inside card renderers; adapters skip compatibility evaluation at rest and reuse `CycleReachCache` (`O(1)` per visible port) during active wire drags.
- **Protect canonical measurements during zoom/resize/animation**: Render `Compact` and `Overview` cards strictly at `ctx.item.screen_size` and respect `NodeLayoutItem::accepts_canonical_measurement()` so zooming out or animating never corrupts `Full`-LOD canonical heights.

---

## 8. Typed Edge Payloads, Content Guards & Multi-Window Reflow

- **Mutate edge payloads in `O(1)` via `update_edge_data`**: Store structured relation metadata (evidence IDs, citation provenance, custom edge attributes) directly on `Edge<E>` and edit it via `GraphStore::update_edge_data[_coalesced]` or `GraphTransaction::update_edge_data` rather than `GraphStore::mutate`. Like `update_node_data`, it records a compact undo entry, bumps only `revisions.content`, and skips topology/routing invalidation in `CanvasView`.
- **Optimistic concurrency for text & relation slots (`expected_content_rev`)**: Attach `ChangeBatch::with_expected_content_rev(revisions.content)` whenever a queued edit depends on previously observed label text or payloads (auto-stamped on `DropIntent::AttachToEdge`). Concurrent text-only edits fail cleanly with `CommitError::StaleContent { expected, actual }` without corrupting undo history.
- **Multi-window tight-tree reflow**: Keep `ReflowAnchorPolicy::LocalSlackFirst` as the default so local slack absorbs card growth with zero unrelated branch drift. When a multi-window host edits a tightly packed subtree whose siblings are simultaneously framed in another viewport, inspect `MindmapPlan::reflow_impact` (`used_local_slack` and canvas-space `max_displacement_px`, or `max_displacement_screen_px(zoom)`) and either stay with `LocalSlackFirst` or replan with `ReflowAnchorPolicy::KeepRoot` paired with per-window `Viewport::compensate_world_shift`.
