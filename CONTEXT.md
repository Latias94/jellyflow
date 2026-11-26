# Jellyflow Project Context

High-signal architecture & verification map for agents working in this repository.

## Crate Boundaries

- `crates/jellyflow` — Unified headless node-graph engine: generic `Graph<N = (), E = (), P = ()>` (`BTreeMap`, `serde`, optional `json` feature), `GraphSource` read trait (`Cow<'a, str>` facts, `Option<u64>` revision, default O(E) edge traversal), `GraphPolicy` (`policy.rs`), `GraphChange` enum, synchronous `GraphStore` with incremental `GraphIndex`, compact delta `UndoOp` stack, atomic `transaction`/`apply_changes` with rollback, and `GraphClipboard` copy/paste/duplicate; `CanvasView` ephemeral layout/route/spatial cache with `O(k log k)` / `O(k)` `draw_rank` visibility/picking and stationary-edge skip (`resolve_edge_if_moved`); edge routing/flattening/hit-testing; and modular `interaction/{mod.rs, snap.rs}` synchronous `CanvasController` (drag & resize with neighbor alignment + grid snap, live `port_compatibility`, click-to-connect, reconnect, marquee nodes+edges, auto-pan). Zero `unsafe`, zero UI/platform deps, zero mandatory `serde_json`.
- `crates/jellyflow-layout` — Optional headless layout algorithms (`Dag` via `dugong`, `TidyTree`, `RadialMindMap`, `Freeform`) over `&(impl GraphSource + ?Sized)` with flat `LayoutOptions` + measured sizes. Zero `unsafe`, zero UI deps.
- `crates/jellyflow-open-gpui` — Strongly typed native retained Open GPUI adapter (`GraphCanvas<S>`, `NodeContext<S>`, `NodeRegistry<S>`, modular `scene.rs`) targeting `Latias94/open-gpui` (`main` `37afec30`). Uses native `PathBuilder::stroke` + `dash_array` (no `lyon`), `SubtreeTransform` smooth zoom, `PinchEvent`, Capture-phase active drag + hitbox-gated Bubble hover, post-nodes `prepaint` geometry flush (zero `entity.update` in `paint`), `EdgeAboveNodes` overlay for active wires, stationary `EdgePathCache` reuse during drags, connection preview arrows + live port compatibility dimming + rejection-reason badges, edge label pills, zoom-invariant screen-space 4-corner node resize handles, selected-edge floating reconnect knobs, `Cmd/Ctrl+C/V/D/0/+/-` shortcuts, built-in `MiniMap` (frozen-projection drag, live drag/resize mirroring, batched edge overview) + `CanvasControls` HUDs, and dynamic `ThemeProvider` (with optional `ui-components` `ThemeResolver` feature). Zero `unsafe`, zero `serde_json`.
- `examples/canvas-jellyflow` — Flagship Shader Graph + Dify Workflow showcase built directly on `GraphStore<ShowcaseNodeData, (), SignalType>` and `open-gpui-real-window-smoke` binary.

## Key Architectural Invariants

1. **Synchronous `&self`/`&mut self` core**: No `Rc<RefCell>` in headless crates, no async paginated spatial queries, no cross-frame feedback tokens.
2. **Ephemeral measurements**: Measured node sizes and port rects live strictly in `CanvasView`, never written back to persistent `Node::size` or undo history.
3. **Zero-JSON strongly typed Controlled / Uncontrolled mode**: `GraphCanvas<S>` runs directly over `Entity<S: CanvasDataSource>` — any `GraphStore<N, E, P>` works out of the box, and external domains implement `GraphSource + CanvasDataSource` directly without `serde_json::Value` mirrors.
4. **Headless cleanliness**: `jellyflow` and `jellyflow-layout` must never pull in `open-gpui` or any windowing/platform crate.

## Verification Gates

```sh
cargo fmt --all --check
cargo nextest run --workspace --all-features --locked
cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
cargo nextest run --manifest-path examples/canvas-jellyflow/Cargo.toml --all-features --locked
cargo clippy --manifest-path examples/canvas-jellyflow/Cargo.toml --all-targets --all-features --locked -- -D warnings
cargo build --manifest-path examples/canvas-jellyflow/Cargo.toml --bin open-gpui-real-window-smoke --locked --features real-window-smoke
examples/canvas-jellyflow/target/debug/open-gpui-real-window-smoke
examples/canvas-jellyflow/target/debug/open-gpui-real-window-smoke --workflow
```
