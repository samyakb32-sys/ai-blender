//! Letters as outlines, from a TrueType or OpenType font.

use crate::extrude::{area2, crossing, regions, tidy, Region};
use glam::DVec2;
use i_overlay::core::fill_rule::FillRule;
use i_overlay::float::simplify::SimplifyShape;
use rustybuzz::{Direction, UnicodeBuffer};
use ttf_parser::{Face, GlyphId, OutlineBuilder};
use unicode_bidi::BidiInfo;

/// The built-in font: DejaVu Sans Bold (see `fonts/LICENSE-DejaVu.txt`).
pub const FONT: &[u8] = include_bytes!("../fonts/DejaVuSans-Bold.ttf");

/// Fonts that step in for letters the chosen one does not have (see `fonts/LICENSE-Noto.txt`).
const MORE: [&[u8]; 10] = [
    FONT,
    include_bytes!("../fonts/NotoSansDevanagari-Bold.ttf"),
    include_bytes!("../fonts/NotoSansBengali-Bold.ttf"),
    include_bytes!("../fonts/NotoSansGurmukhi-Bold.ttf"),
    include_bytes!("../fonts/NotoSansGujarati-Bold.ttf"),
    include_bytes!("../fonts/NotoSansOriya-Bold.ttf"),
    include_bytes!("../fonts/NotoSansTamil-Bold.ttf"),
    include_bytes!("../fonts/NotoSansTelugu-Bold.ttf"),
    include_bytes!("../fonts/NotoSansKannada-Bold.ttf"),
    include_bytes!("../fonts/NotoSansMalayalam-Bold.ttf"),
];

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
    fn curve(&mut self, steps: u32, f: impl Fn(DVec2, f64) -> DVec2) {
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
        self.curve(self.steps, |a, t| a.lerp(b, t).lerp(b.lerp(c, t), t));
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let (b, c, d) = (at(x1, y1), at(x2, y2), at(x, y));
        // One of these goes as far round as two of the others.
        self.curve(self.steps * 2, |a, t| {
            let m = b.lerp(c, t);
            let (l, r) = (a.lerp(b, t).lerp(m, t), m.lerp(c.lerp(d, t), t));
            l.lerp(r, t)
        });
    }
    fn close(&mut self) {}
}

/// Parts drawn over each other as one, with only the outlines round all of them.
fn merged(lines: Vec<Vec<DVec2>>, size: f64) -> Vec<Vec<DVec2>> {
    let plain = |l: &Vec<DVec2>| l.iter().map(|p| [p.x, p.y]).collect::<Vec<_>>();
    let lines: Vec<Vec<[f64; 2]>> = lines.iter().map(plain).collect();
    let whole = lines.simplify_shape_as::<i64>(FillRule::NonZero);
    let mut out: Vec<Vec<DVec2>> = Vec::new();
    for l in whole.into_iter().flatten() {
        let l = tidy(l.into_iter().map(DVec2::from).collect());
        // Slivers where edges almost meet.
        if l.len() < 3 || area2(&l).abs() < size * size * 1e-6 {
            continue;
        }
        let near: Vec<&[DVec2]> = out.iter().chain([&l]).map(|l| &l[..]).collect();
        if crossing(&near).is_none() {
            out.push(l);
        }
    }
    out
}

struct Glyph {
    font: usize,
    id: u16,
    /// In units of the chosen font.
    at: DVec2,
    /// From a script whose letters may touch: made into one piece with its neighbours.
    joined: bool,
}

struct Fonts<'a> {
    data: Vec<&'a [u8]>,
    /// Opened when first needed.
    faces: Vec<Option<Option<rustybuzz::Face<'a>>>>,
}

/// Marks and joiners that belong to the letter before them, whichever font that is from.
fn clings(c: char) -> bool {
    matches!(c, '\u{300}'..='\u{36f}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{fe00}'..='\u{fe0f}')
}

/// Letters that stand on their own, one after the other from left to right.
fn plain(c: char) -> bool {
    c < '\u{590}' && !clings(c)
        || ('\u{1e00}'..'\u{200b}').contains(&c)
        || c > '\u{200f}' && c < '\u{2c00}'
}

