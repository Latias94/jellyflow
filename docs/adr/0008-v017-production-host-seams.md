# ADR-0008 — Production host integration in v0.17.0

**Accepted · 2026-12-23** · Builds on [ADR-0007](0007-v016-motion-perf-readability-remote-sync.md).

## Context and decision drivers

A single in-memory canvas can assume that its selection, clipboard, measurements and document all change together. A split editor can show the same document as a freeform board and a narrow mindmap. A divider drag changes the available width while the camera stays still. A background solve can finish after a fold, a font change or a reload with identical revision counters.

A SQLite or CRDT host needs to validate an edit against the data it read, commit once and tell every pane what changed. Multilingual editors need meaningful AccessKit labels, predictable CJK wrapping and uninterrupted input method composition. Desktop windows can hide, miss a frame callback or acquire a canvas from another window.

## Decision

Keep one synchronous document interface. Give each pane its own engine, measurements and camera. Let the host schedule work and coordinate native resources across panes.

### 1. Query each state independently and change settings in place

| Host decision | Signal |
| --- | --- |
| Defer expensive work during camera movement | `is_camera_active()` covers camera animation, panning, minimap dragging and auto-pan. |
| Wait for the viewport to settle | `is_viewport_settling()` means motion has stopped and a settle wake remains pending. A resize alone leaves `viewport_motion_kind()` at `ViewportMotionKind::Idle`. |
| Distinguish layout from a provisional drop | Read `is_layout_transition_active()` and `is_drag_preview_animating()` independently. |
| Honor accessibility and host preferences | `system_reduce_motion()` and `host_reduce_motion()` retain separate inputs. `is_motion_disabled()` includes either preference and an instant motion profile. |
| Show a lock or enable a handle | Use `node.locked` for the lock state. Use `can_drag` and `can_resize` for the operations available to the user. |

Apply live settings with focused setters such as `set_zoom_range`, `set_camera_constraints`, `set_arrow_key_mode` and `set_edge_lod_policy`. Preserve unrelated settings and view state. Reconcile the current camera with new limits and forward the effects of any motion snap.

### 2. Commit once and validate delayed work at its destination

`GraphSource` exposes a `DocumentKey` combining the persistent graph ID and optional runtime `instance_id`. Share the key across panes and change the instance on reload. `ChangeBatch::with_stamp` captures identity and relevant revision guards at planning time. `ChangeBatch::validate_preconditions` checks identity and revisions for trusted synchronization. `validate` also checks the editing policy for local commands.

A `GraphCommandTarget` returns one `ApplyOutcome`. Construct an applied `ChangeReceipt` with `ChangeReceipt::from_transition`, preserving `base_revisions` and final revisions. Attach a `ContentDelta` for changed node, edge and port-owner payloads. Return structured `CommitError` values on rejection. Implement `GraphCommandTarget::undo_outcome` and `GraphCommandTarget::redo_outcome` so the engine can emit `CanvasEvent::UndoConflict` for skipped entries even when replay succeeds.

- Override `cut_selection` to publish a `GraphFragment` only with a successful deletion. Return `PasteOutcome::Committed` with the exact receipt and inserted IDs, including changes to existing records in the receipt.
- Use `UngroupContainerPlan` to promote direct members and remove the frame together. `visit_node_ports` uses the owner index when advertised and filters the flat port table otherwise.
- Capture `LayoutGeometry::from_view` for pane positions, visibility, sizes and measured port contacts. `StampedLayoutResult` and `StampedEdgeRouteResult` carry a `DocumentStamp` and an optional view geometry generation. Check the originating pane with `is_fresh_for` before projecting a `ViewLayoutPatch`. `try_install_routes` validates against the engine. `try_into_batch` checks the document for a persistent edit.
- In `jellyflow-mindmap`, generic planners accept `<S: GraphSource + ?Sized>`. `plan_external_mindmap_drop` produces an optional plan. Use `try_plan_external_mindmap_drop` to distinguish an error from `Ok(None)`. A `MindmapCommitTarget` materializes each `PendingNodePlacement::into_node` with host data and applies the planned changes in the same transaction. `CanvasEffects::merge` appends events in order. Collect receipts separately because a later apply outcome replaces the earlier one.

### 3. Route commands, focus and frame callbacks to their owners

Use direct `CanvasEngine` and adapter commands for menus and toolbars. `HostShortcutPolicy::EmitEvent` delegates keyboard shortcuts, including paste and duplicate, through `CanvasEvent::ShortcutRequested`. The host can execute one direct engine command such as `paste_graph_clipboard` or `duplicate_selection`. GPUI also applies the shortcut policy to its paste and duplicate methods. For `DropIntent::SpliceEdge`, only `DropCommitOutcome::Unhandled` permits fallback to the configured `EdgeSpliceResolver`. Capture a `SpliceExpectation` before applying the move and splice together. `verify_splice_commit` checks removal of the original wire and both directed replacements before reporting semantic completion.

