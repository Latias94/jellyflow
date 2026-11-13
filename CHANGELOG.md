# Changelog

All notable changes to this project will be documented in this file.

The format is based on *Keep a Changelog*, and this project adheres to *Semantic Versioning*.

## [Unreleased]

### Breaking Changes

- Automatic Open-GPUI `ContentHeight` and `Content` measurements no longer write `Node.size`
  or advance graph history/revision. Observe each View's accepted `canonical_size()` instead.
  Explicit authored resize remains undoable and persistent; stored graph sizes are preserved.
- Rename layout Context `measured_node_sizes` / `with_measured_node_sizes` to
  `node_sizes` / `with_node_sizes`. Resolved canonical sizes precede authored sizes and raw
  request hints. Context deserialization rejects the obsolete field; graph and View-seed
  formats are unchanged.
- Exhaustive matches on `InteractionSubmissionSettlementEvidence` must handle `External`.
  Choose `bind_external_submission` for an external document; standalone `bind_submission`
  explicitly refuses the wrong writer while returning the original submission.
- Pin the retained adapter and native product example to maintained Open-GPUI Git revision
  `f75c10b2a9bf7b4dcb2c8c2aa446203997601369`. Applications must use that same framework source;
  the earlier registry `0.2.0` API is not interchangeable with the maintained packages.
- Capture native pointer activity with a stable `PointerCaptureHandle` and explicit button.
  Bind replacement elements with `track_pointer_capture`; capture leases no longer expose or
  rebind transient hitboxes.
- `ViewSession::submit_feedback` now returns `FeedbackSubmissionFailure`. Use `error()` for
  the original `FeedbackSubmissionError`, or `into_parts()` for that cause and ownership of
  feedback refused before admission. After admission, no replayable packet is returned.

### Added

- Complete node layouts may retain an actual unscaled canonical size independently of displayed
  bounds. Each View owns that metadata with its original geometry; incomplete/stale layouts
  cannot publish it as current hit or routing authority.
- Open-GPUI canvas hosts can deliver external-document requests through an application handler.
  The original journal retains ordering and exact completion while the domain owns mutation,
  allocation and history. Completion ports preserve mismatched evidence, classify delivered
  work without a result as unknown and never replay it during close.
- Typed external canvas requests retain the original interaction, graph snapshot and optional
  immutable owner basis. Exact original publication receipts settle accepted work, including
  canonical node/port/edge adoption, without another document writer or history. Invalid
  evidence retains the request for repair; unknown delivered work cannot be inferred successful
  from a later observation or automatically retried.
- `ExternalGraphFacts` and `ExternalGraphDocument` publish an external domain's immutable graph
  and complete live-incarnation observations to ordinary independent Views, without creating
  another writable runtime or history. Version-checked publication preserves unchanged native
  keys; explicit reset retires every prior identity.
- `FrameFeedback::split_commands` moves commands out while retaining the original frame token
  and layout order, including a layout-only retry after unsupported external command refusal.

### Changed

- Match native sample option observations to the maintained Select's scoped Listbox identifiers.
- Keep native component ancestry stable across graph detail/overview transitions. Open node
  overlays now restrict new graph interactions through accepted scene admission instead of a
  full-canvas hit blocker; native triggers and controls retain their normal event routing.
  Focus-only pinned surfaces remain local interaction boundaries.
- Separate private graph facts, indices and query implementation from command history and
  mutation hooks. Views now read either the standalone runtime or an external immutable source.
  Native external journal/managed-mutation transport and automatic content-height adaptation
  remain separate from the renderer-neutral request interface.
- Publish node, port and content measurements only through the original accepted-frame callbacks
  before submitting the complete view feedback. Targeted input and explicit wheel intent retain
  framework ownership of event routing, focus and pointer capture.

## [0.4.0] - 2026-08-08

### Breaking Changes

- Replaced the single-view `NodeGraphStore` and portable node UI descriptor stack with an
  authoritative `GraphRuntime`, independently revocable `ViewSession`s, owned render frames,
  one-shot ordered feedback, and expected-version graph commands.
