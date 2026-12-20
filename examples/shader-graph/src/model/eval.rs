use super::types::{PortType, ShaderGraph, ShaderNodeKind};
use super::wiring::{ShaderInput, ShaderWiring, active_pbr_master, topological_shader_order};
use gpui_kit::{Hsla, hsla};
use jellyflow::PortId;
use rustc_hash::FxHashMap;

/// Evaluates the iridescent color ramp at factor `t` with hue shift & saturation.
#[must_use]
pub fn sample_color_ramp_rgb(t: f32, hue_shift: f32, saturation: f32) -> [f32; 3] {
    let t = t.clamp(0.0, 1.0);
    // Smooth cosine palette inspired by Inigo Quilez iridescent shader ramps.
    let phase = t * 1.15 + hue_shift;
    let r = (0.52 + 0.48 * (std::f32::consts::TAU * (phase + 0.00)).cos()).clamp(0.0, 1.0);
    let g = (0.48 + 0.48 * (std::f32::consts::TAU * (phase + 0.28)).cos()).clamp(0.0, 1.0);
    let b = (0.56 + 0.44 * (std::f32::consts::TAU * (phase + 0.58)).cos()).clamp(0.0, 1.0);
    let luma = 0.299 * r + 0.587 * g + 0.114 * b;
    let s = saturation.clamp(0.0, 1.0);
    [
        (luma + (r - luma) * s).clamp(0.0, 1.0),
        (luma + (g - luma) * s).clamp(0.0, 1.0),
        (luma + (b - luma) * s).clamp(0.0, 1.0),
    ]
}

/// Converts linear RGB `[0..1]` to GPUI `Hsla`.
#[must_use]
pub fn rgb_to_hsla(rgb: [f32; 3]) -> Hsla {
    let r = rgb[0].clamp(0.0, 1.0);
    let g = rgb[1].clamp(0.0, 1.0);
    let b = rgb[2].clamp(0.0, 1.0);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) * 0.5;
    let d = max - min;
    if d <= 1e-5 {
        return hsla(0.0, 0.0, l, 1.0);
    }
    let s = if l > 0.5 {
        d / (2.0 - max - min)
    } else {
        d / (max + min)
    };
    let mut h = if (max - r).abs() <= 1e-6 {
        (g - b) / d + if g < b { 6.0 } else { 0.0 }
    } else if (max - g).abs() <= 1e-6 {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    h /= 6.0;
    hsla(h.rem_euclid(1.0), s.clamp(0.0, 1.0), l.clamp(0.0, 1.0), 1.0)
}

#[derive(Debug, Clone, Copy)]
enum EvalVal {
    Float(f32),
    Vec2([f32; 2]),
    Vec3([f32; 3]),
    Vec4([f32; 4]),
    Texture2D(f32),
}

impl EvalVal {
    fn zero(ty: PortType) -> Self {
        match ty {
            PortType::Float => Self::Float(0.0),
            PortType::Vec2 => Self::Vec2([0.0; 2]),
            PortType::Vec3 => Self::Vec3([0.0; 3]),
            PortType::Vec4 => Self::Vec4([0.0; 4]),
            PortType::Texture2D => Self::Texture2D(1.0),
        }
    }

    fn cast(self, target: PortType) -> Self {
        match (self, target) {
            (Self::Float(value), PortType::Vec2) => Self::Vec2([value; 2]),
            (Self::Float(value), PortType::Vec3) => Self::Vec3([value; 3]),
            (Self::Float(value), PortType::Vec4) => Self::Vec4([value; 4]),
            (Self::Vec4([red, green, blue, _]), PortType::Vec3) => Self::Vec3([red, green, blue]),
            (Self::Vec3([red, green, blue]), PortType::Vec4) => Self::Vec4([red, green, blue, 1.0]),
            _ => self,
        }
    }

