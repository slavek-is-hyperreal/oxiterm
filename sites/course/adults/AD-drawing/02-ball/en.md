---
title: A ball that bounces off the floor
summary: A struct holds the state of a ball, a method changes it by one frame, and a callback repeats it every frame.
checks:
  check_fall: After 12 frames the ball is where it should be
  check_bounce: After 40 frames the ball has bounced off the floor
  check_later: After 120 frames the picture is the expected one
---
**Goal.** You will animate a ball that falls and bounces. You need the drawing of AD.1. A `struct` (several named numbers kept together) with a `mutating` method (one that may change them) has no lesson of its own yet: read the program below as a model, the comments say what each part does.

An animation is a picture that changes. A program cannot wait, though: it calls `canvas.on_frame(function)` and hands the canvas a **{{callback}}**, a function that the canvas itself calls every **{{frame}}** (about 30 times a second) with its number. The frame number is the only clock a program may use: the same program draws the same picture after N frames on every computer, so it can be checked.

The **{{state}}** of the ball (where it is and how fast it moves) is two numbers in a `struct`: `x` and `vx`. A `mutating` method changes this state by one frame.

```oxs
import { Canvas } from "host:canvas";

struct {{ballType}} {
  // {{cBallState}}
  x: f64;
  vx: f64;

  mutating {{stepFn}}({{floor}}: f64): void {
    // {{cBallMove}}
    this.x = this.x + this.vx;
    // {{cBallWall}}
    if (this.x > {{floor}}) {
      this.x = {{floor}};
      this.vx = -this.vx;
    }
  }
}

export function main({{canvasVar}}: Canvas): void {
  let {{ball}}: {{ballType}} = { x: 10.0, vx: 3.0 };
  {{canvasVar}}.on_frame(({{frameVar}}: i64) => {
    // {{cBallFrame}}
    {{ball}}.{{stepFn}}(150.0);
    {{canvasVar}}.clear({{canvasVar}}.rgb(255, 255, 255));
    {{canvasVar}}.circle({{ball}}.x, 50.0, 6.0, {{canvasVar}}.rgb(40, 90, 200), true);
  });
}
```

The arrow function in `on_frame` uses `{{ball}}` from `main`. A `struct` is a value, but there is one `let` variable and the function changes it.

## Predict

:::predict
id: p_dir
q: In the example program the ball has `vx: 3.0` and reaches the wall at 150. What happens to `vx` at the bounce?
options:
- It changes sign: from 3.0 to -3.0, so the ball flies left
- It becomes 0.0 and the ball stops
- Nothing, `vx` stays 3.0 and the ball leaves the canvas
answer: 1
tags:
- -
- bounce_sign
- bounce_sign
explain: The line `this.vx = -this.vx;` flips the sign of the speed. From the next frame x gets smaller.
why:
- Yes. `this.vx = -this.vx;` flips the sign of the speed: 3.0 becomes -3.0, so from the next frame `x` gets smaller.
- No. A bounce does not take the speed away, it turns its direction around. The ball goes on just as fast, the other way.
- No. If `vx` stayed 3.0, the ball would leave the canvas. That is why the `if` puts `x` on the wall and flips `vx`.
:::

:::predict
id: p_frames
q: How many times does the canvas call the function of `on_frame` in 3 seconds (about 30 frames a second)?
value: 90
tag: frame_rate
explain: About that many: 3 times 30. The exact number does not matter for the program: the frame number does.
whyWrong: There are about 30 frames in a second, so in 3 seconds there are about 3 times 30, that is 90. If you typed 3 or 30, you counted seconds or one second of frames: convert seconds to frames by multiplying.
:::

## Run

Type the program from the start of the lesson, run it and watch the ball fly right and left. Does it match what you predicted about `vx`?

## Trace the frames

A simplified model of the same rule, with whole numbers: gravity 2. In every frame the speed grows first, then the position changes.

:::trace
id: tr_frames
tag: no_gravity
q: Type the values after each line.
code:
  let vy = 0;
  let y = 20;
  vy = vy + 2;
  y = y + vy;
  vy = vy + 2;
  y = y + vy;
vars: vy, y
rows:
- 1 | 0 | -
- 2 | =0 | 20
- 3 | 2 | =20
- 4 | =2 | 22
- 5 | 4 | =22
- 6 | =4 | 26
explain: In frame 1 the ball falls by 2, in frame 2 by 4: it falls faster and faster, because the speed grows in every frame.
hint: In every frame the speed `vy` grows first, and only then does `y` change by the new speed. So the second frame moves the ball by 4, not by 2.
:::

## A worked example with a plan

The plan of one frame has three steps, and the method `{{stepFn}}` has them in this order: (1) change the speed, (2) move the ball, (3) handle the bounce. The example above has only steps 2 and 3, because the ball does not fall. Add step 1 to your own method.

## Fill the gaps

:::faded
id: fd_step
tag: no_gravity
q: The start of the step: gravity changes the vertical speed, and the speed changes the position.
code:
  struct {{ballType}} {
    y: f64;
    vy: f64;
    mutating {{stepFn}}(): void {
      this.vy = this.vy + ___;
      this.y = this.y + this.___;
    }
  }
answers:
- 0.5
- vy
explain: Speed first, then position: we move the ball by the already changed speed.
hint: Gravity changes the speed `vy`, and the speed changes the position `y`. The first gap is the gravity, 0.5; the second is the name of the speed.
:::

## Put the lines in order

:::parsons
id: ps_step
tag: no_bounce
q: Put the lines of one step in order.
lines:
  this.vy = this.vy + 0.5;
  this.x = this.x + this.vx;
  this.y = this.y + this.vy;
  if (this.y > {{floor}}) {
    this.y = {{floor}};
    this.vy = -this.vy * 0.9;
  }
explain: Gravity first, then movement, and the bounce at the end, when the ball went below the floor.
hint: First gravity changes the speed, then the move changes the position, and only at the end do we check whether the ball went past the floor.
:::

## Change it and see

Change `0.9` to `1.0`, then to `0.5`. Run it and watch after a few dozen frames. What does the ball do, and why?

## Your turn

Complete the method `{{stepFn}}` in the starter code following the plan: gravity 0.5, movement, a bounce off the floor `{{floor}}` that keeps 90 percent of the speed. Three checks compare the picture after 12, 40 and 120 frames.
