# Static Mermaid diagrams

`diagrams.parse(source)` returns a reusable `Diagram`. Pass it to
`diagrams.layout(parsed, style, measure)` for each destination. `diagrams.supported(source, limit)`
only parses: a dense graph can still fail to route. Keep the original fence for that fallback. The
API needs no services, renderer or FFI. `diagrams.diagram(source, style, measure)` parses and lays
out in one call, using `style.max_items` when parsing. A reused `Diagram` keeps its original parse
budget.

The measurer takes a `Run` and returns its width and height in points. It gets the font, UTF-8 byte
ranges for code and an optional wrapping width. The test measurer `fixed` advances six points per
Unicode scalar at 13 pt, scales that advance with the font and uses the specified line height or 1.4
times the size.

`Scene.paths` contains full-size polygons and strokes in paint order, including individual dashes and
arrowheads. `Part.first` and `count` index those paths. Label positions are the top left of their
measured boxes. Highlight paths and hit rectangles use the same coordinates. Scale the drawing, its
stroke widths and its labels together by `Scene.scale`. Centre the title above it at its own size
with a 12-point gap. `Scene.size()` includes the title. Colours are resolved from the supplied
palette and source styles in linear sRGB. Lay out again to change the theme.

## Reference

The handwritten Blood source follows Rune's native `rune-mermaid` at
`ebedb253f7053833a1dc6d0c00513977654bf944` (MIT). `palette.blood` holds the neutral light and dark
colour values sampled from that revision. Rune limits items to 400 by default (caller range 1 to
1,500), nesting to 8 and dummy vertices to 3,000.

## Reproduce the comparisons

From `apps/blood`, with the pinned Rune checkout and Rust 1.99.1 installed:

```sh
tools=pkg/diagrams/tools
python3 "$tools/build_oracle.py" ~/.cargo/git/checkouts/rune-*/ebedb25
python3 "$tools/fixtures.py"
tools/test.sh pkg/diagrams
```

The offline Rust oracle calls native `try_scene` with the same test measurer and sampled paths. JSON
rows pair a source with its expected scene or error. Even rows use the light palette and odd rows
use dark, starting at zero. The first eight store zlib-compressed, base64-encoded records. The ninth
stores the SHA-256 of the large record. Both sides round numeric fields to hundredths before
comparison. `fixtures.py` checks the saved expectations and leaves readable records in
`~/.cache/mrow-blood-parity/scratch/diagrams/`, which `build_oracle.py` creates.

## Upstream test coverage

The Blood tests exercise the parser models, routing, geometry, colour, measurement and errors
directly. The fixtures compare the complete sampled output, including drawing order, label keys and
hover paths. The following omissions from the pinned Rust tests are deliberate:

| Rust tests | Reason |
| --- | --- |
| `fence_tests`, `canvas/fences_tests`, `layout/steady_tests` | Holding and updating a drawing while text streams in. |
| `canvas/scenes_tests`, `web_state_tests`, `wire/tests` | Rune caches, browser state and wire encoding. |
| `canvas/curves_tests`, `canvas/svg_tests` | Analytic GPU fills and SVG export. |
| `canvas/scene/edge_tests`, `canvas/scene/edge/turn_tests` | Reprojecting edges during a turn or resize. |
| `canvas/parts_tests` after the two piece-key tests | Mounting, scrolling, zooming and animating Rune elements. |
| `canvas/hover_tests`: `hovering_an_edge_lights_it_instantly_and_leaving_drops_it`, `a_still_pointer_keeps_what_it_hovers_or_lets_go_as_a_streaming_diagram_moves` | Runtime pointer events. Static hit regions and highlight paths are tested. |
| `error_tests`: `all_try_entry_points_match_option_companions_and_cache_errors` | Rune rendering entry points and cache behaviour. |
| `tests`: panic injection in `a_parser_panic_costs_a_diagram_not_the_app` | Rust `catch_unwind`. The malformed class and the next valid parse are tested in Blood. |

For mixed tests, the route crossing checks use open strokes directly. Flowchart and quadrant tests
omit SVG/XML and GPU checks. The chart, scale and style tests omit wire round trips, style hashes and
cache keys. Code spans retain their byte ranges and monospace size; the scene stores one pill colour
and labels distinguish whole from inline code. Rune's per-span background and Rust's `Error` trait
have no direct equivalent. The width test checks full-size pieces, scaling and title height without
mounting a Rune card.
