use std::rc::Rc;

use jellyflow::{
    ConnectionPreview, EdgeId, EdgeLabelItem, InteractionPresentation, NodeId, RenderLayoutPlan,
    ViewPoint, ViewRect, ViewSize, ViewportTransform,
};
use open_gpui::{
    AnyElement, App, Context, Div, ElementId, Entity, InteractiveElement, IntoElement, MouseButton,
    ParentElement, RenderOnce, ScrollWheelIntent, Styled, WeakEntity, Window, div,
};

use crate::edge::EdgeVisualStyle;
use crate::minimap::{HudCorner, position_in_corner};
use crate::theme::{BackgroundVariant, GraphTheme};

use super::{
    CanvasDataSource, GraphCanvas,
    chrome::{position_edge_label, position_toolbar, render_edge_label_pill, render_edge_labels},
};

/// Screen-space state for one edge label. Position is relative to the canvas.
pub struct EdgeLabelContext<S: CanvasDataSource + 'static> {
    pub edge: EdgeId,
    pub label: Option<String>,
    pub selected: bool,
    pub hovered: bool,
    pub has_bend_handle: bool,
    pub screen_pos: ViewPoint,
    pub zoom: f32,
    pub source: Entity<S>,
    pub canvas: WeakEntity<GraphCanvas<S>>,
}

pub type EdgeLabelRenderer<S> =
    Rc<dyn Fn(EdgeLabelContext<S>, &mut Window, &mut App) -> Option<AnyElement>>;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum ToolbarPlacement {
    #[default]
    Top,
    Bottom,
    Left,
    Right,
}

/// Screen-space bounds of the selected node anchoring the toolbar.
pub struct NodeToolbarContext<S: CanvasDataSource + 'static> {
    pub node: NodeId,
    pub screen_rect: ViewRect,
    pub zoom: f32,
    pub source: Entity<S>,
    pub canvas: WeakEntity<GraphCanvas<S>>,
}

pub type NodeToolbarRenderer<S> =
    Rc<dyn Fn(NodeToolbarContext<S>, &mut Window, &mut App) -> Option<AnyElement>>;

/// Scene facts shared by canvas backgrounds and corner overlays.
pub struct CanvasOverlayContext<S: CanvasDataSource + 'static> {
    pub viewport: ViewportTransform,
    pub viewport_size: ViewSize,
    pub theme: GraphTheme,
    pub source: Entity<S>,
    pub canvas: WeakEntity<GraphCanvas<S>>,
}

pub type CanvasOverlayRenderer<S> =
    Rc<dyn Fn(CanvasOverlayContext<S>, &mut Window, &mut App) -> Option<AnyElement>>;

/// Styles the live wire from its origin, snapped target, and current connection decision.
pub type ConnectionStyleResolver = Rc<dyn Fn(&ConnectionPreview, GraphTheme) -> EdgeVisualStyle>;

struct NodeToolbar<S: CanvasDataSource + 'static> {
    placement: ToolbarPlacement,
    offset_px: f32,
    render: NodeToolbarRenderer<S>,
}

struct HudOverlay<S: CanvasDataSource + 'static> {
    corner: HudCorner,
    margin_px: f32,
    render: CanvasOverlayRenderer<S>,
}

pub(super) struct CanvasSlots<S: CanvasDataSource + 'static> {
    pub(super) edge_label: Option<EdgeLabelRenderer<S>>,
    pub(super) connection_style: Option<ConnectionStyleResolver>,
    node_toolbar: Option<NodeToolbar<S>>,
    huds: Vec<HudOverlay<S>>,
    background: Option<CanvasOverlayRenderer<S>>,
    background_variant: Option<BackgroundVariant>,
}

impl<S: CanvasDataSource + 'static> Default for CanvasSlots<S> {
    fn default() -> Self {
        Self {
            edge_label: None,
            connection_style: None,
            node_toolbar: None,
            huds: Vec::new(),
            background: None,
            background_variant: None,
        }
    }
}

