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

    pub fn get(&self, id: &str) -> Option<Artifact> {
        self.items.get(id).cloned()
    }
}
