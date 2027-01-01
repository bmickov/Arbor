//! Merging branches and handling merges that stop on conflicts.

use super::branches::{checkout_branch, resolve};
use super::undo::{self, Action};
use super::{advance_head, err, head_branch, open, require_tracked_clean, short, signature, Result};
use git2::{build::CheckoutBuilder, MergeOptions};
use serde::Serialize;

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct MergeOutcome {
    /// up-to-date | fast-forward | merged | conflicts
    pub result: &'static str,
    pub conflicts: Vec<String>,
}

/// Merge `source` (branch, remote branch, tag or commit) into the current branch.
pub fn merge(repo_path: &str, source: &str, no_ff: bool) -> Result<MergeOutcome> {
    let repo = open(repo_path)?;
    if repo.state() != git2::RepositoryState::Clean {
        return err("Finish or abort the operation in progress first.");
    }
    super::rebase::require_not_paused(&repo)?;
    require_tracked_clean(&repo, "merge")?;
    let theirs = resolve(&repo, source)?;
    let head = repo.head()?.peel_to_commit()?;
    // Annotate from the branch reference when there is one, so git's merge
    // message names the branch ("Merge branch 'x'") rather than a commit id.
    let reference = repo
        .find_branch(source, git2::BranchType::Local)
        .or_else(|_| repo.find_branch(source, git2::BranchType::Remote))
        .ok()
        .map(|b| b.into_reference());
    let annotated = match &reference {
        Some(r) => repo.reference_to_annotated_commit(r)?,
        None => repo.find_annotated_commit(theirs)?,
    };
    let (analysis, _) = repo.merge_analysis(&[&annotated])?;
    let here = head_branch(&repo).unwrap_or_else(|| short(head.id()));
    // merge.ff, as git has it: "false" always makes a merge commit, "only" never does.
    let ff = repo.config().and_then(|c| c.get_string("merge.ff")).unwrap_or_default().to_lowercase();
    let no_ff = no_ff || matches!(ff.as_str(), "false" | "no" | "off" | "0");
    if ff == "only" && !no_ff && !analysis.is_fast_forward() && !analysis.is_up_to_date() {
        return err(format!("{here} can't simply move forward to {source}, and this repository is set to refuse anything else (merge.ff = only). Rebase one onto the other first."));
    }

    if analysis.is_up_to_date() {
        return Ok(MergeOutcome { result: "up-to-date", conflicts: vec![] });
    }
    if analysis.is_fast_forward() && !no_ff {
        advance_head(&repo, theirs, &format!("merge {source}: Fast-forward"))?;
        undo::record_head_move(&repo, format!("Merge {source} into {here}"), Some(head.id()), "keep");
        super::hooks::post_merge(&repo, false);
        return Ok(MergeOutcome { result: "fast-forward", conflicts: vec![] });
    }

    let mut mo = MergeOptions::new();
    mo.find_renames(true);
    let mut co = CheckoutBuilder::new();
    co.safe().allow_conflicts(true).conflict_style_merge(true);
    if !super::absent::merge(&repo, source)? {
        repo.merge(&[&annotated], Some(&mut mo), Some(&mut co)).map_err(|e| merge_refused(&repo, theirs, e))?;
    }
    // libgit2 names a remote branch by its full ref ("Merge remote-tracking
    // branch 'refs/remotes/origin/main'"); git says 'origin/main'.
    let merge_msg = repo.path().join("MERGE_MSG");
    if let Ok(m) = std::fs::read_to_string(&merge_msg) {
        let tidy = m.replace("'refs/remotes/", "'").replace("'refs/heads/", "'");
        if tidy != m {
            let _ = std::fs::write(&merge_msg, tidy);
        }
    }

    let mut index = repo.index()?;
    if index.has_conflicts() {
        let conflicts = index
            .conflicts()?
            .filter_map(|c| c.ok())
            .filter_map(|c| c.our.or(c.their).or(c.ancestor))
            .map(|e| String::from_utf8_lossy(&e.path).to_string())
            .collect();
        undo::record(&repo, format!("Merge {source} into {here}"), Action::AbortMerge { oid: head.id().to_string() });
        return Ok(MergeOutcome { result: "conflicts", conflicts });
    }

    let tree = repo.find_tree(super::absent::tree_of(&repo, &mut index)?)?;
    let sig = signature(&repo)?;
    let mut msg = std::fs::read_to_string(repo.path().join("MERGE_MSG"))
        .ok()
        .filter(|m| !m.trim().is_empty())
        .unwrap_or_else(|| format!("Merge {source}\n"));
    if here != "main" && here != "master" && !msg.contains(" into ") {
        let first = msg.lines().next().unwrap_or("").to_string();
        msg = msg.replacen(&first, &format!("{first} into {here}"), 1);
    }
    let theirs_commit = repo.find_commit(theirs)?;
    let reflog = format!("merge {source}: Merge made by the 'ort' strategy.");
    let new = super::sign::create(&repo, Some(&reflog), &sig, &sig, &msg, &tree, &[&head, &theirs_commit], super::sign::wanted(&repo, None))?;
    repo.cleanup_state()?;
    undo::record(
        &repo,
        format!("Merge {source} into {here}"),
        Action::ResetHead { oid: Some(head.id().to_string()), mode: "keep".into(), expect: new.to_string(), branch: head_branch(&repo) },
    );
    super::hooks::post_merge(&repo, false);
    Ok(MergeOutcome { result: "merged", conflicts: vec![] })
}

