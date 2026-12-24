# data

Mrow's models, settings, forge CLIs, jobs and store. The Rust source in `apps/desktop/src/data`
says what each part does; this says where it is here and what to plug in.

## Where things are

| Need | Here |
|---|---|
| Shared models (`models.rs`) | `data.MergeRequest`, `data.Discussion` and the rest in `models.blood` |
| Diffs and gaps | `data.DiffLine`, `data.diff.gaps` in `diff.blood` |
| Settings | `data.Prefs`, `data.prefs.load` and `save` |
| Time | `data.Date` (UTC milliseconds) in `date.blood`; zones in `data.local_zone()` |
| Asking a forge | methods on `data.Forge` in `forge.blood` |
| Running `glab` and `gh` | `data.Cli`, and the functions of `data.cli` |
| Work off the UI thread | `data.Job`, `data.run_job`, `data.Landed` in `jobs.blood` |
| The store (`store.rs`) | `data.Store` in `store.blood`, its parts in `store/` |
| A review's refusals in words | `data.review` |

Shared types live directly in `data`; the rest of a Rust module is in `data.<module>`.

## Names that changed

- `models::Job` (a pipeline's job) is `data.CiJob`; `data.Job` is work for a worker.
- `MergeRequest::is` is `has_key`, `cli()` is `tool()`, `kind()` is the field `forge`.
- `reviewers::scope` is `data.reviewers.scope_of(item, prefs)`; `scope` is a word of Blood's.
- `Enum::ALL` is a const: `FORGES`, `VERDICTS`, `DIFF_MODES`, `data.inbox.KINDS`.
- `BTreeSet<String>` is `data.Names`, sorted and without repeats, so files come out the same.
- Rust tuples are structs: `Diffs`, `Threads`, `CommitList`, `CommitFiles`, `Written`, `Drafted`.

## No globals

Settings are the store's. A function that needs one takes `prefs`, or `prefs.tools()` for the CLIs'
paths and hosts. Time is passed as `now`, and the zone as `zone`; load it once with
`data.local_zone()`. Spans are `i64` milliseconds (`data.HOUR_MS`); days are `i64` day numbers
(`Date.local_day`). Failures are `data.Failed`, whose `message` is what the user reads.

## Adding a forge call

1. Write `data.gitlab.<name>` and `data.github.<name>` with the same parameters,
   `needs { data.Asking }` and `fails { data.Failed }`.
2. Add `data.Forge.<name>` to `forge.blood`, which picks between them.
3. If it is new work, add a `Job` and a `Landed` variant and an arm in `run_job`. The compiler then
   points at the store's `land`.

`data.Asking` is `Cli`, `std.tasks.Tasks` and `std.sys.Clock`. Every forge function has that same
row, so porting one does not change `forge.blood`. Talk to a tool through `data.cli`: `api_json`,
`send`, `graphql`, `graphql_sparing` (for fields an older host may lack), `paged_rest`, `pages`.

## Updates

`data.update.Updater` runs nothing. When `poll` or `check_now` says `start`, push `Job.FindUpdate`.
Give what lands to `found`, push `Job.FetchUpdate` for its `fetch`, and give what comes of that to
`fetched`. At launch call `running_exe`, `await_previous`, then `sweep`.

`tools/embed.sh` writes `embedded.blood` (the version, the update key, `releases.json`) from the Rust
app's files. Run it after any of them changes; `embedded_tests.blood` fails when they differ.

Published builds update from `releases/download/blood-experimental`, never from `releases/latest`,
which is the Rust app's. A version is compared number by number, then by the build after its dash:
0.7.1, 0.7.1-1, 0.7.1-2, 0.7.2-1. `MROW_BUILD` sets the build when packaging, and each publish has
to raise it: a build with the same name as the last one is nothing new to a copy that has it.

## The store

`data.Store` is a plain value on the UI thread. It does no I/O: what it wants done goes in
`store.jobs`, and what came of it comes back through `store.land`.

- **A turn.** `store.land(landed, now)` for each answer, then `store.poll(now)` once, then take
  `store.jobs`. `poll` returns `Polled { changed, effects }`: the Dock badge, notifications and when
  to wake. Call it at `effects.wake_at` too. Take messages with `store.take_said()`.
- **A launch.** `Store.new(prefs, zone)`, then `store.restore(disk, saved, now)` with the saved queue
  and detail cache. Call `store.refresh()` to ask the forges for queues. The loop runs the jobs and
  lands the answers.
- **Reading a request.** A list is `Place`s, and `store.at(place)` lends the request. A `Place` is
  good until the store next changes: keep an id across turns and find it with `store.item(id)`.
- **What's loaded.** `store.files(id)` and `store.threads(id)` lend what is there. The maps (`diffs`,
  `discussions`, `commits`, `ci_jobs`, `job_logs`) say `Loading` and `Failed` too. A view that keeps
  something made from them compares `files_version` or `threads_version`, never the contents.
  `JobLog.reading` is a new number for every log that lands.
- **A box that waits.** `comment`, `comment_on_line`, `reply`, `submit_review`, `edit_request`,
  `hold`, `hold_reply`, `hold_on_line`, `edit_draft`, `edit_note` and `delete_note` give a ticket;
  `store.finished` has it, with whether it went through, once the forge has answered.
- **Settings.** Change `store.prefs`, then call `store.settings_changed()`. The next `poll` pushes
  one `SavePrefs`.

Other names that differ from Rust: `ci_jobs` (`jobs`), `people_found` (`people`),
`slowdown_ends`; `tick_jobs` gives `Ticked`. The closures of an action are data: `Change`,
`ThreadChange`.

`store/races_tests.blood` checks the store against every order its answers can land in, within
bounds. Its `it catches` tests plant faults and check that the model finds them.

## The loop's side

The store pushes a `Job`. The loop wraps it in an `Errand` with `store.prefs.tools()`, sends it to a
worker, and gives the `Landed` that comes back to `store.land`.

- Fork several `data.work(errands, landed, around, memory)` over one pair of channels, and one more
  over a second pair for jobs whose `lane()` is `Disk`: writes land in the order asked.
- `data.cli.Around.read()` is read once at launch. `data.cli.Memory` is one for the whole run.
- `Crawl.Shared` holds the number of the commit read still wanted. Set it after each turn; a read
  started under another number asks for no more files.
- The commit cache (`data.commits.Cache`) is the store's. Send `cache.shas()` in the `Commits` job,
  and call `cache.fill(read)` when it lands. `None` means a commit it counted on has been let go:
  ask again.

## Tests

- `tools/test.sh data`.
- `data.Cli.Tape(tape)` runs no tool: `data.cli.Tape.new([Reply.ok(marker, json)])` answers a call
  whose words hold the marker and refuses the rest; `data.cli.heard(tape)` is what was asked.
- `data.samples` has a request, a file, a commit, a moment and time zones to test with.
- `serde_tests.blood` holds JSON the Rust app wrote. A model whose JSON changes breaks it, and would
  break the settings and caches people have.
- `std.sys.MemFs` does not stamp a file when it is written; a test about ages needs `SystemFs` and a
  folder of its own under `/tmp`.
