---
title: Mapy i zbiory
summary: Map szuka rzeczy po kluczu, a Set pamięta, co już widział.
checks:
  check_count: countWords liczy każde słowo
  check_unique: uniqueCount([1, 2, 2, 3, 1]) to 3
  check_duplicates: hasDuplicates znajduje powtórzone liczby
---
Tablica znajduje rzeczy po **miejscu** („ta trzecia”). Często chcesz je znajdować po **nazwie**: cena „jabłka”, wynik „Oli”. **Map** (mapa, słownik) łączy **klucze** z **wartościami** (książka telefoniczna to mapa z nazwisk na numery). **Set** (zbiór) to worek, w którym każda rzecz jest co najwyżej raz.

Mieszkają w bibliotece standardowej, więc je importujesz:

```oxs
import { Map, Set } from "std/collections";

function demo(): i32 {
  const ages = new Map<string, i32>();
  ages.set("Ola", 12);
  ages.set("Jan", 30);
  ages.set("Ola", 13);
  const letters = new Set<string>();
  letters.add("a");
  letters.add("a");
  return ages.getOr("Ola", 0) + ages.size() + letters.size();
}
```

Typy w nawiasach kątowych mówią, czym są klucze i wartości: `Map<string, i32>`. Przydatne metody:

| Map | co robi |
|---|---|
| `set(klucz, wartość)` | dodaje albo zastępuje wartość istniejącego klucza |
| `getOr(klucz, zapas)` | wartość albo `zapas`, gdy klucza nie ma |
| `has(klucz)`, `remove(klucz)`, `size()` | czy jest, wyjmij, ile ich |
| `keys()`, `values()` | tablice, w kolejności dodawania |

Set ma `add`, `has`, `remove` i `size()`. Dodanie czegoś, co już jest, niczego nie zmienia, więc `size()` liczy różne rzeczy. Tu `demo()` daje 13 + 2 + 1 = 16.

Klasyczne zastosowanie mapy to **liczenie**: dla każdego słowa `counts.set(word, counts.getOr(word, 0) + 1)`. Czytaj od środka: weź stary licznik (0, jeśli słowa jeszcze nie było), dodaj jeden, zapisz.

## Twoja kolej

1. `countWords(text)`: potnij po spacjach i policz każde niepuste słowo w mapie `counts`.
2. `uniqueCount(xs)`: wrzuć każdą liczbę do Setu i oddaj jego `size()`.
3. `hasDuplicates(xs)`: powtórzenia są wtedy, gdy różnych liczb jest mniej niż wszystkich. Połowa tego jest już napisana.

:::details Podpowiedź
`for (const word of split(text, " ")) { if (word.byteLength > 0) { counts.set(word, counts.getOr(word, 0) + 1); } }`. Dla `hasDuplicates`: `return uniqueCount(xs) !== xs.length;`.
:::
