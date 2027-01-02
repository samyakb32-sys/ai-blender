//! One moment of a scene as plain shapes: STL and 3MF for 3D printers, OBJ and PLY for
//! everything else that knows no scenes.

use crate::Files;
use engine3d_geometry::csg::{self, BoolOp};
use engine3d_geometry::{brep, modify, Face, Mesh};
use engine3d_protocol::{DrawingOptions, ErrorCode, ErrorInfo, Printer, ShapeReport, SurfaceCount};
use engine3d_scene::model::Material;
use engine3d_scene::{Pose, Scene};
use glam::DVec3;
use std::collections::BTreeSet;
use std::fmt::Write;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Stl,
    ThreeMf,
    Obj,
    Ply,
    Step,
    /// A measured drawing, as SVG.
    Drawing,
    /// The same as DXF.
    Dxf,
}

#[derive(Debug, Clone, Default)]
pub struct Options {
    pub frame: Option<f64>,
    pub nodes: Option<Vec<String>>,
    pub size_mm: Option<f64>,
    pub solid: bool,
    pub detail: Option<u32>,
    pub drawing: DrawingOptions,
    pub printer: Option<Printer>,
}

struct Part {
    name: String,
    mesh: Mesh,
    /// Corners of the triangles, by point.
    triangles: Vec<[u32; 3]>,
    /// The face each is of.
    faces: Vec<u32>,
    /// Its materials, and the faces each is on.
    looks: Vec<(Option<String>, Vec<usize>)>,
}

impl Part {
    /// Which of its materials each face has.
    fn look_of_faces(&self) -> Vec<usize> {
        let mut out = vec![0; self.mesh.faces.len()];
        for (k, (_, faces)) in self.looks.iter().enumerate().skip(1) {
            faces.iter().for_each(|f| out[*f] = k);
        }
        out
    }

    /// One part for each material: where points have the colours.
    fn apart(self) -> Vec<Part> {
        if self.looks.len() < 2 {
            return vec![self];
        }
        let look = self.look_of_faces();
        let one = |(k, (material, _)): (usize, &(Option<String>, Vec<usize>))| {
            let mut number = vec![u32::MAX; self.mesh.positions.len()];
            let mut kept: Vec<usize> = Vec::new();
            let own = (self.triangles.iter().zip(&self.faces)).filter(|t| look[*t.1 as usize] == k);
            let own = own.map(|(t, _)| {
                t.map(|i| {
                    let n = &mut number[i as usize];
                    if *n == u32::MAX {
                        *n = kept.len() as u32;
                        kept.push(i as usize);
                    }
                    *n
                })
            });
            let triangles: Vec<[u32; 3]> = own.collect();
            let colors = &self.mesh.colors;
            Part {
                name: self.name.clone(),
                faces: vec![0; triangles.len()],
                triangles,
                looks: vec![(material.clone(), Vec::new())],
                mesh: Mesh {
                    positions: kept.iter().map(|i| self.mesh.positions[*i]).collect(),
                    faces: Vec::new(),
                    colors: kept
                        .iter()
                        .filter_map(|i| colors.get(*i).copied())
                        .collect(),
                    smooth_deg: self.mesh.smooth_deg,
                },
            }
        };
        self.looks.iter().enumerate().map(one).collect()
    }
}

fn bad(field: &str, m: String) -> ErrorInfo {
    ErrorInfo::new(ErrorCode::InvalidValue, m).with_path(format!("/{field}"))
}

