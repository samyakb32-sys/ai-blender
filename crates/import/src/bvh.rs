//! Reader for BVH motion recordings: a skeleton of offsets, then one line of numbers per frame.
//! It gives nodes and one animation; the file has no skin and does not say its unit.

use crate::document::{Document, GAnimation, GChannel, GNode, GPath};
use glam::{DQuat, DVec3};

const MAX_JOINTS: usize = 2000;
const MAX_FRAMES: usize = 200_000;
/// Numbers in all: joints times frames times channels.
const MAX_NUMBERS: usize = 60_000_000;

#[derive(Clone, Copy, PartialEq)]
enum Channel {
    Move(usize),
    Turn(DVec3),
}

struct Joint {
    node: usize,
    channels: Vec<Channel>,
}

fn channel(word: &str) -> Option<Channel> {
    let w = word.to_ascii_lowercase();
    let axis = match w.as_bytes().first()? {
        b'x' => 0,
        b'y' => 1,
        b'z' => 2,
        _ => return None,
    };
    match &w[1..] {
        "position" => Some(Channel::Move(axis)),
        "rotation" => Some(Channel::Turn(DVec3::AXES[axis])),
        _ => None,
    }
}

/// Metres per unit: the usual unit that makes a standing body of that size a person.
fn unit(tall: f64) -> f64 {
    // Metres, centimetres, millimetres, inches, and the unit of the CMU recordings.
    let units = [1.0, 0.01, 0.001, 0.0254, 0.056_444];
    let off = |u: &f64| (tall * u / 1.7).ln().abs();
    let best = units.into_iter().min_by(|a, b| off(a).total_cmp(&off(b)));
    best.filter(|u| tall > 1e-9 && off(u) < 1.2).unwrap_or(1.0)
}

