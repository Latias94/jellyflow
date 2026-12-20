//! Set JELLYFLOW_STYLES_PNG to export the four headless Study canvases.
use super::*;
use crate::mindmap::topic;
use egui::{Pos2, RawInput, TextureId, epaint::Primitive};
use jellyflow::{BranchConnectorStyle, BranchSummary, ViewportTransform};

const WIDTH: usize = 1024;
const HEIGHT: usize = 592;
const HEADER: f32 = 64.;
const SCALE: usize = 2;

fn diagram(preset: Preset) -> StudyGraph {
    use BranchSide::{Auto, Left, Right};
    let mut graph = StudyGraph::new();
    let (title, branches): (_, &[(BranchSide, &str, &[&str])]) = match preset {
        Preset::Organic => (
            "Blue planet",
            &[
                (Left, "Coasts", &["Salt marshes", "Tide pools", "Mangroves"]),
                (Left, "Open sea", &["Sunlit zone", "Twilight zone"]),
                (Left, "Seafloor", &["Deep trenches", "Thermal vents"]),
                (Right, "Circulation", &["Surface winds", "Ocean currents"]),
                (
                    Right,
                    "Marine life",
                    &["Plankton", "Fish schools", "Whales"],
                ),
                (Right, "Climate", &["Carbon storage", "Heat exchange"]),
            ],
        ),
        Preset::Balanced => (
            "Coral",
            &[
                (Left, "Habitat", &["Lagoon", "Reef crest", "Fore reef"]),
                (Left, "Partners", &["Algae", "Polyps"]),
                (Left, "Growth", &["Light", "Minerals"]),
                (Right, "Threats", &["Heat", "Pollution"]),
                (Right, "Survey", &["Cover", "Diversity", "Recovery"]),
                (Right, "Protection", &["Reserves", "Nurseries"]),
            ],
        ),
        Preset::Radial => (
            "Tidal patterns",
            &[
                (Auto, "Gravity", &[]),
                (Auto, "Moon", &[]),
                (Auto, "Sun", &[]),
                (Auto, "Spring", &[]),
                (Auto, "Neap", &[]),
                (Auto, "Range", &[]),
                (Auto, "Flood", &[]),
                (Auto, "Ebb", &[]),
                (Auto, "Slack", &[]),
                (Auto, "Phase", &[]),
            ],
        ),
        Preset::Midnight => (
            "Deep sea",
            &[
                (Left, "Conditions", &["Cold water", "High pressure"]),
                (
                    Left,
                    "Creatures",
                    &["Anglerfish", "Giant squid", "Vampire squid"],
                ),
                (Left, "Light", &["Signals", "Camouflage"]),
                (Right, "Food", &["Marine snow", "Whale falls"]),
                (Right, "Vents", &["Sulfur", "Microbes", "Tube worms"]),
                (Right, "Exploration", &["Sonar", "Dive robots"]),
            ],
        ),
        _ => unreachable!(),
    };
    let root = topic(&mut graph, title, None, Auto);
    for &(side, label, children) in branches {
        let parent = topic(&mut graph, label, Some(root), side);
        let targets: Vec<_> = children
            .iter()
            .map(|title| topic(&mut graph, title, Some(parent), side))
            .collect();
        if label == "Habitat" {
            graph.nodes.get_mut(&parent).unwrap().branch_connector =
                Some(BranchConnectorStyle::new().with_route(EdgeRoute::fork_spine()));
        }
        if matches!(label, "Threats" | "Food") {
            let title = if label == "Threats" {
                "Stress"
            } else {
                "Nutrients"
            };
            let id = topic(&mut graph, title, None, side);
            graph.nodes.get_mut(&id).unwrap().branch_summary =
                Some(BranchSummary::new(parent, targets));
            if label == "Threats" {
                topic(&mut graph, "Bleaching", Some(id), side);
            }
        }
    }
    graph
}

