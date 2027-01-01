//! Pictures for film programs (`passes: ["exr"]`): OpenEXR files with the light as it is, before
//! tone mapping, and in the same file what it fell on, how far that is, and masks of every
//! object, thing and material (Cryptomatte).
//!
//! The format is as the OpenEXR documentation describes it: one part, lines in blocks of 16,
//! zlib after a predictor. Cryptomatte follows its public specification, version 1.2.

use std::collections::BTreeMap;

use engine3d_scene::Scene;
use glam::Vec3;

use crate::par;
use crate::shine::paths::{self, Picture};

/// What one part of a drawn node is called: the node, the whole thing it belongs to, the material.
pub type Names = [String; 3];

/// Of each that is drawn, in the order of the object numbers. First the floor.
pub fn names(scene: &Scene, draw_ids: &[String]) -> Vec<Names> {
    let name = |id: &String| {
        let node = id.split('\n').next().unwrap_or(id);
        let mut thing = node;
        let mut at = Some(node);
        while let Some(n) = at.and_then(|id| scene.nodes.get_key_value(id)) {
            if n.1.one {
                thing = n.0;
            }
            at = n.1.parent.as_deref();
        }
        let material = scene.nodes.get(id).and_then(|n| n.material.clone());
        [
            node.to_owned(),
            thing.to_owned(),
            material.unwrap_or_default(),
        ]
    };
    let floor = [(); 3].map(|_| "ground".to_owned());
    std::iter::once(floor)
        .chain(draw_ids.iter().map(name))
        .collect()
}

enum Data {
    /// 16 bits each: enough for light and directions.
    Half(Vec<f32>),
    /// 32 bits each: for distances, and for masks, whose numbers are names.
    Full(Vec<f32>),
}

/// A picture of several layers, as a file.
#[derive(Default)]
struct File {
    size: [usize; 2],
    /// By name, as the format wants them.
    channels: BTreeMap<String, Data>,
    words: BTreeMap<String, String>,
}

/// The picture without its noise, with the smoke before it. `depth`: metres in front
/// of the camera, 0 where nothing is.
pub fn light(
    picture: &Picture,
    clean: &[Option<Vec3>],
    smoke: Option<&crate::volume::Seen>,
    depth: &[f32],
) -> Vec<Vec3> {
    let [w, h] = picture.size;
    par::map(clean.len(), |i| {
        // Where nothing was met the sky has no noise.
        let c = clean[i].unwrap_or_else(|| {
            let k = picture.pixels[i].known();
            (k.light[0] + k.light[1]) * 0.5
        });
        let Some(s) = smoke else { return c };
        let part = |k: usize, n: usize| (k as f32 + 0.5) / n as f32;
        let s = s.at(part(i % w, w), part(i / w, h), depth[i]);
        c * s[3] + Vec3::from_slice(&s)
    })
}

/// Distance where nothing is, as other renderers write it.
const NOTHING: f32 = 1e10;

