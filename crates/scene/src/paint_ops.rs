//! `node.paint`: wear, rust, dirt, dust, moss, snow, stripes and strokes over finished things.
//! Every layer is a formula; together they make one program that also knows the look below.

use super::super::{new_id_at, require, Changes, Ctx};
use super::bake_ops::{corners, is_hair, placed, Pictures};
use super::node_ops::{keep_skins, with_uvs, BUMPS, COLOR, GLOW, SURFACE};
use crate::eval::Pose;
use crate::model::{Finish, Kind, Material, Scene, TextureAsset};
use engine3d_geometry::bake::{self, Kept, Texels};
use engine3d_geometry::bvh::{Bvh, Tri};
use engine3d_geometry::expr::{self, Program, Setting, Var};
use engine3d_geometry::modify::triangulated;
use engine3d_geometry::onto::{self, Corner, Paint};
use engine3d_geometry::{par, Mesh};
use engine3d_protocol::{self as p, ErrorCode, ErrorInfo, PaintKind as K};
use glam::{DVec3, Vec3};
use std::collections::BTreeMap;
use std::fmt::Write;
use std::sync::Arc;

const MOST_LAYERS: usize = 12;
const MOST_PARTS: usize = 400;
/// Texels of all parts together; over it all of them get smaller pictures.
const MOST_TEXELS: usize = 24 << 20;
/// Names a formula finds besides those of `let`.
const WORDS: [&str; 9] = [
    "p",
    "n",
    "uv",
    "old",
    "old_surface",
    "old_glow",
    "pi",
    "edge",
    "cavity",
];

/// What the ready-made layers go by: where it is and how large.
struct Whole {
    lo: DVec3,
    size: DVec3,
}

/// A layer before it is asked to be otherwise.
#[derive(Default)]
struct Look {
    /// How much of it is where, 0 to 1.
    mask: String,
    color: Option<String>,
    roughness: Option<String>,
    metallic: Option<String>,
    height: Option<String>,
    opacity: f64,
    /// How much it hides the bumps below.
    hides: f64,
    /// Whether the lacquer below still lies over it.
    glossy: bool,
}

fn some(s: &str) -> Option<String> {
    Some(s.to_owned())
}

/// `(x, y, z)` in a formula.
fn point(v: DVec3) -> String {
    format!("vec3({:?}, {:?}, {:?})", v.x, v.y, v.z)
}

