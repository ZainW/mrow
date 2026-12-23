//! A forge's command-line client (`glab` or `gh`), which holds the token in the keychain so this
//! app never sees it. Calls block; run them off the UI thread.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::Path;
use std::process::{Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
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

/// While a self-test holds one, no CLI runs: each call is written here instead, by the CLI's
/// name and with what it was sent, so the test can say which forge an action reached. Hold `test_support::serial()`.
#[cfg(test)]
pub(crate) static TAPE: Mutex<Option<Vec<(&'static str, String)>>> = Mutex::new(None);

/// What the tape answers in place of its refusal: a call whose words contain a marker gets the
/// answer beside the first marker that matches, so a self-test can follow an action past its
/// first call. A marker given more than once answers in turn, the last from then on. Empty it
/// when the test is done.
#[cfg(test)]
pub(crate) static REPLIES: Mutex<Vec<(&'static str, Result<String, String>)>> = Mutex::new(Vec::new());

/// The fields each host's schema has been found without (see `Cli::graphql_sparing`), by CLI and
/// host, for as long as the app runs. An upgraded forge is asked for them again at the next launch.
static LACKING: LazyLock<Mutex<std::collections::HashSet<(&'static str, String, &'static str)>>> = LazyLock::new(Default::default);

/// Whether a GraphQL error is the schema saying it has no `field`. Both forges run graphql-ruby,
/// whose validation rejects the whole query with "Field 'x' doesn't exist on type 'Y'"
/// (`lib/graphql/static_validation/rules/fields_are_defined_on_type.rb`) before running any of
/// it, and both CLIs print that message as it came.
fn is_unknown_field(error: &str, field: &str) -> bool {
    error.contains(&format!("Field '{field}' doesn't exist on type"))
}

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
            Some(host) => host.trim().to_string(),
            None => prefs::read(|p| if self.is_gitlab { p.hostname.trim().to_string() } else { p.github_host.trim().to_string() }),
        }
    }

    pub fn executable(&self) -> Result<String, String> {
        let custom = self.custom_path();
        if !custom.is_empty() {
            if !is_executable(&custom) {
                return Err(format!("{}{custom}. Fix the path in Settings.", self.not_at_prefix()));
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
            None => Err(format!("{} Install it ({}) or set its path in Settings.", self.not_found(), super::paths::install_hint(self.name))),
        }
    }

    fn not_found(&self) -> String {
        format!("Couldn’t find {}.", self.name)
    }

    fn not_at_prefix(&self) -> String {
        format!("{} isn’t at ", self.name)
    }

    /// Whether an error is `executable`'s: the tool isn't installed. What tells that from being
    /// signed out, which is the CLI answering.
    pub fn is_missing(&self, error: &str) -> bool {
        error.starts_with(&self.not_found())
    }

    /// Whether an error is `executable`'s other one: Settings names a path with no tool at it.
    pub fn is_off_path(&self, error: &str) -> bool {
        error.starts_with(&self.not_at_prefix())
    }

    /// Whether an error is the CLI saying it has no usable sign-in (see `tidy`).
    pub fn is_signed_out(&self, error: &str) -> bool {
        error == self.rejected()
    }

    fn rejected(&self) -> String {
        format!("{} rejected {}’s token. Run `{}` in a terminal, then refresh.", self.service, self.name, self.login_command)
    }

    /// What to type to sign in on this account's host: `gh auth login`, with `--hostname` when
    /// Settings names a host other than the CLI's own.
    pub fn sign_in_command(&self) -> String {
        match self.host() {
            host if host.is_empty() => self.login_command.to_string(),
            host => format!("{} --hostname {host}", self.login_command),
        }
    }

    /// `<cli> api …` against `host`, returning the response body.
    pub fn api(&self, args: &[String], input: Option<&[u8]>) -> Result<Vec<u8>, String> {
        self.run(&self.api_args(args), input)
    }

    /// `api` for a body that may be too long to take: none once it passes `cap` bytes, the CLI
    /// stopped there instead of read to its end.
    pub fn api_up_to(&self, args: &[String], cap: usize) -> Result<Option<Vec<u8>>, String> {
        self.run_up_to(&self.api_args(args), None, cap)
    }

    fn api_args(&self, args: &[String]) -> Vec<String> {
        let mut all = vec!["api".to_string()];
        let host = self.host();
        if !host.is_empty() {
            all.push("--hostname".into());
            all.push(host);
        }
        all.extend(args.iter().cloned());
        all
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
        debug_assert!(vars.iter().all(|(name, _)| *name != "query"), "the CLI takes the query itself as `query`, and refuses a second");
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
            (None, Some(errors)) if !errors.is_empty() => {
                let said = errors.into_iter().map(|e| e.message).collect::<Vec<_>>().join("\n");
                Err(super::limits::recognize(&said).map_or(said, |hit| self.slowed_down(hit)))
            }
            _ => Err(format!("{} returned no data.", self.service)),
        }
    }

    /// `graphql` for a query that asks for fields an older forge may not have. A schema without
    /// one rejects the whole query, so `query` is given the `optional` fields this host is known
    /// to lack and writes the query without them. When the answer is that one more is unknown,
    /// that's remembered and the query goes again; any other error is the answer.
    pub fn graphql_sparing<T: DeserializeOwned>(
        &self,
        optional: &[&'static str],
        query: impl Fn(&[&'static str]) -> String,
        vars: &[(&str, Option<String>)],
        numbers: &[(&str, i64)],
    ) -> Result<T, String> {
        let host = self.host();
        loop {
            let lacking: Vec<&'static str> = {
                let known = LACKING.lock().unwrap_or_else(|e| e.into_inner());
                optional.iter().copied().filter(|field| known.contains(&(self.name, host.clone(), field))).collect()
            };
            let error = match self.graphql(&query(&lacking), vars, numbers) {
                Err(error) => error,
                ok => return ok,
            };
            // Each turn leaves out one more field, so this ends.
            match optional.iter().find(|field| !lacking.contains(field) && is_unknown_field(&error, field)) {
                Some(field) => LACKING.lock().unwrap_or_else(|e| e.into_inner()).insert((self.name, host.clone(), field)),
                None => return Err(error),
            };
        }
    }

    pub fn run(&self, args: &[String], input: Option<&[u8]>) -> Result<Vec<u8>, String> {
        Ok(self.run_up_to(args, input, usize::MAX)?.unwrap_or_default())
    }

    /// `run`, with none for an output longer than `cap` bytes.
    fn run_up_to(&self, args: &[String], input: Option<&[u8]>, cap: usize) -> Result<Option<Vec<u8>>, String> {
        #[cfg(test)]
        if let Some(tape) = TAPE.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
            let said = args.join(" ");
            let mut replies = REPLIES.lock().unwrap_or_else(|e| e.into_inner());
            let reply = replies.iter().position(|(marker, _)| said.contains(marker)).map(|at| {
                let marker = replies[at].0;
                if replies[at + 1..].iter().any(|(later, _)| *later == marker) { replies.remove(at).1 } else { replies[at].1.clone() }
            });
            // Ahead of the call, which ends in its path as it's run.
            let sent = input.map(|body| format!("{} ", String::from_utf8_lossy(body))).unwrap_or_default();
            tape.push((self.name, sent + &said));
            return match reply {
                Some(reply) => reply.map(|body| Some(body.into_bytes())),
                None => Err(format!("{} was not run: a self-test is listening.", self.name)),
            };
        }
        let path = self.executable()?;
        let mut cmd = Command::new(&path);
        cmd.args(args);
        cmd.env("PATH", super::paths::child_path()).env("NO_COLOR", "1");
        for (k, v) in self.env {
            cmd.env(k, v);
        }
        cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
        cmd.stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() });
        let (status, stdout, stderr, over) = run_capped(&mut cmd, input, TIMEOUT, cap).map_err(|e| format!("Couldn’t run {}: {e}", self.name))?;
        if over {
            return Ok(None);
        }
        match status {
            None => Err(format!("{} didn’t answer within a minute, so Mrow stopped it.", self.name)),
            Some(s) if s.success() => Ok(Some(stdout)),
            Some(s) => {
                let message = String::from_utf8_lossy(if stderr.is_empty() { &stdout } else { &stderr }).to_string();
                Err(self.tidy(&message, s.code().unwrap_or(-1)))
            }
        }
    }

    /// The CLIs' errors come boxed with ANSI art and blank lines; keep the words.
    pub fn tidy(&self, message: &str, status: i32) -> String {
        let lines: Vec<&str> = message.lines().map(str::trim).filter(|l| !l.is_empty() && *l != "ERROR").collect();
        if lines.is_empty() {
            return format!("{} exited with status {status}.", self.name);
        }
        if let Some(hit) = super::limits::recognize(message) {
            return self.slowed_down(hit);
        }
        let text = lines.join(" ");
        let lower = text.to_lowercase();
        // The HTTP status, not any "401" (merge request !401, line 4010…).
        let auth = lower.contains("unauthorized")
            || lower.contains("invalid_token")
            || lower.contains("bad credentials")
            || lower.contains("not logged in")
            // glab's: "run `glab auth login --hostname …` to re-authenticate", and with no token at all
            // "no authentication source is provided. Login first" (gitlab.com/gitlab-org/cli,
            // `internal/api/client.go`).
            || lower.contains("no authentication source")
            || lower.contains(self.login_command);
        if auth {
            return self.rejected();
        }
        text
    }

    /// What a rate limit becomes: the plain message, with the time of day when the CLI gave a wait.
    fn slowed_down(&self, hit: super::limits::Hit) -> String {
        let now = chrono::Local::now();
        super::limits::message(self.service, hit.wait.map(|wait| now + wait))
    }
}

