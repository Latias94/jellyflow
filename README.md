# Jellyflow

Headless Rust node-graph engine and native [Open GPUI](https://github.com/Latias94/open-gpui) canvas adapter.

```text
Graph / GraphSource -> CanvasView + CanvasController -> jellyflow-open-gpui (or any UI adapter)
```

## Workspace

| Crate | Role |
| --- | --- |
| `jellyflow` | Portable generic `Graph<N, E>`, synchronous `GraphStore` + undo/redo, `GraphSource` / `GraphChange` controlled-or-uncontrolled contract, `CanvasView` ephemeral layout & route cache, spatial grid, edge routing & hit testing, and synchronous `CanvasController`. |
| `jellyflow-layout` | Optional headless layout algorithms (`Dag` via `dugong`, `TidyTree`, `RadialMindMap`, `Freeform`). |
| `jellyflow-open-gpui` | Native retained Open GPUI canvas (`GraphCanvas`), single-place `NodeDef` registration, typed `NodeContext`, declarative `PortHandle`, same-frame zero-lag `PathBuilder` edge rendering, and smooth `SubtreeTransform` zoom. |

`jellyflow` and `jellyflow-layout` contain zero `unsafe` code and zero UI framework dependencies.

## Quickstart (Headless)

```rust
use jellyflow::{CanvasPoint, Graph, GraphStore, Node, Port, PortDirection};
use serde_json::json;

let mut graph: Graph = Graph::new();
let a = graph.add_node(Node::new("math.const", CanvasPoint::new(0.0, 0.0), json!({ "v": 2.0 })));
let b = graph.add_node(Node::new("math.mul", CanvasPoint::new(300.0, 0.0), json!({ "factor": 1.5 })));
let out = graph.add_port(Port::new(a, "out", PortDirection::Out));
let inp = graph.add_port(Port::new(b, "in", PortDirection::In));

let mut store = GraphStore::new(graph);
store.connect(out, inp)?;
let json = store.to_json_pretty()?;
let restored: GraphStore = GraphStore::from_json(&json)?;
assert_eq!(restored.graph().edges.len(), 1);
# Ok::<(), Box<dyn std::error::Error>>(())
```

## Custom Open GPUI Node (~45 Lines)

Register semantics, metadata, default typed data, ports, and the Open GPUI view in one `NodeDef`:

```rust,ignore
#[derive(Clone, Serialize, Deserialize)]
struct MultiplyData { factor: f32 }

registry.register(
    NodeDef::new("shader.multiply", "Multiply", MultiplyData { factor: 1.5 }, |ctx, _, cx| {
        cx.new(|_| MultiplyNode { ctx })
    })
    .input("a", "A")
    .input("b", "B")
    .output("result", "Result"),
);
```

Inside `Render`:
- Read typed data: `ctx.data::<MultiplyData>(cx)`
- Edit synchronously (with undo coalescing): `ctx.update_data_coalesced::<MultiplyData>(cx, "factor", |d| d.factor = v)`
- Render a self-measuring port with a `>= 22px` hit target: `ctx.port("a", cx)`

## Run the Flagship Example

```sh
# Shader Graph mode (typed ports, cycle prevention, Blueprint input preset)
cargo run --manifest-path examples/canvas-jellyflow/Cargo.toml

# Dify-style Workflow mode (live TextInput, Select, dynamic Condition branches, Dify preset)
cargo run --manifest-path examples/canvas-jellyflow/Cargo.toml -- --workflow
```

## Development Gates

```sh
cargo fmt --all --check
cargo nextest run --workspace --locked
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo nextest run --manifest-path examples/canvas-jellyflow/Cargo.toml --all-features --locked
cargo clippy --manifest-path examples/canvas-jellyflow/Cargo.toml --all-targets --all-features --locked -- -D warnings
```

See [docs/architecture.md](docs/architecture.md) for ownership boundaries and controlled external-domain integration.
