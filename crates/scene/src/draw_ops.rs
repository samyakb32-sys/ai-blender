//! `drawing.create`: lines by hand, still or drawing themselves.

use std::collections::BTreeMap;
use std::f64::consts::{FRAC_PI_2, TAU};
use std::sync::Arc;

use engine3d_geometry::hand;
use engine3d_geometry::ink::{hatch, trace, Ink, Pen, Trace, PICTURE};
use engine3d_geometry::text;
use engine3d_protocol::{self as p, DrawPen, ErrorCode, ErrorInfo, TextAlign, TrackPath};
use glam::{DQuat, DVec2, DVec3};

use super::super::{attach, finite3, new_id, new_id_at, AssetLoader, Changes, Ctx};
use super::liquid_ops::frames;
use super::person_ops::{color, within};
use super::physics_ops::{frames_per_second, invalid, thinned, write_track};
use super::positive;
use super::svg_ops::linear;
use crate::model::{Material, MeshAsset, Moves, Node, Scene, TextureAsset, Trs, TICKS_PER_FRAME};

/// Corners of a drawing, and over all frames.
const MAX_CORNERS: usize = 300_000;
const MAX_KEPT: usize = 20_000_000;
/// Farther from the middle than this is a mistake.
const FAR: f64 = 1000.0;
/// Frames that wiping a stroke away takes.
const WIPE: f64 = 12.0;

/// Something the pen does without a pause, and when.
struct Item {
    /// Its number among the strokes; none for a shape of a file.
    number: Option<usize>,
    /// The first of its lines and fills, and the one after the last.
    lines: (usize, usize),
    from: Option<i64>,
    to: Option<i64>,
    erase: Option<i64>,
}

struct Maker {
    ink: Ink,
    pen: Pen,
    kind: DrawPen,
    /// How far what is drawn later lies over what is under it.
    layer: f64,
    lift: f64,
    /// Colour of what was drawn last.
    last: Option<[f32; 3]>,
    /// Name of the colours that need their own material, and whether it is without grain.
    looks: BTreeMap<String, ([f64; 3], bool)>,
    glows: bool,
}

fn srgb(v: f64) -> u8 {
    let v = if v <= 0.003_130_8 {
        v * 12.92
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    };
    (v * 255.0).round() as u8
}

impl Maker {
    fn grainy(&self) -> bool {
        matches!(self.kind, DrawPen::Pencil | DrawPen::Chalk | DrawPen::Brush)
    }

    /// The tag of faces in a colour, which picks their material.
    fn tag(&mut self, c: [f64; 3], fill: bool) -> Option<String> {
        let plain = fill && self.grainy();
        let mut name = String::new();
        if self.glows {
            let [r, g, b] = c.map(srgb);
            name = format!("{r:02x}{g:02x}{b:02x}");
        }
        if plain {
            name += if name.is_empty() { "fill" } else { "_fill" };
        }
        if name.is_empty() {
            return None;
        }
        let own = if self.glows { c } else { [1.0; 3] };
        self.looks.insert(name.clone(), (own, plain));
        Some(name)
    }

    /// Puts a new colour over what is there.
    fn over(&mut self, c: [f32; 3]) {
        if self.last != Some(c) {
            self.last = Some(c);
            self.layer += self.lift;
        }
    }

    fn line(&mut self, points: &[DVec3], c: [f64; 3], width: f64) -> bool {
        let shade = c.map(|v| v as f32);
        self.over(shade);
        let tag = self.tag(c, false);
        let pen = Pen {
            width,
            color: shade,
            ..self.pen
        };
        let points: Vec<DVec3> = points.iter().map(|p| *p + DVec3::Z * self.layer).collect();
        self.ink.line(&points, pen, tag.as_deref())
    }

