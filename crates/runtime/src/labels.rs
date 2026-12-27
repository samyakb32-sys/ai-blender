//! Labels that point at things, drawn on the finished picture.

use crate::titles::{blur, draw, laid_out, stored};
use engine3d_geometry::{
    text::{Align, FONT},
    Aabb,
};
use engine3d_protocol::{self as p, ErrorCode, ErrorInfo};
use engine3d_scene::model::Camera;
use engine3d_scene::{Pose, Scene};
use glam::{DVec2, DVec3, Vec2Swizzles};

/// Frames it takes a label to come and to go.
const FADE: f64 = 6.0;
/// Moments of a shot that decide where its labels stand.
const LOOKS: usize = 12;
const MOST: usize = 60;
/// Letters are this many pixels high at least, unless asked for smaller ones.
const LEAST: f64 = 9.0;

/// The labels of one shot from one camera. Their words stand still for its whole length; the
/// lines follow what they point at.
pub struct Plan {
    size: [usize; 2],
    items: Vec<Item>,
    /// Height of a capital in pixels.
    letter: f64,
    color: [f32; 3],
    line: [f32; 3],
    card: Option<[f32; 3]>,
}

struct Item {
    aim: Aim,
    /// Outlines of the words from the middle of their card, y down.
    words: Vec<Vec<DVec2>>,
    half: DVec2,
    middle: DVec2,
    side: Side,
    from: f64,
    to: f64,
}

/// Where a card stands, seen from the things.
#[derive(Clone, Copy, PartialEq)]
enum Side {
    Left,
    Right,
    Top,
    Bottom,
    /// On its place, without a line.
    On,
}

impl Side {
    /// From the card to the things.
    fn inward(self) -> DVec2 {
        match self {
            Side::Left => DVec2::X,
            Side::Right => DVec2::NEG_X,
            Side::Top => DVec2::Y,
            Side::Bottom => DVec2::NEG_Y,
            Side::On => DVec2::ZERO,
        }
    }

    /// Cards of this side stand beside each other, not one above the other.
    fn row(self) -> bool {
        matches!(self, Side::Top | Side::Bottom)
    }
}

/// What a label points at.
enum Aim {
    World(DVec3),
    /// A place of a node, that goes along with it.
    On(String, DVec3),
    /// A corner of a mesh that bends.
    Corner(String, usize),
    /// The middle of something whose shape changes.
    Middle(String),
}

impl Aim {
    fn at(&self, scene: &Scene, pose: &Pose) -> Option<DVec3> {
        match self {
            Aim::World(p) => Some(*p),
            Aim::On(node, p) => Some(pose.world.get(node)?.transform_point3(*p)),
            Aim::Corner(node, v) => bent(scene, pose, node, *v),
            Aim::Middle(node) => Some(below(scene, pose, node)?.center()),
        }
    }
}

/// The box round a node and all below it.
fn below(scene: &Scene, pose: &Pose, node: &str) -> Option<Aabb> {
    let mut all = Aabb::EMPTY;
    let mut open = vec![node];
    while let Some(id) = open.pop() {
        if scene.effectively_visible(id) {
            if let Some(b) = pose.node_bounds(scene, id).filter(|b| !b.is_empty()) {
                all = all.union(&b);
            }
        }
        open.extend(scene.nodes.get(id)?.children.iter().map(String::as_str));
    }
    (!all.is_empty()).then_some(all)
}

/// Where corner `v` of a skinned node is.
fn bent(scene: &Scene, pose: &Pose, node: &str, v: usize) -> Option<DVec3> {
    let skin = Pose::skin_of(scene, node)?;
    let mesh = &scene.meshes[scene.nodes[node].mesh.as_deref()?].mesh;
    let shaped = scene.shaped_points(node, pose.ticks);
    let q = DVec3::from_array(*shaped.as_ref().unwrap_or(&mesh.positions).get(v)?);
    let (joints, weights) = (skin.joint_indices[v], skin.weights[v]);
    let mut sum = DVec3::ZERO;
    for k in (0..4).filter(|k| weights[*k] > 0.0) {
        let j = usize::from(joints[k]);
        let m = *pose.world.get(&skin.joints[j])? * skin.inverse_bind(j);
        sum += m.transform_point3(q) * f64::from(weights[k]);
    }
    Some(sum)
}

