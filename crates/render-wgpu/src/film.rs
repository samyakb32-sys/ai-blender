//! Colours that come from the wavelengths of light: films as thin as light is long (soap, oil,
//! beetles) and glass that bends blue more than red.

use glam::Vec3;

/// Wavelengths in nanometres, and how much each gives to linear red, green and blue: every
/// column adds up to 1. From sums of Gaussians for the eye's colour matching functions (Wyman,
/// Sloan and Shirley 2013). The same numbers stand in shader.wgsl.
const WAVES: [[f32; 4]; 16] = [
    [400.0, 0.0009, -0.0013, 0.0134],
    [420.0, 0.0191, -0.0196, 0.1449],
    [440.0, 0.0417, -0.0472, 0.3837],
    [460.0, -0.0013, -0.0193, 0.3674],
    [480.0, -0.0452, 0.0389, 0.1728],
    [500.0, -0.0982, 0.1230, 0.0455],
    [520.0, -0.1404, 0.2487, -0.0105],
    [540.0, -0.0872, 0.2989, -0.0327],
    [560.0, 0.0666, 0.2512, -0.0342],
    [580.0, 0.2553, 0.1466, -0.0262],
    [600.0, 0.3804, 0.0328, -0.0146],
    [620.0, 0.3407, -0.0248, -0.0060],
    [640.0, 0.1870, -0.0219, -0.0022],
    [660.0, 0.0648, -0.0064, -0.0009],
    [680.0, 0.0141, -0.0001, -0.0004],
    [700.0, 0.0018, 0.0005, -0.0001],
];

/// A film on something.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Film {
    /// Of the surface, 0..1.
    pub share: f32,
    /// Thickness on top and below, in nanometres.
    pub nm: [f32; 2],
    pub ior: f32,
}

/// Thickness at a place that faces `n`: more below, with swirls. `film_depth` in shader.wgsl.
fn depth(nm: [f32; 2], n: Vec3) -> f32 {
    let a = (n.x * 4.0 + 2.0 * (n.y * 5.0 + n.z * 3.0).sin()).sin();
    let b = (n.z * 6.0 + 2.0 * (n.x * 4.0 - n.y * 3.0).sin()).sin();
    let t = 0.5 - 0.42 * n.y + 0.08 * a + 0.06 * b;
    nm[0] + (nm[1] - nm[0]) * t.clamp(0.0, 1.0)
}

/// Share of red, green and blue mirrored by a film `nm` thick on something that mirrors `f0`
/// face on, for light at `cos` to its normal in the air: all the ways to and fro in the film
/// added up, for each wavelength. `film_light` in shader.wgsl.
fn light(nm: f32, ior: f32, f0: Vec3, cos: f32) -> Vec3 {
    let c = cos.clamp(1e-3, 1.0);
    let s2 = 1.0 - c * c;
    let ct = (1.0 - s2 / (ior * ior)).max(0.0).sqrt();
    // Of the air's side, for both ways light swings.
    let a = [
        (c - ior * ct) / (c + ior * ct),
        (ior * c - ct) / (ior * c + ct),
    ];
    let root = f0.clamp(Vec3::ZERO, Vec3::splat(0.98)).powf(0.5);
    let below = (Vec3::ONE + root) / (Vec3::ONE - root);
    let cb = (Vec3::ONE - s2 / (below * below)).max(Vec3::ZERO).powf(0.5);
    let b = [
        (ior * ct - below * cb) / (ior * ct + below * cb),
        (below * ct - ior * cb) / (below * ct + ior * cb),
    ];
    let mut sum = Vec3::ZERO;
    for w in &WAVES {
        let turn = (4.0 * std::f32::consts::PI * ior * nm * ct / w[0]).cos();
        for (a, b) in a.iter().zip(&b) {
            let both = *b * (2.0 * a * turn);
            let r = (a * a + *b * *b + both) / (Vec3::ONE + *b * *b * (a * a) + both);
            sum += r * Vec3::new(w[1], w[2], w[3]) * 0.5;
        }
    }
    sum.clamp(Vec3::ZERO, Vec3::ONE)
}

/// What a surface that mirrors `seen` at an angle has to mirror face on, for all that adds the
/// brighter edges of its own accord (Schlick): the film has them already.
pub fn facing(seen: Vec3, cos: f32) -> Vec3 {
    let edge = (1.0 - cos).clamp(0.0, 0.97).powi(5);
    ((seen - edge) / (1.0 - edge)).max(Vec3::ZERO)
}

