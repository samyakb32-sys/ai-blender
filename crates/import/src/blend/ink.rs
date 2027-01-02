//! Drawings (grease pencil): strokes of a pen with its pressure, and areas of colour, in layers
//! that change from drawing to drawing. What lies flat becomes ribbons one over the other, as
//! they were drawn; lines in space become round.

use super::file::At;
use super::mesh::{self, On};
use super::pose::square;
use engine3d_geometry::extrude::{self, Region};
use engine3d_geometry::flat::Area;
use engine3d_geometry::{Face, Mesh};
use glam::{DMat4, DQuat, DVec2, DVec3, DVec4, EulerRot};
use std::collections::BTreeMap;
use std::f64::consts::{PI, TAU};

/// Most points of one stroke.
const MOST: usize = 200_000;

/// One layer, with its drawings and when each begins.
pub struct Layer<'a> {
    pub parent: Option<At<'a>>,
    /// Its place as seen from the thing, or from the parent.
    pub place: DMat4,
    pub frames: Vec<(f64, Vec<Stroke>)>,
}

/// What to draw with.
#[derive(Clone, Debug, PartialEq)]
pub struct Paint {
    pub color: [f64; 4],
    /// Whether lamps shine on it; else it is as bright as it was painted.
    pub lit: bool,
    pub name: String,
}

#[derive(Clone, Debug)]
pub struct Stroke {
    p: Vec<DVec3>,
    /// Half its width at each point.
    r: Vec<f64>,
    closed: bool,
    /// Cut off straight at its start and its end.
    cut: [bool; 2],
    /// Only a dot (1) or a square (2) at each point.
    dots: i64,
    line: Option<Paint>,
    fill: Option<Paint>,
    /// Outlines with the same number are one area.
    area: i64,
    layer: usize,
}

/// What a material says of lines and areas.
struct Style {
    name: String,
    line: [f64; 4],
    fill: [f64; 4],
    shows: [bool; 2],
    dots: i64,
}

fn style(m: Option<&At>, warn: &mut Vec<String>) -> Style {
    let mut out = Style {
        name: "ink".into(),
        line: [0.0, 0.0, 0.0, 1.0],
        fill: [0.5, 0.5, 0.5, 1.0],
        shows: [true, false],
        dots: 0,
    };
    let Some(m) = m else { return out };
    out.name = m.name();
    let Some(s) = m.go("gp_style") else {
        return out;
    };
    let flag = s.n("flag");
    (out.line, out.fill) = (s.v("stroke_rgba"), s.v("fill_rgba"));
    if s.n("fill_style") == 1 {
        let to = DVec4::from_array(s.v("mix_rgba"));
        out.fill = DVec4::from_array(out.fill).lerp(to, 0.5).to_array();
        warn.push("its colour gradients are one colour here".into());
    }
    if s.n("stroke_style") == 1 || s.n("fill_style") == 2 {
        warn.push("the pictures on its strokes were left out; they are of one colour".into());
    }
    out.shows = [flag & 256 != 0, flag & 512 != 0];
    if flag & 2 != 0 {
        // Hidden.
        (out.line[3], out.fill[3]) = (0.0, 0.0);
    }
    out.dots = s.n("mode").clamp(0, 2);
    out
}

/// A colour with another over it.
fn over(under: [f64; 4], [r, g, b, a]: [f64; 4]) -> [f64; 4] {
    let [x, y, z, w] = under;
    let c = DVec3::new(x, y, z).lerp(DVec3::new(r, g, b), a.clamp(0.0, 1.0));
    [c.x, c.y, c.z, w]
}

fn place(l: &At, at: &str) -> DMat4 {
    let [x, y, z] = l.v::<3>("rotation");
    DMat4::from_scale_rotation_translation(
        DVec3::from_array(l.v("scale")),
        DQuat::from_euler(EulerRot::ZYX, z, y, x),
        DVec3::from_array(l.v(at)),
    )
}

/// The layers of a drawing that are to be seen, the lowest first.
pub fn layers<'a>(
    data: &At<'a>,
    slots: &[Option<At<'a>>],
    lit: bool,
    warn: &mut Vec<String>,
) -> Vec<Layer<'a>> {
    let styles: Vec<Style> = slots.iter().map(|m| style(m.as_ref(), warn)).collect();
    let plain = style(None, warn);
    let of = |i: i64| {
        let i = usize::try_from(i).ok();
        i.and_then(|i| styles.get(i)).unwrap_or(&plain)
    };
    let mut out = if data.has("drawing_array_size") {
        newer(data, &of, lit, warn)
    } else {
        older(data, &of, lit, warn)
    };
    out.retain(|l| l.place.is_finite() && !l.frames.is_empty());
    for l in &mut out {
        l.frames.sort_by(|a, b| a.0.total_cmp(&b.0));
    }
    out
}

