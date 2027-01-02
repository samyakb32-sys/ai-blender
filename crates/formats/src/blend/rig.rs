//! Skeletons. A node that is a joint becomes a bone of an armature, which hangs on what the
//! whole skeleton hangs on. Bones there point along their Y axis and have no size of their
//! own, so each gets a place of its own, and the joint's movement is told from that.

use super::file::{fit, Out, Rec};
use super::{matrix, place, size, split, turn, Curve, Hung, Object, Writer};
use crate::gather::{bound, parts_of, Gathered};
use engine3d_import::document::GPath;
use glam::{DMat3, DMat4, DQuat, DVec3};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

pub struct Bone {
    pub name: String,
    /// The joint; none for a second stand-in of one, which goes along with its parent.
    node: Option<usize>,
    parent: Option<usize>,
    /// Where the joint was when bound, seen from what the skeleton hangs on.
    joint: DMat4,
    /// Where the bone lies: only turned and moved.
    rest: DMat4,
    length: f64,
}

pub struct Rig {
    pub name: String,
    /// The node it hangs on.
    pub within: Option<usize>,
    pub bones: Vec<Bone>,
}

pub struct Rigs {
    pub all: Vec<Rig>,
    places: Vec<u64>,
    /// Which bone of which rig a node is.
    of: HashMap<usize, (usize, usize)>,
    /// For each skin its rig, where its mesh stood, and its bones.
    skins: Vec<Option<(usize, DMat4, Vec<usize>)>>,
}

fn rigid(m: &DMat4) -> DMat4 {
    let (t, q, _) = parts_of(m);
    DMat4::from_rotation_translation(q, t)
}

/// Turned and moved, and as large one way as the other.
fn even(m: &DMat4) -> bool {
    let (_, _, s) = parts_of(m);
    (s - DVec3::splat(s.x)).abs().max_element() < 1e-4 * s.x.abs().max(1e-9)
}

fn alike(a: &DMat4, b: &DMat4) -> bool {
    let (a, b) = (a.to_cols_array(), b.to_cols_array());
    a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-4)
}

