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

/// In the git folder of a worktree of Mrow's: the remote its branch came from.
const REMOTE_FILE: &str = "mrow-remote";

#[derive(Clone, Debug, PartialEq)]
pub struct Workspace {
    pub folder: PathBuf,
    /// For Mrow's own worktree, with HEAD detached: the remote the branch is pushed to.
    pub detached_from: Option<String>,
    /// Mrow's worktree was put at the branch's tip as just fetched. One kept as it was (with
    /// changes, or commits of its own) may be behind it.
    pub at_tip: bool,
}

/// The folder the agent may change: wherever `branch` is checked out already, else Mrow's
/// worktree of `clone`, fetched first from the remote that names `source` (a fork's project,
/// for a request from one) or `project`, then from the others until one has it. A fork's branch
/// is only ever Mrow's worktree, fetched from the fork: a local branch of the same name is
/// another one.
pub fn prepare(clone: &Path, project: &str, source: Option<&str>, branch: &str) -> Result<Workspace, String> {
    prepare_in(&root(), clone, project, source, branch)
}

/// A chat's saved folder as its workspace, if it still holds `branch`: Mrow's worktree of
/// `clone` for it, or (for a branch not from a fork) a checkout on it.
pub fn reopen(folder: &Path, clone: Option<&Path>, project: &str, source: Option<&str>, branch: &str) -> Option<Workspace> {
    fits_in(&root(), folder, clone, project, source, branch).then(|| Workspace {
        folder: folder.to_path_buf(),
        detached_from: remote_of(folder),
        at_tip: false,
    })
}

/// Whether a chat's folder still holds `branch`, as `reopen` decides.
pub fn fits(folder: &Path, clone: Option<&Path>, project: &str, source: Option<&str>, branch: &str) -> bool {
    fits_in(&root(), folder, clone, project, source, branch)
}

fn root() -> PathBuf {
    paths::data_dir().join("worktrees")
}

fn from_fork(project: &str, source: Option<&str>) -> bool {
    source.is_some_and(|s| !s.eq_ignore_ascii_case(project))
}

fn fits_in(root: &Path, folder: &Path, clone: Option<&Path>, project: &str, source: Option<&str>, branch: &str) -> bool {
    if clone.is_some_and(|c| same(folder, &mrow_folder(root, c, project, branch))) {
        return folder.join(".git").is_file();
    }
    !from_fork(project, source) && folder.is_dir() && git(folder, &["symbolic-ref", "--quiet", "--short", "HEAD"]).is_ok_and(|head| head.trim() == branch)
}

