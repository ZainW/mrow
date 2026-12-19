//! Where a picture in a description or comment comes from, and fetching it. GitLab uploads sit
//! behind the user's login, so they go through `glab api` (which holds the token); anything
//! else is a plain download with `curl`. Fetched pictures are kept on disk.
//!
//! A changed picture's two sides (experimental: Compare changed pictures) are files at commits,
//! read through the forge's CLI as a diff's unchanged lines are. Those aren't kept on disk.

use std::path::PathBuf;
use std::process::Command;

use crate::data::cli::Cli;
use crate::data::forge::Forge;
use crate::data::models::{MergeRequest, fnv1a};
use crate::data::prefs;

/// The most of a changed picture that's read: past this its side says it's too large instead.
/// Rune decodes up to 256 MiB of file and 8192 pixels a side; a picture kept in a repository to
/// be looked at is a fraction of this, and a build artefact named `.png` isn't worth the wait.
pub const PICTURE_CAP: usize = 20 * 1024 * 1024;

/// Whether `path` names a picture Mrow can compare, by its extension alone: PNG, JPEG, GIF,
/// WebP, AVIF and SVG. What the file holds is found out when it's fetched.
pub fn is_picture(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    let Some((stem, extension)) = name.rsplit_once('.') else { return false };
    !stem.is_empty() && ["png", "jpg", "jpeg", "gif", "webp", "avif", "svg"].iter().any(|e| extension.eq_ignore_ascii_case(e))
}

