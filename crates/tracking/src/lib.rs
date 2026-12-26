//! Finds how the camera of a film moved, and what its lens was like, from the pictures alone:
//! what Blender's Movie Clip Editor does. [`follow`] follows points through the pictures,
//! [`solve`] finds the cameras and where the points are in space.
//!
//! Size, place and what is up cannot be known from pictures: the first camera is at 0 and looks
//! along -Z, and lengths are in a unit of no meaning.

mod fit;
mod follow;
mod pair;
mod sums;

pub use fit::{fit, miss, shown, stand, How, Model, Pose, Sight};
pub use follow::{follow, Grey, Trail};
pub use sums::{axes, inverse, solve as solve_symmetric};

use engine3d_geometry::par;
use glam::{dvec2, DVec2, DVec3};

/// What was found.
#[derive(Clone, Debug)]
pub struct Solved {
    /// One for each picture.
    pub poses: Vec<Pose>,
    /// Pictures in which too little was seen: their pose is a guess from those beside them.
    pub guessed: Vec<usize>,
    /// Focal length where half the picture's height is 1.
    pub long: f64,
    /// Points in space, and which trail each belongs to.
    pub points: Vec<(usize, DVec3)>,
    /// How far points are seen from where they should be, in pixels: the usual one.
    pub miss: f64,
    /// The camera stood still and only turned (or did not move): nothing is known of distances.
    pub turning: bool,
}

/// Picture places from the middle, half the height 1, +Y up.
pub fn centred(p: DVec2, w: f64, h: f64) -> DVec2 {
    dvec2(p.x - w / 2.0, h / 2.0 - p.y) * (2.0 / h)
}

pub fn long_of(vertical_fov_deg: f64) -> f64 {
    1.0 / (vertical_fov_deg.to_radians() / 2.0).tan()
}

pub fn fov_of(long: f64) -> f64 {
    (1.0 / long).atan().to_degrees() * 2.0
}

struct Job<'a> {
    trails: &'a [Trail],
    /// The trails' places, centred.
    at: Vec<Vec<DVec2>>,
    count: usize,
    pixels: f64,
}

impl Job<'_> {
    fn seen(&self, trail: usize, frame: usize) -> Option<DVec2> {
        let first = self.trails[trail].first;
        self.at[trail].get(frame.checked_sub(first)?).copied()
    }

    fn both(&self, a: usize, b: usize) -> Vec<(usize, DVec2, DVec2)> {
        (0..self.trails.len())
            .filter_map(|t| Some((t, self.seen(t, a)?, self.seen(t, b)?)))
            .collect()
    }

    fn how(&self, rounds: usize, fixed_lens: bool) -> How {
        How {
            rounds,
            fixed_lens,
            turning: false,
            pixels: self.pixels,
        }
    }

    /// Pictures far enough apart to show something new.
    fn keys(&self) -> Vec<usize> {
        let most = 48;
        let mut step = 0.05;
        loop {
            let mut keys = vec![0];
            let mut last = 0;
            for f in 1..self.count {
                let both = self.both(last, f);
                let next = self.both(last, f + 1);
                let mut far: Vec<f64> = both.iter().map(|(_, a, b)| a.distance(*b)).collect();
                far.sort_by(f64::total_cmp);
                // Those that moved most: parallax near the camera counts, not only the usual.
                let far = far.get(far.len() * 3 / 4).copied().unwrap_or(0.0);
                let few = f > last + 1 && next.len() < 40;
                if far > step || few || f - last >= 60 {
                    keys.push(f);
                    last = f;
                }
            }
            if last + 1 < self.count {
                keys.push(self.count - 1);
            }
            if keys.len() <= most {
                return keys;
            }
            step *= 1.3;
        }
    }
}