/// What goes for all strokes of a layer.
struct Over {
    opacity: f64,
    tint: [f64; 4],
    lit: bool,
}

impl Over {
    fn paint(&self, s: &Style, color: [f64; 4], own: [f64; 4], opacity: f64) -> Option<Paint> {
        let mut color = over(over(color, own), self.tint);
        color[3] = (color[3] * opacity * self.opacity).clamp(0.0, 1.0);
        // In steps, so that every stroke does not need a material of its own.
        color[3] = (color[3] * 20.0).round() / 20.0;
        (color[3] > 0.0 && color.iter().all(|c| c.is_finite())).then(|| Paint {
            color,
            lit: self.lit,
            name: s.name.clone(),
        })
    }
}

/// Drawings up to Blender 4.2.
fn older<'a, 's>(
    data: &At<'a>,
    style: &dyn Fn(i64) -> &'s Style,
    lit: bool,
    warn: &mut Vec<String>,
) -> Vec<Layer<'a>> {
    let pixel = data.f("pixfactor").max(0.0) / 2000.0;
    if data.n("flag") & (1 << 15) != 0 {
        warn.push("its lines are as wide on every screen; here they have a width in space".into());
    }
    let mut out = Vec::new();
    for l in data.list("layers") {
        if l.n("flag") & 1 != 0 {
            continue;
        }
        let whole = Over {
            opacity: l.f("opacity"),
            tint: l.v("tintcolor"),
            lit: lit && l.n("flag") & (1 << 11) != 0,
        };
        let parent = l.go("parent");
        let held = parent.map(|_| square(&l, "inverse"));
        let mut frames = Vec::new();
        for f in l.list("frames") {
            let mut strokes = Vec::new();
            for s in f.list("strokes") {
                let n = s.n("totpoints").max(0) as usize;
                let points = s.many("points", "bGPDspoint", n.min(MOST));
                if points.is_empty() {
                    continue;
                }
                let wide = s.f("thickness") + l.f("line_change");
                let many = points.len() as f64;
                let strength = points.iter().map(|p| p.f("strength")).sum::<f64>() / many;
                let own: DVec4 = points
                    .iter()
                    .map(|p| DVec4::from_array(p.v("vert_color")))
                    .sum();
                let st = style(s.n("mat_nr"));
                let paint =
                    |on: bool, c, own, o| on.then_some(c).and_then(|c| whole.paint(st, c, own, o));
                strokes.push(Stroke {
                    p: points
                        .iter()
                        .map(|p| DVec3::new(p.f("x"), p.f("y"), p.f("z")))
                        .collect(),
                    r: points
                        .iter()
                        .map(|p| (wide * p.f("pressure") * pixel).max(0.0))
                        .collect(),
                    closed: s.n("flag") & 128 != 0,
                    cut: [0, 1].map(|i| s.nth("caps", i) == 1.0),
                    dots: st.dots,
                    line: paint(st.shows[0], st.line, (own / many).to_array(), strength),
                    fill: paint(
                        st.shows[1],
                        st.fill,
                        s.v("vert_color_fill"),
                        s.f("fill_opacity_fac"),
                    ),
                    area: 0,
                    layer: 0,
                });
            }
            frames.push((f.f("framenum"), strokes));
        }
        out.push(Layer {
            parent,
            place: held.unwrap_or(DMat4::IDENTITY) * place(&l, "location"),
            frames,
        });
    }
    out
}

/// The numbers that a drawing has for each of its layers.
fn by_layer(data: &At, name: &str, wide: usize) -> Vec<f64> {
    let Some(store) = data.sub("attribute_storage") else {
        return Vec::new();
    };
    let n = store.n("dna_attributes_num").max(0) as usize;
    let all = store.many("dna_attributes", "Attribute", n);
    let Some(a) = all.iter().find(|a| a.text("name") == name) else {
        return Vec::new();
    };
    match a.n("storage_type") {
        0 => a
            .go_typed("data", "AttributeArray")
            .map(|d| d.numbers("data", "float")),
        // The same for all.
        _ => a.go_typed("data", "AttributeSingle").map(|d| {
            let v = d.numbers("data", "float");
            v[..wide.min(v.len())].repeat(64)
        }),
    }
    .unwrap_or_default()
}

