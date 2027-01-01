//! `model.create`: ready-made furniture, vehicles and buildings.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use engine3d_geometry::noise;
use engine3d_geometry::Aabb;
use engine3d_protocol::{self as p, ErrorCode, ErrorInfo, ModelKind as M};
use engine3d_things::home::{self, HomeAsk, StairAsk};
use engine3d_things::kit::Kit;
use engine3d_things::plan::{self, DoorAsk, RoomAsk, WindowAsk};
use engine3d_things::{make, Kind, Look, Paint};
use glam::{DMat4, DQuat, DVec2, DVec3};

use super::super::{attach, constraint_ops, detach, finite3, new_id, new_id_at, Changes, Ctx};
use super::person_ops::{color, seed, within};
use super::stand_ops;
use crate::model::{Finish, Light, Material, MeshAsset, Node, Scene, TextureAsset, Trs};
use crate::Pose;

fn kind(k: M) -> Kind {
    match k {
        M::Chair => Kind::Chair,
        M::Armchair => Kind::Armchair,
        M::Sofa => Kind::Sofa,
        M::Stool => Kind::Stool,
        M::Bench => Kind::Bench,
        M::Table => Kind::Table,
        M::RoundTable => Kind::RoundTable,
        M::Desk => Kind::Desk,
        M::Bed => Kind::Bed,
        M::Bookcase => Kind::Bookcase,
        M::Cabinet => Kind::Cabinet,
        M::Wardrobe => Kind::Wardrobe,
        M::TableLamp => Kind::TableLamp,
        M::FloorLamp => Kind::FloorLamp,
        M::StreetLamp => Kind::StreetLamp,
        M::Car => Kind::Car,
        M::Van => Kind::Van,
        M::Truck => Kind::Truck,
        M::Bus => Kind::Bus,
        M::Sailboat => Kind::Sailboat,
        M::House => Kind::House,
        M::Apartments => Kind::Apartments,
        M::Office => Kind::Office,
        M::Shop => Kind::Shop,
        M::Barn => Kind::Barn,
        M::Room => Kind::Room,
        M::Counter => Kind::Counter,
        M::Kitchen => Kind::Kitchen,
        M::Fridge => Kind::Fridge,
        M::Stove => Kind::Stove,
        M::WashingMachine => Kind::WashingMachine,
        M::Washbasin => Kind::Washbasin,
        M::Toilet => Kind::Toilet,
        M::Bathtub => Kind::Bathtub,
        M::Television => Kind::Television,
        M::Laptop => Kind::Laptop,
        M::Phone => Kind::Phone,
        M::Cup => Kind::Cup,
        M::Glass => Kind::Glass,
        M::Bottle => Kind::Bottle,
        M::Plate => Kind::Plate,
        M::Bowl => Kind::Bowl,
        M::Tray => Kind::Tray,
        M::Vase => Kind::Vase,
        M::PottedPlant => Kind::PottedPlant,
        M::Book => Kind::Book,
        M::Picture => Kind::Picture,
        M::Clock => Kind::Clock,
        M::Rug => Kind::Rug,
        M::Pillow => Kind::Pillow,
        M::PendantLamp => Kind::PendantLamp,
        M::Bin => Kind::Bin,
        M::Fence => Kind::Fence,
        M::TrafficLight => Kind::TrafficLight,
        M::Parasol => Kind::Parasol,
        M::Curtains => Kind::Curtains,
        M::Blanket => Kind::Blanket,
        M::Basket => Kind::Basket,
        M::Backdrop => Kind::Backdrop,
        M::Bicycle => Kind::Bicycle,
        M::Airplane => Kind::Airplane,
        M::SmallPlane => Kind::SmallPlane,
        M::Helicopter => Kind::Helicopter,
        M::HotAirBalloon => Kind::HotAirBalloon,
        M::Rocket => Kind::Rocket,
        M::Tent => Kind::Tent,
        M::Balloons => Kind::Balloons,
        M::Gift => Kind::Gift,
        M::Cake => Kind::Cake,
        M::Guitar => Kind::Guitar,
        M::WallShelf => Kind::WallShelf,
        M::CoatRack => Kind::CoatRack,
        M::Boots => Kind::Boots,
        M::Teddy => Kind::Teddy,
        M::ToyBlocks => Kind::ToyBlocks,
        M::Fireplace => Kind::Fireplace,
        M::Monitor => Kind::Monitor,
        M::Candle => Kind::Candle,
        M::Crate => Kind::Crate,
        M::Barrel => Kind::Barrel,
        M::Chest => Kind::Chest,
        M::TrafficCone => Kind::TrafficCone,
        M::Ladder => Kind::Ladder,
    }
}

