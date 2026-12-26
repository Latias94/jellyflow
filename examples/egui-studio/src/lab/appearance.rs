//! Rust expressions for the native palette and scene styles exposed by the studio.
use super::{AAA_DARK, AAA_LIGHT, DARK};
use egui::Color32;
use jellyflow::{BackgroundPattern, MiniMapLayout};
use jellyflow_egui::{CanvasAppearance, CanvasBackground, CanvasTheme, MiniMapStyle};
use std::fmt::Write;

fn rgba(c: Color32) -> String {
    let [r, g, b, a] = c.to_array();
    format!("egui::Color32::from_rgba_premultiplied({r}, {g}, {b}, {a})")
}

pub(super) fn theme_code(theme: &CanvasTheme, dark: bool) -> String {
    let (name, stock) = if theme == &*AAA_DARK {
        ("high_contrast_dark", &*AAA_DARK)
    } else if theme == &*AAA_LIGHT {
        ("high_contrast_light", &*AAA_LIGHT)
    } else if dark {
        ("dark", &*DARK)
    } else {
        ("light", &CanvasTheme::light())
    };
    let mut overrides = String::new();
    macro_rules! palette {
        ($group:ident: $($field:ident),+) => { $(
            if theme.$group.$field != stock.$group.$field {
                writeln!(overrides, "    theme.{}.{} = {};", stringify!($group), stringify!($field), rgba(theme.$group.$field)).unwrap();
            }
        )+ };
    }
    palette!(surface: background, card, border, ink, muted, grid, grid_major);
    palette!(edges: background, structural, flow, reference, proxied, selected, hover, cut, splice, attach, valid, invalid);
    palette!(labels: background, border, text);
    palette!(interaction: accent, selection, hover, focus, guide, marquee_fill, marquee_stroke, lasso_fill, lasso_stroke, cut_line, handle_fill, handle_stroke);
    palette!(drop: insert, attach, merge_fill, merge_stroke, container_fill, container_stroke, splice, external_fill, external_stroke);
    palette!(minimap: background, border, container, node, node_selected, edge, viewport_fill, viewport_stroke);
    let mutable = if overrides.is_empty() { "" } else { "mut " };
    format!("    let {mutable}theme = CanvasTheme::{name}();\n{overrides}")
}

pub(super) fn minimap_code(m: MiniMapLayout) -> String {
    let i = m.insets;
    format!(
        "    scene.minimap.placement = MiniMapPlacement::{:?};
    scene.minimap.size = ViewSize::new({:?}, {:?});
    scene.minimap.min_viewport = ViewSize::new({:?}, {:?});
    scene.minimap.insets = ViewInsets::new({:?}, {:?}, {:?}, {:?});
    scene.minimap.inner_padding_px = {:?};",
        m.placement,
        m.size.width,
        m.size.height,
        m.min_viewport.width,
        m.min_viewport.height,
        i.top,
        i.right,
        i.bottom,
        i.left,
        m.inner_padding_px
    )
}

fn background_code(bg: CanvasBackground) -> String {
    let plain = CanvasBackground::new(bg.pattern)
        .with_fade_at_low_zoom(bg.fade_at_low_zoom)
        .with_vignette(bg.vignette);
    let mut code = match bg.pattern {
        BackgroundPattern::Dots {
            spacing,
            major_every,
            ..
        } if bg != plain => {
            let mut code = format!("CanvasBackground::legacy_dots({spacing:?})");
            if major_every != 0 {
                write!(code, ".with_major_every({major_every}_u32)").unwrap();
            }
            code
        }
        BackgroundPattern::None => "CanvasBackground::none()".to_owned(),
        p => format!("CanvasBackground::new(BackgroundPattern::{p:?})"),
    };
    write!(code, ".with_fade_at_low_zoom({})", bg.fade_at_low_zoom).unwrap();
    if let Some(v) = bg.vignette {
        write!(
            code,
            ".with_vignette(BackgroundVignette::new({:?}, {:?}, {:?}))",
            v.color, v.strength, v.extent_ratio
        )
        .unwrap();
    }
    code
}

