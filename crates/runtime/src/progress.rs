//! Lines about how far a long job is.

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::time::Instant;

/// Says every few seconds how many pictures are made.
pub struct Teller {
    tell: fn(&str),
    what: &'static str,
    all: usize,
    begun: Instant,
    done: AtomicUsize,
    /// Milliseconds after which the last line came.
    told: AtomicU64,
}

impl std::fmt::Debug for Teller {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} {}/{}", self.what, self.done.load(Relaxed), self.all)
    }
}

impl Teller {
    pub fn new(tell: fn(&str), what: &'static str, all: usize) -> Self {
        Self {
            tell,
            what,
            all,
            begun: Instant::now(),
            done: AtomicUsize::new(0),
            told: AtomicU64::new(0),
        }
    }

    /// `n` more pictures are made; `at` is what is said about where that is.
    pub fn made(&self, n: usize, at: &str) {
        self.say(self.done.fetch_add(n, Relaxed) + n, at);
    }

    /// The next picture is begun, so those before it are made.
    pub fn next(&self) {
        self.say(self.done.fetch_add(1, Relaxed), "");
    }

    fn say(&self, done: usize, at: &str) {
        let gone = self.begun.elapsed();
        if done == 0 || gone.as_millis() as u64 <= self.told.load(Relaxed) + 5000 {
            return;
        }
        self.told.store(gone.as_millis() as u64, Relaxed);
        let gone = gone.as_secs_f64();
        let left = gone / done as f64 * self.all.saturating_sub(done) as f64;
        let (what, all) = (self.what, self.all);
        (self.tell)(&format!(
            "{what}: {done} of {all} pictures{at}, {gone:.0} s gone, about {left:.0} s left"
        ));
    }
}
