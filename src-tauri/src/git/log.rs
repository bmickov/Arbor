//! Commit history with a lane-based graph, commit details and file history.

use super::{oid, open, short, Result};
use git2::{Oid, Repository};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct RefLabel {
    /// head | local | remote | tag
    pub kind: &'static str,
    pub name: String,
}

/// One row of the graph. `segs` are line segments: [fromLane, toLane, part, color]
/// where part 0 = full row height, 1 = top half (into the node row's middle),
/// 2 = bottom half (out of the middle).
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct GraphRow {
    pub col: u16,
    pub color: u16,
    pub width: u16,
    pub segs: Vec<[u16; 4]>,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct CommitRow {
    pub oid: String,
    pub short: String,
    pub summary: String,
    pub author: String,
    pub email: String,
    pub time: i64,
    pub parents: Vec<String>,
    pub refs: Vec<RefLabel>,
    pub graph: GraphRow,
}

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Log {
    pub rows: Vec<CommitRow>,
    /// More commits exist beyond the limit.
    pub more: bool,
}

pub fn ref_labels(repo: &Repository) -> Result<HashMap<Oid, Vec<RefLabel>>> {
    let mut map: HashMap<Oid, Vec<RefLabel>> = HashMap::new();
    let head_branch = super::head_branch(repo);
    let detached = repo.head_detached().unwrap_or(false);
    if detached {
        if let Some(h) = super::head_oid(repo) {
            map.entry(h).or_default().push(RefLabel { kind: "head", name: "HEAD".into() });
        }
    }
    for r in repo.references()? {
        let r = r?;
        let Ok(name) = r.name() else { continue };
        let (kind, short_name) = if let Some(n) = name.strip_prefix("refs/heads/") {
            (if Some(n) == head_branch.as_deref() && !detached { "head" } else { "local" }, n)
        } else if let Some(n) = name.strip_prefix("refs/remotes/") {
            if n.ends_with("/HEAD") {
                continue;
            }
            ("remote", n)
        } else if let Some(n) = name.strip_prefix("refs/tags/") {
            ("tag", n)
        } else {
            continue;
        };
        let Ok(c) = r.peel_to_commit() else { continue };
        map.entry(c.id()).or_default().push(RefLabel { kind, name: short_name.to_string() });
    }
    for v in map.values_mut() {
        v.sort_by_key(|l| match l.kind {
            "head" => 0,
            "local" => 1,
            "remote" => 2,
            _ => 3,
        });
    }
    Ok(map)
}

/// How many lanes of the graph are sent (History draws up to 14).
pub const GRAPH_LANES: u16 = 16;

/// How many colours lines have. The first is the current branch's, here as in
/// the sidebar.
const COLORS: u16 = 8;

/// The lines of the graph, and what colour each has. A line's colour comes
/// from the branch it's of (or the commit it starts at) rather than from how
/// many lines came before it, so a branch keeps its colour when others gain
/// commits, come or go.
struct Lanes<'a> {
    lanes: Vec<Option<(Oid, u16)>>,
    head: Option<Oid>,
    labels: &'a HashMap<Oid, Vec<RefLabel>>,
}

impl<'a> Lanes<'a> {
    fn new(head: Option<Oid>, labels: &'a HashMap<Oid, Vec<RefLabel>>) -> Self {
        Lanes { lanes: vec![], head, labels }
    }
    fn find(&self, id: Oid) -> Option<usize> {
        self.lanes.iter().position(|l| l.map(|(o, _)| o) == Some(id))
    }
    fn free(&mut self) -> usize {
        match self.lanes.iter().position(|l| l.is_none()) {
            Some(i) => i,
            None => {
                self.lanes.push(None);
                self.lanes.len() - 1
            }
        }
    }
    /// The colour of a line that starts at `id`: always the same for a
    /// branch, unless a line beside it has it already.
    fn color(&self, id: Oid) -> u16 {
        // "origin/fix" is "fix", wherever it is on its way.
        let name = self.labels.get(&id).and_then(|l| l.iter().find(|l| l.kind != "tag")).map(|l| match l.kind {
            "remote" => l.name.split_once('/').map_or(l.name.as_str(), |(_, n)| n),
            _ => l.name.as_str(),
        });
        // FNV-1a: spreads short names well, and gives the same answer every time.
        let seed = name.map_or(id.as_bytes(), str::as_bytes).iter().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3));
        let first = (seed % u64::from(COLORS - 1)) as u16;
        let taken = |c: u16| self.lanes.iter().flatten().any(|(_, x)| *x == c);
        (0..COLORS - 1).map(|i| 1 + (first + i) % (COLORS - 1)).find(|&c| !taken(c)).unwrap_or(1 + first)
    }

    fn row(&mut self, id: Oid, parents: &[Oid]) -> GraphRow {
        let mut segs: Vec<[u16; 4]> = vec![];
        let existing = self.find(id);
        let col = existing.unwrap_or_else(|| self.free());
        // The colour of the line coming in, which the current branch's own
        // commits (HEAD, and back from it) change to theirs.
        let incoming = existing.and_then(|c| self.lanes[c]).map(|(_, c)| c);
        let ours = self.head == Some(id) || self.lanes.iter().flatten().any(|(o, c)| *o == id && *c == 0);
        let color = if ours { 0 } else { incoming.unwrap_or_else(|| self.color(id)) };
        // Other lanes that were also waiting for this commit join it here.
        for j in 0..self.lanes.len() {
            if j != col {
                if let Some((o, c)) = self.lanes[j] {
                    if o == id {
                        segs.push([j as u16, col as u16, 1, c]);
                        self.lanes[j] = None;
                    }
                }
            }
        }
        for (j, lane) in self.lanes.iter().enumerate() {
            if j != col {
                if let Some((_, c)) = lane {
                    segs.push([j as u16, j as u16, 0, *c]);
                }
            }
        }
        if let Some(c) = incoming {
            segs.push([col as u16, col as u16, 1, c]);
        }
        if col < self.lanes.len() {
            self.lanes[col] = None;
        }
        for (i, p) in parents.iter().enumerate() {
            match self.find(*p) {
                // The first parent is already awaited by a lane to the right:
                // carry on straight down here and let that lane bend in when
                // the parent comes (git's "|/"), rather than bending this
                // commit's line out to the right.
                Some(k) if i == 0 && k > col => {
                    if col >= self.lanes.len() {
                        self.lanes.resize(col + 1, None);
                    }
                    self.lanes[col] = Some((*p, color));
                    segs.push([col as u16, col as u16, 2, color]);
                }
                Some(k) => {
                    // Joining a lane that already exists: the curve belongs
                    // to this commit's branch, so it keeps this commit's colour.
                    segs.push([col as u16, k as u16, 2, color]);
                    // From where the current branch's line joins it, it's
                    // the current branch's.
                    if i == 0 && color == 0 {
                        self.lanes[k] = Some((*p, 0));
                    }
                }
                None => {
                    let (k, c) = if i == 0 {
                        if col >= self.lanes.len() {
                            self.lanes.resize(col + 1, None);
                        }
                        (col, color)
                    } else {
                        (self.free(), self.color(*p))
                    };
                    self.lanes[k] = Some((*p, c));
                    segs.push([col as u16, k as u16, 2, c]);
                }
            }
        }
        while matches!(self.lanes.last(), Some(None)) {
            self.lanes.pop();
        }
        let width = segs.iter().map(|s| s[0].max(s[1])).max().unwrap_or(0).max(col as u16) + 1;
        // History draws the first lanes only; a big project's history can run
        // over a hundred wide (git's own does), and every row would carry them
        // all. Lines wholly past GRAPH_LANES are left out; one crossing it
        // keeps its end there, so it's drawn running off the edge.
        segs.retain_mut(|s| {
            if s[0] >= GRAPH_LANES && s[1] >= GRAPH_LANES {
                return false;
            }
            s[0] = s[0].min(GRAPH_LANES);
            s[1] = s[1].min(GRAPH_LANES);
            true
        });
        GraphRow { col: col as u16, color, width, segs }
    }
}

