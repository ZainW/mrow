# Patches to the vendored toolkit

`pkg/ui` is Blood's `ui` as vendored, plus the changes below. Each is here because Mrow can't be
drawn or run without it. An update of the vendored copy has to carry these diffs over.

Two sets: the app shell's hooks (window placement, capture, quit), and the kit's (fonts, text in
other scripts, the pointer, and Wayland's scale, cursor and input method). The kit's are mostly in
the Linux host (`linux/`); where one is in Blood its heading names the file. None changes an ABI
struct or the 62 host calls, and the Windows host is as vendored. The Mac's has its own part, "The
Mac's host", and sections written before it that say the Mac's is untouched mean by that patch.
"The tests", at the end, says what the suite's verdict is.

The base is Blood v0.0.30. The copy was taken at `987f515b`, five commits after v0.0.19, and
brought to v0.0.21, v0.0.22, v0.0.23, v0.0.24, v0.0.25, v0.0.26, v0.0.27, v0.0.28, v0.0.29 and v0.0.30 by a three-way merge of each file. What
was never vendored stays out (Android, the web, the terminal, the examples, `desktop`, and
0.0.21's `linux/a11y_linux.c`). A patch that 0.0.21, 0.0.22, 0.0.23, 0.0.24, 0.0.25, 0.0.26, 0.0.27, 0.0.28, 0.0.29 or 0.0.30 does for
itself is gone from here and from this file: the pointer leaving a window, modifiers on presses
and the wheel, cursor shapes, Compose and dead keys, a hidden Wayland window's swapchain, the
frame's ceiling on triangles and strokes, the Linux glyph shape cache and scratch growth,
single-bin glyphs above 128 px, rotated Wayland displays and X11 cursor shapes, clipboard read
decoupling and deferred clipboard reads, scaled text runs, centered single-line field chrome,
retained field glyph stops, wheel/pan passing, image slots up to 1,024, `RUN_OVERLAY`/`size_pt`,
Scroll/List border inset, native alert sheets, the Mac font/overflow fixes, smooth discrete wheel
scrolling with the notched/precise latch, page-granularity wheel scaling, iOS scroll momentum and
resize touch, Unicode punctuation/Prepend word boundaries, the Windows 100/3 pt wheel lines,
Wayland fractional scale and v6 preferred scale, colour emoji BGRA8 fallback, field undo grouping
by edit kind and pause, and cursor marks from `View.cursor`/`Scene.cursor`.
"What 0.0.30 brought", "What 0.0.29 brought", "What 0.0.28 brought", "What 0.0.27 brought", "What 0.0.26 brought", "What 0.0.24 and 0.0.25 brought", "What 0.0.23 brought", "What 0.0.21 brought that was changed or left out" and "What 0.0.22
brought" near the end are the rest of those merges.

- `view.blood`: `on_input` passes an event down the handlers of the same node in
  declaration order. A menu opener can pass pointer motion to a tip. The first
  `Send` or `Take` ends delivery; a node still has one input mark.
- `view.blood`, `a11y.blood`: `View.describe_waiting` marks an unavailable control in a `Mark`
  field of its own, so it does not share bit 128 with `ui.REQUIRED` and a required field is not
  read as disabled.
- `linux/wgpu_linux.c`: `blood_ui_gpu_diagnostics` lends the host a nonblocking pipe for
  adapter, device and surface reports, including callbacks on driver threads. Without
  a listener the host still prints to stderr. `app/diagnostics.blood` handles repeats,
  timestamps, stderr and the 64 KiB `rune.log` in `data.paths.cache_dir()`. Captures
  drain reports on exit. Benchmarks and commands that print and exit skip the hook.
- `slab/transform.blood`, `routing/projection.blood`, `gpu/`, `window/surface.blood`,
  `canvas.blood`: `View.transform` maps a group's presented bounds and clips about
  a fractional anchor. Picking uses those bounds. Text keeps its layout box; indexed
  text clips carry zoom in lane 2. `linux/text_linux.c` draws scaled runs through the
  upstream 0.0.23 natural-run scale path (`ui_run_scale`, `ui_natural_run_xy`) plus
  the local per-glyph zoom and atlas-size rules; the old local resting-quad cache
  (`RestRun`/`emit_scaled`) is gone now that upstream scales runs itself. Refreshing
  the clip keeps each glyph's colour atlas flag. `transform_tests.blood` reads back
  the resulting headless pixels, including colour on a second scale.
- `linux/wayland_linux.c`, `linux/shell_linux.{c,h}`, `window/core.blood`,
  `step.blood`, `view.blood`: keep the evdev code in `EV_KEY`/`EV_KEY_UP.b`
  or `EV_TEXT.a`. `InputEvent.physical` survives layout translation and repeat.
- `linux/wayland_linux.c`, `ui_host_abi.h`, `window/core.blood`, `view.blood`: mouse Back and
  Forward travel in bits 16..18 of `mods` through the same non-primary pointer route as Middle.
- `step.blood`, `view.blood`, `routing/ephemera.blood`: route file hover,
  leave and drop events to `on_input` without a pointer grab. Scripted
  offers pass paths only; Mrow has no file drop action.
- `step.blood`, `view.blood`, `routing/ephemera.blood`, `slab/field.blood`:
  IME preedits can carry UTF-8 clauses independently of the cursor. Each
  clause gets its own underline, two points thick on the conversion target.
- `step.blood`: a file offer leaves the previous target before crossing
  onto another or moving outside the drop area.
- `motion/{book,presence}.blood`, `view.blood`, `step.blood`: nested
  layers ride a departing parent once. An exit inside a moving row follows
  its parent's position and clip. `View.slot_height` samples the spring for
  its space alongside presence. A group can land instantly on a key press,
  with or without what was already leaving in it.
- `motion/presence.blood`, `slab/memo.blood`: `View.cut_exit` lets an
  explicit dismissal skip a layer's timed exit. Headless scenes can set
  `presence_step` to sample spring poses at the end of a replay frame.
- `motion/presence.blood`, `slab/`, `step.blood`, `window/reserve.blood`:
  `View.presence` samples a group's entrance or exit at paint time, carrying
  velocity through a reversal. The departing rows keep their paint payloads
  outside the live declaration, so they leave layout and input immediately.
- `motion/presence.blood`: `Presence.fades_over` keeps the fade to a part of the
  movement, eased as Rune's opacity window is. A layer that turns back fades
  evenly from the opacity it had.
- `linux/shell_linux.{c,h}`, `linux/wayland_linux.c`: keep the left press serial for
  `xdg_toplevel_move`. Blood requests the move on a press in the header's empty space.
- `window/core.blood`: expose `HostEvent.meta` so replay and the live window decode
  button, keyboard and repeat metadata the same way.
- `a11y.blood`, `step.blood`, `routing/routes.blood` and `routing/projection.blood`: `ui.NO_TAB`, a
  flag for a control the arrows or the pointer reach and Tab passes over (a row of the file list, a
  hunk's Ask); `Scene.next_stop` and `Scene.stops_in`, the stops Tab would take, those past a
  scroller's edge too. A page that builds only the rows in view carries Tab on past the last of
  them with these (`app/detail/walk.blood`). A node that hears presses and drags counts as a stop
  only when it's a control, so what merely listens isn't one.
- `a11y.blood`, `view.blood`: `View.describe_waiting`, `aria-disabled`. The control is said as a
  disabled one is and keeps its place under Tab, so a waiting Approve is one button that says why
  it waits.
- `app/runner.blood`, `linux/shell_linux.{c,h}`, `linux/wayland_linux.c`: `Runner.idle_ms`, and
  `blood_ui_sleep_begin` and `blood_ui_sleep_end`, the host's Wayland wait in two halves with the
  wait itself left to the caller. `app/nest.blood` waits there with Blood's own `Poll`, so that the
  task pool knows the window's thread sleeps (`README.md` of `apps/blood`, "At rest"). Between the two the display
  is held for reading, so every begin that isn't zero needs its end. It waits on every window at once,
  so `idle_ms` leaves out the 16 ms that `compute_wait_ms` allows the host with more than one window.
  Waits the host must time itself (a held key, an animation) stay in `blood_linux_poll`.
- `routing/routes.blood`, `step.blood`: `Scene.pick_turn_below`. When several turns of the wheel come
  before a picture, the row under the pointer may have been scrolled away by the first of them. A
  press there still does nothing; a turn now goes on to the list, where it was dropped.
- `routing/projection.blood`: admit clickable images as focus destinations when closing
  a viewer. `view.blood`, `slab/slab.blood` and `slab/motion.blood` let shared thumbnails
  travel outside their list's clip until they land.
- `slab/memo.blood`: relocate the accessible name and field label on capture and replay.
  A name has no value bytes; subtracting the preceding page's byte count from its unused
  zero offset trapped when opening a diagram over a page of text.
- `linux/wayland_linux.c`, `shell_linux.h`, `ui_host_abi.h`, `window/core.blood`, `step.blood`
  and `view.blood`: deliver touchpad pinch to the viewer. The Wayland host binds the optional
  pointer gestures protocol (the two `third_party/pointer-gestures-*` files from wayland-scanner)
  and passes consecutive scale samples. Blood computes the ratio and routes `InputKind.Pinch`
  at the pointer. No change to the host event layout.
- `linux/wayland_linux.c`: a pointer that enters a window is a move to where it entered. The host
  kept the place for presses only, so in a window that opened under a resting mouse the wheel did
  nothing, and nothing was hovered, until the mouse moved.

## The app shell

- `ui_host_abi.h`, `linux/shell_linux.c`, `shell_linux.h`, `linux/wayland_linux.c`, `host/abi.blood`,
  `window/core.blood`, `app/spec.blood` and `app/runner.blood`: how a window stands on its screen, for a
  window that reopens as it was left. The Wayland host reads maximized, full screen and the tiled edges
  from each configure and posts `EV_STANDS` ahead of the size that comes with them; the app hears it as
  `WindowInfo.stands`, which is none on a host that doesn't say. The runner takes a batch's last one before
  it routes the batch, whose resizes all carry the last size. `WindowKind.Standard` opens `maximized`
  or `full_screen`, and a compositor that leaves the size to the window as it stops filling the screen
  gives it back the one it had before. Blood 0.0.21 makes a new toplevel for a window shown again after
  being hidden; here it is made at that size and asks to fill the screen as the hidden one did, a
  full screen asked for while it was hidden included (`open_as`). `window_host_tests.blood` and `app/runner_internal_tests.blood`
  check the constants and the event.
  AppKit says where a window is too: the Mac's host posts `EV_PLACE` as one moves, ahead of the
  `EV_STANDS` that comes with it. The runner keeps it for `WindowInfo.place` and draws nothing,
  and keeps the last one of the window's own while it fills the screen.

- `app/runner.blood`: `Runner.next` lends the draw callback mutable state so Mrow can
  swap a review window’s selection and panels into the shared app around a read-only draw.
  `app/runner_tests.blood` uses that signature for its named callback.
- `app/package.blood`: allow the runner tests to provide the existing `ui.WindowHost`
  service when `ui.app` is a workspace dependency. No additional foreign symbols.
- `app/guide_tests.blood`: the example entry is no longer a root when imported;
  take `ui.WindowHost` from the caller so `blood lint app` can check the dependency.
- `linux/shell_linux.c`, `shell_linux.h` and `wayland_linux.c`:
  four functions the app calls from Blood (`mrow.Native`). `blood_ui_set_app_id` names the
  windows before they're mapped, `blood_ui_app_takes_quit` hands Ctrl+Q to the app (the host turns
  it into a window close), `blood_ui_set_capture_scale` sets a headless window's pixels per point,
  and `blood_ui_activate` passes an external token or requests one on the input seat for an
  in-app switch (`third_party/xdg-activation-v1*`, generated by wayland-scanner).
- `app/runner.blood`, `linux/shell_linux.c`: an explicitly hidden standard window keeps its
  wake handle but skips drawing, animation ticks and scene deadlines. `blood_ui_disconnected`
  distinguishes a lost display from closing a window. `blood_ui_window_diagnostic` sends
  display and window errors through the same pipe as GPU errors.
- `linux_shell_tests.blood`: the two tests that compile `key_down_sym_repeat` on its own declare
  the quit switch above.
- Tests of files that aren't vendored are gone: `android_vk_tests.blood`, and the lines about
  `examples/smoke.blood` and `tools/ui-preview/build.sh` in the Windows, macOS and rounded clip tests.

## Tab stops

`routing/routes.blood`: a node with an input handler and nothing else (no press, no drag, no
`v.name`) isn't a Tab stop. Vendored, every `v.on_input` made one, so Tab stopped at whatever has a
tip, a hover card or a wheel handler and a reader heard nothing there. A click or its ID can still
focus it. A control that takes only input events needs a name, as any control does.
`step.blood`'s `tab_focus`: a control marked `v.decorative()` (a scrim that a press closes) isn't one
either, since nothing says its name.
`app/sidebar_tests.blood` walks Tab round a whole window and finds a name at every stop.

## Editing text, as Rune does it

- `field/field.blood`, `field/input.blood`: upstream 0.0.29's undo grouping is adopted: a run is
  the same kind of edit within 750 ms (`FieldEdit.Typing`/`Backspace`/`Delete`), while a paste, a
  word or line deletion, a word from an input method and any move start their own step. The local
  `FieldChange.run` stays as the input-side marker for a word/line delete and maps to `.Separate`.
- `slab/field.blood`, `routing/ephemera.blood`, `step.blood`: the pointer selects in a one-line field,
  which it didn't at all. A press sets the caret, a drag selects, two presses take the word and three
  the line, a drag after them goes on by as much at a time, and Shift with a press selects from the
  caret (`FieldDrag`, `field_hit_at`, `field_unit`, `drag_field`).
- `text/edit_core.blood`, `view.blood` (`View.word_cuts`), `window/core.blood`
  (`sync_field_words_in`), `linux/text_linux.c` (`blood_linux_words`), `linux/shell_linux.c`: words in
  Chinese, Japanese, Thai, Lao, Khmer and Burmese end where the system's ICU says, for steps by word
  and for two presses. ICU is opened with `dlopen` the first time such a run is met, so it isn't a
  dependency; without it a run is one word. The editing core stays pure: it's handed the ends
  (`edit_cuts`, `edit_step_cut`, `edit_run_cut`). The host answers through `blood_ui_measure_text`,
  with a face that isn't one (`UI_FACE_WORDS`), so the ABI is as it was. 0.0.28's `edit_unit`
  (`std.text.is_alphanumeric` and UAX #29 `Prepend` clusters) is adopted; the local Chromium-style
  punctuation stops and dictionary cuts stay, while the local one-symbol double-click special case
  was dropped for upstream's whole-run symbol selection.
- `linux/shell_linux.c`: Shift+Insert arrives as Ctrl+V and Ctrl+Insert as Ctrl+C.
- `view.blood`: `View.describe_closed` describes the control that has just been closed.

## The focus ring

`view.blood`, `slab/slab.blood`, `routing/projection.blood` and `gpu/encode.blood`: the window's ring
(`Scene.focus_ring`) goes round whatever Tab stops at, where vendored it was drawn for a control that
asked. `ui.FocusRing` on `ui.Style`, or `View.focus_ring`, says where: `.Around` the node, `.At { out,
radius }` for a control that fills its row of a clipped card, and `.Never` for a list whose chosen row
shows the keyboard, or a divider that is a line. A field, and a node that only listens
(`routes.blood`'s `only_listens`), have none. `app/stops_tests.blood` tabs through every scene and
fails at a stop with no ring or no name.

## Fonts

### A variable font's weight (`linux/face_style_linux.h`, `text_linux.c`, `wgpu_linux.c`, `shell_linux.c`)

`Window.font(slot, path, weight)` took `weight` only to choose among a family's files through
fontconfig. For a font *file* it was dropped, and a variable font drew at its default weight:
Inter and Geist Mono are one file each, so Mrow's 400, 500, 600 and 700 all drew as 400.

Now a slot registered from a file remembers its weight and sets the file's `wght` axis:

| `weight` | `wght` |
|---|---|
| 0, 1, 2, 3 | 400, 500, 600, 700 |
| 10 to 99 | ten times it (45 is 450) |
| anything else | the file's default |

A static file ignores it. A family name (no `/` in the spec) goes through fontconfig as before.
`blood_linux_font` used to clamp `weight` to 3; it now passes up to 255 through.

### Optical size

A registered file with an `opsz` axis has it set to the point size it is drawn at, as CSS's
`font-optical-sizing: auto` and Rune's `OpticalSize::Auto` do. Inter's letters at 12 pt and at
27 pt are different drawings; without this every size used the 14 pt one.

### A slant for fonts with no italic (`#oblique`)

A spec ending in `#oblique` (`".../InterVariable.ttf#oblique"`) draws the file leaned 12 degrees,
FreeType's own synthetic oblique and the angle Rune uses. Advances don't change. A slanted run's
clip is widened by 0.22 of its size so the last letter's lean isn't cut. Real italics (Charis SIL)
are their own files in their own slots and need none of this.

### OpenType features (`Window.font_features` on Linux)

`blood_ui_font_features` was a stub that returned 0 on Linux. It now takes HarfBuzz's feature
syntax, comma separated (`"tnum"`, `"-liga"`, `"ss01=1"`), up to 8 features and 95 bytes a slot,
and both the shaper and the measurer shape with them. Mrow uses `tnum` for every number that
changes in place. Setting features forgets the measured widths of that window's text.

### Letter spacing (`linux/face_style_linux.h`, `text_linux.c`, `plan_linux.c`, `wgpu_linux.c`)

The toolkit had no letter spacing, and a `ui.Font` (a size, a face slot, an alignment) has no room
for one without changing a struct that a hundred tests construct. A face slot already carries what
makes its text a different width (its weight, its features), so spacing is one more property of the
slot: `Window.font_features(slot, "track=-0.2")`, alone or after real features (`"tnum,track=-0.2"`).
`track=` is no OpenType feature (a tag has four letters at most), so it can't be mistaken for one.

It is Rune's `.tracking(x)`, which is Parley's letter spacing and CSS's: `x` points after every
cluster, the last one too, with `liga`, `clig`, `dlig` and `hlig` off so no two spaced letters are
drawn as one. The shaper, the planner's shaper and the measurer each add it where they sum advances
(a cluster drawn from a fallback face gets the run's spacing), so a width, a caret and a glyph agree.
The Windows host doesn't know `track=` and refuses the list.

### Advances finer than a 64th of a pixel (`linux/face_style_linux.h`, `text_linux.c`, `wgpu_linux.c`)

A HarfBuzz font made from a FreeType face (`hb_ft_font_create_referenced`) shapes in FreeType's
26.6 pixels, so every advance came rounded to a 64th of a pixel. Small for one letter; but a Geist
Mono cell at 12 points and twice the scale is 14.4 px and came out 14.40625, so fifty columns were
0.16 pt long and a hundred a third of a point: a long line of a diff ended a pixel late, and a
paragraph could wrap a word before Rune does. An outline face is now shaped from its own tables
(`hb_ot_font_set_funcs`, with the variation coordinates the FreeType face gave it) at 64 times the
scale, and what HarfBuzz reports is scaled back (`SizedFont.fine`). Rasters are FreeType's as
before. A face of bitmap strikes (colour emoji) keeps FreeType's numbers.

Over every text style Mrow draws in (57 of them) and eight strings, the worst line was 0.156 pt
from Rune's and is 0.016 pt; `kit/advances_tests.blood` holds it there.

### Text under 6 points (`linux/ui_linux.h`, `text_linux.c`, `wgpu_linux.c`)

Every face was set at 6 points at least, so the 5 point initials on Mrow's smallest forge tiles
drew a fifth too large. A slot the app registered now goes down to 2 points and a system face to
4 (`ui_linux.h` says why); `ui_linux_px_q4` is 4 points and `ui_linux_px_q4_face` is beside it for
slots. The 0.0.22 width-cache test's clamp check uses 4 points (64) to match.

### One style for the shaper and the measurer

The Linux host opens each font twice: `text_linux.c` rasterises, `wgpu_linux.c` measures. Both now
read a slot's style (`UiFaceStyle`: weight, slant, features) through `ui_text_face_style` and set
the face with the one helper in `face_style_linux.h`, and the measurer's sized-font cache is keyed
by the style as well as the file, since one variable file is now several faces. System faces
(slots 0 to 15) have no style and measure and draw exactly as before.

### Font startup and memory (`linux/text_linux.c`)

A window's text host no longer resolves the system faces or the fallback face through Fontconfig
when it is made: each is matched the first time a run actually asks for it (the fallback costs two
matches, not the system's whole set), so a window that draws only the app's registered files does
no Fontconfig lookup at startup. Registering a font file probes it with FreeType only once per
window, since one file is registered in many slots (weights, slants, features). A face at one file,
weight, optical size and pixel size is opened once and shared by every slot that draws from it;
slots still keep their own style, and rasters are keyed by that shared face and slant rather than
by slot. The glyph map starts small and doubles as it fills, and the atlas and glyph map are
cleared only where glyphs were actually written instead of wiping all 4 MB at creation and on
every reset. Metrics and rendering are unchanged. The glyph map starts at 2,048 entries rather
than 4,096, doubling from there when a window draws more. The body slot (0) can be
registered with a font file like an app slot, and a slot already set is not resolved through
Fontconfig: Mrow registers Inter there (`kit/type.blood`), as Rune's body face is, so a widget that
asks for no face draws Inter and the layout engine's empty-label probe no longer starts Fontconfig
(3.8–4.4 ms and its config and cache on the first frame). `ui_text_face_acquire` and
`ui_text_face_release` (with `ui_text_face_ft`, `_hb`, `_k`, `_fine`, `_book`, declared in
`face_style_linux.h`) lend a registered or book face's shared FaceCore to the measurer so a width
and a glyph can come from one FreeType face and HarfBuzz font. The measurer in `wgpu_linux.c`
borrows the slot's shared core for slot 0 and registered slots, and each book face the planner
asks for, releasing it when the measure returns; system, fallback and custom-family faces still
open their own.

### 4,096 wrapped lines

`MAX_LINES` in `text_linux.c` was 64: a wrapped run stopped drawing after its 64th line. A long
comment, a job's log or a file in Ask is more. It is 4,096 now.

## Text the run's own face can't draw

A run of Chinese, Arabic, Hebrew, Thai or emoji drew as empty boxes: the host shaped every run in
its one face, took single glyphs it lacked from DejaVu Sans, and knew one direction. Now a line
that holds more than Latin is shaped by a plan, and everything that asks about the line (drawing,
measuring, wrapping, cutting with "…", the caret map) asks the same plan.

### The plan is Blood (`text/plan.blood`), the host only shapes it (`linux/plan_linux.c`, `plan_linux.h`)

`ui.engine.text_plan` divides a line into segments of one face at one bidirectional level, in the
order they go across the line: a face for each grapheme (so a flag, a family joined by joiners, a
keycap or a letter with its marks is never split between two faces), UAX #9 levels (P2/P3, W1-W7,
N1/N2, I1/I2, L1) and L2's order. An emoji goes to the colour face; what the run's face has stays
in it; a symbol is looked for in the families Rune names for symbols; the rest goes to the first
face of Fontconfig's sorted set for the run's family, weight, slant and language that has all of
it (kana asks in Japanese, hangul in Korean, Han alone in Simplified Chinese, as Rune picks). On a
fixed-pitch face what another face draws is fitted to one or two of its cells, as Rune's
monospace quantization does. It allocates nothing: its tables are made when the first window opens,
because the host calls it from inside frames budgeted to allocate nothing.

`plan_linux.c` keeps the book of faces (numbers that stay the same for the process), answers the
planner's three questions, and shapes each segment with HarfBuzz in its face and direction. The C
decides only whether a run could need a plan at all, by its bytes (`ui_plan_plain`: nothing at or
above U+0590 but general punctuation), so a Latin run is shaped exactly as before; one that turns
out to lack a glyph is planned too. With no planner registered the host behaves as it did.

### How the host reaches Blood without a new host call (`host/abi.blood`, `window/core.blood`, `shell_linux.c`)

- `ui.LinuxText`, a new extern service with three calls (`sorted`, `page`, `face`: Fontconfig's
  sorted set, a face's coverage a 256-scalar page at a time, a face's flags). Only the planner
  needs it, and the planner is called from C, so no `needs` clause anywhere else changes.
- `WindowHost` gains two `@c_symbol` accessors, `text_plan_sym` and `text_stops_sym`: the
  addresses of the planner's two `@c_fn` functions (a `@c_fn` is emitted only when something
  refers to it). They are not host calls: `host_abi_c_header` leaves their lines out, so
  `ui_host_abi_gen.h` and the 60-call table are byte for byte what they were.
- `ShellCore.open_host` and `adopt_host` hand those addresses and the planner's box to the host
  through the existing `WindowHost.font`, on slot `ui.FACE_HOOKS` (2^32, which is no face slot)
  with the name "plan", "stops" or "box". `blood_ui_font` on Linux answers those; on other hosts
  nothing is sent.

### Colour emoji (`text_linux.c`, `wgpu_linux.c`, `shaders.wgsl.inc`, `ui_linux.h`)

Upstream 0.0.29 now draws colour emoji through its own lazy BGRA8 atlas and colour-glyph pipeline
(`color_atlas`, `color_glyph_pso`, `draw_glyphs`), so the local second RGBA atlas and its binding
10 path are dropped. The local planner's emoji spans, whole-pen/quarter-pixel rules and sRGB
blending remain around the upstream colour pipeline.

### Lines that read right to left (`text_linux.c`)

A line the plan says reads right to left is cut at its left end with the "…" there. A wrapped
paragraph the plan shapes is broken at its spaces by widths the plan measured and each line is
shaped whole in the paragraph's direction.

### The caret map (`shell_linux.c`, `wgpu_linux.c`, `text/plan.blood`, `field/offsets.blood`)

`blood_ui_field_offsets` was a stub on Linux, so a field's carets came from measuring spans, which
is wrong wherever shaping joins letters. It now shapes the line by its plan and `text_stops` turns
clusters and advances into the x of each stop: a ligature's advance divided by its letters, and
the lower level's edge where two directions meet, as `ui.bidi_offsets` places it.
`host_field_offsets` refuses stops that aren't a line's letter edges in order before it asks a
host, as `bidi_offsets` already did.

### A caret inside `draw` (`view.blood`, `host/text.blood`, `text/measure_cache.blood`, `wgpu_linux.c`)

`draw` can measure a string but could not ask where a caret stands in one, and the measure cache
is the only way from a view to the host. So a measured line that holds U+FDD0, a noncharacter no
text has, is a question: where the caret stands at that byte of the line without it, shaped
whole. U+FDD1 and U+FDD2 ask for the leading and trailing edge of the letter there. The answer is
one point more than the x, because the cache takes a measure that isn't positive for a failure.
`View.caret_x` and `View.letter_span` are the way to ask; nothing else changes in the cache. Off
Linux, and hostless, the answer is the width of what comes before the caret, which is what `kit`
measured before.

## One colour over another, in sRGB (`linux/wgpu_linux.c`, `shaders.wgsl.inc`, `shell_linux.c`, `window/shell.blood`)

Blood's hosts blend in linear light. Rune's windows blend in sRGB, as CSS does, and every
translucent colour of Mrow's (a hover, a hairline, a diff tint, a scrim, a shadow) was chosen
there. In linear light white at 12% over a dark card is nearly twice as bright, and no one alpha
puts a tinted wash right in all three channels: the best fit was up to 8 levels in 255 off on the
surface it was fitted to and more on any other.

`Window.blend_srgb(true)` has a window blend as Rune's do. The host then draws through a view of
the target that is not sRGB (the six pipelines and the offscreen target are made again), and each
fragment shader encodes its colours before it mixes them (`blend_in`), so borders, gradients,
shadows and coverage are all mixed where the target blends. Text takes the coverage curve Rune
gives it on Linux (Chromium's: the coverage to a power from 1.02 for black ink to 0.83 for white)
instead of the host's own correction, which stood in for sRGB blending over a near-white or
near-black ground only. A saved PNG and `read_pixels` hold the same bytes either way.

It is asked for through the existing `WindowHost.font` on slot `ui.FACE_HOOKS` with the name
"blend", and the shaders are told by the top bit of `FrameUniforms.frame_ix`, which no shader
read: no ABI struct and no host call changes. Off, which is how a window opens, nothing is drawn
differently. `blend_srgb_tests.blood` holds both ways.

Left as it was: a two-stop gradient and a triangle's corner colours are still interpolated in
linear light before they are encoded.

## Glyph edges as Rune draws them (`linux/text_linux.c`, `linux/face_style_linux.h`)

With widths, colours and blending matched, a line of text still differed from Rune's by a mean of
1 to 15 in 255 over its box. Three things did it, none of them the rasteriser (FreeType's
greyscale coverage is the exact area Rune's is, and the gamma was already Chromium's):

- **Hinting.** Every glyph was loaded with `FT_LOAD_TARGET_LIGHT`, which for a TrueType face is
  FreeType's autohinter whether or not the face has instructions: heights were moved onto the
  pixel grid at every size, so Inter and Geist Mono (which have no instructions, and which Rune
  draws as designed) came out a different shape. `ui_face_raster_flags` now chooses as Rune's
  Linux look does (`WindfoilChromium`, DirectWrite's rule): a face with an `fpgm` table runs its
  own instructions where its `gasp` table asks for grid fitting at the size
  (`FT_LOAD_NO_AUTOHINT | FT_LOAD_TARGET_NORMAL`, interpreter 40, which moves points up and down
  only; the version is set at start so `FREETYPE_PROPERTIES` can't change a raster); a Chinese,
  Japanese or Korean face up to 24 pixels an em runs its instructions as for an LCD, or is light
  autohinted with none, and draws from whole pixels (`ui_face_whole_pens`); every other face
  draws its design outline (`FT_LOAD_NO_HINTING`). Embedded bitmap strikes of an outline face
  are never taken. A face that is only bitmaps loads as before.
- **The baseline.** A line's baseline was the box's middle plus half of (ascent − descent), each
  already rounded by FreeType, rounded once more: about every other size sat a pixel lower than
  Rune's. `line_base` is CSS's rule and Parley's: the face's unrounded ascent and descent each
  rounded to a pixel, the room left over halved, the half above rounded down.
- **The pen.** A glyph was drawn from the quarter pixel at or left of its pen. Skia, and Rune
  with it, takes the nearest quarter (a half going up) after putting the pen on 256ths of a
  pixel; `emit_glyph` does the same.

Advances don't change: they were never hinted. What a person sees: text the weight and shape it
has in the Rust app, and no line a pixel low. Measured over the sheets of `kit/README.md` ("Edges
against Rune"), mean difference in 255 over a line's box, before and after: Inter 10 to 16 pt
3.5–15.1 to 0.3–0.8, Geist Mono 4.2–11.6 to 0.3–0.4, Charis 1.3–2.6 to 0.1–0.3, Chinese and
Japanese 7–19 to 0.5; at 1× all of these are under 1.4. `kit/edges_tests.blood` holds seven
styles at both scales to Rune's ink row by row.

X11 draws its text with the same two files, so it changes with Wayland.

**The smallest type** (`linux/text_linux.c`, `linux/wgpu_linux.c`). A system face is set no smaller
than 4 points, not 6 (`UI_FACE_SYSTEM_MIN_PT`): the initials in a 12 point forge mark are set in 5.
A slot the app registered goes down to 2 (`UI_FACE_MIN_PT`, above).

**No space before an ellipsis** (`linux/text_linux.c`, `emit_line`). A line cut at a space drew
"deliveries …"; Rune draws "deliveries…". A line that reads right to left loses the space at its
other end.

The port branch had also put a line's baseline by this rule and loaded every glyph unhinted. Both
are in "Glyph edges as Rune draws them" above, which goes further: a face with instructions of its
own (Charis, the system's fallback faces) runs them as Rune does, where unhinted it stayed 1.3 to
2.6 in 255 from Rune's picture. An advance read for a missing glyph, the ellipsis or a cap height
is still loaded unhinted, since light hinting rounds it to a whole pixel.

## Pointer

**A key heard before the field** (`view.blood`, `step.blood`). `View.key_first` is `View.key` ahead
of the control that has the keyboard, so Escape takes down a card over the page and leaves the
field being typed in alone.

**What the window was given** (`routing/ephemera.blood`). `Ephemera.presses` and `Ephemera.stirs`
count presses, and scrolls, keys and texts, wherever they went: how an app notices one that no
handler of its own was asked about.

**A picture the keyboard rests on** (`view.blood`). `View.picture_stop` marks the node just closed,
which `name` and `describe` can't once it has children; `View.closed_id` says which that is.

**A control Tab goes past** (`view.blood`). A node with an input handler and a name is a Tab stop.
`View.past_tab`, on the control declared last, gives it `ui.NO_TAB` (above), which takes it out of Tab's
round while a command can still put the keyboard on it by its ID: a message at the foot of the
window. In Blood.

**A control inside something that becomes a control** (`authority/`, `routing/authority.blood`,
`routing/ephemera.blood`, `step.blood`). When a draw put a handler on a box, or took it off, the
toolkit retired the box's lifetime and with it that of every control inside: the same controls came
back as new ones, and the keyboard went nowhere. `release_children` hands them to the owner around
the box first, so they live on, with new epochs; `note_focus_moved` remembers the focused one's, so
that the old epoch still on screen isn't read as the control having gone. One that's revoked,
disabled or gone still loses the keyboard. Mrow met it in a review's tabs, whose strip hears the
wheel only where they don't fit. In Blood.

**An answer from measured widths, for whoever pumps the input** (`window/core.blood`).
`InputDriver.draws_again` is the step a window's own route takes after a draw that read widths nobody
had measured: measure them and draw again. Mrow's `--script` pumps the driver itself and asks it too
(`draws_again_live`), so a scripted press lands where a real one does. In Blood.

**Whether the keys were moving the focus** (`routing/ephemera.blood`, `app.blood`, `step.blood`).
`eph.navigated` is Rune's `Modality`: a Tab, an arrow, Home, End or a page key sets it and a press
clears it, while typing, Escape and shortcuts leave it. An app that moves the focus itself asks it
whether to show a ring, and `Cmds.focus_quietly` moves the focus with none until the next key.
A `.Focus` event says so in `quiet`, so a tip stays away too. In Blood.

**A press that leaves the keyboard alone** (`view.blood`, `step.blood`). `View.focus_by_keys`, on the
control declared last, is Rune's `keyboard_focus_only`: a press works the control and neither takes
the focus nor a field's caret, and Tab and `Cmds.focus` still reach it. A press moves the focus in two
places (a control's own press, and an input handler that answers it) and both ask
`focuses_by_keys` first.

**A node that gives the keyboard up to any press** (`view.blood`, `step.blood`;
`focus_until_press_tests.blood`). `View.focus_until_press`, on the node declared last, takes the
keyboard from it when anything else is pressed, where a press on a `focus_by_keys` control would
have left it there: Rune lets selected text go on a press anywhere else, and the text is told by
the `.Blur` it already hears. The two places that ask `focuses_by_keys` ask `yields_focus_to` next.
In Blood.

**A test's middle and right buttons** (`step.blood`). `Scene.input_button_with` is `Scene.input_with`
for a press or release of another button: the host tells its own events apart, and a test had no way to.


### Mouse Back and Forward (`wayland_linux.c`, `ui_host_abi.h`, `window/core.blood`, `view.blood`)

Upstream 0.0.25 carries right and middle button identity on Linux (`HostEvent.mods` bits 16..18,
decoded by `ui.engine.button_from_mods`). Local adds the mouse's Back and Forward buttons:
Wayland's `BTN_SIDE`/`BTN_BACK` and `BTN_EXTRA`/`BTN_FORWARD` map to `UI_BUTTON_BACK` (4) and
`UI_BUTTON_FORWARD` (5), `UI_BUTTON_MASK` widens to three bits (`0x00070000`), and `ui.Button`
gains `Back` and `Forward`. Both Linux backends pack presses with upstream's `push_point` as the
Mac host does: modifiers in bits 0..3 of `HostEvent.mods`, the button shifted by `UI_BUTTON_SHIFT`.
Wayland keeps the set of held buttons (`ptr_buttons`) as upstream 0.0.25 does, including the side
buttons.

### The horizontal wheel

Wayland's horizontal axis and X11's buttons 6 and 7 were ignored. They now arrive as the wheel's
`dx` (`HostEvent.a`), and a touchpad's deltas are marked `WHEEL_PRECISE`. The engine's own scroll
containers still scroll only vertically: `kit` moves the tab strip and wide code with `dx` itself.

## Wayland

Wayland is the one Linux target. The X11 backend still compiles and keeps the pointer patch above;
nothing below was added to it.

The protocols here (fractional scale with the viewporter, text input, pointer gestures, activation), and the primary selection's ("The primary selection", below), are `wayland-scanner` 1.26 output in `linux/third_party/`, and their code
is compiled into `wayland_linux.c`, their one user, not `protocols_linux.c`: the vendored tests
link the shell with a fixed list of files, so a protocol that needed its own would break them.
Each is used only when its headers are there and the compositor offers it.

### Fractional scale (`wayland_linux.c`, `shell_linux.c`, `shell_linux.h`, `ui_linux.h`)

Upstream 0.0.29 brings fractional scaling with `wp_fractional_scale_v1` and `wp_viewporter`,
v6 preferred scale, bounded swapchain sizing and live X11 DPI refresh; the local fractional-scale
patch is dropped in favour of it. The local evdev/modifier, pointer-frame and touchpad gesture
hooks stay on top.

### Typing through an input method (`wayland_linux.c`, `shell_linux.c`, `third_party/`)

The text-input-v3 code was there and compiled out, because its generated header wasn't vendored.
It is now, and four faults in it are fixed:

- `enable` went out with every move of the caret. That request forgets everything the input method
  knows, so a half-typed word would be dropped at each keystroke. It goes once when a field takes
  the keys; after that only the caret's rectangle is sent.
- A field focused before the input method had turned to the window (always so at launch) was never
  enabled, since `enable` only counts after `enter`. The caret the app last asked for is kept and
  sent on `enter`, and again when the window gets the keyboard back.
- Only a one-line field said where its caret is, so the input method stayed off in a comment box,
  Ask's box and every other field `kit` draws itself. A view names it (`View.text_caret`, called by
  `kit.editor`), and the last step of a frame hands it to the host as it does a field's
  (`step.blood`). On a Mac dead keys went missing with it.
- `blood_ui_set_ime_cursor` returned 0 for a headless window, so the engine offered the caret
  again every frame and never settled. It takes it, as `set_cursor` does. This is what failed
  "Round 21: end-to-end View.field IME".

Checked under a private headless sway with a fake input method (`kit/tools/wayland`): the composing
text shows underlined in the field and the committed word lands in it.
`tools/live.sh --beside fakeime --scene discussion` does the same in the app's own comment box.

## The pointer's shape from `draw` (`slab/slab.blood`, `step.blood`, `window/run.blood`, `app/runner.blood`)

Upstream 0.0.29 adds `View.cursor` marks and `Scene.cursor` resolution over the picked control or
active capture, including automatic `.Text` for editable fields. The local `Style.cursor` field
stays as a compatible way to name a shape on a node or ancestor, checked after an explicit
`View.cursor` mark and before the field default; `Scene.cursor` returns `.Default` for touch. Both
loops (`Window.run_with`'s and the app runner's) and `Window.present` hand the answer to
`Window.set_cursor` every turn, which is no host call when the shape hasn't changed.

The shape follows controls (what is pressed or hears input), because that is what the toolkit
already knows the pointer to be over. A node with a cursor and no control in or around it shows
nothing. The five shapes are the host ABI's; adding Rune's `ZoomIn`, `Grab` and `NotAllowed` would
change two vendored tests that pin the five, so they are left out.

## Copying from `on` (`app.blood`, `step.blood`, `slab/field.blood`, `app/runner.blood`)

`on` could not write the clipboard: `Cmds` had no word for it, and the one way was the loop calling
`Window.clipboard_write` itself, which a view several layers down cannot reach. `Cmds.copy_text(text)`
and `Cmds.copy_text_then(text, copied, failed)` are that word. It is not a new `Effect` variant
(`Effect` is `Copy` and matched in full in a dozen places; a `str` in it would end both): the text
rides beside the queue in `Cmds`, and when the turn's commands are taken it becomes the scene's own
`clipboard` with `clipboard_dirty` set, which is exactly what a field's Ctrl+C leaves. The loop's
next `sync_field_clipboard_out` hands it to the host as it always has, and now says whether the
host took it, by the queue `Cmds.after` uses. `Cmds.scope` carries a child's copy up and wraps its
two messages. `Scene.copied()` reads the text back for a headless test. All Blood.

## A picture on the clipboard (`linux/wayland_linux.c`, `linux/shell_linux.c`)

The clipboard held text and nothing else, so Mrow's Copy Image piped a PNG to `wl-copy` and failed
on a machine without wl-clipboard, where Rune needs nothing. `blood_ui_clipboard_write_as(host,
type, bytes)` offers bytes on the Wayland selection under one named type (`image/png`) and answers
1 once the offer is made. It is no host call of `ui.WindowHost`: like `blood_ui_activate`, the app
names it in an extern service of its own (`Native.copy_bytes`, `app/platform.blood`), so the
60-call table and the Mac's and Windows' hosts are what they were. X11 and a headless shell answer 0.

- It is refused, and the clipboard left as it was, when the window has had no input to name (a
  selection needs a press's or a key's serial), when the compositor gave this client no data
  device, for a type that is one of text's three names, an empty name or payload, and over 32 MiB.
  Text keeps a copy for the window's own paste in those cases; a picture has no such use.
- Text copied afterwards replaces it and a picture replaces text: one source, one buffer. While a
  window offers a picture its own paste of text reads nothing instead of the PNG's bytes.
- A reader is written to from a thread of its own, never in the event callback as text is. The
  thread owns the descriptor and a copy of the bytes, so a program that asks and then stalls or
  goes away costs the window nothing, and the selection may change or the window close under it. It
  gives up five seconds after it began and closes the descriptor either way; `SIGPIPE` is blocked
  on that thread alone. At most four readers are written to at once; a fifth is closed unanswered.
  The bounds are Rune's (`rune-transfer/src/pipe_write.rs`: 32 MiB, 5 s, off the UI thread).

Reading a picture from the clipboard is not written: Mrow pastes text only. Proved once on a
headless sway with `wl-paste` as the reader (the same 982,507 bytes back; a reader cut off after
1,000 bytes; one that stopped reading while the window took a key and copied text over it, with no
descriptor or thread left once its five seconds were up).

## The primary selection (`linux/wayland_linux.c`, `linux/shell_linux.c`, `linux/third_party/`, `step.blood`, `slab/field.blood`)

A Linux desktop keeps what was last selected apart from what was last copied, and a middle click
pastes it. Rune offers and reads it on Wayland (`zwp_primary_selection_v1`); the toolkit did
neither, so text selected in Mrow could not be middle-clicked into a terminal, nor a terminal's
into Mrow.

**The host.** `blood_ui_primary_write(host, text)` claims the primary selection with words just
selected and answers 1; `blood_ui_primary_read(host, out)` is what a middle click pastes. Like the
picture's call they are no host calls of `ui.WindowHost`: the app names them in its own extern
service (`Native.primary_write`, `Native.primary_read`, `app/platform.blood`), and the 60-call
table and the Mac's and Windows' hosts are what they were. The protocol is `wayland-scanner` 1.26
output in `third_party/`, compiled into `wayland_linux.c` behind `UI_LINUX_HAS_PRIMARY_SELECTION`
and used only where the compositor has `zwp_primary_selection_device_manager_v1`: without it both
calls answer 0 and nothing is said to the compositor. X11 and a headless shell answer 0.

- A claim takes the words up front, as Rune's X11 fallback does (its Wayland side asks the app when
  a reader does): they are offered as `text/plain;charset=utf-8`, `text/plain` and `UTF8_STRING`.
  It is refused for no words, words that are not UTF-8, more than 4 MiB (the clipboard's bound for
  text, and Rune's), and a window that has had no press or key to name.
- The same words again, while the window still holds the selection, claim nothing anew: Rune's
  rule (its key is a hash of the text, forgotten when the selection is lost).
- A reader is written to by the picture's writer threads (`wl_clip_send_async`): a copy of the
  words and the descriptor on a thread of its own, four at once, five seconds each.
- It is not the clipboard. Neither replaces the other, and neither is cleared by a selection that
  collapses or a window that loses the keyboard, as in Rune.
- Reading is the clipboard's read with the primary offer (`wl_clip_drain`, which the clipboard's
  read now calls too): 4 MiB, a tenth of a second without a byte, half a second in all, where Rune
  allows two seconds off the UI thread; this one is on it. A window's own claim is answered from
  its own words. So is that of another window of the process: each window has a connection of its
  own, so the owner could not answer while this one waits on it.

**The scene.** `WindowHost` having no call for it, the scene says what the loop that owns the host
needs and no more:

- `Scene.primary_selection()` is the words just selected in a single-line field: once for each
  selection, when the one in the field is not the one last seen, no button is held and it is not
  empty. Asked once a turn it is one claim a frame at most, and a selection that merely stands
  there is not claimed again, so another program that selected since keeps the primary selection.
  A single-line field has no secure kind here, so Rune's rule that a password never goes on it has
  nothing to apply to.
- A middle press on a single-line field that takes text puts the keyboard and the caret where it
  was pressed, as the first button does, and `Scene.take_primary_paste()` names the field once.
  The loop reads the words and sends the paste chord with them as the scene's clipboard text
  (`Scene.takes_paste()` says whether anything with the keyboard would take one), which is the
  two steps Rune takes (`primary_paste_down`, then the paste when the words arrive). A middle
  press on anything else reaches it as before: a tab still closes.

Proved once on a headless sway with the app
itself: `wl-paste --primary` gave what Shift+Left and Ctrl+A selected in the sidebar's filter,
`wl-copy --primary` words were pasted where the middle button was pressed (before the first letter
and past the last), the app's own selection likewise, the clipboard stayed empty throughout, and
the app held the same descriptors and threads afterwards.

## Vulkan alone (`wgpu_linux.c`)

The instance was made with every backend and then only ever asked for a Vulkan adapter. Its GL half
loads each EGL driver on the machine, NVIDIA's and Mesa's here, and keeps them. The instance is now
made for Vulkan alone, as Rune's is. `app/gpu.blood` does the rest of a quick start, from Mrow's side.

## A smaller, quicker GPU start (`wgpu_linux.c`, `shell_linux.c`, `ui_linux.h`)

The renderer made all six pipelines for the sRGB surface in `ui_gpu_create`, then
`Window.blend_srgb(true)` (called by `kit.register_fonts`) released and made all six again for the
unorm view, and the window's swapchain was configured twice. Now the pipelines are made on the first
frame that needs each one, for the format that frame draws through: a window whose first frame has
no triangles, images or vibrancy holes never makes those pipelines, and a blend-mode change before
the first frame only picks `view_fmt`. A windowed surface is configured once, on its first frame.
Pipelines needed together are compiled on short-lived 512 KiB-stack threads, and text setup runs on
one such thread while the Vulkan instance, adapter and device are asked for; glibc's arena limit is
held to one while they run and `malloc_trim` is called after they join, so the threads don't leave
an arena or stack cache behind.

The instance and clip buffers start small (`INIT_QUADS`, `INIT_GLYPHS`, `INIT_CLIPS`, `INIT_TRIS`,
`INIT_STROKES`, `INIT_IMAGES`) and grow in powers of two when a frame needs more, rebuilding the
frame bind group when a GPU buffer changes: glyphs, clips and images up to their `MAX_*` caps, and
quads, triangles and strokes as 0.0.21 grows them (`reserve_frame`), up to what the device allows
one storage buffer. A frame that overflows the glyph
buffer is shaped again at the larger size; the triangle and stroke GPU buffers are only 64 and 128
instances until a canvas uses them. The colour glyph atlas is a 1×1 RGBA placeholder until the first
colour glyph is drawn, when the 1,024² atlas is made and the bind group rebuilt; the coverage atlas
stays 2,048² R8.

The measurer in `wgpu_linux.c` no longer starts Fontconfig or probes registered font files when they
are registered: a slot whose spec is a file remembers its path (without the `#oblique` suffix) and a
family name is matched the first time a measure asks for it. The system faces and the fallback face
are matched only when one is used, and the fallback face is opened only for a line with a missing
glyph. Faces in its cache are shared by file, face index, pixel size and variable axes (`wght`,
`opsz`) rather than by slot, so plain, tabular and slanted slots of one weight draw from one face.

The Vulkan instance is started before the window is opened (`ui_gpu_precreate_instance` in
`shell_linux.c`, taken by `ui_gpu_create`, and released if no window opens), while Wayland is still
connecting. A windowed window makes its shader module and the quad, glyph and stroke pipelines a
first frame is likely to need on a short-lived thread started by `ui_gpu_create`; on Wayland that
thread also configures the surface once `ui_gpu_set_blend_srgb` has chosen its format, while the app
installs fonts and lays out its first frame. The thread is joined before the first frame reads the
surface, shader or pipelines (and on resize, hide and destroy), so a window whose first frame needs
other pipelines, or that never draws, still makes only what it uses. Headless windows and X11 keep
their synchronous setup; X11 does not configure its surface off the main thread. A window opened while another
has the shared instance starts none.

## The focus ring's look (`slab/slab.blood`, `gpu/encode.blood`, `step.blood`)

The engine draws the keyboard's focus ring itself: the theme's text at 0.8, 1.5 points wide,
standing 2 points off the control. Mrow's is 2 points of its accent, 1 point off, and nothing in a
`Style` could say so. `Scene.set_focus_ring(color, width, outset)` sets the ring for a scene
(`kit.focus_ring` calls it); a scene that never calls it draws the ring it always did. The ring
stays inside the 3.5 points every focused quad already reserves, so no clip or damage rect moved.
The frame shown and the one before it change places at every step, so the look is written to both:
set once, it stays set (it used to hold only for a scene that set it every frame, as Mrow does).

## A one-line field's selection and caret (`slab/field.blood`, `slab/slab.blood`, `step.blood`)

What is selected in a one-line field was a blue block as tall as the field's text box with a caret
at its end, whatever the app's colours. Upstream 0.0.27 centers the non-look block and caret on the
field's line height; this look keeps the local Rune line height and its own selection/caret
geometry on top of `field_chrome_vspan`. `Scene.set_field_selection(color)` sets how a scene's
fields show it (`kit.focus_ring` calls it with `Pal.selection`, the clay a box of several lines
already had); a scene that never calls it draws what it always did. With it, as Rune draws them:

- The selection is `color` behind the line of text and no taller, with corners of 2 points. The
  line is 1.25 times the type's size to the half point (16.5 for 13), centred in the box and then
  set on a half point of the window: a whole pixel at twice the size, where Rune snaps to the
  pixel. At 1x a line can so sit half a pixel off Rune's.
- No caret is drawn while anything is selected.
- The caret is four fifths of that line, in the middle of it (Rune's `caret_vertical_span`). Its
  width was already Rune's 1.5 points, and its colour the field's `caret_ink`.
- Composed text has no fill. It is underlined 1 point thick, and the part being changed (the
  input method's cursor range, or its target clause) 2 points, each a point clear of its
  neighbours; the caret stands at the end of that part.

Measured against the Rust app in the queue's filter, both themes, at 2x: a word double-pressed,
the caret alone, and composed text with a collapsed cursor, a cursor range and two clauses. About
ten pixels of the field's 56,000 differ in each, all at antialiased edges. One difference was left
as it is: after a drag the two apps begin the
highlight about two points apart (the Rust app's is the earlier), where a double press agrees at
both ends. Which of the two is on the letter's edge was not looked into.

## A caret that can be left out, for a blink (`view.blood`, `step.blood`, `slab/slab.blood`, `slab/field.blood`)

Rune's caret blinks; this toolkit's was always drawn. The toolkit keeps no clock for it, so that a
capture, a script and a test draw the same caret whenever they run. It has two calls for whoever
does keep the time (Mrow's loop, `app/blink.blood`):

- `Scene.caret_mark()` is the caret that may blink, nought for none: a one-line field's with
  nothing selected or composed in it, or the one the last draw named with `View.caret_at(mark)`,
  which is how a box that paints its own caret (kit's editor) says it has one. The number is
  another one whenever the caret has moved, which is when Rune lights it again.
- `Scene.set_caret_hidden(hidden)` leaves the scene's carets out or puts them back, and marks the
  scene to be drawn again when that changed. A one-line field's caret is then not painted
  (`refresh_field_chrome_with`); a box that paints its own asks `View.caret_hidden()`. Like the
  other looks it is written to both of the frame's buffers. A scene never told draws its carets.

`View.is_focused(id)` checks the scene's keyboard focus during a draw. Two windows can show
the same draft, so each editor uses its own scene's focus for the border and caret. A caret in
composed text stays lit, as in Rune, and a selection has none.

## A name and a place for a screen reader (`view.blood`, `a11y.blood`)

A node's accessible name was its own text and nothing else, so a control drawn from several
nodes (an icon, a label, a count) had none, and only a list's rows knew their place in a set.

- `View.position(pos, of)` says where the node stands in its set: a tab, a menu item, a tree row.
  The accessible name is upstream 0.0.26's `View.describe_label` (`MARK_LABEL`), which replaced the
  local `View.name`; upstream also makes `View.describe_switch` take any control, so that local
  widening is gone.

All of them are marks like `describe`'s; the node record handed to the host is unchanged (the name
goes where the label went, the place where a list row's went).

### What kind of control a node is (`View.role`; `a11y.blood`, `aria.blood`, `ui_host_abi.h`)

The engine had twelve roles and gave a node the one its shape has: a pressable row is a button, a
column a group. Mrow's controls are drawn from rows and columns, so a tab, an option of a list box,
a link, a picture and a checkbox all reached a screen reader as "button" or "group", and the app
spelled the kind out in the description ("tab, unread"), where no screen reader looks for it.

The host ABI has nineteen more roles (image, link, option, list box, status, alert, tab, tab list,
tab panel, radio button, checkbox, tree, tree item, menu, menu item, separator, note, tooltip,
region), numbered after the twelve, and `View.role(role)` says one of the node declared last.
A text field keeps its own role. A gap (`v.spacer`) that says a role joins the tree it was left
out of, which is how a rule is a separator.

A said role changes what is announced, never what happens: the node record keeps beside the role
the one the node has without it (`Sem.base`), and the Windows adapter, which acts on the twelve it
knows (a press goes to a button), is sent that and sees no number it doesn't know. Linux and macOS
are sent the said role, and macOS the node's own where the said one has no number. `role_tests.blood` checks the names, numbers and fallback roles.

Mrow reads `Sem` directly. `app/atspi/wire.blood` maps every role to AT-SPI, including additional
Blood roles such as table cells that have no C number. `app/snap.blood` captures the same tree
and keeps a separate inventory of painted content, including controls behind a sheet.
`a11y.blood` keeps clipped rows and cells in a visible table with `showing` off, so scrolling a
wide Markdown table leaves its column numbers and header lookups intact.

## Room for the words of a long page (`text/measure_cache.blood`, `host/text.blood`)

`View.measure_text` keeps what it has measured in a cache of 1,024 strings, fills at most 256 of
them in one pass over the tree and makes three such passes a frame. A wrapped paragraph measures
each of its words once, on screen or not, so one long description (or a tall window of prose with
Ask open beside it) asked for more: the first frame drew with 768 real widths and the rest
estimated from their length, and past 1,024 the estimates stayed, so lines broke a word early or
late for good. A paragraph of 3,000 different words came out ten lines too tall.

The room is now the cache's own (`TextMeasureCache.room`), told to it by its host
(`HostText.strings`), and the other bounds follow it in the proportions they had: 64 bytes of text
a string, a quarter of the room a pass. A live window asks for 16,384 (`Window.host_text`), so
4,096 new strings are measured in one more pass over the tree. A host that names no room gets the
1,024 it always had, which is what the vendored tests of the cache's limits build, so they stand
as they were. Nothing is allocated until it is used. `measure_room_tests.blood` has two tests, and
`kit/words_tests.blood` sets the 3,000 words on a live host and holds the first frame to the
host's own widths.

Mrow's screens measure 76 to 444 strings a frame today (counted over eight scenes at two sizes).

## Paste for a node that takes its own input (`view.blood`, `step.blood`, `slab/field.blood`)

The toolkit reads the clipboard only for its own single-line field, and its multi-line editor is
drawn but not typed into by a live window (nothing outside the tests calls `edit_document`). The
kit's editor is therefore a node with `on_input`, which had no way to the clipboard. On the paste
chord (Cmd+V; Ctrl+V on Linux) the focused `on_input` node is now handed `InputKind.Paste { text }`
in place of the chord's `Key`. The host is asked for the clipboard at the same point it is for a
field; with no host (a headless scene) the text is the scene's own `clipboard`, as it is for a
field. All of it is on the Blood side.

## What layout made of a node, back in `draw` (`view.blood`, `step.blood`)

A draw could not learn where layout put anything, so nothing drawn could be sized or placed by
another node, and a virtual list could not correct an estimated row height (`VList.measured`
wants the scene's own tables, which only the loop that owns the scene has). Five calls, all in
Blood:

- `View.rect_of(id)` answers with the rect the last layout gave node `id`, if the draw before
  asked too. The first ask answers `.None`; the scene then draws once more, and again whenever an
  answer turns out wrong, four times in a row at most.
- `View.size_of(id)` is the same for the size alone: the node moving asks for no further draw.
- `View.height_of(id)` is the same for the height alone. A list's rows are asked this way, so
  scrolling costs one draw, and so does a list that only gets wider or narrower.
- `View.fits(id, w)` says whether the node is at least `w` wide, and asks for a further draw only
  when that changes.
- `View.tell(msg)` sends `msg` to `on` once the frame is laid out, by the queue `Cmds.after` uses
  with no delay. A draw run to look something up (an input probe) tells nothing. A view an input
  drew ahead of its frame is reused for that frame, and what it told is sent then
  (`finalize_build_phase`): without that, a list first drawn by a message never learned its rows'
  heights.

`kit.rows` is two of these: it asks each built row's height, and tells its `Rows` when one differs
from the index.

While a size springs (`View.spring_size`) every frame has other answers. `rect_of` then waits for
the spring to rest, and the limit of four doesn't count, so what asked is never left with an answer
from halfway. `slide_asks_tests.blood`.

## A box whose size springs is where layout puts it (`slab/motion.blood`, `motion/size.blood`)

`View.spring_size` takes its curve from the style's `transition`, and a style with one also springs
the node's place. Layout already moves such a box in every frame, so its place lagged behind itself:
a pane at the right of a row came in over the gap its own slot was still opening. The curve of a
node declared with `spring_size` is now the size's alone; `animate: true` still asks for both.
`slide_asks_tests.blood`. In Blood.

## A mark as wide as its group (`PaintRect.wide`; `gpu/paint_rect.blood`)

A painted mark has the width the draw gave it. One under a whole row therefore needed a draw for
each frame in which the row's width sprang. With `wide: true` it has the width layout gave the
group. `paint_rect_tests.blood`. In Blood.

## A wheel passed on reaches the node under it (`step.blood`)

The wheel was offered to the topmost `on_input` node under the pointer and, when that node
answered `.Pass`, went straight to the toolkit's own scrolling. A node that only watches the
pointer (a button with a tip, a tab) therefore swallowed the wheel for anything it stood in: a
list `kit.rows` scrolls from an `on_input` of its own, and would not scroll with the pointer on
such a button. A passed wheel is now offered to the next `on_input` node under the pointer, and
so on down, before the toolkit scrolls. In Blood.

## A press passed on reaches the node under it (`step.blood`)

A left press was offered to the topmost `on_input` node alone. A row of the diff has one only to be
hovered (its comment button shows then), so the list under it, which selects code across rows and
keeps the pointer when the row it began on has gone, never heard the press. A press a node passes is
now offered to the next `on_input` node under the pointer, as a wheel is, unless the node has a
click or a drag of its own, which is then what happens. The node that takes it counts its clicks.
After those handlers pass, `click_target` checks both ends of the click: a child that only listens
(a badge with a tip) leaves the click to the button containing it. It stops at unrelated controls
and uses the same admitted routes as `pick_input_below` in `routing/routes.blood`. In Blood.

## A list's view and group heads (`slab/fenwick.blood`)

`VList.set_view(view, over)` changes the viewport's height without rebuilding the index (the
fields are the package's own), and `VList.head_of(row)` is the group header a row stands under,
which scrolling a row into view under a pinned header needs. `VList` also remembers which rows
layout has measured (`VList.is_measured`, `VList.set_measured`, set by `VList.resize`) and anchors
a scroll offset to the first measured row in view, as Rune's virtual list does, so measuring new
rows above it shifts the offset instead of moving the content. Resizes clamp the offset at both
ends, and `VList.shown` / `VList.sticky` derive the visible row and pinned header from the
viewport offset when that anchor sits below the top.

## Typing with real keys (`step.blood`, `slab/field.blood`)

A character typed in a field on one line went to the window's own plain-letter keys first, so a
letter that is also a command never reached the field. The field has it now, unless the key is
bound on the field itself. And `describe` on a field took the place of its text when the caret was
clamped, so the caret stopped at the description's length: a field's text is its own.
`app/caret_tests.blood` presses every key in both kinds of box.

Home and End in a single-line field are the field's, as a letter is, when the window binds them
too (Mrow scrolls the page with them). See `step.blood` and `app/paging_tests.blood`.
`Scene.presses` counts keys, button presses and committed words. The app uses it to cancel
a pending focus change when the reader moves on.

`linux/keys_linux.h`, `linux/shell_linux.{c,h}` and `linux/wayland_linux.c` keep the physical
position for Ctrl chords on other layouts, and send a key's release (`UI_EV_KEY_UP`). Compose and
dead keys are Blood's own since 0.0.21, which differs from what was here in one thing: a key that
breaks a dead-key sequence types nothing, where it used to type itself. 0.0.26's `linux_chord_sym`
now resolves Ctrl/Super chords on non-Latin layouts to the keymap's Latin layout (or US QWERTY).
Keypad navigation works with Num Lock off. Shift turns a wheel sideways. A notch is 120
points and a touchpad point is twelve. Each Wayland pointer frame gives one scroll event.
Value120 wins over discrete notches, then axis distance. Finger and continuous frames
carry the start, changes and final `axis_stop`,
including a lift with zero distance. 0.0.28's `UI_WHEEL_NOTCH`/`UI_WHEEL_PAGE` bits are carried:
`axis_flush` marks non-precise wheel frames `UI_WHEEL_NOTCH` while keeping the local value120,
discrete and phased-finger rules, and X11 buttons 4–7 send 120 points per notch with
`UI_WHEEL_NOTCH`. `linux_keys_tests.blood` and `linux_shell_tests.blood` check the wire values.
Axis timestamps keep their Wayland intervals when a frame delivers several samples
together. A lift follows the active gesture off its view. Interrupting it restores the
clamped offset, and host momentum takes over from any local coast.

`motion/wheel.blood` and `step.blood` share a window's vertical wheel gesture between toolkit
scroll views and virtual lists. Mrow opts in on its root view. 0.0.28's `motion.WheelEase`,
`WheelCurve`, `WheelDeltaKind` and `on_grid_or_end` now supply the notched easing and 0.5 s
notch/precise latch for both `View.scroll` (upstream `Ephemera.scroll_wheel_notch`) and virtual-list
ports (local `Wheel.turn_notch`); the old local 0.2 s notch spring is gone. Local `ui.engine.Wheel`
keeps the precise trackpad travel and coast but clamps every wheel to the viewport's ends like
Rune, with no elastic pull, `View.wheel_port` supplies the list's bounds, and the list receives
per-frame distances through its ordinary wheel handler. `app/wheel_tests.blood` exercises both sorts of view, including
keyboard interruption and Reduce Motion. `InputDriver.page` delivers keyboard scrolling to the same
registered views, including editors and pipeline logs, without moving the pointer or starting a
gesture.

## A probe that replays what it isn't looking for (`slab/memo.blood`, `step.blood`, `view.blood`)

To offer an event to an `on_input` node the toolkit draws the window again and hears the one
closure the event is for. Blood 0.0.21 leaves out of that draw the containers the node isn't in
(`probe_enter`), and draws everything when it can't: a rebuild is pending, the hover changed, or
the pruned draw never came to the node. A draw of everything had no memo, so every memoised
region was built again to learn it wasn't the one asked, which on a page of a diff is most of
the draw. A probe for an input borrows the live memo book (`View.probe_memo`) and replays a
region that this frame's build claimed, is still fresh by the rule a build uses, and doesn't hold
the node asked (`memo_in_probe`). A pruned probe replays only inside the node it is asking, where
it declares everything; outside it the region is left out, which costs less than appending it.
Nothing is recorded during a probe, and a probe for a press's message or a drag is as it was. In
Blood.

## A node that only watches (`View.watch`; `view.blood`, `step.blood`)

A row that wants to know the pointer is over it, and nothing else, said so with
`on_input { _ => .Pass }`: a wheel or a move over it cost a draw of the window to be told "pass".
`v.watch()` marks the node the same way (it is hit, hovered and pressed through as before) and
says its answer ahead of time, so `InputDriver.skips_draw()` lets whoever drives the pump go
straight to `after_draw`. `Scene.input_with` does; the window loops still draw and get the same
answer. A node with a handler too is asked. `watch_tests.blood`. In Blood.

## A byte a node for "takes a drag" and "takes input" (`slab/slab.blood`, `view.blood`, `slab/memo.blood`)

Whether a node is draggable or has an input handler was a binary search of `Decl.marks`, asked of
every node by the projection, the routes, the authority and the accessibility pass: a seventh of
a frame on a page whose every line has a name. `Decl.grip` keeps the two answers in a byte
beside each node, set where those marks are pushed and copied with a memoised region. It
answers only while it is as long as `Decl.id`; a declaration built some other way is searched
as before. A caller that turned handlers off by writing `decl.marks` left the byte saying the
node still took input, so `View.unhear_since(marks)` does both (`unhear_tests.blood`). In Blood.

## A memoised region keeps its styles' hashes (`slab/memo.blood`, `slab/slab.blood`)

Replaying a region interns each of its styles into the frame's palette, and interning hashed the
whole `Style` again: a tenth of a scroll frame on a page of memoised rows. The entry keeps each
style's `hash()` from when it was recorded (`MemoEntry.hashes`) and `Decl.intern_style_hashed`
takes it. The slots a replay gets are the same ones. In Blood.

## A height asked for with the one expected (`View.height_of`; `view.blood`)

`View.size_of` has no answer the first time a node is asked about, and the scene draws again to
give it one. A list that asks of every row in view therefore drew the whole window twice for
each row scrolled into it, though it already had the row's height and layout agreed.
`v.height_of(id, h)` is the question with what the draw takes the height to be: the
first ask draws again only when layout made the node another height (by `height_units`, as a
list compares). `height_of_tests.blood`. In Blood.

## A hover change rebuilds only when an answer would change (`view.blood`, `step.blood`, `slab/memo.blood`)

One `is_hovered` or `hover_within` anywhere in a window made every change of what the pointer
is over a rebuild of the whole window: the header's tabs ask, so moving over the rows of a
diff, or scrolling them under a pointer at rest, drew everything again. A draw now keeps what
it asked and what it was told (`View.hover_asked`, 64 at most), and `View.hover_stale` says
whether the same questions, asked with the new hover over the declaration on show, would be
told otherwise. Only then is the frame rebuilt; else the hover styles are painted in the step
that found the change. `hovered()`, which gives the id out, and a replayed memoised region that
read hover keep the old rule. `hover_asked_tests.blood`. In Blood.

## A node asked about is looked for from the last one found (`Decl.find_from`; `slab/layout.blood`, `view.blood`)

What a draw asked of `View.rect_of` and `size_of` is answered, and checked against layout, by
finding each asked node in the declaration: `Decl.find`, a scan from the first node. A list
asks about every row it builds and its rows are among the last nodes declared, so a hundred
questions were a hundred walks over nearly the whole window, three times a frame.
`Decl.find_from(id, from)` looks from a node on and round to it, and the three loops
(`seed_rects`, `seed_own_rects`, `rects_stale`) start each search after the last node found:
ids asked in the order declared cost the way between them. Any order gives the same answers.
`find_from_tests.blood`. In Blood.

## A node whose handlers pass a pointer going over (`View.passes_hover`; `view.blood`, `step.blood`)

A node with `on_input` is offered every `Move` over it and the `Leave` after, and the only way
to ask a handler is to draw. A list that hears a wheel, a press and a key was drawn whole each
time the pointer came to rest on one of its rows with no handler of its own, and again when it
left, to be told "pass" both times. `v.passes_hover()`, said after the node's last `on_input`,
promises its handlers pass a `Move` while the node holds no press and every `Leave`: those two
go on to the next node with no draw (`InputDriver.skips_draw`, as for `View.watch`). So does the
`Move` that 0.0.21 offers each handler around the one under the pointer (`.Ancestor`). A captured
move, a press, a wheel and a key are asked as before, and an `on_input` declared later takes the
promise back. A mark keeps it beside `watch`'s in one byte (`Mark.passes`).
`passes_hover_tests.blood`. In Blood.

## What a probe declares of the node it asks (`View.asked_alone`; `view.blood`, `step.blood`)

A handler is a closure of the draw, so the toolkit asks one by drawing. 0.0.21's pruned draw
declares the containers on the way to the node and, of the node itself, only what the first pass
through its body reaches. Mrow's handlers read what their node's body worked out (a list's rows,
a field's lines), so here a probe declares the whole of the node asked: `View.probe_whole`, with
`probe_inside` letting every container inside it run. `v.asked_alone()`, said after a node's last
`on_input`, promises its handlers answer from the event and from what the draw had in hand before
the node was declared, and gives 0.0.21's draw back: the diff's list says it (`app/detail/kit_diff.blood`),
and a wheel over a big diff declares 24 nodes instead of about 1,300.

For a node that said so, 0.0.21's two reasons to draw everything are skipped (`begin_probe_draw`,
`alone`): a rebuild is pending and the hover has changed on nearly every frame of a scroll, and
neither can change an answer made from the event alone. Without that a wheel frame cost 17% more
than before the merge. A pruned draw that never comes to the node is still begun again with
nothing left out. An `on_input` declared after the saying takes it back, with `watch`'s and
`passes_hover`'s bits (`Mark.passes`). `asked_alone_tests.blood`; 0.0.21's own
`probe_prune_tests.blood` says `asked_alone()` after each handler it prunes for. In Blood.

## Every loop that pumps a window asks `skips_draw` (`window/core.blood`, `window/run.blood`, `app/runner.blood`)

`InputDriver.skips_draw` says a draw would only find a node whose handlers pass what they are
being asked (`View.watch`, `View.passes_hover`). Only `Scene.input_with` and a scripted replay
asked it; a real window still drew. `RouteDriver.skips_draw`, `RunDriver.skips_draw` and
`Runner.skips_draw` pass the answer up, the loops of `route_event*`, `poll_inputs*`, `run*` and
`Runner.next` leave the draw out when it is yes, and such a draw is never drawn again to measure
its text. In a window on the made-up big diff a pointer move went from 4.4M instructions to
1.9M. `passes_hover_tests.blood` routes a host's moves and counts the draws. In Blood.

## A node whose handlers pass a wheel (`View.passes_wheel`; `view.blood`, `step.blood`)

A wheel is offered first to the topmost node under the pointer with an `on_input`, and asking
it means drawing the window. A node that hears only a press (a file's header that opens a menu
at a right press) was drawn whole to say "pass" before the list under it was asked, for every
wheel that landed on it: one scrolled frame in eight on the made-up huge diff, 2.6M instructions
each. `v.passes_wheel()`, said after the node's last `on_input`, promises its handlers pass every
wheel: the wheel goes on to the next node with no draw (`InputDriver.skips_draw`), a pinch, a
press, a move and a key are asked as before, and an `on_input` declared later takes the promise
back (`Mark.passes`, with the others). 0.0.21 begins an unanswered pruned probe again with
nothing left out; a probe that was never drawn because its node passes is not begun again
(`step.blood`, `.AfterInputProbe`), which was one more draw for every turn of the wheel.
`passes_wheel_tests.blood`. In Blood.

## What 0.0.30 brought

Upstream 0.0.30 is a focused compiler/toolchain and standard-package point release with no
`std/` or `pkg/` signature changes and no changes to `pkg/ui`, `pkg/bgpu`, or `pkg/webgpu`.
It brings ownership/constant/staged-build fixes, stricter rejection of rebinding a lent local
while an inline slot borrow is live, `pkg/grammar` cumulative limits, `pkg/tar` ordered lookup,
`pkg/walk` linear brace scanning, `pkg/grpc` buffer compaction, and a Clang 18+ floor on
non-Windows AArch64. The local toolkit patches are unchanged; `workspace.blood` and
`package.lock` move to 0.0.30.

## What 0.0.29 brought

- **Wayland scale and colour emoji.** Upstream 0.0.29's fractional-scale/viewporter support,
  v6 preferred scale, bounded swapchain sizing, live X11 DPI refresh and BGRA8 colour-emoji
  fallback replace the local fractional-scale and colour-emoji patches. The local Linux text
  planner, fine metrics, line breaking, sRGB blending, Vulkan-only start, font/slot rules and
  pointer/keyboard/IME/primary-selection hooks are carried onto the upstream implementations.
- **Cursors and editing.** Upstream's `View.cursor`/`Scene.cursor` resolution and
  `Style.cursor` compatibility are merged, with the local field pointer selection, dictionary
  word cuts, IME clauses and selection look kept. Upstream's time-and-kind field undo grouping
  replaces the local pause-independent runs; `FieldChange.run` maps to `.Separate`. Upstream's
  multiline `View.editor`/`EditorSpec`/`FieldSelect`/`HostScroll` and editor chrome are adopted
  with the local field look, wheel pull, focus rings and cuts.
- **Vendored packages.** `pkg/tree_sitter` takes upstream's split `query_cursor` modules,
  predicates, folded query byte/root variants and zero-width error/reuse guards, keeping the local
  recovery engine (now stopping on a zero-width `SYM_ERROR` at EOF). `pkg/svg` takes upstream's
  deterministic sorted span index. `pkg/bgpu` is pinned to the same commit with patches under
  `tools/bgpu/`: the existing GLES u32 and bnaga README notes, plus
  `0001-lookup-store-missing-function-name-as-owned-str.patch` for Blood 0.0.29's scope-bound
  `std.ffi.CStr` in `Lookup.missing`.
- **Host calls and tests.** Upstream adds `set_traffic_light_inset` and `titlebar_insets`, so the
  raw service now has 65 extern symbols (62 host calls, the live relayout callback and the text
  planner's two addresses) while the generated header has 62 host calls. `pkg/ui` passes 1,924
  tests (2 Windows-only skips) and the app suite passes 1,876 on Linux. Adaptations: Linux text
  tests compile `plan_linux.c`, custom shell probes provide `ui_gpu_resize_px`, the kit field undo
  test follows upstream grouping, and the kit drag test sends a move before its press so the
  pointer is a mouse, not a touch.

## What 0.0.28 brought

- **Smooth discrete wheel scrolling.** Upstream 0.0.28 adds `pkg/motion/wheel.blood` (`WheelEase`,
  `WheelCurve`, `WheelDeltaKind`, `wheel_duration`, `on_grid_or_end`, `device_pixel`),
  `ui.Input.Wheel.notch`/`page`, `Ephemera.ScrollAt.wheel`/`wheel_last_ns`/`wheel_most`,
  `Ephemera.wheel_kind`, `scroll_wheel_notch`, `cancel_wheel_ease`, `advance_wheel_eases` and
  `finish_wheel_eases`, `Scene.prefer`/`step_finish_ops` hooks, and `UI_WHEEL_NOTCH`/`UI_WHEEL_PAGE`
  bits. The local 0.2 s notch spring in `pkg/ui/motion/wheel.blood` is dropped: toolkit scroll views
  use upstream `Ephemera` easing, while local `Wheel` keeps precise touchpad travel/coast/elastic
  pull and uses upstream `motion.WheelEase` for virtual-list ports. The local `wheel_pull` guard in
  `Ephemera.fit_scrolls` stays beside upstream's active-ease retargeting. Hosts carry the new bits:
  Mac `pack_wheel_mods`, Windows `shell_win.c` (also upstream's 100/3 pt lines and page flag),
  Linux `keys_linux.h`/`x11_linux.c` with the local value120/discrete/phased rules and 120 pt X11
  notches, and iOS's upstream scroll-momentum/resize-touch changes. `app/script.blood` carries
  `notch` through its wheel events; `app/wheel_tests.blood` and `app/detail/page_tests.blood` adapt
  to the fresh-frame anchor and upstream `scroll_of` target semantics.
- **Word boundaries.** Upstream 0.0.28's `edit_unit` (`std.text.is_alphanumeric`, UAX #29 `Prepend`
  clusters) is adopted with the local dictionary cuts and Chromium-style punctuation stops. The
  local one-symbol double-click special case is dropped so upstream's whole symbol-run selection is
  taken; the upstream new test is adapted for local punctuation stops and the local punctuation test
  expects `--`.
- **Tests.** `pkg/motion` and `pkg/ui` pass 1,866 tests with 2 Windows-only skips on Linux; the
  app suite passes 1,876. Adaptations: Linux wheel tests expect `UI_WHEEL_NOTCH` and local
  touchpad gain/Shift-sideways behavior; `edit_core_tests` covers upstream's Unicode/Prepend cases
  alongside local word stops; `gpu/paint_rect_tests` keeps the local wide-mark slide test beside
  upstream's helper refactor. `pkg/svg` and `pkg/tree_sitter` have no upstream changes in 0.0.28.

## What 0.0.27 brought

- **Field chrome and stops.** Upstream 0.0.27 centers a one-line field's selection and caret on the
  line height (`field_chrome_vspan`, `field_line_band`), retains measured `GlyphStop`s across frames
  (`slab/field_stops.blood`, `FieldStopHost`, `sync_field_stops`), and shares them with pointer hit
  tests. The local Rune selection look (`Scene.set_field_selection`), field click/drag/undo runs and
  IME clauses stay; `slab/field.blood` uses upstream `field_chrome_vspan` for the non-look geometry
  and keeps the local look line/caret geometry on top, with the local hit path reading retained
  stops. `field/offsets.blood` takes upstream's generic `TextSystem` bidi measurement and local
  `sync_field_words_in`/Linux word probe stay. `field_selection_look_tests` expects the new
  line-height non-look selection block (16 pt); local multi-click selection is accounted for in the
  adapted `ime_roundtrip_tests` click timing.
- **Input and window.** Upstream's stale `Input.Tick` rejection, `poll_window` active-tick
  preservation, wheel/pan passing to enclosing `on_input` handlers, and `ProbeRole.Wheel` index/owner
  walk are merged with the local `pick_turn_below`, `port_turn`, pinch and `wheel_at` turn logic.
  Local field click metadata now uses the normalized input timestamp (fixing repeat-click timing
  with defaulted `InputMeta`). Upstream's native alert API (`Window.show_alert`,
  `blood_ui_show_alert`, `UI_EV_ALERT`/`ui.EV_ALERT`) is adopted; local `EV_PINCH`, `EV_SIGHT`,
  `EV_STANDS` and `EV_PLACE` move to 22–25 after `UI_EV_ALERT=21` in `ui_host_abi.h` and
  `window/core.blood`. Local extended `UI_A11Y_ROLE_*` numbering (including `RADIO=21`, `IMAGE=12`)
  stays; the raw service now has 63 extern symbols (60 host calls, the live relayout callback and
  the two planner addresses) while the generated header keeps the 60 host calls.
- **GPU and text.** Upstream `RUN_OVERLAY`/`RUN_SIZE_UNITS_PER_PT`/`TextRun.size_pt`/
  `IconRun.size_pt` replace local bit literals; `ui_clips.h`'s shared wrapped-text/vclip helpers are
  merged into local `linux/text_linux.c`, keeping the local `line_base`/`emit_line`/fine-metrics and
  `MAX_LINES` paths. Local dynamic Linux buffers and quick-start stay beside `UI_MAX_IMAGES=1024`.
  Upstream Scroll/List layout border inset is adopted.
- **Mac host.** Upstream `-kern` (`disable_kern`), font-id attribute cache, offscreen glyph-atlas
  overflow retry/counters, bundle app-name/LSUIElement policy, alert sheets, wrapped RTL alignment
  and test helpers are merged with the local custom host (`desk_mac.m`, own menu bar, `track=`,
  `#oblique`, `wght`, glyph atlas, key symbols, callbacks). Local `FaceMeta` carries `disable_kern`;
  local colour handling stays. Upstream moved `build-shaders.sh` and `build-metallib.sh` to
  non-vendored `apps/bdev/ui`; local shader-parity tests now point at the external tool and local
  helper builds include `desk_mac.m`/UserNotifications. The embedded local metallib and source hash
  stay local.
- **Tests.** `pkg/ui` passes 1,795 tests with 2 Windows-only skips on Linux. Adaptations for local
  patches: `field_offsets_tests` skips the non-vendored Android source; `mac_smoke_tests` drops
  deleted script checks; `rounded_clip_tests` notes external shader parity; `simple_field_tests`
  keeps the local P1-2b field control identity and control-character preedit normalization;
  `window_host_tests` checks 63 raw service symbols and 60 generated host symbols.

## What 0.0.26 brought

- **Dropped local patches now covered upstream.** `View.describe_label` replaces `View.name`, and
  upstream's `View.describe_switch` accepts any control instead of only a `button_box`. The new
  `ui.InputMask`, `View.on_input_masked` and `View.on_right_click` are adopted; the local
  multi-handler `on_input` keeps passing an event through same-node handlers on `.Pass` while sharing
  the one input mark and its mask. Upstream's `sem.blood`, root `memo.blood` and root `reserve.blood`
  splits are carried over, with the local probe-memo helpers and reserve optimizations preserved.
- **Shown and routing.** Upstream's live-row `Shown` split, cards, field paints, ghost images,
  `InputDriver` masks/right-click/momentum paths, and `View.hover_stale`/`scene_hover_stale` local
  optimization are merged. The local leaving-layer paints/words/images/canvases/strokes, transforms,
  focus ring look, field pointer selection/undo runs, IME clauses, physical keys, file hover/drop,
  primary selection, fractional scale, sRGB blending, Vulkan-only/quick GPU start and host hooks stay.
- **Accessibility.** Upstream's `VisWalk`/`NodeVis`/`FrameSpan` visibility walker is adopted, with the
  local table/tab offscreen retention, `WAITING` flag conversion, extended `Role` enum and local
  semantics (`aria`, selection, speech, `pos`/`of`) kept. Local `Radio` is named `RadioButton` (same
  local wire number 21); upstream's `RadioButton`/`Image` additions use the local extended role
  numbering.
- **Wheel overscroll.** Upstream's `Ephemera.fit_scrolls` clamps resting scrolls after layout; a
  local `ScrollAt.wheel_pull`/`ScrollKind.WheelPull` flag keeps an active wheel pull past the edge
  until the wheel releases it, beside the local `list_residual` split.
- **Field descriptions.** Upstream's `field_text_span` last-mark precedence is kept, ignoring
  speech marks (`View.description`), so a description doesn't replace field text. Kit fields and
  settings use `View.describe_label`/`View.description`; the Done-days field keeps the `number, `
  description prefix its AT-SPI SpinButton mapping expects.
- **Linux chords.** Upstream 0.0.26's `linux_chord_sym` replaces the local US-position Ctrl fallback
  for Latin layouts; `linux_keys_tests.blood` expects the German Ctrl+; key as `k246` (ö) rather
  than `k59`.
- **Tests.** The 0.0.26 suite is vendored and adapted where local patches differ: local
  `View.transform` zoom and leaving layers, multi-handler `on_input`, primary selection, IME and
  Linux/Mac host probes; the Mac's embedded metallib still comes from local HEAD and is rebuilt by
  `blood-dev ui build-metallib` on a Mac.

## What 0.0.24 and 0.0.25 brought

- **Packages.** `pkg/ui`'s `ui.motion` types now come from the new vendored `pkg/motion`; `pkg/gpu`
  is vendored for `gpu.ResourceId` / `gpu.Fence`; `color` comes through the lockfile. The removed
  `pkg/ui/motion/{motion,spring,tokens}.blood` and `ui.motion.*` references were migrated to
  `motion.*`; `ui.render_plan.Texture`/`Fence` to `gpu.*`; `ui.srgb_u8_to_linear` to
  `color.from_srgb_u8`. `ui.linear_to_srgb_u8` is upstream's `color.to_srgb_u8(clamp01(v))` (the
  local table duplicate was dropped).
- **Accessibility.** Upstream's `MARK_*` mark kinds and `View.describe_{radio,image,live_polite,
  click_label,range,traversal,pane_title,locale}` / `View.request_a11y_focus` are taken, beside
  the local extended `Role` enum and `View.role`/`View.name`/`View.position` patches. Upstream's
  `Role.RadioButton` is mapped to the local `Role.Radio` (wire role 21); the local role numbering
  and `ui_host_abi.h` stay as they were, and Windows' UIA role table uses `UI_A11Y_ROLE_RADIO`.
- **GPU encode.** Upstream's `MARK_LOCALE` runs, band trace hooks, stretch clip reservation and
  `field_run_clip` are merged with the local leaving-layer paints/text/images, focus ring, zoom and
  `place_run` transform paths. `ClipIndex.ensure` keeps the local sized capacity.
- **Linux hosts.** `linux/wgpu_linux.c` keeps the local dynamic buffers/quick start and adopts
  upstream's adapter check and image-instance growth past 1,024 (the duplicate 1,024 cap is gone).
  `linux/wayland_linux.c` adopts upstream's clipboard read (`wl_clip_read_fd`,
  `wl_clip_flush_receive`, keeping the read alive past 50 ms slices) for the clipboard and primary
  selection; the local async writer, primary-selection protocol, fractional scale, gestures, IME
  and sleep hooks stay. `linux/shell_linux.c` keeps the local CJK word probe and adds upstream's
  `UI_FACE_WORDS` guard/`measure_key` masking. `linux/ui_linux.h` uses upstream's asm-free
  `.blood.deplibs`.
- **Mac host.** `mac/metal_mac.m` keeps the local colour-glyph path and takes upstream's glyph
  robustness fixes and test hooks (no colour-atlas path is vendored). `mac/shell_mac.m` takes
  upstream's left/right/middle button identity and quit Apple-event handler beside the local
  Native/pinch/back-forward/place/stands hooks. `mac/shaders.metal.inc` takes upstream's capped
  glass wash and frost-light removal; the local `shaders.metallib` binary and header are kept
  (rebuild on macOS after shader edits).
- **`pkg/svg`.** Upstream's deferred percentage `stroke-width` resolution at the stroke viewport
  and the tighter definition indexing (`DefIndexMode`, skipping self-closed non-stop elements) are
  ported into the local `svg.blood`; the local `props.blood` stores the percentage fraction in
  `RenderState` and resolves it with the shape's viewport. `pkg/tree_sitter` had only a manifest
  cleanup upstream; the local manifest stays.
- **Checks and tests.** The 0.0.24/25 migration was applied (`blood rewrite --to 0.0.24 --from
  0.0.23` reports no remaining changes), the workspace pins `0.0.25`, and the local `View.asked_alone`
  patch was added to the rewritten probe tests. Where 0.0.24's ownership rules reject a closure
  parameter passed beside a mutable view (`kit/fields.blood`, `kit/lists.blood`), the probe body
  was written with `open_row`/`open_list` and the list's wrapped message computed before `tell`.
  `pkg/webgpu/device.blood` gains the `wgpuInstanceEnumerateAdapters` export the Linux renderer now
  calls. New vendored tests `pkg/ui/scale_xy_tests.blood` and `pkg/ui/tokens/{kitty,pt64}_tests.blood`
  are included; `pkg/motion` and `pkg/gpu` tests are 37 and 32.
- **Patch audit.** Local patches that recent upstream releases already cover were dropped in favor
  of upstream: `ui.linear_to_srgb_u8` now uses `color.to_srgb_u8` (0.0.24's `pkg/color` LUT),
  `field_single_line` takes upstream's CR/LF/tab-to-space behavior (the local line-break stripping
  is gone), and Linux pointer presses use upstream's `push_point` (0.0.25's right/middle button
  identity) with the local Back/Forward bits only.

## What 0.0.23 brought

- **Linux text** (`c9c32818`, `e200bce7`; `linux/text_linux.c`). Taken: the reusable
  shaped-glyph scratch buffer grows past 4096 glyphs, the shape cache, the single-bin
  rule above 128 px, glyphs up to the 2048 px atlas bound, and the zoomed-size rules in
  `emit_glyph`. Merged with the local text plan, dynamic glyph map, 4096 wrapped lines,
  colour emoji atlas, quarter-pixel pens and whole-pixel face rules. `shape_planned`
  grows the upstream scratch before planning; the local `RestRun` cache is gone because
  0.0.23's run scale path covers it. `linux_shell_tests.blood` gained upstream's 4096+
  glyph and atlas-bound tests.
- **Text, fields and clipboard** (`0204624d`, `6b06c0b0`, `6915b7ce`, `2082d05e`,
  `c9bb6e7a`, `a0b239fd`, `ee8ac868`, `033f14b0`). Taken: focused text-field keys ahead
  of `View.key` shortcuts, clipboard read limits decoupled from field undo history,
  deferred clipboard reads, uniformly scaled text snapped at its resting origin, run
  clip bounds in screen space, full `Font` hashing, letter-spacing sanitising, and
  tall single-line field centring. Local `on_input` multi-handler delivery, `on_input`
  paste delivery, key-first shortcuts, caret probes and `sync_field_words_in` stay.
  `slab/field.blood` combines the upstream edit-key path with the local on_input paste
  path; `step.blood`'s `begin_key_or_defer_clipboard` takes the local `time_ns`.
- **Scale, overscroll and motion** (`e11726bf` and the `Style.scale`/anchor/rotation
  work; `view.blood`, `slab/transform.blood`, `routing/projection.blood`,
  `routing/overscroll.blood`, `window/core.blood`, `window/surface.blood`,
  `gpu/encode.blood`, `gpu/paint_text.blood`, `text/soft_breaks.blood`,
  `canvas.blood`). Taken upstream's `Style.scale`/`anchor_x`/`anchor_y`/rotation fields,
  overscroll stretch and fling absorption, soft line breaks, and the `scaled`/
  `tri_scaled` helpers. The local `View.transform`/`Presence`/`press_scale` layer stays;
  `place_run` lane 2 multiplies the local zoom by the upstream scale. The local
  duplicate `ui.canvas.scaled` is removed; upstream's `scaled(kx, ky)` (with arc radius
  handling) is used. `paint_text_tests.blood` calls the local `words`/`ghost_base`
  `emit_paint_texts_at` signature and fills the local `cut_left`/`cut_right` fields.
- **Linux and Mac hosts** (`3a3eaca8`, `1e4761bb`, `96f25dd0`, `b88ff093`, `1aa3fc0a`,
  `20aed077`). Taken: X11 display scale, grabbed focus changes and pointer leave, Wayland
  rotated display size and X11 cursor shapes, active light/dark theme clear on opaque
  Linux windows, pointer position before scrolling, macOS Edit menu actions and hiding
  the empty unified toolbar in full screen. The local Wayland fractional-scale, cursor,
  IME, primary-selection and sleep hooks stay; `mac/shell_mac.m` keeps the local
  Native/say/place/stands/sight hooks beside upstream's toolbar helpers, and
  `mac/metal_mac.m` uses upstream's natural-run scale path with the local font,
  blending, smoothing and `SetLine` changes.
- **Kit and engine** (`2a730de2`; `Ctx.dropped`, `FrameBuffers.is_live_valid`;
  `view.blood`, `step.blood`, `slab/`, `gpu/`, `a11y.blood`, `app/runner.blood`,
  `window/`). Taken: read-only `Ctx.dropped` and `FrameBuffers.is_live_valid`, upstream's
  probe/focus/hover/shortcut fixes, `escape_keeps_pointer_focus`, and the upstream test
  files added by 0.0.23 (`overscroll_tests.blood`, `overscroll_budget_tests.blood`,
  `clipboard_read_tests.blood`, `field_key_tests.blood`, `host_text_tests.blood`,
  `metrics_tests.blood`, `ui_tests.blood`). `AGENTS.md` keeps the local multi-handler
  `on_input` paragraph with upstream's new key-precedence order.
- **`pkg/svg` and `pkg/tree_sitter`** are documented in their own `PATCHES.md`; their
  upstream 0.0.23 fixes and regression tests are taken.

## What 0.0.22 brought

- **Deterministic Linux text width cache** (`9575c1ad`; `linux/wgpu_linux.c`). Taken: the width
  cache is keyed by a monotonic id on `MeasureRegFace` rather than the `UiText` address, with
  scale bits checked exactly. The local pending-family registration and body-slot (`face 0`)
  registration participate in the same ids, so `ui_measure_forget_widths` clears a window's
  registered faces by id; the local face-style, shared-face and text-plan paths stay. Added here: a
  window's own face that finds the 256 records full has no id, so `UiFaceStyle.registered` keeps its
  widths out of the cache. As it came, such windows took each other's widths. Its clamp
  check in `linux_shell_tests.blood` asks for 4 points (64) rather than 6 (96), matching the host.
- **macOS caret offsets in one pass** (`7780a5c9`; `mac/metal_mac.m`). Taken; the local Mac host
  keeps its font, blending, smoothing and `SetLine` changes.
- **Reuse measured text widths between frames** (`a1375e48`; `text/measure_cache.blood`). Taken
  beside the local cache room and caret-probe changes.
- **Bidi AN promotion fix** (`3138a1ac`; `tokens/bidi.blood`). Taken.
- **`priv` field reads enforced across packages** (`7cd02914`). The app's tests and `kit` use new
  public accessors (`SemTree.nodes_slice`, `SemTree.ids_slice`, `SemTree.name_bytes`,
  `View.last_closed_node`, `Store.said_messages`) instead of reaching into private fields; the
  gallery entry provides its services explicitly.
- **`View.platform_field`, `Document.text`, `SemTree.name_bytes`** (`89213875`/`9c54ac25` and
  docs); taken. Android's editor and accessibility work is not vendored, as before; the doc path
  updates in `AGENTS.md`, `editor.blood` and the other toolkit files are taken.

## What 0.0.21 brought that was changed or left out

- **A move reaches the handlers around the one under the pointer** (`bb9898c6`; `view.blood`,
  `step.blood`). Taken. `InputEvent.inner` is true for a `Move` that a handler inside the node was
  asked first, so a node that opens something under the pointer can tell its own ground from a
  control's on it (`kit/floats.blood`, `kit/tabs.blood`, `app/detail/parts.blood`).
- **Whose hover a move changes** (`routing/routes.blood`, `routing/authority.blood`).
  `collect_hover_path` climbed the tree from every control on screen for each pointer event, 2% of
  a scrolled frame. It first looks the control up among the keys of the hit node's ancestors
  (`owners_above`, `key_among`, 64 deep) and climbs only for one that is there.
- **A node's hover state** (`f8bd5f6f`; `routing/projection.blood`). 0.0.21 moved it into
  `resolve_hover_node`, which takes a `Style` by value and answers through `mut` parameters: 1.1%
  of a scrolled frame. `commit` and `sync_hover_effects` keep it in line, as before.
- **Modifiers belong to the container they close** (`f2abc060`). Taken; `app/ask/rows.blood` says
  its description inside the row it is for.
- **`Rev<T>`, `Stamp` and the checked `View.memo`** (`cf096555`). Taken as they are.
  `app/diagram_preview.blood` and `app/diagram_view.blood` use `begin_memo` and `end_memo`.
- **Room for a frame's drags and inputs** (`window/reserve.blood`). They are reserved as the
  occluded list is (`frame_occluded_cap`), not at the node count: a page of 1,300 nodes has a
  handful of each.
- **The GPU on Linux** (`linux/wgpu_linux.c`, `pkg/webgpu`). The quicker start above stays, with
  0.0.21's device limits, lost-device handling, shared instance, transparency, atlas retry,
  growing instance buffers and staged uploads in it. The staged uploads are no quicker than a
  queue write and hold 4 MB more of the GPU's memory (46.7 MB against 42.8 in a window on the
  made-up big diff); they stay because running out of memory in one then costs a frame its
  shapes, where a queue write lost the device. `pkg/webgpu` declares the seven calls those
  need (`wgpuAdapterGetLimits`, `wgpuDeviceGetLimits`, `wgpuDevicePushErrorScope`,
  `wgpuDevicePopErrorScope`, `wgpuBufferGetMappedRange`, `wgpuCommandEncoderCopyBufferToBuffer`,
  `wgpuCommandEncoderCopyBufferToTexture`).
- **Wayland and X11** (`linux/wayland_linux.c`, `linux/x11_linux.c`, `linux/shell_linux.c`).
  0.0.21's cursor shapes, pointer leaving, hide and show, Compose and modifiers replace the ones
  that were here. A key that breaks a dead-key sequence now types nothing (`linux_keys_tests.blood`, "dead
  broken").
- **A cache of shaped runs** (`af5e8be0`; `linux/text_linux.c`). Left out. HarfBuzz is 0.3 to
  1.5% of the samples of a scrolled frame here, so the cache would hold memory for nothing that
  can be measured. 0.0.21's two fixes to the file are in. A slot that falls back to slot 0 has
  that face matched before it is read (`get_font`), which was a mistake of the lazy matching
  under "Font startup and memory".
- **Colour emoji on the Mac** (`52118a04`; `mac/metal_mac.m`, `mac/shaders.metal.inc`). Left out.
  The host here already draws a colour glyph in its colours, from a texture of its own that the
  CPU writes, on Rune's subpixel steps; 0.0.21's atlas and pipeline would replace that with
  another way to the same picture, and the shaders are unchanged, so `shaders.metallib` is too.
- **A screen reader on Linux** (`linux/a11y_linux.c`). Not taken: see `kit/README.md`,
  "Accessibility".

## Looked at, not patched

- **Canvas caps (256 strokes, 128 triangles a canvas) and aliased triangle edges.** `kit` doesn't
  draw icons on a canvas: they are glyphs of an icon font, so they are antialiased and cost one
  glyph each. Charts stay well under the caps.
- **Custom SVG path icons.** Same answer: `kit/tools/icon_font.py` turns `icons.rs` into a font.
- **The host's own cache of measured widths (`MEASURE_WIDTH_CAP`, 1,024 strings of 96 bytes).** It
  sits under the Blood cache below and only saves shaping a string again once that one has let it
  go; a full one costs time, never a wrong width. A vendored test builds strings that share one of
  its slots, so its size stays.
- **Margins in the layout engine.** Padding and spacers below nought are taken as nought in some
  forty places of `slab/layout.blood`, and a margin would be a fifth pass's worth of change to all
  four. `kit.overhang` gets the same picture from what the engine already does (a fixed-size
  child of a smaller fixed parent stands over the edge its parent sets it at).
- **AT-SPI.** See `kit/README.md`, "Accessibility".

## The Mac's host (`mac/`)

It is there to answer what the app asks of the Linux host. "macOS" in `README.md` of `apps/blood` says what has been
tried on a Mac.

- `shell_mac.m`: the calls the app names in its own services (`Native`, `app/platform.blood`), which
  only Linux had; three ways to open a window; pinches and a mouse's back and forward buttons; the
  traffic lights where the Rust app puts them; a wait that any thread can end (`ui_shell_wake`); and
  the hardware key code on typed text as on keys. Upstream 0.0.25's button identity and drag-owner
  tracking for left, right and middle presses and its Apple-event quit handler are taken, beside
  the local back/forward, pinch and `left_press` window-move hooks. The screen's measures are kept
  for a second: every picture asks, and AppKit works them out each time. The first picture goes to
  the window server in the transaction that shows the window, where it had one of its own, 15 ms.
- `metal_mac.m`: a body face the app brings (slot 0), a file's weights and optical size, `#oblique`,
  `track=`, text under 6 points, caret and word probes, and one read of a file many slots share.
  Glyphs sit on Rune's subpixel steps and carry CoreGraphics' own smoothing for how light the ink is.
  A colour glyph has a texture of its own (upstream 0.0.25's colour atlas is left out, as before).
  0.0.25's robustness fixes are in: `measure_key_face` masks the feature bits, a failed glyph is
  not cached as `GLYPH_FALLBACK`, dedicated large-glyph slots are reclaimed only when stale, and
  allocation/scratch failures retry once per frame. `blend: srgb` draws to `BGRA8Unorm` and
  dithers.
  A line drawn again at the same x and lightness has its glyphs copied and moved down the page
  (`SetLine`), and a font's measures are read once. The CPU writes letters and pictures into the
  atlases: a frame with a blit encoder in it has Metal's driver set 40 MB aside, for a second and more
  after the last one. Only a picture atlas that grows is still copied by the GPU. The window has two
  drawables, 21 MB each at 1,470 × 923 points, and a third once pictures follow one another
  (`hold_drawables`).
  Signs the app's font has no picture for (⌘, ⇧, ⌫) come from the system's, as Rune's do.
- `shaders.metal.inc` follows `linux/shaders.wgsl.inc` for the same, and `blood-dev ui build-metallib` builds
  `shaders.metallib` from it. `quad_vs` cuts a quad to its clip: a row of a diff draws its piece of a
  card 4,096 points tall, and each row used to visit every pixel of the window, 50 ms of GPU a frame.
  The inside of a plain rectangle is only its fill, and `quad_fs` stops there. The pictures are the
  same to the byte. `linux/shaders.wgsl.inc` does both. Its fragments take their place from the quad
  and not from the pixel, so a quad whose visible piece holds a rounded corner, or ends on a pixel's
  centre, isn't cut there. One picture of `big-diff` drawn by lavapipe is 9.8 billion instructions
  of the whole process instead of 42.3, and of the queue 5.1 instead of 5.9.
- `a11y_mac.m`: AppKit's role, subrole and value for each of the roles above. The tree is a plain C
  table, and a node gets its AppKit element when a reader asks for it, answered from the table as it
  is then. An element for every node, brought up to date with each picture, was a tenth of the
  window's thread while a large diff scrolled with nobody reading. A change of focus is always told;
  titles, values and layout only once something has asked.
- `desk_mac.m`: `desktop.Mac.warm` has another thread read the first picture's font files while AppKit
  starts (`ui_metal_warm_face`), and the rest is what `desktop.Mac` asks for, which is no part of the toolkit but has to live on
  AppKit's thread.

The macOS halves of `mac_shell_tests`, `mac_smoke_tests`, `mac_display_link_tests`, `round21_*` and
`window_host_tests` link the host's files by name, so they name `desk_mac.m` too.

Two of 0.0.21's checks of the face it now gives an unbound monospace slot (SF Mono) say what this
host doesn't do. `smoke_mac.m`'s `verify_system_mono` no longer asks that ⇧⏎ be two cells wide: ⇧
is the system font's here. `mac_smoke_tests`, "RUN_TRIM_CAP", lets a line's ink be 2 pixels off
centre where it let 1: the line is on the same rows as 0.0.21 puts it, and the row above its caps
carries 172 of 255 of ink under this host's smoothing where 0.0.21's has 10, which the test reads
as the line's edge. On a Mac the merged tree passes 1,524 of `pkg/ui`'s 1,525; the one that
fails, `theme_scope_tests` "ThemeScopeStack handles nesting…", fails the same way before the merge.

## The tests

0.0.23's new tests are vendored and adapted where local patches differ: `host_text_tests.blood`
expects the local `HostText.strings` room on a live window; `field_key_tests.blood` counts the local
`InputKind.Paste` delivery for `on_input` clipboard hooks; `linux_shell_tests.blood`'s two new
`text_linux.c` tests also compile `plan_linux.c`, the theme probe stubs the local precreate hooks,
the pointer-entry probe passes a real surface, the X11 wheel test expects the local horizontal
buttons 6/7 and the Wayland probe flushes local pointer frames (including the gesture-cancel event
on leave), and the adopt test keeps the local no-AT-SPI ordering. The local `View.transform` zoom
and upstream `Style.scale` both feed `place_run`; `paint_rect.blood` keeps the local `wide` mark
width while scaling, and `emit_tri_at` guards `decl.clips_children` by style length for tests with
empty `decl.id`.

`tools/test.sh pkg/ui` runs the vendored suite (plain `blood test` can't link or load it here; the
script says why). It passes on Linux: 1,634 of 1,634 (letter spacing, the finer advances and small text
are checked from `kit`, against Rune's own numbers), nine of them the planner's own (`text_plan_tests.blood`),
one the blend mode's (`blend_srgb_tests.blood`), five the pointer's shape and the copy
(`style_cursor_tests.blood`), two the measure cache's room (`measure_room_tests.blood`) and three
a control's role (`role_tests.blood`). The 0.0.23 suite adds `overscroll_tests.blood`,
`overscroll_budget_tests.blood`, `clipboard_read_tests.blood`, `field_key_tests.blood`,
`host_text_tests.blood`, `metrics_tests.blood` and `ui_tests.blood`. The 0.0.24/25 suite is vendored
and adapted where local patches differ: the rewritten `probe_prune_tests.blood` keeps the local
`asked_alone()` calls and marks its two stale cases `stale: true`; `linux_shell_tests.blood`'s
pointer-button test expects the local back/forward `UI_BUTTON_*` bits and upstream-style
`push_point` with `which << UI_BUTTON_SHIFT`, its clipboard test compiles the local async sender
outside the extracted slice, and `field_offsets_tests` expects the local Linux `ui_text_stops` path;
`text_field_tests` keeps the local word-forward step off macOS; the three shell tests expect
`UI_BUTTON_MASK == 0x00070000u`;
`role_tests.blood`/`ui_host_abi.h` keep the local role numbering and `win/uia_win.c` uses
`UI_A11Y_ROLE_RADIO`; `smoke_mac.m` keeps the local colour-glyph path (no colour-atlas failure
case). `pkg/svg` passes 121 of 121, `pkg/tree_sitter` 67 of 67, `pkg/ui/tokens` 70 of 70, `pkg/abi`
110 of 110 and the app 1,876 of 1,876. One in `linux_shell_tests.blood` is the picture on the
clipboard: a socket pair for the compositor and pipes for the readers, against the host's own C.
Another is the primary selection, the same way: what is claimed and refused, another program's
selection written to the socket as the wire has it and read from a thread that plays its owner, an
owner that never writes, and a compositor without the protocol. Four more are the scene's part of
it (`primary_selection_tests.blood`).
Three vendored tests changed for the planner: the two that compile `text_linux.c` by itself also
compile `plan_linux.c`, and the header test counts 63 symbols in the raw service (the 60, the live
relayout callback and the planner's two addresses) while the generated header still holds 60. Five tests failed on Linux before the kit's patches. Each was either the host
being wrong, which is fixed, or a test asking for something no Linux machine has, which is changed
and says so where it was changed:

| Test | What it was | What changed |
|---|---|---|
| `round21_field_tests`, "end-to-end View.field IME" | **Host.** `blood_ui_set_ime_cursor` refused a headless window, so the caret was offered again every frame. | The host takes it ("Typing through an input method", above). |
| `rounded_clip_tests`, `rounded_clip_abi_nested_hit_and_metal` | **Host.** An offscreen frame was cleared to the dark backing a window on screen gets, so `read_pixels` and a saved PNG held that colour wherever nothing was drawn; the Mac's start clear. | `wgpu_linux.c` clears an offscreen frame to transparent. A window on screen keeps its backing. |
| `engine_layout_tests`, "a host change invalidates cached measurements" | **Both.** It registers "Menlo" and "Helvetica", which are on every Mac and no Linux machine. The names Linux can promise are Fontconfig's generic families, and the host refused those for a slot (while its measurer already took them for a one-off measure). | The host takes `sans-serif`, `serif`, `monospace` and `system-ui` for a slot, in the shaper and the measurer (`text_linux.c`, `wgpu_linux.c`). The test asks for the Mac's two on a Mac and the generic two elsewhere. |
| `s_tier_layout_tests`, "P0-2 theme-bold" | **Test.** It expects twelve bold Ws to be wider than twelve regular ones. In Arial, and so in the Liberation Sans a Linux machine answers for sans-serif, W is the same width in both. The host does use the bold face. | The test's text is "Billing title fill", wider in bold in every family. |
| `mac_shell_tests`, "macOS shell syncs NSWindow appearance" | **Test.** It asserts `set_glass` succeeds; glass behind a window is the Mac's (`CAP_GLASS`). | The test expects `set_glass` to answer what `CAP_GLASS` says. |

One more says more than it did. `simple_field_tests`, "P1-2b", expected the field in a box that became
a scroller to come back as a new control and be focused again; it's the same control now and typing
goes on ("A control inside something that becomes a control", above).

The sizing test in `linux_shell_tests.blood` expects type to go down to 4 points, as the host now does.

`pkg/ui/linux_shell_tests.blood` compiles the Linux host with `-Wall -Wextra -Wshadow -Werror` and
links it with a fixed list of files; it passes (60 of 60), which is why new protocol code is
included from `wayland_linux.c`.

Tests the move to 0.0.21 changed: its own `probe_prune_tests.blood` says `asked_alone()` wherever
it expects a pruned draw, and its two tests of a stale tree ask a node that didn't say it;
`linux_keys_tests.blood` expects a broken dead-key sequence to type nothing; and the two Mac
checks under "The Mac's host". Two are new: in `asked_alone_tests.blood`, a pending rebuild doesn't
widen the draw that asks a node alone, and in `passes_wheel_tests.blood`, a wheel a node passes
isn't asked of it a second time.