impl Film {
    /// What is mirrored where the surface has it. `n` faces out of the thing.
    pub fn seen(&self, n: Vec3, f0: Vec3, cos: f32) -> Vec3 {
        light(depth(self.nm, n), self.ior, f0, cos)
    }
}

/// Colour of one of the ways light goes through glass that spreads it, and how the glass bends
/// it: `x` in 0..1 goes from red to violet. All of them together are white.
pub fn hue(x: f32) -> (Vec3, f32) {
    let last = (WAVES.len() - 1) as f32;
    let at = (1.0 - x.clamp(0.0, 1.0)) * last;
    let i = (at as usize).min(WAVES.len() - 2);
    let k = at - i as f32;
    let wave = WAVES[i][0] + (WAVES[i + 1][0] - WAVES[i][0]) * k;
    let of = |w: &[f32; 4]| Vec3::new(w[1], w[2], w[3]).max(Vec3::ZERO);
    let mean = |a: Vec3, b: Vec3| (a + b) * 0.5;
    let all: Vec3 = WAVES.windows(2).map(|w| mean(of(&w[0]), of(&w[1]))).sum();
    let c = of(&WAVES[i]).lerp(of(&WAVES[i + 1]), k) * last / all;
    (c, wave)
}

/// Refractive index for a wavelength (Cauchy), of glass that has `ior` for yellow light.
pub fn bends(ior: f32, dispersion: f32, wave: f32) -> f32 {
    // One over wavelengths squared, in micrometres: of yellow, and blue less red, by which
    // dispersion is told.
    let own = 1e6 / (wave * wave) - 2.896;
    (ior + (ior - 1.0) * dispersion / 20.0 / 1.910 * own).max(1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shader_has_the_same_table() {
        let shader = include_str!("shader.wgsl");
        for w in &WAVES {
            let line = format!(
                "vec4<f32>({:.1}, {:.4}, {:.4}, {:.4})",
                w[0], w[1], w[2], w[3]
            );
            assert!(shader.contains(&line), "{line}");
        }
        for k in 1..4 {
            let sum: f32 = WAVES.iter().map(|w| w[k]).sum();
            assert!((sum - 1.0).abs() < 2e-3, "{k}: {sum}");
        }
    }

    #[test]
    fn soap_is_black_when_thin_and_coloured_when_thicker() {
        let none = light(1.0, 1.33, Vec3::ZERO, 1.0);
        assert!(none.max_element() < 2e-3, "{none}");
        // 100 nm: the first bright band, nearly white; 4 times what one side mirrors.
        let bright = light(105.0, 1.33, Vec3::ZERO, 1.0);
        assert!((bright.y - 0.078).abs() < 0.01, "{bright}");
        // Thick enough to take away green (532 nm there and back): magenta.
        let magenta = light(200.0, 1.33, Vec3::ZERO, 1.0);
        assert!(magenta.y < 0.3 * magenta.x.min(magenta.z), "{magenta}");
        // Seen from the side the same film is thinner for light.
        let side = light(200.0, 1.33, Vec3::ZERO, 0.5);
        assert!(side.y / side.x > 2.0 * magenta.y / magenta.x, "{side}");
    }

    #[test]
    fn a_film_like_what_is_below_changes_nothing() {
        // As if there were none: glass of the same kind below.
        let f0 = (0.5f32 / 2.5).powi(2);
        for cos in [1.0, 0.6, 0.2] {
            let f = light(400.0, 1.5, Vec3::splat(f0), cos);
            let glass = crate::shine::fresnel(cos, 1.0 / 1.5);
            assert!((f - glass).abs().max_element() < 2e-3, "{cos}: {f} {glass}");
        }
    }

    #[test]
    fn hues_add_up_to_white() {
        let n = 1500;
        let sum: Vec3 = (0..n).map(|i| hue((i as f32 + 0.5) / n as f32).0).sum();
        assert!((sum / n as f32 - 1.0).abs().max_element() < 1e-3, "{sum}");
        let (red, blue) = (hue(0.2), hue(0.8));
        assert!(red.0.x > 3.0 * red.0.z && blue.0.z > 3.0 * blue.0.x);
        assert!(bends(1.5, 0.4, blue.1) > 1.5 && bends(1.5, 0.4, red.1) < 1.5);
        assert_eq!(bends(1.5, 0.0, 400.0), 1.5);
    }
}
