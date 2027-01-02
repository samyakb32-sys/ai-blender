//! Blender files against what Blender itself says of them: where everything is, how large
//! and at what frame. `BLEND_FILES` may name a folder of more files, each with a `.json`
//! beside it, made as `tests/data/plain.py` does.

use engine3d_import::document::{Document, GLightKind, GPath};
use engine3d_import::{read_scene, Format};
use glam::{DMat4, DQuat, DVec3};
use serde_json::Value;
use std::collections::BTreeMap;

/// Everything with a mesh at a moment: how many faces, area, and the points.
struct Seen {
    faces: usize,
    area: f64,
    volume: f64,
    points: Vec<DVec3>,
}

fn at_time(doc: &Document, t: f64) -> Vec<DMat4> {
    let mut nodes = doc.nodes.clone();
    for c in doc.animations.iter().flat_map(|a| &a.channels) {
        let i = c.times.partition_point(|k| *k <= t + 1e-6);
        let v = if i == 0 {
            c.values[0].clone()
        } else if i == c.times.len() || c.step {
            c.values[i - 1].clone()
        } else {
            let x = (t - c.times[i - 1]) / (c.times[i] - c.times[i - 1]);
            let (a, b) = (&c.values[i - 1], &c.values[i]);
            a.iter().zip(b).map(|(a, b)| a + (b - a) * x).collect()
        };
        let n = &mut nodes[c.node];
        match c.path {
            GPath::Translation => n.translation = [v[0], v[1], v[2]],
            GPath::Scale => n.scale = [v[0], v[1], v[2]],
            GPath::Rotation => {
                n.rotation = DQuat::from_xyzw(v[0], v[1], v[2], v[3])
                    .normalize()
                    .to_array()
            }
            GPath::Weights => n.weights = Some(v),
        }
    }
    let mut out = vec![DMat4::IDENTITY; nodes.len()];
    let mut open: Vec<(usize, DMat4)> = doc.roots.iter().map(|r| (*r, DMat4::IDENTITY)).collect();
    while let Some((i, m)) = open.pop() {
        out[i] = m * nodes[i].matrix();
        open.extend(nodes[i].children.iter().map(|c| (*c, out[i])));
    }
    // The weights travel with the last row of matrices nobody needs.
    WEIGHTS.with(|w| *w.borrow_mut() = nodes.iter().map(|n| n.weights.clone()).collect());
    out
}

thread_local!(static WEIGHTS: std::cell::RefCell<Vec<Option<Vec<f64>>>> = const { std::cell::RefCell::new(Vec::new()) });

fn seen(doc: &Document, t: f64) -> BTreeMap<String, (DMat4, Option<Seen>)> {
    let world = at_time(doc, t);
    let weights = WEIGHTS.with(|w| w.borrow().clone());
    let mut above = vec![None; doc.nodes.len()];
    for (i, n) in doc.nodes.iter().enumerate() {
        n.children.iter().for_each(|c| above[*c] = Some(i));
    }
    let mut out = BTreeMap::new();
    for (i, n) in doc.nodes.iter().enumerate() {
        let mesh = n.mesh.map(|m| {
            let mut s = Seen {
                faces: 0,
                area: 0.0,
                volume: 0.0,
                points: Vec::new(),
            };
            for p in &doc.meshes[m].primitives {
                let mut at: Vec<DVec3> = p
                    .mesh
                    .positions
                    .iter()
                    .map(|p| DVec3::from_array(*p))
                    .collect();
                // Points that the file moves one by one.
                let next = p.moves.partition_point(|m| m.0 <= t + 1e-6);
                if let Some(a) = next.checked_sub(1).map(|i| &p.moves[i]) {
                    let b = p.moves.get(next).unwrap_or(a);
                    let x = (t - a.0) / (b.0 - a.0).max(1e-9);
                    let v = |p: [f32; 3]| DVec3::from_array(p.map(f64::from));
                    for (k, q) in at.iter_mut().enumerate() {
                        *q = v(a.1[k]).lerp(v(b.1[k]), x.clamp(0.0, 1.0));
                    }
                }
                for (shape, w) in p.shapes.iter().zip(weights[i].iter().flatten()) {
                    for (a, d) in at.iter_mut().zip(shape) {
                        *a += DVec3::from_array(d.map(f64::from)) * *w;
                    }
                }
                let skin = n.skin.map(|s| &doc.skins[s]);
                for (k, a) in at.iter_mut().enumerate() {
                    *a = match (skin, &p.skin_weights) {
                        (Some(s), Some(w)) => w[k]
                            .iter()
                            .map(|(j, w)| {
                                let j = *j as usize;
                                let ib = DMat4::from_cols_array(&s.inverse_bind[j]);
                                (world[s.joints[j]] * ib).transform_point3(*a) * *w
                            })
                            .sum(),
                        _ => world[i].transform_point3(*a),
                    };
                }
                s.faces += p.mesh.faces.len();
                for f in &p.mesh.faces {
                    let c = |k: usize| at[f.indices[k] as usize] - at[f.indices[0] as usize];
                    let sum: DVec3 = (1..f.indices.len() - 1).map(|k| c(k).cross(c(k + 1))).sum();
                    s.area += sum.length() / 2.0;
                    s.volume += at[f.indices[0] as usize].dot(sum) / 6.0;
                }
                s.points.extend(at);
            }
            s
        });
        let mut name = n.name.clone().unwrap_or_default();
        // Copies are named by the thing furthest up that shows their collection.
        let mut up = above[i];
        let mut shows = None;
        while let Some(p) = up {
            let n = doc.nodes[p].name.clone().unwrap_or_default();
            shows = if n.contains("_here") { Some(n) } else { shows };
            up = above[p];
        }
        if let Some(p) = shows {
            name = format!("{p}/{name}");
        }
        out.insert(name, (world[i], mesh));
    }
    out
}

