//! Wavefront OBJ: `v`, `vt`, `f` (polygons; 1-based or negative indices), with `o`/`g`
//! names becoming face tags. Normals are recomputed; materials, lines and points are
//! dropped with a warning.

use crate::shade::Corners;
use crate::{check_solid, Imported, Welder};
use engine3d_geometry::Mesh;
use glam::{DMat4, DVec3};

/// Parse OBJ text, transforming positions by `m`.
pub fn parse(bytes: &[u8], m: &DMat4) -> Result<Imported, String> {
    let text = std::str::from_utf8(bytes).map_err(|_| "OBJ is not UTF-8 text".to_owned())?;
    let mut v: Vec<[f64; 3]> = Vec::new();
    let mut vt: Vec<[f32; 2]> = Vec::new();
    let mut weld = Welder::default();
    let mut faces = Vec::new();
    let mut tag: Option<String> = None;
    let (mut materials, mut lines, mut bad) = (false, 0usize, 0usize);
    let (mut vn, mut normals): (Vec<[f32; 3]>, Vec<Corners>) = Default::default();
    let mut warnings = Vec::new();
    let flip = m.determinant() < 0.0;
    for (ln, raw) in text.lines().enumerate() {
        let line = raw.split('#').next().unwrap_or("").trim();
        let mut it = line.split_whitespace();
        let Some(kw) = it.next() else { continue };
        let nums = |it: std::str::SplitWhitespace| -> Result<Vec<f64>, String> {
            it.map(|t| {
                t.parse::<f64>()
                    .ok()
                    .filter(|x| x.is_finite())
                    .ok_or_else(|| format!("line {}: bad number {t:?}", ln + 1))
            })
            .collect()
        };
        match kw {
            "v" => {
                let n = nums(it)?;
                if n.len() < 3 {
                    return Err(format!("line {}: vertex needs x y z", ln + 1));
                }
                let p = m.transform_point3(DVec3::new(n[0], n[1], n[2]));
                v.push(p.to_array());
            }
            "vt" => {
                let n = nums(it)?;
                let u = n.first().copied().unwrap_or(0.0) as f32;
                let w = n.get(1).copied().unwrap_or(0.0) as f32;
                if !u.is_finite() || !w.is_finite() {
                    return Err(format!("line {}: texture coordinate out of range", ln + 1));
                }
                vt.push([u, 1.0 - w]); // OBJ v points up; glTF/engine v points down
            }
            "vn" => {
                let n = nums(it)?;
                vn.push([0, 1, 2].map(|k| n.get(k).copied().unwrap_or(0.0) as f32));
            }
            "f" => {
                let mut corners = Vec::new();
                let mut own = Vec::new();
                for tok in it {
                    let mut parts = tok.split('/');
                    let resolve = |s: Option<&str>, len: usize| -> Result<Option<usize>, String> {
                        match s.filter(|s| !s.is_empty()) {
                            None => Ok(None),
                            Some(s) => {
                                let i: i64 = s
                                    .parse()
                                    .map_err(|_| format!("line {}: bad index {s:?}", ln + 1))?;
                                let k = if i > 0 { i - 1 } else { len as i64 + i };
                                if i == 0 || k < 0 || k as usize >= len {
                                    return Err(format!("line {}: index {i} out of range", ln + 1));
                                }
                                Ok(Some(k as usize))
                            }
                        }
                    };
                    let pi = resolve(parts.next(), v.len())?
                        .ok_or_else(|| format!("line {}: face corner without a vertex", ln + 1))?;
                    let ti = resolve(parts.next(), vt.len())?;
                    if let Some(n) = resolve(parts.next(), vn.len())? {
                        own.push((v[pi], vn[n]));
                    }
                    corners.push((v[pi], ti.map(|t| vt[t]).unwrap_or([0.0, 0.0])));
                }
                if flip {
                    corners.reverse();
                }
                if weld.face(&mut faces, &corners, tag.as_deref()) {
                    let at = |(p, n): &([f64; 3], [f32; 3])| (weld.index(*p), *n);
                    normals.push(own.iter().map(at).collect());
                } else {
                    bad += 1;
                }
            }
            "o" | "g" => {
                let name = line[kw.len()..].trim();
                tag = (!name.is_empty()).then(|| name.to_owned());
            }
            "usemtl" | "mtllib" => materials = true,
            "l" | "p" => lines += 1,
            _ => {}
        }
    }
    if materials {
        warnings.push(
            "OBJ materials (usemtl/mtllib) are not imported; assign a material to the node".into(),
        );
    }
    if lines > 0 {
        warnings.push(format!("{lines} line/point elements dropped"));
    }
    if bad > 0 {
        warnings.push(format!(
            "{bad} degenerate faces (fewer than 3 distinct corners) dropped"
        ));
    }
    let mut mesh = Mesh {
        positions: weld.positions,
        faces,
        colors: Vec::new(),
        smooth_deg: None,
    };
    mesh.smooth_deg = crate::shade::smooth_deg(&mesh, &normals);
    check_solid(&mut mesh, &mut warnings);
    Ok(Imported { mesh, warnings })
}

#[cfg(test)]
mod tests {
    use super::*;

    const CUBE: &str = "# cube\no cube\nv -1 -1 -1\nv 1 -1 -1\nv -1 1 -1\nv 1 1 -1\nv -1 -1 1\nv 1 -1 1\nv -1 1 1\nv 1 1 1\nvt 0 0\nvt 1 0\nvt 1 1\nvt 0 1\nvn 0 0 1\ng sides\nf 2 4 8 6\nf 1 5 7 3\nf 3/1 7/2 8/3 4/4\nf 1 2 6 5\nf 5 6 8 7\nf -8 -6 -5 -7\nusemtl steel\n";

    #[test]
    fn huge_texture_coordinates_are_refused() {
        let e = parse(b"v 0 0 0\nvt 1e308 0\n", &DMat4::IDENTITY);
        assert!(e.is_err_and(|e| e.contains("line 2")));
    }

    #[test]
    fn cube_is_closed_with_tags_uvs_and_warnings() {
        let r = parse(CUBE.as_bytes(), &DMat4::from_scale(DVec3::splat(0.5))).unwrap();
        let t = r.mesh.topology();
        assert!(t.closed_manifold);
        assert_eq!((t.vertices, t.faces), (8, 6));
        assert!((r.mesh.volume() - 1.0).abs() < 1e-12);
        assert_eq!(r.mesh.tags(), vec!["sides"]);
        assert_eq!(r.mesh.faces[2].uvs[0], [0.0, 1.0]);
        assert_eq!(r.warnings.len(), 1, "{:?}", r.warnings);
    }

    #[test]
    fn errors_name_the_line() {
        let e = parse(b"v 0 0 0\nf 1 2 3\n", &DMat4::IDENTITY).unwrap_err();
        assert!(e.contains("line 2"), "{e}");
        assert!(parse(b"v 0 0 x\n", &DMat4::IDENTITY)
            .unwrap_err()
            .contains("line 1"));
    }
}