fn prepare_in(root: &Path, clone: &Path, project: &str, source: Option<&str>, branch: &str) -> Result<Workspace, String> {
    let fail = |error: String| format!("Couldn't check out {branch}: {}", error.trim());
    let run = |args: &[&str]| git(clone, args).map_err(fail);
    let fork = from_fork(project, source);
    run(&["worktree", "prune"])?;
    let worktrees = worktrees(&run(&["worktree", "list", "--porcelain"])?);
    if let Some(found) = worktrees.iter().find(|w| !fork && w.branch.as_deref() == Some(branch)) {
        return Ok(Workspace { folder: found.path.clone(), detached_from: None, at_tip: false });
    }
    let folder = mrow_folder(root, clone, project, branch);
    let existing = worktrees.iter().any(|w| same(&w.path, &folder));
    let kept = existing.then(|| remote_of(&folder)).flatten();
    let mut remotes = remotes(&run(&["remote", "-v"])?, project, source);
    if fork {
        remotes.retain(|(_, rank)| *rank == 0);
    }
    let mut remotes: Vec<String> = remotes.into_iter().map(|(name, _)| name).collect();
    if let Some(at) = kept.as_ref().and_then(|k| remotes.iter().position(|r| r == k)) {
        let first = remotes.remove(at);
        remotes.insert(0, first);
    }
    let batch = batch_ssh(
        std::env::var_os("GIT_SSH_COMMAND").is_some() || std::env::var_os("GIT_SSH").is_some(),
        &git(clone, &["config", "--get", "core.sshCommand"]).unwrap_or_default(),
    );
    let mut fetched = None;
    let mut errors = Vec::new();
    for remote in &remotes {
        match fetch(clone, remote, branch, batch) {
            Ok(()) => {
                fetched = Some(remote.clone());
                break;
            }
            Err(e) => errors.push(format!("{remote}: {}", e.trim())),
        }
    }
    let tip = fetched.as_ref().map(|remote| format!("refs/remotes/{remote}/{branch}"));
    let local = format!("refs/heads/{branch}");
    let has_local = !fork && git(clone, &["rev-parse", "--verify", "--quiet", &local]).is_ok();
    // The local branch when it holds everything fetched (and maybe commits not pushed yet).
    let base = match (tip, has_local) {
        (Some(tip), true) if git(clone, &["merge-base", "--is-ancestor", &tip, &local]).is_ok() => Some(local),
        (Some(tip), _) => Some(tip),
        (None, true) => Some(local),
        (None, false) => None,
    };
    let detached_from = fetched.or(kept).or_else(|| remotes.first().cloned());
    if existing {
        // Moved to the tip when that loses nothing: no changes, and no commits of its own.
        let clean = git(&folder, &["status", "--porcelain"]).is_ok_and(|s| s.trim().is_empty());
        let behind = |base: &str| git(&folder, &["merge-base", "--is-ancestor", "HEAD", base]).is_ok();
        let at_tip = base.is_some_and(|base| clean && behind(&base) && git(&folder, &["checkout", "--quiet", "--detach", &base]).is_ok());
        if let Some(remote) = &detached_from {
            keep_remote(&folder, remote);
        }
        return Ok(Workspace { folder, detached_from, at_tip });
    }
    let base = match base {
        Some(base) => base,
        None if errors.is_empty() && fork => return Err(fail(format!("none of the clone's remotes is {}.", source.unwrap_or(project)))),
        None if errors.is_empty() => return Err(fail("the clone has no remotes.".into())),
        None => return Err(fail(errors.join("\n"))),
    };
    if folder.exists() {
        return Err(fail(format!("{} is there already, and isn't a worktree of {}.", folder.display(), clone.display())));
    }
    if let Some(parent) = folder.parent() {
        std::fs::create_dir_all(parent).map_err(|e| fail(e.to_string()))?;
    }
    run(&["worktree", "add", "--quiet", "--detach", &folder.to_string_lossy(), &base])?;
    if let Some(remote) = &detached_from {
        keep_remote(&folder, remote);
    }
    Ok(Workspace { folder, detached_from, at_tip: true })
}

/// The remote a worktree of Mrow's came from, as `keep_remote` noted it.
fn remote_of(folder: &Path) -> Option<String> {
    let dir = git(folder, &["rev-parse", "--absolute-git-dir"]).ok()?;
    let remote = std::fs::read_to_string(Path::new(dir.trim()).join(REMOTE_FILE)).ok()?;
    Some(remote.trim().to_string()).filter(|r| !r.is_empty())
}

fn keep_remote(folder: &Path, remote: &str) {
    if let Ok(dir) = git(folder, &["rev-parse", "--absolute-git-dir"]) {
        let _ = std::fs::write(Path::new(dir.trim()).join(REMOTE_FILE), format!("{remote}\n"));
    }
}

/// Whether two paths are the same folder: git lists worktrees by their real paths, and the data
/// folder may be reached through a link.
fn same(a: &Path, b: &Path) -> bool {
    a == b || matches!((a.canonicalize(), b.canonicalize()), (Ok(a), Ok(b)) if a == b)
}