fn material(paint: &Paint, textures: BTreeMap<String, String>) -> Material {
    let [r, g, b] = if textures.contains_key("base_color") {
        [1.0; 3]
    } else {
        paint.color
    };
    Material {
        base_color: [r, g, b, 1.0],
        roughness: paint.roughness,
        metallic: paint.metallic,
        emissive: paint.emissive,
        transmission: paint.transmission,
        double_sided: paint.double_sided,
        finish: Finish {
            coat: paint.coat,
            sheen: paint.sheen,
            ..Finish::default()
        },
        textures,
        ..Material::default()
    }
}

/// Puts a kit into the scene as the group `id`: materials, meshes and nodes, none of whose
/// names, nor those in `more`, may be taken. Returns what it takes up around its own origin.
pub(super) fn assemble(
    scene: &mut Scene,
    cx: &Ctx,
    id: &str,
    kit: &Kit,
    more: &[String],
    (at, q): (DVec3, DQuat),
    ch: &mut Changes,
) -> Result<Aabb, ErrorInfo> {
    let own = |s: &str| {
        if s.is_empty() {
            id.to_owned()
        } else {
            format!("{id}_{s}")
        }
    };
    // Every solid is a node below its group, but a group of one paint is that node itself.
    let mut parts: Vec<(usize, usize, String)> = Vec::new();
    for (g, group) in kit.groups.iter().enumerate() {
        let here = kit.solids.keys().filter(|k| k.0 == g);
        let one = here.clone().count() == 1 && g > 0;
        for (_, paint) in here {
            let name = match (&group.name[..], one) {
                (n, true) => n.to_owned(),
                ("", _) => kit.paints[*paint].name.to_string(),
                _ if kit.alone.contains(paint) => kit.paints[*paint].name.to_string(),
                (n, _) => format!("{n}_{}", kit.paints[*paint].name),
            };
            parts.push((g, *paint, name));
        }
    }
    let mut names: Vec<String> = kit.groups.iter().skip(1).map(|g| own(&g.name)).collect();
    for (_, _, n) in &parts {
        names.extend([own(n), own(&format!("{n}_mesh"))]);
    }
    for paint in &kit.paints {
        names.push(own(&format!("{}_mat", paint.name)));
        names.push(own(&format!("{}_color", paint.name)));
        names.push(own(&format!("{}_bump", paint.name)));
        if paint.gleam.is_some() {
            names.push(own(&format!("{}_glow", paint.name)));
        }
    }
    names.extend(more.iter().map(|m| own(m)));
    for n in &names {
        new_id_at(scene, cx, "id", n)?;
    }

    let mut used: Vec<usize> = parts.iter().map(|p| p.1).collect();
    used.sort_unstable();
    used.dedup();
    for i in used {
        let paint = &kit.paints[i];
        let mut textures = BTreeMap::new();
        if let Some(pic) = &paint.picture {
            let fine = 512;
            let mut add = |slot: &str, end: &str, map: noise::Map| -> Result<(), ErrorInfo> {
                let png = noise::picture(pic.kind, map, &pic.colors, pic.repeat, kit.seed, fine);
                let id = own(&format!("{}_{end}", paint.name));
                let made = TextureAsset::from_png(Vec::clone(&png))
                    .map_err(|m| cx.err(ErrorCode::Internal, "", m))?;
                scene.textures.insert(id.clone(), made);
                ch.create_quietly(&id);
                textures.insert(slot.to_owned(), id);
                Ok(())
            };
            add("base_color", "color", noise::Map::Color)?;
            if pic.bump > 0.0 {
                add("normal", "bump", noise::Map::Normal(pic.bump))?;
            }
        }
        if let Some(g) = &paint.gleam {
            let id = own(&format!("{}_glow", paint.name));
            let png = noise::picture_png(&g.picture(), engine3d_things::kit::GLEAM);
            let made =
                TextureAsset::from_png(png).map_err(|m| cx.err(ErrorCode::Internal, "", m))?;
            scene.textures.insert(id.clone(), made);
            ch.create_quietly(&id);
            textures.insert("emissive".to_owned(), id);
        }
        let id = own(&format!("{}_mat", paint.name));
        scene
            .materials
            .insert(id.clone(), Arc::new(material(paint, textures)));
        ch.create_quietly(&id);
    }

    let places = places(kit);
    let mut bounds = Aabb::EMPTY;
    for (g, group) in kit.groups.iter().enumerate() {
        let mut node = Node {
            parent: group.parent.map(|p| own(&kit.groups[p].name)),
            children: Vec::new(),
            mesh: None,
            material: None,
            local: Trs {
                translation: group.at.to_array(),
                rotation: group.turn.to_array(),
                ..Trs::default()
            },
            visible: true,
            skin: None,
            shapes: Default::default(),
            materials: Default::default(),
            whole: None,
            one: false,
        };
        if g == 0 {
            node.one = true;
            node.local.translation = at.to_array();
            node.local.rotation = q.normalize().to_array();
        }
        let id = own(&group.name);
        let plain = Node {
            parent: Some(id.clone()),
            local: Trs::default(),
            one: false,
            ..node.clone()
        };
        let mut below = Vec::new();
        for (_, paint, name) in parts.iter().filter(|p| p.0 == g) {
            let solid = &kit.solids[&(g, *paint)];
            let place = DMat4::from_rotation_translation(group.turn, places[g]);
            bounds = bounds.union(&solid.transformed_bounds(&place));
            let mesh = own(&format!("{name}_mesh"));
            let asset = MeshAsset::new(solid.clone());
            scene.meshes.insert(mesh.clone(), asset);
            ch.create_quietly(&mesh);
            let mat = own(&format!("{}_mat", kit.paints[*paint].name));
            let own_node = own(name);
            let holder = if own_node == id {
                &mut node
            } else {
                below.push((own_node, plain.clone()));
                &mut below.last_mut().expect("just added").1
            };
            (holder.mesh, holder.material) = (Some(mesh), Some(mat));
        }
        for (id, node) in std::iter::once((id, node)).chain(below) {
            let parent = node.parent.clone();
            scene.nodes.insert(id.clone(), Arc::new(node));
            attach(scene, &id, parent.as_deref());
            if g == 0 {
                ch.create(&id);
            } else {
                ch.create_quietly(&id);
            }
        }
    }
    Ok(bounds)
}

