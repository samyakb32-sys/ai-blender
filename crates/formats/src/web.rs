//! A scene as one web page: the shapes, pictures and movement of a GLB packed small, and a viewer
//! written for it (`web/viewer.js`). It opens from a file, needs no network and no libraries.

use crate::glb;
use base64::Engine as _;
use serde_json::{json, Map, Value};

/// How the page looks and starts.
#[derive(Debug, Clone, Default)]
pub struct Page {
    pub title: String,
    /// The camera it starts from. Without one, everything from a little to the side.
    pub camera: Option<String>,
    /// Lit like outdoors instead of like in a studio.
    pub sky: bool,
    /// Linear RGB. Without one, what lights the scene.
    pub background: Option<[f64; 3]>,
    /// Shadows on the ground under everything.
    pub ground: bool,
    /// Turns slowly until someone touches it.
    pub spin: bool,
    /// What light is multiplied with, where that is known already.
    pub exposure: Option<f64>,
    /// What is seen from some places, 64 x 32 directions each: light times `exposure`, and how
    /// far away it comes from. For mirrors and for things that move.
    pub views: Vec<([f32; 3], Vec<[f32; 4]>)>,
    /// 0 a film curve, 1 neutral, 2 none, 3 the film curve of the renders (with kept light).
    pub tone: u8,
}

const PAGE: &str = include_str!("web/viewer.html");
const SCRIPT: &str = include_str!("web/viewer.js");

/// The page for a GLB of `export_glb`.
pub fn page(file: &[u8], page: &Page) -> Result<Vec<u8>, String> {
    let packed = miniz_oxide::deflate::compress_to_vec_zlib(&pack(file)?, 8);
    let shown = |v: f64| {
        let v = v.clamp(0.0, 1.0);
        let v = if v <= 0.003_130_8 {
            v * 12.92
        } else {
            1.055 * v.powf(1.0 / 2.4) - 0.055
        };
        (v * 1e4).round() / 1e4
    };
    let settings = json!({
        "camera": page.camera, "look": if page.sky { "sky" } else { "studio" },
        "background": page.background.map(|c| c.map(shown)), "ground": page.ground,
        "spin": page.spin, "tone": page.tone, "play": true, "exposure": page.exposure,
        "views": views(&page.views),
    });
    // Nothing in them may end the element they stand in.
    let settings = settings.to_string().replace('<', "\\u003c");
    let title = page.title.replace('&', "&amp;").replace('<', "&lt;");
    let model = base64::engine::general_purpose::STANDARD.encode(packed);
    let mut out = String::with_capacity(PAGE.len() + SCRIPT.len() + model.len() + 1024);
    let mut rest = PAGE;
    for (mark, text) in [
        ("@TITLE@", &*title),
        ("@SETTINGS@", &settings),
        ("@MODEL@", &model),
        ("@SCRIPT@", SCRIPT),
    ] {
        let (before, after) = rest.split_once(mark).ok_or("the page has no such place")?;
        out.push_str(before);
        out.push_str(text);
        rest = after;
    }
    out.push_str(rest);
    Ok(out.into_bytes())
}

/// Four bytes for the light at each place, one for how far away: see `probes` in the script.
fn views(all: &[([f32; 3], Vec<[f32; 4]>)]) -> Value {
    if all.is_empty() {
        return Value::Null;
    }
    let mut bytes = Vec::new();
    for [r, g, b, far] in all.iter().flat_map(|v| &v.1) {
        let most = r.max(*g).max(*b).clamp(1e-6, 1e6);
        let power = most.log2().floor() as i32 + 1;
        let part = |v: &f32| (v * 256.0 / 2f32.powi(power)).clamp(0.0, 255.0) as u8;
        bytes.extend([part(r), part(g), part(b), (power + 128) as u8]);
        bytes.push(((far.max(1e-3) * 1000.0).log2() * 10.0).clamp(0.0, 255.0) as u8);
    }
    let at: Vec<[f32; 3]> = all.iter().map(|v| v.0).collect();
    json!({"at": at, "data": base64::engine::general_purpose::STANDARD.encode(bytes)})
}

/// What numbers are for, which says how exactly they must be kept.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Use {
    Plain,
    Position,
    Normal,
    Uv,
    Color,
    Weights,
    Index,
}