- Reduced node catalogs to semantic kind, creation, migration, and real-port facts. Product search,
  labels, layout hints, and renderer mapping now belong to their owning product and native adapter.
  Native controls, focus, IME, menus, popovers, scrolling, accessibility, themes, and local
  component state belong to each UI framework and application.
- Removed raw Open GPUI authoring enqueue/ticket access. Node components now dispatch through
  `OpenGpuiManagedMutation`, which owns native admission and settlement while product code keeps
  command construction, satisfaction predicates, and explicit retry decisions.
- Removed the legacy UI DSL, projection and authoring facades, the shaped-data proof crate, the old
  headless adapter template, duplicate product galleries, and superseded runtime and egui examples.
- Replaced the version-suffixed graph-file API with the unversioned `GraphFile` facade and advanced the
  graph-file envelope to V2. Released Jellyflow 0.3 V1 files are intentionally rejected with
  `UnsupportedEnvelopeVersion` before payload decoding because removed focusability fields are not
  migrated or silently discarded.

### Added

- Added `jellyflow-open-gpui` as the product-tier retained native adapter with a sealed renderer
  registry, record-ordered scene host, selective bindings, native measurement, input arbitration,
  activity leases, accessibility identifiers, revision-aware drafts, and structured connection
  outcomes.
- Added multi-view graph fan-out, versioned editor-state seeds, exact graph-file dispatch and scratch
  migration, atomic save recovery, dynamic topology commands, typed connection queries, incremental
  geometry and routing, and bounded lifecycle instrumentation to `jellyflow-runtime`.
- Added the Open GPUI `canvas-jellyflow` product example with Dify-style workflow nodes, dynamic
  condition branches, Shader Graph and Blueprint nodes, occupied-input reconnect, create-from-wire
  search, and an application-owned native blackboard.
- Added an independent egui native adapter witness over the framework-free runtime protocol.
- Added deterministic scale, convergence, 256-entry eligible LRU, 64-instance protected overflow, and
  1,000-cycle framework-resource release gates.

### Changed

- Made Open GPUI and egui consume the same framework-free graph/view protocol while retaining their
  own component lifecycles and geometry values.
- Made dirty workflow and shader drafts externalizable into application-owned stores when protected
  capacity is exhausted; remount restores exact node identities without replaying pending submits.
- Updated CI, package validation, external consumer smoke, release ordering, and documentation for
  the five publishable crates and the nested Open GPUI product workspace.

## [0.3.0] - 2026-07-07

### Changed

- Changed the default marquee selection mode to select nodes that intersect the selection box while
  keeping strict full-containment selection available through `NodeGraphSelectionMode::Full`.
- Changed `Graph` collection accessors to return read-only `GraphElements` views instead of direct
  `BTreeMap` references, keeping public graph reads stable while leaving internal storage free to
  evolve.
- Changed `NodeGraphPatch` to expose committed data through `transaction()`, `footprint()`, and
  `into_parts()` accessors instead of public fields, keeping cached mutation footprints consistent
  with their transactions.
- Changed `DispatchOutcome` to expose its patch through `patch()` and `into_patch()` instead of a
  public field, keeping dispatch payloads on the same accessor-based invalidation contract.

### Added

- Added `GraphMutationFootprint` and transaction footprint helpers so hosts can derive invalidation,
  collaboration, and indexing boundaries from normal `GraphOp` / `GraphTransaction` values.
- Added layout dirty-scope helpers that derive `LayoutScope::Nodes` from a transaction or mutation
  footprint using the current graph snapshot.
- Added cached mutation footprints on runtime `NodeGraphPatch` / `DispatchOutcome` values so
  middleware, subscribers, and controlled integrations can consume touched ids directly.
- Added `NodeSchemaBuilder` and `PortDecl` builder helpers for renderer-neutral custom node
  catalogs, including renderer keys, default data, default size, categories, keywords, aliases, and
  declared ports.
- Added built-in layout metadata consistency coverage so preset builders, registry entries, engine
  metadata, family metadata, capabilities, and default options stay aligned.
- Added runtime layout-pipeline benchmark smoke coverage for footprint-derived dirty scopes.
- Added the `jellyflow-egui` immediate-mode adapter crate with a demo app, palette, toolbar,
  inspector, canvas rendering, and pointer input.
