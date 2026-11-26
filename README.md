# Jellyflow

Headless Rust node-graph engine and native [Open GPUI](https://github.com/Latias94/open-gpui) canvas adapter.

```text
Graph / GraphSource -> CanvasView + CanvasController -> GraphCanvas<S> (or any UI adapter)
```

## Workspace

| Crate | Role |
| --- | --- |
| `jellyflow` | Portable generic `Graph<N, E, P>`, synchronous `GraphStore` with incremental adjacency index + delta undo/redo + atomic transactions, `GraphSource` / `GraphChange` controlled-or-uncontrolled contract, `CanvasView` ephemeral layout & route cache, spatial grid, edge routing & hit testing, and synchronous `CanvasController`. |
| `jellyflow-layout` | Optional headless layout algorithms (`Dag` via `dugong`, `TidyTree`, `RadialMindMap`, `Freeform`) plus `align_nodes`, `distribute_nodes`, and `group_bounds_for_nodes`. |
| `jellyflow-open-gpui` | Strongly typed native retained Open GPUI canvas (`GraphCanvas<S>`), zero-JSON `NodeContext<S>`, searchable `NodeRegistry<S>`, `NodeCard` + backdrop `GroupFrame` (`z_index < 0` with spatial drag & Alt-detach), zoom-invariant `PortHandle` with live compatibility highlighting, layered zero-lag `PathBuilder` edges with `EdgeAboveNodes` + rejection badges + midpoint bend handles, zoom-invariant 4-corner resize handles, selected-edge reconnect knobs, `focus_node`/`focus_nodes`, `Cmd/Ctrl+C/V/D/0/+/-` shortcuts, built-in `MiniMap` + `CanvasControls`, smooth `SubtreeTransform` zoom + pinch, and dynamic `ThemeProvider`. |

`jellyflow` and `jellyflow-layout` contain zero `unsafe` code, zero UI framework dependencies, and zero mandatory `serde_json` dependency (`json` feature is opt-in).

## Quickstart (Headless)

```rust
use jellyflow::{CanvasPoint, Graph, GraphStore, Node, Port, PortDirection};

#[derive(Clone, Debug, PartialEq)]
struct MulNode { factor: f32 }

let mut graph: Graph<MulNode> = Graph::new();
let a = graph.add_node(Node::new("math.const", CanvasPoint::new(0.0, 0.0), MulNode { factor: 2.0 }));
let b = graph.add_node(Node::new("math.mul", CanvasPoint::new(300.0, 0.0), MulNode { factor: 1.5 }));
let out = graph.add_port(Port::new(a, "out", PortDirection::Out));
let inp = graph.add_port(Port::new(b, "in", PortDirection::In));

let mut store = GraphStore::new(graph);
store.connect(out, inp)?;
assert_eq!(store.graph().edges.len(), 1);
assert!(store.undo());
assert!(store.graph().edges.is_empty());
# Ok::<(), Box<dyn std::error::Error>>(())
```

## Strongly Typed Open GPUI Node (~35 Lines, Zero JSON)

Parameterize `GraphCanvas<S>`, `NodeRegistry<S>`, and `NodeContext<S>` directly on your typed `GraphStore<MyNode, MyEdge, MyPort>` or external domain `Entity<MyProject>`:

```rust,ignore
type AppStore = GraphStore<MyNode, (), SignalType>;

registry.register(
    NodeDef::new("shader.multiply", "Multiply", |ctx, _, cx| {
        cx.new(|_| MultiplyNode { ctx })
    })
    .input("a", "A")
    .input("b", "B")
    .output("result", "Result"),
);
```

Inside `Render`:
- Borrow typed data with zero cloning: `ctx.node_data(cx)`
- Edit synchronously (with coalesced delta undo): `ctx.update_node_data_coalesced(cx, "factor", |d| ...)`
- Batch multi-op edits into 1 undo step: `ctx.transaction(cx, |tx| { ... })`
- Render a self-measuring zoom-invariant port handle: `ctx.port("a", cx)`

## Run the Flagship Example

```sh
# Shader Graph mode (typed SignalType ports, cycle prevention, Blueprint input preset)
cargo run --manifest-path examples/canvas-jellyflow/Cargo.toml

# Dify-style Workflow mode (live TextInput, Select, dynamic Condition branches, Dify preset)
cargo run --manifest-path examples/canvas-jellyflow/Cargo.toml -- --workflow
```

## Development Gates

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
```

See [docs/architecture.md](docs/architecture.md) for ownership boundaries and controlled external-domain integration.
