# Jellyflow Agent Guide

## Verification Commands

Run all gates before committing. For parallel worktrees, use a dedicated `--target-dir` per branch.

```sh
python3 tools/sync_gpui_sources.py --check
python3 tools/check_boundaries.py
cargo fmt --all --check
cargo fmt --manifest-path crates/jellyflow-gpui-kit/Cargo.toml --check
cargo fmt --manifest-path examples/study-canvas/Cargo.toml --check
cargo fmt --manifest-path examples/shader-graph/Cargo.toml --check
cargo fmt --manifest-path examples/egui-studio/Cargo.toml --check
cargo fmt --manifest-path examples/gpui-minimal/Cargo.toml --check
cargo nextest run --workspace --all-features --locked
cargo nextest run --manifest-path crates/jellyflow-gpui-kit/Cargo.toml --no-default-features --features gpui-pre --locked
cargo nextest run --manifest-path crates/jellyflow-gpui-kit/Cargo.toml --no-default-features --features gpui-fast --locked
cargo nextest run -p jellyflow -p jellyflow-layout -p jellyflow-mindmap --no-default-features --locked
cargo test --workspace --doc --all-features --locked
cargo test --manifest-path crates/jellyflow-gpui-kit/Cargo.toml --doc --locked
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --all-features --locked
RUSTDOCFLAGS="-D warnings" cargo doc --manifest-path crates/jellyflow-gpui-kit/Cargo.toml --no-deps --locked
cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
cargo clippy --manifest-path crates/jellyflow-gpui-kit/Cargo.toml --all-targets --no-default-features --features gpui-pre --locked -- -D warnings
cargo clippy --manifest-path crates/jellyflow-gpui-kit/Cargo.toml --all-targets --no-default-features --features gpui-fast --locked -- -D warnings
cargo clippy -p jellyflow -p jellyflow-layout -p jellyflow-mindmap --all-targets --no-default-features --locked -- -D warnings
cargo check -p jellyflow --target wasm32-unknown-unknown --no-default-features --locked
cargo check -p jellyflow --target wasm32-unknown-unknown --features json --locked
cargo check -p jellyflow-layout --target wasm32-unknown-unknown --locked
cargo check -p jellyflow-layout --target wasm32-unknown-unknown --no-default-features --locked
cargo check -p jellyflow-layout --target wasm32-unknown-unknown --all-features --locked
cargo check -p jellyflow-mindmap --target wasm32-unknown-unknown --no-default-features --locked
cargo check -p jellyflow-mindmap --target wasm32-unknown-unknown --features shoal --locked
cargo check -p jellyflow-egui --target wasm32-unknown-unknown --locked
cargo clippy --manifest-path examples/study-canvas/Cargo.toml --all-targets --locked -- -D warnings
cargo clippy --manifest-path examples/study-canvas/Cargo.toml --all-targets --no-default-features --features gpui-fast --locked -- -D warnings
cargo nextest run --config-file .config/nextest.toml --manifest-path examples/study-canvas/Cargo.toml --locked
cargo clippy --manifest-path examples/shader-graph/Cargo.toml --all-targets --locked -- -D warnings
cargo clippy --manifest-path examples/shader-graph/Cargo.toml --all-targets --no-default-features --features gpui-fast --locked -- -D warnings
cargo nextest run --config-file .config/nextest.toml --manifest-path examples/shader-graph/Cargo.toml --locked
cargo clippy --manifest-path examples/egui-studio/Cargo.toml --all-targets --locked -- -D warnings
cargo nextest run --manifest-path examples/egui-studio/Cargo.toml --locked
cargo check --manifest-path examples/egui-studio/Cargo.toml --target wasm32-unknown-unknown --lib --locked
cargo clippy --manifest-path examples/gpui-minimal/Cargo.toml --all-targets --locked -- -D warnings
cargo nextest run --config-file .config/nextest.toml --manifest-path examples/gpui-minimal/Cargo.toml --locked
cargo bench -p jellyflow --no-run --locked
```