- Added `jellyflow-egui` canvas interactions for toolbar modes, handle-to-handle connections,
  selected-node resize handles, edge selection, pan mode, drag previews, and connection/resize
  feedback.
- Added `jellyflow-egui` keyboard nudging and cursor feedback for editor-grade canvas interactions.
- Added `jellyflow-egui` sample gallery and runnable workflow, mind-map, tree, and knowledge-board
  examples that demonstrate user-facing graph shapes on the same headless model.
- Added edge-owned domain data and renderer-neutral `EdgeViewDescriptor` metadata so branch labels,
  ERD cardinality, markers, renderer keys, and edge hit-target hints flow through graph
  transactions, diffing, undo/redo, XyFlow compatibility, and external smoke coverage.
- Added `PortViewDescriptor` metadata on schema `PortDecl` values for adapter-facing handle side,
  order, group, anchor, lane, slot, label, icon, and visibility hints.
- Added renderer-neutral `NodeSurfaceSlotDescriptor` metadata on node schemas for semantic slots
  such as headers, field rows, action rows, badges, previews, and nested regions.
- Added graph profile metadata for product-facing node field schemas, variable surfaces,
  validation hints, and connection-rule labels without introducing a workflow domain crate.
- Added `jellyflow-egui` automation-builder, ERD, and org-chart sample entrypoints, plus focused
  product fixtures for automation, ERD, mind-map, org-chart, and knowledge-board shapes.
- Added release, CI package-list, dependency-boundary, and external-consumer smoke coverage for
  `jellyflow-egui`.
- Added public-surface and external-consumer smoke coverage for read-only graph views, dispatch
  patch accessors, custom node schema builders, built-in layout presets, dirty-scope helpers, port
  view metadata, edge data/view metadata, and profile diagnostics.

## [0.2.0] - 2026-06-13

### Added

- Added the built-in `tidy_tree` layout engine and made `LayoutPresetBuilder::tree()` target it by
  default.
- Added Criterion benchmarks for built-in layout engines.
- Added `LayoutPresetBuilder` for workflow, tree, radial mind-map, and freeform mind-map layout
  request presets.

### Changed

- Consolidated repeated native layout projection and result-building helpers.

## [0.1.0] - 2026-06-12

Initial public release line for Jellyflow. This release establishes the headless graph engine,
adapter boundary, layout extension point, release documentation, and crates.io automation.

### Added

- Added the top-level `jellyflow` facade crate. It re-exports `jellyflow-core`,
  `jellyflow-layout`, and `jellyflow-runtime` under `core`, `layout`, and `runtime`, and provides a
  small prelude for common graph-store setup.
- Added release-facing README guidance modeled after a published Rust workspace: entry-point
  selection, install commands, quickstarts, adapter conformance, performance, quality gates, and
  workspace crate roles.
- Added release CI workflows for manual crates.io preflight checks, dependency-ordered publishing,
  and GitHub Release creation.
- Added external consumer smoke coverage for applications that depend on the top-level
  `jellyflow` facade crate.
- Added runtime benchmark smoke coverage for `rendering_query` and `schema_create_node`.

### Changed

- Updated crates.io publishing documentation for the four-crate release order:
  `jellyflow-core`, `jellyflow-layout`, `jellyflow-runtime`, then `jellyflow`.
- Expanded dependency-boundary checks so all publishable crates reject accidental `fret` or
  `fret-*` dependencies.
- Committed the workspace `Cargo.lock` and aligned CI/tooling with Rust `1.95`.
- Updated the headless adapter template to use the workspace MSRV.

### Fixed

- Fixed CI locked-check failures by committing the workspace lockfile and keeping the root
  `Cargo.lock` unignored.

[Unreleased]: https://github.com/Latias94/jellyflow/compare/v0.4.0...HEAD
[0.4.0]: https://github.com/Latias94/jellyflow/compare/v0.3.0...v0.4.0
[0.3.0]: https://github.com/Latias94/jellyflow/compare/v0.2.0...v0.3.0
[0.2.0]: https://github.com/Latias94/jellyflow/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/Latias94/jellyflow/releases/tag/v0.1.0
