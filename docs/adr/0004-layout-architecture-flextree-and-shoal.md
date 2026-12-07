# ADR-0004: Hybrid Layout Architecture — Native O(N) FlexTree Mindmap + Shoal Primary Engine

- **Status**: Accepted
- **Date**: 2026-12-07

## Context & Decision Drivers
- `jellyflow-layout::tidy_tree` previously used global `max_width`/`max_height` uniform strides, inflating compact 36px keyword nodes whenever one 420px excerpt card existed in the tree, sorted siblings by random UUIDv4, treated cross-reference links as tree edges, and shifted local scopes back to the canvas origin via `NormalizeToMargin`.
- Spatial study canvases mix multiple auto-laid-out mindmap islands, freeform cards, nested frames, and cross-reference links on one infinite canvas; editing text inside a card must trigger anchor-stable incremental reflow of only the affected subtree while keeping the edited card stationary on screen.
- Benchmarking sibling `merman` layout crates established:
  - `merman-layout-shoal` is MIT/Apache-2.0, zero external dependencies, `#![forbid(unsafe_code)]`, arena/scratch-reusable, cancellable via `WorkControl`, outperforms Dagre and ELK in speed and heap footprint, and includes `card_grid`, compound groups, swimlanes, `bus_routing`, and `ortho::route_spans` obstacle-avoiding orthogonal routing for pre-placed diagrams.
  - `dugong` (MIT/Apache-2.0) uses `String`-keyed graph maps with higher allocation overhead; `manatee` (MIT/Apache-2.0) provides COSE/fCoSE force-directed clustering suited to knowledge graphs rather than deterministic mindmap trees.
  - `merman-elk-layered` is `EPL-2.0` (weak copyleft, incompatible with MIT/Apache-2.0 default dependency trees) and its `mrtree` uses uniform per-depth `level_height` rather than non-layered variable-size contours.

## Decision Outcome
1. **Native O(N) Non-Layered Variable-Size `FlexTree` / Mindmap Engine (Default, Zero Extra Deps)**:
   - Implement a linear-time non-layered tidy tree (van der Ploeg / FlexTree contour algorithm) directly in `jellyflow-layout` using dense `u32` indexing, reusable scratch buffers, and `WorkControl` budgets.
   - Consume the tri-axis ordered branch hierarchy (`branch_parent`, `sibling_order`, `branch_side`), explicitly ignoring `EdgeKind::Reference` cross-links.
   - Support `MindMapMode::{Right, Left, Bilateral, TopDown, BottomUp, IndentOutline}`, hybrid multi-island scoping, nested container auto-fit bounds, and **anchor-stable incremental subtree reflow** (`anchor_node` preserves its exact canvas coordinate while siblings shift smoothly).
2. **`merman-layout-shoal` as Primary Compound DAG, Grid & Obstacle-Routing Backend**:
   - Adopt `merman-layout-shoal` (MIT OR Apache-2.0, 0 deps) for `Dag` (layered + compound containers + swimlanes), `CardGrid`, and optional obstacle-avoiding edge routing (`ortho::route_spans`) on freeform/mindmap cross-links.
3. **Opt-In Optional Backends & Strict License Boundary**:
   - Keep `dugong` (Dagre compatibility) and `manatee` (COSE/fCoSE force-directed clustering) strictly opt-in behind Cargo features (`dagre`, `force`).
   - Exclude EPL-2.0 crates (`merman-elk-layered`) from `jellyflow-layout` default and workspace dependencies.

## Consequences & Trade-offs
- **Gains**: Compact variable-height mindmaps with zero jump during live editing, ultra-fast zero-dep compound DAGs and obstacle-avoiding cross-links via `shoal`, clean MIT/Apache-2.0 licensing, and full WASM support.
- **Costs**: Native FlexTree requires thorough geometric property testing (zero overlaps, sibling-order preservation, anchor stability across asymmetric heights).

## Considered Options
- **Native `FlexTree` + `shoal` primary + opt-in `dugong`/`manatee` (Chosen)**: Covers interactive mindmaps, compound workflows, grids, obstacle routing, and force clusters under MIT/Apache-2.0 with minimal dependency closure.
- **Use `merman-elk-layered::mrtree` for mindmaps**: Rejected due to EPL-2.0 licensing and layered `level_height` whitespace blow-up on variable-height cards.
- **Use `manatee` COSE-Bilkent for mindmaps**: Rejected because force-directed layouts wobble on edits and violate deterministic sibling ordering expected in mindmap notebooks.
