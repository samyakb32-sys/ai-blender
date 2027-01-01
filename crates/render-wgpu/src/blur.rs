//! Blur of a real camera, added to the finished picture: depth of field and motion blur.
//!
//! Both spread every pixel over the places its light would have reached, in light as it was
//! before tone mapping, so that small bright things become bright discs and streaks. What a
//! blurred thing uncovers is filled in from around it. Object IDs and depth are untouched.

use crate::glow::{exposed, shown};
use crate::output::{srgb_lut, to_srgb, Readback};
use engine3d_geometry::par;
use engine3d_runtime::Tonemap;
use engine3d_scene::{Pose, Scene};
use glam::{DMat4, DVec3, DVec4};

/// Largest radius of depth of field and longest smear, as shares of the height.
const MAX_RADIUS: f32 = 0.1;
const MAX_SMEAR: f32 = 0.25;

/// A lens that is sharp at `focus` metres.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Lens {
    /// Tangent of half the vertical field of view.
    pub tan_v: f64,
    pub focus: f64,
    /// What to add to a depth: without perspective the camera stands anywhere, so the lens is
    /// that of a camera with perspective that shows as much at the focus.
    pub shift: f64,
    pub f_stop: f64,
    pub shape: Shape,
}

/// What the opening of a lens looks like from the front.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shape {
    /// Corners; 0 is round.
    pub blades: u32,
    /// Turned by, in radians.
    pub turn: f32,
    /// How much higher than wide.
    pub squeeze: f32,
}

impl Default for Shape {
    fn default() -> Shape {
        Shape {
            blades: 0,
            turn: 0.0,
            squeeze: 1.0,
        }
    }
}

impl Shape {
    pub fn of(f: &engine3d_protocol::Focus) -> Shape {
        Shape {
            blades: f.blades.unwrap_or(0),
            turn: f.turn_deg.unwrap_or(0.0).to_radians() as f32,
            squeeze: f.squeeze.unwrap_or(1.0) as f32,
        }
    }

    /// Half width and half height of the box around it, for a circle of radius 1 that is as
    /// large.
    fn sides(&self) -> [f32; 2] {
        let k = self.squeeze.sqrt();
        [1.0 / k, k]
    }

    /// Corner `i`, up being +y: the first points up. As large as a circle of radius 1.
    fn corner(&self, i: u32) -> [f32; 2] {
        let step = std::f32::consts::TAU / self.blades as f32;
        let r = (std::f32::consts::TAU / (self.blades as f32 * step.sin())).sqrt();
        let (y, x) = (std::f32::consts::FRAC_PI_2 + self.turn + step * i as f32).sin_cos();
        let [a, b] = self.sides();
        [x * r * a, y * r * b]
    }

    /// An even spread of places on it for two numbers from 0 to 1.
    pub fn place(&self, (a, b): (f32, f32)) -> [f32; 2] {
        if self.blades < 3 {
            let (s, c) = (b * std::f32::consts::TAU).sin_cos();
            let [w, h] = self.sides();
            return [c * a.sqrt() * w, s * a.sqrt() * h];
        }
        let k = b * self.blades as f32;
        let (p, q) = (self.corner(k as u32), self.corner(k as u32 + 1));
        let t = k.fract();
        [0, 1].map(|i| a.sqrt() * (p[i] + (q[i] - p[i]) * t))
    }

    /// Where a line at height `y` crosses it, for a circle of `radius`.
    fn row(&self, radius: f32, y: f32) -> Option<(f32, f32)> {
        if self.blades < 3 {
            let [w, h] = self.sides();
            let d = y / (h * radius);
            let half = (1.0 - d * d).max(0.0).sqrt() * w * radius;
            return (d.abs() < 1.0).then_some((-half, half));
        }
        let mut span = (f32::INFINITY, f32::NEG_INFINITY);
        for i in 0..self.blades {
            let (p, q) = (self.corner(i), self.corner(i + 1));
            let (p, q) = (p.map(|v| v * radius), q.map(|v| v * radius));
            if (p[1] < y) != (q[1] < y) {
                let x = p[0] + (q[0] - p[0]) * (y - p[1]) / (q[1] - p[1]);
                span = (span.0.min(x), span.1.max(x));
            }
        }
        (span.0 < span.1).then_some(span)
    }

    /// Farthest from the middle, for a circle of radius 1.
    fn reach(&self) -> f32 {
        let corners = (0..self.blades).map(|i| self.corner(i));
        let far = corners.map(|c| c[0].abs().max(c[1].abs()));
        let [w, h] = self.sides();
        if self.blades < 3 {
            w.max(h)
        } else {
            far.fold(0.0, f32::max)
        }
    }

    /// Whether `p` is on it.
    pub fn covers(&self, p: [f32; 2]) -> bool {
        self.row(1.0, p[1])
            .is_some_and(|(a, b)| (a..=b).contains(&p[0]))
    }
}

impl Lens {
    /// How wide it is open, as a radius in metres, and how far away it is sharp.
    pub fn opening(&self) -> (f64, f64) {
        let aperture = 0.012 / self.tan_v / self.f_stop;
        (aperture / 2.0, self.focus - self.shift)
    }

