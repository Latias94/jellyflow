# Jellyflow

[![CI](https://github.com/Latias94/jellyflow/actions/workflows/ci.yml/badge.svg)](https://github.com/Latias94/jellyflow/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/Latias94/jellyflow?label=release)](https://github.com/Latias94/jellyflow/releases)
[![Live Demo](https://img.shields.io/badge/demo-WebAssembly-7c6cf6?logo=webassembly&logoColor=white)](https://frankorz.com/jellyflow/demo/#research)
[![crates.io](https://img.shields.io/crates/v/jellyflow.svg)](https://crates.io/crates/jellyflow)
[![docs.rs](https://docs.rs/jellyflow/badge.svg)](https://docs.rs/jellyflow)
[![MSRV](https://img.shields.io/badge/rustc-1.95+-orange.svg?logo=rust)](https://www.rust-lang.org)
[![License](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](#license)

Jellyflow is a synchronous Rust engine for **spatial graph canvases, visual research workspaces, mindmaps and node-graph editors**. One headless document model powers completely different visual paradigms—from extraction trees and knowledge graphs to compound DAGs, literature matrices, swimlane timelines and typed-port shader editors—rendered natively with GPUI, `gpui-kit`, `egui` (desktop & WebAssembly) or your own UI.

[**Overview & Benchmarks**](https://frankorz.com/jellyflow/#benchmarks) · [**Live WASM Demo**](https://frankorz.com/jellyflow/demo/#research) ([Research](https://frankorz.com/jellyflow/demo/#research) · [Mindmap](https://frankorz.com/jellyflow/demo/#mindmap) · [Study](https://frankorz.com/jellyflow/demo/#study) · [Shader](https://frankorz.com/jellyflow/demo/#shader) · [5K Stress](https://frankorz.com/jellyflow/demo/#stress)) · [**Architecture**](ARCHITECTURE.md) · [**Best Practices**](docs/best-practices.md) · [**Changelog**](CHANGELOG.md)

![Jellyflow Multi-Paradigm Spatial Canvas Engine — Extraction Tree, Bidirectional Knowledge Graph, Academic Genealogy Timeline, and PBR Shader Graph](https://raw.githubusercontent.com/Latias94/jellyflow/main/docs/assets/jellyflow-hero.png)

## One Engine, Eight Diagram Paradigms (Reference Cookbook)

Every diagram paradigm below ships as a **self-contained, runnable reference module** so you can inspect how layout, custom world-space layers, edge styling and interactions compose together:

| Paradigm | Core APIs & Styling Freedom Used | Live Web Demo | Native GPUI Reference | `egui` / WASM Reference |
| --- | --- | --- | --- | --- |
| **Hierarchical Extraction Tree** | `FlexTree Right`, border-straddling `NodeAdornment` fold controls, auto-height reflow, `RevealPlan`, `SelectWhenSelected` | [`#research/tree`](https://frankorz.com/jellyflow/demo/#research/tree) | [`workspaces/tree.rs`](examples/study-canvas/src/workspaces/tree.rs) | [`research/tree.rs`](examples/egui-studio/src/research/tree.rs) |
| **Bidirectional Knowledge Graph** | Live `RoundedHull` organic cluster, `EdgeRoute::Arc` parallel fan-out, same-frame `with_label_knockout`, `EmphasisMode::Custom` | [`#research/graph`](https://frankorz.com/jellyflow/demo/#research/graph) | [`workspaces/graph.rs`](examples/study-canvas/src/workspaces/graph.rs) | [`research/graph.rs`](examples/egui-studio/src/research/graph.rs) |
| **Argumentation / Causal DAG** | `Shoal` compound containers, `edge_label_sizes` (`label_center`), `BehindBackdrop` stage chevrons, occluder HUDs | [`#research/argument`](https://frankorz.com/jellyflow/demo/#research/argument) | [`workspaces/argument.rs`](examples/study-canvas/src/workspaces/argument.rs) | [`research/argument.rs`](examples/egui-studio/src/research/argument.rs) |
| **Literature Synthesis Matrix** | 2×3 cross-paper matrix, `AboveBackdrop` alignment hairlines, `Circle` / `CircleOpen` / `Bar`, per-endpoint marker colors | [`#research/matrix`](https://frankorz.com/jellyflow/demo/#research/matrix) | [`workspaces/matrix.rs`](examples/study-canvas/src/workspaces/matrix.rs) | [`research/matrix.rs`](examples/egui-studio/src/research/matrix.rs) |
| **Swimlane Genealogy Timeline** | Horizontal track containers, `EdgeRoute::Arc` citations + knockout, star `NodeAdornment`, interactive era scrubber | [`#research/timeline`](https://frankorz.com/jellyflow/demo/#research/timeline) | [`workspaces/timeline.rs`](examples/study-canvas/src/workspaces/timeline.rs) | [`research/timeline.rs`](examples/egui-studio/src/research/timeline.rs) |
| **Spatial Reading & Clusters Studio** | Tri-axis clusters, draft-protected editing, `SelectWhenSelected` text copy, pinned `CollectorTarget`, `Esc` reveal return | [`#study`](https://frankorz.com/jellyflow/demo/#study) | [`examples/study-canvas`](examples/study-canvas/src/app.rs) | [`examples/egui-studio`](examples/egui-studio/src/study.rs) |
| **Mindmap Theme Studio** | `MindmapTheme` presets (Organic, Balanced, Radial, Org, Midnight), `ForkSpine`, curly `BranchSummary` | [`#mindmap`](https://frankorz.com/jellyflow/demo/#mindmap) | [`study-canvas --preset`](examples/study-canvas/src/model/theme.rs) | [`examples/egui-studio`](examples/egui-studio/src/mindmap.rs) |
| **Typed-Port Shader / Node Graph** | Typed `Port<P>`, live compatibility feedback, two-tone gradients, Reroute knots, Knife Cut, Shoal DAG | [`#shader`](https://frankorz.com/jellyflow/demo/#shader) | [`examples/shader-graph`](examples/shader-graph/src/main.rs) | [`examples/egui-studio`](examples/egui-studio/src/shader.rs) |

## Why Jellyflow?

- **Model three relationships independently.** Ordered branches, spatial containers and conceptual cross-links stay orthogonal—no tree cycles, no dummy layout nodes.
- **Unrestricted visual styling freedom.** Paint arbitrary world-space layers (`CanvasPaintLayer::{BehindBackdrop, AboveBackdrop, AboveForeground}`), bow multi-edges cleanly with `EdgeRoute::Arc` + `parallel_edge_spacing`, attach multiple labels (`Edge::extra_labels`) with same-frame `with_label_knockout` (so dot grids shine behind frameless text while gradients/dashes stay continuous), mount border-straddling `NodeAdornment`s without polluting card measurements, and wrap organic clusters in live-morphing `RoundedHull`s.
- **Same-frame two-phase measurement & hit testing.** Measure wrapped card text, typed ports and multi-anchor edge labels in Phase A/B, then publish measured label and adornment hit rects atomically via `FrameHits`—zero 1-frame lag, zero missed clicks on long relationship badges or border fold buttons.
- **Choose the layout solver per diagram.** Pack variable-height trees in O(N) with FlexTree, arrange radial trees, or solve compound DAGs and swimlanes with Shoal 0.13.1 label-clearance routing.
- **Calm, natural desktop interactions.** Arbitrate node dragging vs. text copying effortlessly with `TextDragPolicy::SelectWhenSelected` + truthful `CursorHint::Text` (`IBeam`) and scoped `Ctrl+C` / `Esc` ladders, reveal offscreen targets with minimal-pan `RevealPlan` + `RevealRestore`, lock edited cards on screen via `compensate_world_shift`, and wrap read-only models in `ReadOnly<S>` with zero boilerplate.
- **Synchronous, safe and zero-idle.** The headless crates enforce `#![forbid(unsafe_code)]`, compile cleanly on `wasm32`, accept host-supplied `dt_secs` and stop ticking completely when motion settles.

### Text selection and editing

- **jellyflow-gpui** accepts a custom `TextSelectionHost`. The default host is a no-op.
- **jellyflow-gpui-kit** integrates `SelectableText` and `TextSelectionLayer`.
- **jellyflow-egui** uses native `egui::Label` selection and clipboard support.
- [study-canvas](examples/study-canvas) and [egui-studio](examples/egui-studio) demonstrate how the host protects editing drafts.

## Flagship Showcases

### Research & Analytical Workspaces

Four distinct analytical paradigms built on the same engine: a **Bidirectional Knowledge Graph** with live `RoundedHull` clusters, parallel `Arc` curves and frameless knocked-out labels, an **Argumentation Flow DAG** with world-space stage chevrons, Shoal pills and floating HUDs, a **2×3 Literature Synthesis Matrix** with vertical dot-links, corner ribbons and socket/ring/bar endpoints, and an **Academic Genealogy Timeline** with vertical track strips, star breakthrough adornments and an interactive era scrubber.

[Launch `#research`](https://frankorz.com/jellyflow/demo/#research) · [`examples/study-canvas/src/workspaces`](examples/study-canvas/src/workspaces) · [`examples/egui-studio/src/research`](examples/egui-studio/src/research)

![Four research workspace paradigms: Knowledge Graph, Argumentation DAG, Synthesis Matrix, and Academic Genealogy Timeline](https://raw.githubusercontent.com/Latias94/jellyflow/main/docs/assets/research-workspaces.png)

### Spatial Reading & Close-Study Studio

Drag clipped excerpts from a paper document reader into color-coded spatial clusters around a central topic. Features draft-protected inline editing, a decoupled pinned `CollectorTarget`, single-ID pre-measured ghost previews, many-to-many passage occurrences, non-disruptive `RevealPlan` with `Esc` return, pure palette swaps, and a synchronized outline.

[Launch `#study`](https://frankorz.com/jellyflow/demo/#study) · [`examples/study-canvas`](examples/study-canvas)

![Study Studio with a document reader, spatial topic clusters, labeled curves and a synchronized outline](https://raw.githubusercontent.com/Latias94/jellyflow/main/docs/assets/study-canvas.png)

### Mindmap Theme Studio

Switch between Organic Underline, Balanced Rainbow with Fork Spine and curly `BranchSummary` brackets, 360° Radial Bloom, Org Chart and Midnight Dark. Drag branches with live ghost-slot previews or edit rapidly from the keyboard with atomic single-step undo.

[Launch `#mindmap`](https://frankorz.com/jellyflow/demo/#mindmap) · [`examples/egui-studio`](examples/egui-studio)

![Jellyflow Mindmap Styles — Organic Underline, Balanced Rainbow, Radial Bloom, and Midnight Dark](https://raw.githubusercontent.com/Latias94/jellyflow/main/docs/assets/mindmap-styles.png)

### PBR Shader Graph Studio

Wire typed sockets with live compatibility feedback, follow two-tone type-cast gradients, splice nodes into live wires, insert Reroute knots, slice edges with Knife Cut or run Shoal DAG layout alongside a live PBR sphere and generated WGSL.

[Launch `#shader`](https://frankorz.com/jellyflow/demo/#shader) · [`examples/shader-graph`](examples/shader-graph)

![Shader Graph Studio with typed sockets, a live PBR sphere and generated WGSL](https://raw.githubusercontent.com/Latias94/jellyflow/main/docs/assets/shader-graph-studio.png)

### 5,000-Node Spatial Stress Sandbox

Pan, zoom and drag across eight clusters of cards. On a 5,000-node grid with 9,850 edges, the native release benchmark measures `0.30 µs` for content typing sync, `6.50 µs` for viewport culling, `0.60 µs` for node picking, `1.40 µs` for edge picking and `10.2 µs` per drag frame, with `0` idle ticks.

[Launch `#stress`](https://frankorz.com/jellyflow/demo/#stress) · [`examples/egui-studio`](examples/egui-studio) · [Benchmark harness](crates/jellyflow/benches/engine_bench.rs)

## Architecture at a Glance

`Graph<N, E, P>` owns topology and payloads. `GraphStore` commits atomic changes and tracks undo history. Hosts with their own document model can implement `GraphSource` and `GraphCommandTarget`. Each viewport keeps its own `CanvasView` with measurements, selection, folding, focus and LOD overrides.

1. `CanvasEngine::begin_frame` returns a `MountPlan` for the visible nodes.
2. The host lays out native widgets and reports node sizes and port positions. Only resting `NodeLod::Full` passes update canonical sizes.
3. `CanvasEngine::finish_frame` produces the `FramePlan` with routed links and a `HitPlan` from the updated geometry; adapters register measured edge-label pill rectangles automatically for pixel-accurate hits.

[Architecture decisions](docs/adr/) · [Integration guide](docs/best-practices.md)

## Workspace & Feature Matrix

The three headless crates work independently of a UI toolkit. The `gpui-kit` adapter and the examples use standalone manifests and lockfiles.

| Crate | Responsibility | Defaults and options |
| --- | --- | --- |
| [`jellyflow`](crates/jellyflow) | Graph, transactions, interaction, view, `RevealPlan`, LOD and springs | No default features. Enable `json` for persistence. |
| [`jellyflow-layout`](crates/jellyflow-layout) | FlexTree, radial layout, Shoal 0.13.1 compound DAG + label clearance, container fitting and routing | `shoal` by default. Optional `dagre` and `force`. |
| [`jellyflow-mindmap`](crates/jellyflow-mindmap) | Forest editing, navigation, ghost slots, fold compaction, edit stability, summaries and themes | No default features. Optional `shoal`. |
| [`jellyflow-gpui`](crates/jellyflow-gpui) | Official Zed `gpui 0.3` adapter with world-space `CanvasPaintLayer` hooks | No default features. |
| [`jellyflow-gpui-kit`](crates/jellyflow-gpui-kit) | `gpui-kit 1.0` adapter with selectable text, layer painters and theme integration | `gpui-pre` by default. Select `gpui-fast` with `--no-default-features --features gpui-fast`. |
| [`jellyflow-egui`](crates/jellyflow-egui) | `egui 0.38` adapter for native and WASM with world-space `CanvasPaintLayer` hooks | No default features. |

| Example | Host | Entry point |
| --- | --- | --- |
| [`gpui-minimal`](examples/gpui-minimal) | Official GPUI | Minimal desktop canvas |
| [`study-canvas`](examples/study-canvas) | `gpui-kit` • `gpui-pre` or `gpui-fast` | Spatial clusters + Types 1–5 research workspaces + 6 mindmap themes |
| [`shader-graph`](examples/shader-graph) | `gpui-kit` • `gpui-pre` or `gpui-fast` | Material editor and WGSL generation |
| [`egui-studio`](examples/egui-studio) | `egui` • native binary or web `cdylib` | Research (5 archetypes), mindmap, study, shader and stress scenes |

## Quickstarts

The first two examples run as standalone Rust programs. The adapter examples plug into an existing GPUI or `egui` app.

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

### 2. Direct Layout Engine (FlexTree & Shoal)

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

Add `gpui`, `jellyflow` and `jellyflow-gpui`. Call `mount` from a window builder with your graph and the app context. Attach `.with_layer_painter(...)` to draw world-space cluster contours, stage chevrons, matrix grids or era dividers cleanly behind or above containers.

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
use jellyflow::{CanvasProfile, GraphStore, TextDragPolicy};
use jellyflow_egui::{FlowCanvasCallbacks, FlowCanvasState, NodeRenderContext};

pub fn new_canvas() -> FlowCanvasState {
    let mut profile = CanvasProfile::mindmap();
    // The mindmap preset defaults to DragCardUnlessEditing. With this policy,
    // dragging selectable_text on an already selected card selects its text.
    profile.text = TextDragPolicy::SelectWhenSelected;
    FlowCanvasState::new(profile)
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

Build the web studio from the repository root with `wasm-pack`, serve `site/` over HTTP and open `demo/#research`.

```sh
wasm-pack build examples/egui-studio --release --target web --out-dir ../../site/demo/pkg --out-name egui_studio
```

## Run the Showcases Locally

With Rust 1.95 or later, launch any paradigm directly from the repository root:

```sh
# Multi-paradigm Research & Study Workspaces (native GPUI / gpui-kit)
cargo run --manifest-path examples/study-canvas/Cargo.toml -- --workspace clusters
cargo run --manifest-path examples/study-canvas/Cargo.toml -- --workspace tree
cargo run --manifest-path examples/study-canvas/Cargo.toml -- --workspace graph
cargo run --manifest-path examples/study-canvas/Cargo.toml -- --workspace argument
cargo run --manifest-path examples/study-canvas/Cargo.toml -- --workspace matrix
cargo run --manifest-path examples/study-canvas/Cargo.toml -- --workspace timeline

# Mindmap theme presets (study|organic|balanced|org|midnight|radial)
cargo run --manifest-path examples/study-canvas/Cargo.toml -- --preset organic
cargo run --manifest-path examples/study-canvas/Cargo.toml -- --preset balanced
cargo run --manifest-path examples/study-canvas/Cargo.toml -- --preset radial

# Shader Graph Studio, egui Studio & minimal GPUI host
cargo run --manifest-path examples/shader-graph/Cargo.toml
cargo run --manifest-path examples/egui-studio/Cargo.toml
cargo run --manifest-path examples/gpui-minimal/Cargo.toml
```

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

## License

Dual-licensed under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option.
