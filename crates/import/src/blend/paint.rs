//! Paints materials that make patterns onto the meshes that wear them: each gets pictures of its
//! own, and its faces places in them.

use super::file::At;
use super::material::{blends, Tree};
use super::pattern::{Around3, Skin, Spot, Weaver};
use crate::document::*;
use engine3d_geometry::bake::{self, Kept, Texels};
use engine3d_geometry::{par, Mesh};
use glam::{DMat4, DVec2, DVec3, Vec3};

/// Where the numbers of the points of a mesh come from.
pub struct Ground<'m> {
    pub mesh: &'m Mesh,
    /// The faces that wear the material.
    pub faces: Vec<usize>,
    /// Per point, 0 to 1 within the box around the mesh as it was.
    pub within: Vec<DVec3>,
    pub world: DMat4,
    pub name: String,
}

pub struct Painted {
    pub material: GMaterial,
    pub images: Vec<GImage>,
    /// For each of the faces, where its corners lie in the pictures. None: no pictures.
    pub uvs: Option<Vec<Vec<[f32; 2]>>>,
    pub notes: Vec<String>,
}

#[derive(Clone, Copy, Default)]
struct Texel {
    base: Vec3,
    /// Roughness, metal, solidity.
    more: Vec3,
    glow: Vec3,
    height: f32,
    facing: Vec3,
}

/// A triangle as the material sees it.
struct Tri {
    uv: [DVec2; 3],
    within: [DVec3; 3],
    color: [DVec3; 3],
    /// Ways along which the old picture runs to the right and up.
    along: [DVec3; 2],
}

fn triangles(g: &Ground, cut: &Mesh, on: &Texels) -> Vec<Tri> {
    let d = on.draw();
    let one = |t: usize| {
        let face = d.triangle_face[t] as usize;
        let points = [0, 1, 2].map(|k| d.source_vertex[d.indices[t * 3 + k] as usize]);
        let old = &g.mesh.faces[g.faces[face]];
        let corner = points.map(|p| {
            let all = cut.faces[face].indices.iter();
            all.clone().position(|q| *q == p).unwrap_or(0)
        });
        let uv = corner.map(|c| {
            let uv = old.uvs.get(c).copied().unwrap_or_default();
            // Stored from the top here, from the bottom in the file.
            DVec2::new(f64::from(uv[0]), 1.0 - f64::from(uv[1]))
        });
        let p = points.map(|p| DVec3::from_array(g.mesh.positions[p as usize]));
        let (e1, e2, a, b) = (p[1] - p[0], p[2] - p[0], uv[1] - uv[0], uv[2] - uv[0]);
        let area = a.perp_dot(b);
        let along = if area == 0.0 {
            [DVec3::ZERO; 2]
        } else {
            [(e1 * b.y - e2 * a.y) / area, (e2 * a.x - e1 * b.x) / area]
        };
        Tri {
            uv,
            within: points.map(|p| g.within.get(p as usize).copied().unwrap_or_default()),
            color: points.map(|p| {
                let c = g.mesh.colors.get(p as usize);
                c.map_or(DVec3::ONE, |c| DVec3::from_array(c.map(f64::from)))
            }),
            along: along.map(|w| w.normalize_or_zero()),
        }
    };
    (0..d.triangle_face.len()).map(one).collect()
}

