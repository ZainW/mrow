# Mrow in Blood

`apps/blood` is Mrow, the desktop app for reviewing GitLab merge requests and GitHub pull requests,
written again in Blood 0.0.26. The Rust app in `apps/desktop` is the reference for behaviour. There
is no Rune for Blood: views use Blood's `ui` toolkit, vendored and patched under `pkg/ui` (patches in
`pkg/ui/PATCHES.md`). Data modules follow the Rust source closely; views are rebuilt with the same
tree, sizes, words and colours.

## Build and run

Install Blood 0.0.26, the version `workspace.blood` pins:

```sh
blood toolchain install 0.0.26
```

Blood's source is https://github.com/anomalyco/blood, tag `v0.0.26`. On Linux it needs clang 19 or
later and the headers of the libraries the window uses. On Ubuntu 24.04:

```sh
sudo apt install clang-19 lld-19 libwayland-dev libxkbcommon-dev libxcb1-dev libxcb-randr0-dev \
  libharfbuzz-dev libfontconfig-dev libfreetype-dev
export PATH=/usr/lib/llvm-19/bin:$PATH
```

Without a library's headers the toolkit builds and leaves out what needs it. To run the app you need a
Wayland session and a Vulkan driver. X11 is not a target.

From `apps/blood`:

```sh
blood pkg fetch
tools/setup.sh
blood build app -o bin/mrow --dev
bin/mrow
```

`tools/setup.sh` builds `pkg/webgpu` over `pkg/bgpu` into `pkg/ui/linux/third_party/wgpu`; run it
again after a change to either. `MROW_GPU=wgpu-native tools/setup.sh` uses the wgpu-native fallback.
On macOS no setup step is needed: the toolkit draws through Metal. Build there with
`blood build app -o bin/mrow --dev`; `tools/package-mac.sh` makes the app bundle. The flag `--queue
github` or `--queue gitlab` reads a real queue without changing it. `bin/mrow --scene changes --snap
out.png` renders a scene offline, and `--list-scenes` lists the names.

## Test

```sh
tools/test.sh                  # data, ask, kit and app
tools/test.sh app              # one package or test file
blood check                    # types, ownership, failures and services
blood lint                     # lints
tools/verify.sh --only lock    # one check; with no options, all of them
```

`tools/test.sh` wraps `blood test` with the C driver in `tools/cc`, which uses lld and points at the
vendored GPU library. `tools/verify.sh` runs checks one package at a time and writes a table; its
options are at the top of `tools/verify.py`. `tools/test_pairs.py --rust ../desktop/src` pairs Rust
tests with Blood tests by name; unpaired tests are in `tools/unpaired.md`.

## Where things are

| Package | Namespace | What |
|---|---|---|
| `data` | `data`, `data.<module>` | shared models, settings, forge CLIs, jobs and the store |
| `ask` | `ask`, `ask.<module>` | the Ask store, agent runner, workspaces, citations and review context |
| `kit` | `kit` | shared controls, text, theme, icons, lists and diff view on `ui` |
| `app` (`mrow`) | `mrow`, `mrow.<module>` | frame, screens, scenes, fixtures and platform |
| `pkg/*` | own namespaces | vendored toolkit and supporting packages |

One Rust file is one Blood file of the same name: `src/data/mine.rs` becomes `data/mine.blood`, and
`src/ui/detail/find.rs` becomes `app/detail/find.blood`. Tests sit beside it as `<name>_tests.blood`.
`src/data/ask/*` becomes `ask/`; `src/ui/icons.rs` becomes `kit/icons.blood`; theme and tips live
in `kit/`, and overlay and popup use its sheets and panels. A file past about 1,500 lines splits into
`<name>/<part>.blood`. Blood has no imports, so other namespaces are written in full. Shared models
live in `data` (`data.MergeRequest`, `data.FileDiff`, `data.Prefs`, `data.Store`); the rest of a Rust
module goes in `data.<module>` (`data.github`, `data.mine`).

## How the app is put together

Closures cannot be stored in Blood. Each screen module has a `Msg` enum,
`on(mut app, move m, mut fx)` and `view(app, layout, mut v)`. `mrow.Msg` wraps each module's message
with a window id, and `mrow.on` in `app/msg.blood` dispatches. What a Rust handler did with `tx`
(focus, scroll, copy, open, close, notifications) is pushed on `mrow.Fx`; `app/run.blood` applies it
after the turn. A view only reads. Frame widths are computed once per frame in `mrow.layout`.

Background work is data. A store function pushes a `data.Job`; the loop wraps it in a `data.Errand`
with the tool paths and sends it to a worker; the worker provides `data.Cli.Live` and runs
`data.run_job(job) -> data.Landed`; the loop hands each `Landed` to `store.land(landed, now)`. Disk
jobs (`Job.lane() == .Disk`) go through one worker so writes land in order. Nothing in a store
function does I/O, so tests read `store.jobs` where the Rust tests read `cli::TAPE`.