    /// Radius of the disc a point becomes, as a share of the picture's height: below 0 in
    /// front of the focus. The sensor is 24 mm high.
    pub fn radius(&self, depth: f64) -> f64 {
        let aperture = 0.012 / self.tan_v / self.f_stop;
        // Without a depth it is infinitely far.
        let off = if depth > 0.0 {
            let depth = depth + self.shift;
            (depth - self.focus) / depth.max(self.focus * 1e-3)
        } else {
            1.0
        };
        aperture / 2.0 * off / (self.focus * 2.0 * self.tan_v)
    }
}

/// A thing that moves on its own: its corners in the middle of the exposure, at its start
/// and at its end, on the picture.
struct Mover {
    id: u32,
    triangles: Vec<[u32; 3]>,
    /// Pixels and distance; the distance is 0 behind the camera.
    middle: Vec<[f32; 3]>,
    travel: Vec<[f32; 2]>,
}

/// What moves while the shutter is open.
pub struct Moves {
    movers: Vec<Mover>,
    /// Picture back to the world, and the world to the picture at the start and the end, if
    /// the camera moves.
    camera: Option<(DMat4, DVec4, [Seen; 2])>,
}

/// A scene and its pose at a moment.
pub struct Moment<'a> {
    pub scene: &'a Scene,
    pub pose: &'a Pose,
}

fn points(m: &Moment, id: &str) -> Option<Vec<DVec3>> {
    if let Some(p) = m.pose.skinned_positions(m.scene, id) {
        return Some(p);
    }
    let world = m.pose.world.get(id)?;
    let mesh = &m
        .scene
        .meshes
        .get(m.scene.nodes.get(id)?.mesh.as_deref()?)?
        .mesh;
    let at = |p: &[f64; 3]| world.transform_point3(DVec3::from_array(*p));
    Some(mesh.positions.iter().map(at).collect())
}

/// World to picture, and the row that gives the distance along the view.
pub type Seen = (DMat4, DVec4);

/// Pixels, and how far along the view.
fn project((vp, along): &Seen, p: DVec4, w: f64, h: f64) -> [f64; 3] {
    let c = *vp * p;
    if c.w <= 1e-9 {
        return [0.0; 3];
    }
    [
        (c.x / c.w * 0.5 + 0.5) * w,
        (0.5 - c.y / c.w * 0.5) * h,
        along.dot(p),
    ]
}

impl Moves {
    /// `ids` in the order of their numbers in the picture, without those that cannot be
    /// followed. `views` are world to picture now, at the start and at the end.
    pub fn new(
        now: &Moment,
        ends: [&Moment; 2],
        ids: &[(u32, &str)],
        views: [Seen; 3],
        [w, h]: [u32; 2],
    ) -> Option<Moves> {
        let (w, h) = (f64::from(w), f64::from(h));
        let mut movers = Vec::new();
        for &(id, name) in ids {
            let same = |m: &Moment| {
                m.pose.world.get(name) == now.pose.world.get(name)
                    && Pose::skin_of(m.scene, name).is_none()
                    && hash(m.scene, name) == hash(now.scene, name)
            };
            if ends.iter().all(|m| same(m)) {
                continue;
            }
            let (Some(at), Some(a), Some(b)) = (
                points(now, name),
                points(ends[0], name),
                points(ends[1], name),
            ) else {
                continue;
            };
            if a.len() != at.len() || b.len() != at.len() {
                continue;
            }
            let mesh = &now.scene.meshes[now.scene.nodes[name].mesh.as_deref().unwrap_or_default()];
            let mut triangles = Vec::with_capacity(mesh.mesh.triangle_count());
            for f in &mesh.mesh.faces {
                let i = &f.indices;
                triangles.extend((2..i.len()).map(|k| [i[0], i[k - 1], i[k]]));
            }
            let mut middle = Vec::with_capacity(at.len());
            let mut travel = Vec::with_capacity(at.len());
            for ((p, a), b) in at.iter().zip(&a).zip(&b) {
                let p = project(&views[0], p.extend(1.0), w, h);
                let a = project(&views[1], a.extend(1.0), w, h);
                let b = project(&views[2], b.extend(1.0), w, h);
                let seen = p[2] > 0.0 && a[2] > 0.0 && b[2] > 0.0;
                middle.push(if seen { p.map(|v| v as f32) } else { [0.0; 3] });
                travel.push([(b[0] - a[0]) as f32, (b[1] - a[1]) as f32]);
            }
            movers.push(Mover {
                id,
                triangles,
                middle,
                travel,
            });
        }
        let still = views[0] == views[1] && views[0] == views[2];
        let camera = (!still).then(|| (views[0].0.inverse(), views[0].1, [views[1], views[2]]));
        (camera.is_some() || !movers.is_empty()).then_some(Moves { movers, camera })
    }

