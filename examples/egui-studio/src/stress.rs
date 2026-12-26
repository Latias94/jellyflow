use std::collections::BTreeSet;

use egui::{Align2, Color32, FontId, RichText, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use jellyflow::{
    ApplyOutcome, CanvasEffects, CanvasEvent, CanvasPoint, CanvasProfile, CanvasSize, Edge,
    EdgeKind, EdgeRoute, EmphasisMode, Graph, GraphStore, Node, NodeEmphasis, NodeLod, ViewSize,
    ViewportTransition, ZoomRange,
};
use jellyflow_egui::{
    CanvasTheme, EdgeStyle, EdgeStyleTarget, FlowCanvasCallbacks, FlowCanvasState,
    MiniMapNodeStyle, MiniMapNodeTarget, MiniMapPlacement, NodeRenderContext,
};
use jellyflow_layout::{
    GridOptions, LayoutAlgorithm, LayoutGeometry, LayoutRequest, LayoutScratch, LayoutSpacing,
    apply_stamped_layout_to_engine, layout_stamped_with_scratch,
};

#[derive(Debug, Clone)]
pub struct StressCard {
    pub title: String,
    pub cluster: u8,
}

impl StressCard {
    pub fn color(&self) -> Color32 {
        const PALETTE: [Color32; 8] = [
            Color32::from_rgb(86, 152, 252),
            Color32::from_rgb(66, 206, 152),
            Color32::from_rgb(246, 174, 68),
            Color32::from_rgb(184, 122, 255),
            Color32::from_rgb(246, 102, 138),
            Color32::from_rgb(76, 206, 236),
            Color32::from_rgb(154, 214, 78),
            Color32::from_rgb(248, 138, 86),
        ];
        PALETTE[(self.cluster as usize) % PALETTE.len()]
    }
}

pub struct StressScene {
    pub store: GraphStore<StressCard, (), ()>,
    pub canvas: FlowCanvasState,
    pub count: usize,
    pub filter_cluster: Option<u8>,
    pub status: String,
    last_visible_nodes: usize,
    initial_fit_done: bool,
    layout_scratch: LayoutScratch,
}

impl StressScene {
    pub fn new(count: usize) -> Self {
        let store = build_stress_graph(count);
        let appearance = crate::canvas_appearance()
            .with_theme(CanvasTheme::dark())
            .with_background(jellyflow::CanvasBackground::legacy_dots(28.))
            .with_minimap_style(CanvasTheme::floating_minimap_dark());
        let mut profile = CanvasProfile::workflow();
        profile.camera.zoom_range = ZoomRange::new(0.04, profile.camera.zoom_range.max());
        profile.scene.minimap.placement = MiniMapPlacement::BottomRight;
        profile.scene.minimap.size = ViewSize::new(170.0, 104.0);
        profile.scene.compact_zoom = Some(0.55);
        profile.scene.overview_zoom = Some(0.26);
        let canvas = FlowCanvasState::new(profile).with_appearance(appearance);

        Self {
            store,
            canvas,
            count,
            filter_cluster: None,
            status: format!("Loaded {count} nodes with spatial culling + 3-tier Semantic LOD."),
            last_visible_nodes: 0,
            initial_fit_done: false,
            layout_scratch: LayoutScratch::default(),
        }
    }

    pub fn reflow_card_grid(&mut self) -> bool {
        let store = &mut self.store;
        let scratch = &mut self.layout_scratch;
        let result = self.canvas.with_engine_effects(|engine| {
            engine.sync(store);
            let geometry = LayoutGeometry::from_view(store, engine.view());
            let mut grid = GridOptions::default();
            grid.spacing = LayoutSpacing {
                nodesep: 26.0,
                ranksep: 32.0,
                edgesep: 16.0,
            };
            let request = LayoutRequest::new(LayoutAlgorithm::Grid(grid))
                .with_geometry(geometry)
                .with_edge_routes(false);
            match layout_stamped_with_scratch(store, &request, Some(engine), scratch)
                .and_then(|stamped| apply_stamped_layout_to_engine(engine, store, &stamped, false))
            {
                Ok(report) => (Ok(report.apply_outcome), report.effects),
                Err(error) => (Err(error), CanvasEffects::default()),
            }
        });
        match result {
            Ok(ApplyOutcome::Applied(_)) => {
                let _ =
                    self.canvas
                        .fit_view(&self.store, 36.0, Some(ViewportTransition::millis(220)));
                self.status = format!("CardGrid reflowed {} nodes.", self.count);
                true
            }
            Ok(ApplyOutcome::Noop) => {
                self.status = format!("CardGrid already packed ({} nodes).", self.count);
                false
            }
            Ok(ApplyOutcome::Rejected(error)) => {
                self.status = error.to_string();
                false
            }
            Ok(_) => false,
            Err(error) => {
                self.status = error.to_string();
                false
            }
        }
    }

    pub fn rebuild(&mut self, count: usize) {
        self.count = count;
        self.store = build_stress_graph(count);
        self.filter_cluster = None;
        self.canvas.set_emphasis_mode(EmphasisMode::None);
        self.canvas.engine.sync(&self.store);
        self.initial_fit_done = self.canvas.fit_view(&self.store, 36.0, None);
        self.status = format!(
            "Rebuilt {count}-node graph ({} edges).",
            self.store.graph().edges.len()
        );
    }

    pub(crate) fn set_zoom_preset(&mut self, zoom: f32) {
        let target_cluster = self.filter_cluster.unwrap_or(0);
        let mut min_x = f32::INFINITY;
        let mut min_y = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut max_y = f32::NEG_INFINITY;
        for n in self.store.graph().nodes.values() {
            if n.data.cluster == target_cluster {
                min_x = min_x.min(n.pos.x);
                min_y = min_y.min(n.pos.y);
                max_x = max_x.max(n.pos.x + 148.0);
                max_y = max_y.max(n.pos.y + 58.0);
            }
        }
        let center = if min_x.is_finite() {
            CanvasPoint::new((min_x + max_x) * 0.5, (min_y + max_y) * 0.5)
        } else {
            CanvasPoint::default()
        };
        if self
            .canvas
            .center_on(center, zoom, Some(ViewportTransition::millis(220)))
        {
            let lod = self
                .canvas
                .engine
                .profile()
                .scene
                .layout_options(ViewSize::default())
                .resolve_lod(zoom);
            self.status = format!(
                "Centered on Cluster #{target_cluster} at {:.0}% ({lod:?} LOD).",
                zoom * 100.0
            );
        }
    }

    pub fn ui_toolbar(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            for &n in &[500usize, 2_000, 5_000] {
                if ui
                    .selectable_label(self.count == n, format!("{n} nodes"))
                    .clicked()
                {
                    self.rebuild(n);
                }
            }
            ui.separator();
            if ui.button("Fit All").clicked() {
                let _ =
                    self.canvas
                        .fit_view(&self.store, 36.0, Some(ViewportTransition::millis(220)));
            }
            if ui.button("100% Full LOD").clicked() {
                self.set_zoom_preset(1.0);
            }
            if ui.button("38% Compact").clicked() {
                self.set_zoom_preset(0.38);
            }
            if ui.button("16% Overview").clicked() {
                self.set_zoom_preset(0.16);
            }
            ui.separator();
            let filter = self.filter_cluster.map_or_else(
                || "Cluster: All".to_owned(),
                |cluster| format!("Cluster #{cluster}"),
            );
            if ui.button(filter).clicked() {
                let next = match self.filter_cluster {
                    None => Some(0),
                    Some(c) if c < 7 => Some(c + 1),
                    _ => None,
                };
                self.filter_cluster = next;
                if let Some(c) = next {
                    let matched: BTreeSet<_> = self
                        .store
                        .graph()
                        .nodes
                        .iter()
                        .filter(|(_, n)| n.data.cluster == c)
                        .map(|(&id, _)| id)
                        .collect();
                    self.canvas
                        .set_emphasis_mode(EmphasisMode::custom_nodes(matched));
                    self.status =
                        format!("Emphasized cluster #{c} via EmphasisMode::custom_nodes.");
                } else {
                    self.canvas.set_emphasis_mode(EmphasisMode::None);
                    self.status = "Cleared cluster emphasis.".to_owned();
                }
            }
            if ui.button("CardGrid Reflow").clicked() {
                self.reflow_card_grid();
            }
            ui.separator();
            let zoom = self.canvas.engine.viewport().zoom;
            let lod = self
                .canvas
                .engine
                .profile()
                .scene
                .layout_options(ViewSize::default())
                .resolve_lod(zoom);
            ui.label(
                RichText::new(format!(
                    "{}/{} vis · {:?} {:.0}%",
                    self.last_visible_nodes,
                    self.store.graph().nodes.len(),
                    lod,
                    zoom * 100.0,
                ))
                .monospace()
                .weak(),
            );
        });
    }

    pub fn ui_canvas(&mut self, ui: &mut Ui) {
        let theme = &self.canvas.appearance.theme;
        let contrast = *theme == *crate::lab::AAA_DARK;
        // Keep the right-hand cluster counts clear of the minimap.
        let text_color = theme.surface.ink;
        let flow_color = theme.edges.flow;
        let mut scene = self.canvas.engine.profile().scene;
        let placement = if scene.offscreen_indicators == jellyflow::OffscreenIndicatorPolicy::Off {
            MiniMapPlacement::BottomRight
        } else {
            MiniMapPlacement::BottomLeft
        };
        if scene.minimap.placement != placement {
            scene.minimap.placement = placement;
            self.canvas.set_scene_settings(scene);
        }
        let mut draw_node = |ui: &mut Ui,
                             store: &GraphStore<StressCard, (), ()>,
                             nc: &mut NodeRenderContext<'_>| {
            let Some(node) = store.graph().nodes.get(&nc.item.id) else {
                return;
            };
            nc.set_accessible_label(format!(
                "{} (Cluster #{})",
                node.data.title, node.data.cluster
            ));
            let col = node.data.color();
            let highlight = nc.item.selected || nc.item.hovered;
            let alpha = if nc.emphasis() == NodeEmphasis::Dimmed && !highlight {
                0.22
            } else {
                1.0
            };
            let outline = if highlight {
                Stroke::new(2.0, Color32::WHITE)
            } else {
                Stroke::new(1.0, col.gamma_multiply(alpha))
            };
            let size = vec2(
                nc.item.screen_size.width.max(4.0),
                nc.item.screen_size.height.max(4.0),
            );
            let (rect, _) = ui.allocate_exact_size(size, Sense::hover());

            match nc.item.lod {
                NodeLod::Overview => {
                    ui.painter()
                        .rect_filled(rect, 2, col.gamma_multiply(alpha * 0.88));
                    if highlight {
                        ui.painter()
                            .rect_stroke(rect, 2, outline, StrokeKind::Outside);
                    }
                }
                NodeLod::Compact => {
                    ui.painter().rect(
                        rect,
                        4,
                        Color32::from_rgb(30, 35, 48).gamma_multiply(alpha),
                        outline,
                        StrokeKind::Inside,
                    );
                    let pill = egui::Rect::from_min_size(
                        rect.left_top() + vec2(3.0, rect.height() * 0.2),
                        vec2(3.0, (rect.height() * 0.6).max(3.0)),
                    );
                    ui.painter().rect_filled(pill, 2, col.gamma_multiply(alpha));
                    if rect.height() >= 14.0 {
                        ui.painter()
                            .with_clip_rect(rect.shrink2(vec2(4.0, 0.0)))
                            .text(
                                pos2(rect.left() + 9.0, rect.center().y),
                                Align2::LEFT_CENTER,
                                &node.data.title,
                                FontId::proportional((rect.height() * 0.36).clamp(7.0, 10.0)),
                                Color32::from_rgb(228, 234, 246).gamma_multiply(alpha),
                            );
                    }
                }
                NodeLod::Full => {
                    let z = nc.zoom;
                    ui.painter().rect(
                        rect,
                        6,
                        Color32::from_rgb(28, 33, 46).gamma_multiply(alpha),
                        outline,
                        StrokeKind::Inside,
                    );
                    let bar = egui::Rect::from_min_size(
                        rect.left_top() + vec2(8.0 * z, 6.0 * z),
                        vec2((rect.width() - 16.0 * z).max(4.0), (3.0 * z).max(2.0)),
                    );
                    ui.painter().rect_filled(bar, 2, col.gamma_multiply(alpha));
                    ui.painter().text(
                        rect.left_top() + vec2(8.0 * z, 14.0 * z),
                        Align2::LEFT_TOP,
                        &node.data.title,
                        FontId::proportional((11.5 * z).max(6.0)),
                        (if contrast {
                            text_color
                        } else {
                            Color32::from_rgb(236, 240, 248)
                        })
                        .gamma_multiply(alpha),
                    );
                    ui.painter().text(
                        rect.left_top() + vec2(8.0 * z, 32.0 * z),
                        Align2::LEFT_TOP,
                        format!("Cluster #{}", node.data.cluster),
                        FontId::proportional((9.5 * z).max(5.5)),
                        (if contrast { flow_color } else { col }).gamma_multiply(alpha),
                    );
                }
            }
        };

        let mut edge_style =
            |_: &GraphStore<StressCard, (), ()>, target: EdgeStyleTarget| match target {
                EdgeStyleTarget::Edge { item, .. } if item.kind == EdgeKind::Reference => {
                    EdgeStyle::default()
                        .with_color(Color32::from_rgb(138, 112, 206))
                        .with_width(1.2)
                }
                _ => EdgeStyle::default().with_width(1.4),
            };

        let mut minimap_style = |store: &GraphStore<StressCard, (), ()>,
                                 target: MiniMapNodeTarget| {
            store
                .graph()
                .nodes
                .get(&target.node)
                .map(|n| MiniMapNodeStyle::default().with_fill(n.data.color()))
                .unwrap_or_default()
        };

        let mut callbacks = FlowCanvasCallbacks::new(&mut draw_node);
        callbacks.edge_style = Some(&mut edge_style);
        callbacks.minimap_style = Some(&mut minimap_style);

        let response = self.canvas.show(ui, &mut self.store, &mut callbacks);
        for event in &response.events {
            if let CanvasEvent::ConnectHandleClicked { node, side, .. } = event {
                let title = self
                    .store
                    .graph()
                    .nodes
                    .get(node)
                    .map_or("node", |n| n.data.title.as_str());
                self.status = format!(
                    "Connect handle clicked ({side:?}) on \"{title}\" — drag to wire, or bind quick-create."
                );
            }
        }
        let prev_vis = self.last_visible_nodes;
        self.last_visible_nodes = response.stats.mounted_nodes;

        if !self.initial_fit_done {
            self.initial_fit_done = self.canvas.fit_view(&self.store, 36.0, None);
        }
        if !self
            .canvas
            .sync_host_mutations(ui.ctx(), &self.store, "Update stress canvas")
            && prev_vis != self.last_visible_nodes
        {
            ui.ctx().request_repaint();
        }
    }
}

