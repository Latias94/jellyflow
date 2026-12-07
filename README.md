# Jellyflow

[![CI](https://github.com/Latias94/jellyflow/actions/workflows/ci.yml/badge.svg)](https://github.com/Latias94/jellyflow/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/Latias94/jellyflow?label=release)](https://github.com/Latias94/jellyflow/releases)
[![Live Demo](https://img.shields.io/badge/demo-WebAssembly-7c6cf6?logo=webassembly&logoColor=white)](https://frankorz.com/jellyflow/demo/)
[![crates.io](https://img.shields.io/crates/v/jellyflow.svg)](https://crates.io/crates/jellyflow)
[![docs.rs](https://docs.rs/jellyflow/badge.svg)](https://docs.rs/jellyflow)
[![MSRV](https://img.shields.io/badge/rustc-1.95+-orange.svg?logo=rust)](https://www.rust-lang.org)
[![License](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](#license)

A renderer-agnostic, synchronous Rust node-graph and spatial-knowledge canvas engine powering both **structured dataflow editors** (Shader Graphs, workflows) and **mindmap & spatial-note workspaces** on Native Desktop and WebAssembly.

[**Overview & Benchmarks**](https://frankorz.com/jellyflow/) · [**Live WASM Demo**](https://frankorz.com/jellyflow/demo/) ([Study Mindmap](https://frankorz.com/jellyflow/demo/#study) · [PBR Shader Graph](https://frankorz.com/jellyflow/demo/#shader) · [5,000-Node Stress](https://frankorz.com/jellyflow/demo/#stress)) · [**Architecture**](ARCHITECTURE.md) · [**Best Practices**](docs/best-practices.md) · [**Changelog**](CHANGELOG.md)

---

## Why Jellyflow?

- **Zero 1-frame edge lag** — A two-phase same-frame pipeline (`Plan -> Measure -> Route Edges`) flushes canonical `NodeLod::Full` bounds and port sockets before routing wires on the very same frame, while protecting canonical measurements during resize previews, animations, and `Compact`/`Overview` LOD passes.
- **Tri-axis orthogonal topology** — Ordered mindmap branch trees (`branch_parent`, `sibling_order`, `branch_side`), spatial container frames (`container`, `extent`, `expand_container`), and node/port/floating edges (`Flow`, `Structural`, `Reference`) stay cleanly decoupled. Ports are first-class when needed and zero-cost when absent.
- **Pure synchronous headless core** — `jellyflow` and `jellyflow-layout` enforce `#![forbid(unsafe_code)]`, stay strictly `&self` / `&mut self` (zero `Rc<RefCell>`, caller-supplied `dt_secs`), compile cleanly to `wasm32-unknown-unknown`, and keep normal dependency trees free of UI frameworks, `serde_json`, and copyleft crates.
- **Editor-grade interaction out of the box** — Consolidated `CanvasEngine` facade, atomic transactions & delta Undo/Redo, edge splicing (`splice_node_onto_edge` / `insert_node_onto_edge`) and inverse `dissolve_node`, Knife Cut, Lasso, `Shift` axis/aspect lock & `Alt` snap bypass, dual-layer fold & `focus_root` hoist with proxied cross-links, smooth position + container size (`LayoutSnapshot`) animations, external drag-and-drop, two-finger multi-touch pan/pinch, AccessKit/ARIA semantics, and strict zero-idle frame ticks.
- **Hybrid layout & obstacle routing** — Zero-dependency `O(N)` variable-size `FlexTree` mindmaps (`Bilateral`, `Right`, `Left`, `TopDown`, `BottomUp`, `IndentOutline`) with anchor-stable incremental reflow, paired with port-ratio-aware `merman-layout-shoal` compound DAGs, swimlanes, `CardGrid`, obstacle-avoiding orthogonal routing, and symmetric container fitting.
- **Unstyled multi-framework adapters** — Ship with `jellyflow-gpui` (over `gpui-kit`, supporting both `gpui-pre` and `gpui-fast`) or `jellyflow-egui` (`egui 0.38`, Native + WebAssembly), or drive any custom UI renderer directly from headless plans.

---

## Flagship Showcases

### Study & Mindmap Studio ([Live WASM `#study`](https://frankorz.com/jellyflow/demo/#study) · `examples/study-canvas`)

Split-pane spatial study workspace combining bilateral `FlexTree` mindmaps, spatial synthesis frames, 3-tier semantic LOD, clickable card tags & fold badges, selectable/copyable card excerpts, and click-or-drag external card drops with live drop-zone previews (`AsChild`, `InsertSibling`, `MergeInto`, `InsideContainer`) in a single atomic Undo step.

![Jellyflow Study Studio](https://raw.githubusercontent.com/Latias94/jellyflow/main/docs/assets/study-canvas.png)

### PBR Shader Graph Studio ([Live WASM `#shader`](https://frankorz.com/jellyflow/demo/#shader) · `examples/shader-graph`)

Dark-studio node editor (`InputPreset::Blueprint`) with typed color-coded sockets (`f32`/`vec2`/`vec3`/`vec4`/`tex2d`), two-tone type-cast wire gradients, live port compatibility dimming, double-click Reroute knots, click-or-drag wire splicing, non-destructive `Node::muted` bypass, Knife Cut (`Ctrl+RightDrag`), port-aware Shoal DAG auto-layout, live CPU PBR sphere preview, and real-time WGSL shader codegen.

![Jellyflow PBR Shader Graph Studio](https://raw.githubusercontent.com/Latias94/jellyflow/main/docs/assets/shader-graph-studio.png)

### 5,000-Node Spatial Stress Sandbox ([Live WASM `#stress`](https://frankorz.com/jellyflow/demo/#stress) · `examples/egui-studio`)

Interactive WebAssembly & native stress test validating spatial hash culling, 3-tier Semantic LOD transitions (`100% Full`, `38% Compact`, `16% Overview`), cluster emphasis filtering, and `CardGrid` reflow at 5,000 nodes.

---

## Architecture at a Glance

```text
Graph / GraphSource
        │
        ▼
   CanvasEngine  (CanvasView + CanvasInputSession + LayoutAnimator)
        │
        ├──▶ jellyflow-layout   (FlexTree · Shoal DAG · Ortho Router · Container Fit)
        ├──▶ jellyflow-gpui     (gpui-kit: gpui-pre / gpui-fast)
        ├──▶ jellyflow-egui     (egui 0.38: Native Desktop + WebAssembly)
        └──▶ any custom UI host (consumes RenderLayoutPlan & EdgePaintPlan)
```

See [ARCHITECTURE.md](ARCHITECTURE.md), the ADRs in [docs/adr/](docs/adr/), and [docs/best-practices.md](docs/best-practices.md) for invariants, module layout, and integration contracts.

---

## Workspace & Feature Matrix

| Package | Role | Default Features | Opt-in Features |
| --- | --- | --- | --- |
| [`jellyflow`](crates/jellyflow) | `#![forbid(unsafe_code)]` headless graph store, tri-axis view, routing, interaction, animation & `CanvasEngine` facade | None | `json` (`GraphStore::from_json` / `to_json_pretty`) |
| [`jellyflow-layout`](crates/jellyflow-layout) | `#![forbid(unsafe_code)]` `FlexTree` mindmaps, `Shoal` compound DAGs, swimlanes, `CardGrid`, ortho routing & container fit | `shoal` (`merman-layout-shoal`) | `dagre` (`dugong`), `force` (`manatee`); `--no-default-features` keeps zero-dep `FlexTree` + alignment + container fit |
| [`jellyflow-gpui`](crates/jellyflow-gpui) | `#![forbid(unsafe_code)]` unstyled GPUI canvas adapter over `gpui-kit` | `gpui-pre` | `gpui-fast` (`--no-default-features --features gpui-fast`) |
| [`jellyflow-egui`](crates/jellyflow-egui) | `#![forbid(unsafe_code)]` unstyled `egui 0.38` adapter (Native + `wasm32`, multi-touch, AccessKit, external DnD) | None | Works on Native Desktop and `wasm32-unknown-unknown` with zero extra flags |
| [`examples/study-canvas`](examples/study-canvas) | 3-pane GPUI Study & Mindmap Studio | `gpui-pre` | `gpui-fast` |
| [`examples/shader-graph`](examples/shader-graph) | GPUI PBR Shader Graph Studio with live PBR sphere & WGSL | `gpui-pre` | `gpui-fast` |
| [`examples/egui-studio`](examples/egui-studio) | Dual-target Native + WASM playground (`#study`, `#shader`, `#stress`) powering GitHub Pages | Native / `cdylib` | Release WASM built via `wasm-bindgen --target web` |

---

## Quickstarts

### 1. Headless Tri-Axis Mindmap + FlexTree Layout

```rust
use jellyflow::{
    BranchSide, CanvasPoint, Edge, EdgeKind, EdgeRoute, Graph, GraphStore, Node, NodeSizing,
};
use jellyflow_layout::{LayoutOptions, MindMapMode, layout_mindmap_tree};

let mut graph: Graph<String> = Graph::new();
let root = graph.add_node(
    Node::new("note", CanvasPoint::default(), "Root Topic".to_owned())
        .with_sizing(NodeSizing::fixed_width(240.0)),
);

let mut child = Node::new("note", CanvasPoint::default(), "Excerpt Card".to_owned())
    .with_sizing(NodeSizing::fixed_width(260.0));
child.branch_parent = Some(root);
child.branch_side = BranchSide::Right;
child.sibling_order = 10;
let child_id = graph.add_node(child);

let mut edge = Edge::between_nodes(root, child_id);
edge.kind = EdgeKind::Structural;
edge.route = EdgeRoute::mindmap_branch();
graph.add_edge(edge);

let mut store = GraphStore::new(graph);
let result = layout_mindmap_tree(
    &store,
    &LayoutOptions::default().with_mindmap_mode(MindMapMode::Bilateral),
)?;
store.apply_changes(&[result.into_move_change()])?;
# Ok::<(), Box<dyn std::error::Error>>(())
```

### 2. Immediate-Mode `egui` Canvas (`jellyflow-egui`)

```rust,ignore
use jellyflow::GraphStore;
use jellyflow_egui::{FlowCanvasCallbacks, FlowCanvasState, NodeRenderContext};

let mut canvas = FlowCanvasState::default().with_mindmap_preset();

// Inside your `eframe::App::ui` (Native Desktop or WebAssembly):
let mut draw_node = |ui: &mut egui::Ui, store: &GraphStore<String>, nc: &mut NodeRenderContext<'_>| {
    if let Some(node) = store.graph().nodes.get(&nc.item.id) {
        nc.set_accessible_label(node.data.as_str());
        egui::Frame::group(ui.style()).show(ui, |ui| {
            nc.label(ui, node.data.as_str());
            let btn = ui.small_button("Action");
            nc.nodrag_response(&btn);
        });
    }
};
let mut callbacks = FlowCanvasCallbacks::new(&mut draw_node);
let response = canvas.show(ui, &mut store, &mut callbacks);
```

---

## Run the Showcases Locally

```sh
# Split-pane GPUI study & mindmap studio (states: full | folded | compact | overview | dark | focus)
cargo run --manifest-path examples/study-canvas/Cargo.toml
cargo run --manifest-path examples/study-canvas/Cargo.toml -- --state folded

# GPUI PBR Shader Graph Studio (states: default | connect | cut | compact | animated | shoal)
cargo run --manifest-path examples/shader-graph/Cargo.toml
cargo run --manifest-path examples/shader-graph/Cargo.toml -- --state animated

# Native egui Studio (Study Mindmap · PBR Shader Graph · 5,000-Node Stress)
cargo run --manifest-path examples/egui-studio/Cargo.toml
```

---

## Development & Verification

<details>
<summary>Full repository verification gates & headless SPDX boundary checks</summary>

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

Headless boundary check (all four trees must exclude UI frameworks, `serde_json`, and copyleft-only EPL/GPL crates):

```sh
cargo tree --target all --edges normal --format "{p} {l}" -p jellyflow
cargo tree --target all --no-default-features --edges normal --format "{p} {l}" -p jellyflow
cargo tree --target all --edges normal --format "{p} {l}" -p jellyflow-layout
cargo tree --target all --no-default-features --edges normal --format "{p} {l}" -p jellyflow-layout
```

</details>

---

## License

Dual-licensed under either of [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE) at your option.
