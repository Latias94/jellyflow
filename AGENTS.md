# Jellyflow Agent Guide

## Repository map and contracts for v0.17

- **Headless crates** — Keep `jellyflow`, `jellyflow-layout` and `jellyflow-mindmap` synchronous, host-timed and compatible with `wasm32-unknown-unknown`. Keep UI and `serde_json` out of default normal dependencies. Enforce MIT OR Apache-2.0 dependency boundaries. All six crates forbid unsafe code and ship both MIT and Apache-2.0 licenses.
- **Adapters** — Edit `crates/jellyflow-gpui/src/shared/`, run `python3 tools/sync_gpui_sources.py` and verify the mirror. Use official `gpui 0.3` and test the standalone GPUI Kit lockfile with `gpui-pre` and `gpui-fast`.
- **Ownership** — Share `GraphSource` and `GraphCommandTarget` across panes. Keep branch order, container membership and authored edges independent. Derive structural connectors from `branch_parent` when configured. Give each pane its own `CanvasEngine`, measurements, folds and routes.
- **Commits** — Use `ChangeBatch::with_stamp` at planning time and validate before one atomic write. Preserve `DocumentKey`, base revisions and `ContentDelta` in receipts. Only `DropCommitOutcome::Unhandled` permits fallback. Use `verify_splice_commit` before reporting `DropCommitted`. Commit cuts and mindmap plans atomically.
- **Synchronization** — Apply trusted writes outside local history. Deliver `sync_remote_receipt` or `sync_remote_receipt_animated` before observer refresh. Release invalid captures and report skipped history conflicts. Check stamped solves against the originating pane before applying `ViewLayoutPatch`.
- **Frames** — Follow `begin_frame` → `MountPlan` → native measurement → `finish_frame`. Use `shows_full_detail()` for bodies, `accepts_adornments()` for chrome and `accepts_canonical_measurement()` for writes. Honor zoom freeze, simplified bounds and `EdgeLodPolicy`. Share paint and hit geometry across adapters.
- **Invalidation** — Check `is_spatially_synced_with` before index reuse. Skip topology scans for content edits, mask culled live edges, reuse `RibbonScratch` and borrow fold/reveal projections. Keep `DerivedEdgeRoute` view-local with semantic fallback.
- **Motion** — Preserve separate system and host preferences and update live settings in place. Forward effects and final redraws. Tick while `needs_visual_frame()` and deliver generation-checked `ViewportSettleWake` callbacks independently. Keep resize settlement separate from camera motion and preview separate from layout.
- **Native input** — Scope clipboard data by document and focus by pane. Preserve IME ownership, use `CanvasA11yFormatter` and distinguish `node.locked` from drag and resize permissions. Run egui `sync_host_mutations` after host edits. Bind GPUI callbacks to the visible window.
- **Contracts** — Reserve `RevealOutcome::Blocked` for zero visibility and `Partial` for clipping. Keep diagnostics pull-based and overlays click-through. Cover public APIs with external hosts, boundary cases, frozen JSON and runnable recipes.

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
