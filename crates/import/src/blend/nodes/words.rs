//! Nodes that make words, and lines from them.

use super::geo::{Attr, Geo, Lines, On, Part, RADIUS, V};
use super::{bit, input, yes, Col, Maker, Node, Source};
use crate::blend::file::At;
use engine3d_geometry::text::{Letters, FONT};
use glam::{DMat4, DVec2, DVec3};
use std::collections::HashMap;
use std::rc::Rc;

/// The longest text that is set.
const LONG: usize = 20_000;
/// The kind of sockets for text.
const WORDS: i64 = 7;

/// A whole number in another base, with its digits at least so many.
fn in_base(v: i64, base: i64, wide: i64) -> String {
    let (base, mut left) = (base.clamp(2, 36) as u64, v.unsigned_abs());
    let mut out = Vec::new();
    while left > 0 || out.is_empty() {
        out.push(char::from_digit((left % base) as u32, base as u32).unwrap_or('0'));
        left /= base;
    }
    while (out.len() as i64) < wide.min(100) {
        out.push('0');
    }
    if v < 0 {
        out.push('-');
    }
    out.iter().rev().collect()
}

/// A value as a place in a text asks for it: `{}`, `{:.2f}`, `{:04}`, `{:>8}`. Nothing where
/// it asks for what is not known.
fn as_asked(v: &Value, how: &str) -> Option<String> {
    let (side, how) = match how.chars().next() {
        Some(c @ ('<' | '>' | '^')) => (Some(c), &how[1..]),
        _ => (None, how),
    };
    let rest = how.trim_end_matches(char::is_alphabetic);
    let kind = &how[rest.len()..];
    let (wide, exact) = match rest.split_once('.') {
        Some((w, e)) => (w, Some(e.parse::<usize>().ok()?.min(50))),
        None => (rest, None),
    };
    let zero = wide.starts_with('0');
    let n = match wide {
        "" => 0,
        w => w.parse::<usize>().ok()?.min(1_000),
    };
    let s = match (v, kind) {
        (Value::Words(s), "" | "s") => s.chars().take(exact.unwrap_or(LONG)).collect(),
        (Value::Whole(v), "" | "d") => v.to_string(),
        (Value::Whole(v), "x") => in_base(*v, 16, 0),
        (Value::Whole(v), "X") => in_base(*v, 16, 0).to_uppercase(),
        (Value::Whole(v), "o") => in_base(*v, 8, 0),
        (Value::Whole(v), "b") => in_base(*v, 2, 0),
        (Value::Number(v), "f") => format!("{v:.*}", exact.unwrap_or(6)),
        (Value::Number(v), "") if exact.is_none() => match v.fract() == 0.0 {
            true => format!("{v:.1}"),
            false => format!("{}", *v as f32),
        },
        _ => return None,
    };
    Some(match (side, v) {
        (None, Value::Whole(_) | Value::Number(_)) if zero => format!("{s:0>n$}"),
        (Some('<'), _) | (None, Value::Words(_)) => format!("{s:<n$}"),
        (Some('^'), _) => format!("{s:^n$}"),
        _ => format!("{s:>n$}"),
    })
}

enum Value {
    Words(String),
    Whole(i64),
    Number(f64),
}