/// Where Mrow puts its worktree of `branch` for `clone`: readable, with a hash of the clone,
/// project and branch so "fix/rows" and "fix-rows", or two clones of one project, don't share one.
fn mrow_folder(root: &Path, clone: &Path, project: &str, branch: &str) -> PathBuf {
    let clone = clone.canonicalize().unwrap_or_else(|_| clone.to_path_buf());
    let hash = fnv(&format!("{}\n{project}\n{branch}", clone.display())) as u32;
    root.join(safe(project)).join(format!("{}-{hash:08x}", safe(branch)))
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

/// The clone's remotes in the order to fetch from, each with its rank: 0 for the one naming the
/// branch's own project, 1 for the request's, 2 for the rest.
fn remotes(listing: &str, project: &str, source: Option<&str>) -> Vec<(String, u8)> {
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
    let mut ranked: Vec<(String, u8)> = found.into_iter().map(|(name, url)| (name, rank(&url))).collect();
    ranked.sort_by_key(|(_, rank)| *rank);
    ranked
}

/// A branch or project as one folder name: "fix/rows" is "fix-rows".
fn safe(name: &str) -> String {
    name.chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') { c } else { '-' }).collect()
}

/// Whether a fetch runs ssh in batch mode, so it never waits on a passphrase: only when the user
/// hasn't set up ssh for git themselves (`GIT_SSH_COMMAND`, `GIT_SSH` or `core.sshCommand`).
fn batch_ssh(env_set: bool, configured: &str) -> bool {
    !env_set && configured.trim().is_empty()
}

fn fetch(clone: &Path, remote: &str, branch: &str, batch: bool) -> Result<(), String> {
    let refspec = format!("+refs/heads/{branch}:refs/remotes/{remote}/{branch}");
    let ssh = batch.then_some(("GIT_SSH_COMMAND", "ssh -o BatchMode=yes"));
    run_git(clone, &["fetch", "--quiet", remote, &refspec], ssh).map(|_| ())
}

fn git(dir: &Path, args: &[&str]) -> Result<String, String> {
    run_git(dir, args, None)
}

/// git's output, or what it said on stderr. It never asks for a password, and a call that runs
/// past `TIMEOUT` is stopped.
fn run_git(dir: &Path, args: &[&str], env: Option<(&str, &str)>) -> Result<String, String> {
    let mut command = Command::new("git");
    command.arg("-C").arg(dir).args(args).env("PATH", paths::child_path()).env("GIT_TERMINAL_PROMPT", "0");
    if let Some((key, value)) = env {
        command.env(key, value);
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

    const P: &str = "acme/ledger";

    #[test]
    fn checks_out_the_branch_beside_the_clone() {
        let (base, clone, root) = setup("beside");
        let tip = sh(&clone, &["rev-parse", "fix/rows"]);

        // On the branch already: the clone itself.
        sh(&clone, &["checkout", "--quiet", "fix/rows"]);
        let found = prepare_in(&root, &clone, P, None, "fix/rows").unwrap();
        assert_eq!((real(&found.folder), found.detached_from), (real(&clone), None));
        assert!(fits_in(&root, &clone, Some(&clone), P, None, "fix/rows"));

        // Elsewhere, with only the remote's branch: Mrow's worktree, detached at its tip, with
        // no local branch made, found again next time.
        sh(&clone, &["checkout", "--quiet", "main"]);
        assert!(!fits_in(&root, &clone, Some(&clone), P, None, "fix/rows"), "the clone moved to main");
        sh(&clone, &["branch", "--quiet", "-D", "fix/rows"]);
        let made = prepare_in(&root, &clone, P, None, "fix/rows").unwrap();
        assert_eq!(made.folder, mrow_folder(&root, &clone, P, "fix/rows"));
        assert_eq!((made.detached_from.as_deref(), made.at_tip), (Some("origin"), true));
        assert_eq!(sh(&made.folder, &["rev-parse", "--abbrev-ref", "HEAD"]), "HEAD");
        assert_eq!(sh(&made.folder, &["rev-parse", "HEAD"]), tip);
        assert_eq!(sh(&clone, &["branch", "--list", "fix/rows"]), "", "no branch of the user's is made or taken");
        assert_eq!(sh(&clone, &["rev-parse", "--abbrev-ref", "HEAD"]), "main", "the clone stays where it was");
        assert!(fits_in(&root, &made.folder, Some(&clone), P, None, "fix/rows"));
        assert!(!fits_in(&root, &made.folder, Some(&clone), P, None, "main"));
        assert_eq!(reopen_in(&root, &made.folder, &clone, "fix/rows").and_then(|w| w.detached_from).as_deref(), Some("origin"));

        // Reused as it is, changes and all.
        std::fs::write(made.folder.join("draft.txt"), "wip").unwrap();
        assert_eq!(prepare_in(&root, &clone, P, None, "fix/rows"), Ok(Workspace { at_tip: false, ..made.clone() }));
        assert!(made.folder.join("draft.txt").exists());

        // A branch only the clone has: no fetch needed, and the branch stays free for the user.
        sh(&clone, &["branch", "local-only"]);
        let local = prepare_in(&root, &clone, P, None, "local-only").unwrap();
        assert_eq!(local.folder, mrow_folder(&root, &clone, P, "local-only"));
        sh(&clone, &["checkout", "--quiet", "local-only"]);

        let gone = prepare_in(&root, &clone, P, None, "nowhere").unwrap_err();
        assert!(gone.starts_with("Couldn't check out nowhere: "), "{gone}");
        let _ = std::fs::remove_dir_all(&base);
    }

    fn reopen_in(root: &Path, folder: &Path, clone: &Path, branch: &str) -> Option<Workspace> {
        fits_in(root, folder, Some(clone), P, None, branch).then(|| Workspace { folder: folder.to_path_buf(), detached_from: remote_of(folder), at_tip: false })
    }

    /// Commits "subject" to `branch` of the remote from a second clone, as another machine would.
    fn push_from_elsewhere(base: &Path, branch: &str, subject: &str) -> String {
        let other = base.join("elsewhere");
        if !other.exists() {
            sh(base, &["clone", "--quiet", &base.join("acme/ledger.git").to_string_lossy(), &other.to_string_lossy()]);
        }
        sh(&other, &["fetch", "--quiet", "origin"]);
        sh(&other, &["checkout", "--quiet", "-B", branch, &format!("origin/{branch}")]);
        sh(&other, &["commit", "--quiet", "--allow-empty", "-m", subject]);
        sh(&other, &["push", "--quiet", "origin", branch]);
        sh(&other, &["rev-parse", "HEAD"])
    }

    #[test]
    fn a_stale_local_branch_gives_way_to_the_remotes() {
        let (base, clone, root) = setup("stale");
        // The local fix/rows is behind: the worktree starts from what was pushed since.
        let pushed = push_from_elsewhere(&base, "fix/rows", "Pushed from elsewhere");
        let made = prepare_in(&root, &clone, P, None, "fix/rows").unwrap();
        assert_eq!(sh(&made.folder, &["rev-parse", "HEAD"]), pushed);
        sh(&clone, &["worktree", "remove", "--force", &made.folder.to_string_lossy()]);

        // A local branch ahead of the remote holds commits not pushed yet: it's the base.
        sh(&clone, &["checkout", "--quiet", "fix/rows"]);
        sh(&clone, &["merge", "--quiet", "--ff-only", "origin/fix/rows"]);
        sh(&clone, &["commit", "--quiet", "--allow-empty", "-m", "Not pushed"]);
        let ahead = sh(&clone, &["rev-parse", "HEAD"]);
        sh(&clone, &["checkout", "--quiet", "main"]);
        let made = prepare_in(&root, &clone, P, None, "fix/rows").unwrap();
        assert_eq!(sh(&made.folder, &["rev-parse", "HEAD"]), ahead);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn a_clean_worktree_moves_to_the_new_tip() {
        let (base, clone, root) = setup("forward");
        sh(&clone, &["branch", "--quiet", "-D", "fix/rows"]);
        let made = prepare_in(&root, &clone, P, None, "fix/rows").unwrap();
        let pushed = push_from_elsewhere(&base, "fix/rows", "Pushed from elsewhere");
        let again = prepare_in(&root, &clone, P, None, "fix/rows").unwrap();
        assert_eq!((again.folder.as_path(), again.at_tip), (made.folder.as_path(), true));
        assert_eq!(sh(&made.folder, &["rev-parse", "HEAD"]), pushed);

        // With changes, or with a commit of its own, it stays where it is.
        std::fs::write(made.folder.join("draft.txt"), "wip").unwrap();
        push_from_elsewhere(&base, "fix/rows", "Pushed again");
        assert!(!prepare_in(&root, &clone, P, None, "fix/rows").unwrap().at_tip);
        assert_eq!(sh(&made.folder, &["rev-parse", "HEAD"]), pushed);
        std::fs::remove_file(made.folder.join("draft.txt")).unwrap();
        sh(&made.folder, &["commit", "--quiet", "--allow-empty", "-m", "The agent's"]);
        let own = sh(&made.folder, &["rev-parse", "HEAD"]);
        assert!(!prepare_in(&root, &clone, P, None, "fix/rows").unwrap().at_tip);
        assert_eq!(sh(&made.folder, &["rev-parse", "HEAD"]), own);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn a_data_folder_through_a_link_is_found_again() {
        let (base, clone, _) = setup("linked");
        std::fs::create_dir_all(base.join("real-data")).unwrap();
        std::os::unix::fs::symlink(base.join("real-data"), base.join("data-link")).unwrap();
        let root = base.join("data-link");
        let made = prepare_in(&root, &clone, P, None, "fix/rows").unwrap();
        assert_eq!(prepare_in(&root, &clone, P, None, "fix/rows").map(|w| w.folder), Ok(made.folder.clone()));
        assert!(fits_in(&root, &real(&made.folder), Some(&clone), P, None, "fix/rows"));
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn a_deleted_worktree_is_made_again() {
        let (base, clone, root) = setup("pruned");
        let made = prepare_in(&root, &clone, P, None, "fix/rows").unwrap();
        std::fs::remove_dir_all(&made.folder).unwrap();
        assert!(!fits_in(&root, &made.folder, Some(&clone), P, None, "fix/rows"));
        let listing = sh(&clone, &["worktree", "list", "--porcelain"]);
        assert!(listing.contains("prunable"), "{listing}");
        assert!(worktrees(&listing).iter().all(|w| w.path != made.folder));
        assert_eq!(prepare_in(&root, &clone, P, None, "fix/rows"), Ok(made.clone()));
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
        let made = prepare_in(&root, &single, P, None, "fix/rows").unwrap();
        assert_eq!(sh(&made.folder, &["log", "-1", "--format=%s"]), "Fix rows");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn two_clones_get_a_worktree_each() {
        let (base, clone, root) = setup("two");
        let second = base.join("second");
        sh(&base, &["clone", "--quiet", &base.join("acme/ledger.git").to_string_lossy(), &second.to_string_lossy()]);
        let one = prepare_in(&root, &clone, P, None, "fix/rows").unwrap();
        let other = prepare_in(&root, &second, P, None, "fix/rows").unwrap();
        assert_ne!(one.folder, other.folder);
        assert!(!fits_in(&root, &one.folder, Some(&second), P, None, "fix/rows"), "the other clone's worktree isn't this one's");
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
        let made = prepare_in(&root, &clone, P, Some("robin/ledger"), "forked").unwrap();
        assert_eq!(made.detached_from.as_deref(), Some("robin"));
        assert_eq!(sh(&made.folder, &["log", "-1", "--format=%s"]), "From the fork");
        // Not knowing the fork, it tries the other remotes when the first doesn't have the branch.
        let other = prepare_in(&root, &clone, P, None, "forked").unwrap();
        assert_eq!(other.detached_from.as_deref(), Some("robin"));
        sh(&clone, &["worktree", "remove", "--force", &other.folder.to_string_lossy()]);
        let retried = prepare_in(&root, &clone, P, None, "forked").unwrap();
        assert_eq!(retried.detached_from.as_deref(), Some("robin"));
        assert_eq!(remote_of(&retried.folder).as_deref(), Some("robin"), "noted for reopening");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn a_forks_branch_never_takes_a_local_one_of_the_same_name() {
        let (base, clone, root) = setup("fork-name");
        let fork = base.join("robin/ledger.git");
        std::fs::create_dir_all(base.join("robin")).unwrap();
        sh(&base, &["clone", "--quiet", "--bare", &base.join("acme/ledger.git").to_string_lossy(), &fork.to_string_lossy()]);
        let work = base.join("fork-work");
        sh(&base, &["clone", "--quiet", &fork.to_string_lossy(), &work.to_string_lossy()]);
        sh(&work, &["checkout", "--quiet", "fix/rows"]);
        sh(&work, &["commit", "--quiet", "--allow-empty", "-m", "Robin's fix/rows"]);
        sh(&work, &["push", "--quiet", "origin", "fix/rows"]);
        sh(&clone, &["remote", "add", "robin", &fork.to_string_lossy()]);
        // The user's own fix/rows is checked out in the clone: it's another branch.
        sh(&clone, &["checkout", "--quiet", "fix/rows"]);
        let made = prepare_in(&root, &clone, P, Some("robin/ledger"), "fix/rows").unwrap();
        assert_eq!(made.folder, mrow_folder(&root, &clone, P, "fix/rows"));
        assert_eq!((made.detached_from.as_deref(), sh(&made.folder, &["log", "-1", "--format=%s"]).as_str()), (Some("robin"), "Robin's fix/rows"));
        assert!(!fits_in(&root, &clone, Some(&clone), P, Some("robin/ledger"), "fix/rows"));
        assert!(fits_in(&root, &made.folder, Some(&clone), P, Some("robin/ledger"), "fix/rows"));
        // Without a remote for the fork, there's nothing to check out.
        let (base2, clone2, root2) = setup("fork-none");
        let none = prepare_in(&root2, &clone2, P, Some("robin/ledger"), "fix/rows").unwrap_err();
        assert!(none.contains("robin/ledger"), "{none}");
        let _ = std::fs::remove_dir_all(&base);
        let _ = std::fs::remove_dir_all(&base2);
    }

    #[test]
    fn the_users_ssh_setup_is_left_alone() {
        assert!(batch_ssh(false, ""));
        assert!(batch_ssh(false, "\n"));
        assert!(!batch_ssh(true, ""), "GIT_SSH_COMMAND or GIT_SSH set");
        assert!(!batch_ssh(false, "ssh -i ~/.ssh/work\n"), "core.sshCommand set");
    }

    #[test]
    fn folder_names_dont_collide() {
        let (root, clone) = (Path::new("/data"), Path::new("/nowhere/ledger"));
        let folder = |clone: &Path, project: &str, branch: &str| mrow_folder(root, clone, project, branch);
        assert_ne!(folder(clone, P, "fix/rows"), folder(clone, P, "fix-rows"));
        assert_ne!(folder(clone, "a/b-c", "x"), folder(clone, "a-b/c", "x"));
        assert_ne!(folder(clone, P, "fix/rows"), folder(Path::new("/nowhere/ledger-2"), P, "fix/rows"));
        assert_eq!(folder(clone, P, "fix/rows"), folder(clone, P, "fix/rows"));
        assert!(folder(clone, P, "fix/rows").to_string_lossy().starts_with("/data/acme-ledger/fix-rows-"));
    }
}
