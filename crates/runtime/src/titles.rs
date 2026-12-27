//! Words over a film's pictures.

use engine3d_geometry::text::{placed, Align, TextError, FONT};
use engine3d_protocol as p;
use glam::DVec2;

/// How dark the shadow behind the letters gets.
const SHADOW: f32 = 0.7;

/// A title laid out for one picture size.
pub struct Title {
    /// How much of each pixel the letters cover, and how much their shadow, for the rows from
    /// `top` on.
    letters: Vec<f32>,
    shadow: Vec<f32>,
    top: usize,
    color: [f32; 3],
    from: f64,
    to: f64,
    fade: f64,
}

/// Linear light as it is stored in a picture.
pub fn stored(c: [f64; 3]) -> [f32; 3] {
    c.map(|v| {
        let v = v.clamp(0.0, 1.0);
        let s = if v <= 0.003_130_8 {
            v * 12.92
        } else {
            1.055 * v.powf(1.0 / 2.4) - 0.055
        };
        (s * 255.0) as f32
    })
}

/// Field at fault and what is wrong.
pub type Fault = (&'static str, String);

impl Title {
    /// `seconds` is the length of the shot.
    pub fn new(t: &p::FilmTitle, [w, h]: [u32; 2], seconds: f64) -> Result<Self, Fault> {
        let place = t.place.as_deref().unwrap_or("middle");
        if !matches!(place, "middle" | "top" | "bottom") {
            return Err((
                "/place",
                format!("unknown place '{place}': middle, top or bottom"),
            ));
        }
        let size = t
            .size
            .unwrap_or(if place == "middle" { 0.1 } else { 0.045 });
        if !(0.01..=1.0).contains(&size) {
            return Err(("/size", "must be 0.01 to 1 of the picture's height".into()));
        }
        let bad = |c: [f64; 3]| c.iter().any(|v| !(0.0..=1.0).contains(v));
        if t.color.is_some_and(bad) {
            return Err((
                "/color",
                "must be linear RGB with values from 0 to 1".into(),
            ));
        }
        let (from, to) = (t.from.unwrap_or(0.0), t.to.unwrap_or(seconds));
        let fade = t.fade.unwrap_or(0.4);
        if !(0.0..=3600.0).contains(&from) || !(0.0..=3600.0).contains(&to) || from >= to {
            return Err((
                "/from",
                format!("it is seen from {from} to {to} s of its shot: never"),
            ));
        }
        if from >= seconds {
            let m = format!("the shot is over after {seconds:.2} s");
            return Err(("/from", m));
        }
        if !(0.0..=60.0).contains(&fade) {
            return Err(("/fade", "must be 0 to 60 seconds".into()));
        }
        if t.text.chars().count() > 500 {
            return Err(("/text", "is longer than 500 letters".into()));
        }
        let align = match t.align.as_deref() {
            None | Some("center" | "middle") => Align::Center,
            Some("left") => Align::Left,
            Some("right") => Align::Right,
            Some(a) => {
                let m = format!("unknown align '{a}': left, center or right");
                return Err(("/align", m));
            }
        };
        if t.at.is_some() && t.place.is_some() {
            return Err((
                "/at",
                "words stand at a place or at `at`: leave one out".into(),
            ));
        }
        if t.at
            .is_some_and(|a| a.iter().any(|v| !(0.0..=1.0).contains(v)))
        {
            let m = "must be shares of the picture from 0 to 1, from its left and top edge";
            return Err(("/at", m.into()));
        }
        // Where the words begin, end or have their middle, and how wide they may get there.
        let x = t.at.map_or(
            match align {
                Align::Left => 0.06,
                Align::Center => 0.5,
                Align::Right => 0.94,
            },
            |a| a[0],
        );
        let wide = match align {
            Align::Left => 0.97 - x,
            Align::Center => 2.0 * x.min(1.0 - x) - 0.12 * (1.0 - (2.0 * x - 1.0).abs()),
            Align::Right => x - 0.03,
        };
        if wide < 0.05 {
            let m = "leaves no room for the words: move it, or change align";
            return Err(("/at", m.into()));
        }
        let (w, h) = (w as usize, h as usize);
        let (outlines, letter) = laid_out(
            &t.text,
            size * h as f64,
            w as f64 * wide,
            h as f64,
            align,
            FONT,
        )?;
        let all = || outlines.iter().flatten();
        let low = all().fold(f64::MAX, |m, q| m.min(q.y));
        let high = all().fold(f64::MIN, |m, q| m.max(q.y));
        // The letters come laid out around their middle.
        let first = all().fold(f64::MAX, |m, q| m.min(q.x));
        let last = all().fold(f64::MIN, |m, q| m.max(q.x));
        let begin = w as f64 * x
            - match align {
                Align::Left => first,
                Align::Center => (first + last) / 2.0,
                Align::Right => last,
            };
        let edge = h as f64 * 0.07;
        // Rows count downwards.
        let up = match place {
            _ if t.at.is_some() => {
                let y = t.at.map_or(0.5, |a| a[1]) * h as f64 + (high + low) / 2.0;
                // Whole letters, whatever was asked for.
                let (least, most) = (high + 1.0, h as f64 - 1.0 + low);
                if least < most {
                    y.clamp(least, most)
                } else {
                    y
                }
            }
            "top" => edge + high,
            "bottom" => h as f64 - edge + low,
            _ => h as f64 / 2.0 + (high + low) / 2.0,
        };
        let soft = (letter * 0.13).max(1.0);
        let reach = (soft * 3.0).ceil() as usize + 1;
        let top = ((up - high).max(0.0) as usize).saturating_sub(reach);
        let end = (((up - low).max(0.0) as usize) + reach + 1).min(h);
        let rows = end.saturating_sub(top).max(1);
        let mut sum = vec![0.0f32; (w + 2) * rows];
        for line in &outlines {
            for i in 0..line.len() {
                let at = |q: DVec2| [q.x + begin, up - q.y - top as f64];
                draw(
                    &mut sum,
                    w,
                    rows,
                    at(line[i]),
                    at(line[(i + 1) % line.len()]),
                );
            }
        }
        let mut letters = Vec::with_capacity(w * rows);
        for row in sum.chunks_exact(w + 2) {
            let mut all = 0.0;
            letters.extend(row[..w].iter().map(|v| {
                all += v;
                all.abs().min(1.0)
            }));
        }
        let mut shadow = letters.clone();
        for _ in 0..2 {
            blur(&mut shadow, w, rows, soft as usize);
        }
        // A little lower than the letters, and firm close to them.
        let down = (soft * 0.5) as usize;
        shadow.copy_within(0..w * (rows - down.min(rows)), w * down.min(rows));
        for v in &mut shadow {
            *v = (*v * 1.8).min(1.0) * SHADOW;
        }
        Ok(Self {
            letters,
            shadow,
            top,
            color: stored(t.color.unwrap_or([1.0; 3])),
            from,
            to: to.min(seconds),
            fade,
        })
    }

    /// Write it on a picture that is seen `at` seconds into the shot.
    pub fn write(&self, rgb: &mut [u8], w: usize, at: f64) {
        if at < self.from || at >= self.to {
            return;
        }
        let near = (at - self.from).min(self.to - at);
        let seen = if self.fade > 0.0 {
            (near / self.fade).min(1.0)
        } else {
            1.0
        } as f32;
        let out = rgb[self.top * w * 3..].chunks_exact_mut(3);
        for ((c, s), l) in out.zip(&self.shadow).zip(&self.letters) {
            if *s > 0.0 || *l > 0.0 {
                for (v, to) in c.iter_mut().zip(self.color) {
                    let dark = f32::from(*v) * (1.0 - s * seen);
                    *v = (dark + (to - dark) * l * seen + 0.5) as u8;
                }
            }
        }
    }
}

/// Words that are to be laid out in a picture.
pub struct Words<'a> {
    pub text: &'a str,
    /// Height of a capital, in pixels.
    pub size: f64,
    pub wide: f64,
    pub high: f64,
    pub align: Align,
    pub font: &'a [u8],
    /// Distance of the lines, in those of the font.
    pub line: f64,
    /// Never broken.
    pub whole: bool,
}