Release verification (before tagging `vX.Y.Z`):

```sh
python3 tools/release_changelog.py --verify --version X.Y.Z
python3 tools/publish_workspace.py --dry-run
```

## Repository Invariants

- **Renderer-agnostic synchronous core**: `jellyflow`, `jellyflow-layout`, and `jellyflow-mindmap` enforce `#![forbid(unsafe_code)]`, stay strictly synchronous (`&self` / `&mut self`, zero `Rc<RefCell>`, zero system-clock reads — host supplies `dt_secs`), compile on `wasm32-unknown-unknown`, and keep default normal deps free of UI frameworks, `serde_json`, and copyleft crates (MIT OR Apache-2.0 only).
- **Isolated GPUI adapters & deterministic mirror**: `jellyflow-gpui` depends strictly on official Zed `gpui 0.3` (zero `gpui-kit` deps); `jellyflow-gpui-kit` (standalone `[workspace]` + `Cargo.lock`) depends strictly on `gpui-kit 1.0` (`gpui-pre` default targeting official `gpui 0.3`, `gpui-fast` opt-in targeting `gpui-fast 0.1.23`). Canonical shared adapter code lives under `crates/jellyflow-gpui/src/shared/`; after editing any file there, run `python3 tools/sync_gpui_sources.py` and verify with `--check`.
- **Document vs. view ownership**: Persistent topology and payloads belong to `Graph<N, E, P>` / `GraphSource` / `GraphCommandTarget`. Ephemeral measurements, spatial indexes, routed paths, selection, hover, animations, and view-local fold/focus overrides belong to `CanvasView` / `CanvasEngine`. Never store `selected`, `dragging`, or `measured` on `Node<N>`.
- **Canonical measurement, zoom stability & LOD predicates**: Drive full card bodies from `NodeLayoutItem::shows_full_detail()` and adornments from `accepts_adornments()`; only `NodeLod::Full` resting passes (`accepts_canonical_measurement()`) update canonical `measured_sizes`, while live resize previews, animations, `ZoomMeasurementPolicy::FreezeMeasuredDuringZoom` (default for already-measured cards during active zoom), and `Compact`/`Overview` passes render from ephemeral presentation. Pair optional per-card pixel thresholds (`compact_min_extent_px`, `overview_min_extent_px`) with `EdgeLodPolicy` for high-density zoom-outs.
- **Tri-axis topology separation**: Ordered branch hierarchy (`branch_parent`, `sibling_order`, `branch_side`), canvas container membership (`container`, `extent`, `expand_container`), and edges (`source`, `target`, `EdgeAnchor`, `EdgeKind`) are orthogonal. Reference/cross-link edges never participate in tree layout.
- **Two-phase same-frame pipeline**: Adapters execute Phase A (`CanvasEngine::begin_frame` -> `MountPlan`) -> native layout/port measurement -> Phase B (`CanvasEngine::finish_frame` -> `FramePlan` + `HitPlan`) so edges, chrome, drop badges, and hit testing stay in sync with zero 1-frame lag without requiring GPU `SubtreeTransform`.
- **Incremental sync & revision safety**: `CanvasView::sync_graph` keys its cache on `(source_id, topology_rev, geometry_rev)` so switching documents with identical revision numbers never reuses stale indexes, and payload-only edits (`content_rev`) never trigger full-graph topology rescans. Spatial drops and cuts carry `expected_geometry_rev` in the `ChangeBatch`.
- **Structural & derived routes**: In `StructuralConnectorMode::DerivedFromBranchHierarchy`, `branch_parent` is authoritative (`ViewEdgeId::Structural(child)` vs. `ViewEdgeId::Authored(id)`; shared fork trunks are paint-only). Keep compound-DAG / obstacle solver corridors in view-owned `DerivedEdgeRoute` (`LayoutResult::to_derived_edge_routes` + `set_derived_edge_routes`) with semantic fallback routes (`EdgeRoute::SmoothStep` / `Bezier`) rather than persisting wall-pinned polylines into the document.
- **First-class container folding & host seams**: Use `Node::container_collapsed` / `set_view_container_collapsed[_with_animation]` / `set_collapsed_container_size` for folded containers (top-left anchored headers, proxied cross-container edges, atomic hidden-member delta propagation). Feed world-space overlays via `set_extra_content_bounds`, host drawing tools via `ToolMode::Custom`, and inline host text editors via `set_external_text_editing(bool)`.
- **Atomic drops**: A handler receives one validated `DropRequest` and returns a `DropCommitOutcome`. Commit edits together using the stamped default batch or one transaction. Only `Unhandled` allows fallback. Emit `DropCommitted` only on semantic completion. Read `DropIntent::AttachToEdge.progress` directly instead of straight-line endpoint interpolation.
- **Single-source algebraic policies**: Model coupled or mutually exclusive configuration as one enum (`WheelMode::{Zoom, Pan, Auto { unknown }}`, `DropPolicy::edge_drop_mode`, `NodeConnectHandleRolePolicy` / `NodeConnectHandleVisibility`, `MindmapLayout`, `ReflowPolicy`, `CollapsedContainerSizing`) so contradictory states are unrepresentable and non-destructive setters (`set_safe_insets`, `set_input_bindings`, `set_branch_layout_mode`) never cancel active springs or gestures.
- **Truthful outcomes & monotonic geometry**: Reserve `RevealOutcome::Blocked` strictly for 0 px visible targets (`Partial` reports visible-but-clipped cards, with `RevealPlan::is_constrained()` flagging constraint clamping); keep `TimelineGeometry::{coord_for_time, time_for_coord, divider_before_time}` and `MatrixGeometry::{cell_at_point, nearest_cell}` strictly monotonic across all scales and axes.
- **Shared adapter geometry, strokes & host state**: Derive edge label paint, knockout, and hit rectangles from core `resolve_edge_label_rects(...)`, stroke/marker geometry from core `resolve_marker_stroke_width`, `resolve_edge_stroke_interval_with_cap`, `resolve_edge_visual_spec`, and hit clipping from `clip_hit_rect` in both `jellyflow-egui` and `jellyflow-gpui` (separating visual label rects from expanded `min_hit_size` in `FrameHits`); keep `jellyflow-egui` `ime_state`, focused-window repaint gating, and pass-scoped `sync_host_mutations` backed by one shared state.
- **Packaging & mechanical hygiene**: All 6 published crates enforce `#![forbid(unsafe_code)]`, ship `LICENSE-APACHE` and `LICENSE-MIT`, and pass `tools/check_boundaries.py`; headless crates ban `SystemTime::now`/`Instant::now`/`thread::sleep` via `clippy.toml`; `.config/nextest.toml` provides `default`, `fast`, and `ci` profiles.
- **Seam evolution**: Public cross-seam structs and enums (`NodeFacts`, `EdgeFacts`, `RenderLayoutOptions`, `CanvasEffects`, `CanvasEvent`, `DropIntent`, `ApplyOutcome`, `LayoutRequest`, etc.) carry `#[non_exhaustive]` or private fields with builders and readers.
- **Zero idle frame ticks**: `CanvasEngine::needs_tick()` is `true` strictly while viewport animation, layout animation, or drag auto-pan is active.
- **Contract-driven gate tests**: Back policy truth tables (`invariants_matrix`, `Theme × Layout` matrices, pairwise cross-feature combinations such as collapsed containers × derived routes/layout pins), non-dyadic `f32` 1-ULP geometry/seam/clearance cases, interleaved engine transitions (`engine_state_machine_fuzz`), degenerate geometry (`degenerate_geometry`), frozen prior-version JSON fixtures (`serde_compat`), and `docs/best-practices.md` recipes with runnable compile-checked tests (verifying release-doc API names against live source).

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
