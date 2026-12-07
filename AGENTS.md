# Jellyflow Agent Guide

## Verification Commands

Run all gates before committing. For parallel worktrees, use a dedicated `--target-dir` per branch.

```sh
cargo fmt --all --check
cargo fmt --manifest-path examples/study-canvas/Cargo.toml --check
cargo fmt --manifest-path examples/shader-graph/Cargo.toml --check
cargo fmt --manifest-path examples/egui-studio/Cargo.toml --check
cargo nextest run --workspace --all-features
cargo nextest run -p jellyflow -p jellyflow-layout --no-default-features
cargo test --workspace --doc --all-features
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --all-features
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo clippy -p jellyflow -p jellyflow-layout --all-targets --no-default-features -- -D warnings
cargo check -p jellyflow-gpui --no-default-features --features gpui-fast
cargo check -p jellyflow --target wasm32-unknown-unknown --no-default-features
cargo check -p jellyflow-layout --target wasm32-unknown-unknown
cargo check -p jellyflow-layout --target wasm32-unknown-unknown --no-default-features
cargo check -p jellyflow-egui --target wasm32-unknown-unknown
cargo clippy --manifest-path examples/study-canvas/Cargo.toml --all-targets --locked -- -D warnings
cargo test --manifest-path examples/study-canvas/Cargo.toml --locked
cargo clippy --manifest-path examples/shader-graph/Cargo.toml --all-targets --locked -- -D warnings
cargo test --manifest-path examples/shader-graph/Cargo.toml --locked
cargo clippy --manifest-path examples/egui-studio/Cargo.toml --all-targets --locked -- -D warnings
cargo test --manifest-path examples/egui-studio/Cargo.toml --locked
cargo check --manifest-path examples/egui-studio/Cargo.toml --target wasm32-unknown-unknown --lib --locked
cargo bench -p jellyflow --no-run
```

Headless boundary check (all 4 default & no-default `--target all --edges normal` dependency trees must exclude UI frameworks, `serde_json`, and copyleft-only EPL/GPL crates):

```sh
cargo tree --target all --edges normal --format "{p} {l}" -p jellyflow
cargo tree --target all --no-default-features --edges normal --format "{p} {l}" -p jellyflow
cargo tree --target all --edges normal --format "{p} {l}" -p jellyflow-layout
cargo tree --target all --no-default-features --edges normal --format "{p} {l}" -p jellyflow-layout
```

## Repository Invariants

- **Renderer-agnostic synchronous core**: `jellyflow` and `jellyflow-layout` enforce `#![forbid(unsafe_code)]`, stay strictly synchronous (`&self` / `&mut self`, zero `Rc<RefCell>`, zero system-clock reads — host supplies `dt_secs`), compile on `wasm32-unknown-unknown`, and keep default normal deps free of UI frameworks, `serde_json`, and copyleft crates (MIT OR Apache-2.0 only).
- **Document vs. view ownership**: Persistent topology and payloads belong to `Graph<N, E, P>` / `GraphSource`. Ephemeral measurements, spatial indexes, routed paths, selection, hover, animations, and view-local fold/focus overrides belong to `CanvasView` / `CanvasInputSession`. Never store `selected`, `dragging`, or `measured` on `Node<N>`.
- **Canonical measurement protection**: Only `NodeLod::Full` resting passes update canonical `measured_sizes`. Live resize previews and `Compact`/`Overview` LOD passes render from ephemeral presentation without mutating canonical measurements.
- **Tri-axis topology separation**: Ordered branch hierarchy (`branch_parent`, `sibling_order`, `branch_side`), canvas container membership (`container`, `extent`, `expand_container`), and edges (`source`, `target`, `EdgeAnchor`, `EdgeKind`) are orthogonal. Reference/cross-link edges never participate in tree layout.
- **Two-phase same-frame pipeline**: Adapters execute Phase A (`build_render_layout_plan`) -> layout/measurement flush (`set_node_geometry`) -> Phase B (`build_edge_paint_plan`) so edges, guides, and drop previews render with zero 1-frame lag without requiring GPU `SubtreeTransform`.
- **Incremental sync & revision safety**: `CanvasView::sync_graph` keys its cache on `(source_id, topology_rev, geometry_rev)` so switching documents with identical revision numbers never reuses stale indexes, and payload-only edits (`content_rev`) never trigger full-graph topology rescans.
- **Seam evolution**: Public cross-seam structs and enums (`NodeFacts`, `EdgeFacts`, `RenderLayoutOptions`, `SessionEffects`, `CanvasEvent`, `DropIntent`, etc.) carry `#[non_exhaustive]` or private fields with builders and readers.
- **Zero idle frame ticks**: `CanvasInputSession::needs_tick()` is `true` strictly while viewport animation, layout animation, or drag auto-pan is active.

## Architecture References

- System overview: `ARCHITECTURE.md`
- Architecture Decision Records:
  - `docs/adr/0001-tri-axis-topology-and-node-anchored-edges.md`
  - `docs/adr/0002-per-axis-sizing-semantic-lod-and-two-phase-frame.md`
  - `docs/adr/0003-incremental-view-sync-semantic-dnd-and-events.md`
  - `docs/adr/0004-layout-architecture-flextree-and-shoal.md`
