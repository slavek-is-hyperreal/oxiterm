# 8.Perf.2a native build flags: A/B on one runner (2026-12-06)

GitHub run 47578474447 (workflow `oxiperf-ab.yml`, branch `perf-ab/perf2a`): ONE runner, A and B alternating in 3 rounds (A, B, A, B, A, B), 10 invocations x 10 iterations per round for the main set, Havlak and lib_stackblur 3 x 3; `OXI_OPT=1`; dev tier (a shared CI machine, not a publishable report). A = previous native flags `cc -O2` (`OXI_NATIVE_CC_OPT=2 OXI_NATIVE_LTO=0`), B = new defaults `cc -O3 -flto`; both keep `-ffp-contract=off -fno-strict-aliasing` and `w2c2 -f 150`; manifests confirm the flags of each side. Checksums agree on every workload. Value: median of all steady iterations of the three rounds; ratio = B / A (below 1 = faster).

| workload | A ms | B ms | B/A |
|---|---:|---:|---:|
| awfy_bounce | 7.24 | 6.33 | 0.873 |
| awfy_cd | 11.60 | 9.61 | 0.829 |
| awfy_deltablue | 11.71 | 9.74 | 0.832 |
| awfy_havlak | 568.34 | 501.89 | 0.883 |
| awfy_json | 16.22 | 14.13 | 0.871 |
| awfy_list | 9.97 | 9.23 | 0.926 |
| awfy_mandelbrot | 30.21 | 30.14 | 0.998 |
| awfy_nbody | 26.87 | 26.67 | 0.993 |
| awfy_permute | 6.13 | 4.62 | 0.753 |
| awfy_queens | 6.08 | 5.79 | 0.953 |
| awfy_richards | 8.44 | 6.66 | 0.788 |
| awfy_sieve | 11.48 | 11.32 | 0.986 |
| awfy_storage | 11.83 | 10.91 | 0.922 |
| awfy_towers | 9.28 | 7.60 | 0.819 |
| json_tokenize | 4.48 | 4.30 | 0.959 |
| lib_base64 | 11.28 | 10.38 | 0.920 |
| lib_color | 6.17 | 5.28 | 0.855 |
| lib_duration | 6.77 | 5.85 | 0.865 |
| lib_hex | 16.68 | 14.70 | 0.882 |
| lib_levenshtein | 7.92 | 7.01 | 0.885 |
| lib_semver | 5.78 | 5.15 | 0.891 |
| lib_stackblur | 59.77 | 53.68 | 0.898 |
| map_set | 3.27 | 3.05 | 0.933 |
| matmul | 1.40 | 1.49 | 1.059 |
| sort | 7.50 | 6.79 | 0.906 |
| string_template | 5.78 | 5.12 | 0.886 |
| tree | 5.89 | 5.55 | 0.943 |
| **geometric mean (27)** | | | **0.898** |

`oxiscript-w2c2-unchecked` (no runtime checks): geometric mean 0.907 (permute 0.408, richards 0.747; list 1.066 and json_tokenize 1.065 slower).

Reading: about 10% faster overall. Object- and call-heavy benchmarks gain 12-25% (permute, richards, towers, cd, deltablue), as the survey predicted for LTO (runtime fast paths such as retain/release inlined into the program); numeric kernels (mandelbrot, nbody, sieve) do not change. matmul (1.4 ms) and the two slower unchecked rows are small enough that a 6% move may be noise; they are watched in the next runs. Not measured here: C compile time with LTO, the Eee PC (needs the A/B environment passed through `scripts/oxiperf-remote.sh`).