fn look(o: &p::PaintLayer, whole: &Whole, number: usize) -> Look {
    let long = whole.size.length();
    let l = o.scale.unwrap_or((long * 0.05).clamp(0.002, 0.4));
    let a = o.amount.unwrap_or(0.5);
    let seed = f64::from(o.seed.unwrap_or(0)) * 31.0 + number as f64 * 7.0;
    // Noise with features of `k` times the scale.
    let noise = |k: f64, detail: u32, s: u32| {
        format!(
            "noise(p / {:?}, {detail}, {:?})",
            l * k,
            seed + f64::from(s)
        )
    };
    // A sharp edge shows in the first, a rounded one in the second.
    let edge = format!("(edge({:?}) * 0.6 + edge({:?}) * 0.9)", l * 0.4, l);
    let cavity = format!("cavity({:?})", l * 1.5);
    // Where `f` is over a border that sinks as the amount grows.
    let over = |f: String, none: f64, all: f64, soft: f64| {
        let at = none + (all - none) * a;
        format!(
            "smoothstep({:?}, {:?}, {f}){}",
            at - soft,
            at + soft,
            if a > 0.0 { "" } else { " * 0" }
        )
    };
    let whole_layer = Look {
        mask: "1".to_owned(),
        opacity: 1.0,
        glossy: true,
        ..Look::default()
    };
    match o.kind.unwrap_or_default() {
        K::Fill => whole_layer,
        K::Wear => Look {
            mask: over(
                format!("{edge} + ({} - 0.5) * 1.4", noise(1.0, 6, 0)),
                1.1,
                0.0,
                0.06,
            ),
            color: some("#a3a5a6"),
            roughness: Some(format!("0.3 + 0.25 * {}", noise(0.2, 3, 1))),
            metallic: some("1"),
            opacity: 1.0,
            ..Look::default()
        },
        K::Scratches => {
            // Lines of equal noise that is drawn out long, in three directions.
            let mut all = String::from("0");
            for (k, turn) in [(0, 20.0), (1, 75.0), (2, -40.0)] {
                let q = format!(
                    "(turn_x(turn_y(p, {turn:?}), {:?}) / vec3({:?}, {:?}, {:?}) + {:?})",
                    turn * 0.7,
                    l * 5.0,
                    l * 0.4,
                    l * 0.4,
                    seed + f64::from(k) * 17.0
                );
                let gate = over(format!("noise({q} * 0.6 + 40, 2)"), 0.75, 0.3, 0.03);
                all = format!(
                    "max({all}, (1 - smoothstep(0.004, 0.012, abs(noise({q}, 1) - 0.5))) * {gate})"
                );
            }
            Look {
                mask: all,
                color: some("#b9bbbc"),
                roughness: some("0.45"),
                metallic: some("0.6"),
                height: Some(format!("{:?}", -l * 0.002)),
                opacity: 0.8,
                ..Look::default()
            }
        }
        K::Rust => Look {
            mask: over(
                format!("{} + ({edge} + {cavity}) * 0.2", noise(1.0, 6, 0)),
                0.85,
                0.25,
                0.05,
            ),
            color: Some(format!(
                "mix(mix(#2a1710, #63371f, smoothstep(0.25, 0.65, {})), #8f5a35, 0.7 * smoothstep(0.5, 0.85, {}))",
                noise(0.25, 4, 1),
                noise(0.07, 3, 2)
            )),
            roughness: some("0.9"),
            metallic: some("0"),
            height: Some(format!("{:?} * {}", l * 0.006, noise(0.06, 3, 3))),
            opacity: 1.0,
            hides: 0.3,
            ..Look::default()
        },
        K::Dirt => Look {
            mask: over(
                format!("{cavity} * 1.2 + {} - 0.5", noise(1.0, 5, 0)),
                0.9,
                0.0,
                0.3,
            ),
            color: some("#2e251b"),
            roughness: some("0.95"),
            metallic: some("0"),
            opacity: 0.85,
            ..Look::default()
        },
        K::Dust => Look {
            mask: format!(
                "saturate(smoothstep(0.25, 0.95, n.y) * (0.5 + 0.5 * {}) * {:?})",
                noise(0.6, 4, 0),
                a * 1.6
            ),
            color: some("#b3a893"),
            roughness: some("1"),
            metallic: some("0"),
            opacity: 1.0,
            hides: 0.3,
            ..Look::default()
        },
        K::Mud => {
            // Thick at the foot, then drops thrown up from below.
            let up = format!(
                "((p.y - {:?}) / {:?})",
                whole.lo.y,
                (whole.size.y * 0.9 * a).max(1e-6)
            );
            let q = format!("cells(p / {:?}, {:?})", l * 0.22, seed + 5.0);
            // Smaller farther up, until there are none.
            let high = format!("saturate(1.5 - {up} * 0.9)");
            let drops = format!(
                "(1 - smoothstep(-0.04, 0.04, {q}.x - 0.5 * {q}.z * {high})) * smoothstep(0, 0.1, {high})"
            );
            let foot = format!(
                "smoothstep(0.25, 0.4, 1 - {up} + ({} - 0.5) * 1.1)",
                noise(0.8, 5, 0)
            );
            Look {
                mask: format!("max({foot}, {drops}) * {}", f64::from(a > 0.0)),
                color: Some(format!("mix(#45311f, #77603f, {})", noise(0.3, 5, 1))),
                roughness: some("0.95"),
                metallic: some("0"),
                height: Some(format!("{:?} * (0.6 + {})", l * 0.012, noise(0.12, 4, 2))),
                opacity: 1.0,
                hides: 0.9,
                ..Look::default()
            }
        }
        K::Moss => Look {
            mask: over(
                format!(
                    "smoothstep(-0.1, 0.7, n.y) * 0.55 + {cavity} * 0.35 + ({} - 0.5) * 1.3",
                    noise(1.0, 6, 0)
                ),
                0.95,
                0.1,
                0.07,
            ),
            color: Some(format!("mix(#141c0a, #4b5a22, {})", noise(0.1, 4, 1))),
            roughness: some("1"),
            metallic: some("0"),
            height: Some(format!("{:?} * (0.5 + {})", l * 0.02, noise(0.05, 3, 2))),
            opacity: 1.0,
            hides: 0.9,
            ..Look::default()
        },
        K::Snow => Look {
            mask: over(
                format!("n.y + ({} - 0.5) * 0.5", noise(1.0, 5, 0)),
                1.05,
                0.25,
                0.1,
            ),
            color: some("#eef3f8"),
            roughness: some("0.6"),
            metallic: some("0"),
            height: Some(format!("{:?} * (0.5 + {})", l * 0.03, noise(0.4, 3, 1))),
            opacity: 1.0,
            hides: 1.0,
            ..Look::default()
        },
        K::Streaks => {
            let q = format!(
                "(p / vec3({:?}, {:?}, {:?}))",
                l * 0.1,
                l * 4.0,
                l * 0.1
            );
            Look {
                mask: format!(
                    "{} * smoothstep(0, 0.5, 1 - abs(n.y))",
                    over(
                        format!("noise({q}, 3, {seed:?}) * 0.7 + {} * 0.4", noise(2.0, 3, 1)),
                        0.9,
                        0.45,
                        0.2
                    )
                ),
                color: some("#1f1a14"),
                roughness: some("0.8"),
                opacity: 0.45,
                ..Look::default()
            }
        }
        K::Splatter => {
            let q = format!("cells(p / {:?}, {seed:?})", l * 0.7);
            Look {
                mask: format!(
                    "(1 - smoothstep(-0.02, 0.02, {q}.x + ({} - 0.5) * 0.15 - 0.06 - 0.34 * {q}.z)) * step(fract({q}.z * 7.13), {a:?})",
                    noise(0.12, 3, 1)
                ),
                color: some("#8c1c13"),
                roughness: some("0.3"),
                metallic: some("0"),
                height: Some(format!("{:?}", l * 0.004)),
                opacity: 1.0,
                ..Look::default()
            }
        }
        K::Band => {
            let (from, to) = (vec(o.from), vec(o.to));
            let way = to - from;
            let d = way.length();
            let soft = (o.soft.unwrap_or(0.0) * d * 0.5).max(long * 3e-4);
            let along = format!("dot(p - {}, {})", point(from), point(way / d));
            Look {
                mask: format!(
                    "smoothstep({:?}, {soft:?}, {along}) * smoothstep({:?}, {soft:?}, {d:?} - {along})",
                    -soft, -soft
                ),
                ..whole_layer
            }
        }
        K::Stroke => {
            let points: Vec<DVec3> = (o.points.iter().flatten())
                .map(|v| DVec3::from_array(*v))
                .collect();
            let way = o.toward.map(|v| DVec3::from_array(v).normalize_or_zero());
            // Seen along `toward`, all that is behind is painted too.
            let flat = |v: DVec3| way.map_or(v, |w| v - w * v.dot(w));
            let place = match way {
                Some(w) => format!("(p - {0} * dot(p, {0}))", point(w)),
                None => "p".to_owned(),
            };
            let piece = |a: DVec3, b: DVec3| {
                format!("segment({place}, {}, {})", point(flat(a)), point(flat(b)))
            };
            let mut all: Vec<String> = match points[..] {
                [one] => vec![piece(one, one)],
                _ => points.windows(2).map(|w| piece(w[0], w[1])).collect(),
            };
            // By twos, so that nothing is nested deeply.
            while all.len() > 1 {
                all = (all.chunks(2))
                    .map(|c| match c {
                        [a, b] => format!("min({a}, {b})"),
                        _ => c[0].clone(),
                    })
                    .collect();
            }
            let half = o.width.unwrap_or(long * 0.02) / 2.0;
            let soft = o.soft.unwrap_or(0.0);
            let mut mask = format!(
                "(1 - smoothstep({:?}, {:?}, {}))",
                half * (1.0 - soft) - long * 2e-4,
                half + long * 2e-4,
                all[0]
            );
            if let Some(w) = way {
                write!(mask, " * smoothstep(0, 0.15, -dot(n, {}))", point(w)).expect("a string");
            }
            Look {
                mask,
                ..whole_layer
            }
        }
    }
}

