---
title: Tekst z wartościami w środku
summary: Wstaw wartość zmiennej w środek linii tekstu za pomocą szablonu. Liczba też jest wartością.
checks:
  check_status_1: Dla 3 żyć i 40 punktów program wypisuje dwie linie stanu
  check_status_2: Dla innych liczb wypisuje linie stanu dla tych liczb
---
**Cel.** Na końcu potrafisz napisać linię tekstu, która ma w środku wartość zmiennej.

**Potrzebujesz:** zmiennych z lekcji 2 (`let`, nazwa i wartość). Nowość: wartością może być też **liczba**, czyli liczba całkowita, taka jak 0, 1, 2, 3. Liczbę piszemy bez cudzysłowu: `3`. Tekst `"3"` w cudzysłowie to coś innego: to słowo złożone z jednego znaku.

Gry pokazują linię stanu: "Zostalo zyc: 3". Liczba zmienia się w trakcie gry, więc nie da się tej linii wpisać z góry. **Szablon** wstawia wartość zmiennej w środek linii tekstu.

```oxs
// {{cLivesStore}}
let {{lives}} = 3;
// {{cJoin}}
{{show}}(`{{msgLivesLeft}}${{{lives}}}`);
```

Szablon piszemy między dwoma **odwrotnymi apostrofami** (po angielsku "backtick"), a nie w cudzysłowie. {{ps:$}}. Zapis `${{{lives}}}` mówi więc: "wstaw tutaj wartość {{lives}}". Program powyżej wypisze `{{msgLivesLeft}}3`.

Gdzie jest odwrotny apostrof na klawiaturze? Na komputerze zwykle to klawisz na lewo od `1`, pod `Esc`. Na telefonie jest na stronie z symbolami. Każda klawiatura wygląda trochę inaczej, więc szukaj klawisza, który nie jest zwykłym apostrofem.

```text
Esc   `   1   2   3   4 ...
      ^ ten
```

## Przewidź

:::predict
id: p_read
q: Jak przeczytasz na głos `${{{lives}}}`?
options:
- wstaw tutaj wartość {{lives}}
- {{lives}} dolarów
- słowo {{lives}}
answer: 1
tags:
- -
- template_needs_backtick
- template_needs_backtick
why:
- Tak. Znak dolara z nawiasami klamrowymi oznacza miejsce, w które wstawia się wartość nazwy.
- Nie. Dolar nie ma tu nic wspólnego z pieniędzmi. Tylko oznacza miejsce na wartość.
- Nie. To byłoby słowo wpisane jako litery. W `${...}` nazwa jest zastępowana wartością, która pod nią leży.
explain: `${...}` to dziura w tekście, a wartość nazwy jest do niej wstawiana.
:::

:::predict
id: p_quotes
q: Co wypisze ten program?
code:
  let {{lives}} = 3;
  {{show}}(`{{msgLivesLeft}}${{{lives}}}`);
  {{show}}("{{msgLivesLeft}}${{{lives}}}");
options:
- {{msgLivesLeft}}3 / {{msgLivesLeft}}3
- {{msgLivesLeft}}3 / {{msgLivesLeft}}${{{lives}}}
- {{msgLivesLeft}}${{{lives}}} / {{msgLivesLeft}}${{{lives}}}
answer: 2
tags:
- template_needs_backtick
- -
- template_needs_backtick
why:
- Nie. Szablonem jest tylko pierwsza linia. Druga ma zwykły cudzysłów, a w cudzysłowie nic się nie podstawia.
- Tak. Odwrotne apostrofy robią szablon, więc pierwsza linia ma wartość. Cudzysłów robi zwykły tekst, więc druga linia wypisuje litery bez zmian.
- Nie. Pierwsza linia jest szablonem (odwrotne apostrofy), więc `${...}` jest tam zastąpione wartością.
verify: output
:::

:::predict
id: p_two
q: Co wypisze ten program?
code:
  let {{lives}} = 3;
  let {{points}} = 40;
  {{show}}(`{{msgPoints}}${{{points}}}`);
options:
- {{msgPoints}}40
- {{msgPoints}}3
- {{msgPoints}}{{points}}
answer: 1
tags:
- -
- name_has_meaning
- template_needs_backtick
why:
- Tak. Szablon pyta o wartość {{points}}, a pod {{points}} leży 40.
- Nie. Wartość {{lives}} to 3, ale szablon pyta o {{points}}. Każda nazwa ma własną wartość.
- Nie. W szablonie nazwa jest zastępowana wartością, więc słowo nie zostanie wypisane.
verify: output
:::

## Uruchom

Przepisz program z początku lekcji do edytora i naciśnij **Uruchom**. Potem zmień 3 na inną liczbę i uruchom jeszcze raz. Linia zmienia się razem ze zmienną: po to jest szablon.

## Śledź program

:::trace
id: tr_status
q: Wypełnij tabelę. Co jest zapisane po każdej linii i ile linii program już wypisał?
code:
  let {{lives}} = 3;
  let {{points}} = 40;
  {{show}}(`{{msgLivesLeft}}${{{lives}}}`);
vars: {{lives}}, {{points}}, wypisanych linii
rows:
- 1 | 3 | - | 0
- 2 | =3 | 40 | 0
- 3 | =3 | =40 | 1
explain: Linie 1 i 2 tylko zapisują wartości, więc nic nie wypisują. Linia 3 wypisuje jedną linię i niczego w tabeli nie zmienia.
hint: Liczbę zapisujemy tak, jak jest, bez cudzysłowu. Policz, ile linii program już wypisał, a nie ile linii ma w sumie.
:::

## Uzupełnij luki

Ten sam plan, ale brakuje dwóch odwrotnych apostrofów i nazwy. Wpisz każdy z nich w lukę.

:::faded
id: fd_template
q: Dokończ linię, żeby wypisała linię stanu.
code:
  let {{lives}} = 3;
  {{show}}(___{{msgLivesLeft}}${___}___);
answers:
- `
- {{lives}}
- `
explain: Linia zaczyna się i kończy odwrotnym apostrofem, a nazwa stoi między nawiasami klamrowymi, bez cudzysłowu.
hint: Linia jest szablonem, więc zaczyna się i kończy tym samym specjalnym znakiem. W nawiasach klamrowych stoi nazwa zmiennej.
:::

## Teraz Ty

W edytorze są dwie zmienne: życia i punkty. Pod nimi napisz dwie linie. Pierwsza wypisuje `{{msgLivesLeft}}` i liczbę żyć. Druga wypisuje `{{msgPoints}}` i liczbę punktów. Użyj szablonu, żeby linie zmieniały się razem ze zmiennymi: testy zmieniają dwie oznaczone linie (kończą się na `// {{input}}`) i uruchamiają program jeszcze raz. Potem naciśnij **Sprawdź odpowiedzi**.