fn turned(v: &Value) -> DVec3 {
    let n = |i: usize| v[i].as_f64().unwrap();
    DVec3::new(n(0), n(2), -n(1))
}

/// What is not as in Blender, one line each.
fn compare(path: &str) -> (Document, Vec<String>) {
    let bytes = std::fs::read(path).unwrap();
    let doc = read_scene(Format::Blend, &bytes, path, &|p| Err(format!("no {p}"))).unwrap();
    let truth: Value =
        serde_json::from_slice(&std::fs::read(format!("{path}.json")).unwrap()).unwrap();
    let fps = truth["fps"].as_f64().unwrap_or(25.0);
    let first = truth["first"].as_f64().unwrap_or(1.0);
    let frames = truth.get("frames").unwrap_or(&truth);
    let mut off = Vec::new();
    for (f, all) in frames.as_object().unwrap() {
        let ours = seen(&doc, (f.parse::<f64>().unwrap() - first) / fps);
        for (name, t) in all.as_object().unwrap() {
            let mut say = |what: String| off.push(format!("frame {f} {name}: {what}"));
            let Some((m, mesh)) = ours.get(name) else {
                say("is missing".into());
                continue;
            };
            // Noise of our own: as high as Blender's and as uneven.
            if let (Some(high), Some(rough), Some(s)) =
                (t["high"].as_f64(), t["rough"].as_f64(), mesh)
            {
                let n = s.points.len() as f64;
                let mean = s.points.iter().map(|p| p.y).sum::<f64>() / n;
                let wide = s.points.iter().map(|p| (p.y - mean).powi(2)).sum::<f64>();
                let wide = (wide / n).sqrt();
                if (mean - high).abs() > 0.15 * rough || (wide / rough - 1.0).abs() > 0.1 {
                    say(format!(
                        "is {mean:.3} high and {wide:.3} uneven, not {high:.3} and {rough:.3}"
                    ));
                }
                continue;
            }
            let m4: Vec<f64> = (0..16)
                .map(|i| t["m"][i / 4][i % 4].as_f64().unwrap())
                .collect();
            let place = DVec3::new(m4[3], m4[11], -m4[7]);
            let skinned = t["min"].is_array() && name == "tube";
            // Chains without a pole can reach in many ways; ours is nearly Blender's. And a bone
            // that leans cannot be said in full.
            let free = [
                "plain", "long", "three", "stiff", "facing", "both", "limits", "far",
            ];
            let loose = name.strip_prefix("k_").is_some_and(|n| {
                let n = n.split('_').next().unwrap_or_default();
                free.contains(&n) || n == "longpole" || n == "linevol"
            });
            let loose = loose || name.starts_with("b_arm_");
            let near = if loose { 0.035 } else { 2e-3 };
            if !skinned && m.w_axis.truncate().distance(place) > near {
                say(format!("is at {} not {place}", m.w_axis.truncate()));
            }
            if matches!(t["type"].as_str(), Some("LIGHT" | "CAMERA")) {
                // Its own -Z is where it looks.
                let look = -DVec3::new(m4[2], m4[10], -m4[6]).normalize();
                let ours = -m.z_axis.truncate().normalize();
                if look.distance(ours) > 2e-3 {
                    say(format!("looks along {ours} not {look}"));
                }
            }
            if !t["min"].is_array() {
                continue;
            }
            let Some(s) = mesh else {
                say("has no mesh".into());
                continue;
            };
            let (a, b) = (turned(&t["min"]), turned(&t["max"]));
            let (lo, hi) = (a.min(b), a.max(b));
            let mine = s
                .points
                .iter()
                .fold((DVec3::INFINITY, DVec3::NEG_INFINITY), |(l, h), p| {
                    (l.min(*p), h.max(*p))
                });
            let near = (if loose { 0.035 } else { 0.005 }) + 0.012 * lo.distance(hi);
            if mine.0.distance(lo) > near || mine.1.distance(hi) > near {
                say(format!(
                    "reaches from {:.3} to {:.3} not from {lo:.3} to {hi:.3}",
                    mine.0, mine.1
                ));
            }
            // Every point, where they are known.
            if let Some(all) = t["pts"].as_array() {
                let all: Vec<f64> = all.iter().map(|x| x.as_f64().unwrap()).collect();
                let all = all.chunks(3).map(|p| DVec3::new(p[0], p[2], -p[1]));
                let far = |p: DVec3| {
                    let near = s.points.iter().map(|q| q.distance(p));
                    near.fold(f64::MAX, f64::min)
                };
                let all: Vec<DVec3> = all.collect();
                let worst = all.into_iter().map(far).fold(0.0, f64::max);
                // Where parts overlap or an opening was closed, and where a rounded fork is cut into
                // other faces, a point may be elsewhere within its square.
                let (near, much) = match &name[..] {
                    "re_bothVOXEL" | "re_apeVOXEL" | "re_apeSMOOTH" => (0.11, 0.04),
                    "skin_tree" => (0.04, 0.02),
                    "re_ballSHARP" => (0.005, 0.02),
                    _ => (near, 0.02),
                };
                if worst > near {
                    say(format!("has a point {worst:.4} away from Blender's"));
                }
                // As much inside, whichever way its faces are cut.
                if let Some(v) = t["volume"].as_f64() {
                    if (s.volume - v).abs() > v * much {
                        say(format!("has {:.4} inside not {v:.4}", s.volume));
                    }
                }
            }
            let area = t["area"].as_f64().unwrap();
            // Faces that are not flat are cut the other way, letters are of another font, and a
            // wall that nobody sees is taken out.
            let other = t["pts"].is_array()
                || name.starts_with("m_twist")
                || matches!(&name[..], "words" | "mirrored");
            if !other && (s.area - area).abs() > area * 0.02 {
                say(format!(
                    "has {:.4} of surface not {area:.4} ({} faces, not {})",
                    s.area, s.faces, t["faces"]
                ));
            }
        }
    }
    (doc, off)
}

