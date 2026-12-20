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
    NodeEmphasis, NodeId, NodeLod, NodeSizing, Port, PortCapacity, PortDirection, PortId, ToolMode,
    ViewSize, ViewportTransition,
};
use jellyflow_egui::{
    CanvasAppearance, CanvasTheme, EdgeHoverActionContext, EdgeStyle, EdgeStyleTarget,
    ExternalDragPayload, FlowCanvasCallbacks, FlowCanvasState, GridStyle, MiniMapNodeStyle,
    MiniMapNodeTarget, MiniMapPlacement, NodeRenderContext, ScreenOverlay, SelectionOverlayContext,
};
use jellyflow_layout::{
    ContainerFitGeometry, ContainerFitOptions, LayoutAlgorithm, LayoutApplyOptions, LayoutGeometry,
    LayoutRequest, LayoutSpacing, ShoalOptions, fit_containers, layout,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PortType {
    Float,
    Vec2,
    Vec3,
    Vec4,
    Texture2D,
}

impl PortType {
    pub fn color(self) -> Color32 {
        match self {
            Self::Float => Color32::from_rgb(76, 222, 134),
            Self::Vec2 => Color32::from_rgb(66, 198, 248),
            Self::Vec3 => Color32::from_rgb(176, 122, 255),
            Self::Vec4 => Color32::from_rgb(248, 196, 72),
            Self::Texture2D => Color32::from_rgb(246, 102, 148),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Float => "f32",
            Self::Vec2 => "vec2",
            Self::Vec3 => "vec3",
            Self::Vec4 => "vec4",
            Self::Texture2D => "tex2d",
        }
    }

    pub fn can_connect(src: Self, dst: Self) -> bool {
        if src == dst {
            return true;
        }
        matches!(
            (src, dst),
            (Self::Float, Self::Vec2 | Self::Vec3 | Self::Vec4)
                | (Self::Vec4, Self::Vec3)
                | (Self::Vec3, Self::Vec4)
        )
    }
}

#[derive(Debug, Clone)]
pub struct ShaderPort {
    pub label: String,
    pub ty: PortType,
    pub slot: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShaderKind {
    CommentGroup,
    UvCoords,
    Time,
    TextureAsset,
    UvTransform,
    SimplexNoise,
    SampleTex2D,
    FresnelRim,
    ColorRamp,
    MixEmission,
    Multiply,
    Invert,
    Reroute(PortType),
    PbrMaster,
}

#[derive(Debug, Clone)]
pub struct ShaderNode {
    pub title: String,
    pub subtitle: String,
    pub kind: ShaderKind,
    pub param_a: f32,
    pub param_b: f32,
}

impl ShaderNode {
    pub fn header_color(&self) -> Color32 {
        match self.kind {
            ShaderKind::CommentGroup => Color32::from_rgb(44, 56, 76),
            ShaderKind::UvCoords | ShaderKind::Time => Color32::from_rgb(36, 78, 108),
            ShaderKind::TextureAsset | ShaderKind::SampleTex2D => Color32::from_rgb(112, 46, 74),
            ShaderKind::UvTransform | ShaderKind::Multiply | ShaderKind::Invert => {
                Color32::from_rgb(34, 96, 74)
            }
            ShaderKind::SimplexNoise | ShaderKind::FresnelRim => Color32::from_rgb(46, 72, 118),
            ShaderKind::ColorRamp | ShaderKind::MixEmission => Color32::from_rgb(88, 52, 126),
            ShaderKind::Reroute(ty) => ty.color(),
            ShaderKind::PbrMaster => Color32::from_rgb(132, 44, 58),
        }
    }

    pub fn accent(&self) -> Color32 {
        match self.kind {
            ShaderKind::UvCoords | ShaderKind::Time => PortType::Vec2.color(),
            ShaderKind::TextureAsset | ShaderKind::SampleTex2D => PortType::Texture2D.color(),
            ShaderKind::UvTransform | ShaderKind::Multiply | ShaderKind::Invert => {
                PortType::Float.color()
            }
            ShaderKind::SimplexNoise | ShaderKind::FresnelRim => Color32::from_rgb(100, 174, 255),
            ShaderKind::ColorRamp | ShaderKind::MixEmission => PortType::Vec3.color(),
            ShaderKind::Reroute(ty) => ty.color(),
            ShaderKind::PbrMaster => Color32::from_rgb(248, 102, 124),
            ShaderKind::CommentGroup => Color32::from_rgb(104, 134, 176),
        }
    }
}

pub type ShaderGraph = Graph<ShaderNode, (), ShaderPort>;
pub type ShaderStore = GraphStore<ShaderNode, (), ShaderPort>;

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
    pub status: String,
    pub color_ramp_node: NodeId,
    cached_rev: (u64, u64, u64),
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
        let appearance = CanvasAppearance::default()
            .with_theme(CanvasTheme::dark())
            .with_grid(GridStyle::Dots)
            .with_minimap(MiniMapPlacement::BottomRight)
            .with_minimap_size(vec2(160.0, 96.0));
        let mut profile = CanvasProfile::shader_graph();
        profile.scene.compact_zoom = Some(0.48);
        profile.scene.overview_zoom = Some(0.24);
        profile.scene.include_unmeasured_offscreen = true;
        let canvas = FlowCanvasState::new(profile)
            .with_context_menu(true)
            .with_appearance(appearance);
        let r = store.revisions();
        let rev = (r.topology, r.geometry, r.content);
        let (sphere_rgba, cached_wgsl) = evaluate_shader(store.graph());
        Self {
            store,
            canvas,
            animate_flow: false,
            search_query: String::new(),
            status: "PBR Shader Graph — Drag typed sockets, Mute nodes to bypass live in sphere & WGSL, drop nodes onto wires to splice, Ctrl+RightDrag to Knife Cut.".to_owned(),
            color_ramp_node,
            cached_rev: rev,
            cached_wgsl,
            sphere_rgba,
            sphere_texture: None,
            rename: None,
            context_menu: None,
            settle_pass: 0,
            spawn_counter: 0,
        }
    }

    fn refresh_outputs(&mut self, ctx: &Context) {
        let r = self.store.revisions();
        let rev = (r.topology, r.geometry, r.content);
        if rev != self.cached_rev || self.sphere_texture.is_none() {
            let (rgba, wgsl) = evaluate_shader(self.store.graph());
            self.sphere_rgba = rgba;
            self.cached_wgsl = wgsl;
            self.cached_rev = rev;
            let image = ColorImage::from_rgba_unmultiplied([40, 40], &self.sphere_rgba);
            match &mut self.sphere_texture {
                Some(tex) => tex.set(image, TextureOptions::NEAREST),
                None => {
                    self.sphere_texture = Some(ctx.load_texture(
                        "jellyflow-pbr-sphere",
                        image,
                        TextureOptions::NEAREST,
                    ));
                }
            }
        }
    }

    fn refresh_search(&mut self) {
        let q = self.search_query.trim().to_ascii_lowercase();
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

    fn spawn_math_node(&mut self, kind: ShaderKind, title: &str) {
        self.spawn_counter += 1;
        let pos = CanvasPoint::new(
            420.0 + (self.spawn_counter % 4) as f32 * 30.0,
            260.0 + (self.spawn_counter % 3) as f32 * 24.0,
        );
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

    fn start_rename(&mut self, node: NodeId) {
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
            && lod == NodeLod::Full
        {
            self.rename = Some(EditSession::new_pending(
                self.store.document_key(),
                node,
                n.data.title.clone(),
            ));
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

    pub fn ui_toolbar(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            let mode = self.canvas.tool_mode();
            for (label, m) in [
                ("Select", ToolMode::Select),
                ("Hand", ToolMode::Hand),
                ("Cut", ToolMode::Cut),
                ("Lasso", ToolMode::Lasso),
            ] {
                if ui.selectable_label(mode == m, label).clicked() {
                    self.canvas.set_tool_mode(m);
                }
            }
            ui.separator();
            if ui
                .button("Auto Layout")
                .on_hover_text("Re-pack shader DAG & comment frames with port-aware Shoal layout")
                .clicked()
            {
                let _ = self.run_shoal_layout(true);
            }
            if ui
                .button("Scramble")
                .on_hover_text("Scatter shader nodes so you can preview Shoal DAG auto-layout")
                .clicked()
            {
                self.scramble_nodes();
            }
            let mul_resp = ui
                .add(egui::Button::new("+ Mul").sense(Sense::click_and_drag()))
                .on_hover_text(
                    "Click to spawn Multiply, or drag directly onto any f32 wire to splice",
                );
            if mul_resp.drag_started() {
                self.canvas
                    .begin_external_drag(ExternalDragPayload::new("mul", "Multiply (f32)"));
            } else if mul_resp.clicked() {
                self.spawn_math_node(ShaderKind::Multiply, "Multiply");
            }
            let inv_resp = ui
                .add(egui::Button::new("+ Inv").sense(Sense::click_and_drag()))
                .on_hover_text(
                    "Click to spawn One Minus, or drag directly onto any f32 wire to splice",
                );
            if inv_resp.drag_started() {
                self.canvas
                    .begin_external_drag(ExternalDragPayload::new("inv", "One Minus (f32)"));
            } else if inv_resp.clicked() {
                self.spawn_math_node(ShaderKind::Invert, "One Minus");
            }
            if ui.selectable_label(self.animate_flow, "Flow").clicked() {
                self.animate_flow = !self.animate_flow;
            }
            if ui.button("Mute Ramp").clicked() {
                let muted = self
                    .store
                    .graph()
                    .nodes
                    .get(&self.color_ramp_node)
                    .is_some_and(|n| n.muted);
                match self.canvas.engine.set_nodes_muted(
                    &mut self.store,
                    vec![self.color_ramp_node],
                    !muted,
                ) {
                    ApplyOutcome::Applied(_) => {
                        self.status = if !muted {
                            "Bypassed Color Ramp — PBR sphere & WGSL updated live!"
                        } else {
                            "Restored Color Ramp evaluation."
                        }
                        .to_owned();
                    }
                    ApplyOutcome::Rejected(error) => self.status = error.to_string(),
                    _ => {}
                }
            }
            ui.separator();
            if ui.button("Undo").clicked() && self.store.undo() {
                self.canvas.engine.sync(&self.store);
            }
            if ui.button("Redo").clicked() && self.store.redo() {
                self.canvas.engine.sync(&self.store);
            }
            if ui.button("Fit").clicked() {
                let _ =
                    self.canvas
                        .fit_view(&self.store, 42.0, Some(ViewportTransition::millis(220)));
            }
            ui.separator();
            ui.label("Find:");
            if ui
                .add(
                    TextEdit::singleline(&mut self.search_query)
                        .desired_width(110.0)
                        .hint_text("Search nodes…"),
                )
                .changed()
            {
                self.refresh_search();
            }
        });
    }

    pub fn ui_inspector(&mut self, ctx: &Context, ui: &mut Ui) {
        self.refresh_outputs(ctx);
        ui.heading("Live PBR Preview");
        ui.label(
            RichText::new(format!(
                "{} nodes · {} wires",
                self.store.graph().nodes.len(),
                self.store.graph().edges.len()
            ))
            .weak()
            .small(),
        );
        ui.add_space(4.0);
        if let Some(tex) = &self.sphere_texture {
            ui.horizontal(|ui| {
                ui.image((tex.id(), vec2(176.0, 176.0)));
            });
        }
        ui.add_space(6.0);
        if let Some(node) = self.store.graph().nodes.get(&self.color_ramp_node) {
            let mut hue = node.data.param_a;
            let mut sat = node.data.param_b;
            let muted = node.muted;
            let mut changed = false;
            ui.horizontal(|ui| {
                ui.strong("Color Ramp");
                if muted {
                    ui.label(
                        RichText::new("BYPASSED")
                            .small()
                            .color(Color32::from_rgb(248, 178, 72)),
                    );
                }
            });
            changed |= ui
                .add(egui::Slider::new(&mut hue, 0.0..=1.0).text("Hue Shift"))
                .changed();
            changed |= ui
                .add(egui::Slider::new(&mut sat, 0.1..=1.0).text("Saturation"))
                .changed();
            if changed {
                let _ = self.store.update_node_data(self.color_ramp_node, |d| {
                    d.param_a = hue;
                    d.param_b = sat;
                });
            }
        }
        ui.separator();
        ui.strong("Live WGSL Fragment Shader");
        ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
            ui.label(
                RichText::new(&self.cached_wgsl)
                    .monospace()
                    .size(11.0)
                    .color(Color32::from_rgb(174, 214, 248)),
            );
        });
    }

    pub fn ui_canvas(&mut self, ctx: &Context, ui: &mut Ui) {
        self.context_menu = self
            .context_menu
            .filter(|m| !m.should_close(ctx, &self.store));
        self.refresh_outputs(ctx);
        let animate_flow = self.animate_flow;
        let rename = &mut self.rename;
        let mut rename_commit: Option<bool> = None;
        let mut editor_mounted = false;
        let mut overlay_action: Option<ShaderOverlayAction> = None;
        let mut insert_reroute: Option<EdgeId> = None;

        let mut draw_node = |ui: &mut Ui, store: &ShaderStore, nc: &mut NodeRenderContext<'_>| {
            let g = store.graph();
            let Some(node) = g.nodes.get(&nc.item.id) else {
                return;
            };
            let data = &node.data;
            nc.set_accessible_label(if data.subtitle.is_empty() {
                data.title.clone()
            } else {
                format!("{} ({})", data.title, data.subtitle)
            });
            let zoom = nc.zoom;
            let dimmed = nc.emphasis() == NodeEmphasis::Dimmed && !nc.item.selected;
            let alpha = if nc.is_editing() {
                1.0
            } else if dimmed {
                0.32
            } else if nc.is_muted() {
                0.46
            } else {
                1.0
            };

            if data.kind == ShaderKind::CommentGroup {
                let size = vec2(
                    nc.item.screen_size.width.max(80.0),
                    nc.item.screen_size.height.max(50.0),
                );
                let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
                let bg = Color32::from_rgba_unmultiplied(36, 46, 66, (104.0 * alpha) as u8);
                let border = data.accent().gamma_multiply(alpha * 0.7);
                ui.painter()
                    .rect(rect, 10, bg, Stroke::new(1.0, border), StrokeKind::Inside);
                ui.painter().text(
                    rect.left_top() + vec2(10.0 * zoom, 8.0 * zoom),
                    Align2::LEFT_TOP,
                    &data.title,
                    FontId::proportional((11.0 * zoom).max(7.0)),
                    Color32::from_rgb(212, 224, 244).gamma_multiply(alpha),
                );
                return;
            }

            if let ShaderKind::Reroute(ty) = data.kind {
                let d = (18.0 * zoom).max(10.0);
                let (rect, _) = ui.allocate_exact_size(Vec2::splat(d), Sense::hover());
                ui.painter().circle(
                    rect.center(),
                    d * 0.45,
                    ty.color().gamma_multiply(alpha),
                    Stroke::new(
                        if nc.item.selected { 2.0 } else { 1.2 },
                        Color32::WHITE.gamma_multiply(alpha),
                    ),
                );
                let reroute_id = nc.item.id;
                let ports: Vec<(PortId, HandlePosition)> = g
                    .ports
                    .values()
                    .filter(|p| p.node == reroute_id)
                    .map(|p| {
                        (
                            p.id,
                            if p.direction == PortDirection::In {
                                HandlePosition::Left
                            } else {
                                HandlePosition::Right
                            },
                        )
                    })
                    .collect();
                for (pid, side) in ports {
                    nc.track_port(ui, pid, side, rect);
                }
                return;
            }

            match nc.item.lod {
                NodeLod::Overview => {
                    let size = vec2(
                        nc.item.screen_size.width.max(12.0),
                        nc.item.screen_size.height.max(10.0),
                    );
                    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
                    ui.painter()
                        .rect_filled(rect, 3, data.header_color().gamma_multiply(alpha));
                }
                NodeLod::Compact => {
                    let size = vec2(
                        nc.item.screen_size.width.max(40.0),
                        nc.item.screen_size.height.max(18.0),
                    );
                    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
                    ui.painter().rect(
                        rect,
                        5,
                        Color32::from_rgb(28, 33, 44).gamma_multiply(alpha),
                        Stroke::new(1.0, data.accent().gamma_multiply(alpha)),
                        StrokeKind::Inside,
                    );
                    let pill = Rect::from_min_size(
                        rect.left_top() + vec2(4.0, rect.height() * 0.2),
                        vec2(3.0, (rect.height() * 0.6).max(4.0)),
                    );
                    ui.painter()
                        .rect_filled(pill, 2, data.accent().gamma_multiply(alpha));
                    ui.painter().text(
                        pos2(rect.left() + 11.0, rect.center().y),
                        Align2::LEFT_CENTER,
                        &data.title,
                        FontId::proportional((rect.height() * 0.34).clamp(7.0, 10.0)),
                        Color32::from_rgb(230, 236, 246).gamma_multiply(alpha),
                    );
                }
                NodeLod::Full => {
                    let mut inputs: Vec<(u16, PortId, String, PortType)> = Vec::new();
                    let mut outputs: Vec<(u16, PortId, String, PortType)> = Vec::new();
                    for p in g.ports.values().filter(|p| p.node == nc.item.id) {
                        match p.direction {
                            PortDirection::In => {
                                inputs.push((p.data.slot, p.id, p.data.label.clone(), p.data.ty))
                            }
                            PortDirection::Out => {
                                outputs.push((p.data.slot, p.id, p.data.label.clone(), p.data.ty))
                            }
                        }
                    }
                    inputs.sort_by_key(|&(slot, pid, _, _)| (slot, pid));
                    outputs.sort_by_key(|&(slot, pid, _, _)| (slot, pid));

                    let w = nc.item.screen_size.width.max(150.0 * zoom);
                    let border = if nc.item.selected {
                        Color32::from_rgb(82, 198, 255)
                    } else if nc.item.hovered {
                        data.accent()
                    } else {
                        Color32::from_rgb(56, 65, 84)
                    }
                    .gamma_multiply(alpha);
                    let radius = (8.0 * zoom).clamp(3.0, 12.0) as u8;
                    let pad = (7.0 * zoom).max(2.5);

                    egui::Frame::new()
                        .fill(Color32::from_rgb(26, 30, 42).gamma_multiply(alpha))
                        .stroke(Stroke::new(
                            if nc.item.selected { 1.8 } else { 1.0 },
                            border,
                        ))
                        .corner_radius(radius)
                        .inner_margin(pad)
                        .show(ui, |ui| {
                            ui.set_width((w - pad * 2.0).max(60.0));
                            egui::Frame::new()
                                .fill(data.header_color().gamma_multiply(alpha))
                                .corner_radius((5.0 * zoom).clamp(2.0, 8.0) as u8)
                                .inner_margin(vec2((6.0 * zoom).max(2.0), (4.0 * zoom).max(1.5)))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    if nc.is_editing()
                                        && let Some(session) =
                                            rename.as_mut().filter(|s| s.target() == nc.id())
                                    {
                                        let edit = ui.add(
                                            TextEdit::singleline(session.draft_mut())
                                                .font(FontId::proportional((11.0 * zoom).max(9.5)))
                                                .desired_width(ui.available_width()),
                                        );
                                        nc.nodrag_response(&edit);
                                        if !ui.is_sizing_pass() {
                                            editor_mounted = true;
                                            if session.phase() == EditPhase::Pending {
                                                edit.request_focus();
                                                session.promote_active();
                                            } else if edit.lost_focus() {
                                                rename_commit =
                                                    Some(ui.input(|i| i.key_pressed(Key::Enter)));
                                            }
                                        }
                                    } else {
                                        ui.horizontal(|ui| {
                                            nc.label(
                                                ui,
                                                RichText::new(&data.title)
                                                    .size((11.0 * zoom).max(5.5))
                                                    .strong()
                                                    .color(Color32::WHITE.gamma_multiply(alpha)),
                                            );
                                            if nc.is_muted() {
                                                nc.label(
                                                    ui,
                                                    RichText::new("BYPASS")
                                                        .size((8.0 * zoom).max(5.0))
                                                        .strong()
                                                        .color(Color32::from_rgb(252, 190, 82)),
                                                );
                                            }
                                            if nc.is_locked() {
                                                nc.label(
                                                    ui,
                                                    RichText::new("LOCK")
                                                        .size((8.0 * zoom).max(5.0))
                                                        .strong()
                                                        .color(Color32::from_rgb(164, 190, 255)),
                                                );
                                            }
                                        });
                                    }
                                });

                            ui.add_space((4.0 * zoom).max(1.5));
                            let rows = inputs.len().max(outputs.len());
                            for row in 0..rows {
                                ui.horizontal(|ui| {
                                    if let Some(&(_, pid, ref lbl, ty)) = inputs.get(row) {
                                        paint_socket(
                                            ui,
                                            nc,
                                            pid,
                                            lbl,
                                            ty,
                                            HandlePosition::Left,
                                            zoom,
                                            alpha,
                                        );
                                    }
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            if let Some(&(_, pid, ref lbl, ty)) = outputs.get(row) {
                                                paint_socket(
                                                    ui,
                                                    nc,
                                                    pid,
                                                    lbl,
                                                    ty,
                                                    HandlePosition::Right,
                                                    zoom,
                                                    alpha,
                                                );
                                            }
                                        },
                                    );
                                });
                            }

                            if data.kind == ShaderKind::ColorRamp {
                                ui.add_space((3.0 * zoom).max(1.0));
                                let (strip, _) = ui.allocate_exact_size(
                                    vec2(ui.available_width(), (11.0 * zoom).max(5.0)),
                                    Sense::hover(),
                                );
                                let steps = 12;
                                let seg_w = strip.width() / steps as f32;
                                for i in 0..steps {
                                    let t = i as f32 / (steps - 1) as f32;
                                    let rgb = sample_ramp_rgb(t, data.param_a, data.param_b);
                                    let c = Color32::from_rgb(
                                        (rgb[0] * 255.0) as u8,
                                        (rgb[1] * 255.0) as u8,
                                        (rgb[2] * 255.0) as u8,
                                    )
                                    .gamma_multiply(alpha);
                                    let r = Rect::from_min_size(
                                        pos2(strip.left() + i as f32 * seg_w, strip.top()),
                                        vec2(seg_w + 0.5, strip.height()),
                                    );
                                    ui.painter().rect_filled(r, 1, c);
                                }
                            }
                        });
                }
            }
        };

        let mut edge_style = |store: &ShaderStore, target: EdgeStyleTarget| {
            let g = store.graph();
            match target {
                EdgeStyleTarget::Edge {
                    view_edge: jellyflow::ViewEdgeId::Authored(id),
                    selected,
                    hovered,
                    ..
                } => {
                    let Some(e) = g.edges.get(&id) else {
                        return EdgeStyle::default();
                    };
                    let s_ty = match e.source_anchor {
                        EdgeAnchor::Port(pid) => g.ports.get(&pid).map(|p| p.data.ty),
                        _ => None,
                    };
                    let t_ty = match e.target_anchor {
                        EdgeAnchor::Port(pid) => g.ports.get(&pid).map(|p| p.data.ty),
                        _ => None,
                    };
                    let mut st = match (s_ty, t_ty) {
                        (Some(s), Some(t)) if s != t => {
                            EdgeStyle::default().with_gradient(s.color(), t.color())
                        }
                        (Some(s), _) => EdgeStyle::default().with_color(s.color()),
                        (None, Some(t)) => EdgeStyle::default().with_color(t.color()),
                        _ => EdgeStyle::default(),
                    };
                    st = st.with_width(if selected {
                        2.8
                    } else if hovered {
                        2.6
                    } else {
                        2.2
                    });
                    if animate_flow {
                        st = st.with_dash(10.0, 6.0).with_animated(46.0);
                    }
                    st
                }
                EdgeStyleTarget::Wire { from_port, .. } => {
                    let mut st = EdgeStyle::default().with_width(2.6);
                    if let Some(pid) = from_port
                        && let Some(p) = g.ports.get(&pid)
                    {
                        st = st.with_color(p.data.ty.color());
                    }
                    st
                }
                _ => EdgeStyle::default(),
            }
        };

        let mut minimap_style = |store: &ShaderStore, target: MiniMapNodeTarget| {
            store
                .graph()
                .nodes
                .get(&target.node)
                .map(|n| MiniMapNodeStyle::default().with_fill(n.data.accent()))
                .unwrap_or_default()
        };

        let pointer = ctx.input(|i| i.pointer.latest_pos()).and_then(|pos| {
            let local = pos - ui.next_widget_position();
            self.canvas
                .engine
                .viewport()
                .canvas_point_at_screen(jellyflow::ViewPoint::new(local.x, local.y))
        });
        let mut added = None;
        let mut handle_drop = |store: &mut ShaderStore, request: DropRequest| {
            let outcome = Self::handle_drop(store, request, pointer);
            if let DropCommitOutcome::Committed { receipt, .. } = &outcome {
                added = receipt.delta.added_nodes.first().copied();
            }
            outcome
        };

        let mut sel_overlay = |ui: &mut Ui, store: &ShaderStore, sc: SelectionOverlayContext| {
            let nodes = sc.selected_nodes;
            let any_muted = nodes
                .iter()
                .any(|id| store.graph().nodes.get(id).is_some_and(|n| n.muted));
            let any_locked = nodes.iter().any(|id| {
                store
                    .graph()
                    .nodes
                    .get(id)
                    .is_some_and(|n| n.draggable == Some(false))
            });
            egui::Frame::new()
                .fill(Color32::from_rgb(24, 28, 38))
                .stroke(Stroke::new(1.0, Color32::from_rgb(76, 128, 168)))
                .corner_radius(7)
                .inner_margin(4.0)
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        if ui
                            .small_button(if any_muted { "Unmute" } else { "Mute" })
                            .clicked()
                        {
                            overlay_action =
                                Some(ShaderOverlayAction::Mute(nodes.clone(), !any_muted));
                        }
                        if ui
                            .small_button(if any_locked { "Unlock" } else { "Lock" })
                            .clicked()
                        {
                            overlay_action =
                                Some(ShaderOverlayAction::Lock(nodes.clone(), !any_locked));
                        }
                        if nodes.len() == 1 && ui.small_button("Dissolve").clicked() {
                            overlay_action = Some(ShaderOverlayAction::Dissolve(nodes[0]));
                        }
                        if nodes.len() == 1 && ui.small_button("Rename").clicked() {
                            overlay_action = Some(ShaderOverlayAction::Rename(nodes[0]));
                        }
                    });
                });
        };

        let mut edge_hover = |ui: &mut Ui, _: &ShaderStore, ec: EdgeHoverActionContext| {
            if ui
                .add(
                    egui::Button::new(RichText::new("+").strong().color(Color32::WHITE))
                        .fill(Color32::from_rgb(28, 36, 54))
                        .stroke(Stroke::new(1.0, Color32::from_rgb(88, 178, 224)))
                        .corner_radius(11),
                )
                .on_hover_text("Insert Reroute knot")
                .clicked()
            {
                insert_reroute = Some(ec.edge);
            }
        };

        let mut callbacks = FlowCanvasCallbacks::new(&mut draw_node);
        callbacks.edge_style = Some(&mut edge_style);
        callbacks.minimap_style = Some(&mut minimap_style);
        callbacks.on_drop_handler(&mut handle_drop);
        callbacks.selection_overlay = Some(ScreenOverlay::new(vec2(250.0, 30.0), &mut sel_overlay));
        callbacks.edge_hover_action = Some(ScreenOverlay::new(vec2(24.0, 24.0), &mut edge_hover));

        let resp = self.canvas.show(ui, &mut self.store, &mut callbacks);

        if self.settle_pass < 2 && resp.response.rect.width() > 64.0 {
            if self.settle_pass == 1 {
                // Start cleanly aligned with Shoal DAG using real measured node heights & ports
                // so clicking Auto Layout later is 100% idempotent with zero surprise frame jumps.
                if !self.store.can_undo() && !self.store.can_redo() && self.run_shoal_layout(false)
                {
                    self.store.clear_history();
                }
                let _ = self.canvas.fit_view(&self.store, 42.0, None);
            }
            self.settle_pass += 1;
            ctx.request_repaint();
        }

        if let Some(id) = added {
            self.canvas.select_node(&self.store, Some(id));
            self.status = format!("Added {}.", self.store.graph().nodes[&id].data.title);
        }
        if let Some(commit) = rename_commit {
            self.commit_rename(commit);
            if commit || ctx.input(|i| i.key_pressed(Key::Escape)) {
                resp.response.request_focus();
            }
            ctx.request_repaint();
        } else if !editor_mounted && self.rename.is_some() {
            self.commit_rename(false);
        }
        if let Some(eid) = insert_reroute {
            self.insert_reroute_on_edge(eid);
        }
        if let Some(act) = overlay_action {
            match act {
                ShaderOverlayAction::Mute(nodes, muted) => {
                    self.canvas
                        .engine
                        .set_nodes_muted(&mut self.store, nodes, muted);
                }
                ShaderOverlayAction::Lock(nodes, locked) => {
                    self.canvas
                        .engine
                        .set_nodes_locked(&mut self.store, nodes, locked);
                }
                ShaderOverlayAction::Dissolve(node) => {
                    if matches!(
                        self.canvas.engine.dissolve_node(&mut self.store, node),
                        ApplyOutcome::Applied(_)
                    ) {
                        self.status =
                            "Dissolved node and stitched upstream -> downstream (1 Undo)."
                                .to_owned();
                    }
                }
                ShaderOverlayAction::Rename(node) => self.start_rename(node),
            }
        }
        for ev in &resp.events {
            match ev {
                CanvasEvent::EditRequested(node) => self.start_rename(*node),
                CanvasEvent::EdgeDoubleClicked { edge, .. } => self.insert_reroute_on_edge(*edge),
                CanvasEvent::DropCommitted { preview, .. }
                    if matches!(preview.intent, DropIntent::SpliceEdge { .. }) =>
                {
                    self.status = "Spliced the node onto the wire.".to_owned();
                }
                CanvasEvent::MutationRejected(error) => self.status = error.to_string(),
                _ => {}
            }
        }
        if let Some(menu) = resp.context_menu() {
            let pos = resp.response.rect.min + vec2(menu.view_pos.x, menu.view_pos.y);
            self.context_menu = Some(crate::CanvasMenu { request: menu, pos });
        }

        self.context_menu = self.context_menu.filter(|m| m.valid(&self.store));
        if let Some(crate::CanvasMenu { request: menu, pos }) = self.context_menu {
            let mut close = false;
            egui::Area::new(ui.make_persistent_id("shader-context-menu"))
                .order(Order::Foreground)
                .fixed_pos(pos)
                .show(ctx, |ui| {
                    egui::Frame::popup(ui.style()).show(ui, |ui| {
                        ui.set_min_width(150.0);
                        match menu.target {
                            HitTarget::Node(nid)
                            | HitTarget::Resize(nid, _)
                            | HitTarget::Connect(nid, _) => {
                                if ui.button("Rename (F2)").clicked() {
                                    self.start_rename(nid);
                                    close = true;
                                }
                                if ui.button("Toggle Mute / Bypass").clicked() {
                                    let muted =
                                        self.store.graph().nodes.get(&nid).is_some_and(|n| n.muted);
                                    if let ApplyOutcome::Rejected(error) = self
                                        .canvas
                                        .engine
                                        .set_nodes_muted(&mut self.store, vec![nid], !muted)
                                    {
                                        self.status = error.to_string();
                                    }
                                    close = true;
                                }
                                if ui.button("Dissolve Node").clicked() {
                                    if let ApplyOutcome::Rejected(error) =
                                        self.canvas.engine.dissolve_node(&mut self.store, nid)
                                    {
                                        self.status = error.to_string();
                                    }
                                    close = true;
                                }
                            }
                            HitTarget::Edge(eid)
                            | HitTarget::Bend(eid)
                            | HitTarget::Reconnect(eid, _) => {
                                if ui.button("Insert Reroute Knot").clicked() {
                                    self.insert_reroute_on_edge(eid);
                                    close = true;
                                }
                            }
                            _ => {
                                if ui.button("+ Multiply Node").clicked() {
                                    self.spawn_math_node(ShaderKind::Multiply, "Multiply");
                                    close = true;
                                }
                                if ui.button("+ One Minus Node").clicked() {
                                    self.spawn_math_node(ShaderKind::Invert, "One Minus");
                                    close = true;
                                }
                                if ui.button("Auto Layout (Shoal DAG)").clicked() {
                                    let _ = self.run_shoal_layout(true);
                                    close = true;
                                }
                            }
                        }
                        if ui.button("Close").clicked() {
                            close = true;
                        }
                    });
                });
            if close {
                self.context_menu = None;
            }
        }
    }
}

