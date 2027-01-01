//! Lines about how far a long job is.

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::time::Instant;

/// Says every few seconds how many pictures are made.
pub struct Teller {
    tell: fn(&str),
    what: &'static str,
    all: usize,
    /// What is counted has no meaning to anybody: shares of the whole are told.
    shares: bool,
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
            shares: false,
            begun: Instant::now(),
            done: AtomicUsize::new(0),
            told: AtomicU64::new(0),
        }
    }

    /// Of one long piece of work in `all` steps: tells how much of it is done.
    pub fn of_work(tell: fn(&str), what: &'static str, all: usize) -> Self {
        Self {
            shares: true,
            ..Self::new(tell, what, all)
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
        // Ever more seldom: whoever reads along pays for every line.
        let told = self.told.load(Relaxed);
        if done == 0 || gone.as_millis() as u64 <= told + (told / 2).max(5000) {
            return;
        }
        self.told.store(gone.as_millis() as u64, Relaxed);
        let gone = gone.as_secs_f64();
        let left = gone / done as f64 * self.all.saturating_sub(done) as f64;
        let (what, all) = (self.what, self.all);
        let far = if self.shares {
            format!("{} %", (done * 100 / all.max(1)).min(99))
        } else {
            format!("{done} of {all} pictures{at}")
        };
        (self.tell)(&format!(
            "{what}: {far}, {gone:.0} s gone, about {left:.0} s left"
        ));
    }
}