/// `m` is the material in the file, `as_read` what was made of it without its patterns.
pub fn paint(
    m: &At,
    as_read: &GMaterial,
    g: &Ground,
    around: &mut dyn Around3,
    version: u32,
    size: usize,
) -> Option<Painted> {
    let tree = Tree::new(&m.go("nodetree")?);
    let end = tree.end()?;
    let surface = super::material::input(&end, &["Surface"])?;
    let mut w = Weaver::new(around, g.world, version);
    let mut skin = w.skin(&tree, &Vec::new(), &surface, 0);
    if let Some(k) = super::material::input(&end, &["Displacement"]) {
        w.displaced(&tree, &k, &mut skin);
    }
    let notes = w.notes.iter().cloned().collect();
    let (program, size) = (w.program, size.max(w.largest.min(2048)));
    let mut out = Painted {
        material: GMaterial {
            textures: Vec::new(),
            place: UvPlace::default(),
            alpha_cutoff: None,
            alpha_blend: false,
            ..as_read.clone()
        },
        images: Vec::new(),
        uvs: None,
        notes,
    };
    let Skin {
        base,
        metal,
        rough,
        alpha,
        glow,
        height,
        facing,
    } = skin;
    let always = |i: usize| program.always(i);
    let to = &mut out.material;
    let solid = always(alpha).map_or(1.0, |a| a.x.clamp(0.0, 1.0));
    let plain = always(base).map_or(DVec3::ONE, |c| c.clamp(DVec3::ZERO, DVec3::ONE));
    to.base_color = [plain.x, plain.y, plain.z, solid];
    (to.metallic, to.roughness) = (1.0, 1.0);
    if let (Some(a), Some(b)) = (always(metal), always(rough)) {
        (to.metallic, to.roughness) = (a.x.clamp(0.0, 1.0), b.x.clamp(0.0, 1.0));
    }
    to.emissive = always(glow).unwrap_or_default().max(DVec3::ZERO).to_array();
    let level = always(height).is_some() && always(facing).is_some();
    let all = [base, metal, rough, alpha, glow];
    if level && all.iter().all(|i| always(*i).is_some()) {
        return Some(out);
    }

    let cut = Mesh {
        faces: g.faces.iter().map(|f| g.mesh.faces[*f].clone()).collect(),
        colors: Vec::new(),
        ..g.mesh.clone()
    };
    let cut = bake::atlas(&cut);
    let on = Texels::new(&cut, size);
    let tris = triangles(g, &cut, &on);
    let rows = par::map(size, |y| {
        let mut room = Vec::new();
        let one = |x: usize| {
            let i = y * size + x;
            let (Some((t, share)), Some((_, p, [right, up, n]))) = (on.shares(i), on.place(i))
            else {
                return Texel::default();
            };
            let t = &tris[t as usize];
            let w = share.map(f64::from);
            let mid = |v: &[DVec3; 3]| v[0] * w[0] + v[1] * w[1] + v[2] * w[2];
            let n64 = n.as_dvec3();
            let at = Spot {
                within: mid(&t.within),
                p: p.as_dvec3(),
                n: n64,
                uv: t.uv[0] * w[0] + t.uv[1] * w[1] + t.uv[2] * w[2],
                color: mid(&t.color),
                hair: None,
            };
            program.run(&at, &mut room);
            let f = room[facing];
            let f = if f == DVec3::Z {
                Vec3::Z
            } else {
                let way = (t.along[0] * f.x + t.along[1] * f.y + n64 * f.z).as_vec3();
                Vec3::new(way.dot(right), way.dot(up), way.dot(n))
            };
            Texel {
                base: room[base].as_vec3(),
                more: DVec3::new(room[rough].x, room[metal].x, room[alpha].x).as_vec3(),
                glow: room[glow].as_vec3(),
                height: room[height].x as f32,
                facing: f,
            }
        };
        (0..size).map(one).collect::<Vec<_>>()
    });
    let all: Vec<Texel> = rows.into_iter().flatten().collect();
    let map = |f: &dyn Fn(&Texel) -> Vec3| {
        let mut m: Vec<Vec3> = all.iter().map(f).collect();
        bake::spread(&mut m, &on);
        m
    };
    let mut keep = |slot: &str, png: Vec<u8>, to: &mut GMaterial| {
        to.textures.push((slot.into(), out.images.len()));
        out.images.push(GImage {
            name: Some(format!("{}_{slot}", g.name)),
            png: Some(png),
        });
    };
    let holes = always(alpha).is_none();
    if holes {
        to.alpha_blend = blends(m);
        to.alpha_cutoff = (!to.alpha_blend).then_some(0.5);
    }
    if always(base).is_none() || holes {
        let solid = holes.then(|| map(&|t| Vec3::splat(t.more.z)));
        let colors = map(&|t| t.base.clamp(Vec3::ZERO, Vec3::ONE));
        (to.base_color[0], to.base_color[1], to.base_color[2]) = (1.0, 1.0, 1.0);
        keep(
            "base_color",
            bake::png(&colors, solid.as_deref(), size, Kept::Color),
            to,
        );
    }
    if always(rough).is_none() || always(metal).is_none() {
        let both = map(&|t| Vec3::new(0.0, t.more.x, t.more.y));
        keep(
            "metallic_roughness",
            bake::png(&both, None, size, Kept::Plain),
            to,
        );
    }
    if always(glow).is_none() {
        let most = all
            .iter()
            .map(|t| t.glow.max_element())
            .fold(0.0f32, f32::max);
        if most > 0.0 {
            let glows = map(&|t| t.glow.max(Vec3::ZERO) / most);
            to.emissive = [f64::from(most); 3];
            keep("emissive", bake::png(&glows, None, size, Kept::Color), to);
        }
    }
    if !level {
        let heights = map(&|t| Vec3::splat(t.height));
        let mut all_ways = bake::normals(&heights, size, Some(&on), 1.0);
        for (n, t) in all_ways.iter_mut().zip(&all) {
            if t.facing.z > 1e-3 {
                let a = t.facing / t.facing.z;
                let b = *n / n.z.max(1e-3);
                *n = Vec3::new(a.x + b.x, a.y + b.y, 1.0).normalize();
            }
        }
        bake::spread(&mut all_ways, &on);
        keep("normal", bake::png(&all_ways, None, size, Kept::Signed), to);
    }
    out.uvs = Some(cut.faces.into_iter().map(|f| f.uvs).collect());
    Some(out)
}

/// The colours of a material at spots that have no surface to paint on, such as along hairs, and
/// the material to go with them.
pub fn along(
    m: &At,
    as_read: &GMaterial,
    spots: &[Spot],
    world: DMat4,
    around: &mut dyn Around3,
    version: u32,
) -> Option<(GMaterial, Vec<[f32; 3]>, Vec<String>)> {
    let tree = Tree::new(&m.go("nodetree")?);
    let surface = super::material::input(&tree.end()?, &["Surface"])?;
    let mut w = Weaver::new(around, world, version);
    let skin = w.skin(&tree, &Vec::new(), &surface, 0);
    let notes = w.notes.iter().cloned().collect();
    let program = w.program;
    let all = par::map(spots.len(), |i| {
        let mut room = Vec::new();
        program.run(&spots[i], &mut room);
        [skin.base, skin.rough, skin.metal, skin.glow].map(|k| room[k])
    });
    let n = all.len().max(1) as f64;
    let mid = |k: usize| all.iter().map(|a| a[k]).sum::<DVec3>() / n;
    let (rough, metal) = (mid(1).x.clamp(0.0, 1.0), mid(2).x.clamp(0.0, 1.0));
    let material = GMaterial {
        textures: Vec::new(),
        place: UvPlace::default(),
        alpha_cutoff: None,
        alpha_blend: false,
        base_color: [1.0; 4],
        roughness: rough,
        metallic: metal,
        emissive: mid(3).max(DVec3::ZERO).to_array(),
        ..as_read.clone()
    };
    let one = |a: &[DVec3; 4]| a[0].clamp(DVec3::ZERO, DVec3::ONE).as_vec3().to_array();
    Some((material, all.iter().map(one).collect(), notes))
}