impl<S: CanvasDataSource + 'static> GraphCanvas<S> {
    /// Overrides the visual style of the live connection preview.
    #[must_use]
    pub fn with_connection_style(
        mut self,
        resolver: impl Fn(&ConnectionPreview, GraphTheme) -> EdgeVisualStyle + 'static,
    ) -> Self {
        self.slots.connection_style = Some(Rc::new(resolver));
        self
    }

    #[must_use]
    pub fn with_background_variant(mut self, variant: BackgroundVariant) -> Self {
        self.slots.background_variant = Some(variant);
        self
    }

    pub fn set_background_variant(&mut self, variant: BackgroundVariant, cx: &mut Context<Self>) {
        if self.slots.background_variant != Some(variant) {
            self.slots.background_variant = Some(variant);
            cx.notify();
        }
    }

    #[must_use]
    pub fn background_variant(&self) -> BackgroundVariant {
        self.slots
            .background_variant
            .unwrap_or(self.resolved_theme.background_variant)
    }

    /// Adds a custom background above the built-in grid and behind the graph layers.
    #[must_use]
    pub fn with_background_renderer(
        mut self,
        renderer: impl Fn(CanvasOverlayContext<S>, &mut Window, &mut App) -> Option<AnyElement>
        + 'static,
    ) -> Self {
        self.slots.background = Some(Rc::new(renderer));
        self
    }

    /// Supplies interactive labels. Return `None` to use the default text pill when available.
    /// The renderer runs during child layout with the canvas entity available through the context.
    #[must_use]
    pub fn with_edge_label_renderer(
        mut self,
        renderer: impl Fn(EdgeLabelContext<S>, &mut Window, &mut App) -> Option<AnyElement> + 'static,
    ) -> Self {
        self.slots.edge_label = Some(Rc::new(renderer));
        self
    }

    /// Adds a zoom-invariant toolbar for the single selected node.
    #[must_use]
    pub fn with_node_toolbar(
        mut self,
        placement: ToolbarPlacement,
        offset_px: f32,
        renderer: impl Fn(NodeToolbarContext<S>, &mut Window, &mut App) -> Option<AnyElement> + 'static,
    ) -> Self {
        self.slots.node_toolbar = Some(NodeToolbar {
            placement,
            offset_px: finite_margin(offset_px),
            render: Rc::new(renderer),
        });
        self
    }

    /// Adds an overlay anchored to a canvas corner.
    #[must_use]
    pub fn with_hud_overlay(
        mut self,
        corner: HudCorner,
        margin_px: f32,
        renderer: impl Fn(CanvasOverlayContext<S>, &mut Window, &mut App) -> Option<AnyElement>
        + 'static,
    ) -> Self {
        self.slots.huds.push(HudOverlay {
            corner,
            margin_px: finite_margin(margin_px),
            render: Rc::new(renderer),
        });
        self
    }

    pub(super) fn apply_background_variant(&self, mut theme: GraphTheme) -> GraphTheme {
        if let Some(variant) = self.slots.background_variant {
            theme.background_variant = variant;
        }
        theme
    }

    pub(super) fn mount_edge_labels(
        &self,
        labels: Vec<EdgeLabelItem>,
        zoom: f32,
        cx: &Context<Self>,
    ) -> Vec<AnyElement> {
        let theme = self.resolved_theme;
        let Some(render) = &self.slots.edge_label else {
            return render_edge_labels(labels, self.source.read(cx), theme);
        };
        labels
            .into_iter()
            .map(|item| {
                let renderer = Rc::clone(render);
                let canvas = cx.weak_entity();
                let source = self.source.clone();
                let id = ElementId::from((ElementId::Uuid(item.edge.0), "jellyflow-edge-label"));
                deferred_slot(id.clone(), move |window, cx| {
                    let label = source
                        .read(cx)
                        .edge(item.edge)
                        .and_then(|edge| edge.label)
                        .filter(|label| !label.is_empty())
                        .map(|text| text.into_owned());
                    let context = EdgeLabelContext {
                        edge: item.edge,
                        label,
                        selected: item.selected,
                        hovered: item.hovered,
                        has_bend_handle: item.has_bend_handle,
                        screen_pos: item.screen_pos,
                        zoom,
                        source: source.clone(),
                        canvas: canvas.clone(),
                    };
                    if let Some(element) = renderer(context, window, cx) {
                        let label =
                            isolate(element, false)
                                .id(id)
                                .on_mouse_move(move |_, _, cx| {
                                    cx.stop_propagation();
                                    let _ = canvas.update(cx, |this, cx| {
                                        let source = this.source.read(cx);
                                        if this
                                            .session
                                            .borrow_mut()
                                            .controller_mut()
                                            .on_edge_label_pointer_move(source, item.edge)
                                        {
                                            cx.notify();
                                        }
                                    });
                                });
                        position_edge_label(item, label)
                    } else {
                        let label = source
                            .read(cx)
                            .edge(item.edge)
                            .and_then(|edge| edge.label)
                            .filter(|label| !label.is_empty());
                        label.map_or_else(
                            || div().into_any_element(),
                            |text| render_edge_label_pill(item, text.into_owned(), theme),
                        )
                    }
                })
            })
            .collect()
    }

    pub(super) fn mount_node_toolbar(
        &self,
        plan: &RenderLayoutPlan,
        presentation: &InteractionPresentation,
        viewport_size: ViewSize,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let toolbar = self.slots.node_toolbar.as_ref()?;
        if plan.overview_mode
            || !presentation.dragging_nodes.is_empty()
            || presentation.resizing_node.is_some()
            || self.view.borrow().selection.nodes.len() != 1
        {
            return None;
        }
        let node = plan
            .foreground_nodes
            .iter()
            .chain(&plan.backdrop_nodes)
            .find(|item| item.selected)?;
        let context = NodeToolbarContext {
            node: node.id,
            screen_rect: node.screen_rect(),
            zoom: plan.viewport.zoom,
            source: self.source.clone(),
            canvas: cx.weak_entity(),
        };
        let bounds = context.screen_rect;
        let id = ElementId::from((ElementId::Uuid(context.node.0), "jellyflow-node-toolbar"));
        let render = Rc::clone(&toolbar.render);
        let placement = toolbar.placement;
        let offset = toolbar.offset_px;
        Some(deferred_slot(id.clone(), move |window, cx| {
            render(context, window, cx).map_or_else(
                || div().into_any_element(),
                |child| {
                    position_toolbar(
                        bounds,
                        viewport_size,
                        placement,
                        offset,
                        isolate(child, true).id(id).into_any_element(),
                    )
                },
            )
        }))
    }

    pub(super) fn mount_background(
        &self,
        viewport_size: ViewSize,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let render = Rc::clone(self.slots.background.as_ref()?);
        let context = self.overlay_context(viewport_size, cx);
        Some(deferred_slot("jellyflow-background", move |window, cx| {
            div()
                .id("jellyflow-background")
                .absolute()
                .inset_0()
                .children(render(context, window, cx))
                .into_any_element()
        }))
    }

    pub(super) fn mount_hud_overlays(
        &self,
        viewport_size: ViewSize,
        cx: &Context<Self>,
    ) -> Vec<AnyElement> {
        self.slots
            .huds
            .iter()
            .enumerate()
            .map(|(index, hud)| {
                let render = Rc::clone(&hud.render);
                let context = self.overlay_context(viewport_size, cx);
                let (corner, margin) = (hud.corner, hud.margin_px);
                let id = ("jellyflow-hud", index);
                deferred_slot(id, move |window, cx| {
                    render(context, window, cx).map_or_else(
                        || div().into_any_element(),
                        |child| {
                            position_in_corner(
                                isolate(child, true).id(id).into_any_element(),
                                corner,
                                margin,
                            )
                        },
                    )
                })
            })
            .collect()
    }

    fn overlay_context(
        &self,
        viewport_size: ViewSize,
        cx: &Context<Self>,
    ) -> CanvasOverlayContext<S> {
        CanvasOverlayContext {
            viewport: self.viewport(),
            viewport_size,
            theme: self.resolved_theme,
            source: self.source.clone(),
            canvas: cx.weak_entity(),
        }
    }
}

fn finite_margin(px: f32) -> f32 {
    if px.is_finite() { px.max(0.0) } else { 0.0 }
}

fn isolate(child: AnyElement, all_buttons: bool) -> Div {
    let wrap = div()
        .occlude()
        .flex_none()
        .on_scroll(|_, _, _| ScrollWheelIntent::handled().stop_propagation());
    let wrap = if all_buttons {
        wrap.on_any_mouse_down(|_, _, cx| cx.stop_propagation())
    } else {
        wrap.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
    };
    wrap.child(child)
}

type SlotFactory = Box<dyn FnOnce(&mut Window, &mut App) -> AnyElement>;

#[derive(IntoElement)]
struct SlotElement(ElementId, SlotFactory);

impl RenderOnce for SlotElement {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        window.with_id(self.0, |window| (self.1)(window, cx))
    }
}

fn deferred_slot(
    id: impl Into<ElementId>,
    factory: impl FnOnce(&mut Window, &mut App) -> AnyElement + 'static,
) -> AnyElement {
    // Child layout takes place after GraphCanvas::render returns its entity update lease.
    SlotElement(id.into(), Box::new(factory)).into_any_element()
}
