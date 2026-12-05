//! What's new in each version, newest first: the "What's new" sheet shows the newest entry for
//! the running version or earlier, once, after an update. A release with no entry shows nothing.

use super::prefs;
use super::update::{VERSION, newer};

pub struct Release {
    pub version: &'static str,
    /// The sheet's serif headline.
    pub headline: &'static str,
    /// The feature the sheet leads with, played as a live demo.
    pub hero: Option<Hero>,
    /// The others, as small cards under the demo.
    pub features: &'static [Feature],
    /// One-line changes too small for a card.
    pub also: &'static [&'static str],
}

pub struct Hero {
    pub title: &'static str,
    pub body: &'static str,
    pub demo: Demo,
}

/// A demo the sheet can play. Each is drawn with the app's own views over made-up data.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Demo {
    /// The Changes tab's three diff views, then review by commit.
    CommitByCommit,
}

/// One step of a demo: its name on the chapter pills, and the caption under the stage.
pub struct Chapter {
    pub name: &'static str,
    pub caption: &'static str,
}

impl Demo {
    pub fn chapters(self) -> &'static [Chapter] {
        match self {
            Demo::CommitByCommit => &[
                Chapter { name: "Unified", caption: "One column, removed above added." },
                Chapter { name: "Inline", caption: "Changed words marked in place." },
                Chapter { name: "Split", caption: "Old on the left, new on the right." },
                Chapter { name: "Commits", caption: "Step through commits with [ and ]." },
            ],
        }
    }
}

pub struct Feature {
    pub title: &'static str,
    pub body: &'static str,
    pub visual: Visual,
}

/// The small picture on a feature's card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Visual {
    /// An Ask chat's steps: files edited, then the tests run.
    AgentEdits,
    /// A few Rex themes, each in its own colours.
    Themes,
}

pub const RELEASES: &[Release] = &[
    Release {
        version: "0.4.1",
        headline: "Easier to read",
        hero: None,
        features: &[Feature {
            title: "Readable in every theme",
            body: "Small and muted text in both Mrow themes, line numbers on changed lines, hovered buttons and Ask’s send button all meet contrast now, so the small print stays legible.",
            visual: Visual::Themes,
        }],
        also: &[
            "Added and removed counts line up in columns, and code blocks scroll instead of wrapping.",
            "Toasts sit at the bottom, clear of the tabs, and screen readers announce them.",
            "The reviewer picker stops at the last person and keeps your pick in view.",
            "A failed pipeline shows a cross in the queue, not only a red dot.",
            "Moving through the queue, picking a theme and the Filter and Model shortcuts happen at once.",
        ],
    },
    Release {
        version: "0.4.0",
        headline: "Read a request the way it was written",
        hero: Some(Hero {
            title: "Review commit by commit",
            body: "The Changes tab can list a request’s commits, oldest first. Step through them with [ and ], and the ones you’ve read fold away. Diffs now come three ways: Unified, Inline with changed words marked in place, or Split, old beside new.",
            demo: Demo::CommitByCommit,
        }),
        features: &[
            Feature {
                title: "Ask can work on your own branch",
                body: "On your own requests, the agent can edit files and run tests in a checkout of the branch, then tell you what changed. Turn it on in Settings → Ask. Reviews of other people’s work stay read-only.",
                visual: Visual::AgentEdits,
            },
            Feature {
                title: "41 themes",
                body: "Settings has a new layout, and Appearance shows every Rex theme as a live preview. Pick one for light mode and one for dark.",
                visual: Visual::Themes,
            },
        ],
        also: &["Cycle Diff View in the command palette goes through the three views.", "After a push, only a request’s new commits are read again."],
    },
];

/// Where a version's entry sits in the site's changelog (git-cliff's list of every change).
pub fn changelog_url(version: &str) -> String {
    format!("https://mrow.wania.app/changelog#v{}", version.replace('.', "-"))
}

/// The entry for exactly `version`, if it has one.
pub fn entry(version: &str) -> Option<&'static Release> {
    RELEASES.iter().find(|r| r.version == version)
}

