---
title: Errors that travel
summary: The ? operator passes an error up to the caller, so the happy path stays readable.
checks:
  check_age_ok: parseAge(" 42 ") is Ok(42)
  check_age_range: parseAge("200") is Err("age out of range")
  check_age_text: parseAge("abc") is an Err
  check_sum: sumAges adds two ages, or passes on the first error
  check_describe: describeAge() writes a sentence for the user
---
In lesson 5 you opened every `Result` with a `switch`. Imagine a function that makes three steps that can each fail. Three `switch`es nested inside each other would bury what the function is for. The question mark does the common thing for you:

```oxs
import { trim, parseInt32 } from "std/string";

function readTwice(s: string): Result<i32, string> {
  const n = parseInt32(trim(s))?;
  return Ok(n * 2);
}
```

`parseInt32(...)?` means: "if this worked, give me the value and carry on; if it failed, **stop here and return that same error** from my function". The line reads as if nothing could go wrong, yet nothing is ignored.

Two rules. There is **no space** before the question mark: `f()?` is the try operator, while `c ? a : b` (with spaces) is a different thing, the choice you know from other languages. And `?` only works inside a function that itself returns a `Result` with the **same error type**. Here both use `string`. If the types differ, convert the error with a `switch` first; the compiler will say so (code `OXS-E0104`).

At the edge of the program, where there is nobody left to pass the error to, you finally open it with a `switch` and tell the user. That is what `describeAge` does.

## Your turn

1. `parseAge(s)`: trim and read the number with `?`. If it is below 0 or above 150, give `Err("age out of range")`; otherwise `Ok` of the age.
2. `sumAges(a, b)`: use `parseAge` twice with `?`, add the results.
3. `describeAge(s)`: `switch` on the result: `"age 42"` or `"error: ..."` with the reason.

:::details Hint
`const n = parseInt32(trim(s))?;` then an `if (n < 0 || n > 150)` that returns the `Err`. `sumAges` needs just `const x = parseAge(a)?;`, `const y = parseAge(b)?;` and `return Ok(x + y);`.
:::
