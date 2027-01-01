//! Lights and materials that change over time (`value.animate`).

use crate::eval::sample;
use crate::model::{Kind, Light, Material, Scene};
use glam::DVec3;
use std::collections::BTreeMap;
use std::sync::Arc;

/// Something that can change: how many numbers it takes and between which they lie.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Field {
    pub name: &'static str,
    pub width: [usize; 2],
    pub range: [f64; 2],
}

const fn field(name: &'static str, width: usize, low: f64, high: f64) -> Field {
    Field {
        name,
        width: [width, width],
        range: [low, high],
    }
}

const MOST: f64 = crate::ops::MAX_VALUE;
const COLOR: Field = field("color", 3, 0.0, MOST);
const LUMENS: Field = field("lumens", 1, 0.0, MOST);
const POSITION: Field = field("position", 3, -MOST, MOST);
const DIRECTION: Field = field("direction", 3, -MOST, MOST);
const RANGE: Field = field("range", 1, 1e-6, MOST);
const RADIUS: Field = field("radius", 1, 0.0, MOST);

const SUN: [Field; 5] = [
    field("lux", 1, 0.0, MOST),
    COLOR,
    DIRECTION,
    field("elevation_deg", 1, -18.0, 198.0),
    field("azimuth_deg", 1, -MOST, MOST),
];
const POINT: [Field; 5] = [LUMENS, COLOR, POSITION, RANGE, RADIUS];
const SPOT: [Field; 8] = [
    LUMENS,
    COLOR,
    POSITION,
    DIRECTION,
    RANGE,
    RADIUS,
    field("angle_deg", 1, 1e-3, 179.999),
    field("blend", 1, 0.0, 1.0),
];
const AREA: [Field; 6] = [
    LUMENS,
    COLOR,
    POSITION,
    DIRECTION,
    field("size", 2, 1e-4, MOST),
    field("roll_deg", 1, -MOST, MOST),
];
const MATERIAL: [Field; 18] = [
    Field {
        name: "base_color",
        width: [3, 4],
        range: [0.0, 1.0],
    },
    field("opacity", 1, 0.0, 1.0),
    field("metallic", 1, 0.0, 1.0),
    field("roughness", 1, 0.0, 1.0),
    field("emissive", 3, 0.0, MOST),
    field("transmission", 1, 0.0, 1.0),
    field("ior", 1, 1.0, 4.0),
    field("coat", 1, 0.0, 1.0),
    field("coat_roughness", 1, 0.0, 1.0),
    field("sheen", 3, 0.0, 1.0),
    field("sheen_roughness", 1, 0.0, 1.0),
    field("iridescence", 1, 0.0, 1.0),
    field("film_nm", 2, 0.0, 1000.0),
    field("film_ior", 1, 1.0, 3.0),
    field("dispersion", 1, 0.0, 5.0),
    field("texture_scale", 2, -MOST_TILES, MOST_TILES),
    field("texture_offset", 2, -MOST_TILES, MOST_TILES),
    field("texture_turn_deg", 1, -MOST, MOST),
];
/// Most times a picture repeats, and most widths of it that it is moved.
pub(crate) const MOST_TILES: f64 = 1e4;

fn three(v: &[f64]) -> [f64; 3] {
    [v[0], v[1], v[2]]
}

/// Direction in which the light of a sun travels, from where it stands.
pub(crate) fn from_sky(elevation_deg: f64, azimuth_deg: f64) -> [f64; 3] {
    let (y, flat) = elevation_deg.to_radians().sin_cos();
    let (x, z) = azimuth_deg.to_radians().sin_cos();
    [-x * flat, -y, -z * flat]
}

impl Light {
    /// What can change of a light of this kind.
    pub fn fields(&self) -> &'static [Field] {
        match self {
            Light::Directional { .. } => &SUN,
            Light::Point { .. } => &POINT,
            Light::Spot { .. } => &SPOT,
            Light::Area { .. } => &AREA,
        }
    }

    /// Lumens, or lux.
    pub fn brightness(&self) -> f64 {
        match self {
            Light::Directional { lux, .. } => *lux,
            Light::Point { lumens, .. }
            | Light::Spot { lumens, .. }
            | Light::Area { lumens, .. } => *lumens,
        }
    }

    pub fn color(&self) -> [f64; 3] {
        let (Light::Directional { color: c, .. }
        | Light::Point { color: c, .. }
        | Light::Spot { color: c, .. }
        | Light::Area { color: c, .. }) = self;
        *c
    }

    /// Where it is, unless it is as far away as the sun.
    pub fn position(&self) -> Option<[f64; 3]> {
        match self {
            Light::Directional { .. } => None,
            Light::Point { position, .. }
            | Light::Spot { position, .. }
            | Light::Area { position, .. } => Some(*position),
        }
    }

    fn set(&mut self, name: &str, v: &[f64]) {
        let (Light::Directional { color: c, .. }
        | Light::Point { color: c, .. }
        | Light::Spot { color: c, .. }
        | Light::Area { color: c, .. }) = self;
        if name == "color" {
            *c = three(v);
            return;
        }
        match (name, self) {
            ("lux", Light::Directional { lux, .. }) => *lux = v[0],
            (
                "lumens",
                Light::Point { lumens, .. }
                | Light::Spot { lumens, .. }
                | Light::Area { lumens, .. },
            ) => *lumens = v[0],
            (
                "position",
                Light::Point { position, .. }
                | Light::Spot { position, .. }
                | Light::Area { position, .. },
            ) => *position = three(v),
            (
                "direction",
                Light::Directional { direction, .. }
                | Light::Spot { direction, .. }
                | Light::Area { direction, .. },
            ) => {
                // Straight through the light itself it has none; the last one stays.
                if let Some(d) = DVec3::from_slice(v).try_normalize() {
                    *direction = d.to_array();
                }
            }
            ("range", Light::Point { range, .. } | Light::Spot { range, .. }) => {
                *range = Some(v[0]);
            }
            ("radius", Light::Point { radius, .. } | Light::Spot { radius, .. }) => {
                *radius = Some(v[0]);
            }
            ("angle_deg", Light::Spot { angle_deg, .. }) => *angle_deg = v[0],
            ("blend", Light::Spot { blend, .. }) => *blend = v[0],
            ("size", Light::Area { size, .. }) => *size = [v[0], v[1]],
            ("roll_deg", Light::Area { roll_deg, .. }) => *roll_deg = v[0],
            _ => {}
        }
    }
}