/// Words laid out around their middle.
pub struct Laid {
    pub outlines: Vec<Vec<DVec2>>,
    /// Height of a capital.
    pub size: f64,
    /// Where the first line's baseline is.
    pub base: f64,
    /// Lines that were asked for, and that it has become.
    pub lines: [usize; 2],
}

/// The outlines of `words`, broken into lines so that they fit, and the height of a capital.
pub fn laid_out(
    words: &str,
    size: f64,
    wide: f64,
    high: f64,
    align: Align,
    font: &[u8],
) -> Result<(Vec<Vec<DVec2>>, f64), Fault> {
    let all = Words {
        text: words,
        size,
        wide,
        high,
        align,
        font,
        line: 1.0,
        whole: false,
    };
    all.laid().map(|l| (l.outlines, l.size))
}

impl Words<'_> {
    pub fn laid(&self) -> Result<Laid, Fault> {
        let (words, size, wide, high) = (self.text, self.size, self.wide, self.high);
        // Big letters need more corners to look round.
        let steps = (1.3 * size.sqrt()).clamp(6.0, 48.0) as u32;
        let made = |words: &str, size: f64| -> Result<(Vec<Vec<DVec2>>, f64), Fault> {
            let r = placed(words, self.font, size, self.align, self.line, steps).map_err(|e| {
                let blank = "there is nothing to read in it";
                match e {
                    TextError::Missing(c) => {
                        ("/text", format!("the font has no letters for '{c}'"))
                    }
                    TextError::Blank => ("/text", blank.into()),
                    TextError::BadFont(m) => ("/font", format!("this is not a font: {m}")),
                }
            })?;
            let lines =
                r.0.into_iter()
                    .flat_map(|r| std::iter::once(r.outer).chain(r.holes));
            Ok((lines.collect(), r.1.y))
        };
        let span = |o: &[Vec<DVec2>]| {
            let all = || o.iter().flatten();
            let side = |f: fn(&DVec2) -> f64| {
                let (a, b) =
                    all().fold((f64::MAX, f64::MIN), |m, q| (m.0.min(f(q)), m.1.max(f(q))));
                b - a
            };
            (side(|q| q.x), side(|q| q.y))
        };
        let longest = words.lines().map(|l| l.chars().count()).max().unwrap_or(0);
        let (mut best, mut base) = (Vec::new(), 0.0);
        let mut lines = [words.lines().count(); 2];
        for parts in 1..=if self.whole { 1 } else { 4 } {
            let most = longest.div_ceil(parts) + if parts > 1 { 3 } else { 0 };
            let mut broken = String::new();
            for (i, line) in words.lines().enumerate() {
                if i > 0 {
                    broken.push('\n');
                }
                let mut n = 0;
                for word in line.split(' ') {
                    let len = word.chars().count();
                    if n > 0 {
                        let fits = n + 1 + len <= most;
                        broken.push(if fits { ' ' } else { '\n' });
                        n = if fits { n + 1 } else { 0 };
                    }
                    broken.push_str(word);
                    n += len;
                }
            }
            (best, base) = made(if parts == 1 { words } else { &broken }, size)?;
            lines[1] = if parts == 1 {
                lines[0]
            } else {
                broken.lines().count()
            };
            if span(&best).0 <= wide {
                break;
            }
        }
        // Too long even so, or too many lines: smaller letters.
        let (x, y) = span(&best);
        let small = (wide / x.max(1e-9)).min(high * 0.86 / y.max(1e-9)).min(1.0);
        for q in best.iter_mut().flatten() {
            *q *= small;
        }
        Ok(Laid {
            outlines: best,
            size: size * small,
            base: base * small,
            lines,
        })
    }
}

