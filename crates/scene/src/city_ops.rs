//! `city.create`: streets, buildings, parks, traffic and people in one go.

use std::sync::Arc;

use engine3d_protocol::{self as p, CityStyle, ErrorCode, ErrorInfo, RoadSide};
use engine3d_things::city::{
    self, Ask, Spot, Streets, Style, HALF, KERB, LENSES, LENS_COLORS, TREES,
};
use engine3d_things::{make, traffic, Kind, Look};
use glam::{DMat4, DQuat, DVec3};
use serde_json::{json, Value};

use super::super::{attach, detach, finite3, new_id, new_id_at, value_ops, Changes, Ctx};
use super::along_ops::Drive;
use super::copy_ops::{Tree, Way};
use super::person_ops::{seed, several, stand, within};
use super::physics_ops::frames_per_second;
use super::thing_ops::assemble;
use super::{move_ops, tree_ops};
use crate::model::{Light, Material, Node, Scene, Trs};

const MOST_CARS: u32 = 200;
const MOST_PEOPLE: u32 = 60;
/// How fast people walk, and how many different ones there are.
const PACE: f64 = 1.35;
const FACES: usize = 6;
/// Frames they walk before the first, so that nobody sets off all at once.
const EARLY: i64 = 45;

/// Puts copies of a few designs where they belong below the city.
struct Stamp<'a> {
    cx: &'a Ctx,
    /// The first of each design that stands, from which the others are copied.
    first: Vec<Option<(String, Tree)>>,
}

