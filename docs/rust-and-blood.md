# Mrow in Rust and in Blood

Mrow is written in Rust and drawn with [Rune](https://github.com/anomalyco/rune). To see how the two languages
compare on a real app, it was rebuilt with nearly every feature in [Blood](https://github.com/anomalyco/blood) 0.0.21,
a pre-alpha of a new language. Then both were measured on the same Linux computer.

**In short:** the Blood version builds faster, is smaller, uses less memory, and answers most key presses sooner.
The Rust version starts a little sooner, uses less graphics memory, and is quieter when idle. Both keep up with the
screen when scrolling.

This compares two whole sets of tools, not only two languages. Rune is written in Rust, so the Blood version draws
with Blood's own interface library instead.

The version to install is the Rust one. The Blood version is an experiment you can keep beside it: here are its
[builds](https://mrow.wania.app/download#experimental) and its [source](../apps/blood).

## At a glance

|  | Rust | Blood | Blood is |
|---|--:|--:|--:|
| Release build from scratch | 95.3 s | 33.8 s | **2.8× faster** |
| Release build after changing one line | 18.1 s | 5.4 s | **3.4× faster** |
| Download | 30.8 MB | 12.6 MB | **59% smaller** |
| App memory after starting | 138 MB | 54 MB | **61% less** |
| Opening a big diff, fully coloured | 30.3 ms | 14.6 ms | **2.1× faster** |
| Switching to another review | 6.5 ms | 3.1 ms | **2.1× faster** |
| Typing a comment | 4.3 ms | 2.5 ms | **1.7× faster** |
| Scrolling a big diff | 8.4 ms | 8.0 ms | about the same |
| Starting, opened recently | 37.8 ms | 43.0 ms | 1.1× slower |
| Starting, nothing cached | 62 ms | 80 ms | 1.3× slower |

*Faster* and *slower* compare times, so 2× faster takes half as long. *Smaller* and *less* compare amounts, so 60%
smaller is 40% of the size. Bold is where Blood comes out ahead. *About the same* means less than 5% apart, or that
repeated runs of the two overlapped. Starts were timed 40 times each, enough to compare their middle figures even
where the runs overlap.

## Building

|  | Rust | Blood | Blood is |
|---|--:|--:|--:|
| Release build from scratch | 95.3 s | 33.8 s | **2.8× faster** |
| Release build after changing one line | 18.1 s | 5.4 s | **3.4× faster** |
| Development build from scratch | 133 s | 30 s | **4.5× faster** |
| Development build after changing one line | 12.8 s | 4.7 s | **2.7× faster** |
| Processor time, release from scratch | 1,066 s | 247 s | **77% less** |
| Peak memory, release from scratch | 4.6 GB | 4.4 GB | about the same |
| Peak memory, development after one line | 0.8 GB | 2.4 GB | 2.8× more |
| Build files on disk, development | 5.7 GB | 1.0 GB | **82% smaller** |

A build from scratch includes the graphics library: wgpu for Rust, and for Blood
[bgpu](https://github.com/Joseluk/bgpu), which is wgpu rewritten in Blood.

## Size

|  | Rust | Blood | Blood is |
|---|--:|--:|--:|
| Download | 30.8 MB | 12.6 MB | **59% smaller** |
| Installed | 73 MB | 26 MB | **65% smaller** |
| Compiled code in the app | 49.7 MB | 16.2 MB | **67% smaller** |

Blood uses the system's text libraries (HarfBuzz, FreeType and Fontconfig), where Rust has its own built in. That's
part of why it's smaller.

## Speed

The time from pressing a key or turning the wheel until the app hands over the next picture.

| Typical | Rust | Blood | Blood is |
|---|--:|--:|--:|
| Opening a big diff, first picture | 18.2 ms | 5.2 ms | **3.5× faster** in 5 of 5 rounds |
| Opening a big diff, fully coloured | 30.3 ms | 14.6 ms | **2.1× faster** |
| Switching to another review | 6.5 ms | 3.1 ms | **2.1× faster** |
| Switching tabs in a review | 9.0 ms | 3.7 ms | **2.4× faster** |
| Typing a comment | 4.3 ms | 2.5 ms | **1.7× faster** |
| Typing in the filter | 4.9 ms | 3.0 ms | **1.6× faster** |
| Scrolling a big diff | 8.4 ms | 8.0 ms | about the same |

| Slowest 5% | Rust | Blood | Blood is |
|---|--:|--:|--:|
| Switching to another review | 8.0 ms | 3.5 ms | **2.3× faster** |
| Switching tabs in a review | 15.1 ms | 7.4 ms | **2.0× faster** |
| Typing a comment | 7.5 ms | 3.8 ms | **2.0× faster** |
| Typing in the filter | 6.7 ms | 4.2 ms | **1.6× faster** |
| Scrolling a big diff | 16.2 ms | 15.5 ms | about the same |
| An Ask answer arriving, between pictures | 20.4 ms | 17.4 ms | **1.2× faster** |

A screen that refreshes 60 times a second shows a new picture every 16.7 ms. Below that, a faster time saves one
picture at most, so you'd notice most of these differences only slightly. Neither app fell behind in any round.

## Starting

The time until your reviews are on screen.

|  | Rust | Blood | Blood is |
|---|--:|--:|--:|
| Starting, opened recently | 37.8 ms | 43.0 ms | 1.1× slower |
| Starting, nothing cached | 62 ms | 80 ms | 1.3× slower |
| Processor time, opened recently | 80 ms | 40 ms | **50% less** |
| Processor time, nothing cached | 440 ms | 90 ms | **80% less** |

Rust spreads this work over several processor cores at once. Blood does much less work in total, but nearly all of it
on one core, so it still finishes a little later.

## Memory

|  | Rust | Blood | Blood is |
|---|--:|--:|--:|
| App memory after starting | 138 MB | 54 MB | **61% less** |
| App memory after a big diff | 148 MB | 75 MB | **50% less** |
| App memory 10 minutes later | 104 MB | 71 MB | **31% less** |
| Graphics memory after starting | 33.1 MB | 46.5 MB | 40% more |
| Graphics memory after a big diff | 40.8 MB | 46.7 MB | 14% more |

## Left alone

|  | Rust | Blood | Blood is |
|---|--:|--:|--:|
| Wakeups a second, in front | 0.5 | 3.0 | 5.7× more |
| Wakeups a second, hidden | 0.2 | 3.1 | 15× more |

Both draw nothing and use next to no processor time when idle. Blood's extra wakeups come from its own background
threads.

## Code and tests

| | Rust | Blood |
|---|--:|--:|
| Lines written for Mrow, without tests or generated code | 47,673 | 82,352 |
| Tests | 1,029 | 1,872 |
| Running them, once built | 1 min 29 s | 1 min 26 s |

- **Lines:** Rune comes with diagrams, spelling and many controls that had to be written for the Blood version.
- **Tests:** only Mrow's own. Those of Rune and of Blood's libraries aren't counted.

## What isn't the same

- **Only in Rust:** extending a selection on the page with Shift and the arrows.
- **Not tried for real in Blood:** a live GitLab, live coding agents, and a real merge.

The Blood version's [README](../apps/blood/README.md#different-from-rust) lists the smaller differences.

## How it was measured

- **Computer:** AMD Ryzen AI Max+ 395, 32 threads, 67 GB of memory, Linux 7.3.10, on 24 December 2026.
- **Versions:** Mrow at `7d753d19`, built with Rust 1.100.1, and the Blood version at the same point, built with Blood 0.0.21.
- **Data:** a made-up queue of twelve pull requests, one of them with 40 files and about 4,000 changed lines.
- **Rounds:** 5 of ordinary use and 40 starts of each kind for each app, taking turns. Every figure is the middle
  one. Builds from scratch were timed once, and builds after a change five times.
- **Stopwatch:** what each app sent to the display server, so neither app timed itself.
- **How steady it is:** the computer wasn't perfectly quiet during the rounds of ordinary use. Another run a few hours
  earlier, of a slightly older version, gave typical times within a tenth of these.
- **Before this:** the first version of this page measured Blood 0.0.19, with an older diff viewer in both apps. Blood
  took twice as long to start then.

On another computer the times will differ. How the two compare is the useful part.

## Every round

The middle figure, with the lowest and highest in brackets.

| | Rust | Blood |
|---|--:|--:|
| Starting, opened recently: first picture | 32.4 ms (30 to 37.6) | 31.2 ms (28.5 to 37.5) |
| Starting, opened recently: reviews on screen | 37.8 ms (35.7 to 43.8) | 43 ms (31.9 to 58.9) |
| Starting, nothing cached: first picture | 45.2 ms (42 to 49.1) | 72.6 ms (67.6 to 78) |
| Starting, nothing cached: reviews on screen | 62.5 ms (58.3 to 72.4) | 79.5 ms (73.8 to 95.7) |
| Opening a big diff: first picture | 18.2 ms (17.8 to 67.2) | 5.2 ms (5 to 5.6) |
| Opening a big diff: fully coloured | 30.3 ms (29.8 to 82) | 14.6 ms (14.3 to 15) |
| Switching to another review: typical | 6.5 ms (6.2 to 6.9) | 3.1 ms (2.9 to 3.7) |
| Switching to another review: slowest 5% | 8 ms (7.8 to 8.7) | 3.5 ms (3.3 to 4.4) |
| Switching to another review: processor time per step | 6.5 ms (6 to 7) | 4.5 ms (4 to 5) |
| Switching tabs in a review: typical | 9 ms (7.8 to 10.3) | 3.7 ms (3.5 to 4) |
| Switching tabs in a review: slowest 5% | 15.1 ms (13.3 to 17.9) | 7.4 ms (7.2 to 7.7) |
| Switching tabs in a review: processor time per step | 9.17 ms (9.17 to 13.33) | 4.58 ms (4.17 to 5) |
| Typing a comment: typical | 4.3 ms (4.3 to 5.3) | 2.5 ms (2.2 to 2.5) |
| Typing a comment: slowest 5% | 7.5 ms (6.2 to 13.7) | 3.8 ms (3.2 to 3.9) |
| Typing a comment: processor time per step | 5.28 ms (4.72 to 6.11) | 2.92 ms (2.64 to 3.19) |
| Typing in the filter: typical | 4.9 ms (4.5 to 5.1) | 3 ms (2.9 to 3.1) |
| Typing in the filter: slowest 5% | 6.7 ms (5.8 to 6.7) | 4.2 ms (3.4 to 4.4) |
| Typing in the filter: processor time per step | 5.21 ms (4.79 to 5.62) | 3.12 ms (2.92 to 3.33) |
| Scrolling a big diff: typical | 8.4 ms (7.7 to 8.7) | 8 ms (8 to 8.7) |
| Scrolling a big diff: slowest 5% | 16.2 ms (15.8 to 17.1) | 15.5 ms (15 to 15.8) |
| Scrolling a big diff: processor time per step | 12.84 ms (12.2 to 18.4) | 8.6 ms (8.04 to 8.76) |
| A fast wheel through a big diff: typical | 8.5 ms (6.9 to 9) | 8.4 ms (8 to 8.9) |
| A fast wheel through a big diff: slowest 5% | 17.9 ms (16.6 to 19.3) | 15.5 ms (15.1 to 15.8) |
| A fast wheel through a big diff: processor time per step | 23.38 ms (21.38 to 29.38) | 9.25 ms (8.5 to 11.62) |
| Scrolling forty threads: typical | 7.8 ms (7.3 to 8.5) | 8.3 ms (8 to 8.6) |
| Scrolling forty threads: slowest 5% | 15.5 ms (14.7 to 16) | 15.2 ms (15 to 16) |
| Scrolling forty threads: processor time per step | 8.67 ms (8.08 to 12.83) | 9.17 ms (9 to 10.17) |
| An Ask answer arriving: typical | 16.7 ms (16.6 to 16.7) | 16.1 ms (16.1 to 16.2) |
| An Ask answer arriving: slowest 5% | 20.4 ms (19.6 to 20.7) | 17.4 ms (16.4 to 17.7) |
| An Ask answer arriving: processor time per step | 3.78 ms (3.53 to 3.86) | 2.3 ms (2.09 to 2.48) |
| App memory after starting | 137.7 MB (136.9 to 138.4) | 54 MB (52.2 to 54.3) |
| Graphics memory after starting | 33.1 MB (33.1 to 33.1) | 46.5 MB (46.5 to 46.5) |
| App memory after ten requests | 106.8 MB (105.4 to 106.9) | 56.5 MB (56.2 to 56.7) |
| Graphics memory after ten requests | 41.3 MB (41.3 to 41.3) | 46.6 MB (46.5 to 47.8) |
| App memory after a big diff | 148.2 MB (148 to 148.9) | 74.6 MB (72.8 to 74.9) |
| Graphics memory after a big diff | 40.8 MB (40.8 to 40.8) | 46.7 MB (46.7 to 47.9) |
| App memory after 10 more minutes | 104 MB | 71.3 MB |
| Graphics memory after 10 more minutes | 36.2 MB | 46.8 MB |