fn vec(v: Option<[f64; 3]>) -> DVec3 {
    DVec3::from_array(v.unwrap_or_default())
}

/// What is wrong with a layer, and in which field.
fn wrong(o: &p::PaintLayer) -> Option<(&'static str, String)> {
    let within = |name, v: Option<f64>, lo: f64, hi: f64| {
        v.filter(|v| !(lo..=hi).contains(v))
            .map(|v| (name, format!("{name} must be {lo} to {hi}, got {v}")))
    };
    let kind = o.kind.unwrap_or_default();
    let bad = within("amount", o.amount, 0.0, 1.0)
        .or_else(|| within("opacity", o.opacity, 0.0, 1.0))
        .or_else(|| within("soft", o.soft, 0.0, 1.0))
        .or_else(|| within("scale", o.scale, 1e-4, 1000.0))
        .or_else(|| within("width", o.width, 1e-5, 1000.0));
    if bad.is_some() {
        return bad;
    }
    let finite = |v: &[f64; 3]| v.iter().all(|c| c.abs() < 1e6);
    let all = (o.points.iter().flatten())
        .chain(&o.from)
        .chain(&o.to)
        .chain(&o.toward);
    if !all.into_iter().all(finite) {
        return Some(("points", "points must be finite".to_owned()));
    }
    if kind == K::Band {
        if o.from.is_none() || o.to.is_none() {
            return Some((
                "from",
                "a band lies between the points from and to".to_owned(),
            ));
        }
        if vec(o.from).distance(vec(o.to)) < 1e-6 {
            return Some(("to", "from and to are the same point".to_owned()));
        }
    } else if o.from.is_some() || o.to.is_some() {
        return Some(("from", "only a band has from and to".to_owned()));
    }
    if kind == K::Stroke {
        let n = o.points.as_ref().map_or(0, Vec::len);
        if !(1..=65).contains(&n) {
            let m = format!("a stroke has 1 to 65 points, got {n}");
            return Some(("points", m));
        }
        if o.toward
            .is_some_and(|v| DVec3::from_array(v).length() < 1e-9)
        {
            return Some(("toward", "toward has no length".to_owned()));
        }
    } else if o.points.is_some() || o.width.is_some() || o.toward.is_some() {
        let m = "only a stroke has points, width and toward".to_owned();
        return Some(("points", m));
    }
    let plain = matches!(kind, K::Fill | K::Band | K::Stroke);
    if plain && o.amount.is_some() {
        let m = "this kind is all there or not at all: use opacity".to_owned();
        return Some(("amount", m));
    }
    let named = [&o.color, &o.roughness, &o.metallic, &o.height, &o.emissive];
    if plain && named.iter().all(|f| f.is_none()) {
        let m = "name what it changes: color, roughness, metallic, emissive or height".to_owned();
        return Some(("color", m));
    }
    None
}

