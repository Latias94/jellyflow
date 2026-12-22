# Jellyflow Agent Guide

## Repository map and contracts for v0.16

- **Headless crates** — Keep `jellyflow`, `jellyflow-layout` and `jellyflow-mindmap` synchronous, driven by host time and compatible with `wasm32-unknown-unknown`. Use ordinary borrows, keep clocks in the host and enforce MIT OR Apache-2.0 dependency boundaries. Keep UI frameworks and `serde_json` out of default normal dependencies. All six published crates forbid unsafe code and ship both licenses.
- **Adapters** — Keep `jellyflow-gpui` on official `gpui 0.3`. Edit shared code in `crates/jellyflow-gpui/src/shared/`, run `python3 tools/sync_gpui_sources.py`, then verify the mirror. `jellyflow-gpui-kit` has a standalone lockfile and `gpui-kit 1.0` with `gpui-pre` by default or `gpui-fast` (0.1.23) by choice.
- **Ownership** — Keep payloads and topology on `Graph` behind `GraphSource` and `GraphCommandTarget`. Treat branch order, container membership and authored edges as independent axes. Derive structural connectors from `branch_parent` when configured. Keep selection, measurements, indexes, derived routes and fold overrides on `CanvasView` or `CanvasEngine`.
- **Frames** — Follow `begin_frame` → `MountPlan` → native measurement → `finish_frame`. Use `shows_full_detail()` for bodies, `accepts_adornments()` for chrome and `accepts_canonical_measurement()` for resting full-detail writes. Honor zoom freeze, pixel thresholds and `EdgeLodPolicy`. Share `resolve_edge_label_rects`, `resolve_marker_stroke_width`, `resolve_edge_stroke_interval_with_cap`, `resolve_edge_visual_spec` and `clip_hit_rect` across adapters. Keep visual and minimum hit bounds separate. Keep egui IME, focus gating and `sync_host_mutations` consistent per pass.
- **Invalidation** — Use `CanvasView::is_spatially_synced_with` or `CanvasEngine::is_spatially_synced_with` to verify document identity and topology/geometry revisions before reusing indexes. Skip topology scans for content-only edits. Separate `ViewRevisions`, mask culled live edges, reuse `RibbonScratch` and use zero-clone fold/reveal projections in core and mindmap. Keep solver corridors in `DerivedEdgeRoute` with a semantic fallback.
- **Motion** — Configure all channels through `MotionProfile`. Forward events and redraws from `CanvasEngine::set_motion_profile_with_effects`. Supply `CanvasInput::Tick` while `needs_visual_frame()` is true. It covers physical work (`needs_tick()`) plus optical and exit fades. Share one generation-checked `ViewportSettleWake` across camera motion and positive-to-positive viewport resizes. Treat the first valid size as the baseline and stop polling at rest. Paint `ExitingScene` as vector shells. Use one displayed top-left and size for folding, proxy routes and hits. Move hidden members atomically.
- **Interaction** — Keep coupled policies algebraic and setters non-destructive. Opt into `SideAnchorFanOutPolicy`, `EdgeCrossingPolicy` and `OffscreenIndicatorPolicy` independently. Share one scale for proportional resize. Preserve keyboard focus cues and use `format_node_item_a11y_label` and `format_selection_announcement_for`. Use `ToolMode::Custom`, `set_extra_content_bounds` and `set_external_text_editing` for host tools.
- **Commits** — Stamp spatial drops and cuts with geometry revisions. Apply the validated `DropRequest` once. Only `DropCommitOutcome::Unhandled` permits fallback. Emit `DropCommitted` on semantic completion and read `DropIntent::AttachToEdge.progress` directly. Keep grouping and `GraphStore::ungroup_container` atomic.
- **Remote changes** — Apply trusted edits outside local history. Deliver each receipt through `sync_remote_receipt` or `sync_remote_receipt_animated` before observer refresh. Advance valid gesture stamps and release invalid captures. Surface `UndoOutcome` conflicts from guarded undo/redo.
- **Diagnostics** — Pull `CanvasDiagnostics` on demand. Default `DebugOverlayOptions` to off. After hit registration, paint the `DebugOverlayScene` from `CanvasEngine::build_debug_overlay_scene` without adding hit targets.
- **Contracts** — Reserve `RevealOutcome::Blocked` for zero visibility and `Partial` for clipping. Preserve monotonic timeline and matrix queries. Evolve public seams with `#[non_exhaustive]` or private fields and builders. Cover policy matrices, one-ULP boundaries, degenerate geometry, state transitions, frozen JSON and runnable `best_practices_*` recipes.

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
