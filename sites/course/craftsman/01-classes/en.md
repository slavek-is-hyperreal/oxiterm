---
title: Classes
summary: A class is a thing with an identity: everyone who holds it sees the same one, and changes are shared.
checks:
  check_deposit: deposit(30) and deposit(12) make 42
  check_spend: spend(5) out of 20 works and leaves 15
  check_too_much: spend(21) out of 20 is refused and changes nothing
  check_shared: topUp(w) changes the wallet it was given
---
Welcome to level 2. A `struct` (lesson 6) is a **value**: copy it and you have two independent copies. Some things are not like that. A bank account is not copied when you pass it to a function: there is one account, and everybody who talks about it means the same one. That is a **class**: a **reference** to one thing.

```oxs
class Counter {
  count: i32 = 0;

  add(n: i32): void {
    this.count += n;
  }
}

function demo(): i32 {
  const a = new Counter();
  const b = a;
  b.add(5);
  return a.count;
}
```

- `new Counter()` makes one counter. The `= 0` in the field gives it a starting value.
- `const b = a;` does **not** copy: `a` and `b` are two names for the same counter, so `demo()` gives 5.
- A method of a class changes it freely, without `mutating`, because the whole point is shared change. (`const` only means the *name* always points to the same counter; the counter itself can change.)
- `this.count += n` is a short way to write `this.count = this.count + n`. There are also `-=` and `*=`.

When to choose which? If it is just data (a point, a colour, a price): `struct`. If it has an identity and a life (an account, a connection, a game character): `class`.

## Your turn

Make `Wallet` work:

1. `deposit(n)`: add `n` to the balance.
2. `spend(n)`: if there is enough, subtract and give back `true`; if not, give back `false` and change nothing.
3. `topUp(w)`: add 10 to the wallet you were given. Because a wallet is a class, the caller sees the change.

:::details Hint
In `spend`: `if (n > this.balance) { return false; }`, then subtract and `return true;`. `topUp` is one line: `w.deposit(10);`.
:::
