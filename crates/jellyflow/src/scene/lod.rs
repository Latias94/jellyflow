use crate::{CanvasSize, CanvasView, NodeId, ViewSize};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ZoomMeasurementPolicy {
    #[default]
    FreezeMeasuredDuringZoom,
    Live,
}

/// Semantic Level-of-Detail tier assigned to mounted nodes so toolkits without GPU subtree scaling
/// (such as upstream GPUI / `gpui-kit`, `egui`, and `iced`) stay crisp and fast across zoom levels.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NodeLod {
    /// Full rich-text / interactive card rendering; measurements are canonical.
    #[default]
    Full,
    /// Condensed title + key metadata summary card; measurements are presentation-only.
    Compact,
    /// Lightweight colored overview tile / block; measurements are presentation-only.
    Overview,
}

#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct RenderLayoutOptions {
    pub viewport_size: ViewSize,
    pub cull_margin_px: f32,
    /// Maximum screen-space reach of custom edge ink for standalone layout.
    /// For engine frames, set this on the reusable MountPlan instead.
    pub edge_paint_margin_px: f32,
    pub include_unmeasured_offscreen: bool,
    /// Zoom below this threshold switches cards to [`NodeLod::Compact`] (unless below overview).
    pub compact_zoom_threshold: Option<f32>,
    /// Zoom below this threshold switches cards to [`NodeLod::Overview`].
    pub overview_zoom_threshold: Option<f32>,
    pub compact_min_extent_px: Option<f32>,
    pub overview_min_extent_px: Option<f32>,
    pub zoom_measurement_policy: ZoomMeasurementPolicy,
    pub edge_lod_policy: crate::profile::EdgeLodPolicy,
    pub lod_hysteresis: f32,
    pub previous_lod: Option<NodeLod>,
    pub keep_selected_full_lod: bool,
    pub editing_node: Option<NodeId>,
    /// Includes a label anchor for unlabeled edges when an adapter supplies a custom renderer.
    pub include_unlabeled_edge_labels: bool,
    pub show_resize_handles: bool,
    pub resize_handle_style: crate::ResizeHandleStyle,
    pub show_bend_handles: bool,
    pub show_reconnect_knobs: bool,
    pub min_resize_handle_extent_px: f32,
    pub reconnect_knob_min_span_px: f32,
    pub reconnect_knob_inset_px: f32,
    pub edge_crossings: crate::EdgeCrossingPolicy,
}

impl Default for RenderLayoutOptions {
    fn default() -> Self {
        Self {
            viewport_size: ViewSize::default(),
            cull_margin_px: 128.0,
            edge_paint_margin_px: 32.,
            include_unmeasured_offscreen: false,
            compact_zoom_threshold: None,
            overview_zoom_threshold: None,
            compact_min_extent_px: None,
            overview_min_extent_px: None,
            zoom_measurement_policy: ZoomMeasurementPolicy::default(),
            edge_lod_policy: crate::profile::EdgeLodPolicy::default(),
            lod_hysteresis: 0.0,
            previous_lod: None,
            keep_selected_full_lod: false,
            editing_node: None,
            include_unlabeled_edge_labels: false,
            show_resize_handles: true,
            resize_handle_style: Default::default(),
            show_bend_handles: true,
            show_reconnect_knobs: true,
            min_resize_handle_extent_px: 28.0,
            reconnect_knob_min_span_px: 48.0,
            reconnect_knob_inset_px: 14.0,
            edge_crossings: Default::default(),
        }
    }
}

impl RenderLayoutOptions {
    #[must_use]
    pub const fn with_node_min_extent_px(
        mut self,
        compact: Option<f32>,
        overview: Option<f32>,
    ) -> Self {
        self.compact_min_extent_px = compact;
        self.overview_min_extent_px = overview;
        self
    }

