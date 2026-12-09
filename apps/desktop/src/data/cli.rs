//! A forge's command-line client (`glab` or `gh`), which holds the token in the keychain so this
//! app never sees it. Calls block; run them off the UI thread.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::Path;
use std::process::{Command, ExitStatus, Stdio};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use serde::de::DeserializeOwned;
use serde_json::Value;

use super::prefs;

#[derive(Clone, Debug)]
pub struct Cli {
    /// "glab", "gh".
    pub name: &'static str,
    /// "GitLab", "GitHub", for messages.
    pub service: &'static str,
    pub env: &'static [(&'static str, &'static str)],
    pub login_command: &'static str,
    is_gitlab: bool,
    /// The host to ask instead of the one in Settings.
    on: Option<String>,
}

/// Found once per CLI; the first fetches run at the same time, hence the lock.
static RESOLVED: LazyLock<Mutex<HashMap<&'static str, String>>> = LazyLock::new(Default::default);

/// Longer than any sane request; a stuck CLI (network, keychain prompt) is stopped after this.
const TIMEOUT: Duration = Duration::from_secs(60);

impl Cli {
    pub fn glab() -> Cli {
        Cli { name: "glab", service: "GitLab", env: &[("GLAB_NO_PROMPT", "1")], login_command: "glab auth login", is_gitlab: true, on: None }
    }

    pub fn gh() -> Cli {
        Cli {
            name: "gh",
            service: "GitHub",
            env: &[("GH_PROMPT_DISABLED", "1"), ("GH_NO_UPDATE_NOTIFIER", "1"), ("GH_NO_EXTENSION_UPDATE_NOTIFIER", "1")],
            login_command: "gh auth login",
            is_gitlab: false,
            on: None,
        }
    }

    fn custom_path(&self) -> String {
        prefs::read(|p| if self.is_gitlab { p.glab_path.trim().to_string() } else { p.gh_path.trim().to_string() })
    }

    /// Asks `host` whatever Settings says, blank being the CLI's default. None leaves
    /// Settings' host.
    pub fn on(mut self, host: Option<String>) -> Cli {
        self.on = host;
        self
    }

    /// The host from Settings (or the one given to `on`), blank for the CLI's default.
    pub fn host(&self) -> String {
        match &self.on {
            Some(host) => canonical_host(host),
            None => prefs::read(|p| canonical_host(if self.is_gitlab { &p.hostname } else { &p.github_host })),
        }
    }

    /// The host a call goes to, by name: `host`, or the one the CLI would pick for itself. Every
    /// call names it, so a change to the CLI's default can't send one somewhere else.
    pub fn resolve_host(&self) -> Result<String, String> {
        let host = self.host();
        if !host.is_empty() {
            return Ok(host);
        }
        let named: &[&str] = if self.is_gitlab { &["GITLAB_HOST", "GITLAB_URI", "GL_HOST"] } else { &["GH_HOST"] };
        if let Some(host) = named.iter().filter_map(|name| std::env::var(name).ok()).map(|v| canonical_host(&v)).find(|v| !v.is_empty()) {
            return Ok(host);
        }
        if self.is_gitlab {
            let host = canonical_host(&String::from_utf8_lossy(&self.run(&["config".into(), "get".into(), "host".into()], None)?));
            return Ok(if host.is_empty() { "gitlab.com".into() } else { host });
        }
        // gh has no command naming its default: it's the one host signed in to, else github.com.
        let (status, out, err) = self.output(&["auth".into(), "status".into()], None)?;
        match gh_hosts(&format!("{}\n{}", String::from_utf8_lossy(&out), String::from_utf8_lossy(&err))).as_slice() {
            [one] => Ok(one.clone()),
            [] if !status.success() => Err(self.tidy(&String::from_utf8_lossy(&err), status.code().unwrap_or(-1))),
            _ => Ok("github.com".into()),
        }
    }

