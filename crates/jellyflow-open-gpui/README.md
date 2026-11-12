# jellyflow-open-gpui

`jellyflow-open-gpui` is Jellyflow's retained Open GPUI adapter. It connects one headless
`ViewSession` to ordinary Open GPUI `Entity<V: Render>` node components without introducing a
portable widget tree or a cross-framework node UI DSL.

The workspace pins maintained Open-GPUI to Git revision
`f75c10b2a9bf7b4dcb2c8c2aa446203997601369`. Custom native applications must select that
same source for direct framework dependencies. The earlier registry `0.2.0` packages are not
an API-compatible substitute.

## Adapter-owned pieces

- `OpenGpuiNodeRegistry` stores sealed renderer-key registrations and mounts retained entities.
- `OpenGpuiSceneHost` reconciles frames, parks and evicts inactive instances, releases retired
  entities, publishes native layer order, and submits one ordered feedback log per frame.
- `authoring::OpenGpuiNodeBinding` is the long-lived capability for one exact retained mount. It
  owns activity, drag, overlay, content measurement, and layout-invalidation capabilities, but it
  does not expose a mutable or independently refreshable graph view.
- `OpenGpuiNodeBinding::authoring` opens one owned, immutable
  `authoring::OpenGpuiNodeAuthoring` for the current graph revision. Its ordered ports pair graph
  facts, constant-work connection summaries, and an `authoring::OpenGpuiPortHandle` from that same
  revision. A mount-scoped `authoring::OpenGpuiManagedMutation` consumes the view when it
  dispatches a command, validates mount and version authority, and owns asynchronous admission,
  feedback correlation, settlement, and retry eligibility. Graph mutation is never synchronous and
  stale commands are never silently retried.
- `authoring::OpenGpuiPortHandle` measures a native element after layout and can add pointer, keyboard, and
  accessibility activation while leaving the child as an ordinary Open GPUI element.
- Ordinary Open GPUI controls and scroll areas are safe inside nodes without wrappers.
  `OpenGpuiOverlayInteractionBoundary` owns popup hit-testing outside node bounds. Focus, IME,
  popup state, and application services remain in the node component.
- The scene host's internal connection coordinator manages generation-bound drag, search,
  reconnect, cancellation, freshness checks, and version-checked command creation. The host performs
  the graph query and dispatches the returned command.
- Retained-field and activity owners model dirty composition, conflict resolution, focus/capture
  leases, culling, and terminal retirement without persisting framework state in the graph.

## Register a native node

```rust,ignore
use jellyflow_open_gpui::authoring::OpenGpuiNodeBinding;
use jellyflow_open_gpui::registry::{
    OpenGpuiNodeAdapterPresentation, OpenGpuiNodeRendererDescriptor,
};
use jellyflow_runtime::view::RendererStamp;

let mut registry = OpenGpuiNodeRegistry::builder();
registry.register(OpenGpuiNodeRendererDescriptor::new(
    "workflow.llm",
    1,
    RendererStamp::new("open-gpui.workflow.llm", 1),
    OpenGpuiNodeAdapterPresentation::new("Language model"),
    |binding, _window, cx| Ok(cx.new(|cx| MyLlmNode::new(binding, cx))),
))?;
let registry = registry.seal(&catalog)?;
let host = OpenGpuiSceneHost::new(view, registry, viewport);
```

`MyLlmNode` is free to compose text inputs, selects, scroll views, menus, async services, and
product-specific state. The registry accepts any `Entity<V>` where `V: Render + 'static`, so a node
is an ordinary retained Open GPUI component tree rather than a Jellyflow widget DSL. Applications
still initialize the themes, globals, and services required by their chosen Open GPUI components.

## Authoring facts, ports, and commands

