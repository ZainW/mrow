Mrow written again in [Blood](https://github.com/anomalyco/blood). It's an experiment beside the
[Mrow you normally download](https://github.com/ZainW/mrow/releases/latest): the same app, with a name,
settings and updates of its own, so you can have both. Expect faults.

- **macOS 15 or later on Apple silicon:** open `mrow-blood-macos-aarch64.dmg` and drag "Mrow (Blood)"
  to Applications.
- **Linux on x86_64 or arm64:** unpack `mrow-blood-linux-<arch>.tar.gz` anywhere and run
  `bin/mrow-blood`. It needs Wayland, a Vulkan driver, glibc 2.38 or later (Ubuntu 24.04, Debian 13)
  and the system's fontconfig, freetype, harfbuzz, libxkbcommon and libxcb.

You also need `gh` signed in for GitHub, `glab` for GitLab, or both. It updates itself from this page,
whose files each build replaces.
