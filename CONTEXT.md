# Jellyflow Project Context

Last updated: 2026-11-13

This file is the high-signal navigation context for agents working in this repository. Shipped code
and executable tests define current behavior. The adapter-authoring guide records the current
ownership boundary; plans and research are historical implementation evidence.

## Product Intent

Jellyflow is a headless Rust node/flow graph engine extracted from Fret. It owns portable graph
documents, version-checked commands, graph policies, persistence, and renderer-neutral protocol
contracts.
Framework adapters own native node component trees, input, focus, layout, and measurement.

The reference product is `repo-ref/xyflow`. Jellyflow should preserve XyFlow-like editor behavior
at the headless boundary without copying its DOM, React, or renderer architecture. The active target
is native Dify- and Shader Graph-class node authoring: portable graph facts and an owned view protocol,
with Open GPUI as the first native host and other frameworks supported through independent adapters.

## Crate Boundaries

- `jellyflow-core` owns stable IDs, the canonical in-memory graph model, validation, type
  descriptors, interaction-policy value types, and mutation footprints. It has no raw Serde graph
  representation or public operation journal.
- `jellyflow-runtime` exposes an authoritative `GraphRuntime` and an immutable
  `ExternalGraphDocument` source, both feeding independent `ViewSession`s. The standalone runtime
  owns opaque-version graph commands, the private reversible mutation/history kernel and
  persistence. External authored content, history and codecs remain with the supplying domain.
  Sessions own transform, selection, geometry, routing, culling, and frame/feedback state.
- `jellyflow-open-gpui` is the first real native adapter. It may depend on Open GPUI and owns the
  retained registry, component lifecycle, measurement bridge, and input arbitration.
- `jellyflow-egui` is the second native adapter and an independent immediate-mode witness. Future
  adapters consume the same owned protocol but keep their framework types and widget lifecycles
  local.

`jellyflow-core`, `jellyflow-layout`, and `jellyflow-runtime` must stay free of UI framework,
windowing, focus, IME, popup, and platform dependencies. Use dependency smoke checks when changing
manifests or public boundaries.

## Current Architecture

The active architecture keeps graph semantics in direct core/runtime dependencies and native UI in
independent adapters. Its contracts live in public types, runtime owner tests, adapter-local native
tests, and migration tests. Real-window evidence belongs to the dedicated
`open-gpui-real-window-smoke` binary, which is excluded from ordinary product builds. CI runs one
Shader process and one Workflow process. Each process only proves that the production native window
can reach a valid first scene; deterministic adapter tests own interaction semantics and visual
geometry.

## Runtime Interaction Strategy

Adapters consume an owned render frame, render ordinary framework-native components, collect
complete node and real-port geometry after layout, append version-checked commands and layouts to the
frame's ordered feedback log, then submit it once. They must not expose framework widgets through
the headless crates or recreate a cross-framework UI DSL.

- Use `GraphRuntime` for authoritative graph snapshots, version-checked commands, history, and fan-out.
- Use `ExternalGraphFacts` / `ExternalGraphDocument` when another domain owns mutations and
  persistence. Publish complete immutable facts with incarnation observations, retain one
  immutable owner basis with those facts and reset on domain replacement. Renderer-neutral
  interactions bind typed external requests and settle from exact original publication receipts,
  adopting the domain's canonical identities. The Open-GPUI canvas can deliver those requests
  through an explicit application handler and its existing journal. Managed `GraphCommand`
  mutations remain standalone operations. Automatic intrinsic measurement uses View-local
  complete layout publication for either source kind; it does not write graph sizes.
- Attach one `ViewSession` per native canvas; transform, selection, geometry, routing, and frame
  admission remain view-local.
- Use `GraphCommand::set_node_geometry` for atomic multi-node drag, resize, and layout commits.
- Carry actual unscaled canonical size with complete node/real-port layout feedback. Retained
  canonical metadata may seed remount/layout and Fit while stale geometry remains unavailable
  to hit testing and routing. Explicit authored resize invalidates the old size seed.
