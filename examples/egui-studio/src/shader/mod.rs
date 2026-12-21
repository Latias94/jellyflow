use std::collections::{BTreeSet, HashMap};

use egui::{
    Align2, Color32, ColorImage, Context, FontId, Key, Order, Rect, RichText, ScrollArea, Sense,
    Stroke, StrokeKind, TextEdit, TextureHandle, TextureOptions, Ui, Vec2, pos2, vec2,
};
use jellyflow::{
    ApplyOutcome, CanvasEvent, CanvasPoint, CanvasProfile, CanvasSize, CommitError,
    ConnectionEndpoint, DropCommitOutcome, DropIntent, DropRequest, Edge, EdgeAnchor, EdgeId,
    EdgeKind, EdgeMarkerKind, EdgeRoute, EditPhase, EditReconcile, EditSession, EmphasisMode,
    Graph, GraphChange, GraphPolicy, GraphSource, GraphStore, HandlePosition, HitTarget, Node,
    NodeEmphasis, NodeId, NodeLod, NodeSizing, Port, PortCapacity, PortDirection, PortId,
    RevealOptions, RevealZoomPolicy, ToolMode, ViewSize, ViewportTransition,
};
use jellyflow_egui::{
    CanvasTheme, EdgeHoverActionContext, EdgeStyle, EdgeStyleTarget, ExternalDragPayload,
    FlowCanvasCallbacks, FlowCanvasState, GridStyle, MiniMapNodeStyle, MiniMapNodeTarget,
    MiniMapPlacement, MiniMapStyle, NodeRenderContext, ScreenOverlay, SelectionOverlayContext,
};
use jellyflow_layout::{
    ContainerFitGeometry, ContainerFitOptions, LayoutAlgorithm, LayoutApplyOptions, LayoutGeometry,
    LayoutRequest, LayoutSpacing, ShoalOptions, fit_containers, layout,
};

mod eval;
mod model;
#[cfg(test)]
mod tests;
mod ui;
mod wgsl;
use eval::{evaluate_shader, sample_ramp_rgb};
use model::*;
type SemanticKey = (jellyflow::DocumentKey, u64, u64);
const SPHERE_SIZE: usize = 96;
// Fractional zoom rounds egui's card margins and font metrics to screen pixels.
const LAYOUT_EPSILON: f32 = 3.0;

fn validate_shader_connection(
    graph: &ShaderGraph,
    source: ConnectionEndpoint,
    target: ConnectionEndpoint,
    _kind: EdgeKind,
) -> Result<(), String> {
    let (EdgeAnchor::Port(sp), EdgeAnchor::Port(tp)) = (source.anchor, target.anchor) else {
        return Err("Shader links must connect typed ports".to_owned());
    };
    let (Some(src), Some(dst)) = (graph.ports.get(&sp), graph.ports.get(&tp)) else {
        return Err("Missing socket".to_owned());
    };
    if src.direction != PortDirection::Out || dst.direction != PortDirection::In {
        return Err("Connect output socket to input socket".to_owned());
    }
    if !PortType::can_connect(src.data.ty, dst.data.ty) {
        return Err(format!(
            "Incompatible port cast {} -> {}",
            src.data.ty.label(),
            dst.data.ty.label()
        ));
    }
    Ok(())
}

fn resolve_shader_splice(
    store: &ShaderStore,
    edge: EdgeId,
    node: NodeId,
) -> Option<(EdgeAnchor, EdgeAnchor)> {
    let graph = store.graph();
    let edge = graph.edges.get(&edge)?;
    let source = graph.ports.get(&edge.source_anchor.port_id()?)?.data.ty;
    let target = graph.ports.get(&edge.target_anchor.port_id()?)?.data.ty;
    let choose = |direction, compatible: &dyn Fn(PortType) -> bool| {
        graph
            .ports
            .values()
            .filter(|port| {
                port.node == node && port.direction == direction && compatible(port.data.ty)
            })
            .filter_map(|port| {
                let occupied = store.is_port_connected(port.id);
                (!occupied || port.capacity == PortCapacity::Multi).then_some((
                    occupied,
                    port.data.slot,
                    port.id,
                ))
            })
            .min()
            .map(|(_, _, id)| EdgeAnchor::Port(id))
    };
    Some((
        choose(PortDirection::In, &|ty| PortType::can_connect(source, ty))?,
        choose(PortDirection::Out, &|ty| PortType::can_connect(ty, target))?,
    ))
}