impl<'a> Maker<'a, '_> {
    pub(super) fn text(&mut self, n: &Node<'a>, name: &str) -> String {
        let Some(sock) = input(&n.at, name) else {
            return String::new();
        };
        let from = self.source(&sock, &n.sc);
        self.told(from)
    }

    fn told(&mut self, from: Source<'a>) -> String {
        match from {
            Source::Plain(s) => s
                .go("default_value")
                .map_or_else(String::new, |v| v.s("value")),
            Source::Param(name, _) => match self.param(&name) {
                Some(p) => p
                    .sub("data")
                    .map_or_else(String::new, |d| d.text("pointer")),
                None => self
                    .declared(&name)
                    .map_or_else(String::new, |d| d.s("value")),
            },
            Source::Made(..) if self.deep >= super::DEEP => String::new(),
            Source::Made(n, out) => {
                self.deep += 1;
                let mut s = self.worded(&n, &out).unwrap_or_else(|| {
                    self.unknown(&n);
                    String::new()
                });
                self.deep -= 1;
                if let Some((i, _)) = s.char_indices().nth(LONG) {
                    self.note("a text was cut off where it got too long");
                    s.truncate(i);
                }
                s
            }
        }
    }

    fn worded(&mut self, n: &Node<'a>, out: &At<'a>) -> Option<String> {
        let kind = n.at.s("idname");
        Some(match &*kind {
            "FunctionNodeInputString" => {
                let s = n.at.go("storage");
                s.map_or_else(String::new, |s| s.text("string"))
            }
            "FunctionNodeInputSpecialCharacters" => match &*out.s("name") {
                "Tab" => "\t".into(),
                _ => "\n".into(),
            },
            "GeometryNodeStringJoin" => {
                let between = self.text(n, "Delimiter");
                let sock = input(&n.at, "Strings")?;
                let many = n.sc.tree.many.get(&sock.id()).cloned().unwrap_or_default();
                let mut all = Vec::new();
                for link in many {
                    let from = self.source_by(&sock, &n.sc, Some(link));
                    all.push(self.told(from));
                }
                all.join(&between)
            }
            "FunctionNodeReplaceString" => {
                let (s, find) = (self.text(n, "String"), self.text(n, "Find"));
                let with = self.text(n, "Replace");
                match find.is_empty() {
                    true => s,
                    false => s.replace(&find, &with),
                }
            }
            "FunctionNodeSliceString" => {
                let s = self.text(n, "String");
                let of = ["Position", "Length"].map(|k| self.one(n, k).x.max(0.0) as usize);
                s.chars().skip(of[0]).take(of[1]).collect()
            }
            "FunctionNodeReverseString" => self.text(n, "String").chars().rev().collect(),
            "FunctionNodeSetStringCase" => {
                let s = self.text(n, "String");
                let how = input(&n.at, "Case").map_or(0, |m| self.menu(&m, &n.sc));
                match how {
                    0 => s.to_uppercase(),
                    _ => s.to_lowercase(),
                }
            }
            "FunctionNodeTrimString" => {
                let (s, more) = (self.text(n, "String"), self.text(n, "Characters"));
                let on = ["Whitespace", "Start", "End"].map(|k| yes(self.one(n, k)));
                let gone = |c: char| on[0] && c.is_whitespace() || more.contains(c);
                let s = if on[1] {
                    s.trim_start_matches(gone)
                } else {
                    &s
                };
                if on[2] { s.trim_end_matches(gone) } else { s }.into()
            }
            "FunctionNodeValueToString" => {
                let v = self.one(n, "Value").x;
                let whole = input(&n.at, "Value").is_some_and(|s| s.n("type") == super::WHOLE);
                if whole {
                    let base = input(&n.at, "Base").map_or(10, |_| self.one(n, "Base").x as i64);
                    in_base(v as i64, base, self.one(n, "Padding").x as i64)
                } else {
                    let many = self.one(n, "Decimals").x.clamp(0.0, 20.0) as usize;
                    format!("{v:.many$}")
                }
            }
            // A wrong one gives nothing at all.
            "FunctionNodeFormatString" => self.filled_in(n).unwrap_or_default(),
            _ => return None,
        })
    }

    /// A text with places for values.
    fn filled_in(&mut self, n: &Node<'a>) -> Option<String> {
        let form = self.text(n, "Format");
        let mut given = Vec::new();
        for s in n.at.list("inputs").into_iter().skip(1) {
            let id = s.s("identifier");
            let v = match s.n("type") {
                WORDS => Value::Words(self.text(n, &id)),
                super::WHOLE => Value::Whole(self.one(n, &id).x as i64),
                super::NUMBER => Value::Number(self.one(n, &id).x),
                _ => continue,
            };
            given.push((s.s("name"), v));
        }
        let (mut out, mut next, mut rest) = (String::new(), 0, &form[..]);
        while let Some(i) = rest.find(['{', '}']) {
            out += &rest[..i];
            let c = &rest[i..i + 1];
            rest = &rest[i + 1..];
            if rest.starts_with(c) {
                out += c;
                rest = &rest[1..];
                continue;
            }
            let end = rest.find('}').filter(|_| c == "{")?;
            let (name, how) = rest[..end].split_once(':').unwrap_or((&rest[..end], ""));
            rest = &rest[end + 1..];
            let v = match name {
                "" => given.get(next),
                _ => match name.parse::<usize>() {
                    Ok(i) => given.get(i),
                    Err(_) => given.iter().find(|g| g.0 == name),
                },
            };
            next += usize::from(name.is_empty());
            out += &as_asked(&v?.1, how)?;
        }
        Some(out + rest)
    }

    /// Numbers that come of words.
    pub(super) fn by_words(&mut self, n: &Node<'a>, kind: &str, out: &str) -> Option<Col> {
        let v = match kind {
            "StringLength" => self.text(n, "String").chars().count() as f64,
            "FindInString" => {
                let (s, find) = (self.text(n, "String"), self.text(n, "Search"));
                let how = input(&n.at, "Mode").map_or(0, |m| self.menu(&m, &n.sc));
                if out == "Count" {
                    let many = || s.matches(&find).count() as f64;
                    if find.is_empty() {
                        0.0
                    } else {
                        many()
                    }
                } else {
                    let i = if how == 0 {
                        s.find(&find)
                    } else {
                        s.rfind(&find)
                    };
                    i.map_or(-1.0, |i| s[..i].chars().count() as f64)
                }
            }
            "MatchString" => {
                let (s, key) = (self.text(n, "String"), self.text(n, "Key"));
                let how = input(&n.at, "Operation").map_or(0, |m| self.menu(&m, &n.sc));
                return Some(Rc::new(vec![bit(match how {
                    0 => s.starts_with(&key),
                    1 => s.ends_with(&key),
                    _ => s.contains(&key),
                })]));
            }
            "StringToValue" => {
                let s = self.text(n, "String");
                let start = s.trim_start();
                let ok = |i: &usize| start.is_char_boundary(*i);
                let fits = (1..=start.len().min(64)).filter(ok);
                let whole = n.at.n("custom1") == super::WHOLE;
                let base = input(&n.at, "Base").map_or(10, |_| self.one(n, "Base").x as i64);
                let read = |i: usize| match whole {
                    true => i64::from_str_radix(&start[..i], base.clamp(2, 36) as u32)
                        .ok()
                        .map(|v| (v as f64, i)),
                    false => start[..i].parse::<f64>().ok().map(|v| (v, i)),
                };
                let (v, far) = fits.filter_map(read).next_back().unwrap_or((0.0, 0));
                if out == "Length" {
                    (far + if far > 0 { s.len() - start.len() } else { 0 }) as f64
                } else {
                    v
                }
            }
            "Compare" if n.at.go("storage")?.n("data_type") == 12 => {
                let same = self.text(n, "A") == self.text(n, "B");
                let want = n.at.go("storage")?.n("operation") != 5;
                return Some(Rc::new(vec![bit(same == want)]));
            }
            _ => return None,
        };
        Some(Rc::new(vec![V::splat(v)]))
    }

    /// Words as lines, a copy for each letter.
    pub(super) fn written(&mut self, n: &Node<'a>) -> Vec<(&'static str, Geo)> {
        let s = self.text(n, "String");
        let size = self.one(n, "Size").x.max(0.0);
        let font = match input(&n.at, "Font") {
            Some(s) => self.thing(&s, &n.sc),
            None => n.at.go("id"),
        };
        let own = font.and_then(|f| f.go("packedfile")?.bytes("data"));
        let own = own.and_then(|f| Letters::new(f).ok());
        if own.is_none() {
            self.note(
                "the font of its words is not in the file; they are set in the font of this engine",
            );
        }
        let Ok(ours) = Letters::new(FONT) else {
            return vec![("Curve Instances", Geo::default())];
        };
        let gap = |me: &mut Self, name| match input(&n.at, name) {
            Some(_) => me.one(n, name).x,
            None => 1.0,
        };
        let more = (gap(self, "Character Spacing") - 1.0) * 0.5;
        let (word, line) = (gap(self, "Word Spacing"), gap(self, "Line Spacing"));
        let wide = match size > 0.0 {
            true => self.one(n, "Text Box Width").x / size,
            false => 0.0,
        };
        if self.choice(n, "Overflow", "overflow") != 0 {
            self.note(
                "words that would be cut or shrunk to the height of a box are set as they are",
            );
        }
        let side = self.choice(n, "Align X", "align_x");
        let level = self.choice(n, "Align Y", "align_y");
        // The letters, each once.
        let mut known: HashMap<char, Option<Rc<Geo>>> = HashMap::new();
        let mut next: HashMap<char, f64> = HashMap::new();
        for c in s.chars().filter(|c| *c != '\n') {
            known.entry(c).or_insert_with(|| {
                let made = own.as_ref().and_then(|f| f.letter(c, 12));
                let (lines, far) = made.or_else(|| ours.letter(c, 12))?;
                next.insert(c, far * if c == ' ' { word } else { 1.0 });
                let mut g = Lines::default();
                for l in lines {
                    g.n.push(l.len());
                    g.closed.push(true);
                    g.p.extend(l.iter().map(|p| p.extend(0.0) * size));
                }
                let v = vec![V::ONE; g.p.len()];
                let on = On::Point;
                g.attrs.insert(RADIUS.into(), Attr { on, v, yes: false });
                Some(Rc::new(Geo {
                    lines: g,
                    ..Geo::default()
                }))
            });
        }
        if known.values().any(Option::is_none) {
            self.note("some letters are in no font here; they were left out");
        }
        let far = |c: char| next.get(&c).map_or(0.0, |f| f + more);
        // Broken into rows, at the ends of the text and of its box.
        let (mut rows, mut wraps) = (Vec::new(), Vec::new());
        for row in s.split('\n') {
            let (mut now, mut x) = (String::new(), 0.0);
            for w in row.split_inclusive(' ') {
                let long: f64 = w.trim_end_matches(' ').chars().map(far).sum();
                if wide > 0.0 && !now.is_empty() && x + long > wide {
                    rows.push(std::mem::take(&mut now));
                    wraps.push(true);
                    x = 0.0;
                }
                now += w;
                x += w.chars().map(far).sum::<f64>();
            }
            rows.push(now);
            wraps.push(false);
        }
        let (over, under) = own.as_ref().unwrap_or(&ours).reach();
        let last = (rows.len() - 1) as f64 * line;
        let top = match level {
            1 => -over,
            2 => (last + under - over) / 2.0,
            3 => last,
            4 => last + under,
            _ => 0.0,
        };
        let mut out = Geo::default();
        let (mut row_of, mut corners) = (Vec::new(), Vec::new());
        let pivot = self.choice(n, "Pivot Point", "pivot_mode");
        for (k, row) in rows.iter().enumerate() {
            let shown = row.trim_end_matches(' ');
            let long: f64 = shown.chars().map(far).sum();
            let blanks = shown.chars().filter(|c| *c == ' ').count();
            let many = shown.chars().count();
            // What is added to each letter, and to each blank.
            let (mut x, mut each, mut stretch) = (0.0, 0.0, 0.0);
            match side {
                1 => x = (wide.max(0.0) - long) / 2.0,
                2 => x = wide.max(0.0) - long,
                3 if wraps[k] && blanks > 0 => stretch = (wide - long) / blanks as f64,
                4 if wide > 0.0 && many > 1 => each = (wide - long) / (many - 1) as f64,
                _ => {}
            }
            for c in shown.chars() {
                let to = DVec2::new(x, top - k as f64 * line) * size;
                x += far(c) + each + if c == ' ' { stretch } else { 0.0 };
                let Some(Some(g)) = known.get(&c).filter(|_| !c.is_whitespace()) else {
                    continue;
                };
                let m = DMat4::from_translation(to.extend(0.0));
                out.copies.of.push((g.clone(), m));
                row_of.push(V::splat(k as f64));
                let p = g.lines.p.iter().copied();
                let lo = p.clone().reduce(DVec3::min).unwrap_or_default();
                let hi = p.reduce(DVec3::max).unwrap_or_default();
                let at = match pivot {
                    0 => (lo + hi) / 2.0,
                    1 => DVec3::new(lo.x, hi.y, 0.0),
                    2 => DVec3::new((lo.x + hi.x) / 2.0, hi.y, 0.0),
                    3 => hi,
                    4 => lo,
                    5 => DVec3::new((lo.x + hi.x) / 2.0, lo.y, 0.0),
                    _ => DVec3::new(hi.x, lo.y, 0.0),
                };
                corners.push(at.extend(0.0));
            }
        }
        for (name, v) in [("Line", row_of), ("Pivot Point", corners)] {
            Self::put(
                &mut out,
                Part::Copies,
                &Self::mark(n, name),
                (On::Copy, v),
                false,
            );
        }
        vec![("Curve Instances", out)]
    }
}