/// A place on the surface of a node, or of what is below it, that faces the camera: in the
/// thick of the largest piece that it sees. Of a pair of lamps it is one, not the gap between.
fn face_of(scene: &Scene, pose: &Pose, camera: &Camera, size: [usize; 2], id: &str) -> Option<Aim> {
    const MOST: usize = 3000;
    let eye = DVec3::from_array(camera.eye);
    let mut parts = Vec::new();
    let mut open = vec![id];
    while let Some(id) = open.pop() {
        let (id, node) = scene.nodes.get_key_value(id)?;
        open.extend(node.children.iter().map(String::as_str));
        let asset = node.mesh.as_ref().and_then(|m| scene.meshes.get(m));
        if let Some(a) = asset.filter(|_| scene.effectively_visible(id)) {
            if a.moves.is_some() {
                return None;
            }
            parts.push((id, &a.mesh));
        }
    }
    let faces: usize = parts.iter().map(|p| p.1.faces.len()).sum();
    let step = faces.div_ceil(MOST).max(1);
    // Where it is in the picture, how large there, and what it belongs to.
    let mut seen: Vec<(DVec2, f64, Aim)> = Vec::new();
    let mut away = Vec::new();
    for (id, mesh) in parts {
        let bends = pose.skinned_positions(scene, id);
        let shaped = scene.shaped_points(id, pose.ticks);
        let own = shaped.as_ref().unwrap_or(&mesh.positions);
        let to = pose.world.get(id)?;
        let at = |i: u32| match &bends {
            Some(b) => b[i as usize],
            None => to.transform_point3(DVec3::from_array(own[i as usize])),
        };
        let back = to.inverse();
        for f in mesh.faces.iter().step_by(step) {
            let q: Vec<DVec3> = f.indices.iter().map(|i| at(*i)).collect();
            let middle = q.iter().sum::<DVec3>() / q.len().max(1) as f64;
            let flat: Option<Vec<DVec2>> = q.iter().map(|q| pixel(camera, size, *q)).collect();
            let Some((flat, p)) = flat.zip(pixel(camera, size, middle)) else {
                continue;
            };
            // Twice the area; below 0 where the front is seen, as y goes down.
            let area: f64 = (0..flat.len())
                .map(|i| flat[i].perp_dot(flat[(i + 1) % flat.len()]))
                .sum();
            if !inside(p, size) || !area.is_finite() || middle.distance(eye) < 1e-9 {
                continue;
            }
            let aim = match &bends {
                Some(_) => Aim::Corner(id.clone(), f.indices[0] as usize),
                None => Aim::On(id.clone(), back.transform_point3(middle)),
            };
            match area < 0.0 {
                true => seen.push((p, -area, aim)),
                false => away.push((p, area, aim)),
            }
        }
    }
    if seen.is_empty() {
        seen = away;
    }
    let lo = seen.iter().fold(DVec2::MAX, |m, s| m.min(s.0));
    let hi = seen.iter().fold(DVec2::MIN, |m, s| m.max(s.0));
    let wide = (0.16 * (hi - lo).length()).max(2.0);
    let few = seen.len().div_ceil(300).max(1);
    let crowd = |q: DVec2| -> f64 {
        let near =
            |s: &(DVec2, f64, Aim)| s.1 * (-(s.0 - q).length_squared() / (2.0 * wide * wide)).exp();
        seen.iter().map(near).sum()
    };
    let best = (0..seen.len())
        .step_by(few)
        .map(|i| (i, crowd(seen[i].0)))
        .max_by(|a, b| a.1.total_cmp(&b.1))?;
    Some(seen.swap_remove(best.0).2)
}

fn posed(scene: &Scene, time: f64) -> Result<Pose, ErrorInfo> {
    Pose::try_evaluate_nodes(scene, Some(time), &scene.nodes_in_order())
}

fn seen_from(scene: &Scene, pose: &Pose, camera: &str) -> Result<Camera, ErrorInfo> {
    let views = engine3d_scene::constrain::solve_views(scene, pose).map_err(|e| e.info)?;
    let own = || (*scene.cameras[camera]).clone();
    Ok(views.cameras.get(camera).cloned().unwrap_or_else(own))
}

