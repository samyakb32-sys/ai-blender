//! `character.create` and `animal.create`: a clothed person or an animal with a skeleton, skins, materials and face shapes.

use super::super::{attach, new_id_at, Changes, Ctx};
use crate::model::{Material, MeshAsset, Node, Scene, Skin, TextureAsset, Trs};
use engine3d_geometry::noise::random;
use engine3d_people as people;
use engine3d_protocol::{self as p, ErrorCode, ErrorInfo};
use glam::{DMat4, DQuat, DVec3};
use std::sync::Arc;

/// Skin from very light to very dark.
const TONES: [[f64; 3]; 6] = [
    [0.80, 0.55, 0.45],
    [0.68, 0.42, 0.31],
    [0.52, 0.29, 0.19],
    [0.34, 0.17, 0.10],
    [0.17, 0.078, 0.045],
    [0.075, 0.034, 0.021],
];

pub(super) fn within(
    cx: &Ctx,
    name: &str,
    v: Option<f64>,
    lo: f64,
    hi: f64,
) -> Result<Option<f64>, ErrorInfo> {
    match v {
        Some(v) if !(lo..=hi).contains(&v) => {
            let m = format!("{name} must be {lo} to {hi}, got {v}");
            Err(cx.err(ErrorCode::InvalidValue, name, m))
        }
        v => Ok(v),
    }
}

pub(super) fn color(
    cx: &Ctx,
    name: &str,
    v: Option<[f64; 3]>,
) -> Result<Option<[f64; 3]>, ErrorInfo> {
    match v {
        Some(c) if !c.iter().all(|v| (0.0..=1.0).contains(v)) => {
            let m = format!("{name} must be three numbers from 0 to 1");
            Err(cx.err(ErrorCode::InvalidValue, name, m))
        }
        v => Ok(v),
    }
}

/// One's own if none is given: from the name.
pub(super) fn seed(given: Option<u64>, id: &str) -> u64 {
    given.unwrap_or_else(|| {
        let hash = blake3::hash(id.as_bytes());
        u64::from_le_bytes(hash.as_bytes()[..8].try_into().unwrap_or_default()) >> 16
    })
}

