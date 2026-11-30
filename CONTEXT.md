# Jellyflow Project Context

This map covers the v0.6 architecture. The workspace crates and standalone showcase currently declare package version `0.5.0`. [Workspace manifest](Cargo.toml) · [Showcase manifest](examples/canvas-jellyflow/Cargo.toml)

## Crate Boundaries

- `jellyflow` owns the typed `Graph<N, E, P>`, `GraphSource`, `GraphPolicy`, and synchronous `GraphStore` with incremental adjacency, atomic `GraphChange` batches, delta undo/redo, and clipboard operations. `CanvasView` caches ephemeral geometry and edge routes and maintains spatial indexes. `scene.rs` defines `RenderLayoutPlan`, `EdgePaintPlan`, and minimap projection. `input.rs` owns gesture arbitration in `CanvasInputSession` over `CanvasController`, `viewport.rs` supplies `ViewportAnimator`, and `view.rs` supplies keyboard navigation. [Core modules](crates/jellyflow/src/lib.rs)
- `jellyflow-layout` provides DAG, tidy tree, radial mind map, and freeform layout over `GraphSource`, plus `align_nodes`, `distribute_nodes`, and `group_bounds_for_nodes`. Layout skips spatial backdrop groups by default. [Layout crate](crates/jellyflow-layout/src/lib.rs)
- `jellyflow-open-gpui` provides the retained `GraphCanvas<S>`, a searchable `NodeRegistry<S>`, and typed node widgets. The `canvas` modules translate native input, arbitrate focus, drive camera ticks, mount the two-phase scene, and compose screen-space chrome and extension slots. `MiniMap` and `CanvasControls` can be mounted on the canvas or used as standalone views. [Canvas modules](crates/jellyflow-open-gpui/src/canvas/mod.rs) · [Node modules](crates/jellyflow-open-gpui/src/node/mod.rs)
- `examples/canvas-jellyflow` exercises `GraphStore<ShowcaseNodeData, (), SignalType>` in Shader Graph and Dify-style Workflow modes. The showcase cycles backgrounds, animates Quick Search jumps and Fit View with `ViewportTransition::FAST`, and uses the selected-node toolbar and workflow condition chips for edit actions. [Showcase app](examples/canvas-jellyflow/src/app.rs)

## Feature Matrix

| Package | Default features | Opt-in features |
| --- | --- | --- |
| `jellyflow` | None | `json` enables `GraphStore` JSON import and export. |
| `jellyflow-layout` | None | None. |
| `jellyflow-open-gpui` | None | `ui-components` enables `ThemeProvider::ui_components()`. |
| `open-gpui-canvas-jellyflow` | None | `real-window-smoke` enables the smoke binary. The showcase enables the adapter's `ui-components` feature in its dependencies. |

## Key Architectural Invariants

1. The headless core is synchronous through `&self` and `&mut self`. `GraphCanvas<S>` uses `Entity<S>` directly, with `GraphStore<N, E, P>` in uncontrolled mode or an external domain implementing `GraphSource` and `CanvasDataSource` in controlled mode. [Graph source](crates/jellyflow/src/store.rs) · [GPUI data source](crates/jellyflow-open-gpui/src/canvas/data.rs)
2. `RenderLayoutPlan` mounts nodes and element chrome before measurement. `GeometryFlushElement::prepaint` flushes into `CanvasView` and refreshes `InteractionPresentation` and `EdgePaintPlan` for same-frame paint. Measurements stay in the view cache, and clearing an explicit `Node::size` invalidates the stale measurement. [Frame pipeline](docs/architecture.md#2-two-phase-frame-plan)
3. `CanvasInputSession` emits capture effects, graph changes, menu and wire-drop requests, and redraw or tick requests. Picking checks ports, foreground nodes, edges, backdrop nodes, then the background. GPUI arbitrates native focus and defers menu and wire-drop callbacks until the entity update lease has ended. [Input and focus](docs/architecture.md#3-input-camera-and-keyboard-navigation)
4. Camera commands are instant by default. Animated commands and `with_default_transition` opt in, and the frame loop stops ticking when the animation and auto-pan settle. Canvas-focused `Tab` and `Shift+Tab` cycle selectable nodes while embedded inputs keep their own keyboard handling. [Camera commands](crates/jellyflow-open-gpui/src/canvas/camera.rs) · [Keyboard dispatch](crates/jellyflow-open-gpui/src/canvas/keyboard.rs)
5. The headless crates deny unsafe code and keep their default normal dependency trees free of UI crates and `serde_json`. The upstream `dugong` pin at `58955d95` preserves this dependency boundary for layout. [Workspace dependencies](Cargo.toml) · [CI boundary check](.github/workflows/ci.yml)

## Verification Gates

The all-features nextest suites contain **76 workspace tests** and **5 showcase tests**.

```sh
cargo fmt --all --check
cargo fmt --manifest-path examples/canvas-jellyflow/Cargo.toml --check
cargo nextest run --workspace --all-features --locked
cargo test --workspace --doc --all-features --locked
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --all-features --locked
cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
cargo clippy --workspace --all-targets --no-default-features --locked -- -D warnings
cargo nextest run --manifest-path examples/canvas-jellyflow/Cargo.toml --all-features --locked
cargo clippy --manifest-path examples/canvas-jellyflow/Cargo.toml --all-targets --all-features --locked -- -D warnings
cargo bench --no-run --locked
```

Use `cargo bench -p jellyflow --bench engine_bench --locked` to compare `pick_node`, `visible_nodes`, and `drag_frame` in the 5,000-node stress case. [Engine benchmark](crates/jellyflow/benches/engine_bench.rs)

Check that both normal dependency trees are free of `open-gpui`, `egui`, `iced`, `winit`, and `serde_json`. [CI boundary check](.github/workflows/ci.yml)

```sh
cargo tree --locked --no-default-features --edges normal -p jellyflow
cargo tree --locked --no-default-features --edges normal -p jellyflow-layout
```

Run both real-window smoke modes on a machine with an active display. [Showcase manifest](examples/canvas-jellyflow/Cargo.toml)

```sh
cargo build --manifest-path examples/canvas-jellyflow/Cargo.toml --bin open-gpui-real-window-smoke --locked --features real-window-smoke
examples/canvas-jellyflow/target/debug/open-gpui-real-window-smoke
examples/canvas-jellyflow/target/debug/open-gpui-real-window-smoke --workflow
```
