//! The body data: points, how they move with sex, age and build, faces and joint weights.
//! `scripts/people_data.py` makes the file; `data/README.md` says where it comes from.

use glam::DVec3;
use serde::Deserialize;
use std::collections::HashMap;
use std::sync::OnceLock;

static PACKED: &[u8] = include_bytes!("../data/people.bin");

#[derive(Deserialize)]
struct Head {
    vertices: usize,
    faces: usize,
    /// Name, first face, and the one after the last.
    groups: Vec<(String, usize, usize)>,
    bones: Vec<String>,
    parents: Vec<i32>,
    points: Vec<String>,
    shapes: Vec<String>,
    masks: Vec<String>,
    unit_m: f64,
}

pub struct Data {
    pub bones: Vec<String>,
    pub parents: Vec<Option<usize>>,
    pub faces: Vec<[u32; 4]>,
    pub uvs: Vec<[[f32; 2]; 4]>,
    /// Up to four joints with their shares for each point.
    pub weights: Vec<Vec<(u8, f64)>>,
    groups: HashMap<String, std::ops::Range<usize>>,
    points: HashMap<String, usize>,
    masks: HashMap<String, Vec<u8>>,
    /// Metres. The points of the faces first, then the named ones.
    base: Vec<[f32; 3]>,
    shapes: HashMap<String, Vec<[f32; 3]>>,
}

struct Reader(Vec<u8>, usize);

impl Reader {
    fn take(&mut self, n: usize) -> &[u8] {
        self.1 += n;
        &self.0[self.1 - n..self.1]
    }

    fn shorts(&mut self, n: usize) -> Vec<u16> {
        let b = self.take(2 * n).chunks_exact(2);
        b.map(|b| u16::from_le_bytes([b[0], b[1]])).collect()
    }

    /// Differences from point to point: low bytes, high bytes, one axis after the other.
    fn points(&mut self, n: usize, unit: f64) -> Vec<[f32; 3]> {
        let raw = self.take(6 * n);
        let mut out = vec![[0.0; 3]; n];
        for axis in 0..3 {
            let mut sum = 0i32;
            for (i, p) in out.iter_mut().enumerate() {
                let k = axis * n + i;
                sum += i32::from(i16::from_le_bytes([raw[k], raw[3 * n + k]]));
                p[axis] = (f64::from(sum) * unit) as f32;
            }
        }
        out
    }
}

/// The data that comes with the program, unpacked once.
pub fn data() -> &'static Data {
    static DATA: OnceLock<Data> = OnceLock::new();
    DATA.get_or_init(|| {
        let raw = miniz_oxide::inflate::decompress_to_vec_zlib(PACKED);
        read(raw.expect("the body data is part of the program"))
    })
}

fn read(raw: Vec<u8>) -> Data {
    let mut r = Reader(raw, 0);
    let long = u32::from_le_bytes([r.0[0], r.0[1], r.0[2], r.0[3]]) as usize;
    r.1 = 4;
    let head: Head = serde_json::from_slice(r.take(long)).expect("checked by the tests");
    let (n, m) = (head.vertices, head.faces);
    let faces = r.shorts(4 * m);
    let faces = faces
        .chunks_exact(4)
        .map(|f| [0, 1, 2, 3].map(|k| u32::from(f[k])));
    let faces = faces.collect();
    let uvs = r.shorts(8 * m);
    let unit = |v: u16| f32::from(v) / 65535.0;
    // Images start at the top here.
    let uvs = uvs.chunks_exact(8);
    let uvs = uvs.map(|f| [0, 2, 4, 6].map(|k| [unit(f[k]), 1.0 - unit(f[k + 1])]));
    let uvs = uvs.collect();
    let joints = r.take(4 * n).to_vec();
    let shares = r.take(4 * n);
    let weights = (0..n).map(|i| {
        // Bytes do not quite add up to one; what is missing would pull a point back to where the
        // walk began.
        let sum: f64 = shares[4 * i..4 * i + 4].iter().map(|v| f64::from(*v)).sum();
        let all = (4 * i..4 * i + 4).map(|k| (joints[k], f64::from(shares[k]) / sum.max(1.0)));
        all.filter(|w| w.1 > 0.0).collect()
    });
    let weights = weights.collect();
    let mut masks = HashMap::new();
    for name in head.masks {
        masks.insert(name, r.take(n).to_vec());
    }
    let all = n + head.points.len();
    let base = r.points(all, head.unit_m);
    let mut shapes = HashMap::new();
    for name in head.shapes {
        shapes.insert(name, r.points(all, head.unit_m));
    }
    let named = head.points.into_iter().enumerate();
    Data {
        parents: head
            .parents
            .iter()
            .map(|p| usize::try_from(*p).ok())
            .collect(),
        bones: head.bones,
        faces,
        uvs,
        weights,
        groups: head.groups.into_iter().map(|(g, a, b)| (g, a..b)).collect(),
        points: named.map(|(i, p)| (p, n + i)).collect(),
        masks,
        base,
        shapes,
    }
}

impl Data {
    pub fn group(&self, name: &str) -> std::ops::Range<usize> {
        self.groups[name].clone()
    }

    pub fn point(&self, name: &str) -> usize {
        self.points[name]
    }

    /// How much of a painted region a point is, 0 to 1.
    pub fn mask(&self, name: &str, i: usize) -> f64 {
        f64::from(self.masks[name][i]) / 255.0
    }

    pub fn shape(&self, name: &str) -> &[[f32; 3]] {
        &self.shapes[name]
    }

    /// All points with these shapes added, each by its share.
    pub fn mixed(&self, shares: &[(String, f64)]) -> Vec<DVec3> {
        let vec = |p: &[f32; 3]| DVec3::from_array(p.map(f64::from));
        let mut out: Vec<DVec3> = self.base.iter().map(vec).collect();
        for (name, share) in shares.iter().filter(|s| s.1 != 0.0) {
            for (o, d) in out.iter_mut().zip(self.shape(name)) {
                *o += vec(d) * *share;
            }
        }
        out
    }
}
