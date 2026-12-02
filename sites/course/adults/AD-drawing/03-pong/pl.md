---
title: Projekt: Pong
summary: Dokończ grę w Ponga: piłka ma odbijać się od prawej paletki, a pudło ma zwiększać wynik przeciwnika.
checks:
  check_hit: Po 20 klatkach piłka odbiła się od prawej paletki i leci w lewo
  check_score: Po 200 klatkach paletki, piłka i wyniki są takie jak oczekiwane
---
**Cel.** Dokończysz grę w Ponga: dwie paletki, piłka i wynik. Potrzebujesz animacji z AD.2 i warunków `if`. `class` (jak `struct`, ale wspólna: każda część programu widzi tę samą) nie ma jeszcze własnej lekcji; pokazuje ją kod startowy.

Ta lekcja ma inny rytm niż wcześniejsze: dostajesz prawie gotowy program i uzupełniasz jedną brakującą część. Tak się pracuje w praktyce: najpierw czytasz, potem zmieniasz. Gra gra sama przeciwko sobie. Płótno na razie nie przekazuje klawiatury ani myszy, więc sterowanie nie jest jeszcze częścią zadania. Obie paletki są wolne i czasem pudłują.

**{{state}}** gry jest w klasie `{{gameType}}`: położenie piłki `bx`, `by`, jej prędkość `vx`, `vy`, dwie paletki i ich wyniki. Metoda `{{stepFn}}` zmienia go o jedną klatkę, a `{{drawFn}}` rysuje. `class` jest tu dobrym wyborem, bo `{{gameType}}` jest jedną rzeczą, którą współdzielą `main` i funkcja zwrotna.

**{{collision}}** piłki z paletką to pytanie: czy wysokość piłki `by` mieści się między górą paletki `y` a jej dolną krawędzią `y + 40.0`? Jeśli tak, odbijamy piłkę (`vx = -vx`). Jeśli nie, przeciwnik dostaje punkt.

Zacznij od uruchomienia kodu startowego. Po lewej stronie wszystko działa: piłka odbija się od lewej paletki, a pudło liczy się jako punkt. Po prawej stronie piłka znika z płótna.

## Przewidź

:::predict
id: p_hit
q: Piłka ma `by = 100.0`, a prawa paletka `y = 80.0` i wysokość 40.0. Czy piłka trafia w paletkę?
options:
- Tak: 100.0 jest między 80.0 a 120.0
- Nie: 100.0 jest większe niż 80.0
- Nie: piłka musi być dokładnie w `y`
answer: 1
tags:
- -
- hit_test
- hit_test
explain: Paletka zajmuje wysokości od `y` do `y + 40.0`, czyli od 80.0 do 120.0. Piłka na 100.0 jest w środku tego zakresu, więc trafia. Trafienie wymaga dwóch porównań naraz: `by >= y` i `by <= y + 40.0`.
why:
- Tak. Paletka zajmuje wysokości od 80.0 do 120.0, a 100.0 leży w środku. Trafienie to dwa porównania naraz: `by >= y` i `by <= y + 40.0`.
- Nie. Samo `by > y` nie wystarcza: piłka może też być za dolną krawędzią paletki. Potrzebne są oba końce zakresu.
- Nie. Paletka ma wysokość 40.0, więc trafia każda piłka od `y` do `y + 40.0`, a nie tylko ta dokładnie w `y`.
:::

:::predict
id: p_vx
q: Piłka dochodzi do prawej paletki z `vx = 3.0` i trafia. Ile wynosi `vx` po odbiciu?
value: -3.0
tag: no_paddle_hit
explain: Odbicie odwraca kierunek poziomy, więc `vx = -vx`. Z 3.0 robi się -3.0 i piłka leci w lewo, tak samo szybko.
whyWrong: Odbicie odwraca kierunek poziomy, ale nie szybkość: `vx = -vx`. Z 3.0 robi się -3.0, a nie 0 i nie 3.0. Piłka wraca tak samo szybko.
:::

## Śledź odbicie

To uproszczony model prawej krawędzi, z liczbami całkowitymi: linia odbicia jest w 144.

:::trace
id: tr_edge
tag: no_paddle_hit
q: Wpisz wartości po każdej linii, która się wykonuje.
code:
  let bx = 150;
  let vx = 3;
  bx = bx + vx;
  if (bx > 144) {
    vx = -vx;
    bx = 144;
  }
vars: bx, vx
rows:
- 1 | 150 | -
- 2 | =150 | 3
- 3 | 153 | =3
- 5 | =153 | -3
- 6 | 144 | =-3
explain: Piłka najpierw przekracza linię (153), więc warunek jest prawdziwy: prędkość zmienia znak, a piłka wraca na linię 144.
hint: Gdy warunek jest prawdziwy, wykonują się obie linie bloku: `vx` zmienia znak, a `bx` wraca na linię 144. Wiersz po ruchu pokazuje piłkę za linią.
:::

## Przykład z planem

Lewa krawędź w kodzie startowym ma ten sam plan, którego potrzebujesz po prawej: (1) czy piłka minęła linię, (2) trafienie: odbij i połóż na linii, (3) pudło: punkt dla przeciwnika i nowe podanie.

## Uzupełnij luki

:::faded
id: fd_hit
tag: hit_test
q: Test trafienia jako funkcja: piłka na wysokości `by` trafia w paletkę, której góra jest w `y`.
code:
  function {{hitFn}}(by: f64, y: f64): bool {
    return by >= ___ && by <= y + ___;
  }
answers:
- y
- 40.0
explain: Dolna krawędź to góra plus wysokość paletki, czyli y + 40.0. Dwa porównania połączone przez `&&` muszą być prawdziwe jednocześnie.
hint: Trafienie to dwa porównania połączone przez `&&`: piłka jest co najmniej na górze paletki `y` i co najwyżej na jej dole, czyli `y` plus wysokość 40.0.
:::

## Ułóż linie w kolejności

:::parsons
id: ps_edge
tag: no_paddle_hit
q: Ułóż blok lewej krawędzi z kodu startowego.
lines:
  if (this.bx < 16.0) {
    if (this.by >= this.{{leftP}}.y && this.by <= this.{{leftP}}.y + 40.0) {
      this.vx = -this.vx;
      this.bx = 16.0;
    } else {
      this.{{rightP}}.{{score}} = this.{{rightP}}.{{score}} + 1;
      this.{{serve}}(true);
    }
  }
explain: Najpierw sprawdzamy, czy piłka minęła linię. W środku: trafienie odbija piłkę, a w `else` pudło daje punkt i nowe podanie.
hint: Zewnętrzny `if` pyta, czy piłka minęła linię, wewnętrzny, czy trafiła w paletkę, a `else` wewnętrznego obsługuje pudło.
:::

## Zmień i zobacz

W kodzie startowym zmień prędkość prawej paletki `1.3` na `0.3` (to jest w wywołaniu `{{chase}}`). Uruchom i patrz na wynik po kilkudziesięciu sekundach. Kto wygrywa i dlaczego?

## Teraz Ty

Dopisz brakujący blok prawej krawędzi w miejscu komentarza. To lustro lewego bloku: piłka jest za linią `w - 16.0`, trafienie odbija ją i kładzie na linii, a pudło daje punkt lewej paletce i podaje piłkę w lewo (`{{serve}}(false)`). Dwa testy porównują obraz po 20 i po 300 klatkach.
