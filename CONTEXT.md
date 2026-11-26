# Jellyflow Project Context

High-signal architecture & verification map for agents working in this repository.

## Crate Boundaries

- `crates/jellyflow` — Unified headless node-graph engine: generic `Graph<N, E>` (`BTreeMap`, `serde`), `GraphSource` read trait, `GraphChange` enum, synchronous `GraphStore` with `UndoStack` and `GraphPolicy` + custom connection validator, `CanvasView` ephemeral layout/route/spatial cache, edge routing/flattening/hit-testing, and synchronous `CanvasController`. Zero `unsafe`, zero UI/platform deps.
- `crates/jellyflow-layout` — Optional headless layout algorithms (`Dag`, `TidyTree`, `RadialMindMap`, `Freeform`) over `&dyn GraphSource` with flat `LayoutOptions` + measured sizes. Zero `unsafe`, zero UI deps.
- `crates/jellyflow-open-gpui` — Native retained Open GPUI adapter targeting `Latias94/open-gpui` (`main` `37afec30`). Uses native `PathBuilder::stroke` (no `lyon`), `SubtreeTransform` smooth zoom, and single-pass `prepaint -> paint` zero-lag edge rendering. Zero `unsafe`.
- `examples/canvas-jellyflow` — Flagship Shader Graph + Dify Workflow app and `open-gpui-real-window-smoke` binary.

## Key Architectural Invariants

1. **Synchronous `&self`/`&mut self` core**: No `Rc<RefCell>`, no async paginated spatial queries, no cross-frame feedback tokens, no distributed field reconcilers.
2. **Ephemeral measurements**: Measured node sizes and port rects live strictly in `CanvasView`'s `LayoutCache`, never written back to persistent `Node::size` or undo history.
3. **Unified Controlled / Uncontrolled mode**: `GraphCanvas` runs over `Entity<T: CanvasDataSource>` — `GraphStore` works out of the box, and external domains implement `CanvasDataSource` directly without copying or incarnation tables.
4. **Headless cleanliness**: `jellyflow` and `jellyflow-layout` must never pull in `open-gpui` or any windowing/platform crate.

## Verification Gates

```sh
cargo fmt --all --check
cargo nextest run --workspace --locked
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo nextest run --manifest-path examples/canvas-jellyflow/Cargo.toml --all-features --locked
cargo clippy --manifest-path examples/canvas-jellyflow/Cargo.toml --all-targets --all-features --locked -- -D warnings
cargo build --manifest-path examples/canvas-jellyflow/Cargo.toml --bin open-gpui-real-window-smoke --locked --features real-window-smoke
examples/canvas-jellyflow/target/debug/open-gpui-real-window-smoke
examples/canvas-jellyflow/target/debug/open-gpui-real-window-smoke --workflow
```
