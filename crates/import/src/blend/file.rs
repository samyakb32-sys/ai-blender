//! The container of a `.blend` file. It holds blocks of memory as they were, and a list of all
//! structures with the names, types and places of their fields. Everything here is read by
//! those names, so one reader does for files of all versions.

use std::collections::{HashMap, HashSet};
use std::io::Read;

/// Most bytes a packed file may unpack to.
const MOST: u64 = 4 << 30;
/// Most entries followed in one list.
const LONGEST: usize = 4_000_000;

struct Block {
    code: [u8; 4],
    what: usize,
    start: usize,
    len: usize,
    count: usize,
    /// The block of the thing with a name it belongs to.
    owner: usize,
}

struct Field {
    at: usize,
    kind: usize,
    pointer: bool,
    count: usize,
}

struct Struct {
    kind: usize,
    fields: HashMap<String, Field>,
}

pub struct File {
    /// 402 for 4.2.
    pub version: u32,
    bytes: Vec<u8>,
    big: bool,
    /// Bytes of a pointer.
    wide: usize,
    blocks: Vec<Block>,
    types: Vec<String>,
    sizes: Vec<usize>,
    structs: Vec<Struct>,
    of_type: HashMap<usize, usize>,
    /// Named things by where they were in memory, and all else by owner too.
    named: HashMap<u64, usize>,
    inner: HashMap<(usize, u64), usize>,
    any: HashMap<u64, usize>,
}

/// A structure in the file.
#[derive(Clone, Copy)]
pub struct At<'a> {
    file: &'a File,
    what: usize,
    pos: usize,
    owner: usize,
}

/// A structure in the file without the file, to remember which one it was.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Place {
    what: usize,
    pos: usize,
    owner: usize,
}

fn unpack(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let done = if bytes.starts_with(&[0x1f, 0x8b]) {
        flate2::read::MultiGzDecoder::new(bytes)
            .take(MOST)
            .read_to_end(&mut out)
            .map(|_| ())
            .map_err(|e| e.to_string())
    } else {
        zstd(bytes, &mut out)
    };
    done.map_err(|e| format!("it is packed and cannot be unpacked: {e}"))?;
    if out.len() as u64 >= MOST {
        return Err("it is too large".into());
    }
    Ok(out)
}

/// Frames one after the other, with a table of them in one that is skipped.
fn zstd(mut bytes: &[u8], out: &mut Vec<u8>) -> Result<(), String> {
    while bytes.len() >= 8 {
        let word = |i: usize| u32::from_le_bytes([0, 1, 2, 3].map(|k| bytes[i + k]));
        if word(0) & 0xffff_fff0 == 0x184d_2a50 {
            let next = 8 + word(4) as usize;
            bytes = bytes.get(next..).unwrap_or_default();
            continue;
        }
        let mut frame =
            ruzstd::decoding::StreamingDecoder::new(&mut bytes).map_err(|e| e.to_string())?;
        let left = MOST - (out.len() as u64).min(MOST);
        let read = frame.by_ref().take(left).read_to_end(out);
        read.map_err(|e| e.to_string())?;
        if out.len() as u64 >= MOST {
            break;
        }
    }
    Ok(())
}

/// The name of a field without its stars and sizes, whether it is a pointer, and how many
/// there are.
fn field_name(s: &str) -> (String, bool, usize) {
    let pointer = s.starts_with('*') || s.starts_with('(');
    let mut parts = s.split('[');
    let name = parts.next().unwrap_or("");
    let name: String = name
        .chars()
        .filter(|c| c.is_alphanumeric() || *c == '_')
        .collect();
    let count = parts
        .filter_map(|p| p.trim_end_matches(']').parse::<usize>().ok())
        .fold(1usize, |a, b| a.saturating_mul(b));
    (name, pointer, count)
}

/// Reads the list of structures.
struct Words<'a> {
    b: &'a [u8],
    at: usize,
    big: bool,
}

