use std::rc::Rc;

use jellyflow::{CanvasPoint, NodeId};
use open_gpui::{
    AnyElement, App, Bounds, Element, ElementId, GlobalElementId, InspectorElementId, IntoElement,
    LayoutId, MouseButton, MouseDownEvent, Pixels, Point, Window,
};

use crate::layout_cache::SceneGeometryBridge;

mod context;
mod registry;
mod widgets;

pub use context::NodeContext;
pub use registry::{NodeDef, NodeRegistry, NodeViewFactory, PortDef};
pub use widgets::{GroupFrame, NodeCard};

pub(crate) type NodeSelectHandler =
    Rc<dyn Fn(NodeId, Point<Pixels>, open_gpui::Modifiers, &mut Window, &mut App)>;

/// Thin wrapper element placed around every mounted node view inside `GraphCanvas` to record
/// canonical post-layout bounds into [`SceneGeometryBridge`] during `prepaint` and select/raise
/// the node on left-click without stealing focus from inner inputs or starting a card drag.
pub(crate) struct NodeFrameElement {
    node: NodeId,
    canonical_pos: CanvasPoint,
    origin: (f32, f32),
    overview_mode: bool,
    is_backdrop: bool,
    bridge: SceneGeometryBridge,
    on_select: NodeSelectHandler,
    child: Option<AnyElement>,
}

impl NodeFrameElement {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        node: NodeId,
        canonical_pos: CanvasPoint,
        origin: (f32, f32),
        overview_mode: bool,
        is_backdrop: bool,
        bridge: SceneGeometryBridge,
        on_select: NodeSelectHandler,
        child: impl IntoElement,
    ) -> Self {
        Self {
            node,
            canonical_pos,
            origin,
            overview_mode,
            is_backdrop,
            bridge,
            on_select,
            child: Some(child.into_any_element()),
        }
    }
}

impl Element for NodeFrameElement {
    type RequestLayoutState = AnyElement;
    type PrepaintState = open_gpui::Hitbox;

    fn id(&self) -> Option<ElementId> {
        let raw = self.node.as_u128();
        Some(ElementId::from((raw as u64) ^ ((raw >> 64) as u64)))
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
        let mut child = self.child.take().expect("node frame child present");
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
        // Record node BEFORE prepainting children so child PortHandles attach to this node.
        self.bridge.record_node(
            self.node,
            self.canonical_pos,
            self.origin,
            bounds,
            self.overview_mode,
        );
        let hitbox = window.insert_hitbox(bounds, open_gpui::HitboxBehavior::Normal);
        child.prepaint(window, cx);
        hitbox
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
        // Backdrop group/comment frames (z_index < 0) paint underneath resting edges, so let
        // empty-interior left clicks bubble through to the canvas (for edge picking, marquee
        // selection inside groups, and zero-drag backdrop selection on release).
        if !self.is_backdrop {
            let node = self.node;
            let hitbox = hitbox.clone();
            let on_select = Rc::clone(&self.on_select);
            window.on_mouse_event(
                move |event: &MouseDownEvent, phase, window: &mut Window, cx: &mut App| {
                    if phase.bubble()
                        && event.button == MouseButton::Left
                        && hitbox.is_mouse_event_target(window)
                    {
                        cx.stop_propagation();
                        on_select(node, event.position, event.modifiers, window, cx);
                    }
                },
            );
        }
        child.paint(window, cx);
    }
}