fn build_stress_graph(count: usize) -> GraphStore<StressCard, (), ()> {
    let mut g: Graph<StressCard, (), ()> = Graph::new();
    let clusters = 8usize;
    let per_cluster = count.div_ceil(clusters);
    let cols_per_cluster = (per_cluster as f32).sqrt().ceil().max(1.0) as usize;
    let cluster_w = cols_per_cluster as f32 * 185.0 + 180.0;
    let cluster_rows = per_cluster.div_ceil(cols_per_cluster);
    let cluster_h = cluster_rows as f32 * 96.0 + 180.0;

    let mut ids = Vec::with_capacity(count);
    for i in 0..count {
        let cluster = i / per_cluster;
        let local = i % per_cluster;
        let cx = (cluster % 4) as f32 * cluster_w;
        let cy = (cluster / 4) as f32 * cluster_h;
        let lx = (local % cols_per_cluster) as f32 * 185.0;
        let ly = (local / cols_per_cluster) as f32 * 96.0;
        let node = Node::new(
            "stress",
            CanvasPoint::new(cx + lx, cy + ly),
            StressCard {
                title: format!("Node #{:04}", i + 1),
                cluster: (cluster % 8) as u8,
            },
        )
        .with_fixed_size(CanvasSize::new(148.0, 58.0));
        let id = g.add_node(node.with_id(jellyflow::NodeId::from_u64(i as u64 + 1)));
        if local > 0 && !local.is_multiple_of(3) {
            let parent = ids[i - 1];
            let mut e = Edge::between_nodes(parent, id).with_route(EdgeRoute::Straight);
            e.kind = EdgeKind::Structural;
            g.add_edge(e.with_id(jellyflow::EdgeId::from_u64(i as u64 + 1)));
        } else if i >= per_cluster && local == 0 {
            let bridge = ids[i - per_cluster];
            let mut e = Edge::between_nodes(bridge, id).with_route(EdgeRoute::reference_link());
            e.kind = EdgeKind::Reference;
            g.add_edge(e.with_id(jellyflow::EdgeId::from_u64(i as u64 + 1)));
        }
        ids.push(id);
    }
    GraphStore::new(g)
}
