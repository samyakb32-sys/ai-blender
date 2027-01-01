//! Materials as nodes, with their pictures inside the file, and the sky.

use super::file::Rec;
use super::Writer;
use engine3d_import::document::{GMaterial, GTarget};
use engine3d_import::image;
use engine3d_protocol::{ErrorCode, ErrorInfo};

/// What goes into or comes out of a node.
#[derive(Clone, Copy)]
enum Is {
    Number(f64),
    Vector([f64; 3]),
    Color([f64; 4]),
    Shader,
}

struct Socket {
    name: &'static str,
    /// What it is told by, where several have one name.
    id: &'static str,
    is: Is,
    at: u64,
}

struct Node {
    kind: &'static str,
    name: String,
    /// The number of its kind.
    number: i64,
    custom: [i64; 2],
    picture: u64,
    storage: u64,
    at: u64,
    place: [f64; 2],
    sockets: [Vec<Socket>; 2],
}

/// Nodes and what runs between them.
#[derive(Default)]
struct Graph {
    nodes: Vec<Node>,
    links: Vec<[u64; 4]>,
}

/// An end of a line: a node, and its socket.
type End = (usize, usize);

impl Graph {
    fn join(&mut self, from: End, to: End) {
        let a = &self.nodes[from.0];
        let b = &self.nodes[to.0];
        let line = [a.at, b.at, a.sockets[1][from.1].at, b.sockets[0][to.1].at];
        self.links.push(line);
    }
}

fn four(c: [f64; 3]) -> Is {
    Is::Color([c[0], c[1], c[2], 1.0])
}

