//! Materials of .blend files whose nodes make patterns: the pictures painted from them have, at
//! each point of a mesh, the colour that Cycles gives there (`data/weave.py`).

use engine3d_geometry::Mesh;
use engine3d_import::document::{Document, GMaterial};
use engine3d_import::{read_scene, Format};
use glam::{DVec2, DVec3};
use std::collections::BTreeMap;

fn read(name: &str) -> (Document, BTreeMap<String, Vec<[f64; 3]>>) {
    let at = format!("{}/tests/data/{name}", env!("CARGO_MANIFEST_DIR"));
    let bytes = std::fs::read(&at).unwrap();
    let doc = read_scene(Format::Blend, &bytes, "test", &|_| Err("not there".into())).unwrap();
    let truth = std::fs::read(format!("{at}.json")).unwrap();
    (doc, serde_json::from_slice(&truth).unwrap())
}

fn light(v: f64) -> f64 {
    if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

/// The colour a material has at some UVs: of its picture `img`, or its plain colour.
fn seen(img: Option<&image::RgbaImage>, m: &GMaterial, slot: &str, uv: [f32; 2]) -> [f64; 3] {
    let plain = match slot {
        "base_color" => [m.base_color[0], m.base_color[1], m.base_color[2]],
        "normal" => [0.0, 0.0, 1.0],
        _ => [1.0, m.roughness, m.metallic],
    };
    let Some(img) = img else {
        return plain;
    };
    // As any viewer shows it: of the four texels around it.
    let (x, y) = (
        uv[0] * img.width() as f32 - 0.5,
        uv[1] * img.height() as f32 - 0.5,
    );
    let mut out = [0.0; 3];
    for (dx, dy) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)] {
        let share = (1.0 - (x - x.floor() - dx).abs()) * (1.0 - (y - y.floor() - dy).abs());
        let on = |v: f32, n: u32| (v.max(0.0) as u32).min(n - 1);
        let p = img.get_pixel(
            on(x.floor() + dx, img.width()),
            on(y.floor() + dy, img.height()),
        );
        for k in 0..3 {
            let v = f64::from(p[k]) / 255.0;
            out[k] += f64::from(share)
                * match slot {
                    "base_color" => light(v) * plain[k],
                    "normal" => v * 2.0 - 1.0,
                    _ => v * plain[k],
                };
        }
    }
    out
}

fn picture(doc: &Document, m: &GMaterial, slot: &str) -> Option<image::RgbaImage> {
    let (_, i) = m.textures.iter().find(|t| t.0 == slot)?;
    let png = doc.images[*i].png.as_ref()?;
    Some(image::load_from_memory(png).unwrap().to_rgba8())
}

/// How far what the pictures say of where a mesh faces is off, in the middle of its points.
fn bent(mesh: &Mesh, img: &image::RgbaImage, m: &GMaterial, want: &[[f64; 3]]) -> f64 {
    let mut sum = vec![DVec3::ZERO; want.len()];
    for f in &mesh.faces {
        let p = |k: usize| DVec3::from_array(mesh.positions[f.indices[k] as usize]);
        let uv = |k: usize| DVec2::new(f64::from(f.uvs[k][0]), 1.0 - f64::from(f.uvs[k][1]));
        let (e, g, a, b) = (p(1) - p(0), p(2) - p(0), uv(1) - uv(0), uv(2) - uv(0));
        let n = e.cross(g).normalize();
        let right = (e * b.y - g * a.y) / a.perp_dot(b);
        let right = (right - n * n.dot(right)).normalize();
        for (v, uv) in f.indices.iter().zip(&f.uvs) {
            let [x, y, z] = seen(Some(img), m, "normal", *uv);
            sum[*v as usize] += (right * x + n.cross(right) * y + n * z).normalize();
        }
    }
    let one = |(s, w): (&DVec3, &[f64; 3])| {
        let s = s.normalize();
        // The file has Z up, and colours from 0 to 1.
        let w = DVec3::from_array(*w) * 2.0 - 1.0;
        (DVec3::new(s.x, -s.z, s.y) - w.normalize()).length()
    };
    let mut off: Vec<f64> = sum.iter().zip(want).map(one).collect();
    off.sort_by(f64::total_cmp);
    off[off.len() / 2]
}

fn same_colours(name: &str) {
    let (doc, truth) = read(name);
    let mut wrong = Vec::new();
    for node in &doc.nodes {
        let label = node.name.clone().unwrap_or_default();
        let Some(want) = truth.get(&label) else {
            continue;
        };
        let prim = &doc.meshes[node.mesh.unwrap()].primitives[0];
        let m = &doc.materials[prim.material.unwrap()];
        let slot = match &*label {
            "rough" | "metal" => "metallic_roughness",
            "bump" | "dents" => "normal",
            _ => "base_color",
        };
        let img = picture(&doc, m, slot);
        let mut off = Vec::new();
        if slot == "normal" {
            let off = bent(&prim.mesh, img.as_ref().expect("a normal picture"), m, want);
            if off > 0.05 {
                wrong.push(format!("{label}: the surface faces wrong by {off:.3}"));
            }
            continue;
        }
        for f in &prim.mesh.faces {
            for (v, uv) in f.indices.iter().zip(&f.uvs) {
                let got = seen(img.as_ref(), m, slot, *uv);
                let want = want[*v as usize].map(|v| v.clamp(0.0, 1.0));
                off.push(match &*label {
                    "rough" => (got[1] - want[0]).abs(),
                    "metal" => (got[2] - want[0]).abs(),
                    _ => (0..3).map(|k| (got[k] - want[k]).abs()).fold(0.0, f64::max),
                });
            }
        }
        off.sort_by(f64::total_cmp);
        // At the rim of a cell or a brick the neighbouring texel may be another colour.
        let (most, all) = (off[off.len() * 17 / 20], off[off.len() / 2]);
        if most > 0.05 || all > 0.012 {
            wrong.push(format!("{label}: half off by {all:.3}, most by {most:.3}"));
        }
    }
    assert!(
        wrong.is_empty(),
        "{name}: {} of {}\n{}\n{:#?}",
        wrong.len(),
        truth.len(),
        wrong.join("\n"),
        doc.warnings
    );
}

/// Damaged materials are left out or read in part, but never bring anything down.
#[test]
fn damaged_patterns_do_no_harm() {
    let at = format!("{}/tests/data/weave4.blend", env!("CARGO_MANIFEST_DIR"));
    let packed = std::fs::read(at).unwrap();
    let mut whole = Vec::new();
    let mut unpacked = ruzstd::decoding::StreamingDecoder::new(&packed[..]).unwrap();
    std::io::Read::read_to_end(&mut unpacked, &mut whole).unwrap();
    std::thread::scope(|s| {
        for k in 0..4u64 {
            let mut bad = whole.clone();
            s.spawn(move || {
                let mut r = k * 77 + 5;
                for _ in 0..40 << k {
                    r = r
                        .wrapping_mul(6364136223846793005)
                        .wrapping_add(1442695040888963407);
                    let i = (r >> 20) as usize % bad.len();
                    bad[i] = (r >> 8) as u8;
                }
                let _ = read_scene(Format::Blend, &bad, "test", &|_| Err("not there".into()));
            });
        }
    });
}

#[test]
fn patterns_look_as_in_blender_5() {
    same_colours("weave5.blend");
}

#[test]
fn patterns_look_as_in_blender_4() {
    same_colours("weave4.blend");
}
