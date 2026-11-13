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
Renderer-neutral interactions can bind typed external requests as described below. The Open-GPUI
canvas host provides explicit external transport through its existing journal. Managed
`GraphCommand` mutations still require a writable `GraphRuntime`. Automatic content sizing uses
View-local complete layout publication for either source kind.

## External Interaction Requests

Retain the domain's immutable document/revision and identity mapping in
`ExternalGraphFacts::with_owner_basis(Arc<T>)`. Binding captures that observation and the graph
snapshot under one original read borrow. This single optional value is not a writer, callback,
metadata registry or history. Without an observation, the generic interface remains usable,
but the application must retain another exact association with its original domain basis.

Use `CanvasInteractionSession::bind_external_submission` for an external source and take its
move-only `ExternalGraphRequest` from the returned `BoundInteractionSubmission`. Standalone
`bind_submission` refuses that source and returns the original unbound submission; external
binding likewise refuses a standalone writer. Both paths use the original ticket, binding
checks, cancellation rules and drop lease.

Inspect `GraphMutationIntent` for a validated connection, movement or deletion. It contains
semantic data rather than an opaque `GraphCommand`. The standalone runtime lowers the same
normalized data through its existing command path. For creation from a wire, the complete
`NodeCreation` describes the proposed kind and ports; its proposed identities are not an
external allocator's result.

Dispatch once through the original domain. On acceptance, publish that operation's exact
post-command immutable facts and retain its original `RuntimePatch`. Consume the request with
`accept(patch, effect, connection)`; connection completion supplies the actual canonical edge,
opposite endpoint and optional created node. Validation checks source, predecessor, document
epoch, requested effects and canonical live identities. A Noop publication preserves authored
facts and live identities. Invalid evidence returns the original request and supplied receipt
through `ExternalGraphCompletionFailure::into_parts` for explicit repair.

For creation, `ExternalCreatedNodeIdentity` supplies the complete one-to-one mapping from
proposed ports to canonical ports. Derive this semantic correspondence from the original
domain result, including dynamically allocated keys. The selected target must match that
mapping; equal direction or port kind cannot identify one branch among several outputs.
Validation also checks full port coverage, fresh ownership, kind/version and placement.

Retiring an old owner observation occurs after the new source state and View fanout are
installed, outside the mutable state borrow. A destructor panic is propagated after the
existing notification drain; it cannot leave the new graph paired with an old basis or
partially advanced incarnation allocator.

Retain each operation's receipt before publishing subsequent observations. A delayed result A
can settle from its original receipt after B is current; settlement never republishes A.
For a refused operation, consume its original request with `reject`. Deliver the resulting
`InteractionSubmissionSettlementEvidence::External` to the original session and bound
submission. Wrong completion identity retains both authorities in `StillBound`. Reset retires
the old binding even when bytes and stable IDs are equal.

NotDispatched and OutcomeUnknown retain their existing distinct meanings. Dropping a taken
request does not establish refusal. Unknown external connection work cannot become successful
from coincidental proposed IDs or a later revision and offers no speculative retry. Definite
success adopts canonical identities but still waits for the original View's accepted geometry
and route publication. Closing a View does not reexecute or cancel a domain operation already
admitted by another owner.

### Native External Canvas Transport

Configure `OpenGpuiSceneHost::with_external_graph_handler` when the attached View reads an
external document. The handler selects external canvas binding; absent configuration retains
the standalone path and explicitly refuses an external source. Configuring external binding
on a standalone document likewise refuses the mismatched writer.

The original native command journal retains its sequence, capacity, prefix barriers and one
in-flight batch. An external operation occupies one slot. Native frame feedback must be
accepted before delivery. `FeedbackCollector::matches_receipt` checks the original materialized
frame; an unrelated empty command receipt cannot admit external delivery. The callback then
runs on the UI thread outside the Host borrow and
receives its move-only `ExternalGraphRequest` and `OpenGpuiExternalGraphCompletionPort`.

The callback can retain both in the application's existing command queue. Process that queue
through the original domain owner, publish the exact operation's facts and pass the matching
`ExternalGraphCompletion` to `port.complete(completion)`. No Window, App borrow or native resource
lease is required to complete the port. Its original foreground task wakes the originating Host
and settles that same journal slot and interaction ticket. Layout-only frames remain available
while the domain result is pending.

