# Jellyflow

Headless Rust node-graph engine and native Open GPUI canvas adapter. [Open GPUI](https://github.com/Latias94/open-gpui)

This overview covers the v0.6 architecture. The workspace crates and showcase currently declare package version `0.5.0`. [Workspace manifest](Cargo.toml) · [Showcase manifest](examples/canvas-jellyflow/Cargo.toml)

```text
Graph / GraphSource -> CanvasView + CanvasInputSession -> GraphCanvas<S> (or any UI adapter)
```

## Workspace

| Crate | Role |
| --- | --- |
| `jellyflow` | Typed `Graph<N, E, P>`, synchronous `GraphStore` with atomic transactions and delta undo/redo, and the `GraphSource` / `GraphChange` contract. `CanvasView` caches geometry and routes, `scene` plans node layout, edge paint, and minimap projection, `input` handles gesture arbitration, and `viewport` supplies `ViewportAnimator`. |
| `jellyflow-layout` | Optional headless layout algorithms (`Dag` via `dugong`, `TidyTree`, `RadialMindMap`, `Freeform`) plus `align_nodes`, `distribute_nodes`, and `group_bounds_for_nodes`. |
| `jellyflow-open-gpui` | Retained `GraphCanvas<S>` with a typed `NodeRegistry<S>`, `NodeCard` and `GroupFrame` widgets, and zoom-invariant handles. Separate modules handle native input, focus, and same-frame rendering. Compose `MiniMap`, `CanvasControls`, and slots for the background, edge labels, node toolbars, HUDs, and connection preview styling. |

Camera commands are instant by default. Opt into `ViewportTransition` for fit, focus, or zoom. With canvas focus, `Tab` and `Shift+Tab` cycle through selectable nodes. New UI adapters can use the same two-phase frame plans, input session, and navigation APIs with a typed store or application domain. [Architecture](docs/architecture.md) · [Building a new UI adapter](docs/architecture.md#6-building-a-new-ui-adapter)

## Feature Matrix

| Package | Default features | Opt-in features |
| --- | --- | --- |
| `jellyflow` | None | `json` enables `GraphStore::from_json` and `to_json_pretty`. |
| `jellyflow-layout` | None | None. |
| `jellyflow-open-gpui` | None | `ui-components` enables theming through `ThemeProvider::ui_components()`. |
| `open-gpui-canvas-jellyflow` | None | `real-window-smoke` enables the smoke binary. The showcase enables `jellyflow-open-gpui/ui-components` in its dependencies. |

The headless crates deny unsafe code and have UI-free, JSON-free normal dependency trees with default features disabled. [CI boundary check](.github/workflows/ci.yml)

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

## Strongly Typed Open GPUI Node

Use `GraphCanvas<S>`, `NodeRegistry<S>`, and `NodeContext<S>` with a typed `GraphStore<MyNode, MyEdge, MyPort>` or a domain type implementing `CanvasDataSource`. The canvas takes an `Entity<S>`, and node views access the typed source through their context. [GPUI data source](crates/jellyflow-open-gpui/src/canvas/data.rs) · [Node context](crates/jellyflow-open-gpui/src/node/context.rs)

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

Inside `Render`, use the typed context to read node data and build port handles.

- Borrow node data directly with `ctx.node_data(cx)`.
- Apply synchronous edits with coalesced undo using `ctx.update_node_data_coalesced(cx, "factor", |d| ...)`.
- Batch edits into one undo step with `ctx.transaction(cx, |tx| { ... })`.
- Render a self-measuring, zoom-invariant port handle with `ctx.port("a", cx)`.

## Run the Flagship Example

```sh
# Shader Graph mode (typed SignalType ports, cycle prevention, Blueprint input preset)
cargo run --manifest-path examples/canvas-jellyflow/Cargo.toml

# Dify-style Workflow mode (live TextInput, Select, dynamic Condition branches, Dify preset)
cargo run --manifest-path examples/canvas-jellyflow/Cargo.toml -- --workflow
```

Use the grid button to cycle through **Grid Lines**, **Grid Dots**, and **Grid Cross**. Quick Search jumps (`Cmd/Ctrl+K`) and **Fit View** use `ViewportTransition::FAST`. The selected-node toolbar offers **Duplicate Node**, **Wrap in Group**, and **Delete Node** where applicable. In Workflow mode, a condition chip on a hovered or selected edge offers **Reset Edge Bend** for a custom bend or **Delete Edge** for a deletable, unbent edge. [Showcase app](examples/canvas-jellyflow/src/app.rs)

## Development Gates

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

Check that the normal dependency trees of both headless crates exclude `open-gpui`, `egui`, `iced`, `winit`, and `serde_json`. [CI boundary check](.github/workflows/ci.yml)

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
