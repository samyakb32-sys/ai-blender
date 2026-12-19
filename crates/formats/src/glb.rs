//! GLB container: 12-byte header, a JSON chunk and an optional BIN chunk, each 4-byte aligned.

const MAGIC: u32 = 0x4654_6C67; // "glTF"
const CHUNK_JSON: u32 = 0x4E4F_534A;
const CHUNK_BIN: u32 = 0x004E_4942;

/// Pack a glTF JSON document and binary buffer into GLB bytes.
pub fn write(json: &[u8], bin: &[u8]) -> Vec<u8> {
    let pad = |n: usize| (4 - n % 4) % 4;
    let json_len = json.len() + pad(json.len());
    let bin_len = bin.len() + pad(bin.len());
    let total = 12 + 8 + json_len + if bin.is_empty() { 0 } else { 8 + bin_len };
    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(&MAGIC.to_le_bytes());
    out.extend_from_slice(&2u32.to_le_bytes());
    out.extend_from_slice(&(total as u32).to_le_bytes());
    out.extend_from_slice(&(json_len as u32).to_le_bytes());
    out.extend_from_slice(&CHUNK_JSON.to_le_bytes());
    out.extend_from_slice(json);
    out.resize(out.len() + pad(json.len()), b' ');
    if !bin.is_empty() {
        out.extend_from_slice(&(bin_len as u32).to_le_bytes());
        out.extend_from_slice(&CHUNK_BIN.to_le_bytes());
        out.extend_from_slice(bin);
        out.resize(out.len() + pad(bin.len()), 0);
    }
    out
}

/// Split GLB bytes into the JSON chunk and BIN chunk (empty if absent).
pub fn read(bytes: &[u8]) -> Result<(&[u8], &[u8]), String> {
    let u32_at = |o: usize| -> Result<u32, String> {
        bytes
            .get(o..o + 4)
            .map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
            .ok_or_else(|| "truncated GLB".to_owned())
    };
    if u32_at(0)? != MAGIC || u32_at(4)? != 2 {
        return Err("not a glTF 2.0 binary".into());
    }
    if u32_at(8)? as usize != bytes.len() {
        return Err("GLB length field does not match file size".into());
    }
    let json_len = u32_at(12)? as usize;
    if u32_at(16)? != CHUNK_JSON {
        return Err("first chunk is not JSON".into());
    }
    let json = bytes.get(20..20 + json_len).ok_or("truncated JSON chunk")?;
    let mut bin: &[u8] = &[];
    let next = 20 + json_len;
    if next < bytes.len() {
        let bin_len = u32_at(next)? as usize;
        if u32_at(next + 4)? != CHUNK_BIN {
            return Err("second chunk is not BIN".into());
        }
        bin = bytes
            .get(next + 8..next + 8 + bin_len)
            .ok_or("truncated BIN chunk")?;
    }
    Ok((json, bin))
}
