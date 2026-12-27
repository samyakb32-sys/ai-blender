//! Drawings (SVG): filled areas and strokes with their colours, bottom to top.

use engine3d_geometry::flat::Area;
use glam::DVec2;
use resvg::usvg::{self, roxmltree, tiny_skia_path as sk};
use std::collections::HashMap;

/// More than this many areas or points is not a logo.
const MAX_AREAS: usize = 4000;
const MAX_POINTS: usize = 400_000;

/// An area of one colour. Y goes up, in the units of the file.
#[derive(Debug, Clone)]
pub struct Patch {
    pub area: Area,
    /// sRGB, as drawn; of a gradient its mean.
    pub color: [u8; 3],
}

#[derive(Debug, Clone, Default)]
pub struct Drawing {
    /// In drawing order: later ones lie over earlier ones.
    pub patches: Vec<Patch>,
    pub warnings: Vec<String>,
}

/// Number of elements after every `use` is replaced, to refuse the few lines that become
/// millions.
fn count(doc: &roxmltree::Document) -> usize {
    fn of<'a>(
        n: roxmltree::Node<'a, 'a>,
        ids: &HashMap<&str, roxmltree::Node<'a, 'a>>,
        known: &mut HashMap<roxmltree::NodeId, usize>,
        deep: usize,
    ) -> usize {
        if let Some(k) = known.get(&n.id()) {
            return *k;
        }
        if deep > 200 {
            return MAX_AREAS * 100;
        }
        // One that holds itself counts once; the reader refuses it.
        known.insert(n.id(), 1);
        let mut sum = 1usize;
        for c in n.children().filter(|c| c.is_element()) {
            sum = sum.saturating_add(of(c, ids, known, deep + 1));
        }
        let to = n.attributes().filter(|a| a.name() == "href");
        for a in to {
            if let Some(t) = a.value().strip_prefix('#').and_then(|i| ids.get(i)) {
                sum = sum.saturating_add(of(*t, ids, known, deep + 1));
            }
        }
        known.insert(n.id(), sum);
        sum
    }
    let ids = doc
        .descendants()
        .filter_map(|n| Some((n.attribute("id")?, n)))
        .collect();
    of(doc.root_element(), &ids, &mut HashMap::new(), 0)
}

/// Whether a path has a number of ten places or more before the point, as no drawing has.
/// Numbers may follow each other without a space: `5-1e39-7`.
fn endless(d: &str) -> bool {
    let (mut places, mut behind, mut rest) = (0, false, d.as_bytes());
    while let [c, more @ ..] = rest {
        rest = more;
        match c {
            b'0' if places == 0 => {}
            b'0'..=b'9' if !behind => places += 1,
            b'0'..=b'9' => {}
            b'.' => (places, behind) = (if behind { 0 } else { places }, true),
            b'e' | b'E' => {
                let up = rest.strip_prefix(b"+").unwrap_or(rest);
                let digits = up.iter().take_while(|c| c.is_ascii_digit());
                let power = digits.fold(0u32, |n, c| {
                    n.saturating_mul(10).saturating_add(u32::from(c - b'0'))
                });
                if power.saturating_add(places) >= 10 {
                    return true;
                }
                rest = rest.strip_prefix(b"-").unwrap_or(up);
                rest = &rest[rest.iter().take_while(|c| c.is_ascii_digit()).count()..];
                (places, behind) = (0, false);
            }
            _ => (places, behind) = (0, false),
        }
        if places >= 10 {
            return true;
        }
    }
    false
}

