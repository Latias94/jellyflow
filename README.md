# Jellyflow

Renderer-agnostic, synchronous Rust node-graph and spatial-knowledge canvas engine with unstyled [`gpui-kit`](https://github.com/longbridge/gpui-kit) and [`egui`](https://github.com/emilk/egui) (`0.38`, Native + WebAssembly) adapters plus a hybrid `FlexTree` + `merman-layout-shoal` layout stack.

- **Project Overview & Benchmarks**: <https://frankorz.com/jellyflow/>
- **Live Browser WASM Playground**: <https://frankorz.com/jellyflow/demo/> — [Study Mindmap (`#study`)](https://frankorz.com/jellyflow/demo/#study) · [PBR Shader Graph (`#shader`)](https://frankorz.com/jellyflow/demo/#shader) · [5,000-Node Stress (`#stress`)](https://frankorz.com/jellyflow/demo/#stress)
- **Release History**: [CHANGELOG.md](CHANGELOG.md)

```text
Graph / GraphSource -> CanvasView + CanvasInputSession (CanvasEngine) -> jellyflow-gpui / jellyflow-egui / any UI adapter
```

## Flagship Showcases

### Split-Pane Study & Mindmap Studio (`examples/study-canvas`)
Three-pane reading workspace combining a drag-out Document Reader, bilateral `FlexTree` mindmap + spatial synthesis frames, 3-tier semantic LOD, clickable card tags/fold/copy controls, and native selectable/copyable card text.

![Jellyflow Study Studio](https://raw.githubusercontent.com/Latias94/jellyflow/main/docs/assets/study-canvas.png)

### PBR Shader Graph Studio (`examples/shader-graph`)
Dark-studio node editor (`InputPreset::Blueprint`) with typed colored sockets (`Float`/`Vec2`/`Vec3`/`Vec4`/`Texture2D`), two-tone type-cast gradients, live port compatibility dimming, double-click Reroute knots, atomic drop-on-edge splicing, keyboard-filterable wire-drop Quick Search, Knife Cut tool, port-aware Shoal DAG layout, live CPU PBR sphere preview, and real-time WGSL fragment shader generation.

![Jellyflow PBR Shader Graph Studio](https://raw.githubusercontent.com/Latias94/jellyflow/main/docs/assets/shader-graph-studio.png)

## Workspace

| Crate | Role |
| --- | --- |
| `jellyflow` | `#![forbid(unsafe_code)]` headless core: typed `Graph<N, E, P>`, synchronous `GraphStore` with atomic transactions, delta undo/redo, atomic edge splicing (`splice_node_onto_edge` / `insert_node_onto_edge`) and inverse node dissolving (`dissolve_node`), tri-axis topology (ordered mindmap branches, spatial containers, port/side/floating edges), per-axis `NodeSizing`, 3-tier semantic `NodeLod` (`Full`/`Compact`/`Overview`), ergonomic routing & interaction presets (`EdgeRoute::shader_noodle/shader_taut/mindmap_branch/reference_link/workflow_smooth_step`, `InteractionConfig::mindmap/shader_graph/workflow`), view-scoped `EmphasisMode` + `O(k)` upstream/downstream/neighborhood subgraph queries, `Shift` axis-lock drag / aspect-lock resize & `Alt` snap bypass, two-phase same-frame planning (`build_render_layout_plan` -> `set_node_geometry` -> `plan_edges_from_layout`), `CanvasView` with O(1) content-typing sync, `sync_delta`, knife-cut intersection, dual-layer fold & `focus_root` hoist with proxied cross-links, `DropZoneArbitrator` + external drag-in, `OutlineProjection`, `LayoutAnimator` (node position + container `LayoutSnapshot` size transitions and keyboard `F` unfold spawn), direct touch/trackpad `on_pan` / `on_pinch`, and the consolidated `CanvasEngine` facade. |
| `jellyflow-layout` | `#![forbid(unsafe_code)]` headless layout engine: zero-dep O(N) non-layered variable-size `FlexTree` mindmaps (`Right`, `Left`, `Bilateral`, `TopDown`, `BottomUp`, `IndentOutline`) with anchor-stable incremental reflow, port-ratio-aware `merman-layout-shoal` compound DAGs (`LayoutOptions::shader_graph/from_view/mindmap` + `group_padding`), swimlanes (`swimlane_order`), `CardGrid`, obstacle-avoiding orthogonal routing (`route_obstacles`), multi-selection `align_nodes` / `distribute_nodes` / `group_bounds_for_nodes` (`*_in_view` helpers), plus opt-in `dagre` (`dugong`) and `force` (`manatee`) backends and `LayoutResult::into_fitted_geometry_changes` / `fit_containers_to_members` / `fit_containers_in_view` / `fit_containers_after_moves`. |
| `jellyflow-gpui` | `#![forbid(unsafe_code)]` unstyled behavioral GPUI canvas adapter over `gpui-kit` (`gpui-base`, dual-engine `gpui-pre` / `gpui-fast`) with 1-line presets (`with_mindmap_preset`, `with_shader_graph_preset`, `with_workflow_preset`), zero-lag same-frame prepaint measurement, card interaction helpers (`ctx.nodrag`, `ctx.nowheel`, `ctx.selectable_text` with OS clipboard `Cmd/Ctrl+C`), custom `EdgeStyleResolver` (typed wire colors, two-tone source→target cast gradients, marching-dash flow animation, emphasis dimming), semantic `MiniMapStyleResolver`, atomic `EdgeSpliceResolver`, live per-port compatibility queries (`ctx.port_compatibility`), Layer 2C unzoomed screen-space chrome (`SelectionOverlayRenderer`, `NodeHoverChromeRenderer`, `EdgeHoverActionRenderer`), `F2` inline edit lifecycle, `ViewportHistory` (`Alt+Left`/`Alt+Right`) & bookmarks, smooth unfold spawn (`animate_spawn_from`), knife-cut & edge-splice vector painting, clipboard/undo/redo shortcuts, cross-pane `ExternalDragPayload` drop arbitration, viewport-aware `NodeViewCache`, and zero-idle animation pumping. |
| `jellyflow-egui` | `#![forbid(unsafe_code)]` unstyled immediate-mode `egui` (`0.38`) adapter targeting Native Desktop and `wasm32-unknown-unknown`, built directly over `CanvasEngine`: same-frame two-phase painter-slot edge routing, 3-tier semantic LOD with zoom-invariant canonical measurement protection, exact `nodrag_response` / `selectable_text` hit arbitration (aligned with egui's `interact_radius`), two-finger multi-touch pan & pinch-zoom, AccessKit / ARIA semantic accessibility (`set_accessible_label`, `track_port_labeled`, canvas `Role::Region`), `ExternalDragPayload` / `ExternalDrop` drag-and-drop with floating ghost pill, `EdgeStyleResolver`, `MiniMapStyleResolver`, `EdgeSpliceResolver`, frozen minimap dragging, Layer 2C screen-space overlays, `F2` inline edit, `ViewportHistory` + `ViewportBookmark`, container size & branch unfold spawn animations, and strict zero-idle repaints. |
| `examples/study-canvas` | Standalone 3-pane split study studio (`Document Reader` + `FlowCanvas` bilateral mindmap & synthesis frame + synchronized `Outline` sidebar) built on `gpui-kit`, `jellyflow-gpui`, and `jellyflow-layout`. |
| `examples/shader-graph` | Standalone PBR Shader Graph Studio built on `gpui-kit`, `jellyflow-gpui`, and `jellyflow-layout` with live CPU PBR preview, WGSL codegen, non-destructive `Node::muted` bypass, right-click menus, `Cmd/Ctrl+F` search, and `F2` inline rename. |
| `examples/egui-studio` | Dual-target Native Desktop + WebAssembly (`eframe 0.38`) playground hosting `#study` (Study Mindmap with click-or-drag `+ Card` drop-zone previews), `#shader` (PBR Shader Graph with live 40×40 sphere + WGSL + click-or-drag `+ Mul`/`+ Inv` wire splicing + mute bypass), and `#stress` (5,000-node spatial culling sandbox), powering the live GitHub Pages `/demo/` route. |

## Feature Matrix

| Package | Default features | Opt-in features |
| --- | --- | --- |
| `jellyflow` | None | `json` enables `GraphStore::from_json` and `to_json_pretty`. |
| `jellyflow-layout` | `shoal` (`merman-layout-shoal`) | `dagre` (`dugong`), `force` (`manatee`). Disabling default features keeps zero-dep `FlexTree`, `TidyTree`, `MindMap`, `RadialMindMap`, `Freeform`, alignment, and container fitting. |
| `jellyflow-gpui` | `gpui-pre` | `gpui-fast` switches the GPUI backend via `--no-default-features --features gpui-fast`. |
| `jellyflow-egui` | None | Compiles on Native Desktop and `wasm32-unknown-unknown` with zero extra flags. |
| `study-canvas` | `gpui-pre` | `gpui-fast` switches the showcase to GPUI Fast. |
| `shader-graph` | `gpui-pre` | `gpui-fast` switches the showcase to GPUI Fast. |
| `egui-studio` | Native (`eframe`) / Web (`cdylib`) | Compiled to WebAssembly for `/demo/` via `cargo build --release --target wasm32-unknown-unknown --lib`. |

Both headless crates (`jellyflow` and `jellyflow-layout`) enforce `#![forbid(unsafe_code)]`, compile on `wasm32-unknown-unknown`, and keep their normal dependency trees strictly free of UI frameworks, `serde_json`, and copyleft (EPL/GPL) crates.

- **Architecture & ADRs**: [ARCHITECTURE.md](ARCHITECTURE.md) and [docs/adr/](docs/adr/)
- **Integration & Visual Best Practices** (presets, wire curvature, crossing elimination, card controls, zero-idle hygiene): [docs/best-practices.md](docs/best-practices.md)

## Quickstart (Headless Tri-Axis Mindmap + Layout)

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

## Run the Flagship Showcases

```sh
# Split-pane study & mindmap studio (full | folded | compact | overview | dark | focus)
cargo run --manifest-path examples/study-canvas/Cargo.toml
cargo run --manifest-path examples/study-canvas/Cargo.toml -- --state folded

# PBR Shader Graph Studio (default | connect | cut | compact | animated | shoal)
cargo run --manifest-path examples/shader-graph/Cargo.toml
cargo run --manifest-path examples/shader-graph/Cargo.toml -- --state animated

# Native egui Studio (Study Mindmap · PBR Shader Graph · 5,000-Node Stress)
cargo run --manifest-path examples/egui-studio/Cargo.toml
```

## Verification Gates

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

Headless boundary check (all 4 default & `--no-default-features` `--target all --edges normal` trees exclude GPUI, UI frameworks, `serde_json`, and copyleft-only EPL/GPL crates):

```sh
cargo tree --target all --edges normal --format "{p} {l}" -p jellyflow
cargo tree --target all --no-default-features --edges normal --format "{p} {l}" -p jellyflow
cargo tree --target all --edges normal --format "{p} {l}" -p jellyflow-layout
cargo tree --target all --no-default-features --edges normal --format "{p} {l}" -p jellyflow-layout
```