/// Writes one moment. `stem` names the files beside it.
pub fn export(
    scene: &Scene,
    kind: Kind,
    o: &Options,
    stem: &str,
) -> Result<(Files, ShapeReport), ErrorInfo> {
    if let Some(s) = o.size_mm.filter(|s| !(0.1..=1e6).contains(s)) {
        return Err(bad("size_mm", format!("must be 0.1 to 1000000, got {s}")));
    }
    if o.detail.is_some() && !o.solid {
        return Err(bad("detail", "goes with solid: true".into()));
    }
    let detail = o.detail.unwrap_or(200);
    if !(16..=500).contains(&detail) {
        return Err(bad("detail", format!("must be 16 to 500, got {detail}")));
    }
    if let Some(f) = o.frame.filter(|f| !f.is_finite() || f.abs() > 1e7) {
        return Err(bad("frame", format!("{f} is no frame")));
    }
    let mut parts = gather(scene, o)?;
    if parts.is_empty() {
        let e = ErrorInfo::new(ErrorCode::InvalidValue, "there is no visible mesh to write");
        return Err(match &o.nodes {
            Some(_) => e.with_path("/nodes"),
            None => e,
        });
    }
    let mut warnings = Vec::new();
    if o.solid {
        let mut all = Mesh {
            positions: Vec::new(),
            faces: Vec::new(),
            colors: Vec::new(),
            smooth_deg: None,
        };
        for p in &parts {
            let first = all.positions.len() as u32;
            all.positions.extend(&p.mesh.positions);
            all.faces.extend(p.triangles.iter().map(|t| Face {
                indices: t.map(|i| i + first).to_vec(),
                uvs: Vec::new(),
                tag: None,
            }));
        }
        let one = match o.detail {
            None => joined(&parts),
            Some(_) => None,
        };
        let one = one.or_else(|| modify::envelope(&all, detail));
        let one = one.ok_or_else(|| bad("solid", "there is nothing to join".into()))?;
        let name = match parts.as_slice() {
            [p] => p.name.clone(),
            _ => stem.to_owned(),
        };
        let first = parts[0].looks[0].0.clone();
        let mut all = parts.iter().flat_map(|p| &p.looks);
        let same = all.all(|l| l.0 == first);
        parts = vec![part(name, one, vec![(first.filter(|_| same), Vec::new())])];
        if kind != Kind::Stl && !same {
            warnings.push("one body has one colour: those of its parts are left out".into());
        }
    }

    let (mut lo, mut hi) = (DVec3::MAX, DVec3::MIN);
    for p in parts.iter().flat_map(|p| &p.mesh.positions) {
        let p = DVec3::from_array(*p);
        (lo, hi) = (lo.min(p), hi.max(p));
    }
    let longest = (hi - lo).max_element();
    if !longest.is_finite() || longest <= 0.0 {
        return Err(bad("nodes", "what there is has no size".into()));
    }
    // Millimetres for one metre of the scene.
    let mm = o.size_mm.map_or(1000.0, |s| s / longest);
    let printer = matches!(kind, Kind::Stl | Kind::ThreeMf);
    if printer && o.size_mm.is_none() && longest > 0.5 {
        warnings.push(format!(
            "{:.0} mm long, as in the scene; size_mm makes it fit a printer",
            longest * 1000.0
        ));
    }
    let open: Vec<bool> = parts
        .iter()
        .map(|p| {
            modify::weld(&p.mesh, longest * 1e-7)
                .topology()
                .boundary_edges
                > 0
        })
        .collect();
    if printer && open.contains(&true) {
        let names: Vec<&str> = parts
            .iter()
            .zip(&open)
            .filter(|(_, o)| **o)
            .map(|(p, _)| p.name.as_str())
            .collect();
        let more = names.len().saturating_sub(8);
        warnings.push(format!(
            "not closed, so a slicer may leave holes: {}{}; solid:true makes one closed body",
            names[..names.len() - more].join(", "),
            if more > 0 {
                format!(" and {more} more")
            } else {
                String::new()
            }
        ));
    }
    let closed = !open.contains(&true);
    let volume = |p: &Part| -> f64 {
        let at = |i: u32| DVec3::from_array(p.mesh.positions[i as usize]) - lo;
        let of = |t: &[u32; 3]| at(t[0]).dot(at(t[1]).cross(at(t[2]))) / 6.0;
        p.triangles.iter().map(of).sum()
    };
    let long = (hi - lo) * mm;
    let exact = matches!(kind, Kind::Step | Kind::Drawing | Kind::Dxf);
    let mut report = ShapeReport {
        size_mm: match printer || exact {
            true => [long.x, long.z, long.y],
            false => long.to_array(),
        }
        .map(|v| (v * 100.0).round() / 100.0),
        triangles: parts.iter().map(|p| p.triangles.len()).sum(),
        closed,
        volume_cm3: closed.then(|| {
            let v: f64 = parts.iter().map(volume).sum();
            let v = v * mm.powi(3) / 1000.0;
            (v * 1000.0).round() / 1000.0
        }),
        surfaces: None,
        holes: Vec::new(),
        scale: None,
        print: None,
    };

    // Printers: Z up, on the plate, in its middle. Others keep the place, in metres.
    let mid = (lo + hi) / 2.0;
    for p in parts.iter_mut().flat_map(|p| &mut p.mesh.positions) {
        let q = DVec3::from_array(*p);
        *p = if printer {
            let q = (q - DVec3::new(mid.x, lo.y, mid.z)) * mm;
            [q.x, -q.z, q.y]
        } else if exact {
            let q = q * mm;
            [q.x, -q.z, q.y]
        } else {
            (q * (mm / 1000.0)).to_array()
        };
    }
    if let (Some(printer), true) = (&o.printer, printer) {
        let bodies: Vec<crate::print::Body> = (parts.iter())
            .map(|p| crate::print::Body {
                name: &p.name,
                points: &p.mesh.positions,
                triangles: &p.triangles,
            })
            .collect();
        let back = |p: DVec3| {
            let q = DVec3::new(p.x, p.z, -p.y) / mm + DVec3::new(mid.x, lo.y, mid.z);
            q.to_array().map(|v| (v * 1e5).round() / 1e5 + 0.0)
        };
        let (turn, told) = crate::print::check(&bodies, printer, back)?;
        if let Some(turn) = turn {
            let to = |p: &[f64; 3]| turn * DVec3::from_array(*p);
            let all = parts.iter().flat_map(|p| &p.mesh.positions);
            let off = crate::print::middle(all.map(to));
            for p in parts.iter_mut().flat_map(|p| &mut p.mesh.positions) {
                *p = (to(p) - off).to_array();
            }
        }
        report.print = Some(told);
    }
    let mut files = match kind {
        Kind::Stl => stl(&parts),
        Kind::ThreeMf => three_mf(scene, &parts),
        Kind::Obj => obj(scene, &parts, stem),
        Kind::Step => bodies(scene, &parts, &mut report, &mut warnings, mm)
            .map(|b| files(crate::step::write(&b, stem))),
        Kind::Drawing | Kind::Dxf => {
            let b = bodies(scene, &parts, &mut report, &mut warnings, mm)?;
            let sheet = crate::drawing::sheet(&b, &o.drawing, stem);
            report.scale = Some(sheet.scale_text.clone());
            let text = match kind {
                Kind::Dxf => sheet.dxf(),
                _ => sheet.svg(),
            };
            Ok(files(text.into_bytes()))
        }
        Kind::Ply => {
            let apart: Vec<Part> = parts.into_iter().flat_map(Part::apart).collect();
            ply(scene, &apart)
        }
    }?;
    warnings.append(&mut files.warnings);
    files.warnings = warnings;
    Ok((files, report))
}