    /// How many pixels everything in the picture travels, and whether on its own.
    fn field(&self, r: &Readback) -> Vec<([f32; 2], bool)> {
        let (w, h) = (r.w as usize, r.h as usize);
        let mut out = vec![([0.0f32; 2], false); w * h];
        if let Some((back, along, ends)) = &self.camera {
            let (fw, fh) = (w as f64, h as f64);
            let mut rows: Vec<_> = out.chunks_mut(w).enumerate().collect();
            par::for_each(&mut rows, |(y, row)| {
                for (x, o) in row.iter_mut().enumerate() {
                    let ndc = [
                        (x as f64 + 0.5) / fw * 2.0 - 1.0,
                        1.0 - (*y as f64 + 0.5) / fh * 2.0,
                    ];
                    // A line of sight; the depth says where on it.
                    let near = *back * DVec4::new(ndc[0], ndc[1], 0.0, 1.0);
                    let far = *back * DVec4::new(ndc[0], ndc[1], 0.5, 1.0);
                    let (near, far) = (near / near.w, far / far.w);
                    let depth = f64::from(r.depth[*y * w + x]);
                    let point = if depth > 0.0 {
                        let (dn, df) = (along.dot(near), along.dot(far));
                        near + (far - near) * ((depth - dn) / (df - dn))
                    } else {
                        (far - near).truncate().extend(0.0)
                    };
                    let a = project(&ends[0], point, fw, fh);
                    let b = project(&ends[1], point, fw, fh);
                    if a[2] > 0.0 && b[2] > 0.0 {
                        o.0 = [(b[0] - a[0]) as f32, (b[1] - a[1]) as f32];
                    }
                }
            });
        }
        let mut near = vec![f32::INFINITY; w * h];
        for m in &self.movers {
            // Its pixels, until a triangle says where they go.
            for (o, id) in out.iter_mut().zip(&r.ids) {
                o.1 |= *id == m.id;
            }
            for t in &m.triangles {
                let p = t.map(|i| m.middle[i as usize]);
                if p.iter().any(|p| p[2] <= 0.0) {
                    continue;
                }
                let v = t.map(|i| m.travel[i as usize]);
                let mut put = |x: usize, y: usize, k: [f32; 3]| {
                    let i = y * w + x;
                    let z = p[0][2] * k[0] + p[1][2] * k[1] + p[2][2] * k[2];
                    if r.ids[i] == m.id && z < near[i] {
                        near[i] = z;
                        out[i].0 = [0, 1].map(|c| v[0][c] * k[0] + v[1][c] * k[1] + v[2][c] * k[2]);
                    }
                };
                let span = |c: usize, most: usize| {
                    let lo = p[0][c].min(p[1][c]).min(p[2][c]);
                    let hi = p[0][c].max(p[1][c]).max(p[2][c]);
                    // Pixels whose middle is between them.
                    let lo = (lo - 0.5).ceil().max(0.0);
                    let hi = (hi - 0.5).floor().min(most as f32 - 1.0);
                    (lo as usize, if hi < lo { None } else { Some(hi as usize) })
                };
                let area = (p[1][0] - p[0][0]) * (p[2][1] - p[0][1])
                    - (p[2][0] - p[0][0]) * (p[1][1] - p[0][1]);
                // One smaller than a pixel still tells where it is going.
                let mid = [0, 1].map(|c| (p[0][c] + p[1][c] + p[2][c]) / 3.0);
                if (0.0..w as f32).contains(&mid[0]) && (0.0..h as f32).contains(&mid[1]) {
                    put(mid[0] as usize, mid[1] as usize, [1.0 / 3.0; 3]);
                }
                let ((x0, Some(x1)), (y0, Some(y1))) = (span(0, w), span(1, h)) else {
                    continue;
                };
                if area.abs() < 1e-9 {
                    continue;
                }
                for y in y0..=y1 {
                    for x in x0..=x1 {
                        let q = [x as f32 + 0.5, y as f32 + 0.5];
                        let edge = |a: [f32; 3], b: [f32; 3]| {
                            ((b[0] - a[0]) * (q[1] - a[1]) - (q[0] - a[0]) * (b[1] - a[1])) / area
                        };
                        let k = [edge(p[1], p[2]), edge(p[2], p[0]), edge(p[0], p[1])];
                        if k.iter().all(|k| *k >= -1e-4) {
                            put(x, y, k);
                        }
                    }
                }
            }
        }
        // Edges the triangles just miss go where their neighbours do.
        for i in 0..w * h {
            if !out[i].1 || near[i].is_finite() {
                continue;
            }
            let (x, y) = (i % w, i / w);
            let around = (y.saturating_sub(1)..(y + 2).min(h))
                .flat_map(|y| (x.saturating_sub(1)..(x + 2).min(w)).map(move |x| y * w + x));
            let found = around
                .filter(|j| r.ids[*j] == r.ids[i] && near[*j].is_finite())
                .min_by(|a, b| near[*a].total_cmp(&near[*b]));
            match found {
                Some(j) => out[i].0 = out[j].0,
                None => out[i].1 = false,
            }
        }
        out
    }
}

fn hash<'a>(scene: &'a Scene, node: &str) -> Option<&'a String> {
    let mesh = scene.nodes.get(node)?.mesh.as_deref()?;
    scene.meshes.get(mesh).map(|m| &m.hash)
}

