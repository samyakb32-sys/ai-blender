//! Geometry nodes: the node groups of a modifier, worked out as far as their nodes are known.
//! What each node does was found by comparing results with those Blender gives.
//!
//! A geometry socket leads to a shape. Any other leads to a field: numbers that are worked out
//! for the points, edges or faces of the shape where they are used.

mod fields;
pub mod geo;
mod lines;
mod make;
pub mod solids;

use super::file::{At, Place};
use super::material::Tree;
use super::modify::Others;
use geo::{of3, Attr, Geo, On, Part, V};
use glam::{DQuat, DVec3, EulerRot};
use std::collections::{BTreeSet, HashMap};
use std::rc::Rc;

/// How many nodes may come one after the other.
const DEEP: usize = 400;
/// Most points of everything that is made on the way.
pub const MOST: usize = 4_000_000;
/// Most rounds of a repeat zone.
const ROUNDS: i64 = 2_000;
/// The most elements a zone is gone through for.
const EACH: usize = 20_000;

/// A tree of nodes at one place: in which group, and in which round of a zone that repeats.
struct Scope<'a> {
    id: usize,
    /// The same for all rounds.
    place: usize,
    tree: Rc<Tree<'a>>,
    up: Option<(Rc<Scope<'a>>, At<'a>)>,
    /// The output node of a zone, the round, and where the zone is.
    round: Option<(i64, usize, Rc<Scope<'a>>)>,
}

/// A node where it is.
#[derive(Clone)]
struct Node<'a> {
    at: At<'a>,
    sc: Rc<Scope<'a>>,
}

/// What a socket leads to.
enum Source<'a> {
    Plain(At<'a>),
    Made(Node<'a>, At<'a>),
    Param(String, At<'a>),
}

/// The values of a field: one for all, or one for each.
type Col = Rc<Vec<V>>;

/// What a field is worked out for.
#[derive(Clone)]
pub struct Ctx {
    id: usize,
    geo: Rc<Geo>,
    part: Part,
    on: On,
    n: usize,
}

/// What a node makes, by the names of its outputs.
type Made = Vec<(&'static str, Geo)>;
type Shapes = Rc<Vec<(String, Rc<Geo>)>>;

pub struct Maker<'a, 'o> {
    object: At<'a>,
    m: At<'a>,
    others: &'o mut dyn Others,
    given: Rc<Geo>,
    pub notes: BTreeSet<String>,
    scopes: HashMap<(usize, usize, i64), Rc<Scope<'a>>>,
    next: usize,
    cols: HashMap<(usize, usize, usize), Col>,
    shapes: HashMap<(usize, usize), Shapes>,
    deep: usize,
    /// What the input node of a zone for each element gives in one of its rounds.
    each: HashMap<usize, HashMap<String, V>>,
}

fn at(c: &[V], i: usize) -> V {
    match c {
        [one] => *one,
        all => all.get(i).copied().unwrap_or(V::ZERO),
    }
}

fn yes(v: V) -> bool {
    v.x > 0.0
}

fn bit(b: bool) -> V {
    V::splat(f64::from(u8::from(b)))
}

fn turn(v: V) -> DQuat {
    let q = DQuat::from_vec4(v);
    if q.length_squared() > 1e-12 {
        q.normalize()
    } else {
        DQuat::IDENTITY
    }
}

/// From turns about X, then Y, then Z.
fn euler(v: DVec3) -> DQuat {
    DQuat::from_euler(EulerRot::ZYX, v.z, v.y, v.x)
}

fn to_euler(q: DQuat) -> DVec3 {
    let (z, y, x) = q.to_euler(EulerRot::ZYX);
    DVec3::new(x, y, z)
}

const NUMBER: i64 = 0;
const VECTOR: i64 = 1;
const COLOR: i64 = 2;
const YES: i64 = 4;
const WHOLE: i64 = 6;
const GEOMETRY: i64 = 10;
const TURN: i64 = 14;

/// A value of one kind of socket for another.
fn turned_into(v: V, from: i64, to: i64) -> V {
    if from == to {
        return v;
    }
    let mean = |v: V| (v.x + v.y + v.z) / 3.0;
    let number = match from {
        VECTOR => mean(v),
        COLOR => v.x * 0.2126 + v.y * 0.7152 + v.z * 0.0722,
        _ => v.x,
    };
    match (from, to) {
        (TURN, VECTOR) => of3(to_euler(turn(v))),
        (VECTOR, TURN) => euler(v.truncate()).into(),
        (VECTOR | COLOR, VECTOR) => v,
        (VECTOR, COLOR) => v.truncate().extend(1.0),
        (_, COLOR) => DVec3::splat(number).extend(1.0),
        (VECTOR | COLOR, YES) => bit(v.truncate() != DVec3::ZERO && number > 0.0),
        (_, YES) => bit(number > 0.0),
        (_, WHOLE) => V::splat(number.trunc()),
        _ => V::splat(number),
    }
}

/// A socket that is in use, by its name.
fn input<'a>(node: &At<'a>, name: &str) -> Option<At<'a>> {
    let all: Vec<_> = node.list("inputs");
    let on = || all.iter().filter(|s| s.n("flag") & 8 == 0);
    on().find(|s| s.s("identifier") == name)
        .or_else(|| on().find(|s| s.s("name") == name))
        .copied()
}