/// Closed parts as one, exact to the last corner; none if one is open.
fn joined(parts: &[Part]) -> Option<Mesh> {
    let closed = |p: &Part| {
        let (lo, hi) = (p.mesh.positions.iter()).fold((DVec3::MAX, DVec3::MIN), |(a, b), p| {
            let p = DVec3::from_array(*p);
            (a.min(p), b.max(p))
        });
        let m = modify::weld(&p.mesh, (hi - lo).max_element() * 1e-7);
        m.topology().closed_manifold.then_some(m)
    };
    let all: Vec<Mesh> = parts.iter().map(closed).collect::<Option<_>>()?;
    let tris: Vec<csg::Tris> = all.iter().map(csg::to_tris).collect();
    // One piece without another inside or through it stays as it is.
    if let ([mesh], true) = (all.as_slice(), pieces(&tris[0]) == 1) {
        return Some(mesh.clone());
    }
    let (first, rest) = tris.split_first()?;
    let out = csg::default_kernel()?
        .run(BoolOp::Union, first, rest)
        .ok()?;
    if out.triangles.is_empty() {
        return None;
    }
    let mesh = Mesh {
        positions: out.positions,
        faces: (out.triangles.iter())
            .map(|t| Face {
                indices: t.to_vec(),
                uvs: Vec::new(),
                tag: None,
            })
            .collect(),
        colors: Vec::new(),
        smooth_deg: None,
    };
    mesh.topology().closed_manifold.then_some(mesh)
}