/// The JSON of a GLB and its data in planes of bytes, which shrink well.
fn pack(file: &[u8]) -> Result<Vec<u8>, String> {
    let (text, bin) = glb::read(file)?;
    let mut doc: Value = serde_json::from_slice(text).map_err(|e| e.to_string())?;
    let mut uses = vec![Use::Plain; doc["accessors"].as_array().map_or(0, Vec::len)];
    for prim in doc["meshes"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|m| m["primitives"].as_array().into_iter().flatten())
    {
        // Shapes that change are added up as they are.
        let changes = prim.get("targets").is_some();
        for (name, how) in [
            ("POSITION", Use::Position),
            ("NORMAL", Use::Normal),
            ("TEXCOORD_0", Use::Uv),
            ("COLOR_0", Use::Color),
            ("WEIGHTS_0", Use::Weights),
        ] {
            let at = prim["attributes"][name].as_u64();
            if let Some(u) = at.and_then(|i| uses.get_mut(i as usize)) {
                *u = if changes && how == Use::Normal {
                    Use::Plain
                } else {
                    how
                };
            }
        }
        if let Some(u) = prim["indices"]
            .as_u64()
            .and_then(|i| uses.get_mut(i as usize))
        {
            *u = Use::Index;
        }
    }
    let views = doc["bufferViews"].as_array().cloned().unwrap_or_default();
    let view = |i: &Value| -> Result<&[u8], String> {
        let v = i.as_u64().and_then(|i| views.get(i as usize));
        let v = v.ok_or("a part of the file is missing")?;
        let from = v["byteOffset"].as_u64().unwrap_or(0) as usize;
        let long = v["byteLength"].as_u64().unwrap_or(0) as usize;
        bin.get(from..from + long)
            .ok_or_else(|| "a part of the file is missing".into())
    };
    let mut out = Vec::with_capacity(bin.len());
    if let Some(all) = doc["accessors"].as_array_mut() {
        for (a, how) in all.iter_mut().zip(uses) {
            let width = match a["type"].as_str() {
                Some("SCALAR") => 1,
                Some("VEC2") => 2,
                Some("VEC3") => 3,
                Some("MAT4") => 16,
                _ => 4,
            };
            let count = a["count"].as_u64().unwrap_or(0) as usize;
            if let Some(map) = a.as_object_mut() {
                map.remove("byteOffset");
                let kind = map.get("componentType").and_then(Value::as_u64);
                if let Some(at) = map.remove("bufferView") {
                    let p = numbers(&mut out, view(&at)?, kind, width, count, how)?;
                    map.insert("pack".into(), p);
                }
                if let Some(Value::Object(some)) = map.get_mut("sparse") {
                    let n = some["count"].as_u64().unwrap_or(0) as usize;
                    for (name, width, how) in
                        [("indices", 1, Use::Index), ("values", width, Use::Plain)]
                    {
                        let part = &some[name];
                        let kind = part["componentType"].as_u64().or(kind);
                        let data = view(&part["bufferView"])?;
                        let p = numbers(&mut out, data, kind, width, n, how)?;
                        some.insert(name.into(), p);
                    }
                }
            }
        }
    }
    if let Some(images) = doc["images"].as_array_mut() {
        for i in images {
            let data = view(&i["bufferView"])?;
            i["pack"] = json!([out.len(), data.len()]);
            out.extend_from_slice(data);
        }
    }
    if let Some(map) = doc.as_object_mut() {
        map.remove("buffers");
        map.remove("bufferViews");
    }
    Ok(glb::write(doc.to_string().as_bytes(), &out))
}

/// Whole numbers, `width` for each of `count`, as differences from the one before.
struct Whole<'a> {
    values: &'a [i64],
    width: usize,
    bytes: usize,
}

impl Whole<'_> {
    /// One component after the other, and of each first all low bytes, then all higher ones.
    fn write(&self, out: &mut Vec<u8>) {
        let all = if self.bytes == 4 { 32 } else { self.bytes * 8 };
        for c in 0..self.width {
            let mut last = 0;
            let steps: Vec<u64> = self.values[c..]
                .iter()
                .step_by(self.width)
                .map(|v| {
                    // The shorter way round, the sign in the lowest bit.
                    let d = (v - last) << (64 - all) >> (64 - all);
                    last = *v;
                    (d << 1 ^ d >> 63) as u64
                })
                .collect();
            for b in 0..self.bytes {
                out.extend(steps.iter().map(|v| (v >> (8 * b)) as u8));
            }
        }
    }
}

