---
title: Testy i prawa
summary: Test sprawdza jeden przykład, a prawo mówi coś, co musi być prawdą dla dowolnych danych.
checks:
  check_clamp: clampTo trzyma liczbę w przedziale
  check_median: median3 znajduje środkową z trzech liczb
---
Skąd wiesz, że funkcja jest dobra? Próbujesz ją na przykładach. Spójrz, co działo się w każdej lekcji: przycisk **Sprawdź odpowiedzi** uruchamia małe funkcje, które wołają Twoją z wybranymi danymi i porównują wynik z tym, co powinno wyjść. Każda z nich zwraca `null`, gdy wszystko gra, albo zdanie, co poszło nie tak. Dokładnie tym jest **test**, a `testClamp` w szablonie to taki, który możesz uruchomić przyciskiem Uruchom.

Test obejmuje tylko przykłady, które ktoś wymyślił. **Prawo** (*law*) idzie dalej: mówi o własności, która ma być prawdziwa dla **dowolnych** danych, a narzędzia mogą potem wypróbować wiele wartości, także tych podchwytliwych. Zapisujesz je jak funkcję, której ostatnia linijka to twierdzenie tak/nie, bez średnika:

```oxs
function double(n: i32): i32 {
  return n + n;
}

law double_is_even(n: i32) {
  double(n) % 2 === 0
}

law double_of_zero_when_small(n: i32) when n > -100 && n < 100 {
  double(n) < 200
}
```

`when` zawęża, o jakich danych prawo mówi. Prawo może wołać tylko zwykłe funkcje (bez kontaktu ze światem zewnętrznym). Przeczytaj na głos dwa prawa z szablonu: „dla wszystkich `x`, `lo`, `hi`, gdzie `lo` jest co najwyżej `hi`, obcięta wartość leży między `lo` a `hi`” oraz „środkowa z trzech nie zależy od kolejności”.

> Uczciwa uwaga: dziś kompilator sprawdza, że Twoje prawa są poprawnie napisane i wołają tylko dozwolone funkcje, ale nic ich jeszcze **nie uruchamia**; automatyczne testowanie praw i dowody są w planach. Dlatego przycisk Sprawdź ocenia tu Twoje funkcje na przykładach, nie prawa. Pisz prawa mimo to: najlepiej opisują, do czego funkcja służy, i będą gotowe do sprawdzenia w dniu, gdy narzędzie się pojawi.

## Twoja kolej

1. `clampTo(x, lo, hi)`: poniżej `lo` daje `lo`, powyżej `hi` daje `hi`, w przeciwnym razie `x`.
2. `median3(a, b, c)`: środkowa. Potrzeba kilku porównań (`<=` i `&&`); prawo mówi, że kolejność argumentów nie ma znaczenia.
3. Uruchom program: `testClamp` powinien powiedzieć, że przeszedł. Potem dopisz pod innymi własne prawo, na przykład że `clampTo(x, lo, hi)` oddaje `x`, gdy `x` już mieści się w przedziale.

:::details Podpowiedź
`clampTo`: dwa `if`, potem `return x;`. `median3`: `b` jest środkowa, gdy `a <= b && b <= c` albo `c <= b && b <= a`; to samo sprawdź dla `a`; w przeciwnym razie to `c`.
:::