/// How many separate surfaces there are.
fn pieces(t: &csg::Tris) -> usize {
    let mut up: Vec<u32> = (0..t.positions.len() as u32).collect();
    fn root(up: &mut [u32], mut i: u32) -> u32 {
        while up[i as usize] != i {
            up[i as usize] = up[up[i as usize] as usize];
            i = up[i as usize];
        }
        i
    }
    for [a, b, c] in &t.triangles {
        for (a, b) in [(*a, *b), (*b, *c)] {
            let (a, b) = (root(&mut up, a), root(&mut up, b));
            up[a as usize] = b;
        }
    }
    let used: BTreeSet<u32> = t.triangles.iter().flatten().copied().collect();
    let roots: BTreeSet<u32> = used.into_iter().map(|i| root(&mut up, i)).collect();
    roots.len()
}

fn part(name: String, mesh: Mesh, looks: Vec<(Option<String>, Vec<usize>)>) -> Part {
    let d = mesh.to_draw_mesh();
    let at = |i: &u32| d.source_vertex[*i as usize];
    Part {
        triangles: d
            .indices
            .chunks_exact(3)
            .map(|t| [at(&t[0]), at(&t[1]), at(&t[2])])
            .collect(),
        name,
        mesh,
        faces: d.triangle_face,
        looks,
    }
}

/// Every visible mesh in the world as at that moment.
fn gather(scene: &Scene, o: &Options) -> Result<Vec<Part>, ErrorInfo> {
    let wanted = match &o.nodes {
        None => None,
        Some(ids) => {
            for (k, id) in ids.iter().enumerate() {
                if !scene.nodes.contains_key(id) {
                    let m = format!("no node named '{id}'");
                    return Err(
                        ErrorInfo::new(ErrorCode::UnknownNode, m).with_path(format!("/nodes/{k}"))
                    );
                }
            }
            Some(ids.iter().map(String::as_str).collect::<BTreeSet<_>>())
        }
    };
    let posed = scene.posed(o.frame);
    let pose = Pose::evaluate(&posed, o.frame);
    let mut out = Vec::new();
    for (id, node) in &posed.nodes {
        let Some(asset) = node.mesh.as_ref().and_then(|m| posed.meshes.get(m)) else {
            continue;
        };
        if let Some(w) = &wanted {
            let mut up = Some(id.as_str());
            while up.is_some_and(|u| !w.contains(u)) {
                up = up.and_then(|u| posed.nodes.get(u)?.parent.as_deref());
            }
            if up.is_none() {
                continue;
            }
        }
        let Some(world) = pose.world.get(id) else {
            continue;
        };
        if !posed.effectively_visible(id) || asset.mesh.faces.is_empty() {
            continue;
        }
        let mut mesh = Mesh::clone(&asset.mesh);
        match pose.skinned_positions(&posed, id) {
            Some(points) => {
                mesh.positions = points.iter().map(DVec3::to_array).collect();
            }
            None => {
                for p in &mut mesh.positions {
                    *p = world.transform_point3(DVec3::from_array(*p)).to_array();
                }
                if world.determinant() < 0.0 {
                    for f in &mut mesh.faces {
                        f.indices.reverse();
                        f.uvs.reverse();
                    }
                }
            }
        }
        let looks = posed.material_parts(id).into_iter();
        let looks = looks.map(|(m, f)| (m.map(str::to_owned), f)).collect();
        out.push(part(id.clone(), mesh, looks));
    }
    Ok(out)
}