impl Words<'_> {
    fn tag(&mut self, t: &[u8]) -> Option<()> {
        self.at = self.at.next_multiple_of(4);
        (self.b.get(self.at..self.at + 4)? == t).then_some(())?;
        self.at += 4;
        Some(())
    }
    fn int(&mut self) -> Option<usize> {
        let b: [u8; 4] = self.b.get(self.at..self.at + 4)?.try_into().ok()?;
        self.at += 4;
        let v = if self.big {
            u32::from_be_bytes(b)
        } else {
            u32::from_le_bytes(b)
        };
        (v < 1 << 24).then_some(v as usize)
    }
    fn short(&mut self) -> Option<usize> {
        let b: [u8; 2] = self.b.get(self.at..self.at + 2)?.try_into().ok()?;
        self.at += 2;
        Some(usize::from(if self.big {
            u16::from_be_bytes(b)
        } else {
            u16::from_le_bytes(b)
        }))
    }
    fn names(&mut self) -> Option<Vec<String>> {
        let n = self.int()?;
        let mut out = Vec::new();
        for _ in 0..n {
            let rest = self.b.get(self.at..)?;
            let end = rest.iter().position(|c| *c == 0)?;
            out.push(String::from_utf8_lossy(&rest[..end]).into_owned());
            self.at += end + 1;
        }
        Some(out)
    }
}

impl File {
    pub fn open(bytes: &[u8]) -> Result<File, String> {
        let bytes = if bytes.starts_with(b"BLENDER") {
            bytes.to_vec()
        } else {
            unpack(bytes)?
        };
        if !bytes.starts_with(b"BLENDER") || bytes.len() < 17 {
            return Err("it is not a .blend file".into());
        }
        // "BLENDER-v402": pointers of eight bytes, small end first. "BLENDER17-01v0500" is the
        // same with a longer head and longer blocks.
        let long = bytes[7].is_ascii_digit();
        let digits = |r: std::ops::Range<usize>| -> Option<u32> {
            std::str::from_utf8(&bytes[r]).ok()?.parse().ok()
        };
        let (start, wide, big, version) = if long {
            let head = digits(7..9).unwrap_or(17) as usize;
            if digits(10..12) != Some(1) {
                return Err("its layout is newer than this reader".into());
            }
            (head, 8, bytes[12] == b'V', digits(13..17))
        } else {
            let wide = if bytes[7] == b'_' { 4 } else { 8 };
            (12, wide, bytes[8] == b'V', digits(9..12))
        };
        let Some(version) = version else {
            return Err("its version cannot be read".into());
        };
        let mut file = File {
            version,
            bytes,
            big,
            wide,
            blocks: Vec::new(),
            types: Vec::new(),
            sizes: Vec::new(),
            structs: Vec::new(),
            of_type: HashMap::new(),
            named: HashMap::new(),
            inner: HashMap::new(),
            any: HashMap::new(),
        };
        file.find_blocks(start, long)?;
        file.read_structs()
            .ok_or("the description of its contents is damaged")?;
        Ok(file)
    }

    fn find_blocks(&mut self, mut at: usize, long: bool) -> Result<(), String> {
        let head = match (long, self.wide) {
            (true, _) => 32,
            (_, 8) => 24,
            _ => 20,
        };
        let mut owner = usize::MAX;
        let mut ended = false;
        while at + head <= self.bytes.len() {
            let code: [u8; 4] = [0, 1, 2, 3].map(|k| self.bytes[at + k]);
            if &code == b"ENDB" {
                ended = true;
                break;
            }
            let int = |o| self.uint(at + o, 4);
            let (what, old, len, count) = if long {
                let (len, count) = (self.uint(at + 16, 8), self.uint(at + 24, 8));
                (int(4), self.uint(at + 8, 8), len, count)
            } else {
                let w = self.wide;
                (int(8 + w), self.uint(at + 8, w), int(4), int(12 + w))
            };
            let start = at + head;
            let end = start as u64 + len.min(MOST);
            if end > self.bytes.len() as u64 {
                break;
            }
            let i = self.blocks.len();
            let data = &code == b"DATA";
            if !data {
                owner = i;
                self.named.entry(old).or_insert(i);
            } else {
                self.inner.entry((owner, old)).or_insert(i);
                self.any.entry(old).or_insert(i);
            }
            self.blocks.push(Block {
                code,
                what: what as usize,
                start,
                len: len as usize,
                count: count.min(len.max(1)) as usize,
                owner,
            });
            at = end as usize;
        }
        // Without its end it was not saved whole.
        if !ended {
            return Err("it is cut off".into());
        }
        Ok(())
    }