/// Where each group is within the whole.
fn places(kit: &Kit) -> Vec<DVec3> {
    let mut places = vec![DVec3::ZERO; kit.groups.len()];
    for (g, group) in kit.groups.iter().enumerate() {
        places[g] = group.at + group.parent.map_or(DVec3::ZERO, |p| places[p]);
    }
    places
}

/// Takes out a model with all that was made for it, before another takes its place.
fn take_out(scene: &mut Scene, id: &str, ch: &mut Changes) {
    let own = |s: &str| s.strip_prefix(id).is_some_and(|r| r.starts_with('_'));
    let parent = scene.nodes[id].parent.clone();
    detach(scene, id, parent.as_deref());
    let mut below = vec![id.to_owned()];
    while let Some(id) = below.pop() {
        let Some(n) = scene.nodes.remove(&id) else {
            continue;
        };
        ch.delete(&id);
        below.extend(n.children.iter().filter(|c| own(c)).cloned());
        for m in n.mesh.iter().filter(|m| own(m)) {
            if scene.meshes.remove(m).is_some() {
                ch.delete(m);
            }
        }
        for m in n.material.iter().chain(n.materials.values()) {
            let Some(material) = scene.materials.get(m).filter(|_| own(m)).cloned() else {
                continue;
            };
            scene.materials.remove(m);
            ch.delete(m);
            for t in material.textures.values().filter(|t| own(t)) {
                if scene.textures.remove(t).is_some() {
                    ch.delete(t);
                }
            }
        }
    }
    let light = format!("{id}_light");
    if scene.lights.remove(&light).is_some() {
        ch.delete(&light);
    }
}