/// A lazy walk of the commits reachable from some tips, newest commit date
/// first. libgit2's own revwalk reads the entire history before returning
/// anything as soon as any sort order is asked for (even date order), which
/// costs a quarter of a second per 40,000 commits.
pub struct DateWalk<'r> {
    repo: &'r Repository,
    heap: std::collections::BinaryHeap<(i64, std::cmp::Reverse<u64>, Oid)>,
    /// The commits come across so far, with their trees (None: not there).
    seen: HashMap<Oid, Option<Oid>>,
    seq: u64,
}

impl<'r> DateWalk<'r> {
    pub fn new(repo: &'r Repository) -> Self {
        DateWalk { repo, heap: Default::default(), seen: Default::default(), seq: 0 }
    }

    /// Start from a commit (or anything that peels to one; others are ignored).
    pub fn push(&mut self, id: Oid) {
        let Ok(c) = self.repo.find_object(id, None).and_then(|o| o.peel_to_commit()) else { return };
        if self.seen.insert(c.id(), Some(c.tree_id())).is_none() {
            self.seq += 1;
            self.heap.push((c.time().seconds(), std::cmp::Reverse(self.seq), c.id()));
        }
    }

    /// Whether a commit, made at `time`, is reachable from where the walk
    /// started. It reads on only as far as that takes: a commit turns up no
    /// later than its own date, with a week of slack for clocks that
    /// disagree.
    pub fn reaches(&mut self, id: Oid, time: i64) -> bool {
        while !self.seen.contains_key(&id) {
            if !self.heap.peek().is_some_and(|(at, ..)| *at >= time.saturating_sub(7 * 86400)) {
                return false;
            }
            self.next();
        }
        true
    }

    pub fn from_head(mut self) -> Self {
        if let Some(h) = super::head_oid(self.repo) {
            self.push(h);
        }
        self
    }

    /// Start from HEAD and every branch, remote branch and tag.
    pub fn push_all(&mut self) -> Result<()> {
        if let Ok(h) = self.repo.head() {
            if let Some(t) = h.target() {
                self.push(t);
            }
        }
        for r in self.repo.references()?.flatten() {
            let name = r.name().unwrap_or("");
            if name.starts_with("refs/heads/") || name.starts_with("refs/remotes/") || name.starts_with("refs/tags/") {
                if let Some(t) = r.resolve().ok().and_then(|r| r.target()) {
                    self.push(t);
                }
            }
        }
        Ok(())
    }
}

impl<'r> Iterator for DateWalk<'r> {
    type Item = Result<git2::Commit<'r>>;
    fn next(&mut self) -> Option<Self::Item> {
        let (_, _, id) = self.heap.pop()?;
        let c = match self.repo.find_commit(id) {
            Ok(c) => c,
            Err(e) => return Some(Err(e.into())),
        };
        for p in c.parent_ids() {
            if !self.seen.contains_key(&p) {
                let pc = self.repo.find_commit(p).ok();
                self.seen.insert(p, pc.as_ref().map(|c| c.tree_id()));
                if let Some(pc) = pc {
                    self.seq += 1;
                    self.heap.push((pc.time().seconds(), std::cmp::Reverse(self.seq), p));
                }
            }
        }
        Some(Ok(c))
    }
}

/// Who reaches which commit: a bit for each starting point, per commit.
struct Reach<'r> {
    repo: &'r Repository,
    /// How many starting points, and how many u64s they take.
    n: usize,
    words: usize,
    index: HashMap<Oid, usize>,
    commits: Vec<ReachedCommit>,
    bits: Vec<u64>,
    heap: std::collections::BinaryHeap<(i64, usize)>,
    /// Commits in `heap` that not everything reaches.
    open: usize,
}
struct ReachedCommit {
    time: i64,
    parents: Vec<Oid>,
    queued: bool,
}

impl Reach<'_> {
    fn all(&self, i: usize) -> bool {
        let full = |w: usize| if (w + 1) * 64 <= self.n { u64::MAX } else { (1u64 << (self.n % 64)) - 1 };
        (0..self.words).all(|w| self.bits[i * self.words + w] == full(w))
    }

    /// `id` is reached by whatever `by` says; look at its parents when that's news.
    fn mark(&mut self, id: Oid, by: &[u64]) {
        let i = match self.index.get(&id) {
            Some(i) => *i,
            None => {
                // (Not there, past the end of a shallow clone.)
                let Ok(c) = self.repo.find_commit(id) else { return };
                self.commits.push(ReachedCommit { time: c.time().seconds(), parents: c.parent_ids().collect(), queued: false });
                self.bits.resize(self.commits.len() * self.words, 0);
                self.index.insert(id, self.commits.len() - 1);
                self.commits.len() - 1
            }
        };
        let was_open = self.commits[i].queued && !self.all(i);
        let mut news = false;
        for (w, b) in by.iter().enumerate() {
            let mine = &mut self.bits[i * self.words + w];
            news |= *mine | b != *mine;
            *mine |= b;
        }
        if news && !self.commits[i].queued {
            self.commits[i].queued = true;
            self.heap.push((self.commits[i].time, i));
        }
        let is_open = self.commits[i].queued && !self.all(i);
        self.open = self.open + is_open as usize - was_open as usize;
    }
}