/// Drawings from Blender 4.3 on.
fn newer<'a, 's>(
    data: &At<'a>,
    style: &dyn Fn(i64) -> &'s Style,
    lit: bool,
    warn: &mut Vec<String>,
) -> Vec<Layer<'a>> {
    let drawings = data.row(
        "drawing_array",
        data.n("drawing_array_size").max(0) as usize,
    );
    let (tints, grows) = (
        by_layer(data, "tint_color", 4),
        by_layer(data, "radius_offset", 1),
    );
    // The layers in groups, one in the other.
    let mut flat = Vec::new();
    let mut open: Vec<(At<'a>, bool)> = data
        .go("root_group_ptr")
        .map(|g| (g, true))
        .into_iter()
        .collect();
    while let Some((l, shows)) = open.pop() {
        let Some(head) = l.sub("base") else { continue };
        let shows = shows && head.n("flag") & 1 == 0;
        if l.has("children") {
            open.extend(l.list("children").into_iter().rev().map(|c| (c, shows)));
        } else {
            flat.push((l, head, shows));
        }
        if flat.len() + open.len() > 100_000 {
            break;
        }
    }
    let mut out = Vec::new();
    for (i, (l, head, shows)) in flat.into_iter().enumerate() {
        let Some(kept) = l.sub("frames_storage").filter(|_| shows) else {
            continue;
        };
        let n = kept.n("size").max(0) as usize;
        let keys = kept.numbers("keys", "int");
        let values = kept.many("values", "GreasePencilFrame", n);
        let whole = Over {
            opacity: l.f("opacity"),
            tint: [0, 1, 2, 3].map(|k| tints.get(i * 4 + k).copied().unwrap_or(0.0)),
            lit: lit && head.n("flag") & 16 != 0,
        };
        let grow = grows.get(i).copied().unwrap_or(0.0);
        let mut frames = Vec::new();
        for (key, v) in keys.iter().zip(&values) {
            let drawing = usize::try_from(v.n("drawing_index")).ok();
            let drawing = drawing.and_then(|i| drawings.get(i).copied().flatten());
            let made = drawing.map(|d| strokes(&d, style, &whole, grow, warn));
            frames.push((*key, made.unwrap_or_default()));
        }
        let parent = l.go("parent");
        let held = parent.map(|_| square(&l, "parentinv"));
        out.push(Layer {
            parent,
            place: held.unwrap_or(DMat4::IDENTITY) * place(&l, "translation"),
            frames,
        });
    }
    out
}

fn strokes<'s>(
    drawing: &At,
    style: &dyn Fn(i64) -> &'s Style,
    whole: &Over,
    grow: f64,
    warn: &mut Vec<String>,
) -> Vec<Stroke> {
    let Some(of) = drawing.sub("geometry") else {
        return Vec::new();
    };
    let Some((lines, _)) = mesh::loose(drawing) else {
        return Vec::new();
    };
    let read = |on, name: &str, kind: &str| mesh::layer(&of, on, Some(name), &[kind]).map(|v| v.0);
    let radius = read(On::Point, "radius", "float1");
    let strength = read(On::Point, "opacity", "float1");
    let color = read(On::Point, "vertex_color", "float4");
    let (fill_color, fill_opacity) = (
        read(On::Curve, "fill_color", "float4"),
        read(On::Curve, "fill_opacity", "float1"),
    );
    let material = read(On::Curve, "material_index", "int1");
    let caps = ["start_cap", "end_cap"].map(|n| read(On::Curve, n, "int8_t1"));
    let hides = read(On::Curve, "hide_stroke", "bool1");
    let areas = read(On::Curve, "fill_id", "int1");
    // Since 5.2 each stroke says what it shows, not its material.
    let own = hides.is_some() || areas.is_some() || of.version() >= 502;
    if read(On::Curve, "curve_type", "int8_t1").is_some_and(|t| t.iter().any(|t| *t != 1.0)) {
        warn.push("its curved strokes go straight from point to point".into());
    }
    let one = |v: &Option<Vec<f64>>, i: usize, or: f64| {
        v.as_ref().and_then(|v| v.get(i)).copied().unwrap_or(or)
    };
    let four = |v: &Option<Vec<f64>>, i: usize| [0, 1, 2, 3].map(|k| one(v, i * 4 + k, 0.0));
    let (mut out, mut from) = (Vec::new(), 0);
    for (i, n) in lines.n.iter().enumerate() {
        let on = from..from + n;
        from += n;
        if *n == 0 || *n > MOST {
            continue;
        }
        let many = *n as f64;
        let st = style(one(&material, i, 0.0) as i64);
        let area = one(&areas, i, 0.0) as i64;
        let shows = match own {
            true => [one(&hides, i, 0.0) == 0.0, area != 0],
            false => st.shows,
        };
        let tint: DVec4 = on.clone().map(|k| DVec4::from_array(four(&color, k))).sum();
        let firm = on.clone().map(|k| one(&strength, k, 1.0)).sum::<f64>() / many;
        let line = shows[0].then_some(st.line);
        let fill = shows[1].then_some(st.fill);
        out.push(Stroke {
            p: lines.p[on.clone()].to_vec(),
            r: on
                .map(|k| (one(&radius, k, 0.01) + grow).max(0.0))
                .collect(),
            closed: lines.closed.get(i).copied().unwrap_or(false),
            cut: [0, 1].map(|e| one(&caps[e], i, 0.0) == 1.0),
            dots: st.dots,
            line: line.and_then(|c| whole.paint(st, c, (tint / many).to_array(), firm)),
            fill: fill
                .and_then(|c| whole.paint(st, c, four(&fill_color, i), one(&fill_opacity, i, 1.0))),
            area,
            layer: 0,
        });
    }
    out
}

