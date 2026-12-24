# Mrow in Rust and in Blood

Mrow is written in Rust and drawn with [Rune](https://github.com/anomalyco/rune). To see how the two languages
compare on a real app, it was rebuilt with nearly every feature in [Blood](https://github.com/anomalyco/blood) 0.0.19,
the language's first public pre-alpha. Then both were measured on the same Linux computer.

**In short:** the Blood version builds faster, is smaller, and answers most key presses sooner. The Rust
version starts in about half the time, holds less graphics memory, and is quieter when idle. Both keep up with
the screen when scrolling.

This compares two whole sets of tools, not only two languages. Rune is written in Rust, so the Blood version draws
with Blood's own interface library instead.

The version to install is the Rust one. The Blood version is an experiment you can keep beside it: here are its
[builds](https://mrow.wania.app/download#experimental) and its [source](../apps/blood).

## At a glance

|  | Rust | Blood | Blood is |
|---|--:|--:|--:|
| Release build from scratch | 94.8 s | 24.1 s | **3.9× faster** |
| Release build after changing one line | 18.3 s | 4.6 s | **4.0× faster** |
| Download | 30.9 MB | 12.3 MB | **60% smaller** |
| App memory after starting | 141 MB | 67 MB | **53% less** |
| Opening a big diff, fully coloured | 30.4 ms | 14.4 ms | **2.1× faster** |
| Switching to another review | 8.3 ms | 3.1 ms | **2.7× faster** |
| Typing a comment | 7.5 ms | 2.7 ms | **2.8× faster** |
| Scrolling a big diff | 8.4 ms | 8.5 ms | about the same |
| Starting, opened recently | 42 ms | 84 ms | 2.0× slower |
| Starting, nothing cached | 63 ms | 153 ms | 2.4× slower |

*Faster* and *slower* compare times, so 2× faster takes half as long. *Smaller* and *less* compare amounts, so 60%
smaller is 40% of the size. Bold is where Blood comes out ahead. *About the same* means less than 5% apart, or that
repeated runs of the two overlapped.

## Building

|  | Rust | Blood | Blood is |
|---|--:|--:|--:|
| Release build from scratch | 94.8 s | 24.1 s | **3.9× faster** |
| Release build after changing one line | 18.3 s | 4.6 s | **4.0× faster** |
| Development build from scratch | 74.6 s | 25.4 s | **2.9× faster** |
| Development build after changing one line | 10.5 s | 4.5 s | **2.3× faster** |
| Processor time, release from scratch | 1,085 s | 272 s | **75% less** |
| Peak memory, release from scratch | 4.6 GB | 4.5 GB | about the same |
| Peak memory, development after one line | 1.1 GB | 2.4 GB | 2.1× more |
| Build files on disk, development | 4.4 GB | 0.8 GB | **82% smaller** |

One thing helps Blood here: its graphics library, wgpu, was built beforehand and isn't counted. Rust compiles wgpu
as part of a build from scratch. The builds after changing one line don't have that difference.

## Size

|  | Rust | Blood | Blood is |
|---|--:|--:|--:|
| Download | 30.9 MB | 12.3 MB | **60% smaller** |
| Installed | 73 MB | 25 MB | **66% smaller** |
| Compiled code in the app | 50.0 MB | 16.4 MB | **67% smaller** |

Blood uses the system's text libraries (HarfBuzz, FreeType and Fontconfig), where Rust has its own built in. That's
part of why it's smaller.

## Speed

The time from pressing a key or turning the wheel until the app hands over the next picture.

| Typical | Rust | Blood | Blood is |
|---|--:|--:|--:|
| Opening a big diff, first picture | 16.1 ms | 4.6 ms | **3.5× faster** in 4 of 5 rounds |
| Opening a big diff, fully coloured | 30.4 ms | 14.4 ms | **2.1× faster** |
| Switching to another review | 8.3 ms | 3.1 ms | **2.7× faster** |
| Switching tabs in a review | 11.1 ms | 3.9 ms | **2.8× faster** |
| Typing a comment | 7.5 ms | 2.7 ms | **2.8× faster** |
| Typing in the filter | 7.9 ms | 3.8 ms | **2.1× faster** |
| Scrolling a big diff | 8.4 ms | 8.5 ms | about the same |

| Slowest 5% | Rust | Blood | Blood is |
|---|--:|--:|--:|
| Switching to another review | 10.0 ms | 3.5 ms | **2.9× faster** |
| Switching tabs in a review | 15.3 ms | 7.7 ms | **2.0× faster** |
| Typing a comment | 10.1 ms | 4.0 ms | **2.5× faster** |
| Typing in the filter | 9.7 ms | 13.6 ms | 1.4× slower |
| Scrolling a big diff | 16.5 ms | 15.4 ms | about the same |
| An Ask answer arriving, between pictures | 21.6 ms | 17.6 ms | **1.2× faster** |

A screen that refreshes 60 times a second shows a new picture every 16.7 ms. Below that, a faster time saves one
picture at most, so you'd notice most of these differences only slightly. Neither app fell behind in any round.

## Starting

The time until your reviews are on screen.

|  | Rust | Blood | Blood is |
|---|--:|--:|--:|
| Starting, opened recently | 42 ms | 84 ms | 2.0× slower |
| Starting, nothing cached | 63 ms | 153 ms | 2.4× slower |
| Processor time, opened recently | 90 ms | 70 ms | about the same |
| Processor time, nothing cached | 440 ms | 140 ms | **68% less** |

Rust spreads this work over several processor cores at once. Blood does less work in total, but nearly all of it on
one core, so it finishes later.

## Memory

|  | Rust | Blood | Blood is |
|---|--:|--:|--:|
| App memory after starting | 141 MB | 67 MB | **53% less** |
| App memory after a big diff | 135 MB | 83 MB | **39% less** |
| App memory 10 minutes later | 112 MB | 84 MB | **25% less** |
| Graphics memory after starting | 33 MB | 53 MB | 61% more |
| Graphics memory after a big diff | 36 MB | 53 MB | 47% more |

## Left alone

|  | Rust | Blood | Blood is |
|---|--:|--:|--:|
| Wakeups a second, in front | 0.5 | 4.0 | 7.6× more |
| Wakeups a second, hidden | 0.2 | 4.1 | 20× more |

Both draw nothing and use next to no processor time when idle. Blood's extra wakeups come from its own background
threads.

## Code and tests

| | Rust | Blood |
|---|--:|--:|
| Lines written for Mrow, without tests or generated code | 48,792 | 79,204 |
| Tests | 1,028 | 3,834 |
| Full test run | 12 min 3 s | 4 min 53 s |

- **Lines:** Rune comes with diagrams, spelling and many controls that had to be written for the Blood version.
- **Number of tests:** about 1,440 of Blood's came with Blood's own libraries.
- **Test time:** most of Rust's tests wait for one shared lock, so they run nearly one at a time. Split over 16
  processes, all of them finish in 1 min 41 s. This says more about how the tests are set up than about the languages.

## What isn't the same

- **Only in Rust:** macOS builds, extending a selection on the page with Shift and the arrows, and marking a
  favourite reviewer from a screen reader.
- **Only in Blood:** remembering the window's size on Wayland.
- **Space** presses a button as the key goes down in Blood, and as it comes up in Rust.
- **Not tried for real in Blood:** installing an update, a live GitLab, live coding agents, and a real merge.

## How it was measured

- **Computer:** AMD Ryzen AI Max+ 395, 32 threads, 67 GB of memory, Linux 7.3.10, on 23 December 2026.
- **Versions:** Mrow at `e51012a6`, built with Rust 1.100.1, and the Blood version at the same point.
- **Data:** a made-up queue of twelve pull requests, one of them with 40 files and about 4,000 changed lines.
- **Rounds:** 5 of ordinary use and 10 starts of each kind for each app, taking turns. Every figure is the middle
  one. Builds from scratch were timed once, and builds after a change five times.
- **Stopwatch:** what each app sent to the display server, so neither app timed itself.
- **Interruptions:** the starts were timed right after another test, while the computer was settling. A shorter run
  of slightly older versions, hours earlier, gave start times within 3 ms of these. Another program also ran
  briefly during the fourth round, which matches the others.

On another computer the times will differ. How the two compare is the useful part.

## Every round

The middle figure, with the lowest and highest in brackets.

| | Rust | Blood |
|---|--:|--:|
| Starting, opened recently: first picture | 33.4 ms (32.1 to 35.6) | 53.2 ms (48.4 to 71.2) |
| Starting, opened recently: reviews on screen | 41.9 ms (39.2 to 43.1) | 83.9 ms (74.5 to 100.5) |
| Starting, nothing cached: first picture | 46.6 ms (45.8 to 49.4) | 97.5 ms (93.5 to 108.6) |
| Starting, nothing cached: reviews on screen | 63.3 ms (61.8 to 66.2) | 152.9 ms (136.3 to 181.8) |
| Opening a big diff: first picture | 16.1 ms (1.5 to 16.6) | 4.6 ms (4.4 to 4.8) |
| Opening a big diff: fully coloured | 30.4 ms (30.2 to 47.2) | 14.4 ms (13.7 to 15.1) |
| Switching to another review: typical | 8.3 ms (7.8 to 8.4) | 3.1 ms (3 to 4.1) |
| Switching to another review: slowest 5% | 10 ms (9.6 to 11.9) | 3.5 ms (3.3 to 4.6) |
| Switching to another review: processor time per step | 8.5 ms (7.5 to 9) | 4 ms (4 to 5.5) |
| Switching tabs in a review: typical | 11.1 ms (10.1 to 11.5) | 3.9 ms (3.7 to 4.5) |
| Switching tabs in a review: slowest 5% | 15.3 ms (14.1 to 15.9) | 7.7 ms (6.6 to 8.3) |
| Switching tabs in a review: processor time per step | 12.08 ms (11.67 to 12.5) | 4.58 ms (4.17 to 5) |
| Typing a comment: typical | 7.5 ms (7.3 to 7.5) | 2.7 ms (2.6 to 2.8) |
| Typing a comment: slowest 5% | 10.1 ms (9.4 to 11.6) | 4 ms (3.9 to 4.1) |
| Typing a comment: processor time per step | 8.61 ms (8.33 to 8.75) | 3.19 ms (3.06 to 3.33) |
| Typing in the filter: typical | 7.9 ms (7.9 to 8) | 3.8 ms (3.7 to 3.9) |
| Typing in the filter: slowest 5% | 9.7 ms (9.6 to 10.1) | 13.6 ms (11.8 to 15.7) |
| Typing in the filter: processor time per step | 8.12 ms (7.92 to 8.12) | 5.21 ms (5 to 6.04) |
| Scrolling a big diff: typical | 8.4 ms (7.6 to 8.7) | 8.5 ms (8.1 to 8.7) |
| Scrolling a big diff: slowest 5% | 16.5 ms (15.7 to 17.5) | 15.4 ms (15.2 to 16) |
| Scrolling a big diff: processor time per step | 14.24 ms (14.12 to 16.24) | 12.48 ms (12.16 to 14.32) |
| A fast wheel through a big diff: typical | 8.4 ms (7.9 to 9) | 7.7 ms (7.5 to 9.6) |
| A fast wheel through a big diff: slowest 5% | 17.1 ms (16.4 to 20.7) | 15.3 ms (14.9 to 16.2) |
| A fast wheel through a big diff: processor time per step | 26.5 ms (26.38 to 26.88) | 13.25 ms (12.88 to 14.5) |
| Scrolling forty threads: typical | 8 ms (7 to 8.9) | 8.2 ms (7.8 to 9) |
| Scrolling forty threads: slowest 5% | 15.9 ms (15.1 to 16.7) | 15.4 ms (15.3 to 16.3) |
| Scrolling forty threads: processor time per step | 8.67 ms (8.25 to 11) | 9.33 ms (8.83 to 10.92) |
| An Ask answer arriving: typical | 16.6 ms (16.6 to 16.7) | 16.1 ms (16.1 to 16.5) |
| An Ask answer arriving: slowest 5% | 21.6 ms (21 to 22.3) | 17.6 ms (17.2 to 18) |
| An Ask answer arriving: processor time per step | 5.85 ms (4.83 to 7.58) | 2.28 ms (2.06 to 2.84) |
| App memory after starting | 141.1 MB (140.7 to 141.5) | 66.7 MB (66.5 to 66.9) |
| Graphics memory after starting | 33.1 MB (33.1 to 33.1) | 53.4 MB (53.4 to 53.4) |
| App memory after ten requests | 120.4 MB (120.1 to 120.6) | 69.4 MB (69.2 to 69.6) |
| Graphics memory after ten requests | 40.8 MB (40.8 to 40.8) | 53.4 MB (53.4 to 53.4) |
| App memory after a big diff | 134.9 MB (134.7 to 136.2) | 82.9 MB (82.6 to 83.2) |
| Graphics memory after a big diff | 36.4 MB (36.4 to 36.4) | 53.4 MB (53.4 to 53.4) |
| App memory after 10 more minutes | 112.1 MB | 83.6 MB |
| Graphics memory after 10 more minutes | 36.2 MB | 53.4 MB |
