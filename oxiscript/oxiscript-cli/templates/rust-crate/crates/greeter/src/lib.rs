//! Example local Rust crate for OxiScript (`rust:./crates/greeter`).

/// Format a friendly greeting from Rust.
pub fn greet(name: &str) -> String {
    format!("Hello from Rust, {name}!")
}

/// Inclusive integer sum `[start, end]`.
pub fn sum_range(start: i32, end: i32) -> i64 {
    if start > end {
        return 0;
    }
    let s = i64::from(start);
    let e = i64::from(end);
    (e - s + 1) * (s + e) / 2
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn greeter_works() {
        assert_eq!(greet("world"), "Hello from Rust, world!");
        assert_eq!(sum_range(1, 5), 15);
        assert_eq!(sum_range(5, 1), 0);
    }
}
