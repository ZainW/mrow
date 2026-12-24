---
name: release
description: Release the Mrow desktop app, or add a What's New entry or its demo. Use only when the user asks for a release, or when working on releases.json, the What's New sheet's demos, or the release scripts.
---

# Release Mrow

`scripts/release.sh [patch|minor|major|X.Y.Z]` (from `apps/desktop`) starts the release on GitHub and
follows it. It builds `origin/main`, so what goes out must be merged and pushed.

1. **Look at what's going out**: `scripts/release.sh --preview`.
2. **Check the interface.** If anything people see has changed, run `/emil-prep-for-prod` over the app
   and the site. Read its web checks as Rune ones: labels and roles, focus, Reduce Motion, placeholder
   and error views, debug output. Commit each fix as its own `fix:` (`fix(web):` for the site).
3. **Write the What's New entry**, newest first, in `src/data/releases.json`. Only what people notice.
   The same words become the sheet after an update, the top of the release's notes and the site's
   `/changelog`. A release with nothing to show can go out with `--no-sheet`.
4. **Record a new demo's site media with its entry**, if it has one:
   `scripts/whats-new-demo.sh <binary> --web ../web/public/whats-new/<version> <version>`.
5. **Release**, then check that the script's last step added the demo to the notes. It records on this
   machine, and on `main` with nothing staged it also commits and pushes the site's media.

`packaging/update-key.hex` is what installed copies trust. Changing it without the matching
`UPDATE_SIGNING_KEY` secret strands every one of them.