/// Whether `path` is an SVG: a picture whose changes are lines of text too.
pub fn is_svg(path: &str) -> bool {
    is_picture(path) && path.rsplit_once('.').is_some_and(|(_, e)| e.eq_ignore_ascii_case("svg"))
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum ImageSource {
    Upload {
        project: String,
        secret: String,
        file: String,
    },
    Web(String),
    /// A file as it stands at a commit: one side of a changed picture.
    File {
        forge: Forge,
        host: Option<String>,
        project: String,
        path: String,
        sha: String,
    },
}

/// What reading a picture's bytes came to.
#[derive(Clone, Debug, PartialEq)]
pub enum Read {
    Bytes(Vec<u8>),
    /// More than `PICTURE_CAP`, so the rest was left unread.
    TooLarge,
    Failed(String),
}

impl ImageSource {
    /// `path` as it stands at `sha` in `item`'s project, on the host `item` came from.
    pub fn file(item: &MergeRequest, path: &str, sha: &str) -> ImageSource {
        ImageSource::File { forge: item.kind(), host: item.host.clone(), project: item.project_path.clone(), path: path.to_string(), sha: sha.to_string() }
    }

    /// `/uploads/<secret>/<file>` (relative to the project), `/-/project/<id>/uploads/…`, or a
    /// full URL, which is an upload too when it's on the project's host.
    pub fn resolve(raw: &str, base: Option<&str>) -> Option<ImageSource> {
        let raw = raw.trim();
        let (origin, project) = match base {
            Some(b) => split_url(b),
            None => (String::new(), String::new()),
        };
        if raw.starts_with("/uploads/") || raw.starts_with("uploads/") {
            if project.is_empty() {
                return None;
            }
            return upload(&project, raw.trim_start_matches('/'));
        }
        if let Some(rest) = raw.strip_prefix("/-/project/") {
            let (id, path) = rest.split_once('/')?;
            return upload(id, path);
        }
        let lower = raw.to_ascii_lowercase();
        if !(lower.starts_with("http://") || lower.starts_with("https://")) {
            return None;
        }
        let (url_origin, url_path) = split_url(raw);
        if !origin.is_empty() && url_origin.eq_ignore_ascii_case(&origin) {
            if let Some(at) = url_path.find("/uploads/").or_else(|| url_path.starts_with("uploads/").then_some(0)) {
                let mut owner = url_path[..at].trim_matches('/').to_string();
                if let Some(o) = owner.strip_prefix("-/project/") {
                    owner = o.to_string();
                }
                if let Some(o) = owner.strip_suffix("/-") {
                    owner = o.to_string();
                }
                let tail = url_path[at..].trim_start_matches('/');
                if !owner.is_empty() {
                    if let Some(source) = upload(&owner, tail) {
                        return Some(source);
                    }
                }
            }
        }
        Some(ImageSource::Web(raw.to_string()))
    }

    pub fn key(&self) -> String {
        match self {
            ImageSource::Upload { project, secret, file } => format!("upload|{project}|{secret}|{file}"),
            ImageSource::Web(url) => format!("web|{url}"),
            ImageSource::File { forge, host, project, path, sha } => {
                format!("file|{}|{}|{project}|{sha}|{path}", forge.raw(), host.as_deref().unwrap_or_default())
            }
        }
    }

    /// Reads the picture (blocking) and says what became of it. Only a file at a commit can be
    /// too large or say why it failed; the others are `fetch`.
    pub fn read(&self) -> Read {
        match self {
            ImageSource::File { forge, host, project, path, sha } => match forge.file_bytes(&forge.cli().on(host.clone()), project, path, sha, PICTURE_CAP) {
                Ok(Some(bytes)) if bytes.is_empty() => Read::Failed("The file is empty.".into()),
                Ok(Some(bytes)) => Read::Bytes(bytes),
                Ok(None) => Read::TooLarge,
                Err(e) => Read::Failed(e),
            },
            _ => self.fetch().map_or_else(|| Read::Failed("The picture couldn’t be fetched.".into()), Read::Bytes),
        }
    }

    /// Downloads the picture (blocking), from the disk cache when it's there.
    pub fn fetch(&self) -> Option<Vec<u8>> {
        let path = disk_path(self);
        if let Ok(data) = std::fs::read(&path) {
            return Some(data);
        }
        let data = match self {
            ImageSource::Upload { project, secret, file } => {
                let id = if project.chars().all(|c| c.is_ascii_digit()) { project.clone() } else { encode(project, false) };
                let name = encode(file, true);
                let data = Cli::glab().api(&[format!("projects/{id}/uploads/{secret}/{name}")], None).ok()?;
                // A missing upload comes back as a JSON error rather than a failure.
                if data.is_empty() || data[0] == b'{' {
                    return None;
                }
                data
            }
            ImageSource::Web(url) => {
                let out = Command::new("/usr/bin/curl").args(["-sSfL", "--max-time", "30", "-A", "Mrow", url]).output().ok()?;
                if !out.status.success() || out.stdout.is_empty() {
                    return None;
                }
                out.stdout
            }
            ImageSource::File { .. } => match self.read() {
                Read::Bytes(bytes) => bytes,
                _ => return None,
            },
        };
        // Uploads are kept; anything on the web can change, so it's fetched each launch.
        if let (ImageSource::Upload { .. }, Some(dir)) = (self, path.parent()) {
            let _ = std::fs::create_dir_all(dir);
            let _ = std::fs::write(&path, &data);
        }
        Some(data)
    }
}

/// "https://host/group/project" as ("https://host", "group/project").
fn split_url(url: &str) -> (String, String) {
    let Some(scheme) = url.find("://") else { return (String::new(), String::new()) };
    let rest = &url[scheme + 3..];
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    let path = path.split(['?', '#']).next().unwrap_or("");
    (format!("{}{}", &url[..scheme + 3], host), path.trim_matches('/').to_string())
}

/// uploads/<secret>/<file>
fn upload(project: &str, path: &str) -> Option<ImageSource> {
    let mut parts = path.splitn(3, '/');
    let (Some("uploads"), Some(secret), Some(file)) = (parts.next(), parts.next(), parts.next()) else { return None };
    if secret.is_empty() || file.is_empty() {
        return None;
    }
    Some(ImageSource::Upload { project: project.to_string(), secret: secret.to_string(), file: decode(file) })
}

fn decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| s.to_string())
}