/// A stroke moved, of a layer with that number.
pub fn moved(s: &Stroke, m: &DMat4, layer: usize) -> Stroke {
    let grow = m.determinant().abs().cbrt();
    let mut s = s.clone();
    s.p.iter_mut().for_each(|p| *p = m.transform_point3(*p));
    s.r.iter_mut().for_each(|r| *r *= grow);
    s.layer = layer;
    s
}

/// The plane that lies best through points: its middle and its normal. Where several do, the
/// one that faces a way.
fn plane(p: &[DVec3], facing: DVec3) -> (DVec3, DVec3) {
    let mid = p.iter().sum::<DVec3>() / p.len().max(1) as f64;
    let mut c = [DVec3::ZERO; 3];
    for q in p {
        let d = *q - mid;
        for (k, c) in c.iter_mut().enumerate() {
            *c += d * d[k];
        }
    }
    // What is left of a direction when what the points stretch along is taken away again and again.
    let most = c[0].x + c[1].y + c[2].z;
    let mut n = facing.normalize_or(DVec3::NEG_Y);
    if most > 0.0 {
        let side = n.any_orthonormal_vector() * 1e-3;
        n += side + n.cross(side) * 0.7;
        for _ in 0..400 {
            let by = DVec3::new(c[0].dot(n), c[1].dot(n), c[2].dot(n)) / most;
            n = (n - by).normalize_or(DVec3::NEG_Y);
        }
    }
    (mid, if n.dot(facing) < 0.0 { -n } else { n })
}

/// A plane with two directions in it.
struct Page {
    mid: DVec3,
    x: DVec3,
    y: DVec3,
    n: DVec3,
}

impl Page {
    fn new(p: &[DVec3], facing: DVec3) -> Page {
        let (mid, n) = plane(p, facing);
        // Level if it can be.
        let x = DVec3::Z.cross(n);
        let x = match x.length() > 1e-3 {
            true => x.normalize(),
            false => (DVec3::X - n * n.x).normalize_or(DVec3::X),
        };
        Page {
            mid,
            x,
            y: n.cross(x),
            n,
        }
    }

    fn on(&self, p: DVec3) -> DVec2 {
        let d = p - self.mid;
        DVec2::new(d.dot(self.x), d.dot(self.y))
    }

    fn off(&self, p: DVec3) -> f64 {
        (p - self.mid).dot(self.n).abs()
    }

    fn back(&self, p: DVec2, high: f64) -> DVec3 {
        self.mid + self.x * p.x + self.y * p.y + self.n * high
    }
}