    pub fn executable(&self) -> Result<String, String> {
        let custom = self.custom_path();
        if !custom.is_empty() {
            if !is_executable(&custom) {
                return Err(format!("{} isn't at {custom}. Fix the path in Settings.", self.name));
            }
            return Ok(custom);
        }
        if let Some(known) = RESOLVED.lock().unwrap().get(self.name) {
            return Ok(known.clone());
        }
        // An app opened from Finder gets a minimal PATH, so the usual places come first.
        let candidates = super::paths::tool_dirs();
        let found = candidates.iter().map(|d| d.join(self.name).to_string_lossy().into_owned()).find(|p| is_executable(p)).or_else(|| {
            let out = Command::new(super::paths::login_shell()).args(["-lc", &format!("command -v {}", self.name)]).stderr(Stdio::null()).output().ok()?;
            let path = String::from_utf8_lossy(&out.stdout).trim().to_string();
            (!path.is_empty() && is_executable(&path)).then_some(path)
        });
        match found {
            Some(path) => {
                RESOLVED.lock().unwrap().insert(self.name, path.clone());
                Ok(path)
            }
            None => Err(format!("Couldn't find {0}. Install it ({1}) or set its path in Settings.", self.name, super::paths::install_hint(self.name))),
        }
    }

    /// `<cli> api …` against `resolve_host`, returning the response body.
    pub fn api(&self, args: &[String], input: Option<&[u8]>) -> Result<Vec<u8>, String> {
        let mut all = vec!["api".to_string(), "--hostname".into(), self.resolve_host()?];
        all.extend(args.iter().cloned());
        self.run(&all, input)
    }

    pub fn api_json<T: DeserializeOwned>(&self, path: &str) -> Result<T, String> {
        let data = self.api(&[path.to_string()], None)?;
        serde_json::from_slice(&data).map_err(|e| format!("{} sent something unexpected: {e}", self.service))
    }

    /// A request with a JSON body, sent on stdin: no field parsing, no placeholders expanded
    /// inside it, and no limit on how long a comment can be.
    pub fn send(&self, path: &str, method: &str, json: &Value) -> Result<Vec<u8>, String> {
        let body = serde_json::to_vec(json).map_err(|e| e.to_string())?;
        let args: Vec<String> = ["-X", method, "-H", "Content-Type: application/json", "--input", "-", path].into_iter().map(String::from).collect();
        self.api(&args, Some(&body))
    }

    /// A GraphQL query, with string variables as `-f name=value` and numbers as `-F name=value`.
    pub fn graphql<T: DeserializeOwned>(&self, query: &str, vars: &[(&str, Option<String>)], numbers: &[(&str, i64)]) -> Result<T, String> {
        let mut args = vec!["graphql".to_string(), "-f".into(), format!("query={query}")];
        let mut vars: Vec<_> = vars.iter().collect();
        vars.sort_by_key(|(k, _)| *k);
        for (name, value) in vars {
            if let Some(value) = value {
                args.push("-f".into());
                args.push(format!("{name}={value}"));
            }
        }
        for (name, value) in numbers {
            args.push("-F".into());
            args.push(format!("{name}={value}"));
        }
        let data = self.api(&args, None)?;
        #[derive(serde::Deserialize)]
        struct Response<T> {
            data: Option<T>,
            errors: Option<Vec<GqlError>>,
        }
        #[derive(serde::Deserialize)]
        struct GqlError {
            message: String,
        }
        let response: Response<T> = serde_json::from_slice(&data).map_err(|e| format!("{} sent something unexpected: {e}", self.service))?;
        match (response.data, response.errors) {
            (Some(data), _) => Ok(data),
            (None, Some(errors)) if !errors.is_empty() => Err(errors.into_iter().map(|e| e.message).collect::<Vec<_>>().join("\n")),
            _ => Err(format!("{} returned no data.", self.service)),
        }
    }

    pub fn run(&self, args: &[String], input: Option<&[u8]>) -> Result<Vec<u8>, String> {
        let (status, stdout, stderr) = self.output(args, input)?;
        if status.success() {
            return Ok(stdout);
        }
        let message = String::from_utf8_lossy(if stderr.is_empty() { &stdout } else { &stderr }).to_string();
        Err(self.tidy(&message, status.code().unwrap_or(-1)))
    }

