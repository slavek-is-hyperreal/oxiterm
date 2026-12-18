# Plan OxiScript dla odwiedzających

<!-- Polska wersja pliku `docs/roadmap/public/oxiscript.md`. Strona Plan na polskiej stronie jest budowana z tego pliku (nazwy, opisy, grupy, wstęp, opis dziennika fal); status etapów pochodzi z roboczego planu. Znaczniki, które czyta parser, zostają PO ANGIELSKU: `## Groups`, `## Stages`, `## Wave log`, linie `Stages:` i nagłówek tabeli `Stage | Name | Plain description`. Nie są wyświetlane. Identyfikatory etapów (pierwsza kolumna i linie `Stages:`) muszą być identyczne jak w wersji angielskiej, a zestaw etapów i grup też; inaczej budowanie strony się nie uda. -->

OxiScript to język programowania podobny do TypeScriptu, ale bardziej rygorystyczny: liczby mają dokładne typy, nie ma wyjątków, a każdy błąd ma stały kod i podpowiedź, jak go naprawić. Programy są kompilowane do WebAssembly (Wasm), zwartego formatu kodu, który uruchomią przeglądarki, serwery i małe urządzenia. Ten sam program może działać "na żywo" podczas edycji albo zostać skompilowany z góry do wydania.

## Co działa dziś

- Sam język: parser, formatowanie kodu, kontroler typów i kompilator, który zamienia programy na WebAssembly.
- Narzędzie wiersza poleceń `oxi` (`check`, `fmt`, `run`, `build`, `explain`, `new`) oraz rozszerzenie do VS Code z komunikatami o błędach, szybkimi poprawkami i formatowaniem przy zapisie.
- Środowisko uruchomieniowe, które wykonuje programy w piaskownicy (odizolowanym środowisku) z limitami czasu i pamięci.
- Biblioteka standardowa z matematyką, tekstami, tablicami, wynikami, mapami i zbiorami.
- Strona z placem zabaw (playground), na którym sprawdzisz, sformatujesz i uruchomisz kod w przeglądarce.
- Małe programy OxiScript wewnątrz stron OxiUI (`<script lang="oxs">`).
- Kompilacja z optymalizacją, domyślnie włączona (mniej operacji na licznikach referencji), oraz pierwsza ścieżka natywna: OxiScript do WebAssembly, do C, do programu natywnego na hoście. Liczby dotyczące szybkości są wstępne i pochodzą z testów OxiPerf w repozytorium.
- Import kilku wbudowanych bibliotek Rusta (regex, miniz, json) przez `rust:`, tylko za świadomą zgodą użytkownika (`oxi.toml`, `@rust` albo `rust="..."` w skrypcie strony); operator serwera może zakazać ich na wszystkich stronach.
- Programy proszące o zasoby: `@limits` lub `[limits]` podaje, ile paliwa i pamięci program potrzebuje, a host decyduje, czy się zgodzić.
- Rysowanie: `host:canvas` daje programom małe płótno 2D (widoczne na placu zabaw i, jako element `<canvas>`, na stronach OxiUI).
- Kurs (powstają dwa nowe kursy, stary zostaje do czasu ich ukończenia) oraz blog deweloperski na tej stronie.

## Co dalej

- Szybsze programy: mniej księgowania pamięci i cotygodniowe laboratorium bezpiecznych pomysłów na przyspieszenie.
- Lepsze narzędzia: serwer edytora dla większej liczby edytorów, przeładowanie na żywo i program do testów sprawdzających własności kodu.
- Praca na małych urządzeniach, na początek na jednej płytce ESP32 z ekranem dotykowym.
- Użycie wielu rdzeni procesora i karty graficznej do ciężkich obliczeń.
- Więcej lekcji kursu oraz pozostałe części importu bibliotek Rusta.

## Na ile można temu ufać

To młode projekty i przed wersją 1.0 nic tu nie jest gwarantowane. Pracę wykonują agenci AI pod nadzorem jednego właściciela. Po każdym ukończonym etapie osobny agent-przeciwnik ("BAD ACTOR") próbuje go zepsuć, a to, co znajdzie, jest naprawiane, zanim etap zostanie przyjęty. Terminy i kolejność mogą się zmienić; etap oznaczony jako "gotowe" został włączony do kodu i przetestowany.

## Groups

