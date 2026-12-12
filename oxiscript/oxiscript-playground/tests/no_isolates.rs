//! The isolate layer (stage 8.4) is an operator capability: `oxi run` grants `host:iso` to the root of a
//! network, the playground and `OxiUI` page scripts never do. Structurally: the playground's host list does
//! not contain `host:iso`, `host:tx` or `host:rx`, so a program that imports them does not even check.
use oxiscript_playground::check_json;

#[test]
fn the_playground_does_not_know_the_isolate_interfaces() {
    for (module, name) in [("host:iso", "Iso"), ("host:tx", "Tx"), ("host:rx", "Rx")] {
        let src = format!("import {{ {name} }} from \"{module}\";\n\nexport function main(x: {name}): void {{\n}}\n");
        let v: serde_json::Value = serde_json::from_str(&check_json(&src)).expect("json");
        assert_eq!(v["ok"], false, "{module} must not check in the playground: {v}");
    }
}