| Resource | Owner and lifetime |
| --- | --- |
| Clipboard | The target holds graph data. egui tracks copy generations per document in its context, keeping the OS clipboard free of sentinels. GPUI uses a `Global` coordinator keyed by `DocumentKey` to compare native clipboard fingerprints. |
| Pane identity | Give each egui `FlowCanvasState` a stable `with_id_salt`. In GPUI call `NodeViewCache::sync_document` before reuse. Read owned bookmarks with `bookmark_cloned` and use `try_engine_mut` for fallible mutable access. |
| Native input | GPUI migrates subscriptions on `WindowId` changes. GPUI Kit's `BackendTextSelection` checks window ownership and the canvas hitbox. Choose `EndEditFocusPolicy::Preserve` when another editor owns IME composition. `TabNavigationPolicy` controls cycling, boundary exit or host traversal. |
| Notifications | GPUI emits `FlowCanvasEvent::DocumentCommitted` before notifying source observers. egui returns ordered `committed_receipts`. `MeasurementDelta` identifies changes to canonical card sizes and port geometry separately from document edits. |

GPUI uses a `NextFrameLatch` for each of the canvas tick and animated edge loops. Scheduling checks `window.is_visible()`. The 250 ms watchdog runs on the next scheduling attempt and replaces tickets older than the limit or owned by another `WindowId`. A late callback must match the current ticket. `observe_window_visibility` lets the canvas resume on return without polling a hidden window.

### 4. Share language, geometry and camera semantics

`CanvasA11yFormatter` supplies labels and announcements across adapters. Expose the visible minimap as a named AccessKit `Role::Group` and use GPUI's `minimap_focus_handle()` for native focus. egui exposes `DropPreviewLabels` for child and detach captions. SVG export accepts a host `SvgTextMeasurer` for CJK line widths and `SvgTextDirection` for text direction.

`CanvasAppearance::lock_simplified_lod_size` defaults to true in both adapters. Clip simplified content to the routed card. At full detail egui bounds wrapping by the width of `AxisSize::Range` before measuring height. In GPUI, `skip_port_measurement()` retains previously measured contacts while a renderer shows a placeholder.

Derive paint and hit bounds from `OffscreenIndicatorItem::screen_rect`. Register the scaled rectangle for `HitTarget::OffscreenIndicator`. Place pills along the safe edge around clipped cards and other pills. `OffscreenIndicatorPolicy::standard()` excludes expanded container backdrops and keeps collapsed summaries eligible. GPUI applies `ui_scale` to the indicator and uses tabular digits (`tnum`) for counts. Clicking a pill frames its representative.

`PanInertia::launch_speed_px_per_sec` gates release into a coast. `stop_speed_px_per_sec` ends an existing coast. Smooth wheel zoom takes over a flick or flight by braking residual pan without rebound. `ViewportAnchor` places a point within the safe area. `FocusOptions` can override `CameraSettings::default_focus_min_zoom`. `fit_subtree` frames the visible branch to an optional depth using `RevealTarget::BranchSubtree`.

| Host task | Commands |
| --- | --- |
| Finish motion or abandon a gesture | `settle_animations` completes presentation and retires pending wakes. `cancel_active_gesture` discards live gesture state and releases capture. |
| Control folds in one pane | `set_view_collapsed_to_depth` limits branches. `expand_all_view_folds` opens branches and containers. `clear_view_fold_overrides` restores authored folds. |
| Select visible, selectable nodes | `select_all`, `select_subtree` and `select_container_members` distinguish the whole view, branch ancestry and container membership. |
| Position overlays and export | `zoom_at` preserves a screen anchor. Query `visible_canvas_rect`, `safe_canvas_rect` and adapter `node_screen_bounds`. Both adapters expose `export_svg` and `export_svg_with`. |

## Considered options

A shared engine per document would couple sibling selections and fold states. Replacing the whole profile on each settings change would disturb unrelated interaction state. Separate pane engines and focused setters let the host share only document changes. Stamping a result on arrival would accept work from an earlier loading, so capture its inputs before the solve.

## Consequences and verification

The host maintains instance identity, revision counters and one transaction boundary per command. Each pane pays for its own measurements and indexes. In return, a pane can reflow, localize or change focus independently. A stale solve can be discarded before it touches the view.

Verify the public boundary with a black-box external host that implements the three traits without `GraphStore` or a direct `rustc-hash` dependency. Exercise a flat port table, rejected cut, paste that updates an existing record, conflicting replay, external branch insertion and a delayed solve after a same-ID reload. Check both the receipt chain and the unaffected sibling pane.

See the [host recipes](../best-practices.md#v017-host-recipes), the [executable v0.17 recipes](../../crates/jellyflow/tests/core_contracts/best_practices_v017.rs), and the black-box external-host contracts for [core](../../crates/jellyflow/tests/core_contracts/v017_blackbox_host.rs), [camera](../../crates/jellyflow/tests/core_contracts/v017_camera.rs), [layout](../../crates/jellyflow-layout/tests/blackbox_v017.rs), [mindmap](../../crates/jellyflow-mindmap/tests/blackbox_v017.rs), [egui](../../crates/jellyflow-egui/tests/adapter_smoke/blackbox_v017.rs) and [GPUI](../../crates/jellyflow-gpui/src/shared/canvas/tests/blackbox_v017.rs).
