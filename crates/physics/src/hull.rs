//! A convex hull that lies flat on faces with many corners.
//!
//! The library's own hull offers the first four corners of a face for contact. They sit side
//! by side on a disc, a hex nut or a letter, which then tips over them and sinks in. This one
//! offers four that are as far apart as they get.

use rapier3d_f64::math::{Pose, Real, Vector};
use rapier3d_f64::parry::bounding_volume::{Aabb, BoundingSphere};
use rapier3d_f64::parry::mass_properties::MassProperties;
use rapier3d_f64::parry::query::{PointProjection, PointQuery, Ray, RayCast, RayIntersection};
use rapier3d_f64::parry::shape::{
    ConvexPolyhedron, FeatureId, PackedFeatureId, PolygonalFeature, PolygonalFeatureMap, Shape,
    ShapeType, SubShapeId, SupportMap, TypedShape,
};

#[derive(Clone)]
pub struct Hull {
    inner: ConvexPolyhedron,
    /// For each face the places of its four widest corners in its list, if it has more.
    wide: Vec<Option<[usize; 4]>>,
}

impl Hull {
    pub fn new(points: &[Vector]) -> Option<Hull> {
        Some(Self::of(ConvexPolyhedron::from_convex_hull(points)?))
    }

    fn of(inner: ConvexPolyhedron) -> Hull {
        let wide = (0..inner.faces().len()).map(|f| {
            let corners = Self::corners(&inner, f);
            (corners.len() > 4).then(|| {
                let at = |i: usize| inner.points()[corners[i] as usize];
                let middle =
                    (0..corners.len()).fold(Vector::ZERO, |s, i| s + at(i)) / corners.len() as Real;
                let first = farthest(corners.len(), |i| (at(i) - middle).length_squared());
                Self::spread(&inner, f, first)
            })
        });
        Hull {
            wide: wide.collect(),
            inner,
        }
    }

    fn corners(inner: &ConvexPolyhedron, face: usize) -> &[u32] {
        let f = &inner.faces()[face];
        let start = f.first_vertex_or_edge as usize;
        &inner.vertices_adj_to_face()[start..start + f.num_vertices_or_edges as usize]
    }

    /// Four corners of a face as far apart as can be, one of them given, in their order.
    fn spread(inner: &ConvexPolyhedron, face: usize, first: usize) -> [usize; 4] {
        let corners = Self::corners(inner, face);
        let normal = inner.faces()[face].normal;
        let at = |i: usize| inner.points()[corners[i] as usize];
        let n = corners.len();
        let third = farthest(n, |i| (at(i) - at(first)).length_squared());
        let across = normal.cross(at(third) - at(first));
        let side = |i: usize| (at(i) - at(first)).dot(across);
        let mut four = [first, third, farthest(n, side), farthest(n, |i| -side(i))];
        four.sort_unstable();
        four
    }

    fn feature(&self, dir: Vector, hint: Option<Vector>, out: &mut PolygonalFeature) {
        self.inner.local_support_feature(dir, out);
        let face = out.fid.unpack();
        let FeatureId::Face(face) = face else { return };
        let face = face as usize;
        let Some(wide) = self.wide.get(face).copied().flatten() else {
            return;
        };
        let corners = Self::corners(&self.inner, face);
        let at = |i: usize| self.inner.points()[corners[i] as usize];
        let normal = self.inner.faces()[face].normal;
        let four = if normal.dot(dir) < dir.length() * (1.0 - 1e-6) {
            // Tilted: the corner that reaches farthest must be among them.
            Self::spread(
                &self.inner,
                face,
                farthest(corners.len(), |i| at(i).dot(dir)),
            )
        } else if let Some(hint) = hint.filter(|h| {
            // Touching near the rim, outside the four: they must reach that way.
            (0..4).any(|k| {
                let (a, b) = (at(wide[k]), at(wide[(k + 1) % 4]));
                (b - a).cross(*h - a).dot(normal) < 0.0
            })
        }) {
            let near = farthest(corners.len(), |i| -(at(i) - hint).length_squared());
            Self::spread(&self.inner, face, near)
        } else {
            wide
        };
        let start = self.inner.faces()[face].first_vertex_or_edge as usize;
        for (k, i) in four.into_iter().enumerate() {
            out.vertices[k] = at(i);
            out.vids[k] = PackedFeatureId::vertex(corners[i]);
            out.eids[k] = PackedFeatureId::edge(self.inner.edges_adj_to_face()[start + i]);
        }
        out.num_vertices = 4;
    }
}

