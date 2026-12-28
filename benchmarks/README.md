# Benchmarks

Black-box measurement of the native `xon` launcher — every number is taken from
outside the app, with synthetic keystrokes and Win32 window polling. Nothing is
instrumented inside `xon` (`XON_IME_TRACE` and test hooks are not enabled), so
the procedure is reproducible and comparable across runs.

```
  bench.ps1 ──▶ 1. hotkey      Alt+Space  ──▶ window visible     ──▶ results/latest.md
                2. typing      one char   ──▶ window grew        ──▶ results/table.md
                3. cold start  launch     ──▶ first usable window ──▶ latest.md
                4. idle        CPU + memory while hidden
                5. size        release exe size on disk
```

## What is measured, and how

| Metric | How | What it does *not* capture |
| --- | --- | --- |
| **Hotkey → window visible** | Synthetic `Alt+Space` via `keybd_event` (or `Alt+<key>` via `-HotkeyKey F12`), then busy-poll `IsWindowVisible` until the window reports visible. Median/p95 over N runs. | The gap between "window reports visible" and "first frame composited on screen" (`ShowWindow` flips visibility before DWM finishes compositing). |
| **Keystroke → results** | Switch the target window thread to the US keyboard layout (`00000409`), summon, wait for foreground, send one character (`-TypingChar`, default `c`), poll `GetWindowRect` until the window grows by ≥ 20 px (one result row height). | IME composition / candidate-window time (deliberately excluded by switching to US layout) and final DWM pixel flush. Growth is the proxy for rows rendered and window resized. |
| **Cold start → usable** | Stop only processes whose executable path equals the target `ExePath`, launch it, then press the accelerator if hidden until the window reports visible. Opt-in via `-ColdStart`. | Warm file-cache effects between consecutive launches, and lazy background index build (index finishes asynchronously in a worker). |
| **Memory, idle (private)** | `PrivateMemorySize64` of the benchmark `xon` process after settle with the window hidden. Committed private bytes; **not** double-counted shared pages. | Pages shared with other applications and pages the OS already trimmed from the working set. |
| **Memory, idle (working set)** | `WorkingSet64` of the process. | Physical pages shared with other processes; useful as an upper bound, not the headline figure. |
| **CPU while idle** | Process `CPU` delta over the sampling window divided by wall time (percent of one core). | Event-source wakeups not spent in user/kernel CPU accounting. |
| **Executable size** | The size of the release `xon.exe` under test (single native binary, no bundled WebView2/Node runtime). | Nothing else needs to ship alongside it — icon and manifest resources are embedded inside the exe. |

### Why memory only counts xon itself (and never its non-member children)

`xon` is a launcher: every app started from it becomes a child of `xon` and
outlives it (WeChat, QQ, Obsidian, etc. have all appeared as direct children).
Summing *all* descendants once measured "which apps you launched today" (~3.6 GB)
instead of what `xon` itself costs. `Get-Tree` therefore only keeps members of
`$groupNames` (`xon` itself) and never descends through non-members.

## Running it

1. **Build release first** (debug builds are unrepresentative):

   ```bash
   cargo build --release
   ```

2. **Run the script** (PowerShell 7+ `pwsh` recommended):

   ```powershell
   pwsh -File benchmarks/bench.ps1 -ExePath target/release/xon.exe
   pwsh -File benchmarks/bench.ps1 -HotkeyRuns 50 -TypingRuns 30
   pwsh -File benchmarks/bench.ps1 -ExePath target/release/xon.exe -ColdStart
   pwsh -File benchmarks/bench.ps1 -SkipIdle
   pwsh -File benchmarks/bench.ps1 -UpdateReadme   # only if README has benchmarks:start/end markers
   ```

Without `-ExePath`, the script looks for `target/release/xon.exe` then `target/debug/xon.exe`.

### Prerequisites

1. **A release build** (`cargo build --release`).
2. **Hotkey match:** default synthetic summon is `Alt+Space`; pass `-HotkeyKey F12`
   for `Alt+F12` (also supports `F9`–`F11` and letters). If your `settings.json`
   uses a non-`Alt+Space` `accelerator` that you cannot pass via `-HotkeyKey`, point
   the run at an isolated config via `XON_CONFIG_DIR` and `-WindowTitle`. To avoid
   colliding with another running `xon` instance during tests, set `XON_TEST_HOOKS=1`
   and `XON_MUTEX_NAME=Local\your.unique.name` in the environment.
3. **Same integrity level.** If `xon` runs elevated and the terminal does not,
   UIPI silently drops synthetic keystrokes and runs time out. Run non-elevated.
4. **A quiet machine.** No builds running; do not touch keyboard or mouse during
   a run. `-ColdStart` only stops processes whose executable path matches `-ExePath`
   exactly, so other installations with the same file name are left untouched.
5. **PowerShell 7+** (`pwsh`). Windows PowerShell 5.1 is untested.

### Troubleshooting

- **Hotkey timeout** — `settings.json` `accelerator` is not `Alt+Space`, another
  app already owns the global hotkey, or an integrity-level (UIPI) mismatch.
- **No window growth on keystroke** — probe character (`-TypingChar`, default `c`)
  matched nothing, or keystroke lost focus; try a common query like `p` or `s`.
- **Every hotkey number suspiciously identical** — probably measuring a debug
  build or a heavily loaded machine; check `release` and re-run when quiet.

## Script traps it deliberately avoids

1. **Window lookup by owning PID, not `Process.MainWindowHandle`.** The script
   enumerates top-level windows (`EnumWindows`) filtered by the target PID and
   prefers the window whose title matches `-WindowTitle`.
2. **Time from the keystroke, not after `keybd_event` returns.** Input is queued
   asynchronously; starting the clock after queuing hides queue latency.
3. **Foreground lock via `AttachThreadInput`.** Pulling the window foreground
   across threads briefly attaches thread input so injected characters land in
   the launcher rather than whatever window previously had focus.
4. **Only measure the benchmark-owned PID for idle memory.** When the script
   started (or cold-started) the instance it tracks `$script:xonProc.Id`, so an
   unrelated running `xon.exe` is not accidentally sampled.

## Interpreting native numbers

Native `xon` has no WebView2 subprocess group and no artificial input debounce.
Expect single-digit millisecond hotkey→visible medians and single-digit MB idle
private memory. Because polling and OS scheduling resolution is ~1–3 ms, always
compare `before`/`after` on the same machine in the same session, and re-run if
samples split into bimodal clusters.

## Files

- `bench.ps1` — the whole measurement protocol; only Win32 interop, no external modules.
- `results/latest.md` — full report with environment and raw samples.
- `results/table.md` — just the Markdown table.
