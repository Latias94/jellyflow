use super::{
    PortType, ShaderKind,
    eval::{Arg, Step},
};
use std::fmt::Write;

fn operand(arg: Arg) -> String {
    match arg {
        Arg::Register(i) => format!("r{i}"),
        Arg::Constant([a, b, c]) => format!("vec3f({a:?}, {b:?}, {c:?})"),
        Arg::Uv => "uv".into(),
    }
}

pub(super) fn fragment(steps: &[Step]) -> String {
    use ShaderKind::*;
    let mut code = String::new();
    if steps.iter().any(|s| s.kind == ColorRamp) {
        code.push_str(
            r#"fn irid_ramp(t: f32, hue: f32, sat: f32) -> vec3f {
  let h = fract(t * 0.78 + hue);
  let c = 0.96 * clamp(sat, 0.0, 1.0);
  let phase = fract(vec3f(h) + vec3f(0.0, 2.0/3.0, 1.0/3.0));
  let wave = abs(phase * 6.0 - vec3f(3.0)) - vec3f(1.0);
  return vec3f(0.52 - c * 0.5) + c * saturate(wave);
}
"#,
        );
    }
    code.push_str(
        r#"@fragment
fn fs_main(@location(0) coord: vec2f) -> @location(0) vec4f {
  let uv = vec3f(coord, 0.5);
  let p = coord * 2.0 - vec2f(1.0);
  if dot(p,p) > 0.88 { return vec4f(16.0,19.0,28.0,255.0) / 255.0; }
  let n = vec3f(p, sqrt(0.88 - dot(p,p)));
"#,
    );
    for (i, step) in steps.iter().enumerate() {
        let [x, y, z, w] = step.args.map(operand);
        let (a, b) = (step.a, step.b);
        let expr = match step.kind {
            UvCoords => "uv".into(),
            Time | TextureAsset => format!("vec3f({a:?})"),
            UvTransform => format!("{x} * {a:?} + vec3f({y}.x * {b:?})"),
            SimplexNoise => format!("vec3f(0.5 + 0.5 * sin({x}.x * 6.4) * cos({x}.y * 5.2 + 0.4))"),
            SampleTex2D => {
                writeln!(
                    code,
                    "  let f{i} = 0.5 + 0.5 * sin({x}.x * 4.8 + 0.7) * cos({x}.y * 3.9);"
                )
                .unwrap();
                format!("vec3f(0.92*f{i}, 0.36+0.54*(1.0-f{i}), 0.32+0.62*f{i}) * {y}.x")
            }
            FresnelRim => format!("vec3f(pow(max(1.0 - n.z, 0.0), {:?}))", a.max(0.2)),
            ColorRamp => format!("irid_ramp({x}.x, {a:?}, {b:?})"),
            MixEmission => format!("mix({x}, {y}, {z}.x)"),
            Multiply => format!("saturate({x} * {a:?})"),
            Invert => format!("vec3f(1.0) - {x}"),
            Reroute(PortType::Float) => format!("vec3f({x}.x)"),
            Reroute(_) | CommentGroup => x,
            PbrMaster => {
                writeln!(code,"  let base = {y};\n  let rough = clamp({x}.x, 0.08, 0.95);\n  let metallic = {w}.x;\n  let emission = {z};").unwrap();
                code.push_str(
                    r#"  let light = max(dot(n, vec3f(0.45,0.55,0.70)), 0.08);
  let spec = pow(max(dot(n, vec3f(0.25,0.35,0.90)), 0.0), 24.0);
  let k = (1.0 - rough) * (0.7 + 0.3 * metallic);
  return vec4f(saturate(base * light + emission * 0.55 + vec3f(spec * k)), 1.0);
}
"#,
                );
                break;
            }
        };
        writeln!(code, "  let r{i} = {expr};").unwrap();
    }
    code
}
