//! `model.svg`: a logo or drawing as solids in its own colours.

use std::collections::BTreeMap;
use std::sync::Arc;

use engine3d_geometry::extrude::{extrude, Region, Rounding};
use engine3d_geometry::flat::{visible, Area};
use engine3d_geometry::Mesh;
use engine3d_import::svg::parse;
use engine3d_protocol::{self as p, ErrorCode, ErrorInfo};
use glam::{DQuat, DVec2};

use super::super::{attach, finite3, new_id, new_id_at, AssetLoader, Changes, Ctx};
use super::person_ops::within;
use super::positive;
use crate::model::{Material, MeshAsset, Node, Scene, Trs};

/// More colours than this is a photo, not a drawing.
const MAX_COLORS: usize = 200;

/// A scribble with more holes takes too long to fill.
const MAX_HOLES: usize = 600;

fn hex(c: [u8; 3]) -> String {
    format!("{:02x}{:02x}{:02x}", c[0], c[1], c[2])
}

/// `#rrggbb` or `#rgb`, with or without the `#`.
fn read_hex(s: &str) -> Option<[u8; 3]> {
    let s = s.trim().trim_start_matches('#');
    let digits: Option<Vec<u8>> = s.chars().map(|c| c.to_digit(16).map(|d| d as u8)).collect();
    match digits?[..] {
        [r, g, b] => Some([r * 17, g * 17, b * 17]),
        [a, b, c, d, e, f] => Some([a * 16 + b, c * 16 + d, e * 16 + f]),
        _ => None,
    }
}