/// Percent-encodes everything but unreserved characters (and `/` in a path when allowed).
fn encode(s: &str, keep_dots: bool) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        let keep = b.is_ascii_alphanumeric() || (keep_dots && matches!(b, b'.' | b'-' | b'_' | b'~'));
        if keep {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn disk_path(source: &ImageSource) -> PathBuf {
    prefs::folder().join("Images").join(format!("{:016x}", fnv1a(&source.key()) as u64))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_is_told_by_its_paths_extension() {
        for path in ["logo.png", "assets/Hero.PNG", "docs/a b/shot.jpg", "photo.JPEG", "spin.gif", "art/néon.webp", "icons/menu.svg", "hdr.avif", "a.tar.png"]
        {
            assert!(is_picture(path), "{path}");
        }
        // Not by a folder's name, a name that only ends like one, or no name at all.
        for path in
            ["src/png/reader.rs", "README.md", "Makefile", "png", ".png", "images/.gif", "notes.png.txt", "shot.pngx", "icon.ico", "scan.pdf", "raw.bmp", ""]
        {
            assert!(!is_picture(path), "{path}");
        }
        assert!(is_svg("icons/Menu.SVG") && !is_svg("icons/menu.png") && !is_svg("svg/readme.md") && !is_svg(".svg"));
    }

    const SHA: &str = "6ffcdaf4da01c0de5a57e1c9b1e7b3a2d4c5e6f7";

    #[test]
    fn gitlab_is_asked_for_a_files_raw_bytes_with_its_path_escaped_whole() {
        let args = |project: &str, path: &str, rev: &str| Forge::Gitlab.file_args(project, path, rev);
        assert_eq!(
            args("fieldnotes/ledger", "assets/logo.png", SHA),
            ["projects/fieldnotes%2Fledger/repository/files/assets%2Flogo.png/raw?ref=6ffcdaf4da01c0de5a57e1c9b1e7b3a2d4c5e6f7&lfs=true"]
        );
        // A space, a slash, a plus, a hash and letters outside ASCII: every byte but the unreserved ones.
        assert_eq!(
            args("group/sub-group/my.project", "docs/screen shots/état #1+2.png", SHA),
            [format!("projects/group%2Fsub%2Dgroup%2Fmy%2Eproject/repository/files/docs%2Fscreen%20shots%2F%C3%A9tat%20%231%2B2.png/raw?ref={SHA}&lfs=true")]
        );
        // A ref that isn't a sha can't end the query or start another.
        assert_eq!(args("a/b", "x.svg", "feature/logo&x=#1"), ["projects/a%2Fb/repository/files/x.svg/raw?ref=feature%2Flogo%26x%3D%231&lfs=true"]);
        // A diff's unchanged lines are read from the same place, as Git keeps them: no `lfs`.
        assert_eq!(crate::data::gitlab::file_args("a%2Fb", "src/lib.rs", SHA, false), [format!("projects/a%2Fb/repository/files/src%2Flib.rs/raw?ref={SHA}")]);
    }

    #[test]
    fn github_is_asked_for_a_files_raw_bytes_with_its_slashes_kept() {
        let args = |project: &str, path: &str, rev: &str| Forge::Github.file_args(project, path, rev);
        let raw = ["-H", "Accept: application/vnd.github.raw"];
        assert_eq!(args("northwind/atlas", "assets/logo.png", SHA), [raw[0], raw[1], &format!("repos/northwind/atlas/contents/assets/logo.png?ref={SHA}")]);
        assert_eq!(
            args("northwind/atlas", "docs/screen shots/état #1+2.png", SHA),
            [raw[0], raw[1], &format!("repos/northwind/atlas/contents/docs/screen%20shots/%C3%A9tat%20%231%2B2.png?ref={SHA}")]
        );
        assert_eq!(args("a/b", "x.svg", "feature/logo&x=#1"), [raw[0], raw[1], "repos/a/b/contents/x.svg?ref=feature%2Flogo%26x%3D%231"]);
    }

    #[test]
    fn a_file_at_a_commit_is_its_own_source_on_the_host_its_request_came_from() {
        let mut item = crate::fixtures::pushed_review();
        item.forge = Forge::Gitlab;
        item.host = Some("gitlab.example.com".into());
        item.project_path = "fieldnotes/ledger".into();
        let old = ImageSource::file(&item, "assets/logo.png", "aaa111");
        let new = ImageSource::file(&item, "assets/logo.png", "bbb222");
        assert_eq!(old.key(), "file|gitlab|gitlab.example.com|fieldnotes/ledger|aaa111|assets/logo.png");
        assert_ne!(old.key(), new.key(), "each side is fetched and remembered apart");
        // The same picture asked for from another window, or another request on the same commit, is one fetch.
        assert_eq!(new, ImageSource::file(&item, "assets/logo.png", "bbb222"));
        item.host = None;
        assert_eq!(ImageSource::file(&item, "a.png", "c").key(), "file|gitlab||fieldnotes/ledger|c|a.png");
    }
}
