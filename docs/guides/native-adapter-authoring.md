# Native Adapter Authoring

Jellyflow separates graph semantics from native UI ownership. An adapter does not implement a
Jellyflow widget vocabulary. It translates one UI framework's frame, geometry, and input lifecycle
into the renderer-neutral contracts provided by `jellyflow-runtime`.

## Dependency Boundary

Choose direct dependencies according to the behavior the adapter owns:

- `jellyflow-core` provides graph identities, nodes, ports, edges, and persisted graph facts.
- `jellyflow-runtime` provides commands through `commands`, graph authority through `graph`,
  view-scoped frames and feedback through `view`, geometry and viewport facts through their owning
  modules, and interaction semantics through `interaction`.
- `jellyflow-layout` is optional. Depend on it only when the adapter or application runs a layout
  engine.
- A native UI adapter depends on its own UI framework. Framework types must not enter the core or
  runtime crates.

Depend on these crates directly. Do not introduce a portable control DSL, shared raw-event
dispatcher, or portable theme; those would hide the lifecycle and input ownership that a real UI
framework must implement. Open GPUI and egui are reference implementations of the same semantic
boundary, not base classes for other adapters.

## Ownership Map

For a Jellyflow-authored document, `GraphRuntime` owns graph mutations and history.
An `ExternalGraphDocument` instead publishes immutable facts from another domain owner and
does not construct a writable runtime or history. A `ViewSession` owns one view's viewport,
selection, derived geometry, and revisioned adapter protocol for either source. One or more
explicitly attached `CanvasInteractionSession` values own independent gesture lifecycles and synchronously commit
view-local selection and viewport changes through their bound weak view authority. The native
adapter owns retained or immediate widget state, focus, IME, overlays, pointer capture, theme,
painting, and conversion from framework events to normalized semantic input.

An application owns product behavior such as node controls, validation, dynamic-port intent,
connection-search providers, labels, and command construction. An adapter may provide native
helpers for its framework, but those helpers must preserve real graph identities and explicit
revision checks.

## External Document Facts

Use `graph::ExternalGraphFacts` and `graph::ExternalGraphDocument` when the application already
owns authored content, validation, commands, history and persistence. Supply a shared immutable
`Arc<Graph>` and complete, unique, nonzero node, port and edge incarnation observations.
Jellyflow checks graph structure and incarnation coverage without canonicalizing or copying
the authored graph. The external domain remains responsible for its meaning.

Retain the external document owner and attach ordinary `ViewSession`s. Repeated reads share
the installed snapshot. After an original domain operation, call `publish` with the exact
previous `GraphVersion` and its new facts. Successful publication advances the read version
even when authored values are equal. Keep the domain's own document/revision separately;
do not republish an unchanged observation merely to read it. Use `reset` on a domain
incarnation change, including reopening equal bytes, to retire every old native identity.

Stable source IDs are insufficient for live native identity. Renew the supplied incarnation
when an entity is removed and restored, even if a reader observes only the restored result.
Jellyflow derives opaque native keys from those observations. Incremental publication retains
unchanged keys; reset replaces them all. Publication validates and compares complete facts,
rebuilds indices and uses ordered maps; this interface does not promise incremental or strictly
linear-time publication.

Views retain independent selection, navigation and accepted layout. Closing one View leaves
the others and the external document intact. Dropping the source terminalizes its Views.
Nonempty command feedback and direct authored mutations return `ExternalMutationRequired`
without closing a valid external View. Geometry-only feedback remains available.
This read interface does not yet provide asynchronous external edit intents, their exact
completions, or native automatic content-height writeback. Existing native managed mutations
continue to require a writable `GraphRuntime`.

## Frame Protocol

For each native frame:

1. Materialize an owned adapter frame from the target `ViewSession`.
2. Reconcile native node instances against the exact `NodeLifetimeKey` and renderer identity.
3. Render or lay out native content without mutating graph or view authority.
4. Publish complete node and real-port geometry through the frame's feedback collector.
5. Transfer at most one ordered native command batch into the frame transaction.
6. Submit the collector and batch exactly once, including explicit invalid or omitted layout
   outcomes.
7. Process identity-keyed command completions and the next authoritative frame before replacing
   published geometry.

