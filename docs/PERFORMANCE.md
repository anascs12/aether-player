# Performance

Only measured numbers appear here, with how and when they were measured.
For VLC's design-level defaults and why VLC itself is not compared yet, see
[rea/PERFORMANCE_BASELINE.md](rea/PERFORMANCE_BASELINE.md).

## Machine

| | |
|---|---|
| CPU | Intel Core i7-8665U, 4 cores / 8 threads |
| RAM | 30 GiB |
| GPU | Intel UHD 620, Mesa 26.2.4 (Vulkan) |
| OS | Ubuntu 26.04, Linux 7.0.0-48, GNOME on Wayland |
| Build | `--release` (thin LTO, 4 codegen units), Rust 1.100.1 |

## Method

`benchmarks/run.sh` starts the player, waits 6 s, then samples
`/proc/<pid>/stat` over 15 s. It reports:

* average CPU as a percentage of one core (user + system time, all
  threads);
* resident and peak resident memory;
* the thread count.

Runs are silent: clips have no audio, the config is muted, and mpv uses
`--no-audio`. The harness only ever touches processes it started.

`--xvfb` runs on a virtual X server. Xvfb has no GPU, so Mesa renders with
**llvmpipe on the CPU** (16 extra threads on this machine). Under Xvfb,
CPU and memory figures therefore include software rendering and
**overstate** what a real GPU session costs.

## Results

### Idle (welcome screen, nothing playing)

Measured on 2026-12-13 under Xvfb at 1920×1080, release build, four runs.
Another video player was running on the same machine at the time.

| Run | CPU | Resident memory | Threads |
|---|---:|---:|---:|
| 1 | 0.0 % | 189.5 MiB | 46 |
| 2 | 0.0 % | 189.8 MiB | 46 |
| 3 | 0.1 % | 189.6 MiB | 46 |
| 4 (`benchmarks/run.sh --xvfb idle`) | 0.1 % | 188.9 MiB | 44 |

Run 4 has two fewer threads because the benchmark config turns off MPRIS
and the screensaver inhibitor.

**Idle costs nothing:** the UI repaints only on events. An earlier attempt
measured 230 % CPU at idle. The cause was the test-automation driver
(`dev-automation`), which requested a repaint every 30 ms. It now sleeps
until its next scripted step (`crates/aether-ui/src/automation.rs`), so
scripted runs are as idle as normal ones.

### Playback

**Not measured yet.** The harness is ready (cases `h264-hw`, `h264-sw`,
`hevc10-hw`, `hevc10-sw` and the matching `mpv-*` cases), but heavy decoding
was not run while the machine was in use for other playback: it would have
disturbed that playback and skewed both results.

To run them:

```sh
cargo build --release -p aether-app
benchmarks/run.sh            # on a real display (preferred)
benchmarks/run.sh --xvfb     # headless; includes software rendering
```

### Binary size

| Artifact | Size |
|---|---:|
| `target/release/aether` (with line tables) | 134.5 MB |
| Packaged binary after `strip --strip-debug` | 32.3 MB |
| Linux tarball (gzip; binary, docs and license bundle) | 11.5 MB |

### Build and test times (wall clock, same machine)

| Task | Time |
|---|---:|
| Full release build of `aether-app` (with `dev-automation`) | 7 min 06 s |
| Release build of the eight workspace crates (dependencies already built) | 1 min 36 s – 1 min 49 s (two runs, at `nice 19`) |
| Engine playback integration tests, one thread | 12.0 s |
| The same tests, default parallelism | 2.9 s |

## Targets

These are goals to check once playback is measured, not results:

* idle CPU stays at about 0 % (met);
* hardware-decoded 1080p30 uses less CPU than software decoding of the
  same clip;
* no dropped frames for 1080p30 on this machine with hardware decoding;
* memory stays bounded during long playback (bounded queues,
  [ADR 0003](adr/0003-audio-master-clock-and-bounded-queues.md)).