/// Gives the model that took the place of an `old` one what that had from outside: its parent,
/// what hung on it, its movement. What others share with the old one stays.
fn put_back(
    scene: &mut Scene,
    cx: &Ctx,
    id: &str,
    old: &Scene,
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    let was = &old.nodes[id];
    let mut root = Node::clone(&scene.nodes[id]);
    (root.parent, root.visible) = (was.parent.clone(), was.visible);
    root.local.scale = was.local.scale;
    scene.nodes.insert(id.to_owned(), Arc::new(root));
    detach(scene, id, None);
    attach(scene, id, was.parent.as_deref());
    // What hung on a part that is gone hangs on the whole.
    let lost: Vec<String> = (scene.nodes.iter())
        .filter(|(_, n)| {
            n.parent
                .as_ref()
                .is_some_and(|p| !scene.nodes.contains_key(p))
        })
        .map(|(id, _)| id.clone())
        .collect();
    let world = |s: &Scene, n: &str| Pose::evaluate_nodes(s, None, &[n]).world[n];
    for child in (old.nodes.values()).flat_map(|n| &n.children) {
        let Some(node) = scene.nodes.get(child).cloned() else {
            continue;
        };
        let parent = node.parent.clone().filter(|_| !lost.contains(child));
        if parent.is_none() && node.parent.is_some() {
            let place = world(scene, id).inverse() * world(old, child);
            let (scale, turn, at) = place.to_scale_rotation_translation();
            let mut node = Node::clone(&node);
            node.parent = Some(id.to_owned());
            node.local.translation = at.to_array();
            node.local.rotation = turn.to_array();
            node.local.scale = scale.to_array();
            scene.nodes.insert(child.clone(), Arc::new(node));
            attach(scene, child, Some(id));
            ch.update(child);
        } else if let Some(p) = parent {
            if !scene.nodes[&p].children.contains(child) {
                attach(scene, child, Some(&p));
            }
        }
    }
    let gone: Vec<String> = (old.nodes.keys())
        .filter(|n| !scene.nodes.contains_key(*n))
        .cloned()
        .collect();
    constraint_ops::check_delete(old, cx, &gone)?;
    let mut gone: BTreeSet<String> = gone.into_iter().collect();
    gone.extend((old.lights.keys().filter(|l| !scene.lights.contains_key(*l))).cloned());
    scene.tracks.retain(|(n, _), _| !gone.contains(n));
    scene.shape_tracks.retain(|(n, _), _| !gone.contains(n));
    scene.links.retain(|l, _| !gone.contains(l));
    for n in &gone {
        scene.forget(n);
    }
    for n in scene.nodes.clone().values() {
        if let Some(m) = n.mesh.as_ref().filter(|m| !scene.meshes.contains_key(*m)) {
            scene.meshes.insert(m.clone(), old.meshes[m].clone());
            ch.create(m);
        }
        for m in n.material.iter().chain(n.materials.values()) {
            if scene.materials.contains_key(m) {
                continue;
            }
            let material = old.materials[m].clone();
            for t in material.textures.values() {
                if !scene.textures.contains_key(t) {
                    scene.textures.insert(t.clone(), old.textures[t].clone());
                    ch.create(t);
                }
            }
            scene.materials.insert(m.clone(), material);
            ch.create(m);
        }
    }
    let materials = &scene.materials;
    let lights = &scene.lights;
    scene.values.retain(|(n, _), _| {
        materials.contains_key(n)
            || lights.contains_key(n)
            || !(old.materials.contains_key(n) || old.lights.contains_key(n))
    });
    Ok(())
}