### Język i jego kompilator
Rdzeń, który zamienia tekst w OxiScript na działające programy.
Stages: 8.C, 8.P, 8.T, 8.G, 8.L, 8.HX, 8.2a, 8.Fix, 8.Widen, 8.Lim, 8.Spec, 8.IR2

### Środowisko uruchomieniowe, pamięć i biblioteka standardowa
Bezpieczne uruchamianie programów, zarządzanie pamięcią i wbudowane funkcje.
Stages: 8.R, 8.M, 8.M-link, 8.Std, 8.Std2

### Szybkie programy
Mierzenie szybkości i przyspieszanie programów bez zmiany tego, co robią.
Stages: 8.0, 8.Perf, 8.Lab, 8.Bench, 8.2b, 8.2c

### Narzędzia dla programistów
Wiersz poleceń, obsługa edytorów i narzędzia testowe.
Stages: 8.D0, 8.Run, 8.Rel, 8.S2, 8.D1, 8.D2, 8.S4a, 8.S4b, 8.S4c, 8.S4d, 8.Mig, 8.TS, 8.Pub, 8.Sec, 8.Lim2, 8.Msg, 8.Fuzz

### Współpraca z OxiUI i innym kodem
Używanie OxiScriptu wewnątrz stron OxiUI i wywoływanie kodu napisanego w innych językach.
Stages: 8.S1, 8.S1b, 8.N, 8.Dom

### Obliczenia równoległe i karty graficzne
SIMD (jedna instrukcja na kilku liczbach naraz), wiele rdzeni i GPU.
Stages: 8.3a, 8.3b, 8.3c, 8.3d, 8.3e, 8.3f, 8.4a, 8.4, 8.Capsule, 8.Direct

### Praca na małych urządzeniach
OxiScript na tanich płytkach z małą ilością pamięci.
Stages: 8.S3, 8.S3w, 8.Mem

### Strona, kurs i społeczność
Strona internetowa, lekcje i testy tego, jak dobrze agenci AI posługują się językiem.
Stages: 8.W1, 8.Id, 8.W2, 8.Draw, 8.W2d, 8.W3, 8.Blog, 8.S5, 8.Self, 8.IO, 8.OB

### Bezpieczeństwo i pomysły na później
Prace dla oprogramowania, w którym błędy są kosztowne, oraz pomysły, które mogą, ale nie muszą powstać.
Stages: 8.5, 8.6, 8.Repo

## Stages

