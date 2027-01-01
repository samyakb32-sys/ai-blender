//! Bodies with joints that go limp: people, animals, creatures and whatever else has a skin
//! fall with one solid piece for each of their larger bones.

use super::*;
use crate::model::Skin;
use engine3d_physics::Limb as Hold;

/// Pieces smaller than this share of the whole go with the bone they hang on.
const SMALL: f64 = 0.07;
/// Most pieces of one body.
const MOST: usize = 120;

/// One that falls limp, and which of the world's bodies are its pieces.
pub(super) struct Limp {
    node: String,
    pieces: Vec<Piece>,
    /// The body of the first piece.
    first: usize,
    /// Frame, counted from the first, at which it is let go.
    release: usize,
    /// Joints that no longer move by themselves then.
    stiff: Vec<String>,
}

struct Piece {
    joint: String,
    scale: DVec3,
}

impl Limp {
    /// The joint whose piece a body is.
    pub(super) fn name(&self, body: usize) -> Option<&str> {
        let k = body.checked_sub(self.first)?;
        self.pieces.get(k).map(|p| p.joint.as_str())
    }

    pub(super) fn owns(&self, body: usize) -> bool {
        self.name(body).is_some()
    }
}

/// The skins of what lies below a node, if their joints do too.
fn skins<'a>(scene: &'a Scene, below: &[String]) -> Vec<(&'a str, &'a Skin)> {
    let own: BTreeSet<&String> = below.iter().collect();
    let skins = own.iter().filter_map(|n| {
        let (id, node) = scene.nodes.get_key_value(*n)?;
        let skin = &**scene.skins.get(node.skin.as_ref()?)?;
        let inside = node.mesh.is_some() && skin.joints.iter().all(|j| own.contains(j));
        inside.then_some((id.as_str(), skin))
    });
    skins.collect()
}

/// Whether a node bends with joints of its own.
pub(super) fn bends(scene: &Scene, id: &str) -> bool {
    !skins(scene, &subtree(scene, id)).is_empty()
}

/// Which way a bone bends most: how far to either side in degrees, how far sideways, and how
/// far it turns about itself.
struct Reach {
    bend: [f64; 2],
    side: f64,
    twist: f64,
    /// Towards the front, or the back.
    toward: DVec3,
}

/// What a joint does by its name; `bent` is how far it is bent as it was made.
fn reach(name: &str, bent: f64) -> Reach {
    let front = |bend, side, twist| Reach {
        bend,
        side,
        twist,
        toward: DVec3::Z,
    };
    let side = |n: &str| n.ends_with("_l") || n.ends_with("_r");
    let bare = if side(name) {
        &name[..name.len() - 2]
    } else {
        name
    };
    match bare {
        "knee" => Reach {
            toward: DVec3::NEG_Z,
            ..front([-bent - 3.0, 140.0 - bent], 5.0, 5.0)
        },
        "elbow" => front([-bent - 3.0, 145.0 - bent], 7.0, 45.0),
        "arm" => front([-50.0, 130.0], 80.0, 50.0),
        "hip" | "thigh" => front([-25.0, 105.0], 35.0, 30.0),
        "foot" => front([-35.0, 30.0], 15.0, 15.0),
        "hock" => front([-35.0, 60.0], 8.0, 8.0),
        "hand" | "wrist" | "paw" => front([-50.0, 50.0], 20.0, 15.0),
        "neck" | "neck_2" | "head" => front([-30.0, 35.0], 25.0, 35.0),
        "spine" | "chest" | "upper_chest" => front([-10.0, 22.0], 12.0, 12.0),
        _ if bare.starts_with("tail") => front([-35.0, 35.0], 35.0, 15.0),
        _ => front([-45.0, 45.0], 45.0, 30.0),
    }
}

/// Bones that always go with the one they hang on.
fn goes_along(scene: &Scene, name: &str, joint: &str) -> bool {
    let small = [
        "jaw",
        "ear",
        "thumb",
        "index",
        "middle",
        "ring",
        "pinky",
        "toe",
        "wing_tip",
        "wing_quill",
        "wing_1",
        "wing_2",
        "wing_3",
        "wing_4",
    ];
    let blade = name.starts_with("shoulder")
        && (scene.nodes[joint].children.iter()).any(|c| c.contains("_arm_"));
    blade || small.iter().any(|s| name.starts_with(s))
}

fn size(points: &[DVec3]) -> DVec3 {
    let lo = points.iter().fold(DVec3::INFINITY, |a, p| a.min(*p));
    let hi = points.iter().fold(DVec3::NEG_INFINITY, |a, p| a.max(*p));
    (hi - lo).max(DVec3::ZERO)
}

