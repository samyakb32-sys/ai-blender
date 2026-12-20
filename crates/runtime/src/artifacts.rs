//! In-memory, content-addressed artifact store with a byte budget.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

#[derive(Debug, Clone)]
pub struct Artifact {
    pub id: String,
    pub mime: String,
    pub bytes: Arc<Vec<u8>>,
}

pub struct ArtifactStore {
    max_bytes: usize,
    used: usize,
    items: HashMap<String, Artifact>,
    order: VecDeque<String>,
}

impl ArtifactStore {
    pub fn new(max_bytes: usize) -> Self {
        Self {
            max_bytes,
            used: 0,
            items: HashMap::new(),
            order: VecDeque::new(),
        }
    }

    /// Store bytes and return their immutable ID (`art_` + 128-bit BLAKE3 hex).
    pub fn insert(&mut self, bytes: Vec<u8>, mime: &str) -> String {
        let id = format!("art_{}", &blake3::hash(&bytes).to_hex()[..32]);
        if self.items.contains_key(&id) {
            return id;
        }
        self.used += bytes.len();
        self.items.insert(
            id.clone(),
            Artifact {
                id: id.clone(),
                mime: mime.to_owned(),
                bytes: Arc::new(bytes),
            },
        );
        self.order.push_back(id.clone());
        while self.used > self.max_bytes && self.order.len() > 1 {
            if let Some(old) = self.order.pop_front() {
                if let Some(a) = self.items.remove(&old) {
                    self.used -= a.bytes.len();
                }
            }
        }
        id
    }

    /// Look up by full ID, or by a unique prefix of at least [`MIN_PREFIX`] characters
    /// (as in `art_` plus 12 hex digits, the short handles agent front ends show).
    pub fn get(&self, id: &str) -> Option<Artifact> {
        if let Some(a) = self.items.get(id) {
            return Some(a.clone());
        }
        if id.len() < MIN_PREFIX {
            return None;
        }
        let mut hits = self.items.values().filter(|a| a.id.starts_with(id));
        match (hits.next(), hits.next()) {
            (Some(a), None) => Some(a.clone()),
            _ => None, // missing or ambiguous
        }
    }
}

/// Shortest artifact ID prefix accepted by [`ArtifactStore::get`]: `art_` plus 8 hex digits.
pub const MIN_PREFIX: usize = 12;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefixes_resolve_when_unique() {
        let mut s = ArtifactStore::new(1 << 20);
        let a = s.insert(b"one".to_vec(), "text/plain");
        let b = s.insert(b"two".to_vec(), "text/plain");
        assert_eq!(s.get(&a[..16]).unwrap().id, a);
        assert_eq!(s.get(&b[..12]).unwrap().id, b);
        assert!(s.get(&a[..11]).is_none(), "too short");
        assert!(s.get("art_").is_none());
        assert!(s.get("art_zzzzzzzzzzzz").is_none());
    }
}
