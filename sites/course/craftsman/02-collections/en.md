---
title: Maps and sets
summary: A Map looks things up by a key; a Set remembers what it has seen.
checks:
  check_count: countWords counts every word
  check_unique: uniqueCount([1, 2, 2, 3, 1]) is 3
  check_duplicates: hasDuplicates finds repeated numbers
---
An array finds things by **position** ("the third one"). Often you want to find things by **name** instead: the price of "apple", the score of "Ola". A **Map** pairs **keys** with **values** (a phone book is a map from names to numbers). A **Set** is a bag where every item is there at most once.

They live in the standard library, so you import them:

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

The types in the angle brackets say what the keys and values are: `Map<string, i32>`. Useful methods:

| Map | what it does |
|---|---|
| `set(key, value)` | adds, or replaces the value of an existing key |
| `getOr(key, fallback)` | the value, or `fallback` if the key is missing |
| `has(key)`, `remove(key)`, `size()` | is it there, take it out, how many |
| `keys()`, `values()` | arrays, in the order you added them |

A Set has `add`, `has`, `remove` and `size()`. Adding what is already there changes nothing, so `size()` counts different items. Here `demo()` gives 13 + 2 + 1 = 16.

The classic use of a map is **counting**: for each word, `counts.set(word, counts.getOr(word, 0) + 1)`. Read it from the inside out: take the old count (0 if never seen), add one, store it.

## Your turn

1. `countWords(text)`: cut at spaces, count each non-empty word in the `counts` map.
2. `uniqueCount(xs)`: put every number in a Set, give back its `size()`.
3. `hasDuplicates(xs)`: there are duplicates exactly when there are fewer different numbers than numbers. You already wrote half of this.

:::details Hint
`for (const word of split(text, " ")) { if (word.byteLength > 0) { counts.set(word, counts.getOr(word, 0) + 1); } }`. For `hasDuplicates`: `return uniqueCount(xs) !== xs.length;`.
:::
