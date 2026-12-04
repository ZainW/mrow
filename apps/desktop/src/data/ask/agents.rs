//! The agents a chat can run: Cursor and opencode over the Agent Client Protocol, Claude Code in
//! its stream-json mode, and pi over its own RPC mode. Each is found the same way: the command set in settings, else the
//! usual install places, else the login shell's `PATH`.
//!
//! What they may do is a chat's `Reach`, a list of tool kinds applied two ways: each agent starts
//! with only its tools of those kinds where it has a setting for that, and Mrow allows the
//! permission requests of those kinds and declines the rest.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{LazyLock, Mutex};

use serde_json::{Value, json};

use crate::data::prefs;

/// What a chat's agent may do, by ACP tool kind. Neither has "delegate": subagents would run
/// with tools of their own.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Reach {
    /// Read and search. Every review, and my own requests unless settings allow editing.
    #[default]
    Read,
    /// Also edit files, run commands and fetch pages, in a checkout of my own request's branch.
    /// With "execute" the agent could post through `gh` or `glab` itself; it's told not to.
    Edit,
}

impl Reach {
    pub fn kinds(self) -> &'static [&'static str] {
        match self {
            Reach::Read => &["read", "search", "think"],
            Reach::Edit => &["read", "search", "think", "edit", "delete", "move", "execute", "fetch"],
        }
    }

    /// Whether a tool call of this ACP kind may run.
    pub fn allows(self, kind: &str) -> bool {
        self.kinds().contains(&kind)
    }

    /// The reach a session's `session/new` or `session/load` params carry in `_meta.mrow.reach`;
    /// none is Read.
    pub fn from_params(params: &Value) -> Reach {
        match params.pointer("/_meta/mrow/reach").and_then(Value::as_str) {
            Some("edit") => Reach::Edit,
            _ => Reach::Read,
        }
    }
}

/// Each agent's own tools by kind: (kind, pi, opencode permission, Claude Code).
const NATIVE: [(&str, &[&str], &[&str], &[&str]); 6] = [
    ("read", &["read"], &["read"], &["Read", "NotebookRead"]),
    ("search", &["grep", "find", "ls"], &["grep", "glob", "list", "codesearch"], &["Grep", "Glob", "LS"]),
    ("fetch", &[], &["webfetch", "websearch"], &["WebFetch", "WebSearch"]),
    ("edit", &["edit", "write"], &["edit"], &["Edit", "Write", "MultiEdit", "NotebookEdit"]),
    ("execute", &["bash"], &["bash"], &["Bash", "BashOutput", "KillShell"]),
    // Subagents, which would run with tools of their own.
    ("delegate", &[], &["task"], &["Task"]),
];

/// pi's `--tools`: "read,grep,find,ls" to read.
pub fn pi_tools(reach: Reach) -> String {
    NATIVE.iter().filter(|(k, ..)| reach.allows(k)).flat_map(|(_, pi, ..)| pi.iter().copied()).collect::<Vec<_>>().join(",")
}

/// opencode's `permission` setting: everything denied but the tools that read, and `.env` files
/// stay unread.
pub fn opencode_permissions() -> Value {
    let mut permission = serde_json::Map::new();
    permission.insert("*".into(), json!("deny"));
    for (_, _, tools, _) in NATIVE.iter().filter(|(k, ..)| Reach::Read.allows(k)) {
        for tool in tools.iter() {
            let rule = if *tool == "read" { json!({"*": "allow", "*.env": "deny", "*.env.*": "deny", "*.env.example": "allow"}) } else { json!("allow") };
            permission.insert(tool.to_string(), rule);
        }
    }
    Value::Object(permission)
}

/// Claude Code's tools of the allowed kinds, the only ones a session starts with.
pub fn claude_allowed(reach: Reach) -> Vec<&'static str> {
    NATIVE.iter().filter(|(k, ..)| reach.allows(k)).flat_map(|(.., claude)| claude.iter().copied()).collect()
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum AgentKind {
    #[default]
    Cursor,
    Claude,
    Opencode,
    Pi,
}

impl AgentKind {
    pub const ALL: [AgentKind; 4] = [AgentKind::Cursor, AgentKind::Claude, AgentKind::Opencode, AgentKind::Pi];