Pure external waiting stops interaction ticks immediately. Platform input-rate and presentation
policies remain independent: the pinned framework may retain a one-second VRR input tail.
That tail uses real monotonic time, while the test dispatcher's virtual clock controls timers.
Public captured-drag tests wait past the bounded platform tail before asserting whole-window
idle, and separately assert immediate Jellyflow tick retirement.

Completion failure preserves the port and supplied evidence in `into_parts()`. `RequestMismatch`
does not consume either request's result. `Busy` can be retried with the same evidence after
the temporary original journal borrow or close transaction ends. `Retired` means the original
native authority is gone; preserve the historical domain result and dispose of that UI port.
None of these errors authorize reexecuting an accepted domain command.

Undelivered work is definitely unexecuted by this transport. Once delivered, dropping the
port or panicking without an exact result is execution-unknown. Close never places external
requests in `ViewCloseRequest` or executes them as standalone commands. It recovers an exact
already-ready result before canceling the waiter; otherwise delivered work remains unknown.
Closing the originating View does not close the shared domain or another View.

Custom node property controls for an external domain should use that domain's own typed
commands and exact basis. The managed `GraphCommand` authoring API remains the standalone
writer path. Native intrinsic measurements remain per-View geometry, independent of the
domain's authored size, revision, history and persistence.

### Qualified External Request Consumer

The November 13, 2026 Windows/Rust 1.95.0 qualification passes the Runtime library and public
Source/interaction consumers 647/647, no skips, run
`66e1e4b8-89ff-4379-9c82-4b6e867683cd`. It includes 16 crate-external interaction tests,
canonical publication/ABA controls and panicking owner-observation retirement. Existing
Open-GPUI/egui adapter libraries and integrations pass 560/560, no skips, run
`ea4e72b4-910e-4cb0-a295-1b7a3ea90154`.

The independently compiled Nara Dialogue domain/graph/Session/file consumer passes 110/110,
run `644140b2-b3e8-4ed1-a57a-3506e9de829e`, using its original document, allocator, history
and persistence. Canonical allocations, dynamic port mapping, both reconnection directions,
creation during reconnection, delayed receipts, Noop, refusal and Save/Reopen are exercised.
All-target correctness Clippy, formatting, document checks and independent source review pass
within that scope. Nonblocking enum-size warnings remain. These are protocol/CPU/file results;
native asynchronous journal delivery, content-height adaptation and physical input remain
unqualified by this consumer. Complete publication still scans facts and rebuilds indices;
no incremental-cost or frame-time improvement is claimed.

### Qualified Native External Transport

The subsequent November 13, 2026 Windows/Rust 1.95.0 qualification passes the Runtime/public
Source cohort 647/647 (`7f556dd4-92ee-4873-a0c0-0dd3307f5ec1`) and the complete affected
Open-GPUI/egui adapter library/integration cohort 583/583, no skips, across 24 binaries
(`1fa23580-f44e-4844-8e9d-bfba1781460c`). The latter includes 14 external journal controls
and nine crate-external TestApp/Visual consumers.

The public consumer uses actual keyboard and captured pointer events, native layout feedback,
delayed publication/ACK, independent Views, wrong-result repair, provider drop, close and
synchronous domain acceptance/refusal followed by source retirement. It preserves the original
semantic interaction, journal and receipt. Separate journal and Host reviews closed concrete
frame-association, panic-custody, retirement and scheduling findings; the journal's three initial
review regressions were observed failing before correction.

These results qualify the native adapter's framework protocol. They do not by themselves
qualify a new desktop/GPU external-domain editor, physical input, external intrinsic sizing,
complete multiline/popup authoring or numeric performance budgets. Nara's complete native
Dialogue product remains a separate consumer.

The independently locked Nara Session/file consumer also passes 110/110, run
`43bd8276-35b4-4471-84cb-e9da6c13abb4`. After rebuilding its release example, the existing
Scene, captured graph gestures and standalone Jellyflow/two-View native controls pass 3/3 on
DX12 (`92159a0c-c34f-4fc6-9ad0-09d50f9d9957`) and 3/3 on Vulkan
(`8d7e0068-a1c1-40e9-bc0e-5ab8c5c240b4`), with three unselected tests per run. These retain
their original engine-renderer and ordinary-writer scope; they do not establish an external
Dialogue native workflow.