/// How many commits each tip has that `base` doesn't, and the reverse, for
/// all of them in one walk. One at a time, with a few hundred old branches,
/// the same history is read a few hundred times.
pub fn ahead_behind_all(repo: &Repository, base: Oid, tips: &[Oid]) -> Vec<(usize, usize)> {
    let n = tips.len() + 1;
    let words = n.div_ceil(64);
    let mut r = Reach { repo, n, words, index: HashMap::new(), commits: vec![], bits: vec![], heap: Default::default(), open: 0 };
    for (i, id) in std::iter::once(&base).chain(tips).enumerate() {
        let mut one = vec![0u64; words];
        one[i / 64] = 1 << (i % 64);
        r.mark(*id, &one);
    }
    let mut oldest = i64::MAX;
    while let Some((time, i)) = r.heap.pop() {
        if !r.all(i) {
            r.open -= 1;
            oldest = oldest.min(time);
        } else if r.open == 0 && time < oldest.saturating_sub(7 * 86400) {
            // From here on, everyone has everything. (The week is for clocks
            // that disagree: a commit counted already may be further on.)
            break;
        }
        r.commits[i].queued = false;
        let mine = r.bits[i * words..(i + 1) * words].to_vec();
        for p in r.commits[i].parents.clone() {
            r.mark(p, &mine);
        }
    }
    let mut out = vec![(0, 0); tips.len()];
    for reached in r.bits.chunks(words) {
        let in_base = reached[0] & 1 == 1;
        for (i, count) in out.iter_mut().enumerate() {
            match (reached[(i + 1) / 64] >> ((i + 1) % 64) & 1 == 1, in_base) {
                (true, false) => count.0 += 1,
                (false, true) => count.1 += 1,
                _ => {}
            }
        }
    }
    out
}

/// The first `limit` commits of a date-ordered walk (a few more when several
/// share the last one's time), put in topological order: children before
/// parents, newest first among those ready. The bool says whether there were
/// more.
///
/// libgit2's TOPOLOGICAL sort walks the entire history before returning the
/// first commit, so a page of 2,000 commits cost as much as all of them (and
/// seconds on a big repository). A date-ordered walk is lazy; sorting just
/// the page fixes the rare commit whose date is older than its parent's.
fn topo_page<'r>(walk: DateWalk<'r>, limit: usize) -> Result<(Vec<git2::Commit<'r>>, bool)> {
    let limit = limit.max(1);
    let mut page: Vec<git2::Commit<'r>> = Vec::with_capacity(limit.min(1 << 16) + 1);
    let mut more = false;
    for c in walk {
        let c = c?;
        // Past the limit, keep going only through commits with the same time
        // as the last one: same-second commits have no date order, and
        // stopping among them could leave a child out while its parent is in.
        if page.len() >= limit && page.last().is_some_and(|l| l.time().seconds() != c.time().seconds()) {
            more = true;
            break;
        }
        page.push(c);
    }
    // Kahn's algorithm within the page, newest commit first among the ready.
    let index: HashMap<Oid, usize> = page.iter().enumerate().map(|(i, c)| (c.id(), i)).collect();
    let mut children = vec![0usize; page.len()];
    for c in &page {
        for p in c.parent_ids() {
            if let Some(&j) = index.get(&p) {
                children[j] += 1;
            }
        }
    }
    let key = |i: usize| (page[i].time().seconds(), std::cmp::Reverse(i));
    let mut ready: std::collections::BinaryHeap<(i64, std::cmp::Reverse<usize>)> = (0..page.len()).filter(|&i| children[i] == 0).map(key).collect();
    let mut order = Vec::with_capacity(page.len());
    while let Some((_, std::cmp::Reverse(i))) = ready.pop() {
        order.push(i);
        for p in page[i].parent_ids() {
            if let Some(&j) = index.get(&p) {
                children[j] -= 1;
                if children[j] == 0 {
                    ready.push(key(j));
                }
            }
        }
    }
    let mut slots: Vec<Option<git2::Commit<'r>>> = page.into_iter().map(Some).collect();
    let sorted: Vec<git2::Commit<'r>> = order.into_iter().filter_map(|i| slots[i].take()).collect();
    Ok((sorted, more))
}

/// `scope`: "all" for every branch, "head" for the current branch, or a ref name.
/// The commits of `scope` ("all", "head" or a branch), newest first; None
/// when there are none (an unborn HEAD).
fn scoped_walk<'r>(repo: &'r Repository, scope: &str) -> Result<Option<DateWalk<'r>>> {
    let mut walk = DateWalk::new(repo);
    match scope {
        "all" => walk.push_all()?,
        "head" => match repo.head().ok().and_then(|h| h.target()) {
            Some(t) => walk.push(t),
            None => return Ok(None),
        },
        other => walk.push(super::branches::resolve(repo, other)?),
    }
    Ok(Some(walk))
}

/// How many commits the log of `scope` must load to include `id` (None:
/// it isn't in that history, or not within `max` commits).
pub fn log_depth(repo_path: &str, scope: &str, id: &str, max: usize) -> Result<Option<usize>> {
    let repo = open(repo_path)?;
    let target = oid(id)?;
    let Some(walk) = scoped_walk(&repo, scope)? else { return Ok(None) };
    for (i, c) in walk.take(max).enumerate() {
        if c?.id() == target {
            return Ok(Some(i + 1));
        }
    }
    Ok(None)
}