#[test]
fn more_files() {
    let Ok(dir) = std::env::var("BLEND_FILES") else {
        return;
    };
    let mut paths: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    paths.sort();
    let mut bad = 0;
    for p in paths
        .iter()
        .filter(|p| p.extension().is_some_and(|e| e == "blend"))
    {
        let p = p.to_str().unwrap();
        if !std::path::Path::new(&format!("{p}.json")).exists() {
            continue;
        }
        let (doc, off) = compare(p);
        println!(
            "== {p}: {} nodes, {} meshes, {} materials, {} warnings",
            doc.nodes.len(),
            doc.meshes.len(),
            doc.materials.len(),
            doc.warnings.len()
        );
        doc.warnings.iter().for_each(|w| println!("   ! {w}"));
        off.iter().for_each(|w| println!("   {w}"));
        bad += off.len();
    }
    assert_eq!(bad, 0);
}

fn data(name: &str) -> String {
    format!("{}/tests/data/{name}", env!("CARGO_MANIFEST_DIR"))
}

fn open(name: &str) -> Document {
    read(&std::fs::read(data(name)).unwrap()).unwrap()
}

fn read(bytes: &[u8]) -> Result<Document, String> {
    read_scene(Format::Blend, bytes, "test", &|_| Err("not there".into()))
        .map_err(|e| e.to_string())
}

/// Everything stands where Blender has it at three moments, as large, with as much surface.
#[test]
fn all_is_where_blender_has_it() {
    for name in ["plain4", "plain5"] {
        let (doc, off) = compare(&data(&format!("{name}.blend")));
        assert!(off.is_empty(), "{name}: {off:#?}");
        assert!(doc.warnings.is_empty(), "{name}: {:?}", doc.warnings);
    }
}

#[test]
fn what_is_easily_read_wrongly_is_right() {
    for name in ["hard4", "hard5"] {
        let (doc, off) = compare(&data(&format!("{name}.blend")));
        // One thing leans over, which no node can: said, and at the right place.
        assert!(off.is_empty(), "{name}: {off:#?}");
        let said = |w: &str| doc.warnings.iter().any(|x| x.contains(w));
        assert!(
            said("'on_norot' leans over") && said("'rail' has no faces"),
            "{:?}",
            doc.warnings
        );
        assert_eq!(doc.warnings.len(), 2, "{:?}", doc.warnings);
    }
}

