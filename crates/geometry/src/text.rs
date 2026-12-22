//! Letters as outlines, from a TrueType or OpenType font.

use crate::extrude::{crossing, regions, tidy, Region};
use glam::DVec2;
use ttf_parser::{Face, OutlineBuilder};

/// The built-in font: DejaVu Sans Bold (see `fonts/LICENSE-DejaVu.txt`).
pub const FONT: &[u8] = include_bytes!("../fonts/DejaVuSans-Bold.ttf");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    Left,
    Center,
    Right,
}

#[derive(Debug, Clone, PartialEq)]
pub enum TextError {
    BadFont(String),
    /// Characters the font has no shape for.
    Missing(String),
    /// Nothing but spaces.
    Blank,
}

struct Outline {
    lines: Vec<Vec<DVec2>>,
    steps: u32,
}

impl Outline {
    fn curve(&mut self, f: impl Fn(DVec2, f64) -> DVec2) {
        let steps = self.steps;
        let Some(line) = self.lines.last_mut() else {
            return;
        };
        let Some(&from) = line.last() else { return };
        for i in 1..=steps {
            line.push(f(from, i as f64 / steps as f64));
        }
    }
}

fn at(x: f32, y: f32) -> DVec2 {
    DVec2::new(x as f64, y as f64)
}

impl OutlineBuilder for Outline {
    fn move_to(&mut self, x: f32, y: f32) {
        self.lines.push(vec![at(x, y)]);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        if let Some(l) = self.lines.last_mut() {
            l.push(at(x, y));
        }
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let (b, c) = (at(x1, y1), at(x, y));
        self.curve(|a, t| a.lerp(b, t).lerp(b.lerp(c, t), t));
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let (b, c, d) = (at(x1, y1), at(x2, y2), at(x, y));
        self.curve(|a, t| {
            let m = b.lerp(c, t);
            let (l, r) = (a.lerp(b, t).lerp(m, t), m.lerp(c.lerp(d, t), t));
            l.lerp(r, t)
        });
    }
    fn close(&mut self) {}
}

/// Outlines of `text` with capitals `size` high, centred on the origin. `line` is the
/// distance between lines, in font line heights; `steps` the straight pieces per curve.
pub fn text(
    text: &str,
    font: &[u8],
    size: f64,
    align: Align,
    line: f64,
    steps: u32,
) -> Result<Vec<Region>, TextError> {
    let face = Face::parse(font, 0).map_err(|e| TextError::BadFont(e.to_string()))?;
    // Fonts often leave their capital height out: measure one.
    let capital = face
        .glyph_index('H')
        .and_then(|g| face.glyph_bounding_box(g))
        .map(|b| b.y_max)
        .or(face.capital_height())
        .filter(|h| *h > 0)
        .map_or(face.units_per_em() as f64 * 0.7, f64::from);
    let height = (face.ascender() as f64 - face.descender() as f64).max(capital) * line;
    let mut missing = String::new();
    let mut rows = Vec::new();
    for row in text.lines() {
        let (mut glyphs, mut x) = (Vec::new(), 0.0);
        let mut last = None;
        for c in row.chars() {
            let c = if c == '\t' { ' ' } else { c };
            let Some(g) = face.glyph_index(c) else {
                if !missing.contains(c) {
                    missing.push(c);
                }
                continue;
            };
            let kern = last.and_then(|l| {
                let mut tables = face.tables().kern?.subtables.into_iter();
                tables.find_map(|t| {
                    (t.horizontal && !t.variable)
                        .then(|| t.glyphs_kerning(l, g))
                        .flatten()
                })
            });
            x += kern.map_or(0.0, f64::from);
            glyphs.push((g, x));
            x += face.glyph_hor_advance(g).map_or(0.0, f64::from);
            last = Some(g);
        }
        rows.push((glyphs, x));
    }
    if !missing.is_empty() {
        return Err(TextError::Missing(missing));
    }
    let wide = rows.iter().map(|r| r.1).fold(0.0, f64::max);
    let mut out: Vec<Region> = Vec::new();
    for (i, (glyphs, w)) in rows.iter().enumerate() {
        let left = match align {
            Align::Left => 0.0,
            Align::Center => (wide - w) / 2.0,
            Align::Right => wide - w,
        };
        for (g, x) in glyphs {
            let mut o = Outline {
                lines: Vec::new(),
                steps,
            };
            face.outline_glyph(*g, &mut o);
            let shift = DVec2::new(left + x, -(i as f64) * height);
            let place = |l: Vec<DVec2>| -> Vec<DVec2> {
                tidy(
                    l.into_iter()
                        .map(|p| (p + shift) * size / capital)
                        .collect(),
                )
            };
            let lines: Vec<_> = o
                .lines
                .into_iter()
                .map(place)
                .filter(|l| l.len() > 2)
                .collect();
            let refs: Vec<&[DVec2]> = lines.iter().map(|l| &l[..]).collect();
            if crossing(&refs).is_none() {
                out.extend(regions(lines));
            } else {
                // Parts drawn over each other: a solid each.
                out.extend(lines.into_iter().flat_map(|l| {
                    let ok = crossing(&[&l]).is_none();
                    ok.then(|| Region {
                        outer: l,
                        holes: Vec::new(),
                    })
                }));
            }
        }
    }
    let (mut lo, mut hi) = (DVec2::INFINITY, DVec2::NEG_INFINITY);
    for p in out.iter().flat_map(|r| &r.outer) {
        (lo, hi) = (lo.min(*p), hi.max(*p));
    }
    if out.is_empty() {
        return Err(TextError::Blank);
    }
    let mid = (lo + hi) / 2.0;
    for r in &mut out {
        for p in r.outer.iter_mut().chain(r.holes.iter_mut().flatten()) {
            *p -= mid;
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extrude::{extrude, Rounding};

    #[test]
    fn every_printable_letter_is_a_closed_solid() {
        for c in ('!'..='~').chain("ÄÖÜéñçßØ€ЖЯΩ".chars()) {
            let r = text(&c.to_string(), FONT, 1.0, Align::Left, 1.0, 6).unwrap();
            let m = extrude(&r, 0.2, None).unwrap();
            assert!(m.topology().closed_manifold, "{c}");
            let area: f64 = r
                .iter()
                .map(|r| {
                    let a = |l: &Vec<DVec2>| crate::extrude::area2(l).abs() / 2.0;
                    a(&r.outer) - r.holes.iter().map(a).sum::<f64>()
                })
                .sum();
            assert!((m.volume() - area * 0.2).abs() < 1e-9, "{c}");
            let round = Rounding {
                width: 0.012,
                segments: 2,
            };
            let soft = extrude(&r, 0.2, Some(round)).unwrap_or_else(|w| panic!("{c}: {w}"));
            assert!(soft.topology().closed_manifold, "{c}");
            assert!(soft.volume() < m.volume(), "{c}");
        }
    }

    #[test]
    fn size_is_the_height_of_a_capital() {
        let m = extrude(
            &text("H", FONT, 0.3, Align::Left, 1.0, 4).unwrap(),
            0.1,
            None,
        )
        .unwrap();
        let b = m.local_bounds();
        assert!((b.max.y - 0.15).abs() < 1e-3 && (b.min.y + 0.15).abs() < 1e-3);
        assert_eq!(
            text("a\u{4e2d}", FONT, 1.0, Align::Left, 1.0, 4),
            Err(TextError::Missing("\u{4e2d}".into()))
        );
        assert_eq!(
            text(" ", FONT, 1.0, Align::Left, 1.0, 4),
            Err(TextError::Blank)
        );
    }
}