    #[must_use]
    pub const fn with_zoom_measurement_policy(mut self, policy: ZoomMeasurementPolicy) -> Self {
        self.zoom_measurement_policy = policy;
        self
    }

    #[must_use]
    pub fn with_viewport_size(mut self, viewport_size: ViewSize) -> Self {
        self.viewport_size = viewport_size;
        self
    }

    #[must_use]
    pub fn with_lod_thresholds(mut self, compact: Option<f32>, overview: Option<f32>) -> Self {
        self.compact_zoom_threshold = compact;
        self.overview_zoom_threshold = overview;
        self
    }

    #[must_use]
    pub const fn with_lod_hysteresis(mut self, hysteresis: f32) -> Self {
        self.lod_hysteresis = hysteresis;
        self
    }

    #[must_use]
    pub const fn with_previous_lod(mut self, lod: Option<NodeLod>) -> Self {
        self.previous_lod = lod;
        self
    }

    #[must_use]
    pub const fn with_keep_selected_full_lod(mut self, keep: bool) -> Self {
        self.keep_selected_full_lod = keep;
        self
    }

    #[must_use]
    pub const fn with_editing_node(mut self, node: Option<NodeId>) -> Self {
        self.editing_node = node;
        self
    }

    #[must_use]
    pub const fn with_cull_margin(mut self, margin_px: f32) -> Self {
        self.cull_margin_px = margin_px;
        self
    }

    #[must_use]
    pub const fn with_include_unlabeled_edge_labels(mut self, include: bool) -> Self {
        self.include_unlabeled_edge_labels = include;
        self
    }

    #[must_use]
    pub const fn with_include_unmeasured_offscreen(mut self, include: bool) -> Self {
        self.include_unmeasured_offscreen = include;
        self
    }

    #[must_use]
    pub fn resolve_lod(&self, zoom: f32) -> NodeLod {
        let active = |t: &f32| t.is_finite() && *t > 0.0;
        let overview = self.overview_zoom_threshold.filter(active);
        let compact = self
            .compact_zoom_threshold
            .filter(active)
            .filter(|&cp| overview.is_none_or(|ov| ov < cp));
        // Each boundary has its own deadband. An absent tier contributes no boundary.
        let h = if self.lod_hysteresis.is_finite() {
            self.lod_hysteresis.clamp(0.0, 0.25)
        } else {
            0.0
        };
        let below = |threshold: f32, was_below: bool| {
            let margin = match self.previous_lod {
                None => 0.0,
                Some(_) if was_below => h,
                Some(_) => -h,
            };
            zoom < threshold + margin
        };
        if overview.is_some_and(|ov| below(ov, self.previous_lod == Some(NodeLod::Overview))) {
            NodeLod::Overview
        } else if compact.is_some_and(|cp| below(cp, self.previous_lod != Some(NodeLod::Full))) {
            NodeLod::Compact
        } else {
            NodeLod::Full
        }
    }

    pub(crate) fn item_lod(
        &self,
        view: &CanvasView,
        id: NodeId,
        lod: NodeLod,
        selected: bool,
        size: Option<CanvasSize>,
    ) -> NodeLod {
        if let Some(override_lod) = view.node_lod_override(id) {
            override_lod
        } else if lod == NodeLod::Overview {
            NodeLod::Overview
        } else if self.editing_node == Some(id) || self.keep_selected_full_lod && selected {
            NodeLod::Full
        } else {
            let zoom = view.viewport().zoom;
            let below = |threshold: Option<f32>| {
                size.is_some_and(|size| {
                    threshold.is_some_and(|threshold| {
                        threshold.is_finite()
                            && threshold > 0.0
                            && (size.width * zoom).min(size.height * zoom) < threshold
                    })
                })
            };
            if below(self.overview_min_extent_px) {
                NodeLod::Overview
            } else if lod == NodeLod::Full && below(self.compact_min_extent_px) {
                NodeLod::Compact
            } else {
                lod
            }
        }
    }
}