    /// Colours what outlines enclose: evenly, or with strokes that are `wide`.
    fn inside(
        &mut self,
        outlines: &[Vec<DVec2>],
        c: [f64; 3],
        strokes: Option<(f64, f64)>,
    ) -> bool {
        if let Some((width, gap)) = strokes {
            let mut any = false;
            for l in hatch(outlines, gap, 0.85) {
                let l: Vec<DVec3> = l.iter().map(|p| p.extend(0.0)).collect();
                any |= self.line(&l, c, width);
            }
            return any;
        }
        let shade = c.map(|v| v as f32);
        self.over(shade);
        let tag = self.tag(c, true);
        let all = outlines.iter().flatten();
        let ends = all.fold((DVec2::INFINITY, DVec2::NEG_INFINITY), |(l, h), p| {
            (l.min(*p), h.max(*p))
        });
        let across = (ends.1 - ends.0).length();
        let strips = (across / (self.pen.width * 3.0)).clamp(4.0, 40.0) as usize;
        let look = (shade, tag.as_deref());
        self.ink
            .fill(outlines, self.layer, look, (across * 2.0, strips))
    }
}

fn flat(points: &[DVec3]) -> Vec<DVec2> {
    points.iter().map(|p| p.truncate()).collect()
}

/// The points of a line as they are asked for.
fn points(cx: &Ctx, id: &str, field: &str, given: &[Vec<f64>]) -> Result<Vec<DVec3>, ErrorInfo> {
    let mut out = Vec::with_capacity(given.len());
    for (i, q) in given.iter().enumerate() {
        let at = match q[..] {
            [x, y] => DVec3::new(x, y, 0.0),
            [x, y, z] => DVec3::new(x, y, z),
            _ => DVec3::NAN,
        };
        if !(at.is_finite() && at.abs().max_element() <= FAR) {
            let m = format!("must be [x, y] or [x, y, z] within {FAR} m, got {q:?}");
            return Err(invalid(cx, &format!("{field}/{i}"), id, m));
        }
        out.push(at);
    }
    let differs = out.iter().any(|p| p.distance(out[0]) > 1e-6);
    if !differs {
        let m = "needs two different points".to_owned();
        return Err(invalid(cx, field, id, m));
    }
    Ok(out)
}

/// The two lines of an arrowhead, as one, at the end of a line.
fn head(line: &[DVec3], width: f64) -> Vec<DVec3> {
    let long: f64 = line.windows(2).map(|w| w[0].distance(w[1])).sum();
    let size = (width * 7.0).min(long * 0.4);
    let tip = line[line.len() - 1];
    let back = line.iter().rev().find(|p| p.distance(tip) >= size * 0.8);
    let way = (tip - *back.unwrap_or(&line[0])).normalize_or(DVec3::X);
    let side = DVec3::Z.cross(way).normalize_or(DVec3::Y);
    let end = |s: f64| tip - way * size + side * size * 0.62 * s;
    vec![end(1.0), tip, end(-1.0)]
}