/// Bends, cages, curves, hooks and what lies on other things: every point where Blender has it.
#[test]
fn modifiers_that_move_points_are_right() {
    for name in ["form4", "form5"] {
        let (doc, off) = compare(&data(&format!("{name}.blend")));
        assert!(off.is_empty(), "{name}: {off:#?}");
        // Curves and cages are only for others.
        let other = |w: &&String| !w.starts_with("'way") && !w.starts_with("'noisy");
        let left: Vec<_> = doc.warnings.iter().filter(other).collect();
        assert!(left.is_empty(), "{name}: {left:?}");
    }
}

/// Skins round lines, and new skins of even squares round shapes.
#[test]
fn new_skins_are_right() {
    for name in ["skin4", "skin5"] {
        let (doc, off) = compare(&data(&format!("{name}.blend")));
        assert!(off.is_empty(), "{name}: {off:#?}");
        assert!(doc.warnings.is_empty(), "{name}: {:?}", doc.warnings);
    }
}

/// Bones and things led by others, chains that reach, and values worked out by drivers.
#[test]
fn rigs_are_led_as_in_blender() {
    let mut all = Vec::new();
    for name in ["rig4", "rig5"] {
        let (doc, off) = compare(&data(&format!("{name}.blend")));
        all.extend(off);
        let known = |w: &&String| !w.contains("'b_arm_") && !w.starts_with("'wayline'");
        all.extend(doc.warnings.iter().filter(known).cloned());
    }
    assert!(all.is_empty(), "{all:#?}");
}

/// Damaged files are refused or read in part, but never bring anything down.
#[test]
fn damaged_files_do_no_harm() {
    let whole = std::fs::read(data("plain4.blend")).unwrap();
    assert!(read(b"BLENDER-v400").is_err());
    assert!(read(b"no blend file at all").is_err());
    for part in [13, 100, whole.len() / 3, whole.len() / 2] {
        assert!(read(&whole[..part]).is_err(), "{part}");
    }
    // What is packed is guarded by its own sums, so damage it unpacked.
    let mut plain = Vec::new();
    let mut unpacked = flate2::read::MultiGzDecoder::new(&whole[..]);
    std::io::Read::read_to_end(&mut unpacked, &mut plain).unwrap();
    let good = read(&plain).unwrap();
    assert_eq!(good.nodes.len(), 28);
    // And one full of modifiers.
    let mut form = Vec::new();
    let packed = std::fs::read(data("form4.blend")).unwrap();
    let mut unpacked = ruzstd::decoding::StreamingDecoder::new(&packed[..]).unwrap();
    std::io::Read::read_to_end(&mut unpacked, &mut form).unwrap();
    // And one with all kinds of hair.
    let mut hair = Vec::new();
    let packed = std::fs::read(data("hair4.blend")).unwrap();
    let mut unpacked = ruzstd::decoding::StreamingDecoder::new(&packed[..]).unwrap();
    std::io::Read::read_to_end(&mut unpacked, &mut hair).unwrap();
    // And one with drawings.
    let mut ink = Vec::new();
    let packed = std::fs::read(data("ink5.blend")).unwrap();
    let mut unpacked = ruzstd::decoding::StreamingDecoder::new(&packed[..]).unwrap();
    std::io::Read::read_to_end(&mut unpacked, &mut ink).unwrap();
    let mut n = 7u64;
    for k in 0..250 {
        let mut bad = match k {
            0..150 => plain.clone(),
            150..210 => form.clone(),
            210..230 => hair.clone(),
            _ => ink.clone(),
        };
        for _ in 0..12 {
            n = n
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            let at = (n >> 20) as usize % bad.len();
            bad[at] = [0, 255, 127, (n >> 8) as u8][(n >> 60) as usize % 4];
        }
        let _ = read(&bad);
    }
}

