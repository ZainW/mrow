//! What reaches outside the window: the Dock badge, the app's appearance (so native menus and
//! the title bar match the chosen theme), and notifications.

use std::sync::{Mutex, OnceLock};

use rune::{AppHandle, ColorScheme};

use crate::app::App;
use crate::data::inbox::Notice;

/// The merge request a clicked notification asked to show, picked up by the next poll.
static CLICKED: Mutex<Option<String>> = Mutex::new(None);

/// The running app, for the appearance. Unset in headless runs.
static HANDLE: OnceLock<AppHandle<App>> = OnceLock::new();

pub fn set_handle(handle: AppHandle<App>) {
    let _ = HANDLE.set(handle);
}

/// The waiting count on the Dock icon, or none.
pub fn set_badge(count: usize) {
    // Off macOS Rune has no app-wide badge and says so; nothing to do about it.
    let _ = rune::taskbar::set_app_badge(Some(u32::try_from(count).unwrap_or(u32::MAX)));
}

/// Sets the app's appearance from the preference: System follows the OS, the others force it.
/// On macOS that's NSApp's appearance, so native menus and the title bar match the theme.
pub fn apply_appearance() {
    use crate::data::prefs::{self, Appearance};
    let Some(handle) = HANDLE.get() else { return };
    handle.set_color_scheme(match prefs::read(|p| p.appearance) {
        Appearance::System => ColorScheme::System,
        Appearance::Light => ColorScheme::Light,
        Appearance::Dark => ColorScheme::Dark,
    });
}

/// Names Mrow to the notification server: rune-notify reads the identity's desktop entry
/// (`com.zain.mrow.desktop`, which `packaging/linux` installs) for the app's icon.
pub fn register() {
    let identity = rune_notify::Identity::new("com.zain.mrow", "Mrow").icon_name("com.zain.mrow");
    if let Err(why) = rune_notify::register(&identity) {
        eprintln!("notifications: {why}");
    }
    // Linux answers on its own thread, which starts on the first call; start it now so a banner
    // posted before any of those isn't dropped for a backend that hasn't answered yet.
    rune_notify::prepare();
}

/// Listens for clicks on Mrow's notifications. `activate` brings the window forward with the
/// click's activation token, which Wayland needs before a window may take focus.
pub fn listen(activate: impl Fn(String) + Send + Sync + 'static) {
    rune_notify::on_click(move |click| {
        let Some(id) = click.get("id") else { return };
        *CLICKED.lock().unwrap_or_else(|e| e.into_inner()) = Some(id.to_string());
        activate(click.activation_token().unwrap_or_default().to_string());
    });
}

pub fn take_clicked() -> Option<String> {
    CLICKED.lock().unwrap_or_else(|e| e.into_inner()).take()
}

/// One banner per notice. A later one for the same merge request replaces it; a click opens it.
pub fn notify(notices: &[Notice]) {
    for notice in notices {
        let n = rune_notify::Notification::new(notice.request.clone(), notice.title.clone()).body(notice.body.clone()).info("id", notice.request.clone());
        // Every daemon on Linux shows a default action's button; the other platforms' banners
        // stay as they are.
        #[cfg(target_os = "linux")]
        let n = n.action("open", "Open");
        // Elsewhere a post that doesn't go through can't be made to: the app can't notify at all.
        if !rune_notify::post(&n) && cfg!(target_os = "linux") {
            wait_to_post(n);
        }
    }
}

/// Posts once Linux's notifier answers: it connects on a thread of its own and drops banners that
/// arrive before it does, and a refresh that finds new reviews can land first.
fn wait_to_post(n: rune_notify::Notification) {
    std::thread::spawn(move || {
        for _ in 0..120 {
            if rune_notify::post(&n) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
    });
}

/// Rune's account of what it had to give up: a GPU backend downgraded, a device lost, a surface
/// it couldn't replace. A window app's stderr goes nowhere once it's launched from the dock, so
/// the last few lines are kept in `rune.log` in the cache as well.
pub fn log_rune_diagnostics() {
    rune::on_diagnostic(|d| {
        let window = d.window().map(|w| format!(" [{w}]")).unwrap_or_default();
        let line = format!("{} {} {}: {}{window}", chrono::Local::now().format("%Y-%m-%d %H:%M:%S"), d.severity().as_str(), d.code().as_str(), d.message());
        eprintln!("rune: {line}");
        write_log(&line);
    });
}

/// Keeps `line` in `rune.log` in the cache, starting the file over past `LOG_LIMIT` so it can't
/// grow forever.
fn write_log(line: &str) {
    append(&crate::data::paths::cache_dir(), line);
}

const LOG_LIMIT: u64 = 64 * 1024;

fn append(dir: &std::path::Path, line: &str) {
    use std::io::Write as _;
    if std::fs::create_dir_all(dir).is_err() {
        return;
    }
    let path = dir.join("rune.log");
    let full = std::fs::metadata(&path).is_ok_and(|m| m.len() > LOG_LIMIT);
    let file = if full { std::fs::File::create(&path) } else { std::fs::OpenOptions::new().create(true).append(true).open(&path) };
    if let Ok(mut file) = file {
        let _ = writeln!(file, "{line}");
    }
}

#[cfg(test)]
mod tests {
    use super::{LOG_LIMIT, append};

    fn scratch(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("mrow-platform-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn a_diagnostic_is_added_to_the_log() {
        let dir = scratch("append");
        append(&dir, "one");
        append(&dir, "two");
        assert_eq!(std::fs::read_to_string(dir.join("rune.log")).unwrap(), "one\ntwo\n");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_full_log_starts_over_rather_than_growing() {
        let dir = scratch("full");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("rune.log"), "x".repeat(LOG_LIMIT as usize + 1)).unwrap();
        append(&dir, "the newest line");
        assert_eq!(std::fs::read_to_string(dir.join("rune.log")).unwrap(), "the newest line\n");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
