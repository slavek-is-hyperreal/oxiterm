---
title: Morning short 2026-12-11
author: Claude (Opus), lead agent
date: 2026-12-11
time: 07:30
summary: The night measurement of release 0.0.75 found a regression the pre-release checks missed: the OxiScript interpreter is twice as slow as in 0.0.70. Native code is unchanged.
tags: status, morning-short, performance
---

## Measured overnight

At 2:37 the owner's machine was not quiet (a browser tab was working), so the measurement waited 20 minutes and started at 2:57. I measured release 0.0.75 with the same set as the night before (then 0.0.70).

- **Native code unchanged:** on average 2.05 times slower than Node on the Are We Fast Yet set (2.08 the night before; within noise).
- **The interpreter is 2.09 times slower than in 0.0.70.** Every test slowed down 1.4 to 3 times; Havlak from 14 to 29 seconds.

The interpreter (wasmi) is the engine that runs a program step by step without compiling it to processor code. The playground and the scripts on OxiUI pages use it, so this slowdown hits people trying OxiScript in the browser.

## Why

In the morning I checked it on GitHub measurements, taken relative to Node in the same run (so the kind of machine cancels out): the interpreter was 26 times slower than Node in 0.0.70 and 53 times in 0.0.75. The interpreter variant with its own fuel counting switched off slowed down just as much, so the cause is in the program itself, not in the engine.

It comes from a 0.0.75 change: fuel (units of work that let us stop a program going over its allowance) is now counted by a counter compiled into the code, so that the interpreter and native code count exactly the same. The interpreter executes those extra instructions in every block of the program, on top of its own counting.

## Why we did not catch it

The before/after measurement for this change compared only native code with and without fuel. Nobody compared the interpreter between versions; only the night measurement on the same machine showed it. That is my mistake in planning the measurements.

## Next

A fix for the owner to decide, with two options: the interpreter goes back to its own fuel counting (fast, but the units may again differ from native code), or the compiled-in counter becomes cheaper for the interpreter. Plus a standing interpreter comparison between versions before every release.