/// Blur an output-size picture. `glows` is what each object ID sends out: more than the
/// picture can show, so that blurred lamps keep their colour.
pub fn apply(
    r: &mut Readback,
    lens: Option<Lens>,
    moves: Option<&Moves>,
    tonemap: Tonemap,
    glows: &[[f32; 3]],
) {
    // Light from what is shown, by its brightest channel, so that colours stay.
    let lut = srgb_lut();
    let gain: Vec<f32> = lut
        .iter()
        .map(|v| {
            if *v > 0.0 {
                exposed(tonemap, *v) / v
            } else {
                0.0
            }
        })
        .collect();
    let mut light: Vec<[f32; 3]> = r
        .color
        .chunks_exact(4)
        .map(|c| {
            let g = gain[c[0].max(c[1]).max(c[2]) as usize];
            [0, 1, 2].map(|k| lut[c[k] as usize] * g)
        })
        .collect();
    // One that shows as bright as its glow would.
    let hot: Vec<Option<([f32; 3], [f32; 3])>> = (glows.iter())
        .map(|g| {
            let c = glam::Vec3::from_array(*g);
            let shows = crate::glow::displayed(tonemap, c);
            (c.max_element() > 1.0).then(|| {
                (
                    (c * (16.0 / c.max_element()).min(1.0)).to_array(),
                    shows.to_array(),
                )
            })
        })
        .collect();
    if hot.iter().any(Option::is_some) {
        for (i, l) in light.iter_mut().enumerate() {
            let Some(Some((c, shows))) = hot.get(r.ids[i] as usize) else {
                continue;
            };
            let here = &r.color[i * 4..i * 4 + 3];
            if (0..3).all(|k| lut[here[k] as usize] > shows[k] * 0.9 - 0.02) {
                *l = *c;
            }
        }
    }
    let before = light.clone();
    if let Some(m) = moves {
        smear(&mut light, r, &m.field(r));
    }
    if let Some(l) = lens {
        defocus(&mut light, r, &l);
    }
    let w = r.w as usize;
    let mut rows: Vec<_> = r
        .color
        .chunks_mut(w * 4)
        .zip(light.chunks(w))
        .zip(before.chunks(w))
        .collect();
    par::for_each(&mut rows, |((color, light), before)| {
        for ((c, l), b) in color.chunks_exact_mut(4).zip(*light).zip(*before) {
            if l == b {
                continue;
            }
            let peak = l[0].max(l[1]).max(l[2]);
            let g = if peak > 1e-9 {
                shown(tonemap, peak) / peak
            } else {
                0.0
            };
            for k in 0..3 {
                c[k] = to_srgb(l[k] * g);
            }
        }
    });
}

/// Light times how much of the pixel it fills, and that share.
type Part = [f32; 4];

/// Spread each pixel along its way. First the world the camera moves past, then on top of it
/// what moves on its own.
fn smear(light: &mut [[f32; 3]], r: &Readback, field: &[([f32; 2], bool)]) {
    let (w, h) = (r.w as usize, r.h as usize);
    let most = MAX_SMEAR * h as f32;
    let moving = |v: [f32; 2]| v[0].hypot(v[1]) > 0.7;
    // Calls `put` with every place a pixel reaches, and its share there.
    let spread = |own: bool, put: &mut dyn FnMut(usize, usize, f32)| {
        for (i, (v, o)) in field.iter().enumerate() {
            if *o != own {
                continue;
            }
            let long = v[0].hypot(v[1]);
            let v = if long > most {
                v.map(|c| c * most / long)
            } else {
                *v
            };
            let (x, y) = ((i % w) as f32, (i / w) as f32);
            let n = if moving(v) {
                (long.min(most).ceil() as usize).max(1) + 1
            } else {
                1
            };
            let share = 1.0 / n as f32;
            let depth = r.depth[i];
            for k in 0..n {
                let t = if n == 1 {
                    0.0
                } else {
                    k as f32 / (n - 1) as f32 - 0.5
                };
                let (px, py) = (x + v[0] * t, y + v[1] * t);
                let (fx, fy) = (px.floor(), py.floor());
                let (ax, ay) = (px - fx, py - fy);
                for (dx, dy, part) in [
                    (0.0, 0.0, (1.0 - ax) * (1.0 - ay)),
                    (1.0, 0.0, ax * (1.0 - ay)),
                    (0.0, 1.0, (1.0 - ax) * ay),
                    (1.0, 1.0, ax * ay),
                ] {
                    let (qx, qy) = (fx + dx, fy + dy);
                    if part <= 0.0 || qx < 0.0 || qy < 0.0 || qx >= w as f32 || qy >= h as f32 {
                        continue;
                    }
                    let j = qy as usize * w + qx as usize;
                    // It passes behind what stands nearer.
                    if own && !field[j].1 && r.depth[j] > 0.0 && r.depth[j] < depth * 0.98 {
                        continue;
                    }
                    put(i, j, part * share);
                }
            }
        }
    };
    let add = |out: &mut Part, i: usize, part: f32| {
        for (o, c) in out.iter_mut().zip(light[i]) {
            *o += c * part;
        }
        out[3] += part;
    };
    let any = |own: bool| field.iter().any(|(v, o)| *o == own && moving(*v));
    let (world, things) = (any(false), any(true));
    if !world && !things {
        return;
    }
    // The world, also behind what moves. Its nearest part has the share it has, and the rest
    // is what lies behind that.
    let mut front = vec![[0.0f32; 4]; w * h];
    let mut under = vec![[0.0f32; 4]; w * h];
    if world {
        let far = |i: usize| match r.depth[i] {
            d if d > 0.0 => d,
            _ => f32::INFINITY,
        };
        let mut nearest = vec![f32::INFINITY; w * h];
        spread(false, &mut |i, j, _| nearest[j] = nearest[j].min(far(i)));
        spread(false, &mut |i, j, part| {
            let ahead = far(i) <= nearest[j] * 1.1;
            add(if ahead { &mut front[j] } else { &mut under[j] }, i, part);
        });
    } else {
        for (i, (_, own)) in field.iter().enumerate() {
            if !own {
                add(&mut under[i], i, 1.0);
            }
        }
    }
    for p in &mut under {
        // Thinner than this it says too little.
        if p[3] < 0.05 {
            *p = [0.0; 4];
        } else {
            *p = p.map(|v| v / p[3]);
        }
    }
    let known: Vec<f32> = under.iter().map(|p| p[3]).collect();
    if known.contains(&0.0) {
        fill(&mut under, &known, w, h);
    }
    for (i, (u, f)) in under.iter_mut().zip(&front).enumerate() {
        // Nothing else reaches here, or part of what does is beyond the picture's edge.
        let ([vx, vy], x, y) = (field[i].0, (i % w) as f32, (i / w) as f32);
        let beyond =
            |at: f32, v: f32, n: usize| at < v.abs() / 2.0 || at + v.abs() / 2.0 > n as f32 - 1.0;
        let alone = f[3] > 0.95 || known[i] == 0.0 && (beyond(x, vx, w) || beyond(y, vy, h));
        if alone && f[3] > 0.0 {
            *u = f.map(|v| v / f[3]);
        }
    }
    let mut over = vec![[0.0f32; 4]; w * h];
    spread(true, &mut |i, j, part| add(&mut over[j], i, part));
    for (((l, u), f), o) in light.iter_mut().zip(&under).zip(&front).zip(&over) {
        *l = [u[0], u[1], u[2]];
        for part in [f, o] {
            let full = part[3].max(1.0);
            let behind = 1.0 - part[3] / full;
            for k in 0..3 {
                l[k] = part[k] / full + l[k] * behind;
            }
        }
    }
}

