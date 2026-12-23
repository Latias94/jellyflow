//! English fallback labels for hosts exposing the canvas to assistive technology.

use crate::{NodeId, NodeLayoutItem, PortId, Selection};

fn count(n: usize, noun: &str) -> String {
    let suffix = if n == 1 { "" } else { "s" };
    format!("{n} {noun}{suffix}")
}

#[must_use]
pub fn format_canvas_a11y_label(
    total_nodes: usize,
    selected_nodes: usize,
    total_edges: usize,
    zoom: f32,
) -> String {
    let percent = zoom_percent(zoom);
    format!(
        "Canvas, {}, {selected_nodes} selected, {}, {percent:.0}% zoom",
        count(total_nodes, "node"),
        count(total_edges, "edge")
    )
}

#[must_use]
pub fn format_node_a11y_label(
    title: &str,
    kind_label: Option<&str>,
    selected: bool,
    collapsed: bool,
    hidden_count: usize,
) -> String {
    let mut label = if title.trim().is_empty() {
        "Untitled node"
    } else {
        title.trim()
    }
    .to_owned();
    if let Some(kind) = kind_label.map(str::trim).filter(|s| !s.is_empty()) {
        label.push_str(", ");
        label.push_str(kind);
    }
    if selected {
        label.push_str(", selected");
    }
    if collapsed {
        label.push_str(", collapsed");
    }
    if hidden_count > 0 {
        label.push_str(&format!(", {} hidden", count(hidden_count, "node")));
    }
    label
}

#[must_use]
pub fn format_selection_announcement(
    selected_nodes: usize,
    selected_edges: usize,
    focused_title: Option<&str>,
) -> String {
    match (selected_nodes, selected_edges) {
        (0, 0) => "Selection cleared".to_owned(),
        (1, 0) if focused_title.is_some_and(|s| !s.trim().is_empty()) => {
            format!("{} selected", focused_title.unwrap().trim())
        }
        (n, 0) => format!("{} selected", count(n, "node")),
        (0, n) => format!("{} selected", count(n, "edge")),
        (n, e) => format!("{} and {} selected", count(n, "node"), count(e, "edge")),
    }
}

/// Describe the displayed item, including both independent fold axes.
#[must_use]
pub fn format_node_item_a11y_label(
    item: &crate::NodeLayoutItem,
    custom_label: Option<&str>,
    kind_label: Option<&str>,
) -> String {
    let fallback;
    let title = custom_label.map(str::trim).filter(|s| !s.is_empty());
    let title = if let Some(title) = title {
        title
    } else {
        fallback = format!("Node {}", item.id);
        &fallback
    };
    let mut label = format_node_a11y_label(
        title,
        kind_label,
        item.selected,
        item.collapsed || item.container_collapsed,
        item.collapsed_descendant_count
            .saturating_add(item.collapsed_member_count),
    );
    if item.muted {
        label.push_str(", muted");
    }
    if item.locked {
        label.push_str(", locked");
    }
    label
}

/// Announce structural and authored wires as one edge count.
#[must_use]
pub fn format_selection_announcement_for(
    selection: &crate::Selection,
    focused_title: Option<&str>,
) -> String {
    format_selection_announcement(
        selection.nodes.len(),
        selection
            .edges
            .len()
            .saturating_add(selection.structural_branches.len()),
        focused_title,
    )
}

fn zoom_percent(zoom: f32) -> f64 {
    if zoom.is_finite() && zoom > 0.0 {
        f64::from(zoom) * 100.0
    } else {
        100.0
    }
}

#[derive(Debug, Clone, Copy)]
#[non_exhaustive]
pub struct CanvasA11ySummary {
    pub total_nodes: usize,
    pub selected_nodes: usize,
    pub total_edges: usize,
    pub zoom: f32,
}

impl CanvasA11ySummary {
    #[must_use]
    pub const fn new(
        total_nodes: usize,
        selected_nodes: usize,
        total_edges: usize,
        zoom: f32,
    ) -> Self {
        Self {
            total_nodes,
            selected_nodes,
            total_edges,
            zoom,
        }
    }
}

#[derive(Debug, Clone, Copy)]
#[non_exhaustive]
pub struct NodeA11yContext<'a> {
    pub item: &'a NodeLayoutItem,
    pub title: Option<&'a str>,
    pub kind_label: Option<&'a str>,
}

impl<'a> NodeA11yContext<'a> {
    #[must_use]
    pub const fn new(
        item: &'a NodeLayoutItem,
        title: Option<&'a str>,
        kind_label: Option<&'a str>,
    ) -> Self {
        Self {
            item,
            title,
            kind_label,
        }
    }
}

