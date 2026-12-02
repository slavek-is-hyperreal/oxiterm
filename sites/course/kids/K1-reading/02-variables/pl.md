---
title: Nazwa, która pamięta
summary: Zmienna to nazwa z wartością zapisaną pod spodem. Zrób program, który pamięta dwie rzeczy i je pokazuje.
checks:
  check_title_hero_1: Dla bohatera "{{valA}}" i tytułu "{{valT}}" program pokazuje tytuł, potem bohatera
  check_title_hero_2: Dla innego bohatera i innego tytułu pokazuje tamte dwie wartości
---
**Cel.** Na końcu potrafisz utworzyć zmienną poleceniem `let` i pokazać zapisaną w niej wartość.

**Potrzebujesz:** tylko lekcji 1: program wykonuje się linia po linii, a `{{show}}("...")` wypisuje linię. Strona nadal robi za Ciebie ustawienia.

**Zmienna** to nazwa z **wartością** zapisaną pod spodem. Wyobraź sobie jeden wiersz tabeli: nazwa po lewej, wartość po prawej.

| nazwa | wartość |
|---|---|
| {{hero}} | {{valA}} |

Zmienną tworzy słowo kluczowe `let`. Wartość, która jest tekstem, piszemy w cudzysłowie:

```oxs
// {{cRemember}}
let {{hero}} = "{{valA}}";
// {{cShowIt}}
{{show}}("{{msgHello}}");
{{show}}({{hero}});
```

{{ps:=}}. Pierwsza linia mówi więc: "niech {{hero}} stanie się {{valA}}". Linia kończy się średnikiem `;`, jak każde polecenie.

**Cudzysłów ma znaczenie.** Tekst w cudzysłowie jest wypisywany dokładnie tak, jak go wpisano: `"{{hero}}"` to słowo {{hero}}. Nazwa **bez** cudzysłowu znaczy "wartość zapisana pod tą nazwą": `{{hero}}` to {{valA}}.

**Nazwa to tylko etykieta.** Komputer nie rozumie słowa {{hero}}. Tę samą zmienną można nazwać dowolnie i program zadziała tak samo. Wybieraj nazwy, które pomagają ludziom czytać.

## Przewidź

Najpierw przyjrzyj się, potem wybierz. Zobaczysz, dlaczego odpowiedź jest dobra albo nie.

:::predict
id: p_read
q: Jak przeczytasz na głos linię `let {{hero}} = "{{valA}}";`?
options:
- niech {{hero}} stanie się {{valA}}
- {{hero}} jest równe {{valA}}
- niech {{valA}} stanie się {{hero}}
answer: 1
tags:
- -
- equation
- equation
why:
- Tak. Wartość z prawej strony trafia pod nazwę z lewej: "niech {{hero}} stanie się {{valA}}".
- Nie. To czyta `=` jak pytanie albo jak równanie z matematyki. Tu `=` zapisuje wartość. Pytanie "czy jest równe?" zadaje się znakiem `===` (poznasz go później).
- Nie. Kierunek jest odwrócony. Nazwa zostaje po lewej, a wartość wchodzi do niej z prawej.
explain: `=` czytamy "staje się" i zawsze działa od prawej do lewej.
hint: Czytaj linię od lewej: `let`, potem nazwa, potem `=`.
:::

:::predict
id: p_quotes
q: Co wypisze ten program?
code:
  let {{hero}} = "{{valA}}";
  {{show}}({{hero}});
  {{show}}("{{hero}}");
options:
- {{valA}} / {{valA}}
- {{valA}} / {{hero}}
- {{hero}} / {{hero}}
answer: 2
tags:
- quotes_vs_name
- -
- quotes_vs_name
why:
- Nie. Tylko pierwsza linia wypisuje zapisaną wartość. Druga ma cudzysłów, więc wypisuje litery nazwy.
- Tak. Nazwa bez cudzysłowu jest zastępowana wartością, a tekst w cudzysłowie jest wypisywany tak, jak go wpisano.
- Nie. Bez cudzysłowu pierwsza linia wypisuje zapisaną wartość, a nie słowo {{hero}}.
verify: output
:::

:::predict
id: p_label
q: Co wypisze ten program?
code:
  let {{lives}} = "{{valA}}";
  {{show}}({{lives}});
options:
- {{valA}}
- {{lives}}
- nic: to błąd, bo {{lives}} powinno trzymać liczbę
answer: 1
tags:
- -
- quotes_vs_name
- name_has_meaning
why:
- Tak. Nazwa {{lives}} to tylko etykieta. Wypisane zostaje to, co jest zapisane pod spodem.
- Nie. W drugiej linii wokół {{lives}} nie ma cudzysłowu, więc wypisana jest zapisana wartość, a nie słowo.
- Nie. Komputer nie rozumie słowa {{lives}}. Nazwa nic dla niego nie znaczy, więc pod spodem może leżeć dowolna wartość.
verify: output
:::

## Uruchom

Przepisz program z początku lekcji do edytora na dole strony i naciśnij **Uruchom**. Potem zamień {{valA}} na własne imię i uruchom jeszcze raz.

## Śledź program

:::trace
id: tr_vars
q: Wypełnij tabelę. Co jest zapisane pod każdą nazwą po wykonaniu każdej linii?
code:
  let {{hero}} = "{{valA}}";
  let {{title}} = "{{valT}}";
  {{show}}({{title}});
vars: {{hero}}, {{title}}
rows:
- 1 | {{valA}} | -
- 2 | ={{valA}} | {{valT}}
- 3 | ={{valA}} | ={{valT}}
explain: Linia 2 tworzy {{title}} i nie rusza {{hero}}. Linia 3 tylko wypisuje: czyta {{title}} i niczego w tabeli nie zmienia.
hint: Każdy wiersz pokazuje, co jest zapisane po tej linii. Kreska oznacza, że nazwa jeszcze nie istnieje. Linia, która tylko wypisuje, powtarza wiersz powyżej.
:::

## Uzupełnij luki

Ten sam plan, ale brakuje dwóch rzeczy: nazwy zmiennej, użytej dwa razy.

:::faded
id: fd_hero
q: Dokończ program, żeby wypisał powitanie, a potem "{{valB}}". Nazwę zmiennej możesz wymyślić, byle w obu lukach była ta sama.
code:
  let ___ = "{{valB}}";
  {{show}}("{{msgHello}}");
  {{show}}(___);
answers:
- {{hero}} | *ident
- {{hero}} | *ident
explain: Nazwa podana po `let` to nazwa używana później. Bez cudzysłowu znaczy "wartość zapisana pod tą nazwą".
hint: Nazwa, którą tworzy `let`, jest nazwą, której ma użyć ostatnia linia, bez cudzysłowu.
:::

## Teraz Ty

W edytorze są już dwie zmienne: bohater i tytuł. Pod nimi napisz dwie linie. Pierwsza pokazuje **tytuł**, druga pokazuje **bohatera**. Pokaż *wartości* zapisane w zmiennych, a nie ponownie wpisane słowa: testy zmieniają dwie oznaczone linie (kończą się na `// {{input}}`) i uruchamiają program jeszcze raz. Potem naciśnij **Sprawdź odpowiedzi**.
