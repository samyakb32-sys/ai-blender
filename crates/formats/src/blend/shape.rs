//! Meshes: points, edges, faces, what lies on them, how they bend and change shape.

use super::file::Rec;
use super::{place, Curve, Writer};
use engine3d_geometry::{Face, Mesh};
use engine3d_import::document::GPath;
use engine3d_protocol::ErrorInfo;
use std::collections::HashMap;

/// Most numbers in the moving shapes of one file.
const MOST_MOVED: usize = 60_000_000;

/// What tells one mesh of the file from another.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Key {
    pub mesh: usize,
    pub skin: Option<usize>,
    /// The node, where how much each shape is on is its own affair.
    pub node: Option<usize>,
}

/// A layer of numbers, one for each point, edge, corner or face.
struct Layer {
    kind: i64,
    name: &'static str,
    /// Bytes of each.
    long: i64,
    at: u64,
}

/// What a mesh is made of there.
#[derive(Default)]
struct Body {
    edges: Vec<[u32; 2]>,
    sharp: Vec<u8>,
    corners: Vec<u32>,
    corner_edges: Vec<u32>,
    /// Where the corners of each face begin, and where the last ends.
    starts: Vec<u32>,
    flat: Vec<u8>,
    /// Which of the mesh's own faces each was.
    from: Vec<usize>,
}

fn whole(f: &Face) -> bool {
    let n = f.indices.len();
    n >= 3 && (0..n).all(|k| !f.indices[..k].contains(&f.indices[k]))
}

/// Edges, and which of them part surfaces that are not smooth into one another.
fn body(mesh: &Mesh, normals: &[[f32; 3]]) -> Body {
    let mut b = Body::default();
    let mut known: HashMap<[u32; 2], (u32, [[f32; 3]; 2])> = HashMap::new();
    let mut first = 0;
    let near = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2] > 0.999;
    b.starts.push(0);
    for (k, f) in mesh.faces.iter().enumerate() {
        let n = f.indices.len();
        if !whole(f) {
            first += if n >= 3 { n } else { 0 };
            continue;
        }
        for i in 0..n {
            let j = (i + 1) % n;
            let (p, q) = (f.indices[i], f.indices[j]);
            let at = |k: usize| normals.get(first + k).copied().unwrap_or([0.0; 3]);
            let (ends, own) = if p < q {
                ([p, q], [at(i), at(j)])
            } else {
                ([q, p], [at(j), at(i)])
            };
            let next = b.edges.len() as u32;
            let (e, other) = *known.entry(ends).or_insert((next, own));
            if e == next {
                b.edges.push(ends);
                b.sharp.push(0);
            } else if !near(own[0], other[0]) || !near(own[1], other[1]) {
                b.sharp[e as usize] = 1;
            }
            b.corners.push(p);
            b.corner_edges.push(e);
        }
        b.starts.push(b.corners.len() as u32);
        b.from.push(k);
        first += n;
    }
    // Sharp all round is flat.
    for w in b.starts.windows(2) {
        let all = &b.corner_edges[w[0] as usize..w[1] as usize];
        b.flat
            .push(u8::from(all.iter().all(|e| b.sharp[*e as usize] == 1)));
    }
    b
}

fn bytes<const N: usize>(all: impl Iterator<Item = [f32; N]>) -> Vec<u8> {
    all.flatten().flat_map(f32::to_le_bytes).collect()
}
fn points<'a>(all: impl Iterator<Item = [f64; 3]> + 'a) -> Vec<u8> {
    bytes(all.map(|p| place(p).to_array().map(|v| v as f32)))
}
fn ints<'a>(all: impl IntoIterator<Item = &'a u32>) -> Vec<u8> {
    all.into_iter().flat_map(|v| v.to_le_bytes()).collect()
}

