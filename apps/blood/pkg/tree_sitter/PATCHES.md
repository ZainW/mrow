# Local changes

Blood 0.0.30's own `pkg/tree_sitter`, with what Mrow needs of it added. The copy was taken at 0.0.19; what 0.0.21 changed since (UTF-8 decoding from `std.bytes` in the scanner and the query strings, doc comments) merged with no conflict. 0.0.22 changed only `tree_sitter_tests.blood` (a consolidation into pure seeded tests); 0.0.23 refactored `query_tests.blood` and `tree_sitter_tests.blood` into seeded models and removed dead `did_get_column` state from `parser.blood` and `scanner.blood`. 0.0.26 refactored the upstream tests into seeded models; 0.0.27 added ABI 13 support, table/header validation, the shared `lookup_child_alias` helper, GSS `aux_work` and per-round budgets, and empty-matching start-token handling; 0.0.28 changed nothing in `pkg/tree_sitter`. 0.0.29 adopts upstream's split `query_cursor` modules, predicates, folded query byte/root variants and zero-width error/reuse guards, while keeping the local recovery engine. Its `recovery.blood` also treats a zero-width `SYM_ERROR` at EOF as the end of input so an empty error fallback stops at once instead of looping at the same position. 0.0.30 changed nothing in `pkg/tree_sitter`. This copy keeps the local tests, which pin the patches below (keyword prefixes, GSS `dyn_prec`, the `past` fields), and passes 78 of 78. Each change is listed here.

- `scanner_rust.blood`, `scanner_typescript.blood` and the kinds in `scanner.blood`: the external
  scanners of tree-sitter-rust and tree-sitter-typescript (TypeScript and TSX), beside JavaScript's.
- `table.blood`: 0.0.28's parser (from 0.0.27) handles empty-matching tokens in the error state, so the local
  refusal of an error-state lexer that accepts an empty non-EOF token was dropped; the remaining
  table validation matches upstream. Two states of the Rust grammar take an empty token for the
  text of a `//` with nothing after it.
- `recovery.blood`, and `parser.blood` and `gss.blood` with it: a syntax error is recovered from as
  `lib/src/parser.c` of tree-sitter 0.27.3 does it, by the cheapest of several versions of the
  stack, so a broken file gets the tree C gives it. A version's cost is the sum of what it skipped
  and left out, and stack nodes no version has are let go of (`gss_sweep`). Two of the tests
  said otherwise than C and now say what C does: a prefix of a keyword marks the leaf as a keyword,
  and a better link replaces the old one's dynamic precedence. `weigh` walks children first so a
  COW edit's parent-before-child nodes still get their weights before the parent is weighed.
- `parser.blood`: steps that take no text are capped by the source's length instead of a constant,
  so nesting can be as deep as the file. An incremental parse that meets an error starts over. The
  local recovery engine starts weighing before `recover` so EOF recovery cannot index an unweighed
  table, and stopped/finished versions still update the furthest position without charging an extra
  zero-width step (matching 0.0.28's round budget tests).
- `sexp.blood`: an `UNEXPECTED` character is written as C writes it.
- `node.blood`: reading a tree node by node, as `lib/src/node.c` does.
- `query.blood`: upstream 0.0.26 restored `query_new` and `query_new_bytes`, drawing a random key;
  the package takes `caps: [.Random]` and callers grant it, while the `*_with_key` functions stay
  pure. The local recovery patches keep their `StackHead.past`/`past_len` fields (defaulted so
  upstream test literals omit them), and `parser.blood` uses upstream's saturating subtraction.