fn prepare(scene: &mut StudyScene, ui: &Ui) {
    let store = StudyStore::new(diagram(scene.preset));
    let mut graph = store.graph().clone();
    for node in graph.nodes.values_mut() {
        let style = styles::node_style(&scene.palette, &scene.theme, &store, node.id);
        let has_children = store
            .graph()
            .nodes
            .values()
            .any(|child| child.branch_parent == Some(node.id));
        let CanvasSize { width, height } =
            styles::topic_size(ui.painter(), &node.data.title, style, has_children);
        // Keep the ray endpoints clear of the hub's rounded corners.
        node.sizing = if scene.preset == Preset::Radial && !has_children {
            NodeSizing::fixed(width.max(104.), height.max(54.))
        } else {
            NodeSizing::fixed(width, height)
        };
    }
    scene.store = StudyStore::new(graph);
    assert!(apply_mindmap_layout(&mut scene.store, None, scene.layout_mode).unwrap());
    scene.settle_pass = 2;
    scene.theme_layout_pending = false;
    scene.canvas.appearance.minimap = MiniMapPlacement::Hidden;
    scene.canvas.engine.sync(&scene.store);
    let mut bounds = Rect::NOTHING;
    let mut rects = Vec::new();
    for node in scene.store.graph().nodes.values() {
        let bounds_node = scene
            .canvas
            .engine
            .view()
            .node_rect(&scene.store, node.id)
            .unwrap();
        let rect = Rect::from_min_size(
            pos2(node.pos.x, node.pos.y),
            vec2(bounds_node.size.width, bounds_node.size.height),
        );
        assert!(
            rects.iter().all(|&r| !rect.intersects(r)),
            "overlap at {}",
            node.data.title
        );
        rects.push(rect);
        bounds = bounds.union(rect);
    }
    let available = vec2(WIDTH as f32, HEIGHT as f32 - HEADER);
    let zoom = ((available - vec2(80., 60.)) / bounds.size()).min_elem();
    let pan = available * (0.5 / zoom) - bounds.center().to_vec2();
    let viewport = Rect::from_min_size(Pos2::ZERO, available).shrink(28.);
    for rect in rects {
        let screen = Rect::from_min_size(
            ((rect.min.to_vec2() + pan) * zoom).to_pos2(),
            rect.size() * zoom,
        );
        assert!(
            viewport.contains_rect(screen),
            "clipped topic in {:?}",
            scene.preset
        );
    }
    scene
        .canvas
        .engine
        .set_viewport(ViewportTransform::new(CanvasPoint::new(pan.x, pan.y), zoom).unwrap());
}

#[test]
fn styles_showcase() {
    let path = std::env::var_os("JELLYFLOW_STYLES_PNG");
    let mut pixels = path
        .as_ref()
        .map(|_| vec![0u8; 4 * WIDTH * HEIGHT * SCALE * SCALE * 3]);
    for (panel, (preset, detail)) in [
        (Preset::Organic, "Light   /   Tapered branches"),
        (Preset::Balanced, "Fork spine   /   Summary"),
        (Preset::Radial, "Dark   /   360°"),
        (Preset::Midnight, "Organic underline   /   Summary"),
    ]
    .into_iter()
    .enumerate()
    {
        let ctx = Context::default();
        let mut scene = StudyScene::new(false);
        scene.set_preset(preset);
        let mut input = RawInput {
            screen_rect: Some(Rect::from_min_size(
                Pos2::ZERO,
                vec2(WIDTH as f32, HEIGHT as f32),
            )),
            ..Default::default()
        };
        input
            .viewports
            .get_mut(&egui::ViewportId::ROOT)
            .unwrap()
            .native_pixels_per_point = Some(SCALE as f32);
        let mut output = ctx.run_ui(input, |ui| {
            prepare(&mut scene, ui);
            ui.spacing_mut().item_spacing.y = 0.;
            let (header, _) = ui.allocate_exact_size(vec2(WIDTH as f32, HEADER), Sense::hover());
            let palette = &scene.theme.palette;
            ui.painter()
                .rect_filled(header, 0, color(palette.surface.background));
            ui.painter().text(
                pos2(32., 34.),
                Align2::LEFT_CENTER,
                preset.label(),
                FontId::proportional(24.),
                color(palette.text_primary),
            );
            ui.painter().text(
                pos2(WIDTH as f32 - 32., 34.),
                Align2::RIGHT_CENTER,
                detail,
                FontId::proportional(15.),
                color(palette.text_secondary),
            );
            ui.painter().hline(
                32.0..=WIDTH as f32 - 32.,
                HEADER - 1.,
                Stroke::new(1., color(palette.card_border)),
            );
            scene.render_canvas(&ctx, ui);
            if panel % 2 == 1 {
                ui.painter().vline(
                    0.5,
                    0.0..=HEIGHT as f32,
                    Stroke::new(1., color(scene.theme.palette.card_border)),
                );
            }
        });
        if let Some(pixels) = &mut pixels {
            let width = WIDTH * SCALE;
            let offset = (panel / 2 * HEIGHT * SCALE * 2 + panel % 2) * width;
            rasterize(
                &mut pixels[offset * 3..],
                width * 2,
                [WIDTH, HEIGHT],
                &ctx,
                &mut output,
            );
        }
        output.textures_delta.clear();
    }
    if let (Some(path), Some(pixels)) = (path, pixels) {
        let file = std::io::BufWriter::new(std::fs::File::create(path).unwrap());
        let mut encoder = png::Encoder::new(
            file,
            (WIDTH * SCALE * 2) as u32,
            (HEIGHT * SCALE * 2) as u32,
        );
        encoder.set_color(png::ColorType::Rgb);
        encoder
            .write_header()
            .unwrap()
            .write_image_data(&pixels)
            .unwrap();
    }
}