pub struct ShaderScene {
    pub store: ShaderStore,
    pub canvas: FlowCanvasState,
    pub animate_flow: bool,
    pub search_query: String,
    pub(crate) search_focus_requested: bool,
    pub status: String,
    pub color_ramp_node: NodeId,
    cached_rev: SemanticKey,
    search_key: Option<(SemanticKey, String)>,
    cached_wgsl: String,
    sphere_rgba: Vec<u8>,
    sphere_texture: Option<TextureHandle>,
    rename: Option<EditSession<String>>,
    context_menu: Option<crate::CanvasMenu>,
    settle_pass: u8,
    spawn_counter: u32,
}

impl ShaderScene {
    pub fn new() -> Self {
        let (store, color_ramp_node) = build_seed_shader_store();
        let appearance = crate::canvas_appearance()
            .with_theme(CanvasTheme::dark())
            .with_grid(GridStyle::Dots)
            .with_minimap(MiniMapPlacement::BottomRight)
            .with_minimap_style(MiniMapStyle::floating_dark())
            .with_minimap_size(vec2(160.0, 96.0));
        let mut profile = crate::canvas_profile(CanvasProfile::shader_graph());
        profile.scene.compact_zoom = Some(0.48);
        profile.scene.overview_zoom = Some(0.24);
        profile.scene.include_unmeasured_offscreen = true;
        let canvas = FlowCanvasState::new(profile)
            .with_context_menu(true)
            .with_appearance(appearance);
        let r = store.revisions();
        let rev = (store.document_key(), r.topology, r.content);
        let (sphere_rgba, cached_wgsl) = evaluate_shader(store.graph());
        Self {
            store,
            canvas,
            animate_flow: false,
            search_query: String::new(),
            search_focus_requested: false,
            status: "PBR Shader Graph — Drag typed sockets, Mute nodes to bypass live in sphere & WGSL, drop nodes onto wires to splice, Ctrl+RightDrag to Knife Cut.".to_owned(),
            color_ramp_node,
            cached_rev: rev,
            search_key: None,
            cached_wgsl,
            sphere_rgba,
            sphere_texture: None,
            rename: None,
            context_menu: None,
            settle_pass: 0,
            spawn_counter: 0,
        }
    }

    fn refresh_outputs(&mut self, ctx: &Context) -> bool {
        let r = self.store.revisions();
        let rev = (self.store.document_key(), r.topology, r.content);
        let changed = rev != self.cached_rev;
        if !changed && self.sphere_texture.is_some() {
            return false;
        }
        if changed {
            let (rgba, wgsl) = evaluate_shader(self.store.graph());
            self.sphere_rgba = rgba;
            self.cached_wgsl = wgsl;
            self.cached_rev = rev;
        }
        let image = ColorImage::from_rgba_unmultiplied([SPHERE_SIZE; 2], &self.sphere_rgba);
        match &mut self.sphere_texture {
            Some(tex) => tex.set(image, TextureOptions::LINEAR),
            None => {
                self.sphere_texture =
                    Some(ctx.load_texture("jellyflow-pbr-sphere", image, TextureOptions::LINEAR));
            }
        }
        changed
    }

    fn refresh_search(&mut self) {
        let q = self.search_query.trim().to_ascii_lowercase();
        let r = self.store.revisions();
        let key = (self.store.document_key(), r.topology, r.content);
        if self
            .search_key
            .as_ref()
            .is_some_and(|(k, old)| *k == key && *old == q)
        {
            return;
        }
        self.canvas.engine.sync(&self.store);
        self.search_key = Some((key, q.clone()));
        if q.is_empty() {
            self.canvas.set_emphasis_mode(EmphasisMode::None);
            return;
        }
        let mut matched = BTreeSet::new();
        for (&id, node) in &self.store.graph().nodes {
            if node.data.title.to_ascii_lowercase().contains(&q)
                || node.data.subtitle.to_ascii_lowercase().contains(&q)
            {
                matched.insert(id);
            }
        }
        self.canvas
            .set_emphasis_mode(EmphasisMode::custom_nodes(matched));
    }

