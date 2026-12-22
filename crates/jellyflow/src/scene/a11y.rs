//! English fallback labels for hosts exposing the canvas to assistive technology.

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
    let percent = if zoom.is_finite() && zoom > 0.0 {
        f64::from(zoom) * 100.0
    } else {
        100.0
    };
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
