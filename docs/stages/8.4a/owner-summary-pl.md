# 8.4a Async specification (specyfikacja async): streszczenie dla właściciela

Data: 2026-12-09. Pełny dokument (po angielsku): [async-spec.md](async-spec.md). Ten plik mówi prostym językiem, co ustalono i o czym musisz zdecydować.

## Słowniczek (nowe pojęcia)

* **Zadanie (task)**: jeden „wątek” programu wewnątrz jednej instancji. Zadania nie działają naprawdę równolegle; zmieniają się tylko w miejscach `await` (czekania).
* **Izolat (isolate)**: osobna kopia programu z własną pamięcią i własnym paliwem. Izolaty mogą działać równolegle na wielu rdzeniach; rozmawiają tylko przez kanały.
* **Kanał**: rura między dwoma izolatami o zadeklarowanej pojemności (np. 4 wiadomości). Pełna rura = nadawca czeka (to jest *backpressure*, „przeciwciśnienie”).
* **Maszyna stanów**: sposób, w jaki kompilator zamienia funkcję z `await` na zwykły kod: zapamiętuje „na którym `await` stoję” w małym obiekcie na stercie i wraca do niego, gdy przyjdzie odpowiedź.
* **JSPI**: funkcja przeglądarek pozwalająca kodowi Wasm „zasnąć” i poczekać na obietnicę (Promise) JavaScriptu.

## Co ustalono

1. **`async` piszemy, a kompilator i tak sprawdza.** Zgodnie z Twoją decyzją D-35: funkcja, która czeka, musi mieć słowo `async`; kompilator sam wylicza, które funkcje czekają, i jeśli brakuje `async`, podpowiada poprawkę jednym kliknięciem. Sygnatury (eksporty, interfejsy, `@host`) zawsze pokazują, że funkcja czeka. W pełni automatyczne wnioskowanie odrzuciłem: jedno `await` głęboko w pomocniczej funkcji zmieniałoby po cichu typy wszystkich wywołujących aż do `main`.
2. **Jeden mechanizm wszędzie: maszyna stanów w kompilatorze.** Ten sam kod działa w wasmi (serwer, playground, przeglądarka), natywnie (w2c2) i na ESP32. Nie dodajemy nic do IR: trzy przykłady z bramki przetłumaczyłem ręcznie na obecne OxiIR i obecny weryfikator je przyjął (bramka „bez zmiany IR”: **spełniona**). `Terminator::Await` zostaje tylko zarezerwowaną nazwą.
3. **Dwa rodzaje czekania na hosta.** Dzisiejsze wywołania `host:net`, `host:proc` (do 600 s!) są *blokujące*: cały program stoi. Zostają, bo są dobre dla prostych programów. Dochodzą wersje *awaitowalne* (`await net.recv_async(...)`): program w tym czasie robi coś innego. Serwer czekający na klientów nie zużywa wtedy limitu czasu wywołania.
4. **Współbieżność strukturalna.** Każde zadanie i każdy izolat należy do jakiegoś zakresu (`scope`); nic nie „ucieka”. Wyjście z zakresu anuluje to, na co nikt nie czekał.
5. **Anulowanie.** Anulowane zadanie po prostu nie jest już wznawiane; uruchamiają się tylko jego bloki `defer`. Bloki wymiany (exchange blocks) należące do zadania są zwalniane, a wysyłka, która jeszcze nie weszła do kanału, przepada (blok był już przekazany). Odebrany, ale nieprzeczytany blok wraca na początek kanału, więc nic nie ginie.
6. **Determinizm.** Jeśli program używa tylko zakresów, `await` i kanałów, wynik, zawartość kanałów, paliwo każdego izolatu i to, czy będzie zakleszczenie, nie zależą od harmonogramu (sieci Kahna). Niedeterministyczne są tylko jawne konstrukcje: `select`, `tryScope` (pierwszy błąd wygrywa), `trySend`, wyścigi z zegarem; każdy ich wybór trafia do dziennika wyborów (domyślnie włączonego, jak zdecydowałeś), więc przebieg da się odtworzyć.
7. **Paliwo.** Czekanie nic nie kosztuje. Samo `await` kosztuje stałą kwotę z tabeli kosztów; budzenie i ponowne sprawdzanie nie są liczone, więc paliwo nie zależy od tego, ile razy zadanie obudzono. Każdy izolat ma własne paliwo.
8. **Zakleszczenie (deadlock).** Gdy wszystkie izolaty czekają na siebie nawzajem i nic z zewnątrz nie może ich obudzić, program zatrzymuje się z raportem „kto na co czeka” (`E0880`, proponowany), bez żadnego timeoutu.
9. **JSPI sprawdziłem w oficjalnych notach wydań:** Chrome 137 i Edge 137 (maj 2025), Firefox 153 (21.07.2026), Safari 27 (14.09.2026). Twoje źródło (wideo) się zgadza; tylko blog V8 podaje „Firefox 139”, co przeczy MDN. **Ale JSPI nie jest nam potrzebne do `await`:** w przeglądarce nasz program działa wewnątrz wasmi, które samo jest częścią rdzenia strony; uśpienie przez JSPI zamroziłoby cały rdzeń strony. Dla starszych przeglądarek i dla wasmi wystarczają „wznawialne wywołania” wasmi (resumable calls). Asyncify odrzucam. JSPI przyda się później w wąskim zakresie (np. kapsuły z innymi językami, 8.Capsule OxiCapsule).
10. **Kody błędów** są tylko zaproponowane (zakres `E0800-0899`); nic nie dodałem do `codes.txt`.