    /// Runs the CLI to its end, however it ends: its status, stdout and stderr.
    fn output(&self, args: &[String], input: Option<&[u8]>) -> Result<(ExitStatus, Vec<u8>, Vec<u8>), String> {
        let path = self.executable()?;
        let mut cmd = Command::new(&path);
        cmd.args(args);
        cmd.env("PATH", super::paths::child_path()).env("NO_COLOR", "1");
        for (k, v) in self.env {
            cmd.env(k, v);
        }
        cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
        cmd.stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() });
        let (status, stdout, stderr) = run_within(&mut cmd, input, TIMEOUT).map_err(|e| format!("Couldn't run {}: {e}", self.name))?;
        let status = status.ok_or_else(|| format!("{} didn't answer within a minute, so Mrow stopped it.", self.name))?;
        Ok((status, stdout, stderr))
    }

    /// The CLIs' errors come boxed with ANSI art and blank lines; keep the words.
    pub fn tidy(&self, message: &str, status: i32) -> String {
        let lines: Vec<&str> = message.lines().map(str::trim).filter(|l| !l.is_empty() && *l != "ERROR").collect();
        if lines.is_empty() {
            return format!("{} exited with status {status}.", self.name);
        }
        let text = lines.join(" ");
        let lower = text.to_lowercase();
        // The HTTP status, not any "401" (merge request !401, line 4010…).
        let auth = lower.contains("unauthorized")
            || lower.contains("invalid_token")
            || lower.contains("bad credentials")
            || lower.contains("not logged in")
            || lower.contains("gh auth login");
        if auth {
            return format!("{} rejected {}'s token. Run `{}` in a terminal, then refresh.", self.service, self.name, self.login_command);
        }
        text
    }
}

/// A host as one name: no scheme, no trailing slash, lower case.
pub fn canonical_host(raw: &str) -> String {
    let host = raw.trim().to_ascii_lowercase();
    host.split_once("://").map_or(host.as_str(), |(_, rest)| rest).trim_end_matches('/').to_string()
}

/// The hosts `gh auth status` reports on: the lines that aren't indented under one.
fn gh_hosts(status: &str) -> Vec<String> {
    let mut hosts: Vec<String> = status.lines().filter(|l| !l.is_empty() && !l.contains(char::is_whitespace)).map(canonical_host).collect();
    hosts.dedup();
    hosts
}

/// How long to wait for a finished command's output to end: a helper it started (an ssh
/// connection kept open for reuse, say) may hold its pipes open long after.
const DRAIN: Duration = Duration::from_secs(2);

/// Runs a command whose stdout and stderr are piped (and stdin, when there's `input`), reading
/// both pipes while it runs so a large output can't stall it. The status is None when it ran
/// past `timeout` and was stopped, along with anything it started.
pub fn run_within(cmd: &mut Command, input: Option<&[u8]>, timeout: Duration) -> std::io::Result<(Option<ExitStatus>, Vec<u8>, Vec<u8>)> {
    use std::os::unix::process::CommandExt;
    let mut child = cmd.process_group(0).spawn()?;
    if let Some(input) = input {
        let mut stdin = child.stdin.take().unwrap();
        let input = input.to_vec();
        std::thread::spawn(move || {
            let _ = stdin.write_all(&input);
        });
    }
    let out = drain(child.stdout.take().unwrap());
    let err = drain(child.stderr.take().unwrap());
    let start = Instant::now();
    let status = loop {
        match child.try_wait()? {
            Some(status) => break Some(status),
            None if start.elapsed() > timeout => {
                let _ = Command::new("kill").args(["-KILL", "--", &format!("-{}", child.id())]).stderr(Stdio::null()).status();
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
            None => std::thread::sleep(Duration::from_millis(5)),
        }
    };
    let until = Instant::now() + DRAIN;
    Ok((status, out(until), err(until)))
}

/// Reads a pipe to its end on a thread of its own. The returned call gives what was read, waiting
/// until the given time for the end.
fn drain(mut pipe: impl Read + Send + 'static) -> impl FnOnce(Instant) -> Vec<u8> {
    let read = std::sync::Arc::new(Mutex::new(Vec::new()));
    let (done, ended) = std::sync::mpsc::channel::<()>();
    let buffer = read.clone();
    std::thread::spawn(move || {
        let mut chunk = [0u8; 8192];
        loop {
            match pipe.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => buffer.lock().unwrap_or_else(|e| e.into_inner()).extend_from_slice(&chunk[..n]),
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(_) => break,
            }
        }
        let _ = done.send(());
    });
    move |until: Instant| {
        let _ = ended.recv_timeout(until.saturating_duration_since(Instant::now()));
        std::mem::take(&mut *read.lock().unwrap_or_else(|e| e.into_inner()))
    }
}