/// Add an edge to a picture of changes: summed up from the left, each pixel holds how much of
/// it lies inside the outlines.
pub fn draw(sum: &mut [f32], w: usize, h: usize, a: [f64; 2], b: [f64; 2]) {
    if a[1] == b[1] {
        return;
    }
    let (turn, [x0, y0], [x1, y1]) = if a[1] < b[1] {
        (1.0, a, b)
    } else {
        (-1.0, b, a)
    };
    let slope = (x1 - x0) / (y1 - y0);
    let most = w as f64;
    for y in (y0.max(0.0) as usize)..(y1.ceil().max(0.0) as usize).min(h) {
        let (from, to) = (y0.max(y as f64), y1.min(y as f64 + 1.0));
        if to <= from {
            continue;
        }
        let at = |v: f64| (x0 + (v - y0) * slope).clamp(0.0, most);
        let (l, r) = (at(from).min(at(to)), at(from).max(at(to)));
        let tall = (to - from) * turn;
        let row = &mut sum[y * (w + 2)..(y + 1) * (w + 2)];
        // Share of the edge left of `x`, times how far inside the pixel: the area to its right.
        let area = |x: f64| -> f64 {
            if x <= l {
                0.0
            } else if x >= r {
                x - (l + r) / 2.0
            } else {
                (x - l).powi(2) / (2.0 * (r - l))
            }
        };
        let (mut before, mut was) = (area(l.floor()), 0.0);
        let last = (r.floor() as usize + 1).min(w + 1);
        for (k, v) in row
            .iter_mut()
            .enumerate()
            .take(last + 1)
            .skip(l.floor() as usize)
        {
            let next = area(k as f64 + 1.0);
            let inside = next - before;
            *v += ((inside - was) * tall) as f32;
            (before, was) = (next, inside);
        }
    }
}