fn files(bytes: Vec<u8>) -> Files {
    Files {
        bytes,
        beside: Vec::new(),
        warnings: Vec::new(),
    }
}

fn stl(parts: &[Part]) -> Result<Files, ErrorInfo> {
    let mut out = vec![b' '; 80];
    let head = b"engine3d, millimetres, Z up";
    out[..head.len()].copy_from_slice(head);
    out.extend([0; 4]);
    let mut n = 0u32;
    for p in parts {
        for t in &p.triangles {
            let [a, b, c] = t.map(|i| DVec3::from_array(p.mesh.positions[i as usize]));
            let up = (b - a).cross(c - a);
            if up.length_squared() == 0.0 {
                continue;
            }
            for v in [up.normalize(), a, b, c] {
                for x in v.to_array() {
                    out.extend((x as f32).to_le_bytes());
                }
            }
            out.extend([0, 0]);
            n += 1;
        }
    }
    out[80..84].copy_from_slice(&n.to_le_bytes());
    Ok(files(out))
}

/// Solids with true surfaces. Meshes of more flat pieces than this are no engineer's parts.
const MOST_FACES: usize = 150_000;

fn bodies(
    scene: &Scene,
    parts: &[Part],
    report: &mut ShapeReport,
    warnings: &mut Vec<String>,
    mm: f64,
) -> Result<Vec<crate::step::Body>, ErrorInfo> {
    let mut found = SurfaceCount::default();
    let mut bodies = Vec::new();
    for p in parts {
        let look = p.look_of_faces();
        let label = |f: usize| look.get(f).map_or(0, |l| *l as u32);
        let Some(b) = brep::of(&p.mesh, label) else {
            let m = format!("'{}' has edges where more than two faces meet", p.name);
            return Err(bad("nodes", m).with_hint(
                "solid: true makes one closed body of everything; or leave that node out",
            ));
        };
        for f in &b.faces {
            use brep::Surface as S;
            *match f.surface {
                S::Plane { .. } => &mut found.flat,
                S::Cylinder { .. } => &mut found.cylinders,
                S::Cone { .. } => &mut found.cones,
                S::Sphere { .. } => &mut found.balls,
                S::Torus { .. } => &mut found.rings,
            } += 1;
        }
        let shade = |k| {
            let c = colors(scene, p, k).first().copied().unwrap_or([204; 3]);
            c.map(|v| f64::from(v) / 255.0)
        };
        bodies.push(crate::step::Body {
            name: p.name.clone(),
            colors: (0..p.looks.len()).map(shade).collect(),
            brep: b,
        });
    }
    let open: Vec<&str> = (bodies.iter())
        .filter(|b| b.brep.shells.iter().any(|s| !s.closed))
        .map(|b| b.name.as_str())
        .take(8)
        .collect();
    if !open.is_empty() {
        warnings.push(format!(
            "not closed, so only sheets there, not solids: {}; solid: true makes one closed body",
            open.join(", ")
        ));
    }
    let all = found.flat + found.cylinders + found.cones + found.balls + found.rings;
    if all > MOST_FACES {
        let m = format!("{all} faces are too many for this format (at most {MOST_FACES})");
        return Err(bad("nodes", m)
            .with_hint("it is for parts with flat and round faces; use stl, 3mf or obj here"));
    }
    if all > 5000 {
        warnings.push(format!(
            "{all} faces: other programs take long over them; this format is best for parts with flat and round faces"
        ));
    }
    report.surfaces = Some(found);
    report.holes = crate::drawing::holes(&bodies, mm);
    Ok(bodies)
}

fn material<'a>(scene: &'a Scene, p: &Part, look: usize) -> Option<&'a Material> {
    let id = p.looks[look].0.as_ref()?;
    scene.materials.get(id).map(|m| &**m)
}

