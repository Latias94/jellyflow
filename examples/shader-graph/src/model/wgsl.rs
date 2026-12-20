use super::types::{PortType, ShaderGraph, ShaderNodeKind, ShaderPort};
use super::wiring::{ShaderInput, ShaderWiring, active_pbr_master, topological_shader_order};
use jellyflow::{NodeId, Port, PortId};
use rustc_hash::{FxHashMap, FxHashSet};
use std::fmt::Write as _;

impl ShaderInput<'_> {
    fn wgsl(self, var_names: &FxHashMap<PortId, String>) -> Option<String> {
        Some(cast_wgsl(
            var_names.get(&self.source.id)?,
            self.source.data.ty,
            self.target.data.ty,
        ))
    }
}

/// Output of live topological WGSL generation plus DAG health diagnostic.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WgslCodegen {
    pub source: String,
    pub has_cycle: bool,
}

fn cast_wgsl(value: &str, source: PortType, target: PortType) -> String {
    match (source, target) {
        (PortType::Float, PortType::Vec2) => format!("vec2({value})"),
        (PortType::Float, PortType::Vec3) => format!("vec3({value})"),
        (PortType::Float, PortType::Vec4) => format!("vec4({value})"),
        (PortType::Vec4, PortType::Vec3) => format!("{value}.rgb"),
        (PortType::Vec3, PortType::Vec4) => format!("vec4({value}, 1.0)"),
        _ => value.to_owned(),
    }
}

