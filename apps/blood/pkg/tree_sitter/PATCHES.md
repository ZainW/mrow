# Local changes

Blood 0.0.23's own `pkg/tree_sitter`, with what Mrow needs of it added. The copy was taken at 0.0.19; what 0.0.21 changed since (UTF-8 decoding from `std.bytes` in the scanner and the query strings, doc comments) merged with no conflict. 0.0.22 changed only `tree_sitter_tests.blood` (a consolidation into pure seeded tests); 0.0.23 refactored `query_tests.blood` and `tree_sitter_tests.blood` into seeded models and removed dead `did_get_column` state from `parser.blood` and `scanner.blood`. This copy keeps the local tests, which pin the patches below (keyword prefixes, GSS `dyn_prec`, the `past` fields) and pass 67 of 67; upstream's dead-state removal is in. Each change is listed here.

- `scanner_rust.blood`, `scanner_typescript.blood` and the kinds in `scanner.blood`: the external
  scanners of tree-sitter-rust and tree-sitter-typescript (TypeScript and TSX), beside JavaScript's.
- `table.blood`: only the error state is refused a lexer that accepts an empty token. Two states of
  the Rust grammar take one, for the text of a `//` with nothing after it.
- `recovery.blood`, and `parser.blood` and `gss.blood` with it: a syntax error is recovered from as
  `lib/src/parser.c` of tree-sitter 0.27.3 does it, by the cheapest of several versions of the
  stack, so a broken file gets the tree C gives it. A version's cost is the sum of what it skipped
  and left out, and stack nodes no version has are let go of (`gss_sweep`). Two of the tests
  said otherwise than C and now say what C does: a prefix of a keyword marks the leaf as a keyword,
  and a better link replaces the old one's dynamic precedence.
- `parser.blood`: steps that take no text are capped by the source's length instead of a constant,
  so nesting can be as deep as the file. An incremental parse that meets an error starts over.
- `sexp.blood`: an `UNEXPECTED` character is written as C writes it.
- `node.blood`: reading a tree node by node, as `lib/src/node.c` does.
- `query.blood`: `query_new` and `query_new_bytes`, which drew a random key, are gone, so the
  package needs no capability. `query_new_with_key` and `query_new_bytes_with_key` stay.