/// A linear colour as bytes that screens show.
fn shown(c: [f64; 3]) -> [u8; 3] {
    c.map(|v| {
        let v = v.clamp(0.0, 1.0);
        let v = if v <= 0.003_130_8 {
            v * 12.92
        } else {
            1.055 * v.powf(1.0 / 2.4) - 0.055
        };
        (v * 255.0).round() as u8
    })
}

/// Colour of each point: that of one of its materials times that of the mesh.
fn colors(scene: &Scene, p: &Part, look: usize) -> Vec<[u8; 3]> {
    let plain = Material::default();
    let base = material(scene, p, look).unwrap_or(&plain).base_color;
    let of = |i: usize| {
        let own = p.mesh.colors.get(i).map_or([1.0; 3], |c| c.map(f64::from));
        shown([0, 1, 2].map(|k| base[k] * own[k]))
    };
    (0..p.mesh.positions.len()).map(of).collect()
}

pub(crate) fn xml(s: &str) -> String {
    let clean = s.chars().filter(|c| !c.is_control());
    let mut out = String::new();
    for c in clean {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            c => out.push(c),
        }
    }
    out
}

fn three_mf(scene: &Scene, parts: &[Part]) -> Result<Files, ErrorInfo> {
    let mut s = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<model unit=\"millimeter\" xml:lang=\"en-US\" xmlns=\"http://schemas.microsoft.com/3dmanufacturing/core/2015/02\">\n<metadata name=\"Application\">engine3d</metadata>\n<resources>\n",
    );
    // One colour for each triangle: of its first corner.
    let of = |p: &Part| (0..p.looks.len()).map(|l| colors(scene, p, l)).collect();
    let shades: Vec<Vec<Vec<[u8; 3]>>> = parts.iter().map(of).collect();
    let looks: Vec<Vec<usize>> = parts.iter().map(Part::look_of_faces).collect();
    let mut all: BTreeSet<[u8; 3]> = BTreeSet::new();
    // Slicers offer a filament for each: keep them few.
    let coarse = |c: [u8; 3]| c.map(|v| (f64::from(v) / 51.0).round() as u8 * 51);
    let plain = |k: usize| parts[k].mesh.colors.is_empty();
    let shade = |k: usize, t: usize| {
        let look = looks[k][parts[k].faces[t] as usize];
        let c = shades[k][look][parts[k].triangles[t][0] as usize];
        if plain(k) {
            c
        } else {
            coarse(c)
        }
    };
    for (k, p) in parts.iter().enumerate() {
        all.extend((0..p.triangles.len()).map(|t| shade(k, t)));
    }
    let all: Vec<[u8; 3]> = all.into_iter().collect();
    s.push_str("<basematerials id=\"1\">\n");
    for [r, g, b] in &all {
        let _ = writeln!(
            s,
            "<base name=\"#{r:02X}{g:02X}{b:02X}\" displaycolor=\"#{r:02X}{g:02X}{b:02X}\"/>"
        );
    }
    s.push_str("</basematerials>\n");
    for (k, p) in parts.iter().enumerate() {
        let _ = writeln!(
            s,
            "<object id=\"{}\" type=\"model\" name=\"{}\" pid=\"1\" pindex=\"0\"><mesh><vertices>",
            k + 2,
            xml(&p.name)
        );
        for [x, y, z] in &p.mesh.positions {
            let _ = writeln!(s, "<vertex x=\"{x:.5}\" y=\"{y:.5}\" z=\"{z:.5}\"/>");
        }
        s.push_str("</vertices><triangles>\n");
        for (n, [a, b, c]) in p.triangles.iter().enumerate() {
            if a == b || b == c || a == c {
                continue;
            }
            let i = all.binary_search(&shade(k, n)).unwrap_or(0);
            let _ = writeln!(
                s,
                "<triangle v1=\"{a}\" v2=\"{b}\" v3=\"{c}\" pid=\"1\" p1=\"{i}\"/>"
            );
        }
        s.push_str("</triangles></mesh></object>\n");
    }
    s.push_str("</resources>\n<build>\n");
    for k in 0..parts.len() {
        let _ = writeln!(s, "<item objectid=\"{}\"/>", k + 2);
    }
    s.push_str("</build>\n</model>\n");
    let types = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"model\" ContentType=\"application/vnd.ms-package.3dmanufacturing-3dmodel+xml\"/></Types>\n";
    let rels = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Target=\"/3D/3dmodel.model\" Id=\"rel0\" Type=\"http://schemas.microsoft.com/3dmanufacturing/2013/01/3dmodel\"/></Relationships>\n";
    let bytes = crate::usd::zip(&[
        ("[Content_Types].xml".into(), types.into()),
        ("_rels/.rels".into(), rels.into()),
        ("3D/3dmodel.model".into(), s.into_bytes()),
    ])?;
    Ok(files(bytes))
}