// A settled frame may refer to glyphs uploaded across several passes.
fn rasterize(
    pixels: &mut [u8],
    stride: usize,
    [width, height]: [usize; 2],
    ctx: &Context,
    output: &mut egui::FullOutput,
) {
    let id = TextureId::Managed(0);
    let mut atlas = None;
    for delta in &output.textures_delta.set[&id] {
        let egui::ImageData::Color(image) = &delta.image;
        if let Some([x, y]) = delta.pos {
            let full: &mut egui::ColorImage = atlas.as_mut().unwrap();
            for row in 0..image.height() {
                let dst = (y + row) * full.width() + x;
                let src = row * image.width();
                full.pixels_mut()[dst..dst + image.width()]
                    .copy_from_slice(&image.pixels()[src..src + image.width()]);
            }
        } else {
            atlas = Some(image.as_ref().clone());
        }
    }
    let atlas = atlas.unwrap();
    let scale = output.pixels_per_point;
    for item in ctx.tessellate(std::mem::take(&mut output.shapes), scale) {
        let Primitive::Mesh(mesh) = item.primitive else {
            panic!("unexpected paint callback")
        };
        let atlas = if mesh.texture_id == id {
            &atlas
        } else {
            let egui::ImageData::Color(texture) = &output.textures_delta.set[&mesh.texture_id]
                .last()
                .unwrap()
                .image;
            texture.as_ref()
        };
        let clip = item.clip_rect.intersect(Rect::from_min_size(
            Pos2::ZERO,
            vec2(width as f32, height as f32),
        ));
        for triangle in mesh.indices.as_chunks::<3>().0 {
            let [a, b, c] = [0, 1, 2].map(|i| mesh.vertices[triangle[i] as usize]);
            let bounds = Rect::from_points(&[a.pos, b.pos, c.pos]).intersect(clip);
            let cross = |u: egui::Vec2, v: egui::Vec2| u.x * v.y - u.y * v.x;
            let area = cross(b.pos - a.pos, c.pos - a.pos);
            if area == 0. || !bounds.is_positive() {
                continue;
            }
            for y in (bounds.top() * scale) as usize..(bounds.bottom() * scale).ceil() as usize {
                for x in (bounds.left() * scale) as usize..(bounds.right() * scale).ceil() as usize
                {
                    let p = pos2(x as f32 + 0.5, y as f32 + 0.5) / scale;
                    let u = cross(b.pos - p, c.pos - p) / area;
                    let v = cross(c.pos - p, a.pos - p) / area;
                    let w = cross(a.pos - p, b.pos - p) / area;
                    if u.min(v).min(w) < 0. {
                        continue;
                    }
                    let uv = a.uv.to_vec2() * u + b.uv.to_vec2() * v + c.uv.to_vec2() * w;
                    let texel = atlas[(
                        ((uv.x * atlas.width() as f32) as usize).min(atlas.width() - 1),
                        ((uv.y * atlas.height() as f32) as usize).min(atlas.height() - 1),
                    )];
                    let channel = |i: usize| {
                        let value = u * f32::from(a.color[i])
                            + v * f32::from(b.color[i])
                            + w * f32::from(c.color[i]);
                        value * f32::from(texel[i]) / 255.
                    };
                    let dst = (y * stride + x) * 3;
                    let keep = 1. - channel(3) / 255.;
                    for i in 0..3 {
                        pixels[dst + i] =
                            (channel(i) + f32::from(pixels[dst + i]) * keep).round() as u8;
                    }
                }
            }
        }
    }
}

