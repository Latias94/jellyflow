use std::collections::BTreeMap;

use jellyflow::{
    CanvasPoint, CanvasRect, CanvasSize, EdgeId, EdgeRoute, GraphChange, GraphSource, NodeId,
    PortDirection, PortId, ViewPoint, WireDrop, model::normalized_origin,
};
use jellyflow_layout::{
    DistributeAxis, GroupPadding, LayoutDirection, LayoutOptions, NodeAlignment, align_nodes,
    distribute_nodes, group_bounds_for_nodes, layout_dag,
};
use jellyflow_open_gpui::{
    CanvasContextMenuEvent, CanvasControlsConfig, ContextMenuTarget, GraphCanvas, GraphTheme,
    InputPreset, MiniMapConfig, ThemeProvider,
};
use open_gpui::{
    App, AppContext, Bounds, Context, Entity, Focusable, InteractiveElement, IntoElement,
    KeyDownEvent, MouseButton, ParentElement, Render, ScrollWheelIntent, Styled, WeakEntity,
    Window, WindowBounds, WindowOptions, div, px, size,
};
use open_gpui_ui_components::gpui_adapter::TextInputController;
use open_gpui_ui_components::prelude::{Sizable, Size};
use open_gpui_ui_components::theme::{ThemeResolver, set_app_theme_mode};
use open_gpui_ui_components::{Activation, Button, ButtonVariant, TextInput, ThemeMode};

use crate::nodes::{
    ShowcaseRegistry, ShowcaseStore, build_registry, edge_style_for_signal,
    instantiate_showcase_node, make_group_frame, shader_demo_store, signal_type_for_kind,
    workflow_demo_store,
};

type MenuAction = Box<dyn Fn(&mut ShowcaseApp, &mut Window, &mut Context<ShowcaseApp>)>;

struct PaletteMatches {
    existing: Vec<(NodeId, String)>,
    spawn_defs: Vec<(String, String)>,
}

