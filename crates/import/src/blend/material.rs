//! Materials: what the nodes behind a surface come to, in the fields a material has here.

use super::file::At;
use super::paint::{self, Ground};
use super::pattern::{Around3, Pixels};
use crate::document::*;
use crate::gltf::Loader;
use crate::image;
use glam::{DMat4, DVec3};
use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

/// Most nodes followed one after the other.
pub const DEEP: usize = 64;

/// What comes out of a socket.
#[derive(Clone)]
enum Value<'a> {
    Is([f64; 4]),
    Picture(Picture<'a>),
    /// The colours of the points, times a colour.
    Points([f64; 3]),
}

#[derive(Clone)]
struct Picture<'a> {
    image: At<'a>,
    /// Only one of its channels.
    channel: Option<usize>,
    inverted: bool,
    times: [f64; 3],
    /// Only whether it is more than this counts.
    above: Option<f64>,
    place: UvPlace,
}

/// A tree of nodes, and the node of a tree around it that it is in.
#[derive(Clone)]
pub struct Tree<'a> {
    pub links: HashMap<usize, (At<'a>, At<'a>)>,
    pub nodes: Vec<At<'a>>,
    /// All that lead to a socket which takes several, in their order.
    pub many: HashMap<usize, Vec<(At<'a>, At<'a>)>>,
}

pub type Around<'a> = Vec<(Tree<'a>, At<'a>)>;

impl<'a> Tree<'a> {
    pub fn new(t: &At<'a>) -> Self {
        let link = |l: At<'a>| Some((l.go("tosock")?.id(), (l.go("fromnode")?, l.go("fromsock")?)));
        // Cut through.
        let on = |l: &At| !l.has("flag") || l.n("flag") & 16 == 0;
        let all: Vec<At> = t.list("links").into_iter().filter(on).collect();
        let mut several: HashMap<usize, Vec<(i64, _)>> = HashMap::new();
        for l in &all {
            if let Some((to, from)) = link(*l) {
                let order = l.n("multi_input_socket_index");
                several.entry(to).or_default().push((order, from));
            }
        }
        several.retain(|_, v| v.len() > 1);
        let many = several.into_iter().map(|(to, mut v)| {
            v.sort_by_key(|l| -l.0);
            (to, v.into_iter().map(|l| l.1).collect())
        });
        Tree {
            links: all.iter().filter_map(|l| link(*l)).collect(),
            nodes: t.list("nodes"),
            many: many.collect(),
        }
    }

    /// The output of a material; of several the one that is on.
    pub fn end(&self) -> Option<At<'a>> {
        let ends = self.nodes.iter();
        let ends = ends.filter(|n| n.s("idname") == "ShaderNodeOutputMaterial");
        ends.max_by_key(|n| n.n("flag") & 64).copied()
    }
}

pub fn input<'a>(node: &At<'a>, names: &[&str]) -> Option<At<'a>> {
    let all = node.list("inputs");
    let by = |n: &&str| {
        let id = all.iter().find(|s| s.s("identifier") == **n);
        id.or_else(|| all.iter().find(|s| s.s("name") == **n))
            .copied()
    };
    names.iter().find_map(by)
}

pub fn plain(sock: &At) -> [f64; 4] {
    let Some(v) = sock.go("default_value") else {
        return [0.0; 4];
    };
    match v.kind() {
        "bNodeSocketValueRGBA" => v.v("value"),
        "bNodeSocketValueVector" => {
            let [x, y, z] = v.v("value");
            [x, y, z, 1.0]
        }
        _ => [v.f("value"); 4],
    }
}

/// What a surface is made of, before it is a material.
struct Look<'a> {
    base: Value<'a>,
    metal: Value<'a>,
    rough: Value<'a>,
    alpha: Value<'a>,
    glow: Value<'a>,
    glows: f64,
    normal: Option<(Picture<'a>, Option<f64>)>,
    through: f64,
    ior: f64,
    finish: Finish,
}

impl Default for Look<'_> {
    fn default() -> Self {
        Look {
            base: Value::Is([0.8, 0.8, 0.8, 1.0]),
            metal: Value::Is([0.0; 4]),
            rough: Value::Is([0.5; 4]),
            alpha: Value::Is([1.0; 4]),
            glow: Value::Is([0.0; 4]),
            glows: 0.0,
            normal: None,
            through: 0.0,
            ior: 1.5,
            finish: Finish::default(),
        }
    }
}

pub struct Materials<'a, 'l> {
    load: Loader<'l>,
    /// By the place of the material in the file.
    seen: HashMap<usize, usize>,
    images: HashMap<usize, Option<Vec<u8>>>,
    stored: HashMap<(usize, &'static str), usize>,
    /// Those that show the colours of the points.
    pub colored: BTreeSet<usize>,
    pub from: Vec<At<'a>>,
    /// Those that have to be painted onto each mesh, and what is wrong with them otherwise.
    pub lost: HashMap<usize, BTreeSet<String>>,
    /// How many have been.
    painted: usize,
    done: BTreeSet<usize>,
    pixels: HashMap<usize, Option<Arc<Pixels>>>,
    bare: HashMap<usize, Option<Arc<Pixels>>>,
}

struct Reader<'a> {
    notes: BTreeSet<String>,
    /// What only painting the material onto its meshes gets right.
    lost: BTreeSet<String>,
    colored: bool,
    marker: std::marker::PhantomData<&'a ()>,
}

impl<'a> Reader<'a> {
    fn note(&mut self, s: &str) {
        self.notes.insert(s.to_owned());
    }

    fn lose(&mut self, s: &str) {
        self.lost.insert(s.to_owned());
    }