The outside world is a service named in `needs`: `data.Cli` runs `glab` and `gh`, and
`std.sys.{Fs, Clock, Env, Process}` cover files, time and processes. Tests provide fakes; never widen
`needs` to `std.sys.Host`, or tests reach the real machine. Settings are in `store.prefs`: change
them, call `store.settings_changed()`, and the next `store.poll` pushes `Job.SavePrefs`. Functions
take `now` as a `data.Date` (UTC milliseconds) and a `zone` for local days. Failures are typed
(`fails { data.Failed }`). `str.trim`, `trim_start`, `trim_end` and `split_whitespace` only know
ASCII spaces; use `data.trim`, `data.is_blank`, `data.split_whitespace` and `data.lowercase`.

## What isn't Blood and why

- `pkg/ui/linux` is the C host under the toolkit, with HarfBuzz and FreeType.
- `glab`, `gh`, `git`, `curl`, `xdg-open` and the coding agents are programs the Rust app starts too.
- `pkg/webgpu` answers `webgpu.h` over `pkg/bgpu`, wgpu ported to Blood; `tools/bgpu.sh` copies
  `pkg/bgpu` from one commit. macOS draws through Metal in `pkg/ui/mac` and `pkg/desktop/mac.blood`.
- The Highlights lexers are Blood source generated from the WebAssembly module Rune translates into
  Rust. Data tables (Unicode, language names, grammars' parse tables from `tools/tables.sh`) can be
  generated.

## Files and safety

The app keeps its own folders under `mrow-blood`: config, cache and data use `mrow-blood` where the
Rust app uses `mrow`. File formats are the same JSON. Never read, write or delete the Rust app's
`~/.config/mrow`, `~/.cache/mrow` or `~/.local/share/mrow`. All forge access goes through `glab` and
`gh`; Mrow never handles tokens. Fixtures are fictional. Vendored packages (`pkg/ui`, `pkg/abi`,
`pkg/svg`, `pkg/tree_sitter`, `pkg/motion`, `pkg/gpu`) change only for what Mrow cannot do without, with a line in their
`PATCHES.md`.

`--read-only` or `MROW_READ_ONLY=1` makes the app refuse writes to GitLab and GitHub.
`data/read_only.blood` lists the reads and checks the commands; a new read goes there, and a new
`Forge.*` function goes in `data/read_only_tests.blood` as a read or a write. A screen asks
`app.read_only`. Ask holds agents to reading too: only Claude and pi start in read-only mode.

## macOS

The app builds and runs on Apple silicon. `desktop.Mac` (`pkg/desktop/mac.blood` and
`pkg/ui/mac/desk_mac.m`) is the desktop layer: menu bar from the command table, notifications, Dock
count, folder panel, dark mode, Reduce Motion, caret blink and Quit. There is no D-Bus, portal or
lock; the system keeps one copy running. Closing the window leaves the app running, and the Dock
brings it back.

- A notification needs the signed bundle; run from a folder and the app posts none. Ask waits for an
  agent's exit on a kqueue instead of a pidfd. VoiceOver reads the tree through `a11y_mac.m`. An
  update replaces the whole bundle and reopens it with `open`.
- Check spelling reads Hunspell dictionaries in `~/Library/Spelling`, `/Library/Spelling` and
  Homebrew's folder. The Rust app asks `NSSpellChecker`, so with no dictionary installed it marks
  nothing.
- `pkg/ui/mac/build-metallib.sh` builds the shader library with Xcode's Metal compiler; run it after
  changing `pkg/ui/mac/shaders.metal.inc` and commit both files it writes.

`tools/package-mac.sh` makes `Mrow (Blood).app` (`com.zain.mrow-blood`), its archive and, with
`--dmg`, a disk image. It signs and notarizes when given an identity and Apple's three variables.
Build and test the app
on a Mac; the Linux checks do not cover it.

## Publishing

`.github/workflows/publish-blood.yml`, run by hand, packages the app for macOS and Linux, signs it and
replaces the files of the `blood-experimental` prerelease. `tools/manifest.sh` writes the signed
`latest.json` that installed copies look for updates in. The Rust app's releases stay as they are.

## Different from Rust

- The folder picker is the desktop's own, through the file chooser portal. With no portal, a failed
  portal or a path that is not a folder, Mrow says "Couldn’t open the folder picker." Cancelling says
  nothing. The dialog opens unattached to Mrow's window because the toolkit lacks `xdg-foreign`, so it
  can open behind the window; asking again for the same review while it is open opens no second one.
- Shift and the arrow keys do not extend a selection in selectable text, in a comment or in the code.
  Ctrl+A and Ctrl+C work.
- A double press selects a whole run of Chinese, Japanese or Thai letters in comments and code.
  Fields and selectable text ask the host where a dictionary ends a word.

## At rest

With nothing to do the app sleeps in `std.sys.Poll`, and a few threads wake on their own schedules:
the windows' thread, D-Bus's, Ask's runner and the thread that records what the GPU reports. A thread
that waits in a foreign call or a blocking read is counted as running by Blood's pool, which looks
after it several times a second and adds wakeups for the whole app. A long-lived thread must sleep
in `Poll` too (`ask/runner.blood`, `app/diagnostics.blood`, `app/nest.blood` do); one that blocks
undoes the others.