fn on_btn<T: 'static>(
    weak: WeakEntity<T>,
    f: impl Fn(&mut T, &mut Window, &mut Context<T>) + 'static,
) -> impl Fn(Activation, &mut Window, &mut App) + 'static {
    move |_, window, cx| {
        if let Some(entity) = weak.upgrade() {
            entity.update(cx, |this, cx| f(this, window, cx));
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DemoMode {
    Shader,
    Workflow,
}

impl DemoMode {
    pub fn parse<I, S>(args: I) -> Result<Self, String>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let mut mode = Self::Shader;
        for arg in args {
            match arg.as_ref() {
                "--workflow" => mode = Self::Workflow,
                unknown => return Err(format!("unknown argument: {unknown}")),
            }
        }
        Ok(mode)
    }
}

/// Complete interactive showcase shell: toolbar + strongly typed canvas + dropped-wire quick-spawn
/// + full 4-target context menu (Background / Node / Edge / Port).
pub struct ShowcaseApp {
    mode: DemoMode,
    dark_mode: bool,
    snap_to_grid: bool,
    spawn_counter: usize,
    registry: ShowcaseRegistry,
    store: Entity<ShowcaseStore>,
    canvas: Entity<GraphCanvas<ShowcaseStore>>,
    wire_drop: Option<WireDrop>,
    context_menu: Option<CanvasContextMenuEvent>,
    palette_open: bool,
    palette_query: String,
    palette_input: Entity<TextInputController>,
}

impl ShowcaseApp {
    #[must_use]
    pub fn new(mode: DemoMode, cx: &mut Context<Self>) -> Self {
        let registry = build_registry();
        let store = cx.new(|_| match mode {
            DemoMode::Shader => shader_demo_store(&registry),
            DemoMode::Workflow => workflow_demo_store(&registry),
        });
        let canvas = Self::build_canvas(mode, store.clone(), registry.clone(), cx);
        let palette_input = cx.new(TextInputController::new);
        Self {
            mode,
            dark_mode: true,
            snap_to_grid: false,
            spawn_counter: 0,
            registry,
            store,
            canvas,
            wire_drop: None,
            context_menu: None,
            palette_open: false,
            palette_query: String::new(),
            palette_input,
        }
    }

    #[must_use]
    pub fn canvas(&self) -> &Entity<GraphCanvas<ShowcaseStore>> {
        &self.canvas
    }

    #[must_use]
    pub fn store(&self) -> &Entity<ShowcaseStore> {
        &self.store
    }

    #[must_use]
    pub const fn is_palette_open(&self) -> bool {
        self.palette_open
    }

    #[must_use]
    pub const fn has_context_menu(&self) -> bool {
        self.context_menu.is_some()
    }

    pub fn toggle_theme(&mut self, cx: &mut Context<Self>) {
        self.dark_mode = !self.dark_mode;
        let mode = if self.dark_mode {
            ThemeMode::Dark
        } else {
            ThemeMode::Light
        };
        let _ = set_app_theme_mode(cx, mode);
        cx.notify();
    }

    pub fn toggle_grid_snap(&mut self, cx: &mut Context<Self>) {
        self.snap_to_grid = !self.snap_to_grid;
        let grid = self.snap_to_grid.then_some(CanvasSize::new(24.0, 24.0));
        self.canvas.update(cx, |canvas, cx| {
            canvas.set_grid_snap(grid, cx);
        });
        cx.notify();
    }

    fn build_canvas(
        mode: DemoMode,
        store: Entity<ShowcaseStore>,
        registry: ShowcaseRegistry,
        cx: &mut Context<Self>,
    ) -> Entity<GraphCanvas<ShowcaseStore>> {
        let weak_wire = cx.weak_entity();
        let weak_menu = cx.weak_entity();
        let preset = match mode {
            DemoMode::Shader => InputPreset::Blueprint,
            DemoMode::Workflow => InputPreset::Dify,
        };
        cx.new(|cx| {
            GraphCanvas::new(store, registry, cx)
                .with_theme_provider(ThemeProvider::ui_components())
                .with_input_preset(preset)
                .with_fit_on_first_frame(true)
                .with_minimap(MiniMapConfig::default())
                .with_controls(CanvasControlsConfig::default())
                .with_edge_style_resolver(edge_style_for_signal)
                .with_on_wire_drop(move |drop, _, cx| {
                    if let Some(app) = weak_wire.upgrade() {
                        app.update(cx, |this, cx| {
                            this.context_menu = None;
                            this.palette_open = false;
                            this.wire_drop = Some(drop);
                            cx.notify();
                        });
                    }
                })
                .with_on_context_menu(move |event, _, cx| {
                    if let Some(app) = weak_menu.upgrade() {
                        app.update(cx, |this, cx| {
                            this.wire_drop = None;
                            this.palette_open = false;
                            this.context_menu = Some(event);
                            cx.notify();
                        });
                    }
                })
        })
    }

    fn switch_mode(&mut self, mode: DemoMode, cx: &mut Context<Self>) {
        if self.mode == mode {
            return;
        }
        self.mode = mode;
        self.wire_drop = None;
        self.context_menu = None;
        self.palette_open = false;
        self.palette_query.clear();
        self.spawn_counter = 0;
        let next_store = match mode {
            DemoMode::Shader => shader_demo_store(&self.registry),
            DemoMode::Workflow => workflow_demo_store(&self.registry),
        };
        self.store = cx.new(|_| next_store);
        self.canvas = Self::build_canvas(mode, self.store.clone(), self.registry.clone(), cx);
        if self.snap_to_grid {
            self.canvas.update(cx, |canvas, cx| {
                canvas.set_grid_snap(Some(CanvasSize::new(24.0, 24.0)), cx);
            });
        }
        cx.notify();
    }

    fn spawn_node_at(&mut self, pos: CanvasPoint, cx: &mut Context<Self>) {
        let kind = match self.mode {
            DemoMode::Shader => "shader.multiply",
            DemoMode::Workflow => "workflow.llm",
        };
        if let Some((node, ports)) = instantiate_showcase_node(&self.registry, kind, pos) {
            self.store.update(cx, |s, cx| {
                let _ = s.add_node_with_ports(node, ports);
                cx.notify();
            });
        }
    }

    fn viewport_center_canvas(&mut self, cx: &App) -> CanvasPoint {
        let canvas = self.canvas.read(cx);
        let vp = canvas.viewport();
        let sz = canvas.viewport_size();
        let offset = (self.spawn_counter % 8) as f32 * 28.0;
        self.spawn_counter += 1;
        let base_view = if sz.is_positive_finite() {
            ViewPoint::new(sz.width * 0.5 + offset, sz.height * 0.5 + offset)
        } else {
            ViewPoint::new(420.0 + offset, 260.0 + offset)
        };
        vp.canvas_point_at_screen(base_view)
            .unwrap_or(CanvasPoint::new(260.0 + offset, 260.0 + offset))
    }

    fn spawn_kind_centered(&mut self, kind: &str, cx: &mut Context<Self>) {
        if kind == "common.group" {
            self.group_selected_or_spawn(None, cx);
            return;
        }
        let pos = self.viewport_center_canvas(cx);
        if let Some((node, ports)) = instantiate_showcase_node(&self.registry, kind, pos) {
            self.store.update(cx, |s, cx| {
                let _ = s.add_node_with_ports(node, ports);
                cx.notify();
            });
        }
    }

    fn toggle_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.palette_open = !self.palette_open;
        if self.palette_open {
            self.wire_drop = None;
            self.context_menu = None;
            self.palette_query.clear();
            self.palette_input
                .update(cx, |ctrl, cx| ctrl.set_value("", cx));
            self.palette_input
                .read(cx)
                .focus_handle(cx)
                .focus(window, cx);
        } else {
            self.canvas.read(cx).focus_handle(cx).focus(window, cx);
        }
        cx.notify();
    }

    fn spawn_centered_node(&mut self, cx: &mut Context<Self>) {
        let pos = self.viewport_center_canvas(cx);
        self.spawn_node_at(pos, cx);
    }

    fn group_nodes_or_spawn(
        &mut self,
        explicit_nodes: Option<Vec<NodeId>>,
        fallback_pos: Option<CanvasPoint>,
        cx: &mut Context<Self>,
    ) {
        let targets: Vec<NodeId> = explicit_nodes
            .unwrap_or_else(|| self.canvas.read(cx).selection().nodes.into_iter().collect())
            .into_iter()
            .filter(|id| {
                self.store
                    .read(cx)
                    .graph()
                    .nodes
                    .get(id)
                    .is_some_and(|n| !n.group)
            })
            .collect();
        let measured = self.canvas.read(cx).measured_node_sizes();
        let bounds = if !targets.is_empty() {
            group_bounds_for_nodes(
                self.store.read(cx),
                targets,
                &measured,
                CanvasSize::new(220.0, 120.0),
                GroupPadding::default(),
            )
        } else {
            let origin = fallback_pos.unwrap_or_else(|| {
                let c = self.viewport_center_canvas(cx);
                CanvasPoint::new(c.x - 190.0, c.y - 120.0)
            });
            Some(CanvasRect::new(origin, CanvasSize::new(380.0, 240.0)))
        };
        let Some(bounds) = bounds else {
            return;
        };
        let hue = match self.mode {
            DemoMode::Shader => 0.54,
            DemoMode::Workflow => 0.75,
        };
        let frame = make_group_frame(bounds, "Section Group", hue);
        self.store.update(cx, |s, cx| {
            let _ = s.add_node_with_ports(frame, []);
            cx.notify();
        });
    }

    fn group_selected_or_spawn(
        &mut self,
        fallback_pos: Option<CanvasPoint>,
        cx: &mut Context<Self>,
    ) {
        self.group_nodes_or_spawn(None, fallback_pos, cx);
    }

    fn align_selection(&mut self, alignment: NodeAlignment, cx: &mut Context<Self>) {
        let selected: Vec<NodeId> = self.canvas.read(cx).selection().nodes.into_iter().collect();
        let measured = self.canvas.read(cx).measured_node_sizes();
        if let Some(change) = align_nodes(
            self.store.read(cx),
            selected,
            alignment,
            &measured,
            CanvasSize::new(220.0, 120.0),
        ) {
            self.canvas
                .update(cx, |c, cx| c.apply_changes(&[change], cx));
        }
    }

    fn distribute_selection(&mut self, axis: DistributeAxis, cx: &mut Context<Self>) {
        let selected: Vec<NodeId> = self.canvas.read(cx).selection().nodes.into_iter().collect();
        let measured = self.canvas.read(cx).measured_node_sizes();
        if let Some(change) = distribute_nodes(
            self.store.read(cx),
            selected,
            axis,
            &measured,
            CanvasSize::new(220.0, 120.0),
        ) {
            self.canvas
                .update(cx, |c, cx| c.apply_changes(&[change], cx));
        }
    }

    fn set_edge_route(&mut self, edge: EdgeId, route: EdgeRoute, cx: &mut Context<Self>) {
        self.canvas.update(cx, |c, cx| {
            c.apply_changes(&[GraphChange::SetEdgeRoute { edge, route }], cx);
        });
    }

    fn disconnect_port(&mut self, port: PortId, cx: &mut Context<Self>) {
        let mut edges = Vec::new();
        self.store
            .read(cx)
            .for_each_port_edge(port, &mut |eid| edges.push(eid));
        if !edges.is_empty() {
            self.canvas.update(cx, |c, cx| {
                c.apply_changes(
                    &[GraphChange::Delete {
                        nodes: Vec::new(),
                        edges,
                    }],
                    cx,
                );
            });
        }
    }

    fn duplicate_selected(&mut self, cx: &mut Context<Self>) {
        self.canvas.update(cx, |canvas, cx| {
            canvas.duplicate_selection(cx);
        });
    }

    fn spawn_from_wire(&mut self, kind: &str, cx: &mut Context<Self>) {
        let Some(drop) = self.wire_drop.take() else {
            return;
        };
        let from_signal = self
            .store
            .read(cx)
            .graph()
            .ports
            .get(&drop.from_port)
            .map(|p| p.data);
        let spawn_pos = match drop.from_direction {
            PortDirection::In => {
                CanvasPoint::new(drop.canvas_pos.x - 240.0, drop.canvas_pos.y - 40.0)
            }
            PortDirection::Out => CanvasPoint::new(drop.canvas_pos.x, drop.canvas_pos.y - 36.0),
        };
        let Some((node, ports)) = instantiate_showcase_node(&self.registry, kind, spawn_pos) else {
            return;
        };
        let compatible_port = ports
            .iter()
            .find(|p| {
                p.direction != drop.from_direction && from_signal.is_none_or(|sig| p.data == sig)
            })
            .map(|p| p.id);
        let smooth_step_edge = self.mode == DemoMode::Workflow;

        // Single atomic transaction -> 1 undo step removes both node and wire!
        self.store.update(cx, |store, cx| {
            let _ = store.transaction(|tx| {
                tx.add_node_with_ports(node, ports)?;
                if let Some(target_port) = compatible_port
                    && let Ok((edge_id, _)) = tx.connect(drop.from_port, target_port)
                    && smooth_step_edge
                {
                    let _ = tx.set_edge_route(edge_id, EdgeRoute::smooth_step());
                }
                Ok(())
            });
            cx.notify();
        });
        cx.notify();
    }

    /// Runs DAG auto-layout on non-group nodes and atomically resizes/repositions existing
    /// `GroupFrame` backdrops to re-wrap their contained members in a single undo step.
    pub fn run_auto_layout(&mut self, cx: &mut Context<Self>) {
        let measured = self.canvas.read(cx).measured_node_sizes();
        let group_members: Vec<(NodeId, Vec<NodeId>)> = {
            let store = self.store.read(cx);
            let canvas = self.canvas.read(cx);
            store
                .graph()
                .nodes
                .values()
                .filter(|n| n.group && !n.hidden)
                .map(|g| {
                    let members = canvas
                        .with_view(|v| v.nodes_contained_in(store, g.id))
                        .into_iter()
                        .filter(|id| store.graph().nodes.get(id).is_some_and(|n| !n.group))
                        .collect();
                    (g.id, members)
                })
                .collect()
        };

        let options = LayoutOptions::default()
            .with_direction(LayoutDirection::LeftToRight)
            .with_node_sizes(measured.clone());
        let Ok(layout_result) = layout_dag(self.store.read(cx), &options) else {
            return;
        };

        let new_positions: BTreeMap<NodeId, CanvasPoint> = layout_result
            .nodes
            .iter()
            .map(|p| (p.node, p.pos))
            .collect();
        let mut moves: Vec<(NodeId, CanvasPoint)> = layout_result
            .nodes
            .iter()
            .map(|p| (p.node, p.pos))
            .collect();
        let mut resize_changes = Vec::new();
        let padding = GroupPadding::default();
        let fallback_size = CanvasSize::new(220.0, 120.0);

        {
            let store = self.store.read(cx);
            for (group_id, members) in group_members {
                if members.is_empty() {
                    continue;
                }
                let mut union: Option<CanvasRect> = None;
                for member_id in members {
                    let Some(node) = store.graph().nodes.get(&member_id) else {
                        continue;
                    };
                    let pos = new_positions.get(&member_id).copied().unwrap_or(node.pos);
                    let size = node
                        .size
                        .or_else(|| measured.get(&member_id).copied())
                        .unwrap_or(fallback_size);
                    let orig = normalized_origin(node.origin);
                    let rect = CanvasRect::new(
                        CanvasPoint::new(pos.x - size.width * orig.0, pos.y - size.height * orig.1),
                        size,
                    );
                    union = Some(match union {
                        Some(acc) => acc.union(rect).unwrap_or(acc),
                        None => rect,
                    });
                }
                if let Some(u) = union {
                    let wrapped = CanvasRect::new(
                        CanvasPoint::new(u.origin.x - padding.left, u.origin.y - padding.top),
                        CanvasSize::new(
                            u.size.width + padding.left + padding.right,
                            u.size.height + padding.top + padding.bottom,
                        ),
                    );
                    let group_orig = store
                        .graph()
                        .nodes
                        .get(&group_id)
                        .map_or((0.0, 0.0), |n| normalized_origin(n.origin));
                    let group_pos = CanvasPoint::new(
                        wrapped.origin.x + wrapped.size.width * group_orig.0,
                        wrapped.origin.y + wrapped.size.height * group_orig.1,
                    );
                    moves.push((group_id, group_pos));
                    resize_changes.push(GraphChange::ResizeNode {
                        node: group_id,
                        size: Some(wrapped.size),
                    });
                }
            }
        }

        let mut changes = Vec::with_capacity(1 + resize_changes.len());
        if !moves.is_empty() {
            changes.push(GraphChange::MoveNodes(moves));
        }
        changes.extend(resize_changes);

        self.canvas.update(cx, |canvas, cx| {
            canvas.apply_changes(&changes, cx);
            canvas.fit_view(false, cx);
        });
    }

    fn popup_clamp_size(&self, window: &Window, cx: &App) -> (f32, f32) {
        let sz = self.canvas.read(cx).viewport_size();
        if sz.is_positive_finite() {
            (sz.width, sz.height)
        } else {
            let win_size = window.viewport_size();
            (win_size.width.as_f32(), win_size.height.as_f32())
        }
    }

    fn palette_matches(&self, cx: &App) -> PaletteMatches {
        let needle = self.palette_query.trim().to_ascii_lowercase();
        let prefix = match self.mode {
            DemoMode::Shader => "shader.",
            DemoMode::Workflow => "workflow.",
        };

        let mut existing: Vec<(NodeId, String)> = self
            .store
            .read(cx)
            .graph()
            .nodes
            .values()
            .filter_map(|n| {
                let label = n.data.summary();
                if needle.is_empty()
                    || label.to_ascii_lowercase().contains(&needle)
                    || n.kind.to_ascii_lowercase().contains(&needle)
                {
                    Some((n.id, label))
                } else {
                    None
                }
            })
            .collect();
        existing.sort_by(|a, b| {
            a.1.to_ascii_lowercase()
                .cmp(&b.1.to_ascii_lowercase())
                .then_with(|| a.0.cmp(&b.0))
        });
        existing.truncate(8);

        let spawn_defs: Vec<(String, String)> = self
            .registry
            .search(&self.palette_query)
            .into_iter()
            .filter(|d| d.kind.starts_with(prefix) || d.kind == "common.group")
            .take(6)
            .map(|d| (d.kind.clone(), d.title.clone()))
            .collect();

        PaletteMatches {
            existing,
            spawn_defs,
        }
    }

    fn activate_top_palette_match(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let matches = self.palette_matches(cx);
        if let Some((nid, _)) = matches.existing.first() {
            let nid = *nid;
            self.palette_open = false;
            self.canvas.update(cx, |c, cx| {
                c.focus_node(nid, true, cx);
            });
            self.canvas.read(cx).focus_handle(cx).focus(window, cx);
            cx.notify();
        } else if let Some((kind, _)) = matches.spawn_defs.first() {
            let kind = kind.clone();
            self.palette_open = false;
            self.spawn_kind_centered(&kind, cx);
            self.canvas.read(cx).focus_handle(cx).focus(window, cx);
            cx.notify();
        }
    }

    fn render_context_menu(
        &self,
        event: CanvasContextMenuEvent,
        graph_theme: GraphTheme,
        window: &Window,
        cx: &Context<Self>,
    ) -> open_gpui::AnyElement {
        let weak = cx.weak_entity();
        let (area_w, area_h) = self.popup_clamp_size(window, cx);
        let max_left = (area_w - 210.0).max(12.0);
        let max_top = (area_h - 280.0).max(12.0);
        let left = event.view_pos.x.clamp(12.0, max_left);
        let top = event.view_pos.y.clamp(12.0, max_top);

        let selected_nodes = self.canvas.read(cx).selection().nodes;
        let selected_count = selected_nodes.len();
        let mut items: Vec<(String, MenuAction)> = Vec::new();
        let mut empty_note: Option<&'static str> = None;
        let header_label = match event.target {
            ContextMenuTarget::Background => {
                let pos = event.canvas_pos;
                items.push((
                    "+ Add Node Here".into(),
                    Box::new(move |this, _, cx| this.spawn_node_at(pos, cx)),
                ));
                items.push((
                    "+ Add Group Frame".into(),
                    Box::new(move |this, _, cx| this.group_selected_or_spawn(Some(pos), cx)),
                ));
                if self.store.read(cx).has_clipboard() {
                    items.push((
                        "Paste".into(),
                        Box::new(|this, _, cx| {
                            this.canvas.update(cx, |c, cx| {
                                c.paste(cx);
                            });
                        }),
                    ));
                }
                items.push((
                    "Auto Layout".into(),
                    Box::new(|this, _, cx| this.run_auto_layout(cx)),
                ));
                items.push((
                    "Fit View".into(),
                    Box::new(|this, _, cx| {
                        this.canvas.update(cx, |c, cx| {
                            c.fit_view(false, cx);
                        });
                    }),
                ));
                "Canvas"
            }
            ContextMenuTarget::Node(node_id) => {
                let node_is_selected = selected_nodes.contains(&node_id);
                let (is_group, has_explicit_size) = self
                    .store
                    .read(cx)
                    .graph()
                    .nodes
                    .get(&node_id)
                    .map_or((false, false), |n| (n.group, n.size.is_some()));
                items.push((
                    "Duplicate".into(),
                    Box::new(move |this, _, cx| {
                        if this.canvas.read(cx).is_node_selected(node_id) {
                            this.duplicate_selected(cx);
                        } else {
                            this.store.update(cx, |s, cx| {
                                let _ = s.duplicate_nodes([node_id], CanvasPoint::new(36.0, 36.0));
                                cx.notify();
                            });
                        }
                    }),
                ));
                if !is_group || selected_count > 1 {
                    let group_label = if node_is_selected && selected_count > 1 {
                        "Group Selected"
                    } else {
                        "Wrap in Group"
                    };
                    items.push((
                        group_label.into(),
                        Box::new(move |this, _, cx| {
                            if this.canvas.read(cx).is_node_selected(node_id) {
                                this.group_selected_or_spawn(None, cx);
                            } else {
                                this.group_nodes_or_spawn(Some(vec![node_id]), None, cx);
                            }
                        }),
                    ));
                }
                if node_is_selected && selected_count >= 2 {
                    items.push((
                        "Align Left".into(),
                        Box::new(|this, _, cx| this.align_selection(NodeAlignment::Left, cx)),
                    ));
                    items.push((
                        "Align Top".into(),
                        Box::new(|this, _, cx| this.align_selection(NodeAlignment::Top, cx)),
                    ));
                }
                if node_is_selected && selected_count >= 3 {
                    items.push((
                        "Distribute Horizontally".into(),
                        Box::new(|this, _, cx| {
                            this.distribute_selection(DistributeAxis::Horizontal, cx)
                        }),
                    ));
                }
                if !is_group && has_explicit_size {
                    items.push((
                        "Reset Auto-Size".into(),
                        Box::new(move |this, _, cx| {
                            this.canvas.update(cx, |c, cx| {
                                c.apply_changes(
                                    &[GraphChange::ResizeNode {
                                        node: node_id,
                                        size: None,
                                    }],
                                    cx,
                                );
                            });
                        }),
                    ));
                }
                let delete_label = if node_is_selected && selected_count > 1 {
                    "Delete Selected"
                } else if is_group {
                    "Delete Group"
                } else {
                    "Delete Node"
                };
                items.push((
                    delete_label.into(),
                    Box::new(move |this, _, cx| {
                        let targets = if this.canvas.read(cx).is_node_selected(node_id) {
                            this.canvas.read(cx).selection().nodes.into_iter().collect()
                        } else {
                            vec![node_id]
                        };
                        this.canvas.update(cx, |c, cx| {
                            c.apply_changes(
                                &[GraphChange::Delete {
                                    nodes: targets,
                                    edges: Vec::new(),
                                }],
                                cx,
                            );
                        });
                    }),
                ));
                if is_group { "Group Frame" } else { "Node" }
            }
            ContextMenuTarget::Edge(edge_id) => {
                if self
                    .store
                    .read(cx)
                    .graph()
                    .edges
                    .get(&edge_id)
                    .is_some_and(|e| e.route.center().is_some())
                {
                    items.push((
                        "Reset Edge Bend".into(),
                        Box::new(move |this, _, cx| {
                            this.canvas.update(cx, |c, cx| {
                                c.reset_edge_bend(edge_id, cx);
                            });
                        }),
                    ));
                }
                for (label, route) in [
                    ("Route: Bezier", EdgeRoute::bezier()),
                    ("Route: SmoothStep", EdgeRoute::smooth_step()),
                    ("Route: Orthogonal", EdgeRoute::orthogonal()),
                    ("Route: Straight", EdgeRoute::Straight),
                ] {
                    items.push((
                        label.into(),
                        Box::new(move |this, _, cx| this.set_edge_route(edge_id, route, cx)),
                    ));
                }
                items.push((
                    "Delete Edge".into(),
                    Box::new(move |this, _, cx| {
                        this.canvas.update(cx, |c, cx| {
                            c.apply_changes(&[GraphChange::Disconnect(edge_id)], cx);
                        });
                    }),
                ));
                "Edge"
            }
            ContextMenuTarget::Port(port_id) => {
                if self.store.read(cx).is_port_connected(port_id) {
                    items.push((
                        "Disconnect All Edges".into(),
                        Box::new(move |this, _, cx| this.disconnect_port(port_id, cx)),
                    ));
                } else {
                    empty_note = Some("No connected edges");
                }
                "Port"
            }
        };

        let mut menu = div()
            .absolute()
            .left(px(left))
            .top(px(top))
            .w(px(196.0))
            .p(px(8.0))
            .rounded(px(8.0))
            .bg(graph_theme.node_header_bg)
            .border_1()
            .border_color(graph_theme.node_border)
            .occlude()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, _| ScrollWheelIntent::handled().stop_propagation())
            .child(
                div()
                    .text_xs()
                    .text_color(graph_theme.node_muted)
                    .child(header_label),
            );

        for (idx, (label, action)) in items.into_iter().enumerate() {
            menu = menu.child(
                Button::new(("ctx-menu", idx), label)
                    .variant(ButtonVariant::Ghost)
                    .with_size(Size::Small)
                    .on_activate(on_btn(weak.clone(), move |this, window, cx| {
                        this.context_menu = None;
                        action(this, window, cx);
                        cx.notify();
                    })),
            );
        }
        if let Some(note) = empty_note {
            menu = menu.child(
                div()
                    .px(px(6.0))
                    .py(px(4.0))
                    .text_xs()
                    .text_color(graph_theme.node_muted)
                    .child(note),
            );
        }

        let dismiss_left = weak.clone();
        let dismiss_right = weak;
        div()
            .absolute()
            .inset_0()
            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                cx.stop_propagation();
                if let Some(app) = dismiss_left.upgrade() {
                    app.update(cx, |this, cx| {
                        this.context_menu = None;
                        cx.notify();
                    });
                }
            })
            .on_mouse_down(MouseButton::Right, move |_, _, cx| {
                cx.stop_propagation();
                if let Some(app) = dismiss_right.upgrade() {
                    app.update(cx, |this, cx| {
                        this.context_menu = None;
                        cx.notify();
                    });
                }
            })
            .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, _| ScrollWheelIntent::handled().stop_propagation())
            .child(menu)
            .into_any_element()
    }

    fn render_command_palette(
        &self,
        graph_theme: GraphTheme,
        cx: &Context<Self>,
    ) -> open_gpui::AnyElement {
        let weak = cx.weak_entity();
        let PaletteMatches {
            existing,
            spawn_defs,
        } = self.palette_matches(cx);
        let no_matches = existing.is_empty() && spawn_defs.is_empty();

        let query_weak = weak.clone();
        let mut panel = div()
            .w(px(340.0))
            .p(px(10.0))
            .rounded(px(10.0))
            .bg(graph_theme.node_header_bg)
            .border_1()
            .border_color(graph_theme.node_selected_border)
            .occlude()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, _| ScrollWheelIntent::handled().stop_propagation())
            .child(
                TextInput::new("palette-search", "Jump to node or spawn...")
                    .controller(self.palette_input.clone())
                    .value(self.palette_query.clone())
                    .placeholder("Filter nodes or types (Enter to run, Esc to close)")
                    .with_size(Size::Small)
                    .on_change(move |next, _, cx| {
                        if let Some(app) = query_weak.upgrade() {
                            app.update(cx, |this, cx| {
                                this.palette_query = next.clone();
                                cx.notify();
                            });
                        }
                    }),
            );

        if !existing.is_empty() {
            panel = panel.child(
                div()
                    .text_xs()
                    .text_color(graph_theme.node_muted)
                    .child("Jump to Node"),
            );
            for (idx, (nid, label)) in existing.into_iter().enumerate() {
                panel = panel.child(
                    Button::new(("jump-node", idx), label)
                        .variant(ButtonVariant::Ghost)
                        .with_size(Size::Small)
                        .on_activate(on_btn(weak.clone(), move |this, window, cx| {
                            this.palette_open = false;
                            this.canvas.update(cx, |c, cx| {
                                c.focus_node(nid, true, cx);
                            });
                            this.canvas.read(cx).focus_handle(cx).focus(window, cx);
                            cx.notify();
                        })),
                );
            }
        }

        if !spawn_defs.is_empty() {
            panel = panel.child(
                div()
                    .text_xs()
                    .text_color(graph_theme.node_muted)
                    .child("Add Node"),
            );
            for (idx, (kind, title)) in spawn_defs.into_iter().enumerate() {
                panel = panel.child(
                    Button::new(("spawn-def", idx), format!("+ {title}"))
                        .variant(ButtonVariant::Ghost)
                        .with_size(Size::Small)
                        .on_activate(on_btn(weak.clone(), move |this, window, cx| {
                            this.palette_open = false;
                            this.spawn_kind_centered(&kind, cx);
                            this.canvas.read(cx).focus_handle(cx).focus(window, cx);
                            cx.notify();
                        })),
                );
            }
        }

        if no_matches {
            panel = panel.child(
                div()
                    .px(px(6.0))
                    .py(px(6.0))
                    .text_xs()
                    .text_color(graph_theme.node_muted)
                    .child("No matching nodes or node types"),
            );
        }

        let dismiss_left = weak.clone();
        let dismiss_right = weak;
        div()
            .absolute()
            .inset_0()
            .flex()
            .justify_center()
            .items_start()
            .pt(px(36.0))
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                cx.stop_propagation();
                if let Some(app) = dismiss_left.upgrade() {
                    app.update(cx, |this, cx| {
                        this.palette_open = false;
                        this.canvas.read(cx).focus_handle(cx).focus(window, cx);
                        cx.notify();
                    });
                }
            })
            .on_mouse_down(MouseButton::Right, move |_, window, cx| {
                cx.stop_propagation();
                if let Some(app) = dismiss_right.upgrade() {
                    app.update(cx, |this, cx| {
                        this.palette_open = false;
                        this.canvas.read(cx).focus_handle(cx).focus(window, cx);
                        cx.notify();
                    });
                }
            })
            .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, _| ScrollWheelIntent::handled().stop_propagation())
            .child(panel)
            .into_any_element()
    }
}

