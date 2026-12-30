# xon benchmark — 2026-12-30 10:04

## Environment

- OS: Microsoft Windows 11 家庭版 中文版
- CPU: Intel(R) Core(TM) Ultra 7 255H
- RAM: 31 GB
- App: xon 0.20.1 (D:\projects\x-on\target\release\xon.exe)
- Runs: hotkey x25, typing x15

## Results

| Metric | xon 0.20.1 |
| --- | --- |
| Hotkey -> window visible (p50) | 7.2 ms |
| Hotkey -> window visible (p95) | 10.9 ms |
| Keystroke -> results (p50) | 4.2 ms |
| Keystroke -> results (p95) | 5.9 ms |
| Cold start -> usable | n/a |
| Memory, idle (private) | 7.9 MB |
| Memory, idle (working set) | 33.3 MB |
| CPU while idle | 0.00 % |
| Executable size | 2.99 MB |

## Raw samples

- hotkey (ms, sorted): 5.0, 5.4, 5.4, 6.0, 6.1, 6.2, 6.3, 6.6, 6.7, 6.8, 6.9, 7.1, 7.2, 7.3, 7.4, 7.4, 7.5, 7.5, 7.6, 7.8, 8.1, 10.3, 10.9, 10.9, 31.9
  - min 5.0 / mean 8.3 / max 31.9
- typing (ms, sorted): 3.5, 3.8, 3.9, 4.0, 4.1, 4.1, 4.2, 4.2, 4.5, 4.6, 4.6, 5.0, 5.0, 5.5, 5.9
  - min 3.5 / mean 4.5 / max 5.9
- process group: 1 process(es) — native single-process launcher

## Process breakdown at idle

  - xon (pid 18448): private 7.9 MB, working set 33.3 MB
- executable measured: xon.exe (single native binary, no bundled runtime)

Reproduce with: pwsh -File benchmarks/bench.ps1
See benchmarks/README.md for what each metric does and does not capture.
