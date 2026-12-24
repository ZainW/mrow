# Mrow's frame

`app` is the `mrow` package: the window frame, screens, scenes and platform layer, built on `kit`
and `data`. Each screen module has a `Msg` enum, `on(mut app, move m, mut fx)` and
`view(app, layout, mut v)`. `mrow.Msg` in [msg.blood](msg.blood) wraps each module's message with a
window id, and `mrow.on` dispatches. What a handler did with `tx` in Rust goes on `mrow.Fx` in
[fx.blood](fx.blood), which [run.blood](run.blood) applies after the turn. A view only reads. Frame
widths are computed once in [layout.blood](layout.blood): `layout.card_width`, `sidebar`, `ask` and
`compact`.

## Frame

| File | Holds |
|---|---|
| [app.blood](app.blood) | `App`, `Seat`, settings draft, request edit, drafts and review proposals |
| [main.blood](main.blood) | flags, headless capture and the entry point |
| [run.blood](run.blood) | the window loop, workers, effects and the window shell |
| [poll.blood](poll.blood) | one turn: `store.poll`, the Ask turn, drafts, panels and windows |
| [actions.blood](actions.blood) | the command table, keys, menus and `dispatch` |
| [mod.blood](mod.blood) | header, panes, frame and open screens |
| [windows.blood](windows.blood) | review windows: `Seat`, `Stage`, `each` and command routing |
| [scenes.blood](scenes.blood), [scenes/apply.blood](scenes/apply.blood) | fictional scenes and their setup |
| [fixtures.blood](fixtures.blood) | fictional queue, diffs, threads and chats |
| [platform.blood](platform.blood), [atspi/](atspi/) | desktop events, folder picks, clipboard and the Linux AT-SPI bridge |
| [blink.blood](blink.blood), [nest.blood](nest.blood), [rest.blood](rest.blood) | caret blink, the windows' sleep and memory return |

Read requests from `app.store.item(id)` and keep the id or version in state. `Store.select` sets
`into_view` so the queue scrolls the selected row into view; `Store.select_here` leaves the queue
where it is, for a press on what already shows the request. Work a turn does for the request on
screen runs once per open window through `mrow.windows.each`. State that is one-per-window belongs
in `windows::Stage`; state keyed by request stays on `App`.

The frame draws the open sheets and panels: sheets use `kit.sheet` or `kit.sheet_edge`, and panels
`kit.panel`. Controls send `.Frame(window, .Command(cmd))` for a command and `.Frame(window, .Tip(act))`
for a tooltip. `mrow.actions.keys_for`, `keys_label` and `caps` format shortcuts from `app.mac_keys`;
`writes_mac_keys` in [platform.blood](platform.blood) sets it.

## A review's page

A tab of a review is one virtual list of rows. `Row` in [detail/row.blood](detail/row.blood) says
which rows there are. It holds places (a file, a line, a thread by index) and never text, so a page
of tens of thousands copies nothing. `Page` in [detail/page.blood](detail/page.blood) holds a
request's rows and what was worked out for them. `detail.settle` in [detail.blood](detail.blood)
works them out again after a turn, and only when `Inputs` changed. A view only reads the page.

- Draw a row in its module with `(app, page, mut v, at, <its places>)` at `at.width` wide. Read files
  with `files_of(app, page)` and threads with `threads_of(app, page)`; they borrow from the store.
- Give the row's height before layout with `estimate` in [detail/draw.blood](detail/draw.blood).
  Layout corrects what is on screen; a wrong estimate makes the scrollbar jump.
- Anything that changes which rows there are belongs in `Inputs`.
- Move the reader with `go(mut app, mut fx, jump)` in [detail/nav.blood](detail/nav.blood), which Go
  Back remembers. `land` puts a row at a place under the top of its tab. Both work before the rows
  are built.
- `Spy` says where the reader is; layout keeps it true (`laid`).
- Only [detail/list.blood](detail/list.blood) touches the toolkit's virtual list.
- [detail/walk.blood](detail/walk.blood) sends Tab past the built rows and hands the keyboard to a
  file's head when its rows fold from under it.

| File in `detail/` | Draws or decides |
|---|---|
| `bar`, `head`, `listing`, `file` | the review bar; Overview rows; the file list; a file's header, lines and gaps |
| `moved`, `since`, `hunks`, `history`, `destination` | the pinned strip, Since your review, the hunk under the keys, Go Back, waiting jumps |
| `threads`, `composer`, `outbox`, `unplaced` | `.Thread` and what hangs under a line, `.Composer`, the review panel, comments with no line |
| `files`, `filter`, `guide`, `commits`, `exports`, `ranges`, `find`, `kit_diff` | the rows and hooks each names; `kit_diff` is the diff viewer, over `kit/diff` |
| `image_diff`, `../pipeline.blood` | changed pictures and a request's pipeline |

## Scenes

`mrow.scenes.names()` lists the scenes in Rune's order. `prepare` in [scenes.blood](scenes.blood)
applies a scene and returns `.Ready` or `.Unknown`; an unknown name exits 2. The empty name captures
the frame. `setup(name, now)` builds a `mrow.scenes.Setup` for a test and `setup_in(name, now, zone)`
takes a zone (UTC by default). [scenes/apply.blood](scenes/apply.blood) moves a `Setup` into `App`,
including pending jumps, comments and a second window. `--list-windows` prints the scene's window
keys. Offline scenes honour `MROW_SCENE_THEME`, `MROW_SCENE_KEYS=mac` and
`MROW_SCENE_REDUCED_MOTION=1`.

Run `tools/test.sh app` to check the scene registry and the fixture digests in
[fixtures_tests.blood](fixtures_tests.blood).