    pub(crate) fn run_shoal_layout(&mut self, animate: bool) -> bool {
        let before = self.canvas.capture_layout_rect_snapshot(&self.store);
        let geometry = LayoutGeometry::from_view(&self.store, self.canvas.engine.view());
        let mut shoal = ShoalOptions::default();
        shoal.spacing = LayoutSpacing {
            nodesep: 28.0,
            ranksep: 56.0,
            edgesep: 18.0,
        };
        let request = LayoutRequest::new(LayoutAlgorithm::Shoal(shoal)).with_geometry(geometry);
        let Ok(result) = layout(&self.store, &request) else {
            return false;
        };
        let changes = result.into_changes(
            &self.store,
            &LayoutApplyOptions::fitted(&request.geometry, ContainerFitOptions::default()),
        );
        let has_meaningful_delta = changes.iter().any(|chg| match chg {
            GraphChange::MoveNodes(pairs) => pairs.iter().any(|&(id, pos)| {
                self.store.graph().nodes.get(&id).is_some_and(|n| {
                    (n.pos.x - pos.x).abs() > LAYOUT_EPSILON
                        || (n.pos.y - pos.y).abs() > LAYOUT_EPSILON
                })
            }),
            GraphChange::ResizeNode { node, sizing } => self
                .store
                .graph()
                .nodes
                .get(node)
                .is_some_and(|n| !sizing_close(n.sizing, *sizing)),
            _ => true,
        });
        if !has_meaningful_delta {
            if animate {
                self.status =
                    "Already aligned with Shoal DAG — drag nodes or click Scramble to preview auto-layout."
                        .to_owned();
            }
            return false;
        }

        let applied = matches!(
            self.canvas.engine.command(&mut self.store, changes),
            ApplyOutcome::Applied(_)
        );
        if applied && animate {
            self.canvas
                .animate_layout_from_rect_snapshot(&before, &self.store);
            let _ = self
                .canvas
                .fit_view(&self.store, 44.0, Some(ViewportTransition::millis(220)));
            self.status =
                "Packed shader DAG + comment frames with port-aware Shoal layout.".to_owned();
        }
        applied
    }

    pub(crate) fn scramble_nodes(&mut self) {
        let before = self.canvas.capture_layout_rect_snapshot(&self.store);
        let mut ids: Vec<NodeId> = self
            .store
            .graph()
            .nodes
            .values()
            .filter(|n| !n.is_container)
            .map(|n| n.id)
            .collect();
        ids.sort();
        let moves: Vec<(NodeId, CanvasPoint)> = ids
            .into_iter()
            .enumerate()
            .map(|(i, id)| {
                let k = (i as u32).wrapping_mul(2_654_435_761).wrapping_add(17);
                let col = (k % 4) as f32;
                let row = ((k >> 4) % 4) as f32;
                let jitter_x = ((k >> 8) % 70) as f32;
                let jitter_y = ((k >> 14) % 55) as f32;
                (
                    id,
                    CanvasPoint::new(60.0 + col * 240.0 + jitter_x, 70.0 + row * 155.0 + jitter_y),
                )
            })
            .collect();
        let geometry =
            ContainerFitGeometry::after_moves(&self.store, self.canvas.engine.view(), &moves);
        let fit = fit_containers(&self.store, &geometry, &ContainerFitOptions::default());
        let mut changes = vec![GraphChange::MoveNodes(moves)];
        changes.extend(fit);
        if matches!(
            self.canvas.engine.command(&mut self.store, changes),
            ApplyOutcome::Applied(_)
        ) {
            self.canvas
                .animate_layout_from_rect_snapshot(&before, &self.store);
            let _ = self
                .canvas
                .fit_view(&self.store, 44.0, Some(ViewportTransition::millis(220)));
            self.status =
                "Scrambled shader nodes — click Auto Layout (Shoal) to re-pack DAG & comment frames."
                    .to_owned();
        }
    }

    fn make_math_node(
        kind: ShaderKind,
        title: &str,
        pos: CanvasPoint,
        container: Option<NodeId>,
    ) -> (Node<ShaderNode>, [Port<ShaderPort>; 2]) {
        let mut node = Node::new(
            "shader",
            pos,
            ShaderNode {
                title: title.to_owned(),
                subtitle: "Math".to_owned(),
                kind,
                param_a: 1.5,
                param_b: 0.0,
            },
        )
        .with_sizing(NodeSizing::fixed_width(150.0));
        node.container = container;
        let nid = node.id;
        let in_port = Port::with_data(
            nid,
            "in",
            PortDirection::In,
            ShaderPort {
                label: "In".to_owned(),
                ty: PortType::Float,
                slot: 0,
            },
        );
        let out_port = Port::with_data(
            nid,
            "out",
            PortDirection::Out,
            ShaderPort {
                label: "Out".to_owned(),
                ty: PortType::Float,
                slot: 0,
            },
        );
        (node, [in_port, out_port])
    }

