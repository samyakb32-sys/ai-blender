//! What moves in a file: curves of single numbers over the frames.

use super::file::At;
use std::collections::HashMap;

/// Most frames of one movement.
pub const MOST_FRAMES: f64 = 20_000.0;

#[derive(Clone, Copy)]
struct Key {
    /// Handle before, the key, handle after: frame and value of each.
    at: [[f64; 2]; 3],
    kind: i64,
    ease: i64,
    back: f64,
    period: f64,
}

pub struct Curve {
    keys: Vec<Key>,
    /// Goes on straight past its ends.
    straight: bool,
    /// Repeats before and after: 1 the same again, 2 further on each time, 3 there and back.
    again: Option<[i64; 2]>,
    /// The numbers of a sum of powers of the frame, and whether it comes on top.
    powers: Option<(Vec<f64>, bool)>,
}

type Set = HashMap<(String, usize), Curve>;

struct Strip {
    start: f64,
    end: f64,
    from: f64,
    to: f64,
    scale: f64,
    set: Set,
}

/// All curves of one thing.
#[derive(Default)]
pub struct Curves {
    set: Set,
    strips: Vec<Strip>,
    /// Changes of curves that are not known here.
    pub unknown: bool,
}

pub fn curve(c: &At, unknown: &mut bool) -> Option<Curve> {
    let n = c.n("totvert").max(0) as usize;
    let key = |b: &At| Key {
        at: [0, 1, 2].map(|k| [b.nth("vec", k * 3), b.nth("vec", k * 3 + 1)]),
        kind: b.n("ipo"),
        ease: b.n("easing"),
        back: b.f("back"),
        period: b.f("period"),
    };
    let mut keys: Vec<Key> = c.many("bezt", "BezTriple", n).iter().map(key).collect();
    if keys.is_empty() {
        // Baked samples.
        let point = |p: &At| {
            let v = p.v::<2>("vec");
            Key {
                at: [v; 3],
                kind: 1,
                ease: 0,
                back: 0.0,
                period: 0.0,
            }
        };
        keys = c.many("fpt", "FPoint", n).iter().map(point).collect();
    }
    keys.retain(|k| k.at.iter().flatten().all(|v| v.is_finite()));
    keys.sort_by(|a, b| a.at[1][0].total_cmp(&b.at[1][0]));
    let (mut again, mut powers) = (None, None);
    for m in c.list("modifiers") {
        // Switched off.
        if m.n("flag") & 8 != 0 {
            continue;
        }
        match m.go("data") {
            Some(d) if d.is("FMod_Cycles") => again = Some([d.n("before_mode"), d.n("after_mode")]),
            Some(d) if d.is("FMod_Generator") && d.n("mode") == 0 => {
                let n = d.n("arraysize").clamp(0, 64) as usize;
                let mut all = d.numbers("coefficients", "float");
                all.truncate(n);
                powers = Some((all, d.n("flag") & 1 != 0));
            }
            _ => *unknown = true,
        }
    }
    (!keys.is_empty() || powers.is_some()).then_some(Curve {
        keys,
        straight: c.n("extend") == 1,
        again,
        powers,
    })
}

fn into_set(curves: &[At], unknown: &mut bool) -> Set {
    let mut set = Set::new();
    for c in curves {
        // Switched off.
        if c.n("flag") & 16 != 0 {
            continue;
        }
        if let Some(made) = curve(c, unknown) {
            let i = c.n("array_index").max(0) as usize;
            set.insert((c.text("rna_path"), i), made);
        }
    }
    set
}

/// The curves of an action for one of those it moves. Since 4.4 an action has a set for each.
fn action(a: &At, slot: Option<i64>, unknown: &mut bool) -> Set {
    let mut list = a.list("curves");
    let data = a.row(
        "strip_keyframe_data_array",
        a.n("strip_keyframe_data_array_num").max(0) as usize,
    );
    for layer in a
        .row("layer_array", a.n("layer_array_num").max(0) as usize)
        .into_iter()
        .flatten()
        .take(1)
    {
        for strip in layer
            .row("strip_array", layer.n("strip_array_num").max(0) as usize)
            .into_iter()
            .flatten()
        {
            let Some(Some(d)) = data.get(strip.n("data_index").max(0) as usize) else {
                continue;
            };
            let bags = d.row(
                "channelbag_array",
                d.n("channelbag_array_num").max(0) as usize,
            );
            let bags: Vec<At> = bags.into_iter().flatten().collect();
            let own = bags.iter().find(|b| Some(b.n("slot_handle")) == slot);
            if let Some(b) = own.or_else(|| bags.first().filter(|_| slot.is_none())) {
                list.extend(
                    b.row("fcurve_array", b.n("fcurve_array_num").max(0) as usize)
                        .into_iter()
                        .flatten(),
                );
            }
        }
    }
    into_set(&list, unknown)
}

