---
title: Piłka, która odbija się od podłogi
summary: Struktura trzyma stan piłki, metoda zmienia go o jedną klatkę, a wywołanie zwrotne powtarza ją co klatkę.
checks:
  check_fall: Po 12 klatkach piłka jest tam, gdzie oczekiwano
  check_bounce: Po 40 klatkach piłka odbiła się od podłogi
  check_later: Po 120 klatkach rysunek jest taki jak oczekiwany
---
**Cel.** Zaanimujesz piłkę, która spada i odbija się. Potrzebujesz rysowania z AD.1. `struct` (kilka nazwanych liczb razem) z metodą `mutating` (taką, która może je zmienić) nie ma jeszcze własnej lekcji: przeczytaj program poniżej jak wzór, a komentarze mówią, co robi każda część.

Animacja to rysunek, który się zmienia. Program nie może jednak poczekać: wywołuje `plotno.on_frame(funkcja)` i oddaje płótnu **{{callback}}**, czyli funkcję, którą płótno samo wywoła co **{{frame}}** (około 30 razy na sekundę) z jej numerem. Numer klatki to jedyny zegar, jakiego wolno używać: ten sam program rysuje po N klatkach ten sam obraz na każdym komputerze, więc można go sprawdzić.

**{{state}}** piłki (gdzie jest i jak szybko leci) to dwie liczby w `struct`: `x` i `vx`. Metoda `mutating` zmienia ten stan o jedną klatkę.

```oxs
import { Canvas } from "host:canvas";

struct {{ballType}} {
  // {{cBallState}}
  x: f64;
  vx: f64;

  mutating {{stepFn}}({{floor}}: f64): void {
    // {{cBallMove}}
    this.x = this.x + this.vx;
    // {{cBallWall}}
    if (this.x > {{floor}}) {
      this.x = {{floor}};
      this.vx = -this.vx;
    }
  }
}

export function main({{canvasVar}}: Canvas): void {
  let {{ball}}: {{ballType}} = { x: 10.0, vx: 3.0 };
  {{canvasVar}}.on_frame(({{frameVar}}: i64) => {
    // {{cBallFrame}}
    {{ball}}.{{stepFn}}(150.0);
    {{canvasVar}}.clear({{canvasVar}}.rgb(255, 255, 255));
    {{canvasVar}}.circle({{ball}}.x, 50.0, 6.0, {{canvasVar}}.rgb(40, 90, 200), true);
  });
}
```

Funkcja strzałkowa w `on_frame` używa `{{ball}}` z `main`. `struct` jest wartością, ale zmienna `let` jest jedna i funkcja ją zmienia.

## Przewidź

:::predict
id: p_dir
q: W programie z przykładu piłka ma `vx: 3.0` i dochodzi do ściany w 150. Co się dzieje z `vx` przy odbiciu?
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
why:
- Tak. `this.vx = -this.vx;` odwraca znak prędkości: z 3.0 robi się -3.0, więc od następnej klatki `x` maleje.
- Nie. Odbicie nie odbiera prędkości, tylko odwraca jej kierunek. Piłka leci dalej tak samo szybko, w drugą stronę.
- Nie. Gdyby `vx` zostało 3.0, piłka wyszłaby poza płótno. Dlatego `if` ustawia `x` na ścianie i odwraca `vx`.
:::

:::predict
id: p_frames
q: Ile razy płótno wywoła funkcję z `on_frame` w ciągu 3 sekund (około 30 klatek na sekundę)?
value: 90
tag: frame_rate
explain: Mniej więcej tyle: 3 razy 30. Dokładna liczba nie jest ważna dla programu: ważny jest numer klatki.
whyWrong: Klatek jest około 30 na sekundę, więc w 3 sekundy będzie ich około 3 razy 30, czyli 90. Jeśli wpisano 3 albo 30, policzono sekundy albo klatki z jednej sekundy: sekundy na klatki przelicza się mnożeniem.
:::

## Uruchom

Wpisz program z początku lekcji, uruchom go i patrz, jak piłka lata w prawo i w lewo. Czy zgadza się to z tym, co przewidziano o `vx`?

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
hint: W każdej klatce najpierw rośnie prędkość `vy`, a dopiero potem `y` zmienia się o nową prędkość. Druga klatka przesuwa więc piłkę o 4, a nie o 2.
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
hint: Grawitacja zmienia prędkość `vy`, a prędkość zmienia położenie `y`. Pierwsza luka to grawitacja, 0.5, a druga to nazwa prędkości.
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
hint: Najpierw grawitacja zmienia prędkość, potem ruch zmienia położenie, a dopiero na końcu sprawdzamy, czy piłka minęła podłogę.
:::

## Zmień i zobacz

Zmień `0.9` na `1.0`, a potem na `0.5`. Uruchom i obserwuj po kilkudziesięciu klatkach. Co robi piłka i dlaczego?

## Teraz Ty

Uzupełnij metodę `{{stepFn}}` w kodzie startowym według planu: grawitacja 0.5, ruch, odbicie od podłogi `{{floor}}` z zachowaniem 90 procent prędkości. Trzy testy porównują rysunek po 12, 40 i 120 klatkach.
