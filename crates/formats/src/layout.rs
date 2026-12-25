//! How the textures of a mesh lie on it, as a drawing.

use engine3d_geometry::unwrap;
use engine3d_protocol::{ErrorCode, ErrorInfo};
use engine3d_scene::Scene;
use glam::DVec2;
use std::fmt::Write;

/// Soft colours, so that neighbours can be told apart.
const FILL: [&str; 6] = [
    "#fde2c8", "#cfe6f5", "#d9efcf", "#f3d3e0", "#fbf0b8", "#dcd6f2",
];

/// An SVG of a 1000 x 1000 picture, `size_mm` or its real size wide when printed.
pub fn svg(scene: &Scene, mesh: &str, size_mm: Option<f64>) -> Result<String, ErrorInfo> {
    let bad = |field: &str, m: String| {
        ErrorInfo::new(ErrorCode::InvalidValue, m).with_path(format!("/{field}"))
    };
    if let Some(s) = size_mm.filter(|s| !(0.1..=1e6).contains(s)) {
        return Err(bad("size_mm", format!("must be 0.1 to 1000000, got {s}")));
    }
    let Some(asset) = scene.meshes.get(mesh) else {
        let e = ErrorInfo::new(ErrorCode::UnknownId, format!("no mesh '{mesh}'"));
        return Err(e.with_path("/mesh").with_id(mesh));
    };
    let Some(l) = unwrap::layout(&asset.mesh) else {
        let m = format!(
            "mesh '{mesh}' has no place for a texture; mesh.unwrap with islands: true gives it one"
        );
        return Err(bad("mesh", m));
    };
    let wide = size_mm.unwrap_or(l.metres * 1000.0);
    let mut out = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{wide:.2}mm\" height=\"{wide:.2}mm\" viewBox=\"0 0 1000 1000\">\n"
    );
    let names = unwrap::names(&asset.mesh, &l);
    for (k, (name, i)) in names.iter().zip(&l.islands).enumerate() {
        // Tags may hold anything.
        let name: String = (name.chars())
            .map(|c| {
                if c.is_alphanumeric() || "_-.".contains(c) {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        let _ = writeln!(out, "<g id=\"{name}\">");
        let _ = writeln!(
            out,
            "<path d=\"{}\" fill=\"{}\" fill-rule=\"evenodd\" stroke=\"#222\" stroke-width=\"1.5\" stroke-linejoin=\"round\"/>",
            line(rings(&i.outline)),
            FILL[k % FILL.len()]
        );
        if !i.folds.is_empty() {
            let folds = i.folds.iter().map(|e| (e.to_vec(), false)).collect();
            let _ = writeln!(
                out,
                "<path d=\"{}\" fill=\"none\" stroke=\"#222\" stroke-width=\"1\" stroke-dasharray=\"6 4\"/>",
                line(folds)
            );
        }
        let (at, size) = ((i.min + i.max) * 500.0, (i.max - i.min) * 1000.0);
        let high = (size.x * 1.4 / name.chars().count().max(1) as f64)
            .min(size.y * 0.5)
            .min(28.0);
        if high >= 3.0 {
            let _ = writeln!(
                out,
                "<text x=\"{:.1}\" y=\"{:.1}\" font-family=\"sans-serif\" font-size=\"{high:.1}\" text-anchor=\"middle\" fill=\"#222\">{name}</text>",
                at.x,
                at.y + high * 0.35
            );
        }
        out += "</g>\n";
    }
    out += "</svg>\n";
    Ok(out)
}

/// Edges put end to end, and whether each run is closed.
fn rings(edges: &[[DVec2; 2]]) -> Vec<(Vec<DVec2>, bool)> {
    let key = |p: DVec2| (p * 1e5).round().as_ivec2().to_array();
    let mut from: std::collections::BTreeMap<[i32; 2], Vec<usize>> = Default::default();
    for (i, e) in edges.iter().enumerate() {
        from.entry(key(e[0])).or_default().push(i);
        from.entry(key(e[1])).or_default().push(i);
    }
    let mut used = vec![false; edges.len()];
    let mut out = Vec::new();
    for i in 0..edges.len() {
        if std::mem::replace(&mut used[i], true) {
            continue;
        }
        let mut run = edges[i].to_vec();
        loop {
            let end = run[run.len() - 1];
            let next = from[&key(end)].iter().find(|k| !used[**k]);
            let Some(k) = next else { break };
            used[*k] = true;
            let [a, b] = edges[*k];
            run.push(if key(a) == key(end) { b } else { a });
        }
        let closed = run.len() > 2 && key(run[0]) == key(run[run.len() - 1]);
        if closed {
            run.pop();
        }
        out.push((run, closed));
    }
    out
}

fn line(runs: Vec<(Vec<DVec2>, bool)>) -> String {
    let mut out = String::new();
    for (run, closed) in runs {
        for (k, p) in run.iter().enumerate() {
            let c = if k == 0 { 'M' } else { 'L' };
            let _ = write!(out, "{c}{:.2} {:.2}", p.x * 1000.0, p.y * 1000.0);
        }
        if closed {
            out.push('Z');
        }
    }
    out
}
