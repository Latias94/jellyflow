# Jellyflow architecture

Start with the [system overview](../ARCHITECTURE.md) for document ownership, the zero-allocation two-phase frame loop, and shared render primitives ([v0.18 overview](../ARCHITECTURE.md#zero-alloc-frame-pipeline-render-primitives-and-tactile-craft-in-v018)). The [frame cost, motion and collaboration guide](../ARCHITECTURE.md#frame-cost-motion-and-collaboration) follows a delta through routing, motion, guarded history, and adapter paint.

[ADR-0009](adr/0009-v018-zero-alloc-render-primitives-and-tactile-craft.md) documents the v0.18 zero-allocation pipeline, render primitives, projected views, and tactile craft contracts (building on [ADR-0008](adr/0008-v017-production-host-seams.md) and [ADR-0007](adr/0007-v016-motion-perf-readability-remote-sync.md)). See the [host recipes](best-practices.md#v018-host-recipes) for integration and the [agent guide](../AGENTS.md) for verification gates.