/// Each pixel becomes the mean of those up to `r` away, along rows and then columns.
pub fn blur(a: &mut [f32], w: usize, h: usize, r: usize) {
    let mut run = |start: usize, step: usize, n: usize| {
        let was: Vec<f32> = (0..n).map(|i| a[start + i * step]).collect();
        let mut sum: f32 = was[..r.min(n)].iter().sum();
        for i in 0..n {
            sum += was.get(i + r).copied().unwrap_or(0.0);
            a[start + i * step] = (sum / (2 * r + 1) as f32).max(0.0);
            if i >= r {
                sum -= was[i - r];
            }
        }
    };
    (0..h).for_each(|y| run(y * w, 1, w));
    (0..w).for_each(|x| run(x, w, h));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn title(text: &str) -> p::FilmTitle {
        p::FilmTitle {
            text: text.into(),
            fade: Some(0.0),
            ..p::FilmTitle::default()
        }
    }

    #[test]
    fn an_edge_covers_exactly_what_lies_right_of_it() {
        // A square from 1.25 to 3.5 across and 0.5 to 2 down.
        let mut sum = vec![0.0; 8 * 3];
        let c = [[1.25, 0.5], [3.5, 0.5], [3.5, 2.0], [1.25, 2.0]];
        (0..4).for_each(|i| draw(&mut sum, 6, 3, c[i], c[(i + 1) % 4]));
        let row = |y: usize| -> Vec<f32> {
            let mut all = 0.0;
            let r = sum[y * 8..y * 8 + 6].iter();
            r.map(|v| {
                all += v;
                all.abs()
            })
            .collect()
        };
        let near = |a: &[f32], b: &[f32]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-6);
        assert!(
            near(&row(0), &[0.0, 0.375, 0.5, 0.25, 0.0, 0.0]),
            "{:?}",
            row(0)
        );
        assert!(
            near(&row(1), &[0.0, 0.75, 1.0, 0.5, 0.0, 0.0]),
            "{:?}",
            row(1)
        );
        assert!(near(&row(2), &[0.0; 6]));
        // And a slanted one: a triangle of area 12.5.
        let mut sum = vec![0.0; 12 * 5];
        let c = [[1.0, 0.0], [6.0, 5.0], [1.0, 5.0]];
        (0..3).for_each(|i| draw(&mut sum, 10, 5, c[i], c[(i + 1) % 3]));
        let area: f32 = sum
            .chunks(12)
            .map(|r| {
                let mut all = 0.0;
                r.iter()
                    .map(|v| {
                        all += v;
                        all
                    })
                    .sum::<f32>()
            })
            .sum();
        assert!((area.abs() - 12.5).abs() < 1e-4, "{area}");
    }

    #[test]
    fn titles_are_where_and_when_they_should_be() {
        let size = [320, 180];
        let shown = |t: &p::FilmTitle, at: f64| {
            let mut rgb = vec![90u8; 320 * 180 * 3];
            Title::new(t, size, 3.0).unwrap().write(&mut rgb, 320, at);
            rgb
        };
        let bright = |rgb: &[u8]| {
            let hit = rgb.chunks(3).enumerate().filter(|(_, c)| c[0] > 230);
            let at: Vec<_> = hit.map(|(i, _)| (i % 320, i / 320)).collect();
            let n = at.len().max(1);
            (
                at.len(),
                at.iter().map(|p| p.0).sum::<usize>() / n,
                at.iter().map(|p| p.1).sum::<usize>() / n,
            )
        };
        let (n, x, y) = bright(&shown(&title("HELLO"), 1.0));
        assert!(
            n > 200 && (155..165).contains(&x) && (85..95).contains(&y),
            "{n} {x} {y}"
        );
        // Its shadow makes the picture darker round it.
        assert!(shown(&title("HELLO"), 1.0).iter().any(|v| *v < 50));
        let low = p::FilmTitle {
            place: Some("bottom".into()),
            from: Some(1.0),
            to: Some(2.0),
            ..title("Far away")
        };
        assert!(bright(&shown(&low, 1.5)).2 > 155);
        assert_eq!(
            (bright(&shown(&low, 0.9)).0, bright(&shown(&low, 2.0)).0),
            (0, 0)
        );
        // Long lines are broken and never leave the picture.
        let long = "a very long line of words that could never be read in one row of this picture";
        let rgb = shown(&title(long), 1.0);
        let edge = |x: usize| (0..180).any(|y| rgb[(y * 320 + x) * 3] > 100);
        assert!(!edge(2) && !edge(317));
        for (t, field) in [
            (title(" "), "/text"),
            (title("中文"), "/text"),
            (
                p::FilmTitle {
                    place: Some("left".into()),
                    ..title("a")
                },
                "/place",
            ),
            (
                p::FilmTitle {
                    from: Some(4.0),
                    to: Some(5.0),
                    ..title("a")
                },
                "/from",
            ),
            (
                p::FilmTitle {
                    size: Some(3.0),
                    ..title("a")
                },
                "/size",
            ),
            (
                p::FilmTitle {
                    color: Some([2.0, 0.0, 0.0]),
                    ..title("a")
                },
                "/color",
            ),
        ] {
            assert_eq!(Title::new(&t, size, 3.0).err().unwrap().0, field);
        }
    }
}
