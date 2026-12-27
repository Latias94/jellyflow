# Jellyflow Agent Guide

## Verification gates

Run all gates before committing. Use a dedicated Cargo target directory per active branch. CI splits the gates into four parallel slots, with the `ci` nextest profile and a separate cache per slot.

### Lint and wasm32

```sh
python3 tools/sync_gpui_sources.py --check
python3 tools/check_boundaries.py
cargo fmt --all --check
cargo fmt --manifest-path crates/jellyflow-gpui-kit/Cargo.toml --check
cargo fmt --manifest-path examples/study-canvas/Cargo.toml --check
cargo fmt --manifest-path examples/shader-graph/Cargo.toml --check
cargo fmt --manifest-path examples/egui-studio/Cargo.toml --check
cargo fmt --manifest-path examples/gpui-minimal/Cargo.toml --check
cargo check -p jellyflow --target wasm32-unknown-unknown --no-default-features --locked
cargo check -p jellyflow --target wasm32-unknown-unknown --features json --locked
cargo check -p jellyflow-layout --target wasm32-unknown-unknown --locked
cargo check -p jellyflow-layout --target wasm32-unknown-unknown --no-default-features --locked
cargo check -p jellyflow-layout --target wasm32-unknown-unknown --all-features --locked
cargo check -p jellyflow-mindmap --target wasm32-unknown-unknown --no-default-features --locked
cargo check -p jellyflow-mindmap --target wasm32-unknown-unknown --features shoal --locked
cargo check -p jellyflow-egui --target wasm32-unknown-unknown --locked
cargo check --manifest-path examples/egui-studio/Cargo.toml --target wasm32-unknown-unknown --lib --locked
```

### Workspace

```sh
cargo nextest run --workspace --all-features --locked
cargo nextest run -p jellyflow -p jellyflow-layout -p jellyflow-mindmap --no-default-features --locked
cargo test --workspace --doc --all-features --locked
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --all-features --locked
cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
cargo clippy -p jellyflow -p jellyflow-layout -p jellyflow-mindmap --all-targets --no-default-features --locked -- -D warnings
cargo bench -p jellyflow --no-run --locked
```

### GPUI Kit

```sh
cargo nextest run --manifest-path crates/jellyflow-gpui-kit/Cargo.toml --no-default-features --features gpui-pre --locked
cargo nextest run --manifest-path crates/jellyflow-gpui-kit/Cargo.toml --no-default-features --features gpui-fast --locked
cargo test --manifest-path crates/jellyflow-gpui-kit/Cargo.toml --doc --locked
RUSTDOCFLAGS="-D warnings" cargo doc --manifest-path crates/jellyflow-gpui-kit/Cargo.toml --no-deps --locked
cargo clippy --manifest-path crates/jellyflow-gpui-kit/Cargo.toml --all-targets --no-default-features --features gpui-pre --locked -- -D warnings
cargo clippy --manifest-path crates/jellyflow-gpui-kit/Cargo.toml --all-targets --no-default-features --features gpui-fast --locked -- -D warnings
```

### Examples

```sh
cargo clippy --manifest-path examples/study-canvas/Cargo.toml --all-targets --locked -- -D warnings
cargo clippy --manifest-path examples/study-canvas/Cargo.toml --all-targets --no-default-features --features gpui-fast --locked -- -D warnings
cargo nextest run --config-file .config/nextest.toml --manifest-path examples/study-canvas/Cargo.toml --locked
cargo clippy --manifest-path examples/shader-graph/Cargo.toml --all-targets --locked -- -D warnings
cargo clippy --manifest-path examples/shader-graph/Cargo.toml --all-targets --no-default-features --features gpui-fast --locked -- -D warnings
cargo nextest run --config-file .config/nextest.toml --manifest-path examples/shader-graph/Cargo.toml --locked
cargo clippy --manifest-path examples/egui-studio/Cargo.toml --all-targets --locked -- -D warnings
cargo nextest run --config-file .config/nextest.toml --manifest-path examples/egui-studio/Cargo.toml --locked
cargo clippy --manifest-path examples/gpui-minimal/Cargo.toml --all-targets --locked -- -D warnings
cargo nextest run --config-file .config/nextest.toml --manifest-path examples/gpui-minimal/Cargo.toml --locked
```

### Before tagging `vX.Y.Z`

```sh
python3 tools/release_changelog.py --verify --version X.Y.Z
python3 tools/publish_workspace.py --dry-run
```

## Repository map and contracts for v0.21

