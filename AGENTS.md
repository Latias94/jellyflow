# Jellyflow Agent Guide

## Repository map and contracts for v0.18

- **Headless crates** — Keep `jellyflow`, `jellyflow-layout` and `jellyflow-mindmap` synchronous, host-timed and compatible with `wasm32-unknown-unknown`. Keep UI and `serde_json` out of default normal dependencies. Enforce MIT OR Apache-2.0 dependency boundaries. All six crates forbid unsafe code and ship both MIT and Apache-2.0 licenses.
- **Adapters** — Edit `crates/jellyflow-gpui/src/shared/`, run `python3 tools/sync_gpui_sources.py` and verify the mirror. Reuse `jellyflow::paint`, `jellyflow::stroke`, `ImeState`, and `ClipboardOwnershipTracker` across GPUI, egui and SVG export rather than duplicating geometry. Use official `gpui 0.3` and test standalone GPUI Kit with `gpui-pre` and `gpui-fast`.
- **Ownership & projection** — Share `GraphSource` and `GraphCommandTarget` across panes; give each pane its own `CanvasEngine`, `PaneId`, measurements, folds, routes, and `KeymapOverrides`. Use `ProjectedView` for read-only coordinates or `ProjectedNodesOnly` for mixed panes. Gate gestures with `CanvasView::can_drag_node` and `can_resize_node`, writes with `locks_node_coordinates`. Preserve projections across focus changes and fit the camera explicitly.
- **Commits & drops** — Use `ChangeBatch::with_stamp` at planning time and validate before one atomic write. Preserve `DocumentKey`, base revisions and `ContentDelta` in receipts. Deliver all `committed_receipts()` in order. `DropHandler` receives `&CanvasView`; only `DropCommitOutcome::Unhandled` permits fallback. Use `commit_resolved_splice_drop` / `verify_splice_commit` for mixed-anchor splices, `apply_stamped_layout_to_engine` for stamped solves, and `apply_mindmap_plan_to_engine` for atomic mindmap commits.
- **Synchronization** — Apply trusted writes outside local history and deliver `sync_remote_receipt` / `sync_remote_receipt_animated` before observer refresh. Fold multi-step effects with `CanvasEffects::merge` and drain `take_pending_effects()`. Emit `NodeFoldToggled`, `FocusRootChanged` and `ViewportSettled` once per transition.
- **Zero-alloc frames** — Reuse `MountPlan`, `FramePlan` and `StrokeWalkScratch` via `begin_frame_into` → native measurement → `finish_frame_into` (`FinishFrameStatus`). Keep steady-state frames at 0 allocations (`tests/zero_alloc_frame.rs`). Use `shows_full_detail()` for bodies, `accepts_adornments()` for chrome and `accepts_canonical_measurement()` for writes. Honor `FrameBudgetPolicy`, `CrossingBudgetPolicy`, zoom freeze, and `EdgeLodPolicy`.
- **Motion & wakes** — Drive scheduling from orthogonal `engine.wake_demand() -> CanvasWake { redraw, motion, settle }` and read-only `engine.tick(&source, dt)`. Keep system and host `reduce_motion` separate, update live settings in place, and deliver generation-checked `ViewportSettleWake` callbacks independently.
- **Tactile craft & input** — Keep `ResizeHandleStyle::CornersWithEdgeHit` decoupled from cardinal connect handles, honor `ConnectTriggerMode::ClickEmitOrDrag`, cull handles and indicators against `occluders`/minimap/LOD/small cards, anchor edge-label drags to published `FrameHits` visual centers, scope clipboard by document, and protect HUD/overlay cursors and IME ownership.
- **Contracts** — Reserve `RevealOutcome::Blocked` for zero visibility and `Partial` for clipping. Keep diagnostics (`FrameProtocolCounters`) pull-based and overlays click-through. Cover public APIs with external hosts, zero-alloc gates, frozen JSON and runnable recipes.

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
