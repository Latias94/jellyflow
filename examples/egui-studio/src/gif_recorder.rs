//! Opt-in deterministic 24 fps showcase GIF recorder for `egui-studio`.
//!
//! Skipped during normal `cargo test`; set `JELLYFLOW_RECORD_GIFS_DIR` to record
//! four 1140×640 showcase GIFs (`mindmap-studio.gif`, `shader-graph.gif`,
//! `research-studio.gif`, `stress-5k.gif`) plus 5 inspection keyframes per GIF.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

use egui::epaint::{ClippedShape, Primitive};
use egui::{
    Color32, ColorImage, Context, Event, LayerId, Modifiers, Order, PointerButton, Pos2, RawInput,
    Rect, Shape, Stroke, TextureFilter, TextureId, Ui, pos2, vec2,
};
use jellyflow::{EdgeKind, ViewPoint};

use crate::mindmap::MindmapScene;
use crate::research::ResearchScene;
use crate::shader::ShaderScene;
use crate::stress::StressScene;

const W: usize = 1140;
const H: usize = 640;
const FPS: usize = 24;
const DT: f64 = 1.0 / FPS as f64;

pub(crate) struct FrameRasterizer<const WIDTH: usize, const HEIGHT: usize> {
    textures: HashMap<TextureId, (ColorImage, bool)>,
    pixels: Vec<u8>,
}

impl<const WIDTH: usize, const HEIGHT: usize> FrameRasterizer<WIDTH, HEIGHT> {
    pub(crate) fn new() -> Self {
        Self {
            textures: HashMap::new(),
            pixels: vec![0u8; WIDTH * HEIGHT * 3],
        }
    }

    pub(crate) fn apply_texture_sets(&mut self, output: &egui::FullOutput) {
        for (id, deltas) in &output.textures_delta.set {
            for delta in deltas {
                let egui::ImageData::Color(image) = &delta.image;
                let linear = delta.options.magnification == TextureFilter::Linear;
                if let Some([x, y]) = delta.pos {
                    if let Some((full, is_linear)) = self.textures.get_mut(id) {
                        *is_linear = linear;
                        for row in 0..image.height() {
                            let dst = (y + row) * full.width() + x;
                            let src = row * image.width();
                            full.pixels_mut()[dst..dst + image.width()]
                                .copy_from_slice(&image.pixels()[src..src + image.width()]);
                        }
                    }
                } else {
                    self.textures.insert(*id, (image.as_ref().clone(), linear));
                }
            }
        }
    }

    pub(crate) fn apply_texture_frees(&mut self, output: &egui::FullOutput) {
        for id in &output.textures_delta.free {
            self.textures.remove(id);
        }
    }

    pub(crate) fn rasterize(
        &mut self,
        ctx: &Context,
        output: &mut egui::FullOutput,
        bg: Color32,
    ) -> &[u8] {
        self.apply_texture_sets(output);
        for chunk in self.pixels.as_chunks_mut::<3>().0 {
            chunk[0] = bg.r();
            chunk[1] = bg.g();
            chunk[2] = bg.b();
        }
        let scale = output.pixels_per_point;
        let shapes = std::mem::take(&mut output.shapes);
        let clip_screen = Rect::from_min_size(Pos2::ZERO, vec2(WIDTH as f32, HEIGHT as f32));
        for item in ctx.tessellate(shapes, scale) {
            let Primitive::Mesh(mesh) = item.primitive else {
                continue;
            };
            let Some((atlas, linear)) = self.textures.get(&mesh.texture_id) else {
                continue;
            };
            let clip = item.clip_rect.intersect(clip_screen);
            if !clip.is_positive() {
                continue;
            }
            for triangle in mesh.indices.as_chunks::<3>().0 {
                let [a, b, c] = [0, 1, 2].map(|i| mesh.vertices[triangle[i] as usize]);
                let bounds = Rect::from_points(&[a.pos, b.pos, c.pos]).intersect(clip);
                if !bounds.is_positive() {
                    continue;
                }
                let cross = |u: egui::Vec2, v: egui::Vec2| u.x * v.y - u.y * v.x;
                let area = cross(b.pos - a.pos, c.pos - a.pos);
                if area == 0.0 {
                    continue;
                }
                let inv_area = 1.0 / area;
                let y0 = ((bounds.top() * scale).floor().max(0.0) as usize).min(HEIGHT);
                let y1 = ((bounds.bottom() * scale).ceil().max(0.0) as usize).min(HEIGHT);
                let x0 = ((bounds.left() * scale).floor().max(0.0) as usize).min(WIDTH);
                let x1 = ((bounds.right() * scale).ceil().max(0.0) as usize).min(WIDTH);
                let aw = atlas.width();
                let ah = atlas.height();
                let aw_f = aw as f32;
                let ah_f = ah as f32;
                let apixels = atlas.pixels();
                for y in y0..y1 {
                    let py = (y as f32 + 0.5) / scale;
                    for x in x0..x1 {
                        let p = pos2((x as f32 + 0.5) / scale, py);
                        let u = cross(b.pos - p, c.pos - p) * inv_area;
                        if u < 0.0 {
                            continue;
                        }
                        let v = cross(c.pos - p, a.pos - p) * inv_area;
                        if v < 0.0 {
                            continue;
                        }
                        let w = cross(a.pos - p, b.pos - p) * inv_area;
                        if w < 0.0 {
                            continue;
                        }
                        let uv = a.uv.to_vec2() * u + b.uv.to_vec2() * v + c.uv.to_vec2() * w;
                        let texel = if *linear {
                            sample_linear(atlas, uv)
                        } else {
                            let tx = ((uv.x * aw_f) as usize).min(aw - 1);
                            let ty = ((uv.y * ah_f) as usize).min(ah - 1);
                            apixels[ty * aw + tx]
                        };
                        let alpha = (u * f32::from(a.color[3])
                            + v * f32::from(b.color[3])
                            + w * f32::from(c.color[3]))
                            * f32::from(texel[3])
                            / 255.0;
                        if alpha <= 0.0 {
                            continue;
                        }
                        let keep = 1.0 - alpha / 255.0;
                        let dst = (y * WIDTH + x) * 3;
                        for i in 0..3 {
                            let ch = (u * f32::from(a.color[i])
                                + v * f32::from(b.color[i])
                                + w * f32::from(c.color[i]))
                                * f32::from(texel[i])
                                / 255.0;
                            self.pixels[dst + i] =
                                (ch + f32::from(self.pixels[dst + i]) * keep).round() as u8;
                        }
                    }
                }
            }
        }
        self.apply_texture_frees(output);
        &self.pixels
    }
}