/// All layers as one program: colour, roughness and metal, bumps, glow, what is left of the
/// bumps and of the lacquer below, and what no paint lies on.
fn program(cx: &Ctx, o: &p::NodePaint, whole: &Whole) -> Result<Program, ErrorInfo> {
    let mut lets: BTreeMap<String, String> =
        o.lets.iter().map(|(k, v)| (k.clone(), v.text())).collect();
    for name in lets.keys() {
        let word = name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
        let free = name.starts_with(|c: char| c.is_ascii_alphabetic());
        if !word || !free || WORDS.contains(&name.as_str()) {
            let m = format!(
                "'{name}' cannot be a name: use letters, digits and _, but not {}",
                WORDS.join(", ")
            );
            return Err(cx.err(ErrorCode::InvalidValue, &format!("let/{name}"), m));
        }
    }
    let first = [
        ("color", "old"),
        ("rough", "old_surface.x"),
        ("metal", "old_surface.y"),
        ("glow", "old_glow"),
        ("height", "0"),
        ("bumps", "1"),
        ("coat", "1"),
        ("bare", "1"),
    ];
    let mut last: BTreeMap<&str, String> = first.map(|(k, v)| (k, v.to_owned())).into();
    for (i, layer) in o.layers.iter().enumerate() {
        let look = look(layer, whole, i);
        let opacity = layer.opacity.unwrap_or(look.opacity);
        let own = |f: &Option<p::Formula>, else_: Option<String>| {
            f.as_ref().map(p::Formula::text).or(else_)
        };
        let mask = format!("_{i}_mask");
        let on = format!("_on{}.{}", i / 3, ["x", "y", "z"][i % 3]);
        let mut text = format!("({}) * {opacity:?} * {on}", look.mask);
        if let Some(w) = &layer.only_where {
            lets.insert(format!("_{i}_where"), w.text());
            write!(text, " * saturate(_{i}_where)").expect("a string");
        }
        lets.insert(mask.clone(), text);
        // What lies over a glowing thing hides its glow.
        let dark = (!look.glossy).then(|| "0".to_owned());
        let high = own(&layer.height, look.height);
        let raised = high.is_some() && layer.height.is_some();
        let values = [
            ("color", own(&layer.color, look.color)),
            ("rough", own(&layer.roughness, look.roughness)),
            ("metal", own(&layer.metallic, look.metallic)),
            ("glow", own(&layer.emissive, dark)),
            ("height", high),
        ];
        for (what, v) in values {
            let Some(v) = v else { continue };
            let (value, sum) = (format!("_{i}_{what}"), format!("_{i}_all_{what}"));
            lets.insert(value.clone(), v);
            let below = &last[what];
            let text = match what {
                "height" => format!("{below} + {value} * {mask}"),
                _ => format!("mix({below}, {value}, {mask})"),
            };
            lets.insert(sum.clone(), text);
            last.insert(what, sum);
        }
        let hides = if raised {
            look.hides.max(0.5)
        } else {
            look.hides
        };
        let gone = [
            ("bumps", hides),
            ("coat", if look.glossy { 0.0 } else { 1.0 }),
            ("bare", 1.0),
        ];
        for (what, share) in gone.into_iter().filter(|g| g.1 > 0.0) {
            let sum = format!("_{i}_all_{what}");
            let text = format!("{} * (1 - {mask} * {share:?})", last[what]);
            lets.insert(sum.clone(), text);
            last.insert(what, sum);
        }
    }
    let one = |name: &'static str, wide| (name, last[name].as_str(), wide);
    let outputs = [
        one("color", true),
        one("rough", false),
        one("metal", false),
        one("glow", true),
        one("height", false),
        one("bumps", false),
        one("coat", false),
        one("bare", false),
    ];
    let var = |name| Var {
        name,
        wide: true,
        wind: [DVec3::ZERO; 2],
    };
    let mut vars = bake::vars(true).to_vec();
    vars.extend(["old", "old_surface", "old_glow"].map(var));
    vars.extend(
        ["_on0", "_on1", "_on2", "_on3"]
            .into_iter()
            .take(o.layers.len().div_ceil(3))
            .map(var),
    );
    let setting = Setting {
        lets: &lets,
        vars: &vars,
        seed: 0,
        reach: Some((whole.size.length() * 0.01).max(1e-6)),
    };
    expr::compile(&setting, &outputs).map_err(|f| {
        // `_2_color` is the colour of the third layer.
        let mut words = f.place.trim_start_matches('_').splitn(2, '_');
        let layer = words.next().and_then(|w| w.parse::<usize>().ok());
        let field = match (f.place.starts_with('_'), layer, words.next()) {
            (true, Some(i), Some(w)) => {
                let w = match w {
                    "rough" | "all_rough" => "roughness",
                    "metal" | "all_metal" => "metallic",
                    "glow" | "all_glow" => "emissive",
                    "mask" => "kind",
                    w => w.trim_start_matches("all_"),
                };
                format!("layers/{i}/{w}")
            }
            _ => format!("let/{}", f.place),
        };
        cx.err(ErrorCode::InvalidValue, &field, f.message)
            .with_hint("Formulas know p (place in metres), n (normal, n.y is 1 on top), old (the colour below), edge(metres), cavity(metres), noise(p / size) and all that material.nodes knows.")
    })
}

