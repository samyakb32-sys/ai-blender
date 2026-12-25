//! STL, binary or ASCII. Triangles only, no units: the caller must give a scale.
//! Stored facet normals are ignored (winding decides orientation).

use crate::{check_solid, Imported, Welder};
use engine3d_geometry::Mesh;
use glam::{DMat4, DVec3};

/// Parse STL bytes, transforming positions by `m`.
pub fn parse(bytes: &[u8], m: &DMat4) -> Result<Imported, String> {
    let tris = if is_binary(bytes) {
        binary(bytes)?
    } else {
        ascii(bytes)?
    };
    let flip = m.determinant() < 0.0;
    let mut weld = Welder::default();
    let mut faces = Vec::with_capacity(tris.len());
    let mut bad = 0;
    for t in &tris {
        let mut corners: Vec<([f64; 3], [f32; 2])> = t
            .iter()
            .map(|p| {
                (
                    m.transform_point3(DVec3::from_array(*p)).to_array(),
                    [0.0, 0.0],
                )
            })
            .collect();
        if flip {
            corners.reverse();
        }
        if !weld.face(&mut faces, &corners, None) {
            bad += 1;
        }
    }
    let mut warnings = Vec::new();
    if bad > 0 {
        warnings.push(format!("{bad} degenerate triangles dropped"));
    }
    let mut mesh = Mesh {
        positions: weld.positions,
        faces,
        colors: Vec::new(),
        smooth_deg: None,
    };
    check_solid(&mut mesh, &mut warnings);
    Ok(Imported { mesh, warnings })
}

fn is_binary(b: &[u8]) -> bool {
    if b.len() < 84 {
        return false;
    }
    let n = u32::from_le_bytes([b[80], b[81], b[82], b[83]]) as usize;
    n.checked_mul(50).and_then(|x| x.checked_add(84)) == Some(b.len())
}

fn binary(b: &[u8]) -> Result<Vec<[[f64; 3]; 3]>, String> {
    let n = u32::from_le_bytes([b[80], b[81], b[82], b[83]]) as usize;
    let f = |o: usize| f32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]) as f64;
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let o = 84 + 50 * i + 12; // skip the stored normal
        let mut t = [[0.0; 3]; 3];
        for (k, c) in t.iter_mut().enumerate() {
            *c = [f(o + 12 * k), f(o + 12 * k + 4), f(o + 12 * k + 8)];
        }
        if t.iter().flatten().any(|v| !v.is_finite()) {
            return Err(format!("triangle {i} has a non-finite coordinate"));
        }
        out.push(t);
    }
    Ok(out)
}

fn ascii(b: &[u8]) -> Result<Vec<[[f64; 3]; 3]>, String> {
    let text =
        std::str::from_utf8(b).map_err(|_| "not a binary STL and not ASCII text".to_owned())?;
    if !text.trim_start().starts_with("solid") {
        return Err("not an STL file (no 'solid' header, wrong binary length)".into());
    }
    let mut verts = Vec::new();
    for (ln, line) in text.lines().enumerate() {
        let mut it = line.split_whitespace();
        if it.next() == Some("vertex") {
            let n: Vec<f64> = it
                .map(|t| t.parse::<f64>().ok().filter(|x| x.is_finite()))
                .collect::<Option<_>>()
                .filter(|v: &Vec<f64>| v.len() == 3)
                .ok_or_else(|| format!("line {}: bad vertex", ln + 1))?;
            verts.push([n[0], n[1], n[2]]);
        }
    }
    if verts.len() % 3 != 0 {
        return Err("vertex count is not a multiple of 3".into());
    }
    Ok(verts.chunks(3).map(|c| [c[0], c[1], c[2]]).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use engine3d_geometry::csg::to_tris;

    fn cube_tris() -> Vec<[[f64; 3]; 3]> {
        let m = Mesh::cuboid([10.0, 20.0, 30.0]);
        let t = to_tris(&m);
        t.triangles
            .iter()
            .map(|tri| tri.map(|i| t.positions[i as usize]))
            .collect()
    }

    #[test]
    fn binary_and_ascii_give_the_same_closed_mesh() {
        let tris = cube_tris();
        let mut bin = vec![0u8; 80];
        bin.extend_from_slice(&(tris.len() as u32).to_le_bytes());
        let mut txt = String::from("solid cube\n");
        for t in &tris {
            bin.extend_from_slice(&[0u8; 12]);
            txt.push_str(" facet normal 0 0 0\n  outer loop\n");
            for p in t {
                for c in p {
                    bin.extend_from_slice(&(*c as f32).to_le_bytes());
                }
                txt.push_str(&format!("   vertex {} {} {}\n", p[0], p[1], p[2]));
            }
            txt.push_str("  endloop\n endfacet\n");
            bin.extend_from_slice(&[0, 0]);
        }
        let mm = DMat4::from_scale(DVec3::splat(0.001));
        for bytes in [bin, txt.into_bytes()] {
            let r = parse(&bytes, &mm).unwrap();
            let t = r.mesh.topology();
            assert!(
                t.closed_manifold && t.vertices == 8 && t.faces == 12,
                "{t:?}"
            );
            assert!(
                (r.mesh.volume() - 6e-6).abs() < 1e-15,
                "{}",
                r.mesh.volume()
            );
            assert!(r.warnings.is_empty());
        }
        assert!(parse(b"hello", &mm).is_err());
    }
}