/// Colours, lights and cameras have the numbers that were typed into Blender.
#[test]
fn materials_lights_and_cameras() {
    let near = |a: f64, b: f64| (a - b).abs() < 1e-3 * b.abs().max(1.0);
    for name in ["plain4.blend", "plain5.blend"] {
        let d = open(name);
        let m = |n: &str| {
            d.materials
                .iter()
                .find(|m| m.name.as_deref() == Some(n))
                .unwrap()
        };
        let red = m("red");
        assert!(
            near(red.base_color[0], 0.8)
                && near(red.base_color[2], 0.03)
                && near(red.roughness, 0.3)
        );
        assert!(near(m("steel").metallic, 1.0) && near(m("steel").roughness, 0.2));
        assert!(
            near(m("glow").emissive[0], 4.0) && near(m("glow").emissive[2], 0.4),
            "{:?}",
            m("glow").emissive
        );
        // The picture, repeated 2 by 3 times.
        let checker = m("checker");
        assert_eq!(checker.textures.len(), 1);
        assert!(near(checker.place.scale[0], 2.0) && near(checker.place.scale[1], 3.0));
        assert!(d.images[checker.textures[0].1]
            .png
            .as_ref()
            .unwrap()
            .starts_with(b"\x89PNG"));

        let l = |n: &str| {
            d.lights
                .iter()
                .find(|l| l.name.as_deref() == Some(n))
                .unwrap()
        };
        assert!(near(l("lamp").color[1], 0.9) && near(l("lamp").radius.unwrap(), 0.2));
        // 683 lumens for each watt.
        assert!(matches!(l("lamp").kind, GLightKind::Point { lumens } if near(lumens, 68300.0)));
        assert!(matches!(l("sun").kind, GLightKind::Directional { lux } if near(lux, 2049.0)));
        assert!(
            matches!(l("spot").kind, GLightKind::Spot { angle_deg, blend, .. } if near(angle_deg, 57.296) && near(blend, 0.1218))
        );
        assert!(
            matches!(l("panel").kind, GLightKind::Area { size, .. } if near(size[0], 2.0) && near(size[1], 0.5))
        );

        let c = |n: &str| {
            d.cameras
                .iter()
                .find(|c| c.name.as_deref() == Some(n))
                .unwrap()
        };
        // 35 mm on a sensor 36 mm wide, 16 by 9.
        assert!(near(c("cam").fov_y_deg, 32.2688) && near(c("cam").far, 250.0));
        assert!(near(c("plan").ortho_height.unwrap(), 4.5));
    }
}

/// How long hairs are, and where their roots, middles and tips lie: middle and spread of each.
fn hairs(doc: &Document, name: &str, n: usize) -> Option<(Vec<f64>, Vec<[DVec3; 2]>)> {
    let i = doc.nodes.iter().position(|d| {
        d.name
            .as_deref()
            .is_some_and(|q| q.starts_with(&format!("{name}_Particle")))
    })?;
    let world = at_time(doc, 0.0)[i];
    let p = &doc.meshes[doc.nodes[i].mesh?].primitives[0].mesh.positions;
    let rings = p.len() / 3 / n;
    if rings * 3 * n != p.len() || rings < 2 {
        eprintln!("{name}: {} points are not {n} hairs", p.len());
        return None;
    }
    let mid: Vec<DVec3> = p
        .chunks_exact(3)
        .map(|c| c.iter().map(|p| DVec3::from_array(*p)).sum::<DVec3>() / 3.0)
        .map(|p| world.transform_point3(p))
        .map(|p| DVec3::new(p.x, -p.z, p.y))
        .collect();
    let all: Vec<&[DVec3]> = mid.chunks_exact(rings).collect();
    let both = |v: Vec<DVec3>| {
        let m = v.iter().sum::<DVec3>() / v.len() as f64;
        let far = v.iter().map(|p| (*p - m) * (*p - m)).sum::<DVec3>() / v.len() as f64;
        [m, DVec3::new(far.x.sqrt(), far.y.sqrt(), far.z.sqrt())]
    };
    let at = |t: f64| {
        let x = t * (rings - 1) as f64;
        let k = (x as usize).min(rings - 2);
        all.iter()
            .map(|h| h[k].lerp(h[k + 1], x - k as f64))
            .collect()
    };
    let long: Vec<DVec3> = all
        .iter()
        .map(|h| DVec3::splat(h.windows(2).map(|p| p[0].distance(p[1])).sum()))
        .collect();
    let long = both(long);
    Some((
        vec![long[0].x, long[1].x],
        vec![both(at(0.0)), both(at(0.5)), both(at(1.0))],
    ))
}

/// Hair is left to chance, so it is as dense, long, curly and wild as in Blender.
#[test]
fn hair_is_as_in_blender() {
    let mut off = Vec::new();
    for file in ["hair4", "hair5"] {
        let doc = open(&format!("{file}.blend"));
        assert!(doc.warnings.is_empty(), "{:#?}", doc.warnings);
        let truth = std::fs::read_to_string(data(&format!("{file}.json"))).unwrap();
        let truth: Value = serde_json::from_str(&truth).unwrap();
        for (name, t) in truth.as_object().unwrap() {
            let n = t["n"].as_u64().unwrap() as usize;
            let Some((long, spots)) = hairs(&doc, name, n) else {
                off.push(format!("{file} {name}: not there"));
                continue;
            };
            let num = |v: &Value| v.as_f64().unwrap();
            for k in 0..2 {
                let want = num(&t["length"][k]);
                if (long[k] - want).abs() > 0.03 {
                    off.push(format!(
                        "{file} {name}: length {k} {:.3} not {want:.3}",
                        long[k]
                    ));
                }
            }
            let of = |w: &str| {
                let one =
                    |k: usize| DVec3::new(num(&t[w][0][k]), num(&t[w][1][k]), num(&t[w][2][k]));
                [one(0), one(1)]
            };
            let want = ["root", "mid", "tip"].map(of);
            for (w, (a, b)) in ["root", "mid", "tip"].iter().zip(spots.iter().zip(&want)) {
                // Where a single parent stands is left to chance as well.
                let (da, db) = (a[0] - spots[0][0], b[0] - want[0][0]);
                let d = [
                    (da - db).abs().max_element(),
                    (a[1] - b[1]).abs().max_element(),
                ];
                if d[0] > 0.07 || d[1] > 0.05 {
                    off.push(format!(
                        "{file} {name}: {w} {da:.3} {:.3} not {db:.3} {:.3}",
                        a[1], b[1]
                    ));
                }
            }
        }
    }
    assert!(off.is_empty(), "{off:#?}");
}