/// The drawing with everything worked out, and whether it wants pictures from elsewhere.
fn open(bytes: &[u8]) -> Result<(usvg::Tree, bool), String> {
    let text = std::str::from_utf8(bytes).map_err(|_| "not a text file".to_owned())?;
    let xml = roxmltree::ParsingOptions {
        allow_dtd: true,
        nodes_limit: 1_000_000,
        ..Default::default()
    };
    let doc = roxmltree::Document::parse_with_options(text, xml).map_err(|e| e.to_string())?;
    if count(&doc) > MAX_AREAS * 25 {
        return Err("too many shapes for a solid".to_owned());
    }
    // The library would cut an arc across such a distance into millions of pieces.
    let mut paths = doc.descendants().filter_map(|n| n.attribute("d"));
    if paths.any(endless) {
        return Err("a path that goes on without end".to_owned());
    }
    let options = usvg::Options {
        max_depth: 128,
        ..Default::default()
    };
    let outside = usvg::Resolvers {
        // A drawing must not reach for files on this machine.
        image_href: usvg::ImageHrefResolver {
            resolve_data: Box::new(|_, _, _, _| None),
            resolve_string: Box::new(|_, _, _| None),
        },
        font: &OwnFont,
    };
    let tree = usvg::Tree::from_xmltree(&doc, &options, &outside).map_err(|e| e.to_string())?;
    let pictures = doc.descendants().any(|n| n.tag_name().name() == "image");
    Ok((tree, pictures))
}

/// Whether a drawing holds words, which are written in the built-in font.
pub fn has_words(bytes: &[u8]) -> bool {
    bytes.windows(5).any(|w| w == b"<text")
}

/// A picture (PNG, sRGB with alpha) of a drawing, `longest` pixels on its longer side.
pub fn picture(bytes: &[u8], longest: u32) -> Result<Vec<u8>, String> {
    let (tree, _) = open(bytes)?;
    let size = tree.size();
    let by = longest as f32 / size.width().max(size.height());
    let side = |v: f32| ((v * by).round() as u32).max(1);
    let mut map = resvg::tiny_skia::Pixmap::new(side(size.width()), side(size.height()))
        .ok_or("no such size")?;
    let fit = resvg::tiny_skia::Transform::from_scale(
        map.width() as f32 / size.width(),
        map.height() as f32 / size.height(),
    );
    resvg::render(&tree, fit, &mut map.as_mut());
    let (w, h) = (map.width(), map.height());
    // Where nothing is drawn, the colour of the nearest drawn place in the row, so that edges
    // stay clean when the picture is made smaller or blurred.
    let mut out: Vec<u8> = Vec::with_capacity((w * h * 4) as usize);
    for p in map.pixels() {
        let c = p.demultiply();
        out.extend([c.red(), c.green(), c.blue(), c.alpha()]);
    }
    for row in out.chunks_exact_mut(w as usize * 4) {
        for back in [false, true] {
            let mut last: Option<[u8; 3]> = None;
            for k in 0..w as usize {
                let k = if back { w as usize - 1 - k } else { k } * 4;
                if row[k + 3] > 0 {
                    last = Some([row[k], row[k + 1], row[k + 2]]);
                } else if let Some(c) = last.filter(|_| row[k..k + 3] == [0; 3]) {
                    row[k..k + 3].copy_from_slice(&c);
                }
            }
        }
    }
    let mut png = std::io::Cursor::new(Vec::new());
    let img = image::RgbaImage::from_raw(w, h, out).ok_or("no such size")?;
    img.write_to(&mut png, image::ImageFormat::Png)
        .map_err(|e| e.to_string())?;
    Ok(png.into_inner())
}

pub fn parse(bytes: &[u8]) -> Result<Drawing, String> {
    let (tree, pictures) = open(bytes)?;
    let size = tree.size();
    let mut r = Reader {
        fine: f64::from(size.width().max(size.height())) * 4e-4,
        points: 0,
        out: Drawing::default(),
        dropped: Vec::new(),
    };
    if pictures {
        r.drop("pictures");
    }
    // As in a browser, what lies outside the page is not there.
    let (w, h) = (f64::from(size.width()), f64::from(size.height()));
    let corners = [(0.0, 0.0), (w, 0.0), (w, -h), (0.0, -h)];
    let page = Area::new(vec![corners.map(DVec2::from).to_vec()], false);
    r.group(tree.root(), Some(&page))?;
    let mut out = r.out;
    if !r.dropped.is_empty() {
        out.warnings.push(format!(
            "not taken over from the drawing: {}",
            r.dropped.join(", ")
        ));
    }
    if tree.has_text_nodes() {
        out.warnings.push(
            "text is written in the built-in font; convert it to paths to keep its own".to_owned(),
        );
    }
    Ok(out)
}