    fn as_f32(self) -> f32 {
        match self {
            Self::Float(v) | Self::Texture2D(v) => v,
            Self::Vec2(v) => v[0],
            Self::Vec3(v) => 0.299 * v[0] + 0.587 * v[1] + 0.114 * v[2],
            Self::Vec4(v) => 0.299 * v[0] + 0.587 * v[1] + 0.114 * v[2],
        }
    }

    fn as_vec2(self) -> [f32; 2] {
        match self {
            Self::Float(v) | Self::Texture2D(v) => [v, v],
            Self::Vec2(v) => v,
            Self::Vec3(v) => [v[0], v[1]],
            Self::Vec4(v) => [v[0], v[1]],
        }
    }

    fn as_vec3(self) -> [f32; 3] {
        match self {
            Self::Float(v) | Self::Texture2D(v) => [v, v, v],
            Self::Vec2(v) => [v[0], v[1], 0.0],
            Self::Vec3(v) => v,
            Self::Vec4(v) => [v[0], v[1], v[2]],
        }
    }
}
impl ShaderInput<'_> {
    fn evaluate(self, values: &FxHashMap<PortId, EvalVal>) -> Option<EvalVal> {
        Some(values.get(&self.source.id)?.cast(self.target.data.ty))
    }
}

fn hash2(x: f32, y: f32) -> f32 {
    let s = (x * 127.1 + y * 311.7).sin() * 43_758.547;
    s - s.floor()
}

fn value_noise(x: f32, y: f32) -> f32 {
    let ix = x.floor();
    let iy = y.floor();
    let fx = x - ix;
    let fy = y - iy;
    let ux = fx * fx * (3.0 - 2.0 * fx);
    let uy = fy * fy * (3.0 - 2.0 * fy);
    let a = hash2(ix, iy);
    let b = hash2(ix + 1.0, iy);
    let c = hash2(ix, iy + 1.0);
    let d = hash2(ix + 1.0, iy + 1.0);
    a + (b - a) * ux + (c - a) * uy + (a - b - c + d) * ux * uy
}

fn fbm(x: f32, y: f32, octaves: usize, gain: f32) -> f32 {
    let mut sum = 0.0_f32;
    let mut amp = 0.5_f32;
    let mut freq = 1.0_f32;
    let mut norm = 0.0_f32;
    for _ in 0..octaves.clamp(1, 6) {
        sum += amp * value_noise(x * freq, y * freq);
        norm += amp;
        freq *= 2.02;
        amp *= gain.clamp(0.2, 0.9);
    }
    if norm > 1e-5 { sum / norm } else { 0.5 }
}