/// Give places that are not `known` (0) what is around them: averages of ever larger areas.
fn fill<const N: usize>(v: &mut [[f32; N]], known: &[f32], w: usize, h: usize) {
    if w <= 1 && h <= 1 {
        return;
    }
    let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
    let mut small = vec![[0.0f32; N]; cw * ch];
    let mut sum = vec![0.0f32; cw * ch];
    for (i, (p, k)) in v.iter().zip(known).enumerate() {
        if *k > 0.0 {
            let j = (i / w / 2) * cw + (i % w) / 2;
            for (s, p) in small[j].iter_mut().zip(p) {
                *s += p * k;
            }
            sum[j] += k;
        }
    }
    for (s, n) in small.iter_mut().zip(&mut sum) {
        if *n > 0.0 {
            *s = s.map(|v| v / *n);
            *n = 1.0;
        }
    }
    if sum.contains(&0.0) {
        fill(&mut small, &sum, cw, ch);
    }
    for (i, (p, k)) in v.iter_mut().zip(known).enumerate() {
        if *k > 0.0 {
            continue;
        }
        let at = |x: usize, n: usize| {
            let x = ((x as f32 + 0.5) / 2.0 - 0.5).clamp(0.0, n as f32 - 1.0);
            let a = x as usize;
            (a, (a + 1).min(n - 1), x - a as f32)
        };
        let ((x0, x1, fx), (y0, y1, fy)) = (at(i % w, cw), at(i / w, ch));
        for (c, p) in p.iter_mut().enumerate() {
            let g = |x: usize, y: usize| small[y * cw + x][c];
            let top = g(x0, y0) * (1.0 - fx) + g(x1, y0) * fx;
            let low = g(x0, y1) * (1.0 - fx) + g(x1, y1) * fx;
            *p = top * (1.0 - fy) + low * fy;
        }
    }
}

/// Rows of a disc: how far down, from where to where, and what each pixel of it gets.
type Disc = Vec<(isize, f32, f32, f32)>;

/// Discs are made for every eighth of a pixel.
const FINE: f32 = 8.0;

/// `flip`: upside down, as things in front of the focus are.
fn shaped(radius: f32, shape: &Shape, flip: bool) -> Disc {
    if *shape == Shape::default() {
        return disc(radius);
    }
    // Several lines through each pixel, for smooth edges.
    let fine = if radius < 24.0 { 4 } else { 2 };
    let reach = (radius * shape.reach()).ceil() as isize;
    let sign = if flip { -1.0 } else { 1.0 };
    let mut rows: Disc = Vec::new();
    for dy in -reach..=reach {
        for k in 0..fine {
            let y = dy as f32 + (k as f32 + 0.5) / fine as f32 - 0.5;
            // Down in the picture is up on the lens, and a point behind the focus shows the
            // opening as it is.
            if let Some((a, b)) = shape.row(radius, -y * sign) {
                rows.push((dy, (a * sign).min(b * sign), (a * sign).max(b * sign), 1.0));
            }
        }
    }
    if rows.is_empty() {
        return disc(radius);
    }
    let sum: f32 = rows.iter().map(|(_, a, b, k)| (b - a + 1.0) * k).sum();
    rows.iter_mut().for_each(|r| r.3 /= sum);
    rows
}

fn disc(radius: f32) -> Disc {
    let reach = (radius + 0.5).floor() as isize;
    let mut rows: Disc = (-reach..=reach)
        .map(|dy| {
            let d = dy as f32;
            let half = (radius * radius - d * d).max(0.0).sqrt();
            (dy, -half, half, (radius + 0.5 - d.abs()).clamp(0.0, 1.0))
        })
        .collect();
    let sum: f32 = rows.iter().map(|(_, a, b, k)| (b - a + 1.0) * k).sum();
    rows.iter_mut().for_each(|r| r.3 /= sum);
    rows
}