The final completion-failure representation boxes only its retained repair payload. Its
affected journal/public cohort passes 54/54 (`0d9c4332-876a-403c-97f5-9ee9de0ea5d3`);
all-target/all-feature correctness Clippy and workspace formatting pass. Existing Runtime
enum-size warnings remain; the new adapter's oversized-error warning is resolved.
The independent Nara consumer's all-target correctness Clippy and formatting also pass, with
existing project/style warnings.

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

Content-derived size measurements are observations, not same-frame mutations. After stable
native 1:1 samples, stage a mount/content/environment-bound layout target for a later frame.
Publish its actual unscaled size with `NodeLayoutBuilder::with_canonical_size`, alongside the
complete root and all real ports. Only original accepted feedback satisfies that target.
Canonical size and displayed canvas bounds may differ under pinned semantic detail; never
recover one by dividing the other by zoom.

Both standalone and external Views follow this path. Measurements do not issue graph commands,
consume journal slots, advance source revisions or alter Undo/Redo. Explicit authored resize
continues through the original writer and resets obsolete canonical metadata. Old stored graph
sizes cannot be classified as automatic or authored and remain unchanged.

`GeometrySnapshot::retained_node` exposes accepted metadata for offscreen layout seeds and Fit.
It does not grant stale geometry hit, port or routing authority. A layout run may consume these
resolved canonical sizes through `LayoutContext::with_node_sizes` and submit only its authored
position changes. Separate Views can resolve different sizes for the same source.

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

Keep the identified ancestry of a retained native component stable when switching graph
detail/overview layout. The framework may key widget state by its complete element path;
retaining the native entity alone does not preserve that state. Render one occurrence of the
component and change its surface bounds inside the same node and measurement ancestry.

An open node Overlay lease restricts new graph interaction through the original interaction
owner's accepted scene admission. It does not cover native controls with a full-canvas hit
blocker. Existing pointer capture keeps its Move/Release/Cancel path. Focus-only pinned native
surfaces retain local occlusion without claiming global modal input. Application-owned overlay
bodies can still use `overlay_boundary().wrap` or `wrap_focus_domain`; they retain their original
native routing, focus and dismissal behavior.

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

## View-Local Intrinsic Geometry Qualification

The November 13, 2026 Windows/Rust 1.95.0 successor accepts canonical size with the original
complete layout. Automatic Open-GPUI sizing no longer submits standalone geometry commands.
The same native path serves immutable external documents and ordinary standalone runtimes.
Explicit authored resize, original graph identities, history and graph-file formats remain
with their existing owner.

| Scope | Actual result |
|---|---|
| Runtime and optional layout libraries/public consumers | Release 715/715, no skips; run `cb61ac9f-2f0e-4c3b-9063-f475f2ac18ca`. |
| Open-GPUI and egui libraries/integrations | Release 585/585, no skips; run `92480ab5-b7ed-4544-acb0-b0037a089a8b`. |

The adapter cohort includes the public dual-View external-document workflow in
`tests/canonical_node_geometry.rs`: native Entity growth/shrink, non-unit zoom and origins,
complete real ports/routes, eviction/remount, retained offscreen Fit, authored width replacement,
incomplete-port refusal and recovery. Each View accepts its own canonical sizes while the
original source and revision remain unchanged. The Runtime/layout consumer additionally
executes registered layout with one View's dimensions, commits positions only, then exercises
Undo/Redo and canonical Save/Reopen.

Independent review corrected hidden-target retirement, bounded sampling/publication recovery
and observer-panic custody. A paused layout releases its protection without fabricating accepted
geometry. Hidden nodes may keep a valid native mount without a sizing actor; ordinary layout
invalidation still belongs to the original View. Fresh accepted feedback, not a selected target
or a matching value alone, satisfies sizing.

These are headless protocol and native-component framework tests. They do not establish physical
input, desktop GPU execution, foreign platforms, numeric performance budgets, a complete
domain editor or automatic parent-group expansion.