impl Rigs {
    pub fn of(g: &Gathered, out: &mut Out) -> Rigs {
        let doc = &g.doc;
        let mut parent: Vec<Option<usize>> = vec![None; doc.nodes.len()];
        for (i, n) in doc.nodes.iter().enumerate() {
            n.children.iter().for_each(|c| parent[*c] = Some(i));
        }
        let up = |n: usize| std::iter::successors(Some(n), |n| parent[*n]);

        // What skeletons hang on, and the nodes of each. Those that share one are one.
        let mut groups: Vec<(Option<usize>, BTreeSet<usize>, Vec<usize>)> = Vec::new();
        for (s, skin) in doc.skins.iter().enumerate() {
            groups.push((None, skin.joints.iter().copied().collect(), vec![s]));
        }
        loop {
            for (within, nodes, _) in &mut groups {
                // The lowest node above them all.
                let mut shared: Option<Vec<usize>> = None;
                for n in nodes.iter() {
                    let above: Vec<usize> = up(*n).skip(1).collect();
                    shared = Some(match shared {
                        Some(s) => s.into_iter().filter(|a| above.contains(a)).collect(),
                        None => above,
                    });
                }
                *within = shared.and_then(|s| s.first().copied());
                let between: Vec<usize> = nodes
                    .iter()
                    .flat_map(|n| up(*n).take_while(|a| Some(*a) != *within))
                    .collect();
                nodes.extend(between);
            }
            let clash = (0..groups.len()).find_map(|a| {
                (a + 1..groups.len())
                    .find(|b| {
                        let (x, y) = (&groups[a], &groups[*b]);
                        !x.1.is_disjoint(&y.1)
                            || x.0.is_some_and(|n| y.1.contains(&n))
                            || y.0.is_some_and(|n| x.1.contains(&n))
                    })
                    .map(|b| (a, b))
            });
            let Some((a, b)) = clash else { break };
            let (_, nodes, skins) = groups.remove(b);
            groups[a].1.extend(nodes);
            groups[a].2.extend(skins);
        }

        let worlds = doc.worlds(&doc.places(None));
        let mut made = Rigs {
            all: Vec::new(),
            places: groups.iter().map(|_| out.place()).collect(),
            of: HashMap::new(),
            skins: doc.skins.iter().map(|_| None).collect(),
        };
        for (within, nodes, skins) in groups {
            let back = within.map_or(DMat4::IDENTITY, |w| worlds[w].inverse());
            // Where each was bound; where skins do not agree on it, the first counts.
            let mut stood: BTreeMap<usize, DMat4> = BTreeMap::new();
            let mut more: Vec<(usize, usize, DMat4)> = Vec::new();
            let mut meshes = Vec::new();
            for s in &skins {
                let skin = &doc.skins[*s];
                let base = bound(&worlds, &skin.joints, &skin.inverse_bind);
                let base = back * base;
                meshes.push((*s, matrix(&base)));
                for (slot, (j, ib)) in skin.joints.iter().zip(&skin.inverse_bind).enumerate() {
                    let m = base * DMat4::from_cols_array(ib).inverse();
                    let m = if m.is_finite() { m } else { back * worlds[*j] };
                    let known = stood.entry(*j).or_insert(m);
                    if !alike(known, &m) {
                        more.push((*s, slot, m));
                    }
                }
            }
            let title = skins.iter().find_map(|s| doc.skins[*s].name.as_deref());
            let mut rig = Rig {
                name: format!("{}_rig", fit(title.unwrap_or("skeleton"), 50)),
                within,
                bones: Vec::new(),
            };
            // Parents first.
            let depth = |n: usize| up(n).count();
            let mut order: Vec<usize> = nodes.into_iter().collect();
            order.sort_by_key(|n| (depth(*n), *n));
            let mut names = HashSet::new();
            let mut call = |want: &str| {
                let mut name = fit(want, 63).to_owned();
                let mut k = 1;
                while !names.insert(name.clone()) {
                    name = format!("{}.{k:03}", fit(want, 56));
                    k += 1;
                }
                name
            };
            let index = made.all.len();
            for n in order {
                let above = parent[n].and_then(|p| made.of.get(&p)).map(|b| b.1);
                let joint = stood.get(&n).copied().unwrap_or(back * worlds[n]);
                made.of.insert(n, (index, rig.bones.len()));
                rig.bones.push(Bone {
                    name: call(doc.nodes[n].name.as_deref().unwrap_or("joint")),
                    node: Some(n),
                    parent: above,
                    joint: matrix(&joint),
                    rest: DMat4::IDENTITY,
                    length: 0.0,
                });
            }
            rig.lay(g);
            let mut slots: BTreeMap<(usize, usize), usize> = BTreeMap::new();
            for (s, slot, m) in more {
                let on = made.of[&doc.skins[s].joints[slot]].1;
                let joint = matrix(&m);
                let same = (rig.bones.iter()).position(|b| {
                    b.node.is_none() && b.parent == Some(on) && alike(&b.joint, &joint)
                });
                let at = same.unwrap_or_else(|| {
                    rig.bones.push(Bone {
                        name: call(&rig.bones[on].name),
                        node: None,
                        parent: Some(on),
                        joint,
                        rest: rigid(&joint),
                        length: rig.bones[on].length * 0.5,
                    });
                    rig.bones.len() - 1
                });
                slots.insert((s, slot), at);
            }
            for (s, mesh) in meshes {
                let all = doc.skins[s].joints.iter().enumerate();
                let bones = all
                    .map(|(slot, j)| slots.get(&(s, slot)).copied().unwrap_or(made.of[j].1))
                    .collect();
                made.skins[s] = Some((index, mesh, bones));
            }
            made.all.push(rig);
        }
        made
    }

    pub fn place(&self, rig: usize) -> u64 {
        self.places[rig]
    }

