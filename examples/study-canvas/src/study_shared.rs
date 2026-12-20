//! Renderer-independent behavior shared by the two Study examples.
use std::cell::RefCell;
use std::collections::HashMap;

use jellyflow::{
    BranchAttachment, BranchConnectorStyle, CanvasEngine, CanvasPoint, CanvasProfile, CanvasSize,
    DropIntent, DropPreview, EdgeRoute, GraphId, GraphSource, NodeId,
};
use jellyflow_layout::LayoutGeometry;
use jellyflow_mindmap::{MindmapTheme, NodeShape, ResolvedNodeTheme, document_root_branch_index};

#[derive(Default)]
pub struct BranchPalette {
    key: Option<(GraphId, u64)>,
    indices: HashMap<NodeId, usize>,
}

pub type PaletteCache = RefCell<BranchPalette>;

pub fn palette_index(
    cache: &PaletteCache,
    source: &impl GraphSource,
    branch: NodeId,
) -> Option<usize> {
    let Some(rev) = source.revisions() else {
        // Transaction projections are unversioned.
        return document_root_branch_index(source, branch);
    };
    let mut palette = cache.borrow_mut();
    let key = (source.source_id(), rev.topology);
    if palette.key != Some(key) {
        palette.indices.clear();
        source.for_each_branch_child(None, &mut |root| {
            let mut index = 0;
            source.for_each_branch_child(Some(root), &mut |child| {
                palette.indices.insert(child, index);
                index += 1;
            });
            source.for_each_branch_summary_child(root, &mut |summary| {
                if let Some(range) = source.node(summary).and_then(|node| node.branch_summary)
                    && let Some(index) = range
                        .targets
                        .iter()
                        .filter_map(|id| palette.indices.get(id))
                        .min()
                        .copied()
                {
                    palette.indices.insert(summary, index);
                }
            });
        });
        palette.key = Some(key);
    }
    palette.indices.get(&branch).copied()
}

pub fn card_style(
    cache: &PaletteCache,
    source: &impl GraphSource,
    theme: &MindmapTheme,
    id: NodeId,
) -> (ResolvedNodeTheme, Option<f32>) {
    let mut depth = 0_u16;
    let mut root_branch = None;
    let mut attachment = None;
    let mut current = id;
    while let Some(node) = source.node(current) {
        attachment =
            attachment.or_else(|| node.branch_connector.and_then(|style| style.attachment));
        let Some(parent) = node.hierarchy_parent() else {
            break;
        };
        depth = depth.saturating_add(1);
        root_branch = Some(current);
        current = parent;
    }
    let index = root_branch.and_then(|branch| palette_index(cache, source, branch));
    if source
        .node(id)
        .is_some_and(|node| node.branch_summary.is_some())
    {
        let summary = theme.resolve_summary_style(depth, index);
        return (
            summary.node,
            summary.node.underlined.then_some(summary.stroke_width_px),
        );
    }
    let style_depth = if depth == 0 && source.node(id).is_some_and(|node| node.container.is_some())
    {
        2
    } else {
        depth
    };
    let mut style = theme.resolve_node_style(style_depth, index);
    if let Some(BranchAttachment::BottomUnderline { min_depth, .. }) = attachment
        && depth >= min_depth
    {
        style.shape = NodeShape::Underline;
        style.underlined = true;
        style.fill = style.fill.with_alpha(0);
        style.border = style.border.with_alpha(0);
        style.border_width_px = 0.;
        style.radius_px = 0.;
    }
    (style, None)
}

pub fn next_connector(
    source: &impl GraphSource,
    theme: &MindmapTheme,
    node: NodeId,
) -> Option<BranchConnectorStyle> {
    let card = source.node(node)?;
    let mut parent = card.hierarchy_parent();
    let mut inherited = theme.skeleton.branch.route;
    while let Some(ancestor) = parent.and_then(|id| source.node(id)) {
        if let Some(route) = ancestor.branch_connector.and_then(|style| style.route) {
            inherited = route;
            break;
        }
        parent = ancestor.hierarchy_parent();
    }
    let underline = BranchConnectorStyle::new()
        .with_route(EdgeRoute::mindmap_branch())
        .with_attachment(BranchAttachment::bottom_underline(1));
    let fork = BranchConnectorStyle::new()
        .with_route(EdgeRoute::fork_spine())
        .with_attachment(BranchAttachment::SideCenter);
    let (first, second) = if matches!(inherited, EdgeRoute::ForkSpine { .. }) {
        (underline, fork)
    } else {
        (fork, underline)
    };
    match card.branch_connector {
        None => Some(first),
        Some(style) if style == first => Some(second),
        _ => None,
    }
}

/// Discard measurements and in-flight geometry, retaining the user's camera and document view.
pub fn reset_theme(engine: &mut CanvasEngine, source: &impl GraphSource, profile: CanvasProfile) {
    let mut fresh = CanvasEngine::new(profile);
    fresh.restore_view_state(source, engine.view().save_state());
    fresh.set_tool_mode(engine.tool_mode());
    fresh.set_emphasis_mode(engine.view().emphasis_mode().clone());
    *engine = fresh;
}

/// Walk occupied intervals outward from the insertion band on the sibling axis.
pub fn root_drop_position(
    source: &impl GraphSource,
    preview: &DropPreview,
    geometry: &LayoutGeometry,
    fallback: CanvasSize,
    size: CanvasSize,
    gap: f32,
) -> Option<CanvasPoint> {
    let DropIntent::InsertSibling {
        parent: None,
        after_node,
        indicator_start,
        indicator_end,
        ..
    } = preview.intent
    else {
        return None;
    };
    let horizontal = indicator_start.x == indicator_end.x && indicator_start.y != indicator_end.y;
    let axes = |x, y| if horizontal { (y, x) } else { (x, y) };
    let (cross, line) = axes(indicator_start.x, indicator_start.y);
    let (width, height) = axes(size.width, size.height);
    let before = after_node.is_some()
        && (preview.target_node.is_none() || preview.target_node == after_node);
    let mut intervals = Vec::new();
    source.for_each_node(&mut |node| {
        if node.hidden {
            return;
        }
        let bounds = node
            .sizing
            .resolve(geometry.node_sizes.get(&node.id).copied(), fallback);
        let (left, top) = axes(node.pos.x, node.pos.y);
        let (w, h) = axes(bounds.width, bounds.height);
        if left < cross + width + gap && left + w + gap > cross {
            intervals.push((top, top + h));
        }
    });
    intervals.sort_by(|a, b| {
        if before {
            b.1.total_cmp(&a.1)
        } else {
            a.0.total_cmp(&b.0)
        }
    });
    let mut pos = if before {
        line - height - gap
    } else {
        line + gap
    };
    for (start, end) in intervals {
        if pos < end + gap && pos + height + gap > start {
            pos = if before {
                start - gap - height
            } else {
                end + gap
            };
        }
    }
    let (x, y) = axes(cross, pos);
    Some(CanvasPoint::new(x, y))
}