/// How long to wait for a finished command's output to end: a helper it started (an ssh
/// connection kept open for reuse, say) may hold its pipes open long after.
const DRAIN: Duration = Duration::from_secs(2);

/// Runs a command whose stdout and stderr are piped (and stdin, when there's `input`), reading
/// both pipes while it runs so a large output can't stall it. The status is None when it ran
/// past `timeout` and was stopped, along with anything it started.
pub fn run_within(cmd: &mut Command, input: Option<&[u8]>, timeout: Duration) -> std::io::Result<(Option<ExitStatus>, Vec<u8>, Vec<u8>)> {
    let (status, out, err, _) = run_capped(cmd, input, timeout, usize::MAX)?;
    Ok((status, out, err))
}

/// `run_within` for a command whose output may be too long to take: once its stdout passes `cap`
/// bytes it's stopped, as one that ran past `timeout` is, and the last value says so.
pub fn run_capped(cmd: &mut Command, input: Option<&[u8]>, timeout: Duration, cap: usize) -> std::io::Result<(Option<ExitStatus>, Vec<u8>, Vec<u8>, bool)> {
    use std::os::unix::process::CommandExt;
    let mut child = cmd.process_group(0).spawn()?;
    if let Some(input) = input {
        let mut stdin = child.stdin.take().unwrap();
        let input = input.to_vec();
        std::thread::spawn(move || {
            let _ = stdin.write_all(&input);
        });
    }
    let over = std::sync::Arc::new(AtomicBool::new(false));
    let out = drain(child.stdout.take().unwrap(), cap, over.clone());
    let err = drain(child.stderr.take().unwrap(), usize::MAX, Default::default());
    let start = Instant::now();
    let status = loop {
        match child.try_wait()? {
            Some(status) => break Some(status),
            None if over.load(Ordering::Relaxed) || start.elapsed() > timeout => {
                let _ = Command::new("kill").args(["-KILL", "--", &format!("-{}", child.id())]).stderr(Stdio::null()).status();
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
            None => std::thread::sleep(Duration::from_millis(5)),
        }
    };
    let until = Instant::now() + DRAIN;
    let (out, err) = (out(until), err(until));
    Ok((status, out, err, over.load(Ordering::Relaxed)))
}

/// Reads a pipe to its end on a thread of its own. The returned call gives what was read, waiting
/// until the given time for the end. Past `cap` bytes it stops reading and sets `over`.
fn drain(mut pipe: impl Read + Send + 'static, cap: usize, over: std::sync::Arc<AtomicBool>) -> impl FnOnce(Instant) -> Vec<u8> {
    let read = std::sync::Arc::new(Mutex::new(Vec::new()));
    let (done, ended) = std::sync::mpsc::channel::<()>();
    let buffer = read.clone();
    std::thread::spawn(move || {
        let mut chunk = [0u8; 8192];
        loop {
            match pipe.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => {
                    let mut read = buffer.lock().unwrap_or_else(|e| e.into_inner());
                    read.extend_from_slice(&chunk[..n]);
                    if read.len() > cap {
                        over.store(true, Ordering::Relaxed);
                        break;
                    }
                }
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
    fn a_rate_limit_is_said_plainly_and_other_errors_come_through_as_they_did() {
        let gh = Cli::gh();
        let said = gh.tidy("gh: API rate limit exceeded for user ID 1. (HTTP 403)\n", 1);
        assert_eq!(said, "GitHub asked Mrow to slow down. Try again in a few minutes.");
        // glab's own wait becomes a time of day.
        let said = Cli::glab().tidy("glab: HTTP 429\nglab: rate limited by search_rate_limit, retry after 5m0s\n", 1);
        assert!(said.starts_with("GitLab asked Mrow to slow down. Try again after "), "{said}");
        assert!(super::super::limits::is_slow_down(&said));
        assert_eq!(gh.tidy("\n ERROR \n gh: Not Found (HTTP 404)\n", 1), "gh: Not Found (HTTP 404)");
        assert_eq!(
            gh.tidy("To get started with GitHub CLI, please run:  gh auth login", 4),
            "GitHub rejected gh’s token. Run `gh auth login` in a terminal, then refresh."
        );
        assert_eq!(gh.tidy("", 7), "gh exited with status 7.");
        // A schema's refusal of a field keeps the words `graphql_sparing` knows it by.
        let said = Cli::glab().tidy("glab: Field 'diffHeadSha' doesn't exist on type 'MergeRequest'\n", 1);
        assert!(is_unknown_field(&said, "diffHeadSha") && !is_unknown_field(&said, "draft"), "{said}");
        // Each tool's own words for having no sign-in say the same thing.
        let signed_out = "GitLab rejected glab’s token. Run `glab auth login` in a terminal, then refresh.";
        for said in [
            "unable to initialize GitLab Client because no authentication source is provided. Login first",
            "the token for \"gitlab.com\" is missing from the operating system keyring; run `glab auth login --hostname gitlab.com` to re-authenticate",
            "glab: 401 Unauthorized",
        ] {
            assert_eq!(Cli::glab().tidy(said, 1), signed_out, "{said}");
            assert!(Cli::glab().is_signed_out(&Cli::glab().tidy(said, 1)));
        }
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

    #[test]
    fn an_output_past_its_cap_stops_the_command_instead_of_being_read_to_its_end() {
        // Endless output: without the cap this would run to the timeout, holding all of it.
        let start = Instant::now();
        let (status, out, _, over) = run_capped(&mut sh("yes picture"), None, Duration::from_secs(30), 64 * 1024).unwrap();
        assert!(over);
        assert!(status.is_none_or(|s| !s.success()), "stopped, or ended by the closed pipe");
        assert!(out.len() < 2 * 1024 * 1024, "{} bytes kept", out.len());
        assert!(start.elapsed() < Duration::from_secs(10), "{:?}", start.elapsed());

        // Under the cap it's the output, as `run_within` gives it.
        let (status, out, _, over) = run_capped(&mut sh("printf abc"), None, Duration::from_secs(10), 3).unwrap();
        assert!(status.is_some_and(|s| s.success()) && !over);
        assert_eq!(out, b"abc");
    }
}
