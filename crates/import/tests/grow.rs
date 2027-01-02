//! Geometry Nodes of .blend files: what they make has the area, the volume, the sides and the
//! points that it has in Blender 4.0.2 and 5.3.1 (`data/grow.py`).

use engine3d_import::document::Document;
use engine3d_import::{read_scene, Format};
use glam::{DMat4, DQuat, DVec3};
use std::collections::{BTreeMap, HashMap};

/// How many triangles, their area, their volume, the sum of where they face, some of the points.
type Want = (usize, f64, f64, [f64; 3], Vec<[f64; 3]>);

/// Where another result is right as well, or is known to differ: it goes by the order of edges
/// or points that the file does not keep, or a line is cut without its old points.
const OTHER: [&str; 5] = [
    "scale_edge",
    "merge_big",
    "sub_order",
    "c_trim",
    "sample_near",
];

fn read(name: &str) -> (Document, BTreeMap<String, Want>) {
    let at = format!("{}/tests/data/{name}", env!("CARGO_MANIFEST_DIR"));
    let bytes = std::fs::read(&at).unwrap();
    let doc = read_scene(Format::Blend, &bytes, "test", &|_| Err("not there".into())).unwrap();
    let truth = std::fs::read(format!("{at}.json")).unwrap();
    (doc, serde_json::from_slice(&truth).unwrap())
}

fn local(d: &Document, i: usize) -> DMat4 {
    let n = &d.nodes[i];
    DMat4::from_scale_rotation_translation(
        DVec3::from_array(n.scale),
        DQuat::from_array(n.rotation),
        DVec3::from_array(n.translation),
    )
}

/// The triangles of the object `name` and of its copies, with Z up as in the file.
fn triangles(d: &Document, up: &[Option<usize>], name: &str) -> Vec<[DVec3; 3]> {
    let mut out = Vec::new();
    for i in 0..d.nodes.len() {
        let (mut m, mut own, mut at) = (DMat4::IDENTITY, false, Some(i));
        while let Some(k) = at {
            own |= d.nodes[k].name.as_deref() == Some(name);
            m = local(d, k) * m;
            at = up[k];
        }
        let Some(mesh) = d.nodes[i].mesh.filter(|_| own) else {
            continue;
        };
        for p in &d.meshes[mesh].primitives {
            let draw = p.mesh.to_draw_mesh();
            let of = |k: u32| {
                let p =
                    DVec3::from_array(p.mesh.positions[draw.source_vertex[k as usize] as usize]);
                let p = m.transform_point3(p);
                DVec3::new(p.x, -p.z, p.y)
            };
            for t in draw.indices.chunks_exact(3) {
                let [a, b, c] = [of(t[0]), of(t[1]), of(t[2])];
                out.push(match m.determinant() < 0.0 {
                    true => [a, c, b],
                    false => [a, b, c],
                });
            }
        }
    }
    out
}

fn wrong(name: &str, got: &[[DVec3; 3]], want: &Want) -> Option<String> {
    let (n, area_, volume_, faces_, points) = want;
    if got.is_empty() || *n == 0 {
        return (got.len() != *n).then(|| format!("{} triangles, not {}", got.len(), *n));
    }
    let side = |t: &[DVec3; 3]| (t[1] - t[0]).cross(t[2] - t[0]) / 2.0;
    let area: f64 = got.iter().map(|t| side(t).length()).sum();
    let faces: DVec3 = got.iter().map(side).sum();
    let volume: f64 = got.iter().map(|t| t[0].dot(t[1].cross(t[2])) / 6.0).sum();
    let far = |p: &[f64; 3]| {
        let near = got.iter().flatten();
        near.fold(f64::MAX, |a, q| a.min(q.distance(DVec3::from_array(*p))))
    };
    let far = points.iter().map(far).fold(0.0, f64::max);
    let big = area_.max(1.0);
    // A face of four points that is not level may be cut either way.
    let cut = got.len() == *n && far < 1e-4;
    let (la, lv) = if cut { (0.1, 0.2) } else { (0.003, 0.003) };
    let bad = far > 0.006
        || (area / *area_ - 1.0).abs() > la
        || (volume - *volume_).abs() > lv * big
        || (faces - DVec3::from_array(*faces_)).length() > 0.003 * big;
    if name.starts_with("strewn") {
        // By chance, so elsewhere: only how many they are is the same.
        let all = *n as f64;
        let bad = (got.len() as f64 / all - 1.0).abs() > 0.15;
        return bad.then(|| format!("{} triangles, not {n}", got.len()));
    }
    bad.then(|| {
        format!(
            "points off by {far:.4}, area {area:.4} for {:.4}, volume {volume:.4} for {:.4}",
            area_, volume_
        )
    })
}

fn same(file: &str, least: usize) {
    let (doc, want) = read(file);
    let mut up = vec![None; doc.nodes.len()];
    for (i, n) in doc.nodes.iter().enumerate() {
        n.children.iter().for_each(|c| up[*c] = Some(i));
    }
    assert!(want.len() >= least, "{} cases", want.len());
    let mut bad = HashMap::new();
    for (name, w) in want.iter().filter(|w| !OTHER.contains(&w.0.as_str())) {
        if let Some(why) = wrong(name, &triangles(&doc, &up, name), w) {
            bad.insert(name, why);
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

#[test]
fn nodes_of_blender_5_make_the_same_shapes() {
    same("grow5.blend", 160);
}

#[test]
fn nodes_of_blender_4_make_the_same_shapes() {
    same("grow4.blend", 150);
}
