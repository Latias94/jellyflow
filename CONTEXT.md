# Jellyflow Project Context

High-signal architecture & verification map for agents working in this repository.

## Crate Boundaries

- `crates/jellyflow` — Unified headless node-graph engine: generic `Graph<N = (), E = (), P = ()>` (`BTreeMap`, `serde`, optional `json` feature), `Node::z_index` layering + `Node::group` spatial backdrop frames, `GraphSource` read trait (`Cow<'a, str>` facts, `Option<u64>` revision, default O(E) edge traversal), `GraphPolicy` (`policy.rs`), `GraphChange` enum (incl. `SetEdgeRoute`), synchronous `GraphStore` with incremental `GraphIndex`, compact delta `UndoOp` stack, atomic `transaction`/`apply_changes` with rollback, and `GraphClipboard` copy/paste/duplicate; `CanvasView` ephemeral layout/route/spatial cache with `O(k log k)` / `O(k)` `(z_index, draw_rank)` visibility/picking, `nodes_contained_in`, `fit_nodes`, and stationary-edge skip (`resolve_edge_if_moved`); edge routing/flattening/hit-testing; modular `interaction/{mod.rs, snap.rs}` synchronous `CanvasController` (drag, spatial group carry + Alt-detach, resize with neighbor alignment + grid snap, orthogonal/smooth-step edge midpoint bend dragging, live `port_compatibility`, click-to-connect, reconnect, marquee nodes+edges, auto-pan); plus zero-dependency release benchmark (`benches/engine_bench.rs`). Zero `unsafe`, zero UI/platform deps, zero mandatory `serde_json`.
- `crates/jellyflow-layout` — Optional headless layout algorithms (`Dag` via `dugong`, `TidyTree`, `RadialMindMap`, `Freeform`, skipping backdrop `Node::group` frames by default) plus `align_nodes`, `distribute_nodes`, and `group_bounds_for_nodes` over `&(impl GraphSource + ?Sized)`. Zero `unsafe`, zero UI deps.
- `crates/jellyflow-open-gpui` — Strongly typed native retained Open GPUI adapter (`GraphCanvas<S>`, `NodeContext<S>`, `NodeRegistry<S>` with ranked `search()`, `NodeCard`, `GroupFrame`, modular `scene.rs`) targeting `Latias94/open-gpui` (`main` `37afec30`). Layered rendering (`grid -> backdrop z<0 group frames -> resting edges -> foreground z>=0 nodes -> labels -> prepaint flush -> EdgeAboveNodes overlay -> screen-space resize/reconnect/bend/rejection handles -> HUDs`), native `PathBuilder::stroke` + `dash_array` (no `lyon`), `SubtreeTransform` smooth zoom, `PinchEvent`, `focus_node`/`focus_nodes`, Capture-phase active drag + hitbox-gated Bubble hover, stationary `EdgePathCache` reuse during drags, connection preview arrows + live port compatibility dimming + rejection-reason badges, `Cmd/Ctrl+C/V/D/0/+/-` shortcuts, built-in `MiniMap` (layered groups/edges/nodes, frozen-projection drag, live mirroring) + `CanvasControls` HUDs, and dynamic `ThemeProvider` (`ui-components` feature). Zero `unsafe`, zero `serde_json`.
- `examples/canvas-jellyflow` — Flagship Shader Graph + Dify Workflow showcase built directly on `GraphStore<ShowcaseNodeData, (), SignalType>` with backdrop `GroupFrame` sections, `SmoothStep` bendable workflow edges, `Cmd/Ctrl+K` Quick Search / Jump-to-Node palette, alignment/distribution, 4-target context menu, grid-snap toggle, theme toggle, and `open-gpui-real-window-smoke` binary.

## Key Architectural Invariants

1. **Synchronous `&self`/`&mut self` core**: No `Rc<RefCell>` in headless crates, no async paginated spatial queries, no cross-frame feedback tokens.
2. **Ephemeral measurements**: Measured node sizes and port rects live strictly in `CanvasView`, never written back to persistent `Node::size` or undo history (transitioning `Node::size` from `Some` to `None` drops stale measured size cleanly).
3. **Zero-JSON strongly typed Controlled / Uncontrolled mode**: `GraphCanvas<S>` runs directly over `Entity<S: CanvasDataSource>` — any `GraphStore<N, E, P>` works out of the box, and external domains implement `GraphSource + CanvasDataSource` directly without `serde_json::Value` mirrors.
4. **Re-entrancy-safe callbacks & layered picking**: `on_context_menu` and `on_wire_drop` dispatch via `window.defer` outside `GraphCanvas`'s entity update lease; idle hover, click, and context-menu picking follow exact paint order (`Port -> Foreground node (z >= 0) -> Edge -> Backdrop node (z < 0) -> Background`).
5. **Headless cleanliness**: `jellyflow` and `jellyflow-layout` must never pull in `open-gpui` or any windowing/platform crate (`uuid` uses `["v4", "serde", "js"]` without `sha1_smol`).

## Verification Gates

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
cargo build --manifest-path examples/canvas-jellyflow/Cargo.toml --bin open-gpui-real-window-smoke --locked --features real-window-smoke
examples/canvas-jellyflow/target/debug/open-gpui-real-window-smoke
examples/canvas-jellyflow/target/debug/open-gpui-real-window-smoke --workflow
```
