use super::*;
pub(super) fn sample_ramp_rgb(t: f32, hue_shift: f32, sat: f32) -> [f32; 3] {
    let h = (t * 0.78 + hue_shift).rem_euclid(1.0);
    let l = 0.52;
    let c = (1.0 - (2.0_f32 * l - 1.0).abs()) * sat.clamp(0.0, 1.0);
    let hp = h * 6.0;
    let x = c * (1.0 - (hp % 2.0 - 1.0).abs());
    let (r1, g1, b1) = match hp as i32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = l - c * 0.5;
    [r1 + m, g1 + m, b1 + m]
}

pub(super) type Rgb = [f32; 3];
#[derive(Clone, Copy)]
pub(super) enum Arg {
    Register(usize),
    Constant(Rgb),
    Uv,
}

pub(super) struct Step {
    pub kind: ShaderKind,
    pub args: [Arg; 4],
    pub a: f32,
    pub b: f32,
}

// Resolve defaults and bypasses once. Both backends read the same register stream.
pub(super) fn plan(graph: &ShaderGraph) -> Result<Vec<Step>, &'static str> {
    use Arg::*;
    use ShaderKind::*;
    let master = graph
        .nodes
        .values()
        .filter(|n| n.data.kind == PbrMaster)
        .map(|n| n.id)
        .min()
        .ok_or("Missing PBR output")?;
    let mut inputs = HashMap::<NodeId, [Option<NodeId>; 4]>::new();
    let mut outputs = HashMap::new();
    for edge in graph.edges.values() {
        if let (EdgeAnchor::Port(source), EdgeAnchor::Port(target)) =
            (edge.source_anchor, edge.target_anchor)
            && let Some(output) = graph.ports.get(&source)
            && let Some(port) = graph.ports.get(&target)
            && let Some(input) = inputs
                .entry(edge.target)
                .or_default()
                .get_mut(port.data.slot as usize)
        {
            *input = Some(edge.source);
            outputs.insert(edge.source, output.data.ty);
        }
    }
    let mut steps = Vec::new();
    let mut registers = HashMap::new();
    let mut visiting = BTreeSet::new();
    let mut stack = vec![(master, false)];
    while let Some((id, emit)) = stack.pop() {
        if registers.contains_key(&id) {
            continue;
        }
        let n = &graph.nodes[&id];
        let mut sources = inputs.get(&id).copied().unwrap_or_default();
        let kind = if n.muted && id != master {
            sources[1..].fill(None);
            Reroute(outputs[&id])
        } else {
            if n.muted {
                sources.fill(None);
            }
            n.data.kind
        };
        if !emit {
            if !visiting.insert(id) {
                return Err("Cycle in reachable shader inputs");
            }
            stack.push((id, true));
            stack.extend(sources.into_iter().rev().flatten().map(|src| (src, false)));
            continue;
        }
        visiting.remove(&id);
        let (a, b) = (n.data.param_a, n.data.param_b);
        let mut args = [Constant([0.; 3]); 4];
        match kind {
            PbrMaster => {
                args[0] = Constant([0.35; 3]);
                args[1] = Constant([0.4, 0.6, 0.9]);
            }
            MixEmission => {
                args[0] = Constant([0.2, 0.4, 0.9]);
                args[1] = Constant([0.9, 0.3, 0.6]);
                args[2] = Constant([a; 3]);
            }
            ColorRamp | SimplexNoise | SampleTex2D | UvTransform => args[0] = Uv,
            Reroute(_) | Multiply | Invert => args[0] = Constant([0.5; 3]),
            _ => {}
        }
        for (slot, src) in sources.into_iter().enumerate() {
            if let Some(src) = src {
                args[slot] = Register(registers[&src]);
            }
        }
        registers.insert(id, steps.len());
        steps.push(Step { kind, args, a, b });
    }
    Ok(steps)
}

pub(super) fn pixel(steps: &[Step], values: &mut [Rgb], uv: Rgb, normal: Rgb) -> Rgb {
    use ShaderKind::*;
    for (index, step) in steps.iter().enumerate() {
        let [x, y, z, w] = step.args.map(|arg| match arg {
            Arg::Register(i) => values[i],
            Arg::Constant(c) => c,
            Arg::Uv => uv,
        });
        let (a, b) = (step.a, step.b);
        values[index] = match step.kind {
            UvCoords => uv,
            Time | TextureAsset => [a; 3],
            UvTransform => x.map(|v| v * a + y[0] * b),
            SimplexNoise => [0.5 + 0.5 * (x[0] * 6.4).sin() * (x[1] * 5.2 + 0.4).cos(); 3],
            SampleTex2D => {
                let f = 0.5 + 0.5 * (x[0] * 4.8 + 0.7).sin() * (x[1] * 3.9).cos();
                [0.92 * f, 0.36 + 0.54 * (1. - f), 0.32 + 0.62 * f].map(|v| v * y[0])
            }
            FresnelRim => [(1. - normal[2]).max(0.).powf(a.max(0.2)); 3],
            ColorRamp => sample_ramp_rgb(x[0], a, b),
            MixEmission => std::array::from_fn(|i| x[i] * (1. - z[0]) + y[i] * z[0]),
            Multiply => x.map(|v| (v * a).clamp(0., 1.)),
            Invert => x.map(|v| 1. - v),
            Reroute(PortType::Float) => [x[0]; 3],
            Reroute(_) | CommentGroup => x,
            PbrMaster => {
                let [nx, ny, nz] = normal;
                let light = (nx * 0.45 + ny * 0.55 + nz * 0.70).max(0.08);
                let spec = (nx * 0.25 + ny * 0.35 + nz * 0.90).max(0.).powf(24.);
                let k = (1. - x[0].clamp(0.08, 0.95)) * (0.7 + 0.3 * w[0]);
                std::array::from_fn(|i| (y[i] * light + z[i] * 0.55 + spec * k).clamp(0., 1.))
            }
        };
    }
    values[steps.len() - 1]
}

pub(super) fn evaluate_shader(graph: &ShaderGraph) -> (Vec<u8>, String) {
    let steps = match plan(graph) {
        Ok(steps) => steps,
        Err(e) => {
            return (
                [16, 19, 28, 255].repeat(SPHERE_SIZE * SPHERE_SIZE),
                format!("// {e}"),
            );
        }
    };
    let mut values = vec![[0.; 3]; steps.len()];
    let size = SPHERE_SIZE;
    let mut rgba = vec![0u8; size * size * 4];
    for py in 0..size {
        for px in 0..size {
            let nx = (px as f32 + 0.5) / size as f32 * 2.0 - 1.0;
            let ny = 1.0 - (py as f32 + 0.5) / size as f32 * 2.0;
            let r2 = nx * nx + ny * ny;
            let idx = (py * size + px) * 4;
            if r2 > 0.88 {
                rgba[idx] = 16;
                rgba[idx + 1] = 19;
                rgba[idx + 2] = 28;
                rgba[idx + 3] = 255;
                continue;
            }
            let nz = (0.88 - r2).sqrt();
            let u = 0.5 + nx * 0.5;
            let v = 0.5 + ny * 0.5;
            let rgb = pixel(&steps, &mut values, [u, v, 0.5], [nx, ny, nz]);
            rgba[idx] = (rgb[0] * 255.0) as u8;
            rgba[idx + 1] = (rgb[1] * 255.0) as u8;
            rgba[idx + 2] = (rgb[2] * 255.0) as u8;
            rgba[idx + 3] = 255;
        }
    }

    (rgba, super::wgsl::fragment(&steps))
}