/// Edges between layers, by radius in pixels.
const LAYERS: [f32; 12] = [
    0.5,
    1.2,
    2.2,
    4.0,
    7.0,
    11.0,
    17.0,
    27.0,
    43.0,
    70.0,
    110.0,
    f32::INFINITY,
];

/// Spread each pixel over its disc, layer on layer from the back.
fn defocus(light: &mut [[f32; 3]], r: &Readback, lens: &Lens) {
    let (w, h) = (r.w as usize, r.h as usize);
    let most = MAX_RADIUS * h as f32;
    let radius: Vec<f32> = r
        .depth
        .iter()
        .map(|d| (lens.radius(f64::from(*d)) as f32 * h as f32).clamp(-most, most))
        .collect();
    let widest = radius.iter().fold(0.0f32, |a, r| a.max(r.abs()));
    if widest < LAYERS[0] {
        return;
    }
    // Beyond the edges the picture goes on as it is there.
    let pad = (widest * lens.shape.reach()).ceil() as usize + 1;
    let (pw, ph) = (w + 2 * pad, h + 2 * pad);
    let inside = |i: usize| {
        let x = (i % pw).saturating_sub(pad).min(w - 1);
        let y = (i / pw).saturating_sub(pad).min(h - 1);
        y * w + x
    };
    // 0 is sharp, above 0 lies behind that and below 0 in front.
    let layer: Vec<i8> = radius
        .iter()
        .map(|r| {
            let k = LAYERS.iter().take_while(|e| r.abs() >= **e).count() as i8;
            if *r < 0.0 {
                -k
            } else {
                k
            }
        })
        .collect();
    let discs = [false, true].map(|front| -> Vec<Disc> {
        (0..=(widest * FINE) as usize + 1)
            .map(|k| shaped(k as f32 / FINE, &lens.shape, front))
            .collect()
    });
    let mut out = vec![[0.0f32; 3]; w * h];
    let mut first = true;
    for now in (-(LAYERS.len() as i8)..=LAYERS.len() as i8).rev() {
        if !layer.contains(&now) {
            continue;
        }
        // How much of this layer is where, with its radius; hidden places as next to them.
        let known: Vec<f32> = (0..pw * ph)
            .map(|i| f32::from(u8::from(layer[inside(i)] >= now)))
            .collect();
        let mut parts: Vec<[f32; 5]> = (0..pw * ph)
            .map(|i| {
                let j = inside(i);
                if layer[j] == now {
                    let c = light[j];
                    [c[0], c[1], c[2], 1.0, radius[j].abs()]
                } else {
                    [0.0; 5]
                }
            })
            .collect();
        let nearer = radius
            .iter()
            .zip(&layer)
            .filter(|(_, l)| **l < now)
            .fold(0.0f32, |a, (r, _)| a.max(r.abs()));
        let own = radius
            .iter()
            .zip(&layer)
            .filter(|(_, l)| **l == now)
            .fold(0.0f32, |a, (r, _)| a.max(r.abs()));
        if known.contains(&0.0) {
            let reach = nearer + own + 2.0;
            for (i, from) in nearest(&known, pw, ph).into_iter().enumerate() {
                let (dx, dy) = ((i % pw).abs_diff(from % pw), (i / pw).abs_diff(from / pw));
                if known[i] == 0.0 && (dx as f32).hypot(dy as f32) <= reach {
                    parts[i] = parts[from];
                }
            }
        }
        let spread = splat(&parts, &discs[usize::from(now < 0)], [pw, ph], pad, [w, h]);
        for (o, s) in out.iter_mut().zip(&spread) {
            // Nothing is behind the last layer.
            let full = if first && s[3] > 1e-6 {
                s[3]
            } else {
                s[3].max(1.0)
            };
            let behind = 1.0 - s[3] / full;
            for k in 0..3 {
                o[k] = o[k] * behind + s[k] / full;
            }
        }
        first = false;
    }
    light.copy_from_slice(&out);
}

/// The known place next to every place, near enough: found by handing on what the neighbours
/// have, down and then up. An average would let bright spots shine far under what hides them.
fn nearest(known: &[f32], w: usize, h: usize) -> Vec<usize> {
    let mut from: Vec<usize> = (0..w * h)
        .map(|i| if known[i] > 0.0 { i } else { usize::MAX })
        .collect();
    let far = |i: usize, from: usize| {
        if from == usize::MAX {
            return usize::MAX;
        }
        (i % w).abs_diff(from % w).pow(2) + (i / w).abs_diff(from / w).pow(2)
    };
    for down in [true, false] {
        for k in 0..h {
            let y = if down { k } else { h - 1 - k };
            let before = if down { y.checked_sub(1) } else { Some(y + 1) };
            let before = before.filter(|y| *y < h);
            for right in [true, false] {
                for k in 0..w {
                    let x = if right { k } else { w - 1 - k };
                    let i = y * w + x;
                    let mut best = (far(i, from[i]), from[i]);
                    let mut ask = |j: usize| best = best.min((far(i, from[j]), from[j]));
                    if let Some(y) = before {
                        ask(y * w + x);
                        ask(y * w + x.saturating_sub(1));
                        ask(y * w + (x + 1).min(w - 1));
                    }
                    ask(if right {
                        y * w + x.saturating_sub(1)
                    } else {
                        y * w + (x + 1).min(w - 1)
                    });
                    from[i] = best.1;
                }
            }
        }
    }
    from.iter()
        .enumerate()
        .map(|(i, f)| if *f == usize::MAX { i } else { *f })
        .collect()
}

