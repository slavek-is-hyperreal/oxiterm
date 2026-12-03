# The R1 ports against their original libraries (OxiPerf, 2026-12-03)

GitHub run 47129834322 (branch `perf/libs`, `OXI_OPT=1`), 30 invocations x 10 iterations (lib_stackblur 10 x 5), shared VM, dev tier: compare rows of this run only. Each row: the OxiScript port in `std-preview/` against the original JavaScript library under node, on the same generated input, checksums equal. Report section "Ports against the original libraries" in the run's artifact.

| library | port, compiled (w2c2) | original (node) | compiled / original | port, interpreter (wasmi) / original |
|---|---:|---:|---:|---:|
| iso8601-duration | 4.24 ms | 5.12 ms | **0.83x (faster)** | 16.4x |
| fastest-levenshtein | 5.68 ms | 5.94 ms | 0.96x (parity) | 15.3x |
| semver | 3.62 ms | 2.82 ms | 1.28x | 27.4x |
| color-convert | 4.13 ms | 2.87 ms | 1.44x | 20.1x |
| hex-lite | 11.4 ms | 7.09 ms | 1.60x | 17.5x |
| base64-js | 7.60 ms | 2.36 ms | 3.22x | 48.6x |
| stackblur-canvas | 53.0 ms | 6.10 ms | 8.69x | 105x |

Reading: on string and number handling the compiled ports are at node's level (two of seven faster or equal, three within 1.3-1.6x). The gaps have known causes from the friction log: base64 and hex build their output one byte at a time (S5-R1-17, 8.Perf.2a); StackBlur's tight array loops pay bounds checks and int/float conversions on every pixel (candidates: bounds-check elimination 8.Perf.2h, and the profile of the loop is the first task when R2 looks at it). The interpreter rows show the cost of the sandboxed default runner, 15-105x.
