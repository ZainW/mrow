//! A checkout of my own merge request's branch for a chat that edits: wherever the branch is
//! checked out already (the clone itself, or another of its worktrees), else a worktree of
//! Mrow's under its data folder with HEAD detached at the branch's tip. Mrow's worktree holds no
//! branch, so it never takes the user's branch from them, and the clone stays as they left it.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use super::checkouts;
use crate::data::{cli, paths};

/// How long one git call may take: a fetch stuck on the network is stopped after this.
const TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Clone, Debug, PartialEq)]
pub struct Workspace {
    pub folder: PathBuf,
    /// For Mrow's own worktree, detached at the branch's tip: the remote the branch is pushed to.
    pub detached_from: Option<String>,
}

/// The folder the agent may change: wherever `branch` is checked out already, else Mrow's
/// worktree of `clone` at its tip, fetched first from the remote that names `source` (a fork's
/// project, for a request from one) or `project`, then from the others until one has it.
pub fn prepare(clone: &Path, project: &str, source: Option<&str>, branch: &str) -> Result<Workspace, String> {
    prepare_in(&root(), clone, project, source, branch)
}

/// Whether a chat's saved folder still holds `branch`: Mrow's worktree for it, or a checkout on it.
pub fn fits(folder: &Path, project: &str, branch: &str) -> bool {
    fits_in(&root(), folder, project, branch)
}

fn root() -> PathBuf {
    paths::data_dir().join("worktrees")
}

fn fits_in(root: &Path, folder: &Path, project: &str, branch: &str) -> bool {
    if folder == mrow_folder(root, project, branch) {
        return folder.join(".git").is_file();
    }
    folder.is_dir() && git(folder, &["symbolic-ref", "--quiet", "--short", "HEAD"]).is_ok_and(|head| head.trim() == branch)
}

fn prepare_in(root: &Path, clone: &Path, project: &str, source: Option<&str>, branch: &str) -> Result<Workspace, String> {
    let fail = |error: String| format!("Couldn't check out {branch}: {}", error.trim());
    let run = |args: &[&str]| git(clone, args).map_err(fail);
    run(&["worktree", "prune"])?;
    let worktrees = worktrees(&run(&["worktree", "list", "--porcelain"])?);
    if let Some(found) = worktrees.iter().find(|w| w.branch.as_deref() == Some(branch)) {
        return Ok(Workspace { folder: found.path.clone(), detached_from: None });
    }
    let remotes = remotes(&run(&["remote", "-v"])?, project, source);
    let folder = mrow_folder(root, project, branch);
    if worktrees.iter().any(|w| w.path == folder) {
        return Ok(Workspace { folder, detached_from: remotes.first().cloned() });
    }
    let mut fetched = None;
    let mut errors = Vec::new();
    for remote in &remotes {
        match git(clone, &["fetch", "--quiet", remote, &format!("+refs/heads/{branch}:refs/remotes/{remote}/{branch}")]) {
            Ok(_) => {
                fetched = Some(remote.clone());
                break;
            }
            Err(e) => errors.push(format!("{remote}: {}", e.trim())),
        }
    }
    let local = git(clone, &["rev-parse", "--verify", "--quiet", &format!("refs/heads/{branch}")]).is_ok();
    let base = match (&fetched, local) {
        (_, true) => branch.to_string(),
        (Some(remote), false) => format!("{remote}/{branch}"),
        (None, false) if errors.is_empty() => return Err(fail("the clone has no remotes.".into())),
        (None, false) => return Err(fail(errors.join("\n"))),
    };
    if folder.exists() {
        return Err(fail(format!("{} is there already, and isn't a worktree of {}.", folder.display(), clone.display())));
    }
    if let Some(parent) = folder.parent() {
        std::fs::create_dir_all(parent).map_err(|e| fail(e.to_string()))?;
    }
    run(&["worktree", "add", "--quiet", "--detach", &folder.to_string_lossy(), &base])?;
    Ok(Workspace { folder, detached_from: fetched.or_else(|| remotes.first().cloned()) })
}