/// Everything is written in the built-in font.
struct OwnFont;

impl usvg::FontResolver for OwnFont {
    fn select_font(&self, _: &usvg::Font) -> Option<usvg::FontKey> {
        Some(usvg::FontKey(0))
    }
    fn select_fallback(
        &self,
        _: char,
        _: &usvg::Font,
        _: &[usvg::FontKey],
    ) -> Option<usvg::FontKey> {
        None
    }
    fn load(&self, _: usvg::FontKey) -> Option<usvg::FontData> {
        Some(usvg::FontData::new(engine3d_geometry::text::FONT, 0))
    }
}

/// A shape as a pen would draw it.
#[derive(Debug, Clone)]
pub struct Sketch {
    /// Y goes up, in the units of the file. A closed one ends where it began.
    pub lines: Vec<Vec<DVec2>>,
    /// sRGB of what is inside, and whether every other outline is a hole.
    pub fill: Option<([u8; 3], bool)>,
    /// sRGB and width of the line.
    pub stroke: Option<([u8; 3], f64)>,
}

/// The shapes of a drawing, bottom to top, with their outlines as they are written. Clips are
/// not cut out.
pub fn sketch(bytes: &[u8]) -> Result<Vec<Sketch>, String> {
    fn all(r: &mut Reader, g: &usvg::Group, out: &mut Vec<Sketch>) -> Result<(), String> {
        for n in g.children() {
            let p = match n {
                usvg::Node::Group(g) => {
                    all(r, g, out)?;
                    continue;
                }
                usvg::Node::Text(t) => {
                    all(r, t.flattened(), out)?;
                    continue;
                }
                usvg::Node::Image(_) => continue,
                usvg::Node::Path(p) => p,
            };
            if !p.is_visible() {
                continue;
            }
            let at = p.abs_transform();
            let zoom = f64::from(at.sx * at.sy - at.kx * at.ky).abs().sqrt();
            let even = |f: &usvg::Fill| f.rule() == usvg::FillRule::EvenOdd;
            let shown = |paint, clear: f32| color(paint).filter(|c| c.1 * clear > 0.02);
            let fill = p.fill().and_then(|f| {
                let c = shown(f.paint(), f.opacity().get())?.0;
                Some((c, even(f)))
            });
            let stroke = p.stroke().and_then(|s| {
                let c = shown(s.paint(), s.opacity().get())?.0;
                Some((c, f64::from(s.width().get()) * zoom))
            });
            if fill.is_none() && stroke.is_none() {
                continue;
            }
            let lines = r.pieces(p.data(), at, true)?;
            out.push(Sketch {
                lines,
                fill,
                stroke,
            });
            if out.len() > MAX_AREAS {
                return Err(format!("more than {MAX_AREAS} shapes"));
            }
        }
        Ok(())
    }
    let (tree, _) = open(bytes)?;
    let size = tree.size();
    let mut r = Reader {
        fine: f64::from(size.width().max(size.height())) * 4e-4,
        points: 0,
        out: Drawing::default(),
        dropped: Vec::new(),
    };
    let mut out = Vec::new();
    all(&mut r, tree.root(), &mut out)?;
    Ok(out)
}

struct Reader {
    /// Largest distance of a curve from its chords.
    fine: f64,
    points: usize,
    out: Drawing,
    dropped: Vec<&'static str>,
}

impl Reader {
    fn drop(&mut self, what: &'static str) {
        if !self.dropped.contains(&what) {
            self.dropped.push(what);
        }
    }

    fn group(&mut self, g: &usvg::Group, clip: Option<&Area>) -> Result<(), String> {
        if g.opacity().get() < 0.02 {
            return Ok(());
        }
        if g.mask().is_some() {
            self.drop("masks");
        }
        if !g.filters().is_empty() {
            self.drop("filters");
        }
        let mut own = None;
        if let Some(c) = g.clip_path() {
            let area = self.clip(c, g.abs_transform())?;
            own = Some(clip.map_or_else(|| area.clone(), |k| k.common(&area)));
        }
        let clip = own.as_ref().or(clip);
        for n in g.children() {
            match n {
                usvg::Node::Group(g) => self.group(g, clip)?,
                usvg::Node::Path(p) => self.path(p, g.opacity().get(), clip)?,
                usvg::Node::Image(_) => self.drop("pictures"),
                usvg::Node::Text(t) => self.group(t.flattened(), clip)?,
            }
        }
        Ok(())
    }

