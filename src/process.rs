//! Work shared between threads.
use std::{
    sync::atomic::{AtomicUsize, Ordering},
    thread,
};

/// The results of the work for every item, in the order of the items.
pub fn parallel<T: Sync, R: Send>(
    items: &[T],
    threads: usize,
    work: impl Fn(&T) -> R + Sync,
) -> Vec<R> {
    let next = AtomicUsize::new(0);
    let run = || {
        let mut done = Vec::new();
        while let Some((i, item)) = {
            let i = next.fetch_add(1, Ordering::Relaxed);
            items.get(i).map(|item| (i, item))
        } {
            done.push((i, work(item)));
        }
        done
    };
    let mut all: Vec<_> = thread::scope(|s| {
        let threads: Vec<_> = (0..threads.min(items.len()))
            .map(|_| s.spawn(run))
            .collect();
        let done = threads
            .into_iter()
            .flat_map(|t| t.join().expect("worker thread"));
        done.collect()
    });
    all.sort_unstable_by_key(|x| x.0);
    all.into_iter().map(|x| x.1).collect()
}