fn turn_of(m: &DMat4) -> DQuat {
    m.to_scale_rotation_translation().1.normalize()
}

/// What a limp body is made of, for the world.
pub(super) struct Made {
    pub(super) limp: Limp,
    pub(super) bodies: Vec<Body>,
    pub(super) joints: Vec<Joint>,
    /// The piece every node below it moves with.
    pub(super) of: HashMap<String, usize>,
    pub(super) lowest: f64,
}

/// `first`: the body its first piece will be.
pub(super) fn make(
    scene: &Scene,
    cx: &Ctx,
    (id, field, s): &Named,
    (poses, parts): (&Poses, &mut Parts),
    (from, to, settle): (i64, i64, bool),
    (friction, bounce): (f64, f64),
    first: usize,
) -> Result<Made, ErrorInfo> {
    let base = field.trim_end_matches("/node");
    let at = |f: &str| format!("{base}/{f}");
    let below = subtree(scene, id);
    let own: BTreeSet<&String> = below.iter().collect();
    for (cid, c) in scene.constraints.iter().filter(|(_, c)| c.on_node()) {
        if let Some(f) = (c.followers().into_iter()).find(|f| own.contains(&(*f).to_owned())) {
            let m = format!(
                "'{f}', part of '{id}', is placed by the constraint '{cid}', so it cannot go limp"
            );
            return Err(invalid(cx, field, id, m).with_hint("Delete the constraint first."));
        }
    }
    let release = s.release.unwrap_or(from);
    if !(from..=to).contains(&release) {
        let m = format!("release must be a frame from {from} to {to}, got {release}");
        return Err(invalid(cx, &at("release"), id, m));
    }
    let release = (release - from) as usize;
    let then = poses.at(release);
    let name = |j: &str| j.strip_prefix(&format!("{id}_")).unwrap_or(j).to_owned();

    // The points that go with each joint, in its own space, and how it was made.
    let mut points: BTreeMap<String, Vec<DVec3>> = BTreeMap::new();
    let mut binds: BTreeMap<String, DMat4> = BTreeMap::new();
    for (n, skin) in skins(scene, &below) {
        if strands(scene, n) {
            continue;
        }
        for (j, b) in skin.joints.iter().zip(&skin.inverse_bind) {
            binds
                .entry(j.clone())
                .or_insert_with(|| DMat4::from_cols_array(b).inverse());
            points.entry(j.clone()).or_default();
        }
        for (j, p) in limbs(scene, n) {
            points.entry(j).or_default().extend(p);
        }
    }
    let whole: Vec<DVec3> = points
        .iter()
        .flat_map(|(j, p)| p.iter().map(|p| then.world[j].transform_point3(*p)))
        .collect();
    let long = size(&whole).length();
    if whole.len() < 4 || !long.is_finite() || long <= 0.0 {
        let m = format!("node '{id}' has no mesh, so nothing to fall");
        return Err(invalid(cx, field, id, m));
    }

    // From the tips inwards: what is small goes with what it hangs on.
    let joints: Vec<String> = (below.iter().filter(|n| points.contains_key(*n)))
        .cloned()
        .collect();
    let above = |j: &str| -> Option<String> {
        let mut up = scene.nodes[j].parent.as_ref();
        while let Some(p) = up {
            if points.contains_key(p) {
                return Some(p.clone());
            }
            up = scene.nodes[p].parent.as_ref();
        }
        None
    };
    let up: BTreeMap<String, Option<String>> =
        joints.iter().map(|j| (j.clone(), above(j))).collect();
    let mut goes: BTreeMap<String, String> = BTreeMap::new();
    for j in joints.iter().rev() {
        let scale = then.world[j].to_scale_rotation_translation().0;
        let p = &points[j];
        let little = p.len() < 4 || (size(p) * scale.abs()).length() < SMALL * long;
        let Some(to) = up[j].clone() else { continue };
        if little || goes_along(scene, &name(j), j) {
            let way = then.world[&to].inverse() * then.world[j];
            let moved: Vec<DVec3> = p.iter().map(|p| way.transform_point3(*p)).collect();
            points.entry(to.clone()).or_default().extend(moved);
            goes.insert(j.clone(), to);
        }
    }
    let mut kept: Vec<String> = (joints.iter().filter(|j| !goes.contains_key(*j)))
        .cloned()
        .collect();
    // A root with nothing on it, but one thing below, only carries that.
    while kept.len() > 1 && points[&kept[0]].len() < 4 {
        let hang = |j: &String| up[j].as_ref().is_some_and(|u| *u == kept[0]);
        if joints.iter().filter(|j| hang(j)).count() != 1 {
            break;
        }
        kept.remove(0);
    }
    if kept.len() > MOST {
        let m = format!(
            "'{id}' has {} bones large enough to fall, at most {MOST}",
            kept.len()
        );
        return Err(invalid(cx, field, id, m));
    }
    let number: HashMap<&str, usize> = (kept.iter().enumerate())
        .map(|(i, j)| (j.as_str(), i))
        .collect();
    // The piece a joint is, or goes with.
    let piece_of = |j: &str| -> Option<usize> {
        let mut j = j;
        while let Some(to) = goes.get(j) {
            j = to;
        }
        number.get(j).copied()
    };
    let hangs = |j: &str| up[j].as_ref().and_then(|u| piece_of(u));

    let mut bodies = Vec::new();
    let mut pieces = Vec::new();
    let mut holds = Vec::new();
    let mut lowest = f64::INFINITY;
    let mut volume = Vec::new();
    let ends = |j: &str| -> DVec3 {
        // The way a bone points as it was made: to what hangs on it, or to its middle.
        let own = binds[j];
        let origin = own.w_axis.truncate();
        let next: Vec<DVec3> = (kept.iter())
            .filter(|k| up[*k].as_deref() == Some(j))
            .map(|k| binds[k].w_axis.truncate() - origin)
            .filter(|d| d.length() > 1e-9)
            .collect();
        let p = &points[j];
        let middle = p.iter().sum::<DVec3>() / p.len().max(1) as f64;
        match next[..] {
            [one] => one.normalize(),
            _ => (own.transform_point3(middle) - origin).normalize_or(DVec3::NEG_Y),
        }
    };
    for (i, j) in kept.iter().enumerate() {
        let Some((places, scale)) = poses.places(j) else {
            let m = format!("joint '{j}' is skewed or flattened by its scale and its parents'");
            return Err(invalid(cx, field, id, m));
        };
        let hull: Vec<DVec3> = if points[j].len() >= 4 {
            points[j].iter().map(|p| *p * scale).collect()
        } else {
            let r = long * 0.03;
            (0..8)
                .map(|k| DVec3::from_array([0, 1, 2].map(|b| if k >> b & 1 == 1 { r } else { -r })))
                .collect()
        };
        for p in &hull {
            lowest = lowest.min((places[0].at + places[0].turn * *p).y);
        }
        let box_of = size(&hull);
        volume.push((box_of.x * box_of.y * box_of.z).max(1e-12) * 0.55);
        let mut own = vec![Part {
            points: Arc::new(hull),
            triangles: Arc::new(vec![[0, 1, 2]]),
            form: Form::Hull,
        }];
        // What is held or worn without a skin of its own.
        let back = rigid(&places[release.min(places.len() - 1)]).inverse();
        for n in &below {
            let node = &scene.nodes[n];
            let (Some(mesh), None) = (&node.mesh, &node.skin) else {
                continue;
            };
            let mut on = Some(n);
            while let Some(p) = on.filter(|p| !points.contains_key(*p)) {
                on = scene.nodes[p].parent.as_ref();
            }
            if on.and_then(|p| piece_of(p)) == Some(i) {
                own.push(parts.part(scene, mesh, back * then.world[n], Form::Auto));
            }
        }
        let held = places[..=release.min(places.len() - 1)].to_vec();
        let held = (0..=release).map(|k| held[k.min(held.len() - 1)]).collect();
        bodies.push(Body {
            parts: own,
            motion: Motion::Free {
                held,
                velocity: DVec3::ZERO,
                spin: DVec3::ZERO,
            },
            friction: ranged(
                cx,
                &at("friction"),
                s.friction.unwrap_or(friction),
                10.0,
                id,
            )?,
            bounce: ranged(cx, &at("bounce"), s.bounce.unwrap_or(bounce), 1.0, id)?,
            density: positive(cx, &at("density"), s.density.unwrap_or(950.0), id)?,
            mass: None,
        });
        if let Some(h) = hangs(j) {
            let u = &kept[h];
            let d = ends(j);
            let bent = ends(u).angle_between(d).to_degrees();
            let r = reach(&name(j), if bent.is_finite() { bent } else { 0.0 });
            // A bone that points there itself bends upwards.
            let toward = if d.dot(r.toward).abs() > 0.8 {
                DVec3::Y
            } else {
                r.toward
            };
            let x = d.cross(toward).normalize_or(DVec3::X);
            let frame = DQuat::from_mat3(&DMat3::from_cols(x, d, x.cross(d))).normalize();
            let (a, b) = (then.world[j], then.world[u]);
            let place = |m: &DMat4| Place {
                at: m.w_axis.truncate(),
                turn: turn_of(m),
            };
            let (pa, pb) = (place(&a), place(&b));
            let middle = (r.bend[0] + r.bend[1]) / 2.0;
            let own = turn_of(&binds[j]).inverse() * frame;
            let up =
                turn_of(&binds[u]).inverse() * frame * DQuat::from_rotation_x(middle.to_radians());
            // Wherever it is as it lets go must be within reach.
            let now = (pb.turn * up).inverse() * (pa.turn * own);
            let now = if now.w < 0.0 { -now } else { now };
            let hold = now.xyz().clamp(DVec3::NEG_ONE, DVec3::ONE);
            let hold = DVec3::new(hold.x.asin(), hold.y.asin(), hold.z.asin()) * 2.0;
            let most = DVec3::new((r.bend[1] - r.bend[0]) / 2.0, r.twist, r.side);
            let most = most * (std::f64::consts::PI / 180.0);
            holds.push((
                (i, h),
                Hold {
                    own: Place {
                        at: DVec3::ZERO,
                        turn: own.normalize(),
                    },
                    up: Place {
                        at: pb.turn.inverse() * (pa.at - pb.at),
                        turn: up.normalize(),
                    },
                    most: most
                        .max(hold.abs() + DVec3::splat(0.03))
                        .min(DVec3::splat(3.1)),
                    hold,
                    firm: s.firmness.unwrap_or(0.0),
                },
            ));
        }
        pieces.push(Piece {
            joint: j.clone(),
            scale,
        });
    }

    if settle {
        let keyed = |j: &String, path| scene.tracks.contains_key(&(j.clone(), path));
        let both = [TrackPath::Translation, TrackPath::Rotation];
        if let Some(j) = kept.iter().find(|j| both.iter().any(|p| keyed(j, *p))) {
            let m =
                format!("joint '{j}' has keyframes, which would hide the pose '{id}' settles in");
            return Err(invalid(cx, field, id, m).with_hint(
                "Use result \"animate\", and render a frame after it has come to rest.",
            ));
        }
    }

    // Speed and spin are those of the whole.
    let zero = [0.0; 3];
    let velocity = vector(cx, &at("velocity"), s.velocity.unwrap_or(zero), 1000.0)?;
    let spin = vector(cx, &at("spin_deg"), s.spin_deg.unwrap_or(zero), 36_000.0)?;
    let spin = spin * std::f64::consts::PI / 180.0;
    let all: f64 = volume.iter().sum();
    let spot = |j: &str| then.world[j].w_axis.truncate();
    let heart = kept
        .iter()
        .zip(&volume)
        .map(|(j, v)| spot(j) * *v)
        .sum::<DVec3>()
        / all;
    let mass = s
        .mass
        .map(|m| positive(cx, &at("mass"), m, id))
        .transpose()?;
    for ((b, j), v) in bodies.iter_mut().zip(&kept).zip(&volume) {
        if let Motion::Free {
            velocity: w,
            spin: t,
            ..
        } = &mut b.motion
        {
            *w = velocity + spin.cross(spot(j) - heart);
            *t = spin;
        }
        b.mass = mass.map(|m| m * v / all);
    }

    let mut joints: Vec<Joint> = Vec::new();
    let tie = |a: usize, b: usize, kind| Joint {
        a: first + a,
        b: Some(first + b),
        at: DVec3::ZERO,
        kind,
        drive: None,
        breaks: None,
    };
    for ((a, b), hold) in &holds {
        joints.push(tie(*a, *b, JointKind::Limb(*hold)));
    }
    // Neighbours but one share a joint's flesh: they go through each other.
    let parent = |i: usize| holds.iter().find(|h| h.0 .0 == i).map(|h| h.0 .1);
    for a in 0..kept.len() {
        for b in 0..a {
            let (pa, pb) = (parent(a), parent(b));
            let near = (pa.is_some() && pa == pb)
                || pa.and_then(parent) == Some(b)
                || pb.and_then(parent) == Some(a);
            if near {
                joints.push(tie(a, b, JointKind::Through));
            }
        }
    }

    let mut of = HashMap::new();
    for n in &below {
        let mut on = Some(n);
        while let Some(p) = on.filter(|p| !points.contains_key(*p)) {
            on = scene.nodes[p].parent.as_ref();
        }
        of.insert(n.clone(), first + on.and_then(|p| piece_of(p)).unwrap_or(0));
    }
    // A mouth may go on talking.
    let stiff = goes.keys().filter(|j| !name(j).starts_with("jaw")).cloned();
    let stiff = stiff.collect();
    Ok(Made {
        limp: Limp {
            node: id.clone(),
            pieces,
            first,
            release,
            stiff,
        },
        bodies,
        joints,
        of,
        lowest,
    })
}

