# kit

`kit` is the part of Rune and rune-kit that Mrow uses, drawn on Blood's `ui` toolkit: controls, text
layout, themes, icons, lists, menus, tabs, panes, toasts and the diff view in `kit/diff`. `rg 'pub fn'
kit` lists its calls.

## A view

Blood declares nodes on a `ui.View<Msg>` in order, and a handler is a `Msg` value, not a closure.

1. A style goes in when the node is made: `let st = v.style(ui.Style { bg: .Some(c), radius: 8.0 })`,
   then `v.row("key", ui.Box { style: st }) { mut v => ... }`. A `ui.StyleId` lasts one frame; never
   keep it.
2. A Blood box defaults to `w: .Fill, h: .Hug`. Write `.Hug` or `.Fixed(pt)` where Rune's element
   took its content's size.
3. Nothing in `draw` knows its container's width. A wrapped paragraph, a head-cut path and a popover
   each need their width in points from layout.

Before the first frame of each window call `kit.register_fonts(mut sh, fonts_dir, icons_ttf)`. Call
`kit.focus_ring(mut scene, pal)` for a scene and again when the palette changes.

## Colours and theme

`kit.Pal` holds the palette (`kit.Pal.new(dark)`, `kit.pal_for(dark, id)`); `kit.rex.THEMES` holds
the REX themes (`kit.Pal.from_rex(t)`). Colours are `ui.Color` in linear light, as in Rune. Rune
lays translucent colours in sRGB, as CSS does; `kit.register_fonts` asks the window to blend that way
(`Window.blend_srgb`), so write a wash as Rune writes it. `kit.over(top, bottom)` gives the opaque
colour a wash comes to where Blood replaces a fill.

Type values come from `kit.sans`, `kit.mono` and `kit.serif`, with `.lines`, `.lh_pt`, `.slanted`,
`.tabular`, `.weighted`, `.sized` and `.tracking`. Letter spacing exists for `-0.2` only; any other
value draws unspaced. `kit.HEADER_HEIGHT`, `kit.GUTTER`, `kit.CARD_RADIUS`, `kit.READING_WIDTH` and
the radius constants hold the shared measurements.

## Room round a thing

The toolkit has padding inside a node and no margins, and treats negative padding or spacers as
nought.

- For a margin of nought or more, `kit.margin(v, key, insets) { .. }` is a hugging box with that
  padding.
- For a negative margin, `kit.overhang(v, key, size, insets) { .. }` makes a slot the content and its
  margins come to and lets the content stand over the negative edges. It needs the content's size in
  points: kit's buttons are 28 points high, so the vertical case has its number; measure words with
  `kit.width_of` or use a fixed width.
- For unequal shares of a width, `kit.shares(width, gap, parts)` rounds to half points and gives the
  last part what is left.

## Text

`kit.label` draws one hugging line; `kit.line` cuts with "…" at the end, `kit.line_head` and
`kit.line_middle` at the head or middle, and `kit.line_aligned` aligns. `kit.para` wraps at the width
in points you pass and returns its height; `kit.para_clamped` limits lines; `kit.para_with` takes a
`kit.Wrap` for hanging indents or breaking anywhere; `kit.rich` draws `kit.Span`s; `kit.rich_links`
makes linked spans pressable and Tab stops. `kit.lay`, `kit.paint_laid`, `kit.place_of`,
`kit.index_at`, `kit.word_at` and `kit.width_of` are the lower layer. The planner in
`pkg/ui/text/plan.blood` shapes fallback faces, colour emoji and right-to-left lines; `kit.place_of`,
`kit.index_at`, `kit.next_boundary` and `kit.prev_boundary` follow it.

## Accessibility

A node's name and role are set after the node, inside a row's block before its first child. `v.name`
sets the name, `v.role(.Tab)` the role, `v.describe(flags, words)` the state and description,
`v.position(pos, of)` its place in a set, and `v.decorative()` hides it. `kit.say(v, name, flags,
more)` sets name, role and description together: `more` is a kind from `kit.kind_of` (tab, tab list,
tab panel, option, list box, list item, tree, tree item, menu, menu item, radio, checkbox, image,
link, heading, status, message, alert, note, tooltip, region, separator, divider, text box, group),
optionally followed by a comma and extra words. `kit.press` makes the node a button with a press
message and keyboard focus; `kit.press_within` keeps the focus ring inside a clipped row.
`sh.a11y_announce(text, polite)` announces a live region. `scene.a11y.speak(id)` is what a screen
reader says on reaching a node.