/// Generates live topological WGSL fragment shader code from the current graph wiring.
#[must_use]
pub fn generate_wgsl_with_diagnostics(graph: &ShaderGraph) -> WgslCodegen {
    let (order, has_cycle) = topological_shader_order(graph);
    let wiring = ShaderWiring::new(graph);

    // Compact, readable SSA variable names so WGSL stays cleanly within the inspector column.
    let mut var_names = FxHashMap::default();
    for (idx, &nid) in order.iter().enumerate() {
        let prefix = match graph.nodes[&nid].data.kind {
            ShaderNodeKind::UvCoords => "uv",
            ShaderNodeKind::Time => "t",
            ShaderNodeKind::TextureAsset => "tex",
            ShaderNodeKind::UvScroll => "uv_s",
            ShaderNodeKind::SimplexNoise => "n",
            ShaderNodeKind::SampleTexture => "smp",
            ShaderNodeKind::Fresnel => "fr",
            ShaderNodeKind::ColorRamp => "ramp",
            ShaderNodeKind::MixRgb => "mix",
            ShaderNodeKind::Multiply => "mul",
            ShaderNodeKind::Invert => "inv",
            ShaderNodeKind::Reroute(_) => "rr",
            ShaderNodeKind::PbrMaster | ShaderNodeKind::CommentGroup => "out",
        };
        for (output_idx, port) in wiring.outputs(nid).iter().enumerate() {
            let name = if output_idx == 0 {
                format!("{prefix}{idx}")
            } else {
                format!("{prefix}{idx}_{output_idx}")
            };
            var_names.insert(port.id, name);
        }
    }

    // Resolve Texture2D chains through any Reroute(Texture2D) knots to the bound texture binding
    // (WGSL forbids assigning `texture_2d<f32>` handles to local `let` variables).
    let resolve_texture_binding = |start: &Port<ShaderPort>| -> (&'static str, f32) {
        let mut current = start;
        let mut visited = FxHashSet::default();
        while visited.insert(current.id) {
            let Some(node) = graph.nodes.get(&current.node) else {
                break;
            };
            let input = if node.muted {
                wiring.bypass.get(&current.id).copied()
            } else {
                match node.data.kind {
                    ShaderNodeKind::TextureAsset => return ("t_plasma", node.data.param_a),
                    ShaderNodeKind::Reroute(PortType::Texture2D) => wiring.input(node.id, "in"),
                    _ => None,
                }
            };
            let Some(input) = input else { break };
            current = input.source;
        }
        ("t_plasma", 1.0)
    };

    let input_expression = |node: NodeId, key: &str| {
        wiring
            .input(node, key)
            .and_then(|input| input.wgsl(&var_names))
    };

    let mut out = String::new();
    if has_cycle {
        out.push_str("// WARNING: cycle detected in Flow graph; order is partial\n");
    }
    out.push_str("@fragment\nfn fs_main(input: VertexOut) -> @location(0) vec4<f32> {\n");

    let master_id = active_pbr_master(graph, &order);
    for &nid in &order {
        let node = &graph.nodes[&nid];
        let outputs = wiring.outputs(nid);
        if node.muted {
            let title = node.data.title.replace(
                [
                    '\n', '\r', '\u{000b}', '\u{000c}', '\u{0085}', '\u{2028}', '\u{2029}',
                ],
                " ",
            );
            let _ = writeln!(out, "  // bypassed {title}");
            for output in outputs
                .iter()
                .filter(|port| port.data.ty != PortType::Texture2D)
            {
                let ty = output.data.ty;
                let value = wiring.bypass.get(&output.id).and_then(|input| {
                    let expr = input.wgsl(&var_names)?;
                    Some(cast_wgsl(&expr, input.target.data.ty, ty))
                });
                let vname = &var_names[&output.id];
                let expr = value.as_deref().unwrap_or(ty.wgsl_zero());
                let _ = writeln!(out, "  let {vname}: {} = {expr};", ty.wgsl_type());
            }
            continue;
        }
        let Some((output, remaining)) = outputs.split_first() else {
            continue;
        };
        let vname = &var_names[&output.id];
        let read_wgsl = |key: &str, fallback: &str| -> String {
            input_expression(nid, key).unwrap_or_else(|| fallback.to_owned())
        };
        match node.data.kind {
            ShaderNodeKind::UvCoords => {
                out.push_str(&format!("  let {vname}: vec2<f32> = input.uv;\n"));
            }
            ShaderNodeKind::Time => {
                out.push_str(&format!(
                    "  let {vname}: f32 = u_time * {:.2};\n",
                    node.data.param_a
                ));
            }
            ShaderNodeKind::TextureAsset => {
                out.push_str(&format!(
                    "  // tex binding t_plasma (contrast {:.2})\n",
                    node.data.param_a
                ));
            }
            ShaderNodeKind::UvScroll => {
                let uv = read_wgsl("uv_in", "input.uv");
                let t = read_wgsl("time", "0.0");
                let sc = format!("({t} * {:.2})", node.data.param_b);
                out.push_str(&format!(
                    "  let {vname} = {uv} * {:.2} + vec2({sc}, -{sc} * 0.6);\n",
                    node.data.param_a
                ));
            }
            ShaderNodeKind::SimplexNoise => {
                let uv = read_wgsl("uv", "input.uv");
                out.push_str(&format!(
                    "  let {vname}: f32 = fbm({uv}, {}u, {:.2});\n",
                    node.data.param_a.round() as u32,
                    node.data.param_b
                ));
            }
            ShaderNodeKind::SampleTexture => {
                let uv = read_wgsl("uv", "input.uv");
                let (tex_ident, contrast) =
                    wiring.input(nid, "tex").map_or(("t_plasma", 1.0), |input| {
                        resolve_texture_binding(input.source)
                    });
                let gain = contrast * node.data.param_a;
                out.push_str(&format!(
                    "  let {vname} = textureSample({tex_ident}, s_lin, {uv}) * {gain:.2};\n",
                ));
            }
            ShaderNodeKind::Fresnel => {
                let pow = read_wgsl("pow", &format!("{:.2}", node.data.param_a));
                out.push_str(&format!(
                    "  let {vname}: f32 = pow(1.0 - max(dot(input.n, input.v), 0.0), {pow});\n"
                ));
            }
            ShaderNodeKind::ColorRamp => {
                let fac = read_wgsl("fac", "0.5");
                out.push_str(&format!(
                    "  let {vname} = irid_ramp({fac}, {:.2}, {:.2});\n",
                    node.data.param_a, node.data.param_b
                ));
            }
            ShaderNodeKind::MixRgb => {
                let a = read_wgsl("a", "vec3(0.2, 0.4, 0.8)");
                let b = read_wgsl("b", "vec3(0.9, 0.5, 0.2)");
                let f = read_wgsl("fac", &format!("{:.2}", node.data.param_a));
                out.push_str(&format!("  let {vname}: vec3<f32> = mix({a}, {b}, {f});\n"));
            }
            ShaderNodeKind::Multiply => {
                let a = read_wgsl("a", "0.5");
                let b = read_wgsl("b", &format!("{:.2}", node.data.param_a));
                out.push_str(&format!(
                    "  let {vname}: f32 = clamp({a} * {b}, 0.0, 1.0);\n"
                ));
            }
            ShaderNodeKind::Invert => {
                let x = read_wgsl("in", "0.5");
                out.push_str(&format!(
                    "  let {vname}: f32 = clamp(1.0 - {x}, 0.0, 1.0);\n"
                ));
            }
            ShaderNodeKind::Reroute(PortType::Texture2D) => {
                // Texture2D reroutes forward their binding transitively without illegal `let`.
                out.push_str("  // reroute texture_2d<f32> binding pass-through\n");
            }
            ShaderNodeKind::Reroute(ty) => {
                let src = read_wgsl("in", ty.wgsl_zero());
                out.push_str(&format!("  let {vname}: {} = {src};\n", ty.wgsl_type()));
            }
            ShaderNodeKind::PbrMaster | ShaderNodeKind::CommentGroup => {}
        }
        for port in remaining
            .iter()
            .filter(|port| port.data.ty != PortType::Texture2D)
        {
            let ty = port.data.ty;
            let name = &var_names[&port.id];
            let _ = writeln!(
                out,
                "  let {name}: {} = {};",
                ty.wgsl_type(),
                ty.wgsl_zero()
            );
        }
    }

    if let Some(mid) = master_id {
        let m = &graph.nodes[&mid].data;
        let read_m = |key: &str, fallback: &str| -> String {
            input_expression(mid, key).unwrap_or_else(|| fallback.to_owned())
        };
        let albedo = read_m("albedo", "vec3(0.22, 0.25, 0.32)");
        let emission = read_m("emission", "vec3(0.0)");
        let rough = input_expression(mid, "roughness").map_or_else(
            || format!("{:.2}", m.param_a),
            |r_in| format!("clamp({r_in} * 0.65 + {:.2} * 0.35, 0.06, 0.96)", m.param_a),
        );
        let metal = read_m("metallic", "0.25");
        out.push_str(&format!("  let r = {rough};\n"));
        out.push_str(&format!(
            "  let lit = pbr_brdf({albedo}, r, {metal}, input.n, input.v);\n"
        ));
        out.push_str(&format!(
            "  return vec4(lit + {emission} * {:.2}, 1.0);\n",
            m.param_b
        ));
    } else {
        out.push_str("  return vec4(0.2, 0.2, 0.25, 1.0);\n");
    }
    out.push('}');
    WgslCodegen {
        source: out,
        has_cycle,
    }
}

/// Convenience helper returning just the generated WGSL fragment shader source.
#[cfg(test)]
#[must_use]
pub fn generate_wgsl(graph: &ShaderGraph) -> String {
    generate_wgsl_with_diagnostics(graph).source
}
