//! STEP (ISO 10303-21, schema AP214): solids for engineers' programs, in millimetres, Z up.
//! Faces are true planes, cylinders, cones, balls and rings where the mesh shows them.

use engine3d_geometry::brep::{Brep, Curve, Surface};
use glam::DVec3;
use std::collections::BTreeMap;
use std::fmt::Write;

/// One thing of the scene.
pub struct Body {
    pub name: String,
    pub brep: Brep,
    /// What shows for each label of its faces, 0..1 as screens have it.
    pub colors: Vec<[f64; 3]>,
}

struct Out {
    s: String,
    n: usize,
    /// Directions and points that were written, to use them again.
    known: BTreeMap<String, usize>,
}

impl Out {
    fn add(&mut self, what: &str) -> usize {
        self.n += 1;
        let _ = writeln!(self.s, "#{}={what};", self.n);
        self.n
    }
    fn once(&mut self, what: String) -> usize {
        if let Some(n) = self.known.get(&what) {
            return *n;
        }
        let n = self.add(&what);
        self.known.insert(what, n);
        n
    }
    fn point(&mut self, p: DVec3) -> usize {
        self.once(format!("CARTESIAN_POINT('',{})", three(p)))
    }
    fn way(&mut self, d: DVec3) -> usize {
        self.once(format!("DIRECTION('',{})", three(d)))
    }
    /// A place with its own up and side.
    fn place(&mut self, at: DVec3, up: DVec3, side: DVec3) -> usize {
        let (p, u, s) = (self.point(at), self.way(up), self.way(side));
        self.once(format!("AXIS2_PLACEMENT_3D('',#{p},#{u},#{s})"))
    }
}

/// A number as STEP wants it: with a point, and not as minus nothing.
fn num(v: f64) -> String {
    let v = if v.abs() < 5e-11 { 0.0 } else { v };
    let s = format!("{v:.10}");
    let s = s.trim_end_matches('0');
    s.to_owned()
}

fn three(p: DVec3) -> String {
    format!("({},{},{})", num(p.x), num(p.y), num(p.z))
}

/// Text in STEP: quotes doubled, what is not ASCII by its code.
fn text(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        match c {
            '\'' => out.push_str("''"),
            '\\' => out.push_str("\\\\"),
            ' '..='~' => out.push(c),
            c => {
                let _ = match u32::from(c) {
                    n if n < 0x1_0000 => write!(out, "\\X2\\{n:04X}\\X0\\"),
                    n => write!(out, "\\X4\\{n:08X}\\X0\\"),
                };
            }
        }
    }
    out
}

fn list(ids: &[usize]) -> String {
    let all: Vec<String> = ids.iter().map(|i| format!("#{i}")).collect();
    format!("({})", all.join(","))
}

fn surface(o: &mut Out, s: &Surface, near: DVec3) -> usize {
    let side = |axis: DVec3| {
        // Towards a corner of the face: no seam ever needs to be guessed at far away.
        axis.any_orthonormal_vector()
    };
    let _ = near;
    match *s {
        Surface::Plane { at, n } => {
            let p = o.place(at, n, side(n));
            o.add(&format!("PLANE('',#{p})"))
        }
        Surface::Cylinder { at, axis, r } => {
            let p = o.place(at, axis, side(axis));
            o.add(&format!("CYLINDRICAL_SURFACE('',#{p},{})", num(r)))
        }
        Surface::Cone { tip, axis, half } => {
            // Placed where the face is: some programs want a radius there.
            let h = (near - tip).dot(axis).max(0.0);
            let p = o.place(tip + axis * h, axis, side(axis));
            o.add(&format!(
                "CONICAL_SURFACE('',#{p},{},{})",
                num(h * half.tan()),
                num(half)
            ))
        }
        Surface::Sphere { at, axis, r } => {
            let p = o.place(at, axis, side(axis));
            o.add(&format!("SPHERICAL_SURFACE('',#{p},{})", num(r)))
        }
        Surface::Torus { at, axis, big, r } => {
            let p = o.place(at, axis, side(axis));
            o.add(&format!(
                "TOROIDAL_SURFACE('',#{p},{},{})",
                num(big),
                num(r)
            ))
        }
    }
}