/// Evaluates the live PBR Shader Graph on a `grid_size x grid_size` lit sphere swatch.
#[must_use]
pub fn evaluate_pbr_preview_sphere(graph: &ShaderGraph, grid_size: usize) -> Vec<Option<Hsla>> {
    let (order, _has_cycle) = topological_shader_order(graph);
    let wiring = ShaderWiring::new(graph);

    let master_id = active_pbr_master(graph, &order);
    let mut pixels = Vec::with_capacity(grid_size * grid_size);
    let light_dir = normalize3([0.52, -0.58, 0.63]);
    let view_dir = [0.0_f32, 0.0, 1.0];

    for py in 0..grid_size {
        for px_idx in 0..grid_size {
            let nx = ((px_idx as f32 + 0.5) / grid_size as f32) * 2.0 - 1.0;
            let ny = ((py as f32 + 0.5) / grid_size as f32) * 2.0 - 1.0;
            let r2 = nx * nx + ny * ny;
            if r2 > 0.99 {
                pixels.push(None);
                continue;
            }
            let edge_alpha = ((0.99 - r2) / 0.08).clamp(0.0, 1.0);
            let nz = (1.0 - r2).max(0.0).sqrt();
            let normal = [nx, ny, nz];
            let u = 0.5 + nx.atan2(nz) / std::f32::consts::TAU;
            let v = 0.5 + ny.asin() / std::f32::consts::PI;
            let ndotv = dot3(normal, view_dir).clamp(0.0, 1.0);

            let mut values: FxHashMap<PortId, EvalVal> = FxHashMap::default();
            for &nid in &order {
                let node = &graph.nodes[&nid];
                let outputs = wiring.outputs(nid);
                if node.muted {
                    for output in outputs {
                        let ty = output.data.ty;
                        let value = wiring
                            .bypass
                            .get(&output.id)
                            .and_then(|input| input.evaluate(&values))
                            .map_or_else(|| EvalVal::zero(ty), |value| value.cast(ty));
                        values.insert(output.id, value);
                    }
                    continue;
                }
                let Some((output, remaining)) = outputs.split_first() else {
                    continue;
                };
                let read_in = |key: &str| {
                    wiring
                        .input(nid, key)
                        .and_then(|input| input.evaluate(&values))
                };
                let val = match node.data.kind {
                    ShaderNodeKind::UvCoords => EvalVal::Vec2([u, v]),
                    ShaderNodeKind::Time => EvalVal::Float(1.25 * node.data.param_a),
                    ShaderNodeKind::TextureAsset => EvalVal::Texture2D(node.data.param_a),
                    ShaderNodeKind::UvScroll => {
                        let uv = read_in("uv_in").map_or([u, v], EvalVal::as_vec2);
                        let t = read_in("time").map_or(0.0, EvalVal::as_f32);
                        let s = node.data.param_a;
                        let scroll = node.data.param_b * t;
                        EvalVal::Vec2([uv[0] * s + scroll, uv[1] * s - scroll * 0.6])
                    }
                    ShaderNodeKind::SimplexNoise => {
                        let uv = read_in("uv").map_or([u * 3.0, v * 3.0], EvalVal::as_vec2);
                        let n = fbm(
                            uv[0],
                            uv[1],
                            node.data.param_a.round() as usize,
                            node.data.param_b,
                        );
                        EvalVal::Float(n)
                    }
                    ShaderNodeKind::SampleTexture => {
                        let contrast = read_in("tex").map_or(1.0, EvalVal::as_f32);
                        let uv = read_in("uv").map_or([u * 4.0, v * 4.0], EvalVal::as_vec2);
                        let wave = 0.5 + 0.5 * ((uv[0] * 3.1).sin() * (uv[1] * 2.7).cos());
                        let bands = (wave * contrast * node.data.param_a).clamp(0.0, 1.0);
                        EvalVal::Vec4([
                            (0.95 * bands).clamp(0.0, 1.0),
                            (0.42 + 0.50 * (1.0 - bands)).clamp(0.0, 1.0),
                            (0.28 + 0.68 * bands).clamp(0.0, 1.0),
                            1.0,
                        ])
                    }
                    ShaderNodeKind::Fresnel => {
                        let power = read_in("pow").map_or(node.data.param_a, EvalVal::as_f32);
                        EvalVal::Float((1.0 - ndotv).powf(power.clamp(0.4, 8.0)))
                    }
                    ShaderNodeKind::ColorRamp => {
                        let fac = read_in("fac").map_or(0.5, EvalVal::as_f32);
                        EvalVal::Vec3(sample_color_ramp_rgb(
                            fac,
                            node.data.param_a,
                            node.data.param_b,
                        ))
                    }
                    ShaderNodeKind::MixRgb => {
                        let a = read_in("a").map_or([0.2, 0.4, 0.8], EvalVal::as_vec3);
                        let b = read_in("b").map_or([0.9, 0.5, 0.2], EvalVal::as_vec3);
                        let f = read_in("fac")
                            .map_or(node.data.param_a, EvalVal::as_f32)
                            .clamp(0.0, 1.0);
                        EvalVal::Vec3([
                            a[0] + (b[0] - a[0]) * f,
                            a[1] + (b[1] - a[1]) * f,
                            a[2] + (b[2] - a[2]) * f,
                        ])
                    }
                    ShaderNodeKind::Multiply => {
                        let a = read_in("a").map_or(0.5, EvalVal::as_f32);
                        let b = read_in("b").map_or(node.data.param_a, EvalVal::as_f32);
                        EvalVal::Float((a * b).clamp(0.0, 1.0))
                    }
                    ShaderNodeKind::Invert => {
                        let x = read_in("in").map_or(0.5, EvalVal::as_f32);
                        EvalVal::Float((1.0 - x).clamp(0.0, 1.0))
                    }
                    ShaderNodeKind::Reroute(ty) => read_in("in").unwrap_or(EvalVal::zero(ty)),
                    ShaderNodeKind::PbrMaster | ShaderNodeKind::CommentGroup => EvalVal::Float(0.0),
                };
                values.insert(output.id, val);
                for output in remaining {
                    values.insert(output.id, EvalVal::zero(output.data.ty));
                }
            }

            let (albedo, emission, roughness, metallic, emission_gain) =
                if let Some(mid) = master_id {
                    let m = &graph.nodes[&mid].data;
                    let read_m = |key: &str| {
                        wiring
                            .input(mid, key)
                            .and_then(|input| input.evaluate(&values))
                    };
                    let albedo = read_m("albedo").map_or([0.22, 0.25, 0.32], EvalVal::as_vec3);
                    let emission = read_m("emission").map_or([0.0, 0.0, 0.0], EvalVal::as_vec3);
                    let roughness = read_m("roughness").map_or(m.param_a, |v| {
                        (v.as_f32() * 0.65 + m.param_a * 0.35).clamp(0.06, 0.96)
                    });
                    let metallic = read_m("metallic")
                        .map_or(0.25, EvalVal::as_f32)
                        .clamp(0.0, 1.0);
                    (albedo, emission, roughness, metallic, m.param_b)
                } else {
                    ([0.3, 0.32, 0.36], [0.0, 0.0, 0.0], 0.5, 0.2, 0.0)
                };

            let ndotl = dot3(normal, light_dir).max(0.0);
            let half = normalize3([
                light_dir[0] + view_dir[0],
                light_dir[1] + view_dir[1],
                light_dir[2] + view_dir[2],
            ]);
            let ndoth = dot3(normal, half).max(0.0);
            let shininess = (1.0 - roughness).max(0.05).powf(2.0) * 64.0 + 4.0;
            let spec = ndoth.powf(shininess) * (0.25 + 0.75 * metallic);
            let rim = (1.0 - ndotv).powf(3.0) * 0.24;

            let shaded = [
                (albedo[0] * (0.20 + 0.85 * ndotl)
                    + spec * (0.45 + 0.55 * albedo[0])
                    + emission[0] * emission_gain * 0.62
                    + rim * 0.35)
                    .clamp(0.0, 1.0),
                (albedo[1] * (0.20 + 0.85 * ndotl)
                    + spec * (0.45 + 0.55 * albedo[1])
                    + emission[1] * emission_gain * 0.62
                    + rim * 0.45)
                    .clamp(0.0, 1.0),
                (albedo[2] * (0.20 + 0.85 * ndotl)
                    + spec * (0.45 + 0.55 * albedo[2])
                    + emission[2] * emission_gain * 0.62
                    + rim * 0.65)
                    .clamp(0.0, 1.0),
            ];
            // Soft circular silhouette antialiasing blended against the swatch backdrop.
            let bg = [0.044_f32, 0.052, 0.076];
            let blended = [
                bg[0] + (shaded[0] - bg[0]) * edge_alpha,
                bg[1] + (shaded[1] - bg[1]) * edge_alpha,
                bg[2] + (shaded[2] - bg[2]) * edge_alpha,
            ];
            pixels.push(Some(rgb_to_hsla(blended)));
        }
    }
    pixels
}

fn dot3(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn normalize3(v: [f32; 3]) -> [f32; 3] {
    let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if len > 1e-6 {
        [v[0] / len, v[1] / len, v[2] / len]
    } else {
        [0.0, 0.0, 1.0]
    }
}