Kit's controls describe themselves. Name a list box or tree you draw with `kit.say`. On Linux, Mrow
publishes the committed tree through `app/atspi` when accessibility is enabled; another Linux
application needs its own adapter. `mrow --tree` writes the element tree with its accessibility
capture.

## Pointer shape

`ui.Style { cursor: .Some(shape) }` gives the pointer that shape over the node and everything inside
it that names none of its own. The shape is found from the control under the pointer: a node that is
pressed (`v.on_click`, a kit control) or hears input (`v.on_input`), and the nodes around it. A bare
`v.rect` with a cursor and nothing pressable shows nothing. Kit sets `.Text` for text inputs and the
editor, `.ResizeEW` for a divider, `.Pointer` for links, and the arrow for buttons, rows, tabs and
menus. Mark selectable text with `.Text` on the pane that takes the drag.

## Copying

`cmds.copy_text(text)` in `on` puts text on the clipboard when the turn ends.
`cmds.copy_text_then(text, copied, failed)` also sends a message once the compositor takes or refuses
it; `scene.copied()` is what a headless test reads. A kit editor's caret can blink: it tells the view
which caret it is (`View.caret_at`) and leaves it out while `View.caret_hidden()`. The shell keeps
the time with `Scene.caret_mark()` and `Scene.set_caret_hidden` (`app/blink.blood`). Copy and Cut
report what they took in `did.copy`; paste arrives by itself.

On Linux the primary selection is separate. `kit.Edited.primary` is the words an editor's user
selected and `kit.Picked.primary` the same for selectable text. `kit.Edited.paste` is true when the
middle button was pressed in an editor. The shell reads and offers the primary selection
(`app/platform.blood`, `app/run.blood`). A `kit.text_input` uses `scene.primary_selection()` and
`scene.take_primary_paste()`.

## Lists and edge scroll

`kit.rows` draws a virtual list; `kit.rows_input` adds a closure that hears the pointer over it.
`kit.EdgeScroll` keeps a dragged selection scrolling while the pointer is at or past the list's top
or bottom edge, faster further past, and stops when the pointer returns or the button comes up.

## Gaps

- A paragraph needs its width in points; a wrong width wraps short of its card or runs under its
  edge.
- Letter spacing is `-0.2` or none.
- A negative margin needs the content's size: `kit.overhang` takes width and height, and rows of
  hugging buttons need their width measured first.
- One black shadow per node; Rune stacks coloured shadows.
- Five pointer shapes: arrow, hand, I-beam and the two resize arrows. There is no magnifying glass,
  grab, grabbing or not-allowed shape.
- A compositor without `wp_cursor_shape_v1` receives no pointer shape; edge scrolling is vertical
  only.
- The text planner differs from Rune slightly in right-to-left placement, colour emoji scaling and
  Thai line breaks; `kit/tools/text_parity.py` compares them.

## Traps

- Run tests through `tools/test.sh` (`tools/test.sh kit`). Plain `blood test` can fail to link dev
  test programs with GNU ld or to find the vendored GPU library; `tools/test.sh` uses `tools/cc`.
  Tests that open a window need `ui.WindowHost`; use `ui.FakeShell` for headless tests.
- `str` never copies, so a struct with a `str` field cannot derive `Copy`. Keep numbers in `Copy`
  structs (`kit.Icon` holds a code point) and make the text when needed.
- `text[a..b]` traps if `a` or `b` falls inside a letter. Step with `kit.next_boundary` and
  `kit.prev_boundary`, or use `text.floor_char_boundary(i)`.
- `v.paint_rect` and `v.paint_text` must come before the first child of the group they paint on. Text
  always paints over rects in the same group, whatever order the calls are in.
