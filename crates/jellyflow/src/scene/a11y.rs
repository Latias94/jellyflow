//! English fallback labels for hosts exposing the canvas to assistive technology.

use crate::{NodeId, NodeLayoutItem, PortId, Selection};

fn count(n: usize, noun: &str) -> String {
    let suffix = if n == 1 { "" } else { "s" };
    format!("{n} {noun}{suffix}")
}

fn zoom_percent(zoom: f32) -> f64 {
    if zoom.is_finite() && zoom > 0.0 {
        f64::from(zoom) * 100.0
    } else {
        100.0
    }
}

/// Borrowed frame and document data for a single accessibility label.
#[derive(Debug, Clone, Copy)]
#[non_exhaustive]
pub enum CanvasA11yElement<'a> {
    Canvas {
        total_nodes: usize,
        selected_nodes: usize,
        total_edges: usize,
        zoom: f32,
    },
    Node {
        item: &'a NodeLayoutItem,
        title: Option<&'a str>,
        kind_label: Option<&'a str>,
    },
    Selection {
        selection: &'a Selection,
        focused_title: Option<&'a str>,
    },
    MiniMap {
        visible_nodes: usize,
        total_nodes: usize,
        zoom: f32,
    },
    Connection {
        structural: bool,
        source: NodeId,
        target: NodeId,
        source_title: Option<&'a str>,
        target_title: Option<&'a str>,
        selected: bool,
    },
    Port {
        port: PortId,
        label: Option<&'a str>,
        side: Option<crate::HandlePosition>,
        enabled: bool,
    },
    SummaryBracket(&'a crate::SummaryBracketPaintItem),
    OffscreenIndicator(&'a crate::OffscreenIndicatorItem),
}

/// Implement full localization or pass a closure returning None for English fallback.
pub trait CanvasA11yFormatter {
    fn format(&self, element: CanvasA11yElement<'_>) -> String;
}

impl<F: Fn(CanvasA11yElement<'_>) -> Option<String>> CanvasA11yFormatter for F {
    fn format(&self, element: CanvasA11yElement<'_>) -> String {
        self(element).unwrap_or_else(|| default_a11y_label(element))
    }
}

impl<T: CanvasA11yFormatter + ?Sized> CanvasA11yFormatter for std::rc::Rc<T> {
    fn format(&self, element: CanvasA11yElement<'_>) -> String {
        (**self).format(element)
    }
}

impl<T: CanvasA11yFormatter + ?Sized> CanvasA11yFormatter for std::sync::Arc<T> {
    fn format(&self, element: CanvasA11yElement<'_>) -> String {
        (**self).format(element)
    }
}

fn nonempty(text: Option<&str>) -> Option<&str> {
    text.map(str::trim).filter(|s| !s.is_empty())
}

fn name(id: NodeId, title: Option<&str>) -> String {
    nonempty(title).map_or_else(|| format!("Node {id}"), str::to_owned)
}

/// English label for a canvas element, including both fold axes and structural wires.
#[must_use]
pub fn default_a11y_label(element: CanvasA11yElement<'_>) -> String {
    use CanvasA11yElement::*;
    match element {
        Canvas {
            total_nodes,
            selected_nodes,
            total_edges,
            zoom,
        } => format!(
            "Canvas, {}, {selected_nodes} selected, {}, {:.0}% zoom",
            count(total_nodes, "node"),
            count(total_edges, "edge"),
            zoom_percent(zoom)
        ),
        Node {
            item,
            title,
            kind_label,
        } => {
            let mut label = name(item.id, title);
            if let Some(kind) = nonempty(kind_label) {
                label.push_str(", ");
                label.push_str(kind);
            }
            if item.selected {
                label.push_str(", selected");
            }
            if item.collapsed || item.container_collapsed {
                label.push_str(", collapsed");
            }
            let hidden = item
                .collapsed_descendant_count
                .saturating_add(item.collapsed_member_count);
            if hidden > 0 {
                label.push_str(&format!(", {} hidden", count(hidden, "node")));
            }
            if item.muted {
                label.push_str(", muted");
            }
            if item.locked {
                label.push_str(", locked");
            }
            label
        }
        Selection {
            selection,
            focused_title,
        } => {
            let edges = selection
                .edges
                .len()
                .saturating_add(selection.structural_branches.len());
            match (selection.nodes.len(), edges, nonempty(focused_title)) {
                (0, 0, _) => "Selection cleared".into(),
                (1, 0, Some(title)) => format!("{title} selected"),
                (n, 0, _) => format!("{} selected", count(n, "node")),
                (0, n, _) => format!("{} selected", count(n, "edge")),
                (n, e, _) => format!("{} and {} selected", count(n, "node"), count(e, "edge")),
            }
        }
        MiniMap {
            visible_nodes,
            total_nodes,
            zoom,
        } => format!(
            "Canvas minimap, {}, {} displayed, {:.0}% zoom",
            count(total_nodes, "node"),
            count(visible_nodes, "node"),
            zoom_percent(zoom)
        ),
        Connection {
            structural,
            source,
            target,
            source_title,
            target_title,
            selected,
        } => format!(
            "{} from {} to {}{}",
            if structural { "Branch" } else { "Edge" },
            name(source, source_title),
            name(target, target_title),
            if selected { ", selected" } else { "" }
        ),
        Port {
            port,
            label,
            side,
            enabled,
        } => {
            let mut label = if let Some(side) = side {
                let side = match side {
                    crate::HandlePosition::Left => "left",
                    crate::HandlePosition::Right => "right",
                    crate::HandlePosition::Top => "top",
                    crate::HandlePosition::Bottom => "bottom",
                };
                match nonempty(label) {
                    Some(name) => format!("{name}, {side} port"),
                    None => format!("{side} port"),
                }
            } else {
                nonempty(label).map_or_else(|| format!("Port {port}"), str::to_owned)
            };
            if !enabled {
                label.push_str(", disabled");
            }
            label
        }
        SummaryBracket(item) => format!(
            "Summary {}{}",
            item.summary_node,
            if item.selected { ", selected" } else { "" }
        ),
        OffscreenIndicator(item) => format!(
            "{} offscreen{}",
            count(item.count, "node"),
            if item.includes_selected {
                ", includes selection"
            } else {
                ""
            }
        ),
    }
}
