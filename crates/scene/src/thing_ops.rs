//! `model.create`: ready-made furniture, vehicles and buildings.

use std::collections::BTreeMap;
use std::sync::Arc;

use engine3d_geometry::noise;
use engine3d_geometry::Aabb;
use engine3d_protocol::{self as p, ErrorCode, ErrorInfo, ModelKind as M};
use engine3d_things::{make, Kind, Look, Paint};
use glam::{DQuat, DVec2, DVec3};

use super::super::{attach, finite3, new_id, new_id_at, Changes, Ctx};
use super::person_ops::{color, seed, within};
use super::stand_ops;
use crate::model::{Finish, Light, Material, MeshAsset, Node, Scene, TextureAsset, Trs};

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

pub(in crate::ops) fn model_create(
    scene: &mut Scene,
    cx: &Ctx,
    o: &p::ModelCreate,
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    new_id(scene, cx, &o.id)?;
    let mut at = finite3(cx, "at", o.at.unwrap_or_default())?;
    let turn = within(cx, "facing_deg", o.facing_deg, -3600.0, 3600.0)?.unwrap_or(0.0);
    if let Some(s) = o.size {
        for (i, v) in s.iter().enumerate() {
            within(cx, &format!("size/{i}"), Some(*v), 0.05, 500.0)?;
        }
    }
    if let Some(f) = o.floors.filter(|f| !(1..=60).contains(f)) {
        let m = format!("floors must be 1 to 60, got {f}");
        return Err(cx.err(ErrorCode::InvalidValue, "floors", m));
    }
    let look = Look {
        kind: kind(o.kind),
        size: o.size,
        color: color(cx, "color", o.color)?,
        second: color(cx, "second_color", o.second_color)?,
        floors: o.floors,
        lit: o.lit.unwrap_or(false),
        seed: seed(o.seed, &o.id),
    };
    let (kit, notes) = make(&look);
    let own = |s: &str| {
        if s.is_empty() {
            o.id.clone()
        } else {
            format!("{}_{s}", o.id)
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
                ("", _) => kit.paints[*paint].name.to_owned(),
                (n, _) => format!("{n}_{}", kit.paints[*paint].name),
            };
            parts.push((g, *paint, name));
        }
    }
    let lamp = notes.light.filter(|_| look.lit);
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
    if lamp.is_some() {
        names.push(own("light"));
    }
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
                let rgb = noise::picture(pic.kind, map, &pic.colors, pic.repeat, look.seed, fine);
                let id = own(&format!("{}_{end}", paint.name));
                let made = TextureAsset::from_png(noise::picture_png(&rgb, fine))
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

    let mut q = DQuat::from_rotation_y(turn.to_radians());
    let mut places = vec![DVec3::ZERO; kit.groups.len()];
    for (g, group) in kit.groups.iter().enumerate() {
        places[g] = group.at + group.parent.map_or(DVec3::ZERO, |p| places[p]);
    }
    if let Some(on) = &o.on {
        let (mut lo, mut hi) = (DVec2::MAX, DVec2::MIN);
        let points = kit.solids.iter().flat_map(|((g, _), s)| {
            let place = places[*g];
            (s.positions.iter()).map(move |v| DVec3::from_array(*v) + place)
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

    let mut bounds = Aabb::EMPTY;
    for (g, group) in kit.groups.iter().enumerate() {
        let mut node = Node {
            parent: group.parent.map(|p| own(&kit.groups[p].name)),
            children: Vec::new(),
            mesh: None,
            material: None,
            local: Trs {
                translation: group.at.to_array(),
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
            node.local.translation = at;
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
            let b = solid.local_bounds();
            bounds = bounds.union(&Aabb {
                min: b.min + places[g],
                max: b.max + places[g],
            });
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
    let size = bounds.max - bounds.min;
    let mut says = format!(
        "{}: {:.2} m wide, {:.2} high, {:.2} deep; materials {}",
        o.id,
        size.x,
        size.y,
        size.z,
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
    let placed = |spot: [f64; 3]| DVec3::from_array(at) + q * DVec3::from_array(spot);
    if !notes.seats.is_empty() {
        let shown = |v: DVec3| format!("[{:.2},{:.2},{:.2}]", v.x, v.y, v.z);
        // Someone who sits down there stops in front of it first.
        let all: Vec<String> = notes.seats.iter().map(|s| shown(placed(*s))).collect();
        let ahead = notes.seats[0][2] + 0.55;
        let stand = placed([notes.seats[0][0], 0.0, ahead]);
        says.push_str(&format!(
            "; to sit on it (character.move): walk to {}, then sit with seat {}",
            shown(stand),
            all.join(" or ")
        ));
    }
    if let Some((spot, lumens, radius)) = lamp {
        let light = Light::Point {
            position: placed(spot).to_array(),
            lumens,
            color: [1.0, 0.72, 0.42],
            range: None,
            radius: Some(radius),
            shadows: true,
        };
        let id = own("light");
        scene.lights.insert(id.clone(), Arc::new(light));
        ch.create(&id);
        says.push_str(&format!(
            "; the light `{id}` stays where it is if the lamp moves"
        ));
    }
    ch.notes.push(says);
    Ok(())
}