## Decyzje (właściciel 2026-12-09: wszystkie rekomendacje przyjęte; numeracja ciągnie dalej Q-ASYNC-1..5 z D-35)

1. **Q-ASYNC-6 `tryScope` (anuluj resztę po pierwszym błędzie): osobne słowo w języku czy tylko funkcja biblioteczna?** Rekomenduję: **słowo w języku**, bo wtedy niedeterminizm jest widoczny w kodzie, a kompilator pilnuje typów błędów.
2. **Q-ASYNC-7 Bloki wymiany bez kopiowania (zero-copy): dodać do IR nowy typ `Block` i dwie operacje już w 8.4, czy zacząć od kopiowania?** Rekomenduję: **zacząć od kopiowania** (działa wszędzie, nie zmienia IR; dla programisty to nadal „przeniesienie”), zero-copy dodać, gdy pomiar pokaże, że kopiowanie boli.
3. **Q-ASYNC-8 Czy wypuszczać async, zanim interpreter (wasmi) zacznie liczyć paliwo tą samą tabelą kosztów co kod natywny (D-48)?** Rekomenduję: **nie**; inaczej paliwo programów async mogłoby się różnić między przebiegami.
   **Poprawka właściciela 2026-12-11:** zgodność jednostek paliwa między interpreterem a kodem natywnym ma wynikać z długich pomiarów i kalibracji na każdym celu (D-48, D-54), a nie z licznika wkompilowanego w kod, który wykonuje interpreter. Ten licznik spowolnił interpreter w 0.0.75 mniej więcej dwukrotnie i jest usuwany z drogi interpretera. Async czeka więc na skalibrowane, zgodne jednostki.
4. **Q-ASYNC-9 Gdzie można wyłączyć dziennik wyborów?** Rekomenduję: **tylko w `oxi.toml`** (`[runtime] choice_log = false`), nigdy atrybutem w kodzie, żeby biblioteka nie mogła go po cichu wyłączyć.
5. **Q-ASYNC-10 Czy kompilator ma sam dopisywać `needs` dla końcówek kanałów (`host:tx`, `host:rx`)?** Rekomenduję: **tak**; programista pisze `Sender<T>` w sygnaturze i nie musi znać nazw interfejsów.
6. **Q-ASYNC-11 Nazwy czekających wywołań: `net.recv_async(...)` obok blokującego `net.recv(...)`, czy nowa wersja `host:net@2`, gdzie `recv` od razu czeka?** Rekomenduję: **przyrostek `_async` w obecnej wersji** (`recv_async`, `write_file_async`; nic się nie psuje w istniejących programach, np. w serwerze licznika).
7. **Q-ASYNC-12 Składnia `select`.** Rekomenduję: `select { case v = await e: ... }` (wygląda jak `switch`).

## Stan bramki 8.4a

* Trzy przykłady przetłumaczone na OxiIR i sprawdzone obecnym, niezmienionym weryfikatorem oraz kontrolą granicy z hostem: (1) dwa czekania na hosta z `?` — **OK**; (2) dwa zadania potomne, jedno anulowane po błędzie drugiego — **OK**; (3) producent i konsument w osobnych izolatach, kanał o pojemności 4, przeciwciśnienie i zakleszczenie — **OK**, z jednym jasno opisanym brakiem: IR nie ma typu „blok poza pamięcią instancji”, więc przeniesienie jest dziś realizowane jako kopia (patrz Q-ASYNC-7).
* Nie sprawdzono maszynowo bilansu liczników referencji (takie narzędzie jeszcze nie istnieje jako osobny przebieg); to punkt bramki implementacji.
* Przegląd właściciela: zrobiony 2026-12-09, wszystkie rekomendacje Q-ASYNC-6..12 przyjęte. Bramka 8.4a spełniona.

## Co teraz blokuje 8.4 Concurrency and ecosystem (współbieżność i ekosystem)

2. Liczenie paliwa tabelą kosztów D-48 także w interpreterze (8.2b AOT release path, część 2).
3. Potem kolejno: harmonogram zadań i `host:timer`, front-end (`async`/`await`), transformacja, wersje `...Async` wywołań `proc.run` i `net.*`, wreszcie izolaty, kanały, wykrywanie zakleszczeń i testy „równolegle = sekwencyjnie” na losowych harmonogramach. 8.4 Concurrency and ecosystem nie zależy od 8.3b Auto-vectoriser v0, od JSPI ani od żadnej propozycji Wasm.