fn curve(o: &mut Out, c: &Curve, from: DVec3, to: DVec3) -> usize {
    match c {
        Curve::Line => {
            let d = to - from;
            let (p, way) = (o.point(from), o.way(d.normalize_or(DVec3::X)));
            let v = o.add(&format!("VECTOR('',#{way},1.)"));
            o.add(&format!("LINE('',#{p},#{v})"))
        }
        Curve::Circle { at, axis, r } => {
            let side = (from - *at).reject_from(*axis).normalize_or(DVec3::X);
            let p = o.place(*at, *axis, side);
            o.add(&format!("CIRCLE('',#{p},{})", num(*r)))
        }
        Curve::Ellipse { at, long, short } => {
            let up = long.cross(*short).normalize_or(DVec3::Z);
            let p = o.place(*at, up, long.normalize_or(DVec3::X));
            o.add(&format!(
                "ELLIPSE('',#{p},{},{})",
                num(long.length()),
                num(short.length())
            ))
        }
        Curve::Spline { points } => {
            let n = points.len();
            let mut ids = vec![o.point(points[0].0)];
            let mut knots = vec![0.0];
            for w in points.windows(2) {
                let long = (w[1].0 - w[0].0).length();
                ids.push(o.point(w[0].0 + w[0].1 * (long / 3.0)));
                ids.push(o.point(w[1].0 - w[1].1 * (long / 3.0)));
                knots.push(knots[knots.len() - 1] + long);
            }
            ids.push(o.point(points[n - 1].0));
            let times: Vec<&str> = (0..n)
                .map(|k| if k == 0 || k == n - 1 { "4" } else { "2" })
                .collect();
            let knots: Vec<String> = knots.into_iter().map(num).collect();
            o.add(&format!(
                "B_SPLINE_CURVE_WITH_KNOTS('',3,{},.UNSPECIFIED.,.F.,.F.,({}),({}),.UNSPECIFIED.)",
                list(&ids),
                times.join(","),
                knots.join(",")
            ))
        }
    }
}

/// Whether a closed shell lies inside another: it is a hollow there.
fn inside(b: &Brep, small: usize, big: usize) -> bool {
    let ([a, b_], [c, d]) = (b.shells[small].bounds, b.shells[big].bounds);
    a.cmpge(c).all() && b_.cmple(d).all()
}