/// What was asked for, the rest made up from the seed.
fn look(cx: &Ctx, o: &p::CharacterCreate) -> Result<people::Look, ErrorInfo> {
    let seed = seed(o.seed, &o.id);
    let r = |n: i64| random([n, 77, 3], seed);
    let pick = |n: i64, of: &[[f64; 3]]| of[((r(n) * of.len() as f64) as usize).min(of.len() - 1)];
    let sex = match o.sex {
        Some(p::Sex::Named(p::NamedSex::Female)) => 0.0,
        Some(p::Sex::Named(p::NamedSex::Male)) => 1.0,
        Some(p::Sex::Between(v)) => within(cx, "sex", Some(v), 0.0, 1.0)?.unwrap_or(v),
        None => (r(1) * 2.0).floor().min(1.0),
    };
    let man = sex > 0.5;
    let age = within(cx, "age", o.age, 3.0, 95.0)?.unwrap_or(20.0 + 40.0 * r(2));
    let height = within(cx, "height", o.height, 0.7, 2.4)?;
    let weight = within(cx, "weight", o.weight, -1.0, 1.0)?.unwrap_or(-0.4 + 0.7 * r(3));
    let muscle = within(cx, "muscle", o.muscle, -1.0, 1.0)?.unwrap_or(-0.2 + 0.6 * r(4));
    let features = match o.features {
        Some(p::Features::African) => [1.0, 0.0, 0.0],
        Some(p::Features::Asian) => [0.0, 1.0, 0.0],
        Some(p::Features::European) => [0.0, 0.0, 1.0],
        Some(p::Features::Mixed) => [1.0, 1.0, 1.0],
        None => [r(5).powi(2), r(6).powi(2), r(7).powi(2)].map(|v| v + 0.02),
    };
    let sum: f64 = features.iter().sum();
    let tone = match o.skin {
        Some(p::SkinTone::Tone(t)) => within(cx, "skin", Some(t), 0.0, 1.0)?.unwrap_or(t),
        _ => {
            let of = (features[0] * 0.8 + features[1] * 0.3 + features[2] * 0.14) / sum;
            (of + 0.16 * (r(8) - 0.5)).clamp(0.0, 1.0)
        }
    };
    let at = tone * (TONES.len() - 1) as f64;
    let k = (at as usize).min(TONES.len() - 2);
    let skin = [0, 1, 2].map(|c| TONES[k][c] + (TONES[k + 1][c] - TONES[k][c]) * (at - k as f64));
    let skin = match o.skin {
        Some(p::SkinTone::Color(c)) => color(cx, "skin", Some(c))?.unwrap_or(c),
        _ => skin,
    };
    let fair = features[2] / sum > 0.6 && tone < 0.35;
    let black = [0.012, 0.009, 0.008];
    let hair = if fair {
        pick(
            9,
            &[
                [0.035, 0.018, 0.01],
                [0.10, 0.05, 0.022],
                [0.38, 0.22, 0.09],
                [0.2, 0.055, 0.015],
                black,
            ],
        )
    } else {
        pick(9, &[black, [0.02, 0.012, 0.009]])
    };
    let grey = ((age - 45.0) / 30.0 + 0.4 * (r(10) - 0.5)).clamp(0.0, 1.0);
    let hair = hair.map(|v| v + (0.5 - v) * grey);
    let eyes = if fair {
        pick(
            11,
            &[
                [0.08, 0.16, 0.30],
                [0.10, 0.16, 0.08],
                [0.10, 0.045, 0.015],
                [0.16, 0.20, 0.24],
            ],
        )
    } else {
        [0.05, 0.02, 0.008]
    };
    use people::HairStyle as H;
    let style = match o.hair {
        Some(p::HairKind::Bald) => H::Bald,
        Some(p::HairKind::Buzz) => H::Buzz,
        Some(p::HairKind::Short) => H::Short,
        Some(p::HairKind::Bob) => H::Bob,
        Some(p::HairKind::Long) => H::Long,
        Some(p::HairKind::Ponytail) => H::Ponytail,
        Some(p::HairKind::Bun) => H::Bun,
        Some(p::HairKind::Curly) => H::Curly,
        None => {
            let curls = features[0] / sum > 0.6;
            let of = if man && curls {
                [H::Buzz, H::Curly, H::Buzz, H::Curly]
            } else if man {
                [H::Short, H::Short, H::Buzz, H::Short]
            } else {
                [H::Long, H::Bob, H::Ponytail, H::Bun]
            };
            of[((r(12) * 4.0) as usize).min(3)]
        }
    };
    let beard = match o.beard {
        Some(p::BeardKind::None) => people::Beard::None,
        Some(p::BeardKind::Stubble) => people::Beard::Stubble,
        Some(p::BeardKind::Full) => people::Beard::Full,
        None if man && age > 19.0 && r(13) < 0.2 => people::Beard::Full,
        None if man && age > 19.0 && r(13) < 0.5 => people::Beard::Stubble,
        None => people::Beard::None,
    };
    let top = match o.top {
        Some(p::TopKind::Tshirt) => people::Top::Tshirt,
        Some(p::TopKind::Shirt) => people::Top::Shirt,
        Some(p::TopKind::Sweater) => people::Top::Sweater,
        Some(p::TopKind::Jacket) => people::Top::Jacket,
        Some(p::TopKind::Dress) => people::Top::Dress,
        None => {
            use people::Top as T;
            let of = [T::Tshirt, T::Shirt, T::Sweater, T::Jacket];
            of[((r(14) * 4.0) as usize).min(3)]
        }
    };
    let bottom = match o.bottom {
        Some(p::BottomKind::Trousers) => people::Bottom::Trousers,
        Some(p::BottomKind::Shorts) => people::Bottom::Shorts,
        Some(p::BottomKind::Skirt) => people::Bottom::Skirt,
        Some(p::BottomKind::LongSkirt) => people::Bottom::LongSkirt,
        None if top == people::Top::Dress => people::Bottom::Skirt,
        None => people::Bottom::Trousers,
    };
    if top == people::Top::Dress
        && matches!(bottom, people::Bottom::Trousers | people::Bottom::Shorts)
    {
        let m = "a dress has a skirt of its own: give `skirt` or `long_skirt` for its length, or another top";
        return Err(cx.err(ErrorCode::InvalidValue, "bottom", m));
    }
    let shoes = match o.shoes {
        Some(p::ShoeKind::Boots) => people::Shoes::Boots,
        Some(p::ShoeKind::Formal) => people::Shoes::Formal,
        Some(p::ShoeKind::Sandals) => people::Shoes::Sandals,
        Some(p::ShoeKind::Barefoot) => people::Shoes::Barefoot,
        Some(p::ShoeKind::Sneakers) | None => people::Shoes::Sneakers,
    };
    let tops = [
        [0.55, 0.08, 0.06],
        [0.05, 0.16, 0.36],
        [0.75, 0.72, 0.66],
        [0.08, 0.26, 0.15],
        [0.72, 0.38, 0.06],
        [0.09, 0.09, 0.10],
        [0.30, 0.11, 0.28],
        [0.12, 0.38, 0.42],
    ];
    let bottoms = [
        [0.03, 0.05, 0.11],
        [0.05, 0.05, 0.055],
        [0.25, 0.18, 0.11],
        [0.09, 0.13, 0.22],
    ];
    let shoe = match shoes {
        people::Shoes::Boots => [0.09, 0.045, 0.022],
        people::Shoes::Formal => pick(17, &[[0.018, 0.016, 0.016], [0.085, 0.036, 0.018]]),
        people::Shoes::Sandals => pick(17, &[[0.16, 0.08, 0.04], [0.045, 0.03, 0.025]]),
        _ => pick(
            17,
            &[[0.75, 0.74, 0.7], [0.06, 0.06, 0.065], [0.45, 0.06, 0.05]],
        ),
    };
    Ok(people::Look {
        sex,
        age,
        weight,
        muscle,
        features,
        height,
        skin,
        eyes: color(cx, "eye_color", o.eye_color)?.unwrap_or(eyes),
        hair: style,
        hair_color: color(cx, "hair_color", o.hair_color)?.unwrap_or(hair),
        beard,
        top,
        top_color: color(cx, "top_color", o.top_color)?.unwrap_or(pick(15, &tops)),
        bottom,
        bottom_color: color(cx, "bottom_color", o.bottom_color)?.unwrap_or(pick(16, &bottoms)),
        shoes,
        shoe_color: color(cx, "shoe_color", o.shoe_color)?.unwrap_or(shoe),
        seed,
    })
}