impl Render for ShowcaseApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let snap = ThemeResolver::current_snapshot(window, cx);
        self.dark_mode = snap.mode() != ThemeMode::Light;
        let graph_theme = GraphTheme::from_ui_theme(&snap);
        let bar_bg = graph_theme.node_header_bg;
        let border = graph_theme.node_border;
        let weak = cx.weak_entity();

        let toolbar = div()
            .flex()
            .items_center()
            .justify_between()
            .px(px(12.0))
            .py(px(8.0))
            .bg(bar_bg)
            .border_b_1()
            .border_color(border)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        Button::new("mode-shader", "Shader Graph")
                            .variant(if self.mode == DemoMode::Shader {
                                ButtonVariant::Default
                            } else {
                                ButtonVariant::Ghost
                            })
                            .with_size(Size::Small)
                            .on_activate(on_btn(weak.clone(), |this, _, cx| {
                                this.switch_mode(DemoMode::Shader, cx);
                            })),
                    )
                    .child(
                        Button::new("mode-workflow", "Workflow")
                            .variant(if self.mode == DemoMode::Workflow {
                                ButtonVariant::Default
                            } else {
                                ButtonVariant::Ghost
                            })
                            .with_size(Size::Small)
                            .on_activate(on_btn(weak.clone(), |this, _, cx| {
                                this.switch_mode(DemoMode::Workflow, cx);
                            })),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(
                        Button::new("search-palette", "Search")
                            .variant(if self.palette_open {
                                ButtonVariant::Outline
                            } else {
                                ButtonVariant::Ghost
                            })
                            .with_size(Size::Small)
                            .on_activate(on_btn(weak.clone(), |this, window, cx| {
                                this.toggle_palette(window, cx);
                            })),
                    )
                    .child(
                        Button::new("add-node", "+ Node")
                            .variant(ButtonVariant::Outline)
                            .with_size(Size::Small)
                            .on_activate(on_btn(weak.clone(), |this, _, cx| {
                                this.spawn_centered_node(cx);
                            })),
                    )
                    .child(
                        Button::new("add-group", "+ Group")
                            .variant(ButtonVariant::Ghost)
                            .with_size(Size::Small)
                            .on_activate(on_btn(weak.clone(), |this, _, cx| {
                                this.group_selected_or_spawn(None, cx);
                            })),
                    )
                    .child(
                        Button::new("duplicate-node", "Duplicate")
                            .variant(ButtonVariant::Ghost)
                            .with_size(Size::Small)
                            .on_activate(on_btn(weak.clone(), |this, _, cx| {
                                this.duplicate_selected(cx);
                            })),
                    )
                    .child(
                        Button::new("auto-layout", "Auto Layout")
                            .variant(ButtonVariant::Outline)
                            .with_size(Size::Small)
                            .on_activate(on_btn(weak.clone(), |this, _, cx| {
                                this.run_auto_layout(cx);
                            })),
                    )
                    .child(
                        Button::new("fit-view", "Fit View")
                            .variant(ButtonVariant::Ghost)
                            .with_size(Size::Small)
                            .on_activate(on_btn(weak.clone(), |this, _, cx| {
                                this.canvas.update(cx, |c, cx| {
                                    c.fit_view(false, cx);
                                });
                            })),
                    )
                    .child(
                        Button::new("undo", "Undo")
                            .variant(ButtonVariant::Ghost)
                            .with_size(Size::Small)
                            .on_activate(on_btn(weak.clone(), |this, _, cx| {
                                this.canvas.update(cx, |c, cx| {
                                    c.undo(cx);
                                });
                            })),
                    )
                    .child(
                        Button::new("redo", "Redo")
                            .variant(ButtonVariant::Ghost)
                            .with_size(Size::Small)
                            .on_activate(on_btn(weak.clone(), |this, _, cx| {
                                this.canvas.update(cx, |c, cx| {
                                    c.redo(cx);
                                });
                            })),
                    )
                    .child(
                        Button::new(
                            "snap-toggle",
                            if self.snap_to_grid {
                                "Snap: 24px"
                            } else {
                                "Snap: Off"
                            },
                        )
                        .variant(if self.snap_to_grid {
                            ButtonVariant::Outline
                        } else {
                            ButtonVariant::Ghost
                        })
                        .with_size(Size::Small)
                        .on_activate(on_btn(
                            weak.clone(),
                            |this, _, cx| {
                                this.toggle_grid_snap(cx);
                            },
                        )),
                    )
                    .child(
                        Button::new(
                            "theme-toggle",
                            if self.dark_mode { "Light" } else { "Dark" },
                        )
                        .variant(ButtonVariant::Ghost)
                        .with_size(Size::Small)
                        .on_activate(on_btn(
                            weak.clone(),
                            |this, _, cx| {
                                this.toggle_theme(cx);
                            },
                        )),
                    ),
            );

        let mut canvas_area = div()
            .relative()
            .flex_1()
            .size_full()
            .child(self.canvas.clone());

        if self.palette_open {
            canvas_area = canvas_area.child(self.render_command_palette(graph_theme, cx));
        } else if let Some(event) = self.context_menu {
            canvas_area =
                canvas_area.child(self.render_context_menu(event, graph_theme, window, cx));
        } else if let Some(drop) = self.wire_drop {
            let prefix = match self.mode {
                DemoMode::Shader => "shader.",
                DemoMode::Workflow => "workflow.",
            };
            let from_signal = self
                .store
                .read(cx)
                .graph()
                .ports
                .get(&drop.from_port)
                .map(|p| p.data);
            let candidates: Vec<(String, String)> = self
                .registry
                .defs()
                .filter(|d| {
                    d.kind.starts_with(prefix)
                        && from_signal.is_none_or(|sig| signal_type_for_kind(&d.kind) == Some(sig))
                        && d.ports.iter().any(|p| p.direction != drop.from_direction)
                })
                .map(|d| (d.kind.clone(), d.title.clone()))
                .collect();

            let (area_w, area_h) = self.popup_clamp_size(window, cx);
            let max_left = (area_w - 210.0).max(12.0);
            let max_top = (area_h - 240.0).max(12.0);
            let left = drop.view_pos.x.clamp(12.0, max_left);
            let top = drop.view_pos.y.clamp(12.0, max_top);

            let dismiss_left = weak.clone();
            let dismiss_right = weak.clone();
            let mut menu = div()
                .absolute()
                .left(px(left))
                .top(px(top))
                .w(px(196.0))
                .p(px(8.0))
                .rounded(px(8.0))
                .bg(bar_bg)
                .border_1()
                .border_color(border)
                .occlude()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
                .on_scroll(|_, _, _| ScrollWheelIntent::handled().stop_propagation())
                .child(div().text_xs().text_color(graph_theme.node_muted).child(
                    match drop.from_direction {
                        PortDirection::Out => "Connect to new node:",
                        PortDirection::In => "Create source node:",
                    },
                ));

            for (idx, (kind, title)) in candidates.into_iter().enumerate() {
                let spawn_kind = kind.clone();
                menu = menu.child(
                    Button::new(("spawn", idx), title)
                        .variant(ButtonVariant::Ghost)
                        .with_size(Size::Small)
                        .on_activate(on_btn(weak.clone(), move |this, _, cx| {
                            this.spawn_from_wire(&spawn_kind, cx);
                        })),
                );
            }
            menu = menu.child(
                Button::new("cancel-spawn", "Cancel")
                    .variant(ButtonVariant::Ghost)
                    .with_size(Size::XSmall)
                    .on_activate(on_btn(weak, |this, _, cx| {
                        this.wire_drop = None;
                        cx.notify();
                    })),
            );

            let backdrop = div()
                .absolute()
                .inset_0()
                .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                    cx.stop_propagation();
                    if let Some(app) = dismiss_left.upgrade() {
                        app.update(cx, |this, cx| {
                            this.wire_drop = None;
                            cx.notify();
                        });
                    }
                })
                .on_mouse_down(MouseButton::Right, move |_, _, cx| {
                    cx.stop_propagation();
                    if let Some(app) = dismiss_right.upgrade() {
                        app.update(cx, |this, cx| {
                            this.wire_drop = None;
                            cx.notify();
                        });
                    }
                })
                .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
                .on_scroll(|_, _, _| ScrollWheelIntent::handled().stop_propagation())
                .child(menu);

            canvas_area = canvas_area.child(backdrop);
        }

        div()
            .size_full()
            .flex()
            .flex_col()
            .capture_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                if ev.keystroke.modifiers.secondary(cx) && ev.keystroke.key == "k" {
                    this.toggle_palette(window, cx);
                    cx.stop_propagation();
                    return;
                }
                if ev.keystroke.key == "escape"
                    && (this.wire_drop.is_some()
                        || this.context_menu.is_some()
                        || this.palette_open)
                {
                    this.wire_drop = None;
                    this.context_menu = None;
                    this.palette_open = false;
                    this.canvas.read(cx).focus_handle(cx).focus(window, cx);
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                if ev.keystroke.key == "enter" && this.palette_open {
                    this.activate_top_palette_match(window, cx);
                    cx.stop_propagation();
                }
            }))
            .child(toolbar)
            .child(canvas_area)
    }
}

pub fn open_showcase_window(
    cx: &mut App,
    mode: DemoMode,
    window_size: (f32, f32),
) -> Result<open_gpui::WindowHandle<ShowcaseApp>, String> {
    set_app_theme_mode(cx, ThemeMode::Dark).map_err(|e| format!("theme init failed: {e:?}"))?;
    let bounds = Bounds::centered(None, size(px(window_size.0), px(window_size.1)), cx);
    let handle = cx
        .open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            move |_window, cx| cx.new(|cx| ShowcaseApp::new(mode, cx)),
        )
        .map_err(|e| format!("window open failed: {e:?}"))?;
    cx.activate(true);
    Ok(handle)
}