/// Gives the joints the pose their pieces came to: keyframes, or the last one.
pub(super) fn store(
    scene: &mut Scene,
    cx: &Ctx,
    limp: &Limp,
    poses: &Poses,
    done: &[Vec<Place>],
    (from, settle, field): (i64, bool, &str),
    ch: &mut Changes,
) -> Result<(), ErrorInfo> {
    let of: HashMap<&str, usize> = (limp.pieces.iter().enumerate())
        .map(|(i, p)| (p.joint.as_str(), i))
        .collect();
    let places = |i: usize| &done[limp.first + i];
    let last = places(0).len() - 1;
    if !(0..limp.pieces.len()).all(|i| {
        let p = places(i)[last].at;
        p.is_finite() && p.length() <= 1e5
    }) {
        let m = format!("node '{}' flies off without end", limp.node);
        return Err(invalid(cx, field, &limp.node, m).with_hint(
            "Check that it does not start deep inside something, and that there is a floor.",
        ));
    }
    let still = poses.at(limp.release);
    let first = limp.release.min(last);
    let mut out: Vec<(String, bool, Vec<Place>)> = Vec::new();
    for (i, piece) in limp.pieces.iter().enumerate() {
        // What lies between a piece and the one it hangs on stands still.
        let mut between = DMat4::IDENTITY;
        let mut up = scene.nodes[&piece.joint].parent.as_ref();
        let mut on = None;
        while let Some(p) = up {
            on = of.get(p.as_str()).copied();
            if on.is_some() || !scene.nodes.contains_key(p) {
                break;
            }
            between = still.local[p].matrix() * between;
            up = scene.nodes[p].parent.as_ref();
        }
        let parent = scene.nodes[&piece.joint].parent.as_ref();
        let list = (first..=last).map(|k| {
            let above = match (on, parent) {
                (Some(q), _) => {
                    rigid(&places(q)[k]) * DMat4::from_scale(limp.pieces[q].scale) * between
                }
                (None, Some(p)) => poses.at(k).world[p],
                (None, None) => DMat4::IDENTITY,
            };
            let at = places(i)[k];
            Place {
                at: above.inverse().transform_point3(at.at),
                turn: (turn_of(&above).inverse() * at.turn).normalize(),
            }
        });
        out.push((piece.joint.clone(), on.is_none(), list.collect()));
    }
    let start = from + first as i64;
    for (j, root, list) in out {
        if settle {
            let node: &mut Node = Arc::make_mut(scene.nodes.get_mut(&j).expect("a joint"));
            let end = list.last().expect("at least the start");
            node.local.rotation = end.turn.to_array();
            if root {
                node.local.translation = finite3(cx, field, end.at.to_array())?;
            }
            continue;
        }
        // Bones keep their length: only the first piece moves, the rest turns.
        let mut last = DQuat::from_array([0.0; 4]);
        let turns = list.iter().map(|p| {
            last = if last.dot(p.turn) < 0.0 {
                -p.turn
            } else {
                p.turn
            };
            last.to_array().to_vec()
        });
        let turns: Vec<Vec<f64>> = turns.collect();
        write_track(scene, &j, TrackPath::Rotation, start, &turns, 1e-5);
        if root {
            let spots: Vec<Vec<f64>> = list.iter().map(|p| p.at.to_array().to_vec()).collect();
            write_track(scene, &j, TrackPath::Translation, start, &spots, 1e-5);
        }
    }
    if !settle {
        for j in &limp.stiff {
            let l = still.local[j];
            for (path, v) in [
                (TrackPath::Rotation, l.rotation.to_vec()),
                (TrackPath::Translation, l.translation.to_vec()),
            ] {
                if scene.tracks.contains_key(&(j.clone(), path)) {
                    write_track(scene, j, path, start, &[v], 1e-5);
                }
            }
        }
    }
    ch.update(&limp.node);
    Ok(())
}