pub(in crate::ops) fn character_create(
    scene: &mut Scene,
    cx: &Ctx,
    o: &p::CharacterCreate,
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    let look = look(cx, o)?;
    stand(scene, cx, o, || people::person(&look), ch)
}

/// Makes several people side by side, for `stand`.
pub(super) fn several(
    cx: &Ctx,
    asks: &[p::CharacterCreate],
) -> Result<Vec<people::Person>, ErrorInfo> {
    let looks = asks.iter().map(|o| Ok((look(cx, o)?, None)));
    let mut all: Vec<_> = looks.collect::<Result<_, ErrorInfo>>()?;
    engine3d_geometry::par::for_each(&mut all, |(look, who)| *who = Some(people::person(look)));
    Ok(all.into_iter().filter_map(|a| a.1).collect())
}

/// Puts a person into the scene; `who` makes them, once all else is known to be right.
pub(super) fn stand(
    scene: &mut Scene,
    cx: &Ctx,
    o: &p::CharacterCreate,
    who: impl FnOnce() -> people::Person,
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    let mut at = super::super::finite3(cx, "at", o.at.unwrap_or_default())?;
    if let Some(on) = &o.on {
        at[1] += super::stand_ops::below(scene, cx, on, &o.id, at)?;
    }
    let turn = within(cx, "facing_deg", o.facing_deg, -3600.0, 3600.0)?.unwrap_or(0.0);
    let face = o.face.clone().unwrap_or_default();
    for (name, w) in &face {
        let field = format!("face/{name}");
        if !people::FACE.contains(&name.as_str()) {
            let mut e = cx.err(
                ErrorCode::InvalidValue,
                &field,
                format!("no face shape '{name}'"),
            );
            e.candidates = super::super::suggest(name, people::FACE);
            return Err(e.with_hint(format!("There are: {}.", people::FACE.join(", "))));
        }
        if !(-1.0..=1.5).contains(w) {
            return Err(cx.err(
                ErrorCode::InvalidValue,
                &field,
                "a face shape must be within -1..1.5",
            ));
        }
    }
    let who = who();
    let (height, joints) = (who.height, who.joints.len());
    let made = Made {
        joints: who.joints,
        parts: who.parts,
        lift: who.lift,
        as_made: o.arms_out == Some(true),
    };
    place(scene, cx, &o.id, (at, turn), made, &face, ch)?;
    ch.notes.push(format!(
        "{0}: {1:.2} m tall, {2} joints `{0}_hips`, `{0}_head`, `{0}_hand_l` ... Each part `x` has a mesh `x_mesh` and a material `x_mat`.",
        o.id,
        height,
        joints
    ));
    Ok(())
}