Never retain a graph borrow, `ViewSession` borrow, adapter frame, or feedback collector across native
frames or asynchronous task boundaries. Keep the last authoritative geometry visible while newer
feedback is incomplete or rejected. A layout failure must not discard a valid command batch. If a
collected batch cannot reach submission, settle it as a definite frame-preparation failure; if
submission began but its outcome cannot be observed, settle it as outcome-unknown. Host close,
retirement, panic unwinding, and dropped frame work must all release the batch exactly once.

`ViewSession::submit_feedback` returns `FeedbackSubmissionFailure` on refusal. Inspect the
original cause with `error()` or move it out with `into_parts()`. A pre-admission refusal
returns `Some` of the original move-only feedback; after admission, the packet is unavailable
for replay and existing partial receipts retain their meaning. Ownership recovery does not
refresh a stale token. To remove unsupported commands, call `FrameFeedback::split_commands`
on that returned packet, handle the moved commands explicitly, and submit its layout-only
remainder using the same original token. Do not create a replacement frame to claim that the
original packet was accepted.

Content-derived size measurements are observations, not same-frame mutations. Queue a stable,
revision-bound size intent only after render so it enters a later frame and cannot feed back into
the measurement that produced it. For external sources, use View-local layout feedback rather
than an authored geometry command.

## Native Nodes And Ports

A native node may contain any components supported by its UI framework. Jellyflow needs semantic
participation only at graph boundaries:

- Mount state is scoped to the exact `NodeInstanceKey`, including view, node lifetime, and renderer.
- Every connectable endpoint corresponds to a current graph `PortId`.
- Every visible real port publishes a stable anchor and hit geometry for the same frame revision.
- Dynamic rows must update node data and real ports through one atomic topology command.
- A decorative marker must never behave like a graph port.

The native node owns its content layout and reserves space for its labels, controls, and port
gutters. The runtime does not infer collision-free native content layout.

## Commands And Asynchronous Work

Build a `GraphCommand` from one owned, coherent facts view and preserve its opaque expected graph
version. Enqueue it once. Do not reconstruct that version from a numeric revision, merge with newer
state, or retry automatically.

When a native interaction emits a graph mutation after earlier native commands, capture an ordered
command-prefix barrier before releasing its optimistic presentation. Wait only for commands in that
captured prefix, then insert the interaction mutation ahead of later suffix work. Cancellation,
capture loss, owner replacement, retirement, and close must abandon the reservation explicitly.
Native pointer ownership may pass to a successor component; a late release from the old owner must
not clear the successor's capture or presentation.

Distinguish failures by evidence:

- A validation or enqueue failure before journal admission means the command was not dispatched.
- A conflict or rejection is a definite semantic terminal outcome.
- A transport, host, callback, or missing-completion failure may have committed the command. Treat
  it as uncertain until a fresh authoritative observation resolves it.

Retirement, host close, task cancellation, and externalized native state must never replay a pending
command.

Application-owned asynchronous providers, such as connection search, receive owned authoritative
input before leaving the UI thread. Invoke and poll them on the framework's background executor,
make cancellation observable by dropping their future, and key publication by both semantic request
identity and product load generation. A cancelled, retired, or host-closed generation cannot update
the next search surface.

## Input And Focus

The native driver owns raw events and pointer capture. Feed normalized intent into one
`CanvasInteractionSession` and execute its effects in order. Do not maintain a parallel semantic
connection, reconnect, node-drag, pan, marquee, or search state machine.

Native controls must form interaction islands so text input, buttons, scrolling, menus, and overlays
do not arm graph gestures. Focus and IME stay framework-native. Cancellation, retirement, and host
close must release capture and settle pending semantic work exactly once.

## Geometry And Performance

Use published view geometry for markers, previews, committed routes, reconnect handles, picking, and
accessibility. Fallback geometry must be explicit and observable. A complete publication must not
allow preview and committed endpoints to disagree.

Keep work proportional to visible or affected facts:

- Do not scan the full graph on pointer movement.
- Do not allocate one retained native entity per edge.
- Keep paint and geometry caches bounded.
- Preserve incremental updates for local graph changes and multiple independent views.
- Ensure unchanged frames converge without recurring feedback or command work.

## Verification boundary

