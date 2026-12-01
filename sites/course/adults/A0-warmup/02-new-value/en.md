---
title: A variable can change
summary: The sign = stores a new value and the old one is gone. Trace a balance, then update one.
checks:
  check_100: With the balance set to 100, the program shows 120
  check_0: With the balance set to 0, it shows 20
---
**Goal.** You will see that the value of a variable can change, that `=` stores the new value and the old one is gone, and you will update a bank balance in a program of your own.

**Update.** A line without `let` does not create a variable: it stores a new value in one that already exists. This is called an **{{assignment}}**.

```oxs
let {{points}} = 10;
{{points}} = 15;
```

The old value, 10, is gone. Now the more useful form: the right side is calculated **first**, with the current value, and only then is the result stored back.

```oxs
let {{points}} = 10;
{{points}} = {{points}} + 5;
```

{{ps:=}}, so the second line says "{{points}} becomes {{points}} plus 5". That is an **{{update}}**: take the current value, add 5, store the result back. In mathematics `x = x + 5` can never be true, but in a program the sign `=` is not a statement of fact: it is an instruction that does something.

**Copy.** When a line stores one variable in another, the second variable gets a **{{copy}}** of the value from that moment. It does not follow the first one afterwards.

```oxs
let {{balance}} = 100;
let {{oldBalance}} = {{balance}};
{{balance}} = 150;
```

**Showing a number.** `{{show}}` writes text. To write a number, put the variable into a **{{template}}**: text in backticks, with the variable between `${` and `}`.

```oxs
let {{points}} = 15;
{{show}}(`{{msgPoints}}${{{points}}}`);
```

This writes {{msgPoints}}15. The backtick is the key left of 1 on many keyboards; on a phone look in the symbols page of the keyboard.

## Predict

:::predict
id: p_update
q: What will this program write?
code:
  let {{balance}} = 100;
  {{balance}} = {{balance}} + 50;
  {{show}}(`${{{balance}}}`);
options:
- 150
- 100
- 50
answer: 1
tags:
- -
- equation_reading
- -
why:
- Right. The right side is calculated first with the current value, 100 + 50 = 150, and that result is stored in `{{balance}}`. The old 100 is gone.
- This is the "it cannot be true, so nothing happens" reading. In mathematics `x = x + 50` has no solution, but here `=` is an instruction, not a claim: it calculates the right side and stores it, so the value does change.
- This keeps only the 50 from the right side. The right side is `{{balance}} + 50`, so the current value of `{{balance}}` is part of what is calculated before storing.
verify: output
explain: An assignment first calculates the right side using the values the variables have now, and only then stores the result under the name on the left.
:::

:::predict
id: p_copy
q: What will this program write?
code:
  let {{balance}} = 100;
  let {{oldBalance}} = {{balance}};
  {{balance}} = 150;
  {{show}}(`${{{oldBalance}}}`);
options:
- 100
- 150
- 250
answer: 1
tags:
- -
- copy_is_link
- -
why:
- Right. `let {{oldBalance}} = {{balance}};` copied the value 100 at that moment. Changing `{{balance}}` afterwards does not touch the copy.
- This treats `{{oldBalance}}` as another name for `{{balance}}`, so it would always show the newest value. A variable is not a link: each one holds its own value, and the copy stayed at 100.
- This adds the two values together. Nothing in the program adds them: the last line only writes the value held by `{{oldBalance}}`.
verify: output
explain: Storing one variable in another copies the value of that moment. After that the two variables are independent.
:::

:::predict
id: p_read
q: How do you read the line `{{balance}} = {{balance}} + 50;` aloud?
options:
- {{balance}} is equal to {{balance}} plus 50
- {{balance}} becomes {{balance}} plus 50
- {{balance}} plus 50 becomes {{balance}}
answer: 2
tags:
- equation_reading
- -
- -
why:
- This is how an equation from maths is read, and the sentence is false for every number. In a program the sign `=` is read "becomes" so that it sounds like what it does.
- Right. Reading `=` as "becomes" makes the direction clear: the name on the left becomes the value calculated on the right.
- The direction is reversed. The calculation is on the right and the name that receives the result is on the left, so it is the name that "becomes" something.
explain: Read `=` as "becomes". The result of the right side goes into the name on the left, never the other way round.
:::

## Fill the table

One row for each line that runs. Each row shows the values after that line.

:::trace
id: tr_copy
q: Fill in the values after each line.
code:
  let {{balance}} = 80;
  let {{oldBalance}} = {{balance}};
  {{balance}} = {{balance}} - 30;
  {{show}}(`{{msgBalance}}${{{oldBalance}}}`);
vars: {{balance}}, {{oldBalance}}
rows:
- 1 | 80 | -
- 2 | =80 | 80
- 3 | 50 | =80
- 4 | =50 | =80
slip: Check line 3 again. It changes only `{{balance}}`: the right side is calculated from the current value of `{{balance}}`, and the copy in `{{oldBalance}}` keeps what it was. A line that only writes text (line 4) changes nothing.
explain: Line 2 copied 80 into `{{oldBalance}}`. Line 3 then calculated 80 - 30 = 50 and stored it in `{{balance}}` only, so the copy still holds 80, and that is what line 4 writes.
:::

## Put the lines in order

:::parsons
id: ps_points
q: Put the lines in an order that works: first the variable starts at 0, then 10 points are added, then the points are doubled, and last the program writes them.
lines:
  let {{points}} = 0;
  {{points}} = {{points}} + 10;
  {{points}} = {{points}} * 2;
  {{show}}(`{{msgPoints}}${{{points}}}`);
slip: Think about which lines need an earlier line. A variable must exist before it is used, and adding then doubling gives a different result than doubling then adding: the order of the updates matters.
explain: The variable is created first. Then each update uses the value the previous update left behind: 0 + 10 = 10, then 10 * 2 = 20. Swapped, you would get 0 * 2 + 10 = 10.
:::

## Fill the gaps

:::faded
id: fd_update
q: Complete the program so that it adds 5 to the balance and writes it.
code:
  let {{balance}} = 20;
  {{balance}} ___ {{balance}} + 5;
  {{show}}(`{{msgBalance}}${___}`);
answers:
- =
- {{balance}}
slip: The first gap is the sign that stores the result, the same one you used in `let`. The second gap is whatever you want to see in the output: the variable that holds the new balance, written without quotes.
explain: The sign `=` stores the calculated value in the name on its left, and the template shows the variable by its name, so it shows the new value.
:::

## Your turn

The starter holds a balance on the line that ends with `// {{input}}`. The checks change that line and run your program again, so do not type the number into your other lines. Write the lines below it: deposit 50, then withdraw 30, then write the balance as `{{msgBalance}}` followed by the number. Run it, then change the number on the first line and run it again to see the balance follow. Then press **Check answers**.