/// Where Mrow puts its worktree of `branch`: readable, with a hash of the project and branch so
/// "fix/rows" and "fix-rows" don't share one.
fn mrow_folder(root: &Path, project: &str, branch: &str) -> PathBuf {
    root.join(safe(project)).join(format!("{}-{:08x}", safe(branch), fnv(&format!("{project}\n{branch}")) as u32))
}

/// FNV-1a: stable across builds, unlike the standard library's hasher.
fn fnv(text: &str) -> u64 {
    text.bytes().fold(0xcbf29ce484222325, |hash, byte| (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3))
}

struct Worktree {
    path: PathBuf,
    branch: Option<String>,
}

/// The live worktrees (the clone's own included) from `git worktree list --porcelain`: those
/// git marks prunable, or whose folder is gone, are left out.
fn worktrees(listing: &str) -> Vec<Worktree> {
    listing
        .split("\n\n")
        .filter_map(|block| {
            let mut lines = block.lines();
            let path = PathBuf::from(lines.next()?.strip_prefix("worktree ")?);
            let mut branch = None;
            for line in lines {
                if line.starts_with("prunable") {
                    return None;
                }
                if let Some(b) = line.strip_prefix("branch refs/heads/") {
                    branch = Some(b.to_string());
                }
            }
            path.exists().then_some(Worktree { path, branch })
        })
        .collect()
}

/// The clone's remotes in the order to fetch from: the one naming the branch's own project
/// first, then the one naming the request's, then the rest.
fn remotes(listing: &str, project: &str, source: Option<&str>) -> Vec<String> {
    let mut found: Vec<(String, String)> = Vec::new();
    for line in listing.lines() {
        let mut words = line.split_whitespace();
        if let (Some(name), Some(url)) = (words.next(), words.next()) {
            if !found.iter().any(|(n, _)| n == name) {
                found.push((name.to_string(), url.to_string()));
            }
        }
    }
    let rank = |url: &str| match () {
        _ if source.is_some_and(|s| checkouts::names(url, s)) => 0,
        _ if checkouts::names(url, project) => 1,
        _ => 2,
    };
    found.sort_by_key(|(_, url)| rank(url));
    found.into_iter().map(|(name, _)| name).collect()
}

/// A branch or project as one folder name: "fix/rows" is "fix-rows".
fn safe(name: &str) -> String {
    name.chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') { c } else { '-' }).collect()
}

