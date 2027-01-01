//! Reading many objects on several threads.

use super::{Error, Result};
use git2::Repository;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

/// Go through `items` on a few threads, each with its own handle to the
/// repository, `block` at a time: whichever thread is done takes the next
/// block. `work` gets the blocks (numbered) as an iterator and gives back
/// what it made of each; the results come in the order of `items`.
pub(crate) fn spread<I: Sync, T: Send>(
    repo_path: &str,
    items: &[I],
    block: usize,
    work: impl Fn(&Repository, &mut dyn Iterator<Item = (usize, &[I])>) -> Result<Vec<(usize, T)>> + Sync,
) -> Result<Vec<T>> {
    let next = AtomicUsize::new(0);
    let blocks = || {
        std::iter::from_fn(|| {
            let n = next.fetch_add(1, Relaxed);
            let from = n.checked_mul(block).filter(|f| *f < items.len())?;
            Some((n, &items[from..items.len().min(from + block)]))
        })
    };
    let run = || work(&super::open_for_reading(repo_path)?, &mut blocks());
    let cpus = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1);
    let threads = cpus.min(8).min(items.len().div_ceil(block));
    let mut out = if threads <= 1 {
        run()?
    } else {
        std::thread::scope(|s| {
            let all: Vec<_> = (0..threads).map(|_| s.spawn(run)).collect();
            let mut out = vec![];
            for t in all {
                out.extend(t.join().map_err(|_| Error::Msg("Reading the repository failed.".into()))??);
            }
            Ok::<_, Error>(out)
        })?
    };
    out.sort_by_key(|(n, _)| *n);
    Ok(out.into_iter().map(|(_, t)| t).collect())
}
