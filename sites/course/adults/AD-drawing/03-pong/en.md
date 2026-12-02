---
title: Project: Pong
summary: Finish a game of Pong: the ball must bounce off the right paddle and a miss must raise the opponent's score.
checks:
  check_hit: After 20 frames the ball has bounced off the right paddle and flies left
  check_score: After 300 frames the paddles, the ball and the scores are as expected
---
**Goal.** You will finish a game of Pong: two paddles, a ball and a score. You need the animation of AD.2 and `if` conditions. A `class` (like a `struct`, but shared: every part of the program sees the same one) has no lesson of its own yet; the starter code shows how it is used.

This lesson has a different rhythm: you get an almost finished program and complete one missing part. That is how work goes in practice: you read first, then you change. The game plays against itself. The canvas does not pass keyboard or mouse to a program yet, so steering is not part of the task. Both paddles are slow and sometimes miss.

The **{{state}}** of the game lives in the class `{{gameType}}`: the ball's position `bx`, `by`, its speed `vx`, `vy`, two paddles and their scores. The method `{{stepFn}}` changes it by one frame and `{{drawFn}}` draws it. `class` is a good choice here, because `{{gameType}}` is one thing that `main` and the callback share.

A **{{collision}}** of the ball and a paddle is a question: does the ball height `by` lie between the top of the paddle `y` and its bottom `y + 40.0`? If so, we bounce the ball (`vx = -vx`). If not, the opponent gets a point.

Start by running the starter code. On the left everything works: the ball bounces off the left paddle and a miss counts as a point. On the right the ball disappears from the canvas.

## Predict

:::predict
id: p_hit
q: The ball has `by = 100.0`, and the right paddle has `y = 80.0` and height 40.0. Does the ball hit the paddle?
options:
- Yes: 100.0 is between 80.0 and 120.0
- No: 100.0 is greater than 80.0
- No: the ball must be exactly at `y`
answer: 1
tags:
- -
- hit_test
- hit_test
explain: The paddle covers the heights from `y` to `y + 40.0`, that is from 80.0 to 120.0. A ball at 100.0 is inside this range, so it hits. A hit needs two comparisons together: `by >= y` and `by <= y + 40.0`.
why:
- Yes. The paddle covers heights from 80.0 to 120.0, and 100.0 is inside. A hit is two comparisons at once: `by >= y` and `by <= y + 40.0`.
- No. `by > y` alone is not enough: the ball may also be past the bottom of the paddle. Both ends of the range are needed.
- No. The paddle is 40.0 tall, so every ball from `y` to `y + 40.0` hits it, not only one exactly at `y`.
:::

:::predict
id: p_vx
q: The ball reaches the right paddle with `vx = 3.0` and hits it. What is `vx` after the bounce?
value: -3.0
tag: no_paddle_hit
explain: A bounce reverses the horizontal direction, so `vx = -vx`. 3.0 becomes -3.0 and the ball flies left, just as fast.
whyWrong: A bounce reverses the horizontal direction but not the speed: `vx = -vx`. 3.0 becomes -3.0, not 0 and not 3.0. The ball flies back just as fast.
:::

## Trace the bounce

A simplified model of the right edge, with whole numbers: the bounce line is at 144.

:::trace
id: tr_edge
tag: no_paddle_hit
q: Type the values after every line that runs.
code:
  let bx = 150;
  let vx = 3;
  bx = bx + vx;
  if (bx > 144) {
    vx = -vx;
    bx = 144;
  }
vars: bx, vx
rows:
- 1 | 150 | -
- 2 | =150 | 3
- 3 | 153 | =3
- 5 | =153 | -3
- 6 | 144 | =-3
explain: The ball first crosses the line (153), so the condition is true: the speed changes sign and the ball goes back to the line 144.
hint: When the condition is true, both lines of the block run: `vx` flips its sign and `bx` goes back onto the line 144. The row after the move shows the ball past the line.
:::

## A worked example with a plan

The left edge in the starter code has the same plan that you need on the right: (1) has the ball passed the line, (2) a hit: bounce and put it on the line, (3) a miss: a point for the opponent and a new serve.

## Fill the gaps

:::faded
id: fd_hit
tag: hit_test
q: The hit test as a function: a ball at height `by` hits a paddle whose top is at `y`.
code:
  function {{hitFn}}(by: f64, y: f64): bool {
    return by >= ___ && by <= y + ___;
  }
answers:
- y
- 40.0
explain: The bottom edge is the top plus the height of the paddle, that is y + 40.0. The two comparisons joined by `&&` must both be true.
hint: A hit needs two comparisons joined by `&&`: the ball is at least at the top of the paddle `y` and at most at its bottom, which is `y` plus the height 40.0.
:::

## Put the lines in order

:::parsons
id: ps_edge
tag: no_paddle_hit
q: Put the block of the left edge from the starter code in order.
lines:
  if (this.bx < 16.0) {
    if (this.by >= this.{{leftP}}.y && this.by <= this.{{leftP}}.y + 40.0) {
      this.vx = -this.vx;
      this.bx = 16.0;
    } else {
      this.{{rightP}}.{{score}} = this.{{rightP}}.{{score}} + 1;
      this.{{serve}}(true);
    }
  }
explain: First we check whether the ball passed the line. Inside: a hit bounces the ball, and in the `else` a miss gives a point and a new serve.
hint: The outer `if` asks whether the ball went past the line, the inner one whether it hit the paddle, and the `else` of the inner one handles the miss.
:::

## Change it and see

In the starter code change the speed of the right paddle `1.3` to `0.3` (it is in the call of `{{chase}}`). Run it and look at the score after a few dozen seconds. Who wins, and why?

## Your turn

Write the missing block of the right edge where the comment is. It is the mirror of the left block: the ball is past the line `w - 16.0`, a hit bounces it and puts it on the line, and a miss gives a point to the left paddle and serves the ball to the left (`{{serve}}(false)`). Two checks compare the picture after 20 and after 300 frames.