/// What strokes look like, and their colours: the tag of a face is the number of its colour.
/// `from` is where they are looked at from.
pub fn drawn(all: &[Stroke], from: DVec3) -> (Mesh, Vec<Paint>) {
    let mut out = Sheet::default();
    let seen = all.iter().filter(|s| s.line.is_some() || s.fill.is_some());
    let points: Vec<DVec3> = seen.flat_map(|s| s.p.iter().copied()).collect();
    if points.is_empty() || !points.iter().all(|p| p.is_finite()) {
        return (out.mesh, out.paints);
    }
    let (mut lo, mut hi) = (points[0], points[0]);
    for p in &points {
        (lo, hi) = (lo.min(*p), hi.max(*p));
    }
    let size = (hi - lo).length().max(1e-6);
    let facing = from - (lo + hi) / 2.0;
    let page = Page::new(&points, facing);
    let flat = points.iter().all(|p| page.off(*p) < size * 0.004);
    // As many steps up as colours that come over others.
    let (mut levels, mut last) = (1.0, None);
    for c in all.iter().flat_map(|s| [&s.fill, &s.line]).flatten() {
        levels += f64::from(last.is_some_and(|l| l != c));
        last = Some(c);
    }
    let step = size * (5e-4f64).min(0.03 / levels);
    let (mut level, mut last) = (0.0, None);
    let mut done = BTreeMap::new();
    for (i, s) in all.iter().enumerate() {
        if let Some(c) = &s.fill {
            // Outlines that are one area are filled with the first.
            if s.area == 0 || done.insert((s.layer, s.area), i).is_none() {
                level += f64::from(last.as_ref().is_some_and(|l| l != c));
                last = Some(c.clone());
                let same = |t: &&Stroke| {
                    std::ptr::eq(*t, s) || (s.area != 0 && t.area == s.area && t.layer == s.layer)
                };
                let outlines: Vec<&Stroke> = all.iter().filter(same).collect();
                let own = (!flat).then(|| Page::new(&s.p, facing));
                let on = own.as_ref().unwrap_or(&page);
                let lines: Vec<Vec<DVec2>> = outlines
                    .iter()
                    .filter(|s| s.p.len() > 2)
                    .map(|s| s.p.iter().map(|p| on.on(*p)).collect())
                    .collect();
                let area = Area::new(lines, outlines.len() > 1);
                out.area(&area, on, level * step, size, c);
            }
        }
        let Some(c) = &s.line else { continue };
        level += f64::from(last.as_ref().is_some_and(|l| l != c));
        last = Some(c.clone());
        if flat {
            let at: Vec<DVec2> = s.p.iter().map(|p| page.on(*p)).collect();
            out.area(
                &Area::new(ribbon(s, &at), false),
                &page,
                level * step,
                size,
                c,
            );
        } else if s.dots > 0 {
            let own = Page::new(&s.p, facing);
            let at: Vec<DVec2> = s.p.iter().map(|p| own.on(*p)).collect();
            out.area(
                &Area::new(ribbon(s, &at), false),
                &own,
                level * step,
                size,
                c,
            );
        } else {
            out.tube(s, c);
        }
    }
    (out.mesh, out.paints)
}

/// Pieces that make up a line: one between each two points, and a round one at each.
fn ribbon(s: &Stroke, p: &[DVec2]) -> Vec<Vec<DVec2>> {
    let round = |c: DVec2, r: f64| -> Vec<DVec2> {
        let n = 12;
        let at = |k: i32| c + DVec2::from_angle(TAU * k as f64 / n as f64) * r;
        (0..n).map(at).collect()
    };
    let mut out = Vec::new();
    let n = p.len();
    for i in 0..n {
        let (a, r) = (p[i], s.r[i]);
        if r <= 0.0 {
            continue;
        }
        if s.dots == 2 {
            let side = |x: f64, y: f64| a + DVec2::new(x, y) * r;
            out.push(vec![
                side(-1.0, -1.0),
                side(1.0, -1.0),
                side(1.0, 1.0),
                side(-1.0, 1.0),
            ]);
            continue;
        }
        let end = !s.closed && n > 1 && (i == 0 && s.cut[0] || i == n - 1 && s.cut[1]);
        // A bend so slight that nobody sees a gap needs nothing round.
        let (before, after) = (p[(i + n - 1) % n], p[(i + 1) % n]);
        let inner = s.closed || i > 0 && i + 1 < n;
        let bend = (a - before).angle_to(after - a).abs();
        let slight = inner && a.distance(before).min(a.distance(after)) > 1e-12 && bend < 0.05;
        if s.dots == 1 || !(end || slight) {
            out.push(round(a, r));
        }
    }
    let links = if s.closed { n } else { n.saturating_sub(1) };
    for i in (0..links).filter(|_| s.dots == 0) {
        let j = (i + 1) % n;
        let Some(d) = (p[j] - p[i]).try_normalize() else {
            continue;
        };
        let side = d.perp();
        let (a, b) = (side * s.r[i], side * s.r[j]);
        out.push(vec![p[i] - a, p[j] - b, p[j] + b, p[i] + a]);
    }
    out
}

