//! Polygon triangulation for planar faces.

use glam::DVec3;

/// Triangulate a planar polygon (counter-clockwise around `normal`) into local corner
/// indices. Convex polygons are fanned from corner 0, so the result is identical to the
/// earlier fan triangulation; concave ones are ear-clipped. Degenerate input never
/// panics: whatever cannot be clipped is fanned.
pub fn triangulate_polygon(pts: &[DVec3], normal: DVec3) -> Vec<[u32; 3]> {
    let n = pts.len();
    if n < 3 {
        return Vec::new();
    }
    let turn = |a: DVec3, b: DVec3, c: DVec3| (b - a).cross(c - b).dot(normal);
    let scale = pts
        .iter()
        .map(|p| (*p - pts[0]).length_squared())
        .fold(0.0, f64::max);
    let eps = 1e-12 * scale.max(f64::MIN_POSITIVE);
    let convex = (0..n).all(|i| turn(pts[i], pts[(i + 1) % n], pts[(i + 2) % n]) >= -eps);
    if convex || normal == DVec3::ZERO {
        return fan(n);
    }
    let mut idx: Vec<u32> = (0..n as u32).collect();
    let mut out = Vec::with_capacity(n - 2);
    let mut guard = 0;
    while idx.len() > 3 && guard < n * n {
        guard += 1;
        let m = idx.len();
        let mut clipped = false;
        for i in 0..m {
            let (ia, ib, ic) = (idx[(i + m - 1) % m], idx[i], idx[(i + 1) % m]);
            let (a, b, c) = (pts[ia as usize], pts[ib as usize], pts[ic as usize]);
            if turn(a, b, c) <= eps {
                continue; // reflex or flat corner
            }
            let inside = idx.iter().any(|&j| {
                j != ia && j != ib && j != ic && in_triangle(pts[j as usize], a, b, c, normal, eps)
            });
            if !inside {
                out.push([ia, ib, ic]);
                idx.remove(i);
                clipped = true;
                break;
            }
        }
        if !clipped {
            break;
        }
    }
    // Remainder (a triangle, or a degenerate polygon we could not clip): fan it.
    for k in 1..idx.len().saturating_sub(1) {
        out.push([idx[0], idx[k], idx[k + 1]]);
    }
    out
}

fn fan(n: usize) -> Vec<[u32; 3]> {
    (1..n as u32 - 1).map(|k| [0, k, k + 1]).collect()
}

fn in_triangle(p: DVec3, a: DVec3, b: DVec3, c: DVec3, n: DVec3, eps: f64) -> bool {
    (b - a).cross(p - a).dot(n) >= -eps
        && (c - b).cross(p - b).dot(n) >= -eps
        && (a - c).cross(p - c).dot(n) >= -eps
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area(pts: &[DVec3], tris: &[[u32; 3]], n: DVec3) -> f64 {
        tris.iter()
            .map(|t| {
                let [a, b, c] = t.map(|i| pts[i as usize]);
                0.5 * (b - a).cross(c - a).dot(n)
            })
            .sum()
    }

    #[test]
    fn convex_polygons_are_fanned() {
        let sq = [DVec3::ZERO, DVec3::X, DVec3::new(1.0, 1.0, 0.0), DVec3::Y];
        assert_eq!(
            triangulate_polygon(&sq, DVec3::Z),
            vec![[0, 1, 2], [0, 2, 3]]
        );
    }

    #[test]
    fn l_shape_is_ear_clipped_with_exact_area() {
        let l: Vec<DVec3> = [[0., 0.], [2., 0.], [2., 1.], [1., 1.], [1., 2.], [0., 2.]]
            .iter()
            .map(|p| DVec3::new(p[0], p[1], 0.0))
            .collect();
        let t = triangulate_polygon(&l, DVec3::Z);
        assert_eq!(t.len(), 4);
        assert!((area(&l, &t, DVec3::Z) - 3.0).abs() < 1e-12);
        assert!(t.iter().all(|t| {
            let [a, b, c] = t.map(|i| l[i as usize]);
            (b - a).cross(c - a).dot(DVec3::Z) > 0.0
        }));
    }
}
