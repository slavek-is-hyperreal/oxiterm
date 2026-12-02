---
title: Linie wykonują się jedna po drugiej
summary: Program to lista poleceń. Zrób, żeby powiedział dwie rzeczy.
checks:
  check_lines: Program wypisuje dwie linie, w tej kolejności
---
**Cel.** Na końcu napiszesz krótki {{program}}, który mówi dwie rzeczy, jedną po drugiej.

**{{program}}** to lista **poleceń**. Komputer wykonuje je po kolei, od góry do dołu. Trudną część ustawień strona zrobiła już za Ciebie: Ty piszesz tylko same linie.

Polecenie `{{show}}("...")` każe komputerowi wypisać jedną linię tekstu. To polecenie przygotował nasz kurs, a nie sam język OxiScript; w prawdziwych programach robi się to trochę inaczej i pokażemy to później. Tekst piszemy w cudzysłowie, a polecenie kończymy średnikiem `;`, tak jak zdanie kończymy kropką. Możesz przepisać te dwie linie do edytora na dole strony i nacisnąć **Uruchom**, żeby zobaczyć, jak działają.

```oxs
{{show}}("{{msgHi}}");
{{show}}("{{msgIAm}}");
```

## Przewidź

Najpierw przyjrzyj się, potem odpowiedz. Prawdziwy wynik zobaczysz po naciśnięciu przycisku.

:::predict
id: p_order
q: Co ten program wypisze na ekranie?
code:
  {{show}}("{{msgHi}}");
  {{show}}("{{msgBye}}");
  {{show}}("{{msgGo}}");
options:
- {{msgHi}} / {{msgBye}} / {{msgGo}}
- {{msgGo}} / {{msgBye}} / {{msgHi}}
- {{msgBye}} / {{msgGo}} / {{msgHi}}
answer: 1
tags:
- -
- all_at_once
- all_at_once
verify: output
why:
- Tak. Komputer zaczyna od góry i schodzi w dół, więc pierwsza zapisana linia jest pierwszą linią na ekranie.
- Nie. To kolejność od dołu do góry. Komputer nigdy nie zaczyna od dołu: czyta najpierw linię na górze.
- Nie. To pomieszana kolejność. Żadna linia nie wyskakuje do przodu: linie wykonują się dokładnie w takiej kolejności, w jakiej są zapisane.
explain: Komputer zaczyna od góry i schodzi w dół, jedno polecenie naraz. Pierwsza zapisana linia jest więc pierwszą linią na ekranie.
:::

:::predict
id: p_count
q: Ile linii wypisze ten program?
code:
  {{show}}("{{msgGo}}");
  {{show}}("{{msgGo}}");
  {{show}}("{{msgWin}}");
value: 3
tag: extra_line
why: Odpowiedź to trzy. Są trzy polecenia i każde wypisuje jedną linię, także wtedy, gdy dwa mówią to samo.
explain: Każde `{{show}}("...")` wypisuje dokładnie jedną linię, nawet gdy dwa z nich mówią to samo.
:::

## Śledź program

:::trace
id: tr_lines
q: Śledź program. Ile linii jest na ekranie po wykonaniu każdej linii?
code:
  {{show}}("{{msgHi}}");
  {{show}}("{{msgIAm}}");
  {{show}}("{{msgBye}}");
vars: linii na ekranie
rows:
- 1 | 1
- 2 | 2
- 3 | 3
explain: Komputer przesuwa się w dół o jedną linię naraz. Każde polecenie dodaje jedną linię do ekranu.
hint: Licz linie, które już się wykonały, a nie te, które dopiero będą.
:::

## Ułóż linie w kolejności

:::parsons
id: ps_order
q: Ułóż linie tak, żeby {{program}} najpierw się przywitał, potem podał imię, potem powiedział "{{msgGo}}", a na końcu się pożegnał. Użyj strzałek przy linii albo naciśnij Alt i strzałki na wybranej linii.
lines:
  {{show}}("{{msgHi}}");
  {{show}}("{{msgIAm}}");
  {{show}}("{{msgGo}}");
  {{show}}("{{msgBye}}");
explain: {{order}} linii to {{order}} wyniku.
hint: Którą linię ekran ma pokazać najpierw? Ta linia idzie na samą górę.
:::

## Uzupełnij luki

Ten sam plan, ale czegoś brakuje. Wpisz, czego brakuje, i naciśnij Sprawdź.

:::faded
id: fd_second
q: Dokończ {{program}}. Druga linia ma pokazać pożegnanie.
code:
  {{show}}("{{msgHi}}");
  ___("{{msgIAm}}");
  {{show}}("___");
answers:
- {{show}}
- {{msgBye}}
explain: Nazwa polecenia stoi przed nawiasem, a tekst jest w cudzysłowie.
hint: Spójrz na linię nad luką: ma ten sam kształt. Nazwa stoi przed nawiasem, a tekst jest w cudzysłowie.
:::

## Teraz Ty

Napisz {{program}} z dwiema liniami. Pierwsza ma wypisać `{{msgGo}}`, druga `{{msgWin}}`. Wpisz tekst dokładnie tak samo, z takimi samymi wielkimi literami i znakami. Potem naciśnij **Sprawdź odpowiedzi**.
