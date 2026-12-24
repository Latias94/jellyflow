use super::*;
use jellyflow::{CanvasA11yElement, CanvasA11yFormatter};

pub(super) struct Accessibility<'a> {
    pub(super) formatter: &'a dyn CanvasA11yFormatter,
    pub(super) titles: RefCell<FxHashMap<NodeId, String>>,
}

impl Accessibility<'_> {
    pub(super) fn describe_canvas(
        &self,
        ui: &mut Ui,
        response: &Response,
        canvas_id: Id,
        frame: &FramePlan,
        projection: Projection,
        view: &jellyflow::CanvasView,
    ) {
        let selection = view.selection();
        response.widget_info(|| {
            let label = self.formatter.format(CanvasA11yElement::Canvas {
                total_nodes: frame.stats.total_nodes,
                selected_nodes: selection.nodes.len(),
                total_edges: frame.stats.total_edges,
                zoom: frame.viewport.zoom,
            });
            WidgetInfo::labeled(Role::Region, true, label)
        });
        if !ui.ctx().has_accesskit_node(response.id) {
            return;
        }
        let titles = self.titles.borrow();
        let title = |id: &NodeId| titles.get(id).map(String::as_str);
        let focused = selection
            .nodes
            .first()
            .filter(|_| selection.nodes.len() == 1)
            .and_then(title);
        let announcement = self.formatter.format(CanvasA11yElement::Selection {
            selection,
            focused_title: focused,
        });
        ui.ctx()
            .accesskit_node_builder(response.id, |node| node.set_description(announcement));
        if let Some(map) = frame.minimap_projection {
            let rect = projection
                .screen_rect(map.panel_rect)
                .intersect(ui.clip_rect());
            if rect.is_positive() {
                let panel = ui.interact(rect, canvas_id.with("minimap-landmark"), Sense::hover());
                panel.widget_info(|| {
                    WidgetInfo::labeled(
                        Role::Group,
                        true,
                        self.formatter.format(CanvasA11yElement::MiniMap {
                            visible_nodes: frame.stats.visible_nodes,
                            total_nodes: frame.stats.total_nodes,
                            zoom: frame.viewport.zoom,
                        }),
                    )
                });
            }
        }
        let plan = &frame.edge_plan;
        for item in &plan.summary_brackets {
            if let Some(path) = plan.bracket_path(item)
                && let Some(center) = projection.canvas(path.label.point)
            {
                let response = ui.interact(
                    Rect::from_center_size(center, Vec2::splat(12.)),
                    canvas_id.with(("summary", item.summary_node)),
                    Sense::hover(),
                );
                response.widget_info(|| {
                    WidgetInfo::labeled(
                        Role::Group,
                        true,
                        self.formatter
                            .format(CanvasA11yElement::SummaryBracket(item)),
                    )
                });
                ui.ctx()
                    .accesskit_node_builder(response.id, |node| node.set_selected(item.selected));
            }
        }
        for item in plan.resting_edges.iter().chain(&plan.elevated_edges) {
            if let Some(path) = plan.path(item, view)
                && let Some(center) = projection.canvas(path.label.point)
            {
                let bounds = Rect::from_center_size(center, Vec2::splat(12.0));
                let branch = ui.interact(bounds, canvas_id.with(item.view_edge), Sense::hover());
                branch.widget_info(|| {
                    WidgetInfo::labeled(
                        Role::Group,
                        true,
                        self.formatter.format(CanvasA11yElement::Connection {
                            structural: item.is_derived_structural(),
                            source: item.source,
                            target: item.target,
                            source_title: title(&item.source),
                            target_title: title(&item.target),
                            selected: item.selected,
                        }),
                    )
                });
                ui.ctx()
                    .accesskit_node_builder(branch.id, |node| node.set_selected(item.selected));
            }
        }
    }

    pub(super) fn describe_card<S: GraphSource + ?Sized>(
        &self,
        ui: &Ui,
        child_id: Id,
        item: &NodeLayoutItem,
        accessible_label: Option<String>,
        source: &S,
    ) {
        if let Some(response) = ui.ctx().read_response(child_id)
            && ui.ctx().has_accesskit_node(child_id)
        {
            let title = accessible_label.filter(|s| !s.trim().is_empty());
            response.widget_info(|| {
                let node = source.node(item.id);
                let kind_label = node
                    .as_ref()
                    .filter(|_| title.is_none())
                    .map(|n| n.kind.as_ref())
                    .filter(|s| !s.trim().is_empty());
                let label = self.formatter.format(CanvasA11yElement::Node {
                    item,
                    title: title.as_deref(),
                    kind_label,
                });
                WidgetInfo::labeled(Role::Group, true, label)
            });
            if let Some(title) = title {
                self.titles.borrow_mut().insert(item.id, title);
            }
            ui.ctx()
                .accesskit_node_builder(child_id, |node| node.set_selected(item.selected));
        }
    }
}