pub(super) fn linear(v: u8) -> f64 {
    let v = f64::from(v) / 255.0;
    if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

/// How many layers each area lies over.
fn levels(areas: &[Area]) -> Vec<usize> {
    let boxes: Vec<_> = areas.iter().map(Area::bounds).collect();
    let mut out: Vec<usize> = Vec::with_capacity(areas.len());
    for (i, a) in areas.iter().enumerate() {
        let mut level = 0;
        for j in 0..i {
            let (Some((lo, hi)), Some((l, h))) = (boxes[i], boxes[j]) else {
                continue;
            };
            let apart = lo.cmpge(h).any() || hi.cmple(l).any();
            // Neighbours that share an edge or overlap by a hair do not lie on each other.
            if out[j] >= level && !apart && a.common(&areas[j]).size() > a.size() * 0.02 {
                level = out[j] + 1;
            }
        }
        out.push(level);
    }
    out
}

pub(in crate::ops) fn model_svg(
    scene: &mut Scene,
    cx: &Ctx,
    o: &p::ModelSvg,
    ch: &mut Changes,
    assets: &dyn AssetLoader,
) -> Result<(), ErrorInfo> {
    new_id(scene, cx, &o.id)?;
    let bad = |field: &str, m: String| cx.err(ErrorCode::InvalidValue, field, m).with_id(&o.id);
    let at = finite3(cx, "at", o.at.unwrap_or_default())?;
    let turn = within(cx, "facing_deg", o.facing_deg, -3600.0, 3600.0)?.unwrap_or(0.0);
    let raise = within(cx, "raise", o.raise, 0.0, 1000.0)?.unwrap_or(0.0);
    let (field, bytes) = match (&o.path, &o.svg) {
        (Some(path), None) => {
            let bytes = assets.load(path).map_err(|mut e| {
                e.path = Some(format!("/ops/{}/path", cx.index));
                e.op_index = Some(cx.index);
                e
            })?;
            ("path", bytes)
        }
        (None, Some(s)) => ("svg", s.clone().into_bytes()),
        _ => return Err(bad("", "give exactly one of `path` or `svg`".into())),
    };
    let mut drawing = parse(&bytes).map_err(|e| bad(field, format!("cannot read the SVG: {e}")))?;
    for (i, c) in o.without.iter().flatten().enumerate() {
        let field = format!("without/{i}");
        if c == "background" {
            let whole = drawing.patches.iter().filter_map(|p| p.area.bounds());
            let whole = whole.reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)));
            let full = whole.map_or(0.0, |(lo, hi)| (hi - lo).element_product());
            let first = drawing.patches.first();
            if first.is_none_or(|p| p.area.size() < full * 0.98) {
                let m = "no rectangle lies behind the whole drawing".to_owned();
                return Err(bad(&field, m).with_hint("Leave it out of `without`."));
            }
            drawing.patches.remove(0);
            continue;
        }
        let c = read_hex(c).ok_or_else(|| {
            bad(&field, format!("{c:?} is not a colour"))
                .with_hint("Write it as \"#ff8800\", or \"background\".")
        })?;
        let before = drawing.patches.len();
        drawing.patches.retain(|p| p.color != c);
        if drawing.patches.len() == before {
            let mut has: Vec<String> = drawing
                .patches
                .iter()
                .map(|p| format!("#{}", hex(p.color)))
                .collect();
            has.sort();
            has.dedup();
            has.truncate(20);
            return Err(bad(&field, format!("nothing has the colour #{}", hex(c)))
                .with_hint(format!("The drawing has {}.", has.join(", "))));
        }
    }

    // Neighbours in the order of drawing with the same colour are one layer.
    let mut areas: Vec<Area> = Vec::new();
    let mut colors: Vec<[u8; 3]> = Vec::new();
    for p in drawing.patches {
        if raise == 0.0 && colors.last() == Some(&p.color) {
            let last = areas.last_mut().expect("as many as colours");
            *last = last.join(&p.area);
        } else {
            colors.push(p.color);
            areas.push(p.area);
        }
    }
    let level = if raise > 0.0 {
        levels(&areas)
    } else {
        vec![0; areas.len()]
    };
    let seen = visible(&areas);
    let bounds = seen.iter().filter_map(Area::bounds);
    let Some((lo, hi)) = bounds.reduce(|a, b| (a.0.min(b.0), a.1.max(b.1))) else {
        return Err(cx
            .err(ErrorCode::EmptyResult, field, "the drawing shows nothing")
            .with_id(&o.id)
            .with_hint("Only fills, strokes and text become solids, not pictures in it."));
    };
    let size = hi - lo;
    let scale = match (o.width, o.height) {
        (Some(_), Some(_)) => {
            return Err(bad("height", "give `width` or `height`, not both".into()))
        }
        (Some(w), None) => positive(cx, "width", w, &o.id)? / size.x,
        (None, Some(h)) => positive(cx, "height", h, &o.id)? / size.y,
        (None, None) => 1.0 / size.max_element(),
    };
    let long = size.max_element() * scale;
    if !scale.is_finite() || long > 1e5 {
        return Err(bad(
            "",
            "the drawing is too thin to be given that size".into(),
        ));
    }
    let depth = positive(cx, "depth", o.depth.unwrap_or(long / 20.0), &o.id)?;
    let bevel = match o.bevel {
        Some(b) => Some(positive(cx, "bevel", b, &o.id)?),
        None => None,
    };

    // One area for each colour and height, in the order they are first drawn.
    let mut parts: BTreeMap<([u8; 3], usize), Area> = BTreeMap::new();
    let mut order: Vec<[u8; 3]> = Vec::new();
    for ((a, c), l) in seen.iter().zip(&colors).zip(&level) {
        if a.is_empty() {
            continue;
        }
        if !order.contains(c) {
            order.push(*c);
        }
        let of = parts.entry((*c, *l)).or_default();
        *of = of.join(a);
    }
    if order.len() > MAX_COLORS {
        let m = format!("{} colours, at most {MAX_COLORS} can be made", order.len());
        return Err(bad(field, m));
    }
    let mid = (lo + hi) / 2.0;
    let mut lost = 0;
    let mut meshes: BTreeMap<[u8; 3], Mesh> = BTreeMap::new();
    for ((color, level), area) in parts {
        let place = |p: DVec2| (p - mid) * scale;
        let (regions, l): (Vec<Region>, usize) = area.regions(size.max_element() * 2e-4, place);
        lost += l;
        let holes = regions.iter().map(|r| r.holes.len()).max().unwrap_or(0);
        if holes > MAX_HOLES {
            let m = format!("a part has {holes} holes, at most {MAX_HOLES} can be made");
            return Err(bad(field, m).with_hint("Draw it with fewer lines that cross."));
        }
        if regions.is_empty() {
            continue;
        }
        let high = depth + raise * level as f64;
        // Where the edge is too wide for a thin part, each region takes what fits.
        let mut solid = Mesh::default();
        for r in regions {
            let r = [r];
            let round = |width| Rounding { width, segments: 3 };
            let made = match extrude(&r, high, bevel.map(round)) {
                Ok(m) => Ok(m),
                Err(most) if most > 1e-9 => {
                    extrude(&r, high, Some(round(most))).or_else(|_| extrude(&r, high, None))
                }
                Err(_) => extrude(&r, high, None),
            };
            let Ok(mut m) = made else { continue };
            let first = solid.positions.len() as u32;
            for q in &mut m.positions {
                q[2] += (high - depth) / 2.0;
            }
            for f in &mut m.faces {
                f.indices.iter_mut().for_each(|i| *i += first);
            }
            solid.positions.extend(m.positions);
            solid.faces.extend(m.faces);
        }
        let whole = meshes.entry(color).or_default();
        let first = whole.positions.len() as u32;
        for f in &mut solid.faces {
            f.indices.iter_mut().for_each(|i| *i += first);
        }
        whole.positions.extend(solid.positions);
        whole.faces.extend(solid.faces);
    }
    order.retain(|c| meshes.get(c).is_some_and(|m| !m.faces.is_empty()));
    if order.is_empty() {
        let m = "every part of the drawing is too thin for a solid";
        return Err(cx.err(ErrorCode::EmptyResult, field, m).with_id(&o.id));
    }
    let own = |c: &[u8; 3], end: &str| format!("{}_{}{end}", o.id, hex(*c));
    for c in &order {
        for end in ["", "_mesh", "_mat"] {
            new_id_at(scene, cx, "id", &own(c, end))?;
        }
    }

    let node = Node {
        parent: None,
        children: Vec::new(),
        mesh: None,
        material: None,
        local: Trs {
            translation: at,
            rotation: DQuat::from_rotation_y(turn.to_radians()).to_array(),
            ..Trs::default()
        },
        visible: true,
        skin: None,
        shapes: Default::default(),
        materials: Default::default(),
        whole: None,
        one: true,
    };
    scene.nodes.insert(o.id.clone(), Arc::new(node.clone()));
    attach(scene, &o.id, None);
    ch.create(&o.id);
    for c in &order {
        let (id, mesh, mat) = (own(c, ""), own(c, "_mesh"), own(c, "_mat"));
        let solid = meshes.remove(c).expect("made above");
        scene.meshes.insert(mesh.clone(), MeshAsset::new(solid));
        ch.create_quietly(&mesh);
        let [r, g, b] = c.map(linear);
        let look = Material {
            base_color: [r, g, b, 1.0],
            roughness: 0.4,
            ..Material::default()
        };
        scene.materials.insert(mat.clone(), Arc::new(look));
        ch.create_quietly(&mat);
        let part = Node {
            parent: Some(o.id.clone()),
            local: Trs::default(),
            one: false,
            mesh: Some(mesh),
            material: Some(mat),
            ..node.clone()
        };
        scene.nodes.insert(id.clone(), Arc::new(part));
        attach(scene, &id, Some(&o.id));
        ch.create_quietly(&id);
    }
    let names: Vec<String> = order
        .iter()
        .map(|c| format!("`{}`", own(c, "_mat")))
        .collect();
    ch.notes.push(format!(
        "{}: {:.4} m wide, {:.4} high; materials {}",
        o.id,
        size.x * scale,
        size.y * scale,
        names.join(", ")
    ));
    if lost > 0 {
        drawing.warnings.push(format!(
            "{lost} small parts that touch others were left out"
        ));
    }
    let say = |w: String| format!("model.svg '{}': {w}", o.id);
    ch.warnings.extend(drawing.warnings.into_iter().map(say));
    Ok(())
}
