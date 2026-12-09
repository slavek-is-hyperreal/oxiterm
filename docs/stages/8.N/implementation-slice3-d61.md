# Stage 8.N / D-61: Optional Host Module Size Ceiling and Programmer `module_mib` Budget

## Context

After D-48/8.2b fuel instrumentation was enabled on lowered Wasm modules, programs linking the full `oxi-bindgen` Rust bridge (`rustlib`, 15 modules) compiled to roughly 5.5 MiB of Wasm. Previously, `oxiscript-runtime` enforced a hardcoded `Limits::max_module_bytes: usize` defaulting to `4 << 20` (4 MiB), causing legitimate developer builds (`rust_bindgen_e2e`, `bad_actor_8n_slice3`, and `oxi run` over full Rust bridges) to fail instantiation with `OXS-E0409`.

Owner decision **D-61** (with the 2026-12-09 clarification) separates **programmer module size awareness** from **host safety caps**:

1. The host module size validator is **optional** (`Limits::max_module_bytes: Option<usize>`).
2. Local developer tools and default embedders (`Limits::default()`, `oxi run`, `oxi test`, `oxiscript-native`, `oxiscript-perf`) disable the cap by default (`None`), with an opt-in `--max-module-mib N` CLI flag.
3. Shared/untrusted hosts (`oxiscript-playground`, OxiUI page scripts in `oxiterm-core`) enable an **8 MiB** ceiling (`Some(8 << 20)`) by default, configurable or toggleable off by the site/host operator.
4. `OXS-E0409` messages name **which host** rejected the module and **how the operator can raise or disable** the limit (`HostOptions::module_limit_hint`).
5. A programmer may set a **non-blocking build-time budget** in MiB (`[limits] module_mib = N` in `oxi.toml` or `@limits(module: N)` on `main`), producing warning **`OXS-W0432`** on `oxi build` when exceeded.

---

## Host Ceiling Behavior

| Host / Tool | Default `max_module_bytes` | Operator Override |
|---|---|---|
| `Limits::default()` (`oxiscript-runtime`) | `None` (off) | Set `Limits::max_module_bytes` + `HostOptions::module_limit_hint` |
| `oxi run` | `None` (off) | `--max-module-mib N` (0 refused with exit 2) |
| `oxi test` | `None` (off) | `--max-module-mib N` (0 refused with exit 2) |
| `oxi-native` / `oxiscript-native` (`Run` & `BuildOptions` preflight) | `None` (off) | `oxi-native --max-module-mib N`; `Script::max_module_bytes`; `BuildOptions::max_module_bytes` |
| `oxiscript-perf` | `None` (off) | inherits `Limits::default()` |
| `oxiscript-playground` (`RunConfig`) | `Some(8 << 20)` (8 MiB) | `RunConfig::max_module_bytes` / `oxiscript_playground::configure_max_module_bytes(Option<usize>)` |
| OxiUI page scripts (`oxiterm-core`) | `Some(8 << 20)` (8 MiB) | `PageScriptEnv::max_module_bytes` or process env `OXITERM_MAX_SCRIPT_MIB=<N\|off\|0\|none\|unlimited>` |

When `Limits::max_module_bytes` is `Some(cap)` and `wasm.len() > cap`, `Instance::build` returns `Error::Rejected` with code `OXS-E0409` containing exact byte and MiB sizes plus the configured `module_limit_hint`.

---

## Programmer `module_mib` Budget & `OXS-W0432`

* **Attribute:** `@limits(module: N)` on `export function main` of the entry module (`1..=4095` MiB, canonical decimal integer, checked in `oxiscript-check`).
* **Manifest:** `[limits] module_mib = N` in `oxi.toml` (`1..=4095` MiB, checked in `oxiscript-cli::manifest`).
* **Conflict:** Setting both `@limits(...)` and `[limits]` in the same project fails with `OXS-E0431`. Invalid keys, zero, strings, or out-of-range values fail with `OXS-E0430`.
* **Manifest section (`oxi.manifest`):** `module_mib` is **not** written into the Wasm `oxi.manifest` custom section (`LimitsRequest::manifest_line` omits it); hosts never see or enforce it.
* **Emission:** After `oxiscript-lower::compile_program` generates and fuel-instruments the final `.wasm` binary, if `wasm.len() > N * 1024 * 1024`, it pushes warning **`OXS-W0432`** (`severity warning`, `phase link`) into `CompileOutput::notes` with exact byte count, MiB, budget MiB, and over-budget delta.
* **`oxi build` vs `oxi check`:** `oxi build` prints `warning[OXS-W0432]` to `stderr` and **never blocks** (writes the `.wasm` file and exits `0`). Because `oxi check` only type-checks and does not lower/emit `.wasm`, `oxi check` validates the `module`/`module_mib` syntax (`OXS-E0430`, `OXS-E0431`, `--json` `limits[].module_mib`) while **`oxi build`** emits `OXS-W0432`.