/// A part to paint.
struct Part {
    id: String,
    /// As it stands in the world, with UVs of its own atlas.
    laid: Mesh,
    /// The drawn triangles with their old UVs.
    corners: Vec<Corner>,
    /// Which of `materials` each triangle has.
    of: Vec<u32>,
    materials: Vec<(Option<String>, Material)>,
    paints: Vec<Paint>,
    /// Which layers lie on each of them.
    on: Vec<Vec<bool>>,
    /// Painted before: it keeps its atlas.
    again: bool,
    area: f64,
    size: usize,
}

/// Whether its name says that it is of no metal: glass, rubber, a lamp. Copies and paint keep the
/// name they had.
fn never_rusts(name: &str) -> bool {
    let not = [
        "glass",
        "window",
        "windscreen",
        "windshield",
        "tyre",
        "tire",
        "rubber",
        "light",
        "lamp",
        "lens",
        "mirror",
    ];
    (name
        .to_lowercase()
        .split(|c: char| !c.is_ascii_alphabetic()))
    .any(|word| {
        not.iter()
            .any(|n| word.ends_with(n) || word.strip_suffix('s').is_some_and(|w| w.ends_with(n)))
    })
}

/// Why something is left as it is.
fn passes_over(scene: &Scene, id: &str) -> Option<&'static str> {
    let node = &scene.nodes[id];
    let asset = &scene.meshes[node.mesh.as_deref()?];
    if asset.moves.as_ref().is_some_and(|m| !m.skins.is_empty()) {
        return Some("a liquid");
    }
    if is_hair(&asset.mesh) {
        return Some("hair");
    }
    let all = || node.material.iter().chain(node.materials.values());
    if all().any(|m| scene.values.keys().any(|(id, _)| id == m)) {
        return Some("with a look that changes over time");
    }
    let mut all = all().filter_map(|m| scene.materials.get(m));
    all.find_map(|m| {
        let picture = m.textures.get(COLOR.0).and_then(|t| scene.textures.get(t));
        if m.transmission > 0.0 {
            Some("glass")
        } else if m.blends() {
            Some("see-through")
        } else if m.alpha_cutoff.is_some() && picture.is_some() {
            Some("cut out by a picture")
        } else if picture.is_some_and(|t| t.film.is_some()) {
            Some("a moving picture")
        } else {
            None
        }
    })
}

