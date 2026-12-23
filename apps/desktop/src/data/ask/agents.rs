use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{LazyLock, Mutex};

use serde_json::{Value, json};

use crate::data::prefs;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Reach {
    #[default]
    Read,
    Edit,
}

impl Reach {
    pub fn kinds(self) -> &'static [&'static str] {
        match self {
            Reach::Read => &["read", "search", "think"],
            Reach::Edit => &["read", "search", "think", "edit", "delete", "move", "execute", "fetch"],
        }
    }

    pub fn allows(self, kind: &str) -> bool {
        self.kinds().contains(&kind)
    }

    pub fn from_params(params: &Value) -> Reach {
        match params.pointer("/_meta/mrow/reach").and_then(Value::as_str) {
            Some("edit") => Reach::Edit,
            _ => Reach::Read,
        }
    }
}

struct NativeTools {
    kind: &'static str,
    pi: &'static [&'static str],
    opencode: &'static [&'static str],
    claude: &'static [&'static str],
}

const NATIVE: [NativeTools; 6] = [
    NativeTools { kind: "read", pi: &["read"], opencode: &["read"], claude: &["Read", "NotebookRead"] },
    NativeTools { kind: "search", pi: &["grep", "find", "ls"], opencode: &["grep", "glob", "list", "codesearch"], claude: &["Grep", "Glob", "LS"] },
    NativeTools { kind: "fetch", pi: &[], opencode: &["webfetch", "websearch"], claude: &["WebFetch", "WebSearch"] },
    NativeTools { kind: "edit", pi: &["edit", "write"], opencode: &["edit"], claude: &["Edit", "Write", "MultiEdit", "NotebookEdit"] },
    NativeTools { kind: "execute", pi: &["bash"], opencode: &["bash"], claude: &["Bash", "BashOutput", "KillShell"] },
    NativeTools { kind: "delegate", pi: &[], opencode: &["task"], claude: &["Task"] },
];

/// pi's `--tools`: "read,grep,find,ls" to read.
pub fn pi_tools(reach: Reach) -> String {
    NATIVE.iter().filter(|t| reach.allows(t.kind)).flat_map(|t| t.pi).copied().collect::<Vec<_>>().join(",")
}

pub fn opencode_permissions() -> Value {
    let mut permission = serde_json::Map::new();
    permission.insert("*".into(), json!("deny"));
    for tools in NATIVE.iter().filter(|t| Reach::Read.allows(t.kind)) {
        for tool in tools.opencode {
            let rule = if *tool == "read" { json!({"*": "allow", "*.env": "deny", "*.env.*": "deny", "*.env.example": "allow"}) } else { json!("allow") };
            permission.insert(tool.to_string(), rule);
        }
    }
    Value::Object(permission)
}

pub fn claude_allowed(reach: Reach) -> Vec<&'static str> {
    NATIVE.iter().filter(|t| reach.allows(t.kind)).flat_map(|t| t.claude).copied().collect()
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

    pub fn name(self) -> &'static str {
        match self {
            AgentKind::Cursor => "Cursor",
            AgentKind::Claude => "Claude",
            AgentKind::Opencode => "opencode",
            AgentKind::Pi => "pi",
        }
    }

    pub fn process(self) -> &'static str {
        match self {
            AgentKind::Cursor => "Cursor’s agent",
            AgentKind::Claude => "Claude Code",
            AgentKind::Opencode => "opencode",
            AgentKind::Pi => "pi",
        }
    }

    pub fn default_model(self) -> &'static str {
        match self {
            AgentKind::Cursor => "claude-sonnet-5-5",
            _ => "",
        }
    }

    pub fn blurb(self) -> &'static str {
        match self {
            AgentKind::Cursor => "Cursor’s agent",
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

    pub fn reach(self, reach: Reach) -> &'static str {
        match reach {
            Reach::Read => "It can read and search files. It can’t edit them or run commands.",
            Reach::Edit => "It can edit files and run commands in this checkout.",
        }
    }

    pub fn sign_in(self) -> &'static str {
        match self {
            AgentKind::Cursor => "Cursor isn’t signed in. Run `agent login` in a terminal, then ask again.",
            AgentKind::Claude => "Claude isn’t signed in. Run `claude` in a terminal and sign in with /login, then ask again.",
            AgentKind::Opencode => "opencode isn’t signed in. Run `opencode auth login` in a terminal, then ask again.",
            AgentKind::Pi => "pi has no model it can use. Run `pi auth` in a terminal to sign in to a provider, then ask again.",
        }
    }

    pub fn command(self) -> Result<Vec<String>, String> {
        let custom = prefs::read(|p| match self {
            AgentKind::Cursor => p.agent_path.trim().to_string(),
            _ => p.agent_commands.get(self.raw()).map(|c| c.trim().to_string()).unwrap_or_default(),
        });
        if !custom.is_empty() {
            let mut words: Vec<String> = if self == AgentKind::Cursor || is_executable(Path::new(&custom)) {
                vec![custom.clone()]
            } else {
                custom.split_whitespace().map(str::to_string).collect()
            };
            if self == AgentKind::Cursor {
                words.push("acp".into());
            }
            match find(&words[0]) {
                Some(path) => words[0] = path,
                None => return Err(format!("{} isn’t at {}. Fix its command in settings.json.", self.process(), words[0])),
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
                    "Couldn’t find Cursor’s agent. Install it (curl https://cursor.com/install -fsS | bash) or set its path in Settings.".to_string()
                })
            }
            AgentKind::Claude => find("claude").map(|p| vec![p]).ok_or_else(|| {
                "Couldn’t find Claude Code. Install it (curl -fsSL https://claude.ai/install.sh | bash), or set its command under agentCommands in settings.json.".to_string()
            }),
            AgentKind::Opencode => find("opencode").map(|p| with(p, &["acp"])).ok_or_else(|| {
                "Couldn’t find opencode. Install it (npm i -g opencode-ai), or set its command under agentCommands in settings.json.".to_string()
            }),
            AgentKind::Pi => {
                find("pi").map(|p| vec![p]).ok_or_else(|| "Couldn’t find pi. Install it, or set its command under agentCommands in settings.json.".to_string())
            }
        }
    }
}

pub fn within(path: &str, directory: &str) -> bool {
    let home = std::env::var("HOME").unwrap_or_default();
    let path = match path.strip_prefix('~') {
        Some(rest) if rest.is_empty() || rest.starts_with('/') => format!("{home}{rest}"),
        Some(_) => return false,
        None => path.to_string(),
    };
    let (Some(full), Some(root)) = (resolve(&Path::new(directory).join(path)), resolve(Path::new(directory))) else { return false };
    full.starts_with(root)
}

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

/// `gh` and `glab` get an empty config folder of Mrow's, and their token variables a
/// placeholder, since `gh` with no token set falls back to the system keyring.
pub fn signed_out(command: &mut Command) -> &mut Command {
    let empty = crate::data::paths::cache_dir().join("signed-out");
    let _ = std::fs::create_dir_all(&empty);
    command.env("GH_CONFIG_DIR", &empty).env("GLAB_CONFIG_DIR", &empty);
    for token in ["GH_TOKEN", "GITHUB_TOKEN", "GH_ENTERPRISE_TOKEN", "GITHUB_ENTERPRISE_TOKEN", "GITLAB_TOKEN", "GLAB_TOKEN"] {
        command.env(token, SIGNED_OUT);
    }
    command
}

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
