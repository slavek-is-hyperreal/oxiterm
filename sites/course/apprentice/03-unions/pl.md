---
title: Jedna rzecz, kilka kształtów
summary: Typ sumy mówi „to jest jedno z tych”, a switch obsługuje każdy przypadek.
checks:
  check_area: pole prostokąta i kwadratu
  check_name: name() daje nazwę każdego kształtu
  check_round: isRound() wie, że koło jest okrągłe
---
Czasem wartość może być jedną z kilku różnych rzeczy, a każda niesie inne informacje. Koło ma promień. Prostokąt ma szerokość i wysokość. **Typ sumy** (po angielsku *union*) wylicza możliwości, oddzielone znakiem `|`. Każda możliwość ma pole `kind` ze stałym słowem, które je odróżnia:

```oxs
type Shape =
  | { kind: "circle"; r: f64 }
  | { kind: "rect"; w: f64; h: f64 };

function corners(s: Shape): i32 {
  switch (s.kind) {
    case "circle":
      return 0;
    case "rect":
      return 4;
  }
}
```

`switch` patrzy na `s.kind` i wykonuje pasujący przypadek. W przypadku możesz używać pól, które ma ten rodzaj: w `"circle"` istnieje `s.r`. Poza nim nie istnieje i edytor Cię powstrzyma. To wielki prezent od typów sum: program nie zapyta prostokąta o promień.

Dwie zasady chronią Cię przed błędami. `switch` musi wymienić **każdy** rodzaj (dodasz nowy rodzaj do typu, a każdy `switch`, który o nim zapomniał, staje się błędem: kompilator daje Ci listę miejsc do poprawienia). I przypadki nie „przelewają się”: nie ma `break`.

Wartość robisz, zapisując `kind` i pola tam, gdzie typ jest znany: `const s: Shape = { kind: "circle", r: 2.0 };`.

## Twoja kolej

Szablon ma trzy rodzaje kształtów, a `area` zna już koło.

1. Dokończ `area` dla prostokąta i kwadratu.
2. `name(s)`: napisz cały `switch`, który daje `"circle"`, `"rectangle"` albo `"square"`.
3. `isRound(s)`: `true` tylko dla koła.

:::details Podpowiedź
Pole prostokąta to `s.w * s.h`, kwadratu `s.side * s.side`. Skopiuj kształt `switch` z `area`; każdy przypadek kończy się `return`.
:::
