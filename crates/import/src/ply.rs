//! PLY, the format of 3D scans: text or binary, with colours and texture places if it has them.

use crate::{check_solid, from_srgb, Imported, Welder};
use engine3d_geometry::Mesh;
use glam::{DMat4, DVec3};

#[derive(Clone, Copy, PartialEq)]
enum Num {
    I8,
    U8,
    I16,
    U16,
    I32,
    U32,
    F32,
    F64,
}

impl Num {
    fn parse(s: &str) -> Option<Num> {
        Some(match s {
            "char" | "int8" => Num::I8,
            "uchar" | "uint8" => Num::U8,
            "short" | "int16" => Num::I16,
            "ushort" | "uint16" => Num::U16,
            "int" | "int32" => Num::I32,
            "uint" | "uint32" => Num::U32,
            "float" | "float32" => Num::F32,
            "double" | "float64" => Num::F64,
            _ => return None,
        })
    }

    fn size(self) -> usize {
        match self {
            Num::I8 | Num::U8 => 1,
            Num::I16 | Num::U16 => 2,
            Num::I32 | Num::U32 | Num::F32 => 4,
            Num::F64 => 8,
        }
    }

    /// What stands for 1 in a colour.
    fn full(self) -> f64 {
        match self {
            Num::F32 | Num::F64 => 1.0,
            Num::U16 | Num::I16 => 65535.0,
            _ => 255.0,
        }
    }
}

struct Property {
    name: String,
    /// The type of its length, for a list.
    list: Option<Num>,
    of: Num,
}

struct Element {
    name: String,
    count: usize,
    properties: Vec<Property>,
}

enum Order {
    Text,
    Little,
    Big,
}

/// The numbers after the header, one after another.
struct Body<'a> {
    bytes: &'a [u8],
    at: usize,
    order: Order,
}

impl Body<'_> {
    fn next(&mut self, of: Num) -> Result<f64, String> {
        const SHORT: &str = "the file ends too early";
        if let Order::Text = self.order {
            let rest = &self.bytes[self.at..];
            let from = rest.iter().position(|b| !b.is_ascii_whitespace());
            let rest = &rest[from.ok_or(SHORT)?..];
            let len = rest.iter().position(|b| b.is_ascii_whitespace());
            let word = &rest[..len.unwrap_or(rest.len())];
            self.at = self.bytes.len() - rest.len() + word.len();
            let word = std::str::from_utf8(word).map_err(|_| "text that is no number")?;
            return word
                .parse()
                .map_err(|_| format!("{:?} is no number", &word[..word.len().min(20)]));
        }
        let own = self.bytes.get(self.at..self.at + of.size()).ok_or(SHORT)?;
        self.at += of.size();
        let mut b = [0u8; 8];
        b[..own.len()].copy_from_slice(own);
        if let Order::Big = self.order {
            b[..own.len()].reverse();
        }
        let whole = u64::from_le_bytes(b);
        Ok(match of {
            Num::I8 => f64::from(whole as u8 as i8),
            Num::I16 => f64::from(whole as u16 as i16),
            Num::I32 => f64::from(whole as u32 as i32),
            Num::U8 | Num::U16 | Num::U32 => whole as f64,
            Num::F32 => f64::from(f32::from_bits(whole as u32)),
            Num::F64 => f64::from_bits(whole),
        })
    }

    fn length(&mut self, of: Num) -> Result<usize, String> {
        let n = self.next(of)?;
        // Each entry takes a byte at least.
        if n < 0.0 || n.fract() != 0.0 || n > (self.bytes.len() - self.at) as f64 {
            return Err(format!("a list with a length of {n}"));
        }
        Ok(n as usize)
    }
}