impl<'a> Fonts<'a> {
    fn new(own: &'a [u8]) -> Self {
        let mut data = vec![own];
        data.extend(MORE.iter().copied().filter(|m| m.as_ptr() != own.as_ptr()));
        let faces = data.iter().map(|_| None).collect();
        Self { data, faces }
    }

    fn face(&mut self, i: usize) -> Option<&rustybuzz::Face<'a>> {
        let data = self.data[i];
        let open = || rustybuzz::Face::from_slice(data, 0);
        self.faces[i].get_or_insert_with(open).as_ref()
    }

    fn has(&mut self, i: usize, c: char) -> bool {
        self.face(i).is_some_and(|f| f.glyph_index(c).is_some())
    }

    /// The font for a letter: the one of the letter before it if that was not the chosen one
    /// and has it (spaces and signs within a sentence), else the first that has it.
    fn pick(&mut self, c: char, before: Option<usize>) -> Option<usize> {
        if let Some(b) = before {
            if clings(c) || !c.is_alphanumeric() && self.has(b, c) {
                return Some(b);
            }
        }
        (0..self.data.len()).find(|i| self.has(*i, c))
    }

    /// One line of text from left to right, and how wide it is.
    fn row(&mut self, row: &str, missing: &mut String) -> (Vec<Glyph>, f64) {
        let (mut out, mut x) = (Vec::new(), 0.0);
        let em = self.face(0).map_or(1.0, |f| f.units_per_em() as f64);
        // Parts that read in one direction, in the order they are seen.
        let bidi = BidiInfo::new(row, None);
        let Some(all) = bidi.paragraphs.first() else {
            return (out, x);
        };
        let (levels, runs) = bidi.visual_runs(all, all.range.clone());
        for run in runs {
            let back = levels[run.start].is_rtl();
            // And of one font.
            let mut parts: Vec<(usize, String)> = Vec::new();
            for c in row[run].chars() {
                let before = parts.last().map(|p| p.0);
                let Some(f) = self.pick(c, before) else {
                    if !clings(c) && !missing.contains(c) {
                        missing.push(c);
                    }
                    continue;
                };
                match parts.last_mut() {
                    Some(p) if p.0 == f => p.1.push(c),
                    _ => parts.push((f, c.to_string())),
                }
            }
            if back {
                parts.reverse();
            }
            for (font, part) in parts {
                let Some(face) = self.face(font) else {
                    continue;
                };
                let k = em / face.units_per_em() as f64;
                if !back && part.chars().all(plain) && face.tables().kern.is_some() {
                    x = spelled(face, &part, font, k, x, &mut out);
                    continue;
                }
                let joined = !part.chars().all(plain);
                let mut buffer = UnicodeBuffer::new();
                buffer.push_str(&part);
                buffer.guess_segment_properties();
                buffer.set_direction(if back {
                    Direction::RightToLeft
                } else {
                    Direction::LeftToRight
                });
                let shaped = rustybuzz::shape(face, &[], buffer);
                for (g, p) in shaped.glyph_infos().iter().zip(shaped.glyph_positions()) {
                    let off = DVec2::new(p.x_offset as f64, p.y_offset as f64);
                    out.push(Glyph {
                        font,
                        id: g.glyph_id as u16,
                        at: DVec2::new(x, 0.0) + off * k,
                        joined,
                    });
                    x += p.x_advance as f64 * k;
                }
            }
        }
        (out, x)
    }
}

/// Letters that need no joining, with the font's own kerning. Returns where the next one goes.
fn spelled(face: &Face, part: &str, font: usize, k: f64, x: f64, out: &mut Vec<Glyph>) -> f64 {
    let mut x = x;
    let mut last = None;
    for g in part.chars().filter_map(|c| face.glyph_index(c)) {
        let kern = last.and_then(|l| {
            let mut tables = face.tables().kern?.subtables.into_iter();
            tables.find_map(|t| {
                (t.horizontal && !t.variable)
                    .then(|| t.glyphs_kerning(l, g))
                    .flatten()
            })
        });
        x += kern.map_or(0.0, f64::from) * k;
        out.push(Glyph {
            font,
            id: g.0,
            at: DVec2::new(x, 0.0),
            joined: false,
        });
        x += face.glyph_hor_advance(g).map_or(0.0, f64::from) * k;
        last = Some(g);
    }
    x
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
    placed(text, font, size, align, line, steps).map(|t| t.0)
}