/// Things on hairs and things that fly stand, turn and grow as in Blender, all together.
#[test]
fn what_hairs_and_particles_show_is_as_in_blender() {
    let mut off = Vec::new();
    for file in ["parts4", "parts5"] {
        let doc = open(&format!("{file}.blend"));
        assert!(doc.warnings.is_empty(), "{:#?}", doc.warnings);
        let truth = std::fs::read_to_string(data(&format!("{file}.json"))).unwrap();
        let truth: Value = serde_json::from_str(&truth).unwrap();
        // Blender's Z up to ours and back.
        let up = DMat4::from_rotation_x(-std::f64::consts::FRAC_PI_2);
        for (frame, all) in truth.as_object().unwrap() {
            let t = (frame.parse::<f64>().unwrap() - 1.0) / 25.0;
            let worlds = at_time(&doc, t);
            let mut ours: BTreeMap<&str, Vec<DMat4>> = BTreeMap::new();
            for (d, m) in doc.nodes.iter().zip(&worlds) {
                let Some((of, i)) = d.name.as_deref().and_then(|n| n.rsplit_once('_')) else {
                    continue;
                };
                let small = m.x_axis.truncate().length() < 1e-3;
                if i.parse::<usize>().is_ok() && d.mesh.is_some() && !small {
                    ours.entry(of).or_default().push(up.inverse() * *m * up);
                }
            }
            let names = all.as_object().unwrap();
            for name in ours.keys().filter(|n| !names.contains_key(**n)) {
                off.push(format!("{file} {frame} {name}: should not be there"));
            }
            for (name, t) in names {
                // Where a single one starts is left to chance.
                if t["n"].as_u64() == Some(1) {
                    continue;
                }
                let Some(ours) = ours.get(name.as_str()) else {
                    off.push(format!("{file} {frame} {name}: is missing"));
                    continue;
                };
                let n = ours.len() as f64;
                let want = t["n"].as_f64().unwrap();
                if (n - want).abs() > 0.03 * want {
                    off.push(format!("{file} {frame} {name}: {n} not {want}"));
                }
                let mut worst = (0.0, String::new());
                for r in 0..3 {
                    for c in 0..4 {
                        let v = || ours.iter().map(|m| m.col(c)[r]);
                        let mean = v().sum::<f64>() / n;
                        let wide = (v().map(|x| (x - mean).powi(2)).sum::<f64>() / n).sqrt();
                        let w = |k: usize| t["m"][r][c][k].as_f64().unwrap();
                        let slack = 0.03 + 3.0 * (wide + w(1)) / n.sqrt().min(want.sqrt());
                        let d = (mean - w(0)).abs().max((wide - w(1)).abs()) / slack;
                        if d > worst.0 {
                            worst = (
                                d,
                                format!("{r}{c} {mean:.3} {wide:.3} not {:.3} {:.3}", w(0), w(1)),
                            );
                        }
                    }
                }
                if worst.0 > 1.0 {
                    off.push(format!("{file} {frame} {name}: {}", worst.1));
                }
            }
        }
    }
    assert!(off.is_empty(), "{off:#?}");
}