pub fn parse(bytes: &[u8]) -> Result<Document, String> {
    let text = String::from_utf8_lossy(bytes);
    let text = text.trim_start_matches('\u{feff}');
    let mut lines = text.lines().enumerate().map(|(i, l)| (i + 1, l.trim()));
    let mut lines = lines.by_ref().filter(|(_, l)| !l.is_empty());
    let mut next = move |want: &str| lines.next().ok_or_else(|| format!("ends before {want}"));

    let (_, first) = next("HIERARCHY")?;
    if !first.eq_ignore_ascii_case("HIERARCHY") {
        return Err("does not begin with HIERARCHY".into());
    }
    let mut doc = Document::default();
    let mut joints: Vec<Joint> = Vec::new();
    // Open blocks: a joint, or `None` for an end site's node.
    let mut open: Vec<(usize, Option<usize>)> = Vec::new();
    let mut coming: Option<(String, bool)> = None;
    loop {
        let (n, line) = next("MOTION")?;
        let bad = |m: &str| format!("line {n}: {m}");
        // A brace may stand on the line of what it belongs to.
        let (line, opens) = match line.strip_suffix('{') {
            Some(l) => (l.trim(), true),
            None => (line, false),
        };
        let mut words = line.split_whitespace();
        let word = words.next().unwrap_or("").to_ascii_uppercase();
        match word.as_str() {
            "ROOT" | "JOINT" => {
                if (word == "ROOT") != open.is_empty() || coming.is_some() {
                    return Err(bad("a joint in the wrong place"));
                }
                let name: Vec<&str> = words.collect();
                coming = Some((name.join(" "), false));
            }
            "END" => {
                if open.is_empty() || coming.is_some() {
                    return Err(bad("an end site in the wrong place"));
                }
                coming = Some((String::new(), true));
            }
            "OFFSET" => {
                let v: Vec<f64> = words.filter_map(|w| w.parse().ok()).collect();
                let (Some((node, _)), Ok(v)) = (open.last(), <[f64; 3]>::try_from(v)) else {
                    return Err(bad("OFFSET needs three numbers, within a joint"));
                };
                doc.nodes[*node].translation = v;
            }
            "CHANNELS" => {
                let Some((_, Some(j))) = open.last() else {
                    return Err(bad("CHANNELS outside a joint"));
                };
                let count = words.next().and_then(|w| w.parse::<usize>().ok());
                let all: Option<Vec<Channel>> = words.map(channel).collect();
                match all {
                    Some(all) if count == Some(all.len()) => joints[*j].channels = all,
                    _ => {
                        return Err(bad(
                            "channels must be their number and Xposition ... Zrotation",
                        ))
                    }
                }
            }
            "}" => {
                if open.pop().is_none() || coming.is_some() {
                    return Err(bad("a } too many"));
                }
            }
            "MOTION" => break,
            "" if opens => {}
            _ => return Err(bad(&format!("unexpected {line:?}"))),
        }
        if opens {
            let Some((name, end)) = coming.take() else {
                return Err(bad("a { that belongs to nothing"));
            };
            if doc.nodes.len() >= MAX_JOINTS {
                return Err(format!("more than {MAX_JOINTS} joints"));
            }
            let node = doc.nodes.len();
            let up = open.last().map(|o| o.0);
            let name = match up {
                Some(u) if end => format!("{}_end", doc.nodes[u].name.as_deref().unwrap_or("")),
                _ => name,
            };
            doc.nodes.push(GNode {
                name: Some(name).filter(|n| !n.is_empty()),
                rotation: [0.0, 0.0, 0.0, 1.0],
                scale: [1.0; 3],
                ..GNode::default()
            });
            match up {
                Some(u) => doc.nodes[u].children.push(node),
                None => doc.roots.push(node),
            }
            open.push((node, (!end).then_some(joints.len())));
            if !end {
                joints.push(Joint {
                    node,
                    channels: Vec::new(),
                });
            }
        }
    }
    if !open.is_empty() || coming.is_some() {
        return Err("MOTION begins before every joint is closed".into());
    }
    if joints.is_empty() {
        return Err("has no joints".into());
    }

    let mut value = |key: &str| -> Result<f64, String> {
        let (n, line) = next(key)?;
        let v = line.split_once(':').filter(|(k, _)| {
            let same = |k: &str| {
                k.split_whitespace()
                    .collect::<String>()
                    .to_ascii_lowercase()
            };
            same(k) == same(key)
        });
        let v = v.and_then(|(_, v)| v.trim().parse::<f64>().ok());
        v.ok_or_else(|| format!("line {n}: expected \"{key}: number\""))
    };
    let frames = value("Frames")?;
    let every = value("Frame Time")?;
    if !(0.0..=MAX_FRAMES as f64).contains(&frames) {
        return Err(format!("{frames} frames; at most {MAX_FRAMES}"));
    }
    if !(1e-5..=10.0).contains(&every) {
        return Err(format!("a frame time of {every} seconds"));
    }
    let width: usize = joints.iter().map(|j| j.channels.len()).sum();
    if width * frames as usize > MAX_NUMBERS {
        return Err("too many numbers".into());
    }
    let mut numbers: Vec<f64> = Vec::new();
    // Rows may be broken over lines, so only the numbers count.
    while let Ok((n, line)) = next("") {
        for w in line.split_whitespace() {
            let v = w.parse::<f64>().ok().filter(|v| v.is_finite());
            numbers.push(v.ok_or_else(|| format!("line {n}: {w:?} is no number"))?);
        }
        if numbers.len() > MAX_NUMBERS {
            return Err("too many numbers".into());
        }
    }
    let rows = numbers.len().checked_div(width).unwrap_or(0);
    if rows * width != numbers.len() {
        doc.warnings
            .push("the last frame is cut off; left out".into());
    }
    if rows != frames as usize {
        doc.warnings
            .push(format!("says {frames} frames and has {rows}"));
    }

    // How tall it is as built tells the unit.
    let mut at = vec![DVec3::ZERO; doc.nodes.len()];
    let (mut lo, mut hi) = (DVec3::ZERO, DVec3::ZERO);
    for i in 0..doc.nodes.len() {
        for c in doc.nodes[i].children.clone() {
            at[c] = at[i] + DVec3::from_array(doc.nodes[c].translation);
            (lo, hi) = (lo.min(at[c]), hi.max(at[c]));
        }
    }
    let unit = unit((hi - lo).max_element());
    if unit != 1.0 {
        doc.warnings.push(format!(
            "BVH files do not name their unit; read as {unit} m, from the size of the skeleton"
        ));
    }
    for n in &mut doc.nodes {
        n.translation = n.translation.map(|v| v * unit);
    }

    let times: Vec<f64> = (0..rows).map(|r| r as f64 * every).collect();
    let mut channels = Vec::new();
    let mut first = 0;
    for j in &joints {
        let has = |f: fn(&Channel) -> bool| j.channels.iter().any(f);
        let (moves, turns) = (
            has(|c| matches!(c, Channel::Move(_))),
            has(|c| matches!(c, Channel::Turn(_))),
        );
        let mut add = |path, values: Vec<Vec<f64>>| {
            channels.push(GChannel {
                node: j.node,
                path,
                step: false,
                times: times.clone(),
                values,
            });
        };
        let row = |r: usize| &numbers[r * width + first..][..j.channels.len()];
        if moves && rows > 0 {
            let rest = doc.nodes[j.node].translation;
            let place = |r| {
                let mut at = rest;
                for (c, v) in j.channels.iter().zip(row(r)) {
                    if let Channel::Move(a) = c {
                        at[*a] = v * unit;
                    }
                }
                at.to_vec()
            };
            add(GPath::Translation, (0..rows).map(place).collect());
        }
        if turns && rows > 0 {
            let mut before = DQuat::IDENTITY;
            let turn = |r| {
                let mut q = DQuat::IDENTITY;
                for (c, v) in j.channels.iter().zip(row(r)) {
                    if let Channel::Turn(axis) = c {
                        q *= DQuat::from_axis_angle(*axis, (v % 360.0).to_radians());
                    }
                }
                let q = if q.dot(before) < 0.0 { -q } else { q }.normalize();
                before = q;
                q.to_array().to_vec()
            };
            add(GPath::Rotation, (0..rows).map(turn).collect());
        }
        first += j.channels.len();
    }
    if !channels.is_empty() {
        doc.animations.push(GAnimation {
            channels,
            ..GAnimation::default()
        });
    }
    if lies(&doc, &times) {
        stand_up(&mut doc);
        doc.warnings.push(
            "read as Z up, since it stands on Z = 0; turned to stand on Y (BVH files do not say)"
                .into(),
        );
    }
    Ok(doc)
}

