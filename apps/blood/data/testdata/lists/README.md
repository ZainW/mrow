# What the Rust app answers

Each file is a JSON array with one case to a line: made-up inputs, and what `apps/desktop` 0.7.1
answered for them. The test that reads a file is in the `_tests.blood` of the module it's named
after, and its struct or its reads say what each part of a case is.

The cases come from a seeded generator, a test appended to each of `insights.rs`, `file_tree.rs`,
`drafts.rs`, `mine.rs`, `stack.rs` and `since.rs` in a scratch copy of `apps/desktop`. Every name,
path and branch in them is invented there.

The sentence on auto-merge in `mine.json` is newer: it was put in from `Forge::merges_by_itself` when
that came to say what a later push does.