/// Joints and skins as they come out of `engine3d_people`.
pub(super) struct Made {
    pub(super) joints: Vec<people::Joint>,
    pub(super) parts: Vec<people::Part>,
    /// How much higher the first joint is when standing at ease.
    pub(super) lift: f64,
    /// Stays in the pose the skin was made in.
    pub(super) as_made: bool,
}

/// Adds a group with a skeleton and skinned meshes to the scene. `face`: weights of shapes.
pub(super) fn place(
    scene: &mut Scene,
    cx: &Ctx,
    base: &str,
    (at, turn): ([f64; 3], f64),
    who: Made,
    face: &std::collections::BTreeMap<String, f64>,
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    let named = |s: &str| format!("{}_{s}", base);
    new_id_at(scene, cx, "id", base)?;
    for j in &who.joints {
        new_id_at(scene, cx, "id", &named(&j.name))?;
    }
    let drawn: Vec<_> = who.parts.iter().map(|p| pictures(p.surface)).collect();
    for (part, pictures) in who.parts.iter().zip(&drawn) {
        let ends = ["", "_mesh", "_mat", "_bind"];
        for s in ends.iter().chain(pictures.iter().map(|p| &p.1)) {
            new_id_at(scene, cx, "id", &named(&format!("{}{s}", part.name)))?;
        }
    }
    let add = |scene: &mut Scene, id: &str, node: Node| {
        let parent = node.parent.clone();
        scene.nodes.insert(id.to_owned(), Arc::new(node));
        attach(scene, id, parent.as_deref());
    };
    let plain = |parent: Option<String>, local: Trs| Node {
        parent,
        children: Vec::new(),
        mesh: None,
        material: None,
        local,
        visible: true,
        skin: None,
        shapes: Default::default(),
        materials: Default::default(),
        whole: None,
        one: false,
    };
    let root = Trs {
        translation: at,
        rotation: DQuat::from_rotation_y(turn.to_radians()).to_array(),
        ..Trs::default()
    };
    let group = Node {
        one: true,
        ..plain(None, root)
    };
    add(scene, base, group);
    ch.create(base);
    for j in &who.joints {
        let up = j.parent.map(|k| &who.joints[k]);
        let from = up.map_or(DVec3::ZERO, |u| u.at);
        let made = who.as_made;
        let ease = if made { DQuat::IDENTITY } else { j.ease };
        let lift = if made || up.is_some() { 0.0 } else { who.lift };
        let local = Trs {
            translation: (j.at - from + DVec3::Y * lift).to_array(),
            rotation: ease.to_array(),
            ..Trs::default()
        };
        let parent = up.map_or_else(|| base.to_owned(), |u| named(&u.name));
        let id = named(&j.name);
        add(scene, &id, plain(Some(parent), local));
        ch.create_quietly(&id);
    }
    for (part, pictures) in who.parts.into_iter().zip(drawn) {
        let id = named(part.name);
        let (mesh, mat, bind) = (
            format!("{id}_mesh"),
            format!("{id}_mat"),
            format!("{id}_bind"),
        );
        let mut used: Vec<u8> = part.weights.iter().flatten().map(|w| w.0).collect();
        used.sort_unstable();
        used.dedup();
        let slot = |j: u8| used.binary_search(&j).unwrap_or(0) as u16;
        let (mut index, mut shares) = (Vec::new(), Vec::new());
        for w in &part.weights {
            let (mut i, mut s) = ([0; 4], [0.0; 4]);
            for (k, (j, v)) in w.iter().take(4).enumerate() {
                (i[k], s[k]) = (slot(*j), *v as f32);
            }
            index.push(i);
            shares.push(s);
        }
        let shapes = !part.shapes.is_empty();
        let asset = if shapes {
            MeshAsset::shaped(part.mesh, part.shapes.into_iter().collect())
        } else {
            MeshAsset::new(part.mesh)
        };
        let joints = used.iter().map(|j| &who.joints[usize::from(*j)]);
        let back = joints
            .clone()
            .map(|j| DMat4::from_translation(-j.at).to_cols_array());
        let skin = Skin::new(
            asset.hash.clone(),
            joints.clone().map(|j| named(&j.name)).collect(),
            back.collect(),
            index,
            shares,
        );
        let [r, g, b] = part.color;
        let mut material = Material {
            base_color: [r, g, b, 1.0],
            roughness: part.roughness,
            double_sided: part.double_sided,
            ..Material::default()
        };
        let mut made = Vec::new();
        for (slot, end, picture) in pictures {
            let t = format!("{id}{end}");
            scene.textures.insert(t.clone(), picture);
            material.textures.insert(slot.to_owned(), t.clone());
            made.push(t);
        }
        match part.surface {
            people::Surface::Strands | people::Surface::Feathers => {
                material.alpha_cutoff = Some(0.5);
            }
            people::Surface::Skin { repeat } => {
                material.place.scale = [repeat; 2];
                material.roughness = 1.0;
                material.finish.subsurface = 0.0025;
                material.finish.subsurface_color = Some([1.0, 0.5, 0.35]);
            }
            people::Surface::Cloth(of) => {
                // Loose ends of threads catch the light at the edges.
                let much = match of {
                    people::look::Fabric::Shell => 0.0,
                    people::look::Fabric::Knit => 0.35,
                    _ => 0.18,
                };
                material.finish.sheen = part.color.map(|v| much * (0.5 * v + 0.2));
                material.finish.sheen_roughness = 0.5;
            }
            people::Surface::Hide { shine } => {
                material.finish.sheen = [shine; 3];
                material.finish.sheen_roughness = 0.45;
            }
            people::Surface::Covered(_)
            | people::Surface::Eyes { .. }
            | people::Surface::Beast { .. }
            | people::Surface::Plain => {}
        }
        scene.meshes.insert(mesh.clone(), asset);
        scene.materials.insert(mat.clone(), Arc::new(material));
        scene.skins.insert(bind.clone(), Arc::new(skin));
        let mut node = plain(Some(base.to_owned()), Trs::default());
        (node.mesh, node.material, node.skin) =
            (Some(mesh.clone()), Some(mat.clone()), Some(bind.clone()));
        if shapes {
            node.shapes = face
                .iter()
                .filter(|f| *f.1 != 0.0)
                .map(|(n, w)| (n.clone(), *w))
                .collect();
        }
        add(scene, &id, node);
        ch.create(&id);
        for id in [&mesh, &mat, &bind].into_iter().chain(&made) {
            ch.create_quietly(id);
        }
    }
    Ok(())
}