/// A name that OBJ readers take as one word.
fn word(s: &str) -> String {
    let of = |c: char| {
        if c.is_whitespace() || c.is_control() || c == '#' {
            '_'
        } else {
            c
        }
    };
    s.chars().map(of).collect()
}

fn obj(scene: &Scene, parts: &[Part], stem: &str) -> Result<Files, ErrorInfo> {
    let stem = word(stem);
    let mut s = format!("# engine3d, metres, Y up\nmtllib {stem}.mtl\n");
    let (mut v, mut vt, mut vn) = (1usize, 1usize, 1usize);
    let mut used: BTreeSet<Option<&String>> = BTreeSet::new();
    for p in parts {
        used.extend(p.looks.iter().map(|l| l.0.as_ref()));
        let _ = writeln!(s, "o {}", word(&p.name));
        for (i, [x, y, z]) in p.mesh.positions.iter().enumerate() {
            let _ = write!(s, "v {x:.6} {y:.6} {z:.6}");
            if let Some(c) = p.mesh.colors.get(i) {
                let [r, g, b] = shown(c.map(f64::from)).map(|v| f64::from(v) / 255.0);
                let _ = write!(s, " {r:.4} {g:.4} {b:.4}");
            }
            s.push('\n');
        }
        let look = p.look_of_faces();
        for (f, k) in p.mesh.faces.iter().zip(&look) {
            let of = p
                .looks
                .get(*k)
                .and_then(|l| scene.materials.get(l.0.as_ref()?));
            let place = of.map(|m| m.place).filter(|p| !p.is_plain());
            for uv in &f.uvs {
                let uv = uv.map(f64::from);
                let [a, b] = place.map_or(uv, |p| p.at(uv));
                // Pictures begin at the bottom there, at the top here.
                let _ = writeln!(s, "vt {a:.6} {:.6}", 1.0 - b);
            }
        }
        let normals = crate::gather::normals(&p.mesh);
        for [x, y, z] in &normals {
            let _ = writeln!(s, "vn {x:.4} {y:.4} {z:.4}");
        }
        // Where the normals and pictures of each face begin.
        let mut begins = Vec::with_capacity(p.mesh.faces.len());
        for f in &p.mesh.faces {
            begins.push((vn, vt));
            if f.indices.len() >= 3 {
                vn += f.indices.len();
            }
            vt += f.uvs.len();
        }
        let mut order: Vec<usize> = (0..look.len())
            .filter(|i| p.mesh.faces[*i].indices.len() >= 3)
            .collect();
        order.sort_by_key(|i| look[*i]);
        let mut last = None;
        for i in order {
            if last.replace(look[i]) != Some(look[i]) {
                let id = p.looks[look[i]].0.as_ref();
                let _ = writeln!(s, "usemtl {}\ns 1", name_of(id));
            }
            let (f, (vn, vt)) = (&p.mesh.faces[i], begins[i]);
            let k = f.indices.len();
            s.push('f');
            for (c, i) in f.indices.iter().enumerate() {
                let i = v + *i as usize;
                let n = vn + c;
                let _ = if f.uvs.len() == k {
                    write!(s, " {i}/{}/{n}", vt + c)
                } else {
                    write!(s, " {i}//{n}")
                };
            }
            s.push('\n');
        }
        v += p.mesh.positions.len();
    }
    let mut out = files(s.into_bytes());
    let plain = Material::default();
    let mut stored = std::collections::BTreeMap::new();
    let mut m = String::from("# engine3d\n");
    for id in used {
        let of = id.and_then(|i| scene.materials.get(i));
        let of = of.map_or(&plain, |m| &**m);
        let [r, g, b, a] = of.base_color;
        let [er, eg, eb] = of.emissive;
        let clear = (a * (1.0 - of.transmission)).max(0.05);
        let shine = 1000.0 * (1.0 - of.roughness).powi(2);
        let _ = write!(
            m,
            "\nnewmtl {}\nKd {r:.4} {g:.4} {b:.4}\nKs 0.5 0.5 0.5\nKe {er:.4} {eg:.4} {eb:.4}\nNs {shine:.1}\nNi {:.3}\nd {clear:.3}\nillum {}\nPr {:.3}\nPm {:.3}\nPc {:.3}\nPcr {:.3}\n",
            name_of(id),
            of.ior,
            // 4: glass, 2: anything else that shines.
            if of.transmission > 0.0 { 4 } else { 2 },
            of.roughness,
            of.metallic,
            of.finish.coat,
            of.finish.coat_roughness
        );
        let holes = of.alpha_cutoff.is_some() || of.alpha_blend;
        for (slot, key) in [
            ("base_color", "map_Kd"),
            ("base_color", "map_d"),
            ("normal", "map_Bump -bm 1"),
            ("emissive", "map_Ke"),
        ] {
            if key == "map_d" && !holes {
                continue;
            }
            let picture = of.textures.get(slot);
            let Some((t, asset)) = picture.and_then(|t| Some((t, scene.textures.get(t)?))) else {
                continue;
            };
            let end = if asset.mime.contains("png") {
                "png"
            } else {
                "jpg"
            };
            let own = || format!("{stem}_{}.{end}", word(t).replace(['/', '\\', ':'], "_"));
            let file = stored.entry(asset.hash.clone()).or_insert_with(own).clone();
            let _ = writeln!(m, "{key} {file}");
            if !out.beside.iter().any(|b| b.0 == file) {
                out.beside.push((file, asset.bytes.to_vec()));
            }
        }
    }
    out.beside
        .insert(0, (format!("{stem}.mtl"), m.into_bytes()));
    Ok(out)
}

