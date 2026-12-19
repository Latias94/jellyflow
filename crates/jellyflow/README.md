# jellyflow

Headless Rust node-graph engine for typed editors and native UI adapters. The synchronous `GraphStore<N, E, P>` provides typed graph storage, incremental adjacency, atomic transactions, and delta undo/redo. Applications can expose their own domain through `GraphSource` and implement `GraphCommandTarget` to accept stamped `ChangeBatch` values.

- `CanvasEngine` is the interaction, camera, and scene entry point. Choose `CanvasProfile::spatial_hypertext()`, `mindmap()`, `workflow()`, or `shader_graph()` and customize the settings for your editor.
- Call `begin_frame` to plan the cards to mount and measure. Pass their `NodeMeasurement` values to `finish_frame` for same-frame edge paths, handles, minimap projection, and hit testing.
- Translate native input to `CanvasInput` and call `dispatch`. `CanvasEffects` reports capture, focus, redraw, events, and the commit outcome. Send host-supplied `Tick` samples while `needs_tick()` is true.
- Use `dispatch_with_drop_handler` to extend `DropRequest::default_batch`, submit it once, and return a `DropCommitOutcome`. The gesture and domain changes share one undo step.
- `CanvasView` can also be used on its own for headless geometry, routing, visibility, and navigation queries.

The core denies unsafe code and has no UI dependencies. Enable the `json` feature for `GraphStore` JSON import and export. [Architecture](../../ARCHITECTURE.md) · [Immediate-mode adapter example](tests/adapter_contract.rs)
