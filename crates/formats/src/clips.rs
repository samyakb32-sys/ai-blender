//! Parts of the one timeline as animations with names, for games that start each by itself.

use super::{Builder, FLOAT};
use engine3d_protocol::{ErrorCode, ErrorInfo};
use serde_json::{json, Value};
use std::collections::BTreeSet;

/// One animation with a name.
#[derive(Debug, Clone, PartialEq)]
pub struct Clip {
    pub name: String,
    /// Seconds.
    pub from: f64,
    pub to: f64,
    /// Only what these nodes and those below them do.
    pub nodes: Option<Vec<String>>,
}

impl Builder {
    /// The numbers of an accessor of floats.
    fn read(&self, accessor: usize) -> Option<Vec<f32>> {
        let a = &self.accessors[accessor];
        if a["componentType"] != json!(FLOAT) {
            return None;
        }
        let v = &self.views[a["bufferView"].as_u64()? as usize];
        let at = v["byteOffset"].as_u64()? as usize;
        let bytes = &self.bin[at..at + v["byteLength"].as_u64()? as usize];
        let four = bytes.chunks_exact(4);
        Some(
            four.map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
                .collect(),
        )
    }
}

/// What a channel has at `t`.
fn at(times: &[f32], values: &[f32], wide: usize, how: &str, turns: bool, t: f32) -> Vec<f32> {
    let of = |i: usize| values[i * wide..(i + 1) * wide].to_vec();
    let k = times.partition_point(|x| *x <= t);
    if k == 0 {
        return of(0);
    }
    if k == times.len() || how == "STEP" {
        return of(k - 1);
    }
    let s = (t - times[k - 1]) / (times[k] - times[k - 1]);
    let (a, b) = (of(k - 1), of(k));
    if turns {
        let q = |v: &[f32]| glam::Quat::from_xyzw(v[0], v[1], v[2], v[3]);
        return q(&a).slerp(q(&b), s).to_array().to_vec();
    }
    a.iter().zip(&b).map(|(a, b)| a + (b - a) * s).collect()
}

/// `whole` cut into `clips`, each from second 0. A clip has what changes while it runs, and what
/// stands elsewhere than in the still pose of the file (`nodes`).
pub(super) fn cut(
    b: &mut Builder,
    whole: &Value,
    clips: &[Clip],
    nodes: &[Value],
    below: impl Fn(&str) -> Result<BTreeSet<usize>, ErrorInfo>,
) -> Result<Vec<Value>, ErrorInfo> {
    let mut out = Vec::new();
    for clip in clips {
        let only = match &clip.nodes {
            None => None,
            Some(ids) => {
                let mut all = BTreeSet::new();
                for id in ids {
                    all.extend(below(id)?);
                }
                Some(all)
            }
        };
        let (from, to) = (clip.from as f32, clip.to as f32);
        let mut samplers = Vec::new();
        let mut channels = Vec::new();
        for c in whole["channels"].as_array().into_iter().flatten() {
            let node = c["target"]["node"].as_u64().map(|n| n as usize);
            if only
                .as_ref()
                .is_some_and(|o| node.is_none_or(|n| !o.contains(&n)))
            {
                continue;
            }
            let s = &whole["samplers"][c["sampler"].as_u64().unwrap_or(0) as usize];
            let index = |k: &str| s[k].as_u64().unwrap_or(0) as usize;
            let (Some(times), Some(values)) = (b.read(index("input")), b.read(index("output")))
            else {
                continue;
            };
            let wide = values.len() / times.len().max(1);
            if wide == 0 {
                continue;
            }
            let how = s["interpolation"].as_str().unwrap_or("LINEAR").to_owned();
            let path = c["target"]["path"].as_str().unwrap_or("").to_owned();
            let get = |t: f32| at(&times, &values, wide, &how, path == "rotation", t);
            let mut when = vec![0.0];
            let mut what = get(from);
            for (k, t) in times.iter().enumerate() {
                if *t > from + 1e-5 && *t < to - 1e-5 {
                    when.push(*t - from);
                    what.extend(&values[k * wide..(k + 1) * wide]);
                }
            }
            when.push(to - from);
            what.extend(get(to));
            let still = what.chunks(wide).all(|v| v == &what[..wide]);
            let rest = node.map(|n| match path.as_str() {
                "translation" | "rotation" | "scale" => nodes[n][&path].clone(),
                _ => Value::Null,
            });
            let usual: &[f32] = match path.as_str() {
                "translation" => &[0.0; 3],
                "rotation" => &[0.0, 0.0, 0.0, 1.0],
                "scale" => &[1.0; 3],
                _ => &[],
            };
            let rest: Vec<f32> = match rest.as_ref().and_then(Value::as_array) {
                Some(a) => a
                    .iter()
                    .filter_map(Value::as_f64)
                    .map(|v| v as f32)
                    .collect(),
                None => usual.to_vec(),
            };
            let same = |v: &[f32]| v.iter().zip(&rest).all(|(a, b)| (a - b).abs() < 1e-6);
            if still && !rest.is_empty() && same(&what[..wide]) {
                continue;
            }
            let kind = match path.as_str() {
                "translation" | "scale" => "VEC3",
                "rotation" => "VEC4",
                "weights" => "SCALAR",
                _ => b.accessors[index("output")]["type"]
                    .as_str()
                    .unwrap_or("SCALAR"),
            }
            .to_owned();
            let each = match kind.as_str() {
                "VEC2" => 2,
                "VEC3" => 3,
                "VEC4" => 4,
                _ => 1,
            };
            let input = b.floats(&when, "SCALAR", 1, None, true);
            let output = b.floats(&what, &kind, each, None, false);
            samplers.push(json!({"input": input, "output": output, "interpolation": how}));
            let mut c = c.clone();
            c["sampler"] = json!(samplers.len() - 1);
            channels.push(c);
        }
        if channels.is_empty() {
            let m = format!("nothing moves in clip '{}'", clip.name);
            return Err(ErrorInfo::new(ErrorCode::InvalidValue, m)
                .with_path(format!("/clips/{}", clip.name)));
        }
        out.push(json!({"name": clip.name, "samplers": samplers, "channels": channels}));
    }
    Ok(out)
}
