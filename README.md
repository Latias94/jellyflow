# Jellyflow

[![CI](https://github.com/Latias94/jellyflow/actions/workflows/ci.yml/badge.svg)](https://github.com/Latias94/jellyflow/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/Latias94/jellyflow?label=release)](https://github.com/Latias94/jellyflow/releases)
[![Live Demo](https://img.shields.io/badge/demo-WebAssembly-7c6cf6?logo=webassembly&logoColor=white)](https://frankorz.com/jellyflow/demo/)
[![crates.io](https://img.shields.io/crates/v/jellyflow.svg)](https://crates.io/crates/jellyflow)
[![docs.rs](https://docs.rs/jellyflow/badge.svg)](https://docs.rs/jellyflow)
[![MSRV](https://img.shields.io/badge/rustc-1.95+-orange.svg?logo=rust)](https://www.rust-lang.org)
[![License](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](#license)

A renderer-agnostic, synchronous Rust node-graph and spatial-knowledge canvas engine powering both **structured dataflow editors** (Shader Graphs, workflows) and **mindmap & spatial-note workspaces** on Native Desktop and WebAssembly.

[`jellyflow-mindmap`](crates/jellyflow-mindmap) gives both Study examples the same undoable branch edits, keyboard navigation, summaries, fold compaction and themes.

[**Overview & Benchmarks**](https://frankorz.com/jellyflow/) · [**Live WASM Demo**](https://frankorz.com/jellyflow/demo/) ([Study Mindmap](https://frankorz.com/jellyflow/demo/#study) · [PBR Shader Graph](https://frankorz.com/jellyflow/demo/#shader) · [5,000-Node Stress](https://frankorz.com/jellyflow/demo/#stress)) · [**Architecture**](ARCHITECTURE.md) · [**Best Practices**](docs/best-practices.md) · [**Changelog**](CHANGELOG.md)

---

## Why Jellyflow?

- **Zero 1-frame edge lag** — A two-phase same-frame pipeline (`begin_frame` -> layout & port measurement -> `finish_frame`) flushes canonical `NodeLod::Full` bounds and port sockets before routing wires and building `HitPlan` on the very same frame, while protecting canonical measurements during resize previews, animations, and `Compact`/`Overview` LOD passes.
- **Tri-axis orthogonal topology** — Ordered mindmap branch trees (`branch_parent`, `sibling_order`, `branch_side`), spatial container frames (`container`, `extent`, `expand_container`), and node/port/floating edges (`Flow`, `Structural`, `Reference`) stay cleanly decoupled. Ports are first-class when needed and zero-cost when absent.
- **Pure synchronous headless core** — `jellyflow` and `jellyflow-layout` enforce `#![forbid(unsafe_code)]`, stay strictly `&self` / `&mut self` (zero `Rc<RefCell>`, caller-supplied `dt_secs`), compile cleanly to `wasm32-unknown-unknown`, and keep normal dependency trees free of UI frameworks, `serde_json`, and copyleft crates.
- **Editor-grade interaction out of the box** — Single-entry `CanvasEngine` + `CanvasProfile` (`spatial_hypertext`, `mindmap`, `workflow`, `shader_graph`), revision-stamped `GraphCommandTarget` & `ApplyOutcome` receipts, atomic splice/dissolve/mute/lock, `TextDragPolicy` selection-vs-drag arbitration, 4-side outside-card connect handles, zoom-invariant side drop badges, zero-alloc off-screen viewport helpers (`is_content_offscreen` / `back_to_content`), Knife Cut, Lasso, `Shift` axis/aspect lock & `Alt` snap bypass, dual-layer fold & `focus_root` hoist, smooth position + container size animations, external drag-and-drop, multi-touch pan/pinch, AccessKit/ARIA semantics, and strict zero-idle frame ticks.
- **Unified layout & obstacle routing** — `LayoutRequest` dispatches cleanly across zero-dependency `O(N)` `FlexTree` mindmaps (`Bilateral`, `Right`, `Left`, `TopDown`, `BottomUp`, `IndentOutline`), port-ratio-aware `merman-layout-shoal` compound DAGs, swimlanes, `CardGrid`, `Radial`, `Freeform`, opt-in `Dagre`/`Force`, `fit_containers` (`Tight` / `ExpandOnly`), and obstacle-avoiding `route_edges`.
- **Unstyled multi-framework adapters** — Ship with **`jellyflow-gpui`** (official Zed `gpui 0.3`, zero `gpui-kit` deps), **`jellyflow-gpui-kit`** (`gpui-kit 1.0` over official `gpui 0.3` by default or opt-in `gpui-fast`, plus `SelectableText`), or **`jellyflow-egui`** (`egui 0.38`, Native + WebAssembly), or drive any custom renderer directly from `MountPlan` / `FramePlan`.

---

## Flagship Showcases

### Study & Mindmap Studio ([Live WASM `#study`](https://frankorz.com/jellyflow/demo/#study) · `examples/study-canvas`)

Split-pane spatial study workspace combining bilateral `FlexTree` mindmaps, spatial synthesis frames, 3-tier semantic LOD, clickable card tags & fold badges, `TextDragPolicy`-arbitrated selectable card excerpts, outside-card connect handles, and click-or-drag external card drops with live drop-zone previews (`AsChild`, `InsertSibling`, `MergeInto`, `InsideContainer`) in a single atomic Undo step.

![Jellyflow Study Studio](https://raw.githubusercontent.com/Latias94/jellyflow/main/docs/assets/study-canvas.png)

### PBR Shader Graph Studio ([Live WASM `#shader`](https://frankorz.com/jellyflow/demo/#shader) · `examples/shader-graph`)

Dark-studio node editor (`CanvasProfile::shader_graph()`) with typed color-coded sockets (`f32`/`vec2`/`vec3`/`vec4`/`tex2d`), two-tone type-cast wire gradients, live port compatibility dimming, double-click Reroute knots, click-or-drag wire splicing, non-destructive `Node::muted` bypass, Knife Cut (`Ctrl+RightDrag`), port-aware Shoal DAG auto-layout, live CPU PBR sphere preview, and real-time WGSL shader codegen.

![Jellyflow PBR Shader Graph Studio](https://raw.githubusercontent.com/Latias94/jellyflow/main/docs/assets/shader-graph-studio.png)

### 5,000-Node Spatial Stress Sandbox ([Live WASM `#stress`](https://frankorz.com/jellyflow/demo/#stress) · `examples/egui-studio`)

Interactive WebAssembly & native stress test validating spatial hash culling, 3-tier Semantic LOD transitions (`100% Full`, `38% Compact`, `16% Overview`), cluster emphasis filtering, and `CardGrid` reflow at 5,000 nodes.

---

## Architecture at a Glance

```text
Graph / GraphSource / GraphCommandTarget
        │
        ▼
   CanvasEngine  (CanvasProfile + CanvasView + Interaction + LayoutAnimator)
        │
        ├──▶ jellyflow-layout    (Tree · Shoal · Dagre · Radial · Grid · Force · Fit · Route)
        ├──▶ jellyflow-mindmap   (Ordered forest editing · Navigation · Summaries · Themes)
        ├──▶ jellyflow-gpui      (official Zed gpui 0.3, zero gpui-kit deps)
        ├──▶ jellyflow-gpui-kit  (gpui-kit 1.0: official gpui 0.3 / gpui-fast + SelectableText)
        ├──▶ jellyflow-egui      (egui 0.38: Native Desktop + WebAssembly)
        └──▶ any custom UI host  (consumes MountPlan, FramePlan & HitPlan)
```

See [ARCHITECTURE.md](ARCHITECTURE.md), the ADRs in [docs/adr/](docs/adr/), and [docs/best-practices.md](docs/best-practices.md) for invariants, module layout, and integration contracts.

---

## Workspace & Feature Matrix

| Package | Role | Default Features | Opt-in Features |
| --- | --- | --- | --- |
| [`jellyflow`](crates/jellyflow) | `#![forbid(unsafe_code)]` headless graph store, tri-axis view, routing, interaction, animation & `CanvasEngine` | None | `json` (`GraphStore::from_json` / `to_json_pretty`) |
| [`jellyflow-layout`](crates/jellyflow-layout) | `#![forbid(unsafe_code)]` unified `LayoutRequest` (`Tree`, `Shoal`, `Grid`, `Radial`, `Freeform`), `fit_containers` & `route_edges` | `shoal` (`merman-layout-shoal`) | `dagre` (`dugong`), `force` (`manatee`); `--no-default-features` keeps zero-dep `Tree` / `Radial` / `Freeform` / alignment / container fit |
| [`jellyflow-mindmap`](crates/jellyflow-mindmap) | Headless mindmap commands, drop planning, navigation, fold compaction and themes | None | `shoal` (enables `jellyflow-layout/shoal`) |
| [`jellyflow-gpui`](crates/jellyflow-gpui) | `#![forbid(unsafe_code)]` unstyled canvas adapter for **official Zed `gpui 0.3`** (zero `gpui-kit` deps) | None | Works directly with `gpui = "0.3"` and `gpui_platform` |
| [`jellyflow-gpui-kit`](crates/jellyflow-gpui-kit) | `#![forbid(unsafe_code)]` unstyled canvas adapter for **`gpui-kit 1.0`** (`SelectableText`, `ThemeAppearance`, `Root` arbitration) | `gpui-pre` (official `gpui 0.3`) | `gpui-fast` (`--no-default-features --features gpui-fast`) |
| [`jellyflow-egui`](crates/jellyflow-egui) | `#![forbid(unsafe_code)]` unstyled `egui 0.38` adapter (Native + `wasm32`, multi-touch, AccessKit, external DnD) | None | Works on Native Desktop and `wasm32-unknown-unknown` with zero extra flags |
| [`examples/gpui-minimal`](examples/gpui-minimal) | Minimal desktop canvas using official Zed `gpui 0.3` + `jellyflow-gpui` | Default | — |
| [`examples/study-canvas`](examples/study-canvas) | 3-pane `gpui-kit` Study & Mindmap Studio (`jellyflow-gpui-kit`) | `gpui-pre` | `gpui-fast` |
| [`examples/shader-graph`](examples/shader-graph) | `gpui-kit` PBR Shader Graph Studio with live PBR sphere & WGSL (`jellyflow-gpui-kit`) | `gpui-pre` | `gpui-fast` |
| [`examples/egui-studio`](examples/egui-studio) | Dual-target Native + WASM playground (`#study`, `#shader`, `#stress`) powering GitHub Pages | Native / `cdylib` | Release WASM built via `wasm-bindgen --target web` |

---

## Quickstarts

### 1. Headless Tri-Axis Mindmap + FlexTree Layout

```rust
use jellyflow::{
    BranchSide, CanvasPoint, CanvasView, Edge, EdgeKind, EdgeRoute, Graph, GraphStore, Node,
    NodeSizing,
};
use jellyflow_layout::{
    LayoutApplyOptions, LayoutGeometry, LayoutRequest, LayoutScope, TreeMode, layout,
};

let mut graph: Graph<String> = Graph::new();
let root = graph.add_node(
    Node::new("note", CanvasPoint::default(), "Root Topic".to_owned())
        .with_sizing(NodeSizing::fixed_width(240.0)),
);

let child = graph.add_node(
    Node::new("note", CanvasPoint::default(), "Excerpt Card".to_owned())
        .with_sizing(NodeSizing::fixed_width(260.0))
        .with_branch_parent(root, 10)
        .with_branch_side(BranchSide::Right),
);

let mut edge = Edge::between_nodes(root, child);
edge.kind = EdgeKind::Structural;
edge.route = EdgeRoute::mindmap_branch();
graph.add_edge(edge);

let mut store = GraphStore::new(graph);
let mut view = CanvasView::new();
view.sync_graph(&store);

let request = LayoutRequest::tree(TreeMode::Bilateral)
    .with_scope(LayoutScope::Branches(vec![root]))
    .with_geometry(LayoutGeometry::from_view(&store, &view));
let result = layout(&store, &request)?;
store.apply_changes(&result.into_changes(&store, &LayoutApplyOptions::moves_only()))?;
# Ok::<(), Box<dyn std::error::Error>>(())
```

### 2. Official Zed GPUI (`jellyflow-gpui`)

```rust,ignore
use jellyflow::{CanvasPoint, Graph, GraphStore, Node};
use jellyflow_gpui::{
    FlowCanvas, gpui::{Entity, ParentElement as _, Styled as _, div, px, rgb}, node_renderer,
};

let mut graph = Graph::<String>::new();
graph.add_node(Node::new("card", CanvasPoint::new(120.0, 80.0), "Hello GPUI 0.3".into()));
let store = cx.new(|_| GraphStore::new(graph));

let renderer = node_renderer(|store: &Entity<GraphStore<String>>, nc, _, cx| {
    let title = store.read(cx).graph().nodes[&nc.item.id].data.clone();
    div().p(px(12.0)).bg(rgb(0xffffff)).child(title)
});

let canvas = cx.new(|cx| FlowCanvas::new("main-canvas", store, renderer, cx).with_spatial_preset());
```

*(For apps built on `gpui-kit`, swap `jellyflow-gpui` for `jellyflow-gpui-kit` to gain `nc.selectable_text(...)` and `CanvasTheme::for_appearance(...)`.)*

### 3. Immediate-Mode `egui` Canvas (`jellyflow-egui`)

```rust,ignore
use jellyflow::GraphStore;
use jellyflow_egui::{FlowCanvasCallbacks, FlowCanvasState, NodeRenderContext};

let mut canvas = FlowCanvasState::default().with_spatial_preset();

// Inside your `eframe::App::ui` (Native Desktop or WebAssembly):
let mut draw_node = |ui: &mut egui::Ui, store: &GraphStore<String>, nc: &mut NodeRenderContext<'_>| {
    if let Some(node) = store.graph().nodes.get(&nc.item.id) {
        nc.set_accessible_label(node.data.as_str());
        egui::Frame::group(ui.style()).show(ui, |ui| {
            nc.selectable_text(ui, node.data.as_str());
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
# Minimal desktop canvas using official Zed gpui 0.3
cargo run --manifest-path examples/gpui-minimal/Cargo.toml

# Split-pane gpui-kit Study & Mindmap Studio (states: full | folded | compact | overview | dark | focus)
cargo run --manifest-path examples/study-canvas/Cargo.toml
cargo run --manifest-path examples/study-canvas/Cargo.toml -- --state folded

# gpui-kit PBR Shader Graph Studio (states: default | connect | cut | compact | animated | shoal)
cargo run --manifest-path examples/shader-graph/Cargo.toml
cargo run --manifest-path examples/shader-graph/Cargo.toml -- --state animated

# Native egui Studio (Study Mindmap · PBR Shader Graph · 5,000-Node Stress)
cargo run --manifest-path examples/egui-studio/Cargo.toml
```

---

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
