---
title: When something can go wrong
summary: Result, Ok and Err, and switch to look inside one.
checks:
  check_divide_ok: divide(10, 2) is Ok(5)
  check_divide_zero: divide(1, 0) is an Err with a clear text
  check_describe: describe() tells what happened
---
Some things cannot always work: dividing by zero, reading a number from text that is not a number, opening a file that is not there. Many languages "throw an exception" and the program falls over. OxiScript has no exceptions. A function that can fail says so in its type:

```oxs
function half(n: i32): Result<i32, string> {
  if (n % 2 !== 0) {
    return Err("odd number");
  }
  return Ok(n / 2);
}
```

`Result<i32, string>` means: "either it worked and here is an `i32`, or it failed and here is a `string` saying why". You make the two cases with `Ok(value)` and `Err(reason)`.

## Looking inside

The caller has to deal with both cases. A `switch` looks at the `kind` of the result and runs the matching `case`. In the `"ok"` case the answer is `r.value`, in the `"err"` case the reason is `r.error`:

```oxs
function show(n: i32): string {
  const r = half(n);
  switch (r.kind) {
    case "ok":
      return `half is ${r.value}`;
    case "err":
      return `no: ${r.error}`;
  }
}
```

The `switch` must cover every case, and the cases do not fall through into each other. If you leave one out, the editor tells you. That is the point: you cannot forget the failure.

## Your turn

1. `divide(a, b)`: `Err("cannot divide by zero")` when `b` is 0, otherwise `Ok` of the result.
2. `describe(a, b)`: call `divide`, then use a `switch`. Success gives `"10 / 2 = 5"` style text, failure gives `"error: "` followed by the reason.

:::details Hint
In `describe`: `const r = divide(a, b);`, then `switch (r.kind)` with `case "ok":` returning a template with `${r.value}` and `case "err":` returning one with `${r.error}`.
:::