/// What a socket is set to where nothing comes in.
fn set_to(s: &At) -> V {
    let Some(v) = s.go("default_value") else {
        return V::ZERO;
    };
    match v.kind() {
        "bNodeSocketValueRGBA" => V::from_array(v.v("value")),
        "bNodeSocketValueVector" | "bNodeSocketValueIntVector" => {
            of3(DVec3::from_array(v.v("value")))
        }
        "bNodeSocketValueRotation" => euler(DVec3::from_array(v.v("value_euler"))).into(),
        _ => V::splat(v.f("value")),
    }
}

/// Changes what the modifier is given; says what was not done.
pub fn run<'a>(
    object: &At<'a>,
    m: &At<'a>,
    given: Geo,
    others: &mut (dyn Others + '_),
) -> Result<(Geo, BTreeSet<String>), String> {
    let group = m.go("node_group").ok_or("its node group is missing")?;
    let mut me = Maker {
        object: *object,
        m: *m,
        others,
        given: Rc::new(given),
        notes: BTreeSet::new(),
        scopes: HashMap::new(),
        next: 1,
        cols: HashMap::new(),
        shapes: HashMap::new(),
        deep: 0,
        each: HashMap::new(),
    };
    let sc = Rc::new(Scope {
        id: 0,
        place: 0,
        tree: Rc::new(Tree::new(&group)),
        up: None,
        round: None,
    });
    let end = end(&sc.tree).ok_or("its nodes have no output")?;
    let of = |s: &At| s.n("type") == GEOMETRY;
    let sock = end.list("inputs").into_iter().find(of);
    let sock = sock.ok_or("its nodes make no shape")?;
    let made = me.shape(&sock, &sc);
    Ok(((*made).clone(), me.notes))
}

fn end<'a>(t: &Tree<'a>) -> Option<At<'a>> {
    let ends = t
        .nodes
        .iter()
        .filter(|n| n.s("idname") == "NodeGroupOutput");
    ends.max_by_key(|n| n.n("flag") & 64).copied()
}

/// Whether a group or one in it goes by the time.
pub fn goes_on(m: &At) -> bool {
    fn any(t: &At, deep: usize) -> bool {
        let moves = t.go("adt").is_some_and(|a| a.go("action").is_some());
        moves
            || t.list("nodes").iter().any(|n| {
                n.s("idname") == "GeometryNodeInputSceneTime"
                    || deep < 8
                        && n.s("idname") == "GeometryNodeGroup"
                        && n.go("id").is_some_and(|g| any(&g, deep + 1))
            })
    }
    m.go("node_group").is_some_and(|g| any(&g, 0))
}