impl Writer<'_> {
    fn node(
        &mut self,
        g: &mut Graph,
        (kind, name, number): (&'static str, &str, i64),
        place: [f64; 2],
        ins: &[(&'static str, Is)],
        outs: &[(&'static str, Is)],
    ) -> usize {
        let mut make = |all: &[(&'static str, Is)]| -> Vec<Socket> {
            let one = |(id, is): &(&'static str, Is)| Socket {
                // `A_Color` is one of several called A.
                name: match id.split_once('_') {
                    Some((name, _)) => name,
                    None => id,
                },
                id,
                is: *is,
                at: self.out.place(),
            };
            all.iter().map(one).collect()
        };
        let sockets = [make(ins), make(outs)];
        g.nodes.push(Node {
            kind,
            name: name.to_owned(),
            number,
            custom: [0; 2],
            picture: 0,
            storage: 0,
            at: self.out.place(),
            place,
            sockets,
        });
        g.nodes.len() - 1
    }

    fn graph(&mut self, g: Graph, owner: u64, adt: u64) -> u64 {
        let places: Vec<u64> = g.nodes.iter().map(|n| n.at).collect();
        let mut recs = Vec::new();
        for (k, n) in g.nodes.into_iter().enumerate() {
            let mut lists = Vec::new();
            for (side, all) in n.sockets.iter().enumerate() {
                let at: Vec<u64> = all.iter().map(|s| s.at).collect();
                let list = all.iter().map(|s| self.socket(s, side == 1)).collect();
                self.out.list_at(&at, list);
                lists.push(at);
            }
            recs.push(
                Rec::new("bNode")
                    .s("name", &n.name)
                    .s("idname", n.kind)
                    .i("identifier", &[k as i64 + 1])
                    .i(
                        "flag",
                        &[if n.number == 124 || n.number == 125 {
                            65619
                        } else {
                            65539
                        }],
                    )
                    .i("type", &[n.number])
                    .i("custom1", &[n.custom[0]])
                    .i("custom2", &[n.custom[1]])
                    .p("id", n.picture)
                    .p("storage", n.storage)
                    .f("locx", &[n.place[0]])
                    .f("locy", &[n.place[1]])
                    .f(
                        "width",
                        &[if n.number == 193 || n.number == 143 {
                            240.0
                        } else {
                            150.0
                        }],
                    )
                    .f("height", &[100.0])
                    .f("color", &[0.608; 3])
                    .l("inputs", &lists[0])
                    .l("outputs", &lists[1]),
            );
        }
        self.out.list_at(&places, recs);
        let lines = (g.links.iter())
            .map(|[a, b, c, d]| {
                Rec::new("bNodeLink")
                    .p("fromnode", *a)
                    .p("tonode", *b)
                    .p("fromsock", *c)
                    .p("tosock", *d)
                    .i("flag", &[2])
            })
            .collect();
        let lines = self.out.list(lines);
        let at = self.out.place();
        let rec = Rec::new("bNodeTree")
            .s("id.name", "NTShader Nodetree")
            .i("id.flag", &[1024])
            .p("adt", adt)
            .p("owner_id", owner)
            .s("idname", "ShaderNodeTree")
            .l("nodes", &places)
            .l("links", &lines);
        self.out.data(at, &rec);
        at
    }

    fn socket(&mut self, s: &Socket, out: bool) -> Rec {
        let (kind, title, value) = match s.is {
            Is::Number(v) => {
                let rec = Rec::new("bNodeSocketValueFloat")
                    .f("value", &[v])
                    .f("min", &[-1e6])
                    .f("max", &[1e6]);
                (0, "NodeSocketFloat", Some(rec))
            }
            Is::Vector(v) => {
                let rec = Rec::new("bNodeSocketValueVector")
                    .f("value", &v)
                    .f("min", &[-1e6])
                    .f("max", &[1e6]);
                (1, "NodeSocketVector", Some(rec))
            }
            Is::Color(v) => {
                let rec = Rec::new("bNodeSocketValueRGBA").f("value", &v);
                (2, "NodeSocketColor", Some(rec))
            }
            Is::Shader => (3, "NodeSocketShader", None),
        };
        let mut at = 0;
        if let Some(v) = value {
            at = self.out.place();
            self.out.data(at, &v);
        }
        Rec::new("bNodeSocket")
            .s("identifier", s.id)
            .s("name", s.name)
            .s("idname", title)
            .i("type", &[kind])
            .i("limit", &[if out { 4095 } else { 1 }])
            .i("in_out", &[if out { 2 } else { 1 }])
            .p("default_value", at)
    }

    /// A picture inside the file; the same twice where it is colour here and numbers there.
    fn picture(&mut self, k: usize, color: bool) -> Result<u64, ErrorInfo> {
        if let Some(at) = self.pictures.get(&(k, color)) {
            return Ok(*at);
        }
        let img = &self.g.doc.images[k];
        let plain = img.name.as_deref().unwrap_or("picture");
        let png = img.png.as_ref().ok_or_else(|| {
            ErrorInfo::new(ErrorCode::Internal, format!("export: '{plain}' was lost"))
        })?;
        let name = self.name("IM", plain);
        let at = self.out.place();
        let bytes = self.out.raw(png);
        let packed = self.out.place();
        let rec = Rec::new("PackedFile")
            .i("size", &[png.len() as i64])
            .p("data", bytes);
        self.out.data(packed, &rec);
        let path = format!("//{}.png", &name[2..]);
        let rec = Rec::new("ImagePackedFile")
            .p("packedfile", packed)
            .i("tile_number", &[1001])
            .s("filepath", &path);
        let list = self.out.list(vec![rec]);
        let tile = Rec::new("ImageTile")
            .i("tile_number", &[1001])
            .i("gen_x", &[1024])
            .i("gen_y", &[1024])
            .i("gen_depth", &[24])
            .f("gen_color", &[0.0, 0.0, 0.0, 1.0]);
        let tiles = self.out.list(vec![tile]);
        let rec = Rec::new("Image")
            .s("id.name", &name)
            .i("id.us", &[1])
            .s("name", &path)
            .i("source", &[1])
            .l("packedfiles", &list)
            .l("tiles", &tiles)
            .i("seam_margin", &[8])
            .i("gen_x", &[1024])
            .i("gen_y", &[1024])
            .f("aspx", &[1.0])
            .f("aspy", &[1.0])
            .s(
                "colorspace_settings.name",
                if color { "sRGB" } else { "Non-Color" },
            );
        self.out.id(b"IM", at, &rec);
        self.pictures.insert((k, color), at);
        Ok(at)
    }

    /// A material; `painted` multiplies its colour by that of the mesh's points.
    pub fn look(&mut self, m: Option<usize>, painted: bool) -> Result<u64, ErrorInfo> {
        if let Some(at) = self.looks.get(&(m, painted)) {
            return Ok(*at);
        }
        let g = self.g;
        let none = GMaterial {
            name: Some("plain".into()),
            base_color: [1.0; 4],
            metallic: 0.0,
            roughness: 0.8,
            emissive: [0.0; 3],
            alpha_cutoff: None,
            alpha_blend: false,
            attenuation: None,
            transmission: 0.0,
            ior: 1.5,
            finish: Default::default(),
            double_sided: true,
            textures: Vec::new(),
            place: Default::default(),
        };
        let of = m.map_or(&none, |m| &g.doc.materials[m]);
        let plain = of.name.as_deref().unwrap_or("material");
        let slots: Vec<(&str, usize)> = (of.textures.iter())
            .filter(|(s, _)| {
                matches!(
                    &s[..],
                    "base_color" | "metallic_roughness" | "normal" | "emissive"
                )
            })
            .map(|(s, k)| (&s[..], *k))
            .collect();
        let mut pictures = Vec::new();
        for (slot, k) in slots {
            let color = matches!(slot, "base_color" | "emissive");
            pictures.push((slot, self.picture(k, color)?));
        }
        let picture = |slot: &str| pictures.iter().find(|p| p.0 == slot).map(|p| p.1);
        let name = self.name("MA", plain);
        let at = self.out.place();

        let base = [of.base_color[0], of.base_color[1], of.base_color[2]];
        let on = m.map(GTarget::Material);
        let change = |what: &str| on.and_then(|on| g.change(on, what));
        // The strength is that of the brightest moment, and only the colour changes.
        let later = change("emissive").map_or(&[][..], |c| &c.values);
        let glow = (of.emissive.iter().chain(later.iter().flatten())).copied();
        let glow = glow.fold(0.0, f64::max);
        let tone = if glow > 0.0 {
            of.emissive.map(|e| e / glow)
        } else {
            [1.0; 3]
        };
        let f = &of.finish;
        let sheen = f.sheen.iter().copied().fold(0.0, f64::max);
        let tint = if sheen > 0.0 {
            f.sheen.map(|s| s / sheen)
        } else {
            [1.0; 3]
        };
        let under = f.subsurface_color.unwrap_or(base);
        let most = under.iter().copied().fold(1e-6, f64::max);
        let mut t = Graph::default();
        let ins = [
            ("Base Color", four(base)),
            ("Metallic", Is::Number(of.metallic)),
            ("Roughness", Is::Number(of.roughness)),
            ("IOR", Is::Number(of.ior)),
            ("Alpha", Is::Number(of.base_color[3])),
            ("Normal", Is::Vector([0.0; 3])),
            ("Weight", Is::Number(0.0)),
            (
                "Subsurface Weight",
                Is::Number(f64::from(u8::from(f.subsurface > 0.0))),
            ),
            ("Subsurface Radius", Is::Vector(under.map(|v| v / most))),
            (
                "Subsurface Scale",
                Is::Number(if f.subsurface > 0.0 {
                    f.subsurface
                } else {
                    0.05
                }),
            ),
            ("Subsurface IOR", Is::Number(1.4)),
            ("Subsurface Anisotropy", Is::Number(0.0)),
            ("Specular IOR Level", Is::Number(0.5)),
            ("Specular Tint", four([1.0; 3])),
            ("Anisotropic", Is::Number(0.0)),
            ("Anisotropic Rotation", Is::Number(0.0)),
            ("Tangent", Is::Vector([0.0; 3])),
            ("Transmission Weight", Is::Number(of.transmission)),
            ("Coat Weight", Is::Number(f.coat)),
            ("Coat Roughness", Is::Number(f.coat_roughness)),
            ("Coat IOR", Is::Number(1.5)),
            ("Coat Tint", four([1.0; 3])),
            ("Coat Normal", Is::Vector([0.0; 3])),
            ("Sheen Weight", Is::Number(sheen)),
            ("Sheen Roughness", Is::Number(f.sheen_roughness)),
            ("Sheen Tint", four(tint)),
            ("Emission Color", four(tone)),
            ("Emission Strength", Is::Number(glow)),
        ];
        let into = |name: &str| ins.iter().position(|i| i.0 == name).unwrap_or(0);
        let what = ("ShaderNodeBsdfPrincipled", "Principled BSDF", 193);
        let body = self.node(&mut t, what, [10.0, 300.0], &ins, &[("BSDF", Is::Shader)]);
        t.nodes[body].custom = [4, 4];
        let what = ("ShaderNodeOutputMaterial", "Material Output", 124);
        let ends = [
            ("Surface", Is::Shader),
            ("Volume", Is::Shader),
            ("Displacement", Is::Vector([0.0; 3])),
        ];
        let end = self.node(&mut t, what, [300.0, 300.0], &ends, &[]);
        t.join((body, 0), (end, 0));
        if let Some((color, far)) = of.attenuation.filter(|_| of.transmission > 0.0) {
            // So much is taken from each colour on every metre.
            let takes = color.map(|c| -c.clamp(1e-4, 1.0).ln() / far.max(1e-6));
            let most = takes.iter().copied().fold(0.0, f64::max);
            if most > 0.0 {
                let what = ("ShaderNodeVolumeAbsorption", "Colour by depth", 161);
                let ins = [
                    ("Color", four(takes.map(|t| 1.0 - t / most))),
                    ("Density", Is::Number(most)),
                    ("Weight", Is::Number(0.0)),
                ];
                let outs = [("Volume", Is::Shader)];
                let n = self.node(&mut t, what, [10.0, -500.0], &ins, &outs);
                t.join((n, 0), (end, 1));
            }
        }
        if f.iridescence > 0.0 || f.dispersion > 0.0 {
            self.warnings.push(format!(
                "material '{plain}': soap-film colours and rainbows in glass are not in the file; \
                 Blender 4.0 has neither"
            ));
        }

        // Where the pictures lie.
        let places = m.map(|m| g.places(m)).unwrap_or_default();
        let mut lies = None;
        if !pictures.is_empty() && (!of.place.is_plain() || !places.is_empty()) {
            let (to, turn, scale) = of.place.to_bottom();
            let what = ("ShaderNodeTexCoord", "Texture Coordinate", 155);
            let zero = Is::Vector([0.0; 3]);
            let outs = [
                "Generated",
                "Normal",
                "UV",
                "Object",
                "Camera",
                "Window",
                "Reflection",
            ]
            .map(|n| (n, zero));
            let from = self.node(&mut t, what, [-1100.0, 300.0], &[], &outs);
            let what = ("ShaderNodeMapping", "Mapping", 109);
            let ins = [
                ("Vector", zero),
                ("Location", Is::Vector([to[0], to[1], 0.0])),
                ("Rotation", Is::Vector([0.0, 0.0, turn])),
                ("Scale", Is::Vector([scale[0], scale[1], 1.0])),
            ];
            let map = self.node(&mut t, what, [-900.0, 300.0], &ins, &[("Vector", zero)]);
            t.join((from, 2), (map, 0));
            lies = Some(map);
        }
        let mut row = 600.0;
        let mut shows = |w: &mut Self, t: &mut Graph, slot: &str, title: &str| -> Option<usize> {
            let image = picture(slot)?;
            let what = ("ShaderNodeTexImage", title, 143);
            let outs = [("Color", four([0.0; 3])), ("Alpha", Is::Number(0.0))];
            let ins = [("Vector", Is::Vector([0.0; 3]))];
            let n = w.node(t, what, [-700.0, row], &ins, &outs);
            row -= 300.0;
            t.nodes[n].picture = image;
            t.nodes[n].storage = w.out.place();
            let rec = Rec::new("NodeTexImage")
                .f("base.tex_mapping.size", &[1.0; 3])
                .i("base.tex_mapping.projx", &[1])
                .i("base.tex_mapping.projy", &[2])
                .i("base.tex_mapping.projz", &[3])
                .f(
                    "base.tex_mapping.mat",
                    &glam::DMat4::IDENTITY.to_cols_array(),
                )
                .f("base.tex_mapping.max", &[1.0; 3])
                .f("base.color_mapping.bright", &[1.0])
                .f("base.color_mapping.contrast", &[1.0])
                .f("base.color_mapping.saturation", &[1.0])
                .f("base.color_mapping.blend_color", &[0.8; 3])
                .i("iuser.frames", &[100])
                .i("iuser.sfra", &[1]);
            w.out.data(t.nodes[n].storage, &rec);
            if let Some(map) = lies {
                t.join((map, 0), (n, 0));
            }
            Some(n)
        };

        // Colour: of the material, its picture and the mesh's points, multiplied.
        let own = base.iter().any(|v| (v - 1.0).abs() > 1e-6) || change("base_color").is_some();
        let shown = shows(self, &mut t, "base_color", "Colour picture");
        let mut parts: Vec<End> = shown.map(|n| (n, 0)).into_iter().collect();
        if painted {
            let what = ("ShaderNodeVertexColor", "Painted", 706);
            let outs = [("Color", four([0.0; 3])), ("Alpha", Is::Number(0.0))];
            let n = self.node(&mut t, what, [-700.0, 800.0], &[], &outs);
            t.nodes[n].storage = self.out.place();
            let rec = Rec::new("NodeShaderVertexColor").s("layer_name", "Color");
            self.out.data(t.nodes[n].storage, &rec);
            parts.push((n, 0));
        }
        let mut curves = Vec::new();
        let socket =
            |node: &str, name: &str| format!("nodes[\"{node}\"].inputs[\"{name}\"].default_value");
        let mut tinted = socket("Principled BSDF", "Base Color");
        if own && !parts.is_empty() {
            let what = ("ShaderNodeRGB", "Tint", 101);
            let n = self.node(
                &mut t,
                what,
                [-700.0, 1000.0],
                &[],
                &[("Color", four(base))],
            );
            parts.push((n, 0));
            tinted = "nodes[\"Tint\"].outputs[0].default_value".into();
        }
        let mut last: Option<End> = None;
        for (k, p) in parts.into_iter().enumerate() {
            last = Some(match last {
                Some(before) => {
                    let title = format!("Multiply {k}");
                    let what = ("ShaderNodeMix", &title[..], 713);
                    let white = four([1.0; 3]);
                    let ins = [
                        ("Factor_Float", Is::Number(1.0)),
                        ("A_Color", white),
                        ("B_Color", white),
                    ];
                    let x = -380.0 + 170.0 * k as f64;
                    let n = self.node(&mut t, what, [x, 700.0], &ins, &[("Result_Color", white)]);
                    t.nodes[n].storage = self.out.place();
                    let rec = Rec::new("NodeShaderMix")
                        .i("data_type", &[2])
                        .i("clamp_factor", &[1])
                        .i("blend_type", &[2]);
                    self.out.data(t.nodes[n].storage, &rec);
                    t.join(before, (n, 1));
                    t.join(p, (n, 2));
                    (n, 0)
                }
                None => p,
            });
        }
        if let Some(l) = last {
            t.join(l, (body, into("Base Color")));
        }
        // Holes and what can be seen through.
        let holes = of.alpha_blend || of.alpha_cutoff.is_some();
        if let (Some(n), true) = (shown, holes) {
            let by = of.alpha_cutoff.map_or((2, of.base_color[3]), |c| (16, c));
            let end = self.sum(&mut t, "Alpha", by, (n, 1), [-350.0, 100.0]);
            t.join(end, (body, into("Alpha")));
        }
        if let Some(n) = shows(self, &mut t, "metallic_roughness", "Roughness and metal") {
            let what = ("ShaderNodeSeparateColor", "Separate Color", 712);
            let zero = Is::Number(0.0);
            let outs = [("Red", zero), ("Green", zero), ("Blue", zero)];
            let ins = [("Color", four([0.8; 3]))];
            let s = self.node(&mut t, what, [-430.0, 0.0], &ins, &outs);
            t.nodes[s].storage = self.out.place();
            self.out
                .data(t.nodes[s].storage, &Rec::new("NodeCombSepColor"));
            t.join((n, 0), (s, 0));
            for (k, name, by) in [(1, "Roughness", of.roughness), (2, "Metallic", of.metallic)] {
                let y = 60.0 - 170.0 * k as f64;
                let end = self.sum(&mut t, name, (2, by), (s, k), [-220.0, y]);
                t.join(end, (body, into(name)));
            }
        }
        if let Some(n) = shows(self, &mut t, "normal", "Bumps") {
            let what = ("ShaderNodeNormalMap", "Normal Map", 175);
            let ins = [
                ("Strength", Is::Number(1.0)),
                ("Color", Is::Color([0.5, 0.5, 1.0, 1.0])),
            ];
            let outs = [("Normal", Is::Vector([0.0; 3]))];
            let s = self.node(&mut t, what, [-350.0, -350.0], &ins, &outs);
            t.nodes[s].storage = self.out.place();
            self.out
                .data(t.nodes[s].storage, &Rec::new("NodeShaderNormalMap"));
            t.join((n, 0), (s, 1));
            t.join((s, 0), (body, into("Normal")));
        }
        let mut glowing = socket("Principled BSDF", "Emission Color");
        if let Some(n) = shows(self, &mut t, "emissive", "Glow picture") {
            let white = four([1.0; 3]);
            let end = if tone == [1.0; 3] && change("emissive").is_none() {
                (n, 0)
            } else {
                let what = ("ShaderNodeMix", "Glow colour", 713);
                let ins = [
                    ("Factor_Float", Is::Number(1.0)),
                    ("A_Color", white),
                    ("B_Color", four(tone)),
                ];
                let s = self.node(
                    &mut t,
                    what,
                    [-350.0, -600.0],
                    &ins,
                    &[("Result_Color", white)],
                );
                t.nodes[s].storage = self.out.place();
                let rec = Rec::new("NodeShaderMix")
                    .i("data_type", &[2])
                    .i("clamp_factor", &[1])
                    .i("blend_type", &[2]);
                self.out.data(t.nodes[s].storage, &rec);
                t.join((n, 0), (s, 1));
                let what = ("ShaderNodeRGB", "Glow tint", 101);
                let out = [("Color", four(tone))];
                let n = self.node(&mut t, what, [-700.0, -800.0], &[], &out);
                t.join((n, 0), (s, 2));
                glowing = "nodes[\"Glow tint\"].outputs[0].default_value".into();
                (s, 0)
            };
            t.join(end, (body, into("Emission Color")));
        }

        let mut see_through = of.alpha_blend || of.base_color[3] < 1.0;
        if let Some(c) = change("base_color") {
            curves.extend(self.curves(&tinted, c, |v| v[..3].to_vec()));
            if !holes {
                let path = socket("Principled BSDF", "Alpha");
                curves.extend(self.curves(&path, c, |v| vec![v[3]]));
                see_through |= c.values.iter().any(|v| v[3] < 1.0);
            }
        }
        for (what, name) in [
            ("metallic", "Metallic"),
            ("roughness", "Roughness"),
            ("transmission", "Transmission Weight"),
        ] {
            if let Some(c) = change(what) {
                curves.extend(self.curves(&socket("Principled BSDF", name), c, <[f64]>::to_vec));
            }
        }
        if let Some(c) = change("emissive") {
            curves.extend(self.curves(&glowing, c, |v| {
                v.iter().map(|v| v / glow.max(1e-9)).collect()
            }));
        }
        if lies.is_some() {
            for (what, c) in &places {
                let (name, wide) = match *what {
                    "translation" => ("Location", 0.0),
                    "scale" => ("Scale", 1.0),
                    _ => ("Rotation", 0.0),
                };
                let how = |v: &[f64]| match v {
                    [deg] => vec![0.0, 0.0, deg.to_radians()],
                    _ => vec![v[0], v[1], wide],
                };
                curves.extend(self.curves(&socket("Mapping", name), c, how));
            }
        }
        let adt = self.moves(b"NT", plain, curves);
        let tree = self.graph(t, at, adt);
        let (blend, shadow) = match (see_through, of.alpha_cutoff) {
            (_, Some(_)) => (3, 2),
            (true, _) => (4, 3),
            _ => (0, 1),
        };
        let mut shown = base;
        if let (Some(k), true) = (
            of.textures.iter().find(|t| t.0 == "base_color"),
            own || m.is_some(),
        ) {
            // What plain views show: the picture's own colour, all in all.
            if let Some(c) = g.doc.images[k.1].png.as_ref().and_then(|p| image::mean(p)) {
                shown = [0, 1, 2].map(|k| base[k] * c[k]);
            }
        }
        let rec = Rec::new("Material")
            .s("id.name", &name)
            .i("id.us", &[1])
            .f("r", &[shown[0]])
            .f("g", &[shown[1]])
            .f("b", &[shown[2]])
            .f("a", &[1.0])
            .f("specr", &[1.0])
            .f("specg", &[1.0])
            .f("specb", &[1.0])
            .f("spec", &[0.5])
            .f("roughness", &[of.roughness])
            .f("metallic", &[of.metallic])
            .i("use_nodes", &[1])
            .i("pr_type", &[1])
            .p("nodetree", tree)
            .f("alpha_threshold", &[of.alpha_cutoff.unwrap_or(0.5)])
            .i("blend_method", &[blend])
            .i("blend_shadow", &[shadow])
            .i("blend_flag", &[if of.double_sided { 0 } else { 4 }]);
        self.out.id(b"MA", at, &rec);
        self.looks.insert((m, painted), at);
        Ok(at)
    }

    /// A number worked on by another: 2 multiplies, 16 asks whether it is more.
    fn sum(
        &mut self,
        t: &mut Graph,
        title: &str,
        (how, by): (i64, f64),
        from: End,
        place: [f64; 2],
    ) -> End {
        if how == 2 && (by - 1.0).abs() < 1e-9 {
            return from;
        }
        let what = ("ShaderNodeMath", title, 115);
        let half = Is::Number(0.5);
        let ins = [
            ("Value", half),
            ("Value_001", Is::Number(by)),
            ("Value_002", half),
        ];
        let n = self.node(t, what, place, &ins, &[("Value", Is::Number(0.0))]);
        t.nodes[n].custom = [how, 0];
        t.join(from, (n, 0));
        (n, 0)
    }

    /// An even sky: bright by day, dim where only lamps shine.
    pub fn world(&mut self) -> u64 {
        let name = self.name("WO", "World");
        let at = self.out.place();
        let (color, by) = if self.g.doc.lights.is_empty() {
            ([0.85, 0.92, 1.0], 1.0)
        } else if self.day {
            ([0.6, 0.73, 0.9], 0.4)
        } else {
            ([0.5; 3], 0.05)
        };
        let mut t = Graph::default();
        let ins = [
            ("Color", four(color)),
            ("Strength", Is::Number(by)),
            ("Weight", Is::Number(0.0)),
        ];
        let what = ("ShaderNodeBackground", "Background", 130);
        let from = self.node(
            &mut t,
            what,
            [10.0, 300.0],
            &ins,
            &[("Background", Is::Shader)],
        );
        let what = ("ShaderNodeOutputWorld", "World Output", 125);
        let ends = [("Surface", Is::Shader), ("Volume", Is::Shader)];
        let to = self.node(&mut t, what, [300.0, 300.0], &ends, &[]);
        t.join((from, 0), (to, 0));
        let tree = self.graph(t, at, 0);
        let rec = Rec::new("World")
            .s("id.name", &name)
            .i("id.us", &[1])
            .f("horr", &[color[0] * by])
            .f("horg", &[color[1] * by])
            .f("horb", &[color[2] * by])
            .f("miststa", &[5.0])
            .f("mistdist", &[25.0])
            .f("aodist", &[10.0])
            .f("aoenergy", &[1.0])
            .i("probe_resolution", &[10])
            .i("use_nodes", &[1])
            .p("nodetree", tree);
        self.out.id(b"WO", at, &rec);
        at
    }
}
