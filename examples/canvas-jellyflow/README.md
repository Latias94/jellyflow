# canvas-jellyflow

Flagship Open GPUI showcase for Jellyflow featuring:

- **Shader Graph** (default): typed `Float` signal ports, cycle prevention, inline `NumberInput` fallback when unconnected, backdrop `GroupFrame` (with spatial member carry and `Alt` detach), and `Blueprint` input preset (right-drag pan + right-click context menu).
- **Dify-style Workflow** (`--workflow`): live `TextInput`, `Select`, dynamic `Condition` branch ports, `SmoothStep` edges with interactive midpoint bend handles (double-click to reset), and `Dify` input preset.
- `Cmd/Ctrl+K` Quick Search / Jump-to-Node & Spawn palette, 4-target context menu (Canvas / Node / Edge / Port), dropped-wire quick-spawn popup, DAG auto-layout that re-wraps group frames atomically, align/distribute actions, `MiniMap` + `CanvasControls`, grid snap toggle, light/dark theme toggle, and undo/redo.

```sh
cargo run --manifest-path examples/canvas-jellyflow/Cargo.toml
cargo run --manifest-path examples/canvas-jellyflow/Cargo.toml -- --workflow
```