fn sample_linear(image: &ColorImage, uv: egui::Vec2) -> Color32 {
    let x = (uv.x * image.width() as f32 - 0.5).clamp(0.0, (image.width() - 1) as f32);
    let y = (uv.y * image.height() as f32 - 0.5).clamp(0.0, (image.height() - 1) as f32);
    let (left, right) = (x.floor() as usize, x.ceil() as usize);
    let (top, bottom) = (y.floor() as usize, y.ceil() as usize);
    let a = image[(left, top)].lerp_to_gamma(image[(right, top)], x.fract());
    let b = image[(left, bottom)].lerp_to_gamma(image[(right, bottom)], x.fract());
    a.lerp_to_gamma(b, y.fract())
}

fn smoothstep(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn paint_cursor(ctx: &Context, pos: Pos2, pressed: bool, right_pressed: bool) {
    let painter = ctx.layer_painter(LayerId::new(Order::Tooltip, egui::Id::unique("gif-cursor")));
    if pressed || right_pressed {
        let ring_color = if right_pressed {
            Color32::from_rgba_unmultiplied(239, 68, 68, 170)
        } else {
            Color32::from_rgba_unmultiplied(59, 130, 246, 150)
        };
        painter.circle_stroke(pos, 11.0, Stroke::new(2.0, ring_color));
        painter.circle_filled(
            pos,
            5.0,
            Color32::from_rgba_unmultiplied(ring_color.r(), ring_color.g(), ring_color.b(), 60),
        );
    }
    // Crisp pointer arrow decomposed into two convex parts + white outline.
    let tip = pos;
    let p_left = tip + vec2(0.0, 16.0);
    let p_notch = tip + vec2(4.4, 12.2);
    let p_right = tip + vec2(11.6, 11.4);
    let stem_bl = tip + vec2(7.6, 18.8);
    let stem_br = tip + vec2(10.0, 17.6);
    let stem_tr = tip + vec2(6.6, 11.4);
    let fill = Color32::from_rgb(18, 22, 32);
    painter.add(Shape::convex_polygon(
        vec![tip, p_left, p_notch],
        fill,
        Stroke::NONE,
    ));
    painter.add(Shape::convex_polygon(
        vec![tip, p_notch, p_right],
        fill,
        Stroke::NONE,
    ));
    painter.add(Shape::convex_polygon(
        vec![p_notch, stem_bl, stem_br, stem_tr],
        fill,
        Stroke::NONE,
    ));
    painter.add(Shape::closed_line(
        vec![tip, p_left, p_notch, stem_bl, stem_br, stem_tr, p_right],
        Stroke::new(1.5, Color32::WHITE),
    ));
}

struct Recorder {
    ctx: Context,
    rasterizer: FrameRasterizer<W, H>,
    rgb_path: PathBuf,
    writer: BufWriter<File>,
    time: f64,
    cursor: Pos2,
    show_cursor: bool,
    primary_down: bool,
    secondary_down: bool,
    last_shapes: Vec<ClippedShape>,
    canvas_rect: Rect,
    frame_count: usize,
    bg: Color32,
}

impl Recorder {
    fn new(temp_dir: &Path, name: &str, dark: bool) -> Self {
        fs::create_dir_all(temp_dir).unwrap();
        let rgb_path = temp_dir.join(format!("{name}.rgb"));
        let file = File::create(&rgb_path).unwrap();
        let ctx = Context::default();
        crate::apply_visuals(&ctx, dark);
        Self {
            ctx,
            rasterizer: FrameRasterizer::new(),
            rgb_path,
            writer: BufWriter::with_capacity(W * H * 3, file),
            time: 0.0,
            cursor: pos2(W as f32 * 0.5, H as f32 * 0.5),
            show_cursor: false,
            primary_down: false,
            secondary_down: false,
            last_shapes: Vec::new(),
            canvas_rect: Rect::from_min_size(Pos2::ZERO, vec2(W as f32, H as f32)),
            frame_count: 0,
            bg: if dark {
                Color32::from_rgb(17, 20, 28)
            } else {
                Color32::from_rgb(250, 250, 247)
            },
        }
    }

    fn step_ui(
        &mut self,
        events: Vec<Event>,
        modifiers: Modifiers,
        record: bool,
        mut ui_fn: impl FnMut(&Context, &mut Ui, &mut Rect),
    ) {
        self.time += DT;
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(W as f32, H as f32))),
            time: Some(self.time),
            focused: true,
            events,
            ..Default::default()
        };
        let _ = modifiers;
        let mut canvas_rect = self.canvas_rect;
        let show_cursor = self.show_cursor;
        let cursor = self.cursor;
        let primary_down = self.primary_down;
        let secondary_down = self.secondary_down;
        let mut output = self.ctx.run_ui(input, |ui| {
            let ctx = ui.ctx().clone();
            ui_fn(&ctx, ui, &mut canvas_rect);
            if show_cursor {
                paint_cursor(&ctx, cursor, primary_down, secondary_down);
            }
        });
        self.canvas_rect = canvas_rect;
        self.last_shapes = output.shapes.clone();
        if record {
            let pixels = self.rasterizer.rasterize(&self.ctx, &mut output, self.bg);
            self.writer.write_all(pixels).unwrap();
            self.frame_count += 1;
        } else {
            self.rasterizer.apply_texture_sets(&output);
            self.rasterizer.apply_texture_frees(&output);
        }
        output.textures_delta.clear();
    }

    fn hold(&mut self, frames: usize, mut ui_fn: impl FnMut(&Context, &mut Ui, &mut Rect)) {
        for _ in 0..frames {
            let events = if self.show_cursor {
                vec![Event::PointerMoved(self.cursor)]
            } else {
                Vec::new()
            };
            self.step_ui(events, Modifiers::NONE, true, &mut ui_fn);
        }
    }

    fn glide_to(
        &mut self,
        target: Pos2,
        frames: usize,
        mut ui_fn: impl FnMut(&Context, &mut Ui, &mut Rect),
    ) {
        self.show_cursor = true;
        let start = self.cursor;
        let n = frames.max(1);
        for i in 1..=n {
            let t = smoothstep(i as f32 / n as f32);
            self.cursor = pos2(
                start.x + (target.x - start.x) * t,
                start.y + (target.y - start.y) * t,
            );
            self.step_ui(
                vec![Event::PointerMoved(self.cursor)],
                Modifiers::NONE,
                true,
                &mut ui_fn,
            );
        }
    }

    fn click_at(
        &mut self,
        target: Pos2,
        move_frames: usize,
        mut ui_fn: impl FnMut(&Context, &mut Ui, &mut Rect),
    ) {
        self.glide_to(target, move_frames, &mut ui_fn);
        self.primary_down = true;
        self.step_ui(
            vec![
                Event::PointerMoved(target),
                Event::PointerButton {
                    pos: target,
                    button: PointerButton::Primary,
                    pressed: true,
                    modifiers: Modifiers::NONE,
                },
            ],
            Modifiers::NONE,
            true,
            &mut ui_fn,
        );
        self.step_ui(
            vec![Event::PointerMoved(target)],
            Modifiers::NONE,
            true,
            &mut ui_fn,
        );
        self.primary_down = false;
        self.step_ui(
            vec![
                Event::PointerMoved(target),
                Event::PointerButton {
                    pos: target,
                    button: PointerButton::Primary,
                    pressed: false,
                    modifiers: Modifiers::NONE,
                },
            ],
            Modifiers::NONE,
            true,
            &mut ui_fn,
        );
    }

    fn double_click_at(
        &mut self,
        target: Pos2,
        mut ui_fn: impl FnMut(&Context, &mut Ui, &mut Rect),
    ) {
        self.click_at(target, 4, &mut ui_fn);
        self.hold(2, &mut ui_fn);
        self.click_at(target, 1, &mut ui_fn);
    }

    fn drag(
        &mut self,
        from: Pos2,
        to: Pos2,
        (move_frames, drag_frames): (usize, usize),
        button: PointerButton,
        modifiers: Modifiers,
        mut ui_fn: impl FnMut(&Context, &mut Ui, &mut Rect),
    ) {
        self.glide_to(from, move_frames, &mut ui_fn);
        if button == PointerButton::Secondary {
            self.secondary_down = true;
        } else {
            self.primary_down = true;
        }
        self.step_ui(
            vec![
                Event::PointerMoved(from),
                Event::PointerButton {
                    pos: from,
                    button,
                    pressed: true,
                    modifiers,
                },
            ],
            modifiers,
            true,
            &mut ui_fn,
        );
        let n = drag_frames.max(2);
        for i in 1..=n {
            let t = smoothstep(i as f32 / n as f32);
            self.cursor = pos2(from.x + (to.x - from.x) * t, from.y + (to.y - from.y) * t);
            self.step_ui(
                vec![Event::PointerMoved(self.cursor)],
                modifiers,
                true,
                &mut ui_fn,
            );
        }
        self.primary_down = false;
        self.secondary_down = false;
        self.step_ui(
            vec![
                Event::PointerMoved(to),
                Event::PointerButton {
                    pos: to,
                    button,
                    pressed: false,
                    modifiers,
                },
            ],
            modifiers,
            true,
            &mut ui_fn,
        );
    }

    fn find_text(&self, label: &str, region: Option<Rect>) -> Pos2 {
        self.last_shapes
            .iter()
            .find_map(|s| match &s.shape {
                Shape::Text(text) if text.galley.text() == label => {
                    let center = text.pos + text.galley.size() * 0.5;
                    if region.is_none_or(|r| r.contains(center)) {
                        Some(center)
                    } else {
                        None
                    }
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("missing text label '{label}' in region {region:?}"))
    }

    fn find_text_contains(&self, needle: &str, region: Option<Rect>) -> Pos2 {
        self.last_shapes
            .iter()
            .find_map(|s| match &s.shape {
                Shape::Text(text) if text.galley.text().contains(needle) => {
                    let center = text.pos + text.galley.size() * 0.5;
                    if region.is_none_or(|r| r.contains(center)) {
                        Some(center)
                    } else {
                        None
                    }
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("missing text containing '{needle}' in region {region:?}"))
    }

    fn finish_and_encode(mut self, out_dir: &Path, name: &str) {
        self.writer.flush().unwrap();
        drop(self.writer);
        fs::create_dir_all(out_dir).unwrap();
        let keyframes_dir = out_dir.join("keyframes");
        fs::create_dir_all(&keyframes_dir).unwrap();

        // Extract 5 representative PNG keyframes directly from the raw RGB stream.
        let frame_bytes = W * H * 3;
        let data = fs::read(&self.rgb_path).unwrap();
        assert_eq!(data.len(), self.frame_count * frame_bytes);
        let picks = [
            0,
            self.frame_count / 5,
            (self.frame_count * 2) / 5,
            (self.frame_count * 3) / 5,
            (self.frame_count * 4) / 5,
        ];
        for (idx, &frame_idx) in picks.iter().enumerate() {
            let start = frame_idx.min(self.frame_count - 1) * frame_bytes;
            let png_path = keyframes_dir.join(format!("{name}_{:02}.png", idx + 1));
            let file = BufWriter::new(File::create(png_path).unwrap());
            let mut enc = png::Encoder::new(file, W as u32, H as u32);
            enc.set_color(png::ColorType::Rgb);
            enc.write_header()
                .unwrap()
                .write_image_data(&data[start..start + frame_bytes])
                .unwrap();
        }
        drop(data);

        // Two-pass palettegen + paletteuse for crisp, compact showcase GIFs.
        let palette_path = self.rgb_path.with_extension("palette.png");
        let gif_path = out_dir.join(format!("{name}.gif"));
        let size_arg = format!("{W}x{H}");
        let fps_arg = FPS.to_string();

        let status1 = Command::new("ffmpeg")
            .args([
                "-y",
                "-f",
                "rawvideo",
                "-pixel_format",
                "rgb24",
                "-video_size",
                &size_arg,
                "-framerate",
                &fps_arg,
                "-i",
                self.rgb_path.to_str().unwrap(),
                "-vf",
                "palettegen=max_colors=256:stats_mode=diff",
                palette_path.to_str().unwrap(),
            ])
            .status()
            .expect("ffmpeg pass 1");
        assert!(status1.success(), "ffmpeg palettegen failed for {name}");

        let status2 = Command::new("ffmpeg")
            .args([
                "-y",
                "-f",
                "rawvideo",
                "-pixel_format",
                "rgb24",
                "-video_size",
                &size_arg,
                "-framerate",
                &fps_arg,
                "-i",
                self.rgb_path.to_str().unwrap(),
                "-i",
                palette_path.to_str().unwrap(),
                "-lavfi",
                "paletteuse=dither=bayer:bayer_scale=3:diff_mode=rectangle",
                "-loop",
                "0",
                gif_path.to_str().unwrap(),
            ])
            .status()
            .expect("ffmpeg pass 2");
        assert!(status2.success(), "ffmpeg paletteuse failed for {name}");

        let _ = fs::remove_file(&self.rgb_path);
        let _ = fs::remove_file(&palette_path);
    }
}

fn view_to_screen(canvas_rect: Rect, p: ViewPoint) -> Pos2 {
    canvas_rect.min + vec2(p.x, p.y)
}

fn record_mindmap_gif(out_dir: &Path, temp_dir: &Path) {
    let mut rec = Recorder::new(temp_dir, "mindmap-studio", false);
    let mut scene = MindmapScene::new();

    let render = |scene: &mut MindmapScene, ctx: &Context, ui: &mut Ui, canvas_rect: &mut Rect| {
        if ctx.global_style().visuals.dark_mode != scene.editor.dark {
            crate::apply_visuals(ctx, scene.editor.dark);
        }
        egui::Panel::top("toolbar").show(ui, |ui| scene.ui_toolbar(ui));
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ui, |ui| {
                *canvas_rect = ui.available_rect_before_wrap();
                scene.ui_canvas(ctx, ui);
            });
    };

    // Settle initial Organic Underline layout silently.
    for _ in 0..10 {
        rec.step_ui(Vec::new(), Modifiers::NONE, false, |ctx, ui, r| {
            render(&mut scene, ctx, ui, r)
        });
    }
    rec.hold(16, |ctx, ui, r| render(&mut scene, ctx, ui, r));

    // 1. Select dashed cross-link (Coasts -> Climate), drag BendHandle 1:1, double-click reset!
    let ref_edge = scene
        .editor
        .store
        .graph()
        .edges
        .values()
        .find(|e| e.kind == EdgeKind::Reference)
        .unwrap()
        .id;
    let route = scene
        .editor
        .canvas
        .engine
        .view()
        .edge_route(ref_edge)
        .unwrap();
    let mid_canvas = route.path.label.point;
    let mid_view = scene
        .editor
        .canvas
        .engine
        .viewport()
        .screen_point_for_canvas(mid_canvas)
        .unwrap();
    let edge_pt = view_to_screen(rec.canvas_rect, mid_view);
    rec.click_at(edge_pt, 10, |ctx, ui, r| render(&mut scene, ctx, ui, r));
    rec.hold(6, |ctx, ui, r| render(&mut scene, ctx, ui, r));

    // Selected Reference edge exposes its BendHandle at the curve's midpoint (`label.point`).
    let bend_screen_pos = |scene: &MindmapScene, canvas_rect: Rect| -> Option<Pos2> {
        let route = scene.editor.canvas.engine.view().edge_route(ref_edge)?;
        let vp = scene
            .editor
            .canvas
            .engine
            .viewport()
            .screen_point_for_canvas(route.path.label.point)?;
        Some(view_to_screen(canvas_rect, vp))
    };
    if let Some(handle_pos) = bend_screen_pos(&scene, rec.canvas_rect) {
        let arched = handle_pos + vec2(32.0, -76.0);
        rec.drag(
            handle_pos,
            arched,
            (6, 18),
            PointerButton::Primary,
            Modifiers::NONE,
            |ctx, ui, r| render(&mut scene, ctx, ui, r),
        );
        rec.hold(12, |ctx, ui, r| render(&mut scene, ctx, ui, r));
        // Double-click BendHandle to reset curve cleanly!
        if let Some(reset_pos) = bend_screen_pos(&scene, rec.canvas_rect) {
            rec.double_click_at(reset_pos, |ctx, ui, r| render(&mut scene, ctx, ui, r));
            rec.hold(10, |ctx, ui, r| render(&mut scene, ctx, ui, r));
        }
    }

    // 2. Hover Coasts inline `(-)` fold button, click to fold (+2 pill + compaction), click to unfold!
    let coasts = scene
        .editor
        .store
        .graph()
        .nodes
        .values()
        .find(|n| n.data.title == "Coasts")
        .unwrap()
        .id;
    let fold_pos = |scene: &MindmapScene, canvas_rect: Rect| {
        let view = scene.editor.canvas.engine.view();
        let rect = view.node_rect(&scene.editor.store, coasts).unwrap();
        let vp = scene.editor.canvas.engine.viewport();
        let center_y = rect.center().unwrap().y;
        let pt = vp
            .screen_point_for_canvas(jellyflow::CanvasPoint::new(rect.right() - 17.0, center_y))
            .unwrap();
        view_to_screen(canvas_rect, pt)
    };
    let fp = fold_pos(&scene, rec.canvas_rect);
    rec.glide_to(fp, 10, |ctx, ui, r| render(&mut scene, ctx, ui, r));
    rec.hold(8, |ctx, ui, r| render(&mut scene, ctx, ui, r));
    rec.click_at(fp, 1, |ctx, ui, r| render(&mut scene, ctx, ui, r));
    rec.hold(18, |ctx, ui, r| render(&mut scene, ctx, ui, r));
    assert!(
        scene.editor.canvas.engine.view().is_collapsed(coasts),
        "Coasts fold click must collapse branch"
    );
    let fp2 = fold_pos(&scene, rec.canvas_rect);
    rec.click_at(fp2, 4, |ctx, ui, r| render(&mut scene, ctx, ui, r));
    rec.hold(16, |ctx, ui, r| render(&mut scene, ctx, ui, r));
    assert!(
        !scene.editor.canvas.engine.view().is_collapsed(coasts),
        "Coasts +2 click must unfold branch"
    );

    // 3. Cycle layouts + Midnight Dark theme with smooth spring transitions!
    let toolbar = Some(Rect::from_min_size(Pos2::ZERO, vec2(W as f32, 92.0)));
    for (label, pause) in [
        ("Radial", 24usize),
        ("TopDown", 24),
        ("Outline", 24),
        ("Bilateral", 18),
        ("Midnight Dark", 22),
        ("Organic Underline", 20),
    ] {
        let btn = rec.find_text(label, toolbar);
        rec.click_at(btn, 8, |ctx, ui, r| render(&mut scene, ctx, ui, r));
        rec.hold(pause, |ctx, ui, r| render(&mut scene, ctx, ui, r));
    }

    rec.finish_and_encode(out_dir, "mindmap-studio");
}

fn record_shader_gif(out_dir: &Path, temp_dir: &Path) {
    let mut rec = Recorder::new(temp_dir, "shader-graph", true);
    let mut scene = ShaderScene::new();

    let render = |scene: &mut ShaderScene, ctx: &Context, ui: &mut Ui, canvas_rect: &mut Rect| {
        egui::Panel::top("toolbar").show(ui, |ui| scene.ui_toolbar(ui));
        egui::Panel::right("inspector")
            .default_size(255.0)
            .show(ui, |ui| scene.ui_inspector(ctx, ui));
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ui, |ui| {
                *canvas_rect = ui.available_rect_before_wrap();
                scene.ui_canvas(ctx, ui);
            });
    };

    for _ in 0..10 {
        rec.step_ui(Vec::new(), Modifiers::NONE, false, |ctx, ui, r| {
            render(&mut scene, ctx, ui, r)
        });
    }
    rec.hold(14, |ctx, ui, r| render(&mut scene, ctx, ui, r));

    let toolbar = Some(Rect::from_min_size(Pos2::ZERO, vec2(W as f32, 56.0)));

    // 1. Toggle animated wire flow + glide over a live port to show idle port hover ring.
    let flow_btn = rec.find_text("Flow", toolbar);
    rec.click_at(flow_btn, 8, |ctx, ui, r| render(&mut scene, ctx, ui, r));
    rec.hold(12, |ctx, ui, r| render(&mut scene, ctx, ui, r));

    // 2. Toggle Mute Ramp -> live PBR sphere & WGSL update immediately -> Unmute!
    let mute_btn = rec.find_text("Mute Ramp", toolbar);
    rec.click_at(mute_btn, 8, |ctx, ui, r| render(&mut scene, ctx, ui, r));
    rec.hold(22, |ctx, ui, r| render(&mut scene, ctx, ui, r));
    let mute_btn = rec.find_text("Mute Ramp", toolbar);
    rec.click_at(mute_btn, 2, |ctx, ui, r| render(&mut scene, ctx, ui, r));
    rec.hold(14, |ctx, ui, r| render(&mut scene, ctx, ui, r));

    // 3. Ctrl+RightDrag Knife Cut across the wire leaving Color Ramp -> live sphere updates -> Ctrl+Z Undo!
    let ramp_edge = scene
        .store
        .graph()
        .edges
        .values()
        .find(|e| e.source == scene.color_ramp_node)
        .unwrap()
        .id;
    let route = scene.canvas.engine.view().edge_route(ramp_edge).unwrap();
    let mid_canvas = route.path.label.point;
    let mid_view = scene
        .canvas
        .engine
        .viewport()
        .screen_point_for_canvas(mid_canvas)
        .unwrap();
    let mid = view_to_screen(rec.canvas_rect, mid_view);
    rec.drag(
        mid + vec2(-22.0, -48.0),
        mid + vec2(22.0, 48.0),
        (10, 14),
        PointerButton::Secondary,
        Modifiers::CTRL,
        |ctx, ui, r| render(&mut scene, ctx, ui, r),
    );
    rec.hold(20, |ctx, ui, r| render(&mut scene, ctx, ui, r));
    let undo_btn = rec.find_text("Undo", toolbar);
    rec.click_at(undo_btn, 8, |ctx, ui, r| render(&mut scene, ctx, ui, r));
    rec.hold(14, |ctx, ui, r| render(&mut scene, ctx, ui, r));

    // 4. Scramble -> smooth spring scatter -> Auto Layout (Shoal DAG) -> glide cleanly back!
    let scramble_btn = rec.find_text("Scramble", toolbar);
    rec.click_at(scramble_btn, 8, |ctx, ui, r| render(&mut scene, ctx, ui, r));
    rec.hold(22, |ctx, ui, r| render(&mut scene, ctx, ui, r));
    let layout_btn = rec.find_text("Auto Layout", toolbar);
    rec.click_at(layout_btn, 8, |ctx, ui, r| render(&mut scene, ctx, ui, r));
    rec.hold(24, |ctx, ui, r| render(&mut scene, ctx, ui, r));

    // Turn Flow off to return cleanly to settled start frame.
    let flow_btn = rec.find_text("Flow", toolbar);
    rec.click_at(flow_btn, 6, |ctx, ui, r| render(&mut scene, ctx, ui, r));
    rec.hold(10, |ctx, ui, r| render(&mut scene, ctx, ui, r));

    rec.finish_and_encode(out_dir, "shader-graph");
}

fn record_research_gif(out_dir: &Path, temp_dir: &Path) {
    let mut rec = Recorder::new(temp_dir, "research-studio", false);
    let mut scene = ResearchScene::new("#research/tree");

    let render =
        |scene: &mut ResearchScene, _ctx: &Context, ui: &mut Ui, canvas_rect: &mut Rect| {
            egui::Panel::top("toolbar").show(ui, |ui| {
                scene.ui_toolbar(ui);
            });
            egui::CentralPanel::default()
                .frame(egui::Frame::NONE)
                .show(ui, |ui| {
                    *canvas_rect = ui.available_rect_before_wrap();
                    scene.ui_canvas(ui);
                });
        };

    for _ in 0..10 {
        rec.step_ui(Vec::new(), Modifiers::NONE, false, |ctx, ui, r| {
            render(&mut scene, ctx, ui, r)
        });
    }
    rec.hold(14, |ctx, ui, r| render(&mut scene, ctx, ui, r));

    let toolbar = Some(Rect::from_min_size(Pos2::ZERO, vec2(W as f32, 74.0)));

    // 1. Extraction Tree: click fold badge on "1. Sensory Memory" -> smooth compaction -> click to unfold!
    let sensory = scene.test_node_by_title("1. Sensory Memory");
    let fold_pos = |scene: &ResearchScene, canvas_rect: Rect| {
        scene
            .test_adornment_center(sensory)
            .map(|p| view_to_screen(canvas_rect, p))
            .unwrap()
    };
    let fp = fold_pos(&scene, rec.canvas_rect);
    rec.glide_to(fp, 8, |ctx, ui, r| render(&mut scene, ctx, ui, r));
    rec.hold(5, |ctx, ui, r| render(&mut scene, ctx, ui, r));
    rec.click_at(fp, 1, |ctx, ui, r| render(&mut scene, ctx, ui, r));
    rec.hold(16, |ctx, ui, r| render(&mut scene, ctx, ui, r));
    let fp2 = fold_pos(&scene, rec.canvas_rect);
    rec.click_at(fp2, 4, |ctx, ui, r| render(&mut scene, ctx, ui, r));
    rec.hold(14, |ctx, ui, r| render(&mut scene, ctx, ui, r));

    // 2. Outline smooth hover-peek (p. 132: Hippocampal Consolidation) -> smooth return!
    let right_panel = Some(Rect::from_min_size(
        pos2(W as f32 - 220.0, 60.0),
        vec2(220.0, H as f32 - 60.0),
    ));
    let outline_row = rec.find_text_contains("Hippocampal", right_panel);
    rec.glide_to(outline_row, 10, |ctx, ui, r| render(&mut scene, ctx, ui, r));
    rec.hold(18, |ctx, ui, r| render(&mut scene, ctx, ui, r));
    // Leave Outline back to canvas center -> smooth peek reveal return!
    rec.glide_to(pos2(W as f32 * 0.4, H as f32 * 0.5), 10, |ctx, ui, r| {
        render(&mut scene, ctx, ui, r)
    });
    rec.hold(14, |ctx, ui, r| render(&mut scene, ctx, ui, r));

    // 3. Switch to Knowledge Graph -> live RoundedHull cluster drag + Conflicting Claims filter!
    let kg_btn = rec.find_text("Knowledge Graph", toolbar);
    rec.click_at(kg_btn, 8, |ctx, ui, r| render(&mut scene, ctx, ui, r));
    rec.hold(14, |ctx, ui, r| render(&mut scene, ctx, ui, r));

    // Drag "Reference" inside CLUSTER C (live RoundedHull) so viewers see the hull morph live!
    let hull_member = scene.test_node_by_title("Reference");
    if let Some(member_vp) = scene.test_node_center_view(hull_member) {
        let from = view_to_screen(rec.canvas_rect, member_vp);
        let to = from + vec2(-58.0, -32.0);
        rec.drag(
            from,
            to,
            (8, 18),
            PointerButton::Primary,
            Modifiers::NONE,
            |ctx, ui, r| render(&mut scene, ctx, ui, r),
        );
        rec.hold(10, |ctx, ui, r| render(&mut scene, ctx, ui, r));
    }
    let conflict_btn = rec.find_text("Conflicting Claims", toolbar);
    rec.click_at(conflict_btn, 8, |ctx, ui, r| render(&mut scene, ctx, ui, r));
    rec.hold(18, |ctx, ui, r| render(&mut scene, ctx, ui, r));

    // 4. Switch to Genealogy Timeline -> drag era scrubber smoothly across epochs!
    let tl_btn = rec.find_text("Genealogy Timeline", toolbar);
    rec.click_at(tl_btn, 8, |ctx, ui, r| render(&mut scene, ctx, ui, r));
    rec.hold(16, |ctx, ui, r| render(&mut scene, ctx, ui, r));

    let scrubber_y = H as f32 - 28.0;
    let scrub_left = pos2(W as f32 * 0.36, scrubber_y);
    let scrub_right = pos2(W as f32 * 0.64, scrubber_y);
    rec.drag(
        scrub_left,
        scrub_right,
        (8, 24),
        PointerButton::Primary,
        Modifiers::NONE,
        |ctx, ui, r| render(&mut scene, ctx, ui, r),
    );
    rec.hold(14, |ctx, ui, r| render(&mut scene, ctx, ui, r));

    // Loop back cleanly to Extraction Tree.
    let tree_btn = rec.find_text("Extraction Tree", toolbar);
    rec.click_at(tree_btn, 8, |ctx, ui, r| render(&mut scene, ctx, ui, r));
    rec.hold(12, |ctx, ui, r| render(&mut scene, ctx, ui, r));

    rec.finish_and_encode(out_dir, "research-studio");
}

fn record_stress_gif(out_dir: &Path, temp_dir: &Path) {
    let mut rec = Recorder::new(temp_dir, "stress-5k", true);
    let mut scene = StressScene::new(5_000);

    let render = |scene: &mut StressScene, _ctx: &Context, ui: &mut Ui, canvas_rect: &mut Rect| {
        egui::Panel::top("toolbar").show(ui, |ui| scene.ui_toolbar(ui));
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ui, |ui| {
                *canvas_rect = ui.available_rect_before_wrap();
                scene.ui_canvas(ui);
            });
    };

    for _ in 0..8 {
        rec.step_ui(Vec::new(), Modifiers::NONE, false, |ctx, ui, r| {
            render(&mut scene, ctx, ui, r)
        });
    }
    rec.hold(18, |ctx, ui, r| render(&mut scene, ctx, ui, r));

    let toolbar = Some(Rect::from_min_size(Pos2::ZERO, vec2(W as f32, 56.0)));

    // 1. Overview -> 38% Compact LOD!
    let compact_btn = rec.find_text("38% Compact", toolbar);
    rec.click_at(compact_btn, 8, |ctx, ui, r| render(&mut scene, ctx, ui, r));
    rec.hold(22, |ctx, ui, r| render(&mut scene, ctx, ui, r));

    // 2. 38% Compact -> 100% Full LOD!
    let full_btn = rec.find_text("100% Full LOD", toolbar);
    rec.click_at(full_btn, 8, |ctx, ui, r| render(&mut scene, ctx, ui, r));
    rec.hold(22, |ctx, ui, r| render(&mut scene, ctx, ui, r));

    // 3. Smooth inertial pan drag across 5,000-node field in Full LOD (with live minimap)!
    let pan_start = pos2(W as f32 * 0.65, H as f32 * 0.52);
    let pan_end = pos2(W as f32 * 0.30, H as f32 * 0.42);
    rec.drag(
        pan_start,
        pan_end,
        (8, 16),
        PointerButton::Middle,
        Modifiers::NONE,
        |ctx, ui, r| render(&mut scene, ctx, ui, r),
    );
    rec.hold(16, |ctx, ui, r| render(&mut scene, ctx, ui, r));

    // 4. Cluster emphasis filter -> Fit All to show highlighted cluster across all 5,000 nodes!
    let cluster_btn = rec.find_text("Cluster: All", toolbar);
    rec.click_at(cluster_btn, 8, |ctx, ui, r| render(&mut scene, ctx, ui, r));
    rec.hold(12, |ctx, ui, r| render(&mut scene, ctx, ui, r));

    let fit_btn = rec.find_text("Fit All", toolbar);
    rec.click_at(fit_btn, 8, |ctx, ui, r| render(&mut scene, ctx, ui, r));
    rec.hold(24, |ctx, ui, r| render(&mut scene, ctx, ui, r));

    // Clear emphasis cleanly back to All for seamless loop.
    scene.filter_cluster = None;
    scene
        .canvas
        .set_emphasis_mode(jellyflow::EmphasisMode::None);
    rec.hold(14, |ctx, ui, r| render(&mut scene, ctx, ui, r));

    rec.finish_and_encode(out_dir, "stress-5k");
}

#[test]
fn record_showcase_gifs() {
    let Some(out_dir) = std::env::var_os("JELLYFLOW_RECORD_GIFS_DIR").map(PathBuf::from) else {
        return;
    };
    let temp_dir = std::env::var_os("JELLYFLOW_RECORD_GIFS_TEMP")
        .map(PathBuf::from)
        .unwrap_or_else(|| out_dir.join("_raw_tmp"));
    let filter = std::env::var("JELLYFLOW_RECORD_GIF_ONLY").ok();
    let want = |name: &str| filter.as_deref().is_none_or(|f| f == name);

    if want("mindmap-studio") {
        record_mindmap_gif(&out_dir, &temp_dir);
    }
    if want("shader-graph") {
        record_shader_gif(&out_dir, &temp_dir);
    }
    if want("research-studio") {
        record_research_gif(&out_dir, &temp_dir);
    }
    if want("stress-5k") {
        record_stress_gif(&out_dir, &temp_dir);
    }
}