/// The same, and where the first line begins: on its baseline, at the left edge of all.
pub fn placed(
    text: &str,
    font: &[u8],
    size: f64,
    align: Align,
    line: f64,
    steps: u32,
) -> Result<(Vec<Region>, DVec2), TextError> {
    let face = Face::parse(font, 0).map_err(|e| TextError::BadFont(e.to_string()))?;
    // Fonts often leave their capital height out: measure one.
    let capital = face
        .glyph_index('H')
        .and_then(|g| face.glyph_bounding_box(g))
        .map(|b| b.y_max)
        .or(face.capital_height())
        .filter(|h| *h > 0)
        .map_or(face.units_per_em() as f64 * 0.7, f64::from);
    let mut fonts = Fonts::new(font);
    let mut missing = String::new();
    let mut rows = Vec::new();
    for row in text.lines() {
        rows.push(fonts.row(&row.replace('\t', " "), &mut missing));
    }
    if !missing.is_empty() {
        return Err(TextError::Missing(missing));
    }
    let used = rows.iter().flat_map(|r| &r.0).map(|g| g.font);
    let faces: Vec<Option<Face>> = fonts.data.iter().map(|d| Face::parse(d, 0).ok()).collect();
    let tall = used.filter_map(|f| {
        let f = faces[f].as_ref()?;
        Some((f.ascender() as f64 - f.descender() as f64) / f.units_per_em() as f64)
    });
    let em = face.units_per_em() as f64;
    let own = (face.ascender() as f64 - face.descender() as f64).max(capital);
    let height = tall.map(|t| t * em).fold(own, f64::max) * line;
    let wide = rows.iter().map(|r| r.1).fold(0.0, f64::max);
    let mut out: Vec<Region> = Vec::new();
    for (i, (glyphs, w)) in rows.iter().enumerate() {
        let left = match align {
            Align::Left => 0.0,
            Align::Center => (wide - w) / 2.0,
            Align::Right => wide - w,
        };
        let down = DVec2::new(left, -(i as f64) * height);
        for joined in glyphs.chunk_by(|a, b| a.joined && a.font == b.font && b.joined) {
            let mut lines = Vec::new();
            for g in joined {
                let mut o = Outline {
                    lines: Vec::new(),
                    steps,
                };
                let Some(f) = &faces[g.font] else { continue };
                f.outline_glyph(GlyphId(g.id), &mut o);
                let scale = em / f.units_per_em() as f64;
                let place = |l: Vec<DVec2>| -> Vec<DVec2> {
                    tidy(
                        l.into_iter()
                            .map(|p| (p * scale + g.at + down) * size / capital)
                            .collect(),
                    )
                };
                lines.extend(o.lines.into_iter().map(place).filter(|l| l.len() > 2));
            }
            let refs: Vec<&[DVec2]> = lines.iter().map(|l| &l[..]).collect();
            if crossing(&refs).is_some() {
                lines = merged(lines, size);
            }
            out.extend(regions(lines));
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
    Ok((out, -mid))
}

/// A font for letters that are set one by one. Everything is measured in the height of the font
/// from its lowest to its highest point.
pub struct Letters<'a> {
    face: Face<'a>,
    high: f64,
}

impl<'a> Letters<'a> {
    pub fn new(font: &'a [u8]) -> Result<Self, TextError> {
        let face = Face::parse(font, 0).map_err(|e| TextError::BadFont(e.to_string()))?;
        let all = face.global_bounding_box();
        let high = f64::from(i32::from(all.y_max) - i32::from(all.y_min));
        if high <= 0.0 {
            return Err(TextError::BadFont("its letters have no height".into()));
        }
        Ok(Self { face, high })
    }

    /// How far its letters reach over the line they stand on, and below it.
    pub fn reach(&self) -> (f64, f64) {
        let of = |v: i16| f64::from(v) / self.high;
        (of(self.face.ascender()), of(-self.face.descender()))
    }

    /// The outlines of a letter and how far the next one is, if the font has it.
    pub fn letter(&self, c: char, steps: u32) -> Option<(Vec<Vec<DVec2>>, f64)> {
        let id = self.face.glyph_index(c)?;
        let mut o = Outline {
            lines: Vec::new(),
            steps,
        };
        self.face.outline_glyph(id, &mut o);
        let lines = o.lines.into_iter();
        let lines = lines.map(|l| tidy(l.into_iter().map(|p| p / self.high).collect()));
        let next = self.face.glyph_hor_advance(id).unwrap_or(0);
        let lines = lines.filter(|l| l.len() > 2).collect();
        Some((lines, f64::from(next) / self.high))
    }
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
    fn letters_of_indian_and_right_to_left_scripts_join() {
        for t in [
            "नमस्ते दुनिया",
            "क्षत्रिय",
            "कृष्ण र्कि स्त्री ॐ १२३।",
            "বাংলা ক্ষমা",
            "ਪੰਜਾਬੀ",
            "ગુજરાતી",
            "ଓଡ଼ିଆ",
            "தமிழ் கொ",
            "తెలుగు క్ష్మి",
            "ಕನ್ನಡ ಶ್ರೀ",
            "മലയാളം സ്ത്രീ",
            "سلام \u{2067}عليكم\u{2069}",
            "שלום",
        ] {
            let r =
                text(t, FONT, 1.0, Align::Left, 1.0, 6).unwrap_or_else(|e| panic!("{t}: {e:?}"));
            let m = extrude(&r, 0.2, None).unwrap();
            assert!(m.topology().closed_manifold, "{t}");
            // No parts over each other: filled area as drawn, and one outline within none.
            let lines: Vec<&[DVec2]> = r
                .iter()
                .flat_map(|r| std::iter::once(&r.outer).chain(&r.holes))
                .map(|l| &l[..])
                .collect();
            assert_eq!(crossing(&lines), None, "{t}");
        }
        let wide = |t: &str| {
            let r = text(t, FONT, 1.0, Align::Left, 1.0, 6).unwrap();
            let xs = || r.iter().flat_map(|r| &r.outer).map(|p| p.x);
            (
                xs().fold(f64::MIN, f64::max) - xs().fold(f64::MAX, f64::min),
                r.len(),
            )
        };
        // One bar on top of the word: a single piece, and conjuncts take less room.
        assert_eq!(wide("नमक").1, 1);
        assert!(wide("क्ष").0 < 0.8 * wide("कष").0);
        // Joined Arabic letters are one piece; between plain ones there is a gap.
        assert_eq!(wide("سلم").1, 1);
        assert_eq!(wide("س ل م").1, 3);
    }

    #[test]
    fn right_to_left_words_stand_in_reading_order() {
        // A tall letter, then a low one: the first one stands right.
        let r = text("ام", FONT, 1.0, Align::Left, 1.0, 6).unwrap();
        let tall = |r: &&Region| r.outer.iter().map(|p| p.y).fold(f64::MIN, f64::max);
        let x = |r: &Region| r.outer.iter().map(|p| p.x).sum::<f64>() / r.outer.len() as f64;
        let first = r.iter().max_by(|a, b| tall(a).total_cmp(&tall(b))).unwrap();
        assert!(r.len() == 2 && x(first) > 0.0);
        // Latin letters look the same with other scripts around them.
        let alone = text("AB", FONT, 1.0, Align::Left, 1.0, 6).unwrap();
        let mixed = text("AB न", FONT, 1.0, Align::Left, 1.0, 6).unwrap();
        for (a, m) in alone.iter().zip(&mixed) {
            let (d, e) = (a.outer[1] - a.outer[0], m.outer[1] - m.outer[0]);
            assert!((d - e).length() < 1e-9);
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