For an `ExternalGraphDocument`, configure the host with `with_external_graph_handler`.
The callback receives the original `ExternalGraphRequest` and its one-shot
`OpenGpuiExternalGraphCompletionPort` after frame feedback and the Host borrow have ended.
It can enqueue both in the application's existing domain command queue. Execute once through
that domain, publish the exact result's facts, then complete the port with the request's
matching accepted or rejected completion. The original journal and interaction session retain
ordering, canonical identity adoption and native geometry handoff.

Closing the View never forwards external work through a standalone `GraphCommand` or replays
an admitted domain operation. A wrong or retired completion returns its evidence through the
failure's `into_parts`; keep original domain results rather than retrying execution.
See [native adapter authoring](../../docs/guides/native-adapter-authoring.md#native-external-canvas-transport)
for lifecycle and qualification scope. Automatic external content sizing remains open.

Open a fresh authoring view inside a render pass or input callback and do not retain it as component
state. Every item returned by `ports()` is a real graph port in node order. A dynamic marker only
exists after the corresponding `Port` has entered the graph and a newer authoring view observes it.

```rust,ignore
let binding = self.binding.read(cx);
let authoring = binding.authoring()?;
let input = authoring.port(self.input_port).ok_or(NodeUiError::MissingInput)?;
let marker = input.handle().clone().interactive(my_custom_port_marker());
let content = binding.measure_content(
    div()
        .child(binding.drag_handle().wrap(my_header()))
        .child(my_application_controls())
        .child(marker),
);
```

Use `measure(child)` for a non-interactive semantic port and `interactive(child)` for a custom
component with host-owned pointer, keyboard, and accessibility behavior. Use
`interactive_marker(OpenGpuiPortMarker::new(...))` for Jellyflow's native marker; it applies the
resolved marker hit target atomically. Every path enforces a minimum 22-logical-pixel hit diameter
without changing marker layout or route-anchor geometry. Only use `interactive_with_observer` when
the application actually needs to observe the host-reduced port event; an empty observer is
unnecessary.

Create one managed mutation supervisor when the component is mounted:

```rust,ignore
use jellyflow_open_gpui::authoring::OpenGpuiManagedMutation;

struct MyNode {
    binding: Entity<OpenGpuiNodeBinding>,
    mutation: OpenGpuiManagedMutation<MyTopologyIntent>,
}

let mutation = binding.read(cx).managed_mutation::<MyTopologyIntent>();
```

Build an application command from one fresh authoring view and consume that same view when
dispatching the intent:

```rust,ignore
let authoring = self.binding.read(cx).authoring()?;
let port = authoring
    .port(self.output_port)
    .ok_or(NodeUiError::MissingOutput)?
    .facts()
    .clone();
let command = GraphCommand::topology(
    authoring.version(),
    TopologyEdit::new().replace_node_ports(
        authoring.node_id(),
        [TopologyPort::new(self.output_port, port)],
        IncidentEdgePolicy::Reject,
    ),
);
self.mutation.dispatch(
    authoring,
    command,
    MutationRequest::new(MyTopologyIntent::ReplaceOutput),
    MutationLayoutEffect::InvalidateWhenSatisfied,
    cx,
)?;
```

Drain completion and reconcile satisfaction against every newer authoritative authoring view. This
belongs in the component's normal render/update path, not in a detached task:

```rust,ignore
let authoring = self.binding.read(cx).authoring()?;
let settlement = self.mutation.observe(
    &authoring,
    |intent| {
        matches!(intent, MyTopologyIntent::ReplaceOutput)
            && authoring.port(self.output_port).is_some()
    },
    cx,
);
if let Some(diagnostic) = settlement.diagnostic() {
    self.show_mutation_diagnostic(diagnostic);
}
match settlement {
    MutationSettlement::Ready | MutationSettlement::Pending { .. } => {}
    MutationSettlement::Satisfied { .. } => self.clear_local_draft(),
    MutationSettlement::Retryable { .. } => self.show_explicit_retry(),
    MutationSettlement::Uncertain { .. } => self.show_authoritative_refresh_action(),
    MutationSettlement::Retired { .. } | MutationSettlement::Closed { .. } => {
        self.stop_authoring()
    }
}
```

Opening a later authoring view does not update an older one. Dispatch rejects a retired mount, a
reincarnated node, a terminally closed view, a mismatched command version, or a graph revision that
changed before journal admission. Product code observes authoritative snapshots through the managed
mutation and explicitly chooses whether a retryable intent should be retried. Queueing two commands
from the same committed revision is allowed; normal runtime ordering may apply the first and return a
conflict for the second. `settlement()` only reads the last cached projection; it does not poll or
drain asynchronous completion, so a live component must continue calling `observe` (or
`observe_unavailable` when no authoring view can be opened).

The binding remains the lifecycle boundary. Keep an `activity::OpenGpuiActivityLease` while the
component owns focus, IME composition, a popup, an async task, or another retained resource. A
component that captures the native pointer must use
`binding.activity().capture_pointer(&handle, button, window)` and keep the returned exact-capture
lease until it finishes. Allocate a stable `PointerCaptureHandle` through the original Window and
bind each replacement interactive element with `track_pointer_capture(&handle)`. The framework
maps that owner to the accepted hitbox; the component must not rebind transient hitbox IDs.
Normal completion must call `lease.release(window)`; terminal host cleanup remains the fallback
and releases only the registered owner/button, preserving any successor capture.
Wrap a popup rendered outside node bounds with `binding.overlay_boundary()`. After application state
changes intrinsic content geometry, update the binding entity and call
`binding.invalidate_layout(cx)` from that binding context. The request is mount-scoped and cannot
invalidate a replacement incarnation:

```rust,ignore
self.binding.update(cx, |binding, cx| binding.invalidate_layout(cx))??;
```

## Scale and size authority

The default `SemanticLod` policy uses hysteresis: detail enters overview at zoom 0.85 and overview
returns to detail at zoom 1.0. This adapter keeps detail at native logical-pixel metrics.
The maintained framework's subtree-transform support does not by itself change Jellyflow's
graph-size, port-measurement or semantic-LOD policy. Overview owns canonical projected node and
port geometry outside the detail band. A focused, composing, pointer-capturing, or overlay-owning
node may also render a fixed-pixel
`PinnedDetail` surface; that surface cannot publish graph geometry, arm node or connection gestures,
or expose semantic graph ports. Graph-interaction and draft leases protect retention without
pinning native detail.

An application can replace the generic semantic-LOD overview with one ordinary Open GPUI entity for
a renderer key. The detail and overview entities share the same binding, node instance, mount
lifetime, host selection chrome, and real-port capabilities. This remains an adapter-local native
factory, not a renderer-neutral UI description:

```rust,ignore
registry.register(
    OpenGpuiNodeRendererDescriptor::new(
        "shader.multiply",
        1,
        RendererStamp::new("open-gpui.shader.multiply", 3),
        OpenGpuiNodeAdapterPresentation::new("Multiply"),
        |binding, _window, cx| Ok(cx.new(|_| MultiplyNode::new(binding))),
    )
    .with_overview(|mount, _window, cx| {
        Ok(cx.new(|_| MultiplyOverview::new(mount)))
    }),
)?;
```

An overview component requests `mount.port_handle(port_id, cx)` during each render and wraps its
native marker with `measure` or `interactive`. That handle shares the underlying semantic capability
with detail while publishing overview geometry; requesting it again observes dynamic port topology
and presentation changes. Each factory returns `Result<Entity<V: Render>,
OpenGpuiNodeMountError>`. The overview is
created at most once per retained mount, survives zoom transitions and parking, and is released with
that mount. If no overview factory is registered, or if the factory returns an error or panics while
mounting, the existing generic overview is used. A healthy detail entity is never replaced by an
overview failure. `ComponentManaged` registrations do not create an unused overview entity.

`ComponentManaged` keeps the registered renderer in detail and gives it full responsibility for
continuous native metrics. The component can read
`binding.authoring()?.viewport_transform()` from its coherent authoring view; the host does not
synthesize a subtree transform.

Document size is authoritative by default. A renderer may opt into fixed-width `ContentHeight` or
bounded two-axis `Content` sizing at registration:

```rust,ignore
let policy = OpenGpuiNodeRegistrationPolicy::default()
    .with_size_policy(OpenGpuiNodeSizePolicy::ContentHeight(
        OpenGpuiContentHeightPolicy::new(96.0, 720.0)?,
    ));
registry.register(
    OpenGpuiNodeRendererDescriptor::new(
        "workflow.condition",
        1,
        RendererStamp::new("open-gpui.workflow.condition", 2),
        OpenGpuiNodeAdapterPresentation::new("Condition"),
        |binding, _window, cx| Ok(cx.new(|_| ConditionNode::new(binding))),
    )
    .with_policy(policy),
)?;
```

The component wraps one naturally sized native root with `binding.measure_content(content)`. Two
stable 1:1 samples are required before the host stages a later View-local layout. One target may
be pending, newer targets coalesce, and bounded cycle detection freezes a non-convergent epoch.
Only complete accepted node/real-port feedback publishes its canonical size. Missing geometry
receives bounded recovery, then releases its retention protection and stops forced frames.
Call `binding.invalidate_layout(cx)` when product state changes intrinsic layout; environment
changes start a separate convergence epoch.

Observe the result with `view.geometry_snapshot()?.retained_node(node_id)` and
`canonical_size()`. Displayed bounds can differ under semantic zoom and pinned detail.
Automatic measurements do not modify `Node.size`, revision, history or saved graph bytes, for
standalone and external documents alike. Explicit authored resize remains a separate command.

## Lifecycle and fallback

Renderer registrations are validated and sealed against the semantic catalog before a view is
attached. Empty fields and duplicate semantic kind/version or exact renderer stamps are rejected
atomically during registration. Alias, unknown-kind, and version mismatches reject sealing as one
deterministic configuration error. Catalog kinds without a native descriptor and factories that
fail while mounting produce an adapter-local diagnostic fallback while the runtime's opaque node
data and real ports remain intact. A retained instance is identified by view,
node, renderer, and incarnation. Normal culling may park an eligible instance; renderer replacement,
node retirement, document replacement, and terminal view closure revoke leases, focus, registered
exact capture, overlays, subscriptions, and geometry. The first render also installs a window-scoped
lifecycle bridge, so terminal cleanup does not depend on another render or on releasing the final
`Entity` handle after the host is removed from its parent tree.

The adapter keeps a bounded cache (256 eligible parked entries and 64 protected activity owners by
default). Focused, composing, captured, overlay, and dirty retained-field nodes are protected or
explicitly externalized/cancelled before eviction.

Applications that preserve dirty product fields across protected-capacity overflow own a shared
`RetainedFieldStore<T>` and pass clones into their node factories. Each mounted `RetainedField<T>`
binds that store to its weak view capability automatically and owns edit activity, ticket
settlement, externalization, and restoration. Restore is keyed by the exact view, node, renderer,
incarnation, and field identity; it reports `RetainedFieldRecovery` without recreating IME ownership
or replaying an interrupted graph command. Node reincarnation and terminal view closure remove
retired snapshots automatically.

## Product example and tests

The retained workflow and typed shader fixtures live in
`examples/canvas-jellyflow`; this crate deliberately contains no product gallery. Run the adapter
tests with:

```sh
cargo nextest run -p jellyflow-open-gpui --cargo-quiet
```

Open GPUI 0.2's test platform does not expose captured AccessKit tree updates or an action-injection
hook. The adapter tests verify the production semantic element builders through
`Element::write_a11y_info` and cover keyboard activation, while platform `TreeUpdate` and
`ActionRequest` integration awaits upstream test-support coverage.