pub fn log(repo_path: &str, scope: &str, limit: usize) -> Result<Log> {
    let repo = open(repo_path)?;
    let Some(walk) = scoped_walk(&repo, scope)? else { return Ok(Log { rows: vec![], more: false }) };
    let labels = ref_labels(&repo)?;
    let mut lanes = Lanes::new(super::head_oid(&repo), &labels);
    let (page, more) = topo_page(walk, limit)?;
    let mut rows = Vec::with_capacity(page.len());
    for c in page {
        let id = c.id();
        let parents: Vec<Oid> = c.parent_ids().collect();
        let graph = lanes.row(id, &parents);
        let author = c.author();
        rows.push(CommitRow {
            oid: id.to_string(),
            short: short(id),
            summary: super::summary(&c),
            author: author.name().unwrap_or("").to_string(),
            email: author.email().unwrap_or("").to_string(),
            time: author.when().seconds(),
            parents: parents.iter().map(|p| p.to_string()).collect(),
            refs: labels.get(&id).cloned().unwrap_or_default(),
            graph,
        });
    }
    Ok(Log { rows, more })
}

#[derive(Serialize, Debug)]
pub struct Contained {
    pub refs: Vec<RefLabel>,
    /// False when it took too long to look through all of the history.
    pub complete: bool,
}