/// A white material with the pictures of feathers, for those on a mesh of one's own.
pub(super) fn feather_material(scene: &mut Scene, id: &str, ch: &mut Changes) {
    let mut material = Material {
        base_color: [1.0; 4],
        roughness: 0.62,
        double_sided: true,
        alpha_cutoff: Some(0.5),
        ..Material::default()
    };
    for (slot, end, picture) in pictures(people::Surface::Feathers) {
        let t = format!("{id}{end}");
        scene.textures.insert(t.clone(), picture);
        material.textures.insert(slot.to_owned(), t.clone());
        ch.create_quietly(&t);
    }
    scene.materials.insert(id.to_owned(), Arc::new(material));
    ch.create(id);
}

/// The pictures of a surface: slot, end of the ID, picture. Those that all people share are
/// made once.
fn pictures(of: people::Surface) -> Vec<(&'static str, &'static str, TextureAsset)> {
    use people::{look, Surface};
    use std::sync::OnceLock;
    static STRANDS: OnceLock<[TextureAsset; 2]> = OnceLock::new();
    static PORES: OnceLock<[TextureAsset; 2]> = OnceLock::new();
    static HIDE: OnceLock<[TextureAsset; 2]> = OnceLock::new();
    let made = |p: look::Picture| {
        let high = (p.bytes.len() / usize::from(p.channels)) as u32 / p.wide;
        let png = engine3d_geometry::noise::picture_file(&p.bytes, p.wide, high);
        TextureAsset::from_png(png).expect("a PNG just written")
    };
    type Made = Vec<(look::Fabric, [TextureAsset; 2])>;
    static CLOTH: OnceLock<std::sync::Mutex<Made>> = OnceLock::new();
    match of {
        Surface::Plain => Vec::new(),
        Surface::Cloth(of) => {
            let mut known = CLOTH
                .get_or_init(Default::default)
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let at = known.iter().position(|k| k.0 == of).unwrap_or_else(|| {
                known.push((of, look::threads(of).map(made)));
                known.len() - 1
            });
            let [color, bump] = known[at].1.clone();
            vec![("base_color", "_color", color), ("normal", "_bump", bump)]
        }
        Surface::Strands => {
            let [color, bump] = STRANDS.get_or_init(|| look::strands().map(made)).clone();
            vec![("base_color", "_color", color), ("normal", "_bump", bump)]
        }
        Surface::Feathers => {
            static FEATHERS: OnceLock<[TextureAsset; 2]> = OnceLock::new();
            let [color, bump] = FEATHERS.get_or_init(|| look::feathers().map(made)).clone();
            vec![("base_color", "_color", color), ("normal", "_bump", bump)]
        }
        Surface::Skin { .. } => {
            let [bump, rough] = PORES.get_or_init(|| look::pores().map(made)).clone();
            vec![
                ("normal", "_bump", bump),
                ("metallic_roughness", "_rough", rough),
            ]
        }
        Surface::Hide { .. } => {
            let [color, bump] = HIDE.get_or_init(|| look::hide().map(made)).clone();
            vec![("base_color", "_color", color), ("normal", "_bump", bump)]
        }
        Surface::Covered(of) => {
            static SCALES: OnceLock<[TextureAsset; 2]> = OnceLock::new();
            static LEATHER: OnceLock<[TextureAsset; 2]> = OnceLock::new();
            let of = match of {
                look::Cover::Scales => SCALES.get_or_init(|| look::scales().map(made)),
                look::Cover::Leather => LEATHER.get_or_init(|| look::leather().map(made)),
                look::Cover::Fur => HIDE.get_or_init(|| look::hide().map(made)),
            };
            let [color, bump] = of.clone();
            vec![("base_color", "_color", color), ("normal", "_bump", bump)]
        }
        Surface::Beast { iris, pupil } => {
            vec![("base_color", "_color", made(look::beast_eye(iris, pupil)))]
        }
        Surface::Eyes { iris } => vec![("base_color", "_color", made(look::eye(iris)))],
    }
}