    fn read_structs(&mut self) -> Option<()> {
        let dna = self.blocks.iter().find(|b| &b.code == b"DNA1")?;
        let body = self.bytes.get(dna.start..dna.start + dna.len)?.to_vec();
        let mut w = Words {
            b: &body,
            at: 0,
            big: self.big,
        };
        w.tag(b"SDNA")?;
        w.tag(b"NAME")?;
        let names: Vec<_> = w.names()?.iter().map(|n| field_name(n)).collect();
        w.tag(b"TYPE")?;
        self.types = w.names()?;
        w.tag(b"TLEN")?;
        let sizes = self.types.iter().map(|_| w.short());
        self.sizes = sizes.collect::<Option<_>>()?;
        w.tag(b"STRC")?;
        for _ in 0..w.int()? {
            let (kind, n) = (w.short()?, w.short()?);
            let mut fields = HashMap::new();
            let mut at = 0;
            for _ in 0..n {
                let (t, name) = (w.short()?, w.short()?);
                let (name, pointer, count) = names.get(name)?.clone();
                let one = if pointer {
                    self.wide
                } else {
                    *self.sizes.get(t)?
                };
                let field = Field {
                    at,
                    kind: t,
                    pointer,
                    count,
                };
                at += one.saturating_mul(count);
                fields.insert(name, field);
            }
            self.of_type.insert(kind, self.structs.len());
            self.structs.push(Struct { kind, fields });
        }
        Some(())
    }

    /// A number without a sign, or 0 past the end.
    fn uint(&self, at: usize, n: usize) -> u64 {
        let Some(b) = self.bytes.get(at..at + n) else {
            return 0;
        };
        let add = |v: u64, b: &u8| v << 8 | u64::from(*b);
        if self.big {
            b.iter().fold(0, add)
        } else {
            b.iter().rev().fold(0, add)
        }
    }

    fn number(&self, at: usize, kind: &str) -> f64 {
        let u = |n| self.uint(at, n);
        match kind {
            "float" => f64::from(f32::from_bits(u(4) as u32)),
            "double" => f64::from_bits(u(8)),
            "char" | "uchar" | "bool" => u(1) as f64,
            "int8_t" => f64::from(u(1) as u8 as i8),
            "short" => f64::from(u(2) as u16 as i16),
            "ushort" => u(2) as f64,
            "int" | "long" => f64::from(u(4) as u32 as i32),
            "uint" | "ulong" | "uint32_t" => u(4) as f64,
            "int64_t" => u(8) as i64 as f64,
            "uint64_t" => u(8) as f64,
            _ => 0.0,
        }
    }