impl<'a> Stamp<'a> {
    fn new(cx: &'a Ctx, designs: usize) -> Stamp<'a> {
        Stamp {
            cx,
            first: (0..designs).map(|_| None).collect(),
        }
    }

    /// `make` builds the design as the node `id`, wherever that is.
    fn put(
        &mut self,
        scene: &mut Scene,
        city: Option<&str>,
        id: &str,
        s: &Spot,
        ch: &mut Changes,
        make: impl FnOnce(&mut Scene, &mut Changes) -> Result<(), ErrorInfo>,
    ) -> Result<(), ErrorInfo> {
        let place = Trs {
            translation: s.at,
            rotation: DQuat::from_rotation_y(s.deg.to_radians()).to_array(),
            scale: [s.scale; 3],
        };
        match &self.first[s.kind] {
            None => {
                make(scene, ch)?;
                let old = scene.nodes[id].parent.clone();
                detach(scene, id, old.as_deref());
                let mut n = Node::clone(&scene.nodes[id]);
                (n.parent, n.local) = (city.map(str::to_owned), place);
                scene.nodes.insert(id.to_owned(), n.into());
                attach(scene, id, city);
                let tree = Tree::of(scene, self.cx, id)?;
                self.first[s.kind] = Some((id.to_owned(), tree));
            }
            Some((_, tree)) => {
                let way = Way::between(&tree.root.local, &place);
                tree.copy(scene, self.cx, ("id", id), &way, ch)?;
            }
        }
        Ok(())
    }
}

fn op<T: serde::de::DeserializeOwned>(v: Value) -> T {
    serde_json::from_value(v).expect("a valid op")
}

/// The cars there are, how long they are, and how often one sees them.
fn cars(lit: bool, seed: u64) -> Vec<(Look, f64, u32)> {
    let paint = [
        [0.55, 0.55, 0.54],
        [0.022, 0.024, 0.028],
        [0.30, 0.31, 0.32],
        [0.72, 0.72, 0.70],
        [0.30, 0.018, 0.014],
        [0.025, 0.07, 0.20],
        [0.13, 0.15, 0.14],
    ];
    let mut out: Vec<(Kind, [f64; 3], f64, u32)> =
        paint.iter().map(|c| (Kind::Car, *c, 4.6, 3)).collect();
    out.push((Kind::Car, [0.70, 0.36, 0.012], 4.6, 4));
    out.push((Kind::Van, [0.70, 0.70, 0.68], 5.6, 2));
    out.push((Kind::Van, [0.05, 0.12, 0.22], 5.6, 1));
    out.push((Kind::Truck, [0.40, 0.05, 0.03], 9.0, 1));
    out.push((Kind::Bus, [0.45, 0.03, 0.02], 11.5, 1));
    out.into_iter()
        .map(|(kind, c, long, often)| {
            let look = Look {
                kind,
                size: None,
                color: Some(c),
                second: None,
                floors: None,
                lit,
                ceiling: false,
                front: false,
                seed,
            };
            (look, long, often)
        })
        .collect()
}

/// Picks by how often each is seen; `n` is any number.
fn pick(list: &[(Look, f64, u32)], n: usize, small: bool) -> usize {
    let fits = |i: &usize| !small || list[*i].1 < 5.7;
    let all: Vec<usize> = (0..list.len())
        .filter(fits)
        .flat_map(|i| std::iter::repeat_n(i, list[i].2 as usize))
        .collect();
    all[n % all.len()]
}

pub(in crate::ops) fn city_create(
    scene: &mut Scene,
    cx: &Ctx,
    o: &p::CityCreate,
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    new_id(scene, cx, &o.id)?;
    let id = o.id.as_str();
    let bad = |field: &str, m: String| Err(cx.err(ErrorCode::InvalidValue, field, m).with_id(id));
    let blocks = o.blocks.unwrap_or([3, 3]);
    if let Some(i) = blocks.iter().position(|n| !(1..=8).contains(n)) {
        let m = format!("a city has 1 to 8 blocks each way, got {}", blocks[i]);
        return bad(&format!("blocks/{i}"), m);
    }
    for (i, s) in o.block_size.iter().flatten().enumerate() {
        within(cx, &format!("block_size/{i}"), Some(*s), 40.0, 200.0)?;
    }
    if let Some(f) = o.floors.filter(|f| !(1..=60).contains(f)) {
        return bad("floors", format!("floors must be 1 to 60, got {f}"));
    }
    let count = blocks[0] * blocks[1];
    let parks = o.parks.unwrap_or(u32::from(count >= 6));
    if parks > count {
        return bad(
            "parks",
            format!("{parks} parks do not fit in {count} blocks"),
        );
    }
    let driving = o.cars.unwrap_or(5 * count);
    if driving > MOST_CARS {
        return bad(
            "cars",
            format!("cars must be 0 to {MOST_CARS}, got {driving}"),
        );
    }
    let walking = o.people.unwrap_or(0);
    if walking > MOST_PEOPLE {
        return bad(
            "people",
            format!("people must be 0 to {MOST_PEOPLE}, got {walking}"),
        );
    }
    let to = o.to.unwrap_or(240);
    if !(0..=move_ops::MAX_FRAMES as i64).contains(&to) {
        let most = move_ops::MAX_FRAMES;
        return bad("to", format!("to must be frame 0 to {most}, got {to}"));
    }
    let at = finite3(cx, "at", o.at.unwrap_or_default())?;
    let turn = within(cx, "facing_deg", o.facing_deg, -3600.0, 3600.0)?.unwrap_or(0.0);
    let lit = o.lit.unwrap_or(false);
    let seed = seed(o.seed, id);
    let style = match o.style.unwrap_or(CityStyle::Downtown) {
        CityStyle::Downtown => Style::Downtown,
        CityStyle::Town => Style::Town,
        CityStyle::Suburb => Style::Suburb,
    };
    let plan = city::city(&Ask {
        blocks: blocks.map(|n| n as usize),
        block: o.block_size,
        style,
        floors: o.floors,
        parks: parks as usize,
        left: o.drive_on == Some(RoadSide::Left),
        lit,
        seed,
    });

    let whole = (
        DVec3::from_array(at),
        DQuat::from_rotation_y(turn.to_radians()),
    );
    assemble(scene, cx, id, &plan.ground, &[], whole, ch)?;
    let mut root = Node::clone(&scene.nodes[id]);
    root.one = false;
    scene.nodes.insert(id.to_owned(), root.into());

    let still = (DVec3::ZERO, DQuat::IDENTITY);
    let mut stamp = Stamp::new(cx, plan.designs.len());
    for (n, s) in plan.buildings.iter().enumerate() {
        let name = format!("{id}_building_{}", n + 1);
        stamp.put(scene, Some(id), &name, s, ch, |scene, ch| {
            assemble(scene, cx, &name, &plan.designs[s.kind], &[], still, ch).map(|_| ())
        })?;
    }
    let trees = o.trees.unwrap_or(true);
    if trees {
        plant(scene, cx, id, &plan.trees, ch)?;
    }
    for (what, spots, kind) in [
        ("lamp", &plan.lamps, Kind::StreetLamp),
        ("bench", &plan.benches, Kind::Bench),
    ] {
        let mut stamp = Stamp::new(cx, 1);
        let look = Look {
            kind,
            size: (kind == Kind::StreetLamp).then_some([0.4, 6.5, 2.0]),
            color: None,
            second: None,
            floors: None,
            lit,
            ceiling: false,
            front: false,
            seed,
        };
        let kit = make(&look).0;
        for (n, s) in spots.iter().enumerate() {
            let name = format!("{id}_{what}_{}", n + 1);
            stamp.put(scene, Some(id), &name, s, ch, |scene, ch| {
                assemble(scene, cx, &name, &kit, &[], still, ch).map(|_| ())
            })?;
            if lit && kind == Kind::StreetLamp {
                let q = whole.1 * DQuat::from_rotation_y(s.deg.to_radians());
                let foot = whole.1 * DVec3::from_array(s.at) + whole.0;
                let light = Light::Point {
                    position: (foot + q * DVec3::new(0.0, 6.3, 2.0)).to_array(),
                    lumens: 45000.0,
                    color: [1.0, 0.72, 0.42],
                    range: Some(40.0),
                    radius: Some(0.12),
                    // There are so many, and next to nothing between them and the street.
                    profile: None,
                    turn: None,
                    shadows: false,
                };
                let own = format!("{name}_light");
                new_id_at(scene, cx, "id", &own)?;
                scene.lights.insert(own.clone(), Arc::new(light));
                ch.create_quietly(&own);
            }
        }
    }

    let fps = frames_per_second(scene);
    let garage = cars(lit, seed);
    let mut stamp = Stamp::new(cx, garage.len());
    let mut wheels: Vec<Option<(String, Drive)>> = garage.iter().map(|_| None).collect();
    let kinds: Vec<usize> = (0..driving as usize)
        .map(|n| pick(&garage, n * 7 + (seed % 97) as usize, false))
        .collect();
    let lengths: Vec<f64> = kinds.iter().map(|k| garage[*k].1).collect();
    let rides = traffic::drive(&plan.streets, &lengths, to as usize, fps, seed);
    let on_the_way = rides.len();
    let mut longest = 0.0f64;
    for (n, r) in rides.iter().enumerate() {
        let kind = kinds[r.car];
        let name = format!("{id}_car_{}", n + 1);
        // Only as much of its way as it goes, and that well behind and ahead of it.
        let (from, until) = (r.gone[0], r.gone[r.gone.len() - 1]);
        longest = longest.max(until - from);
        let cut = |s: f64| ((s / 0.5).max(0.0) as usize).min(r.path.len() - 1);
        let (a, b) = (cut(from - 12.0), cut(until + 13.0));
        let path: Vec<[f64; 3]> = r.path[a..=b].iter().map(|q| [q[0], 0.0, q[1]]).collect();
        let gone: Vec<f64> = r.gone.iter().map(|s| s - a as f64 * 0.5).collect();
        let here = gone[0];
        let i = ((here / 0.5) as usize).min(path.len() - 2);
        let (p, q) = (DVec3::from_array(path[i]), DVec3::from_array(path[i + 1]));
        let s = Spot {
            kind,
            at: p.lerp(q, here / 0.5 - i as f64).to_array(),
            deg: f64::atan2(q.x - p.x, q.z - p.z).to_degrees(),
            scale: 1.0,
        };
        stamp.put(scene, Some(id), &name, &s, ch, |scene, ch| {
            assemble(
                scene,
                cx,
                &name,
                &make(&garage[kind].0).0.lighter(0.3, false),
                &[],
                still,
                ch,
            )
            .map(|_| ())
        })?;
        if to == 0 {
            continue;
        }
        let drive = match &wheels[kind] {
            Some((old, d)) => d.named(old, &name),
            None => {
                let d = Drive::of(scene, cx, &name, ch)?;
                let own = d.named(&name, &name);
                wheels[kind] = Some((name.clone(), d));
                own
            }
        };
        drive.go(scene, &name, &path, &gone, garage[kind].1 * 0.3, ch);
    }
    if o.parked.unwrap_or(true) {
        let mut stamp = Stamp::new(cx, garage.len());
        for (n, s) in plan.parked.iter().enumerate() {
            let kind = pick(&garage, s.kind, true);
            let name = format!("{id}_parked_{}", n + 1);
            stamp.put(
                scene,
                Some(id),
                &name,
                &Spot { kind, ..*s },
                ch,
                |scene, ch| {
                    assemble(
                        scene,
                        cx,
                        &name,
                        &make(&garage[kind].0).0.lighter(0.2, true),
                        &[],
                        still,
                        ch,
                    )
                    .map(|_| ())
                },
            )?;
        }
    }
    switch_lights(scene, cx, id, to, fps, ch)?;
    if walking > 0 {
        walk(
            scene,
            cx,
            o,
            &plan.streets,
            (walking as usize, to, seed),
            whole,
            ch,
        )?;
    }

    // The notes tell of its parts.
    let own = format!("{id}_");
    for name in ch.created.clone().iter().filter(|c| c.starts_with(&own)) {
        ch.hush(name);
    }
    let world = DMat4::from_rotation_translation(whole.1, whole.0);
    let show = |p: [f64; 3]| {
        let p = world.transform_point3(DVec3::from_array(p));
        format!("[{:.1},{:.1},{:.1}]", p.x, p.y, p.z)
    };
    let [w, d] = plan.size;
    let list = |v: &[f64]| {
        let v: Vec<String> = v.iter().map(|x| format!("{x:.1}")).collect();
        v.join(", ")
    };
    let s = &plan.streets;
    let mid = |v: &[f64]| (v[v.len() / 2 - 1] + v[v.len() / 2]) / 2.0;
    let (z, x) = (s.zs[s.zs.len() / 2], s.xs[s.xs.len() / 2]);
    let high = plan.tallest;
    let near = if s.left { -1.0 } else { 1.0 };
    let more = if (on_the_way as u32) < driving {
        format!(" (of {driving}: the streets are full)")
    } else {
        String::new()
    };
    ch.notes.push(format!(
        "{id}: {w:.0} x {d:.0} m, tallest {high:.0} m; {} buildings, {} trees, {} lamps, \
         {on_the_way} cars drive{more}, up to {longest:.0} m, {} parked, {walking} people; streets \
         along z at x {} and along x at z {} (before `at` and `facing_deg`), 11 m of road and 4 m \
         of pavement ({KERB} m high) on each side",
        plan.buildings.len(),
        if trees { plan.trees.len() } else { 0 },
        plan.lamps.len(),
        if o.parked.unwrap_or(true) {
            plan.parked.len()
        } else {
            0
        },
        list(&s.xs),
        list(&s.zs),
    ));
    let bright = if lit {
        "for dusk light.sun elevation_deg -6 and exposure_ev100 5"
    } else {
        "for a street in the shade of towers bounce true and exposure_ev100 12"
    };
    ch.notes.push(format!(
        "{id}: good views with camera.look_at: along a street eye {} target {}; from above eye {} \
         target {}; over the roofs eye {} target {}; render preset \"sky\", ground true with a green ground_color for the land around, {bright}",
        show([s.xs[0] + 14.0, 1.7, z + near * (HALF + 1.6)]),
        show([mid(&s.xs) + 40.0, 6.0, z]),
        show([w * 0.62, high.max(20.0) * 0.9 + 60.0, d * 0.85]),
        show([0.0, high * 0.2, 0.0]),
        show([x - 3.0, high.max(12.0) * 0.45 + 6.0, d / 2.0 + 25.0]),
        show([x, high * 0.35, -d * 0.2]),
    ));
    Ok(())
}

/// Grows a few trees and plants them everywhere.
fn plant(
    scene: &mut Scene,
    cx: &Ctx,
    id: &str,
    spots: &[Spot],
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    let kinds = [
        ("street_tree", "oak", 7.0, 0.32),
        ("park_tree", "oak", 10.5, 0.32),
        ("birch", "birch", 9.0, 0.32),
        ("bush", "bush", 1.25, 0.25),
    ];
    let mut stamp = Stamp::new(cx, TREES);
    let plants = format!("{id}_plants_mat");
    for (n, s) in spots.iter().enumerate() {
        let name = format!("{id}_tree_{}", n + 1);
        stamp.put(scene, Some(id), &name, s, ch, |scene, ch| {
            if !scene.materials.contains_key(&plants) {
                new_id_at(scene, cx, "id", &plants)?;
                let m = Material {
                    base_color: [1.0; 4],
                    roughness: 0.75,
                    ..Material::default()
                };
                scene.materials.insert(plants.clone(), m.into());
                ch.create_quietly(&plants);
            }
            let (own, kind, height, detail) = kinds[s.kind];
            let mesh = format!("{id}_{own}_mesh");
            let t = json!({"id": mesh, "kind": kind, "height": height, "detail": detail, "seed": 3 + s.kind});
            tree_ops::tree(scene, cx, &op(t), ch)?;
            new_id_at(scene, cx, "id", &name)?;
            let n = Node {
                parent: None,
                children: Vec::new(),
                mesh: Some(mesh),
                material: Some(plants.clone()),
                local: Trs::default(),
                visible: true,
                skin: None,
                shapes: Default::default(),
                materials: Default::default(),
                whole: None,
                one: false,
            };
            scene.nodes.insert(name.clone(), n.into());
            attach(scene, &name, None);
            ch.create_quietly(&name);
            Ok(())
        })?;
    }
    Ok(())
}

/// Lets the lenses of all signals glow in turn.
fn switch_lights(
    scene: &mut Scene,
    cx: &Ctx,
    id: &str,
    to: i64,
    fps: f64,
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    let mut times = vec![0.0];
    times.extend(traffic::changes(to as f64 / fps));
    for (axis, names) in LENSES.iter().enumerate() {
        for (i, name) in names.iter().enumerate() {
            let mat = format!("{id}_{name}_mat");
            if !scene.materials.contains_key(&mat) {
                return Ok(());
            }
            let state = [
                traffic::Light::Red,
                traffic::Light::Yellow,
                traffic::Light::Green,
            ][i];
            let mut keys: Vec<(i64, [f64; 3])> = Vec::new();
            for t in &times {
                let on = traffic::lights(t + 0.001)[axis] == state;
                let glow = if on {
                    LENS_COLORS[i].map(|v| v * 9.0)
                } else {
                    [0.0; 3]
                };
                let f = (t * fps).ceil() as i64;
                if keys.last().is_none_or(|k| k.1 != glow) {
                    keys.push((f, glow));
                }
            }
            let v = json!({"id": mat, "keys": {"emissive": keys}, "interpolation": "step"});
            value_ops::value_animate(scene, cx, &op(v), ch)?;
        }
    }
    Ok(())
}

/// People who walk round the blocks: two lanes on each pavement, one for each way round.
fn walk(
    scene: &mut Scene,
    cx: &Ctx,
    o: &p::CityCreate,
    s: &Streets,
    (count, to, seed): (usize, i64, u64),
    (at, q): (DVec3, DQuat),
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    let id = &o.id;
    let fps = frames_per_second(scene);
    let far = PACE * (to + EARLY) as f64 / fps + 2.0;
    let rings: Vec<[f64; 4]> = (s.xs.windows(2))
        .flat_map(|x| s.zs.windows(2).map(move |z| [x[0], x[1], z[0], z[1]]))
        .collect();
    let told = ch.notes.len();
    let looks: [Value; FACES] = [
        json!({"sex": "female", "age": 30, "top": "jacket", "bottom_color": [0.03, 0.05, 0.10]}),
        json!({"sex": "male", "age": 42, "top": "shirt", "shoes": "formal"}),
        json!({"sex": "female", "age": 24, "top": "sweater", "top_color": [0.42, 0.10, 0.03]}),
        json!({"sex": "male", "age": 27, "top": "tshirt", "bottom_color": [0.04, 0.06, 0.11]}),
        json!({"sex": "female", "age": 58, "top": "sweater"}),
        json!({"sex": "male", "age": 65, "top": "jacket", "top_color": [0.10, 0.09, 0.07]}),
    ];
    // The ID is that of the first of each, who is the one to be copied.
    let asks: Vec<p::CharacterCreate> = (looks.into_iter().zip(1..).take(count))
        .map(|(mut look, n)| {
            look["id"] = json!(format!("{id}_person_{n}"));
            op(look)
        })
        .collect();
    let mut made: Vec<_> = several(cx, &asks)?.into_iter().map(Some).collect();
    let mut stamp = Stamp::new(cx, FACES);
    let mut ways = Vec::new();
    for n in 0..count {
        let r = rings[(n * 5 + (seed % 11) as usize) % rings.len()];
        let on = (n / 2).is_multiple_of(2);
        let off = HALF + if on { 2.1 } else { 3.1 };
        let [x0, x1, z0, z1] = [r[0] + off, r[1] - off, r[2] + off, r[3] - off];
        let mut ring = [[x0, z0], [x1, z0], [x1, z1], [x0, z1]];
        if !on {
            ring.reverse();
        }
        let sides: Vec<f64> = (0..4)
            .map(|i| {
                let (a, b) = (ring[i], ring[(i + 1) % 4]);
                (b[0] - a[0]).abs() + (b[1] - a[1]).abs()
            })
            .collect();
        let round: f64 = sides.iter().sum();
        // Those in one ring are spread by the golden ratio, so they never meet.
        let mut left = (n as f64 * 0.618_034 + 0.13).fract() * round;
        let mut side = 0;
        while left > sides[side] {
            left -= sides[side];
            side = (side + 1) % 4;
        }
        let place = |side: usize, u: f64| {
            let (a, b) = (ring[side], ring[(side + 1) % 4]);
            let t = u / sides[side];
            let p = [a[0] + (b[0] - a[0]) * t, KERB, a[1] + (b[1] - a[1]) * t];
            (q * DVec3::from_array(p) + at).to_array()
        };
        let start = place(side, left);
        let (mut path, mut gone, mut i, mut u) = (Vec::new(), 0.0, side, left);
        while gone < far {
            let step = (far - gone).min(sides[i] - u);
            path.push(place(i, u + step));
            gone += step;
            (i, u) = ((i + 1) % 4, 0.0);
        }
        let name = format!("{id}_person_{}", n + 1);
        let ahead = DVec3::from_array(path[0]) - DVec3::from_array(start);
        let deg = f64::atan2(ahead.x, ahead.z).to_degrees();
        let kind = n % FACES;
        let spot = Spot {
            kind,
            at: start,
            deg,
            scale: 1.0,
        };
        // Beside the city, not below it: they walk in the world.
        stamp.put(scene, None, &name, &spot, ch, |scene, ch| {
            let Some(who) = made[kind].take() else {
                return Ok(());
            };
            stand(scene, cx, &asks[kind], || who, ch)
        })?;
        ways.push((name, path));
    }
    for (name, path) in ways.iter().filter(|_| to > 0) {
        let steps = json!([{"kind": "walk", "to": path, "speed": PACE}]);
        let m = json!({"character": name, "steps": steps, "from": -EARLY});
        move_ops::character_move(scene, cx, &op(m), ch)?;
    }
    // What a person is made of, every one of them, is too much to tell.
    ch.notes.truncate(told);
    Ok(())
}
