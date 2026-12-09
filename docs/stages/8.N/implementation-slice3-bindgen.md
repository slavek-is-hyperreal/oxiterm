# Stage 8.N, Slice 3b: `oxi-bindgen` and the Gate Crates

Status: implemented in the `n3-bindgen` worktree (companion to slice 3a's local crates / `rust` blocks).

## 1. Overview

Slice 3b removes hand-written Wasm glue (`glue.rs` per-crate shims) and hand-written `oxiscript/rustlib/*.oxs` wrappers by introducing **`oxi-bindgen`**, a PyO3-style proc-macro and runtime suite:

- `oxiscript/oxi-bindgen-schema` (`0.0.6`, MIT OR Apache-2.0): Rust AST analyzer (`syn 2`) producing OxiScript `.oxs` shims and `oxiscript-ir` bridge export metadata (`OXS_SHIM` / `ExportSpecModel`).
- `oxiscript/oxi-bindgen-macros` (`0.1.0`, MIT OR Apache-2.0): `#[oxi::module(...)]` and `#[oxi::export(...)]` / `#[oxi::constructor]` attribute macros generating Wasm C ABI exports (`oxb_<crate>_*`), `OxiWire` struct/enum codecs, `HandleTable<T>` statics + drop/live exports, `OXS_SHIM`, and `OXS_EXPORTS`.
- `oxiscript/oxi-bindgen` (`0.1.0`, MIT OR Apache-2.0): runtime support (`OxiAlloc`, `oxi_ensure_panic_hook`, `Oxi<'a>`, `OxiStr<'a>`, `OxiBytes<'a>`, `OxiSlice<'a, T>`, `OxiFn<'a, Args, Ret>`, `HandleTable<T>` / `OxiHandle`, `WireWriter` / `WireReader` / `OxiWire`, `rt::{oxb_take, ...}`, `ExportMeta`, and optional `schema` re-export).

All existing slice 1/2 bundled crates (`rust:miniz`, `rust:regex`, `rust:json`) were migrated onto `#[oxi::module]` with preserved behavior and all existing tests passing, and the bridge was expanded to **13 external permissive crates** (15 `#[oxi::module]` modules, 16 `rustlib/*.oxs` shims, 125 allow-listed `oxb_*` bridge exports in `oxiscript/oxiscript-ir/src/rt_bridge_gen.rs`).

## 2. Type Mapping & Safety Model

### 2.1 Supported Types
- **Scalars:** `bool`, `i8`, `u8`, `i16`, `u16`, `i32`, `u32`, `i64`, `u64`, `f32`, `f64` (lossless register passing on C ABI; wire serialization inside structs/vecs).
- **Strings & Bytes:** `String`, `&str`, `OxiStr<'_>` <-> `string`; `Vec<u8>`, `&[u8]`, `OxiBytes<'_>` <-> `u8[]`. Passed zero-copy `(ptr, len)` into Wasm memory on call; returned via `oxb_take`.
- **Vectors:** `Vec<T>` (`T != u8`) serialized via compact little-endian `OxiWire` over `u8[]` (`_Cursor` in `.oxs`), keeping `oxi:rt` host-import types within Core ABI bounds (`scalars, str, [u8], fn`).
- **Options & Results:** `Option<T>` <-> `T | null` (using `0` for `Option<Handle>` and `i32::MIN` / `noneCode()` otherwise); `Result<T, E>` <-> `Result<T, string>` (`Result<(), E>` maps to `Result<bool, string>`, or `string | null` with `#[oxi::export(err_as_nullable)]` for `rust:json.validate`).
- **Enums & Value Structs:** `#[oxi::export] enum` and `#[oxi::export(eq)] struct` generate safe `_rdEnum_*`/`_wrEnum_*` helpers and `OxiWire` impls (structs with `<= 6` primitive fields flatten directly onto scalar Wasm parameters to avoid temporary array allocation).
- **Handle Classes (`#[oxi::export(class)]`):**
  - Stored in a generational `HandleTable<T>` (`handle = (gen << 16) | (idx + 1)`, strictly `> 0`).
  - OxiScript wrapper classes use RC for OxiScript storage and expose `deinit(): void` + `static liveHandles(): i32`. Constructors use an unexported `_OxiHandleToken` so handles cannot be forged from integers in OxiScript.
  - Re-entrant `deinit()` while Rust holds `&self` / `&mut self` defers drop (`drop_pending = true`) until the active borrow guard exits (preventing use-after-free across callbacks). Conflicting re-entrant mutable/shared borrows trap deterministically (`TrapKind::Panic`).
- **Callbacks (`OxiFn<'a, Args, Ret>`):**
  - Invoking an OxiScript closure executes `call_indirect` over table 0 with closure pointer as argument 0, creating temporary `oxi_str_new` strings for `&str` args and calling `oxi_release` when done.
  - Shared borrowed memory views (`OxiStr<'_>`, `OxiBytes<'_>`, `OxiSlice<'_, T>`) borrow `&Oxi<'_>`, whereas `OxiFn::call` requires `&mut Oxi<'_>`, so `rustc` rejects holding any borrowed view across a callback (verified via `compile_fail` doctest).
- **Generics:**
  - Monomorphized primitives via `#[oxi::export(types(i32, f64))]` (e.g. `clampValI32`, `clampValF64`).
  - Generic OxiScript collections over any user `struct`, `class`, `string`, or scalar via index callbacks: `#[oxi::export(index_generic(T, kind = "sort_by" | "binary_search_by" | "filter_by"))]` (e.g. `sortBy<T>(items: T[], cmp)`).

### 2.2 `std` Crates on `wasm32` (`image`) & `trunc_sat` Core Wasm Lowering
- `oxiscript-rc` keeps its `#![no_std]` `#[panic_handler]` by default for `oxiscript_rc.wasm` (`77,381` B) and `oxiscript_rtbridge_core.wasm` (`miniz, regex, json`; `1,073,866` B, <= 8 initial memory pages).
- With `no-panic-handler` (enabled by `oxiscript-rtbridge`'s `std` / `image` feature), `oxiscript-rc` installs `std::panic::set_hook` in `oxi_rt_init` forwarding panics to `oxi_set_trap(10)` (`TrapKind::Panic`).
- Rustup's prebuilt `wasm32-unknown-unknown` `libstd` emits `i32/i64.trunc_sat_*` instructions (`0xFC 0..7`). Rather than relaxing `oxiscript-runtime`'s strict `.wasm_saturating_float_to_int(false)` ABI rule, `oxiscript-wasm/src/link.rs` (`lower_trunc_sat`) rewrites those ops 1-to-1 into calls to exact Core Wasm polyfill functions appended to the linked runtime, so final linked `.wasm` binaries pass strict Core Wasm ABI 1.0 validation and run on both `wasmi` and `w2c2`.

## 3. Interface for Local Crates (`rust:./crates/<name>`) and `rust` Blocks (Slice 3a Contract)

Local crates can depend on `oxi-bindgen` (no custom glue code needed):

1. **`Cargo.toml`:**
   ```toml
   [lib]
   crate-type = ["cdylib", "rlib"]

   [dependencies]
   oxi-bindgen = { path = "../../oxiscript/oxi-bindgen", features = ["schema"] } # add "std" if using std
   oxiscript-rc = { path = "../../oxiscript/oxiscript-rc", features = ["no-default-stack"] } # + "no-panic-handler" if std
   ```
2. **Rust source (`src/lib.rs`):**
   - Install `oxi_bindgen::install_wasm_allocator!();` and re-export `oxi_bindgen::rt::oxb_take`.
   - Annotate exported items with `#[oxi_bindgen::module(name = "my_crate")]` (or standalone `#[oxi_bindgen::export]`).
3. **Shim & IR import extraction at compile time (in compiler/builder for local crates):**
   - Call `oxi_bindgen::schema::generate_module_from_src("my_crate", &rust_src)` -> returns `(oxs_shim_source, Vec<ExportSpecModel>)` cleanly with `syn` without needing a second execution pass, OR read `my_mod::OXS_SHIM` and `my_mod::OXS_EXPORTS` from compiled artifacts.
   - Register the generated `.oxs` module under `"rust:./crates/my_crate"` (and allow its `oxb_my_crate_*` specs in `oxiscript-ir` / `oxiscript-wasm`).

## 4. Linked Crates Inventory (13 External Crates + `oxi_algo`)

| Import spec | Crate(s) & Version | License | Notes & Key Bindings |
|---|---|---|---|
| `rust:miniz` / `rust:miniz_oxide` | `miniz_oxide 0.8.9` | MIT OR Zlib OR Apache-2.0 | `deflate`, `zlibCompress`, `inflate`, `zlibDecompress` |
| `rust:regex` | `regex 1.13.2` | MIT OR Apache-2.0 | `isMatch`, `find`, `replaceAll`, `CompiledRegex` class (`visitMatches`, `deinit`) |
| `rust:json` | `serde_json 1.0.157` | MIT OR Apache-2.0 | `validate` (`string \| null`), `pretty`, `get` (`BTreeMap` deterministic key order) |
| `rust:serde_json` | `serde_json 1.0.157`, `serde 1.0.229` | MIT OR Apache-2.0 | `JsonValue` handle class, `JsonKind` enum, `ServiceConfig` (`derive`), `isValid`/`minify`/`pretty` |
| `rust:jiff` | `jiff 0.2.46` (`jiff-tzdb 0.1.10`) | Unlicense OR MIT | `convertTz`, `partsInTz`, `addSeconds`, `diffSeconds`, `formatRfc2822`, `dateAddDays`, `tzAvailable` (bundled tzdb, zero OS calls) |
| `rust:image` | `image 0.25.10` (`png`/`zune-jpeg`/`gif`/`bmp`) | MIT OR Apache-2.0 | `DynImage` handle class (`fromRgba`, PNG/JPEG/GIF/BMP decode/encode, `resizeExact`, `blur`, `crop`, `grayscale`), `decodeInfo` |
| `rust:glam` | `glam 0.29.3` (`libm 0.2.16`) | MIT OR Apache-2.0 | `Vec2`/`Vec3`/`Vec4`/`Quat`/`Mat4` `implements Eq` value structs, dot/cross/normalize/lerp/transform |
| `rust:unicode_segmentation` | `unicode-segmentation 1.13.3` | MIT OR Apache-2.0 | `graphemes`, `graphemeCount`, `words`, `sentences` |
| `rust:semver` | `semver 1.0.28` | MIT OR Apache-2.0 | `SemVer` struct, `parse`, `matches`, `compare`, `maxMatching` |
| `rust:base64` | `base64 0.22.1` | MIT OR Apache-2.0 | `encodeStandard`, `decodeStandard`, `encodeUrlSafe`, `decodeUrlSafe` |
| `rust:hex` | `hex 0.4.3` | MIT OR Apache-2.0 | `encode`, `encodeUpper`, `decode` |
| `rust:sha2` | `sha2 0.10.9` | MIT OR Apache-2.0 | `sha256`, `sha256Hex`, `sha512`, `sha512Hex` |
| `rust:crc32fast` | `crc32fast 1.5.5` | MIT OR Apache-2.0 | `hash`, `hashWithSeed` |
| `rust:url` | `url 2.5.9` | MIT OR Apache-2.0 | `ParsedUrl`, `QueryParam`, `parse`, `join`, `queryPairs` |
| `rust:oxi_algo` | bundled pure Rust | MIT OR Apache-2.0 | `sortBy<T>`, `binarySearchBy<T>`, `filterBy<T>`, `clampValI32`/`F64`, `visitI32`/`Strings`, `IntBag` class, `noopAdd` |

Example checked program:

```oxs
import { Log } from "host:log";
import { Vec3, vec3Cross } from "rust:glam";
import { matches } from "rust:semver";
import { convertTz } from "rust:jiff";

@rust("glam", "semver", "jiff")
export function main(log: Log): void {
  const a: Vec3 = { x: 1.0f32, y: 0.0f32, z: 0.0f32 };
  const b: Vec3 = { x: 0.0f32, y: 1.0f32, z: 0.0f32 };
  const c = vec3Cross(a, b);
  const ok = matches("^1.0", "1.4.2");
  const tz = convertTz("2026-06-15T10:00:00Z", "Europe/Warsaw");
  let okStr = "false";
  switch (ok.kind) {
    case "ok":
      okStr = `${ok.value}`;
    case "err":
      okStr = ok.error;
  }
  let tzStr = "";
  switch (tz.kind) {
    case "ok":
      tzStr = tz.value;
    case "err":
      tzStr = tz.error;
  }
  log.write(2, `${c.z}:${okStr}:${tzStr}`);
}
```

## 5. Measurements (Observed)

- **Wasm artifact sizes** (`opt-level = "s"`, `lto = true`, stripped):
  - `oxiscript_rc.wasm`: `77,381` B (`104,034` B debug)
  - `oxiscript_rtbridge_core.wasm` (`miniz`, `regex`, `json`): `1,073,866` B (`1,617,488` B debug)
  - `oxiscript_rtbridge.wasm` (full 15-module bridge): `2,628,336` B (`3,796,602` B debug)
  - Linked `Target::Server` user module (`noopAdd` benchmark): `2,490,234` B (< 4 MiB limit).
- **Boundary crossing overhead** (`wasmi` deterministic fuel, `rust_bindgen_e2e::large_data_determinism_and_fuel_measurement`):
  - Single exported `bench_one()` calling `noopAdd(40, 2)`: `14` fuel units total.
  - 1,000-iteration loop calling local OxiScript `localAdd`: `36,040` fuel units (`36` fuel/iter).
  - 1,000-iteration loop calling Rust `noopAdd` across Wasm boundary: `40,040` fuel units (`40` fuel/iter) -> **4 extra wasmi instructions per scalar boundary crossing** (`noopAdd` shim thunk + `raw_oxi_algo_noop_add` + `oxb_oxi_algo_noop_add`).

## 6. Pending Lead Verification (Native / w2c2 / ESP32)

The following suites require `OXI_W2C2_SRC`, `OXI_REQUIRE_W2C2`, or `OXI_NATIVE_HOST_LIB` (disallowed in this session's sandbox policy) or target hardware and should be run by the lead:
- Native/w2c2 differential suite in `oxiscript-native` / `oxiscript-perf` (`cargo test -p oxiscript-native --release` with `OXI_W2C2_SRC` / `OXI_REQUIRE_W2C2=1`) against binaries linked with `rust:` crates (`oxiscript_rtbridge` + `trunc_sat` core lowering).
- `OXB_WASM` direct blob verification tests (`oxiscript-rtbridge` `--test wasm --test bad_actor_8n_r2` with built `oxiscript_rtbridge_core.wasm` / `oxiscript_rtbridge.wasm`).
- ESP32 target memory/flash size verification for device-profile builds.