enum ShaderOverlayAction {
    Mute(Vec<NodeId>, bool),
    Lock(Vec<NodeId>, bool),
    Dissolve(NodeId),
    Rename(NodeId),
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

#[allow(clippy::too_many_arguments)]
fn paint_socket(
    ui: &mut Ui,
    nc: &mut NodeRenderContext<'_>,
    port_id: PortId,
    label: &str,
    ty: PortType,
    side: HandlePosition,
    zoom: f32,
    alpha: f32,
) {
    let compat = nc.port_compatibility(port_id);
    let sock_alpha = if compat == Some(false) {
        alpha * 0.25
    } else {
        alpha
    };
    let d = if compat == Some(true) {
        (11.5 * zoom).max(6.0)
    } else {
        (9.0 * zoom).max(5.0)
    };
    let dot_stroke = if compat == Some(true) {
        Stroke::new(1.8, Color32::WHITE)
    } else {
        Stroke::new(1.0, Color32::from_rgb(16, 20, 28))
    };

    let (rect, _) = ui.allocate_exact_size(Vec2::splat(d), Sense::hover());
    ui.painter().circle(
        rect.center(),
        d * 0.45,
        ty.color().gamma_multiply(sock_alpha),
        dot_stroke,
    );
    nc.track_port_labeled(ui, port_id, side, rect, format!("{label} ({})", ty.label()));

    nc.label(
        ui,
        RichText::new(format!("{label} {}", ty.label()))
            .size((9.0 * zoom).max(5.0))
            .color(Color32::from_rgb(206, 216, 232).gamma_multiply(sock_alpha)),
    );
}

fn build_seed_shader_store() -> (ShaderStore, NodeId) {
    let mut g: ShaderGraph = Graph::new();

    let mut cg1 = Node::new(
        "group",
        CanvasPoint::new(40.0, 40.0),
        ShaderNode {
            title: "UV & Procedural Noise".to_owned(),
            subtitle: "Domain warp + fBm".to_owned(),
            kind: ShaderKind::CommentGroup,
            param_a: 0.0,
            param_b: 0.0,
        },
    )
    .with_fixed_size(CanvasSize::new(660.0, 340.0))
    .with_z_index(-1);
    cg1.is_container = true;
    let g1 = g.add_node(cg1);

    let mut cg2 = Node::new(
        "group",
        CanvasPoint::new(760.0, 120.0),
        ShaderNode {
            title: "PBR Shading & Emission".to_owned(),
            subtitle: "Iridescent ramp + Fresnel".to_owned(),
            kind: ShaderKind::CommentGroup,
            param_a: 0.0,
            param_b: 0.0,
        },
    )
    .with_fixed_size(CanvasSize::new(440.0, 260.0))
    .with_z_index(-1);
    cg2.is_container = true;
    let g2 = g.add_node(cg2);

    let mut add_node = |x: f32,
                        y: f32,
                        w: f32,
                        _h: f32,
                        title: &str,
                        sub: &str,
                        kind: ShaderKind,
                        pa: f32,
                        pb: f32,
                        container: Option<NodeId>|
     -> NodeId {
        let mut n = Node::new(
            "shader",
            CanvasPoint::new(x, y),
            ShaderNode {
                title: title.to_owned(),
                subtitle: sub.to_owned(),
                kind,
                param_a: pa,
                param_b: pb,
            },
        )
        .with_sizing(NodeSizing::fixed_width(w));
        n.container = container;
        g.add_node(n)
    };

    let uv = add_node(
        70.0,
        90.0,
        152.0,
        64.0,
        "UV Coords",
        "Mesh UV",
        ShaderKind::UvCoords,
        0.0,
        0.0,
        Some(g1),
    );
    let time = add_node(
        70.0,
        185.0,
        152.0,
        64.0,
        "Time",
        "Seconds",
        ShaderKind::Time,
        1.4,
        0.0,
        Some(g1),
    );
    let tex = add_node(
        70.0,
        280.0,
        152.0,
        64.0,
        "Plasma Map",
        "Texture2D",
        ShaderKind::TextureAsset,
        1.0,
        0.0,
        Some(g1),
    );
    let uv_x = add_node(
        265.0,
        120.0,
        166.0,
        88.0,
        "UV Scale & Scroll",
        "Transform",
        ShaderKind::UvTransform,
        3.6,
        0.35,
        Some(g1),
    );
    let fbm = add_node(
        480.0,
        90.0,
        166.0,
        72.0,
        "Simplex fBm",
        "Procedural",
        ShaderKind::SimplexNoise,
        4.0,
        0.55,
        Some(g1),
    );
    let sample = add_node(
        480.0,
        225.0,
        166.0,
        86.0,
        "Sample Tex2D",
        "Sampler",
        ShaderKind::SampleTex2D,
        1.0,
        0.0,
        Some(g1),
    );
    let fresnel = add_node(
        265.0,
        415.0,
        162.0,
        68.0,
        "Fresnel Rim",
        "View Angle",
        ShaderKind::FresnelRim,
        2.8,
        0.0,
        None,
    );
    let ramp = add_node(
        790.0,
        170.0,
        174.0,
        96.0,
        "Color Ramp",
        "Iridescent",
        ShaderKind::ColorRamp,
        0.12,
        0.85,
        Some(g2),
    );
    let mix = add_node(
        1000.0,
        240.0,
        174.0,
        102.0,
        "Mix Emission",
        "Lerp Vec3",
        ShaderKind::MixEmission,
        0.65,
        0.0,
        Some(g2),
    );
    let master = add_node(
        1265.0,
        130.0,
        178.0,
        126.0,
        "PBR Master",
        "Output",
        ShaderKind::PbrMaster,
        0.32,
        0.82,
        None,
    );

    let mut add_port =
        |node: NodeId, dir: PortDirection, slot: u16, label: &str, ty: PortType| -> PortId {
            g.add_port(Port::with_data(
                node,
                label,
                dir,
                ShaderPort {
                    label: label.to_owned(),
                    ty,
                    slot,
                },
            ))
        };

    let uv_out = add_port(uv, PortDirection::Out, 0, "UV", PortType::Vec2);
    let time_out = add_port(time, PortDirection::Out, 0, "Time", PortType::Float);
    let tex_out = add_port(tex, PortDirection::Out, 0, "Texture", PortType::Texture2D);

    let uvx_in_uv = add_port(uv_x, PortDirection::In, 0, "UV", PortType::Vec2);
    let uvx_in_t = add_port(uv_x, PortDirection::In, 1, "Time", PortType::Float);
    let uvx_out = add_port(uv_x, PortDirection::Out, 0, "UV", PortType::Vec2);

    let fbm_in = add_port(fbm, PortDirection::In, 0, "UV", PortType::Vec2);
    let fbm_out = add_port(fbm, PortDirection::Out, 0, "Noise", PortType::Float);

    let smp_in_uv = add_port(sample, PortDirection::In, 0, "UV", PortType::Vec2);
    let smp_in_tex = add_port(sample, PortDirection::In, 1, "Texture", PortType::Texture2D);
    let smp_out = add_port(sample, PortDirection::Out, 0, "RGBA", PortType::Vec4);

    let fr_out = add_port(fresnel, PortDirection::Out, 0, "Rim", PortType::Float);

    let ramp_in = add_port(ramp, PortDirection::In, 0, "Factor", PortType::Float);
    let ramp_out = add_port(ramp, PortDirection::Out, 0, "Color", PortType::Vec3);

    let mix_a = add_port(mix, PortDirection::In, 0, "Color A", PortType::Vec3);
    let mix_b = add_port(mix, PortDirection::In, 1, "Color B", PortType::Vec3);
    let mix_f = add_port(mix, PortDirection::In, 2, "Factor", PortType::Float);
    let mix_out = add_port(mix, PortDirection::Out, 0, "Result", PortType::Vec3);

    let m_rough = add_port(master, PortDirection::In, 0, "Roughness", PortType::Float);
    let m_base = add_port(master, PortDirection::In, 1, "Base Color", PortType::Vec3);
    let m_emiss = add_port(master, PortDirection::In, 2, "Emission", PortType::Vec3);
    let m_metal = add_port(master, PortDirection::In, 3, "Metallic", PortType::Float);

    for (sn, sp, tn, tp) in [
        (uv, uv_out, uv_x, uvx_in_uv),
        (time, time_out, uv_x, uvx_in_t),
        (uv_x, uvx_out, fbm, fbm_in),
        (uv_x, uvx_out, sample, smp_in_uv),
        (tex, tex_out, sample, smp_in_tex),
        (fbm, fbm_out, ramp, ramp_in),
        (fbm, fbm_out, master, m_rough),
        (ramp, ramp_out, mix, mix_a),
        (sample, smp_out, mix, mix_b),
        (fresnel, fr_out, mix, mix_f),
        (ramp, ramp_out, master, m_base),
        (mix, mix_out, master, m_emiss),
        (fresnel, fr_out, master, m_metal),
    ] {
        g.add_edge(Edge::between_ports(sn, sp, tn, tp).with_route(EdgeRoute::shader_noodle()));
    }

    let store = GraphStore::new(g)
        .with_policy(GraphPolicy::dag())
        .with_edge_defaults(EdgeRoute::shader_noodle(), EdgeMarkerKind::None)
        .with_connection_validator(validate_shader_connection);
    (store, ramp)
}

pub fn sample_ramp_rgb(t: f32, hue_shift: f32, sat: f32) -> [f32; 3] {
    let h = (t * 0.78 + hue_shift).rem_euclid(1.0);
    let l = 0.52;
    let c = (1.0 - (2.0_f32 * l - 1.0).abs()) * sat.clamp(0.0, 1.0);
    let hp = h * 6.0;
    let x = c * (1.0 - (hp % 2.0 - 1.0).abs());
    let (r1, g1, b1) = match hp as i32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = l - c * 0.5;
    [r1 + m, g1 + m, b1 + m]
}

fn evaluate_shader(graph: &ShaderGraph) -> (Vec<u8>, String) {
    let mut incoming: HashMap<PortId, (NodeId, PortId)> = HashMap::new();
    for e in graph.edges.values() {
        if let (EdgeAnchor::Port(sp), EdgeAnchor::Port(tp)) = (e.source_anchor, e.target_anchor) {
            incoming.insert(tp, (e.source, sp));
        }
    }

    let find_in = |nid: NodeId, slot: u16| -> Option<(NodeId, PortId)> {
        let pid = graph
            .ports
            .values()
            .filter(|p| p.node == nid && p.direction == PortDirection::In && p.data.slot == slot)
            .min_by_key(|p| p.id)?
            .id;
        incoming.get(&pid).copied()
    };

    let master_id = graph
        .nodes
        .values()
        .find(|n| n.data.kind == ShaderKind::PbrMaster)
        .map(|n| n.id);

    fn eval_rgb(
        g: &ShaderGraph,
        find_in: &dyn Fn(NodeId, u16) -> Option<(NodeId, PortId)>,
        nid: NodeId,
        u: f32,
        v: f32,
        ndv: f32,
        depth: u8,
    ) -> [f32; 3] {
        if depth > 12 {
            return [0.5, 0.5, 0.5];
        }
        let Some(node) = g.nodes.get(&nid) else {
            return [0.5, 0.5, 0.5];
        };
        if node.muted {
            if let Some((up, _)) = find_in(nid, 0) {
                return eval_rgb(g, find_in, up, u, v, ndv, depth + 1);
            }
            return [0.5, 0.5, 0.5];
        }
        match node.data.kind {
            ShaderKind::SimplexNoise => {
                let n = 0.5 + 0.5 * ((u * 6.4).sin() * (v * 5.2 + 0.4).cos());
                [n, n, n]
            }
            ShaderKind::SampleTex2D => {
                let w = 0.5 + 0.5 * ((u * 4.8 + 0.7).sin() * (v * 3.9).cos());
                [0.92 * w, 0.36 + 0.54 * (1.0 - w), 0.32 + 0.62 * w]
            }
            ShaderKind::FresnelRim => {
                let f = (1.0 - ndv).clamp(0.0, 1.0).powf(node.data.param_a.max(0.2));
                [f, f, f]
            }
            ShaderKind::ColorRamp => {
                let fac = find_in(nid, 0).map_or(u, |(up, _)| {
                    eval_rgb(g, find_in, up, u, v, ndv, depth + 1)[0]
                });
                sample_ramp_rgb(fac, node.data.param_a, node.data.param_b)
            }
            ShaderKind::MixEmission => {
                let a = find_in(nid, 0).map_or([0.2, 0.4, 0.9], |(up, _)| {
                    eval_rgb(g, find_in, up, u, v, ndv, depth + 1)
                });
                let b = find_in(nid, 1).map_or([0.9, 0.3, 0.6], |(up, _)| {
                    eval_rgb(g, find_in, up, u, v, ndv, depth + 1)
                });
                let f = find_in(nid, 2).map_or(node.data.param_a, |(up, _)| {
                    eval_rgb(g, find_in, up, u, v, ndv, depth + 1)[0]
                });
                [
                    a[0] * (1.0 - f) + b[0] * f,
                    a[1] * (1.0 - f) + b[1] * f,
                    a[2] * (1.0 - f) + b[2] * f,
                ]
            }
            ShaderKind::Multiply => {
                let x = find_in(nid, 0).map_or([0.5; 3], |(up, _)| {
                    eval_rgb(g, find_in, up, u, v, ndv, depth + 1)
                });
                let k = node.data.param_a;
                [
                    (x[0] * k).clamp(0.0, 1.0),
                    (x[1] * k).clamp(0.0, 1.0),
                    (x[2] * k).clamp(0.0, 1.0),
                ]
            }
            ShaderKind::Invert => {
                let x = find_in(nid, 0).map_or([0.5; 3], |(up, _)| {
                    eval_rgb(g, find_in, up, u, v, ndv, depth + 1)
                });
                [1.0 - x[0], 1.0 - x[1], 1.0 - x[2]]
            }
            ShaderKind::Reroute(_) => find_in(nid, 0).map_or([0.5; 3], |(up, _)| {
                eval_rgb(g, find_in, up, u, v, ndv, depth + 1)
            }),
            _ => [u, v, 0.5],
        }
    }

    let size = 40usize;
    let mut rgba = vec![0u8; size * size * 4];
    for py in 0..size {
        for px in 0..size {
            let nx = (px as f32 + 0.5) / size as f32 * 2.0 - 1.0;
            let ny = 1.0 - (py as f32 + 0.5) / size as f32 * 2.0;
            let r2 = nx * nx + ny * ny;
            let idx = (py * size + px) * 4;
            if r2 > 0.88 {
                rgba[idx] = 16;
                rgba[idx + 1] = 19;
                rgba[idx + 2] = 28;
                rgba[idx + 3] = 255;
                continue;
            }
            let nz = (0.88 - r2).sqrt();
            let u = 0.5 + nx * 0.5;
            let v = 0.5 + ny * 0.5;
            let ndv = nz.clamp(0.0, 1.0);
            let light = (nx * 0.45 + ny * 0.55 + nz * 0.70).max(0.08);
            let spec = (nx * 0.25 + ny * 0.35 + nz * 0.90).max(0.0).powf(24.0);

            let (base, emiss, rough) = if let Some(mid) = master_id {
                let base = find_in(mid, 1).map_or([0.4, 0.6, 0.9], |(up, _)| {
                    eval_rgb(graph, &find_in, up, u, v, ndv, 0)
                });
                let emiss = find_in(mid, 2).map_or([0.0; 3], |(up, _)| {
                    eval_rgb(graph, &find_in, up, u, v, ndv, 0)
                });
                let rough = find_in(mid, 0).map_or(0.35, |(up, _)| {
                    eval_rgb(graph, &find_in, up, u, v, ndv, 0)[0]
                });
                (base, emiss, rough.clamp(0.08, 0.95))
            } else {
                ([0.4, 0.6, 0.9], [0.0; 3], 0.35)
            };

            let spec_k = (1.0 - rough) * 0.7;
            let rgb = [
                (base[0] * light + emiss[0] * 0.55 + spec * spec_k).clamp(0.0, 1.0),
                (base[1] * light + emiss[1] * 0.55 + spec * spec_k).clamp(0.0, 1.0),
                (base[2] * light + emiss[2] * 0.55 + spec * spec_k).clamp(0.0, 1.0),
            ];
            rgba[idx] = (rgb[0] * 255.0) as u8;
            rgba[idx + 1] = (rgb[1] * 255.0) as u8;
            rgba[idx + 2] = (rgb[2] * 255.0) as u8;
            rgba[idx + 3] = 255;
        }
    }

    let ramp_muted = graph
        .nodes
        .values()
        .find(|n| n.data.kind == ShaderKind::ColorRamp)
        .is_some_and(|n| n.muted);
    let ramp_line = if ramp_muted {
        "  // Color Ramp MUTED (bypassing scalar noise -> vec3)\n  let ramp = vec3<f32>(noise);"
    } else {
        "  let ramp = irid_ramp(noise, u_hue_shift, u_saturation);"
    };
    let wgsl = format!(
        "@fragment\nfn fs_main(in: VertexOut) -> @location(0) vec4<f32> {{\n  let uv = in.uv * 3.60 + vec2(u_time * 0.35);\n  let noise = fbm(uv, 4u, 0.55);\n  let smp = textureSample(t_plasma, s_lin, uv);\n  let rim = pow(1.0 - dot(in.n, in.v), 2.80);\n{ramp_line}\n  let emiss = mix(ramp, smp.rgb, rim);\n  let lit = pbr_brdf(ramp, clamp(noise, 0.08, 0.95), rim, in.n, in.v);\n  return vec4<f32>(lit + emiss * 0.55, 1.0);\n}}\n// Active nodes: {}, edges: {}",
        graph.nodes.len(),
        graph.edges.len(),
    );
    (rgba, wgsl)
}

#[cfg(test)]
mod tests {
    use jellyflow::CommitError;