fn numbers(
    out: &mut Vec<u8>,
    data: &[u8],
    kind: Option<u64>,
    width: usize,
    count: usize,
    how: Use,
) -> Result<Value, String> {
    let n = count * width;
    let size = match kind {
        Some(5121) => 1,
        Some(5123) => 2,
        Some(5125 | 5126) => 4,
        _ => return Err("numbers of a kind the page does not know".into()),
    };
    let data = data
        .get(..n * size)
        .ok_or("a part of the file is missing")?;
    let at = out.len();
    let done = |bytes: usize, kind: &str, more: Value| {
        let mut p = Map::new();
        p.insert("at".into(), json!(at));
        p.insert("bytes".into(), json!(bytes));
        p.insert("as".into(), json!(kind));
        if let Value::Object(more) = more {
            p.extend(more);
        }
        Ok(Value::Object(p))
    };
    if kind != Some(5126) {
        let one = |c: &[u8]| c.iter().rev().fold(0i64, |v, b| v << 8 | i64::from(*b));
        let values: Vec<i64> = data.chunks_exact(size).map(one).collect();
        let most = values.iter().copied().max().unwrap_or(0);
        let bytes = if most < 256 && how != Use::Index {
            1
        } else if most < 65536 {
            2
        } else {
            4
        };
        let whole = Whole {
            values: &values,
            width,
            bytes,
        };
        whole.write(out);
        return done(bytes, ["", "u8", "u16", "", "u32"][bytes], json!({}));
    }
    let floats: Vec<f32> = data
        .as_chunks::<4>()
        .0
        .iter()
        .map(|c| f32::from_le_bytes(*c))
        .collect();
    let mut whole = |bytes: usize, one: &dyn Fn(usize, f64) -> f64| {
        let values: Vec<i64> = floats
            .iter()
            .enumerate()
            .map(|(i, v)| one(i % width, f64::from(*v)).round() as i64)
            .collect();
        let whole = Whole {
            values: &values,
            width,
            bytes,
        };
        whole.write(out);
    };
    match how {
        Use::Normal => {
            whole(2, &|_, v| v * 2047.0);
            return done(2, "normal", json!({}));
        }
        Use::Weights => {
            whole(2, &|_, v| v * 1023.0);
            return done(2, "weight", json!({}));
        }
        Use::Color if floats.iter().all(|v| (0.0..=1.0).contains(v)) => {
            whole(2, &|_, v| v * 65535.0);
            return done(2, "u16n", json!({}));
        }
        Use::Position | Use::Uv => {
            let mut low = vec![f64::MAX; width];
            let mut wide = 0f64;
            for c in 0..width {
                let each = || floats[c..].iter().step_by(width).map(|v| f64::from(*v));
                low[c] = each().fold(f64::MAX, f64::min);
                wide = wide.max(each().fold(f64::MIN, f64::max) - low[c]);
            }
            // On one grid, so that what touches keeps touching: a thousandth of a millimetre for
            // walls and furniture, which have few points; for the many points of people and trees
            // 0.24 mm, or 0.015 mm for things up to 1 m. Pictures: 1/32768 of their width.
            let (bytes, step): (usize, f64) = match how {
                Use::Uv => (2, 1.0 / 32768.0),
                _ if count < 20_000 && wide < 15.0 => (3, 1.0 / 1_048_576.0),
                _ if count < 20_000 => (3, 1.0 / 65536.0),
                _ if wide < 1.0 => (2, 1.0 / 65536.0),
                _ => (2, 1.0 / 4096.0),
            };
            let most = f64::from(1u32 << (8 * bytes)) - 2.0;
            if count > 0 && wide.is_finite() && wide < most * step {
                for v in &mut low {
                    *v = (*v / step).floor() * step;
                }
                whole(bytes, &|c, v| (v - low[c]) / step);
                return done(bytes, "f32", json!({"low": low, "step": step}));
            }
        }
        _ => {}
    }
    // As they are, all first bytes, then all second ones.
    for c in 0..width {
        for b in 0..4 {
            out.extend(data[c * 4 + b..].iter().step_by(width * 4));
        }
    }
    done(4, "bits", json!({}))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What the viewer does with a part of the file.
    fn unpack(bin: &[u8], p: &Value, count: usize, width: usize) -> Vec<f64> {
        let at = p["at"].as_u64().unwrap() as usize;
        let bytes = p["bytes"].as_u64().unwrap() as usize;
        let kind = p["as"].as_str().unwrap();
        let mut out = vec![0f64; count * width];
        let step = p["step"].as_f64();
        for c in 0..width {
            let mut last = 0i64;
            for i in 0..count {
                let v = (0..bytes).fold(0u64, |v, b| {
                    v | u64::from(bin[at + (c * bytes + b) * count + i]) << (8 * b)
                });
                let to = &mut out[i * width + c];
                if kind == "bits" {
                    *to = f64::from(f32::from_bits(v as u32));
                    continue;
                }
                last += (v >> 1) as i64 ^ -((v & 1) as i64);
                last &= (1i64 << (8 * bytes)) - 1;
                *to = match kind {
                    "normal" => f64::from(last as u16 as i16) / 2047.0,
                    "weight" => last as f64 / 1023.0,
                    "u16n" => last as f64 / 65535.0,
                    "f32" => p["low"][c].as_f64().unwrap() + last as f64 * step.unwrap(),
                    _ => last as f64,
                };
            }
        }
        out
    }

    fn floats(v: &[f32]) -> Vec<u8> {
        v.iter().flat_map(|v| v.to_le_bytes()).collect()
    }

    #[test]
    fn numbers_come_back_as_exact_as_they_must() {
        let line: Vec<f32> = (0..300).map(|i| (i as f32 * 0.37).sin() * 0.9).collect();
        for (how, wide, within) in [
            (Use::Position, 1.0, 1e-6),
            (Use::Position, 7.0, 1e-6),
            (Use::Position, 12.0, 8e-6),
            (Use::Position, 200.0, 1e-5),
            (Use::Position, 5000.0, 1e-9),
            (Use::Normal, 1.0, 2.5e-4),
            (Use::Uv, 1.0, 1.6e-5),
            (Use::Uv, 9.0, 1e-9),
            (Use::Plain, 1.0, 1e-9),
        ] {
            let given: Vec<f32> = line.iter().map(|v| v * wide).collect();
            let mut out = vec![7];
            let p = numbers(&mut out, &floats(&given), Some(5126), 3, 100, how).unwrap();
            for (a, b) in given.iter().zip(unpack(&out, &p, 100, 3)) {
                assert!(
                    (f64::from(*a) - b).abs() < within,
                    "{how:?} {wide}: {a} {b}"
                );
            }
        }
        // Whole numbers, up and down over the whole range.
        let given = [0u32, 4_000_000_000, 5, 70_000, 69_999];
        let data: Vec<u8> = given.iter().flat_map(|v| v.to_le_bytes()).collect();
        let mut out = Vec::new();
        let p = numbers(&mut out, &data, Some(5125), 1, 5, Use::Index).unwrap();
        assert_eq!(unpack(&out, &p, 5, 1), given.map(f64::from));
        let given = [0u16, 65535, 1, 300];
        let data: Vec<u8> = given.iter().flat_map(|v| v.to_le_bytes()).collect();
        let mut out = Vec::new();
        let p = numbers(&mut out, &data, Some(5123), 1, 4, Use::Index).unwrap();
        assert_eq!(unpack(&out, &p, 4, 1), given.map(f64::from));
    }

    #[test]
    fn what_touches_keeps_touching() {
        // A wall of 2.7 m, and one that starts where it ends.
        let ends = |v: [f32; 6]| {
            let mut out = Vec::new();
            let p = numbers(&mut out, &floats(&v), Some(5126), 3, 2, Use::Position).unwrap();
            unpack(&out, &p, 2, 3)
        };
        let low = ends([0.13, 0.0, 0.7, 4.3, 2.7, 0.7]);
        let high = ends([1.01, 2.7, 0.7, 6.9, 5.1, 0.7]);
        assert_eq!((low[4], low[5]), (high[1], high[2]));
    }

    #[test]
    fn a_title_cannot_leave_its_place() {
        let doc = br#"{"asset":{"version":"2.0"}}"#;
        let looks = Page {
            title: "</title><script>alert(1)</script> & more".into(),
            camera: Some("</script><img src=x>".into()),
            ..Page::default()
        };
        let text = String::from_utf8(page(&glb::write(doc, &[]), &looks).unwrap()).unwrap();
        assert!(text.contains("&lt;/title>&lt;script>alert(1)&lt;/script> &amp; more"));
        assert!(!text.contains("<img"));
        assert_eq!(text.matches("</script>").count(), 3);
        assert!(!text.contains('@') || !text.contains("@MODEL@"));
        // Nothing is asked of a network.
        assert!(!text.contains("http://") && !text.contains("https://"));
    }

    #[test]
    fn a_damaged_file_is_an_error() {
        let doc = br#"{"accessors":[{"bufferView":3,"count":9,"componentType":5126,"type":"VEC3"}],"bufferViews":[]}"#;
        assert!(page(&glb::write(doc, &[]), &Page::default()).is_err());
        assert!(page(b"nothing", &Page::default()).is_err());
    }
}