/// Where in the picture a place is; none behind the camera.
fn pixel(camera: &Camera, [w, h]: [usize; 2], q: DVec3) -> Option<DVec2> {
    let (w, h) = (w as f64, h as f64);
    let c = camera.projection(w / h) * camera.view() * q.extend(1.0);
    let ok = c.w > 1e-9 && c.is_finite();
    ok.then(|| DVec2::new((c.x / c.w + 1.0) * 0.5 * w, (1.0 - c.y / c.w) * 0.5 * h))
}

impl Plan {
    /// `times` are the frames of the whole shot.
    pub fn new(
        scene: &Scene,
        labels: &p::Labels,
        camera: &str,
        times: &[f64],
        size: [u32; 2],
        warnings: &mut Vec<String>,
    ) -> Result<Self, ErrorInfo> {
        let usual = p::LabelSheet::default();
        let (list, look, base) = match labels {
            p::Labels::List(l) => (l, &usual, "/labels"),
            p::Labels::Sheet(s) => (&s.items, s, "/labels/items"),
        };
        let bad = |at: String, m: String| ErrorInfo::new(ErrorCode::InvalidValue, m).with_path(at);
        if list.len() > MOST {
            let m = format!("a picture has at most {MOST} labels");
            return Err(bad(base.into(), m));
        }
        let share = look
            .size
            .unwrap_or_else(|| (LEAST / size[1] as f64).clamp(0.026, 0.06));
        if !(0.005..=0.2).contains(&share) {
            let m = "must be 0.005 to 0.2 of the picture's height".to_owned();
            return Err(bad("/labels/size".into(), m));
        }
        let card = match look.card {
            None | Some(p::Card::Is(true)) => Some([1.0; 3]),
            Some(p::Card::Is(false)) => None,
            Some(p::Card::Color(c)) => Some(c),
        };
        let color = look.color.unwrap_or(match card {
            Some(c) if c.iter().sum::<f64>() > 0.6 => [0.01; 3],
            _ => [1.0; 3],
        });
        let line = look.line.unwrap_or(color);
        for (c, name) in [(Some(color), "color"), (Some(line), "line"), (card, "card")] {
            if c.is_some_and(|c| c.iter().any(|v| !(0.0..=1.0).contains(v))) {
                let m = "must be linear RGB with values from 0 to 1".to_owned();
                return Err(bad(format!("/labels/{name}"), m));
            }
        }
        let size = size.map(|n| n as usize);
        let [w, h] = size.map(|n| n as f64);
        let letter = (share * h).max(5.0);

        // How it looks at some moments of the shot.
        let step = times.len().div_ceil(LOOKS).max(1);
        let mut looks = Vec::new();
        for t in times.iter().step_by(step) {
            let pose = posed(scene, *t)?;
            let camera = seen_from(scene, &pose, camera)?;
            looks.push((*t, pose, camera));
        }
        if looks.is_empty() {
            return Err(bad("/labels".into(), "there is no picture to label".into()));
        }

        let mut items = Vec::new();
        let mut wants: Vec<Option<Side>> = Vec::new();
        let mut means = Vec::new();
        // The part of the picture that holds what is pointed at.
        let mut ends = (DVec2::MAX, DVec2::MIN);
        for (i, l) in list.iter().enumerate() {
            let at = |field: &str| format!("{base}/{i}{field}");
            if let Some(n) = l.node.as_ref().filter(|n| !scene.nodes.contains_key(*n)) {
                let mut e = ErrorInfo::new(ErrorCode::UnknownNode, format!("no node named '{n}'"))
                    .with_path(at("/node"))
                    .with_id(n);
                let nodes = scene.ids_of(engine3d_scene::Kind::Node);
                e.candidates = engine3d_scene::ops::suggest(n, nodes);
                return Err(e);
            }
            // The moments at which it is seen count, if there are any.
            let from = l.from.map_or(f64::MIN, |f| f as f64);
            let to = l.to.map_or(f64::MAX, |f| f as f64);
            let mut own: Vec<_> = looks.iter().collect();
            if own.iter().any(|o| (from..=to).contains(&o.0)) {
                own.retain(|o| (from..=to).contains(&o.0));
            }
            let (_, amid, view) = own[own.len() / 2];
            let aim = match (&l.node, l.at) {
                (_, Some(q)) if q.iter().any(|v| !v.is_finite() || v.abs() > 1e12) => {
                    return Err(bad(at("/at"), "must be three ordinary numbers".into()));
                }
                (None, None) => {
                    let m = "a label points at a `node` or at a place, `at`".to_owned();
                    return Err(bad(at(""), m));
                }
                (None, Some(q)) => Aim::World(DVec3::from_array(q)),
                (Some(n), Some(q)) => Aim::On(n.clone(), DVec3::from_array(q)),
                (Some(n), None) => match face_of(scene, amid, view, size, n) {
                    Some(aim) => aim,
                    None if below(scene, amid, n).is_some() => Aim::Middle(n.clone()),
                    None => Aim::On(n.clone(), DVec3::ZERO),
                },
            };
            if l.text.chars().count() > 200 {
                return Err(bad(at("/text"), "is longer than 200 letters".into()));
            }
            wants.push(match l.side.as_deref() {
                None | Some("auto") => None,
                Some("left") => Some(Side::Left),
                Some("right") => Some(Side::Right),
                Some("top") => Some(Side::Top),
                Some("bottom") => Some(Side::Bottom),
                Some("on") => Some(Side::On),
                Some(s) => {
                    let m = format!("unknown side '{s}': left, right, top, bottom, on or auto");
                    return Err(bad(at("/side"), m));
                }
            });
            let (outlines, letter) =
                laid_out(&l.text, letter, w * 0.32, h * 0.5, Align::Center, FONT)
                    .map_err(|(field, m)| bad(at(field), m))?;
            let all = || outlines.iter().flatten();
            let lo = all().fold(DVec2::MAX, |m, q| m.min(*q));
            let hi = all().fold(DVec2::MIN, |m, q| m.max(*q));
            let middle = (lo + hi) * 0.5;
            let turn = |q: &DVec2| DVec2::new(q.x - middle.x, middle.y - q.y);
            let words = outlines.iter().map(|o| o.iter().map(turn).collect());
            let words = words.collect();
            // Cards of one line are all as high, whatever letters they hold.
            let half = (hi - lo) * 0.5;
            let half = half.max(DVec2::new(0.0, 0.66 * letter));
            let pad = DVec2::new(0.75, 0.55) * letter;
            // Where it points on the whole.
            let mut sum = (DVec2::ZERO, 0.0);
            for (_, pose, camera) in own {
                let q = aim.at(scene, pose).and_then(|q| pixel(camera, size, q));
                if let Some(q) = q.filter(|q| inside(*q, size)) {
                    sum = (sum.0 + q, sum.1 + 1.0);
                    ends = (ends.0.min(q), ends.1.max(q));
                }
                let around = l.node.as_ref().and_then(|n| below(scene, pose, n));
                for k in 0..around.map_or(0, |_| 8) {
                    let Some(b) = around else { break };
                    let pick = |bit: usize, a: f64, b: f64| if k & bit == 0 { a } else { b };
                    let q = DVec3::new(
                        pick(1, b.min.x, b.max.x),
                        pick(2, b.min.y, b.max.y),
                        pick(4, b.min.z, b.max.z),
                    );
                    if let Some(q) = pixel(camera, size, q) {
                        let q = q.clamp(DVec2::ZERO, DVec2::new(w, h));
                        ends = (ends.0.min(q), ends.1.max(q));
                    }
                }
            }
            if sum.1 == 0.0 {
                warnings.push(format!(
                    "label '{}' points out of the picture of camera '{camera}': not shown",
                    l.text
                ));
            }
            means.push((sum.1 > 0.0).then(|| sum.0 / sum.1));
            items.push(Item {
                aim,
                words,
                half: half + pad,
                middle: DVec2::ZERO,
                side: Side::Left,
                from,
                to,
            });
        }
        let mut plan = Self {
            size,
            items,
            letter,
            color: stored(color),
            line: stored(line),
            card: card.map(stored),
        };
        if !plan.place(&wants, &means, ends) {
            let m = "there are more labels than fit beside the things: give `size` a smaller value";
            warnings.push(m.into());
        }
        Ok(plan)
    }