#[test]
fn studio_canvases_settle_and_capture() {
    use crate::research::ResearchScene;
    let dir = std::env::var_os("JELLYFLOW_CAPTURE_EGUI_DIR").map(std::path::PathBuf::from);
    const W: usize = 1440;
    const H: usize = 900;
    for slug in [
        "tree",
        "graph",
        "argument",
        "matrix",
        "timeline",
        "study",
        "study-note",
        "mindmap",
        "shader",
    ] {
        let ctx = Context::default();
        crate::apply_visuals(&ctx, slug == "shader");
        let mut mindmap = crate::mindmap::MindmapScene::new();
        let mut shader = crate::shader::ShaderScene::new();
        let mut study = StudyScene::new(false);
        let mut annotated = None;
        if slug == "study-note" {
            let mut graph = study.store.graph().clone();
            let edge = graph
                .edges
                .values_mut()
                .find(|e| e.label.as_deref() == Some("synthesizes"))
                .unwrap();
            edge.label = None;
            let edge = edge.id;
            study.store = StudyStore::new(graph);
            study.apply_test_excerpt(DropIntent::AttachToEdge {
                edge,
                label_slot: None,
                position: CanvasPoint::default(),
            });
            study.store.clear_history();
            annotated = Some(edge);
        }
        let mut research = ResearchScene::new(&format!("#research/{slug}"));
        let mut output = egui::FullOutput::default();
        for i in 0..7 {
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(W as f32, H as f32))),
                time: Some(i as f64 * 0.25),
                ..Default::default()
            };
            output.viewport_output.clear();
            output.append(ctx.run_ui(input, |ui| {
                egui::Panel::top("toolbar").show(ui, |ui| {
                    if slug == "mindmap" {
                        mindmap.ui_toolbar(ui);
                    } else if slug == "shader" {
                        shader.ui_toolbar(ui);
                    } else if slug.starts_with("study") {
                        study.ui_toolbar(ui);
                    } else {
                        research.ui_toolbar(ui);
                    }
                });
                if slug == "shader" {
                    egui::Panel::right("inspector")
                        .default_size(260.)
                        .show(ui, |ui| shader.ui_inspector(&ctx, ui));
                }
                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE)
                    .show(ui, |ui| {
                        if slug == "mindmap" {
                            mindmap.ui_canvas(&ctx, ui);
                        } else if slug == "shader" {
                            shader.ui_canvas(&ctx, ui);
                        } else if slug.starts_with("study") {
                            study.ui_canvas(&ctx, ui);
                        } else {
                            research.ui_canvas(ui);
                        }
                    });
            }));
        }
        if let Some(edge) = annotated {
            assert!(
                study
                    .canvas
                    .engine
                    .hit_plan()
                    .unwrap()
                    .edge_label_bounds(edge)
                    .is_some()
            );
            assert!(output.shapes.iter().any(
                |shape| matches!(&shape.shape, egui::Shape::Text(t) if t.galley.text() == "Note")
            ));
        }
        if let Some(dir) = &dir {
            std::fs::create_dir_all(dir).unwrap();
            let mut pixels = vec![255; W * H * 3];
            rasterize(&mut pixels, W, [W, H], &ctx, &mut output);
            let file = std::io::BufWriter::new(
                std::fs::File::create(dir.join(format!("{slug}.png"))).unwrap(),
            );
            let mut encoder = png::Encoder::new(file, W as u32, H as u32);
            encoder.set_color(png::ColorType::Rgb);
            encoder
                .write_header()
                .unwrap()
                .write_image_data(&pixels)
                .unwrap();
        }
        output.textures_delta.clear();
        assert!(
            output.viewport_output[&egui::ViewportId::ROOT]
                .repaint_delay
                .as_secs_f32()
                > 1.,
            "{slug}"
        );
        if slug == "study" {
            assert!(!study.canvas.engine.needs_tick());
            let panel = study
                .canvas
                .minimap_bounds()
                .unwrap()
                .to_canvas_rect(study.canvas.engine.viewport())
                .unwrap();
            for n in study.store.graph().nodes.values() {
                let view = study.canvas.engine.view();
                if view.is_node_effectively_visible(n.id) {
                    assert!(
                        !panel.intersects(view.node_rect(&study.store, n.id).unwrap()),
                        "{}",
                        n.data.title
                    );
                }
            }
        }
    }
}
