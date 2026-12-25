//! Areas in the plane: joined, cut from each other, and cleaned for [`extrude`](crate::extrude).

use crate::extrude::{area2, crossing, regions, tidy, Region};
use glam::DVec2;
use i_overlay::core::fill_rule::FillRule;
use i_overlay::core::overlay_rule::OverlayRule;
use i_overlay::float::simplify::SimplifyShape;
use i_overlay::float::single::SingleFloatOverlay;

/// Outlines that go round their area one way and round its holes the other, without crossings.
#[derive(Debug, Clone, Default)]
pub struct Area(Vec<Vec<[f64; 2]>>);

impl Area {
    /// What outlines that may cross enclose. `even`: where an odd number of them lie round it.
    pub fn new(lines: Vec<Vec<DVec2>>, even: bool) -> Area {
        let lines: Vec<Vec<[f64; 2]>> = lines
            .into_iter()
            .map(|l| l.into_iter().map(|p| p.to_array()).collect())
            .collect();
        let rule = if even {
            FillRule::EvenOdd
        } else {
            FillRule::NonZero
        };
        Area(
            lines
                .simplify_shape_as::<i64>(rule)
                .into_iter()
                .flatten()
                .collect(),
        )
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Square measure, without the holes.
    pub fn size(&self) -> f64 {
        let of = |l: &Vec<[f64; 2]>| {
            let l: Vec<DVec2> = l.iter().map(|p| DVec2::from_array(*p)).collect();
            area2(&l) / 2.0
        };
        self.0.iter().map(of).sum::<f64>().abs()
    }

    fn with(&self, b: &Area, rule: OverlayRule) -> Area {
        let out = self.0.overlay_as::<i64>(&b.0, rule, FillRule::NonZero);
        Area(out.into_iter().flatten().collect())
    }

    pub fn join(&self, b: &Area) -> Area {
        match (self.is_empty(), b.is_empty()) {
            (true, _) => b.clone(),
            (_, true) => self.clone(),
            _ => self.with(b, OverlayRule::Union),
        }
    }

    pub fn without(&self, b: &Area) -> Area {
        if self.is_empty() || b.is_empty() {
            return self.clone();
        }
        self.with(b, OverlayRule::Difference)
    }

    pub fn common(&self, b: &Area) -> Area {
        if self.is_empty() || b.is_empty() {
            return Area::default();
        }
        self.with(b, OverlayRule::Intersect)
    }

    /// Smallest box, or `None` for nothing.
    pub fn bounds(&self) -> Option<(DVec2, DVec2)> {
        let mut points = self.0.iter().flatten().map(|p| DVec2::from_array(*p));
        let first = points.next()?;
        Some(points.fold((first, first), |(lo, hi), p| (lo.min(p), hi.max(p))))
    }

    /// Its corners if it is an upright rectangle.
    pub fn rectangle(&self) -> Option<(DVec2, DVec2)> {
        let (lo, hi) = self.bounds()?;
        let full = (hi - lo).element_product();
        ((self.size() - full).abs() <= full * 1e-6).then_some((lo, hi))
    }

    /// Outlines to pull into solids, each point through `place`. Slivers narrower than about
    /// `fine` go, and so do outlines that touch others; the number of these comes along.
    pub fn regions(&self, fine: f64, place: impl Fn(DVec2) -> DVec2) -> (Vec<Region>, usize) {
        let mut lines: Vec<Vec<DVec2>> = Vec::new();
        for l in &self.0 {
            let l: Vec<DVec2> = l.iter().map(|p| DVec2::from_array(*p)).collect();
            let l = near(tidy(l), fine * 0.1);
            let round: f64 = (0..l.len())
                .map(|i| l[i].distance(l[(i + 1) % l.len()]))
                .sum();
            if l.len() >= 3 && area2(&l).abs() > round * fine {
                lines.push(l);
            }
        }
        let mut lost = 0;
        // Largest first, so that what has to go is small.
        lines.sort_by(|a, b| area2(b).abs().total_cmp(&area2(a).abs()));
        let refs: Vec<&[DVec2]> = lines.iter().map(|l| &l[..]).collect();
        if crossing(&refs).is_some() {
            let mut kept: Vec<Vec<DVec2>> = Vec::new();
            for l in lines {
                // Two that meet in a point are each drawn in by a hair.
                let tight = shrunk(&l, fine * 0.2);
                let fits = [l, tight].into_iter().find(|l| {
                    let near: Vec<&[DVec2]> = kept.iter().chain([l]).map(|l| &l[..]).collect();
                    crossing(&near).is_none()
                });
                match fits {
                    Some(l) => kept.push(l),
                    None => lost += 1,
                }
            }
            lines = kept;
        }
        let lines = lines
            .into_iter()
            .map(|l| l.into_iter().map(&place).collect())
            .collect();
        (regions(lines), lost)
    }
}

/// All of them as one.
fn all(areas: &[Area]) -> Area {
    let lines: Vec<Vec<[f64; 2]>> = areas.iter().flat_map(|a| a.0.iter().cloned()).collect();
    if areas.len() < 2 {
        return Area(lines);
    }
    let out = lines.simplify_shape_as::<i64>(FillRule::NonZero);
    Area(out.into_iter().flatten().collect())
}

/// What is to be seen of areas that lie on each other, the first at the bottom.
pub fn visible(areas: &[Area]) -> Vec<Area> {
    fn part(areas: &[Area], above: &Area, out: &mut Vec<Area>) {
        match areas {
            [] => {}
            [one] => out.push(one.without(above)),
            _ => {
                let (low, high) = areas.split_at(areas.len() / 2);
                part(low, &above.join(&all(high)), out);
                part(high, above, out);
            }
        }
    }
    let mut out = Vec::with_capacity(areas.len());
    part(areas, &Area::default(), &mut out);
    out
}

/// Without points closer than `by` to the one before.
fn near(line: Vec<DVec2>, by: f64) -> Vec<DVec2> {
    let mut out: Vec<DVec2> = Vec::with_capacity(line.len());
    for p in line {
        if out.last().is_none_or(|q| q.distance(p) > by) {
            out.push(p);
        }
    }
    while out.len() > 1 && out[0].distance(out[out.len() - 1]) <= by {
        out.pop();
    }
    out
}

/// The outline moved to its inside by `by`.
fn shrunk(line: &[DVec2], by: f64) -> Vec<DVec2> {
    let n = line.len();
    let side = area2(line).signum();
    (0..n)
        .map(|i| {
            let (a, p, b) = (line[(i + n - 1) % n], line[i], line[(i + 1) % n]);
            let (u, v) = ((p - a).normalize_or_zero(), (b - p).normalize_or_zero());
            let inward = (u.perp() + v.perp()).normalize_or_zero() * side;
            p + inward * by
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square(x: f64, y: f64, a: f64) -> Vec<DVec2> {
        [(x, y), (x + a, y), (x + a, y + a), (x, y + a)]
            .map(DVec2::from)
            .to_vec()
    }

    #[test]
    fn areas_are_cut_and_joined() {
        let a = Area::new(vec![square(0.0, 0.0, 2.0)], false);
        let b = Area::new(vec![square(1.0, 1.0, 2.0)], false);
        for (area, size) in [
            (a.join(&b), 7.0),
            (a.without(&b), 3.0),
            (a.common(&b), 1.0),
            (b.without(&b), 0.0),
        ] {
            assert!((area.size() - size).abs() < 1e-6, "{area:?}");
        }
        let c = Area::new(vec![square(0.5, 0.5, 1.0)], false);
        let seen: Vec<f64> = visible(&[a.clone(), b.clone(), c])
            .iter()
            .map(Area::size)
            .collect();
        for (s, want) in seen.iter().zip([4.0 - 1.0 - 1.0 + 0.25, 4.0 - 0.25, 1.0]) {
            assert!((s - want).abs() < 1e-6, "{seen:?}");
        }
        // A star drawn in one line has a hole with one rule and none with the other.
        let star: Vec<DVec2> = (0..5)
            .map(|i| DVec2::from_angle(f64::from(i * 2) * std::f64::consts::TAU / 5.0))
            .collect();
        let (full, hollow) = (
            Area::new(vec![star.clone()], false),
            Area::new(vec![star], true),
        );
        assert!(full.size() > hollow.size() * 1.2);
        for a in [full, hollow] {
            let (r, lost) = a.regions(1e-4, |p| p);
            assert_eq!(lost, 0);
            let solid = crate::extrude::extrude(&r, 0.5, None).unwrap();
            assert!(solid.topology().closed_manifold);
            assert!((solid.volume() - a.size() * 0.5).abs() < 0.01);
        }
    }
}
