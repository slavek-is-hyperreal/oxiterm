---
title: Decyzje i pętle
summary: if / else do wybierania, for do powtarzania i reszta z dzielenia.
checks:
  check_sign: sign() rozpoznaje liczbę ujemną, zero i dodatnią
  check_sum: sumTo(4) daje 10
  check_threes: countThrees(10) daje 3
---
Do tej pory każda linijka wykonywała się raz, po kolei. Prawdziwe programy wybierają i powtarzają.

## Wybieranie: if

```oxs
function describe(n: i32): string {
  if (n > 100) {
    return "big";
  } else if (n > 10) {
    return "medium";
  }
  return "small";
}
```

Warunek w nawiasie jest albo prawdziwy, albo fałszywy (wartość typu `bool`, od nazwiska matematyka George’a Boole’a). Porównania dają `bool`: `<`, `>`, `<=`, `>=`, `===` (jest równe) i `!==` (nie jest równe). Zwróć uwagę na **trzy** znaki równości: jedno `=` zapamiętuje wartość, `===` zadaje pytanie. Warunki łączysz przez `&&` („i”) oraz `||` („lub”).

## Powtarzanie: for

```oxs
function countDown(): i32 {
  let total = 0;
  for (const i of range(0, 5)) {
    total = total + i;
  }
  return total;
}
```

`range(0, 5)` to liczby 0, 1, 2, 3, 4: zaczyna od pierwszej i kończy **przed** drugą. Pętla wykonuje swój blok raz dla każdej liczby, a `i` jest tą liczbą. `const` wystarcza, bo każde okrążenie dostaje nowe `i`.

## Reszta z dzielenia

`a % b` to to, co zostaje po dzieleniu: `10 % 3` to `1`. Gdy `n % 3 === 0`, `n` dzieli się przez 3 bez reszty.

## Twoja kolej

1. `sign(n)`: oddaj `"negative"`, `"zero"` albo `"positive"`.
2. `sumTo(n)`: dodaj 1 + 2 + ... + n w pętli. Pudełko `total` czeka w szablonie. Pamiętaj, że `range` kończy przed drugą liczbą.
3. `countThrees(n)`: ile z liczb od 1 do n dzieli się przez 3 bez reszty? Użyj pętli, `if` i reszty z dzielenia.

:::details Podpowiedź
`range(1, n + 1)` daje liczby od 1 do n włącznie. W pętli `sumTo`: `total = total + i;`. W `countThrees` trzymaj `let count = 0;` i dodawaj 1, gdy `i % 3 === 0`.
:::
