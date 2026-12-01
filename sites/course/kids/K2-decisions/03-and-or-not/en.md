---
title: And, or, not
summary: Join facts that are true or false with and, or and not. Use real facts, such as rain and an umbrella, to read the answers.
checks:
  check_gate_1: With the key and no curse, the gate opens
  check_gate_2: With no key and no curse, the gate stays shut
  check_gate_3: With the key and a curse, the gate stays shut
  check_gate_4: With no key and a curse, the gate stays shut
---
**Goal.** At the end you can join two facts into one question, and you can tell when it is `true`.

**You need:** `true`, `false` and `if` and `else` from the earlier lessons.

A **fact** is something that is either true or false: "it is raining", "the hero has the key". A program keeps a fact in a variable, as `true` or `false`. Three signs join facts. Each has its reading: {{ps:&&}}. {{ps:||}}. {{ps:!}}.

```oxs
// {{cFacts}}
let {{rain}} = true;
let {{umbrella}} = false;
// {{cDecide}}
{{show}}(`${{{rain}} && {{umbrella}}}`);
{{show}}(`${{{rain}} || {{umbrella}}}`);
{{show}}(`${!{{umbrella}}}`);
```

This program writes `false`, `true`, `true`. The **truth table** below lists every combination of two facts. Read it row by row with real facts: A = "it rains", B = "I have an umbrella".

| A rain | B umbrella | `A && B` and | `A \|\| B` or | `!B` not B |
|---|---|---|---|---|
| true | true | true | true | false |
| true | false | false | true | true |
| false | true | false | true | false |
| false | false | false | false | true |

* **and** (`&&`): true only when **both** facts are true.
* **or** (`||`): true when **at least one** fact is true. When both are true it is true as well. Not like in speech: "tea or coffee" often means one of the two, but in a program `||` allows both.
* **not** (`!`): turns the answer around.

**Two questions in one.** To say "age more than 10 and less than 15", write the two questions separately and join them: `{{age}} > 10 && {{age}} < 15`. The form `10 < {{age}} < 15`, as in maths, is **not allowed**: the checker rejects it.

## Predict

:::predict
id: p_read
q: How do you read `{{rain}} || {{clouds}}` aloud?
options:
- rain or clouds, or both
- rain or clouds, but not both
- rain and clouds
answer: 1
tags:
- -
- or_exclusive
- and_vs_or
why:
- Yes. `||` is true when at least one fact is true, and also when both are true.
- No. That is how "or" often sounds in speech. In a program `||` is also true when both facts are true.
- No. That is `&&`. For `||` one fact is enough.
explain: `||` is read "or (either, or both)".
:::

:::predict
id: p_and
q: It rains and the hero has no umbrella. What will this program write?
code:
  let {{rain}} = true;
  let {{umbrella}} = false;
  {{show}}(`${{{rain}} && {{umbrella}}}`);
options:
- true
- false
answer: 2
tags:
- and_vs_or
- -
why:
- No. `&&` needs both facts to be true. Here only the rain is true, so it is not enough.
- Yes. The umbrella fact is false, and `&&` is true only when both are true.
verify: output
:::

:::predict
id: p_or
q: It rains and it is cloudy. What will this program write?
code:
  let {{rain}} = true;
  let {{clouds}} = true;
  {{show}}(`${{{rain}} || {{clouds}}}`);
options:
- true
- false
answer: 1
tags:
- -
- or_exclusive
why:
- Yes. At least one fact is true, so `||` is true. It does not matter that both are.
- No. Many people think "or" means one of the two. In a program `||` is true also when both facts are true.
verify: output
:::

:::predict
id: p_chain
q: Which line asks "age more than 10 and less than 15"?
options:
- {{age}} > 10 && {{age}} < 15
- 10 < {{age}} < 15
- {{age}} > 10 || {{age}} < 15
answer: 1
tags:
- -
- comparison_chain
- and_vs_or
why:
- Yes. Two separate questions, joined with `&&`: both must be true.
- No. This chain is written as in maths, but the program rejects it. Each comparison needs its own two sides, so write two questions and join them.
- No. With `||` it is enough that one question is true, and every number is either more than 10 or less than 15. Joined with `||`, the question would be true for every age.
:::

## Run it

Type the program from the start of this lesson into the editor and press **Run**. Then change `true` and `false` in the first two lines, and read the answers with the table.

## Follow the program

:::trace
id: tr_logic
q: Fill in the table. What does the program write after each line?
code:
  let {{rain}} = true;
  let {{umbrella}} = false;
  {{show}}(`${{{rain}} && {{umbrella}}}`);
  {{show}}(`${{{rain}} || {{umbrella}}}`);
  {{show}}(`${!{{umbrella}}}`);
vars: writes
rows:
- 3 | false
- 4 | true
- 5 | true
explain: Only the rain is true. "And" needs both, so false. "Or" needs one, so true. "Not" turns the false umbrella into true.
hint: Replace the names by their values, then use the table above. Write true or false in small letters.
:::

## Put the lines in order

:::parsons
id: ps_gate
q: Put the lines in order. Rules: the key comes first, then the curse, then the decision with the gate opening before the shut gate.
lines:
  let {{key}} = true;
  let {{cursed}} = false;
  if ({{key}} && !{{cursed}}) {
    {{show}}("{{msgGateOpen}}");
  } else {
    {{show}}("{{msgGateShut}}");
  }
explain: The facts must exist before the decision uses them. The condition joins two facts, and the first block runs when the condition is true.
hint: The two facts come first. Then the line with `if`, its first block, the line with `else`, the second block, and the closing bracket.
:::

## Fill the gaps

:::faded
id: fd_join
q: Complete the program. The hero takes the umbrella when it rains or it is cloudy. Then the second decision writes when there is no rain.
code:
  let {{rain}} = true;
  let {{clouds}} = false;
  if ({{rain}} ___ {{clouds}}) {
    {{show}}("{{msgUmbrella}}");
  }
  if (___{{rain}}) {
    {{show}}("{{msgNoUmbrella}}");
  }
answers:
- ||
- !
explain: "Or" is `||`: one fact is enough. "Not" is `!`: it turns the rain around, so the block runs when there is no rain.
hint: The first gap needs "or": two vertical bars. The second gap needs "not": one character before the name.
:::

## Your turn

The editor has two facts: the hero has the key, and the hero is cursed. Below them, write a decision. The gate opens (`{{msgGateOpen}}`) when the hero has the key **and** is **not** cursed. In every other case it stays shut (`{{msgGateShut}}`). The checks try all four combinations of the two marked lines (they end with `// {{input}}`). Then press **Check answers**.