fn is_executable(path: &str) -> bool {
    use std::os::unix::fs::PermissionsExt;
    Path::new(path).metadata().is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

/// Pages through a REST list 100 at a time.
pub fn paged_rest<T: DeserializeOwned>(cli: &Cli, path: &str, max_pages: usize) -> Result<Vec<T>, String> {
    let mut all = Vec::new();
    let joiner = if path.contains('?') { '&' } else { '?' };
    for page in 1..=max_pages {
        let data = cli.api(&[format!("{path}{joiner}per_page=100&page={page}")], None)?;
        let items: Vec<T> = serde_json::from_slice(&data).map_err(|e| format!("{} sent something unexpected: {e}", cli.service))?;
        let n = items.len();
        all.extend(items);
        if n < 100 {
            break;
        }
    }
    Ok(all)
}

/// Reads a list 100 at a time, up to `max_pages` pages, and says whether it goes on past them:
/// when the last page comes full, the one item after it is asked for. `page` gets the page size
/// and the page number.
pub fn pages<T>(max_pages: usize, mut page: impl FnMut(usize, usize) -> Result<Vec<T>, String>) -> Result<(Vec<T>, bool), String> {
    let mut all = Vec::new();
    for n in 1..=max_pages {
        let batch = page(100, n)?;
        let full = batch.len() >= 100;
        all.extend(batch);
        if !full {
            return Ok((all, false));
        }
    }
    let past = page(1, all.len() + 1)?;
    Ok((all, !past.is_empty()))
}

/// `f` over each of `items`, at most `at_once` at a time, the results in order.
pub fn parallel_map<I: Sync, T: Send>(items: &[I], at_once: usize, f: impl Fn(&I) -> T + Sync) -> Vec<T> {
    let next = std::sync::atomic::AtomicUsize::new(0);
    let results: std::sync::Mutex<Vec<Option<T>>> = std::sync::Mutex::new(items.iter().map(|_| None).collect());
    std::thread::scope(|scope| {
        for _ in 0..at_once.clamp(1, items.len().max(1)) {
            scope.spawn(|| {
                loop {
                    let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let Some(item) = items.get(i) else { break };
                    let out = f(item);
                    results.lock().unwrap()[i] = Some(out);
                }
            });
        }
    });
    results.into_inner().unwrap().into_iter().map(|r| r.expect("every item ran")).collect()
}

/// Runs jobs on their own threads and collects the results in order.
pub fn parallel<T: Send + 'static>(jobs: Vec<Box<dyn FnOnce() -> T + Send>>) -> Vec<T> {
    let handles: Vec<_> = jobs.into_iter().map(std::thread::spawn).collect();
    handles.into_iter().map(|h| h.join().expect("worker panicked")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sh(script: &str) -> Command {
        let mut command = Command::new("sh");
        command.args(["-c", script]).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
        command
    }

    #[test]
    fn a_host_has_one_spelling() {
        for raw in ["gitlab.example.com", " GitLab.Example.com ", "https://gitlab.example.com/", "http://GITLAB.example.com"] {
            assert_eq!(canonical_host(raw), "gitlab.example.com", "{raw}");
        }
        assert_eq!(canonical_host("gitlab.example.com:8443"), "gitlab.example.com:8443");
        assert_eq!(canonical_host("  "), "");
    }

    #[test]
    fn gh_auth_status_names_its_hosts() {
        let one = "github.com\n  ✓ Logged in to github.com account maya (keyring)\n  - Active account: true\n";
        assert_eq!(gh_hosts(one), ["github.com"]);
        let two = format!("{one}\nGHE.example.com\n  X Failed to log in to ghe.example.com account maya (keyring)\n");
        assert_eq!(gh_hosts(&two), ["github.com", "ghe.example.com"]);
        assert!(gh_hosts("You are not logged into any GitHub hosts. To log in, run: gh auth login\n").is_empty());
    }

    #[test]
    fn a_helper_holding_the_pipes_doesnt_hold_the_caller() {
        // Stopped at the timeout, the helper it started along with it.
        let start = Instant::now();
        let (status, ..) = run_within(&mut sh("sleep 30 & sleep 30"), None, Duration::from_millis(200)).unwrap();
        assert!(status.is_none());
        assert!(start.elapsed() < Duration::from_secs(5), "{:?}", start.elapsed());

        // Finished, with a helper still writing nowhere: its output is what it said.
        let start = Instant::now();
        let (status, out, _) = run_within(&mut sh("echo hi; sleep 5 &"), None, Duration::from_secs(10)).unwrap();
        assert!(status.is_some_and(|s| s.success()));
        assert_eq!(out, b"hi\n");
        assert!(start.elapsed() < Duration::from_secs(4), "{:?}", start.elapsed());
    }
}