/// Cameras for all pictures of a film of `w` x `h` pixels from the trails of its points.
/// `long`: the focal length, if it is known.
pub fn solve(
    trails: &[Trail],
    count: usize,
    w: f64,
    h: f64,
    long: Option<f64>,
) -> Result<Solved, String> {
    let at = trails
        .iter()
        .map(|t| t.at.iter().map(|p| centred(*p, w, h)).collect())
        .collect();
    let job = Job {
        trails,
        at,
        count,
        pixels: h / 2.0,
    };
    if count < 2 {
        return Err("one picture shows no motion".into());
    }
    let least = (0..count - 1)
        .map(|f| (job.both(f, f + 1).len(), f))
        .min()
        .unwrap_or((0, 0));
    if least.0 < 8 {
        return Err(format!(
            "only {} points could be followed from picture {} to the next: a cut, a blurred or an \
             empty picture",
            least.0, least.1
        ));
    }
    let keys = job.keys();
    let guesses: Vec<f64> = match long {
        Some(l) => vec![l],
        None => [26.0, 42.0, 62.0].map(long_of).to_vec(),
    };
    // The pair of pictures that shows best how far things are: that which no turn explains.
    let mut pairs: Vec<(f64, f64, usize, usize)> = Vec::new();
    for (i, a) in keys.iter().enumerate() {
        for b in &keys[i + 1..] {
            let both = job.both(*a, *b);
            if both.len() < 24 {
                break;
            }
            let miss = guesses.iter().map(|l| {
                let way = |p: DVec2| p.extend(-l).normalize();
                let ways: Vec<_> = both.iter().map(|(_, a, b)| (way(*a), way(*b))).collect();
                pair::turned(&ways).1 * l * job.pixels
            });
            let miss = miss.fold(f64::MAX, f64::min);
            let enough = (both.len() as f64 / 150.0).min(1.0);
            pairs.push((miss.min(60.0) * enough.sqrt(), miss, *a, *b));
        }
    }
    pairs.sort_by(|a, b| b.0.total_cmp(&a.0));
    let moves = pairs.first().is_some_and(|p| p.1 > 1.2);
    let turning = turning_only(&job, &keys, &guesses, long.is_some());
    let turn_miss = turning.as_ref().map_or(f64::MAX, |t| t.miss);
    let mut best: Option<Solved> = None;
    if moves {
        for (_, _, a, b) in pairs.iter().take(1) {
            best = walked(&job, &keys, (*a, *b), &guesses, long.is_some());
        }
    }
    // More freedom fits a little better in any case: only much better is another answer.
    let walks = best.filter(|b| b.miss < turn_miss * 0.75);
    walks
        .or(turning)
        .ok_or_else(|| "no way of a camera explains how the points move".into())
}

fn middle(mut all: Vec<f64>) -> f64 {
    all.sort_by(f64::total_cmp);
    all.get(all.len() / 2).copied().unwrap_or(f64::MAX)
}

/// A camera that goes somewhere.
fn walked(
    job: &Job,
    keys: &[usize],
    (a, b): (usize, usize),
    guesses: &[f64],
    fixed: bool,
) -> Option<Solved> {
    // Some pictures from one of the pair to the other tell the right start from wrong ones.
    let between: Vec<usize> = {
        let all: Vec<usize> = keys
            .iter()
            .copied()
            .filter(|k| (a..=b).contains(k))
            .collect();
        let many = all.len().min(6);
        (0..many)
            .map(|i| all[i * (all.len() - 1) / (many - 1).max(1)])
            .collect()
    };
    let both = job.both(a, b);
    let mut starts = Vec::new();
    for long in guesses {
        let way = |p: DVec2| p.extend(-long).normalize();
        let ways: Vec<_> = both.iter().map(|(_, a, b)| (way(*a), way(*b))).collect();
        for (pose, _) in pair::apart(&ways, 1.0 / (long * job.pixels)) {
            starts.push((*long, pose));
        }
    }
    let tried = par::map(starts.len(), |i| {
        let (long, pose) = starts[i];
        let mut grown = Grown::new(job, long);
        grown.poses[a] = Some(Pose::START);
        grown.poses[b] = Some(pose);
        grown.place(0.3);
        grown.improve(&job.how(8, true))?;
        for k in &between {
            grown.add(*k);
        }
        grown.place(0.3);
        let cost = grown.improve(&job.how(20, fixed))?;
        // A start that explains few points is no good either.
        let part = grown.used as f64 / both.len().max(1) as f64;
        Some((cost + (0.6 - part).max(0.0) * 4.0, grown))
    });
    let mut tried: Vec<_> = tried.into_iter().flatten().collect();
    tried.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut grown = tried.into_iter().next()?.1;
    // The others, from the known ones outwards.
    let mut new = 0;
    loop {
        let known = |k: usize| grown.poses[k].is_some();
        let near = |k: usize| {
            keys.iter()
                .filter(|o| known(**o))
                .map(|o| o.abs_diff(k))
                .min()
        };
        let next = keys
            .iter()
            .copied()
            .filter(|k| !known(*k) && !grown.failed[*k])
            .min_by_key(|k| near(*k));
        let Some(k) = next else { break };
        if !grown.add(k) {
            grown.failed[k] = true;
            continue;
        }
        grown.place(0.5);
        new += 1;
        if new % 4 == 0 {
            grown.improve(&job.how(5, fixed))?;
            grown.place(0.5);
        }
    }
    for _ in 0..3 {
        grown.improve(&job.how(20, fixed))?;
        grown.failed.fill(false);
        for k in keys {
            if grown.poses[*k].is_none() {
                grown.add(*k);
            }
        }
        grown.place(0.4);
    }
    grown.improve(&job.how(30, fixed))?;
    grown.finish(false)
}