pub(in crate::ops) fn model_create(
    scene: &mut Scene,
    cx: &Ctx,
    o: &p::ModelCreate,
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    let old = (o.replace == Some(true) && scene.nodes.contains_key(&o.id)).then(|| scene.clone());
    let was = old.as_ref().map(|s| s.nodes[&o.id].local);
    if old.is_some() {
        take_out(scene, &o.id, ch);
    }
    new_id(scene, cx, &o.id).map_err(|e| {
        e.with_hint(format!(
            "To change '{}', to switch it on for one, pass \"replace\": true.",
            o.id
        ))
    })?;
    let mut at = finite3(cx, "at", o.at.unwrap_or_default())?;
    if let (Some(w), None) = (was, o.at) {
        at = w.translation;
        if o.on.is_some() {
            at[1] = 0.0;
        }
    }
    let turn = within(cx, "facing_deg", o.facing_deg, -3600.0, 3600.0)?.unwrap_or(0.0);
    if let Some(s) = o.size {
        for (i, v) in s.iter().enumerate() {
            within(cx, &format!("size/{i}"), Some(*v), 0.003, 500.0)?;
        }
    }
    if let Some(f) = o.floors.filter(|f| !(1..=60).contains(f)) {
        let m = format!("floors must be 1 to 60, got {f}");
        return Err(cx.err(ErrorCode::InvalidValue, "floors", m));
    }
    for (field, v) in [("ceiling", o.ceiling), ("front_wall", o.front_wall)] {
        if v.is_some() && o.kind != M::Room {
            let m = format!("only a room has {field}");
            return Err(cx.err(ErrorCode::InvalidValue, field, m));
        }
    }
    let look = Look {
        kind: kind(o.kind),
        size: o.size,
        color: color(cx, "color", o.color)?,
        second: color(cx, "second_color", o.second_color)?,
        floors: o.floors,
        lit: o.lit.unwrap_or(false),
        ceiling: o.ceiling == Some(true),
        front: o.front_wall == Some(true),
        seed: seed(o.seed, &o.id),
    };
    let (kit, notes) = make(&look);
    let own = |s: &str| format!("{}_{s}", o.id);
    let lamp = notes.light.filter(|_| look.lit);
    let mut q = DQuat::from_rotation_y(turn.to_radians());
    if let (Some(w), None) = (was, o.facing_deg) {
        q = DQuat::from_array(w.rotation);
    }
    let places = places(&kit);
    if let Some(on) = &o.on {
        let (mut lo, mut hi) = (DVec2::MAX, DVec2::MIN);
        let points = kit.solids.iter().flat_map(|((g, _), s)| {
            let place = places[*g];
            let turn = kit.groups[*g].turn;
            (s.positions.iter()).map(move |v| turn * DVec3::from_array(*v) + place)
        });
        let points: Vec<DVec3> = points.collect();
        let high = points.iter().fold(0.0, |a: f64, v| a.max(v.y));
        for v in points.iter().filter(|v| v.y <= 0.05 * high) {
            (lo, hi) = (lo.min(DVec2::new(v.x, v.z)), hi.max(DVec2::new(v.x, v.z)));
        }
        if lo.x > hi.x {
            (lo, hi) = (DVec2::ZERO, DVec2::ZERO);
        }
        let middle = DVec3::from_array(at);
        let flat = |v: DVec3| DVec2::new(v.x, v.z);
        let far = lo.abs().max(hi.abs()).length();
        let (from, to) = (flat(middle) - far, flat(middle) + far);
        let ground = stand_ops::surface(scene, cx, on, std::slice::from_ref(&o.id), from, to)?;
        let foot = stand_ops::footing(&ground, cx, on, &o.id, middle, q, lo, hi)?;
        if matches!(o.kind, M::Car | M::Van | M::Truck | M::Bus) {
            at[1] += foot.middle;
            q = foot.tilt * q;
        } else {
            at[1] += foot.low;
            stand_ops::uneven(ch, &o.id, middle, &foot, (hi - lo).max_element());
        }
    }

    let more: Vec<String> = lamp.iter().map(|_| "light".to_owned()).collect();
    let put = (DVec3::from_array(at), q);
    let bounds = assemble(scene, cx, &o.id, &kit, &more, put, ch)?;
    let mut world = DMat4::from_rotation_translation(put.1, put.0);
    if let Some(old) = &old {
        put_back(scene, cx, &o.id, old, ch)?;
        world = Pose::evaluate_nodes(scene, None, &[&o.id]).world[&o.id];
    }
    let size = bounds.max - bounds.min;
    let fine = |v: f64| match v < 0.1 {
        true => format!("{v:.3}"),
        false => format!("{v:.2}"),
    };
    let mut says = format!(
        "{}: {} m wide, {} high, {} deep; materials {}",
        o.id,
        fine(size.x),
        fine(size.y),
        fine(size.z),
        kit.paints
            .iter()
            .map(|p| format!("`{}`", own(&format!("{}_mat", p.name))))
            .collect::<Vec<_>>()
            .join(", ")
    );
    if let Some(n) = notes.floors {
        let s = if n == 1 { "" } else { "s" };
        let most = o.floors.is_some_and(|f| f as usize > n);
        let why = if most {
            " (the most for this kind)"
        } else {
            ""
        };
        says.push_str(&format!("; {n} floor{s}{why}"));
    }
    if o.on.is_some() {
        says.push_str(&format!("; stands at y {:.2}", at[1]));
    }
    for m in &notes.moves {
        says.push_str("; ");
        says.push_str(&m.replace("{}", &o.id));
    }
    let placed = |spot: [f64; 3]| world.transform_point3(DVec3::from_array(spot));
    if !notes.seats.is_empty() {
        let shown = |v: DVec3| format!("[{:.2},{:.2},{:.2}]", v.x, v.y, v.z);
        // Someone who sits down there stops in front of it first.
        let all: Vec<String> = notes.seats.iter().map(|s| shown(placed(*s))).collect();
        let ahead = notes.seats[0][2] + 0.55;
        let stand = placed([notes.seats[0][0], 0.0, ahead]);
        says.push_str(&format!(
            "; to sit on it, character.move with {{\"kind\":\"sit\",\"seat\":\"{}\"}} walks there by itself; as points: in front {}, seat {}",
            o.id,
            shown(stand),
            all.join(" or ")
        ));
    }
    if let Some((spot, lumens, radius)) = lamp {
        // It goes along with the lamp.
        let light = Light::Point {
            position: spot,
            lumens,
            color: [1.0, 0.72, 0.42],
            range: None,
            radius: Some(radius),
            profile: None,
            turn: None,
            shadows: true,
        };
        let id = own("light");
        scene.lights.insert(id.clone(), Arc::new(light));
        scene.carried.insert(id.clone(), o.id.clone());
        ch.create(&id);
        says.push_str(&format!("; the light `{id}` goes along with it"));
    }
    ch.notes.push(says);
    Ok(())
}