impl Material {
    /// What can change of a material.
    pub fn fields() -> &'static [Field] {
        &MATERIAL
    }

    fn set(&mut self, name: &str, v: &[f64]) {
        match name {
            "base_color" => self.base_color[..v.len()].copy_from_slice(v),
            "opacity" => self.base_color[3] = v[0],
            "metallic" => self.metallic = v[0],
            "roughness" => self.roughness = v[0],
            "emissive" => self.emissive = three(v),
            "transmission" => self.transmission = v[0],
            "ior" => self.ior = v[0],
            "coat" => self.finish.coat = v[0],
            "coat_roughness" => self.finish.coat_roughness = v[0],
            "sheen" => self.finish.sheen = three(v),
            "sheen_roughness" => self.finish.sheen_roughness = v[0],
            "iridescence" => self.finish.iridescence = v[0],
            "film_nm" => self.finish.film_nm = [v[0], v[1]],
            "film_ior" => self.finish.film_ior = v[0],
            "dispersion" => self.finish.dispersion = v[0],
            "texture_scale" => self.place.scale = [v[0], v[1]],
            "texture_offset" => self.place.offset = [v[0], v[1]],
            "texture_turn_deg" => self.place.turn_deg = v[0],
            _ => {}
        }
    }
}

impl Scene {
    /// What changes of one light or material, by field.
    pub fn changing<'a>(
        &'a self,
        id: &'a str,
    ) -> impl Iterator<Item = (&'a str, &'a crate::model::Track)> + 'a {
        self.values
            .range((id.to_owned(), String::new())..)
            .take_while(move |((own, _), _)| own == id)
            .map(|((_, name), t)| (name.as_str(), &**t))
    }

    /// IDs of the lights or materials that change.
    pub fn changers(&self, kind: Kind) -> Vec<&str> {
        let mut ids: Vec<&str> = self.values.keys().map(|k| k.0.as_str()).collect();
        ids.dedup();
        ids.retain(|id| match kind {
            Kind::Light => self.lights.contains_key(*id),
            _ => self.materials.contains_key(*id),
        });
        ids
    }

    /// A light as it is at a time.
    pub fn light_at(&self, id: &str, ticks: f64) -> Option<Light> {
        let mut light = Light::clone(self.lights.get(id)?);
        let mut now: BTreeMap<&str, Vec<f64>> = self
            .changing(id)
            .map(|(n, t)| (n, sample(t, ticks)))
            .collect();
        let (up, round) = (now.remove("elevation_deg"), now.remove("azimuth_deg"));
        if let (
            Light::Directional {
                direction,
                lux,
                color,
                moon,
                ..
            },
            true,
        ) = (&mut light, up.is_some() || round.is_some())
        {
            let was = -DVec3::from_array(*direction);
            let round = round.map_or_else(|| was.x.atan2(was.z).to_degrees(), |v| v[0]);
            let high = up
                .as_ref()
                .map_or_else(|| was.y.asin().to_degrees(), |v| v[0]);
            *direction = from_sky(high, round);
            if up.is_some() {
                // As high above the other horizon past the top.
                let high = high.min(180.0 - high);
                (*lux, *color) = match moon {
                    Some(m) => crate::sky::moon(high, m.lux),
                    None => crate::sky::sun(high),
                };
            }
        }
        for (name, v) in now {
            light.set(name, &v);
        }
        Some(light)
    }

    /// A material as it is at a time.
    pub fn material_at(&self, id: &str, ticks: f64) -> Option<Material> {
        let mut m = Material::clone(self.materials.get(id)?);
        for (name, t) in self.changing(id) {
            m.set(name, &sample(t, ticks));
        }
        Some(m)
    }

    /// The scene with each changing light at its brightest, by which pictures are exposed. A
    /// sun that goes up or down is as at `sun` if that is given.
    pub fn brightest(&self, sun: Option<f64>) -> Scene {
        let mut out = self.clone();
        for id in self.changers(Kind::Light) {
            let climbs = self.changing(id).any(|(n, _)| n == "elevation_deg");
            let light = if let (true, Some(t)) = (climbs, sun) {
                self.light_at(id, t)
            } else {
                let mut ticks: Vec<i64> = self
                    .changing(id)
                    .flat_map(|(_, t)| t.keys.iter().map(|k| k.0))
                    .collect();
                ticks.sort_unstable();
                ticks.dedup();
                // Enough of them to find the top of a long flicker.
                let step = ticks.len().div_ceil(400);
                let all = ticks.iter().step_by(step.max(1));
                let all = all.filter_map(|t| self.light_at(id, *t as f64));
                all.reduce(|a, b| {
                    if b.brightness() > a.brightness() {
                        b
                    } else {
                        a
                    }
                })
            };
            if let Some(light) = light {
                out.lights.insert(id.to_owned(), Arc::new(light));
            }
        }
        out
    }
}