    fn block_at(&self, i: usize, k: usize) -> Option<At<'_>> {
        let b = &self.blocks[i];
        let size = *self.sizes.get(self.structs.get(b.what)?.kind)?;
        (k < b.count && (k + 1) * size <= b.len).then_some(At {
            file: self,
            what: b.what,
            pos: b.start + k * size,
            owner: b.owner,
        })
    }

    /// All things with a name of one kind, by its two letters.
    pub fn all(&self, code: &[u8; 2]) -> Vec<At<'_>> {
        let is = |b: &&(usize, &Block)| b.1.code[..2] == code[..] && b.1.code[2..] == [0, 0];
        let blocks: Vec<_> = self.blocks.iter().enumerate().collect();
        let found = blocks.iter().filter(is);
        found.filter_map(|(i, _)| self.block_at(*i, 0)).collect()
    }

    /// What there is once in a file: which scene is open.
    pub fn open_scene(&self) -> Option<At<'_>> {
        let glob = self.blocks.iter().position(|b| &b.code == b"GLOB");
        let open = glob
            .and_then(|i| self.block_at(i, 0))
            .and_then(|g| g.go("curscene"))
            .filter(|s| s.is("Scene"));
        open.or_else(|| self.all(b"SC").first().copied())
    }

    /// The same place, for as long as the file is there.
    pub fn again(&self, at: &At) -> At<'_> {
        At {
            file: self,
            what: at.what,
            pos: at.pos,
            owner: at.owner,
        }
    }

    pub fn at(&self, p: Place) -> At<'_> {
        At {
            file: self,
            what: p.what,
            pos: p.pos,
            owner: p.owner,
        }
    }

    fn find(&self, owner: usize, old: u64) -> Option<usize> {
        if old == 0 {
            return None;
        }
        let own = self.inner.get(&(owner, old));
        own.or_else(|| self.named.get(&old))
            .or_else(|| self.any.get(&old))
            .copied()
    }
}

