use super::*;

pub(super) fn describe_canvas(
    ui: &mut Ui,
    response: &Response,
    canvas_id: Id,
    frame: &FramePlan,
    projection: Projection,
    view: &jellyflow::CanvasView,
) {
    response.widget_info(|| {
        let selection = view.selection();
        let label = jellyflow::format_canvas_a11y_label(
            frame.stats.total_nodes,
            selection.nodes.len(),
            frame.stats.total_edges,
            frame.viewport.zoom,
        );
        WidgetInfo::labeled(Role::Region, true, label)
    });
    if ui.ctx().has_accesskit_node(response.id) {
        ui.ctx().accesskit_node_builder(response.id, |node| {
            let selection = view.selection();
            node.set_description(jellyflow::format_selection_announcement_for(
                selection, None,
            ));
        });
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
        response.widget_info(|| {
            let label =
                jellyflow::format_node_item_a11y_label(item, accessible_label.as_deref(), None);
            WidgetInfo::labeled(Role::Group, true, label)
        });
        ui.ctx()
            .accesskit_node_builder(child_id, |node| node.set_selected(item.selected));
    }
}