    pub fn size(&self) -> [u32; 2] {
        self.size.map(|n| n as u32)
    }

    /// Two columns beside what is pointed at, or two rows above and below things that stand in a
    /// line, each label as near its place as the others let it. False if they do not fit.
    fn place(
        &mut self,
        wants: &[Option<Side>],
        means: &[Option<DVec2>],
        ends: (DVec2, DVec2),
    ) -> bool {
        let page = DVec2::new(self.size[0] as f64, self.size[1] as f64);
        let at = |i: usize| means[i].unwrap_or_default();
        let mut seen: Vec<usize> = (0..means.len()).filter(|i| means[*i].is_some()).collect();
        for i in &seen {
            if wants[*i] == Some(Side::On) {
                self.items[*i].side = Side::On;
                self.items[*i].middle = at(*i);
            }
        }
        seen.retain(|i| wants[*i] != Some(Side::On));
        if seen.is_empty() {
            return true;
        }
        let lo = seen.iter().fold(DVec2::MAX, |m, i| m.min(at(*i)));
        let hi = seen.iter().fold(DVec2::MIN, |m, i| m.max(at(*i)));
        let gap = self.letter * 0.7;
        let margin = self.letter * 1.2;
        let off = 0.05 * page.x;
        let room = page - 2.0 * margin;
        let cards: Vec<DVec2> = self.items.iter().map(|i| 2.0 * i.half + gap).collect();
        // One beside the other in a flat line, with room above and below.
        let tallest = seen.iter().map(|i| cards[*i].y).fold(0.0, f64::max);
        let long: f64 = seen.iter().map(|i| cards[*i].x).sum();
        let flat = seen.len() > 2
            && hi.x - lo.x > (3.0 * (hi.y - lo.y)).max(0.35 * page.x)
            && ends.1.y - ends.0.y + 2.0 * (tallest + off + margin) < page.y
            && long < 1.7 * room.x;
        let rows = match wants.iter().flatten().find(|s| **s != Side::On) {
            Some(side) => side.row(),
            None => flat,
        };
        let pair = match rows {
            true => [Side::Top, Side::Bottom],
            false => [Side::Left, Side::Right],
        };
        let along = |v: DVec2, side: Side| if side.row() { v.x } else { v.y };
        let mut order = seen.clone();
        let narrow = hi.x - lo.x < 0.08 * page.x;
        match narrow {
            true => order.sort_by(|a, b| at(*a).y.total_cmp(&at(*b).y)),
            false => order.sort_by(|a, b| at(*a).x.total_cmp(&at(*b).x)),
        }
        // How much of its length each column or row has taken.
        let mut taken = [0.0f64; 4];
        for i in &seen {
            if let Some(side) = wants[*i] {
                self.items[*i].side = side;
                taken[side as usize] += along(cards[*i], side);
            }
        }
        let free: Vec<usize> = order.into_iter().filter(|i| wants[*i].is_none()).collect();
        for (k, i) in free.iter().enumerate() {
            let first = match (rows, narrow) {
                (true, _) => k % 2 == 0,
                // Alone: on the side that is nearer.
                _ if seen.len() == 1 => at(*i).x <= page.x * 0.5,
                // One below the other: of every two the one further left goes left.
                (false, true) => {
                    let two = free.get(k ^ 1).map(|j| at(*j).x);
                    let own = at(*i).x;
                    two.map_or(k % 4 == 0, |x| own < x || (own == x && k % 2 == 0))
                }
                (false, false) => at(*i).x < (lo.x + hi.x) * 0.5,
            };
            let [near, far] = if first { pair } else { [pair[1], pair[0]] };
            let full = |s: Side| taken[s as usize] + along(cards[*i], s) > along(room, s) + gap;
            let side = if full(near) && !full(far) { far } else { near };
            self.items[*i].side = side;
            taken[side as usize] += along(cards[*i], side);
        }
        let mut fits = true;
        // The rows first: columns stand between them.
        let mut between = (margin, page.y - margin);
        for side in [Side::Top, Side::Bottom, Side::Left, Side::Right] {
            let mut line: Vec<usize> = seen.clone();
            line.retain(|i| self.items[*i].side == side);
            if line.is_empty() {
                continue;
            }
            let on = |i: usize| along(at(i), side);
            line.sort_by(|a, b| on(*a).total_cmp(&on(*b)).then(a.cmp(b)));
            let want: Vec<(f64, f64)> = (line.iter())
                .map(|i| (on(*i), along(cards[*i], side)))
                .collect();
            let (from, to) = match side.row() {
                true => (margin, page.x - margin),
                false => between,
            };
            let (places, ok) = spread(&want, from - gap * 0.5, to + gap * 0.5);
            fits &= ok;
            let deep = |i: usize| 2.0 * along(self.items[i].half.yx(), side);
            let deepest = line.iter().map(|i| deep(*i)).fold(0.0, f64::max);
            // The side of the cards that the lines start from.
            let edge = match side {
                Side::Left => (ends.0.x - off).max(margin + deepest).min(page.x * 0.5),
                Side::Right => (ends.1.x + off)
                    .min(page.x - margin - deepest)
                    .max(page.x * 0.5),
                Side::Top => (ends.0.y - off).max(margin + deepest).min(page.y * 0.5),
                Side::Bottom => (ends.1.y + off)
                    .min(page.y - margin - deepest)
                    .max(page.y * 0.5),
                Side::On => continue,
            };
            match side {
                Side::Top => between.0 = edge + gap,
                Side::Bottom => between.1 = edge - gap,
                _ => {}
            }
            for (i, along) in line.into_iter().zip(places) {
                let inward = side.inward();
                let line = match side.row() {
                    true => DVec2::new(along, edge),
                    false => DVec2::new(edge, along),
                };
                self.items[i].middle = line - inward * self.items[i].half;
            }
        }
        fits
    }