    fn value(
        &mut self,
        t: &Tree<'a>,
        around: &Around<'a>,
        sock: &At<'a>,
        deep: usize,
    ) -> Value<'a> {
        let Some((node, out)) = t.links.get(&sock.id()).filter(|_| deep < DEEP) else {
            return Value::Is(plain(sock));
        };
        let deep = deep + 1;
        let kind = node.s("idname");
        // A node switched off passes its first input on.
        let first = || node.list("inputs").into_iter().next();
        match &*kind {
            _ if node.n("flag") & 512 != 0 => match first() {
                Some(s) => self.value(t, around, &s, deep),
                None => Value::Is([0.0; 4]),
            },
            "ShaderNodeTexImage" => self.picture(t, around, node, out, deep),
            "ShaderNodeRGB" | "ShaderNodeValue" => Value::Is(plain(out)),
            "ShaderNodeVertexColor" | "ShaderNodeAttribute" => {
                self.colored = true;
                Value::Points([1.0; 3])
            }
            "NodeReroute" | "ShaderNodeRGBToBW" | "ShaderNodeClamp" => match first() {
                Some(s) => self.value(t, around, &s, deep),
                None => Value::Is([0.0; 4]),
            },
            "ShaderNodeGamma"
            | "ShaderNodeBrightContrast"
            | "ShaderNodeHueSaturation"
            | "ShaderNodeRGBCurve" => {
                let v = input(node, &["Color"]).map(|s| self.value(t, around, &s, deep));
                self.lose("a change of colours was left out");
                v.unwrap_or(Value::Is([0.5; 4]))
            }
            "ShaderNodeInvert" => {
                let v = input(node, &["Color"]).map(|s| self.value(t, around, &s, deep));
                match v {
                    Some(Value::Is(c)) => Value::Is(c.map(|c| 1.0 - c)),
                    Some(Value::Picture(p)) => Value::Picture(Picture {
                        inverted: !p.inverted,
                        ..p
                    }),
                    other => other.unwrap_or(Value::Is([0.5; 4])),
                }
            }
            "ShaderNodeSeparateColor" | "ShaderNodeSeparateRGB" | "ShaderNodeSeparateXYZ" => {
                let which = match &*out.s("identifier") {
                    "Green" | "G" | "Y" => 1,
                    "Blue" | "B" | "Z" => 2,
                    _ => 0,
                };
                match first().map(|s| self.value(t, around, &s, deep)) {
                    Some(Value::Is(c)) => Value::Is([c[which]; 4]),
                    Some(Value::Picture(p)) => Value::Picture(Picture {
                        channel: Some(which),
                        ..p
                    }),
                    other => other.unwrap_or(Value::Is([0.0; 4])),
                }
            }
            "ShaderNodeMath" => {
                let v: Vec<_> = node
                    .list("inputs")
                    .iter()
                    .take(3)
                    .map(|s| self.value(t, around, s, deep))
                    .collect();
                self.sum(node.n("custom1"), &v)
            }
            "ShaderNodeMix" | "ShaderNodeMixRGB" => self.mix(t, around, node, &kind, deep),
            "ShaderNodeValToRGB" => {
                let v = first().map(|s| self.value(t, around, &s, deep));
                let band = node.go("storage");
                match (v, band) {
                    (Some(Value::Is(c)), Some(b)) => Value::Is(ramp(&b, c[0])),
                    (Some(v @ Value::Picture(_)), _) => {
                        self.lose("a colour ramp over a picture was left out");
                        v
                    }
                    (_, Some(b)) => Value::Is(ramp(&b, 0.5)),
                    _ => Value::Is([0.5; 4]),
                }
            }
            "ShaderNodeMapRange" => {
                let get = |s: &mut Self, n: &str| match input(node, &[n])
                    .map(|k| s.value(t, around, &k, deep))
                {
                    Some(Value::Is(c)) => Some(c[0]),
                    _ => None,
                };
                let v = ["From Min", "From Max", "To Min", "To Max"]
                    .map(|n| get(self, n).unwrap_or(0.0));
                match get(self, "Value") {
                    Some(x) if v[1] != v[0] => {
                        let x = ((x - v[0]) / (v[1] - v[0])).clamp(0.0, 1.0);
                        Value::Is([v[2] + (v[3] - v[2]) * x; 4])
                    }
                    _ => {
                        self.lose("numbers that differ from place to place became their middle");
                        Value::Is([(v[2] + v[3]) / 2.0; 4])
                    }
                }
            }
            "ShaderNodeBlackbody" => {
                let k = input(node, &["Temperature"]).map_or(5000.0, |s| plain(&s)[0]);
                let [r, g, b] = heat(k);
                Value::Is([r, g, b, 1.0])
            }
            "ShaderNodeGroup" => match inside(t, around, node, out) {
                Some((tree, around, sock)) => self.value(&tree, &around, &sock, deep),
                None => Value::Is(plain(sock)),
            },
            "NodeGroupInput" => match outside(around, out) {
                Some((tree, around, sock)) => self.value(&tree, &around, &sock, deep),
                None => Value::Is(plain(sock)),
            },
            "ShaderNodeTexChecker" | "ShaderNodeTexBrick" => {
                self.lose(&format!(
                    "the pattern '{}' was read as one colour; material.nodes makes patterns",
                    node.s("name")
                ));
                let c =
                    ["Color1", "Color2"].map(|n| input(node, &[n]).map_or([0.5; 4], |s| plain(&s)));
                Value::Is([0, 1, 2, 3].map(|k| (c[0][k] + c[1][k]) / 2.0))
            }
            _ => {
                let what = match kind.starts_with("ShaderNodeTex") {
                    true => "the pattern",
                    false => "the node",
                };
                self.lose(&format!(
                    "{what} '{}' was read as one value; material.nodes makes patterns",
                    node.s("name")
                ));
                // A half where a number is meant, or what the socket has of its own.
                let own = plain(sock);
                Value::Is(if own == [0.0; 4] { [0.5; 4] } else { own })
            }
        }
    }

    fn sum(&mut self, op: i64, v: &[Value<'a>]) -> Value<'a> {
        let num = |i: usize| match v.get(i) {
            Some(Value::Is(c)) => Some(c[0]),
            _ => None,
        };
        if let (Some(a), b, c) = (num(0), num(1).unwrap_or(0.0), num(2).unwrap_or(0.0)) {
            if !matches!(v.get(1), Some(Value::Picture(_))) {
                return Value::Is([super::pattern::math(op, a, b, c); 4]);
            }
        }
        // A picture times a number, or one less a picture, is still that picture.
        match (v.first(), v.get(1), op) {
            (Some(Value::Picture(p)), Some(Value::Is(c)), 2)
            | (Some(Value::Is(c)), Some(Value::Picture(p)), 2) => Value::Picture(Picture {
                times: p.times.map(|t| t * c[0]),
                ..p.clone()
            }),
            (Some(Value::Picture(p)), Some(Value::Is(c)), 16) => Value::Picture(Picture {
                above: Some(c[0]),
                ..p.clone()
            }),
            (Some(Value::Is(c)), Some(Value::Picture(p)), 1) if (c[0] - 1.0).abs() < 1e-6 => {
                Value::Picture(Picture {
                    inverted: !p.inverted,
                    ..p.clone()
                })
            }
            (Some(Value::Picture(p)), ..) | (_, Some(Value::Picture(p)), _) => {
                self.lose("a sum over a picture was left out");
                Value::Picture(p.clone())
            }
            _ => v.first().cloned().unwrap_or(Value::Is([0.0; 4])),
        }
    }

    fn mix(
        &mut self,
        t: &Tree<'a>,
        around: &Around<'a>,
        node: &At<'a>,
        kind: &str,
        deep: usize,
    ) -> Value<'a> {
        let store = node.go("storage").filter(|_| kind == "ShaderNodeMix");
        let (how, names) = match &store {
            None => (node.n("custom1"), [["Fac"], ["Color1"], ["Color2"]]),
            Some(s) if s.n("data_type") == 2 => (
                s.n("blend_type"),
                [["Factor_Float"], ["A_Color"], ["B_Color"]],
            ),
            Some(s) if s.n("data_type") == 1 => (0, [["Factor_Float"], ["A_Vector"], ["B_Vector"]]),
            Some(_) => (0, [["Factor_Float"], ["A_Float"], ["B_Float"]]),
        };
        let [by, a, b] = names.map(|n| match input(node, &n) {
            Some(s) => self.value(t, around, &s, deep),
            None => Value::Is([0.5; 4]),
        });
        let by = match by {
            Value::Is(c) => c[0].clamp(0.0, 1.0),
            _ => {
                self.lose("two colours mixed by a picture became their half");
                0.5
            }
        };
        match (a, b) {
            (Value::Is(a), Value::Is(b)) => Value::Is([0, 1, 2, 3].map(|k| {
                let (a, b) = (a[k], b[k]);
                let to = match how {
                    1 => a + b,
                    2 => a * b,
                    3 => a - b,
                    4 => 1.0 - (1.0 - a) * (1.0 - b),
                    5 if b != 0.0 => a / b,
                    6 => (a - b).abs(),
                    7 => a.min(b),
                    8 => a.max(b),
                    _ => b,
                };
                a + (to - a) * by
            })),
            (Value::Picture(p), Value::Is(c)) | (Value::Is(c), Value::Picture(p)) if how == 2 => {
                let times = [0, 1, 2].map(|k| p.times[k] * (1.0 + (c[k] - 1.0) * by));
                Value::Picture(Picture { times, ..p })
            }
            (Value::Points(p), Value::Is(c)) | (Value::Is(c), Value::Points(p)) if how == 2 => {
                Value::Points([0, 1, 2].map(|k| p[k] * (1.0 + (c[k] - 1.0) * by)))
            }
            // The colours of the points go on top of a picture here too.
            (Value::Picture(p), Value::Points(c)) | (Value::Points(c), Value::Picture(p))
                if how == 2 && by == 1.0 =>
            {
                let times = [0, 1, 2].map(|k| p.times[k] * c[k]);
                Value::Picture(Picture { times, ..p })
            }
            (a, b) => {
                let sure = how == 0 && (by == 0.0 || by == 1.0);
                if !sure {
                    self.lose("of two mixed pictures or colours only one was read");
                }
                match (how, &a, &b) {
                    (0, ..) if by > 0.5 => b,
                    (0, ..) if by < 0.5 => a,
                    (_, Value::Is(_), _) => b,
                    _ => a,
                }
            }
        }
    }

    fn picture(
        &mut self,
        t: &Tree<'a>,
        around: &Around<'a>,
        node: &At<'a>,
        out: &At<'a>,
        deep: usize,
    ) -> Value<'a> {
        let Some(image) = node.go("id") else {
            // Pink, as a picture that is not there.
            return Value::Is([1.0, 0.0, 1.0, 1.0]);
        };
        let vector = input(node, &["Vector"]);
        Value::Picture(Picture {
            image,
            channel: (out.s("identifier") == "Alpha").then_some(3),
            inverted: false,
            times: [1.0; 3],
            above: None,
            place: vector
                .map(|v| self.place(t, around, &v, deep))
                .unwrap_or_default(),
        })
    }

    /// How a picture is moved, turned and repeated on the way to it.
    fn place(&mut self, t: &Tree<'a>, around: &Around<'a>, sock: &At<'a>, deep: usize) -> UvPlace {
        let Some((node, out)) = t.links.get(&sock.id()).filter(|_| deep < DEEP) else {
            return UvPlace::default();
        };
        match &*node.s("idname") {
            "ShaderNodeMapping" => {
                let get = |n: &str| match input(node, &[n]) {
                    Some(s) => plain(&s),
                    // Before 2.81 they were not sockets.
                    None => match (node.go("storage"), n) {
                        (Some(s), "Location") => [s.nth("loc", 0), s.nth("loc", 1), 0.0, 0.0],
                        (Some(s), "Rotation") => [0.0, 0.0, s.nth("rot", 2), 0.0],
                        (Some(s), "Scale") => [s.nth("size", 0), s.nth("size", 1), 1.0, 0.0],
                        _ => [f64::from(u8::from(n == "Scale")); 4],
                    },
                };
                let (shift, turn, scale) = (get("Location"), get("Rotation"), get("Scale"));
                if node.n("custom1") == 1 {
                    // The other way round: from the picture to the surface.
                    let s = [scale[0], scale[1]].map(|s| if s == 0.0 { 1.0 } else { 1.0 / s });
                    if turn[2].abs() < 1e-6 {
                        return UvPlace::from_bottom([-shift[0] * s[0], -shift[1] * s[1]], 0.0, s);
                    }
                }
                UvPlace::from_bottom([shift[0], shift[1]], turn[2], [scale[0], scale[1]])
            }
            "ShaderNodeTexCoord" => {
                if out.s("identifier") != "UV" {
                    self.lose("a picture laid on by place, not by UV, uses the UVs here");
                }
                UvPlace::default()
            }
            "NodeReroute" => match node.list("inputs").first() {
                Some(s) => self.place(t, around, s, deep + 1),
                None => UvPlace::default(),
            },
            "NodeGroupInput" => match outside(around, out) {
                Some((tree, around, sock)) => self.place(&tree, &around, &sock, deep + 1),
                None => UvPlace::default(),
            },
            _ => UvPlace::default(),
        }
    }

    /// Into a group: the socket of its output that `out` stands for.
    fn shader(
        &mut self,
        t: &Tree<'a>,
        around: &Around<'a>,
        sock: &At<'a>,
        deep: usize,
    ) -> Look<'a> {
        let Some((node, out)) = t.links.get(&sock.id()).filter(|_| deep < DEEP) else {
            // Nothing is linked: black.
            return Look {
                base: Value::Is([0.0, 0.0, 0.0, 1.0]),
                ..Default::default()
            };
        };
        let deep = deep + 1;
        let mut get = |names: &[&str], default: f64| match input(node, names) {
            Some(s) => self.value(t, around, &s, deep),
            None => Value::Is([default; 4]),
        };
        let num = |v: Value| match v {
            Value::Is(c) => c[0],
            _ => 1.0,
        };
        let mut look = Look::default();
        match &*node.s("idname") {
            "ShaderNodeBsdfPrincipled" => {
                look.base = get(&["Base Color"], 0.8);
                look.metal = get(&["Metallic"], 0.0);
                look.rough = get(&["Roughness"], 0.5);
                look.alpha = get(&["Alpha"], 1.0);
                look.glow = get(&["Emission Color", "Emission"], 0.0);
                look.glows = num(get(&["Emission Strength"], 1.0));
                look.through = num(get(&["Transmission Weight", "Transmission"], 0.0));
                look.ior = num(get(&["IOR"], 1.45));
                let sheen = num(get(&["Sheen Weight", "Sheen"], 0.0));
                let tint = match get(&["Sheen Tint"], 1.0) {
                    Value::Is(c) => c,
                    _ => [1.0; 4],
                };
                let far = num(get(&["Subsurface Weight", "Subsurface"], 0.0));
                let radius = input(node, &["Subsurface Radius"]).map_or([1.0; 4], |s| plain(&s));
                let long = radius[0].max(radius[1]).max(radius[2]);
                let scale = num(get(&["Subsurface Scale"], 1.0));
                let film = num(get(&["Thin Film Thickness"], 0.0));
                look.finish = Finish {
                    coat: num(get(&["Coat Weight", "Clearcoat"], 0.0)).clamp(0.0, 1.0),
                    coat_roughness: num(get(&["Coat Roughness", "Clearcoat Roughness"], 0.03)),
                    sheen: [0, 1, 2].map(|k| (sheen * tint[k]).clamp(0.0, 1.0)),
                    sheen_roughness: num(get(&["Sheen Roughness"], 0.5)),
                    subsurface: (far * scale * long).max(0.0),
                    subsurface_color: (far > 0.0 && long > 0.0)
                        .then(|| [0, 1, 2].map(|k| radius[k] / long)),
                    iridescence: f64::from(u8::from(film > 0.0)),
                    film_nm: [film; 2],
                    film_ior: num(get(&["Thin Film IOR"], 1.33)),
                    dispersion: 0.0,
                };
                look.normal =
                    input(node, &["Normal"]).and_then(|s| self.normal(t, around, &s, deep));
            }
            "ShaderNodeBsdfDiffuse"
            | "ShaderNodeSubsurfaceScattering"
            | "ShaderNodeBsdfTranslucent"
            | "ShaderNodeBsdfToon"
            | "ShaderNodeBsdfSheen"
            | "ShaderNodeBsdfVelvet"
            | "ShaderNodeEeveeSpecular" => {
                look.base = get(&["Color", "Base Color"], 0.8);
                look.rough = Value::Is([1.0; 4]);
                look.normal =
                    input(node, &["Normal"]).and_then(|s| self.normal(t, around, &s, deep));
            }
            "ShaderNodeBsdfGlossy" | "ShaderNodeBsdfAnisotropic" | "ShaderNodeBsdfMetallic" => {
                look.base = get(&["Color", "Base Color"], 0.8);
                look.rough = get(&["Roughness"], 0.2);
                look.metal = Value::Is([1.0; 4]);
                look.normal =
                    input(node, &["Normal"]).and_then(|s| self.normal(t, around, &s, deep));
            }
            "ShaderNodeBsdfGlass" | "ShaderNodeBsdfRefraction" => {
                look.base = get(&["Color"], 1.0);
                look.rough = get(&["Roughness"], 0.0);
                look.ior = num(get(&["IOR"], 1.45));
                look.through = 1.0;
            }
            "ShaderNodeEmission" | "ShaderNodeBackground" => {
                look.glow = get(&["Color"], 1.0);
                look.glows = num(get(&["Strength"], 1.0));
                look.base = Value::Is([0.0, 0.0, 0.0, 1.0]);
                look.rough = Value::Is([1.0; 4]);
            }
            "ShaderNodeBsdfTransparent" => {
                look.alpha = Value::Is([0.0; 4]);
            }
            "NodeReroute" => {
                if let Some(s) = node.list("inputs").first() {
                    return self.shader(t, around, s, deep);
                }
            }
            "ShaderNodeGroup" => {
                if let Some((tree, around, sock)) = inside(t, around, node, out) {
                    return self.shader(&tree, &around, &sock, deep);
                }
            }
            "NodeGroupInput" => {
                if let Some((tree, around, sock)) = outside(around, out) {
                    return self.shader(&tree, &around, &sock, deep);
                }
            }
            "ShaderNodeAddShader" => {
                let s = node.list("inputs");
                let two: Vec<Look> = s
                    .iter()
                    .take(2)
                    .map(|s| self.shader(t, around, s, deep))
                    .collect();
                let Ok([a, b]) = <[Look; 2]>::try_from(two) else {
                    return look;
                };
                // Mostly one of the two only glows.
                let (mut main, more) = if a.glows > 0.0 && b.glows <= 0.0 {
                    (b, a)
                } else {
                    (a, b)
                };
                if main.glows <= 0.0 {
                    (main.glow, main.glows) = (more.glow, more.glows);
                }
                return main;
            }
            "ShaderNodeMixShader" => {
                let s = node.list("inputs");
                let [by, a, b] = match &s[..] {
                    [by, a, b, ..] => [*by, *a, *b],
                    _ => return look,
                };
                let by = self.value(t, around, &by, deep);
                let (a, b) = (
                    self.shader(t, around, &a, deep),
                    self.shader(t, around, &b, deep),
                );
                let clear = |l: &Look| matches!(&l.alpha, Value::Is(c) if c[0] == 0.0);
                match (clear(&a), clear(&b), by) {
                    (true, false, by) => return Look { alpha: by, ..b },
                    (false, true, Value::Is(c)) => {
                        return Look {
                            alpha: Value::Is(c.map(|c| 1.0 - c)),
                            ..a
                        }
                    }
                    (false, true, Value::Picture(p)) => {
                        let alpha = Value::Picture(Picture {
                            inverted: !p.inverted,
                            ..p
                        });
                        return Look { alpha, ..a };
                    }
                    (_, _, by) => {
                        let by = match by {
                            Value::Is(c) => c[0],
                            _ => 0.5,
                        };
                        if by > 0.001 && by < 0.999 {
                            self.lose("of two mixed surfaces the one there is more of was read");
                        }
                        // By the angle of view (Fresnel) the first is what one mostly sees.
                        return if by > 0.5 { b } else { a };
                    }
                }
            }
            "ShaderNodeBsdfHairPrincipled" => {
                let how = hair_kind(node);
                let names = match how {
                    0 => ["Color", "", ""],
                    1 => ["Melanin", "Melanin Redness", "Tint"],
                    _ => ["Absorption Coefficient", "", ""],
                };
                let of = names.map(|n| match n {
                    "" => Value::Is([0.0; 4]),
                    n => get(&[n], 0.0),
                });
                look.rough = get(&["Roughness"], 0.3);
                look.base = match of {
                    [Value::Is(a), Value::Is(b), Value::Is(c)] => {
                        let c = hair_color(how, [a, b, c].map(|v| DVec3::new(v[0], v[1], v[2])));
                        Value::Is([c.x, c.y, c.z, 1.0])
                    }
                    [a, ..] => a,
                };
            }
            "ShaderNodeBsdfHair" => {
                look.base = get(&["Color"], 0.8);
                look.rough = get(&["RoughnessU"], 0.1);
            }
            other => {
                let name = node.s("name");
                let _ = other;
                self.note(&format!("the surface '{name}' is not known here"));
                look.base = get_plain(node);
            }
        }
        look
    }

    fn normal(
        &mut self,
        t: &Tree<'a>,
        around: &Around<'a>,
        sock: &At<'a>,
        deep: usize,
    ) -> Option<(Picture<'a>, Option<f64>)> {
        let (node, _) = t.links.get(&sock.id()).filter(|_| deep < DEEP)?;
        let kind = node.s("idname");
        let strength = input(node, &["Strength"]).map_or(1.0, |s| plain(&s)[0]);
        match &*kind {
            "ShaderNodeNormalMap" => {
                match self.value(t, around, &input(node, &["Color"])?, deep + 1) {
                    Value::Picture(p) => Some((p, None)),
                    _ => None,
                }
            }
            "ShaderNodeBump" => match self.value(t, around, &input(node, &["Height"])?, deep + 1) {
                Value::Picture(p) => Some((p, Some(strength))),
                _ => self.normal(t, around, &input(node, &["Normal"])?, deep + 1),
            },
            "NodeReroute" => self.normal(t, around, node.list("inputs").first()?, deep + 1),
            _ => None,
        }
    }
}