    /// The bone that a node is, for what hangs on that node. There things hang on a bone's end.
    pub fn holds(&self, node: usize) -> Option<Hung> {
        let (r, b) = self.of.get(&node)?;
        let bone = &self.all[*r].bones[*b];
        let end = DMat4::from_translation(DVec3::new(0.0, -bone.length, 0.0));
        Some(Hung {
            on: self.places[*r],
            bone: Some(bone.name.clone()),
            sits: end * bone.rest.inverse() * bone.joint,
        })
    }

    /// The armature that bends a skinned mesh, and where the mesh stood in it.
    pub fn bends(&self, skin: usize) -> Option<Hung> {
        let (r, mesh, _) = self.skins[skin].as_ref()?;
        Some(Hung {
            on: self.places[*r],
            bone: None,
            sits: *mesh,
        })
    }

    /// The bone of each joint of a skin.
    pub fn names(&self, skin: usize) -> Vec<String> {
        let Some((r, _, bones)) = &self.skins[skin] else {
            return Vec::new();
        };
        let all = bones.iter().map(|b| self.all[*r].bones[*b].name.clone());
        all.collect()
    }
}

impl Rig {
    /// Lays the bones from joint to joint.
    fn lay(&mut self, g: &Gathered) {
        let heads: Vec<DVec3> = (self.bones.iter())
            .map(|b| b.joint.w_axis.truncate())
            .collect();
        let whole = heads
            .iter()
            .fold(0.0, |m: f64, h| m.max((*h - heads[0]).length()));
        let least = (whole * 1e-3).max(1e-4);
        let mut along: Vec<(DVec3, f64)> = Vec::new();
        for (k, b) in self.bones.iter().enumerate() {
            let before = b.parent.map(|p| along[p]);
            let way = before.map_or(DVec3::Z, |w| w.0);
            // To the joint that goes on most straight.
            let next = (0..self.bones.len())
                .filter(|c| self.bones[*c].parent == Some(k))
                .map(|c| heads[c] - heads[k])
                .filter(|d| d.length() > least * 2.0)
                .max_by(|a, b| {
                    let straight = |d: &DVec3| d.normalize().dot(way);
                    straight(a).total_cmp(&straight(b))
                });
            along.push(match next {
                Some(d) => (d.normalize(), d.length()),
                None => {
                    let half = before.map_or(whole * 0.1, |w| w.1 * 0.5);
                    (way, half.max(least))
                }
            });
        }
        for (b, (way, long)) in self.bones.iter_mut().zip(along) {
            let own = rigid(&b.joint);
            // Sizes that differ from axis to axis keep to the joint's own axes.
            let sizes = b.node.and_then(|n| g.channel(n, GPath::Scale));
            let plain = even(&b.joint)
                && sizes.is_none_or(|c| {
                    c.values
                        .iter()
                        .all(|v| (v[0] - v[1]).abs() + (v[0] - v[2]).abs() < 1e-4)
                });
            let turn = if plain {
                arc(own.transform_vector3(DVec3::Y), way)
            } else {
                DQuat::IDENTITY
            };
            let (t, q, _) = parts_of(&own);
            b.rest = DMat4::from_rotation_translation((turn * q).normalize(), t);
            b.length = long;
        }
    }

    /// A joint's place among its parent's, as its bone has it from where it lies.
    fn told(&self, b: &Bone, local: &DMat4) -> (DVec3, DQuat, DVec3) {
        let above = b.parent.map_or(DMat4::IDENTITY, |p| self.bones[p].joint);
        let m = b.rest.inverse() * above * *local * b.joint.inverse() * b.rest;
        parts_of(&m)
    }
}

/// The shortest turn from one way to another.
fn arc(from: DVec3, to: DVec3) -> DQuat {
    DQuat::from_rotation_arc(from.normalize(), to.normalize())
}

/// How far a bone is turned about itself, counted from the shortest turn that takes the Y axis
/// to it.
fn roll(m: &DMat3) -> f64 {
    let to = m.y_axis.normalize();
    let plain = if to.y < -1.0 + 1e-9 {
        DMat3::from_diagonal(DVec3::new(-1.0, -1.0, 1.0))
    } else {
        DMat3::from_quat(DQuat::from_rotation_arc(DVec3::Y, to))
    };
    let rest = plain.transpose() * *m;
    (-rest.x_axis.z).atan2(rest.x_axis.x)
}