/// The file of one view. `light`: the picture without its noise, smoke before it included.
/// `back`: how far the camera stands behind its place.
pub fn file(
    picture: &Picture,
    light: &[Vec3],
    back: f64,
    names: &[Names],
    (open, ev100): (bool, f64),
) -> Vec<u8> {
    let mut f = File {
        size: picture.size,
        ..File::default()
    };
    let n = picture.pixels.len();
    let known = par::map(n, |i| picture.pixels[i].known());
    let mut three = |name: &str, ends: [&str; 3], of: &(dyn Fn(usize) -> Vec3 + Sync)| {
        let all: Vec<Vec3> = par::map(n, of);
        for (c, end) in ends.iter().enumerate() {
            let one = all.iter().map(|v| v[c]).collect();
            f.channels.insert(format!("{name}{end}"), Data::Half(one));
        }
    };
    let rgb = ["R", "G", "B"];
    three("", rgb, &|i| light[i]);
    three("noisy.", rgb, &|i| {
        (known[i].light[0] + known[i].light[1]) * 0.5
    });
    // Paths that met nothing count as white there.
    three("albedo.", rgb, &|i| {
        (known[i].albedo - (1.0 - picture.pixels[i].cover())).max(Vec3::ZERO)
    });
    three("normal.", ["X", "Y", "Z"], &|i| known[i].normal);
    let alpha = |i: usize| {
        if open {
            picture.pixels[i].cover()
        } else {
            1.0
        }
    };
    f.channels
        .insert("A".to_owned(), Data::Half((0..n).map(alpha).collect()));
    // Of what fills most of a pixel: a mean with what is behind it would be somewhere between.
    let places: Vec<Option<Vec3>> = par::map(n, |i| {
        let most = picture.pixels[i].seen().0.iter().max_by_key(|s| s.count)?;
        Some(most.at / most.count as f32)
    });
    let far = |p: &Option<Vec3>| {
        p.map_or(NOTHING, |p| {
            let d = (p.as_dvec3() - picture.eye).dot(picture.ahead) - back;
            d.max(1e-3) as f32
        })
    };
    f.channels.insert(
        "depth.Z".to_owned(),
        Data::Full(places.iter().map(far).collect()),
    );
    for (c, end) in ["X", "Y", "Z"].iter().enumerate() {
        let one = places.iter().map(|p| p.map_or(0.0, |p| p[c])).collect();
        f.channels
            .insert(format!("position.{end}"), Data::Full(one));
    }
    for (k, kind) in ["CryptoObject", "CryptoAsset", "CryptoMaterial"]
        .into_iter()
        .enumerate()
    {
        masks(&mut f, picture, kind, names, k);
    }
    f.words.insert("software".to_owned(), "engine3d".to_owned());
    f.words.insert(
        "comments".to_owned(),
        format!("linear light, Rec. 709 primaries, 1 = white at EV100 {ev100:.2}"),
    );
    f.write()
}

/// Six names a pixel: two layers of masks less than Blender's usual six of three.
const RANKS: usize = 6;

/// How much of each pixel each name covers, as Cryptomatte: pairs of a name (as a number) and its
/// share, the largest first.
fn masks(f: &mut File, picture: &Picture, kind: &str, names: &[Names], k: usize) {
    let ids: Vec<Option<(u32, f32)>> = names
        .iter()
        .map(|n| (!n[k].is_empty()).then(|| number(&n[k])))
        .collect();
    let rows: Vec<[(f32, f32); RANKS]> = par::map(picture.pixels.len(), |i| {
        let (seen, all) = picture.pixels[i].seen();
        let mut shares: Vec<(u32, f32, u32)> = Vec::new();
        for paths::Seen { object, count, .. } in seen {
            let Some((hash, id)) = ids.get(*object as usize).copied().flatten() else {
                continue;
            };
            match shares.iter_mut().find(|s| s.0 == hash) {
                Some(s) => s.2 += count,
                None => shares.push((hash, id, *count)),
            }
        }
        shares.sort_by(|a, b| b.2.cmp(&a.2).then(a.0.cmp(&b.0)));
        let mut out = [(0.0, 0.0); RANKS];
        for (o, s) in out.iter_mut().zip(&shares) {
            *o = (s.1, s.2 as f32 / all.max(1) as f32);
        }
        out
    });
    for rank in 0..RANKS {
        let layer = format!("{kind}{:02}", rank / 2);
        let ends = if rank % 2 == 0 {
            ["R", "G"]
        } else {
            ["B", "A"]
        };
        let ids = rows.iter().map(|r| r[rank].0).collect();
        let shares = rows.iter().map(|r| r[rank].1).collect();
        f.channels
            .insert(format!("{layer}.{}", ends[0]), Data::Full(ids));
        f.channels
            .insert(format!("{layer}.{}", ends[1]), Data::Full(shares));
    }
    let list: BTreeMap<&str, String> = (names.iter().zip(&ids))
        .filter_map(|(n, id)| Some((n[k].as_str(), format!("{:08x}", (*id)?.0))))
        .collect();
    let list: Vec<String> = list
        .iter()
        .map(|(n, h)| format!("{}:\"{h}\"", quoted(n)))
        .collect();
    let key = format!("{:08x}", murmur(kind.as_bytes()));
    for (what, is) in [
        ("name", kind.to_owned()),
        ("hash", "MurmurHash3_32".to_owned()),
        ("conversion", "uint32_to_float32".to_owned()),
        ("manifest", format!("{{{}}}", list.join(","))),
    ] {
        f.words
            .insert(format!("cryptomatte/{}/{what}", &key[..7]), is);
    }
}