pub(in crate::ops) fn node_paint(
    scene: &mut Scene,
    cx: &Ctx,
    o: &p::NodePaint,
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    require(scene, cx, "node", &o.node, Kind::Node)?;
    let bad = |field: &str, m: String| cx.err(ErrorCode::InvalidValue, field, m).with_id(&o.node);
    let size = o.size.unwrap_or(1024);
    if !(64..=2048).contains(&size) {
        return Err(bad("size", format!("size must be 64 to 2048, got {size}")));
    }
    if !(1..=MOST_LAYERS).contains(&o.layers.len()) {
        let m = format!("1 to {MOST_LAYERS} layers, got {}", o.layers.len());
        return Err(bad("layers", m).with_hint(
            "{\"op\":\"node.paint\",\"node\":\"van\",\"layers\":[{\"kind\":\"rust\"},{\"kind\":\"dust\"}]}; paint again to add more on top.",
        ));
    }
    for (i, l) in o.layers.iter().enumerate() {
        if let Some((field, m)) = wrong(l) {
            return Err(bad(&format!("layers/{i}/{field}"), m));
        }
    }

    // What there is to paint.
    let mut below = vec![o.node.clone()];
    let mut k = 0;
    while k < below.len() {
        below.extend(scene.nodes[&below[k]].children.iter().cloned());
        k += 1;
    }
    below.retain(|id| {
        let mesh = scene.nodes[id].mesh.as_ref();
        let mesh = mesh.and_then(|m| scene.meshes.get(m));
        mesh.is_some_and(|m| !m.mesh.faces.is_empty() || m.moves.is_some())
            && scene.effectively_visible(id)
    });
    let is = |id: &str, name: &str| match name.strip_suffix('*') {
        Some(start) => id.starts_with(start),
        None => id == name,
    };
    let lists = (o.only.iter().map(|n| (String::new(), n))).chain(
        (o.layers.iter().enumerate())
            .filter_map(|(i, l)| Some((format!("layers/{i}/"), l.only.as_ref()?))),
    );
    for (at, only) in lists {
        for (i, name) in only.list().iter().enumerate() {
            let meant = |id: &String| {
                let node = &scene.nodes[id];
                let mut mats = node.material.iter().chain(node.materials.values());
                is(id, name) || mats.any(|m| is(m, name))
            };
            if !below.iter().any(meant) {
                let field = match only {
                    p::Names::One(_) => format!("{at}only"),
                    p::Names::Many(_) => format!("{at}only/{i}"),
                };
                let some: Vec<&str> = below.iter().take(12).map(String::as_str).collect();
                let m = format!("'{}' has no visible part or material '{name}'", o.node);
                let hint = format!("Its parts: {}.", some.join(", "));
                return Err(bad(&field, m).with_hint(hint));
            }
        }
    }
    let everything = below.clone();
    if let Some(only) = &o.only {
        below.retain(|id| {
            let node = &scene.nodes[id];
            let all = only.list().iter();
            let mut mats = node.material.iter().chain(node.materials.values());
            let mut all = all.map(|name| is(id, name) || mats.any(|m| is(m, name)));
            all.any(|yes| yes)
        });
    }
    let mut left: BTreeMap<&'static str, usize> = BTreeMap::new();
    below.retain(|id| match passes_over(scene, id) {
        None => true,
        Some(why) => {
            *left.entry(why).or_default() += 1;
            false
        }
    });
    let left: Vec<String> = left.iter().map(|(w, n)| format!("{n} {w}")).collect();
    let left = left.join(", ");
    if below.is_empty() {
        let mut m = format!("'{}' has no visible surface to paint", o.node);
        if !left.is_empty() {
            write!(m, ": {left}").expect("a string");
        }
        return Err(bad("node", m));
    }
    if below.len() > MOST_PARTS {
        let m = format!("{} parts are more than {MOST_PARTS}", below.len());
        let hint = "Name some with `only`, or make it one mesh first with node.bake.";
        return Err(bad("node", m).with_hint(hint));
    }

    // As it all stands in the world.
    let frame = o.frame.map(f64::from);
    let posed = scene.posed(frame).into_owned();
    let pose = Pose::evaluate(&posed, frame);
    let stands = |id: &str| -> (Mesh, bool) {
        let node = &posed.nodes[id];
        let mut mesh = Mesh::clone(&posed.meshes[node.mesh.as_deref().unwrap_or_default()].mesh);
        let world = pose.world[id];
        let skinned = pose.skinned_positions(&posed, id);
        let turned = skinned.is_none() && world.determinant() < 0.0;
        mesh.positions = match skinned {
            Some(all) => all.iter().map(|p| p.to_array()).collect(),
            None => (mesh.positions.iter())
                .map(|p| world.transform_point3(DVec3::from_array(*p)).to_array())
                .collect(),
        };
        if turned {
            flip(&mut mesh);
        }
        (mesh, turned)
    };
    let mut around: Vec<Tri> = Vec::new();
    let (mut lo, mut hi) = (Vec3::INFINITY, Vec3::NEG_INFINITY);
    for id in &everything {
        if matches!(passes_over(scene, id), Some("hair" | "a liquid")) {
            continue;
        }
        let d = stands(id).0.to_draw_mesh();
        for t in d.indices.chunks_exact(3) {
            let q = [0, 1, 2].map(|k| Vec3::from_array(d.positions[t[k] as usize]));
            around.push(Tri {
                v0: q[0],
                e1: q[1] - q[0],
                e2: q[2] - q[0],
            });
            for v in q {
                (lo, hi) = (lo.min(v), hi.max(v));
            }
        }
    }
    let whole = Whole {
        lo: lo.as_dvec3(),
        size: (hi - lo).as_dvec3(),
    };
    if whole.size.is_nan() || whole.size.max_element() <= 0.0 {
        return Err(bad("node", format!("'{}' has no size", o.node)));
    }
    let program = program(cx, o, &whole)?;
    let around = Bvh::new(&around);

    let mut pictures = Pictures::new(scene);
    let mut parts: Vec<Part> = Vec::new();
    let mut turned = Vec::new();
    for id in &below {
        let (stood, mirrored) = stands(id);
        let node = &scene.nodes[id];
        let own = format!("{id}_paint");
        let again = node.material.as_ref() == Some(&own)
            && scene.materials.contains_key(&own)
            && stood.faces.iter().all(|f| f.uvs.len() == f.indices.len())
            && node.materials.values().all(|m| m.starts_with(&own));
        let tri = triangulated(&stood);
        let mut names: Vec<Option<String>> = vec![node.material.clone()];
        for m in node.materials.values() {
            if !names.contains(&Some(m.clone())) {
                names.push(Some(m.clone()));
            }
        }
        let materials: Vec<(Option<String>, Material)> = (names.into_iter())
            .map(|n| {
                let of = n.as_ref().and_then(|m| scene.materials.get(m));
                (n, of.map(|m| Material::clone(m)).unwrap_or_default())
            })
            .collect();
        let of: Vec<u32> = (tri.faces.iter())
            .map(|f| {
                let named = f.tag.as_ref().and_then(|t| node.materials.get(t));
                let at = named.and_then(|m| materials.iter().position(|n| n.0.as_ref() == Some(m)));
                at.unwrap_or(0) as u32
            })
            .collect();
        let mut old = corners(&tri);
        if old.len() != of.len() * 3 {
            continue;
        }
        let area = (old.chunks_exact(3))
            .map(|q| f64::from((q[1].p - q[0].p).cross(q[2].p - q[0].p).length()) / 2.0)
            .sum::<f64>();
        if area.is_nan() || area <= 0.0 {
            continue;
        }
        for (q, m) in old.chunks_exact_mut(3).zip(&of) {
            let place = &materials[*m as usize].1.place;
            q.copy_from_slice(&placed(q.to_vec(), place));
        }
        let lies = |l: &p::PaintLayer, name: Option<&String>| match &l.only {
            Some(only) => (only.list().iter()).any(|o| is(id, o) || name.is_some_and(|m| is(m, o))),
            None => {
                !matches!(l.kind, Some(K::Wear | K::Rust))
                    || !name.is_some_and(|m| never_rusts(m)) && !never_rusts(id)
            }
        };
        let on: Vec<Vec<bool>> = (materials.iter())
            .map(|m| o.layers.iter().map(|l| lies(l, m.0.as_ref())).collect())
            .collect();
        if !on.iter().flatten().any(|yes| *yes) {
            continue;
        }
        let paints = materials.iter().map(|m| pictures.paint(&m.1)).collect();
        turned.push(mirrored);
        parts.push(Part {
            id: id.clone(),
            laid: stood,
            corners: old,
            of,
            materials,
            paints,
            on,
            again,
            area,
            size: 0,
        });
    }
    if parts.is_empty() {
        let m = format!("none of the layers lies on any part of '{}'", o.node);
        return Err(bad("node", m).with_hint(
            "wear and rust leave out glass, tyres and lights unless the layer names them in `only`.",
        ));
    }
    par::for_each(&mut parts, |p| {
        if !p.again {
            p.laid = bake::atlas(&p.laid);
        }
    });
    // One texel is as large on all of them.
    let most = parts.iter().map(|p| p.area).fold(0.0, f64::max);
    for part in &mut parts {
        let side = f64::from(size) * (part.area / most).sqrt();
        part.size = (side.log2().round().exp2() as usize).clamp(64, size as usize);
    }

    let mut cut = false;
    let sum = |all: &[Part]| all.iter().map(|p| p.size * p.size).sum::<usize>();
    while sum(&parts) > MOST_TEXELS && parts.iter().any(|p| p.size > 64) {
        for part in &mut parts {
            part.size = (part.size / 2).max(64);
        }
        cut = true;
    }

    let mut texels = 0;
    let mut painted = Vec::new();
    for (part, mirrored) in parts.iter().zip(turned) {
        if put(scene, cx, part, (&program, &around), mirrored, ch)? {
            painted.push(part);
            texels += part.size * part.size;
        }
    }
    let mut says = match painted[..] {
        [] => format!(
            "{}: no paint reaches any of its {} parts",
            o.node,
            parts.len()
        ),
        [one] => format!(
            "{}: painted `{}`, now of material `{1}_paint`",
            o.node, one.id
        ),
        _ => format!(
            "{}: painted {} parts, now of materials `<part>_paint`; {:.1} million texels",
            o.node,
            painted.len(),
            texels as f64 / 1e6
        ),
    };
    if painted.is_empty() {
        ch.warnings.push(says);
        return Ok(());
    }
    if painted.len() < parts.len() {
        write!(says, "; {} it did not reach", parts.len() - painted.len()).expect("a string");
    }
    if cut {
        says +=
            "; that many parts got smaller pictures: `only` or node.bake first gives finer ones";
    }
    if !left.is_empty() {
        write!(says, "; left as they are: {left}").expect("a string");
    }
    ch.notes.push(says);
    Ok(())
}