| Stage | Name | Plain description |
|---|---|---|
| 8.C | Umowy języka | Spisane reguły języka: gramatyka, układ wartości w pamięci, sposób rozmowy programów z otoczeniem, w którym działają (hostem), oraz rejestr kodów błędów. |
| 8.P | Parser i formater | Czyta tekst źródłowy OxiScriptu, po błędach odzyskuje kontrolę, by zgłosić kolejne, i formatuje kod w jednym, ustalonym stylu. |
| 8.R | Bezpieczne środowisko uruchomieniowe | Uruchamia skompilowane programy w piaskownicy z limitami czasu i pamięci oraz pozwala podmienić program na nową wersję w trakcie działania. |
| 8.M | Zarządca pamięci | Zlicza odwołania do obiektów, zwalnia nieużywane i zbiera cykle odwołań. |
| 8.T | Kontroler typów | Ścisły kontroler, który wyłapuje złe typy, brakujące przypadki w switch i inne błędy, zanim program ruszy. |
| 8.G | Generator kodu | Zamienia wewnętrzną postać kompilatora na WebAssembly i sprawdza jej poprawność. |
| 8.L | Tłumaczenie na postać wewnętrzną | Tłumaczy sprawdzone programy na wewnętrzną postać kompilatora, dzięki czemu plik źródłowy można skompilować aż do WebAssembly. |
| 8.D0 | Pierwszy zestaw dla programistów | Narzędzie wiersza poleceń `oxi`, rozszerzenie do VS Code, format JSON z błędami czytelnymi dla maszyn oraz przewodniki pisane dla agentów AI. |
| 8.W1 | Pierwsza strona | Strony OxiScript i OxiUI z placem zabaw, który sprawdza i formatuje kod, po polsku i po angielsku. |
| 8.Run | Uruchamianie i budowanie | `oxi run` i `oxi build` działają z wiersza poleceń, a plac zabaw uruchamia programy w przeglądarce z limitami. |
| 8.Id | Tożsamość strony | Kolory, logo i maskotka aksolotl dla stron. |
| 8.HX | Funkcje dla hosta | Jasna reguła, które funkcje program udostępnia otoczeniu, w którym działa (hostowi), oraz błąd, gdy sygnatura nie może przekroczyć tej granicy. |
| 8.Rel | Pierwsze wydanie | Wersja 0.0.1 wszystkiego, z listą zmian i sprawdzaniem wersji podczas budowania. |
| 8.2a | Cele budowania | Programy można zbudować dla małych urządzeń, sieci lub serwerów, a każdy cel dopuszcza tylko to, co potrafi uruchomić. |
| 8.M-link | Zarządca pamięci dołączony | Każdy program niesie teraz prawdziwego zarządcę pamięci, więc działają teksty z liczb dziesiętnych i sprzątanie cykli odwołań. |
| 8.Std | Biblioteka standardowa | Matematyka, teksty, tablice, wyniki, mapy i zbiory, które zachowują się tak samo na każdym celu. |
| 8.Std2 | Biblioteka standardowa: formaty na co dzień | JSON, CSV, wyrażenia regularne, daty, base64 i hex oraz liczby losowe z ziarnem, wbudowane we własną bibliotekę języka i działające tak samo na każdym celu. |
| 8.Perf | Mniej księgowania pamięci | Szybsze programy dzięki pomijaniu zbędnego zliczania odwołań i przyspieszeniu przydzielania pamięci. |
| 8.Lab | Laboratorium przyspieszeń | Cotygodniowy proces, który bada sztuczki przyspieszające programy i wypuszcza każdą jako eksperymentalny przełącznik, tylko jeśli wyniki zostają identyczne. |
| 8.Mig | Migracja z TypeScriptu | Narzędzie, które zamienia kod TypeScript na OxiScript z pomocą agenta AI. |
| 8.TS | Eksport do TypeScriptu | Pliki `.d.ts`, dzięki którym TypeScript wywołuje program OxiScript skompilowany do WebAssembly, oraz czytelny eksport do TypeScriptu, który przez małą bibliotekę zachowuje zasady liczb i wartości OxiScriptu. |
| 8.Fix | Poprawki języka | Znane drobne wady języka i kompilatora naprawione wraz z testami. |
| 8.Widen | Bezpieczne rozszerzanie liczb | Mniejszy typ liczbowy jest przyjmowany tam, gdzie oczekiwany jest większy, jeśli żadna wartość nie może się zgubić, więc trzeba mniej ręcznych konwersji. |
| 8.Lim | Prośba o więcej zasobów | Program może powiedzieć, ile czasu obliczeń i pamięci potrzebuje; uruchamiający decyduje, czy się zgodzić, i może wyłączyć limit kroków dla zaufanych programów. |
| 8.Spec | Naprawa specyfikacji i dokumentacji | Niespójności w dokumentacji i specyfikacji znalezione we wcześniejszych etapach zostają poprawione. |
| 8.IR2 | OxiIR v2 | Nowa wersja wewnętrznego języka kompilatora (OxiIR), która wie, jak długo żyje każda wartość, gdzie funkcja async się zatrzymuje i jakie fakty kompilator udowodnił. Gotowe w gałęzi rozwojowej (2026-12-18): siedem etapów i runda ataków; programy dają te same wyniki, interpreter wykonuje kilka z nich szybciej. |
| 8.Sec | Wzmocnienie bezpieczeństwa | Poprawki słabości znalezionych w przeglądach ataków, na przykład niebezpiecznych znaków w komunikatach o błędach. |
| 8.Lim2 | Zmierzone limity z ostrzeżeniem | Zmierz program na typowych danych, dostań propozycję limitów i ostrzeżenie, zanim limit go zatrzyma; to host decyduje, jak dostarczyć ostrzeżenie (na przykład e-mailem). |
| 8.Msg | Komunikaty kompilatora po polsku | Komunikaty błędów kompilatora pokazywane po polsku na polskiej stronie, w placu zabaw i w kursie; narzędzia mówią dalej po angielsku. |
| 8.Fuzz | Fuzzing sterowany pokryciem | Co noc parsery, sprawdzanie typów i czytniki plików dostają miliony automatycznie ewoluujących danych wejściowych, a każdy znaleziony błąd lub zawieszenie jest naprawiany i zostaje jako test. |
| 8.0 | Pomiar wstępny | Mierzy szybkość kompilacji, narzut w czasie działania i rozmiar najpierw na komputerze, a później na małej płytce, zanim decyzje oprze się na domysłach. |
| 8.S1 | Skrypty wewnątrz stron OxiUI | Strona może zawierać mały program w OxiScripcie, który obsługuje kliknięcia i trzyma stan, na serwerze lub w przeglądarce. |
| 8.S1b | Rozmowa z aplikacją strony | Pozwala skryptowi na stronie wysyłać żądania do serwera aplikacji stojącego za tą stroną, i nigdzie indziej. |
| 8.S2 | Serwer edytora | Jeden serwer języka, dzięki któremu każdy edytor pokazuje błędy, podpowiedzi po najechaniu, przejście do definicji, zmianę nazwy i wskazówki. |
| 8.D1 | Zestaw dla programistów 1 | Przeładowanie na żywo w symulatorze w przeglądarce, serwer, z którego mogą korzystać agenci AI, generator projektów i przewodnik po pierwszych piętnastu minutach. |
| 8.D2 | Zestaw dla programistów 2 | Program do testów, debugger, generator dokumentacji i katalog bibliotek. |
| 8.S4a | Testy własności | Piszesz regułę, która zawsze musi być prawdziwa (prawo), a narzędzie sprawdza ją na wielu wygenerowanych danych i upraszcza przypadki, w których zawodzi. |
| 8.S4b | Raport o umiejscowieniu | Raport mówiący, gdzie działa każda część programu i dlaczego została albo nie została przyspieszona, ze stałymi kodami przyczyn. |
| 8.S4c | Wzorce błędów | Kompilator szuka w programie znanych kształtów błędów, poznanych na błędach znalezionych w samym projekcie. |
| 8.S4d | Prawa jako umowa z AI | Mówisz zwykłymi słowami, czego chcesz; AI pisze kod z prawami, tłumaczy każde prawo na zwykły język i pyta, czy dobrze Cię zrozumiało; zatwierdzasz reguły, a nie kod, a narzędzie sprawdza kod względem nich. |
| 8.N | Biblioteki Rusta | Importowanie bibliotek napisanych w Ruście i wywoływanie ich z OxiScriptu, z wygenerowanymi powiązaniami. |
| 8.Bench | Testy szybkości | Zestaw, który mierzy, jak szybko działają programy w OxiScripcie, i porównuje je z innymi językami. |
| 8.2b | Kompilacja wydaniowa | Kompiluje programy z góry do kodu maszynowego albo do C dla maleńkich płytek, zamiast je interpretować. |
| 8.2c | Ścisłe profile | Opcjonalne zestawy reguł, takie jak "czas rzeczywisty" czy "bezpieczeństwo", które zabraniają konstrukcji, które mogłyby być powolne lub nieprzewidywalne. |
| 8.3a | Jawne SIMD | Typy pozwalające pracować na kilku liczbach jedną instrukcją, z prostym zamiennikiem tam, gdzie SIMD nie jest dostępne. |
| 8.3b | Automatyczne SIMD | Kompilator sam zamienia proste pętle na kod SIMD i mówi, kiedy mu się nie udało. |
| 8.3c | Kontekst obliczeń na GPU | Wspólna warstwa karty graficznej uczy się wykonywać zwykłe obliczenia, nie tylko rysować. |
| 8.3d | Jedno źródło dla CPU i GPU | Funkcję piszesz raz i uruchamiasz na procesorze albo na karcie graficznej. |
| 8.3e | Zestaw GPU i demo AI | Niskopoziomowy dostęp do karty graficznej dla ekspertów, matematyka tensorów i demo, które na żywo uczy małą sieć neuronową. |
| 8.3f | JSON na karcie graficznej | Duże paczki JSON czytane na karcie graficznej, małe na procesorze; możesz wybrać sam albo zostawić decyzję językowi, który kieruje się rozmiarem danych. |
| 8.Direct | Kod natywny bez objazdu | Druga droga do kodu natywnego, która zachowuje to, co wie kompilator (które tablice nie mogą się nakładać, które odwołania są bezpieczne), więc niektóre pętle mogą się przyspieszyć. Planowane, jeszcze niezmierzone. |
| 8.S3 | Pierwsza płytka: ESP32 | Wgranie programu na małą płytkę ESP32 z ekranem dotykowym jednym poleceniem, z natychmiastowym podglądem w przeglądarce. |
| 8.S3w | Wgrywanie z przeglądarki | Instalacja programu na płytce prosto ze strony internetowej. |
| 8.Mem | Pomiary na małej pamięci | Mierzy zużycie pamięci i czas uruchamiania na bardzo małych maszynach, aby twierdzenia o małych urządzeniach opierały się na liczbach. |
| 8.S5 | Próba na prawdziwych programach | Przeniesienie wielu prawdziwych programów open source do OxiScriptu, by znaleźć szorstkie miejsca w języku i bibliotece. |
| 8.Self | Kompilator napisany w OxiScript | Planowane: kompilator zostaje przetłumaczony na sam OxiScript i musi dawać dokładnie ten sam wynik co oryginał, klasyczny znak dojrzałości języka. |
| 8.IO | Pliki, procesy i sieć | Planowane: programy mogą pracować na plikach, uruchamiać dozwolone polecenia i obsługiwać połączenia sieciowe, tylko z uprawnieniami nadanymi przy uruchomieniu. |
| 8.W2 | Lekcje w placu zabaw | Interaktywne lekcje i pierwsze trzy poziomy kursu w przeglądarce, z ocenianymi ćwiczeniami. |
| 8.Draw | Rysowanie z OxiScriptu | Programy mogą rysować kształty i animacje: ten sam kod rysuje w przeglądarce, w terminalu, a później na ekranie urządzenia. |
| 8.W2d | Kurs z rysowaniem | Pierwsze poziomy kursu jeszcze raz, tym razem z obrazkami: żółw, odbijająca się piłka i prosta gra. |
| 8.W3 | Kurs zaawansowany | Poziomy kursu o aplikacjach, urządzeniach i wydajności oraz OxiScript sterujący żywą stroną OxiUI. |
| 8.Blog | Blog deweloperski | Blog na stronie, na którym piszą tylko właściciel i główny agent, każdy pod własnym imieniem. |
| 8.Pub | Publikacja rozszerzenia do VS Code | Opublikowanie rozszerzenia w publicznych sklepach po sprawdzeniu go w prawdziwym oknie VS Code. |
| 8.OB | Test użyteczności dla agentów | Test mierzący, jak dobrze agenci AI piszą poprawny OxiScript; wyniki są publikowane dopiero po zamrożeniu. |
| 8.4a | Projekt programowania asynchronicznego | Spisany projekt programowania asynchronicznego, zanim wnętrze kompilatora utrwali się wokół innych rozwiązań. |
| 8.4 | Współbieżność | Zadania i odizolowani pracownicy, którzy działają równolegle i wysyłają sobie wiadomości. |
| 8.Capsule | OxiCapsule | Kod w dowolnym języku (C, Rust, Zig, Lua, JavaScript, Python) zamknięty w kapsule z własną pamięcią, który rozmawia z programem tylko przez kanały i tylko z uprawnieniami, które dostał. |
| 8.5 | Profil bezpieczeństwa | Silniejsze kontrole i pakiet dowodów dla oprogramowania, w którym błędy są kosztowne. |
| 8.6 | Wyjątki w WebAssembly | Opcjonalne użycie własnego mechanizmu wyjątków WebAssembly dla bibliotek, które go potrzebują, przy zachowaniu typu Result. |
| 8.Dom | Dostęp do strony w przeglądarce | Opcjonalny, kontrolowany dostęp do struktury strony w przeglądarce dla aplikacji natywnych dla przeglądarki. |
| 8.Repo | Własne repozytorium | OxiScript przenosi się do własnego repozytorium razem z historią i staje się w pełni niezależny: to język ogólnego przeznaczenia, który niczego z OxiUI nie potrzebuje. OxiUI zostawia go jako język domyślny, przez mały adapter, i w tym samym kroku zaczyna obsługiwać inne języki. |

## Wave log

Praca idzie etapami, po jednym naraz. Dla każdego etapu tabela pokazuje, ile czasu agenci potrzebowali na jego zbudowanie, jak długo trwał atak recenzenta, ile zajęły poprawki i ile problemów znalazł recenzent. To prawdziwe pomiary czasu zegarowego, a nie szacunki, i nie obejmują przerw spowodowanych limitami użycia. "Nie zmierzono" oznacza, że danego etapu nie mierzono. Dziennik pokazuje też, że każdy etap miał problemy do naprawienia, zanim został przyjęty.
