# canvas-jellyflow

Flagship Open GPUI showcase for Jellyflow featuring:

- **Shader Graph** (default): typed `Float` signal ports, cycle prevention, inline `NumberInput` fallback when unconnected, backdrop `GroupFrame` (with spatial member carry and `Alt` detach), and `Blueprint` input preset (right-drag pan + right-click context menu).
- **Dify-style Workflow** (`--workflow`): live `TextInput`, `Select`, dynamic `Condition` branch ports, `SmoothStep` edges with interactive midpoint bend handles (double-click to reset), and `Dify` input preset.
- **Camera and search** let you jump to an existing node or spawn one with `Cmd/Ctrl+K`. Jumps and **Fit View** use `ViewportTransition::FAST`. `Tab` and `Shift+Tab` move selection between nodes when the canvas has focus.
- **Canvas extensions** include the **Grid Lines / Grid Dots / Grid Cross** switcher and a selected-node toolbar with Duplicate, Wrap in Group, and Delete. Hover or select a Workflow edge to use the condition chip's **Delete Edge** or **Reset Edge Bend** action.
- The canvas also includes context menus for nodes, ports, edges, and the background, a dropped-wire spawn menu, DAG auto-layout with atomic group rewrapping, alignment and distribution, `MiniMap`, `CanvasControls`, grid snapping, theme switching, and undo/redo.

```sh
cargo run --manifest-path examples/canvas-jellyflow/Cargo.toml
cargo run --manifest-path examples/canvas-jellyflow/Cargo.toml -- --workflow
```