/// Combed hair lies just as in Blender; lines and newer hair are as thick as they say.
#[test]
fn combed_hair_lies_as_in_blender() {
    let mut off = Vec::new();
    for file in ["comb4", "comb5"] {
        let doc = open(&format!("{file}.blend"));
        assert!(doc.warnings.is_empty(), "{:#?}", doc.warnings);
        let truth = std::fs::read_to_string(data(&format!("{file}.json"))).unwrap();
        let truth: Value = serde_json::from_str(&truth).unwrap();
        let worlds = at_time(&doc, 0.0);
        let plain = |v: &Value| DVec3::from_array([0, 1, 2].map(|k| v[k].as_f64().unwrap()));
        let find = |name: &str| {
            let of = |d: &engine3d_import::document::GNode| {
                let n = d.name.as_deref().unwrap_or_default();
                d.mesh.is_some() && (n == name || n.starts_with(&format!("{name}_")))
            };
            let hair = |m: usize| doc.meshes[m].primitives[0].mesh.faces[0].tag.as_deref();
            let i = (0..doc.nodes.len())
                .find(|i| of(&doc.nodes[*i]) && hair(doc.nodes[*i].mesh.unwrap()) == Some("hair"));
            let i = i.unwrap_or_else(|| panic!("{name} is not there"));
            let p = &doc.meshes[doc.nodes[i].mesh.unwrap()].primitives[0]
                .mesh
                .positions;
            let at = |p: &[f64; 3]| worlds[i].transform_point3(DVec3::from_array(*p));
            let all: Vec<DVec3> = p.iter().map(at).collect();
            all.iter()
                .map(|p| DVec3::new(p.x, -p.z, p.y))
                .collect::<Vec<_>>()
        };
        for (name, hairs) in truth.as_object().unwrap() {
            let p = find(name);
            let hairs = hairs.as_array().unwrap();
            let rings = p.len() / 3 / hairs.len();
            let mid: Vec<DVec3> = p
                .chunks_exact(3)
                .map(|c| c.iter().sum::<DVec3>() / 3.0)
                .collect();
            for (i, (h, ours)) in hairs.iter().zip(mid.chunks_exact(rings)).enumerate() {
                let far = |q: DVec3| {
                    let near = ours.windows(2).map(|w| {
                        let d = w[1] - w[0];
                        let t = ((q - w[0]).dot(d) / d.length_squared().max(1e-12)).clamp(0.0, 1.0);
                        q.distance(w[0] + d * t)
                    });
                    near.fold(f64::MAX, f64::min)
                };
                let h: Vec<DVec3> = h.as_array().unwrap().iter().map(plain).collect();
                let ends = h[0].distance(ours[0]).max(h[8].distance(ours[rings - 1]));
                let most = h.iter().map(|q| far(*q)).fold(0.0, f64::max);
                if ends > 0.01 || most > 0.02 {
                    off.push(format!(
                        "{file} {name} {i}: ends {ends:.3}, between {most:.3}"
                    ));
                }
            }
        }
        for (name, high, thick) in [("grass", 1.2, 0.06), ("wire", 1.0, 0.1)] {
            let p = find(name);
            let top = p.iter().map(|p| p.z).fold(0.0, f64::max);
            assert!((top - high).abs() < 0.02, "{name} is {top} high");
            let wide = p
                .chunks_exact(3)
                .map(|c| c[0].distance(c[1]))
                .fold(0.0, f64::max);
            // A tube with three sides looks as wide as a round one when its sides are this wide.
            let thick = thick * std::f64::consts::FRAC_PI_3;
            assert!((wide - thick).abs() < 0.002, "{name} is {wide} thick");
        }
    }
    assert!(off.is_empty(), "{off:#?}");
}

/// What `blobs.py` notes of a shape: area, volume, and how far it goes each way.
fn measured(doc: &Document, name: &str) -> Option<[f64; 8]> {
    let named = |n: &&engine3d_import::document::GNode| n.name.as_deref() == Some(name);
    let mesh = &doc.meshes[doc.nodes.iter().find(named)?.mesh?];
    let (mut area, mut volume) = (0.0, 0.0);
    let (mut low, mut high) = (DVec3::INFINITY, DVec3::NEG_INFINITY);
    for p in &mesh.primitives {
        // As Blender's axes lie.
        let turn = |p: &[f64; 3]| DVec3::new(p[0], -p[2], p[1]);
        let at: Vec<DVec3> = p.mesh.positions.iter().map(turn).collect();
        for q in &at {
            (low, high) = (low.min(*q), high.max(*q));
        }
        for f in &p.mesh.faces {
            let c = |k: usize| at[f.indices[k] as usize];
            for k in 1..f.indices.len() - 1 {
                let n = (c(k) - c(0)).cross(c(k + 1) - c(0));
                area += n.length() / 2.0;
                volume += c(0).dot(n) / 6.0;
            }
        }
    }
    let [a, b, c] = low.to_array();
    let [d, e, f] = high.to_array();
    Some([area, volume, a, b, c, d, e, f])
}

#[test]
fn metaballs_and_curved_surfaces_are_as_in_blender() {
    for file in ["blobs4", "blobs5"] {
        let doc = open(&format!("{file}.blend"));
        let told = std::fs::read_to_string(data(&format!("{file}.json"))).unwrap();
        let told: BTreeMap<String, Value> = serde_json::from_str(&told).unwrap();
        let mut wrong = Vec::new();
        for (name, v) in &told {
            let Some(ours) = measured(&doc, name) else {
                wrong.push(format!("{name}: is missing"));
                continue;
            };
            let three = |k: &str| [0, 1, 2].map(|i| v[k][i].as_f64().unwrap());
            let mut want = vec![v["area"].as_f64().unwrap(), v["volume"].as_f64().unwrap()];
            want.extend(three("low").into_iter().chain(three("high")));
            let most = |k: usize| {
                if k < 2 {
                    0.016 * want[k].abs() + 0.002
                } else {
                    0.016
                }
            };
            if (0..8).any(|k| (ours[k] - want[k]).abs() > most(k)) {
                let r = |v: &[f64]| {
                    v.iter()
                        .map(|v| format!("{v:.3}"))
                        .collect::<Vec<_>>()
                        .join(" ")
                };
                wrong.push(format!("{name}:\n  ours {}\n  want {}", r(&ours), r(&want)));
            }
        }
        assert!(wrong.is_empty(), "{file}\n{}", wrong.join("\n"));
    }
}