/// The other objects that the nodes of a modifier take.
pub fn things<'a>(m: &At<'a>) -> Vec<At<'a>> {
    fn add<'a>(t: &At<'a>, deep: usize, out: &mut Vec<At<'a>>) {
        for n in t.list("nodes") {
            let all = n.list("inputs").into_iter().filter(|s| s.n("type") == 8);
            out.extend(all.filter_map(|s| s.go("default_value")?.go("value")));
            if let Some(g) = n.go("id") {
                if g.is("Object") {
                    out.push(g);
                } else if deep < 8 && n.s("idname") == "GeometryNodeGroup" {
                    add(&g, deep + 1, out);
                }
            }
        }
    }
    let mut out = Vec::new();
    let set = m.sub("settings").and_then(|s| s.go("properties"));
    let set = set.and_then(|s| s.sub("data")).map(|d| d.list("group"));
    let set = set.unwrap_or_default();
    let own = set.iter().filter_map(|p| p.sub("data")?.go("pointer"));
    out.extend(own.filter(|o| o.is("Object")));
    if let Some(g) = m.go("node_group") {
        add(&g, 0, &mut out);
    }
    out
}

impl<'a> Maker<'a, '_> {
    fn note(&mut self, s: impl Into<String>) {
        self.notes.insert(s.into());
    }

    fn unknown(&mut self, n: &Node<'a>) {
        let kind = n.at.s("idname");
        let kind = kind
            .trim_start_matches("GeometryNode")
            .trim_start_matches("FunctionNode");
        self.note(format!(
            "the node {kind} is not known here and was passed by"
        ));
    }

    fn fresh(&mut self) -> usize {
        self.next += 1;
        self.next
    }

    fn inner(&mut self, sc: &Rc<Scope<'a>>, node: &At<'a>) -> Option<Rc<Scope<'a>>> {
        let key = (sc.id, node.id(), -1);
        if let Some(s) = self.scopes.get(&key) {
            return Some(s.clone());
        }
        let group = node.go("id")?;
        let mut up = sc.up.as_ref();
        let mut deep = 0;
        while let Some(u) = up {
            deep += 1;
            up = u.0.up.as_ref();
        }
        if deep > 30 {
            return None;
        }
        let id = self.fresh();
        // The same place whichever round it is.
        let place = match sc.id == sc.place {
            true => id,
            false => {
                let same = sc.round.as_ref().map(|r| r.2.clone());
                same.and_then(|s| self.inner(&s, node))
                    .map_or(id, |s| s.place)
            }
        };
        let made = Rc::new(Scope {
            id,
            place,
            tree: Rc::new(Tree::new(&group)),
            up: Some((sc.clone(), *node)),
            round: None,
        });
        self.scopes.insert(key, made.clone());
        Some(made)
    }

    fn round(&mut self, sc: &Rc<Scope<'a>>, end: &At<'a>, i: i64) -> Rc<Scope<'a>> {
        let key = (sc.id, end.id(), i);
        if let Some(s) = self.scopes.get(&key) {
            return s.clone();
        }
        let made = Rc::new(Scope {
            id: self.fresh(),
            place: sc.place,
            tree: sc.tree.clone(),
            up: sc.up.clone(),
            round: Some((i, end.id(), sc.clone())),
        });
        self.scopes.insert(key, made.clone());
        made
    }

    /// The input node that belongs to the output node of a zone.
    fn start(sc: &Scope<'a>, end: &At<'a>, kind: &str) -> Option<At<'a>> {
        let all = sc.tree.nodes.iter();
        all.filter(|n| n.s("idname") == kind)
            .find(|n| {
                let s = n.go("storage");
                s.is_some_and(|s| s.n("output_node_id") == end.n("identifier"))
            })
            .copied()
    }

    /// Goes back through everything that only passes on.
    fn source(&mut self, sock: &At<'a>, sc: &Rc<Scope<'a>>) -> Source<'a> {
        self.source_by(sock, sc, None)
    }

    /// The same, where several come in by the one that is named.
    fn source_by(
        &mut self,
        sock: &At<'a>,
        sc: &Rc<Scope<'a>>,
        mut by: Option<(At<'a>, At<'a>)>,
    ) -> Source<'a> {
        let (mut sock, mut sc) = (*sock, sc.clone());
        for _ in 0..2_000 {
            let link = by.take();
            let link = link.or_else(|| sc.tree.links.get(&sock.id()).copied());
            let Some((node, out)) = link else {
                return Source::Plain(sock);
            };
            let kind = node.s("idname");
            let name = out.s("identifier");
            if node.n("flag") & 512 != 0 || kind == "NodeReroute" {
                let inputs = node.list("inputs");
                let fits = |s: &&At| s.n("type") == out.n("type") && s.n("flag") & 8 == 0;
                match inputs.iter().find(fits).or(inputs.first()) {
                    Some(s) => sock = *s,
                    None => return Source::Plain(out),
                }
                continue;
            }
            match &*kind {
                "NodeGroupInput" => match sc.up.clone() {
                    None => return Source::Param(name, out),
                    Some((up, node)) => match input(&node, &name) {
                        Some(s) => (sock, sc) = (s, up),
                        None => return Source::Plain(out),
                    },
                },
                "GeometryNodeGroup" | "ShaderNodeGroup" => {
                    let inside = self.inner(&sc, &node);
                    let found = inside.and_then(|s| {
                        let end = end(&s.tree)?;
                        Some((input(&end, &name)?, s))
                    });
                    match found {
                        Some(f) => (sock, sc) = f,
                        None => return Source::Plain(out),
                    }
                }
                "GeometryNodeRepeatOutput" => {
                    let Some(begin) = Self::start(&sc, &node, "GeometryNodeRepeatInput") else {
                        return Source::Plain(out);
                    };
                    let here = Node {
                        at: begin,
                        sc: sc.clone(),
                    };
                    let rounds = self.one(&here, "Iterations").x as i64;
                    if rounds > ROUNDS {
                        self.note(format!("a zone repeats {rounds} times; {ROUNDS} were done"));
                    }
                    let rounds = rounds.min(ROUNDS);
                    // One round after the other, or what they need gets too deep.
                    let shapes = node.list("inputs");
                    let shapes = shapes.iter().filter(|s| s.n("type") == GEOMETRY);
                    for s in shapes.copied().collect::<Vec<_>>() {
                        for i in 0..rounds - 1 {
                            let sc = self.round(&sc, &node, i);
                            self.shape(&s, &sc);
                        }
                    }
                    if rounds > 0 {
                        sc = self.round(&sc, &node, rounds - 1);
                    }
                    let from = if rounds > 0 { &node } else { &begin };
                    match input(from, &name) {
                        Some(s) => sock = s,
                        None => return Source::Plain(out),
                    }
                }
                "GeometryNodeRepeatInput" => {
                    let Some((i, end, before)) = &sc.round else {
                        return Source::Plain(out);
                    };
                    let (i, before) = (*i, before.clone());
                    let end = sc.tree.nodes.iter().find(|n| n.id() == *end).copied();
                    let Some(end) = end else {
                        return Source::Plain(out);
                    };
                    if name == "Iteration" {
                        return Source::Made(Node { at: node, sc }, out);
                    }
                    let from = if i == 0 { &node } else { &end };
                    let Some(s) = input(from, &name) else {
                        return Source::Plain(out);
                    };
                    sock = s;
                    sc = match i {
                        0 => before,
                        _ => self.round(&before, &end, i - 1),
                    };
                }
                "GeometryNodeSimulationOutput" => {
                    self.note("a simulation zone stands still at its start");
                    let begin = Self::start(&sc, &node, "GeometryNodeSimulationInput");
                    match begin.and_then(|b| input(&b, &name)) {
                        Some(s) => sock = s,
                        None => return Source::Plain(out),
                    }
                }
                "GeometryNodeSimulationInput" => match input(&node, &name) {
                    Some(s) => sock = s,
                    None => return Source::Plain(out),
                },
                "GeometryNodeSwitch" | "GeometryNodeIndexSwitch" | "GeometryNodeMenuSwitch"
                    if !is_field(out.n("type")) =>
                {
                    let here = Node {
                        at: node,
                        sc: sc.clone(),
                    };
                    match self.chosen(&here) {
                        Some(s) => sock = s,
                        None => return Source::Plain(out),
                    }
                }
                "GeometryNodeBake" => match input(&node, &name) {
                    Some(s) => sock = s,
                    None => return Source::Plain(out),
                },
                _ => return Source::Made(Node { at: node, sc }, out),
            }
        }
        Source::Plain(sock)
    }

    /// Which input a switch takes, where it is the same for all.
    fn chosen(&mut self, n: &Node<'a>) -> Option<At<'a>> {
        let name = match &*n.at.s("idname") {
            "GeometryNodeSwitch" => match yes(self.one(n, "Switch")) {
                true => "True".into(),
                false => "False".into(),
            },
            "GeometryNodeIndexSwitch" => {
                let i = self.one(n, "Index").x.round();
                format!("Item_{i}")
            }
            _ => {
                let m = input(&n.at, "Menu")?;
                let m = self.menu(&m, &n.sc);
                format!("Item_{m}")
            }
        };
        input(&n.at, &name)
    }

    /// What the modifier sets for an input of its group, as its file block and its kind.
    fn param(&self, name: &str) -> Option<At<'a>> {
        let all = self.m.sub("settings")?.go("properties")?.sub("data")?;
        let all = all.list("group");
        all.into_iter().find(|p| p.s("name") == name)
    }

    /// An input of the group where the modifier says nothing.
    fn declared(&self, name: &str) -> Option<At<'a>> {
        fn find<'a>(panel: &At<'a>, name: &str, deep: usize) -> Option<At<'a>> {
            let n = panel.n("items_num").clamp(0, 10_000) as usize;
            panel
                .row("items_array", n)
                .into_iter()
                .flatten()
                .find_map(|i| {
                    if i.has("items_array") {
                        return (deep < 20).then(|| find(&i, name, deep + 1)).flatten();
                    }
                    let own = i.has("identifier") && i.text("identifier") == name;
                    own.then(|| i.go("socket_data")).flatten()
                })
        }
        let g = self.m.go("node_group")?;
        find(&g.sub("tree_interface")?.sub("root_panel")?, name, 0)
    }

    /// The number an input of the group has.
    fn param_value(&mut self, name: &str, out: &At<'a>) -> V {
        let kind = out.n("type");
        let Some(p) = self.param(name) else {
            return match self.declared(name) {
                Some(d) if kind == TURN => euler(DVec3::from_array(d.v("value_euler"))).into(),
                Some(d) if kind == COLOR => V::from_array(d.v("value")),
                Some(d) if kind == VECTOR => of3(DVec3::from_array(d.v("value"))),
                Some(d) => V::splat(d.f("value")),
                None => set_to(out),
            };
        };
        let Some(d) = p.sub("data") else {
            return V::ZERO;
        };
        let mut v = match p.n("type") {
            5 => {
                let kind = match p.n("subtype") {
                    1 => "int",
                    8 => "double",
                    10 => "char",
                    _ => "float",
                };
                let all = d.numbers("pointer", kind);
                let at = |i: usize| all.get(i).copied().unwrap_or(0.0);
                V::new(at(0), at(1), at(2), at(3))
            }
            2 => V::splat(f64::from(f32::from_bits(d.n("val") as u32))),
            8 => {
                let bits = (d.n("val") as u32 as u64) | ((d.n("val2") as u32 as u64) << 32);
                V::splat(f64::from_bits(bits))
            }
            _ => V::splat(d.n("val") as f64),
        };
        let path = format!("[\"{name}\"]");
        let many = kind == VECTOR || kind == COLOR || kind == TURN;
        for i in 0..if many { 4 } else { 1 } {
            if let Some(k) = self.others.value(&self.m, &path, i) {
                if many {
                    v[i] = k;
                } else {
                    v = V::splat(k);
                }
            }
        }
        match kind {
            TURN => euler(v.truncate()).into(),
            _ => v,
        }
    }

    /// An object, a collection, a material.
    fn thing(&mut self, sock: &At<'a>, sc: &Rc<Scope<'a>>) -> Option<At<'a>> {
        match self.source(sock, sc) {
            Source::Plain(s) => s.go("default_value")?.go("value"),
            Source::Param(name, _) => match self.param(&name) {
                Some(p) => p.sub("data")?.go("pointer"),
                None => self.declared(&name)?.go("value"),
            },
            Source::Made(n, _) => match &*n.at.s("idname") {
                "GeometryNodeSelfObject" => Some(self.object),
                "GeometryNodeInputObject"
                | "GeometryNodeInputMaterial"
                | "GeometryNodeInputCollection" => n.at.go("id"),
                _ => None,
            },
        }
    }

    fn get_thing(&mut self, n: &Node<'a>, name: &str) -> Option<At<'a>> {
        self.thing(&input(&n.at, name)?, &n.sc)
    }

    fn text(&mut self, n: &Node<'a>, name: &str) -> String {
        let Some(sock) = input(&n.at, name) else {
            return String::new();
        };
        match self.source(&sock, &n.sc) {
            Source::Plain(s) => s
                .go("default_value")
                .map_or_else(String::new, |v| v.s("value")),
            Source::Param(name, _) => match self.param(&name) {
                Some(p) => p
                    .sub("data")
                    .map_or_else(String::new, |d| d.text("pointer")),
                None => self
                    .declared(&name)
                    .map_or_else(String::new, |d| d.s("value")),
            },
            Source::Made(n, _) => match &*n.at.s("idname") {
                "FunctionNodeInputString" => {
                    let s = n.at.go("storage");
                    s.map_or_else(String::new, |s| s.text("string"))
                }
                _ => {
                    self.unknown(&n);
                    String::new()
                }
            },
        }
    }

    fn menu(&mut self, sock: &At<'a>, sc: &Rc<Scope<'a>>) -> i64 {
        match self.source(sock, sc) {
            Source::Plain(s) => s.go("default_value").map_or(0, |v| v.n("value")),
            Source::Param(name, out) => self.param_value(&name, &out).x as i64,
            Source::Made(n, _) => n.at.go("storage").map_or(0, |s| s.n("value")),
        }
    }

    /// A choice of a node: in newer files a socket, in older ones a setting.
    fn choice(&mut self, n: &Node<'a>, name: &str, stored: &str) -> i64 {
        if let Some(s) = input(&n.at, name).filter(|s| s.n("type") == 15) {
            return self.menu(&s, &n.sc);
        }
        match n.at.go("storage").filter(|s| s.has(stored)) {
            Some(s) => s.n(stored),
            None => n.at.n("custom1"),
        }
    }

    fn setting(n: &Node<'a>, name: &str) -> i64 {
        n.at.go("storage").map_or(0, |s| s.n(name))
    }

    /// The name of the values an output of a node stands for on a shape.
    fn mark(n: &Node<'a>, out: &str) -> String {
        format!(".{}/{}/{out}", n.sc.place, n.at.id())
    }

    fn ctx(&mut self, geo: &Rc<Geo>, part: Part, on: On) -> Ctx {
        Ctx {
            id: self.fresh(),
            geo: geo.clone(),
            part,
            on,
            n: geo.count(part, on),
        }
    }

    fn done(&mut self, c: &Ctx) {
        self.cols.retain(|k, _| k.2 != c.id);
    }

    /// What is the same wherever it is asked for.
    fn one(&mut self, n: &Node<'a>, name: &str) -> V {
        let none = Ctx {
            id: 0,
            geo: Rc::default(),
            part: Part::Cloud,
            on: On::Point,
            n: 1,
        };
        at(&self.get(n, name, &none), 0)
    }

    fn get(&mut self, n: &Node<'a>, name: &str, c: &Ctx) -> Col {
        match input(&n.at, name) {
            Some(s) => self.col(&s, &n.sc, c),
            None => Rc::new(vec![V::ZERO]),
        }
    }

    /// The same, or what `otherwise` says where nothing comes in.
    fn get_or(
        &mut self,
        n: &Node<'a>,
        name: &str,
        c: &Ctx,
        otherwise: impl FnOnce(&mut Self) -> Col,
    ) -> Col {
        match input(&n.at, name) {
            Some(s) if n.sc.tree.links.contains_key(&s.id()) => self.col(&s, &n.sc, c),
            _ => otherwise(self),
        }
    }

    fn col(&mut self, sock: &At<'a>, sc: &Rc<Scope<'a>>, c: &Ctx) -> Col {
        let to = sock.n("type");
        let (v, from) = match self.source(sock, sc) {
            Source::Plain(s) => (Rc::new(vec![set_to(&s)]), s.n("type")),
            Source::Param(name, out) => {
                let v = match self.named(&name) {
                    Some(name) => self.attr(c, &name),
                    None => None,
                };
                let v = v.unwrap_or_else(|| Rc::new(vec![self.param_value(&name, &out)]));
                (v, out.n("type"))
            }
            Source::Made(n, out) => {
                let key = (out.id(), n.sc.id, c.id);
                let known = self.cols.get(&key).cloned();
                let v = match known {
                    Some(v) => v,
                    None if self.deep >= DEEP => {
                        self.note("its nodes go too deep");
                        Rc::new(vec![V::ZERO])
                    }
                    None => {
                        self.deep += 1;
                        let v = self.field(&n, &out, c);
                        self.deep -= 1;
                        // Without a shape it may be asked for again with other numbers.
                        self.cols.insert(key, v.clone());
                        v
                    }
                };
                (v, out.n("type"))
            }
        };
        if from == to {
            return v;
        }
        Rc::new(v.iter().map(|v| turned_into(*v, from, to)).collect())
    }

    /// The values that an input of the modifier is set to take, if not a number.
    fn named(&self, name: &str) -> Option<String> {
        let on = self.param(&format!("{name}_use_attribute"))?;
        let on = on.sub("data")?.n("val") != 0;
        let name = self.param(&format!("{name}_attribute_name"))?;
        on.then(|| name.sub("data").map(|d| d.text("pointer")))
            .flatten()
    }

    /// Values of the shape by their name.
    fn attr(&mut self, c: &Ctx, name: &str) -> Option<Col> {
        let a = c.geo.attrs(c.part).get(name)?;
        let v = c.geo.carried(c.part, &a.v, a.on, c.on, a.yes);
        Some(Rc::new(v))
    }

    fn shape(&mut self, sock: &At<'a>, sc: &Rc<Scope<'a>>) -> Rc<Geo> {
        let from = self.source(sock, sc);
        self.shaped(from)
    }

    fn shaped(&mut self, from: Source<'a>) -> Rc<Geo> {
        match from {
            Source::Plain(_) => Rc::default(),
            // What the modifier is given; there can be no other.
            Source::Param(..) => self.given.clone(),
            Source::Made(n, out) => {
                let key = (n.at.id(), n.sc.id);
                let known = self.shapes.get(&key).cloned();
                let all = match known {
                    Some(all) => all,
                    None if self.deep >= DEEP => {
                        self.note("its nodes go too deep");
                        return Rc::default();
                    }
                    None => {
                        self.deep += 1;
                        let made = self.make(&n);
                        self.deep -= 1;
                        let made = made.into_iter().map(|(n, g)| (n.to_owned(), Rc::new(g)));
                        let all: Shapes = Rc::new(made.collect());
                        self.shapes.insert(key, all.clone());
                        all
                    }
                };
                let (id, name) = (out.s("identifier"), out.s("name"));
                let own = all.iter().find(|a| a.0 == id);
                let own = own.or_else(|| all.iter().find(|a| a.0 == name));
                own.or(all.first())
                    .map_or_else(Rc::default, |a| a.1.clone())
            }
        }
    }

    fn get_shape(&mut self, n: &Node<'a>, name: &str) -> Rc<Geo> {
        match input(&n.at, name) {
            Some(s) => self.shape(&s, &n.sc),
            None => Rc::default(),
        }
    }

    /// Every shape that leads to a socket which takes several.
    fn get_shapes(&mut self, n: &Node<'a>, name: &str) -> Vec<Rc<Geo>> {
        let Some(sock) = input(&n.at, name) else {
            return Vec::new();
        };
        let many = n.sc.tree.many.get(&sock.id()).cloned();
        let Some(many) = many.filter(|m| m.len() > 1) else {
            return vec![self.shape(&sock, &n.sc)];
        };
        let one = |link| {
            let from = self.source_by(&sock, &n.sc, Some(link));
            self.shaped(from)
        };
        many.into_iter().map(one).collect()
    }

    /// Puts values on a shape.
    fn put(g: &mut Geo, part: Part, name: &str, (on, v): (On, Vec<V>), yes: bool) {
        g.attrs_mut(part)
            .insert(name.to_owned(), Attr { on, v, yes });
    }

    fn place(at: &At<'a>) -> Place {
        at.place()
    }
}

fn is_field(kind: i64) -> bool {
    matches!(kind, NUMBER | VECTOR | COLOR | YES | WHOLE | TURN)
}
