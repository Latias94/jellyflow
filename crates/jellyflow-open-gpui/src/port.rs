use std::rc::Rc;

use jellyflow::{HandlePosition, NodeId, PortDirection, PortId};
use open_gpui::{
    AnyElement, App, Bounds, Element, ElementId, GlobalElementId, Hitbox, HitboxBehavior, Hsla,
    InspectorElementId, IntoElement, LayoutId, MouseButton, MouseDownEvent, ParentElement, Pixels,
    Point, Styled, Window, div, point, px, size,
};

use crate::layout_cache::SceneGeometryBridge;
use crate::theme::GraphTheme;

/// Visual marker shape for a port handle.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum PortShape {
    #[default]
    Circle,
    Diamond,
    Square,
}

/// Interactive port state reflected onto port chrome.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PortVisualState {
    pub connected: bool,
    pub hovered: bool,
    pub candidate_valid: Option<bool>,
    /// When a wire drag/click-connect is active, `Some(true)` for compatible targets,
    /// `Some(false)` for incompatible ports, and `None` when idle or for the origin port.
    pub compatible: Option<bool>,
}

pub(crate) type PortMouseDownHandler = Rc<dyn Fn(PortId, Point<Pixels>, &mut Window, &mut App)>;

/// Single-element declarative port handle that measures itself into [`SceneGeometryBridge`],
/// provides a zoom-invariant forgiving screen-space hit target, and initiates or completes wire
/// connections on press.
pub struct PortHandle {
    node: NodeId,
    port: PortId,
    side: HandlePosition,
    hit_diameter: f32,
    bridge: SceneGeometryBridge,
    on_press: PortMouseDownHandler,
    child: Option<AnyElement>,
}

impl PortHandle {
    #[must_use]
    pub(crate) fn new(
        node: NodeId,
        port: PortId,
        side: HandlePosition,
        hit_diameter: f32,
        bridge: SceneGeometryBridge,
        on_press: PortMouseDownHandler,
        child: impl IntoElement,
    ) -> Self {
        Self {
            node,
            port,
            side,
            hit_diameter: hit_diameter.max(12.0),
            bridge,
            on_press,
            child: Some(child.into_any_element()),
        }
    }
}

impl Element for PortHandle {
    type RequestLayoutState = AnyElement;
    type PrepaintState = Hitbox;

    fn id(&self) -> Option<ElementId> {
        Some(ElementId::from(self.port.as_u128() as u64))
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut child = self.child.take().expect("port handle child present");
        let layout_id = child.request_layout(window, cx);
        (layout_id, child)
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        child: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        child.prepaint(window, cx);
        self.bridge
            .record_port(self.node, self.port, bounds, self.side);

        // Expand interactive hit area inversely by viewport zoom so the hit target stays roughly
        // `hit_diameter` screen pixels across zoom levels without ballooning onto adjacent inputs.
        let zoom = self.bridge.zoom().max(0.05);
        let target_layout = (self.hit_diameter / zoom).clamp(12.0, 56.0);
        let w = bounds.size.width.max(px(target_layout));
        let h = bounds.size.height.max(px(target_layout));
        let hit_bounds = Bounds::new(
            point(
                bounds.origin.x - (w - bounds.size.width) * 0.5,
                bounds.origin.y - (h - bounds.size.height) * 0.5,
            ),
            size(w, h),
        );
        window.insert_hitbox(hit_bounds, HitboxBehavior::Normal)
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        child: &mut Self::RequestLayoutState,
        hitbox: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        child.paint(window, cx);

        let port = self.port;
        let hitbox = hitbox.clone();
        let on_press = Rc::clone(&self.on_press);
        window.on_mouse_event(
            move |event: &MouseDownEvent, phase, window: &mut Window, cx: &mut App| {
                if phase.bubble()
                    && event.button == MouseButton::Left
                    && hitbox.is_mouse_event_target(window)
                {
                    cx.stop_propagation();
                    on_press(port, event.position, window, cx);
                }
            },
        );
    }
}

/// Renders the default visual dot/square marker for a port handle.
#[must_use]
pub fn port_marker(
    theme: &GraphTheme,
    color_override: Option<Hsla>,
    shape: PortShape,
    state: PortVisualState,
) -> AnyElement {
    let base_color = color_override.unwrap_or(theme.port_border);
    let dimmed = state.candidate_valid.is_none() && state.compatible == Some(false);
    let border = match state.candidate_valid {
        Some(true) => theme.edge_preview_valid,
        Some(false) => theme.edge_preview_invalid,
        None if state.hovered => theme.port_hover,
        None if dimmed => base_color.opacity(0.32),
        None => base_color,
    };
    let fill = if state.candidate_valid == Some(true) {
        theme.edge_preview_valid
    } else if state.candidate_valid == Some(false) {
        theme.edge_preview_invalid.opacity(0.28)
    } else if state.connected {
        border
    } else if state.compatible == Some(true) {
        base_color.opacity(0.28)
    } else if dimmed {
        theme.port_bg.opacity(0.45)
    } else {
        theme.port_bg
    };
    let diameter = theme.port_diameter;
    let radius = match shape {
        PortShape::Circle => diameter * 0.5,
        PortShape::Square => 2.5,
        PortShape::Diamond => 2.0,
    };

    div()
        .size(px(diameter))
        .rounded(px(radius))
        .bg(fill)
        .border_2()
        .border_color(border)
        .into_any_element()
}

/// Renders a standard labeled port row (`[marker] label` for inputs, `label [marker]` for outputs).
#[must_use]
pub(crate) fn labeled_port_row(
    direction: PortDirection,
    label: &str,
    handle: PortHandle,
    theme: &GraphTheme,
) -> AnyElement {
    let text = div()
        .text_xs()
        .text_color(theme.node_text)
        .child(label.to_owned());
    match direction {
        PortDirection::In => div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .child(handle)
            .child(text)
            .into_any_element(),
        PortDirection::Out => div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .child(text)
            .child(handle)
            .into_any_element(),
    }
}