#[derive(Default)]
struct Sheet {
    mesh: Mesh,
    paints: Vec<Paint>,
}

impl Sheet {
    fn tag(&mut self, c: &Paint) -> Option<String> {
        let i = self.paints.iter().position(|p| p == c).unwrap_or_else(|| {
            self.paints.push(c.clone());
            self.paints.len() - 1
        });
        Some(i.to_string())
    }

    fn area(&mut self, a: &Area, page: &Page, high: f64, size: f64, c: &Paint) {
        let (regions, _): (Vec<Region>, _) = a.regions(size * 1e-5, |p| p);
        let tag = self.tag(c);
        for r in regions {
            let Ok(made) = extrude::extrude(&[r], 1.0, None) else {
                continue;
            };
            let front = |f: &&Face| f.tag.as_deref() == Some("front");
            let mut of = BTreeMap::new();
            for f in made.faces.iter().filter(front) {
                let mut take = |i: &u32| {
                    *of.entry(*i).or_insert_with(|| {
                        let [x, y, _] = made.positions[*i as usize];
                        let p = page.back(DVec2::new(x, y), high);
                        self.mesh.positions.push(p.to_array());
                        self.mesh.positions.len() as u32 - 1
                    })
                };
                let indices: Vec<u32> = f.indices.iter().map(&mut take).collect();
                self.mesh.faces.push(Face {
                    indices,
                    uvs: Vec::new(),
                    tag: tag.clone(),
                });
            }
        }
    }

    /// A line in space, round all along.
    fn tube(&mut self, s: &Stroke, c: &Paint) {
        const SIDES: u32 = 8;
        let mut keep: Vec<usize> = Vec::new();
        for i in 0..s.p.len() {
            if s.r[i] > 0.0
                && keep
                    .last()
                    .is_none_or(|l| s.p[*l].distance(s.p[i]) > s.r[i] * 0.05)
            {
                keep.push(i);
            }
        }
        let (n, tag) = (keep.len(), self.tag(c));
        if n == 0 {
            return;
        }
        let way = |i: usize| {
            let (a, b) = match s.closed && n > 2 {
                true => ((i + n - 1) % n, (i + 1) % n),
                false => (i.saturating_sub(1), (i + 1).min(n - 1)),
            };
            (s.p[keep[b]] - s.p[keep[a]]).normalize_or(DVec3::X)
        };
        let mut x = way(0).any_orthonormal_vector();
        // Each ring: its middle, its way, its first side and its half width.
        let mut rings = Vec::new();
        let round = |x: DVec3, at: DVec3, d: DVec3, r: f64, e: f64| {
            let (s, c) = (PI / 2.0 * e).sin_cos();
            (at + d * r * s, d, x, r * c.max(0.02))
        };
        for (i, k) in keep.iter().enumerate() {
            let (d, r, at) = (way(i), s.r[*k], s.p[*k]);
            x = (x - d * x.dot(d)).normalize_or(d.any_orthonormal_vector());
            if i == 0 && !s.closed {
                rings.extend(
                    [-1.0, -0.6].map(|e| round(x, at, d, r, if s.cut[0] { 0.0 } else { e })),
                );
            }
            rings.push((at, d, x, r));
            if i + 1 == n && !s.closed {
                rings
                    .extend([0.6, 1.0].map(|e| round(x, at, d, r, if s.cut[1] { 0.0 } else { e })));
            }
        }
        let start = self.mesh.positions.len() as u32;
        for (at, d, x, r) in &rings {
            let y = d.cross(*x);
            for k in 0..SIDES {
                let (s, c) = (TAU * f64::from(k) / f64::from(SIDES)).sin_cos();
                self.mesh
                    .positions
                    .push((*at + (*x * c + y * s) * *r).to_array());
            }
        }
        let count = rings.len() as u32;
        let links = if s.closed { count } else { count - 1 };
        let at = |i: u32, k: u32| start + (i % count) * SIDES + k % SIDES;
        let mut face = |indices: Vec<u32>| {
            self.mesh.faces.push(Face {
                uvs: Vec::new(),
                indices,
                tag: tag.clone(),
            });
        };
        for i in 0..links {
            for k in 0..SIDES {
                face(vec![at(i, k), at(i, k + 1), at(i + 1, k + 1), at(i + 1, k)]);
            }
        }
        if !s.closed {
            face((0..SIDES).rev().map(|k| at(0, k)).collect());
            face((0..SIDES).map(|k| at(count - 1, k)).collect());
        }
    }
}