fn name_of(id: Option<&String>) -> String {
    id.map_or_else(|| "plain".into(), |i| word(i))
}

fn ply(scene: &Scene, parts: &[Part]) -> Result<Files, ErrorInfo> {
    let points: usize = parts.iter().map(|p| p.mesh.positions.len()).sum();
    let faces: usize = parts.iter().map(|p| p.triangles.len()).sum();
    let mut out = format!(
        "ply\nformat binary_little_endian 1.0\ncomment engine3d, metres, Y up\nelement vertex {points}\nproperty float x\nproperty float y\nproperty float z\nproperty uchar red\nproperty uchar green\nproperty uchar blue\nelement face {faces}\nproperty list uchar int vertex_indices\nend_header\n"
    )
    .into_bytes();
    let mut pictures = BTreeSet::new();
    for p in parts {
        for (at, c) in p.mesh.positions.iter().zip(colors(scene, p, 0)) {
            at.iter()
                .for_each(|x| out.extend((*x as f32).to_le_bytes()));
            out.extend(c);
        }
        if material(scene, p, 0).is_some_and(|m| m.textures.contains_key("base_color")) {
            pictures.insert(p.name.as_str());
        }
    }
    let mut first = 0u32;
    for p in parts {
        for t in &p.triangles {
            out.push(3);
            t.iter().for_each(|i| out.extend((i + first).to_le_bytes()));
        }
        first += p.mesh.positions.len() as u32;
    }
    let mut out = files(out);
    if !pictures.is_empty() {
        let names: Vec<&str> = pictures.into_iter().take(8).collect();
        out.warnings.push(format!(
            "PLY keeps no pictures (obj does): {}",
            names.join(", ")
        ));
    }
    Ok(out)
}