pub(in crate::ops) fn animal_create(
    scene: &mut Scene,
    cx: &Ctx,
    o: &p::AnimalCreate,
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    use people::animal::{animal, Kind, Look};
    let mut at = super::super::finite3(cx, "at", o.at.unwrap_or_default())?;
    if let Some(on) = &o.on {
        at[1] += super::stand_ops::below(scene, cx, on, &o.id, at)?;
    }
    let turn = within(cx, "facing_deg", o.facing_deg, -3600.0, 3600.0)?.unwrap_or(0.0);
    let look = Look {
        kind: match o.kind {
            p::AnimalKind::Dog => Kind::Dog,
            p::AnimalKind::Cat => Kind::Cat,
            p::AnimalKind::Fox => Kind::Fox,
            p::AnimalKind::Horse => Kind::Horse,
            p::AnimalKind::Cow => Kind::Cow,
            p::AnimalKind::Deer => Kind::Deer,
        },
        height: within(cx, "height", o.height, 0.02, 20.0)?,
        weight: within(cx, "weight", o.weight, -1.0, 1.0)?.unwrap_or(0.0),
        color: color(cx, "color", o.color)?,
        second: color(cx, "second_color", o.second_color)?,
        patches: within(cx, "patches", o.patches, 0.0, 1.0)?,
        stripes: within(cx, "stripes", o.stripes, 0.0, 1.0)?,
        eyes: color(cx, "eye_color", o.eye_color)?,
        mane: color(cx, "mane_color", o.mane_color)?,
        fur: within(cx, "fur", o.fur, 0.0, 3.0)?.unwrap_or(1.0),
        horns: o.horns.unwrap_or(true),
        seed: seed(o.seed, &o.id),
    };
    let made = animal(&look);
    let (height, joints) = (made.height, made.joints.len());
    let made = Made {
        joints: made.joints,
        parts: made.parts,
        lift: 0.0,
        as_made: true,
    };
    let none = std::collections::BTreeMap::new();
    place(scene, cx, &o.id, (at, turn), made, &none, ch)?;
    ch.notes.push(format!(
        "{0}: {height:.2} m at the shoulder, {joints} joints `{0}_hips`, `{0}_chest`, `{0}_head`, `{0}_tail_1` ... The skin `{0}_body` has the material `{0}_body_mat`.",
        o.id
    ));
    Ok(())
}
