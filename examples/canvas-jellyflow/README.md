# canvas-jellyflow

Flagship Open GPUI showcase for Jellyflow featuring:

- **Shader Graph** (default): typed float ports, cycle prevention, inline `NumberInput` fallback when unconnected, Blueprint input preset.
- **Dify-style Workflow** (`--workflow`): live `TextInput`, `Select`, dynamic `Condition` branch ports, Dify input preset.
- Dropped-wire quick-spawn popup, DAG auto-layout using measured node sizes, fit view, and undo/redo.

```sh
cargo run --manifest-path examples/canvas-jellyflow/Cargo.toml
cargo run --manifest-path examples/canvas-jellyflow/Cargo.toml -- --workflow
```