fn header(bytes: &[u8]) -> Result<(Order, Vec<Element>, usize), String> {
    let mut at = 0;
    let mut order = None;
    let mut all: Vec<Element> = Vec::new();
    for n in 0.. {
        let rest = &bytes[at..];
        let end = rest
            .iter()
            .take(4096)
            .position(|b| *b == b'\n')
            .ok_or("no end of the header")?;
        at += end + 1;
        let line = String::from_utf8_lossy(&rest[..end]);
        let words: Vec<&str> = line.split_whitespace().collect();
        let bad = || format!("line {} of the header: {:?}", n + 1, line.trim());
        match words[..] {
            ["ply"] if n == 0 => {}
            _ if n == 0 => return Err("not a PLY file (it does not begin with 'ply')".into()),
            ["format", kind, _] => {
                order = Some(match kind {
                    "ascii" => Order::Text,
                    "binary_little_endian" => Order::Little,
                    "binary_big_endian" => Order::Big,
                    _ => return Err(bad()),
                });
            }
            ["element", name, count] => all.push(Element {
                name: name.to_owned(),
                count: count.parse().map_err(|_| bad())?,
                properties: Vec::new(),
            }),
            ["property", ref kind @ .., name] => {
                let (list, of) = match kind {
                    [of] => (None, Num::parse(of)),
                    ["list", n, of] => (Some(Num::parse(n).ok_or_else(bad)?), Num::parse(of)),
                    _ => return Err(bad()),
                };
                all.last_mut().ok_or_else(bad)?.properties.push(Property {
                    name: name.to_ascii_lowercase(),
                    list,
                    of: of.ok_or_else(bad)?,
                });
            }
            ["end_header"] => break,
            [] | ["comment" | "obj_info", ..] => {}
            _ => return Err(bad()),
        }
    }
    Ok((order.ok_or("no format in the header")?, all, at))
}