/// Why libgit2 wouldn't merge `theirs`. Tracked files have no changes by
/// then, so it's files that aren't in Git yet and would be overwritten.
fn merge_refused(repo: &git2::Repository, theirs: git2::Oid, e: git2::Error) -> super::Error {
    let names = || -> std::result::Result<Vec<String>, git2::Error> {
        let tree = repo.find_commit(theirs)?.tree()?;
        let mut o = git2::StatusOptions::new();
        o.include_untracked(true).recurse_untracked_dirs(true).include_ignored(false);
        let st = repo.statuses(Some(&mut o))?;
        let new = st.iter().filter(|s| s.status().is_wt_new());
        Ok(new.filter_map(|s| s.path().ok().map(str::to_string)).filter(|p| tree.get_path(std::path::Path::new(p)).is_ok()).collect())
    };
    match names() {
        Ok(v) if !v.is_empty() && e.code() == git2::ErrorCode::Conflict => super::in_the_way(repo, v),
        _ => e.into(),
    }
}

/// Merge `source` into `target`, checking `target` out first when needed.
pub fn merge_into(repo_path: &str, source: &str, target: &str, no_ff: bool) -> Result<MergeOutcome> {
    let repo = open(repo_path)?;
    if head_branch(&repo).as_deref() != Some(target) {
        require_tracked_clean(&repo, "switch branches")?;
        checkout_branch(repo_path, target)?;
    }
    merge(repo_path, source, no_ff)
}

/// Squash-merge `source` into `target` (checked out first when needed), as
/// `git merge --squash` does: all of its changes are staged as one change,
/// with a message listing its commits, for you to commit or abort. No merge
/// is recorded, so the branch's own commits stay off `target`.
pub fn squash_into(repo_path: &str, source: &str, target: &str) -> Result<MergeOutcome> {
    let repo = open(repo_path)?;
    if repo.state() != git2::RepositoryState::Clean {
        return err("Finish or abort the operation in progress first.");
    }
    super::rebase::require_not_paused(&repo)?;
    require_tracked_clean(&repo, "merge")?;
    if head_branch(&repo).as_deref() != Some(target) {
        checkout_branch(repo_path, target)?;
    }
    let repo = open(repo_path)?;
    let theirs = resolve(&repo, source)?;
    let head = repo.head()?.peel_to_commit()?;
    if head.id() == theirs || repo.graph_descendant_of(head.id(), theirs)? {
        return Ok(MergeOutcome { result: "up-to-date", conflicts: vec![] });
    }
    let here = head_branch(&repo).unwrap_or_else(|| short(head.id()));
    let message = squash_message(&repo, head.id(), theirs, source, &here)?;

    let mut mo = MergeOptions::new();
    mo.find_renames(true);
    let mut co = CheckoutBuilder::new();
    co.safe().allow_conflicts(true).conflict_style_merge(true);
    if !super::absent::merge(&repo, source)? {
        repo.merge(&[&repo.find_annotated_commit(theirs)?], Some(&mut mo), Some(&mut co)).map_err(|e| merge_refused(&repo, theirs, e))?;
    }
    // Not a merge: drop git's merge state (the commit gets one parent) and
    // leave the message where git leaves it for a squash.
    for f in ["MERGE_HEAD", "MERGE_MODE", "MERGE_MSG"] {
        let _ = std::fs::remove_file(repo.path().join(f));
    }
    std::fs::write(repo.path().join("SQUASH_MSG"), message)?;
    undo::record(&repo, format!("Squash {source} into {here}"), Action::AbortMerge { oid: head.id().to_string() });

    let index = repo.index()?;
    let conflicts: Vec<String> = if index.has_conflicts() {
        index
            .conflicts()?
            .filter_map(|c| c.ok())
            .filter_map(|c| c.our.or(c.their).or(c.ancestor))
            .map(|e| String::from_utf8_lossy(&e.path).to_string())
            .collect()
    } else {
        vec![]
    };
    if conflicts.is_empty() {
        super::hooks::post_merge(&repo, true);
    }
    Ok(MergeOutcome { result: if conflicts.is_empty() { "squashed" } else { "conflicts" }, conflicts })
}

/// "Squash feature into main" and the commits it brings, oldest first; a
/// single commit keeps its own message.
fn squash_message(repo: &git2::Repository, head: git2::Oid, theirs: git2::Oid, source: &str, here: &str) -> Result<String> {
    let mut walk = repo.revwalk()?;
    walk.set_sorting(git2::Sort::TOPOLOGICAL | git2::Sort::REVERSE)?;
    walk.push(theirs)?;
    walk.hide(head)?;
    let commits: Vec<git2::Commit> = walk.filter_map(|id| id.ok()).filter_map(|id| repo.find_commit(id).ok()).collect();
    if let [only] = commits.as_slice() {
        return Ok(only.message().unwrap_or("").trim_end().to_string() + "\n");
    }
    let mut msg = format!("Squash {source} into {here}\n\n");
    for c in &commits {
        msg += &format!("* {}\n", super::summary(c));
    }
    Ok(msg)
}

/// Abandon a merge (or cherry-pick/revert) that stopped on conflicts.
pub fn abort(repo_path: &str) -> Result<()> {
    let repo = open(repo_path)?;
    if super::rebase::paused(&repo).is_some() {
        return super::rebase::abort_rebase(repo_path);
    }
    if let Some(h) = super::head_oid(&repo) {
        super::hard_reset_to(&repo, h)?;
    }
    repo.cleanup_state()?;
    let _ = std::fs::remove_file(repo.path().join("SQUASH_MSG"));
    Ok(())
}