/// git's output, or what it said on stderr. It never asks for a password or a passphrase, and
/// a call that runs past `TIMEOUT` is stopped.
fn git(dir: &Path, args: &[&str]) -> Result<String, String> {
    let mut command = Command::new("git");
    command.arg("-C").arg(dir).args(args).env("PATH", paths::child_path()).env("GIT_TERMINAL_PROMPT", "0");
    if std::env::var_os("GIT_SSH_COMMAND").is_none() {
        command.env("GIT_SSH_COMMAND", "ssh -o BatchMode=yes");
    }
    command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    match cli::run_within(&mut command, None, TIMEOUT) {
        Err(e) => Err(e.to_string()),
        Ok((None, ..)) => Err(format!("git {} didn't finish within a minute.", args.first().unwrap_or(&""))),
        Ok((Some(status), out, _)) if status.success() => Ok(String::from_utf8_lossy(&out).into_owned()),
        Ok((Some(_), _, err)) => Err(String::from_utf8_lossy(&err).into_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// git with a throwaway identity and none of the machine's settings.
    fn sh(dir: &Path, args: &[&str]) -> String {
        let out = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["-c", "user.name=Robin", "-c", "user.email=robin@example.com", "-c", "init.defaultBranch=main"])
            .args(args)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    fn real(path: &Path) -> PathBuf {
        path.canonicalize().unwrap()
    }

    /// A bare remote at `base/acme/ledger.git` with `main` and `fix/rows`, and a clone of it on
    /// `main` at `base/ledger`.
    fn setup(name: &str) -> (PathBuf, PathBuf, PathBuf) {
        let base = std::env::temp_dir().join(format!("mrow-workspace-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("acme")).unwrap();
        let (remote, clone) = (base.join("acme/ledger.git"), base.join("ledger"));
        sh(&base, &["init", "--quiet", "--bare", &remote.to_string_lossy()]);
        sh(&base, &["clone", "--quiet", &remote.to_string_lossy(), &clone.to_string_lossy()]);
        sh(&clone, &["checkout", "--quiet", "-b", "main"]);
        sh(&clone, &["commit", "--quiet", "--allow-empty", "-m", "Start"]);
        sh(&clone, &["push", "--quiet", "origin", "main"]);
        sh(&clone, &["checkout", "--quiet", "-b", "fix/rows"]);
        sh(&clone, &["commit", "--quiet", "--allow-empty", "-m", "Fix rows"]);
        sh(&clone, &["push", "--quiet", "origin", "fix/rows"]);
        sh(&clone, &["checkout", "--quiet", "main"]);
        let root = base.join("data");
        (base, clone, root)
    }

    #[test]
    fn checks_out_the_branch_beside_the_clone() {
        let (base, clone, root) = setup("beside");
        let tip = sh(&clone, &["rev-parse", "fix/rows"]);

        // On the branch already: the clone itself.
        sh(&clone, &["checkout", "--quiet", "fix/rows"]);
        let found = prepare_in(&root, &clone, "acme/ledger", None, "fix/rows").unwrap();
        assert_eq!((real(&found.folder), found.detached_from), (real(&clone), None));
        assert!(fits_in(&root, &clone, "acme/ledger", "fix/rows"));

        // Elsewhere, with only the remote's branch: Mrow's worktree, detached at its tip, with
        // no local branch made, found again next time.
        sh(&clone, &["checkout", "--quiet", "main"]);
        assert!(!fits_in(&root, &clone, "acme/ledger", "fix/rows"), "the clone moved to main");
        sh(&clone, &["branch", "--quiet", "-D", "fix/rows"]);
        let made = prepare_in(&root, &clone, "acme/ledger", None, "fix/rows").unwrap();
        assert_eq!(made.folder, mrow_folder(&root, "acme/ledger", "fix/rows"));
        assert_eq!(made.detached_from.as_deref(), Some("origin"));
        assert_eq!(sh(&made.folder, &["rev-parse", "--abbrev-ref", "HEAD"]), "HEAD");
        assert_eq!(sh(&made.folder, &["rev-parse", "HEAD"]), tip);
        assert_eq!(sh(&clone, &["branch", "--list", "fix/rows"]), "", "no branch of the user's is made or taken");
        assert_eq!(sh(&clone, &["rev-parse", "--abbrev-ref", "HEAD"]), "main", "the clone stays where it was");
        assert!(fits_in(&root, &made.folder, "acme/ledger", "fix/rows"));
        assert!(!fits_in(&root, &made.folder, "acme/ledger", "main"));

        // Reused as it is, changes and all.
        std::fs::write(made.folder.join("draft.txt"), "wip").unwrap();
        assert_eq!(prepare_in(&root, &clone, "acme/ledger", None, "fix/rows"), Ok(made.clone()));
        assert!(made.folder.join("draft.txt").exists());

        // A branch only the clone has: no fetch needed, and the branch stays free for the user.
        sh(&clone, &["branch", "local-only"]);
        let local = prepare_in(&root, &clone, "acme/ledger", None, "local-only").unwrap();
        assert_eq!(local.folder, mrow_folder(&root, "acme/ledger", "local-only"));
        sh(&clone, &["checkout", "--quiet", "local-only"]);

        let gone = prepare_in(&root, &clone, "acme/ledger", None, "nowhere").unwrap_err();
        assert!(gone.starts_with("Couldn't check out nowhere: "), "{gone}");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn a_deleted_worktree_is_made_again() {
        let (base, clone, root) = setup("pruned");
        let made = prepare_in(&root, &clone, "acme/ledger", None, "fix/rows").unwrap();
        std::fs::remove_dir_all(&made.folder).unwrap();
        assert!(!fits_in(&root, &made.folder, "acme/ledger", "fix/rows"));
        let listing = sh(&clone, &["worktree", "list", "--porcelain"]);
        assert!(listing.contains("prunable"), "{listing}");
        assert!(worktrees(&listing).iter().all(|w| w.path != made.folder));
        assert_eq!(prepare_in(&root, &clone, "acme/ledger", None, "fix/rows"), Ok(made.clone()));
        assert!(made.folder.join(".git").is_file());

        // A worktree still listed on the branch but gone from disk isn't the place either.
        sh(&clone, &["worktree", "add", "--quiet", &base.join("elsewhere").to_string_lossy(), "fix/rows"]);
        std::fs::remove_dir_all(base.join("elsewhere")).unwrap();
        let listing = format!("worktree {}\nHEAD 0\nbranch refs/heads/fix/rows\n", base.join("elsewhere").display());
        assert!(worktrees(&listing).is_empty());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn fetches_into_a_single_branch_clone() {
        let (base, _, root) = setup("single");
        let single = base.join("single");
        sh(&base, &["clone", "--quiet", "--single-branch", "--branch", "main", &base.join("acme/ledger.git").to_string_lossy(), &single.to_string_lossy()]);
        let made = prepare_in(&root, &single, "acme/ledger", None, "fix/rows").unwrap();
        assert_eq!(sh(&made.folder, &["log", "-1", "--format=%s"]), "Fix rows");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn a_forks_branch_comes_from_the_fork() {
        let (base, clone, root) = setup("fork");
        let fork = base.join("robin/ledger.git");
        std::fs::create_dir_all(base.join("robin")).unwrap();
        sh(&base, &["clone", "--quiet", "--bare", &base.join("acme/ledger.git").to_string_lossy(), &fork.to_string_lossy()]);
        let work = base.join("fork-work");
        sh(&base, &["clone", "--quiet", &fork.to_string_lossy(), &work.to_string_lossy()]);
        sh(&work, &["checkout", "--quiet", "-b", "forked"]);
        sh(&work, &["commit", "--quiet", "--allow-empty", "-m", "From the fork"]);
        sh(&work, &["push", "--quiet", "origin", "forked"]);
        // "upstream" lists first and names the request's project; the fork is tried first all the same.
        sh(&clone, &["remote", "rename", "origin", "upstream"]);
        sh(&clone, &["remote", "add", "robin", &fork.to_string_lossy()]);
        let made = prepare_in(&root, &clone, "acme/ledger", Some("robin/ledger"), "forked").unwrap();
        assert_eq!(made.detached_from.as_deref(), Some("robin"));
        assert_eq!(sh(&made.folder, &["log", "-1", "--format=%s"]), "From the fork");
        // Not knowing the fork, it tries the other remotes when the first doesn't have the branch.
        let other = prepare_in(&root, &clone, "acme/ledger", None, "forked").unwrap();
        assert_eq!(other.folder, made.folder);
        sh(&clone, &["worktree", "remove", "--force", &made.folder.to_string_lossy()]);
        let retried = prepare_in(&root, &clone, "acme/ledger", None, "forked").unwrap();
        assert_eq!(retried.detached_from.as_deref(), Some("robin"));
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn folder_names_dont_collide() {
        let root = Path::new("/data");
        assert_ne!(mrow_folder(root, "acme/ledger", "fix/rows"), mrow_folder(root, "acme/ledger", "fix-rows"));
        assert_ne!(mrow_folder(root, "a/b-c", "x"), mrow_folder(root, "a-b/c", "x"));
        assert_eq!(mrow_folder(root, "acme/ledger", "fix/rows"), mrow_folder(root, "acme/ledger", "fix/rows"));
        assert!(mrow_folder(root, "acme/ledger", "fix/rows").to_string_lossy().starts_with("/data/acme-ledger/fix-rows-"));
    }
}