#[derive(Debug, Clone, Copy)]
#[non_exhaustive]
pub struct SelectionA11yContext<'a> {
    pub selection: &'a Selection,
    pub focused_title: Option<&'a str>,
}

impl<'a> SelectionA11yContext<'a> {
    #[must_use]
    pub const fn new(selection: &'a Selection, focused_title: Option<&'a str>) -> Self {
        Self {
            selection,
            focused_title,
        }
    }
}

#[derive(Debug, Clone, Copy)]
#[non_exhaustive]
pub struct MiniMapA11ySummary {
    pub visible_nodes: usize,
    pub total_nodes: usize,
    pub zoom: f32,
}

impl MiniMapA11ySummary {
    #[must_use]
    pub const fn new(visible_nodes: usize, total_nodes: usize, zoom: f32) -> Self {
        Self {
            visible_nodes,
            total_nodes,
            zoom,
        }
    }
}

#[derive(Debug, Clone, Copy)]
#[non_exhaustive]
pub struct BranchA11yContext<'a> {
    pub source: NodeId,
    pub target: NodeId,
    pub source_title: Option<&'a str>,
    pub target_title: Option<&'a str>,
    pub selected: bool,
}

impl<'a> BranchA11yContext<'a> {
    #[must_use]
    pub const fn new(
        source: NodeId,
        target: NodeId,
        source_title: Option<&'a str>,
        target_title: Option<&'a str>,
        selected: bool,
    ) -> Self {
        Self {
            source,
            target,
            source_title,
            target_title,
            selected,
        }
    }
}

#[derive(Debug, Clone, Copy)]
#[non_exhaustive]
pub struct PortA11yContext<'a> {
    pub port: PortId,
    pub label: Option<&'a str>,
    pub enabled: bool,
}

impl<'a> PortA11yContext<'a> {
    #[must_use]
    pub const fn new(port: PortId, label: Option<&'a str>, enabled: bool) -> Self {
        Self {
            port,
            label,
            enabled,
        }
    }
}

/// Override any subset of the English labels to localize a canvas.
pub trait CanvasA11yFormatter {
    fn canvas_summary(&self, summary: CanvasA11ySummary) -> String {
        format_canvas_a11y_label(
            summary.total_nodes,
            summary.selected_nodes,
            summary.total_edges,
            summary.zoom,
        )
    }

    fn node_label(&self, ctx: NodeA11yContext<'_>) -> String {
        format_node_item_a11y_label(ctx.item, ctx.title, ctx.kind_label)
    }

    fn selection_announcement(&self, ctx: SelectionA11yContext<'_>) -> String {
        format_selection_announcement_for(ctx.selection, ctx.focused_title)
    }

    fn minimap_label(&self, summary: MiniMapA11ySummary) -> String {
        format!(
            "Canvas minimap, {}, {} displayed, {:.0}% zoom",
            count(summary.total_nodes, "node"),
            count(summary.visible_nodes, "node"),
            zoom_percent(summary.zoom)
        )
    }

    fn branch_label(&self, ctx: BranchA11yContext<'_>) -> String {
        let name = |id, title: Option<&str>| {
            title
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map_or_else(|| format!("Node {id}"), str::to_owned)
        };
        format!(
            "Branch from {} to {}{}",
            name(ctx.source, ctx.source_title),
            name(ctx.target, ctx.target_title),
            if ctx.selected { ", selected" } else { "" }
        )
    }

    fn port_label(&self, ctx: PortA11yContext<'_>) -> String {
        let mut label = ctx
            .label
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map_or_else(|| format!("Port {}", ctx.port), str::to_owned);
        if !ctx.enabled {
            label.push_str(", disabled")
        }
        label
    }
    fn edge_label(&self, ctx: BranchA11yContext<'_>) -> String {
        self.branch_label(ctx).replacen("Branch", "Edge", 1)
    }
    fn summary_bracket_label(&self, item: &crate::SummaryBracketPaintItem) -> String {
        format!(
            "Summary {}{}",
            item.summary_node,
            if item.selected { ", selected" } else { "" }
        )
    }
    fn offscreen_indicator_label(&self, item: &crate::OffscreenIndicatorItem) -> String {
        format!(
            "{} offscreen{}",
            count(item.count, "node"),
            if item.includes_selected {
                ", includes selection"
            } else {
                ""
            }
        )
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct DefaultCanvasA11yFormatter;

impl CanvasA11yFormatter for DefaultCanvasA11yFormatter {}