    pub fn raw(self) -> &'static str {
        match self {
            AgentKind::Cursor => "cursor",
            AgentKind::Claude => "claude",
            AgentKind::Opencode => "opencode",
            AgentKind::Pi => "pi",
        }
    }

    pub fn from_raw(raw: &str) -> Option<AgentKind> {
        AgentKind::ALL.into_iter().find(|k| k.raw() == raw)
    }

    /// "Cursor", "Claude": for the header and the menus.
    pub fn name(self) -> &'static str {
        match self {
            AgentKind::Cursor => "Cursor",
            AgentKind::Claude => "Claude",
            AgentKind::Opencode => "opencode",
            AgentKind::Pi => "pi",
        }
    }

    /// The process, for errors: "Cursor's agent stopped."
    pub fn process(self) -> &'static str {
        match self {
            AgentKind::Cursor => "Cursor's agent",
            AgentKind::Claude => "Claude Code",
            AgentKind::Opencode => "opencode",
            AgentKind::Pi => "pi",
        }
    }

    /// The model a new chat starts on before one is picked; blank for the agent's own default.
    pub fn default_model(self) -> &'static str {
        match self {
            AgentKind::Cursor => "claude-sonnet-5-5",
            _ => "",
        }
    }

    /// The line under its name in the agent menu.
    pub fn blurb(self) -> &'static str {
        match self {
            AgentKind::Cursor => "Cursor's agent",
            AgentKind::Claude => "Claude Code, with your Claude plan",
            AgentKind::Opencode => "opencode",
            AgentKind::Pi => "pi",
        }
    }

    /// Whether a chat on this agent may edit. opencode merges its settings from the user's own
    /// files and the repository's, so their MCP servers, plugins and subagents can't be shut out
    /// of a session that edits; it only reads.
    pub fn edits(self) -> bool {
        self != AgentKind::Opencode
    }

    /// What the agent can do in the folder, for the composer's tooltip.
    pub fn reach(self, reach: Reach) -> &'static str {
        match reach {
            Reach::Read => "It can read and search files. It can't edit them or run commands.",
            Reach::Edit => "It can edit files and run commands in this checkout.",
        }
    }

    pub fn sign_in(self) -> &'static str {
        match self {
            AgentKind::Cursor => "Cursor isn't signed in. Run `agent login` in a terminal, then ask again.",
            AgentKind::Claude => "Claude isn't signed in. Run `claude` in a terminal and sign in with /login, then ask again.",
            AgentKind::Opencode => "opencode isn't signed in. Run `opencode auth login` in a terminal, then ask again.",
            AgentKind::Pi => "pi has no model it can use. Run `pi auth` in a terminal to sign in to a provider, then ask again.",
        }
    }

    /// The program and its arguments.
    pub fn command(self) -> Result<Vec<String>, String> {
        let custom = prefs::read(|p| match self {
            AgentKind::Cursor => p.agent_path.trim().to_string(),
            _ => p.agent_commands.get(self.raw()).map(|c| c.trim().to_string()).unwrap_or_default(),
        });
        if !custom.is_empty() {
            // Cursor's setting is a path, which may hold spaces; the others are commands.
            let mut words: Vec<String> = if self == AgentKind::Cursor || is_executable(Path::new(&custom)) {
                vec![custom.clone()]
            } else {
                custom.split_whitespace().map(str::to_string).collect()
            };
            if self == AgentKind::Cursor {
                words.push("acp".into());
            }
            // Run what was found, not the bare name: the child's PATH may not have it.
            match find(&words[0]) {
                Some(path) => words[0] = path,
                None => return Err(format!("{} isn't at {}. Fix its command in settings.json.", self.process(), words[0])),
            }
            return Ok(words);
        }
        let with = |program: String, args: &[&str]| std::iter::once(program).chain(args.iter().map(|a| a.to_string())).collect::<Vec<_>>();
        match self {
            AgentKind::Cursor => {
                let home = std::env::var("HOME").unwrap_or_default();
                let local = format!("{home}/.local/bin/agent");
                let found = if is_executable(Path::new(&local)) { Some(local) } else { find("cursor-agent") };
                found.map(|p| with(p, &["acp"])).ok_or_else(|| {
                    "Couldn't find Cursor's agent. Install it (curl https://cursor.com/install -fsS | bash) or set its path in Settings.".to_string()
                })
            }
            AgentKind::Claude => find("claude").map(|p| vec![p]).ok_or_else(|| {
                "Couldn't find Claude Code. Install it (curl -fsSL https://claude.ai/install.sh | bash), or set its command under agentCommands in settings.json.".to_string()
            }),
            AgentKind::Opencode => find("opencode").map(|p| with(p, &["acp"])).ok_or_else(|| {
                "Couldn't find opencode. Install it (npm i -g opencode-ai), or set its command under agentCommands in settings.json.".to_string()
            }),
            AgentKind::Pi => {
                find("pi").map(|p| vec![p]).ok_or_else(|| "Couldn't find pi. Install it, or set its command under agentCommands in settings.json.".to_string())
            }
        }
    }
}