    /// Draw them on the picture of frame `time`, of RGB or RGBA pixels.
    pub fn write(
        &self,
        scene: &Scene,
        camera: &str,
        time: f64,
        pixels: &mut [u8],
    ) -> Result<(), ErrorInfo> {
        let pose = posed(scene, time)?;
        let camera = seen_from(scene, &pose, camera)?;
        let [w, h] = self.size;
        let mut paper = Paper {
            wide: w,
            high: h,
            deep: pixels.len() / (w * h).max(1),
            pixels,
        };
        let shown: Vec<(&Item, DVec2, f32)> = (self.items.iter())
            .filter_map(|i| {
                let near = (time - i.from + 1.0).min(i.to - time + 1.0);
                let seen = (near / FADE).clamp(0.0, 1.0) as f32;
                let at = pixel(&camera, self.size, i.aim.at(scene, &pose)?)?;
                let there = seen > 0.0 && i.middle != DVec2::ZERO && inside(at, self.size);
                there.then_some((i, at, seen))
            })
            .collect();
        let thin = (self.letter * 0.13).max(1.2);
        let under = self.card.unwrap_or_else(|| other(self.line));
        // All lines first, so that none runs over words.
        for (item, at, seen) in shown.iter().filter(|s| s.0.side != Side::On) {
            let inward = item.side.inward();
            let from = item.middle + inward * item.half;
            let bend = from + inward * self.letter * 0.9;
            let line = |thick: f64, dot: f64| {
                let circle = |q: DVec2, r: f64| round(q, DVec2::splat(r), r);
                vec![
                    stroke(from, bend, thick),
                    circle(bend, thick * 0.5),
                    stroke(bend, *at, thick),
                    circle(*at, dot),
                ]
            };
            let dot = self.letter * 0.26;
            paper.fill(&line(thin * 2.4, dot + thin), under, seen * 0.75);
            paper.fill(&line(thin, dot), self.line, *seen);
        }
        for (item, at, seen) in &shown {
            let middle = match item.side {
                Side::On => *at,
                _ => item.middle,
            };
            let words: Vec<Vec<DVec2>> = (item.words.iter())
                .map(|o| o.iter().map(|q| *q + middle).collect())
                .collect();
            match self.card {
                Some(card) => {
                    let corner = self.letter * 0.45;
                    let rim = round(middle, item.half + thin * 0.5, corner + thin * 0.5);
                    paper.fill(&[rim], self.line, seen * 0.55);
                    let face = round(middle, item.half - thin * 0.2, corner);
                    paper.fill(&[face], card, *seen);
                }
                None => paper.glow(&words, self.letter * 0.16, other(self.color), seen * 0.8),
            }
            paper.fill(&words, self.color, *seen);
        }
        Ok(())
    }
}

