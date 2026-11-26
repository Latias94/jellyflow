# jellyflow

Headless Rust node-graph engine: generic `Graph<N, E, P>`, synchronous `GraphStore` with incremental adjacency index + delta undo/redo + atomic transactions, `GraphSource` / `GraphChange` contract, `CanvasView` geometry/routing/spatial cache, and synchronous `CanvasController`.

Zero `unsafe` code, zero UI framework dependencies, and zero mandatory `serde_json` dependency (`json` feature is opt-in).