/// What is known so far.
#[derive(Clone)]
struct Grown<'a> {
    job: &'a Job<'a>,
    poses: Vec<Option<Pose>>,
    failed: Vec<bool>,
    points: Vec<Option<DVec3>>,
    long: f64,
    used: usize,
}

impl<'a> Grown<'a> {
    fn new(job: &'a Job, long: f64) -> Self {
        Self {
            job,
            poses: vec![None; job.count],
            failed: vec![false; job.count],
            points: vec![None; job.trails.len()],
            long,
            used: 0,
        }
    }

    /// Finds where points are that are seen from places far enough apart (degrees).
    fn place(&mut self, least: f64) {
        let (job, long) = (self.job, self.long);
        let known: Vec<(usize, Pose)> = (0..job.count)
            .filter_map(|f| Some((f, self.poses[f]?)))
            .collect();
        let old = &self.points;
        self.points = par::map(old.len(), |t| {
            let rays: Vec<_> = known
                .iter()
                .filter_map(|(f, pose)| {
                    let at = job.seen(t, *f)?;
                    Some((pose, at, (pose.eye, pose.ray(at, long))))
                })
                .collect();
            if rays.len() < 2 {
                return None;
            }
            let good = |x: DVec3| {
                let miss = |(pose, at, _): &(&Pose, DVec2, (DVec3, DVec3))| {
                    shown(pose.local(x), long).map_or(f64::MAX, |q| q.distance(*at) * job.pixels)
                };
                let near = rays.iter().filter(|r| miss(r) < 3.0).count();
                near * 10 >= rays.len() * 8
            };
            if let Some(x) = old[t].filter(|x| good(*x)) {
                return Some(x);
            }
            let ways: Vec<_> = rays.iter().map(|r| r.2).collect();
            let (x, wide) = fit::meet(&ways)?;
            (wide.to_degrees() > least && good(x)).then_some(x)
        });
    }

    fn model(&self) -> (Model, Vec<Sight>, Vec<usize>, Vec<usize>) {
        let frames: Vec<usize> = (0..self.job.count)
            .filter(|f| self.poses[*f].is_some())
            .collect();
        let points: Vec<usize> = (0..self.points.len())
            .filter(|t| self.points[*t].is_some())
            .collect();
        let model = Model {
            poses: frames.iter().filter_map(|f| self.poses[*f]).collect(),
            points: points.iter().filter_map(|t| self.points[*t]).collect(),
            long: self.long,
        };
        let mut all = Vec::new();
        for (point, t) in points.iter().enumerate() {
            for (camera, f) in frames.iter().enumerate() {
                if let Some(at) = self.job.seen(*t, *f) {
                    all.push(Sight { camera, point, at });
                }
            }
        }
        (model, all, frames, points)
    }

    /// Everything together. `None` if there is too little to go by.
    fn improve(&mut self, how: &How) -> Option<f64> {
        let (mut m, all, frames, points) = self.model();
        self.used = points.len();
        if points.len() < 12 || frames.len() < 2 {
            return None;
        }
        // Lengths of about 1 between the cameras keep the sums sound.
        let cost = fit::fit(&mut m, &all, *how);
        let from = m.poses[0].eye;
        let far = m
            .poses
            .iter()
            .map(|p| p.eye.distance(from))
            .fold(0.0, f64::max);
        let by = if far > 1e-9 && !how.turning {
            1.0 / far
        } else {
            1.0
        };
        for (f, p) in frames.iter().zip(&m.poses) {
            self.poses[*f] = Some(Pose {
                turn: p.turn,
                eye: (p.eye - from) * by,
            });
        }
        for (t, x) in points.iter().zip(&m.points) {
            self.points[*t] = Some((*x - from) * by);
        }
        self.long = m.long;
        Some(cost)
    }

    fn sights(&self, frame: usize) -> Vec<(DVec3, DVec2)> {
        (0..self.points.len())
            .filter_map(|t| Some((self.points[t]?, self.job.seen(t, frame)?)))
            .collect()
    }

