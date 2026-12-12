# jellyflow-gpui

Unstyled [`jellyflow`](https://github.com/Latias94/jellyflow) canvas for official Zed `gpui` 0.3.
Bind `FlowCanvas` to an `Entity<S>` where `S: GraphCommandTarget` and supply a `NodeRenderer`.
The crate re-exports the `gpui` and `jellyflow` crates used by its API.

Use `with_spatial_preset`, `with_mindmap_preset`, `with_workflow_preset`, or
`with_shader_graph_preset` to configure gestures and the scene. Use
`CanvasTheme::for_window_appearance` to derive a palette from the native window.
The `gpui-minimal` example opens a desktop window with `gpui_platform::application()`.

`NodeRenderContext::track_port` measures sockets during prepaint for same-frame wires.
Use `nodrag` and `nowheel` to give embedded controls ownership of pointer and scroll input.
Register inline editors with `set_editing_node`. Hosts can display a return-to-canvas action
when `is_content_offscreen()` is true and call `back_to_content` to frame the document.

Use `with_drop_hook` to append domain changes or reject a semantic drop before it commits.
For a wire splice, append `GraphChange::SpliceNodeOntoEdge` inside the hook so the move and splice
share one undo entry. Applied commands emit `GraphMutated`, and rejected commands carry a
`CommitError` in `MutationRejected`.

For applications built on GPUI Kit, use the `jellyflow-gpui-kit` package.