    fn spawn_math_node(&mut self, kind: ShaderKind, title: &str, position: Option<CanvasPoint>) {
        self.spawn_counter += 1;
        let pos = position.unwrap_or(CanvasPoint::new(
            420.0 + (self.spawn_counter % 4) as f32 * 30.0,
            260.0 + (self.spawn_counter % 3) as f32 * 24.0,
        ));
        let (node, ports) = Self::make_math_node(kind, title, pos, None);
        let nid = node.id;
        if self.store.add_node_with_ports(node, ports).is_ok() {
            self.canvas.select_node(&self.store, Some(nid));
            self.status =
                format!("Spawned {title} — drag it onto any f32 wire to splice atomically.");
        }
    }

    fn handle_drop(
        store: &mut ShaderStore,
        request: DropRequest,
        pointer: Option<CanvasPoint>,
    ) -> DropCommitOutcome {
        let intent = request.preview.intent;
        let mut batch = request.default_batch;
        let result = if let Some(payload) = request.external_payload_id {
            let (kind, title) = match payload.as_str() {
                "inv" => (ShaderKind::Invert, "One Minus"),
                "mul" => (ShaderKind::Multiply, "Multiply"),
                _ => return DropCommitOutcome::Unhandled,
            };
            let (at, container) = match intent {
                DropIntent::Canvas { pos } => (pos, None),
                DropIntent::SpliceEdge { canvas_pos, .. } => (canvas_pos, None),
                DropIntent::InsideContainer { container } => {
                    let Some(pos) = pointer else {
                        return DropCommitOutcome::Noop;
                    };
                    (pos, Some(container))
                }
                _ => return DropCommitOutcome::Unhandled,
            };
            let pos = at - CanvasPoint::new(75.0, 36.0);
            let (node, ports) = Self::make_math_node(kind, title, pos, container);
            store.try_transaction_receipt::<CommitError>(|tx| {
                if let DropIntent::SpliceEdge { edge, .. } = intent {
                    let [input, output] = ports.each_ref().map(|port| EdgeAnchor::Port(port.id));
                    tx.insert_node_onto_edge(edge, node, ports, input, output)?;
                } else {
                    tx.add_node_with_ports(node, ports)?;
                }
                Ok(())
            })
        } else {
            let DropIntent::SpliceEdge { edge, .. } = intent else {
                return DropCommitOutcome::Unhandled;
            };
            let [node] = request.drag_roots.as_slice() else {
                return DropCommitOutcome::Unhandled;
            };
            let Some((in_anchor, out_anchor)) = resolve_shader_splice(store, edge, *node) else {
                return DropCommitOutcome::Rejected(CommitError::Validation(
                    "No compatible ports available for this splice.".into(),
                ));
            };
            batch.changes.push(GraphChange::SpliceNodeOntoEdge {
                edge,
                node: *node,
                in_anchor,
                out_anchor,
                allow_replace_existing: false,
            });
            Ok(store.apply_change_batch(&batch))
        };
        match result {
            Ok(ApplyOutcome::Applied(receipt)) => DropCommitOutcome::Committed {
                receipt,
                semantic_completed: true,
            },
            Err(error) | Ok(ApplyOutcome::Rejected(error)) => DropCommitOutcome::Rejected(error),
            _ => DropCommitOutcome::Noop,
        }
    }