impl Curves {
    /// What moves a thing with a name.
    pub fn of(id: &At) -> Curves {
        let mut out = Curves::default();
        let Some(adt) = id.go("adt") else { return out };
        let slot = |s: &At, name: &str| s.has(name).then(|| s.n(name));
        if let Some(a) = adt.go("action") {
            out.set = action(&a, slot(&adt, "slot_handle"), &mut out.unknown);
            return out;
        }
        // Tracks and strips that are switched off.
        for track in adt
            .list("nla_tracks")
            .iter()
            .filter(|t| t.n("flag") & 4 == 0)
        {
            for s in track
                .list("strips")
                .iter()
                .filter(|s| s.n("flag") & 4096 == 0)
            {
                let Some(a) = s.go("act") else { continue };
                out.strips.push(Strip {
                    start: s.f("start"),
                    end: s.f("end"),
                    from: s.f("actstart"),
                    to: s.f("actend"),
                    scale: s.f("scale").max(1e-6),
                    set: action(&a, slot(s, "action_slot_handle"), &mut out.unknown),
                });
            }
        }
        out
    }

    /// One action, of a thing that is not playing it now.
    pub fn only(a: &At) -> Curves {
        let slots = a.row("slot_array", a.n("slot_array_num").max(0) as usize);
        let slot = slots.into_iter().flatten().next().map(|s| s.n("handle"));
        Curves::slot(a, slot)
    }

    pub fn slot(a: &At, slot: Option<i64>) -> Curves {
        let mut unknown = false;
        let set = action(a, slot, &mut unknown);
        Curves {
            set,
            unknown,
            ..Curves::default()
        }
    }

    fn sets(&self) -> impl Iterator<Item = &Set> {
        std::iter::once(&self.set).chain(self.strips.iter().map(|s| &s.set))
    }

    pub fn paths(&self) -> impl Iterator<Item = &str> {
        self.sets().flat_map(|s| s.keys()).map(|k| &*k.0)
    }

    /// The value at a frame, if a curve says one.
    pub fn at(&self, path: &str, i: usize, frame: f64) -> Option<f64> {
        let key = (path.to_owned(), i);
        if let Some(c) = self.set.get(&key) {
            return Some(c.at(frame));
        }
        // The last that began by then, or the first of all before that.
        let have = || self.strips.iter().filter(|s| s.set.contains_key(&key));
        let begun = have().filter(|s| s.start <= frame + 1e-6);
        let s = begun.fold(None, |b: Option<&Strip>, s| match b {
            Some(b) if b.start > s.start && b.end > frame => Some(b),
            _ => Some(s),
        });
        let s = s.or_else(|| have().min_by(|a, b| a.start.total_cmp(&b.start)))?;
        let t = (frame.clamp(s.start, s.end) - s.start) / s.scale;
        let long = (s.to - s.from).max(1e-6);
        let t = if t > long {
            t - ((t / long - 1e-9).floor() * long)
        } else {
            t
        };
        Some(s.set[&key].at(s.from + t))
    }

    /// From which frame to which something moves of what `ours` picks, and whether it all
    /// jumps from key to key.
    pub fn span(&self, ours: impl Fn(&str) -> bool, last: f64) -> Option<(f64, f64, bool)> {
        let (mut lo, mut hi, mut jumps) = (f64::MAX, f64::MIN, true);
        for (key, c) in self.set.iter().filter(|c| ours(&c.0 .0)) {
            let _ = key;
            if let (Some(a), Some(b)) = (c.keys.first(), c.keys.last()) {
                (lo, hi) = (lo.min(a.at[1][0]), hi.max(b.at[1][0]));
            }
            if c.powers.is_some() {
                (lo, hi, jumps) = (lo.min(0.0), hi.max(last), false);
            }
            jumps &= c.keys.iter().all(|k| k.kind == 0);
            if c.again.is_some() || (c.straight && c.keys.len() > 1) {
                (lo, hi) = (lo.min(0.0), hi.max(last));
            }
        }
        for s in &self.strips {
            if s.set.keys().any(|k| ours(&k.0)) {
                (lo, hi, jumps) = (lo.min(s.start), hi.max(s.end), false);
            }
        }
        (lo <= hi).then_some((lo, hi, jumps))
    }

