# Jellyflow

[![CI](https://github.com/Latias94/jellyflow/actions/workflows/ci.yml/badge.svg)](https://github.com/Latias94/jellyflow/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/Latias94/jellyflow?label=release)](https://github.com/Latias94/jellyflow/releases)
[![Live Demo](https://img.shields.io/badge/demo-WebAssembly-7c6cf6?logo=webassembly&logoColor=white)](https://frankorz.com/jellyflow/demo/#mindmap)
[![crates.io](https://img.shields.io/crates/v/jellyflow.svg)](https://crates.io/crates/jellyflow)
[![docs.rs](https://docs.rs/jellyflow/badge.svg)](https://docs.rs/jellyflow)
[![MSRV](https://img.shields.io/badge/rustc-1.95+-orange.svg?logo=rust)](https://www.rust-lang.org)
[![License](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](#license)

Jellyflow is a synchronous Rust engine for **mindmaps, spatial knowledge canvases and node-graph editors**. Keep typed data and undo history in a headless document, then render it with GPUI, gpui-kit, egui or your own UI.

[**Overview & Benchmarks**](https://frankorz.com/jellyflow/#benchmarks) · [**Live WASM Demo**](https://frankorz.com/jellyflow/demo/#mindmap) ([Mindmap](https://frankorz.com/jellyflow/demo/#mindmap) · [Study](https://frankorz.com/jellyflow/demo/#study) · [Shader](https://frankorz.com/jellyflow/demo/#shader) · [5K Stress](https://frankorz.com/jellyflow/demo/#stress)) · [**Architecture**](ARCHITECTURE.md) · [**Best Practices**](docs/best-practices.md) · [**Changelog**](CHANGELOG.md)

![Jellyflow Mindmap Styles — Organic Underline, Balanced Rainbow, Radial Bloom, and Midnight Dark](https://raw.githubusercontent.com/Latias94/jellyflow/main/docs/assets/mindmap-styles.png)

## Why Jellyflow?

- **Model three relationships independently.** Reorder branches, group cards in spatial frames and draw reference links without introducing tree cycles.
- **Edit a forest in one undo step.** Preview a drop with ghost slots, reparent a subtree or group siblings under a curly `BranchSummary`. Ranges validate at transaction end.
- **Route from live geometry.** The host measures cards and ports before the engine computes wires and hit regions in the same frame.
- **Choose a layout per task.** Pack variable-height topics with O(N) FlexTree, spread branches radially or arrange a port-aware DAG with Shoal.
- **Keep large maps legible.** Mix tapered ribbons and fork spines, spotlight a lineage and zoom through Full, Compact and Overview while preserving canonical sizes.
- **Run on desktop and the web.** The headless crates forbid unsafe code and support `wasm32`. The host supplies elapsed time and can stop ticking when motion ends.

## Flagship Showcases

### Mindmap Theme Studio

Try Organic Underline, Balanced Rainbow with Fork Spine and a curly summary, 360° Radial Bloom, and Midnight Dark. Drag a branch to preview its ghost slot, or use the keyboard to create, rename, move and fold topics.

[Launch `#mindmap`](https://frankorz.com/jellyflow/demo/#mindmap) · [`examples/egui-studio`](examples/egui-studio)

### Study & Reading Studio

Drag clipped excerpts from the paper document reader into color-coded spatial clusters around a central topic. Follow labeled semantic curves, switch across six mindmap themes, group siblings with curly-bracket summaries and navigate the same hierarchy in the synchronized outline.

[Launch `#study`](https://frankorz.com/jellyflow/demo/#study) · [`examples/study-canvas`](examples/study-canvas)

![Study Studio with a document reader, spatial topic clusters, labeled curves and a synchronized outline](https://raw.githubusercontent.com/Latias94/jellyflow/main/docs/assets/study-canvas.png)

### PBR Shader Graph Studio

Wire typed sockets, follow two-tone type-cast gradients and splice nodes into live wires. Add Reroute knots, slice connections with Knife Cut or run Shoal DAG layout. Inspect the generated WGSL alongside a live material sphere.

[Launch `#shader`](https://frankorz.com/jellyflow/demo/#shader) · [`examples/shader-graph`](examples/shader-graph)

![Shader Graph Studio with typed sockets, a live PBR sphere and generated WGSL](https://raw.githubusercontent.com/Latias94/jellyflow/main/docs/assets/shader-graph-studio.png)

### 5,000-Node Spatial Stress Sandbox

Pan, zoom and drag across eight clusters of cards. On a 5,000-node grid with 9,850 edges, the native release benchmark measures 0.30 µs for content typing sync, 6.50 µs for viewport culling, 0.60 µs for node picking, 1.40 µs for edge picking and 10.2 µs per drag frame, with zero idle ticks.

[Launch `#stress`](https://frankorz.com/jellyflow/demo/#stress) · [`examples/egui-studio`](examples/egui-studio) · [Benchmark harness](crates/jellyflow/benches/engine_bench.rs)

## Architecture at a Glance

`Graph<N, E, P>` owns topology and payloads. `GraphStore` commits atomic changes and tracks undo history. Hosts with their own document model can implement `GraphSource` and `GraphCommandTarget`. Each viewport keeps its own `CanvasView` with measurements, selection, folding and focus.

1. `CanvasEngine::begin_frame` returns a `MountPlan` for the visible nodes.
2. The host lays out native widgets and reports node sizes and port positions. Only resting `NodeLod::Full` passes update canonical sizes.
3. `CanvasEngine::finish_frame` produces the `FramePlan` with routed links and a `HitPlan` from the updated geometry.

[Architecture decisions](docs/adr/) · [Integration guide](docs/best-practices.md)

## Workspace & Feature Matrix

The three headless crates work independently of a UI toolkit. The gpui-kit adapter and the examples use standalone manifests and lockfiles.

| Crate | Responsibility | Defaults and options |
| --- | --- | --- |
| [`jellyflow`](crates/jellyflow) | Graph, transactions, interaction, view and springs | No default features. Enable `json` for persistence. |
| [`jellyflow-layout`](crates/jellyflow-layout) | FlexTree, radial layout, container fitting and routing | `shoal` by default. Optional `dagre` and `force`. |
| [`jellyflow-mindmap`](crates/jellyflow-mindmap) | Forest editing, navigation, ghost slots, fold compaction, summaries and themes | No default features. Optional `shoal`. |
| [`jellyflow-gpui`](crates/jellyflow-gpui) | Official Zed `gpui 0.3` adapter | No default features. |
| [`jellyflow-gpui-kit`](crates/jellyflow-gpui-kit) | `gpui-kit 1.0` adapter with selectable text and theme integration | `gpui-pre` by default. Select `gpui-fast` with `--no-default-features --features gpui-fast`. |
| [`jellyflow-egui`](crates/jellyflow-egui) | `egui 0.38` adapter for native and WASM | No default features. |

| Example | Host | Entry point |
| --- | --- | --- |
| [`gpui-minimal`](examples/gpui-minimal) | Official GPUI | Minimal desktop canvas |
| [`study-canvas`](examples/study-canvas) | gpui-kit • `gpui-pre` or `gpui-fast` | Reader, mindmap and outline |
| [`shader-graph`](examples/shader-graph) | gpui-kit • `gpui-pre` or `gpui-fast` | Material editor and WGSL generation |
| [`egui-studio`](examples/egui-studio) | egui • native binary or web `cdylib` | Mindmap, study, shader and stress scenes |

## Quickstarts

The first two examples run as standalone Rust programs. The adapter examples plug into an existing GPUI or egui app.

### 1. Headless Mindmap Editing & Themes

Use `jellyflow`, `jellyflow-layout` and `jellyflow-mindmap`. The theme derives structural connectors from `branch_parent`, so inserting a child takes one command. The node factory supplies the payload.

```rust
use jellyflow::{CanvasEngine, CanvasPoint, CanvasProfile, Graph, GraphStore, Node, NodeId};
use jellyflow_layout::{LayoutGeometry, LayoutScratch};
use jellyflow_mindmap::{
    MindmapCommand, MindmapPolicy, MindmapTheme, PendingNodeSpec, apply_mindmap_command,
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut graph = Graph::<&str>::new();
    let root = graph.add_node(Node::new("topic", CanvasPoint::default(), "Research"));
    let mut store = GraphStore::new(graph);
    let policy = MindmapPolicy::default();
    let command = MindmapCommand::InsertChild {
        parent: root,
        new_node: PendingNodeSpec::new(NodeId::new(), policy.default_card_size),
        side: None,
    };
    apply_mindmap_command(
        &mut store, &policy, &LayoutGeometry::default(),
        &mut LayoutScratch::default(), &command,
        |_| Node::new("topic", CanvasPoint::default(), "Evidence"),
    )?;

    let theme = MindmapTheme::organic_underline_light();
    let mut profile = CanvasProfile::mindmap();
    profile.scene.structural_connectors = theme.structural_connector_mode();
    let mut engine = CanvasEngine::new(profile);
    engine.sync(&store);
    assert!(store.undo());
    engine.sync(&store);
    Ok(())
}
```

### 2. Direct Layout Engine

Use `jellyflow` and `jellyflow-layout` for explicit control over scope, geometry and application. The solver returns a placement plan. Apply its moves as one undoable edit.

```rust
use jellyflow::{CanvasPoint, CanvasView, Graph, GraphStore, Node};
use jellyflow_layout::{
    LayoutApplyOptions, LayoutGeometry, LayoutRequest, LayoutScope, TreeMode, layout,
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut graph = Graph::<&str>::new();
    let topic = |title| Node::new("topic", CanvasPoint::default(), title);
    let root = graph.add_node(topic("Research"));
    graph.add_node(topic("Evidence").with_branch_parent(root, 10));
    graph.add_node(topic("Questions").with_branch_parent(root, 20));

    let mut store = GraphStore::new(graph);
    let mut view = CanvasView::new();
    view.sync_graph(&store);
    let request = LayoutRequest::tree(TreeMode::Bilateral)
        .with_scope(LayoutScope::Branches(vec![root]))
        .with_geometry(LayoutGeometry::from_view(&store, &view));
    let result = layout(&store, &request)?;
    let changes = result.into_changes(&store, &LayoutApplyOptions::moves_only());
    store.apply_changes(&changes)?;
    Ok(())
}
```

### 3. Official Zed GPUI 0.3

Add `gpui`, `jellyflow` and `jellyflow-gpui`. Call `mount` from a window builder with your graph and the app context. The [minimal desktop example](examples/gpui-minimal/src/main.rs) shows window creation.

```rust
use gpui::{App, AppContext as _, Entity, ParentElement as _, Styled as _, div, px};
use jellyflow::{Graph, GraphStore};
use jellyflow_gpui::{FlowCanvas, node_renderer};

pub fn mount(graph: Graph<String>, cx: &mut App) -> Entity<FlowCanvas<GraphStore<String>>> {
    let store = cx.new(|_| GraphStore::new(graph));
    let renderer = node_renderer(|store: &Entity<GraphStore<String>>, node, _, cx| {
        let title = store.read(cx).graph().nodes[&node.id()].data.clone();
        div().p(px(12.0)).child(title)
    });
    cx.new(|cx| {
        FlowCanvas::new("study", store, renderer, cx).with_mindmap_preset()
    })
}
```

### 4. `egui` Native + WebAssembly

Use `egui 0.38`, `jellyflow` and `jellyflow-egui`. Call `new_canvas` once, retain the state alongside the store and call `draw` from the UI each frame.

```rust
use jellyflow::GraphStore;
use jellyflow_egui::{FlowCanvasCallbacks, FlowCanvasState, NodeRenderContext};

pub fn new_canvas() -> FlowCanvasState {
    FlowCanvasState::default().with_mindmap_preset()
}

pub fn draw(ui: &mut egui::Ui, canvas: &mut FlowCanvasState, store: &mut GraphStore<String>) {
    let mut card = |ui: &mut egui::Ui, graph: &GraphStore<String>, node: &mut NodeRenderContext<'_>| {
        let title = &graph.graph().nodes[&node.item.id].data;
        node.set_accessible_label(title.as_str());
        node.selectable_text(ui, title.as_str());
    };
    let mut callbacks = FlowCanvasCallbacks::new(&mut card);
    canvas.show(ui, store, &mut callbacks);
}
```

Build the web studio from the repository root with `wasm-pack`, serve `site/` over HTTP and open `demo/#mindmap`.

```sh
wasm-pack build examples/egui-studio --release --target web --out-dir ../../site/demo/pkg --out-name egui_studio
```

## Run the Showcases Locally

With Rust 1.95 or later, run these commands from the repository root.

```sh
cargo run --manifest-path examples/study-canvas/Cargo.toml -- --preset organic
cargo run --manifest-path examples/study-canvas/Cargo.toml -- --preset balanced
cargo run --manifest-path examples/study-canvas/Cargo.toml -- --preset radial
cargo run --manifest-path examples/study-canvas/Cargo.toml -- --state folded
cargo run --manifest-path examples/shader-graph/Cargo.toml
cargo run --manifest-path examples/egui-studio/Cargo.toml
cargo run --manifest-path examples/gpui-minimal/Cargo.toml
```

Study Studio accepts `--preset study|organic|balanced|org|midnight|radial` and `--state full|folded|compact|overview|dark|focus`. It opens with Study Cards by default. `--state dark` selects Midnight Dark unless you specify a preset.

## Development & Verification

<details>
<summary>Full repository verification gates, GPUI mirror check & dependency boundaries</summary>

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
cargo check -p jellyflow-layout --target wasm32-unknown-unknown --locked
cargo check -p jellyflow-layout --target wasm32-unknown-unknown --no-default-features --locked
cargo check -p jellyflow-mindmap --target wasm32-unknown-unknown --locked
cargo check -p jellyflow-mindmap --target wasm32-unknown-unknown --no-default-features --locked
cargo check -p jellyflow-egui --target wasm32-unknown-unknown --locked
cargo clippy --manifest-path examples/study-canvas/Cargo.toml --all-targets --locked -- -D warnings
cargo test --manifest-path examples/study-canvas/Cargo.toml --locked
cargo clippy --manifest-path examples/shader-graph/Cargo.toml --all-targets --locked -- -D warnings
cargo test --manifest-path examples/shader-graph/Cargo.toml --locked
cargo clippy --manifest-path examples/egui-studio/Cargo.toml --all-targets --locked -- -D warnings
cargo test --manifest-path examples/egui-studio/Cargo.toml --locked
cargo check --manifest-path examples/egui-studio/Cargo.toml --target wasm32-unknown-unknown --lib --locked
cargo clippy --manifest-path examples/gpui-minimal/Cargo.toml --all-targets --locked -- -D warnings
cargo bench -p jellyflow --no-run --locked
```

</details>

---

## License

Dual-licensed under either of [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE) at your option.
