# Local SVG changes

A copy of `pkg/svg` from Blood `v0.0.30`, changed to draw what the Rust app's Rune draws. It was
taken at `v0.0.19` and brought to `v0.0.21`, `v0.0.22`, `v0.0.23`, `v0.0.24`, `v0.0.25`, `v0.0.26`, `v0.0.27`, `v0.0.28`, `v0.0.29` and `v0.0.30` by a
three-way merge of each file; `svg.blood` is the one written here, with upstream's changes to its own put into it by hand:
the budget for attributes, tags and path work (`work_budget_tests.blood`), `href` ahead of
`xlink:href` (`find_href_attr`), `viewBox` and viewport handling, and XML that is read as it is
checked and can fail.

`v0.0.23` brought fixes for nested `<svg>`/`<symbol>` viewports, `userSpaceOnUse` gradient
percentages and omitted `x2`, tight curve bounds and zero-area `objectBoundingBox` gradients,
interior curve stroke joins, CSS comments and `!important` in inline `style`, and `currentColor`
stops. Taken: `path.blood`, `raster.blood` (clipped fills, with the local work-cost accounting),
`transform.blood`, upstream's stroke point kinds and joins, the new gradient geometry in
`gradient.blood`, and the nested-viewport clip helpers and `overflow`/`opacity`/`stop-color`
inheritance rules in `svg.blood`. The local layer clipping still clips nested viewports (so
clip-paths, masks, filters, images and markers are clipped too); the local radial gradients, CSS
stylesheets, `parse.blood` declaration split, gradient LUT cache and all the other local features
stay. Inline style comments are blanked in `with_decoded` before the local CSS declaration parser
reads them, so `parse.blood` keeps the local parser instead of upstream's `parse_style_into`.
The default `overflow` of a `<symbol>` stays visible, as the Rust app draws it (only explicit
`overflow`/`inherit` clips a symbol); nested `<svg>` still defaults to clip. This keeps the
Rust-reference drawings (`data/images_svg_tests.blood`) matching while taking upstream's nested
viewport transforms and explicit overflow handling.

- `package.blood`: `color`, `image` and `xml` come from the toolchain; tests take `verify`.
- `parse.blood`: `parse_f64_at` follows upstream 0.0.28's exact `std.num.parse_f64_bytes` path, and
  upstream's `parse_opacity_span` is present alongside the local `parse_opacity` used by
  `props.blood`; `svg.blood` keeps the local parser and adds upstream's zero-size root viewBox,
  exhaustive `PaintRef` handling, scoped event-attribute decoding (`AttrDecodeScope`) with
  saved-span restoration, and `PropKey`/`has_ascii_needle_lower` helpers. CSS property matching is
  case-insensitive while XML presentation attributes stay exact.
- 0.0.30 changed nothing in `pkg/svg`. 0.0.29 adopts upstream's deterministic sorted, deduplicated span index (`build_span_index`/`find_span_index` over `std.bytes.cmp`), replacing the local hash index. 0.0.28 changed nothing in `pkg/svg`; the 0.0.27 tests and source remain: upstream reorganized the SVG tests into `gradient_tests`,
  `limits_tests`, `parse_tests`, `path_tests`, `stroke_tests` and `transform_tests`. The local
  architecture keeps CSS stylesheets, radial gradients, dashes, and a visible default `<symbol>`
  overflow, so tests were adapted where upstream assumes those absent: inline-declaration parsing
  uses local `parse_declarations`/`blank_comments`, the CSS selector test expects the stylesheet
  colour, miter/dash tests exercise local `Props`/dash support, symbol overflow expectations follow
  the local default, and empty-gradient/unresolved-fallback behavior was adopted in `resolve_paint`
  (an existing gradient with no stops paints nothing; only a missing paint server falls back). The
  new `local` helpers `px_at`/`render_svg_test` live in `css_tests.blood` for the local CSS/draw
  tests. `pkg/svg` passes 194 of 194.
- `raster.blood`: the local `put_px_buf` and `raster_fill_gradient_lut` wrapper are kept beside
  upstream's clipped gradient entry point.
- `svg.blood`, `props.blood`, `marker.blood`: 0.0.25's deferred percentage `stroke-width` is kept
  as a fraction in `RenderState.stroke_width_pct` and resolved at the stroke viewport (including
  marker scaling); definition indexing is gated by `DefIndexMode` and skips self-closed non-stop
  elements as upstream does.
- `css.blood`, `props.blood`: `<style>` stylesheets, with the selectors and the limits Rune has. An
  element's properties are resolved to one value each before any is applied, where Blood's applied
  each as it was read. Attributes are decoded (`&quot;`) before they're read, and lengths take `em`,
  `rem` and `ex`.
- `color.blood`: `hsl()`, `hsla()`, `color(srgb …)` and `color(display-p3 …)`.
- `gradient.blood`, `raster.blood`: two lint findings of `v0.0.19` fixed, nothing else changed by them.
- `svg.blood`, `props.blood`: `<use>` gives a `<symbol>` or `<svg>` its size and fits its `viewBox`,
  nested `<svg>`s are cut off at their edges, `<switch>` draws one child, and an element that isn't
  known draws nothing. A paint may say what to fall back to. `paint-order`, `shape-rendering` and
  `vector-effect: non-scaling-stroke`.
- `dash.blood`: `stroke-dasharray` and `stroke-dashoffset`.
- `layer.blood`: what a layer does when it closes, and the work a drawing may spend.
- `clip.blood`, `mask.blood`: `clip-path` and `mask`, of each other too.
- `shade.blood`, `gradient.blood`: `<radialGradient>`, with a focus and its radius.
- `marker.blood`: `marker-start`, `-mid`, `-end` and `marker`.
- `picture.blood`: `<image>` from a `data:` URL alone (PNG, JPEG, GIF, WebP or an SVG). Nothing is ever
  fetched or read from a file. `package.blood` takes `image` for it.
- `pattern.blood`: `<pattern>`, as a tile drawn once.
- `filter.blood`: `feGaussianBlur`, `feDropShadow`, `feOffset`, `feFlood`, `feColorMatrix`, `feBlend`,
  `feComposite`, `feMerge`, `feImage` (from a `data:` URL or an element of the drawing), and the functions `blur()`, `drop-shadow()`, `opacity()`, `grayscale()`.
  Other primitives are passed over, as in Rune.
- `blend.blood`: `mix-blend-mode`, without the four that work on hue and lightness, as in Rune.

## Limits

A picture may come from a stranger's comment, so all of it has an end, and what's been drawn when
one is reached stays:

- Work: about two seconds of a desktop's time (`MAX_WORK`), counted a pixel or a path command at a
  time. `spend` before anything whose cost a file can choose.
- Depth: 16 references inside each other, 24 drawings, 16 layers. A reference to something being
  drawn draws nothing. The deepest takes under 200 KB of stack.
- Memory: 512 MiB of layers, tiles, masks and filter planes, 16 million pixels a picture and in all.
- 256 steps to a filter, 512 pixels to a blur's box, 65,536 dashes to a stroke, 32 SVGs in an SVG two
  deep, 256 KiB each.
- Stylesheets: 64 KiB, 1,024 rules, 2,048 declarations.

`any_tests.blood` draws random documents and sees that all of it is given back; a new kind of
reference or layer belongs in its lists. How it looks is compared with the Rust app's drawings in
`data/images_svg_tests.blood`.