/// An entry as Markdown, for the top of its GitHub release: the sheet's words, with `demo` (a
/// recording of the hero's demo) under the hero's title when there is one.
pub fn markdown(r: &Release, demo: Option<&str>) -> String {
    let mut md = format!("## {}\n\n", r.headline);
    if let Some(hero) = &r.hero {
        md += &format!("### {}\n\n", hero.title);
        if let Some(url) = demo {
            md += &format!("![{}]({url})\n\n", hero.title);
        }
        md += &format!("{}\n\n", hero.body);
    }
    for f in r.features {
        md += &format!("### {}\n\n{}\n\n", f.title, f.body);
    }
    if !r.also.is_empty() {
        md += "### Also\n\n";
        for line in r.also {
            md += &format!("- {line}\n");
        }
        md += "\n";
    }
    md
}

/// The notes to show at launch: the newest entry for `running` or earlier, if it's newer than
/// the version whose notes were last seen (`seen`, blank for none). A fresh install has seen
/// nothing worth showing.
pub fn due<'a>(notes: &'a [Release], running: &str, seen: &str, fresh: bool) -> Option<&'a Release> {
    if fresh {
        return None;
    }
    let newest = notes.iter().find(|r| !newer(r.version, running))?;
    (seen.is_empty() || newer(newest.version, seen)).then_some(newest)
}

/// Run once at launch: the notes due, if any. A fresh install records this version instead, so
/// the next update is the first to show notes.
pub fn at_launch() -> Option<&'static Release> {
    let fresh = prefs::fresh_install();
    let notes = due(RELEASES, VERSION, &prefs::read(|p| p.whats_new_seen.clone()), fresh);
    if fresh {
        mark_seen();
    }
    notes
}

/// Remembers that this version's notes, and every earlier one's, have been seen.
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

    const NOTES: &[Release] = &[
        Release { version: "0.4.0", headline: "Four", hero: None, features: &[], also: &[] },
        Release { version: "0.2.0", headline: "Two", hero: None, features: &[], also: &[] },
    ];

    fn shown(running: &str, seen: &str, fresh: bool) -> Option<&'static str> {
        due(NOTES, running, seen, fresh).map(|r| r.version)
    }

    #[test]
    fn a_fresh_install_shows_nothing() {
        assert_eq!(shown("0.4.0", "", true), None);
    }

    #[test]
    fn an_update_from_before_the_sheet_existed_shows_the_notes() {
        // 0.3.1 never stored a version.
        assert_eq!(shown("0.4.0", "", false), Some("0.4.0"));
    }

    #[test]
    fn notes_already_seen_stay_closed() {
        assert_eq!(shown("0.4.0", "0.4.0", false), None);
    }

    #[test]
    fn a_version_with_no_notes_shows_nothing_new() {
        assert_eq!(shown("0.4.1", "0.4.0", false), None);
        // Skipping straight past a release with notes still shows them.
        assert_eq!(shown("0.4.1", "0.3.1", false), Some("0.4.0"));
        // An older build never shows a newer release's notes.
        assert_eq!(shown("0.3.1", "", false), Some("0.2.0"));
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
        for f in r.features {
            assert!(md.contains(&format!("### {}\n\n{}\n", f.title, f.body)));
        }
        assert!(md.contains(&format!("- {}\n", r.also[0])));
        assert!(!markdown(r, None).contains("!["));
        assert!(entry("0.0.1").is_none());
    }

    #[test]
    fn the_table_is_newest_first_with_a_demo_per_hero() {
        for pair in RELEASES.windows(2) {
            assert!(newer(pair[0].version, pair[1].version), "{} comes before {}", pair[0].version, pair[1].version);
        }
        for r in RELEASES {
            assert!(r.hero.is_some() || !r.features.is_empty(), "{} has notes", r.version);
            if let Some(hero) = &r.hero {
                assert!(!hero.demo.chapters().is_empty());
            }
        }
    }
}