fn flip(mesh: &mut Mesh) {
    for f in &mut mesh.faces {
        f.indices.reverse();
        f.uvs.reverse();
    }
}

/// Paints one part and gives it the pictures; `false` if no paint reaches it.
fn put(
    scene: &mut Scene,
    cx: &Ctx,
    part: &Part,
    (program, around): (&Program, &Bvh),
    mirrored: bool,
    ch: &mut Changes,
) -> Result<bool, ErrorInfo> {
    let n = part.size;
    let on = Texels::new(&triangulated(&part.laid), n);
    let was = onto::under(&on, &part.corners, &part.paints, &part.of);
    let layers = part.on.first().map_or(0, Vec::len);
    let switches: Vec<Vec<Vec3>> = (0..layers.div_ceil(3))
        .map(|k| {
            let of = |all: &Vec<bool>| {
                let one = |c: usize| all.get(k * 3 + c).is_some_and(|on| *on);
                Vec3::from_array([0, 1, 2].map(|c| f32::from(u8::from(one(c)))))
            };
            let each: Vec<Vec3> = part.on.iter().map(of).collect();
            let at = |i| {
                on.place(i)
                    .map(|(t, _, _)| each[part.of[t as usize] as usize])
            };
            (0..n * n).map(|i| at(i).unwrap_or_default()).collect()
        })
        .collect();
    let mut more: Vec<&[Vec3]> = vec![&was.color, &was.surface, &was.glow];
    more.extend(switches.iter().map(|m| &m[..]));
    let mut maps = bake::paint_over(program, 8, n, Some(&on), Some(around), &more);
    let bare = maps.pop().unwrap_or_default();
    if (0..n * n).all(|i| bare[i].x > 0.996 || on.place(i).is_none()) {
        return Ok(false);
    }
    let coat = maps.pop().unwrap_or_default();
    let bumps = maps.pop().unwrap_or_default();
    let [color, rough, metal, glow, height] = &mut maps[..] else {
        return Err(cx.err(ErrorCode::Internal, "", "painting went wrong".to_owned()));
    };
    let spread = |m: &mut Vec<Vec3>| bake::spread(m, &on);

    // Lacquer has no picture of its own. Over what is no metal it looks as a smooth surface does.
    let lacquer = part
        .materials
        .iter()
        .map(|m| m.1.finish.coat)
        .fold(0.0, f64::max);
    if lacquer > 0.0 {
        for i in 0..n * n {
            let Some((t, _, _)) = on.place(i) else {
                continue;
            };
            let f = &part.materials[part.of[t as usize] as usize].1.finish;
            let share = (coat[i].x * f.coat as f32).clamp(0.0, 1.0);
            let smooth = Vec3::splat(f.coat_roughness as f32).min(rough[i]);
            rough[i] = rough[i].lerp(smooth, share);
        }
    }
    let mut surface: Vec<Vec3> = (rough.iter().zip(metal.iter()))
        .map(|(r, m)| Vec3::new(1.0, r.x, m.x))
        .collect();
    let raised = height.iter().any(|h| h.x != 0.0);
    let bumpy = part.paints.iter().any(|p| p.normal_picture.is_some());
    let normal = (raised || bumpy).then(|| {
        let own = bake::normals(height, n, Some(&on), 1.0);
        let one = |i: usize| {
            let w = was.normal[i];
            let w = Vec3::Z.lerp(if w == Vec3::ZERO { Vec3::Z } else { w }, bumps[i].x);
            Vec3::new(w.x + own[i].x, w.y + own[i].y, w.z * own[i].z).normalize_or(Vec3::Z)
        };
        let mut all: Vec<Vec3> = (0..n * n).map(one).collect();
        spread(&mut all);
        all
    });
    spread(color);
    spread(&mut surface);
    spread(glow);
    let light = glow.iter().fold(0.0f32, |a, v| a.max(v.max_element()));
    let mut files = vec![
        (COLOR, bake::png(color, None, n, Kept::Color)),
        (SURFACE, bake::png(&surface, None, n, Kept::Plain)),
    ];
    if let Some(m) = &normal {
        files.push((BUMPS, bake::png(m, None, n, Kept::Signed)));
    }
    if light > 0.0 {
        let part: Vec<Vec3> = glow.iter().map(|v| *v / light).collect();
        files.push((GLOW, bake::png(&part, None, n, Kept::Color)));
    }

    let own = format!("{}_paint", part.id);
    let mut textures = BTreeMap::new();
    for ((slot, end), png) in files {
        let id = format!("{own}_{end}");
        if part.again && scene.textures.contains_key(&id) {
            ch.update(&id);
        } else {
            new_id_at(scene, cx, "node", &id)?;
            ch.create_quietly(&id);
        }
        let made = TextureAsset::from_png(png).map_err(|m| cx.err(ErrorCode::Internal, "", m))?;
        scene.textures.insert(id.clone(), made);
        textures.insert(slot.to_owned(), id);
    }

    // The mesh with its new atlas, for this node alone.
    let Some(mut node) = scene.nodes.get(&part.id).map(|n| (**n).clone()) else {
        return Ok(false);
    };
    let mut was = None;
    if let Some(old) = node.mesh.clone().filter(|_| !part.again) {
        let asset = &scene.meshes[&old];
        was = Some(asset.hash.clone());
        let mut laid = part.laid.clone();
        if mirrored {
            flip(&mut laid);
        }
        laid.positions.clone_from(&asset.mesh.positions);
        // Those are in the picture now.
        laid.colors.clear();
        let made = with_uvs(asset, laid);
        let users = scene.nodes.values();
        let shared = users.filter(|n| n.mesh.as_ref() == Some(&old)).count() > 1;
        if shared {
            let id = format!("{own}_mesh");
            new_id_at(scene, cx, "node", &id)?;
            ch.create_quietly(&id);
            scene.meshes.insert(id.clone(), made);
            node.mesh = Some(id);
        } else {
            scene.meshes.insert(old.clone(), made);
            ch.update(&old);
        }
    }
    let mut names = BTreeMap::new();
    for (i, (name, was)) in part.materials.iter().enumerate() {
        let id = match i {
            0 => own.clone(),
            _ => format!("{own}_{}", i + 1),
        };
        if scene.materials.contains_key(&id) && part.again {
            ch.update(&id);
        } else {
            new_id_at(scene, cx, "node", &id)?;
            ch.create_quietly(&id);
        }
        let made = Material {
            base_color: [1.0; 4],
            metallic: 1.0,
            roughness: 1.0,
            emissive: [f64::from(light); 3],
            textures: textures.clone(),
            alpha_cutoff: None,
            place: Default::default(),
            finish: Finish {
                coat: 0.0,
                ..was.finish.clone()
            },
            ..was.clone()
        };
        scene.materials.insert(id.clone(), Arc::new(made));
        names.insert(name.clone(), id);
    }
    node.material = Some(own);
    for m in node.materials.values_mut() {
        if let Some(id) = names.get(&Some(m.clone())) {
            m.clone_from(id);
        }
    }
    let mesh = node.mesh.clone().unwrap_or_default();
    scene.nodes.insert(part.id.clone(), Arc::new(node));
    if let Some(was) = was {
        keep_skins(scene, &mesh, &was, ch);
    }
    ch.update(&part.id);
    Ok(true)
}
