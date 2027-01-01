use std::sync::LazyLock;

use serde::Deserialize;

use super::prefs;
use super::update::{VERSION, newer};

#[derive(Debug, Deserialize)]
pub struct Release {
    pub version: String,
    pub headline: String,
    pub hero: Option<Hero>,
    pub features: Vec<Feature>,
    pub also: Vec<String>,
}

#[derive(Debug, Deserialize)]
pub struct Hero {
    pub title: String,
    pub body: String,
    pub demo: Demo,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Demo {
    CommitByCommit,
    ReturnVisit,
}

pub struct Chapter {
    pub name: &'static str,
    pub caption: &'static str,
}

impl Demo {
    #[cfg(test)]
    pub const ALL: [Demo; 2] = [Demo::CommitByCommit, Demo::ReturnVisit];

    pub fn chapters(self) -> &'static [Chapter] {
        match self {
            Demo::CommitByCommit => &[
                Chapter { name: "Unified", caption: "One column, removed above added." },
                Chapter { name: "Inline", caption: "Changed words marked in place." },
                Chapter { name: "Split", caption: "Old on the left, new on the right." },
                Chapter { name: "Commits", caption: "Step through commits with [ and ]." },
            ],
            Demo::ReturnVisit => &[
                Chapter { name: "Revisit", caption: "Changes says which files to read again, and why." },
                Chapter { name: "Threads", caption: "A thread hangs from its line. Resolved, it folds." },
                Chapter { name: "Finish", caption: "Reread what’s pending, then send your verdict." },
                Chapter { name: "Accounts", caption: "All accounts puts both accounts in one list." },
            ],
        }
    }
}

#[derive(Debug, Deserialize)]
pub struct Feature {
    pub title: String,
    pub body: String,
    pub visual: Visual,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Visual {
    AgentEdits,
    Themes,
    Reviewers,
    Shape,
    Panes,
    HunkKeys,
    HunkAsk,
    Inbox,
    KeptComment,
    Search,
    DiffLayouts,
    HideFiles,
}

pub static RELEASES: LazyLock<Vec<Release>> = LazyLock::new(|| serde_json::from_str(include_str!("releases.json")).expect("releases.json parses"));

pub fn changelog_url(version: &str) -> String {
    format!("https://mrow.wania.app/changelog#v{}", version.replace('.', "-"))
}

pub fn entry(version: &str) -> Option<&'static Release> {
    RELEASES.iter().find(|r| r.version == version)
}

pub fn markdown(r: &Release, demo: Option<&str>) -> String {
    let mut md = format!("## {}\n\n", r.headline);
    if let Some(hero) = &r.hero {
        md += &format!("### {}\n\n", hero.title);
        if let Some(url) = demo {
            md += &format!("![{}]({url})\n\n", hero.title);
        }
        md += &format!("{}\n\n", hero.body);
    }
    for f in &r.features {
        md += &format!("### {}\n\n{}\n\n", f.title, f.body);
    }
    if !r.also.is_empty() {
        md += "### Also\n\n";
        for line in &r.also {
            md += &format!("- {line}\n");
        }
        md += "\n";
    }
    md
}

pub fn due<'a>(notes: &'a [Release], running: &str, seen: &str, fresh: bool) -> Option<&'a Release> {
    if fresh {
        return None;
    }
    let newest = notes.iter().find(|r| !newer(&r.version, running))?;
    (seen.is_empty() || newer(&newest.version, seen)).then_some(newest)
}

pub fn at_launch() -> Option<&'static Release> {
    let fresh = prefs::fresh_install();
    let notes = due(&RELEASES, VERSION, &prefs::read(|p| p.whats_new_seen.clone()), fresh);
    if fresh {
        mark_seen();
    }
    notes
}

pub fn mark_seen() {
    prefs::update(|p| {
        if p.whats_new_seen.is_empty() || newer(VERSION, &p.whats_new_seen) {
            p.whats_new_seen = VERSION.to_string();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(version: &str, headline: &str) -> Release {
        Release { version: version.into(), headline: headline.into(), hero: None, features: vec![], also: vec![] }
    }

    fn shown(running: &str, seen: &str, fresh: bool) -> Option<String> {
        let notes = [note("0.4.0", "Four"), note("0.2.0", "Two")];
        due(&notes, running, seen, fresh).map(|r| r.version.clone())
    }

    #[test]
    fn a_fresh_install_shows_nothing() {
        assert_eq!(shown("0.4.0", "", true), None);
    }

    #[test]
    fn an_update_from_before_the_sheet_existed_shows_the_notes() {
        assert_eq!(shown("0.4.0", "", false), Some("0.4.0".to_string()));
    }

    #[test]
    fn notes_already_seen_stay_closed() {
        assert_eq!(shown("0.4.0", "0.4.0", false), None);
    }

    #[test]
    fn a_version_with_no_notes_shows_nothing_new() {
        assert_eq!(shown("0.4.1", "0.4.0", false), None);
        assert_eq!(shown("0.4.1", "0.3.1", false), Some("0.4.0".to_string()));
        assert_eq!(shown("0.3.1", "", false), Some("0.2.0".to_string()));
        assert_eq!(shown("0.1.0", "", false), None);
    }

    #[test]
    fn the_changelog_link_matches_the_sites_anchors() {
        assert_eq!(changelog_url("0.4.0"), "https://mrow.wania.app/changelog#v0-4-0");
    }

    #[test]
    fn the_release_page_gets_the_sheets_words_with_the_demo_under_its_title() {
        let r = entry("0.4.0").unwrap();
        let md = markdown(r, Some("https://example.com/demo.gif"));
        let hero = r.hero.as_ref().unwrap();
        assert!(md.starts_with(&format!("## {}\n\n### {}\n\n![", r.headline, hero.title)), "{md}");
        assert!(md.contains("(https://example.com/demo.gif)\n\n"));
        for f in &r.features {
            assert!(md.contains(&format!("### {}\n\n{}\n", f.title, f.body)));
        }
        assert!(md.contains(&format!("- {}\n", r.also[0])));
        assert!(!markdown(r, None).contains("!["));
        assert!(entry("0.0.1").is_none());
    }

    #[test]
    fn the_table_is_newest_first_with_a_demo_per_hero() {
        for pair in RELEASES.windows(2) {
            assert!(newer(&pair[0].version, &pair[1].version), "{} comes before {}", pair[0].version, pair[1].version);
        }
        for r in RELEASES.iter() {
            assert!(r.hero.is_some() || !r.features.is_empty(), "{} has notes", r.version);
            if let Some(hero) = &r.hero {
                assert!(!hero.demo.chapters().is_empty());
            }
        }
        for demo in Demo::ALL {
            assert!(RELEASES.iter().any(|r| r.hero.as_ref().is_some_and(|hero| hero.demo == demo)), "{demo:?} is played by an entry");
        }
    }

    #[test]
    fn the_json_parses_with_valid_versions_newest_first() {
        let parsed: Vec<Release> = serde_json::from_str(include_str!("releases.json")).unwrap();
        assert!(!parsed.is_empty());
        for r in &parsed {
            let parts: Vec<_> = r.version.split('.').collect();
            assert!(parts.len() == 3 && parts.iter().all(|p| p.parse::<u32>().is_ok()), "{} is a version", r.version);
        }
        for pair in parsed.windows(2) {
            assert!(newer(&pair[0].version, &pair[1].version), "{} before {}", pair[0].version, pair[1].version);
        }
    }
}