- **Headless crates** — Keep `jellyflow`, `jellyflow-layout` and `jellyflow-mindmap` synchronous, host-timed and compatible with `wasm32-unknown-unknown`. Keep UI and `serde_json` out of default normal dependencies. All six crates forbid unsafe code, enforce MIT OR Apache-2.0 dependency boundaries and ship both licenses.
- **Adapters** — Edit `crates/jellyflow-gpui/src/shared/`, run `python3 tools/sync_gpui_sources.py` and verify the mirror. Test official `gpui 0.3` and standalone Kit with `gpui-pre` and `gpui-fast`. Share `jellyflow::paint` and `jellyflow::stroke` with egui and SVG. Borrow native themes, use one `EdgeStyleResolver` per adapter and keep minimap geometry in `SceneSettings::minimap`.
- **Panes** — Share `GraphSource` and `GraphCommandTarget`. Give each pane a `CanvasEngine`, `PaneId`, measurements, folds, routes and `KeymapOverrides`. Use `ProjectedView` for read-only coordinates or `ProjectedNodesOnly` for mixed panes. Gate gestures with `CanvasView::can_drag_node` and `can_resize_node`, writes with `locks_node_coordinates`. Preserve projections across focus changes and fit explicitly.
- **Commits and drops** — Stamp plans with `ChangeBatch::with_stamp` and validate before one atomic write. Preserve `DocumentKey`, base revisions and `ContentDelta`. Deliver all `committed_receipts()` in order. `DropHandler` receives `&CanvasView`. Only `DropCommitOutcome::Unhandled` permits fallback. Use `commit_resolved_splice_drop` / `verify_splice_commit`, `apply_stamped_layout_to_engine` and `apply_mindmap_plan_to_engine`. Use `apply_mindmap_command_to_engine` for node factories.
- **Synchronization** — Apply trusted writes outside local history and deliver `sync_remote_receipt` / `sync_remote_receipt_animated` before observer refresh. Fold effects with `CanvasEffects::merge` and drain `take_pending_effects()`. Emit `NodeFoldToggled`, `FocusRootChanged` and `ViewportSettled` once per transition.
- **Routing** — Resolve shared stems before spreading authored and derived `ViewEdgeId` peers together. Keep shared trunks paint-only, widths group-owned and legs interactive. Read arena spans through the current `EdgePaintPlan`. Preserve `root_rank_gap` during local reflow.
- **Geometry and ink** — Preserve measured axes and resolve `NodeSizing::with_fallback` before pane defaults. Share `BranchAttachment::underline_y` across routes. Gate neutral ink on `SharedTrunkPaintItem::is_root_trunk()` so nested trunks inherit leg colors. Reuse `EdgeInkPlan<C>` per pane and follow `EdgePaintPlan::draw_order()`. Use `build_bridge_path_into` for bridges and `tapered_stroke_outlines` or its scratch walker for ribbons.
- **Frames** — Reuse `MountPlan`, `FramePlan`, `PlacementScratch` and `StrokeWalkScratch`. Check `FinishFrameStatus` after `begin_frame_into` → native measurement → `finish_frame_into`. Hand off snapshots when `FramePlan::detach` returns `true`. Gate steady-state allocations in `tests/zero_alloc_frame.rs`. Honor frame and crossing budgets, zoom freeze and LOD. Use `shows_full_detail()` for bodies, `accepts_adornments()` for chrome and `accepts_canonical_measurement()` for writes.
- **Motion** — Schedule `CanvasWake` channels independently from `engine.wake_demand()`. Advance read-only `engine.tick(&source, dt)`, update live settings in place, separate system and host reduced motion, and deliver generation-checked `ViewportSettleWake` callbacks.
- **Input and placement** — Dispatch `TouchGestureTranslator` events in order. Separate resize bands from connect handles and honor `ConnectTriggerMode::ClickEmitOrDrag`. Place measured chrome before publishing `FrameHits`. Respect `DockSuggested`, native indicator suppression and displaced label centers. Protect HUD cursors, IME and document-scoped clipboard ownership. Reserve `RevealOutcome::Blocked` for zero visibility and `Partial` for clipping. Keep diagnostics pull-based and debug overlays click-through.

## Architecture References

- System overview: `ARCHITECTURE.md`
- Integration & best-practices guide: `docs/best-practices.md` (verified by compile-checked `best_practices_*` recipe tests)
- Architecture Decision Records:
  - `docs/adr/0001-tri-axis-topology-and-node-anchored-edges.md`
  - `docs/adr/0002-per-axis-sizing-semantic-lod-and-two-phase-frame.md`
  - `docs/adr/0003-incremental-view-sync-semantic-dnd-and-events.md`
  - `docs/adr/0004-layout-architecture-flextree-and-shoal.md`
  - `docs/adr/0005-first-class-mindmap-editing-and-fluid-canvas.md`
  - `docs/adr/0006-v015-derived-routes-container-fold-and-host-seams.md`
  - [ADR-0007 — Motion, frame cost, readability and remote synchronization](docs/adr/0007-v016-motion-perf-readability-remote-sync.md)
  - [ADR-0008 — Production host integration](docs/adr/0008-v017-production-host-seams.md)
  - [ADR-0009 — Zero-allocation frame pipeline, shared render primitives, projected views, and tactile craft](docs/adr/0009-v018-zero-alloc-render-primitives-and-tactile-craft.md)
  - [ADR-0010](docs/adr/0010-v020-unified-routing-trunks-placement-and-styling.md)
  - [ADR-0011 — Cross-platform parity and headless ergonomics](docs/adr/0011-v021-cross-platform-parity-and-headless-ergonomics.md)