/// The file. Lengths of the bodies are in millimetres.
pub fn write(bodies: &[Body], name: &str) -> Vec<u8> {
    let mut o = Out {
        s: String::new(),
        n: 0,
        known: BTreeMap::new(),
    };
    let name = text(name);
    let _ = write!(
        o.s,
        "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION(('solids with true surfaces'),'2;1');\nFILE_NAME('{name}','1970-01-01T00:00:00',(''),(''),'engine3d','engine3d','');\nFILE_SCHEMA(('AUTOMOTIVE_DESIGN {{ 1 0 10303 214 1 1 1 1 }}'));\nENDSEC;\nDATA;\n"
    );
    let app = o.add("APPLICATION_CONTEXT('automotive design')");
    o.add(&format!(
        "APPLICATION_PROTOCOL_DEFINITION('international standard','automotive_design',2000,#{app})"
    ));
    let context = o.add(&format!("PRODUCT_CONTEXT('',#{app},'mechanical')"));
    let product = o.add(&format!("PRODUCT('{name}','{name}','',(#{context}))"));
    o.add(&format!(
        "PRODUCT_RELATED_PRODUCT_CATEGORY('part',$,(#{product}))"
    ));
    let made = o.add(&format!("PRODUCT_DEFINITION_FORMATION('','',#{product})"));
    let context = o.add(&format!(
        "PRODUCT_DEFINITION_CONTEXT('part definition',#{app},'design')"
    ));
    let product = o.add(&format!(
        "PRODUCT_DEFINITION('design','',#{made},#{context})"
    ));
    let shape = o.add(&format!("PRODUCT_DEFINITION_SHAPE('','',#{product})"));
    let mm = o.add("(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.))");
    let rad = o.add("(NAMED_UNIT(*)PLANE_ANGLE_UNIT()SI_UNIT($,.RADIAN.))");
    let sr = o.add("(NAMED_UNIT(*)SI_UNIT($,.STERADIAN.)SOLID_ANGLE_UNIT())");
    let off = o.add(&format!(
        "UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(1.E-04),#{mm},'distance_accuracy_value','')"
    ));
    let space = o.add(&format!("(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#{off}))GLOBAL_UNIT_ASSIGNED_CONTEXT((#{mm},#{rad},#{sr}))REPRESENTATION_CONTEXT('','3D'))"));
    let origin = o.place(DVec3::ZERO, DVec3::Z, DVec3::X);

    let (mut solids, mut sheets, mut styles) = (Vec::new(), Vec::new(), Vec::new());
    for body in bodies {
        let b = &body.brep;
        let label = text(&body.name);
        let corners: Vec<usize> = (b.vertices.iter())
            .map(|p| {
                let p = o.point(*p);
                o.add(&format!("VERTEX_POINT('',#{p})"))
            })
            .collect();
        let edges: Vec<usize> = (b.edges.iter())
            .map(|e| {
                let c = curve(&mut o, &e.curve, b.vertices[e.from], b.vertices[e.to]);
                o.add(&format!(
                    "EDGE_CURVE('',#{},#{},#{c},.T.)",
                    corners[e.from], corners[e.to]
                ))
            })
            .collect();
        let mut faces = Vec::new();
        for f in &b.faces {
            // The widest loop is the outer one.
            let wide = |l: &[(usize, bool)]| {
                let (mut lo, mut hi) = (DVec3::MAX, DVec3::MIN);
                for p in l.iter().flat_map(|(e, _)| &b.edges[*e].points) {
                    (lo, hi) = (lo.min(*p), hi.max(*p));
                }
                (hi - lo).length_squared()
            };
            let outer =
                (0..f.loops.len()).max_by(|x, y| wide(&f.loops[*x]).total_cmp(&wide(&f.loops[*y])));
            let mut bounds = Vec::new();
            for (k, l) in f.loops.iter().enumerate() {
                let ring: Vec<usize> = (l.iter())
                    .map(|(e, along)| {
                        let way = if *along { "T" } else { "F" };
                        o.add(&format!("ORIENTED_EDGE('',*,*,#{},.{way}.)", edges[*e]))
                    })
                    .collect();
                let ring = o.add(&format!("EDGE_LOOP('',{})", list(&ring)));
                let kind = match f.surface.is_flat() && outer == Some(k) {
                    true => "FACE_OUTER_BOUND",
                    false => "FACE_BOUND",
                };
                bounds.push(o.add(&format!("{kind}('',#{ring},.T.)")));
            }
            let near = (f.loops.first())
                .and_then(|l| l.first())
                .map_or(DVec3::ZERO, |(e, _)| b.vertices[b.edges[*e].from]);
            let s = surface(&mut o, &f.surface, near);
            let way = if f.hollow { "F" } else { "T" };
            faces.push(o.add(&format!("ADVANCED_FACE('',{},#{s},.{way}.)", list(&bounds))));
        }
        let solid = |k: &usize| b.shells[*k].closed && b.shells[*k].volume > 0.0;
        let all: Vec<usize> = (0..b.shells.len()).collect();
        let bodies: Vec<usize> = all.iter().copied().filter(solid).collect();
        let mut hollows: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        let mut made = Vec::new();
        for k in all.iter().filter(|k| !solid(k)) {
            let s = &b.shells[*k];
            let around = (bodies.iter())
                .filter(|o| s.closed && inside(b, *k, **o))
                .min_by(|x, y| b.shells[**x].volume.total_cmp(&b.shells[**y].volume));
            if let Some(o) = around {
                hollows.entry(*o).or_default().push(*k);
                continue;
            }
            let own: Vec<usize> = s.faces.iter().map(|f| faces[*f]).collect();
            let shell = o.add(&format!("OPEN_SHELL('',{})", list(&own)));
            let sheet = o.add(&format!("SHELL_BASED_SURFACE_MODEL('{label}',(#{shell}))"));
            sheets.push(sheet);
            made.push((sheet, *k));
        }
        for k in bodies {
            let shell = |o: &mut Out, k: usize| {
                let own: Vec<usize> = b.shells[k].faces.iter().map(|f| faces[*f]).collect();
                o.add(&format!("CLOSED_SHELL('',{})", list(&own)))
            };
            let outer = shell(&mut o, k);
            let solid = match hollows.get(&k) {
                None => o.add(&format!("MANIFOLD_SOLID_BREP('{label}',#{outer})")),
                Some(h) => {
                    let holes: Vec<usize> = (h.iter())
                        .map(|k| {
                            let s = shell(&mut o, *k);
                            o.add(&format!("ORIENTED_CLOSED_SHELL('',*,#{s},.T.)"))
                        })
                        .collect();
                    o.add(&format!(
                        "BREP_WITH_VOIDS('{label}',#{outer},{})",
                        list(&holes)
                    ))
                }
            };
            solids.push(solid);
            made.push((solid, k));
        }
        let used = |k: usize| b.shells[k].faces.iter().map(|f| b.faces[*f].label);
        let paint = |o: &mut Out, l: u32| {
            let c = body.colors.get(l as usize).copied().unwrap_or([0.8; 3]);
            let c = o.once(format!(
                "COLOUR_RGB('',{},{},{})",
                num(c[0]),
                num(c[1]),
                num(c[2])
            ));
            let c = o.once(format!("FILL_AREA_STYLE_COLOUR('',#{c})"));
            let c = o.once(format!("FILL_AREA_STYLE('',(#{c}))"));
            let c = o.once(format!("SURFACE_STYLE_FILL_AREA(#{c})"));
            let c = o.once(format!("SURFACE_SIDE_STYLE('',(#{c}))"));
            let c = o.once(format!("SURFACE_STYLE_USAGE(.BOTH.,#{c})"));
            o.once(format!("PRESENTATION_STYLE_ASSIGNMENT((#{c}))"))
        };
        for (id, k) in made {
            let Some(first) = used(k).next() else {
                continue;
            };
            let p = paint(&mut o, first);
            styles.push(o.add(&format!("STYLED_ITEM('',(#{p}),#{id})")));
            for f in &b.shells[k].faces {
                let l = b.faces[*f].label;
                if l != first {
                    let p = paint(&mut o, l);
                    styles.push(o.add(&format!("STYLED_ITEM('',(#{p}),#{})", faces[*f])));
                }
            }
        }
    }
    let mut all = vec![origin];
    let kind = match (solids.is_empty(), sheets.is_empty()) {
        (_, true) => "ADVANCED_BREP_SHAPE_REPRESENTATION",
        (true, _) => "MANIFOLD_SURFACE_SHAPE_REPRESENTATION",
        _ => "SHAPE_REPRESENTATION",
    };
    all.extend(solids);
    all.extend(sheets);
    let whole = o.add(&format!("{kind}('{name}',{},#{space})", list(&all)));
    o.add(&format!(
        "SHAPE_DEFINITION_REPRESENTATION(#{shape},#{whole})"
    ));
    if !styles.is_empty() {
        o.add(&format!(
            "MECHANICAL_DESIGN_GEOMETRIC_PRESENTATION_REPRESENTATION('',{},#{space})",
            list(&styles)
        ));
    }
    o.s.push_str("ENDSEC;\nEND-ISO-10303-21;\n");
    o.s.into_bytes()
}
