#![allow(clippy::doc_markdown)]
//! Stage 8.Lim: `@limits(...)` on `main` (resource request, D-44): placement and value checks.
mod common;
use common::codes;
use oxiscript_abi::limits::{FuelRequest, LimitsRequest};
use oxiscript_check::limits_attr::request_of_module;

fn req(src: &str) -> Option<LimitsRequest> {
    let (m, _) = oxiscript_syntax::parse_module(src);
    request_of_module(&m, src)
}

fn ok(src: &str) {
    let c = codes(src);
    assert!(c.is_empty(), "{c:?} for\n{src}");
}
fn has(src: &str, code: &str) {
    let c = codes(src);
    assert!(c.iter().any(|(k, _)| k == code), "wanted {code}, got {c:?} for\n{src}");
}

#[test]
fn valid_requests() {
    ok("@limits(fuel: 50000000)\nexport function main(): void {}\n");
    ok("@limits(fuel: 5000000, pump_fuel: 9000000, memory: 64)\nexport function main(): void {}\n");
    ok("@limits(fuel: \"unlimited\")\nexport function main(): void {}\n");
    ok("@limits(memory: 1,)\nexport function main(): void {}\n");
    ok("@limits(module: 4)\nexport function main(): void {}\n");
    ok("@limits(fuel: 1000, module: 8)\nexport function main(): void {}\n");
}

#[test]
fn request_is_read_from_main_only() {
    assert_eq!(req("@limits(fuel: \"unlimited\")\nexport function main(): void {}\n"), Some(LimitsRequest { fuel: Some(FuelRequest::Unlimited), ..Default::default() }));
    assert_eq!(req("@limits(module: 6)\nexport function main(): void {}\n"), Some(LimitsRequest { module_mib: Some(6), ..Default::default() }));
    assert_eq!(req("export function main(): void {}\n"), None);
    // a duplicated or malformed attribute yields no request (the checker reports it)
    assert_eq!(req("@limits(fuel: 1)\n@limits(fuel: 2)\nexport function main(): void {}\n"), None);
    assert_eq!(req("@limits(fuel: 0)\nexport function main(): void {}\n"), None);
    // an attribute on another function is not a request
    assert_eq!(req("@limits(fuel: 9)\nexport function other(): void {}\nexport function main(): void {}\n"), None);
}

#[test]
fn malformed_requests_are_e0430() {
    for bad in [
        "@limits(fuel: 0x10)\nexport function main(): void {}\n",
        "@limits(fuel: 0b101)\nexport function main(): void {}\n",
        "@limits(fuel: 1_000)\nexport function main(): void {}\n",
        "@limits(fuel: 050)\nexport function main(): void {}\n",
        "@limits(memory: 0x10)\nexport function main(): void {}\n",
        "@limits()\nexport function main(): void {}\n",
        "@limits(5)\nexport function main(): void {}\n",
        "@limits(fuel: 0)\nexport function main(): void {}\n",
        "@limits(fuel: 1125899906842625)\nexport function main(): void {}\n",
        "@limits(fuel: 99999999999999999999999999)\nexport function main(): void {}\n",
        "@limits(fuel: 5u8)\nexport function main(): void {}\n",
        "@limits(fuel: true)\nexport function main(): void {}\n",
        "@limits(fuel: unlimited)\nexport function main(): void {}\n",
        "@limits(fuel: \"Unlimited\")\nexport function main(): void {}\n",
        "@limits(fuel: \"unlimited\\u{200b}\")\nexport function main(): void {}\n",
        "@limits(fuel: \"\u{0644}\u{0627}\")\nexport function main(): void {}\n",
        "@limits(memory: \"unlimited\")\nexport function main(): void {}\n",
        "@limits(memory: 4096)\nexport function main(): void {}\n",
        "@limits(pump_fuel: \"unlimited\")\nexport function main(): void {}\n",
        "@limits(fuel: \"unlimited\", pump_fuel: 5)\nexport function main(): void {}\n",
        "@limits(fuel: 1, fuel: 2)\nexport function main(): void {}\n",
        "@limits(Fuel: 1)\nexport function main(): void {}\n",
        "@limits(wall: 1)\nexport function main(): void {}\n",
        "@limits(module: 0)\nexport function main(): void {}\n",
        "@limits(module: 4096)\nexport function main(): void {}\n",
        "@limits(module: \"4\")\nexport function main(): void {}\n",
        "@limits(module: \"unlimited\")\nexport function main(): void {}\n",
        "@limits(module_mib: 4)\nexport function main(): void {}\n",
        "@limits(module: 1, module: 2)\nexport function main(): void {}\n",
    ] {
        has(bad, "OXS-E0430");
    }
}

#[test]
fn negative_is_a_syntax_error_not_a_request() {
    let c = codes("@limits(fuel: -1)\nexport function main(): void {}\n");
    assert!(c.iter().any(|(k, _)| k.starts_with("OXS-E00")), "{c:?}");
}

#[test]
fn placement() {
    // only on `export function main`
    has("@limits(fuel: 1)\nexport function helper(): void {}\nexport function main(): void {}\n", "OXS-E0430");
    has("@limits(fuel: 1)\nfunction main(): void {}\n", "OXS-E0430");
    has("@limits(fuel: 1)\nconst x: i32 = 1;\nexport function main(): void {}\n", "OXS-E0430");
    has("@@limits(fuel: 1);\nexport function main(): void {}\n", "OXS-E0123");
    // a duplicate is a conflict
    has("@limits(fuel: 1)\n@limits(fuel: 2)\nexport function main(): void {}\n", "OXS-E0431");
    // combined with other attributes
    ok("@limits(fuel: 1)\n@inline\nexport function main(): void {}\n");
}