/// As a JSON string.
fn quoted(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' | '\\' => out.extend(['\\', c]),
            c if c < ' ' => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out + "\""
}

/// A name as a number, and that as a float that is one: neither endless, nor too small to keep.
fn number(name: &str) -> (u32, f32) {
    let h = murmur(name.as_bytes());
    let exponent = h >> 23 & 255;
    let h = if exponent == 0 || exponent == 255 {
        h ^ 1 << 23
    } else {
        h
    };
    (h, f32::from_bits(h))
}

/// MurmurHash3, x86, 32 bits, seed 0 (public domain, Austin Appleby).
fn murmur(data: &[u8]) -> u32 {
    let mix = |k: u32| {
        k.wrapping_mul(0xcc9e_2d51)
            .rotate_left(15)
            .wrapping_mul(0x1b87_3593)
    };
    let mut h = 0u32;
    let words = data.chunks_exact(4);
    let rest = words.remainder();
    for w in words {
        h ^= mix(u32::from_le_bytes([w[0], w[1], w[2], w[3]]));
        h = h.rotate_left(13).wrapping_mul(5).wrapping_add(0xe654_6b64);
    }
    if !rest.is_empty() {
        h ^= mix(rest.iter().rev().fold(0, |k, b| k << 8 | u32::from(*b)));
    }
    h ^= data.len() as u32;
    h ^= h >> 16;
    h = h.wrapping_mul(0x85eb_ca6b);
    h ^= h >> 13;
    h = h.wrapping_mul(0xc2b2_ae35);
    h ^ h >> 16
}

/// The nearest number of 16 bits; what is too large becomes the largest.
fn half(v: f32) -> u16 {
    let bits = v.to_bits();
    let sign = (bits >> 16 & 0x8000) as u16;
    if v.is_nan() {
        return 0;
    }
    let a = v.abs();
    if a >= 65504.0 {
        return sign | 0x7bff;
    }
    if a < 6.103_515_6e-5 {
        // In steps of 2^-24.
        return sign | (a * 16_777_216.0).round_ties_even() as u16;
    }
    let b = a.to_bits();
    // Exponent and fraction side by side, so that rounding up carries over.
    let (kept, cut) = ((b >> 13) - (112 << 10), b & 0x1fff);
    let up = cut > 0x1000 || (cut == 0x1000 && kept & 1 == 1);
    sign | (kept + u32::from(up)) as u16
}