fn inside(q: DVec2, [w, h]: [usize; 2]) -> bool {
    (0.0..=w as f64).contains(&q.x) && (0.0..=h as f64).contains(&q.y)
}

/// Black behind light letters, white behind dark ones.
fn other(c: [f32; 3]) -> [f32; 3] {
    let light = c[0] * 0.3 + c[1] * 0.6 + c[2] * 0.1;
    if light > 110.0 {
        [0.0; 3]
    } else {
        [255.0; 3]
    }
}

/// Middles of things so tall, in this order, each as near as can be to where it wants to be,
/// between `top` and `end`. False if they do not fit.
fn spread(want: &[(f64, f64)], top: f64, end: f64) -> (Vec<f64>, bool) {
    // Groups that touch: their first, how many, the sum of the tops they want for the first.
    let mut groups: Vec<(usize, usize, f64)> = Vec::new();
    let mut before = Vec::with_capacity(want.len());
    let mut sum = 0.0;
    for (i, (y, tall)) in want.iter().enumerate() {
        before.push(sum);
        // Of the first of all, as if they all touched.
        let mut new = (i, 1, y - tall * 0.5 - sum);
        while let Some(g) = groups.last() {
            if g.2 / g.1 as f64 <= new.2 / new.1 as f64 {
                break;
            }
            new = (g.0, g.1 + new.1, g.2 + new.2);
            groups.pop();
        }
        groups.push(new);
        sum += tall;
    }
    let ok = sum <= end - top + 1e-6;
    let mut out = Vec::with_capacity(want.len());
    for (from, n, s) in groups {
        let first = (s / n as f64).min(end - sum).max(top);
        for i in from..from + n {
            out.push(first + before[i] + want[i].1 * 0.5);
        }
    }
    (out, ok)
}

