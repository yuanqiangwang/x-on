# xon benchmark — 2026-12-28 20:11

## Environment

- OS: Microsoft Windows 11 家庭版 中文版
- CPU: Intel(R) Core(TM) Ultra 7 255H
- RAM: 31 GB
- App: xon 0.10.0 (D:\projects\x-on\target\release\xon.exe)
- Runs: hotkey x25, typing x15

## Results

| Metric | xon 0.10.0 |
| --- | --- |
| Hotkey -> window visible (p50) | 7.6 ms |
| Hotkey -> window visible (p95) | 11.2 ms |
| Keystroke -> results (p50) | 4.8 ms |
| Keystroke -> results (p95) | 6.9 ms |
| Cold start -> usable | 146.5 ms |
| Memory, idle (private) | 9.1 MB |
| Memory, idle (working set) | 32.5 MB |
| CPU while idle | 0.00 % |
| Executable size | 2.74 MB |

## Raw samples

- hotkey (ms, sorted): 6.3, 6.5, 6.5, 6.6, 7.0, 7.2, 7.2, 7.3, 7.3, 7.4, 7.5, 7.6, 7.6, 7.7, 7.7, 7.9, 8.0, 8.6, 8.8, 8.9, 9.0, 9.4, 10.7, 11.2, 13.1
  - min 6.3 / mean 8.1 / max 13.1
- typing (ms, sorted): 3.1, 3.3, 3.4, 4.3, 4.4, 4.5, 4.8, 4.8, 4.8, 4.8, 4.9, 5.0, 5.4, 6.0, 6.9
  - min 3.1 / mean 4.7 / max 6.9
- process group: 1 process(es) — native single-process launcher

## Process breakdown at idle

  - xon (pid 32932): private 9.1 MB, working set 32.5 MB
- executable measured: xon.exe (single native binary, no bundled runtime)

Reproduce with: pwsh -File benchmarks/bench.ps1
See benchmarks/README.md for what each metric does and does not capture.