pub fn inside<'a>(
    t: &Tree<'a>,
    around: &Around<'a>,
    node: &At<'a>,
    out: &At<'a>,
) -> Option<(Tree<'a>, Around<'a>, At<'a>)> {
    let tree = Tree::new(&node.go("id")?);
    let ends = tree
        .nodes
        .iter()
        .filter(|n| n.s("idname") == "NodeGroupOutput");
    let end = ends.max_by_key(|n| n.n("flag") & 64)?;
    let sock = input(end, &[&out.s("identifier")])?;
    let mut around = around.clone();
    around.push((t.clone(), *node));
    (around.len() < 16).then_some((tree, around, sock))
}

fn get_plain<'a>(node: &At<'a>) -> Value<'a> {
    let c = input(node, &["Color", "Base Color"]).map(|s| plain(&s));
    Value::Is(c.unwrap_or([0.8, 0.8, 0.8, 1.0]))
}

/// Out of a group: the socket of the node around it that `out` stands for.
pub fn outside<'a>(around: &Around<'a>, out: &At<'a>) -> Option<(Tree<'a>, Around<'a>, At<'a>)> {
    let mut around = around.clone();
    let (tree, node) = around.pop()?;
    let sock = input(&node, &[&out.s("identifier")])?;
    Some((tree, around, sock))
}