    fn clip(&mut self, c: &usvg::ClipPath, at: sk::Transform) -> Result<Area, String> {
        fn all(
            r: &mut Reader,
            g: &usvg::Group,
            at: sk::Transform,
            out: &mut Area,
        ) -> Result<(), String> {
            for n in g.children() {
                match n {
                    usvg::Node::Group(k) => all(r, k, at.pre_concat(k.transform()), out)?,
                    usvg::Node::Text(t) => {
                        let k = t.flattened();
                        all(r, k, at.pre_concat(k.transform()), out)?;
                    }
                    usvg::Node::Path(p) => {
                        let even = p
                            .fill()
                            .is_some_and(|f| f.rule() == usvg::FillRule::EvenOdd);
                        let lines = r.lines(p.data(), at)?;
                        *out = out.join(&Area::new(lines, even));
                    }
                    usvg::Node::Image(_) => {}
                }
            }
            Ok(())
        }
        let at = at.pre_concat(c.transform());
        let mut out = Area::default();
        all(self, c.root(), at, &mut out)?;
        if let Some(more) = c.clip_path() {
            out = out.common(&self.clip(more, at)?);
        }
        Ok(out)
    }

    fn path(&mut self, p: &usvg::Path, seen: f32, clip: Option<&Area>) -> Result<(), String> {
        if !p.is_visible() {
            return Ok(());
        }
        let at = p.abs_transform();
        let fill = p.fill().map(|f| (f.paint(), f.opacity().get()));
        let stroke = p.stroke().map(|s| (s.paint(), s.opacity().get()));
        let first = p.paint_order() == usvg::PaintOrder::StrokeAndFill;
        for stroked in [first, !first] {
            let Some((paint, strong)) = (if stroked { stroke } else { fill }) else {
                continue;
            };
            let strong = strong * seen;
            if strong < 0.02 {
                continue;
            }
            let Some((color, clear)) = color(paint) else {
                self.drop("patterns");
                continue;
            };
            if !matches!(paint, usvg::Paint::Color(_)) {
                self.drop("gradients (their mean colour is used)");
            }
            if strong * clear < 0.98 {
                self.drop("transparency (it is solid)");
            }
            let area = if stroked {
                let s = p.stroke().expect("there is one").to_tiny_skia();
                // Curves are followed as closely as they will be shown.
                let zoom = (1.0 / self.fine as f32).clamp(1e-3, 1e3);
                let line = match &s.dash {
                    Some(d) => p.data().dash(d, zoom),
                    None => Some(p.data().clone()),
                };
                let Some(line) = line.and_then(|l| l.stroke(&s, zoom)) else {
                    continue;
                };
                Area::new(self.lines(&line, at)?, false)
            } else {
                let even = p
                    .fill()
                    .is_some_and(|f| f.rule() == usvg::FillRule::EvenOdd);
                Area::new(self.lines(p.data(), at)?, even)
            };
            let whole = clip.and_then(Area::rectangle).zip(area.bounds());
            let inside =
                whole.is_some_and(|((lo, hi), (l, h))| l.cmpge(lo).all() && h.cmple(hi).all());
            let area = match clip {
                Some(c) if !inside => area.common(c),
                _ => area,
            };
            if area.is_empty() {
                continue;
            }
            if self.out.patches.len() >= MAX_AREAS {
                return Err(format!("more than {MAX_AREAS} shapes"));
            }
            self.out.patches.push(Patch { area, color });
        }
        Ok(())
    }

