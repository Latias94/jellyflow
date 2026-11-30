# jellyflow

Headless Rust node-graph engine for typed editors and native UI adapters. The synchronous `GraphStore<N, E, P>` provides typed graph storage, incremental adjacency, atomic transactions, and delta undo/redo. Applications can implement `GraphSource` on their own domain and apply the same `GraphChange` batches.

- `CanvasView` caches measured geometry and edge routes and provides spatial picking and node navigation.
- `RenderLayoutPlan` chooses what to mount and measure. `EdgePaintPlan` and `MiniMapProjection` use the resulting geometry for the current frame.
- `CanvasInputSession` arbitrates preset gestures, pointer capture, and canvas shortcuts over `CanvasController`. `ViewportAnimator` drives opt-in camera transitions from the host frame clock.

The core denies unsafe code and has no UI dependencies. Enable the `json` feature for `GraphStore` JSON import and export. [Architecture](../../docs/architecture.md) · [Immediate-mode adapter example](tests/adapter_contract.rs)
