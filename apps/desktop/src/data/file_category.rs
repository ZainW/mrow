//! What kind of skimmable file a changed file is, if any: a test, a Storybook story, or output
//! nobody wrote. Read from the path, and from the forge's own word where it gives one (GitLab's
//! `generated_file`; GitHub's file list has none). One category a file, so the categories' counts
//! add up to the number hidden.
//!
//! The Changes tab's quick filter hides whole categories: `Hide` is which, and
//! `Filtered` what that leaves of one request's files.

use std::collections::{HashMap, HashSet};

use super::exports::ByFile;
use super::models::FileDiff;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Category {
    Tests,
    Stories,
    Generated,
}

impl Category {
    pub const ALL: [Category; 3] = [Category::Tests, Category::Stories, Category::Generated];

    pub fn key(self) -> &'static str {
        match self {
            Category::Tests => "tests",
            Category::Stories => "stories",
            Category::Generated => "generated",
        }
    }

    pub fn from_key(key: &str) -> Option<Category> {
        Category::ALL.into_iter().find(|c| c.key() == key)
    }

    pub fn name(self) -> &'static str {
        match self {
            Category::Tests => "Tests",
            Category::Stories => "Stories",
            Category::Generated => "Generated",
        }
    }

    pub fn counted(self, n: usize) -> String {
        match (self, n) {
            (Category::Tests, 1) => "1 test".into(),
            (Category::Tests, n) => format!("{n} tests"),
            (Category::Stories, 1) => "1 story".into(),
            (Category::Stories, n) => format!("{n} stories"),
            (Category::Generated, n) => format!("{n} generated"),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Hide {
    categories: [bool; 3],
    pub only_exports: bool,
}

pub const EXPORTED_CHANGES: &str = "exported-changes";

impl Hide {
    pub fn from_keys<S: AsRef<str>>(keys: &[S]) -> Hide {
        let mut hide = Hide::default();
        for key in keys.iter().map(AsRef::as_ref) {
            if key == EXPORTED_CHANGES {
                hide.only_exports = true;
            } else if let Some(c) = Category::from_key(key) {
                hide.categories[c as usize] = true;
            }
        }
        hide
    }

    pub fn keys(self) -> Vec<String> {
        Category::ALL
            .into_iter()
            .filter(|&c| self.hides(c))
            .map(Category::key)
            .chain(self.only_exports.then_some(EXPORTED_CHANGES))
            .map(str::to_string)
            .collect()
    }

    pub fn hides(self, c: Category) -> bool {
        self.categories[c as usize]
    }

    pub fn toggled(mut self, c: Category) -> Hide {
        self.categories[c as usize] = !self.categories[c as usize];
        self
    }

    pub fn excludes(self, category: Option<Category>, exported: bool) -> bool {
        category.is_some_and(|c| self.hides(c)) || self.only_exports && !exported
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Filtered {
    hidden: Vec<bool>,
    tally: [usize; 3],
    pub exported: usize,
    only_exports: bool,
}

impl Filtered {
    pub fn off(files: usize) -> Filtered {
        Filtered { hidden: vec![false; files], ..Filtered::default() }
    }

    pub fn new(categories: &[Option<Category>], exports: &ByFile, hide: Hide, shown_anyway: &[usize]) -> Filtered {
        let mut tally = [0; 3];
        let mut exported = 0;
        let hidden = categories
            .iter()
            .zip(exports)
            .enumerate()
            .map(|(f, (&category, lines))| {
                if let Some(c) = category {
                    tally[c as usize] += 1;
                }
                let changed = !lines.is_empty();
                exported += usize::from(changed);
                hide.excludes(category, changed) && !shown_anyway.contains(&f)
            })
            .collect();
        Filtered { hidden, tally, exported, only_exports: hide.only_exports }
    }

    pub fn is_hidden(&self, f: usize) -> bool {
        self.hidden.get(f).copied().unwrap_or(false)
    }

    pub fn hidden_count(&self) -> usize {
        self.hidden.iter().filter(|&&h| h).count()
    }

    pub fn shown(&self) -> Vec<usize> {
        (0..self.hidden.len()).filter(|&f| !self.hidden[f]).collect()
    }

    pub fn files(&self) -> usize {
        self.hidden.len()
    }

    pub fn count(&self, c: Category) -> usize {
        self.tally[c as usize]
    }

    pub fn offers(&self) -> bool {
        self.tally.iter().any(|&n| n > 0) || self.offers_exports()
    }

    pub fn offers_exports(&self) -> bool {
        self.exported > 0 || self.only_exports
    }
}

pub fn categories(files: &[FileDiff]) -> Vec<Option<Category>> {
    files.iter().map(category).collect()
}

#[derive(Debug, Default)]
pub struct Revealed {
    files: HashMap<String, HashSet<String>>,
    version: u64,
}

impl Revealed {
    pub fn insert(&mut self, request: &str, file: String) {
        if self.files.entry(request.to_string()).or_default().insert(file) {
            self.version += 1;
        }
    }

    pub fn clear(&mut self) {
        if !self.files.is_empty() {
            self.files.clear();
            self.version += 1;
        }
    }

    pub fn of(&self, request: &str) -> Option<&HashSet<String>> {
        self.files.get(request)
    }

    pub fn version(&self) -> u64 {
        self.version
    }
}

pub fn category(file: &FileDiff) -> Option<Category> {
    if file.generated_file { Some(Category::Generated) } else { category_of_path(file.path()) }
}

const GENERATED_NAMES: &[&str] = &[
    "package-lock.json",
    "npm-shrinkwrap.json",
    "pnpm-lock.yaml",
    "yarn.lock",
    "bun.lock",
    "bun.lockb",
    "deno.lock",
    "Cargo.lock",
    "Gemfile.lock",
    "poetry.lock",
    "uv.lock",
    "Pipfile.lock",
    "composer.lock",
    "go.sum",
    "go.work.sum",
    "Gopkg.lock",
    "Podfile.lock",
    "Package.resolved",
    "flake.lock",
    "mix.lock",
    "pubspec.lock",
    "packages.lock.json",
    ".terraform.lock.hcl",
    "graphql.schema.json",
    "routeTree.gen.ts",
];

const GENERATED_FOLDERS: &[&str] = &["__generated__", "node_modules"];

const GENERATED_ENDINGS: &[&str] = &[
    ".pb.go",
    ".pb.gw.go",
    "_generated.go",
    "_pb2.py",
    "_pb2.pyi",
    "_pb2_grpc.py",
    "_pb.js",
    "_pb.d.ts",
    ".min.js",
    ".min.css",
    ".js.map",
    ".css.map",
    ".g.dart",
    ".freezed.dart",
    ".g.cs",
    ".designer.cs",
    ".Designer.cs",
];

const CODE: &[&str] = &[
    "ts", "tsx", "js", "jsx", "mjs", "cjs", "mts", "cts", "vue", "svelte", "py", "rb", "go", "rs", "java", "kt", "kts", "swift", "cs", "scala", "php", "dart",
    "ex", "exs", "c", "cc", "cpp", "m", "mm", "clj", "hs",
];

const JS: &[&str] = &["ts", "tsx", "js", "jsx", "mjs", "cjs", "mts", "cts", "vue", "svelte"];

const CLASS_TESTS: &[&str] = &["java", "kt", "kts", "swift", "cs", "scala", "php", "m", "mm"];

const WORKSPACES: &[&str] = &["apps", "packages", "libs", "services", "crates", "plugins", "modules"];

fn test_source(folders: &[&str]) -> bool {
    test_folder(folders, "")
        || folders.iter().enumerate().any(|(i, f)| {
            let parent = i.checked_sub(1).map(|p| folders[p]);
            let project = f.ends_with("Tests")
                && match parent {
                    None | Some("Tests" | "tests" | "test") => true,
                    Some("src") => f.ends_with(".Tests"),
                    Some(_) => false,
                };
            project || (parent == Some("src") && f.ends_with("Test"))
        })
}

fn test_folder(folders: &[&str], extension: &str) -> bool {
    const NAMES: &[&str] = &["test", "tests", "Tests"];
    let dart_lib = extension == "dart" && folders.contains(&"lib");
    project_folder(folders, NAMES) || (under_src(folders, NAMES) && !dart_lib) || (extension == "py" && folders.contains(&"tests"))
}

fn under_src(folders: &[&str], wanted: &[&str]) -> bool {
    folders.windows(2).any(|w| w[0] == "src" && wanted.contains(&w[1]))
}

fn project_folder(folders: &[&str], wanted: &[&str]) -> bool {
    folders
        .iter()
        .enumerate()
        .any(|(i, f)| wanted.contains(f) && (i == 0 || (i == 2 && WORKSPACES.contains(&folders[0]))) && !folders[i + 1..].contains(&"src"))
}

pub fn category_of_path(path: &str) -> Option<Category> {
    let (folders, name) = match path.rsplit_once('/') {
        Some((folders, name)) => (folders, name),
        None => ("", path),
    };
    let folders: Vec<&str> = if folders.is_empty() { Vec::new() } else { folders.split('/').collect() };
    let inside = |wanted: &[&str]| folders.iter().any(|f| wanted.contains(f));
    let (stem, extension) = name.rsplit_once('.').unwrap_or((name, ""));
    let marked_by = |mark: &str| stem.rsplit_once('.').is_some_and(|(_, part)| part == mark);
    let routes = inside(&["routes", "pages"]);
    let marked = |mark: &str| !routes && marked_by(mark);
    let code = CODE.contains(&extension);
    let js = JS.contains(&extension);
    let graphql = matches!(extension, "graphql" | "gql");

    if GENERATED_NAMES.contains(&name)
        || inside(GENERATED_FOLDERS)
        || project_folder(&folders, &["generated"])
        || under_src(&folders, &["generated"])
        || GENERATED_ENDINGS.iter().any(|end| name.ends_with(end))
        || name.starts_with("zz_generated")
        || ((code || graphql) && (marked("generated") || marked("gen")))
    {
        return Some(Category::Generated);
    }
    if inside(&["__stories__"]) || ((code || extension == "mdx") && (marked("stories") || marked("story"))) {
        return Some(Category::Stories);
    }
    let named_test = match extension {
        _ if js && (marked("test") || marked("spec") || marked("e2e") || (marked("cy") && inside(&["cypress"]))) => true,
        "go" => stem.ends_with("_test"),
        "py" => stem.starts_with("test_") || stem == "conftest" || (stem.ends_with("_test") && test_folder(&folders, extension)),
        "c" | "cc" | "cpp" => stem.ends_with("_unittest") || stem.ends_with("_browsertest") || (stem.ends_with("_test") && test_folder(&folders, extension)),
        "dart" => stem.ends_with("_test") && project_folder(&folders, &["test", "integration_test"]),
        "exs" => stem.ends_with("_test"),
        "rb" => stem.ends_with("_spec") && inside(&["spec"]),
        _ => false,
    };
    let in_test_source = CLASS_TESTS.contains(&extension) && ["Test", "Tests"].iter().any(|end| stem.ends_with(end)) && test_source(&folders);
    let api_description = ["openapi", "swagger", "asyncapi"].iter().any(|api| stem.to_ascii_lowercase().starts_with(api));
    let in_tests = inside(&["__tests__", "__snapshots__", "__mocks__", "__fixtures__", "testdata"])
        || test_folder(&folders, extension)
        || (code && project_folder(&folders, &["e2e"]))
        || ((extension == "rb" || js) && !api_description && project_folder(&folders, &["spec"]));
    (named_test || in_test_source || in_tests).then_some(Category::Tests)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(old: &str, new: &str) -> FileDiff {
        FileDiff {
            old_path: old.into(),
            new_path: new.into(),
            diff: String::new(),
            new_file: false,
            renamed_file: old != new && !old.is_empty() && !new.is_empty(),
            deleted_file: new.is_empty(),
            too_large: false,
            collapsed: false,
            generated_file: false,
            lines: vec![],
            added: 0,
            removed: 0,
            digest: 0,
        }
    }

    fn filtered(files: &[FileDiff], hide: Hide, shown_anyway: &[usize]) -> Filtered {
        let exports = files.iter().map(|file| super::super::exports::declarations(file).collect()).collect();
        Filtered::new(&categories(files), &exports, hide, shown_anyway)
    }

    fn all(paths: &[&str], wanted: Option<Category>) {
        for path in paths {
            assert_eq!(category_of_path(path), wanted, "{path}");
        }
    }

    #[test]
    fn lockfiles_schemas_and_codegen_output_are_generated() {
        all(
            &[
                "pnpm-lock.yaml",
                "apps/web/package-lock.json",
                "Cargo.lock",
                "go.sum",
                "api/graphql.schema.json",
                "src/__generated__/schema.graphql",
                "schema.generated.graphql",
                "src/__generated__/graphql.ts",
                "src/generated/client.ts",
                "proto/ledger.pb.go",
                "proto/ledger_pb2.py",
                "src/routeTree.gen.ts",
                "src/queries.generated.tsx",
                "pkg/apis/zz_generated.deepcopy.go",
                "public/vendor.min.js",
                "lib/model.freezed.dart",
            ],
            Some(Category::Generated),
        );
    }

    #[test]
    fn jest_snapshots_stay_tests() {
        all(&["src/__snapshots__/Export.test.tsx.snap", "web/__snapshots__/table.snap"], Some(Category::Tests));
    }

    #[test]
    fn tests_by_name_and_by_folder() {
        all(
            &[
                "web/src/export.test.ts",
                "web/src/Button.spec.tsx",
                "pkg/ledger/cursor_test.go",
                "spec/models/ledger_spec.rb",
                "engines/billing/spec/models/invoice_spec.rb",
                "spec/models/ledger.rb",
                "tests/export.rs",
                "tests/fixtures/ledger.json",
                "src/__tests__/Export.js",
                "src/__snapshots__/Export.test.tsx.snap",
                "scripts/test_export.py",
                "tests/conftest.py",
                "src/test/java/LedgerTest.java",
                "Tests/LedgerTests/LedgerTests.swift",
                "app/src/androidTest/java/com/acme/LedgerTest.kt",
                "Ledger.Tests/ExportTests.cs",
                "tests/export_test.cc",
                "test/ledger_test.exs",
                "lib/ledger_test.exs",
                "pkg/ledger/ledger_test.go",
                "tests/ledger_test.py",
                "pkg/tests/test_x.py",
                "pkg/tests/helpers.py",
                "src/acme/test_results.py",
                "src/net/ledger_browsertest.cc",
                "src/net/ledger_unittest.cc",
                "test/ledger_test.dart",
                "integration_test/app_test.dart",
                "packages/ui/test/button_test.dart",
                "src/test/resources/rows.json",
                "e2e/export.spec.ts",
                "e2e/login.cy.ts",
                "cypress/e2e/login.cy.ts",
                "apps/web/e2e/login.ts",
                "apps/web/src/export.e2e.ts",
                "pkg/testdata/rows.csv",
            ],
            Some(Category::Tests),
        );
    }

    #[test]
    fn stories_by_name() {
        all(&["web/src/Button.stories.tsx", "web/src/Button.story.vue", "docs/Intro.stories.mdx", "src/__stories__/Table.tsx"], Some(Category::Stories));
    }

    #[test]
    fn look_alikes_are_ordinary_source() {
        all(
            &[
                "src/export/job.rs",
                "src/contest.ts",
                "src/latest.go",
                "src/testing.ts",
                "src/test.ts",
                "src/spec.ts",
                "src/stories/StoryViewer.tsx",
                "src/story.ts",
                "internal/crypto/key_gen.go",
                "internal/crypto/id_gen.go",
                "internal/crypto/token_gen.go",
                "app/src/main/kotlin/TweenSpec.kt",
                "app/src/main/kotlin/AnimationSpec.kt",
                "Sources/Layout/LayoutSpec.swift",
                "src/main/java/com/acme/analytics/ABTest.java",
                "src/main/kotlin/LoadTest.kt",
                "src/ab_test.ts",
                "src/speed_test.rs",
                "app/services/ab_test.rb",
                "app/services/ab_spec.ts",
                "src/spec/parser.rs",
                "packages/spec/src/index.ts",
                "src/e2e/runner.ts",
                "lib/e2e/browser.rb",
                "apps/web/src/messages.cy.ts",
                "src/routes/api.story.$storyId.ts",
                "spec/openapi.yaml",
                "docs/protocol.spec.md",
                "app/models/product_spec.rb",
                "app/models/tech_spec.rb",
                "lib/acme/api_spec.rb",
                "lib/services/ab_test.dart",
                "lib/features/speed_test/speed_test.dart",
                "services/ab_test.py",
                "app/experiments/ab_test.py",
                "src/net/speed_test.cc",
                "src/ab_test.cpp",
                "src/pages/tests/[id].tsx",
                "app/routes/tests/index.tsx",
                "app/views/tests/show.html.erb",
                "src/features/tests/TestList.tsx",
                "django/test/client.py",
                "django/test/runner.py",
                "src/main/java/com/acme/test/ABTest.java",
                "src/routes/api.story.ts",
                "src/routes/api.stories.ts",
                "src/routes/account.test.tsx",
                "src/routes/account.spec.tsx",
                "app/routes/api.story.$storyId.ts",
                "src/routes/api.gen.ts",
                "app/routes/images.gen.tsx",
                "src/routes/reports.generated.tsx",
                "src/pages/api/health.test.ts",
                "pages/reports.generated.tsx",
                "pages/api/users.spec.ts",
                "src/Acme.Web/Features/ABTests/ABTest.cs",
                "Acme/Features/SplitTests/SplitTest.cs",
                "Sources/App/SpeedTests/SpeedTest.swift",
                "Sources/Experiments/ABTests/ABTests.swift",
                "src/ABTests/ABTest.php",
                "app/Http/Controllers/LoadTests/LoadTest.php",
                "spec/v1/config.go",
                "spec/types.rs",
                "lib/src/test/test_mode.dart",
                "src/reports/generated/ReportList.tsx",
                "app/features/generated/Card.tsx",
                "spec/openapi.ts",
                "spec/swagger.js",
                "api/ledger.graphql",
                "schema.graphql",
                "api/schema.gql",
                "src/generator.ts",
                "src/regenerated/notes.ts",
                "package.json",
                "README.md",
                "Makefile",
                "",
            ],
            None,
        );
    }

    #[test]
    fn what_a_folder_or_a_framework_does_hold_still_counts() {
        all(&["src/routes/__tests__/account.tsx", "app/routes/__tests__/api.story.ts"], Some(Category::Tests));
        all(&["src/routes/routeTree.gen.ts", "app/routeTree.gen.ts", "routeTree.gen.ts"], Some(Category::Generated));
        all(
            &["generated/api.ts", "apps/web/generated/client.ts", "src/generated/client.ts", "a/b/__generated__/c.ts", "node_modules/x/index.js"],
            Some(Category::Generated),
        );
        all(&["test/Ledger.java", "crates/ledger/tests/export.rs", "src/test/java/com/acme/LedgerTest.java"], Some(Category::Tests));
        all(&["pages/__tests__/index.tsx"], Some(Category::Tests));
        all(
            &["LedgerTests/ExportTests.cs", "Tests/LedgerTests/LedgerTests.swift", "tests/Acme.Tests/LedgerTests.cs", "src/Acme.Tests/LedgerTests.cs"],
            Some(Category::Tests),
        );
        all(&["spec/models/ledger.rb", "spec/ledger.ts", "spec/ledger.js"], Some(Category::Tests));
        all(&["test/ledger_test.dart", "packages/ui/test/button_test.dart"], Some(Category::Tests));
    }

    #[test]
    fn one_category_each_generated_before_stories_before_tests() {
        assert_eq!(category_of_path("tests/__generated__/mocks.ts"), Some(Category::Generated));
        assert_eq!(category_of_path("tests/Button.stories.tsx"), Some(Category::Stories));
    }

    #[test]
    fn the_forges_word_beats_the_path() {
        let mut f = file("src/api/client.ts", "src/api/client.ts");
        assert_eq!(category(&f), None);
        f.generated_file = true;
        assert_eq!(category(&f), Some(Category::Generated));
    }

    #[test]
    fn a_renamed_or_deleted_file_goes_by_where_it_is() {
        assert_eq!(category(&file("src/export.ts", "tests/export.ts")), Some(Category::Tests));
        assert_eq!(category(&file("src/export.test.ts", "")), Some(Category::Tests), "a deleted one by where it was");
    }

    fn request() -> Vec<FileDiff> {
        let mut files: Vec<FileDiff> = [
            "src/export.rs",
            "src/export.test.ts",
            "src/import.test.ts",
            "tests/rows.rs",
            "web/Button.stories.tsx",
            "web/Table.stories.tsx",
            "pnpm-lock.yaml",
            "src/api/client.ts",
            "README.md",
        ]
        .iter()
        .map(|p| file(p, p))
        .collect();
        files[7].generated_file = true;
        files
    }

    #[test]
    fn nothing_is_hidden_until_a_category_is() {
        let f = filtered(&request(), Hide::default(), &[]);
        assert_eq!(f.hidden_count(), 0);
        assert_eq!(f.shown(), (0..9).collect::<Vec<_>>());
        assert!(f.offers(), "the chips are there to press");
    }

    #[test]
    fn each_chip_counts_its_files_hidden_or_not() {
        let files = request();
        let off = filtered(&files, Hide::default(), &[]);
        let on = filtered(&files, Hide::default().toggled(Category::Tests), &[]);
        for f in [&off, &on] {
            assert_eq!((f.count(Category::Tests), f.count(Category::Stories), f.count(Category::Generated)), (3, 2, 2));
            assert_eq!(f.files(), 9);
        }
    }

    #[test]
    fn hiding_a_category_leaves_the_other_files_in_order() {
        let files = request();
        let f = filtered(&files, Hide::default().toggled(Category::Tests), &[]);
        assert_eq!(f.hidden_count(), 3);
        assert_eq!(f.shown(), [0, 4, 5, 6, 7, 8]);
        assert!(f.is_hidden(1) && !f.is_hidden(0));
        let f = filtered(&files, Hide::default().toggled(Category::Tests).toggled(Category::Stories).toggled(Category::Generated), &[]);
        assert_eq!(f.shown(), [0, 8]);
        assert_eq!(f.hidden_count(), 7, "the categories' counts add up to the files hidden");
    }

    #[test]
    fn a_jump_shows_a_hidden_file_without_changing_the_counts() {
        let files = request();
        let f = filtered(&files, Hide::default().toggled(Category::Tests), &[2]);
        assert_eq!(f.hidden_count(), 2);
        assert!(!f.is_hidden(2));
        assert_eq!(f.count(Category::Tests), 3);
    }

    #[test]
    fn a_diff_with_nothing_to_filter_offers_nothing() {
        let files = vec![file("src/a.rs", "src/a.rs"), file("README.md", "README.md")];
        let f = filtered(&files, Hide::default().toggled(Category::Tests), &[]);
        assert!(!f.offers());
        assert_eq!(f.hidden_count(), 0);
        assert!(!Filtered::off(4).offers());
        assert_eq!(Filtered::off(4).shown(), [0, 1, 2, 3]);
    }

    #[test]
    fn hidden_categories_survive_the_round_trip_through_settings() {
        let hide = Hide::default().toggled(Category::Generated).toggled(Category::Tests);
        assert_eq!(hide.keys(), ["tests", "generated"]);
        assert_eq!(Hide::from_keys(&hide.keys()), hide);
        assert_eq!(Hide::from_keys(&["stories", "from-the-future"]), Hide::default().toggled(Category::Stories), "an unknown key is skipped");
    }

    #[test]
    fn exported_changes_compose_with_hidden_categories_and_revealed_files() {
        let categories = [None, Some(Category::Tests), None];
        let exports = vec![vec![1, 3], vec![2], vec![]];
        let only = Hide::from_keys(&[EXPORTED_CHANGES]);
        assert_eq!(only.keys(), [EXPORTED_CHANGES]);
        let filtered = Filtered::new(&categories, &exports, only, &[]);
        assert_eq!(filtered.exported, 2, "the chip counts files, not declarations");
        assert_eq!(filtered.shown(), [0, 1]);
        assert_eq!(filtered.hidden_count(), 1);
        let hide_tests = only.toggled(Category::Tests);
        assert_eq!(Filtered::new(&categories, &exports, hide_tests, &[]).shown(), [0]);
        assert_eq!(Filtered::new(&categories, &exports, hide_tests, &[2]).shown(), [0, 2]);
        let no_exports = Filtered::new(&[None], &vec![vec![]], only, &[]);
        assert!(no_exports.offers_exports(), "the pressed chip must still be available to turn off");
        assert_eq!(no_exports.hidden_count(), 1);
    }
}