    /// The frames that have a key.
    pub fn keys(&self, ours: impl Fn(&str) -> bool) -> Vec<f64> {
        let mut out: Vec<f64> = self
            .set
            .iter()
            .filter(|c| ours(&c.0 .0))
            .flat_map(|c| c.1.keys.iter().map(|k| k.at[1][0]))
            .collect();
        out.sort_by(f64::total_cmp);
        out.dedup();
        out
    }
}

impl Curve {
    pub fn at(&self, frame: f64) -> f64 {
        let keyed = || match self.keys.is_empty() {
            true => 0.0,
            false => self.keyed(frame),
        };
        let Some((by, more)) = &self.powers else {
            return keyed();
        };
        let sum = by.iter().rev().fold(0.0, |s, b| s * frame + b);
        sum + if *more { keyed() } else { 0.0 }
    }

    fn keyed(&self, frame: f64) -> f64 {
        let (first, last) = (&self.keys[0], &self.keys[self.keys.len() - 1]);
        let (a, b) = (first.at[1], last.at[1]);
        let long = b[0] - a[0];
        if let Some(again) = self.again.filter(|_| long > 0.0) {
            let how = if frame < a[0] {
                again[0]
            } else if frame > b[0] {
                again[1]
            } else {
                0
            };
            if how != 0 {
                let round = ((frame - a[0]) / long).floor();
                let mut f = frame - round * long;
                if how == 3 && round as i64 % 2 != 0 {
                    f = b[0] - (f - a[0]);
                }
                let more = if how == 2 { round * (b[1] - a[1]) } else { 0.0 };
                return self.inside(f) + more;
            }
        }
        let past = |from: [f64; 2], to: [f64; 2]| {
            let run = to[0] - from[0];
            if run.abs() < 1e-9 {
                0.0
            } else {
                (to[1] - from[1]) / run
            }
        };
        let many = self.straight && self.keys.len() > 1;
        if frame <= a[0] {
            let next = if first.kind == 2 {
                first.at[0]
            } else {
                self.keys[1.min(self.keys.len() - 1)].at[1]
            };
            return a[1]
                + if many {
                    past(a, next) * (frame - a[0])
                } else {
                    0.0
                };
        }
        if frame >= b[0] {
            let before = &self.keys[self.keys.len().saturating_sub(2)];
            let next = if before.kind == 2 {
                last.at[2]
            } else {
                before.at[1]
            };
            return b[1]
                + if many {
                    past(b, next) * (frame - b[0])
                } else {
                    0.0
                };
        }
        self.inside(frame)
    }

    fn inside(&self, frame: f64) -> f64 {
        let i = self.keys.partition_point(|k| k.at[1][0] <= frame);
        let Some(z) = self.keys.get(i) else {
            return self.keys[self.keys.len() - 1].at[1][1];
        };
        if i == 0 {
            return z.at[1][1];
        }
        let k = &self.keys[i - 1];
        let (a, d) = (k.at[1], z.at[1]);
        let long = d[0] - a[0];
        let x = (frame - a[0]) / long;
        match k.kind {
            0 => a[1],
            1 => a[1] + (d[1] - a[1]) * x,
            2 => {
                // Handles that reach past each other are drawn in, so that time only goes on.
                let (mut b, mut c) = (k.at[2], z.at[0]);
                let (l, r) = ((b[0] - a[0]).abs(), (d[0] - c[0]).abs());
                if l + r > long {
                    let by = long / (l + r);
                    b = [a[0] + (b[0] - a[0]) * by, a[1] + (b[1] - a[1]) * by];
                    c = [d[0] + (c[0] - d[0]) * by, d[1] + (c[1] - d[1]) * by];
                }
                let on = |u: f64, k: usize| {
                    let v = 1.0 - u;
                    a[k] * v * v * v
                        + 3.0 * b[k] * v * v * u
                        + 3.0 * c[k] * v * u * u
                        + d[k] * u * u * u
                };
                let (mut lo, mut hi) = (0.0, 1.0);
                for _ in 0..40 {
                    let mid = (lo + hi) / 2.0;
                    if on(mid, 0) < frame {
                        lo = mid
                    } else {
                        hi = mid
                    }
                }
                on((lo + hi) / 2.0, 1)
            }
            _ => a[1] + (d[1] - a[1]) * ease(k, long, x),
        }
    }
}

const BACK: i64 = 3;
const BOUNCE: i64 = 4;
const CIRC: i64 = 5;
const CUBIC: i64 = 6;
const ELASTIC: i64 = 7;
const EXPO: i64 = 8;
const QUAD: i64 = 9;
const QUART: i64 = 10;
const QUINT: i64 = 11;
const SINE: i64 = 12;

