# Mrow

`apps/desktop` is the app: Rust drawn with Anomaly's Rune, for macOS and Linux. `apps/web` is its
TanStack Start site (pnpm). `apps/blood` is the app again in Blood, an experiment: read its README first.

## Checks

- App, from `apps/desktop`: `cargo fmt`, `cargo check --all-targets` without a warning, `scripts/test.sh [part of a name]`.
- Site: `pnpm --filter @mrow/web typecheck`.
- `.github/scripts/rules.sh origin/main` checks the rules of this repo that a script can.
- Prove a change to the interface with the `verify` skill (`apps/desktop/.claude/skills/verify`). It
  draws fictional scenes to PNG and replays clicks and keys. Don't launch the live app to test: it
  opens on my real accounts.

## What no check can tell you

- Screenshots, recordings and benchmark fixtures of the live app hold confidential work. Never
  commit them or copy them into `apps/web`; use fictional data.
- Release only when I ask, and read the `release` skill (`apps/desktop/.claude/skills/release`)
  first. Don't deploy the site by hand: its download links name a version that may not exist yet.
- Commit titles are the changelog. `feat:`, `fix:` and `perf:` reach the people who use the app, so
  write those for them; `(web)`, `(blood)` and the other kinds stay out.
- With All accounts on, `store.forge` isn't the forge of the request on show. Act through the
  request: `item.kind()`, `item.cli()`, `me_of(item.kind())`.
- `store::Reversal` (Undo) is only for what's kept on this device, never for something a forge heard.
- A field on `App` that each window needs its own of goes in `windows::Stage`. One keyed by request
  stays shared.
- A new sheet or panel needs its line in `overlay::front`, or pressing Undo on a message closes it and
  hover cards open over it.
- Code belongs on the first screen of Changes: a new notice there is a row of the pinned strip
  (`detail::moved::strip`), and anything new on the toolbar counts in `detail::chips_on_toolbar`.
- A file's index means nothing without its list: All Changes, a comparison between checkpoints and
  Commits each have their own. `Jump::Whole` goes by All Changes, `Jump::File` by the list on show, and
  Viewed marks and folds belong to one list too.
- What people do constantly (switching tabs, moving through a list, hovering a line) lands at once.
  Motion is for occasional changes, and respects Reduce Motion.
- A trial goes behind Settings → Experimental (`prefs.experimental_*`), off until someone turns it on.
- Draw a shortcut with `tips` or `components::keys`, so custom keys and Linux names show; don't write
  keys into a tip's words.