/// The branches and tags whose history has this commit.
pub fn contained_in(repo_path: &str, id: &str) -> Result<Contained> {
    let repo = super::open_for_reading(repo_path)?;
    let target = repo.find_commit(oid(id)?)?;
    // Commits made before it can't come after it. (Clocks differ: give or take a day.)
    let since = target.time().seconds() - 86_400;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    // Whether a commit has it in its history, for every commit looked at.
    let mut known: HashMap<Oid, bool> = HashMap::from([(target.id(), true)]);
    let mut complete = true;
    let mut refs: Vec<(Vec<RefLabel>, i64)> = vec![];
    let labels = ref_labels(&repo)?;
    'tips: for (tip, names) in labels {
        let mut stack = vec![tip];
        while let Some(&c) = stack.last() {
            if known.contains_key(&c) {
                stack.pop();
                continue;
            }
            if known.len().is_multiple_of(1024) && std::time::Instant::now() > deadline {
                complete = false;
                break 'tips;
            }
            // Missing past the start of a shallow clone.
            let Ok(commit) = repo.find_commit(c) else {
                known.insert(c, false);
                continue;
            };
            if commit.time().seconds() < since {
                known.insert(c, false);
                continue;
            }
            let mut answer = Some(false);
            for p in commit.parent_ids() {
                match known.get(&p) {
                    Some(true) => {
                        answer = Some(true);
                        break;
                    }
                    Some(false) => {}
                    None => {
                        answer = None;
                        stack.push(p);
                        break;
                    }
                }
            }
            if let Some(a) = answer {
                known.insert(c, a);
            }
        }
        if known.get(&tip) == Some(&true) {
            let time = repo.find_commit(tip).map(|c| c.time().seconds()).unwrap_or(0);
            refs.push((names, time));
        }
    }
    // Branches by name; tags from the first that has it on.
    let rank = |k: &str| match k {
        "head" => 0,
        "local" => 1,
        "remote" => 2,
        _ => 3,
    };
    let mut refs: Vec<(RefLabel, i64)> = refs.into_iter().flat_map(|(l, t)| l.into_iter().map(move |l| (l, t))).collect();
    refs.sort_by(|(a, at), (b, bt)| {
        rank(a.kind).cmp(&rank(b.kind)).then_with(|| if a.kind == "tag" { at.cmp(bt) } else { std::cmp::Ordering::Equal }).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    Ok(Contained { refs: refs.into_iter().map(|(l, _)| l).collect(), complete })
}

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Person {
    pub name: String,
    pub email: String,
    pub time: i64,
}

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct CommitInfo {
    pub oid: String,
    pub short: String,
    pub summary: String,
    pub body: String,
    pub author: Person,
    pub committer: Person,
    pub parents: Vec<String>,
    pub files: Vec<super::diff::FileDiff>,
}

fn person(s: &git2::Signature) -> Person {
    Person {
        name: s.name().unwrap_or("").to_string(),
        email: s.email().unwrap_or("").to_string(),
        time: s.when().seconds(),
    }
}

fn info_of(c: &git2::Commit, files: Vec<super::diff::FileDiff>) -> CommitInfo {
    let msg = c.message().unwrap_or("");
    let (summary, body) = match msg.split_once('\n') {
        Some((s, b)) => (s.to_string(), b.trim().to_string()),
        None => (msg.trim().to_string(), String::new()),
    };
    CommitInfo {
        oid: c.id().to_string(),
        short: short(c.id()),
        summary,
        body,
        author: person(&c.author()),
        committer: person(&c.committer()),
        parents: c.parent_ids().map(|p| p.to_string()).collect(),
        files,
    }
}

pub fn commit_info(repo_path: &str, id: &str) -> Result<CommitInfo> {
    super::absent::with_downloads(repo_path, &super::absent::commit(id), || info(repo_path, id))
}

fn info(repo_path: &str, id: &str) -> Result<CommitInfo> {
    let repo = super::open_for_reading(repo_path)?;
    let c = repo.find_commit(oid(id)?)?;
    let files = super::diff::Changes::of_commit(&repo, &c, Default::default(), &[])?.files()?;
    Ok(info_of(&c, files))
}

/// A commit's message alone (no diff), for editing it.
#[derive(Serialize, Debug)]
pub struct CommitMessage {
    pub summary: String,
    pub body: String,
}

pub fn commit_message(repo_path: &str, id: &str) -> Result<CommitMessage> {
    let repo = open(repo_path)?;
    let c = repo.find_commit(oid(id)?)?;
    let i = info_of(&c, vec![]);
    Ok(CommitMessage { summary: i.summary, body: i.body })
}

/// What the commit view shows first: the commit, its files, and the diff
/// of one of them (`want` if the commit changed it, else the first), all
/// from one comparison of the trees.
#[derive(Serialize, Debug)]
pub struct CommitView {
    pub info: CommitInfo,
    pub diff: Option<super::diff::FileDiff>,
}

pub fn commit_view(repo_path: &str, id: &str, want: Option<&str>, s: super::diff::DiffSettings) -> Result<CommitView> {
    super::absent::with_downloads(repo_path, &super::absent::commit(id), || view(repo_path, id, want, s))
}

fn view(repo_path: &str, id: &str, want: Option<&str>, s: super::diff::DiffSettings) -> Result<CommitView> {
    let repo = super::open_for_reading(repo_path)?;
    let c = repo.find_commit(oid(id)?)?;
    let changes = super::diff::Changes::of_commit(&repo, &c, Default::default(), &[])?;
    let files = changes.files()?;
    let shown = want.and_then(|w| files.iter().find(|f| f.path == w)).or(files.first());
    let diff = match shown {
        None => None,
        // The file list is compared with the default settings; other
        // settings (context, whitespace) need the file compared again.
        Some(f) if s.context.is_none() && !s.ignore_whitespace.unwrap_or(false) => changes.file(&f.path, s.max_lines)?,
        Some(f) => super::diff::commit_file_listed(repo_path, id, &f.path, f.old_path.as_deref(), true, s)?,
    };
    Ok(CommitView { info: info_of(&c, files), diff })
}

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct FileHistoryEntry {
    pub commit: CommitRow,
    /// The file's path in this commit (it may have been renamed later).
    pub path: String,
}

/// Commits on HEAD that changed `path`, newest first, following renames.
pub fn file_history(repo_path: &str, path: &str, limit: usize) -> Result<Vec<FileHistoryEntry>> {
    let repo = super::open_for_reading(repo_path)?;
    let Ok(head) = repo.head().and_then(|h| h.peel_to_commit()) else {
        return Ok(vec![]);
    };
    let labels = ref_labels(&repo)?;
    // Every name the file has had, newest first, worked out meanwhile on
    // another thread. All are known before any is used: a branch from
    // before a rename can be merged after it, so commits with the old name
    // and the new one come in any order.
    let older = OlderNames::start(repo_path, path);
    let mut names: Option<Vec<String>> = None;
    let mut trails: Vec<PathTrail> = vec![];
    let mut out = vec![];
    // By date, as it comes (see DateWalk). Each commit still comes after
    // its children: it's only reached through them.
    let start = head.id();
    let steps = Steps::start(repo_path, move |walk| {
        walk.push(start);
        Ok(())
    });
    for steps in steps {
        let steps = steps?;
        // The path's ids in each commit and its parents, a batch at a time
        // on several threads (reading trees is most of the work).
        let batch = lookups(repo_path, &steps, path, false)?;
        for (step, mut look) in steps.iter().zip(batch) {
            let id = step.id;
            let mut name = 0;
            // Not there by its name now: by an older one?
            if look.entry.is_none() {
                let names = match &names {
                    Some(n) => n,
                    None => {
                        let n = older.wait()?;
                        trails = n.iter().map(|n| PathTrail::new(&repo, n)).collect();
                        names.insert(n)
                    }
                };
                for (i, trail) in trails.iter_mut().enumerate().take(names.len()).skip(1) {
                    let l = lookup(trail, step, false)?;
                    if l.entry.is_some() {
                        (look, name) = (l, i);
                        break;
                    }
                }
            }
            let Some(entry) = look.entry else { continue };
            // Unchanged from the first parent; or a merge that took the file
            // as it was on another parent (as git log shows it: the change is
            // on that side).
            if look.parents.contains(&Some(entry)) {
                continue;
            }
            let c = repo.find_commit(id)?;
            // A parent without it by this name may have it by another: a
            // merge that took it as it was from a branch made before a
            // rename changed nothing.
            if look.parents.contains(&None) && c.parent_count() > 1 {
                if names.is_none() {
                    let n = older.wait()?;
                    trails = n.iter().map(|n| PathTrail::new(&repo, n)).collect();
                    names = Some(n);
                }
                let mut same = false;
                for (p, had) in c.parent_ids().zip(&look.parents) {
                    if had.is_none() {
                        let tree = repo.find_commit(p)?.tree_id();
                        for (i, trail) in trails.iter_mut().enumerate() {
                            same |= i != name && trail.id_in(tree)? == Some(entry);
                        }
                    }
                }
                if same {
                    continue;
                }
            }
            let author = c.author();
            out.push(FileHistoryEntry {
                commit: CommitRow {
                    oid: id.to_string(),
                    short: short(id),
                    summary: super::summary(&c),
                    author: author.name().unwrap_or("").to_string(),
                    email: author.email().unwrap_or("").to_string(),
                    time: author.when().seconds(),
                    parents: c.parent_ids().map(|p| p.to_string()).collect(),
                    refs: labels.get(&id).cloned().unwrap_or_default(),
                    graph: GraphRow {
                        col: 0,
                        color: 0,
                        width: 1,
                        segs: vec![],
                    },
                },
                path: if name == 0 {
                    path.to_string()
                } else {
                    names.as_ref().map_or(path, |n| &n[name]).to_string()
                },
            });
            if out.len() >= limit {
                return Ok(out);
            }
        }
    }
    Ok(out)
}

/// `name_chain` on its own thread, stopped if it's no longer wanted.
struct OlderNames {
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    rx: std::sync::mpsc::Receiver<Result<Vec<String>>>,
}

impl OlderNames {
    fn start(repo_path: &str, path: &str) -> Self {
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (tx, rx) = std::sync::mpsc::channel();
        let (repo_path, path, quit) = (repo_path.to_string(), path.to_string(), stop.clone());
        std::thread::spawn(move || {
            let names = super::open_for_reading(&repo_path)
                .and_then(|repo| name_chain(&repo, &path, &quit));
            let _ = tx.send(names);
        });
        OlderNames { stop, rx }
    }

    fn wait(&self) -> Result<Vec<String>> {
        self.rx
            .recv()
            .map_err(|_| super::Error::Msg("Reading the history failed.".into()))?
    }
}

impl Drop for OlderNames {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

/// The names a file has had, newest first, from the renames along HEAD's
/// first parents (where a project's renames are made or merged).
fn name_chain(
    repo: &Repository,
    path: &str,
    stop: &std::sync::atomic::AtomicBool,
) -> Result<Vec<String>> {
    use std::sync::atomic::Ordering::Relaxed;
    let mut names = vec![path.to_string()];
    let Ok(head) = repo.head().and_then(|h| h.peel_to_commit()) else {
        return Ok(names);
    };
    // The first-parent line, oldest last: cheap to list. Reading a tree for
    // every one of them isn't, so where each name first appears on it is
    // found by halving.
    let mut line = vec![(head.id(), head.tree_id())];
    let mut c = head;
    while let Some(p) = c.parent_ids().next() {
        if line.len() % 4096 == 0 && stop.load(Relaxed) {
            return Ok(names);
        }
        c = repo.find_commit(p)?;
        line.push((c.id(), c.tree_id()));
    }
    let mut from = 0;
    loop {
        let mut trail = PathTrail::new(repo, names.last().unwrap());
        if trail.id_in(line[from].1)?.is_none() {
            break;
        }
        // The oldest commit, from `from` on, that has it (taking it to be
        // there all along until then).
        let (mut has, mut lacks) = (from, line.len());
        while lacks - has > 1 {
            let mid = has + (lacks - has) / 2;
            if trail.id_in(line[mid].1)?.is_some() {
                has = mid;
            } else {
                lacks = mid;
            }
        }
        if lacks == line.len() || stop.load(Relaxed) {
            break;
        }
        // Added there: renamed from somewhere? If not, it was made there and
        // there's nothing older to name. (Had it been deleted and made again
        // earlier still, the walk finds that by this same name.)
        let Some(old) = renamed_from(repo, &repo.find_commit(line[has].0)?, names.last().unwrap())?
        else {
            break;
        };
        if names.contains(&old) || names.len() > 50 {
            break;
        }
        names.push(old);
        from = lacks;
    }
    Ok(names)
}

/// The path `path` had in the first parent, if this commit renamed it there.
fn renamed_from(repo: &Repository, c: &git2::Commit, path: &str) -> Result<Option<String>> {
    let Ok(p) = c.parent(0) else { return Ok(None) };
    let changes = super::diff::Changes::between(repo, Some(&p.tree()?), &c.tree()?, Default::default(), &[])?;
    Ok(changes.old_name(path))
}

/// A path's id in a commit (None: not there) and in each of its parents.
#[derive(Default, Clone)]
struct Lookup {
    entry: Option<Oid>,
    parents: Vec<Option<Oid>>,
}

const LOOKUP_BATCH: usize = 8192;

/// A commit in a walk, with what looking a path up in it takes: its tree and
/// its parents' (None: not there, as past the end of a shallow clone).
struct Step {
    id: Oid,
    tree: Oid,
    parents: Vec<Option<Oid>>,
}

/// Commits by date, in batches (a small one first), read on a thread of its
/// own: the next ones come in while these are being looked into.
struct Steps {
    over: std::sync::Arc<std::sync::atomic::AtomicBool>,
    rx: std::sync::mpsc::Receiver<Result<Vec<Step>>>,
}

impl Steps {
    fn start(repo_path: &str, from: impl FnOnce(&mut DateWalk) -> Result<()> + Send + 'static) -> Self {
        let over = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        let (path, stop) = (repo_path.to_string(), over.clone());
        std::thread::spawn(move || {
            if let Err(e) = Self::walk(&path, from, &stop, &tx) {
                let _ = tx.send(Err(e));
            }
        });
        Steps { over, rx }
    }

    fn walk(
        repo_path: &str,
        from: impl FnOnce(&mut DateWalk) -> Result<()>,
        stop: &std::sync::atomic::AtomicBool,
        tx: &std::sync::mpsc::SyncSender<Result<Vec<Step>>>,
    ) -> Result<()> {
        let repo = super::open_for_reading(repo_path)?;
        let mut walk = DateWalk::new(&repo);
        from(&mut walk)?;
        let mut size = 2048;
        loop {
            let mut batch = Vec::with_capacity(size);
            while batch.len() < size {
                if stop.load(std::sync::atomic::Ordering::Relaxed) {
                    return Ok(());
                }
                let Some(c) = walk.next() else { break };
                let c = c?;
                let parents = c.parent_ids().map(|p| walk.seen.get(&p).copied().flatten()).collect();
                batch.push(Step { id: c.id(), tree: c.tree_id(), parents });
            }
            if batch.is_empty() || tx.send(Ok(batch)).is_err() {
                return Ok(());
            }
            size = LOOKUP_BATCH;
        }
    }
}

impl Iterator for Steps {
    type Item = Result<Vec<Step>>;
    fn next(&mut self) -> Option<Self::Item> {
        self.rx.recv().ok()
    }
}

impl Drop for Steps {
    fn drop(&mut self) {
        self.over.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

/// `always`: look in the parents even where the path isn't in the commit
/// (to see deletions); else they're skipped there.
fn lookup(trail: &mut PathTrail, step: &Step, always: bool) -> Result<Lookup> {
    let entry = trail.id_in(step.tree)?;
    let mut parents = vec![];
    if always || entry.is_some() {
        for tree in &step.parents {
            parents.push(match tree {
                Some(t) => trail.id_in(*t)?,
                None => None,
            });
            // Same as the first parent: the others don't matter.
            if parents[0] == entry {
                break;
            }
        }
    }
    Ok(Lookup { entry, parents })
}

/// `lookup` for many commits, split over a few threads (each with its own
/// repository handle) when there are enough to be worth it.
fn lookups(repo_path: &str, steps: &[Step], path: &str, always: bool) -> Result<Vec<Lookup>> {
    let out = super::spread::spread(repo_path, steps, 1000, |repo, blocks| {
        let mut trail = PathTrail::new(repo, path);
        blocks.map(|(n, steps)| Ok((n, steps.iter().map(|s| lookup(&mut trail, s, always)).collect::<Result<Vec<_>>>()?))).collect()
    })?;
    Ok(out.into_iter().flatten().collect())
}

/// Looks one path up in many trees, as when going through history. Most
/// folders along the path are the same from one commit to the next (same
/// id), so what each folder holds for the path is remembered and each is
/// read once, rather than twice per commit.
struct PathTrail<'r> {
    repo: &'r Repository,
    odb: Option<git2::Odb<'r>>,
    parts: Vec<String>,
    /// (folder id, depth) → the next entry along the path: its id and
    /// whether it's a folder.
    memo: HashMap<(Oid, usize), Option<(Oid, bool)>>,
}

impl<'r> PathTrail<'r> {
    fn new(repo: &'r Repository, path: &str) -> Self {
        PathTrail {
            repo,
            odb: repo.odb().ok(),
            parts: path
                .split('/')
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect(),
            memo: HashMap::new(),
        }
    }

    /// The id of the path's file or folder in the tree `root` (None: not there).
    fn id_in(&mut self, root: Oid) -> Result<Option<Oid>> {
        let mut id = root;
        for i in 0..self.parts.len() {
            let next = match self.memo.get(&(id, i)) {
                Some(v) => *v,
                None => {
                    // Found in the tree's raw bytes: a folder of hundreds of
                    // files needn't all be parsed to find one name.
                    let raw = self
                        .odb
                        .as_ref()
                        .and_then(|o| o.read(id).ok())
                        .and_then(|o| find_in_raw_tree(o.data(), self.parts[i].as_bytes()));
                    let v = match raw {
                        Some(found) => found,
                        None => {
                            let tree = self.repo.find_tree(id)?;
                            tree.get_name(&self.parts[i])
                                .map(|e| (e.id(), e.kind() == Some(git2::ObjectType::Tree)))
                        }
                    };
                    self.memo.insert((id, i), v);
                    v
                }
            };
            match next {
                None => return Ok(None),
                Some((child, _)) if i + 1 == self.parts.len() => return Ok(Some(child)),
                Some((child, true)) => id = child,
                Some((_, false)) => return Ok(None),
            }
        }
        Ok(Some(id))
    }
}

/// An entry of a tree object's raw data ("<mode> <name>", a NUL, a 20-byte id, after
/// one another): its id and whether it's a folder. Outer None: not a tree as
/// expected (a SHA-256 repository, say), so the caller asks libgit2.
fn find_in_raw_tree(data: &[u8], name: &[u8]) -> Option<Option<(Oid, bool)>> {
    let mut i = 0;
    while i < data.len() {
        let sp = i + data[i..].iter().position(|&b| b == b' ')?;
        let nul = sp + 1 + data[sp + 1..].iter().position(|&b| b == 0)?;
        let id = data.get(nul + 1..nul + 21)?;
        if &data[sp + 1..nul] == name {
            // Folders are mode 40000; 160000 is a submodule.
            return Some(Some((Oid::from_bytes(id).ok()?, &data[i..sp] == b"40000")));
        }
        i = nul + 21;
    }
    Some(None)
}

// ---- Searching the whole history ----

#[derive(Deserialize, Default, Debug)]
#[serde(rename_all = "camelCase")]
pub struct LogFilter {
    /// Message, author or commit ID contains this (case-insensitive).
    pub text: Option<String>,
    /// Author name or email contains this (case-insensitive).
    pub author: Option<String>,
    /// Unix seconds, inclusive.
    pub since: Option<i64>,
    pub until: Option<i64>,
    /// Commits that change this file or anything inside this folder.
    pub path: Option<String>,
    /// Commits that add or remove this text (like `git log -S`).
    pub contains: Option<String>,
}

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct SearchResult {
    pub rows: Vec<CommitRow>,
    /// How many commits were looked at.
    pub scanned: usize,
    /// Stopped early: more matches may exist.
    pub more: bool,
}

fn nonempty(s: &Option<String>) -> Option<&str> {
    s.as_deref().map(str::trim).filter(|s| !s.is_empty())
}

/// `path` with the upper and lower case it has in the latest commit. None when
/// it isn't there, or could be one of several.
fn real_case(repo: &Repository, path: &str) -> Option<String> {
    let mut tree = repo.head().ok()?.peel_to_tree().ok()?;
    let mut out: Vec<String> = vec![];
    let parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
    for (i, part) in parts.iter().enumerate() {
        let (name, id, folder) = {
            let mut like = tree.iter().filter(|e| e.name_bytes().eq_ignore_ascii_case(part.as_bytes()));
            let e = like.next().filter(|_| like.next().is_none())?;
            (std::str::from_utf8(e.name_bytes()).ok()?.to_string(), e.id(), e.kind() == Some(git2::ObjectType::Tree))
        };
        out.push(name);
        if i + 1 < parts.len() {
            tree = repo.find_tree(id).ok().filter(|_| folder)?;
        }
    }
    Some(out.join("/"))
}

/// Finds commits by what they change.
struct InChanges<'a> {
    path: Option<&'a str>,
    ignore_case: bool,
    /// Text to look for, and how often it's in the file versions read so
    /// far: what one commit makes of a file, the next one starts from.
    needle: Option<memchr::memmem::Finder<'a>>,
    counts: std::sync::Mutex<HashMap<Oid, usize>>,
}

impl InChanges<'_> {
    /// How often the text occurs in a file (0 for binary or missing ones).
    fn count(&self, repo: &Repository, id: Oid, needle: &memchr::memmem::Finder) -> usize {
        let counts = || self.counts.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(n) = counts().get(&id) {
            return *n;
        }
        let n = match repo.find_blob(id) {
            Ok(b) => Some(needle.find_iter(b.content()).count()).filter(|n| *n > 0 && !b.is_binary()).unwrap_or(0),
            Err(_) => 0,
        };
        counts().insert(id, n);
        n
    }

    /// Whether a commit changes what matches the path and, in it, how often
    /// the text occurs.
    fn has(&self, repo: &Repository, id: Oid) -> Result<bool> {
        let c = repo.find_commit(id)?;
        // A merge brings in what other commits changed, and those are found
        // themselves (as `git log -S` has it).
        if self.needle.is_some() && c.parent_count() > 1 {
            return Ok(false);
        }
        let tree = c.tree()?;
        let parent = c.parent(0).ok().map(|p| p.tree()).transpose()?;
        let flags = if self.ignore_case { git2::PathspecFlags::IGNORE_CASE } else { git2::PathspecFlags::USE_CASE };
        let within = self.path.map(|p| git2::Pathspec::new([p])).transpose()?;
        let mut files = vec![];
        super::diff::walk_changed(repo, parent.as_ref(), Some(&tree), b"", &mut |path, old, new| {
            if within.as_ref().is_none_or(|w| w.matches_path(std::path::Path::new(&*String::from_utf8_lossy(path)), flags)) {
                files.push((old, new));
            }
            self.needle.is_some() || files.is_empty()
        })?;
        let Some(needle) = &self.needle else { return Ok(!files.is_empty()) };
        // A file that only moved has the text as often as before.
        let was: std::collections::HashSet<Oid> = files.iter().filter(|f| f.1.is_none()).filter_map(|f| f.0).collect();
        let is: std::collections::HashSet<Oid> = files.iter().filter(|f| f.0.is_none()).filter_map(|f| f.1).collect();
        let moved = |id: Oid| was.contains(&id) && is.contains(&id);
        Ok(files.into_iter().any(|f| match f {
            (Some(a), Some(b)) => self.count(repo, a, needle) != self.count(repo, b, needle),
            (Some(id), None) | (None, Some(id)) => !moved(id) && self.count(repo, id, needle) > 0,
            (None, None) => false,
        }))
    }
}

pub fn search(repo_path: &str, scope: &str, f: &LogFilter, limit: usize) -> Result<SearchResult> {
    let repo = super::open_for_reading(repo_path)?;
    let from = match scope {
        "all" => None,
        "head" => match repo.head().ok().and_then(|h| h.target()) {
            Some(id) => Some(id),
            None => return Ok(SearchResult { rows: vec![], scanned: 0, more: false }),
        },
        other => Some(super::branches::resolve(&repo, other)?),
    };
    let start = move |walk: &mut DateWalk| {
        if let Some(id) = from {
            walk.push(id);
            return Ok(());
        }
        walk.push_all()
    };
    let text = nonempty(&f.text).map(str::to_lowercase);
    let author = nonempty(&f.author).map(str::to_lowercase);
    let path = nonempty(&f.path).map(|p| p.trim_matches('/').to_string());
    let contains = nonempty(&f.contains).map(|s| s.as_bytes().to_vec());
    let labels = ref_labels(&repo)?;
    // (Not where paths ignore case, as on macOS and Windows: "Src" finds "src" there.)
    let ignore_case = repo.config().and_then(|c| c.get_bool("core.ignorecase")).unwrap_or(false);
    // There, a path that's in the latest commit is looked for as it is in it.
    let path = match path {
        Some(p) if ignore_case => Some(real_case(&repo, &p).unwrap_or(p)),
        p => p,
    };
    let as_it_is = !ignore_case || path.as_deref().is_some_and(|p| real_case(&repo, p).is_some());
    let plain = path.as_deref().filter(|p| as_it_is && !p.contains(['*', '?', '[']));
    let mut trail = plain.map(|p| PathTrail::new(&repo, p));
    // Only a path (or changed text) to look for: look it up in every commit,
    // a batch at a time on several threads, as for a file's history.
    let ahead = plain.filter(|_| text.is_none() && author.is_none());
    // Searching inside changes is slow on huge histories; give up after a while.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    let out_of_time = || std::time::Instant::now() > deadline;
    let changes = InChanges { path: path.as_deref(), ignore_case, needle: contains.as_deref().map(memchr::memmem::Finder::new), counts: Default::default() };
    let mut rows = vec![];
    let mut scanned = 0;
    let mut more = false;
    // Newest first, read as it goes (see DateWalk): the first matches come
    // without sorting the whole history first.
    let mut steps = ahead.map(|_| Steps::start(repo_path, start));
    let mut walk = DateWalk::new(&repo);
    if steps.is_none() {
        start(&mut walk)?;
    }
    let (mut chunk, most) = if contains.is_some() { (256, 4096) } else { (2048, LOOKUP_BATCH) };
    'walk: loop {
        let (ids, batch) = match (&mut steps, ahead) {
            (Some(steps), Some(p)) => {
                let steps = steps.next().transpose()?.unwrap_or_default();
                let batch = lookups(repo_path, &steps, p, true)?;
                (steps.iter().map(|s| s.id).collect(), batch)
            }
            _ => (walk.by_ref().take(chunk).map(|c| c.map(|c| c.id())).collect::<Result<Vec<Oid>>>()?, vec![]),
        };
        if ids.is_empty() {
            break;
        }
        if rows.len() >= limit || out_of_time() {
            more = true;
            break;
        }
        chunk = (chunk * 4).min(most);
        // Which could match, by what's quick to see; and whether that
        // settles it, or what they change has to be read.
        let mut maybe: Vec<(usize, bool)> = vec![];
        let mut settled = rows.len();
        for (k, &id) in ids.iter().enumerate() {
            let changed = batch.get(k).map(|l| l.entry != l.parents.first().copied().flatten());
            if changed == Some(false) {
                continue;
            }
            let c = repo.find_commit(id)?;
            let a = c.author();
            let when = a.when().seconds();
            if f.since.is_some_and(|s| when < s) || f.until.is_some_and(|u| when > u) {
                continue;
            }
            let name = a.name().unwrap_or("");
            let email = a.email().unwrap_or("");
            if let Some(au) = &author {
                if !name.to_lowercase().contains(au) && !email.to_lowercase().contains(au) {
                    continue;
                }
            }
            if let Some(t) = &text {
                let msg = c.message().unwrap_or("").to_lowercase();
                if !msg.contains(t) && !name.to_lowercase().contains(t) && !id.to_string().starts_with(t.as_str()) {
                    continue;
                }
            }
            // A plain path (no wildcards; a file or a folder) is settled by
            // comparing its id with the parent's: equal means unchanged,
            // different means changed. That's all a search by path needs.
            if let (None, Some(t)) = (changed, trail.as_mut()) {
                let mine = t.id_in(c.tree_id())?;
                let theirs = match c.parent(0) {
                    Ok(p) => t.id_in(p.tree_id())?,
                    Err(_) => None,
                };
                if mine == theirs {
                    continue;
                }
            }
            let done = contains.is_none() && (path.is_none() || plain.is_some());
            maybe.push((k, done));
            settled += done as usize;
            if settled > limit {
                break;
            }
        }
        let open: Vec<Oid> = maybe.iter().filter(|(_, done)| !done).map(|(k, _)| ids[*k]).collect();
        let found = super::spread::spread(repo_path, &open, 8, |repo, blocks| {
            let of = |id: &Oid| if out_of_time() { Ok(None) } else { changes.has(repo, *id).map(Some) };
            blocks.map(|(n, ids)| Ok((n, ids.iter().map(of).collect::<Result<Vec<_>>>()?))).collect()
        })?;
        let mut found = found.into_iter().flatten();
        for (k, done) in maybe {
            let hit = if done { Some(true) } else { found.next().flatten() };
            if rows.len() >= limit || hit.is_none() {
                more = true;
                scanned += k;
                break 'walk;
            }
            if hit == Some(true) {
                push_row(&mut rows, &repo.find_commit(ids[k])?, &labels);
            }
        }
        scanned += ids.len();
    }
    Ok(SearchResult { rows, scanned, more })
}

fn push_row(rows: &mut Vec<CommitRow>, c: &git2::Commit, labels: &HashMap<Oid, Vec<RefLabel>>) {
    let a = c.author();
    rows.push(CommitRow {
        oid: c.id().to_string(),
        short: short(c.id()),
        summary: super::summary(c),
        author: a.name().unwrap_or("").to_string(),
        email: a.email().unwrap_or("").to_string(),
        time: a.when().seconds(),
        parents: c.parent_ids().map(|p| p.to_string()).collect(),
        refs: labels.get(&c.id()).cloned().unwrap_or_default(),
        graph: GraphRow { col: 0, color: 0, width: 0, segs: vec![] },
    });
}
