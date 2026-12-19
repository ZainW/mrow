use super::diff::LineKind;
use super::models::FileDiff;

/// Changed declaration lines, as indices in the diff. An edited declaration counts on both
/// sides; this reads diff lines, not the language's visibility rules.
pub fn declarations(file: &FileDiff) -> impl Iterator<Item = usize> + '_ {
    let prefix = match file.path().rsplit_once('.').map(|(_, ext)| ext) {
        Some("rs") => Some("pub "),
        Some("ts" | "tsx" | "js" | "jsx" | "mts" | "mjs") => Some("export "),
        _ => None,
    };
    file.lines.iter().enumerate().filter_map(move |(i, line)| {
        (matches!(line.kind, LineKind::Added | LineKind::Removed) && prefix.is_some_and(|prefix| line.text.trim_start().starts_with(prefix))).then_some(i)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures;

    #[test]
    fn exports_follow_changed_lines_in_supported_files() {
        let mut files = fixtures::filter_files(&["src/lib.rs", "web/view.tsx", "README.md"]);
        let diffs = [
            "@@ -1,2 +1,2 @@\n-pub fn before() {}\n+pub fn after() {}\n pub fn same() {}\n",
            "@@ -0,0 +1,1 @@\n+export interface View {}\n",
            "@@ -0,0 +1,1 @@\n+pub fn example() {}\n",
        ];
        for (file, diff) in files.iter_mut().zip(diffs) {
            file.diff = diff.into();
            *file = file.clone().prepared();
        }
        assert_eq!(declarations(&files[0]).collect::<Vec<_>>(), [1, 2]);
        assert_eq!(declarations(&files[1]).collect::<Vec<_>>(), [1]);
        assert_eq!(declarations(&files[2]).count(), 0);
    }
}