- Supply accepted canonical sizes to `jellyflow-layout::LayoutContext::with_node_sizes` for
  one layout run. Commit returned positions through the original graph/domain owner; layout
  inputs and native measurements are not persistent size edits.
- Use `ViewSession::evaluate_connection`, `port_connection_facts`, and
  `create_from_wire_candidates` for authoritative connection UI decisions.
- Use `FrameRequest`, `FeedbackCollector`, and complete real-port `NodeLayout` reports for native
  frame and measurement integration. `FeedbackSubmissionFailure::into_parts` returns the
  original cause and, only before admission, the original move-only feedback. Recovering a
  packet does not refresh its token or permit replay after admission.
- Use `runtime::geometry` for handle endpoints, edge paths, and numeric hit testing.
- Use `GraphRuntimePolicy` for authoritative connection, deletion, and reconnection fallbacks.
  Raw framework input, focus, pointer capture, gesture recognition, and hit-target mechanics stay in
  each adapter. Normalized selection and drag decisions and their state transitions stay in the
  runtime interaction session.

## Testing And Validation

The [intrinsic geometry qualification](docs/guides/native-adapter-authoring.md#view-local-intrinsic-geometry-qualification)
records the library/public consumer results. The subsequent
[Workflow repair](docs/guides/native-adapter-authoring.md#workflow-presentation-and-native-admission)
closes the three reproduced sample failures with stable native ancestry, accepted graph modal
admission and an activated pointer-capture fixture. The complete product cohort passes 25/25.
The guide distinguishes framework-native component tests from Nara's actual GPU consumer and
the still-open complete external-domain Dialogue editor.

Prefer the smallest meaningful gate for local edits, and record fresh evidence before closing a
workstream.

Common gates:

```text
cargo fmt --all --check
cargo nextest run --workspace --locked --cargo-quiet
cargo test --workspace --doc --locked
cargo clippy --workspace --all-targets --locked -- -D warnings
python3 tools/check_no_fret_dependencies.py
python3 -m unittest discover -s tools/tests -p "test_*.py"
git diff --check
```

Adapter-facing gates:

```text
cargo fmt --manifest-path examples/canvas-jellyflow/Cargo.toml --all -- --check
cargo nextest run --manifest-path examples/canvas-jellyflow/Cargo.toml \
  --workspace --all-features --locked --no-fail-fast
cargo test --manifest-path examples/canvas-jellyflow/Cargo.toml \
  --workspace --all-features --doc --locked
cargo clippy --manifest-path examples/canvas-jellyflow/Cargo.toml \
  --workspace --all-targets --all-features --locked -- -D warnings
cargo build --manifest-path examples/canvas-jellyflow/Cargo.toml \
  -p open-gpui-canvas-jellyflow --bin open-gpui-real-window-smoke \
  --locked --features real-window-smoke
examples/canvas-jellyflow/target/debug/open-gpui-real-window-smoke
examples/canvas-jellyflow/target/debug/open-gpui-real-window-smoke --workflow
```

Do not add `wgpu`, egui, Fret, screenshot, or pixel dependencies to `jellyflow-core` or
`jellyflow-runtime` to prove headless behavior.

## Refactor Guardrails

Preserve only contracts exercised by current tests or required by the active Product Contract. The
refactor is allowed to break public Rust APIs and delete former UI DSL surfaces, but graph-document
migration must be explicit, lossless where supported, and rejection-based where not.

`GraphFile` writes envelope V2. Released Jellyflow 0.3 V1 documents are an intentional
incompatibility boundary and fail with structured `UnsupportedEnvelopeVersion` before payload
decoding; no lossy focusability migration is supported.

Do not add broad re-export layers merely to preserve stale APIs. Keep renderer/platform work outside
headless crates and prove boundaries through protocol, persistence, direct external consumers, and
native adapter tests.
