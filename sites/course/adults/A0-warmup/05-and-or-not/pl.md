---
title: I, lub, nie
summary: Połącz dwa pytania znakami && (oba), || (przynajmniej jedno) i ! (przeciwieństwo).
checks:
  check_child: Dla dziecka, które nie jest członkiem (wiek 10), program pokazuje true, false, false
  check_senior_member: Dla członka w wieku 70 lat pokazuje true, true, false
  check_adult: Dla niebędącej członkiem osoby w wieku 30 lat pokazuje false, false, true
  check_adult_member: Dla członka w wieku 30 lat pokazuje true, false, false
---
**Cel.** Połączysz dwa pytania typu tak lub nie w jedno. Prawdziwe reguły rzadko są jednym porównaniem: "bilet jest tańszy dla dziecka **lub** członka" ma dwie części. To także miejsce, w którym potoczne "lub" rozchodzi się ze znaczeniem w programie.

Trzy znaki łączą warunki. Każdy wypowiedz na głos:

- `&&` czytamy "{{say:&&}}": prawdziwe, gdy **oba** fakty są prawdziwe.
- `||` czytamy "{{say:||}}": prawdziwe, gdy **przynajmniej jeden** fakt jest prawdziwy (możliwe, że oba).
- `!` czytamy "{{say:!}}": prawdziwe, gdy fakt jest fałszywy. Zamienia `true` na `false` i odwrotnie.

Tabela prawdy pokazuje wszystkie przypadki dla dwóch faktów: A "osoba jest dzieckiem" i B "osoba jest członkiem":

| A | B | `A && B` | `A \|\| B` |
|---|---|---|---|
| `true` | `true` | `true` | `true` |
| `true` | `false` | `false` | `true` |
| `false` | `true` | `false` | `true` |
| `false` | `false` | `false` | `false` |

Kolumna `||` różni się od mowy codziennej w jednym wierszu: gdy oba fakty są prawdziwe. "Herbata lub kawa" zwykle znaczy jedno z dwojga; `||` jest `true` także wtedy, gdy oba są prawdziwe. **{{condition}}** zbudowany w ten sposób to **{{combining}}**; żeby go odwrócić, postaw przed nim `!`, a całość ujmij w nawiasy: `!(A || B)`.

## Przewidź

:::predict
id: p_read
q: Jak przeczytasz na głos `||`?
options:
- i jednocześnie
- lub (jedno z dwojga albo oba)
- lub (tylko jedno z dwojga)
answer: 2
tags:
- and_or_swapped
- -
- or_is_exclusive
why:
- Tak czyta się `&&`. Znak `||` jest łaskawszy: wystarczy mu jeden z dwóch faktów, nie muszą być oba.
- Zgadza się. `||` jest prawdziwe, gdy prawdziwy jest pierwszy fakt, gdy drugi, a także gdy oba.
- To znaczenie z "herbata lub kawa". W programie `||` jest `true` także wtedy, gdy oba fakty są prawdziwe; znaku na "dokładnie jedno z nich" w tym kursie nie ma.
explain: `&&` czytamy "i jednocześnie" (oba muszą być prawdziwe), `||` czytamy "lub" (przynajmniej jeden jest prawdziwy, możliwe że oba), a `!` czytamy "nieprawda, że".
:::

:::predict
id: p_combo
q: Co wypisze ten program? Osoba ma 70 lat i jest członkiem.
code:
  let {{age}} = 70;
  let {{member}} = true;
  {{show}}(`${{{age}} >= 65 || {{member}}}`);
  {{show}}(`${{{age}} >= 65 && {{member}}}`);
  {{show}}(`${!{{member}}}`);
options:
- true / true / false
- false / true / false
- true / false / true
answer: 1
tags:
- -
- or_is_exclusive
- and_or_swapped
why:
- Zgadza się. Oba fakty są prawdziwe, więc `||` daje `true` (przynajmniej jeden), `&&` daje `true` (oba), a `!{{member}}` zamienia `true` na `false`.
- Ta odpowiedź daje `false` dla `||`, bo oba fakty są prawdziwe, tak jakby `||` znaczyło "dokładnie jedno z dwojga". Nie znaczy: `||` jest `true`, gdy przynajmniej jeden fakt jest prawdziwy, a oba też się liczą.
- Ta odpowiedź daje `false` dla `&&` i `true` dla `!{{member}}`. Oba fakty są prawdziwe, więc `&&` to `true`, a `!` od `true` to `false`: znak odwraca odpowiedź.
verify: output
explain: Gdy oba fakty są prawdziwe, `||` jest prawdziwe (przynajmniej jeden), `&&` jest prawdziwe (oba), a `!` zamienia prawdziwy fakt na fałszywy.
:::

