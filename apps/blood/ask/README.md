# ask

`ask` is the Ask chat: the store on the window thread, jobs for checkouts and agent launches, the
runner that talks to coding agents, and the context, citations and review proposals. The Rust source
is `apps/desktop/src/data/ask`; `app/ask.blood` and `app/ask/` draw the pane.

## Store and workers

Keep one `ask.AskStore` on the window thread: `AskStore.new(prefs, home, offline)`, with `offline =
true` for scenes. Times are fractional Unix seconds: `ask.unix_seconds(now)` from a `data.Date`.

`ask.with_workers { workers => ... }` forks `Workers.prepare` (`work` in `jobs.blood`) and
`Workers.serve` (`Runner.serve`), providing `std.tasks.Tasks`, `Runner`, `Wake`, `std.sys.Fs`,
`std.sys.Env`, `std.sys.Process` and `std.sys.Random`. The app in `app/run.blood` starts
`chat.prepare()` and `chat.serve()` when Ask first has work, with `ask.Live` and `ask.Exits`.

- `work` runs each job on a fork with an environment snapshot and a mutex-protected `Discovery`. Jobs
  find or check out a workspace, prepare an agent launch, or attach to a shared process.
- `ask.Live` (`runner.blood`) waits with one `std.sys.Poll` poller for every session: pipes for
  stdin, stdout and stderr, plus a pidfd on Linux (`pidfd_open`; Linux 5.3+ and glibc 2.36+) or a
  kqueue on macOS. `ask.Exits` declares those calls. Cursor and opencode share one process per
  agent; Claude and pi have one process per session. The runner kills each remaining process group
  (`kill(-pid, 9)`) and reaps the child when a session ends or the loop shuts down. Each Git command
  has a one-minute timeout. `Wake.notify()` wakes the window without waiting for it.

`Workers.drain` takes up to 128 results from each channel and returns whether there is more.
`Workers.dispatch` sends queued requests and jobs; `false` means a channel closed.

## A turn in the app

1. `chat.drain(mut app.ask, ask.unix_seconds(app.wall))` takes answers and events; if it returns
   `true`, wake the window for another turn.
2. `app.ask.settings(app.store.prefs)` runs every poll, even when Ask is hidden. Turning editing off
   revokes retained permissions and resets editing chats; a changed command applies to the next
   launch.
3. `app.ask.prepare(item, mine)` runs when opening a review or when ownership changes. Read
   `app.ask.chat(id)` and `app.ask.chat_mut(id) { mut c => ... }` for the draft and attachment.
   `ask`, `steer`, `stop`, `retry` and `new_chat` act on the request id.
4. `app.ask.take_detail_requests()` names reviews whose details a pending question needs; the review
   store loads them. Call `app.ask.poll(id, item, files, threads, settled, now)` for every pending
   chat, including those off screen. Pass the borrowed request in `Some` or `None` and the loaded
   lists (empty on a failed load, with `settled` true); schedule the earliest deadline it returns.
   The first question waits up to 20 seconds for details.
5. `app.ask.notices` holds messages for the window's store. `chat.dispatch(mut app.ask)` runs after
   every turn. `app.ask.save(mut app.store.prefs)?` returns whether preferences changed; mark them
   with `store.settings_changed()`.

Use `choose_agent`, `choose_model` and `choose_effort` to change selections. `load_models` refreshes
the catalog after a day or on demand. Read `roster(agent)` for choices and `catalog(agent)` for
loading and errors. `declined(agent)` counts refused permission requests.

## Context, citations and proposals

`ask.context.build` supplies the description, diff and threads, leaves system and pending notes out,
and says how many are pending. For **Check my review**, set `Chat.attachment` from
`ask.review.attachment` and put `ask.review.CHECK_REVIEW` in `Chat.draft`. `ask.proposals.split`
returns text and comment drafts; only the review UI submits a draft.

Create `ask.citations.Cache.new()` once per reader. The pane calls `cache.expand(text, checkout)` on
the window thread, so a slow read can block the window. A relative path needs a checkout; absolute
paths work without one. Reads follow links and can leave the checkout. The cache keeps contents and
failed reads by full path. Each citation shows up to 400 lines from a file reporting fewer than
2,000,000 bytes; the metadata check lets a pipe or device return more.

## Drawing the pane

`mrow.ask.settle` prepares visible answers and copy actions before drawing; `mrow.ask.laid` measures
after layout and keeps the last line in view until the reader scrolls away. The clone button pushes a
`desktop.Pick`; the chosen folder goes to `mrow.ask.folder_chosen`, which calls `ask.choose_folder`
and starts a new chat. The pane lives in `app/ask.blood` and `app/ask/`: `rows.blood` owns the
`kit.Rows` list, `walk.blood` continues Tab traversal past built rows, `answers.blood` prepares
Markdown and Copy/Comment actions, `composer.blood` sends menu choices, and `bench.blood` replays a
fictional chat without an agent.

## Permissions and read-only

Agent launches point `gh` and `glab` at a signed-out config directory and override their token
variables. Ask has no posting API. In normal mode agents inherit Git and SSH settings, including
`SSH_AUTH_SOCK`; an editing agent can run shell commands as the desktop user, so enable editing only
for trusted agents and checkouts. With `MROW_READ_ONLY=1` or `--read-only`, only Claude and pi can
launch: Ask limits them to reading, removes SSH agent access and disables Git transports. Cursor and
opencode can run tools outside Mrow's control, so the menu omits them and the launcher refuses them.

Leave `MROW_ACP_LOG` unset unless you need the raw protocol: it includes private prompts and replies.
Choose a path in a private directory. The first launch truncates the file, new files use mode `0666`
subject to the umask, and all agents write to the same trace.

## Differences from Rust

- Blood routes updates by client and chat generation; Rust indexes session IDs globally. Blood
  serializes initial model and effort settings through the window loop, so concurrent picker changes
  and refreshes can interleave differently.
- `data.paths` uses `mrow-blood` for storage. The caller owns the citation cache and saves changed
  preferences; the app supplies the wake callback, review data and timestamps.
- `std.sys.Command` environment values are UTF-8 strings, so invalid UTF-8 entries cannot be
  forwarded, and OS error text can differ. A failed UUID request reports an error where Rust falls
  back to the clock and process id.
- Wording differs in a few failures: a missing process ends a pending turn with Try Again; a change
  to an ended private session says the choice applies to the next chat; a missing session during
  configuration says the agent isn't running; unknown setting IDs name the agent and setting; a
  malformed pi model asks for `provider/model`; a rejected setting carries the agent's reason, in a
  chat note while a question waits and as a window message otherwise.

## Test

```sh
tools/test.sh ask
tools/test.sh app/ask
```

`workers_tests.blood` drives the window loop with a scripted `Runner` and with `Live`;
`runner_tests.blood` runs local shell scripts. Git tests use temporary clones and bare local
remotes. `lifecycle_tests.blood` checks protocol transitions with a two-slot FIFO and weak fairness
for delivery and exit. `shared_tests.blood` runs two sessions through `ask.Client`, including a
stale exit after restart.