    /// Outlines of a path as straight pieces.
    fn lines(&mut self, path: &sk::Path, at: sk::Transform) -> Result<Vec<Vec<DVec2>>, String> {
        let mut out = self.pieces(path, at, false)?;
        out.retain(|l| l.len() > 2);
        Ok(out)
    }

    /// The outlines of a path. `close`: those that are closed end where they began.
    fn pieces(
        &mut self,
        path: &sk::Path,
        at: sk::Transform,
        close: bool,
    ) -> Result<Vec<Vec<DVec2>>, String> {
        let mut out: Vec<Vec<DVec2>> = Vec::new();
        let place = |p: sk::Point| {
            let mut p = p;
            at.map_point(&mut p);
            DVec2::new(f64::from(p.x), -f64::from(p.y))
        };
        let fine = self.fine;
        // Pieces for a curve whose control points bend it by `off`.
        let steps = |off: f64| ((off / fine).sqrt().ceil() as usize).clamp(1, 128);
        let mut last = DVec2::ZERO;
        for s in path.segments() {
            match s {
                sk::PathSegment::MoveTo(p) => {
                    last = place(p);
                    out.push(vec![last]);
                }
                sk::PathSegment::LineTo(p) => {
                    last = place(p);
                    out.last_mut().ok_or("a path without a start")?.push(last);
                }
                sk::PathSegment::QuadTo(c, p) => {
                    let (a, c, b) = (last, place(c), place(p));
                    let n = steps((a - c * 2.0 + b).length() * 0.25);
                    let l = out.last_mut().ok_or("a path without a start")?;
                    for i in 1..=n {
                        let t = i as f64 / n as f64;
                        l.push(a.lerp(c, t).lerp(c.lerp(b, t), t));
                    }
                    last = b;
                }
                sk::PathSegment::CubicTo(c, d, p) => {
                    let (a, c, d, b) = (last, place(c), place(d), place(p));
                    let bend = (a - c * 2.0 + d).length().max((c - d * 2.0 + b).length());
                    let n = steps(bend * 0.75);
                    let l = out.last_mut().ok_or("a path without a start")?;
                    for i in 1..=n {
                        let t = i as f64 / n as f64;
                        let (u, v, w) = (a.lerp(c, t), c.lerp(d, t), d.lerp(b, t));
                        l.push(u.lerp(v, t).lerp(v.lerp(w, t), t));
                    }
                    last = b;
                }
                sk::PathSegment::Close => {
                    let l = out.last_mut().filter(|_| close);
                    if let Some(l) = l {
                        last = l[0];
                        l.push(last);
                    }
                }
            }
        }
        self.points += out.iter().map(Vec::len).sum::<usize>();
        if self.points > MAX_POINTS {
            return Err(format!("more than {MAX_POINTS} points"));
        }
        if out.iter().flatten().any(|p| !p.is_finite()) {
            return Err("a path that goes on without end".to_owned());
        }
        Ok(out)
    }
}