/// How a hair shader is told its colour: 0 the colour itself, 1 by pigments, 2 by what it soaks up.
pub fn hair_kind(node: &At) -> i64 {
    match node.go("storage").filter(|s| s.has("parametrization")) {
        Some(s) => s.n("parametrization"),
        None => node.n("custom1"),
    }
}

/// The colour of much hair together, from what one hair soaks up. The numbers of the pigments
/// and the way from one to the other are those of the paper by Chiang and others (2016), with
/// hairs as rough around as they are by default.
pub fn hair_color(how: i64, v: [DVec3; 3]) -> DVec3 {
    const ROUGH: f64 = 0.3;
    let b = ROUGH;
    let d = 5.969 - 0.215 * b + 2.532 * b * b - 10.73 * b.powi(3)
        + 5.574 * b.powi(4)
        + 0.245 * b.powi(5);
    let soaked = |c: DVec3| c.map(|c| (c.clamp(1e-5, 1.0).ln() / d).powi(2));
    let sigma = match how {
        0 => return v[0].clamp(DVec3::ZERO, DVec3::ONE),
        1 => {
            let all = -(1.0_f64 - v[0].x.clamp(0.0, 1.0)).max(1e-4).ln();
            let red = v[1].x.clamp(0.0, 1.0);
            DVec3::new(0.506, 0.841, 1.653) * all * (1.0 - red)
                + DVec3::new(0.343, 0.733, 1.924) * all * red
                + soaked(v[2])
        }
        _ => v[0].max(DVec3::ZERO),
    };
    sigma.map(|s| (-s.sqrt() * d).exp())
}