fn local(n: &engine3d_import::document::GNode) -> DMat4 {
    matrix(&n.matrix())
}

impl Writer<'_> {
    pub fn armature(&mut self, rig: &Rig) -> u64 {
        let name = self.name("AR", &rig.name);
        let places: Vec<u64> = rig.bones.iter().map(|_| self.out.place()).collect();
        let under = |p: Option<usize>| -> Vec<usize> {
            (0..rig.bones.len())
                .filter(|k| rig.bones[*k].parent == p)
                .collect()
        };
        let at = |v: &[usize]| -> Vec<u64> { v.iter().map(|k| places[*k]).collect() };
        for up in std::iter::once(None).chain((0..rig.bones.len()).map(Some)) {
            let kids = under(up);
            let recs = (kids.iter())
                .map(|k| {
                    let b = &rig.bones[*k];
                    let own = DMat3::from_mat4(b.rest);
                    let head = b.rest.w_axis.truncate();
                    let tail = head + own.y_axis * b.length;
                    // From the end of the one it hangs on.
                    let (turn, from) = match up.map(|p| &rig.bones[p]) {
                        Some(p) => {
                            let back = p.rest.inverse();
                            let end = DVec3::new(0.0, p.length, 0.0);
                            (
                                DMat3::from_mat4(back) * own,
                                back.transform_point3(head) - end,
                            )
                        }
                        None => (own, head),
                    };
                    let to = from + turn.y_axis * b.length;
                    let thick = b.length * 0.1;
                    Rec::new("Bone")
                        .s("name", &b.name)
                        .p("parent", up.map_or(0, |p| places[p]))
                        .l("childbase", &at(&under(Some(*k))))
                        .f("roll", &[roll(&turn)])
                        .f("head", &from.to_array())
                        .f("tail", &to.to_array())
                        .f("bone_mat", &turn.to_cols_array())
                        .f("arm_head", &head.to_array())
                        .f("arm_tail", &tail.to_array())
                        .f("arm_mat", &b.rest.to_cols_array())
                        .f("arm_roll", &[roll(&own)])
                        .f("dist", &[b.length * 0.25])
                        .f("weight", &[1.0])
                        .f("xwidth", &[thick])
                        .f("zwidth", &[thick])
                        .f("length", &[b.length])
                        .f("rad_head", &[thick])
                        .f("rad_tail", &[thick * 0.5])
                        .f("ease1", &[1.0])
                        .f("ease2", &[1.0])
                        .f("scale_in", &[1.0; 3])
                        .f("scale_out", &[1.0; 3])
                        .f("size", &[1.0; 3])
                        .i("layer", &[1])
                        .i("segments", &[1])
                })
                .collect();
            self.out.list_at(&at(&kids), recs);
        }
        let here = self.out.place();
        let rec = Rec::new("bArmature")
            .s("id.name", &name)
            .i("id.us", &[1])
            .l("bonebase", &at(&under(None)))
            // Thin lines: thick bones look out through the skin.
            .i("drawtype", &[4])
            .i("deformflag", &[3])
            .i("layer", &[1]);
        self.out.id(b"AR", here, &rec);
        here
    }

    /// How its bones stand.
    pub fn pose(&mut self, rec: Rec, rig: &Rig) -> Rec {
        let g = self.g;
        let places: Vec<u64> = rig.bones.iter().map(|_| self.out.place()).collect();
        let all = (rig.bones.iter())
            .map(|b| {
                let own = match b.node {
                    Some(n) => local(&g.doc.nodes[n]),
                    None => DMat4::IDENTITY,
                };
                let (t, q, s) = rig.told(b, &own);
                Rec::new("bPoseChannel")
                    .s("name", &b.name)
                    .p("parent", b.parent.map_or(0, |p| places[p]))
                    .f("custom_scale_xyz", &[1.0; 3])
                    .f("loc", &t.to_array())
                    .f("size", &s.to_array())
                    .f("quat", &[q.w, q.x, q.y, q.z])
                    .f("rotAxis", &[0.0, 1.0])
            })
            .collect();
        self.out.list_at(&places, all);
        let at = self.out.place();
        // To be worked out when opened.
        let pose = Rec::new("bPose").l("chanbase", &places).i("flag", &[1]);
        self.out.data(at, &pose);
        rec.p("pose", at)
    }

    pub fn bones_move(&self, rig: &Rig) -> Vec<Curve> {
        let g = self.g;
        let mut out = Vec::new();
        for b in &rig.bones {
            let Some(n) = b.node else { continue };
            let (own, _) = (&g.doc.nodes[n], ());
            let (t0, q0, s0) = (
                place(own.translation),
                turn(&own.rotation),
                size(&own.scale),
            );
            let plain = b.name.replace('\\', "\\\\").replace('"', "\\\"");
            let path = |what: &str| format!("pose.bones[\"{plain}\"].{what}");
            let at = DMat4::from_scale_rotation_translation;
            if let Some(c) = g.channel(n, GPath::Translation) {
                let how = |v: &[f64]| {
                    let m = at(s0, q0, place([v[0], v[1], v[2]]));
                    rig.told(b, &m).0.to_array().to_vec()
                };
                out.extend(self.curves(&path("location"), c, how));
            }
            if let Some(c) = g.channel(n, GPath::Rotation) {
                let keys = self.turns(c, |q| rig.told(b, &at(s0, q, t0)).1);
                out.extend(split(&path("rotation_quaternion"), &keys, c.step));
            }
            if let Some(c) = g.channel(n, GPath::Scale) {
                let how = |v: &[f64]| {
                    // None at all would leave no turn to find.
                    let v: Vec<f64> = v.iter().map(|v| v.max(1e-6)).collect();
                    rig.told(b, &at(size(&v), q0, t0)).2.to_array().to_vec()
                };
                out.extend(self.curves(&path("scale"), c, how));
            }
        }
        out
    }

    /// The armature as an object.
    pub fn rig(&mut self, rig: &Rig, at: u64, parent: Option<Hung>) {
        let data = self.armature(rig);
        let curves = self.bones_move(rig);
        let o = Object {
            at,
            bulb: false,
            name: &rig.name,
            kind: super::ARMATURE,
            data,
            parent,
            place: (DVec3::ZERO, DQuat::IDENTITY, DVec3::ONE),
            materials: 0,
            bent: 0,
            curves,
        };
        self.object(o, Some(rig));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Bones that Blender 5.3 laid itself, each with the roll it was given.
    #[test]
    fn roll_is_counted_as_there() {
        let all: [(f64, [f64; 9]); 6] = [
            (
                0.3,
                [
                    0.954948, -0.007210, -0.296687, 0.104828, 0.943456, 0.314485, 0.277644,
                    -0.331418, 0.901707,
                ],
            ),
            (
                0.0,
                [
                    1.000000, 0.000000, 0.000000, 0.000000, 0.000000, 1.000000, 0.000000,
                    -1.000000, 0.000000,
                ],
            ),
            (
                1.0,
                [
                    0.540302, -0.841471, 0.000000, 0.000000, 0.000000, -1.000000, 0.841471,
                    0.540302, 0.000000,
                ],
            ),
            (
                0.7,
                [
                    -0.764842, 0.000000, -0.644218, 0.000000, -1.000000, 0.000000, -0.644218,
                    0.000000, 0.764842,
                ],
            ),
            (
                -1.2,
                [
                    -0.797163, -0.381170, 0.468230, 0.518476, -0.829561, 0.207390, 0.309375,
                    0.408090, 0.858923,
                ],
            ),
            (
                2.5,
                [
                    0.000000, 0.801144, -0.598472, 1.000000, 0.000000, 0.000000, 0.000000,
                    -0.598472, -0.801144,
                ],
            ),
        ];
        for (want, m) in all {
            let have = roll(&DMat3::from_cols_array(&m));
            assert!((have - want).abs() < 1e-4, "{have} is not {want}");
        }
    }
}
