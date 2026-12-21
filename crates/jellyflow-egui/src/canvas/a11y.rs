use super::*;

pub(super) fn describe_canvas(
    ui: &mut Ui,
    response: &Response,
    canvas_id: Id,
    frame: &FramePlan,
    projection: Projection,
    view: &jellyflow::CanvasView,
) {
    let visible_nodes = frame.backdrop_nodes.len() + frame.foreground_nodes.len();
    let selected_nodes = view.selection().nodes.len();
    response.widget_info(|| {
        WidgetInfo::labeled(
            Role::Region,
            true,
            format!("Jellyflow canvas, {visible_nodes} visible nodes, {selected_nodes} selected"),
        )
    });
    if ui.ctx().has_accesskit_node(response.id) {
        let plan = &frame.edge_plan;
        for item in plan.resting_edges.iter().chain(&plan.elevated_edges) {
            if item.is_derived_structural()
                && let Some(path) = item.path.path(view)
                && let Some(center) = projection.canvas(path.label.point)
            {
                let bounds = Rect::from_center_size(center, Vec2::splat(12.0));
                let branch = ui.interact(bounds, canvas_id.with(item.view_edge), Sense::hover());
                branch.widget_info(|| {
                    WidgetInfo::labeled(
                        Role::Group,
                        true,
                        format!("Branch from {} to {}", item.source, item.target),
                    )
                });
                // egui's WidgetInfo::selected sets toggled, not AccessKit's selection state.
                ui.ctx()
                    .accesskit_node_builder(branch.id, |node| node.set_selected(item.selected));
            }
        }
    }
}

pub(super) fn describe_card(
    ui: &Ui,
    child_id: Id,
    item: &NodeLayoutItem,
    accessible_label: Option<String>,
) {
    if let Some(response) = ui.ctx().read_response(child_id) {
        let base = accessible_label
            .filter(|label| !label.is_empty())
            .unwrap_or_else(|| format!("Node {}", item.id));
        let label = format_node_accessible_label(&base, item);
        response.widget_info(|| WidgetInfo::labeled(Role::Group, true, label.clone()));
        ui.ctx()
            .accesskit_node_builder(child_id, |node| node.set_selected(item.selected));
    }
}

fn format_node_accessible_label(base: &str, item: &NodeLayoutItem) -> String {
    let mut parts = Vec::new();
    if item.selected {
        parts.push("selected");
    }
    if item.collapsed || item.container_collapsed {
        parts.push("collapsed");
    }
    if item.muted {
        parts.push("muted");
    }
    if item.locked {
        parts.push("locked");
    }
    if parts.is_empty() {
        base.to_owned()
    } else {
        format!("{base} ({})", parts.join(", "))
    }
}