/// Whether what is half solid blends, or is cut out where it is less than half.
pub fn blends(m: &At) -> bool {
    match m.has("surface_render_method") {
        true => m.n("surface_render_method") == 1,
        false => m.n("blend_method") == 5,
    }
}

/// The colour of a glowing body, its brightest part 1.
pub fn heat(kelvin: f64) -> [f64; 3] {
    let t = kelvin.clamp(1000.0, 40000.0) / 100.0;
    // Fitted for the screen, so back to light afterwards.
    let red = if t <= 66.0 {
        1.0
    } else {
        1.292_936 * (t - 60.0).powf(-0.133_204_76)
    };
    let green = if t <= 66.0 {
        0.390_081_6 * t.ln() - 0.631_841_4
    } else {
        1.129_890_9 * (t - 60.0).powf(-0.075_514_85)
    };
    let blue = if t >= 66.0 {
        1.0
    } else if t <= 19.0 {
        0.0
    } else {
        0.543_206_8 * (t - 10.0).ln() - 1.196_254_1
    };
    [red, green, blue].map(|c| image::from_srgb(c.clamp(0.0, 1.0)))
}

pub fn ramp(band: &At, x: f64) -> [f64; 4] {
    let n = band.n("tot").clamp(1, 32) as usize;
    let Some(first) = band.sub("data") else {
        return [0.5; 4];
    };
    let stops = first.next_to(n);
    let color = |s: &At| [s.f("r"), s.f("g"), s.f("b"), s.f("a")];
    let next = stops.iter().position(|s| s.f("pos") > x);
    match next {
        Some(0) => color(&stops[0]),
        None => stops.last().map_or([0.5; 4], color),
        Some(i) => {
            let (a, b) = (&stops[i - 1], &stops[i]);
            let u = (x - a.f("pos")) / (b.f("pos") - a.f("pos")).max(1e-9);
            // 2: steps without anything in between... the rest is near enough to straight.
            let u = if band.n("ipotype") == 4 { 0.0 } else { u };
            let (a, b) = (color(a), color(b));
            [0, 1, 2, 3].map(|k| a[k] + (b[k] - a[k]) * u)
        }
    }
}

