# xon benchmark — 2026-12-28 19:04

## Environment

- OS: Microsoft Windows 11 家庭版 中文版
- CPU: Intel(R) Core(TM) Ultra 7 255H
- RAM: 31 GB
- App: xon 0.10.0 (D:\projects\x-on\target\release\xon.exe)
- Runs: hotkey x25, typing x15

## Results

| Metric | xon 0.10.0 |
| --- | --- |
| Hotkey -> window visible (p50) | 10.5 ms |
| Hotkey -> window visible (p95) | 17.3 ms |
| Keystroke -> results (p50) | 6.5 ms |
| Keystroke -> results (p95) | 29.7 ms |
| Cold start -> usable | n/a |
| Memory, idle (private) | 8.7 MB |
| Memory, idle (working set) | 30.3 MB |
| CPU while idle | 0.00 % |
| Executable size | 2.74 MB |

## Raw samples

- hotkey (ms, sorted): 7.3, 7.9, 8.5, 8.8, 9.0, 9.0, 9.2, 9.4, 9.7, 9.9, 10.2, 10.5, 10.5, 11.0, 11.6, 12.0, 12.0, 12.0, 12.5, 13.4, 13.6, 14.3, 15.6, 17.3, 17.6
  - min 7.3 / mean 11.3 / max 17.6
- typing (ms, sorted): 4.2, 5.2, 5.9, 6.1, 6.2, 6.2, 6.3, 6.5, 6.7, 6.7, 6.9, 7.3, 8.6, 11.0, 29.7
  - min 4.2 / mean 8.2 / max 29.7
- process group: 1 process(es) — native single-process launcher

## Process breakdown at idle

  - xon (pid 48908): private 8.7 MB, working set 30.3 MB
- executable measured: xon.exe (single native binary, no bundled runtime)

Reproduce with: pwsh -File benchmarks/bench.ps1
See benchmarks/README.md for what each metric does and does not capture.
