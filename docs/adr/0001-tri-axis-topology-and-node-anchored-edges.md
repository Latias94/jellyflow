# ADR-0001: Tri-Axis Topology, Node-Anchored Edges, and Dual-Layer Fold/Focus

- **Status**: Accepted
- **Date**: 2026-12-07

## Context & Decision Drivers
- Mandatory `PortId`-only edges (`Edge { from: PortId, to: PortId }`) force mindmap, whiteboard, and note-taking hosts to fabricate synthetic ports and mutate `Port::side` whenever layout flips branches left/right or cards move past each other.
- Spatial containment via `Node::group: bool` + center-in-rect + `z_index > container.z_index` breaks nested frames at equal `z_index`, accidentally captures unrelated cards passing over a frame, and cannot auto-expand containers.
- Mixing all visible edges into a single adjacency map sorted by random UUIDv4 `NodeId` breaks deterministic mindmap sibling order and allows cross-reference links (`A -> C` alongside `A -> B -> C`) to corrupt tree topology.
- Spatial study and mindmap apps require a card to belong to an ordered mindmap branch while simultaneously residing inside a canvas group/frame and carrying arbitrary cross-reference links.
- Folding a 100-node branch or focusing a chapter subtree must not mutate document `hidden` flags or pollute Undo history, and cross-links targeting folded descendants must remain legible.

## Decision Outcome
1. **Tri-Axis Orthogonal Topology**:
   - **Ordered Branch Hierarchy**: `Node` / `NodeFacts` exposes optional `branch_parent: Option<NodeId>`, `sibling_order: i64` (tie-broken deterministically), and `branch_side: BranchSide` (`Auto | Left | Right`).
   - **Canvas Container Membership**: `Node` / `NodeFacts` exposes optional `container: Option<NodeId>`, `extent: NodeExtent` (`Unbounded | Container | Rect(CanvasRect)`), and `expand_container: bool`, plus `is_container: bool`. Container nesting resolves recursively with cycle protection and automatic z-order elevation (`child_z = max(child_z, container_z + 1)`).
   - **Node-Anchored Edges with Optional Handles**: `Edge` / `EdgeFacts` anchors directly on `source: NodeId` and `target: NodeId`, paired with `source_anchor: EdgeAnchor`, `target_anchor: EdgeAnchor`, and `kind: EdgeKind` (`Flow | Structural | Reference`).
     - `EdgeAnchor::Port(PortId)`: Typed handles with `PortDirection`, `PortCapacity`, and custom validators (Shader Graph / Workflow).
     - `EdgeAnchor::NodeSide { side: HandlePosition, ratio: f32 }`: Fixed perimeter attachment on a node border.
     - `EdgeAnchor::Floating(FloatingAnchor)`: Dynamic anchor (`NearestSide | RectIntersection | HorizontalAuto | VerticalAuto`) recomputed cleanly from live node rects.
   - `GraphSource` keeps port lookup methods optional with default empty implementations so zero-port domains need no synthetic ports.
2. **Dual-Layer Collapse/Fold and View-Scoped Focus/Hoist**:
   - `Node::collapsed: bool` persists the document's default folded state; `CanvasView` maintains per-view `fold_overrides: HashMap<NodeId, bool>` and `focus_root: Option<NodeId>` so multiple views over one `GraphSource` can independently fold or hoist subtrees without mutating the document or Undo stack.
   - `CanvasView` derives effective node visibility, `collapsed_descendant_count(node)` for `+N` badges, and **collapsed proxy edge routing**: when an edge connects a visible node to a descendant hidden by a folded ancestor, the view routes the hidden endpoint to the nearest visible folded ancestor and marks the painted edge as `proxied: true`.
3. **Parallel Edge Separation & Bidirectional Markers**:
   - Routing groups co-incident visible edges between the same unordered node pair and computes deterministic lateral/curvature separation offsets so bidirectional links never overlap identically.
   - Edge specs support both `source_marker` and `target_marker` semantics as well as optional intermediate `waypoints: Vec<CanvasPoint>` for curved or orthogonal detours.

## Consequences & Trade-offs
- **Gains**: Cleanly supports Shader/Workflow port graphs, floating spatial whiteboards, and hybrid mindmap+frame+cross-link study notebooks in one coherent model without workarounds.
- **Costs**: Breaking change to `Edge`, `Node`, `GraphSource`, and `GraphChange` from v0.6; requires updating core tests and serializers.

## Considered Options
- **Tri-axis topology + node-anchored edges (Chosen)**: Directly models real mindmap + container + cross-link workflows without forcing synthetic ports or conflating branch ownership with spatial frames.
- **Single `xyflow`-style `parentId` only**: Rejected because a single parent pointer cannot represent a card belonging to both a mindmap branch and a canvas frame simultaneously.
- **Keep mandatory `PortId` with auto-generated hidden ports**: Rejected because hidden ports leak into serialization, undo deltas, node merging, and controlled `GraphSource` implementations.