pub(in crate::ops) fn create(
    scene: &mut Scene,
    cx: &Ctx,
    o: &p::DrawingCreate,
    ch: &mut Changes,
    assets: &dyn AssetLoader,
) -> Result<(), ErrorInfo> {
    new_id(scene, cx, &o.id)?;
    let bad = |field: &str, m: String| invalid(cx, field, &o.id, m);
    let at = finite3(cx, "at", o.at.unwrap_or_default())?;
    let turn = within(cx, "facing_deg", o.facing_deg, -3600.0, 3600.0)?.unwrap_or(0.0);
    let tilt = within(cx, "tilt_deg", o.tilt_deg, -180.0, 180.0)?.unwrap_or(0.0);
    let shake = within(cx, "shake", o.shake, 0.0, 3.0)?.unwrap_or(1.0);
    let glow = within(cx, "glow", o.glow, 0.0, 1e6)?.unwrap_or(0.0);
    let redraw = within(cx, "redraw", o.redraw, 0.1, 60.0)?;
    let kind = o.pen.unwrap_or_default();
    // Width, taper, pressure, shake and colour.
    let (width, taper, press, stray, ink) = match kind {
        DrawPen::Marker => (0.012, 0.0, 0.12, 0.35, [0.012, 0.013, 0.02]),
        DrawPen::Pen => (0.004, 5.0, 0.35, 0.6, [0.01, 0.012, 0.03]),
        DrawPen::Pencil => (0.006, 3.0, 0.3, 0.5, [0.022, 0.022, 0.026]),
        DrawPen::Chalk => (0.012, 0.0, 0.2, 0.35, [0.85, 0.85, 0.82]),
        DrawPen::Brush => (0.025, 9.0, 0.6, 0.3, [0.01, 0.01, 0.012]),
    };
    let given = match o.line_width {
        Some(w) => Some(positive(cx, "line_width", w, &o.id)?),
        None => None,
    };
    let own = color(cx, "color", o.color)?.unwrap_or(ink);
    let strokes = o.strokes.as_deref().unwrap_or_default();
    if strokes.is_empty() && o.svg.is_none() && o.path.is_none() {
        let m = "nothing is drawn: give `strokes`, or an SVG as `path` or `svg`".to_owned();
        return Err(bad("strokes", m));
    }
    let seed = o.id.bytes().fold(7u64, |h, b| {
        h.wrapping_mul(1_099_511_628_211) ^ u64::from(b)
    });
    let mut m = Maker {
        ink: Ink::new(seed >> 8),
        pen: Pen {
            width: given.unwrap_or(width),
            taper,
            press: press * shake.min(1.5),
            shake: stray * shake,
            picture: PICTURE,
            color: [0.0; 3],
        },
        kind,
        layer: 0.0,
        lift: (given.unwrap_or(width) * 0.05).clamp(1e-5, 4e-4),
        last: None,
        looks: BTreeMap::new(),
        glows: glow > 0.0,
    };
    let shaded = matches!(kind, DrawPen::Pencil | DrawPen::Chalk);
    let mut items: Vec<Item> = Vec::new();
    let too_many = |m: &Maker, field: &str| {
        if m.ink.corners() <= MAX_CORNERS {
            return Ok(());
        }
        let m = "the drawing is too fine: it has more lines than can be drawn".to_owned();
        Err(invalid(cx, field, &o.id, m).with_hint("Draw less, or with a wider `line_width`."))
    };

    // The file, shape by shape.
    let (field, bytes) = match (&o.path, &o.svg) {
        (Some(path), None) => {
            let bytes = assets.load(path).map_err(|mut e| {
                e.path = Some(format!("/ops/{}/path", cx.index));
                e.op_index = Some(cx.index);
                e
            })?;
            ("path", Some(bytes))
        }
        (None, Some(s)) => ("svg", Some(s.clone().into_bytes())),
        (None, None) => ("svg", None),
        _ => return Err(bad("svg", "give `path` or `svg`, not both".into())),
    };
    if bytes.is_none() && (o.width.is_some() || o.height.is_some()) {
        let field = if o.width.is_some() { "width" } else { "height" };
        let m = "is the size of an SVG, and there is none".to_owned();
        return Err(bad(field, m).with_hint(
            "The width of lines is `line_width`, the height of letters a stroke's `size`.",
        ));
    }
    if let Some(bytes) = bytes {
        let shapes = engine3d_import::svg::sketch(&bytes)
            .map_err(|e| bad(field, format!("cannot read the SVG: {e}")))?;
        let all = shapes.iter().flat_map(|s| s.lines.iter().flatten());
        let (lo, hi) = all.fold((DVec2::INFINITY, DVec2::NEG_INFINITY), |(l, h), p| {
            (l.min(*p), h.max(*p))
        });
        let size = hi - lo;
        if shapes.is_empty() || !size.is_finite() || size.max_element() <= 0.0 {
            return Err(cx
                .err(ErrorCode::EmptyResult, field, "the drawing shows nothing")
                .with_id(&o.id));
        }
        let scale = match (o.width, o.height) {
            (Some(_), Some(_)) => {
                return Err(bad("height", "give `width` or `height`, not both".into()))
            }
            (Some(w), None) => positive(cx, "width", w, &o.id)? / size.x,
            (None, Some(h)) => positive(cx, "height", h, &o.id)? / size.y,
            (None, None) => 1.0 / size.max_element(),
        };
        if !scale.is_finite() || size.max_element() * scale > FAR {
            let m = "the drawing is too thin to be given that size".to_owned();
            return Err(bad(field, m));
        }
        let mid = (lo + hi) / 2.0;
        for s in &shapes {
            let first = m.ink.count();
            let lines: Vec<Vec<DVec2>> = s
                .lines
                .iter()
                .map(|l| l.iter().map(|p| (*p - mid) * scale).collect())
                .collect();
            let wide = |w: f64| (w * scale).max(1e-4);
            let edge = match (s.stroke, s.fill) {
                (Some((c, w)), _) => Some((c, given.unwrap_or_else(|| wide(w)))),
                (None, Some((c, _))) => Some((c, m.pen.width)),
                _ => None,
            };
            let paint = |c: [u8; 3]| c.map(linear);
            // A line in the colour of what it goes round is drawn first; another lies on top.
            let outline = |m: &mut Maker| {
                let Some((c, w)) = edge else { return };
                for l in &lines {
                    let l: Vec<DVec3> = l.iter().map(|p| p.extend(0.0)).collect();
                    m.line(&l, paint(c), w);
                }
            };
            if s.stroke.is_none() {
                outline(&mut m);
            }
            if let Some((c, _)) = s.fill {
                let w = m.pen.width * 1.6;
                m.inside(&lines, paint(c), shaded.then_some((w, w * 0.7)));
            }
            if s.stroke.is_some() {
                outline(&mut m);
            }
            too_many(&m, field)?;
            items.push(Item {
                number: None,
                lines: (first, m.ink.count()),
                from: None,
                to: None,
                erase: None,
            });
        }
    }

    for (i, s) in strokes.iter().enumerate() {
        let of = |f: &str| format!("strokes/{i}/{f}");
        let first = m.ink.count();
        let c = color(cx, &of("color"), s.color)?.unwrap_or(own);
        let inside = color(cx, &of("fill"), s.fill)?;
        let slant = color(cx, &of("hatch"), s.hatch)?;
        let shift = s.at.unwrap_or_default();
        if !shift.iter().all(|v| v.abs() <= FAR) {
            return Err(bad(&of("at"), format!("must be within {FAR} m")));
        }
        let shift = DVec2::from_array(shift).extend(0.0);
        let wide = match s.width {
            Some(w) => Some(positive(cx, &of("width"), w, &o.id)?),
            None => given,
        };
        let kinds = [
            s.points.is_some(),
            s.text.is_some(),
            s.circle.is_some(),
            s.rect.is_some(),
        ];
        if kinds.iter().filter(|k| **k).count() != 1 {
            let m = "give exactly one of `points`, `text`, `circle` or `box`".to_owned();
            return Err(bad(&format!("strokes/{i}"), m));
        }
        if let Some(words) = &s.text {
            let size = positive(cx, &of("size"), s.size.unwrap_or(0.1), &o.id)?;
            let w = wide.unwrap_or_else(|| m.pen.width.min(size * 0.13));
            let align = match s.align {
                Some(TextAlign::Left) => 0.0,
                Some(TextAlign::Right) => 1.0,
                _ => 0.5,
            };
            if words.trim().is_empty() || words.chars().count() > 2000 {
                return Err(bad(&of("text"), "must have 1 to 2000 letters".into()));
            }
            if hand::knows(words) {
                for l in hand::write(words, size, align) {
                    let l: Vec<DVec3> = l.iter().map(|p| p.extend(0.0) + shift).collect();
                    m.line(&l, c, w);
                    too_many(&m, &of("text"))?;
                }
            } else {
                // Scripts without letters of lines: shapes that come from left to right.
                let side = match s.align {
                    Some(TextAlign::Left) => text::Align::Left,
                    Some(TextAlign::Right) => text::Align::Right,
                    _ => text::Align::Center,
                };
                let made = text::text(words, text::FONT, size, side, 1.0, 5);
                let made = made.map_err(|e| {
                    let m = match e {
                        text::TextError::Missing(l) => format!("there are no letters for {l:?}"),
                        text::TextError::BadFont(m) => m,
                        text::TextError::Blank => "has no letters".to_owned(),
                    };
                    bad(&of("text"), m)
                })?;
                let x = made.iter().flat_map(|r| &r.outer).map(|p| p.x);
                let (lo, hi) = x.fold((f64::MAX, f64::MIN), |(l, h), x| (l.min(x), h.max(x)));
                let top = made.iter().flat_map(|r| &r.outer).map(|p| p.y);
                let rows = words.lines().count().max(1) as f64;
                let top = top.fold(f64::MIN, f64::max);
                let move_by = DVec2::new(
                    -(lo + (hi - lo) * align),
                    if rows > 1.0 { size - top } else { size * 0.5 },
                ) + shift.truncate();
                for r in &made {
                    let outlines: Vec<Vec<DVec2>> = std::iter::once(&r.outer)
                        .chain(&r.holes)
                        .map(|l| l.iter().map(|p| *p + move_by).collect())
                        .collect();
                    m.inside(&outlines, c, None);
                    too_many(&m, &of("text"))?;
                }
            }
        } else {
            let mut line: Vec<DVec3> = if let Some(given) = &s.points {
                if given.len() > 5000 {
                    return Err(bad(&of("points"), "must be at most 5000 points".into()));
                }
                let field = of("points");
                let mut l = points(cx, &o.id, &field, given)?;
                if s.closed == Some(true) && l[0].distance(l[l.len() - 1]) > 1e-9 {
                    l.push(l[0]);
                }
                if s.smooth != Some(false) {
                    l.dedup_by(|a, b| a.distance(*b) < 1e-9);
                    l = hand::smooth(&l, 12);
                }
                l
            } else if let Some(c) = &s.circle {
                let (mid, r) = match c[..] {
                    [x, y, r] => (DVec2::new(x, y), DVec2::splat(r)),
                    [x, y, a, b] => (DVec2::new(x, y), DVec2::new(a, b)),
                    _ => (DVec2::ZERO, DVec2::NAN),
                };
                if !(mid.abs().max_element() <= FAR
                    && r.min_element() > 0.0
                    && r.max_element() <= FAR)
                {
                    let m = format!("must be [x, y, radius] or [x, y, rx, ry], got {c:?}");
                    return Err(bad(&of("circle"), m));
                }
                // As by hand: from the top, and a little past where it began.
                let more = if shake > 0.0 && inside.is_none() {
                    0.12
                } else {
                    0.0
                };
                let n = 72;
                let at = |k: usize| {
                    let a = FRAC_PI_2 + (TAU + more) * k as f64 / n as f64;
                    let in_by = 1.0 - 0.25 * more * k as f64 / n as f64;
                    (mid + r * DVec2::from_angle(a) * in_by).extend(0.0)
                };
                (0..=n).map(at).collect()
            } else {
                let [x, y, w, h] = s.rect.unwrap_or_default();
                let mid = DVec2::new(x, y);
                let half = DVec2::new(w, h) / 2.0;
                if !(mid.abs().max_element() <= FAR
                    && half.min_element() > 0.0
                    && half.max_element() <= FAR)
                {
                    let m = format!("must be [x, y, width, height], got {:?}", [x, y, w, h]);
                    return Err(bad(&of("box"), m));
                }
                [
                    (-1.0, 1.0),
                    (-1.0, -1.0),
                    (1.0, -1.0),
                    (1.0, 1.0),
                    (-1.0, 1.0),
                ]
                .map(|(a, b)| (mid + half * DVec2::new(a, b)).extend(0.0))
                .to_vec()
            };
            line.iter_mut().for_each(|p| *p += shift);
            let w = wide.unwrap_or(m.pen.width);
            let deep = line.iter().any(|p| (p.z - line[0].z).abs() > 1e-9);
            if deep && (inside.is_some() || slant.is_some()) {
                let field = of(if inside.is_some() { "fill" } else { "hatch" });
                let m = "only a flat line has an inside: all its points need the same z".to_owned();
                return Err(bad(&field, m));
            }
            let z = line[0].z;
            m.layer += if deep { 0.0 } else { z };
            if let Some(c) = inside {
                m.inside(&[flat(&line)], c, shaded.then_some((w * 1.6, w * 1.1)));
            }
            if let Some(c) = slant {
                m.inside(&[flat(&line)], c, Some((w * 0.7, w * 3.0)));
            }
            m.layer -= if deep { 0.0 } else { z };
            m.line(&line, c, w);
            if s.arrow == Some(true) {
                m.line(&head(&line, w), c, w);
            }
            too_many(&m, &of("points"))?;
        }
        items.push(Item {
            number: Some(i),
            lines: (first, m.ink.count()),
            from: s.from,
            to: s.to,
            erase: s.erase,
        });
    }
    if m.ink.count() == 0 {
        let m = "nothing that is drawn can be seen";
        return Err(cx.err(ErrorCode::EmptyResult, field, m).with_id(&o.id));
    }

    // When each line is drawn, in frames.
    let from = o.from.unwrap_or(0);
    let plays = o.to.is_some();
    let to = o.to.unwrap_or(from);
    if plays {
        frames(cx, &o.id, from, to, 1)?;
    } else if o.from.is_some() {
        let m = "a drawing that draws itself from a frame needs `to` as well".to_owned();
        return Err(bad("from", m));
    }
    let mut times: Vec<(f64, f64)> = vec![(f64::MIN, f64::MIN); m.ink.count()];
    let mut wiped: Vec<f64> = vec![f64::INFINITY; m.ink.count()];
    let ends = |n: usize| [0.0, 1.0].map(|t| m.ink.tip(0, n, t));
    // Lines in a row, with the ways of the pen through the air between them.
    let spread = |lines: &[usize], from: f64, to: f64, times: &mut Vec<(f64, f64)>| {
        let mut at = 0.0;
        let mut marks = Vec::new();
        let mut last: Option<DVec3> = None;
        for n in lines {
            let [a, b] = ends(*n);
            at += last.map_or(0.0, |l| l.distance(a) * 0.4 + m.pen.width);
            let long = m.ink.length(*n);
            marks.push((at, at + long));
            at += long;
            last = Some(b);
        }
        let k = (to - from) / at.max(1e-12);
        for (n, (a, b)) in lines.iter().zip(marks) {
            times[*n] = (from + a * k, from + b * k);
        }
    };
    let mut turn_by_turn: Vec<usize> = Vec::new();
    let mut last = to;
    for item in &items {
        let i = item.number.unwrap_or(0);
        let lines: Vec<usize> = (item.lines.0..item.lines.1).collect();
        let of = |f: &str| format!("strokes/{i}/{f}");
        for (name, frame) in [("from", item.from), ("to", item.to), ("erase", item.erase)] {
            let Some(f) = frame else { continue };
            if !plays {
                let m = "needs `to` of the drawing, the frame at which all is drawn".to_owned();
                return Err(bad(&of(name), m));
            }
            if f < from || f > from + 1000 {
                let m = format!("must be {from} to {}, got {f}", from + 1000);
                return Err(bad(&of(name), m));
            }
            last = last.max(f + if name == "erase" { WIPE as i64 } else { 0 });
        }
        match (item.from, item.to) {
            (None, None) => turn_by_turn.extend(&lines),
            (a, b) => {
                let a = a.unwrap_or(from);
                let b = b.unwrap_or_else(|| a.max(to));
                if b < a {
                    return Err(bad(&of("to"), format!("must not be before `from`, {a}")));
                }
                spread(&lines, a as f64, b as f64, &mut times);
            }
        }
        if let Some(f) = item.erase {
            lines.iter().for_each(|n| wiped[*n] = f as f64);
        }
    }
    if plays {
        spread(&turn_by_turn, from as f64, to as f64, &mut times);
    }
    if let Some(f) = o.redraw_to {
        if redraw.is_none() {
            return Err(bad(
                "redraw_to",
                "is about `redraw`, which is not given".into(),
            ));
        }
        frames(cx, &o.id, from, f, 1).map_err(|mut e| {
            e.path = e.path.map(|p| p.replace("/to", "/redraw_to"));
            e
        })?;
        last = last.max(f);
    } else if redraw.is_some() && !plays {
        let m = "give `to`, or `redraw_to`: the frame until which it is redrawn".to_owned();
        return Err(bad("redraw", m));
    }
    frames(cx, &o.id, from, last, 0)?;
    let moves = last > from;
    let count = (last - from + 1) as usize;
    if moves && count * m.ink.corners() > MAX_KEPT {
        let m = format!(
            "{} corners over {count} frames is too much",
            m.ink.corners()
        );
        return Err(bad("to", m).with_hint("Draw less, or for fewer frames."));
    }

    let tip = moves && plays;
    let node_ids = [("_mesh", true), ("_mat", true), ("_tip", tip)];
    for (end, _) in node_ids.iter().filter(|e| e.1) {
        new_id_at(scene, cx, "id", &format!("{}{end}", o.id))?;
    }
    let grainy = m.grainy();
    let picture = format!("{}_grain", o.id);
    if grainy {
        new_id_at(scene, cx, "id", &picture)?;
    }
    for name in m.looks.keys() {
        new_id_at(scene, cx, "id", &format!("{}_{name}_mat", o.id))?;
    }

    let mut mesh = m.ink.mesh();
    let asset = if moves {
        let rate = frames_per_second(scene);
        let mut keys = Vec::with_capacity(count);
        for f in from..=last {
            let now = f as f64;
            let again = redraw.map_or(0, |r| ((now - from as f64) / rate * r + 1e-6) as u64);
            let shown = |n: usize| {
                let (a, b) = times[n];
                let to = if b == f64::MIN {
                    1.0
                } else {
                    ((now - a) / (b - a).max(1e-9)).clamp(0.0, 1.0)
                };
                (((now - wiped[n]) / WIPE).clamp(0.0, 1.0), to)
            };
            let shape = m.ink.at(again, shown);
            if f == from {
                mesh.positions = shape.iter().map(|p| p.to_array()).collect();
            }
            let shape = shape.iter().map(|p| p.as_vec3().to_array()).collect();
            keys.push((f * TICKS_PER_FRAME, shape));
        }
        let keys = thinned(keys, (m.pen.width * 0.02) as f32);
        let skins = Vec::new();
        MeshAsset::moving(mesh, Moves { keys, skins })
    } else {
        MeshAsset::new(mesh)
    };
    let mesh_id = format!("{}_mesh", o.id);
    scene.meshes.insert(mesh_id.clone(), asset);
    ch.create_quietly(&mesh_id);
    if grainy {
        let of = match kind {
            DrawPen::Pencil => Trace::Pencil,
            DrawPen::Chalk => Trace::Chalk,
            _ => Trace::Brush,
        };
        let (rgba, wide, high) = trace(of);
        let png = engine3d_geometry::noise::picture_file(&rgba, wide, high);
        let made = TextureAsset::from_png(png).expect("a PNG just written");
        scene.textures.insert(picture.clone(), made);
        ch.create_quietly(&picture);
    }
    let look = |c: [f64; 3], plain: bool| {
        let mut made = Material {
            base_color: [1.0; 4],
            roughness: match kind {
                DrawPen::Marker => 0.45,
                DrawPen::Pen | DrawPen::Brush => 0.6,
                _ => 1.0,
            },
            emissive: if glow > 0.0 {
                c.map(|v| v * glow)
            } else {
                [0.0; 3]
            },
            double_sided: true,
            ..Material::default()
        };
        if grainy && !plain {
            made.textures
                .insert("base_color".to_owned(), picture.clone());
            made.alpha_blend = true;
        }
        made
    };
    let mat = format!("{}_mat", o.id);
    scene
        .materials
        .insert(mat.clone(), Arc::new(look(own, false)));
    ch.create_quietly(&mat);
    let mut materials = BTreeMap::new();
    for (name, (c, plain)) in &m.looks {
        let id = format!("{}_{name}_mat", o.id);
        scene
            .materials
            .insert(id.clone(), Arc::new(look(*c, *plain)));
        ch.create_quietly(&id);
        materials.insert(name.clone(), id);
    }
    let turned =
        DQuat::from_rotation_y(turn.to_radians()) * DQuat::from_rotation_x(-tilt.to_radians());
    let node = Node {
        parent: None,
        children: Vec::new(),
        mesh: Some(mesh_id),
        material: Some(mat),
        local: Trs {
            translation: at,
            rotation: turned.to_array(),
            ..Trs::default()
        },
        visible: true,
        skin: None,
        shapes: Default::default(),
        materials,
        whole: None,
        one: true,
    };
    scene.nodes.insert(o.id.clone(), Arc::new(node.clone()));
    attach(scene, &o.id, None);
    ch.create(&o.id);
    if tip {
        // Where the pen is at each frame: on a line, or in the air on its way to the next.
        let mut order: Vec<usize> = (0..times.len()).collect();
        order.sort_by(|a, b| times[*a].0.total_cmp(&times[*b].0));
        let mut way: Vec<Vec<f64>> = Vec::with_capacity(count);
        let mut now = 0;
        for f in from..=to {
            let f = f as f64;
            while now + 1 < order.len() && times[order[now + 1]].0 <= f {
                now += 1;
            }
            let n = order[now];
            let (a, b) = times[n];
            let mut at = m
                .ink
                .tip(0, n, ((f - a) / (b - a).max(1e-9)).clamp(0.0, 1.0));
            if let Some(next) = order.get(now + 1).filter(|_| f > b) {
                let (then, goal) = (times[*next].0, m.ink.tip(0, *next, 0.0));
                let t = ((f - b) / (then - b).max(1e-9)).clamp(0.0, 1.0);
                let high = (at.distance(goal) * 0.3).min(0.05);
                at = at.lerp(goal, t) + DVec3::Z * high * 4.0 * t * (1.0 - t);
            }
            way.push(at.to_array().to_vec());
        }
        let id = format!("{}_tip", o.id);
        let empty = Node {
            parent: Some(o.id.clone()),
            mesh: None,
            material: None,
            materials: BTreeMap::new(),
            one: false,
            local: Trs {
                translation: [way[0][0], way[0][1], way[0][2]],
                ..Trs::default()
            },
            ..node
        };
        scene.nodes.insert(id.clone(), Arc::new(empty));
        attach(scene, &id, Some(&o.id));
        ch.create_quietly(&id);
        let near = m.pen.width * 0.05;
        write_track(scene, &id, TrackPath::Translation, from, &way, near);
    }
    Ok(())
}