/// What patterns ask for while they are painted.
struct Near<'n, 'a, 'l> {
    materials: &'n mut Materials<'a, 'l>,
    doc: &'n mut Document,
    seen: &'n dyn Fn(&At) -> DMat4,
}

impl Around3 for Near<'_, '_, '_> {
    fn pixels(&mut self, space: &str, at: &At) -> Option<Arc<Pixels>> {
        if let Some(p) = self.materials.pixels.get(&at.id()) {
            return p.clone();
        }
        let png = self.materials.bytes(self.doc, at);
        // Colours are stored for the screen, other things as they are.
        let data = !matches!(space, "" | "sRGB") && !space.starts_with("sRGB");
        let made = png
            .and_then(|b| Pixels::new(&b, data, at.n("alpha_mode")))
            .map(Arc::new);
        self.materials.pixels.insert(at.id(), made.clone());
        made
    }

    fn seen(&self, of: &At) -> DMat4 {
        (self.seen)(of)
    }
}

impl<'a, 'l> Materials<'a, 'l> {
    pub fn new(load: Loader<'l>) -> Self {
        Materials {
            load,
            seen: HashMap::new(),
            images: HashMap::new(),
            stored: HashMap::new(),
            colored: BTreeSet::new(),
            from: Vec::new(),
            lost: HashMap::new(),
            painted: 0,
            done: BTreeSet::new(),
            pixels: HashMap::new(),
            bare: HashMap::new(),
        }
    }

    /// The colours of a picture, as they are stored.
    pub fn stored(&mut self, doc: &mut Document, i: &At) -> Option<Arc<Pixels>> {
        if let Some(p) = self.bare.get(&i.id()) {
            return p.clone();
        }
        let png = self.bytes(doc, i);
        let made = png.and_then(|b| Pixels::new(&b, true, 2)).map(Arc::new);
        self.bare.insert(i.id(), made.clone());
        made
    }

    /// The number of a material in the document.
    pub fn take(&mut self, doc: &mut Document, m: &At<'a>) -> usize {
        if let Some(i) = self.seen.get(&m.id()) {
            return *i;
        }
        let made = self.read(doc, m);
        doc.materials.push(made);
        self.from.push(*m);
        self.seen.insert(m.id(), doc.materials.len() - 1);
        doc.materials.len() - 1
    }

    /// The material painted onto a mesh: its number, and where the corners of the faces lie in
    /// its pictures, if it has any.
    pub fn paint(
        &mut self,
        doc: &mut Document,
        m: usize,
        g: &Ground,
        seen: &dyn Fn(&At) -> DMat4,
        version: u32,
    ) -> (usize, Option<Vec<Vec<[f32; 2]>>>) {
        let (from, as_read) = (self.from[m], doc.materials[m].clone());
        // Many at once get by with less each.
        let size = [1024, 512, 256][(self.painted / 24).min(2)];
        let mut near = Near {
            materials: self,
            doc,
            seen,
        };
        let made = paint::paint(&from, &as_read, g, &mut near, version, size);
        let name = as_read.name.clone().unwrap_or_default();
        let Some(made) = made else {
            for n in self.lost.get(&m).into_iter().flatten() {
                doc.warnings.push(format!("material '{name}': {n}"));
            }
            return (m, None);
        };
        self.painted += usize::from(made.uvs.is_some());
        let mut material = made.material;
        for (_, i) in &mut material.textures {
            *i += doc.images.len();
        }
        doc.images.extend(made.images);
        for n in made.notes {
            let n = format!("material '{name}': {n}");
            if !doc.warnings.contains(&n) {
                doc.warnings.push(n);
            }
        }
        // The first takes the place of what was read, others have one of their own.
        if self.done.insert(m) || made.uvs.is_none() {
            doc.materials[m] = material;
            return (m, made.uvs);
        }
        material.name = Some(format!("{name}_{}", g.name));
        doc.materials.push(material);
        self.from.push(from);
        (doc.materials.len() - 1, made.uvs)
    }

    /// A material on hair whose colour goes by where it is: the material without pictures, and
    /// the colour at each of the spots.
    pub fn strands(
        &mut self,
        doc: &mut Document,
        m: usize,
        spots: &[super::pattern::Spot],
        (world, name): (DMat4, &str),
        seen: &dyn Fn(&At) -> DMat4,
        version: u32,
    ) -> Option<(usize, Vec<[f32; 3]>)> {
        let (from, as_read) = (self.from[m], doc.materials[m].clone());
        let mut near = Near {
            materials: self,
            doc,
            seen,
        };
        let (mut material, colors, notes) =
            paint::along(&from, &as_read, spots, world, &mut near, version)?;
        let of = as_read.name.unwrap_or_default();
        for n in notes {
            let n = format!("material '{of}': {n}");
            if !doc.warnings.contains(&n) {
                doc.warnings.push(n);
            }
        }
        material.name = Some(format!("{of}_{name}"));
        doc.materials.push(material);
        self.from.push(from);
        Some((doc.materials.len() - 1, colors))
    }

