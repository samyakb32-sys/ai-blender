//! Data-parallel loops on scoped threads.

use std::sync::Mutex;

fn threads() -> usize {
    std::thread::available_parallelism()
        .map_or(1, |t| t.get())
        .clamp(1, 16)
}

/// Run `f` on every element; threads take the next few when they are done with theirs.
pub fn for_each<T: Send>(items: &mut [T], f: impl Fn(&mut T) + Sync) {
    let n = threads().min(items.len());
    if n <= 1 {
        items.iter_mut().for_each(f);
        return;
    }
    // One at a time unless there are very many, which would have the threads wait for each other.
    let few = (items.len() / (n * 128)).max(1);
    let next = Mutex::new(items.chunks_mut(few));
    std::thread::scope(|sc| {
        for _ in 0..n {
            sc.spawn(|| loop {
                let item = next.lock().unwrap_or_else(|e| e.into_inner()).next();
                match item {
                    Some(few) => few.iter_mut().for_each(&f),
                    None => break,
                }
            });
        }
    });
}

/// `f(0..n)` in order, computed in small chunks so uneven work spreads over the threads.
pub fn map<T: Send + Clone + Default>(n: usize, f: impl Fn(usize) -> T + Sync) -> Vec<T> {
    let mut out = vec![T::default(); n];
    let size = n.div_ceil(threads() * 16).max(1);
    let mut chunks: Vec<(usize, &mut [T])> = out.chunks_mut(size).enumerate().collect();
    for_each(&mut chunks, |(c, part)| {
        for (k, v) in part.iter_mut().enumerate() {
            *v = f(*c * size + k);
        }
    });
    out
}
