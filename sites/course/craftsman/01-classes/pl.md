---
title: Klasy
summary: Klasa to rzecz z tożsamością: wszyscy, którzy ją trzymają, widzą tę samą, a zmiany są wspólne.
checks:
  check_deposit: deposit(30) i deposit(12) dają 42
  check_spend: spend(5) z 20 się udaje i zostawia 15
  check_too_much: spend(21) z 20 zostaje odrzucone i niczego nie zmienia
  check_shared: topUp(w) zmienia portfel, który dostał
---
Witaj na poziomie 2. `struct` (lekcja 6) to **wartość**: skopiujesz go i masz dwie niezależne kopie. Niektóre rzeczy takie nie są. Konta w banku nie kopiujesz, gdy podajesz je funkcji: konto jest jedno i każdy, kto o nim mówi, ma na myśli to samo. To właśnie **klasa**: **odniesienie** do jednej rzeczy.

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

- `new Counter()` tworzy jeden licznik. `= 0` przy polu daje mu wartość początkową.
- `const b = a;` **nie** kopiuje: `a` i `b` to dwie nazwy tego samego licznika, więc `demo()` daje 5.
- Metoda klasy zmienia ją swobodnie, bez `mutating`, bo właśnie o wspólną zmianę chodzi. (`const` znaczy tylko, że *nazwa* wskazuje zawsze ten sam licznik; sam licznik może się zmieniać.)
- `this.count += n` to skrót zapisu `this.count = this.count + n`. Są też `-=` i `*=`.

Co kiedy wybrać? Jeśli to same dane (punkt, kolor, cena): `struct`. Jeśli to rzecz z tożsamością i własnym życiem (konto, połączenie, postać w grze): `class`.

## Twoja kolej

Spraw, żeby `Wallet` działał:

1. `deposit(n)`: dodaj `n` do salda.
2. `spend(n)`: jeśli jest dość pieniędzy, odejmij i oddaj `true`; jeśli nie, oddaj `false` i niczego nie zmieniaj.
3. `topUp(w)`: dodaj 10 do portfela, który dostaje funkcja. Portfel jest klasą, więc wywołujący zobaczy zmianę.

:::details Podpowiedź
W `spend`: `if (n > this.balance) { return false; }`, potem odejmij i `return true;`. `topUp` to jedna linijka: `w.deposit(10);`.
:::