/// Distance to a line between two points of a stroke, less its half width there.
fn beyond(p: DVec3, a: [f64; 4], b: [f64; 4]) -> f64 {
    let (from, to) = (DVec3::new(a[0], a[1], a[2]), DVec3::new(b[0], b[1], b[2]));
    let d = to - from;
    let t = match d.length_squared() > 0.0 {
        true => ((p - from).dot(d) / d.length_squared()).clamp(0.0, 1.0),
        false => 0.0,
    };
    p.distance(from + d * t) - (a[3] + (b[3] - a[3]) * t)
}

#[test]
fn drawings_are_where_blender_has_them() {
    for file in ["ink4", "ink5"] {
        let doc = open(&format!("{file}.blend"));
        let told = std::fs::read_to_string(data(&format!("{file}.json"))).unwrap();
        let told: BTreeMap<String, Vec<(f64, Vec<Value>)>> = serde_json::from_str(&told).unwrap();
        assert_eq!(told.len(), 6);
        for (name, shapes) in &told {
            for (k, (_, strokes)) in shapes.iter().enumerate() {
                let shown = match shapes.len() {
                    1 => name.clone(),
                    _ => format!("{name}_{}", k + 1),
                };
                let node = doc
                    .nodes
                    .iter()
                    .position(|n| n.name.as_deref() == Some(&shown));
                let node = node.unwrap_or_else(|| panic!("{file}: no {shown}"));
                // The ones that come later are small until then.
                let whole = doc
                    .nodes
                    .iter()
                    .position(|n| n.name.as_deref() == Some(name));
                let (mut world, mut up) = (DMat4::IDENTITY, whole);
                while let Some(i) = up {
                    let n = &doc.nodes[i];
                    world = DMat4::from_scale_rotation_translation(
                        DVec3::from_array(n.scale),
                        DQuat::from_array(n.rotation),
                        DVec3::from_array(n.translation),
                    ) * world;
                    up = doc.nodes.iter().position(|p| p.children.contains(&i));
                }
                let mesh = &doc.meshes[doc.nodes[node].mesh.unwrap()].primitives[0].mesh;
                let points: Vec<DVec3> = mesh
                    .positions
                    .iter()
                    .map(|p| world.transform_point3(DVec3::from_array(*p)))
                    .map(|p| DVec3::new(p.x, -p.z, p.y))
                    .collect();
                let lines: Vec<(Vec<[f64; 4]>, bool)> = strokes
                    .iter()
                    .map(|s| {
                        let p = serde_json::from_value(s["p"].clone()).unwrap();
                        (p, s["line"].as_bool().unwrap())
                    })
                    .collect();
                for p in &points {
                    let off = lines
                        .iter()
                        .flat_map(|(l, _)| {
                            let n = l.len();
                            (0..n).map(move |i| beyond(*p, l[i], l[(i + 1) % n]))
                        })
                        .fold(f64::MAX, f64::min);
                    assert!(off < 0.006, "{file} {shown}: {p} is {off} off its strokes");
                }
                for (l, drawn) in &lines {
                    for q in l {
                        let c = DVec3::new(q[0], q[1], q[2]);
                        let near = points
                            .iter()
                            .map(|p| p.distance(c))
                            .fold(f64::MAX, f64::min);
                        let most = if *drawn { q[3] * 1.05 } else { 0.0 } + 0.006;
                        assert!(near < most, "{file} {shown}: nothing at {c} ({near})");
                    }
                }
            }
        }
        let colour = |name: &str| {
            let n = doc.nodes.iter().find(|n| n.name.as_deref() == Some(name));
            let m = &doc.meshes[n.unwrap().mesh.unwrap()].primitives[0];
            doc.materials[m.material.unwrap()].base_color
        };
        // Painted green over black, at half strength.
        assert_eq!(colour("tinted"), [0.0, 1.0, 0.0, 0.5]);
        assert!((colour("disc")[1] - 0.7).abs() < 1e-3);
        // One after the other: each is there for its frames only.
        let steps = doc.animations.iter().flat_map(|a| &a.channels).count();
        assert_eq!(steps, 4);
    }
}