/// Colour and opacity of a paint; `None` for a pattern.
fn color(p: &usvg::Paint) -> Option<([u8; 3], f32)> {
    let stops = match p {
        usvg::Paint::Color(c) => return Some(([c.red, c.green, c.blue], 1.0)),
        usvg::Paint::LinearGradient(g) => g.stops(),
        usvg::Paint::RadialGradient(g) => g.stops(),
        usvg::Paint::Pattern(_) => return None,
    };
    let (mut sum, mut clear, mut all) = ([0.0; 3], 0.0, 0.0);
    for (i, s) in stops.iter().enumerate() {
        // As much as there is of it between its neighbours.
        let at = |k: usize| stops.get(k).map_or(1.0, |s| s.offset().get());
        let from = if i == 0 { 0.0 } else { at(i - 1) };
        let w = (at(i + 1) - from).max(1e-4);
        let c = s.color();
        for (o, v) in sum.iter_mut().zip([c.red, c.green, c.blue]) {
            *o += f32::from(v) * w;
        }
        clear += s.opacity().get() * w;
        all += w;
    }
    (all > 0.0).then(|| (sum.map(|v| (v / all).round() as u8), clear / all))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(inner: &str) -> Drawing {
        let s = format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" viewBox="0 0 100 100">{inner}</svg>"##
        );
        parse(s.as_bytes()).unwrap()
    }

    #[test]
    fn numbers_without_end_are_found() {
        for d in [
            "M5 5L1e39 50",
            "M5 5-1e39-7",
            "M1.5.5E+20 1",
            "M12345678901 2",
            "M1 2L10000e6 3",
        ] {
            assert!(endless(d), "{d}");
        }
        for d in [
            "M5 5L50 7A9 9 0 1120 40Z",
            "M0.12345678901234 1e-39-7",
            "M1e4 000000000001",
            "M.00000000001.5",
        ] {
            assert!(!endless(d), "{d}");
        }
    }

    #[test]
    fn shapes_strokes_clips_and_colours_are_read() {
        let d = read(
            r##"<defs><clipPath id="c"><rect width="50" height="100"/></clipPath>
              <linearGradient id="g"><stop offset="0" stop-color="#000"/><stop offset="1" stop-color="#fff"/></linearGradient></defs>
            <rect x="10" y="20" width="30" height="10" fill="#ff8000"/>
            <circle cx="50" cy="50" r="20" fill="red" clip-path="url(#c)"/>
            <path d="M10 80 H90" stroke="blue" stroke-width="4" fill="none"/>
            <g transform="translate(50 0) scale(2)"><path fill-rule="evenodd" d="M0 0h10v10h-10z M2 2h6v6h-6z" fill="url(#g)"/></g>"##,
        );
        let half_disc = std::f64::consts::PI * 200.0;
        let want = [
            (300.0, [255, 128, 0]),
            (half_disc, [255, 0, 0]),
            (320.0, [0, 0, 255]),
            (256.0, [128, 128, 128]),
        ];
        assert_eq!(d.patches.len(), want.len());
        for (p, (size, color)) in d.patches.iter().zip(want) {
            assert!(
                (p.area.size() / size - 1.0).abs() < 0.004,
                "{} {size}",
                p.area.size()
            );
            assert_eq!(p.color, color);
        }
        // Down in the file is down in the world.
        let (lo, hi) = d.patches[0].area.bounds().unwrap();
        assert!((hi.y + 20.0).abs() < 1e-3 && (lo.y + 30.0).abs() < 1e-3);
        assert_eq!(d.warnings.len(), 1, "{:?}", d.warnings);
        assert!(d.warnings[0].contains("gradients"));
    }

    #[test]
    fn a_picture_shows_the_drawing() {
        let s = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 40 20"><rect x="20" width="20" height="20" fill="#3366cc"/></svg>"##;
        let png = picture(s.as_bytes(), 100).unwrap();
        let img = image::load_from_memory(&png).unwrap().into_rgba8();
        assert_eq!(img.dimensions(), (100, 50));
        assert_eq!(img.get_pixel(75, 25).0, [0x33, 0x66, 0xcc, 255]);
        assert_eq!(img.get_pixel(10, 25).0, [0x33, 0x66, 0xcc, 0]);
    }

    #[test]
    fn text_is_drawn_and_pictures_are_not_fetched() {
        let d = read(
            r##"<text x="5" y="50" font-size="30" fill="green">Hi</text>
            <image href="/etc/passwd" width="10" height="10"/>"##,
        );
        assert_eq!(d.patches[0].color, [0, 128, 0]);
        assert!(d.warnings[0].contains("pictures"), "{:?}", d.warnings);
        assert!(d.warnings[1].contains("font"));
    }

    #[test]
    fn what_never_ends_is_refused() {
        let mut s = String::from(r##"<g id="a0"><rect width="1" height="1"/></g>"##);
        for i in 1..40 {
            s += &format!(
                r##"<g id="a{i}"><use href="#a{0}"/><use href="#a{0}"/></g>"##,
                i - 1
            );
        }
        let all = format!(r#"<svg xmlns="http://www.w3.org/2000/svg">{s}</svg>"#);
        assert!(parse(all.as_bytes()).unwrap_err().contains("too many"));
        assert!(parse(b"<svg").is_err());
        assert!(parse(&[0xff, 0xfe]).is_err());
    }
}
