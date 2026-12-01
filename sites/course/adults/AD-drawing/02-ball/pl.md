---
title: Piłka, która odbija się od podłogi
summary: Struktura trzyma stan piłki, metoda zmienia go o jedną klatkę, a wywołanie zwrotne powtarza ją co klatkę.
checks:
  check_fall: Po 12 klatkach piłka jest tam, gdzie oczekiwano
  check_bounce: Po 40 klatkach piłka odbiła się od podłogi
  check_later: Po 120 klatkach rysunek jest taki jak oczekiwany
---
**Cel.** Zaanimujesz piłkę, która spada i odbija się. Zakładamy `struct` z metodą `mutating` (A5.1) oraz rysowanie z poprzedniej lekcji.

Animacja to rysunek, który się zmienia. Program nie może jednak poczekać: wywołuje `plotno.on_frame(funkcja)` i oddaje płótnu **{{callback}}**, czyli funkcję, którą płótno samo wywoła co **{{frame}}** (około 30 razy na sekundę) z jej numerem. Numer klatki to jedyny zegar, jakiego wolno używać: ten sam program rysuje po N klatkach ten sam obraz na każdym komputerze, więc można go sprawdzić.

**{{state}}** piłki (gdzie jest i jak szybko leci) to cztery liczby w `struct`. Metoda `mutating` zmienia ten stan o jedną klatkę.

```oxs
import { Canvas } from "host:canvas";

struct {{ballType}} {
  x: f64;
  vx: f64;

  mutating {{stepFn}}({{floor}}: f64): void {
    this.x = this.x + this.vx;
    if (this.x > {{floor}}) {
      this.x = {{floor}};
      this.vx = -this.vx;
    }
  }
}

export function main({{canvasVar}}: Canvas): void {
  let {{ball}}: {{ballType}} = { x: 10.0, vx: 3.0 };
  {{canvasVar}}.on_frame(({{frameVar}}: i64) => {
    {{ball}}.{{stepFn}}(150.0);
    {{canvasVar}}.clear({{canvasVar}}.rgb(255, 255, 255));
    {{canvasVar}}.circle({{ball}}.x, 50.0, 6.0, {{canvasVar}}.rgb(40, 90, 200), true);
  });
}
```

Funkcja strzałkowa w `on_frame` używa `{{ball}}` z `main`. `struct` jest wartością, ale zmienna `let` jest jedna i funkcja ją zmienia. Wpisz program, uruchom i patrz, jak piłka lata w prawo i w lewo.

## Przewidź

:::predict
id: p_dir
q: W programie powyżej piłka ma `vx: 3.0` i dochodzi do ściany w 150. Co się dzieje z `vx` przy odbiciu?
options:
- Zmienia znak: z 3.0 na -3.0, więc piłka leci w lewo
- Zmienia się na 0.0 i piłka staje
- Nic, `vx` zostaje 3.0 i piłka wychodzi poza płótno
answer: 1
tags:
- -
- bounce_sign
- bounce_sign
explain: Linia `this.vx = -this.vx;` odwraca znak prędkości. Od następnej klatki x maleje.
:::

:::predict
id: p_frames
q: Ile razy płótno wywoła funkcję z `on_frame` w ciągu 3 sekund (około 30 klatek na sekundę)?
value: 90
tag: frame_rate
explain: Mniej więcej tyle: 3 razy 30. Dokładna liczba nie jest ważna dla programu: ważny jest numer klatki.
:::

## Śledź klatki

Uproszczony model tej samej reguły, z liczbami całkowitymi: grawitacja 2. W każdej klatce najpierw rośnie prędkość, potem zmienia się położenie.

:::trace
id: tr_frames
tag: no_gravity
q: Wpisz wartości po każdej linii.
code:
  let vy = 0;
  let y = 20;
  vy = vy + 2;
  y = y + vy;
  vy = vy + 2;
  y = y + vy;
vars: vy, y
rows:
- 1 | 0 | -
- 2 | =0 | 20
- 3 | 2 | =20
- 4 | =2 | 22
- 5 | 4 | =22
- 6 | =4 | 26
explain: W klatce 1 piłka spada o 2, w klatce 2 o 4: spada coraz szybciej, bo prędkość rośnie w każdej klatce.
:::

## Przykład z planem

Plan jednej klatki ma trzy kroki, a metoda `{{stepFn}}` ma je w tej kolejności: (1) zmień prędkość, (2) przesuń piłkę, (3) obsłuż odbicie. Powyższy przykład ma tylko kroki 2 i 3, bo piłka nie spada. Dopisz do niego krok 1 w swojej metodzie.

## Uzupełnij luki

:::faded
id: fd_step
tag: no_gravity
q: Początek kroku: grawitacja zmienia prędkość pionową, a ta zmienia położenie.
code:
  struct {{ballType}} {
    y: f64;
    vy: f64;
    mutating {{stepFn}}(): void {
      this.vy = this.vy + ___;
      this.y = this.y + this.___;
    }
  }
answers:
- 0.5
- vy
explain: Najpierw prędkość, potem położenie: przesuwamy piłkę o już zmienioną prędkość.
:::

## Ułóż linie w kolejności

:::parsons
id: ps_step
tag: no_bounce
q: Ułóż metodę jednego kroku.
lines:
  this.vy = this.vy + 0.5;
  this.x = this.x + this.vx;
  this.y = this.y + this.vy;
  if (this.y > {{floor}}) {
    this.y = {{floor}};
    this.vy = -this.vy * 0.9;
  }
explain: Najpierw grawitacja, potem ruch, a odbicie na końcu, gdy piłka zeszła poniżej podłogi.
:::

## Zmień i zobacz

Zmień `0.9` na `1.0`, a potem na `0.5`. Uruchom i obserwuj po kilkudziesięciu klatkach. Co robi piłka i dlaczego?

## Teraz Ty

Uzupełnij metodę `{{stepFn}}` w kodzie startowym według planu: grawitacja 0.5, ruch, odbicie od podłogi `{{floor}}` z zachowaniem 90 procent prędkości. Trzy testy porównują rysunek po 12, 40 i 120 klatkach.