/// A straight line of some width.
fn stroke(a: DVec2, b: DVec2, wide: f64) -> Vec<DVec2> {
    let side = (b - a).normalize_or_zero().perp() * wide * 0.5;
    vec![a - side, b - side, b + side, a + side]
}

/// A box with round corners, or a circle where they are all of it.
fn round(middle: DVec2, half: DVec2, corner: f64) -> Vec<DVec2> {
    let corner = corner.min(half.min_element()).max(0.0);
    let inner = half - corner;
    (0..32)
        .map(|k| {
            let quarter = k / 8;
            let turn = (f64::from(k % 8) / 7.0 + f64::from(quarter)) * std::f64::consts::FRAC_PI_2;
            let to = DVec2::from_angle(turn);
            let sign = [(1.0, 1.0), (-1.0, 1.0), (-1.0, -1.0), (1.0, -1.0)][quarter as usize];
            middle + inner * DVec2::new(sign.0, sign.1) + to * corner
        })
        .collect()
}

struct Paper<'a> {
    wide: usize,
    high: usize,
    deep: usize,
    pixels: &'a mut [u8],
}

impl Paper<'_> {
    /// The share of each pixel inside the outlines, with the corner and width of that piece.
    fn cover(&self, of: &[Vec<DVec2>], more: f64) -> Option<([usize; 4], Vec<f32>)> {
        let all = || of.iter().flatten();
        let lo = all().fold(DVec2::MAX, |m, q| m.min(*q)) - more - 1.0;
        let hi = all().fold(DVec2::MIN, |m, q| m.max(*q)) + more + 1.0;
        let end = |v: f64, most: usize| v.ceil().clamp(0.0, most as f64) as usize;
        let (x, y) = (lo.x.max(0.0) as usize, lo.y.max(0.0) as usize);
        let (r, d) = (end(hi.x, self.wide), end(hi.y, self.high));
        if r <= x || d <= y {
            return None;
        }
        let (w, h) = (r - x, d - y);
        let mut sum = vec![0.0f32; (w + 2) * h];
        for o in of {
            for i in 0..o.len() {
                let at = |q: DVec2| [q.x - x as f64, q.y - y as f64];
                draw(&mut sum, w, h, at(o[i]), at(o[(i + 1) % o.len()]));
            }
        }
        let mut out = Vec::with_capacity(w * h);
        for row in sum.chunks_exact(w + 2) {
            let mut all = 0.0;
            out.extend(row[..w].iter().map(|v| {
                all += v;
                all.abs().min(1.0)
            }));
        }
        Some(([x, y, w, h], out))
    }

    fn fill(&mut self, of: &[Vec<DVec2>], color: [f32; 3], much: f32) {
        if let Some((at, cover)) = self.cover(of, 0.0) {
            self.lay(at, &cover, color, much);
        }
    }

    /// A soft edge of another colour round letters.
    fn glow(&mut self, of: &[Vec<DVec2>], soft: f64, color: [f32; 3], much: f32) {
        let r = soft.max(1.0);
        if let Some((at, mut cover)) = self.cover(of, r * 3.0) {
            blur(&mut cover, at[2], at[3], r as usize);
            blur(&mut cover, at[2], at[3], r as usize);
            cover.iter_mut().for_each(|v| *v = (*v * 2.2).min(1.0));
            self.lay(at, &cover, color, much);
        }
    }

    fn lay(&mut self, [x, y, w, _]: [usize; 4], cover: &[f32], color: [f32; 3], much: f32) {
        for (k, row) in cover.chunks_exact(w).enumerate() {
            let first = ((y + k) * self.wide + x) * self.deep;
            let to = self.pixels[first..first + w * self.deep].chunks_exact_mut(self.deep);
            for (c, v) in to.zip(row) {
                let v = v * much;
                if v <= 0.0 {
                    continue;
                }
                // How much of the picture stays below, and how much there is then.
                let was = if self.deep == 4 {
                    f32::from(c[3]) / 255.0
                } else {
                    1.0
                };
                let stays = was * (1.0 - v);
                let all = v + stays;
                for (c, new) in c.iter_mut().zip(color) {
                    *c = ((new * v + f32::from(*c) * stays) / all + 0.5) as u8;
                }
                if self.deep == 4 {
                    c[3] = (all * 255.0 + 0.5) as u8;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn things_that_want_the_same_place_share_it() {
        let (y, ok) = spread(&[(50.0, 10.0), (50.0, 10.0), (50.0, 20.0)], 0.0, 100.0);
        assert!(ok);
        // As a whole round the wish, without gaps or overlaps.
        assert!((y[1] - y[0] - 10.0).abs() < 1e-9 && (y[2] - y[1] - 15.0).abs() < 1e-9);
        assert!((y.iter().sum::<f64>() / 3.0 - 50.0).abs() < 1e-9, "{y:?}");
        // Those far apart stay where they want.
        let (y, _) = spread(&[(20.0, 10.0), (80.0, 10.0)], 0.0, 100.0);
        assert_eq!(y, [20.0, 80.0]);
        // At the edge they are pushed in, in order.
        let (y, ok) = spread(&[(1.0, 10.0), (2.0, 10.0), (99.0, 10.0)], 0.0, 100.0);
        assert!(ok);
        assert_eq!(y, [5.0, 15.0, 95.0]);
        let (_, ok) = spread(&[(1.0, 60.0), (2.0, 60.0)], 0.0, 100.0);
        assert!(!ok);
    }

    #[test]
    fn a_card_covers_its_middle_and_see_through_pictures_become_solid_there() {
        let mut pixels = vec![0u8; 40 * 30 * 4];
        let mut paper = Paper {
            wide: 40,
            high: 30,
            deep: 4,
            pixels: &mut pixels,
        };
        paper.fill(
            &[round(DVec2::new(20.0, 15.0), DVec2::new(10.0, 6.0), 3.0)],
            [255.0, 0.0, 0.0],
            1.0,
        );
        // Half out of the picture is no trouble.
        paper.fill(
            &[stroke(DVec2::new(-9.0, 2.0), DVec2::new(5.0, 2.0), 2.0)],
            [9.0; 3],
            1.0,
        );
        let at = |x: usize, y: usize| pixels[(y * 40 + x) * 4..][..4].to_vec();
        assert_eq!(at(20, 15), [255, 0, 0, 255]);
        // The arc just touches the pixel in the corner, where a square one would fill it.
        assert!(at(10, 9)[3] < 20, "the corner is round");
        assert_eq!(at(35, 15), [0; 4]);
        assert_eq!(at(3, 2), [9, 9, 9, 255]);
    }
}
