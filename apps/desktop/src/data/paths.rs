use std::path::PathBuf;

#[cfg(test)]
thread_local! {
    /// A folder whose `first` and `bin` are the only tool folders this thread sees, and whose `sh` is its login shell.
    pub(crate) static STAND_IN: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
}

fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/tmp"))
}

/// An XDG base directory: the variable when it's an absolute path, else `fallback` under home.
#[cfg(not(target_os = "macos"))]
fn xdg(var: &str, fallback: &str) -> PathBuf {
    std::env::var_os(var).map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| home().join(fallback))
}

pub fn config_dir() -> PathBuf {
    #[cfg(target_os = "macos")]
    return home().join("Library/Application Support/Mrow");
    #[cfg(not(target_os = "macos"))]
    return xdg("XDG_CONFIG_HOME", ".config").join("mrow");
}

pub fn cache_dir() -> PathBuf {
    #[cfg(target_os = "macos")]
    return home().join("Library/Caches/Mrow");
    #[cfg(not(target_os = "macos"))]
    return xdg("XDG_CACHE_HOME", ".cache").join("mrow");
}

pub fn data_dir() -> PathBuf {
    #[cfg(target_os = "macos")]
    return home().join("Library/Application Support/Mrow");
    #[cfg(not(target_os = "macos"))]
    return xdg("XDG_DATA_HOME", ".local/share").join("mrow");
}

/// Folders a package manager installs CLIs into. An app opened from Finder or a desktop
/// launcher gets a minimal PATH, so these are searched first and added to children's PATH.
pub fn tool_dirs() -> Vec<PathBuf> {
    #[cfg(test)]
    if let Some(dir) = STAND_IN.with(|d| d.borrow().clone()) {
        return vec![dir.join("first"), dir.join("bin")];
    }
    let home = home();
    let mut dirs = vec![PathBuf::from("/opt/homebrew/bin"), PathBuf::from("/usr/local/bin"), home.join(".local/bin")];
    if cfg!(not(target_os = "macos")) {
        dirs.extend([PathBuf::from("/home/linuxbrew/.linuxbrew/bin"), home.join(".linuxbrew/bin"), PathBuf::from("/usr/bin"), PathBuf::from("/snap/bin")]);
    }
    dirs.extend([PathBuf::from("/run/current-system/sw/bin"), home.join(".nix-profile/bin")]);
    dirs
}

pub fn child_path() -> String {
    let extra = tool_dirs().iter().map(|d| d.to_string_lossy().into_owned()).collect::<Vec<_>>().join(":");
    match std::env::var("PATH") {
        Ok(p) if !p.is_empty() => format!("{p}:{extra}"),
        _ => extra,
    }
}

pub fn login_shell() -> String {
    #[cfg(test)]
    if let Some(dir) = STAND_IN.with(|d| d.borrow().clone()) {
        return dir.join("sh").to_string_lossy().into_owned();
    }
    std::env::var("SHELL").ok().filter(|s| s.starts_with('/')).unwrap_or_else(|| if cfg!(target_os = "macos") { "/bin/zsh".into() } else { "/bin/sh".into() })
}

pub fn install_hint(name: &str) -> String {
    if cfg!(target_os = "macos") { format!("brew install {name}") } else { format!("install {name} with your package manager") }
}

pub struct Install {
    pub command: Option<String>,
    pub how: String,
    pub page: &'static str,
}

pub fn install(name: &str) -> Install {
    let (package, page) = match name {
        // Arch calls GitHub's `github-cli`; Debian, Fedora and Homebrew call it `gh`.
        "gh" => ("github-cli", "https://github.com/cli/cli#installation"),
        _ => ("glab", "https://gitlab.com/gitlab-org/cli#installation"),
    };
    if cfg!(target_os = "macos") {
        Install { command: Some(format!("brew install {name}")), how: "Install it with Homebrew.".into(), page }
    } else {
        let called = if package == name { format!("the {name} package") } else { format!("the {package} package (it’s {name} on Debian and Fedora)") };
        Install { command: None, how: format!("Install {called} with your package manager."), page }
    }
}
