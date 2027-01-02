//! The text of a STEP file (ISO 10303-21): numbered records that refer to each other.

use std::collections::BTreeMap;

/// One value in a record.
#[derive(Debug, Clone, PartialEq)]
pub enum V {
    Ref(u64),
    Num(f64),
    Text(String),
    Word(String),
    List(Vec<V>),
    /// Left out (`$`) or worked out from others (`*`).
    None,
}

impl V {
    pub fn id(&self) -> Option<u64> {
        match self {
            V::Ref(i) => Some(*i),
            _ => None,
        }
    }

    pub fn num(&self) -> Option<f64> {
        match self {
            V::Num(x) => Some(*x),
            // A measure with its name, as `LENGTH_MEASURE(1.)`.
            V::List(l) if l.len() == 1 => l[0].num(),
            _ => None,
        }
    }

    pub fn list(&self) -> &[V] {
        match self {
            V::List(l) => l,
            _ => &[],
        }
    }

    pub fn text(&self) -> &str {
        match self {
            V::Text(s) => s,
            _ => "",
        }
    }

    pub fn word(&self) -> &str {
        match self {
            V::Word(s) => s,
            _ => "",
        }
    }

    /// True unless it is `.F.`.
    pub fn yes(&self) -> bool {
        self.word() != "F"
    }

    pub fn refs(&self) -> impl Iterator<Item = u64> + '_ {
        self.list().iter().filter_map(V::id)
    }
}

/// A record: one type with its values, or several at once.
pub type Record = Vec<(String, Vec<V>)>;

#[derive(Debug, Default)]
pub struct File {
    pub records: BTreeMap<u64, Record>,
}

impl File {
    /// The values a record has as this type.
    pub fn part(&self, id: u64, kind: &str) -> Option<&[V]> {
        (self.records.get(&id)?.iter())
            .find(|(k, _)| k == kind)
            .map(|(_, v)| v.as_slice())
    }

    /// The first type of a record and its values.
    pub fn first(&self, id: u64) -> Option<(&str, &[V])> {
        let (k, v) = self.records.get(&id)?.first()?;
        Some((k, v))
    }

    pub fn is(&self, id: u64, kind: &str) -> bool {
        self.part(id, kind).is_some()
    }

    /// Every record of a type, in the order of their numbers.
    pub fn all<'a>(&'a self, kind: &'a str) -> impl Iterator<Item = (u64, &'a [V])> + 'a {
        (self.records.iter()).filter_map(move |(id, r)| {
            let (_, v) = r.iter().find(|(k, _)| k == kind)?;
            Some((*id, v.as_slice()))
        })
    }
}

struct Reader<'a> {
    b: &'a [u8],
    at: usize,
}

/// Lists in lists, that deep.
const DEEP: usize = 40;

impl Reader<'_> {
    fn space(&mut self) {
        loop {
            match self.b.get(self.at) {
                Some(c) if c.is_ascii_whitespace() => self.at += 1,
                Some(b'/') if self.b.get(self.at + 1) == Some(&b'*') => {
                    let rest = &self.b[self.at + 2..];
                    let end = rest.windows(2).position(|w| w == b"*/");
                    self.at = end.map_or(self.b.len(), |e| self.at + e + 4);
                }
                _ => return,
            }
        }
    }

    fn peek(&mut self) -> u8 {
        self.space();
        self.b.get(self.at).copied().unwrap_or(0)
    }

    fn take(&mut self, c: u8) -> bool {
        let yes = self.peek() == c;
        self.at += usize::from(yes);
        yes
    }

    fn name(&mut self) -> String {
        self.space();
        let from = self.at;
        while (self.b.get(self.at)).is_some_and(|c| c.is_ascii_alphanumeric() || b"_!-".contains(c))
        {
            self.at += 1;
        }
        String::from_utf8_lossy(&self.b[from..self.at]).to_ascii_uppercase()
    }

    fn number(&mut self) -> Option<u64> {
        let from = self.at;
        while self.b.get(self.at).is_some_and(u8::is_ascii_digit) {
            self.at += 1;
        }
        std::str::from_utf8(&self.b[from..self.at])
            .ok()?
            .parse()
            .ok()
    }

    fn string(&mut self) -> String {
        let mut out = Vec::new();
        while let Some(&c) = self.b.get(self.at) {
            self.at += 1;
            if c == b'\'' {
                if self.b.get(self.at) != Some(&b'\'') {
                    break;
                }
                self.at += 1;
            }
            if c != b'\n' && c != b'\r' {
                out.push(c);
            }
        }
        let raw = match String::from_utf8(out) {
            Ok(s) => s,
            Err(e) => e.as_bytes().iter().map(|b| char::from(*b)).collect(),
        };
        plain(&raw)
    }

    fn values(&mut self, deep: usize) -> Option<Vec<V>> {
        let mut out = Vec::new();
        if self.take(b')') {
            return Some(out);
        }
        loop {
            out.push(self.value(deep)?);
            if self.take(b')') {
                return Some(out);
            }
            if !self.take(b',') {
                return None;
            }
        }
    }

    fn value(&mut self, deep: usize) -> Option<V> {
        if deep > DEEP {
            return None;
        }
        let c = self.peek();
        match c {
            b'#' => {
                self.at += 1;
                self.number().map(V::Ref)
            }
            b'(' => {
                self.at += 1;
                self.values(deep + 1).map(V::List)
            }
            b'\'' => {
                self.at += 1;
                Some(V::Text(self.string()))
            }
            b'"' => {
                self.at += 1;
                while self.b.get(self.at).is_some_and(|c| *c != b'"') {
                    self.at += 1;
                }
                self.at += 1;
                Some(V::None)
            }
            b'.' if self.b.get(self.at + 1).is_some_and(u8::is_ascii_alphabetic) => {
                self.at += 1;
                let w = self.name();
                self.take(b'.').then_some(V::Word(w))
            }
            b'$' | b'*' => {
                self.at += 1;
                Some(V::None)
            }
            b'+' | b'-' | b'.' | b'0'..=b'9' => {
                let from = self.at;
                while (self.b.get(self.at))
                    .is_some_and(|c| c.is_ascii_digit() || b"+-.eEdD".contains(c))
                {
                    self.at += 1;
                }
                let s = std::str::from_utf8(&self.b[from..self.at]).ok()?;
                let x: f64 = s.replace(['d', 'D'], "e").parse().ok()?;
                x.is_finite().then_some(V::Num(x))
            }
            c if c.is_ascii_alphabetic() => {
                self.name();
                self.take(b'(').then_some(())?;
                self.values(deep + 1).map(V::List)
            }
            _ => None,
        }
    }

    fn record(&mut self) -> Option<Record> {
        if !self.take(b'(') {
            let kind = self.name();
            self.take(b'(').then_some(())?;
            return Some(vec![(kind, self.values(0)?)]);
        }
        let mut out = Vec::new();
        while !self.take(b')') {
            let kind = self.name();
            if kind.is_empty() {
                return None;
            }
            self.take(b'(').then_some(())?;
            out.push((kind, self.values(0)?));
        }
        Some(out)
    }

    /// On to after the end of this record, past texts.
    fn skip(&mut self) {
        let mut text = false;
        while let Some(c) = self.b.get(self.at) {
            self.at += 1;
            match c {
                b'\'' => text = !text,
                b';' if !text => return,
                _ => {}
            }
        }
    }
}