/// The parts, each spread over the disc of its radius, without the border.
fn splat(
    parts: &[[f32; 5]],
    discs: &[Disc],
    [pw, ph]: [usize; 2],
    pad: usize,
    [w, h]: [usize; 2],
) -> Vec<Part> {
    let mut out = vec![[0.0f32; 4]; w * h];
    let band = h.div_ceil(16);
    let mut bands: Vec<_> = out.chunks_mut(w * band).enumerate().collect();
    par::for_each(&mut bands, |(k, out)| {
        let first = pad + *k * band;
        let rows = out.len() / w;
        // Changes from one pixel to the next: a row of a disc is one up and one down.
        let wide = pw + 2 * pad + 4;
        let mut edges = vec![[0.0f32; 4]; wide * rows];
        for y in first.saturating_sub(pad + 1)..(first + rows + pad + 1).min(ph) {
            for x in 0..pw {
                let p = &parts[y * pw + x];
                if p[3] <= 1e-4 {
                    continue;
                }
                // The radius was filled in with the share of the layer.
                let r = p[4] / p[3];
                let mut row = |dy: isize, a: f32, b: f32, k: f32| {
                    let at = y as isize + dy - first as isize;
                    if at < 0 || at as usize >= rows {
                        return;
                    }
                    let line = &mut edges[at as usize * wide..][..wide];
                    let from = (x + pad) as f32 + a;
                    let to = (x + pad) as f32 + b + 1.0;
                    for (e, sign) in [(from, k), (to, -k)] {
                        let i = e as usize;
                        let f = e - i as f32;
                        for c in 0..4 {
                            line[i][c] += p[c] * sign * (1.0 - f);
                            line[i + 1][c] += p[c] * sign * f;
                        }
                    }
                };
                if r < LAYERS[0] {
                    row(0, 0.0, 0.0, 1.0);
                } else {
                    let disc = &discs[((r * FINE + 0.5) as usize).min(discs.len() - 1)];
                    for (dy, a, b, k) in disc {
                        row(*dy, *a, *b, *k);
                    }
                }
            }
        }
        for (line, out) in edges.chunks_exact(wide).zip(out.chunks_exact_mut(w)) {
            let mut sum = [0.0f32; 4];
            for (x, e) in line.iter().enumerate() {
                for c in 0..4 {
                    sum[c] += e[c];
                }
                if x >= 2 * pad && x < 2 * pad + w {
                    out[x - 2 * pad] = sum.map(|v| v.max(0.0));
                }
            }
        }
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture(w: u32, h: u32, at: impl Fn(u32, u32) -> (u8, f32, u32)) -> Readback {
        let mut r = Readback {
            layers: Vec::new(),
            w,
            h,
            color: Vec::new(),
            ids: Vec::new(),
            depth: Vec::new(),
        };
        for y in 0..h {
            for x in 0..w {
                let (c, d, id) = at(x, y);
                r.color.extend([c, c, c, 255]);
                r.depth.push(d);
                r.ids.push(id);
            }
        }
        r
    }

    fn red(r: &Readback, x: u32, y: u32) -> u8 {
        r.color[((y * r.w + x) * 4) as usize]
    }

    const LENS: Lens = Lens {
        tan_v: 0.36,
        focus: 1.0,
        shift: 0.0,
        f_stop: 2.0,
        shape: Shape {
            blades: 0,
            turn: 0.0,
            squeeze: 1.0,
        },
    };

    #[test]
    fn the_lens_is_sharp_at_its_focus() {
        assert!(LENS.radius(1.0).abs() < 1e-12);
        assert!(LENS.radius(0.5) < 0.0 && LENS.radius(3.0) > 0.0);
        // Farthest away the disc is the largest behind the focus.
        assert!(LENS.radius(0.0) > LENS.radius(1000.0));
        // 33 mm at f/2, 1 m away: 16.7 mm of glass over a picture 0.72 m high.
        assert!((LENS.radius(0.0) - 0.01157).abs() < 1e-4);
    }

    #[test]
    fn an_even_picture_stays_and_an_edge_in_focus_stays_sharp() {
        // Slanted from near to far, all one grey.
        let mut r = picture(160, 120, |x, _| (120, 0.3 + x as f32 * 0.05, 1));
        apply(
            &mut r,
            Some(Lens {
                shift: 0.0,
                f_stop: 0.2,
                ..LENS
            }),
            None,
            Tonemap::Agx,
            &[],
        );
        for (i, c) in r.color.chunks(4).enumerate() {
            assert!(c[0].abs_diff(120) <= 1, "{i}: {}", c[0]);
        }
        // A bright thing in focus before a dark, blurred wall with a bright half.
        let mut r = picture(160, 120, |x, _| match x {
            0..=39 => (200, 1.0, 1),
            40..=99 => (10, 50.0, 2),
            _ => (220, 50.0, 2),
        });
        apply(
            &mut r,
            Some(Lens {
                shift: 0.0,
                f_stop: 0.4,
                ..LENS
            }),
            None,
            Tonemap::Aces,
            &[],
        );
        assert!(red(&r, 39, 60).abs_diff(200) <= 1);
        assert!(red(&r, 40, 60) <= 12, "{}", red(&r, 40, 60));
        let soft = red(&r, 97, 60);
        assert!((30..200).contains(&soft), "{soft}");
        assert!(red(&r, 0, 0) == 200 && red(&r, 159, 119) >= 219);
    }

    #[test]
    fn a_blurred_thing_in_front_lets_the_wall_through_at_its_edge() {
        let mut r = picture(
            160,
            120,
            |x, _| {
                if x < 60 {
                    (230, 0.4, 1)
                } else {
                    (60, 1.0, 2)
                }
            },
        );
        apply(
            &mut r,
            Some(Lens {
                shift: 0.0,
                f_stop: 0.6,
                ..LENS
            }),
            None,
            Tonemap::Neutral,
            &[],
        );
        let row: Vec<u8> = (30..90).map(|x| red(&r, x, 60)).collect();
        assert!(row.windows(2).all(|w| w[1] <= w[0] + 1), "{row:?}");
        assert!((70..225).contains(&red(&r, 57, 60)) && (62..225).contains(&red(&r, 62, 60)));
    }

    #[test]
    fn a_lamp_does_not_shine_under_what_is_in_front() {
        // A dark sky with a lamp over a table that comes nearer, all but black.
        let mut r = picture(160, 120, |x, y| match y {
            0..=59 if (70..80).contains(&x) && (40..50).contains(&y) => (255, 6.0, 1),
            0..=59 => (20, 0.0, 0),
            _ => (15, 100.0 / (y as f32 - 40.0), 2),
        });
        apply(
            &mut r,
            Some(Lens {
                shift: 0.0,
                f_stop: 0.7,
                ..LENS
            }),
            None,
            Tonemap::Agx,
            &[],
        );
        for y in 50..120 {
            let v = red(&r, 20, y);
            assert!((14..=21).contains(&v), "{y}: {v}");
        }
    }

    #[test]
    fn a_point_of_light_becomes_a_disc() {
        let mut r = picture(200, 200, |x, y| {
            (if (x, y) == (100, 100) { 255 } else { 0 }, 0.0, 0)
        });
        let lens = Lens {
            shift: 0.0,
            f_stop: 0.25,
            ..LENS
        };
        let radius = (lens.radius(0.0) * 200.0) as u32;
        assert!((15..=20).contains(&radius), "{radius}");
        apply(&mut r, Some(lens), None, Tonemap::Aces, &[]);
        let middle = red(&r, 100, 100);
        assert!(middle > 5);
        assert!(red(&r, 100 + radius - 2, 100).abs_diff(middle) <= 1);
        assert_eq!(red(&r, 100 + radius + 2, 100), 0);
    }

    #[test]
    fn a_moving_camera_leaves_an_even_wall_as_it_is() {
        let mut r = picture(160, 120, |_, _| (120, 3.0, 1));
        // Turned and carried on a little.
        let project = DMat4::perspective_rh(0.7, 160.0 / 120.0, 0.1, 100.0);
        let view = |t: f64| {
            let eye = DVec3::new(t * 0.2, 0.0, t * 0.3);
            let view = DMat4::look_to_rh(eye, DVec3::new(t * 0.1, 0.0, -1.0), DVec3::Y);
            (project * view, -view.row(2))
        };
        let (to, along) = view(0.0);
        let moves = Moves {
            movers: Vec::new(),
            camera: Some((to.inverse(), along, [view(-0.5), view(0.5)])),
        };
        let far = moves.field(&r)[60 * 160 + 80].0[0].abs();
        assert!(far > 10.0, "{far}");
        apply(&mut r, None, Some(&moves), Tonemap::Aces, &[]);
        for (i, c) in r.color.chunks(4).enumerate() {
            assert!(c[0].abs_diff(120) <= 1, "{} {}: {}", i % 160, i / 160, c[0]);
        }
    }

    #[test]
    fn a_thing_that_moves_smears_and_the_wall_behind_it_stays() {
        let square = |x: u32, y: u32| (60..80).contains(&x) && (50..70).contains(&y);
        let mut r = picture(160, 120, |x, y| {
            if square(x, y) {
                (240, 2.0, 1)
            } else if x > 84 && x < 90 {
                (128, 1.0, 3)
            } else {
                (30, 5.0, 2)
            }
        });
        let moves = Moves {
            movers: vec![Mover {
                id: 1,
                triangles: vec![[0, 1, 2], [0, 2, 3]],
                middle: vec![
                    [60.0, 50.0, 2.0],
                    [80.0, 50.0, 2.0],
                    [80.0, 70.0, 2.0],
                    [60.0, 70.0, 2.0],
                ],
                travel: vec![[20.0, 0.0]; 4],
            }],
            camera: None,
        };
        apply(&mut r, None, Some(&moves), Tonemap::Neutral, &[]);
        // Full only where it always is; less and less to both sides.
        assert!(red(&r, 70, 60) > 225, "{}", red(&r, 70, 60));
        let (near, far) = (red(&r, 62, 60), red(&r, 53, 60));
        assert!(near > far && far > 30, "{near} {far}");
        assert_eq!(red(&r, 45, 60), 30);
        assert_eq!(red(&r, 70, 48), 30);
        // It goes on behind the post.
        assert_eq!(red(&r, 86, 60), 128);
    }
}
