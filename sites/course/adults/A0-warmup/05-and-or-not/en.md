---
title: And, or, not
summary: Combine two questions with && (both), || (at least one) and ! (the opposite).
checks:
  check_child: For a child who is not a member (age 10) the program shows true, false, false
  check_senior_member: For a member aged 70 it shows true, true, false
  check_adult: For a non-member aged 30 it shows false, false, true
  check_adult_member: For a member aged 30 it shows true, false, false
---
**Goal.** You will combine two yes-or-no questions into one. Real rules are rarely a single comparison: "a ticket is cheaper for a child **or** a member" has two parts. This is also the place where the everyday meaning of "or" and the program's meaning part ways.

Three signs combine conditions. Say each one aloud:

- `&&` is read "{{say:&&}}": true when **both** facts are true.
- `||` is read "{{say:||}}": true when **at least one** fact is true (possibly both).
- `!` is read "{{say:!}}": true when the fact is false. It turns `true` into `false` and back.

A truth table shows every case for two facts, A "the person is a child" and B "the person is a member":

| A | B | `A && B` | `A \|\| B` |
|---|---|---|---|
| `true` | `true` | `true` | `true` |
| `true` | `false` | `false` | `true` |
| `false` | `true` | `false` | `true` |
| `false` | `false` | `false` | `false` |

The `||` column differs from everyday speech in one row: when both facts are true. "Tea or coffee" usually means one of the two; `||` is `true` also when both are true. A **{{condition}}** built this way is a way of **{{combining}}**; to turn it around, put `!` in front and the whole thing in brackets: `!(A || B)`.

## Predict

:::predict
id: p_read
q: How do you read `||` aloud?
options:
- and
- or (either, or both)
- or (only one of the two)
answer: 2
tags:
- and_or_swapped
- -
- or_is_exclusive
why:
- That is the reading of `&&`. The sign `||` is the more generous one: it needs only one of the two facts to be true, not both.
- Right. `||` is true when the first fact is true, when the second is true, and also when both are true.
- This is the "tea or coffee" meaning. In a program `||` is also `true` when both facts are true; the sign for "exactly one of them" does not exist in this course.
explain: `&&` is read "and" (both must be true), `||` is read "or" (at least one is true, possibly both), `!` is read "not".
:::

:::predict
id: p_combo
q: What will this program write? The person is both aged 70 and a member.
code:
  let {{age}} = 70;
  let {{member}} = true;
  {{show}}(`${{{age}} >= 65 || {{member}}}`);
  {{show}}(`${{{age}} >= 65 && {{member}}}`);
  {{show}}(`${!{{member}}}`);
options:
- true / true / false
- false / true / false
- true / false / true
answer: 1
tags:
- -
- or_is_exclusive
- and_or_swapped
why:
- Right. Both facts are true, so `||` gives `true` (at least one), `&&` gives `true` (both), and `!{{member}}` turns `true` into `false`.
- This gives `false` for `||` because both facts are true, as if `||` meant "exactly one of the two". It does not: `||` is `true` when at least one fact is true, and both facts count.
- This gives `false` for `&&` and `true` for `!{{member}}`. Both facts are true, so `&&` is `true`, and `!` of `true` is `false`: the sign turns the answer round.
verify: output
explain: With both facts true, `||` is true (at least one), `&&` is true (both) and `!` turns the true fact into false.
:::

:::predict
id: p_not
q: What does `!(3 > 5)` give? Type `true` or `false`.
value: true
tag: not_forgotten
whyWrong: If you typed false, you may have looked at `3 > 5`, which is `false`, and forgotten the `!` in front. The `!` turns the answer round: not false is true.
explain: `3 > 5` is `false`, and `!` turns `false` into `true`.
:::

## Fill the table

:::trace
id: tr_rule
q: Fill in the values after each line.
code:
  let {{age}} = 30;
  let {{member}} = true;
  let {{reduced}} = {{age}} < 18 || {{member}};
  {{member}} = false;
  {{reduced}} = {{age}} < 18 || {{member}};
vars: {{age}}, {{member}}, {{reduced}}
rows:
- 1 | 30 | - | -
- 2 | =30 | true | -
- 3 | =30 | =true | true
- 4 | =30 | false | =true
- 5 | =30 | =false | false
slip: Work out the two facts of each `||` first. In line 3 the age is not under 18 but the person is a member, so one fact is true. In line 5 the membership has been changed to false, so neither fact is true. Line 4 only changes the membership: the stored answer stays until a line calculates it again.
explain: In line 3 `30 < 18` is false and the member is true: at least one fact is true, so `true`. Line 4 changes only `{{member}}`. In line 5 both facts are false, so `||` gives `false`.
:::

## Put the lines in order

:::parsons
id: ps_rules
q: Put the lines in an order that works: the age and the membership first, then the question "is the person a member aged at least 65?", then the question "is the person not a member?".
lines:
  let {{age}} = 70;
  let {{member}} = true;
  {{show}}(`${{{age}} >= 65 && {{member}}}`);
  {{show}}(`${!{{member}}}`);
slip: Both values have to exist before a question uses them. After that follow the order of the two questions in the task: first the one with both facts, then the one with `!`.
explain: The two `let` lines come first because every question uses them. Then "a member aged at least 65" needs both facts (`&&`), and "not a member" is the opposite of one fact (`!`).
:::

## Fill the gaps

:::faded
id: fd_signs
q: Complete the program. The first line asks whether the person is a child or a member, the second whether the person is a member aged at least 65, the third whether the person is not a member.
code:
  let {{age}} = 70;
  let {{member}} = true;
  {{show}}(`${{{age}} < 18 ___ {{member}}}`);
  {{show}}(`${{{age}} >= 65 ___ {{member}}}`);
  {{show}}(`${___{{member}}}`);
answers:
- ||
- &&
- !
slip: Ask for each line whether ONE true fact is enough or whether BOTH are needed. "Or" needs one, "and" needs both. The last line asks for the opposite of a single fact, which is the sign you put in front of it.
explain: "A child or a member" is `||`, "a member aged at least 65" is `&&` (both facts), and "not a member" puts `!` in front of the fact.
:::

## Your turn

The starter stores an age and a membership on the lines that end with `// {{input}}`. The checks change both lines and run your program again, so every combination is tried. Write three lines below them, one answer per line, each shown with a template:

1. a **reduced ticket**: the person is under 18 **or** a member,
2. a **member bonus**: the person is a member **and** at least 65,
3. a **full price**: the opposite of line 1. Put the condition of line 1 in brackets and `!` in front.

Then press **Check answers**. The checks are named after the people they try, so you can see which combination of facts your rule gets wrong.