impl File {
    fn write(&self) -> Vec<u8> {
        let [w, h] = self.size;
        let mut out = vec![0x76, 0x2f, 0x31, 0x01];
        // Version 2; names may be longer than 31 letters.
        out.extend(0x402u32.to_le_bytes());
        let mut say = |name: &str, kind: &str, value: &[u8]| {
            for s in [name, kind] {
                out.extend(s.as_bytes());
                out.push(0);
            }
            out.extend((value.len() as i32).to_le_bytes());
            out.extend(value);
        };
        let mut list = Vec::new();
        for (name, data) in &self.channels {
            list.extend(name.as_bytes());
            list.push(0);
            let kind = match data {
                Data::Half(_) => 1i32,
                Data::Full(_) => 2,
            };
            list.extend([kind, 0, 1, 1].iter().flat_map(|n| n.to_le_bytes()));
        }
        list.push(0);
        let window: Vec<u8> = [0, 0, w as i32 - 1, h as i32 - 1]
            .iter()
            .flat_map(|n| n.to_le_bytes())
            .collect();
        say("channels", "chlist", &list);
        // ZIP, 16 lines at a time.
        say("compression", "compression", &[3]);
        say("dataWindow", "box2i", &window);
        say("displayWindow", "box2i", &window);
        say("lineOrder", "lineOrder", &[0]);
        say("pixelAspectRatio", "float", &1f32.to_le_bytes());
        say("screenWindowCenter", "v2f", &[0; 8]);
        say("screenWindowWidth", "float", &1f32.to_le_bytes());
        let primaries: Vec<u8> = [0.64f32, 0.33, 0.3, 0.6, 0.15, 0.06, 0.3127, 0.329]
            .iter()
            .flat_map(|n| n.to_le_bytes())
            .collect();
        say("chromaticities", "chromaticities", &primaries);
        for (name, value) in &self.words {
            say(name, "string", value.as_bytes());
        }
        out.push(0);
        let blocks = par::map(h.div_ceil(BLOCK), |b| {
            self.block(b * BLOCK..((b + 1) * BLOCK).min(h))
        });
        let mut at = out.len() as u64 + blocks.len() as u64 * 8;
        for b in &blocks {
            out.extend(at.to_le_bytes());
            at += b.len() as u64;
        }
        out.extend(blocks.into_iter().flatten());
        out
    }

    /// Some lines: where they begin, how long they are, and all channels of each.
    fn block(&self, lines: std::ops::Range<usize>) -> Vec<u8> {
        let w = self.size[0];
        let mut raw = Vec::new();
        for y in lines.clone() {
            let row = y * w..(y + 1) * w;
            for data in self.channels.values() {
                match data {
                    Data::Half(v) => {
                        raw.extend(v[row.clone()].iter().flat_map(|v| half(*v).to_le_bytes()));
                    }
                    Data::Full(v) => {
                        raw.extend(v[row.clone()].iter().flat_map(|v| v.to_le_bytes()))
                    }
                }
            }
        }
        // First bytes of all numbers together, then the second; of each only how it differs from
        // the one before.
        let evens = raw.iter().step_by(2);
        let odds = raw.iter().skip(1).step_by(2);
        let apart: Vec<u8> = evens.chain(odds).copied().collect();
        let steps: Vec<u8> = (0..apart.len())
            .map(|i| match i {
                0 => apart[0],
                _ => apart[i].wrapping_sub(apart[i - 1]).wrapping_add(128),
            })
            .collect();
        let packed = miniz_oxide::deflate::compress_to_vec_zlib(&steps, 4);
        let body = if packed.len() < raw.len() {
            packed
        } else {
            raw
        };
        let mut out = (lines.start as i32).to_le_bytes().to_vec();
        out.extend((body.len() as i32).to_le_bytes());
        out.extend(body);
        out
    }
}

/// Lines packed together.
const BLOCK: usize = 16;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_become_the_numbers_all_programs_give_them() {
        // From the specification's own list of names.
        assert_eq!(murmur(b"hello"), 0x248b_fa47);
        assert_eq!(murmur(b""), 0);
        assert_eq!(
            murmur(b"The quick brown fox jumps over the lazy dog"),
            0x2e4f_f723
        );
        for name in ["crate", "mia", "a", "bench_iron", "ground"] {
            assert!(number(name).1.is_normal());
        }
        assert_eq!(quoted("a\"b\\c\n"), "\"a\\\"b\\\\c\\u000a\"");
    }

    #[test]
    fn halves_are_the_nearest_ones() {
        for (v, bits) in [
            (0.0, 0),
            (1.0, 0x3c00),
            (-2.0, 0xc000),
            (65504.0, 0x7bff),
            (1e9, 0x7bff),
            (5.960_464_5e-8, 1),
            (6.103_515_6e-5, 0x400),
            (0.333_251_95, 0x3555),
            (1.000_488_3, 0x3c00), // half way: to the even one
            (1.999_9, 0x4000),
        ] {
            assert_eq!(half(v), bits, "{v}");
        }
    }
}