    /// The bytes of a picture as PNG.
    fn bytes(&mut self, doc: &mut Document, i: &At) -> Option<Vec<u8>> {
        if let Some(b) = self.images.get(&i.id()) {
            return b.clone();
        }
        let packed = i
            .list("packedfiles")
            .first()
            .and_then(|p| p.go("packedfile"));
        let packed = packed.or_else(|| i.go("packedfile"));
        let path = i.s("name").replace('\\', "/");
        let name = i.name();
        let from = match packed.and_then(|p| Some((p, p.bytes("data")?))) {
            Some((p, b)) => Ok(b[..(p.n("size").max(0) as usize).min(b.len())].to_vec()),
            None if path.is_empty() => {
                Err("it was painted or made in Blender and not saved; pack it into the file".into())
            }
            None => match path.strip_prefix("//") {
                Some(p) => (self.load)(p),
                // From somewhere on another computer: perhaps it lies beside the file.
                None => (self.load)(path.rsplit('/').next().unwrap_or(&path)),
            },
        };
        let png = from.and_then(|b| image::to_png(b, &name));
        let png = match png {
            Ok(p) => Some(p),
            Err(e) => {
                doc.warnings
                    .push(format!("the picture '{name}' is missing: {e}"));
                None
            }
        };
        self.images.insert(i.id(), png.clone());
        png
    }

    fn store(&mut self, doc: &mut Document, name: String, png: Vec<u8>) -> usize {
        doc.images.push(GImage {
            name: Some(name),
            png: Some(png),
        });
        doc.images.len() - 1
    }

    /// A picture as it is, stored once for all that use it.
    fn whole(&mut self, doc: &mut Document, i: &At<'a>) -> Option<usize> {
        if let Some(k) = self.stored.get(&(i.id(), "whole")) {
            return Some(*k);
        }
        let png = self.bytes(doc, i)?;
        let k = self.store(doc, i.name(), png);
        self.stored.insert((i.id(), "whole"), k);
        Some(k)
    }

    fn read(&mut self, doc: &mut Document, m: &At<'a>) -> GMaterial {
        let name = m.name();
        let mut r = Reader {
            notes: BTreeSet::new(),
            lost: BTreeSet::new(),
            colored: false,
            marker: std::marker::PhantomData,
        };
        let tree = m
            .go("nodetree")
            .filter(|_| m.n("use_nodes") != 0 || !m.has("use_nodes"));
        let mut attenuation = None;
        let look = match tree {
            None => Look {
                base: Value::Is([m.f("r"), m.f("g"), m.f("b"), 1.0]),
                metal: Value::Is([m.f("metallic"); 4]),
                rough: Value::Is([m.f("roughness"); 4]),
                ..Default::default()
            },
            Some(t) => {
                let t = Tree::new(&t);
                let end = t.end();
                let volume = end
                    .as_ref()
                    .and_then(|e| t.links.get(&input(e, &["Volume"])?.id()));
                if let Some((v, _)) = volume {
                    let kind = v.s("idname");
                    if kind == "ShaderNodeVolumeAbsorption" {
                        let c = input(v, &["Color"]).map_or([1.0; 4], |s| plain(&s));
                        let d = input(v, &["Density"]).map_or(1.0, |s| plain(&s)[0]);
                        if d > 0.0 {
                            attenuation = Some(([0, 1, 2].map(|k| (c[k] - 1.0).exp()), 1.0 / d));
                        }
                    } else {
                        r.note("smoke or fog inside it was left out");
                    }
                }
                match end.and_then(|e| input(&e, &["Surface"])) {
                    Some(s) => r.shader(&t, &Vec::new(), &s, 0),
                    None => Look::default(),
                }
            }
        };
        let at = doc.materials.len();
        if r.colored {
            self.colored.insert(at);
        }
        let made = self.build(doc, m, &name, look, &mut r);
        if !r.lost.is_empty() {
            self.lost.insert(at, r.lost);
        }
        for n in r.notes {
            doc.warnings.push(format!("material '{name}': {n}"));
        }
        GMaterial {
            attenuation: attenuation.filter(|_| made.transmission > 0.0),
            ..made
        }
    }