/// Blender and some others write Z up. Then most of it stands on Z = 0, far taller than along Y.
fn lies(doc: &Document, times: &[f64]) -> bool {
    let some = times.iter().step_by(times.len().div_ceil(8).max(1));
    let mut when: Vec<Option<f64>> = some.map(|t| Some(*t)).collect();
    if when.is_empty() {
        when.push(None);
    }
    let (mut size, mut foot) = (DVec3::ZERO, 0.0);
    for t in &when {
        let at = doc.worlds(&doc.places(*t));
        let at = at.iter().map(|m| m.w_axis.truncate());
        let (mut lo, mut hi) = (DVec3::INFINITY, DVec3::NEG_INFINITY);
        at.for_each(|p| (lo, hi) = (lo.min(p), hi.max(p)));
        size += hi - lo;
        foot += lo.z.abs();
    }
    size.z > 1.5 * size.y && foot < 0.15 * size.z
}

fn stand_up(doc: &mut Document) {
    let up = |v: &mut [f64]| (v[1], v[2]) = (v[2], -v[1]);
    for n in &mut doc.nodes {
        up(&mut n.translation);
    }
    for c in doc.animations.iter_mut().flat_map(|a| &mut a.channels) {
        c.values.iter_mut().for_each(|v| up(v));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SMALL: &str = "HIERARCHY\nROOT hips\n{\n OFFSET 0 0 0\n CHANNELS 6 Xposition Yposition Zposition Zrotation Xrotation Yrotation\n JOINT head\n {\n  OFFSET 0 170 0\n  CHANNELS 3 Zrotation Xrotation Yrotation\n  End Site\n  {\n   OFFSET 0 10 0\n  }\n }\n}\nMOTION\nFrames: 2\nFrame Time: 0.5\n1 2 3 0 0 0 0 0 0\n4 5 6 90 0 90 0 0 0\n";

    #[test]
    fn turns_follow_the_order_of_the_channels() {
        let doc = parse(SMALL.as_bytes()).unwrap();
        let names: Vec<_> = doc
            .nodes
            .iter()
            .map(|n| n.name.as_deref().unwrap())
            .collect();
        assert_eq!(names, ["hips", "head", "head_end"]);
        let w = doc.worlds(&doc.places(Some(0.5)));
        assert!(
            w[0].w_axis
                .truncate()
                .distance(DVec3::new(0.04, 0.05, 0.06))
                < 1e-12
        );
        // First about its own Y, then Z: X goes to -Z and stays there, Y goes to -X.
        let x = w[0].transform_vector3(DVec3::X);
        assert!(x.distance(DVec3::NEG_Z) < 1e-12, "{x}");
        assert!(
            w[1].w_axis
                .truncate()
                .distance(DVec3::new(0.04 - 1.7, 0.05, 0.06))
                < 1e-12
        );
    }

    #[test]
    fn one_that_lies_is_stood_up() {
        let text = "HIERARCHY\nROOT hips { OFFSET 0 0 90 CHANNELS 3 Xrotation Yrotation Zrotation\nJOINT head { OFFSET 0 -1 80 CHANNELS 0 }\nJOINT foot { OFFSET 9 -5 -90 CHANNELS 0 } }\nMOTION\nFrames: 1\nFrame Time: 0.1\n0 0 90\n";
        let text = text
            .replace("{ ", "\n{\n")
            .replace(" CH", "\nCH")
            .replace(" }", "\n}");
        let doc = parse(text.as_bytes()).unwrap();
        let w = doc.worlds(&doc.places(Some(0.0)));
        let foot = w[2].w_axis.truncate();
        // (9, -5, -90) turned by 90 degrees about Z is (5, 9, -90), and that stood up (5, -90, -9).
        assert!(foot.distance(DVec3::new(0.05, 0.0, -0.09)) < 1e-9, "{foot}");
        assert!(doc.warnings.iter().any(|w| w.contains("Z up")));
    }

    #[test]
    fn broken_files_are_told_not_guessed() {
        for (from, to, says) in [
            ("HIERARCHY", "HELLO", "HIERARCHY"),
            ("0 170 0", "0 170", "OFFSET"),
            ("CHANNELS 3", "CHANNELS 4", "channels"),
            ("Frames: 2", "Frames: -2", "frames"),
            ("Time: 0.5", "Time: 0", "frame time"),
            ("4 5 6", "4 five 6", "no number"),
            ("JOINT head", "ROOT head", "wrong place"),
            (" }\n}\nMOTION", " }\nMOTION", "closed"),
        ] {
            let e = parse(SMALL.replacen(from, to, 1).as_bytes()).unwrap_err();
            assert!(e.contains(says), "{to}: {e}");
        }
        let cut = parse(&SMALL.as_bytes()[..SMALL.len() - 8]).unwrap();
        assert_eq!(cut.animations[0].channels[0].times.len(), 1);
        assert_eq!(cut.warnings.len(), 3, "{:?}", cut.warnings);
    }
}