/// Parse PLY bytes, transforming positions by `m`.
pub fn parse(bytes: &[u8], m: &DMat4) -> Result<Imported, String> {
    let (order, elements, at) = header(bytes)?;
    let mut body = Body { bytes, at, order };
    let mut points: Vec<[f64; 3]> = Vec::new();
    let mut shades: Vec<[f32; 3]> = Vec::new();
    let mut places: Vec<[f32; 2]> = Vec::new();
    let mut polygons: Vec<(Vec<u32>, Vec<f32>)> = Vec::new();
    for e in &elements {
        // Something is stored for each, or a small file could ask for endless work.
        if e.count > bytes.len() || (e.properties.is_empty() && e.count > 0) {
            return Err(format!("{} times '{}' in so small a file", e.count, e.name));
        }
        let find = |names: &[&str]| {
            let of = |n: &&str| e.properties.iter().position(|p| p.name == **n);
            names.iter().find_map(of)
        };
        let vertex = e.name == "vertex";
        let face = e.name == "face";
        let axes = ["x", "y", "z"].map(|n| find(&[n]));
        let rgb = [
            find(&["red", "r", "diffuse_red"]),
            find(&["green", "g", "diffuse_green"]),
            find(&["blue", "b", "diffuse_blue"]),
        ];
        let uv = [
            find(&["s", "u", "texture_u", "texture_s"]),
            find(&["t", "v", "texture_v", "texture_t"]),
        ];
        let corners = find(&["vertex_indices", "vertex_index"]);
        let laid = find(&["texcoord"]);
        if vertex && axes.contains(&None) {
            return Err("its points have no x, y and z".into());
        }
        let mut row = vec![0.0; e.properties.len()];
        for i in 0..e.count {
            let (mut indices, mut uvs) = (Vec::new(), Vec::new());
            for (k, p) in e.properties.iter().enumerate() {
                let Some(length) = p.list else {
                    row[k] = body.next(p.of)?;
                    continue;
                };
                for _ in 0..body.length(length)? {
                    let v = body.next(p.of)?;
                    if face && corners == Some(k) {
                        // Below 0 is not a point of the file either.
                        indices.push(if v < 0.0 { u32::MAX } else { v as u32 });
                    } else if face && laid == Some(k) {
                        uvs.push(v as f32);
                    }
                }
            }
            if vertex {
                let at = axes.map(|a| row[a.unwrap_or(0)]);
                if at.iter().any(|v| !v.is_finite()) {
                    return Err(format!("point {i} has a coordinate that is no number"));
                }
                points.push(m.transform_point3(DVec3::from_array(at)).to_array());
                if let [Some(r), Some(g), Some(b)] = rgb {
                    shades.push([r, g, b].map(|k| {
                        let (full, v) = (e.properties[k].of.full(), row[k]);
                        if full == 1.0 {
                            v.clamp(0.0, 1.0) as f32
                        } else {
                            from_srgb((v / full * 255.0).round() as u8)
                        }
                    }));
                }
                if let [Some(u), Some(v)] = uv {
                    places.push([row[u] as f32, 1.0 - row[v] as f32]);
                }
            } else if face {
                polygons.push((indices, uvs));
            }
        }
    }
    if points.is_empty() {
        return Err("it has no points".into());
    }
    if polygons.is_empty() {
        return Err(format!(
            "it is a cloud of {} points with no faces between them; turn it into a surface in \
             the scanner's own program first",
            points.len()
        ));
    }

    let flip = m.determinant() < 0.0;
    let mut weld = Welder::default();
    let mut faces = Vec::with_capacity(polygons.len());
    let mut bad = 0;
    for (indices, uvs) in polygons {
        let own = uvs.len() == indices.len() * 2;
        let corners: Option<Vec<_>> = (indices.iter().enumerate())
            .map(|(k, i)| {
                let uv = if own {
                    [uvs[k * 2], 1.0 - uvs[k * 2 + 1]]
                } else {
                    places.get(*i as usize).copied().unwrap_or_default()
                };
                let uv = uv.map(|v| if v.is_finite() { v } else { 0.0 });
                Some((*points.get(*i as usize)?, uv))
            })
            .collect();
        let mut corners =
            corners.ok_or("a face with a point that is not in the file".to_owned())?;
        if flip {
            corners.reverse();
        }
        if !weld.face(&mut faces, &corners, None) {
            bad += 1;
        }
    }
    let mut colors = Vec::new();
    if !shades.is_empty() {
        colors = vec![[1.0; 3]; weld.positions.len()];
        for (at, c) in points.iter().zip(shades) {
            // Points that no face uses are left out.
            if let Some(i) = weld.find(*at) {
                colors[i as usize] = c;
            }
        }
    }
    let mut warnings = Vec::new();
    if bad > 0 {
        warnings.push(format!("{bad} degenerate faces dropped"));
    }
    let mut mesh = Mesh {
        positions: weld.positions,
        faces,
        colors,
        smooth_deg: None,
    };
    check_solid(&mut mesh, &mut warnings);
    Ok(Imported { mesh, warnings })
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEAD: &str = "element vertex 4\nproperty float x\nproperty float y\nproperty float z\nproperty uchar red\nproperty uchar green\nproperty uchar blue\nelement face 4\nproperty list uchar int vertex_indices\nend_header\n";
    const AT: [[f32; 3]; 4] = [[0., 0., 0.], [1., 0., 0.], [0., 1., 0.], [0., 0., 1.]];
    const FACES: [[i32; 3]; 4] = [[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]];

    #[test]
    fn text_and_both_byte_orders_are_one_and_the_same() {
        let mut text = format!("ply\nformat ascii 1.0\ncomment made by hand\n{HEAD}");
        let mut little = format!("ply\nformat binary_little_endian 1.0\n{HEAD}").into_bytes();
        let mut big = format!("ply\r\nformat binary_big_endian 1.0\r\n{HEAD}").into_bytes();
        for (i, p) in AT.iter().enumerate() {
            let c = [255u8, i as u8 * 60, 0];
            text += &format!("{} {} {} {} {} {}\n", p[0], p[1], p[2], c[0], c[1], c[2]);
            p.iter().for_each(|v| little.extend(v.to_le_bytes()));
            p.iter().for_each(|v| big.extend(v.to_be_bytes()));
            little.extend(c);
            big.extend(c);
        }
        for f in FACES {
            text += &format!("3 {} {} {}\n", f[0], f[1], f[2]);
            little.push(3);
            big.push(3);
            f.iter().for_each(|v| little.extend(v.to_le_bytes()));
            f.iter().for_each(|v| big.extend(v.to_be_bytes()));
        }
        let read = |b: &[u8]| parse(b, &DMat4::from_scale(DVec3::splat(2.0))).unwrap();
        let one = read(text.as_bytes());
        assert!(one.warnings.is_empty(), "{:?}", one.warnings);
        assert!((one.mesh.volume() - 8.0 / 6.0).abs() < 1e-9);
        assert_eq!(one.mesh.colors[0], [1.0, 0.0, 0.0]);
        for other in [read(&little), read(&big)] {
            assert_eq!(one.mesh.positions, other.mesh.positions);
            assert_eq!(one.mesh.colors, other.mesh.colors);
        }
        // Cut short anywhere, it is refused and nothing worse.
        for k in 0..little.len() {
            assert!(parse(&little[..k], &DMat4::IDENTITY).is_err(), "{k}");
        }
    }

    #[test]
    fn a_cloud_and_tall_claims_are_refused() {
        let cloud = "ply\nformat ascii 1.0\nelement vertex 1\nproperty float x\nproperty float y\nproperty float z\nend_header\n1 2 3\n";
        let e = parse(cloud.as_bytes(), &DMat4::IDENTITY).unwrap_err();
        assert!(e.contains("cloud of 1 points"), "{e}");
        let tall = cloud.replace("vertex 1", "vertex 4000000000");
        assert!(parse(tall.as_bytes(), &DMat4::IDENTITY).is_err());
    }
}