    fn build(
        &mut self,
        doc: &mut Document,
        m: &At<'a>,
        name: &str,
        look: Look<'a>,
        r: &mut Reader,
    ) -> GMaterial {
        let mut textures: Vec<(String, usize)> = Vec::new();
        let mut place = None;
        let mut lies = |p: &Picture, r: &mut Reader| match place {
            None => place = Some(p.place),
            Some(q) if q != p.place => {
                r.lose("its pictures lie in different ways; the first way is used for all")
            }
            _ => {}
        };
        let mut base = [1.0; 3];
        let mut solid = 1.0;
        let mut under = None;
        match &look.base {
            Value::Is(c) => base = [c[0], c[1], c[2]],
            Value::Points(c) => base = *c,
            Value::Picture(p) => {
                if p.channel.is_some() || p.inverted {
                    r.lose("one channel of a picture, or its opposite, as a colour was read as the picture");
                }
                if let Some(i) = self.whole(doc, &p.image) {
                    textures.push(("base_color".into(), i));
                    base = p.times;
                    under = Some(p.image);
                    lies(p, r);
                }
            }
        }
        // Holes: the picture's own, or those of another.
        let (mut cutoff, mut blend) = (None, false);
        match &look.alpha {
            Value::Is(c) => solid = c[0].clamp(0.0, 1.0),
            Value::Points(_) => {}
            Value::Picture(p) => {
                blend = blends(m);
                blend &= p.above.is_none();
                cutoff = (!blend).then_some(p.above.unwrap_or(0.5).clamp(0.0, 1.0));
                if blend {
                    solid = p.times[0].clamp(0.0, 1.0);
                }
                let own = p.channel == Some(3)
                    && !p.inverted
                    && under.is_some_and(|u| u.id() == p.image.id());
                if !own {
                    let mask = self.bytes(doc, &p.image);
                    let mask = mask.and_then(|b| image::grey(&b, p.channel.unwrap_or(0), 1.0).ok());
                    let below = under.and_then(|u| self.bytes(doc, &u));
                    let made = mask.map(|k| image::with_holes(below.as_deref(), &k));
                    if let Some(Ok(png)) = made {
                        let i = self.store(doc, format!("{name}_cut"), png);
                        textures.retain(|t| t.0 != "base_color");
                        textures.push(("base_color".into(), i));
                    }
                    if p.inverted {
                        r.lose("a mask that is meant the other way round was read as it is");
                    }
                }
            }
        }
        let num = |v: &Value| match v {
            Value::Is(c) => c[0].clamp(0.0, 1.0),
            Value::Picture(p) => p.times[0].clamp(0.0, 1.0),
            Value::Points(_) => 0.5,
        };
        let (rough, metal) = (num(&look.rough), num(&look.metal));
        let mut channel = |doc: &mut Document, v: &Value<'a>, r: &mut Reader| match v {
            Value::Picture(p) => {
                lies(p, r);
                Some((
                    self.bytes(doc, &p.image)?,
                    p.channel.unwrap_or(0),
                    p.inverted,
                ))
            }
            _ => None,
        };
        let (a, b) = (channel(doc, &look.rough, r), channel(doc, &look.metal, r));
        if a.is_some() || b.is_some() {
            fn view(c: &Option<(Vec<u8>, usize, bool)>) -> Option<image::Channel<'_>> {
                c.as_ref().map(|(png, channel, inverted)| image::Channel {
                    png,
                    channel: *channel,
                    inverted: *inverted,
                })
            }
            match image::pack(view(&a), view(&b)) {
                Ok(png) => {
                    let i = self.store(doc, format!("{name}_surface"), png);
                    textures.push(("metallic_roughness".into(), i));
                }
                Err(e) => r.note(&e),
            }
        }
        if let Some((p, height)) = &look.normal {
            let made = match height {
                None => self.whole(doc, &p.image),
                Some(by) => self
                    .bytes(doc, &p.image)
                    .and_then(|b| image::normals_of_heights(&b, *by).ok())
                    .map(|png| self.store(doc, format!("{name}_bumps"), png)),
            };
            if let Some(i) = made {
                textures.push(("normal".into(), i));
                lies(p, r);
            }
        }
        let emissive = match &look.glow {
            Value::Is(c) => [0, 1, 2].map(|k| (c[k] * look.glows).max(0.0)),
            Value::Picture(p) if look.glows > 0.0 => match self.whole(doc, &p.image) {
                Some(i) => {
                    textures.push(("emissive".into(), i));
                    lies(p, r);
                    p.times.map(|t| t * look.glows)
                }
                None => [0.0; 3],
            },
            _ => [0.0; 3],
        };
        GMaterial {
            name: Some(name.to_owned()),
            base_color: [base[0], base[1], base[2], solid].map(|v| v.clamp(0.0, 1.0)),
            metallic: metal,
            roughness: rough,
            emissive,
            alpha_cutoff: cutoff,
            alpha_blend: blend,
            attenuation: None,
            transmission: look.through.clamp(0.0, 1.0),
            ior: look.ior.clamp(1.0, 3.0),
            finish: look.finish,
            // Bit 2: the back is not drawn.
            double_sided: m.n("blend_flag") & 4 == 0,
            textures,
            place: place.unwrap_or_default(),
        }
    }

    /// How strongly a material glows.
    pub fn strength(m: &At<'a>) -> f64 {
        let Some(t) = m.go("nodetree") else {
            return 1.0;
        };
        let one = |n: At<'a>| {
            let name = match &*n.s("idname") {
                "ShaderNodeBsdfPrincipled" => "Emission Strength",
                "ShaderNodeEmission" => "Strength",
                _ => return None,
            };
            let all = n.list("inputs");
            Some(plain(all.iter().find(|s| s.s("name") == name)?)[0])
        };
        t.list("nodes").into_iter().find_map(one).unwrap_or(1.0)
    }

    /// Which field of a material a number of one of its nodes is, for what moves it, and what
    /// it is at rest.
    pub fn field(m: &At<'a>, of: &Spot) -> Option<(&'static str, [f64; 4])> {
        let t = m.go("nodetree")?;
        let node = t
            .list("nodes")
            .into_iter()
            .find(|n| n.s("name") == of.node)?;
        let all = node.list(if of.out { "outputs" } else { "inputs" });
        let sock = match &of.socket {
            Ok(k) => *all.get(*k)?,
            Err(name) => *all.iter().find(|s| s.s("name") == **name)?,
        };
        let what = match (&*node.s("idname"), &*sock.s("name")) {
            ("ShaderNodeRGB", _) => {
                // A colour that the picture is multiplied by, if nothing else is done to it.
                let links = Tree::new(&t).links;
                let mut at = node.id();
                let mut what = None;
                for _ in 0..DEEP {
                    let to = |n: At<'a>| {
                        let from = |s: &At<'a>| links.get(&s.id()).is_some_and(|l| l.0.id() == at);
                        let into = n
                            .list("inputs")
                            .into_iter()
                            .find(from)?
                            .s("name")
                            .to_string();
                        Some((n, into))
                    };
                    let (next, into) = t.list("nodes").into_iter().find_map(to)?;
                    match &*next.s("idname") {
                        "ShaderNodeBsdfPrincipled" => {
                            what = Some(match &into[..] {
                                "Base Color" => "base_color",
                                "Emission Color" | "Emission" => "glow",
                                _ => return None,
                            });
                            break;
                        }
                        "ShaderNodeMix" | "ShaderNodeMixRGB" => at = next.id(),
                        _ => return None,
                    }
                }
                what?
            }
            (_, "Base Color")
            | ("ShaderNodeBsdfDiffuse" | "ShaderNodeBsdfGlossy" | "ShaderNodeBsdfGlass", "Color") => {
                "base_color"
            }
            ("ShaderNodeBsdfPrincipled", "Alpha") => "alpha",
            (_, "Metallic") => "metallic",
            (_, "Roughness") => "roughness",
            (_, "Emission Strength") | ("ShaderNodeEmission", "Strength") => "strength",
            ("ShaderNodeBsdfPrincipled", "Emission Color" | "Emission")
            | ("ShaderNodeEmission", "Color") => "glow",
            (_, "Transmission Weight" | "Transmission") => "transmission",
            ("ShaderNodeMapping", "Location") if node.n("custom1") != 1 => "location",
            ("ShaderNodeMapping", "Rotation") if node.n("custom1") != 1 => "rotation",
            ("ShaderNodeMapping", "Scale") if node.n("custom1") != 1 => "scale",
            _ => return None,
        };
        Some((what, plain(&sock)))
    }
}

/// A number in a tree of nodes.
pub struct Spot {
    node: String,
    out: bool,
    /// Its place among the sockets, or its name.
    socket: Result<usize, String>,
}

impl Spot {
    /// From `nodes["..."].inputs[3].default_value`, or the name in place of the 3.
    pub fn of(path: &str) -> Option<Spot> {
        let plain = |s: &str| s.replace("\\\"", "\"");
        let rest = path.strip_prefix("nodes[\"")?;
        let (name, rest) = rest.split_once("\"].")?;
        let (out, rest) = match rest.strip_prefix("outputs[") {
            Some(r) => (true, r),
            None => (false, rest.strip_prefix("inputs[")?),
        };
        let inner = rest.strip_suffix("].default_value")?;
        let socket = match inner.strip_prefix('"').and_then(|i| i.strip_suffix('"')) {
            Some(name) => Err(plain(name)),
            None => Ok(inner.parse().ok()?),
        };
        Some(Spot {
            node: plain(name),
            out,
            socket,
        })
    }
}