### Native Workflow Sample Gaps

At the intrinsic geometry checkpoint, the separately locked native product sample passed
22/25 across `native_workflow_host` and
`native_model_options`, run `a03ede78-f08a-493c-9478-a8dc848c63e8`. Its real LLM conflict
growth/shrink, Condition branch growth/deletion, measured Fit, source/history and model-provider
controls passed. Three assertions still failed:

- An open model Select crossing semantic zoom reports `DuplicateLayer` in the pinned Select
  overlay registration.
- After culling/restoration, a model Select trigger does not complete the expected popup close.
- At zoom `0.5`, the native press 0.5 px inside the published port hit boundary fails to acquire
  the exact port.

These failures precede the canonical-size successor. A detached checkout of exact parent
`3a430b906d8b902bee6a682c436dcdede1de7cd5` first reproduced eight failures in 23 tests, run
`74448a19-dc39-45fe-ab9d-96d43e2fd622`. Repairing only its stale Model/Field automation selectors
reaches 20/23 with the same three failures, run `38577a28-759f-46ea-986c-2823064f51a1`.
The current selector helpers match the fixed framework's scoped `NamedChild` identifiers;
they do not alter controlled Select behavior. A supported framework observation/selector API
would remove this private encoding dependency.

The repair retains all three original assertions. The qualification below supersedes this
failed checkpoint without changing its historical result.

## Workflow Presentation And Native Admission

The November 13 repair keeps detail and pinned native components beneath the same identified
node, measurement root and `native-surface` slot. It removes the full-canvas `BlockMouse`
underlay that prevented the original Select trigger from receiving its own close press.
New graph gestures, activation, focus and viewport input instead consult the original
interaction owner's accepted modal admission. Native controls retain both Capture and Bubble;
an existing graph capture still settles normally.

Exact diagnostic execution, run `ee950a75-0e78-4997-911b-dc4e695c0467`, separates the causes:
stable ancestry removes `DuplicateLayer`, but the blocked trigger still emits no close intent.
For the port, the inside point reaches the original native target with a live mount; capture
refuses with `WindowInactive`. The fixture now activates its real test window before asserting
capture. Port extents, coordinates and connection admission are unchanged. Temporary event
and branch traces are removed.

The three selected original failures pass 3/3, run
`7c968dde-6a01-4d41-94f5-05ccc4ecdddc`. The complete Workflow/model-provider product passes
25/25, no skips, run `1af8da8b-7478-45cb-966b-07d42f86e7c6`. These are native-component
TestApp/Visual executions, not physical desktop input or GPU evidence.

The final formatted source repeats that complete product gate at 25/25, no skips, run
`e13b4846-cb56-426a-bc41-02462f4b9ab8`. Adapter all-target/all-feature correctness Clippy and
root/independent-product format checks pass. Existing Runtime warnings remain. All four scoped
implementation/review agents are closed.

The focused admission, native boundary and capture owner cohort passes 24/24, 425 unselected,
run `780824ee-d0ec-40f0-9132-f7e741a7fa9e`. The complete Open-GPUI/egui adapter library and
integration cohort passes 588/588, no skips, run `6d396f0c-5567-454a-ac62-0bf55e130bba`.
New controls prove native Capture/Bubble under an Overlay lease, refusal and later recovery
of graph input, and exact keyed state plus live pan/capture under Focus-only semantic pinning.
Existing public overlay/capture/retirement controls remain intact. Independent production
review finds no concrete new P1/P2. This unit reuses the original accepted callback fence;
it adds no new refused/deferred candidate execution evidence.

The rebuilt independent Nara standalone Jellyflow/two-View consumer passes its actual
native trajectory on DX12, run `bab01c7f-83c8-4d1e-a290-9f4492b43cb4`, and Vulkan, run
`0781da95-b006-404a-82b7-7e8becb81f0c`: 1/1 each, six unselected tests per run. That trajectory
retains actual pixels, a local control, captured node movement with one history entry, Undo,
independent navigation and retirement through Nara's original renderer. It does not establish
the external-domain Dialogue editor, physical IME or numeric performance budgets.
