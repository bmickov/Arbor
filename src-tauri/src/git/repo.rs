//! Opening, creating and cloning repositories.

use super::{err, Error, Result};
use git2::Repository;
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct RepoInfo {
    /// Absolute path to the working tree.
    pub path: String,
    pub name: String,
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct RecentRepo {
    pub path: String,
    pub name: String,
    pub opened: i64,
}

fn info(repo: &Repository) -> Result<RepoInfo> {
    let wd = repo
        .workdir()
        .ok_or_else(|| Error::Msg("Bare repositories aren't supported.".into()))?;
    let path = wd.to_string_lossy().trim_end_matches('/').to_string();
    let name = Path::new(&path)
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| path.clone());
    Ok(RepoInfo { path, name })
}

/// The repository containing `path` (searching parent folders).
pub fn find_repo(path: &str) -> Result<RepoInfo> {
    let repo = Repository::discover(path).map_err(|e| match e.code() {
        git2::ErrorCode::NotFound => Error::Msg(format!("{path} isn't inside a Git repository.")),
        // There's one, but it can't be opened: say why.
        _ => e.into(),
    })?;
    info(&repo)
}

/// Open the repository containing `path`, which puts it on the list of recent ones.
pub fn open_repo(path: &str) -> Result<RepoInfo> {
    let i = find_repo(path)?;
    remember(&i);
    Ok(i)
}

pub fn init_repo(path: &str) -> Result<RepoInfo> {
    std::fs::create_dir_all(path)?;
    let mut opts = git2::RepositoryInitOptions::new();
    opts.initial_head("main");
    let repo = Repository::init_opts(path, &opts)?;
    let i = info(&repo)?;
    remember(&i);
    Ok(i)
}

/// Clone `url` into the folder `dest`, with its submodules if wanted.
pub fn clone_repo(url: &str, dest: &str, submodules: bool, creds: Option<super::remote::Creds>, progress: super::remote::Progress) -> Result<RepoInfo> {
    if Path::new(dest).exists() && std::fs::read_dir(dest)?.next().is_some() {
        return err(format!("{dest} already exists and isn't empty."));
    }
    if !Path::new(dest).is_absolute() {
        return err(format!("Choose where to clone to by its full path ('{dest}' could be anywhere)."));
    }
    super::remote::check_local_url(url, "")?;
    if super::net::installed() {
        if let Some(d) = Path::new(dest).parent() {
            std::fs::create_dir_all(d)?;
        }
        super::net::clone(url, dest, submodules, creds, &progress)?;
        let i = info(&super::open(dest)?)?;
        remember(&i);
        return Ok(i);
    }
    let config = git2::Config::open_default()?;
    let mut fo = git2::FetchOptions::new();
    fo.remote_callbacks(super::remote::callbacks(config, creds.clone(), progress.clone()));
    let mut builder = git2::build::RepoBuilder::new();
    builder.fetch_options(fo);
    let repo = builder.clone(url, Path::new(dest)).map_err(super::remote::map_auth)?;
    let i = info(&repo)?;
    remember(&i);
    if submodules {
        super::worktree::update_submodules(&i.path, &[], creds, progress)?;
    }
    Ok(i)
}

/// The list of recent repositories older versions kept, for the first start
/// with a library.
pub fn recent() -> Vec<RecentRepo> {
    let Some(f) = super::config_dir().map(|d| d.join("recent.json")) else { return vec![] };
    let list: Vec<RecentRepo> = std::fs::read_to_string(f).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
    list.into_iter().filter(|r| Path::new(&r.path).join(".git").exists()).collect()
}

fn remember(i: &RepoInfo) {
    super::library::touch(&i.path, &i.name);
}