impl<'a> At<'a> {
    fn field(&self, name: &str) -> Option<&'a Field> {
        self.file.structs[self.what].fields.get(name)
    }

    pub fn has(&self, name: &str) -> bool {
        self.field(name).is_some()
    }

    pub fn is(&self, name: &str) -> bool {
        self.kind() == name
    }

    pub fn kind(&self) -> &'a str {
        &self.file.types[self.file.structs[self.what].kind]
    }

    /// Two of the same place are the same thing.
    pub fn id(&self) -> usize {
        self.pos
    }

    pub fn place(&self) -> Place {
        Place {
            what: self.what,
            pos: self.pos,
            owner: self.owner,
        }
    }

    /// Of the Blender that made the file: 402 for 4.2.
    pub fn version(&self) -> u32 {
        self.file.version
    }

    /// Element `i` of a field of numbers; 0 if this version has no such field.
    pub fn nth(&self, name: &str, i: usize) -> f64 {
        let Some(f) = self.field(name).filter(|f| !f.pointer && i < f.count) else {
            return 0.0;
        };
        let size = self.file.sizes[f.kind];
        let at = self.pos + f.at + i * size;
        self.file.number(at, &self.file.types[f.kind])
    }

    pub fn f(&self, name: &str) -> f64 {
        self.nth(name, 0)
    }

    pub fn n(&self, name: &str) -> i64 {
        self.nth(name, 0) as i64
    }

    pub fn v<const N: usize>(&self, name: &str) -> [f64; N] {
        std::array::from_fn(|i| self.nth(name, i))
    }

    /// Text in the structure itself.
    pub fn s(&self, name: &str) -> String {
        let Some(f) = self.field(name).filter(|f| !f.pointer) else {
            return String::new();
        };
        let b = self.file.bytes.get(self.pos + f.at..).unwrap_or_default();
        let b = &b[..f.count.min(b.len())];
        let end = b.iter().position(|c| *c == 0).unwrap_or(b.len());
        String::from_utf8_lossy(&b[..end]).into_owned()
    }

    /// The name of a thing, without the two letters of its kind.
    pub fn name(&self) -> String {
        let id = self.sub("id").map(|i| i.s("name"));
        let name = id.unwrap_or_else(|| self.s("name"));
        if self.has("id") {
            name.chars().skip(2).collect()
        } else {
            name
        }
    }

    /// A structure inside this one.
    pub fn sub(&self, name: &str) -> Option<At<'a>> {
        let f = self.field(name).filter(|f| !f.pointer)?;
        Some(At {
            what: *self.file.of_type.get(&f.kind)?,
            pos: self.pos + f.at,
            ..*self
        })
    }

    /// This and the structures of its kind right behind it.
    pub fn next_to(&self, n: usize) -> Vec<At<'a>> {
        let size = self.file.sizes[self.file.structs[self.what].kind];
        let at = |k: usize| At {
            pos: self.pos + k * size,
            ..*self
        };
        (0..n).map(at).collect()
    }

    pub fn pointer(&self, name: &str) -> u64 {
        let of = self.field(name).filter(|f| f.pointer);
        of.map_or(0, |f| self.file.uint(self.pos + f.at, self.file.wide))
    }

    fn to(&self, old: u64) -> Option<At<'a>> {
        let i = self.file.find(self.owner, old)?;
        self.file.block_at(i, 0)
    }

    /// What a pointer leads to.
    pub fn go(&self, name: &str) -> Option<At<'a>> {
        self.to(self.pointer(name))
    }

    /// The same, with the structure that the field says it is: blocks of plain data do not say.
    pub fn go_typed(&self, name: &str, kind: &str) -> Option<At<'a>> {
        self.many(name, kind, 1).into_iter().next()
    }

    /// `n` structures one after the other behind a pointer.
    pub fn many(&self, name: &str, kind: &str, n: usize) -> Vec<At<'a>> {
        let f = self.file;
        let Some(i) = f.find(self.owner, self.pointer(name)) else {
            return Vec::new();
        };
        let Some(t) = f.types.iter().position(|t| t == kind) else {
            return Vec::new();
        };
        let (Some(&what), size) = (f.of_type.get(&t), f.sizes[t].max(1)) else {
            return Vec::new();
        };
        let b = &f.blocks[i];
        let at = |k: usize| At {
            file: f,
            what,
            pos: b.start + k * size,
            owner: b.owner,
        };
        (0..n.min(b.len / size)).map(at).collect()
    }

    /// What `n` pointers behind a pointer lead to.
    pub fn row(&self, name: &str, n: usize) -> Vec<Option<At<'a>>> {
        let f = self.file;
        let Some(i) = f.find(self.owner, self.pointer(name)) else {
            return Vec::new();
        };
        let b = &f.blocks[i];
        let n = n.min(b.len / f.wide);
        let old = |k| f.uint(b.start + k * f.wide, f.wide);
        (0..n).map(|k| self.to(old(k))).collect()
    }

    /// The bytes behind a pointer.
    pub fn bytes(&self, name: &str) -> Option<&'a [u8]> {
        let i = self.file.find(self.owner, self.pointer(name))?;
        let b = &self.file.blocks[i];
        self.file.bytes.get(b.start..b.start + b.len)
    }

    /// Text behind a pointer.
    pub fn text(&self, name: &str) -> String {
        let b = self.bytes(name).unwrap_or_default();
        let end = b.iter().position(|c| *c == 0).unwrap_or(b.len());
        String::from_utf8_lossy(&b[..end]).into_owned()
    }

    /// Numbers behind a pointer.
    pub fn numbers(&self, name: &str, kind: &str) -> Vec<f64> {
        let size = match kind {
            "char" | "uchar" | "bool" | "int8_t" => 1,
            "short" | "ushort" => 2,
            "double" | "int64_t" | "uint64_t" => 8,
            _ => 4,
        };
        let f = self.file;
        let Some(i) = f.find(self.owner, self.pointer(name)) else {
            return Vec::new();
        };
        let b = &f.blocks[i];
        let at = |k| f.number(b.start + k * size, kind);
        (0..b.len / size).map(at).collect()
    }

    /// A chain of structures, each with a pointer to the `next`.
    pub fn list(&self, name: &str) -> Vec<At<'a>> {
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        let mut next = self.sub(name).and_then(|l| l.go("first"));
        while let Some(a) = next.filter(|a| seen.insert(a.pos) && out.len() < LONGEST) {
            out.push(a);
            // Things that begin with another structure have it there: modifiers, layers.
            let inner = || {
                ["modifier", "base"]
                    .iter()
                    .find_map(|n| a.sub(n)?.go("next"))
            };
            next = a.go("next").or_else(inner);
        }
        out
    }
}