pub(in crate::ops) fn house_create(
    scene: &mut Scene,
    cx: &Ctx,
    o: &p::HouseCreate,
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    new_id(scene, cx, &o.id)?;
    let at = finite3(cx, "at", o.at.unwrap_or_default())?;
    let turn = within(cx, "facing_deg", o.facing_deg, -3600.0, 3600.0)?.unwrap_or(0.0);
    let bad = |field: &str, m: String| Err(cx.err(ErrorCode::InvalidValue, field, m));
    if o.rooms.is_empty() || o.rooms.len() > 80 {
        let m = format!("a house has 1 to 80 rooms, got {}", o.rooms.len());
        return bad("rooms", m);
    }
    // Plan places in a sensible range, all at once.
    let point = |field: String, p: [f64; 2]| -> Result<[f64; 2], ErrorInfo> {
        for (i, v) in p.iter().enumerate() {
            within(cx, &format!("{field}/{i}"), Some(*v), -500.0, 500.0)?;
        }
        Ok(p)
    };
    let storey = |field: String, s: Option<u32>| -> Result<usize, ErrorInfo> {
        match s.unwrap_or(0) {
            s if s < 12 => Ok(s as usize),
            s => bad(&field, format!("storeys are 0 to 11, got {s}")).map(|()| 0),
        }
    };
    let mut rooms = Vec::new();
    for (i, r) in o.rooms.iter().enumerate() {
        let field = |f: &str| format!("rooms/{i}/{f}");
        if r.name.is_empty() || r.name.len() > 40 {
            return bad(
                &field("name"),
                "a room needs a name of 1 to 40 letters".into(),
            );
        }
        let corners = match (r.from, r.to, &r.corners) {
            (Some(a), Some(b), None) => {
                let (a, b) = (point(field("from"), a)?, point(field("to"), b)?);
                vec![a, [b[0], a[1]], b, [a[0], b[1]]]
            }
            (None, None, Some(c)) if (3..=40).contains(&c.len()) => {
                let mut all = Vec::new();
                for (j, p) in c.iter().enumerate() {
                    all.push(point(field(&format!("corners/{j}")), *p)?);
                }
                all
            }
            _ => {
                let m = "a room is `from` one corner `to` the opposite one, each [x, z], or 3 to 40 `corners`";
                return bad(&format!("rooms/{i}"), m.into());
            }
        };
        rooms.push(RoomAsk {
            name: r.name.clone(),
            storey: storey(field("storey"), r.storey)?,
            corners,
            wall: color(cx, &field("wall_color"), r.wall_color)?,
            floor: r.floor.map(floor),
            floor_color: color(cx, &field("floor_color"), r.floor_color)?,
        });
    }
    let side = |s: p::HouseSide| match s {
        p::HouseSide::Front => plan::Side::Front,
        p::HouseSide::Right => plan::Side::Right,
        p::HouseSide::Back => plan::Side::Back,
        p::HouseSide::Left => plan::Side::Left,
    };
    let mut doors = Vec::new();
    for (i, d) in o.doors.iter().flatten().enumerate() {
        let field = |f: &str| format!("doors/{i}/{f}");
        doors.push(DoorAsk {
            name: d.name.clone(),
            between: d.between.clone(),
            at: d.at.map(|p| point(field("at"), p)).transpose()?,
            storey: storey(field("storey"), d.storey)?,
            side: d.side.map(side),
            wide: within(cx, &field("wide"), d.wide, 0.55, 12.0)?,
            high: within(cx, &field("high"), d.high, 1.0, 10.0)?,
            leaf: match d.kind.unwrap_or_default() {
                p::DoorKind::Panels => plan::Leaf::Panels,
                p::DoorKind::Glass => plan::Leaf::Glass,
                p::DoorKind::Double => plan::Leaf::Double,
                p::DoorKind::Open => plan::Leaf::Open,
            },
            open_deg: within(cx, &field("open_deg"), d.open_deg, 0.0, 170.0)?.unwrap_or(0.0),
        });
    }
    let mut windows = Vec::new();
    for (i, w) in o.windows.iter().flatten().enumerate() {
        let field = |f: &str| format!("windows/{i}/{f}");
        if let Some(n) = w.count.filter(|n| !(1..=40).contains(n)) {
            return bad(&field("count"), format!("count must be 1 to 40, got {n}"));
        }
        windows.push(WindowAsk {
            room: w.room.clone(),
            at: w.at.map(|p| point(field("at"), p)).transpose()?,
            storey: storey(field("storey"), w.storey)?,
            side: w.side.map(side),
            count: w.count,
            wide: within(cx, &field("wide"), w.wide, 0.2, 20.0)?,
            high: within(cx, &field("high"), w.high, 0.2, 10.0)?,
            sill: within(cx, &field("sill"), w.sill, 0.0, 10.0)?,
        });
    }
    let mut stairs = Vec::new();
    for (i, s) in o.stairs.iter().enumerate() {
        let field = |f: &str| format!("stairs/{i}/{f}");
        if s.path.len() > 12 {
            return bad(&field("path"), "a stair turns at most ten times".into());
        }
        let mut path = Vec::new();
        for (j, p) in s.path.iter().enumerate() {
            path.push(point(field(&format!("path/{j}")), *p)?);
        }
        stairs.push(StairAsk {
            path,
            storey: storey(field("storey"), s.storey)?,
            wide: within(cx, &field("wide"), s.wide, 0.5, 4.0)?,
        });
    }
    let ask = HomeAsk {
        rooms,
        doors: o.doors.as_ref().map(|_| doors),
        windows: o.windows.as_ref().map(|_| windows),
        stairs,
        high: within(cx, "room_height", o.room_height, 2.0, 12.0)?.unwrap_or(2.6),
        wall: color(cx, "wall_color", o.wall_color)?,
        floor: o.floor.map(floor).unwrap_or_default(),
        floor_color: color(cx, "floor_color", o.floor_color)?,
        outside: match o.outside.unwrap_or_default() {
            p::OutsideKind::Plaster => plan::Outside::Plaster,
            p::OutsideKind::Bricks => plan::Outside::Bricks,
            p::OutsideKind::Boards => plan::Outside::Boards,
            p::OutsideKind::Concrete => plan::Outside::Concrete,
        },
        outside_color: color(cx, "outside_color", o.outside_color)?,
        trim: color(cx, "trim_color", o.trim_color)?,
        door_color: color(cx, "door_color", o.door_color)?,
        roof: match o.roof.unwrap_or_default() {
            p::RoofKind::Gable => plan::Roof::Gable,
            p::RoofKind::Hip => plan::Roof::Hip,
            p::RoofKind::Flat => plan::Roof::Flat,
            p::RoofKind::None => plan::Roof::None,
        },
        roof_deg: within(cx, "roof_deg", o.roof_deg, 5.0, 65.0)?,
        roof_color: color(cx, "roof_color", o.roof_color)?,
        lamps: o.lamps.unwrap_or(false),
        seed: seed(o.seed, &o.id),
    };
    let made = home::build(&ask).map_err(|(f, m)| cx.err(ErrorCode::InvalidValue, &f, m))?;
    let at = DVec3::from_array(at);
    let q = DQuat::from_rotation_y(turn.to_radians());
    let more: Vec<String> = made.lights.iter().map(|l| l.0.clone()).collect();
    let bounds = assemble(scene, cx, &o.id, &made.kit, &more, (at, q), ch)?;
    for (name, spot, lumens) in &made.lights {
        let light = Light::Point {
            position: (at + q * DVec3::from_array(*spot)).to_array(),
            lumens: *lumens,
            color: [1.0, 0.80, 0.56],
            range: None,
            radius: Some(0.12),
            profile: None,
            turn: None,
            shadows: true,
        };
        let id = format!("{}_{name}", o.id);
        scene.lights.insert(id.clone(), Arc::new(light));
        ch.create_quietly(&id);
    }
    let size = bounds.max - bounds.min;
    let mut says = format!(
        "{}: {:.2} m wide, {:.2} high, {:.2} deep; floor of storey 0 at y {:.2}, its foundation {} m below that",
        o.id, size.x, size.y, size.z, at.y, home::BASE
    );
    for s in &made.says {
        says.push_str("; ");
        says.push_str(&s.replace("{}", &o.id));
    }
    ch.notes.push(says);
    Ok(())
}

fn floor(f: p::FloorKind) -> plan::Floor {
    match f {
        p::FloorKind::Wood => plan::Floor::Wood,
        p::FloorKind::Tiles => plan::Floor::Tiles,
        p::FloorKind::Stone => plan::Floor::Stone,
        p::FloorKind::Concrete => plan::Floor::Concrete,
        p::FloorKind::Carpet => plan::Floor::Carpet,
    }
}