/// A text with its letters beyond ASCII written out: `\X2\00FC\X0\`, `\X\FC`, `\S\|`.
fn plain(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find('\\') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let wide = [("\\X2\\", 4), ("\\X4\\", 8)];
        let wide = wide.iter().find(|(k, _)| rest.starts_with(k));
        if let Some((_, n)) = wide {
            let (hex, after) = rest[4..].split_once("\\X0\\").unwrap_or((&rest[4..], ""));
            let codes: Vec<u32> = (hex.as_bytes().chunks(*n))
                .filter_map(|c| u32::from_str_radix(std::str::from_utf8(c).ok()?, 16).ok())
                .collect();
            if *n == 4 {
                let units: Vec<u16> = codes.iter().map(|c| *c as u16).collect();
                out.push_str(&String::from_utf16_lossy(&units));
            } else {
                out.extend(codes.iter().filter_map(|c| char::from_u32(*c)));
            }
            rest = after;
        } else if let Some(c) =
            (rest.strip_prefix("\\X\\")).and_then(|r| u8::from_str_radix(r.get(..2)?, 16).ok())
        {
            out.push(char::from(c));
            rest = &rest[5..];
        } else if let Some(c) = rest.strip_prefix("\\S\\").and_then(|r| r.chars().next()) {
            out.push(char::from_u32(c as u32 + 128).unwrap_or(c));
            rest = &rest[3 + c.len_utf8()..];
        } else {
            out.push('\\');
            rest = rest.strip_prefix("\\\\").unwrap_or(&rest[1..]);
        }
    }
    out + rest
}

/// Reads every record. Broken ones are left out and counted.
pub fn read(bytes: &[u8]) -> Result<(File, usize), String> {
    let head = &bytes[..bytes.len().min(4096)];
    if !head.windows(12).any(|w| w == b"ISO-10303-21") {
        return Err("it does not begin like a STEP file (ISO-10303-21)".into());
    }
    let mut r = Reader { b: bytes, at: 0 };
    let (mut file, mut broken) = (File::default(), 0);
    while r.at < bytes.len() {
        if r.peek() != b'#' {
            r.skip();
            continue;
        }
        r.at += 1;
        let from = r.at;
        let got = match r.number() {
            Some(id) if r.take(b'=') => r.record().map(|x| (id, x)),
            _ => None,
        };
        match got {
            Some((id, record)) if r.take(b';') => {
                file.records.insert(id, record);
            }
            _ => {
                broken += 1;
                r.at = from;
                r.skip();
            }
        }
    }
    if file.records.is_empty() {
        return Err("it holds no records".into());
    }
    Ok((file, broken))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_records_of_every_kind() {
        let text = b"ISO-10303-21;\nHEADER;FILE_NAME('a;b','x');ENDSEC;\nDATA;\n\
            #1=CARTESIAN_POINT('it''s \\X2\\00FC\\X0\\',(1.,-2.5E-1,.5));/* ; */\n\
            #20 = ( LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.) );\n\
            #3=A(#1,$,(LENGTH_MEASURE(25.4),.T.));\n#4=B(#;\n#5=C();\nENDSEC;\nEND-ISO-10303-21;";
        let (f, broken) = read(text).unwrap();
        assert_eq!((f.records.len(), broken), (4, 1));
        let p = f.part(1, "CARTESIAN_POINT").unwrap();
        assert_eq!(p[0].text(), "it's \u{fc}");
        assert_eq!(p[1], V::List(vec![V::Num(1.0), V::Num(-0.25), V::Num(0.5)]));
        assert_eq!(f.part(20, "SI_UNIT").unwrap()[0].word(), "MILLI");
        assert_eq!(f.part(3, "A").unwrap()[2].list()[0].num(), Some(25.4));
        assert!(read(b"solid x").is_err());
    }
}
