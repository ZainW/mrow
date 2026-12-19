use std::cell::RefCell;
use std::rc::{Rc, Weak};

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

pub type ByFile = Vec<Vec<usize>>;

thread_local! {
    static INDEX: RefCell<Option<(Weak<Vec<FileDiff>>, Rc<ByFile>)>> = const { RefCell::new(None) };
}

/// Read each diff once; the list, the filter, and the disclosure all use the same indices.
pub fn by_file(files: &Rc<Vec<FileDiff>>) -> Rc<ByFile> {
    INDEX.with(|slot| {
        let mut cached = slot.borrow_mut();
        let key = Rc::downgrade(files);
        if let Some((was, index)) = &*cached
            && was.ptr_eq(&key)
        {
            return index.clone();
        }
        let index: Rc<ByFile> = Rc::new(files.iter().map(|file| declarations(file).collect()).collect());
        *cached = Some((key, index.clone()));
        index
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
        let index = by_file(&Rc::new(files));
        assert_eq!(index[0], [1, 2]);
        assert_eq!(index[1], [1]);
        assert!(index[2].is_empty());
    }
}