fn minimap_style_code(m: MiniMapStyle) -> String {
    if m == CanvasTheme::floating_minimap_light() {
        return "CanvasTheme::floating_minimap_light()".into();
    }
    if m == CanvasTheme::floating_minimap_dark() {
        return "CanvasTheme::floating_minimap_dark()".into();
    }
    let mut code = String::from("jellyflow_egui::MiniMapStyle::egui_defaults()");
    if m == MiniMapStyle::egui_defaults() {
        return code;
    }
    write!(code, ".with_corner_radius({:?}).with_border_width({:?}).with_node_corner_radius({:?}).with_viewport_corner_radius({:?}).with_viewport_border_width({:?}).with_edge_width({:?})", m.corner_radius, m.border_width, m.node_corner_radius, m.viewport_corner_radius, m.viewport_border_width, m.edge_width).unwrap();
    if let Some(s) = m.shadow {
        write!(
            code,
            ".with_shadow(jellyflow_egui::MiniMapShadow::new({:?}, {:?}, {:?}, {:?}, {}))",
            s.offset_x,
            s.offset_y,
            s.blur_radius,
            s.spread_radius,
            rgba(s.color)
        )
        .unwrap();
    }
    if let Some(c) = m.top_rim {
        write!(code, ".with_top_rim({})", rgba(c)).unwrap();
    }
    code
}

/// Fields without a builder must be assigned on the finished appearance.
pub(super) fn style_fields(a: &CanvasAppearance) -> String {
    let mut code = format!(
        "    appearance.minimap_show_edges = {};\n    appearance.minimap_max_edges = {:?};\n",
        a.minimap_show_edges, a.minimap_max_edges
    );
    if let Some(hull) = a.hull_style {
        let color = |c: Option<Color32>| {
            c.map_or_else(|| "None".to_owned(), |v| format!("Some({})", rgba(v)))
        };
        writeln!(code, "    appearance.hull_style = Some(ContainerHullStyle {{ fill: {}, stroke: {}, stroke_width: {:?}, dash: {:?} }});", color(hull.fill), color(hull.stroke), hull.stroke_width, hull.dash).unwrap();
    }
    code
}

pub(super) fn style_chain(a: &CanvasAppearance) -> String {
    format!(
        "\n        .with_background({})\n        .with_edge_emphasis(EdgeEmphasisMode::{:?})\n        .with_edge_width({:?})\n        .with_minimap_style({})",
        background_code(a.background),
        a.edge_emphasis,
        a.edge_width,
        minimap_style_code(a.minimap_style)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn custom_palette_and_style_round_trip_through_compiled_rust() {
        let mut a = CanvasAppearance::default();
        let tint = Color32::from_rgba_premultiplied(36, 12, 18, 127);
        a.theme.surface.border = tint;
        a.theme.edges.attach = tint;
        a.theme.labels.text = tint;
        a.theme.interaction.lasso_stroke = tint;
        a.theme.drop.external_fill = tint;
        a.theme.minimap.node_selected = tint;
        a.edge_emphasis = jellyflow::EdgeEmphasisMode::Custom(jellyflow::EdgeEmphasisScale {
            structural: 2.,
            ..Default::default()
        });
        a.minimap_style = CanvasTheme::floating_minimap_dark();
        a.minimap_show_edges = false;
        a.minimap_max_edges = Some(42);
        a.hull_style = Some(jellyflow::ContainerHullStyle {
            fill: Some(tint),
            stroke: None,
            stroke_width: 1.5,
            dash: Some([9., 6.]),
        });
        let code = format!(
            "{{\n    use jellyflow::*;\n    use jellyflow_egui::{{CanvasTheme, CanvasAppearance}};\n{}    let mut appearance = CanvasAppearance::default().with_theme(theme){};\n{}    appearance\n}}",
            theme_code(&a.theme, true),
            style_chain(&a),
            style_fields(&a)
        );
        assert_eq!(
            code,
            include_str!("../../tests/fixtures/palette.rs")
                .replace("\r\n", "\n")
                .trim()
        );
        let restored = include!("../../tests/fixtures/palette.rs");
        assert_eq!(a, restored);
    }
}
