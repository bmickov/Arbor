//! Which deleted file became which new one.
//!
//! libgit2 compares the contents of every deleted file with those of every
//! new one, also when most are the same: a commit that only moves a folder of
//! 1,200 files took 2.6 seconds to show, and with the move staged, so did
//! every refresh. Past 1,000 files it leaves some out. So with many files,
//! they're paired in steps here, as git does: the same contents first, then
//! files that kept their name, then what's left unless that's still a lot.

use super::Result;
use git2::{Delta, Diff, DiffFindOptions, Oid};
use std::collections::{BTreeMap, HashMap, HashSet};

/// So few pairs (deleted × new files) that libgit2 may compare them all:
/// some 30 ms.
pub(crate) const FEW: usize = 10_000;
/// Comparing this many pairs takes about a third of a second.
const MANY: usize = 100_000;
/// Files with the same names are compared this many at a time.
const BATCH: usize = 100;

/// A file on one side of a comparison.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Side {
    pub path: String,
    pub id: Oid,
    pub mode: u32,
}

fn name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// The deleted and the new files in `diff`. Only plain files: links and
/// submodules are never renamed, in git either.
pub(crate) fn sides(diff: &Diff) -> (Vec<Side>, Vec<Side>) {
    sides_of(diff.deltas())
}

pub(crate) fn sides_of<'a>(deltas: impl Iterator<Item = git2::DiffDelta<'a>>) -> (Vec<Side>, Vec<Side>) {
    let side = |f: git2::DiffFile| {
        let mode = u32::from(f.mode());
        (mode & 0o170000 == 0o100000).then(|| Side { path: f.path().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default(), id: f.id(), mode })
    };
    let (mut gone, mut new) = (vec![], vec![]);
    for d in deltas {
        match d.status() {
            Delta::Deleted => gone.extend(side(d.old_file())),
            Delta::Added => new.extend(side(d.new_file())),
            _ => {}
        }
    }
    (gone, new)
}

/// Pairs of a deleted file and the new file it became. `compare` gives the
/// comparison they come from, of these paths only.
pub(crate) fn pairs<'r>(gone: Vec<Side>, new: Vec<Side>, compare: impl Fn(&[&str]) -> Result<Diff<'r>>) -> Result<Vec<(Side, Side)>> {
    let mut out = vec![];
    // The same contents. Of several, the one with the same name; both lists
    // are in order, so a folder of files that are all alike stays in order.
    let mut same: HashMap<Oid, Vec<&Side>> = HashMap::new();
    for n in &new {
        same.entry(n.id).or_default().push(n);
    }
    let mut left = vec![];
    let mut found = HashSet::new();
    for g in gone {
        match same.get_mut(&g.id).filter(|l| !l.is_empty()) {
            Some(l) => {
                let n = l.remove(l.iter().position(|n| name(&n.path) == name(&g.path)).unwrap_or(0));
                found.insert(n.path.clone());
                out.push((g, n.clone()));
            }
            None => left.push(g),
        }
    }
    let mut gone = left;
    let mut new: Vec<Side> = new.into_iter().filter(|n| !found.contains(&n.path)).collect();

    if gone.len() * new.len() > MANY {
        // Most files that move keep their name.
        let mut names: BTreeMap<String, (Vec<Side>, Vec<Side>)> = BTreeMap::new();
        for g in &gone {
            names.entry(name(&g.path).to_string()).or_default().0.push(g.clone());
        }
        for n in &new {
            if let Some(e) = names.get_mut(name(&n.path)) {
                e.1.push(n.clone());
            }
        }
        let mut batch = (vec![], vec![]);
        let mut close = vec![];
        for (_, (g, n)) in names {
            if n.is_empty() || g.len() * n.len() > MANY {
                continue;
            }
            batch.0.extend(g);
            batch.1.extend(n);
            if batch.0.len() + batch.1.len() >= BATCH {
                close.extend(similar(&batch.0, &batch.1, &compare)?);
                batch = Default::default();
            }
        }
        close.extend(similar(&batch.0, &batch.1, &compare)?);
        let was: HashSet<&str> = close.iter().map(|(g, _)| g.path.as_str()).collect();
        let is: HashSet<&str> = close.iter().map(|(_, n)| n.path.as_str()).collect();
        gone.retain(|g| !was.contains(g.path.as_str()));
        new.retain(|n| !is.contains(n.path.as_str()));
        out.extend(close);
    }
    if gone.len() * new.len() <= MANY {
        out.extend(similar(&gone, &new, &compare)?);
    }
    Ok(out)
}

/// The pairs among these that are at least half the same.
fn similar<'r>(gone: &[Side], new: &[Side], compare: &impl Fn(&[&str]) -> Result<Diff<'r>>) -> Result<Vec<(Side, Side)>> {
    if gone.is_empty() || new.is_empty() {
        return Ok(vec![]);
    }
    let paths: Vec<&str> = gone.iter().chain(new).map(|s| s.path.as_str()).collect();
    let mut diff = compare(&paths)?;
    diff.find_similar(Some(DiffFindOptions::new().renames(true).rename_limit(gone.len() + 1)))?;
    let was: HashMap<&str, &Side> = gone.iter().map(|s| (s.path.as_str(), s)).collect();
    let is: HashMap<&str, &Side> = new.iter().map(|s| (s.path.as_str(), s)).collect();
    let path = |f: git2::DiffFile| f.path().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
    let renamed = diff.deltas().filter(|d| d.status() == Delta::Renamed);
    Ok(renamed.filter_map(|d| Some(((*was.get(path(d.old_file()).as_str())?).clone(), (*is.get(path(d.new_file()).as_str())?).clone()))).collect())
}