:::predict
id: p_not
q: Co daje `!(3 > 5)`? Wpisz `true` albo `false`.
value: true
tag: not_forgotten
whyWrong: Jeśli wpisano false, możliwe, że oceniono tylko `3 > 5`, czyli `false`, i pominięto `!` z przodu. Znak `!` odwraca odpowiedź: nieprawda, że fałsz, to prawda.
explain: `3 > 5` to `false`, a `!` zamienia `false` na `true`.
:::

## Wypełnij tabelę

:::trace
id: tr_rule
q: Wpisz wartości po każdej linii.
code:
  let {{age}} = 30;
  let {{member}} = true;
  let {{reduced}} = {{age}} < 18 || {{member}};
  {{member}} = false;
  {{reduced}} = {{age}} < 18 || {{member}};
vars: {{age}}, {{member}}, {{reduced}}
rows:
- 1 | 30 | - | -
- 2 | =30 | true | -
- 3 | =30 | =true | true
- 4 | =30 | false | =true
- 5 | =30 | =false | false
slip: Najpierw oblicz dwa fakty w każdym `||`. W linii 3 wiek nie jest poniżej 18, ale osoba jest członkiem, więc jeden fakt jest prawdziwy. W linii 5 członkostwo zmieniono na false, więc żaden fakt nie jest prawdziwy. Linia 4 zmienia tylko członkostwo: zapisana odpowiedź zostaje, dopóki jakaś linia nie policzy jej od nowa.
explain: W linii 3 `30 < 18` jest fałszywe, a członek jest prawdziwy: przynajmniej jeden fakt jest prawdziwy, więc `true`. Linia 4 zmienia tylko `{{member}}`. W linii 5 oba fakty są fałszywe, więc `||` daje `false`.
:::

## Ułóż linie w kolejności

:::parsons
id: ps_rules
q: Ułóż linie w kolejności, która działa: najpierw wiek i członkostwo, potem pytanie "czy osoba jest członkiem w wieku co najmniej 65 lat?", potem pytanie "czy osoba nie jest członkiem?".
lines:
  let {{age}} = 70;
  let {{member}} = true;
  {{show}}(`${{{age}} >= 65 && {{member}}}`);
  {{show}}(`${!{{member}}}`);
slip: Obie wartości muszą istnieć, zanim pytanie ich użyje. Potem trzymaj się kolejności dwóch pytań z zadania: najpierw to, które wymaga obu faktów, potem to z `!`.
explain: Dwie linie `let` idą pierwsze, bo używa ich każde pytanie. Potem "członek w wieku co najmniej 65 lat" wymaga obu faktów (`&&`), a "nie jest członkiem" to przeciwieństwo jednego faktu (`!`).
:::

## Uzupełnij luki

:::faded
id: fd_signs
q: Uzupełnij program. Pierwsza linia pyta, czy osoba jest dzieckiem lub członkiem, druga, czy jest członkiem w wieku co najmniej 65 lat, trzecia, czy nie jest członkiem.
code:
  let {{age}} = 70;
  let {{member}} = true;
  {{show}}(`${{{age}} < 18 ___ {{member}}}`);
  {{show}}(`${{{age}} >= 65 ___ {{member}}}`);
  {{show}}(`${___{{member}}}`);
answers:
- ||
- &&
- !
slip: Przy każdej linii zapytaj, czy wystarczy JEDEN prawdziwy fakt, czy potrzebne są OBA. "Lub" wymaga jednego, "i" wymaga obu. Ostatnia linia pyta o przeciwieństwo pojedynczego faktu, a to znak, który stawia się przed nim.
explain: "Dziecko lub członek" to `||`, "członek w wieku co najmniej 65 lat" to `&&` (oba fakty), a "nie jest członkiem" stawia `!` przed faktem.
:::

## Teraz Ty

Kod startowy zapisuje wiek i członkostwo w liniach, które kończą się na `// {{input}}`. Testy zmieniają obie linie i uruchamiają Twój program jeszcze raz, więc wypróbowana zostaje każda kombinacja. Napisz pod nimi trzy linie, po jednej odpowiedzi w linii, każda pokazana szablonem:

1. **bilet ulgowy**: osoba ma poniżej 18 lat **lub** jest członkiem,
2. **bonus dla członka**: osoba jest członkiem **i** ma co najmniej 65 lat,
3. **pełna cena**: przeciwieństwo linii 1. Ujmij warunek z linii 1 w nawiasy i postaw przed nim `!`.

Potem naciśnij **Sprawdź odpowiedzi**. Testy noszą nazwy osób, które wypróbowują, więc widać, przy której kombinacji faktów Twoja reguła się myli.