fn farthest(n: usize, far: impl Fn(usize) -> Real) -> usize {
    (0..n)
        .max_by(|a, b| far(*a).total_cmp(&far(*b)))
        .unwrap_or(0)
}

impl SupportMap for Hull {
    fn local_support_point(&self, dir: Vector) -> Vector {
        self.inner.local_support_point(dir)
    }
}

impl PolygonalFeatureMap for Hull {
    fn local_support_feature(&self, dir: Vector, out: &mut PolygonalFeature) {
        self.feature(dir, None, out);
    }

    fn local_support_feature_toward(&self, dir: Vector, hint: Vector, out: &mut PolygonalFeature) {
        self.feature(dir, Some(hint), out);
    }

    fn is_convex_polyhedron(&self) -> bool {
        true
    }
}

impl RayCast for Hull {
    fn cast_local_ray_and_get_normal(
        &self,
        ray: &Ray,
        max: Real,
        solid: bool,
    ) -> Option<RayIntersection> {
        self.inner.cast_local_ray_and_get_normal(ray, max, solid)
    }
}

impl PointQuery for Hull {
    fn project_local_point(&self, pt: Vector, solid: bool) -> PointProjection {
        self.inner.project_local_point(pt, solid)
    }

    fn project_local_point_and_get_feature(&self, pt: Vector) -> (PointProjection, FeatureId) {
        self.inner.project_local_point_and_get_feature(pt)
    }
}

impl Shape for Hull {
    fn clone_dyn(&self) -> Box<dyn Shape> {
        Box::new(self.clone())
    }
    fn scale_dyn(&self, scale: Vector, _: u32) -> Option<Box<dyn Shape>> {
        Some(Box::new(Self::of(self.inner.clone().scaled(scale)?)))
    }
    fn compute_local_aabb(&self) -> Aabb {
        self.inner.compute_local_aabb()
    }
    fn compute_local_bounding_sphere(&self) -> BoundingSphere {
        self.inner.compute_local_bounding_sphere()
    }
    fn compute_aabb(&self, position: &Pose) -> Aabb {
        self.inner.compute_aabb(position)
    }
    fn mass_properties(&self, density: Real) -> MassProperties {
        Shape::mass_properties(&self.inner, density)
    }
    fn is_convex(&self) -> bool {
        true
    }
    fn shape_type(&self) -> ShapeType {
        ShapeType::ConvexPolyhedron
    }
    fn as_typed_shape(&self) -> TypedShape<'_> {
        TypedShape::ConvexPolyhedron(&self.inner)
    }
    fn ccd_thickness(&self) -> Real {
        self.inner.ccd_thickness()
    }
    fn ccd_angular_thickness(&self) -> Real {
        self.inner.ccd_angular_thickness()
    }
    fn as_support_map(&self) -> Option<&dyn SupportMap> {
        Some(self)
    }
    fn as_polygonal_feature_map(&self) -> Option<(&dyn PolygonalFeatureMap, Real)> {
        Some((self, 0.0))
    }
    fn feature_normal_at_point(
        &self,
        part: SubShapeId,
        feature: FeatureId,
        point: Vector,
    ) -> Option<Vector> {
        self.inner.feature_normal_at_point(part, feature, point)
    }
}