/// The named ways from one key to the next.
fn ease(k: &Key, long: f64, x: f64) -> f64 {
    let into = |x: f64| -> f64 {
        match k.kind {
            CIRC => 1.0 - (1.0 - x * x).max(0.0).sqrt(),
            BOUNCE => {
                // Bounces: ever lower towards the start.
                let y = 1.0 - x;
                let n = 7.5625;
                let b = if y < 1.0 / 2.75 {
                    n * y * y
                } else if y < 2.0 / 2.75 {
                    n * (y - 1.5 / 2.75).powi(2) + 0.75
                } else if y < 2.5 / 2.75 {
                    n * (y - 2.25 / 2.75).powi(2) + 0.9375
                } else {
                    n * (y - 2.625 / 2.75).powi(2) + 0.984375
                };
                1.0 - b
            }
            ELASTIC => {
                if x <= 0.0 || x >= 1.0 {
                    return x.clamp(0.0, 1.0);
                }
                let p = if k.period > 0.0 { k.period / long } else { 0.3 };
                -(2f64.powf(10.0 * (x - 1.0)))
                    * ((x - 1.0 - p / 4.0) * std::f64::consts::TAU / p).sin()
            }
            BACK => {
                let s = if k.back > 0.0 { k.back } else { 1.701_58 };
                x * x * ((s + 1.0) * x - s)
            }
            SINE => 1.0 - (x * std::f64::consts::FRAC_PI_2).cos(),
            EXPO => {
                if x <= 0.0 {
                    0.0
                } else {
                    2f64.powf(10.0 * (x - 1.0))
                }
            }
            QUAD => x * x,
            CUBIC => x.powi(3),
            QUART => x.powi(4),
            QUINT => x.powi(5),
            _ => x,
        }
    };
    // 0 is what suits the kind: those that overshoot do so at their end.
    let how = match (k.ease, k.kind) {
        (0, BACK | BOUNCE | ELASTIC) => 2,
        (0, _) => 1,
        (e, _) => e,
    };
    match how {
        1 => into(x),
        2 => 1.0 - into(1.0 - x),
        _ if x < 0.5 => into(2.0 * x) / 2.0,
        _ => 1.0 - into(2.0 - 2.0 * x) / 2.0,
    }
}

/// Leaves out what lies on straight lines between the others.
pub fn thin(times: &[f64], values: &[Vec<f64>], near: f64) -> Vec<usize> {
    let mut keep = vec![false; times.len()];
    let Some(last) = times.len().checked_sub(1) else {
        return Vec::new();
    };
    (keep[0], keep[last]) = (true, true);
    let mut open = vec![(0, last)];
    while let Some((a, b)) = open.pop() {
        let mut worst = (near, 0);
        for i in a + 1..b {
            let x = (times[i] - times[a]) / (times[b] - times[a]);
            for ((v, p), q) in values[i].iter().zip(&values[a]).zip(&values[b]) {
                let off = (v - (p + (q - p) * x)).abs();
                if off > worst.0 {
                    worst = (off, i);
                }
            }
        }
        if worst.1 > 0 {
            keep[worst.1] = true;
            open.extend([(a, worst.1), (worst.1, b)]);
        }
    }
    let same = |i: usize| {
        values[i]
            .iter()
            .zip(&values[0])
            .all(|(a, b)| (a - b).abs() <= near)
    };
    let kept: Vec<usize> = (0..=last).filter(|i| keep[*i]).collect();
    if kept.len() == 2 && same(last) {
        return vec![0];
    }
    kept
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn straight_ways_need_two_keys() {
        let t: Vec<f64> = (0..50).map(f64::from).collect();
        let bent: Vec<Vec<f64>> = t.iter().map(|t| vec![t.min(20.0)]).collect();
        assert_eq!(thin(&t, &bent, 1e-6), [0, 20, 49]);
        assert_eq!(thin(&t, &vec![vec![3.0]; 50], 1e-6), [0]);
    }

    #[test]
    fn every_way_begins_and_ends_at_its_keys() {
        for kind in 3..=12 {
            for ease_ in 0..=3 {
                let k = Key {
                    at: [[0.0; 2]; 3],
                    kind,
                    ease: ease_,
                    back: 1.7,
                    period: 0.0,
                };
                assert!(ease(&k, 10.0, 0.0).abs() < 2e-3, "{kind} {ease_}");
                assert!((ease(&k, 10.0, 1.0) - 1.0).abs() < 2e-3, "{kind} {ease_}");
            }
        }
    }
}