    use super::*;

    #[test]
    fn rename_preserves_a_concurrent_title_change() {
        let mut scene = ShaderScene::new();
        let id = scene.color_ramp_node;
        scene.start_rename(id);
        scene.rename.as_mut().unwrap().draft_mut().push('!');
        scene
            .store
            .update_node_data(id, |card| card.title = "Updated".into())
            .unwrap();
        scene.commit_rename(true);
        assert_eq!(scene.store.graph().nodes[&id].data.title, "Updated");
        assert!(scene.rename.is_none());
    }

    #[test]
    fn splice_prefers_free_ports_and_rejects_replacing_an_unrelated_wire() {
        let mut graph = ShaderGraph::new();
        let mut math = |title| {
            let (node, ports) = ShaderScene::make_math_node(
                ShaderKind::Multiply,
                title,
                CanvasPoint::default(),
                None,
            );
            let node = graph.add_node(node);
            (node, ports.map(|port| graph.add_port(port)))
        };
        let (upstream, [_, upstream_out]) = math("Upstream");
        let (downstream, [downstream_in, _]) = math("Downstream");
        let (feeder, [_, feeder_out]) = math("Feeder");
        let (insert, [occupied, output]) = math("Insert");
        let free = graph.add_port(Port::with_data(
            insert,
            "spare",
            PortDirection::In,
            ShaderPort {
                label: "Spare".to_owned(),
                ty: PortType::Float,
                slot: 1,
            },
        ));
        let original = graph.add_edge(Edge::between_ports(
            upstream,
            upstream_out,
            downstream,
            downstream_in,
        ));
        let existing = graph.add_edge(Edge::between_ports(feeder, feeder_out, insert, occupied));
        let mut store = ShaderStore::new(graph)
            .with_policy(GraphPolicy::dag())
            .with_connection_validator(validate_shader_connection);
        let before = store.graph().edges.clone();
        let splice = |input| GraphChange::SpliceNodeOntoEdge {
            edge: original,
            node: insert,
            in_anchor: EdgeAnchor::Port(input),
            out_anchor: EdgeAnchor::Port(output),
            allow_replace_existing: false,
        };
        let mut canvas = FlowCanvasState::default();
        let rejected = canvas.engine.command(&mut store, vec![splice(occupied)]);
        assert!(
            matches!(rejected, ApplyOutcome::Rejected(CommitError::SpliceWouldReplaceEdge { existing_edge }) if existing_edge == existing)
        );
        assert_eq!(store.graph().edges, before);
        assert!(!store.undo());

        assert_eq!(
            resolve_shader_splice(&store, original, insert),
            Some((EdgeAnchor::Port(free), EdgeAnchor::Port(output)))
        );
        let request = |roots, payload| {
            DropRequest::new(
                jellyflow::DropPreview::new(
                    DropIntent::SpliceEdge {
                        edge: original,
                        canvas_pos: CanvasPoint::new(240., 120.),
                    },
                    None,
                    None,
                ),
                roots,
                Vec::new(),
                CanvasPoint::default(),
                CanvasPoint::default(),
                payload,
                jellyflow::ChangeBatch::default(),
            )
        };
        let committed = ShaderScene::handle_drop(&mut store, request(vec![insert], None), None);
        assert!(
            matches!(committed, DropCommitOutcome::Committed { receipt, semantic_completed: true }
            if receipt.delta.removed_edges == [original])
        );
        assert_eq!(store.graph().edges[&existing], before[&existing]);
        assert_eq!(store.graph().edges.len(), 3);
        assert!(store.undo());
        assert_eq!(store.graph().edges, before);
        let graph = store.graph().clone();
        let external =
            ShaderScene::handle_drop(&mut store, request(vec![], Some("inv".into())), None);
        assert!(
            matches!(external, DropCommitOutcome::Committed { receipt, semantic_completed: true }
            if receipt.delta.added_nodes.len() == 1 && receipt.delta.removed_edges == [original])
        );
        assert!(store.undo());
        assert_eq!(store.graph().edges, graph.edges);
        assert_eq!(store.graph().nodes.len(), graph.nodes.len());
        assert_eq!(store.graph().ports.len(), graph.ports.len());
        assert!(!store.can_undo());
    }

    #[test]
    fn external_splice_rolls_back_on_incompatible_wire() {
        let (mut store, _) = build_seed_shader_store();
        let edge = store
            .graph()
            .edges
            .values()
            .find(|edge| {
                let port = edge.source_anchor.port_id().unwrap();
                store.graph().ports[&port].data.ty == PortType::Texture2D
            })
            .unwrap()
            .id;
        let before = store.revisions();
        let request = DropRequest::new(
            jellyflow::DropPreview::new(
                DropIntent::SpliceEdge {
                    edge,
                    canvas_pos: CanvasPoint::new(200., 140.),
                },
                None,
                None,
            ),
            vec![],
            vec![],
            CanvasPoint::default(),
            CanvasPoint::default(),
            Some("mul".into()),
            jellyflow::ChangeBatch::default(),
        );
        let outcome = ShaderScene::handle_drop(&mut store, request, None);
        assert!(
            matches!(outcome, DropCommitOutcome::Rejected(_)),
            "{outcome:?}"
        );
        assert_eq!(store.revisions(), before);
        assert!(store.graph().edges.contains_key(&edge));
        assert!(!store.can_undo());
    }
}