impl Writer<'_> {
    /// Writes a mesh; `names` are the bones of its joints. Returns where it is and how many
    /// materials it has.
    pub fn mesh(
        &mut self,
        key: &Key,
        names: &[String],
        on: Option<&[f64]>,
    ) -> Result<(u64, usize), ErrorInfo> {
        let g = self.g;
        let part = &g.parts[key.mesh];
        let mesh = &*part.mesh;
        let painted = !mesh.colors.is_empty();
        let own = part.material.is_some() || painted || !part.others.is_empty();
        let mut looks = Vec::new();
        if own {
            looks.push(self.look(part.material, painted)?);
            for (m, _) in &part.others {
                looks.push(self.look(Some(*m), painted)?);
            }
        }
        let name = self.name("ME", &part.id);
        let at = self.out.place();
        let b = body(mesh, &part.normals);

        let mut on_points = Vec::new();
        let mut groups = Vec::new();
        if let (Some(skin), false) = (part.skin, names.is_empty()) {
            let list = names
                .iter()
                .map(|n| Rec::new("bDeformGroup").s("name", n))
                .collect();
            groups = self.out.list(list);
            let all: Vec<Rec> = (skin.joint_indices.iter().zip(&*skin.weights))
                .map(|(four, by)| {
                    let set: Vec<Rec> = (0..4)
                        .filter(|k| by[*k] > 0.0)
                        .map(|k| {
                            Rec::new("MDeformWeight")
                                .i("def_nr", &[i64::from(four[k])])
                                .f("weight", &[f64::from(by[k])])
                        })
                        .collect();
                    let at = self.out.place();
                    self.out.many(at, &set);
                    Rec::new("MDeformVert")
                        .p("dw", if set.is_empty() { 0 } else { at })
                        .i("totweight", &[set.len() as i64])
                })
                .collect();
            let at = self.out.place();
            self.out.many(at, &all);
            on_points.push(Layer {
                kind: 2,
                name: "",
                long: 16,
                at,
            });
        }
        let raw = points(mesh.positions.iter().copied());
        let raw = self.out.raw(&raw);
        on_points.push(Layer {
            kind: 48,
            name: "position",
            long: 12,
            at: raw,
        });
        let mut shown = [0; 2];
        if painted {
            let raw = bytes(mesh.colors.iter().map(|c| [c[0], c[1], c[2], 1.0]));
            let raw = self.out.raw(&raw);
            on_points.push(Layer {
                kind: 47,
                name: "Color",
                long: 16,
                at: raw,
            });
            shown = [0, 1].map(|_| self.out.raw(b"Color\0"));
        }
        let mut on_edges = Vec::new();
        let raw = self.out.raw(&ints(b.edges.iter().flatten()));
        on_edges.push(Layer {
            kind: 46,
            name: ".edge_verts",
            long: 8,
            at: raw,
        });
        if b.sharp.contains(&1) {
            let raw = self.out.raw(&b.sharp);
            on_edges.push(Layer {
                kind: 50,
                name: "sharp_edge",
                long: 1,
                at: raw,
            });
        }
        let mut on_corners = Vec::new();
        for (name, all) in [
            (".corner_vert", &b.corners),
            (".corner_edge", &b.corner_edges),
        ] {
            let at = self.out.raw(&ints(all));
            on_corners.push(Layer {
                kind: 11,
                name,
                long: 4,
                at,
            });
        }
        if mesh.faces.iter().any(|f| !f.uvs.is_empty()) {
            let all = b.from.iter().flat_map(|f| {
                let f = &mesh.faces[*f];
                let one = |k: usize| f.uvs.get(k).copied().unwrap_or([0.0; 2]);
                (0..f.indices.len()).map(move |k| [one(k)[0], 1.0 - one(k)[1]])
            });
            let at = self.out.raw(&bytes(all));
            on_corners.push(Layer {
                kind: 49,
                name: "UVMap",
                long: 8,
                at,
            });
        }
        let mut on_faces = Vec::new();
        if !part.others.is_empty() {
            let mut which = vec![0u32; mesh.faces.len()];
            for (k, (_, faces)) in part.others.iter().enumerate() {
                faces.iter().for_each(|f| which[*f] = k as u32 + 1);
            }
            let all: Vec<u32> = b.from.iter().map(|f| which[*f]).collect();
            let at = self.out.raw(&ints(&all));
            on_faces.push(Layer {
                kind: 11,
                name: "material_index",
                long: 4,
                at,
            });
        }
        if b.flat.contains(&1) {
            let at = self.out.raw(&b.flat);
            on_faces.push(Layer {
                kind: 50,
                name: "sharp_face",
                long: 1,
                at,
            });
        }
        let starts = if b.from.is_empty() {
            0
        } else {
            self.out.raw(&ints(&b.starts))
        };
        let raw: Vec<u8> = looks.iter().flat_map(|l| l.to_le_bytes()).collect();
        let mat = self.out.raw(&raw);

        let mut low = glam::DVec3::INFINITY;
        let mut high = glam::DVec3::NEG_INFINITY;
        for p in &mesh.positions {
            (low, high) = (low.min(place(*p)), high.max(place(*p)));
        }
        let (middle, half) = if low.is_finite() {
            ((low + high) * 0.5, (high - low) * 0.5)
        } else {
            (glam::DVec3::ZERO, glam::DVec3::ONE)
        };
        let keys = self.out.place();
        let mut rec = Rec::new("Mesh")
            .s("id.name", &name)
            .i("id.us", &[1])
            .p("mat", mat)
            .i("totcol", &[looks.len() as i64])
            .i("totvert", &[mesh.positions.len() as i64])
            .i("totedge", &[b.edges.len() as i64])
            .i("totpoly", &[b.from.len() as i64])
            .i("totloop", &[b.corners.len() as i64])
            .p("poly_offset_indices", starts)
            .l("vertex_group_names", &groups)
            .f("loc", &middle.to_array())
            .f("size", &half.to_array())
            .i("texflag", &[3])
            .i("editflag", &[1])
            // Edges marked as sharp count.
            .i("flag", &[53536])
            .f("smoothresh", &[std::f64::consts::PI])
            .p("active_color_attribute", shown[0])
            .p("default_color_attribute", shown[1]);
        for (what, layers) in [
            ("vdata", on_points),
            ("edata", on_edges),
            ("ldata", on_corners),
            ("pdata", on_faces),
        ] {
            let mut from = 0;
            let all: Vec<Rec> = (layers.iter())
                .map(|l| {
                    let rec = Rec::new("CustomDataLayer")
                        .i("type", &[l.kind])
                        .i("offset", &[from])
                        .s("name", l.name)
                        .p("data", l.at);
                    from += l.long;
                    rec
                })
                .collect();
            let at = self.out.place();
            self.out.many(at, &all);
            rec = rec
                .p(
                    &format!("{what}.layers"),
                    if all.is_empty() { 0 } else { at },
                )
                .i(&format!("{what}.totlayer"), &[all.len() as i64])
                .i(&format!("{what}.maxlayer"), &[all.len() as i64])
                .i(&format!("{what}.totsize"), &[from]);
        }
        let changes = self.shapes(key, on);
        rec = rec.p("key", if changes.is_some() { keys } else { 0 });
        self.out.id(b"ME", at, &rec);
        if let Some(changes) = changes {
            self.keys(keys, at, &part.id, changes);
        }
        Ok((at, looks.len()))
    }

    /// The shapes of a mesh that it turns into: some of each at a time, or one after another.
    fn shapes(&mut self, key: &Key, on: Option<&[f64]>) -> Option<Changes> {
        let g = self.g;
        let part = &g.parts[key.mesh];
        let base = &part.mesh.positions;
        let mut out = Changes::default();
        if let Some(moves) = &part.moves {
            if !moves.skins.is_empty() {
                self.warnings.push(format!(
                    "mesh '{}' is a liquid, which is another mesh at every moment: only its last \
                     shape is in the file; usdz can move it",
                    part.id
                ));
                return None;
            }
            let more = moves.keys.len() * base.len() * 3;
            if self.moved + more > MOST_MOVED {
                self.warnings.push(format!(
                    "mesh '{}' stands still in the file: it has {} shapes of {} points, and a \
                     .blend file keeps all of each; bake fewer keys, or export usdz",
                    part.id,
                    moves.keys.len(),
                    base.len()
                ));
                return None;
            }
            self.moved += more;
            let (a, b) = match (moves.keys.first(), moves.keys.last()) {
                (Some(a), Some(b)) if b.0 > a.0 => (a.0, b.0),
                _ => return None,
            };
            // Counted in frames from the first.
            let frame = |t: i64| (t - a) as f64 * g.rate / g.ticks;
            for (k, (t, points)) in moves.keys.iter().enumerate() {
                let wide = points.iter().map(|p| p.map(f64::from));
                out.all
                    .push((format!("{k:04}"), wide.collect(), frame(*t) / 100.0, 0.0));
            }
            let from = a as f64 * g.rate / g.ticks;
            out.curves = vec![Curve {
                path: "eval_time".into(),
                index: 0,
                keys: vec![(from, 0.0), (from + frame(b), frame(b))],
                step: false,
            }];
            return Some(out);
        }
        let Some(shapes) = &part.shapes else {
            return None;
        };
        out.some = true;
        out.all.push(("Basis".into(), base.clone(), 0.0, 0.0));
        let turned = key.node.and_then(|n| g.channel(n, GPath::Weights));
        for (k, (name, by)) in shapes.iter().enumerate() {
            let points = base.iter().zip(by);
            let points = points.map(|(p, d)| [0, 1, 2].map(|k| p[k] + f64::from(d[k])));
            let on = on.and_then(|w| w.get(k)).copied().unwrap_or(0.0);
            out.all
                .push((name.clone(), points.collect(), 0.1 * (k + 1) as f64, on));
            if let Some(c) = turned {
                let plain = name.replace('\\', "\\\\").replace('"', "\\\"");
                let path = format!("key_blocks[\"{plain}\"].value");
                out.curves.extend(self.curves(&path, c, |v| vec![v[k]]));
            }
        }
        Some(out)
    }

    fn keys(&mut self, at: u64, mesh: u64, name: &str, changes: Changes) {
        let title = self.name("KE", name);
        let count = changes.all.len() as i64;
        let all = (changes.all.into_iter().enumerate())
            .map(|(k, (name, shape, pos, on))| {
                let data = self.out.raw(&points(shape.iter().copied()));
                Rec::new("KeyBlock")
                    .s("name", &name)
                    .f("pos", &[pos])
                    .f("curval", &[on])
                    .i("totelem", &[shape.len() as i64])
                    .i("uid", &[k as i64 + 1])
                    .p("data", data)
                    .f("slidermin", &[on.min(0.0)])
                    .f("slidermax", &[on.max(1.0)])
            })
            .collect();
        let blocks = self.out.list(all);
        let adt = self.moves(b"KE", name, changes.curves);
        let rec = Rec::new("Key")
            .s("id.name", &title)
            .i("id.us", &[1])
            .p("adt", adt)
            .p("refkey", blocks.first().copied().unwrap_or(0))
            // Three numbers of four bytes.
            .i("elemstr", &[3, 4])
            .i("elemsize", &[12])
            .l("block", &blocks)
            .p("from", mesh)
            .i("totkey", &[count])
            .i("type", &[i64::from(changes.some)])
            .i("uidgen", &[count + 1]);
        self.out.id(b"KE", at, &rec);
    }
}

/// Name, points, place in time and how much it is on.
type Shape = (String, Vec<[f64; 3]>, f64, f64);

#[derive(Default)]
struct Changes {
    all: Vec<Shape>,
    /// Some of each at a time; else one after another.
    some: bool,
    curves: Vec<Curve>,
}