/// Whether `path`, absolute, from home (`~/`) or relative to `directory`, is inside `directory`.
pub fn within(path: &str, directory: &str) -> bool {
    let home = std::env::var("HOME").unwrap_or_default();
    let path = match path.strip_prefix('~') {
        Some(rest) if rest.is_empty() || rest.starts_with('/') => format!("{home}{rest}"),
        // "~user/…": someone else's home, never inside.
        Some(_) => return false,
        None => path.to_string(),
    };
    let (Some(full), Some(root)) = (resolve(&Path::new(directory).join(path)), resolve(Path::new(directory))) else { return false };
    full.starts_with(root)
}

/// A path with links followed the way the system follows them: the part that exists
/// canonicalized (`..` after a link leaves the link's target), then the rest, so a file not made
/// yet resolves too. None when that rest climbs with `..`, which can't be checked.
fn resolve(path: &Path) -> Option<PathBuf> {
    use std::path::Component;
    let mut existing = path;
    let mut rest = Vec::new();
    while !existing.exists() {
        let (Some(parent), Some(last)) = (existing.parent(), existing.components().next_back()) else { break };
        rest.push(last);
        existing = parent;
    }
    let mut real = existing.canonicalize().ok()?;
    for part in rest.iter().rev() {
        match part {
            Component::Normal(name) => real.push(name),
            Component::CurDir => {}
            _ => return None,
        }
    }
    Some(real)
}

/// Every agent runs without the user's forge login, so a command it runs can't post as them
/// (one Cursor or opencode process serves the chats that read and those that edit alike):
/// `gh` and `glab` get an empty config folder of Mrow's, and their token variables a
/// placeholder, since `gh` with no token set falls back to the system keyring. Comments go out
/// through Mrow, once the user approves them.
pub fn signed_out(command: &mut Command) -> &mut Command {
    let empty = crate::data::paths::cache_dir().join("signed-out");
    let _ = std::fs::create_dir_all(&empty);
    command.env("GH_CONFIG_DIR", &empty).env("GLAB_CONFIG_DIR", &empty);
    for token in ["GH_TOKEN", "GITHUB_TOKEN", "GH_ENTERPRISE_TOKEN", "GITHUB_ENTERPRISE_TOKEN", "GITLAB_TOKEN", "GLAB_TOKEN"] {
        command.env(token, SIGNED_OUT);
    }
    command
}

/// What the token variables hold in an agent's process.
pub const SIGNED_OUT: &str = "signed-out-by-mrow";

/// `PATH` for an agent: the program's own folder (where npm puts `node` beside it under nvm),
/// Mrow's usual one, then the login shell's, so a script's `#!/usr/bin/env node` finds the
/// node a version manager installed.
pub fn child_path(program: &str) -> String {
    static LOGIN: LazyLock<String> = LazyLock::new(|| {
        Command::new(crate::data::paths::login_shell())
            .args(["-lc", "printf %s \"$PATH\""])
            .stderr(Stdio::null())
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .unwrap_or_default()
    });
    let mut parts: Vec<String> = Vec::new();
    if let Some(folder) = Path::new(program).parent().filter(|f| !f.as_os_str().is_empty()) {
        parts.push(folder.to_string_lossy().into_owned());
    }
    parts.push(crate::data::paths::child_path());
    if !LOGIN.is_empty() {
        parts.push(LOGIN.clone());
    }
    parts.join(":")
}

pub fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

/// A program by name: the tool folders first, then the login shell, which knows about version
/// managers (mise, asdf, nvm) that an app opened from the Dock or a launcher doesn't.
fn find(name: &str) -> Option<String> {
    static FOUND: LazyLock<Mutex<std::collections::HashMap<String, String>>> = LazyLock::new(Default::default);
    if name.contains('/') {
        return is_executable(Path::new(name)).then(|| name.to_string());
    }
    if let Some(known) = FOUND.lock().unwrap().get(name) {
        return Some(known.clone());
    }
    let found =
        crate::data::paths::tool_dirs().iter().map(|d| d.join(name)).find(|p| is_executable(p)).map(|p| p.to_string_lossy().into_owned()).or_else(|| {
            let out = Command::new(crate::data::paths::login_shell()).args(["-lc", &format!("command -v {name}")]).stderr(Stdio::null()).output().ok()?;
            let path = String::from_utf8_lossy(&out.stdout).trim().lines().last().unwrap_or("").to_string();
            (!path.is_empty() && is_executable(Path::new(&path))).then_some(path)
        })?;
    FOUND.lock().unwrap().insert(name.to_string(), found.clone());
    Some(found)
}
