---
title: Klasa jest wspólna: jeden obiekt, dwie nazwy
summary: Klasa jest odwołaniem. Druga nazwa nie kopiuje obiektu, więc zmiana przez jedną nazwę jest widoczna przez drugą. Inny obiekt robi dopiero new.
checks:
  check_shared: Rysunek ma jeden obrys pudełka, przesunięty i powiększony, tak jak oczekiwany
---
**Cel.** Nadasz jednemu pudełku drugą nazwę i zmienisz je przez tę nazwę. Potrzebujesz lekcji o strukturze (AD.1c). Ta lekcja przygotowuje grę z AD.3, w której jeden obiekt jest wspólny dla całego programu.

`class` wygląda jak `struct`, ale ma jedną ważną różnicę: jest **{{reference}}m**. `new {{boxType}}()` robi jedno pudełko, a `a` to nazwa, która do niego prowadzi. Linia `const b = a;` nie kopiuje pudełka. Nadaje temu samemu pudełku drugą nazwę. Zmiana przez `b` jest zmianą jedynego pudełka, więc `a` ją widzi. Inne pudełko zrobi dopiero kolejne `new`.

```oxs
import { Canvas } from "host:canvas";

class {{boxType}} {
  x: i32 = 10;
  {{sizeField}}: i32 = 20;

  {{growFn}}(n: i32): void {
    this.{{sizeField}} = this.{{sizeField}} + n;
  }
}

export function main({{canvasVar}}: Canvas): void {
  {{canvasVar}}.clear({{canvasVar}}.rgb(255, 255, 255));
  // {{cClass1}}
  const a: {{boxType}} = new {{boxType}}();
  // {{cClass2}}
  const b: {{boxType}} = a;
  // {{cClass3}}
  b.{{growFn}}(10);
  {{canvasVar}}.rect(a.x, 20, a.{{sizeField}}, a.{{sizeField}}, {{canvasVar}}.rgb(40, 90, 200), false);
}
```

Pola mogą mieć wartość początkową (`x: i32 = 10;`), i taką daje `new`. Metoda klasy nie potrzebuje `mutating`: obiekt jest wspólny, więc zawsze wolno go zmieniać.

## Przewidź

:::predict
id: p_alias
q: Ile wynosi `a.{{sizeField}}` po wykonaniu tego programu?
code:
  class {{boxType}} {
    {{sizeField}}: i32 = 20;
    {{growFn}}(n: i32): void {
      this.{{sizeField}} = this.{{sizeField}} + n;
    }
  }
  export function main(): void {
    const a = new {{boxType}}();
    const b = a;
    b.{{growFn}}(10);
  }
options:
- 20
- 30
- 10
answer: 2
tags:
- class_is_copied
- -
- -
why:
- Nie. Tak jest dla `struct`, która jest kopiowana. `class` jest odwołaniem: `const b = a;` nadaje temu samemu pudełku drugą nazwę, więc `powieksz` zmienia pudełko, które widzi też `a`.
- Tak. `new` robi jedno pudełko, a `a` i `b` to dwie nazwy tego samego pudełka. `b.powieksz(10)` zmienia to jedno pudełko, więc `a.rozmiar` to 30.
- Nie. Nic nie robi rozmiaru 10: pole zaczyna od 20, a `powieksz` dodaje do niego 10.
explain: Obiekt klasy jest wspólny, a nie kopiowany. Przypisanie go do innej nazwy dodaje tylko nazwę, więc zmiana przez dowolną nazwę jest widoczna przez wszystkie pozostałe.
:::

:::predict
id: p_count
q: Ile pudełek robi ten program? Wpisz liczbę.
code:
  class {{boxType}} {
    x: i32 = 10;
  }
  export function main(): void {
    const a = new {{boxType}}();
    const b = a;
    const c = new {{boxType}}();
  }
value: 2
tag: class_is_copied
whyWrong: Jeśli wpisano 3, policzono nazwy: a, b i c. Pudełko robi tylko `new`, a `const b = a;` dodaje wyłącznie nazwę. Są dwa `new`, więc są dwa pudełka.
explain: Pudełka powstają tylko przez `new`. Tu `a` i `b` prowadzą do pierwszego pudełka, a `c` do drugiego: dwa pudełka, trzy nazwy.
:::

## Uruchom

Wpisz do edytora program z przykładu poniżej i naciśnij **Uruchom**. Pudełko jest rysowane przez `a`. Czy to powiększone?

## Śledź nazwy

:::trace
id: tr_names
q: Wpisz rozmiar widziany przez każdą nazwę po każdej linii tego programu.
code:
  class {{boxType}} {
    {{sizeField}}: i32 = 20;
    {{growFn}}(n: i32): void {
      this.{{sizeField}} = this.{{sizeField}} + n;
    }
  }
  export function main(): void {
    const a = new {{boxType}}();
    const b = a;
    b.{{growFn}}(10);
    a.{{growFn}}(5);
  }
vars: a.{{sizeField}}, b.{{sizeField}}
rows:
- 8 | =20 | -
- 9 | =20 | 20
- 10 | 30 | 30
- 11 | 35 | 35
hint: Jest jedno pudełko z dwiema nazwami. Każde `powieksz`, przez `a` albo przez `b`, zmienia to jedno pudełko, więc obie nazwy zawsze pokazują ten sam rozmiar.
explain: Obie kolumny są zawsze równe, bo `a` i `b` to to samo pudełko. `powieksz(10)` robi 30, a `powieksz(5)` robi 35, niezależnie od użytej nazwy.
:::

## Uzupełnij luki

:::faded
id: fd_alias
q: Dokończ program: zrób pudełko raz, a potem nadaj temu samemu pudełku drugą nazwę.
code:
  class {{boxType}} {
    x: i32 = 10;
  }
  export function main(): void {
    const a = ___ {{boxType}}();
    const b = ___;
  }
answers:
- new
- a
hint: Pierwsza luka to słowo, które robi nowy obiekt, użyte raz. Druga luka to nazwa pudełka, które już istnieje, bo nowe pudełko nie jest potrzebne.
explain: `new` robi pudełko, a `const b = a;` nazywa to samo pudełko jeszcze raz. Drugie `new` zrobiłoby drugie, osobne pudełko.
:::

## Zmień i zobacz

W przykładzie zamień `const b: {{boxType}} = a;` na `const b: {{boxType}} = new {{boxType}}();`. Które pudełko jest teraz narysowane i dlaczego rysunek się cofa?

## Teraz Ty

Edytor robi pudełko `a` i je rysuje. Między tymi liniami nadaj temu samemu pudełku nazwę `b`, przesuń je o 60 w prawo i powiększ o 10, oba przez `b`. Nie używaj `new` drugi raz. Naciśnij **Sprawdź odpowiedzi**, żeby zobaczyć swój rysunek obok oczekiwanego.