    fn insert_reroute_on_edge(&mut self, edge_id: EdgeId) {
        let Some(edge) = self.store.graph().edges.get(&edge_id).cloned() else {
            return;
        };
        let ty = match edge.source_anchor {
            EdgeAnchor::Port(pid) => self
                .store
                .graph()
                .ports
                .get(&pid)
                .map_or(PortType::Float, |p| p.data.ty),
            _ => PortType::Float,
        };
        let mid = self
            .canvas
            .engine
            .view()
            .edge_route(edge_id)
            .and_then(|r| r.path.sample(jellyflow::EdgePathAnchor::Center).ok())
            .map_or(CanvasPoint::new(300.0, 200.0), |s| s.point);
        let node = Node::new(
            "reroute",
            CanvasPoint::new(mid.x - 9.0, mid.y - 9.0),
            ShaderNode {
                title: "Reroute".to_owned(),
                subtitle: ty.label().to_owned(),
                kind: ShaderKind::Reroute(ty),
                param_a: 0.0,
                param_b: 0.0,
            },
        )
        .with_fixed_size(CanvasSize::new(18.0, 18.0));
        let nid = node.id;
        let in_port = Port::with_data(
            nid,
            "in",
            PortDirection::In,
            ShaderPort {
                label: "In".to_owned(),
                ty,
                slot: 0,
            },
        );
        let out_port = Port::with_data(
            nid,
            "out",
            PortDirection::Out,
            ShaderPort {
                label: "Out".to_owned(),
                ty,
                slot: 0,
            },
        );
        let in_id = in_port.id;
        let out_id = out_port.id;
        match self.store.insert_node_onto_edge(
            edge_id,
            node,
            [in_port, out_port],
            EdgeAnchor::Port(in_id),
            EdgeAnchor::Port(out_id),
        ) {
            Ok(_) => {
                self.canvas.engine.sync(&self.store);
                self.status = "Inserted Reroute knot onto wire (1 atomic Undo).".to_owned();
            }
            Err(error) => self.status = format!("Splice rejected: {error}"),
        }
    }

    pub(crate) fn leave_scene(&mut self) {
        self.store.seal_undo_group();
    }

    fn set_ramp_parameter(&mut self, hue: bool, value: f32, dragging: bool) {
        let id = self.color_ramp_node;
        let Some(node) = self.store.graph().nodes.get(&id) else {
            return;
        };
        let old = if hue {
            node.data.param_a
        } else {
            node.data.param_b
        };
        if old == value {
            return;
        }
        let update = |n: &mut ShaderNode| {
            if hue {
                n.param_a = value
            } else {
                n.param_b = value
            }
        };
        let result = if dragging {
            self.store.update_node_data_coalesced(
                id,
                format!("ramp-{}-{hue}", id.as_u128()),
                update,
            )
        } else {
            self.store.update_node_data(id, update)
        };
        if let Err(e) = result {
            self.status = e.to_string();
        }
    }

    fn start_rename(&mut self, node: NodeId) {
        if self
            .rename
            .as_ref()
            .is_some_and(|edit| edit.target() == node)
        {
            return;
        }
        let engine = &self.canvas.engine;
        let lod = engine
            .profile()
            .scene
            .layout_options(ViewSize::default())
            .resolve_lod(engine.viewport().zoom);
        if let Some(n) = self.store.graph().nodes.get(&node)
            && !matches!(
                n.data.kind,
                ShaderKind::CommentGroup | ShaderKind::Reroute(_)
            )
        {
            let zoom_policy = if lod == NodeLod::Full {
                RevealZoomPolicy::Preserve
            } else {
                RevealZoomPolicy::MinZoom(1.0)
            };
            self.rename = Some(EditSession::new_pending(
                self.store.document_key(),
                node,
                n.data.title.clone(),
            ));
            self.canvas.reveal_node(
                &self.store,
                node,
                RevealOptions::default().with_zoom_policy(zoom_policy),
                None,
            );
            self.canvas.set_editing_node(Some(node));
        }
    }

    fn commit_rename(&mut self, commit: bool) {
        self.canvas.set_editing_node(None);
        let Some(mut edit) = self.rename.take() else {
            return;
        };
        if !commit || edit.draft().trim().is_empty() {
            return;
        }
        let node = edit.target();
        let live = self.store.graph().nodes.get(&node).map(|n| &n.data.title);
        match edit.reconcile(self.store.document_key(), live) {
            EditReconcile::Dirty => {
                let next = edit.draft().trim().to_owned();
                if live != Some(&next)
                    && self
                        .store
                        .update_node_data(node, |d| d.title = next)
                        .is_ok()
                {
                    self.status = "Renamed shader node (1 Undo).".to_owned();
                }
            }
            EditReconcile::Clean => {}
            _ => self.status = "The shader node changed during rename. Rename canceled.".into(),
        }
    }
}
fn sizing_close(a: NodeSizing, b: NodeSizing) -> bool {
    use jellyflow::AxisSize;
    let axis_eq = |x: AxisSize, y: AxisSize| match (x, y) {
        (AxisSize::Fixed { value: vx }, AxisSize::Fixed { value: vy }) => {
            (vx - vy).abs() <= LAYOUT_EPSILON
        }
        _ => x == y,
    };
    axis_eq(a.width, b.width) && axis_eq(a.height, b.height)
}