    /// Finds the camera of one more picture from the points that are known.
    fn add(&mut self, frame: usize) -> bool {
        if self.poses[frame].is_some() {
            return true;
        }
        let seen = self.sights(frame);
        if seen.len() < 10 {
            return false;
        }
        let known = (0..self.job.count).filter(|f| self.poses[*f].is_some());
        let mut near: Vec<usize> = known.collect();
        near.sort_by_key(|f| f.abs_diff(frame));
        let how = self.job.how(40, true);
        let best = near
            .iter()
            .take(3)
            .filter_map(|f| self.poses[*f])
            .map(|p| fit::stand(p, &seen, self.long, how))
            .min_by(|a, b| a.1.total_cmp(&b.1));
        let Some((pose, _)) = best else { return false };
        let good = seen.iter().filter(|(x, at)| {
            shown(pose.local(*x), self.long)
                .is_some_and(|q| q.distance(*at) * self.job.pixels < 4.0)
        });
        if good.count() * 2 < seen.len() {
            return false;
        }
        self.poses[frame] = Some(pose);
        true
    }

    /// All the other pictures, among the points that are known now.
    fn finish(mut self, turning: bool) -> Option<Solved> {
        let job = self.job;
        let known: Vec<(usize, Pose)> = (0..job.count)
            .filter_map(|f| Some((f, self.poses[f]?)))
            .collect();
        if known.is_empty() {
            return None;
        }
        // Between two known ones, in even steps.
        let beside = |f: usize| {
            let i = known.partition_point(|k| k.0 < f);
            let (Some(b), Some(a)) = (
                known.get(i).or(known.last()),
                i.checked_sub(1).map_or(known.first(), |i| known.get(i)),
            ) else {
                return Pose::START;
            };
            if a.0 == b.0 {
                return a.1;
            }
            let u = (f - a.0) as f64 / (b.0 - a.0) as f64;
            Pose {
                turn: a.1.turn.slerp(b.1.turn, u),
                eye: a.1.eye.lerp(b.1.eye, u),
            }
        };
        let me = &self;
        let made = par::map(job.count, |f| {
            let start = beside(f);
            let seen = me.sights(f);
            if seen.len() < 8 {
                return (start, None);
            }
            let how = How {
                turning,
                ..job.how(40, true)
            };
            let (pose, _) = fit::stand(start, &seen, me.long, how);
            let miss = seen.iter().map(|(x, at)| {
                shown(pose.local(*x), me.long).map_or(f64::MAX, |q| q.distance(*at) * job.pixels)
            });
            let miss = middle(miss.collect());
            if miss > 6.0 {
                return (start, None);
            }
            (pose, Some(miss))
        });
        let guessed: Vec<usize> = (0..job.count).filter(|f| made[*f].1.is_none()).collect();
        if guessed.len() * 3 > job.count {
            return None;
        }
        let miss = middle(made.iter().filter_map(|m| m.1).collect());
        let points = std::mem::take(&mut self.points);
        let points = points.into_iter().enumerate();
        Some(Solved {
            poses: made.into_iter().map(|m| m.0).collect(),
            guessed,
            long: self.long,
            points: points.filter_map(|(t, x)| Some((t, x?))).collect(),
            miss,
            turning,
        })
    }
}

/// A camera on a tripod: points have a direction only, and stand on a ball about it.
fn turning_only(job: &Job, keys: &[usize], guesses: &[f64], fixed: bool) -> Option<Solved> {
    let tried = par::map(guesses.len(), |i| {
        let long = guesses[i];
        let mut grown = Grown::new(job, long);
        grown.poses[keys[0]] = Some(Pose::START);
        let mut last = Pose::START;
        for pair in keys.windows(2) {
            let way = |p: DVec2| p.extend(-long).normalize();
            let both = job.both(pair[0], pair[1]);
            let ways: Vec<_> = both.iter().map(|(_, a, b)| (way(*a), way(*b))).collect();
            last.turn = (pair::turned(&ways).0 * last.turn).normalize();
            grown.poses[pair[1]] = Some(last);
        }
        let known: Vec<(usize, Pose)> = keys
            .iter()
            .filter_map(|f| Some((*f, grown.poses[*f]?)))
            .collect();
        for t in 0..job.trails.len() {
            let seen = |(f, p): &(usize, Pose)| Some(p.ray(job.seen(t, *f)?, long));
            let rays: Vec<DVec3> = known.iter().filter_map(seen).collect();
            if rays.len() > 1 {
                grown.points[t] = Some(rays.iter().sum::<DVec3>().normalize());
            }
        }
        let how = How {
            turning: true,
            ..job.how(30, fixed)
        };
        let cost = grown.improve(&how)?;
        Some((cost, grown))
    });
    let best = tried
        .into_iter()
        .flatten()
        .min_by(|a, b| a.0.total_cmp(&b.0))?;
    best.1.finish(true)
}
