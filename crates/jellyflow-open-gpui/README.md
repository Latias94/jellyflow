# jellyflow-open-gpui

Idiomatic retained native [Open GPUI](https://github.com/Latias94/open-gpui) canvas adapter for [`jellyflow`](../jellyflow).

- Single-place `NodeDef` + `NodeRegistry` registration
- Typed synchronous `NodeContext` reads/writes with undo coalescing
- Declarative self-measuring `PortHandle` with `>= 22px` hit targets
- Same-frame zero-lag edge rendering with Open GPUI's native `PathBuilder::stroke`
- Smooth zoom via Open GPUI's `SubtreeTransform`
- Supports both owned `Entity<GraphStore>` and controlled external `Entity<T: CanvasDataSource>`