Test the boundary owned by the adapter instead of replaying a second renderer-neutral interaction
model. Runtime tests own command outcome classification, exact settlement capabilities, graph
mutation semantics, and geometry publication rules. Adapter tests own real framework events,
frames, capture, focus, feedback submission, transport admission, retirement, and close cleanup.

Keep one focused native test for each distinct input mapping: connection, both reconnect endpoints,
node drag, and any native search surface the adapter actually implements. Exercise
`NotDispatched` and `OutcomeUnknown` once through the real adapter transport rather than multiplying
them across every mutation family. Test capture loss, owner replacement, retirement, and close in
their lifecycle owners. Assertions should use the authoritative graph, view, interaction
presentation, and native framework state instead of a shared normalized observation model.

See `jellyflow-open-gpui` and `jellyflow-egui` for production adapter implementations. External
package consumers under `tools/fixtures/external-consumer` prove the published dependency boundary;
future adapters should use the same public runtime capabilities while keeping their framework
lifecycle local.

## Maintained Open-GPUI Source

The retained adapter and separate native product workspace select Open-GPUI Git revision
`f75c10b2a9bf7b4dcb2c8c2aa446203997601369`. Use that same source for direct application
dependencies. Matching package version `0.2.0` does not make earlier registry types or APIs
interchangeable. This pin supports source consumption; a new registry release also needs a
compatible versioned framework release and package qualification.

The maintained native contract uses stable pointer-capture handles bound in each accepted
frame, explicit initiating buttons, targeted input events and wheel intent. Nodes publish root,
port and content measurements through the original accepted-frame callbacks; the scene submits
complete feedback after those callbacks. Refused speculative work must not replace the last
accepted native measurements. Complete real-port coverage remains mandatory.

Tests must mount actual retained focus and capture owners, activate the test window and deliver
button events through framework ingress. Unmounted focus handles and placeholder hitboxes do not establish an
interactive owner. An open popup blocks a new graph gesture; a test needing both opens it after
the real capture begins. A render panic does not imply destruction of a still-retained root:
assert the evicted prefix, then explicitly close the retained host to verify remaining cleanup.

On November 12, 2026, the migrated adapter suite passed 519/519 tests, with no skips
(`25b9407c-fcc2-4729-9b2b-8c8939119dd4`). The separate `canvas-jellyflow` workspace passed
`cargo +1.95.0 check --locked --all-targets --all-features --keep-going` on Windows 11.
These results qualify the changed adapter and product compilation, not foreign native
execution, a new registry release or all graph-integrity findings. Broader repairs remain
separate from the maintained-framework migration.

## External Source Qualification

The November 12 external Source prerequisite passes the full release Runtime/public suite:
620/620, no skips, run `64c58d97-2287-4642-83b3-99a94752dabf`. It includes 15 crate-external
Source tests and six new publication-impact tests, together with the existing command, frame,
notification, geometry and lifecycle controls. The first public test build used a nonexistent
`ViewportTransform::default`; it now constructs the exact valid transform through `new`.

The final public Source replay passes 15/15, no skips, run
`31d09c5e-7bdc-4565-b2b6-8e2836e51968`. The combined retained/egui adapter suite passes
560/560 across 23 binaries, no skips, run `4ef357f9-62d0-48df-af6e-d821b623a85f`.
That preserves 519 retained-adapter and 41 immediate-adapter controls. Two retained Host tests
were migrated to inspect the same exact stale-frame causes through `failure.error()`;
their environment and node-layout-generation assertions remain intact. All-target correctness
Clippy passes for Runtime and both adapters. These results add no real-window or GPU run.

The two producer/receiver source reviews found no concrete P1/P2 in the changed publication,
notification, View, feedback-ownership and adapter paths. This is source review plus the stated
CPU/public execution; it does not qualify asynchronous external authored edits, native
content-height writeback, a complete external-domain native editor, foreign execution or
numeric performance budgets. The supplied source remains externally authoritative.

Use Rust `1.95.0`, serial Cargo, one build job and the existing target:

```text
cargo +1.95.0 nextest run --locked --release -p jellyflow-runtime --lib --tests --test-threads=1 --no-fail-fast --no-tests fail
cargo +1.95.0 nextest run --locked --release -p jellyflow-open-gpui -p jellyflow-egui --lib --tests --test-threads=1 --no-fail-fast --no-tests fail
```
