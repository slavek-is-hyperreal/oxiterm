# Plan OxiUI dla odwiedzających

<!-- Polska wersja pliku `docs/roadmap/public/oxiui.md`. Strona Plan na polskiej stronie jest budowana z tego pliku (nazwy, opisy, grupy, wstęp); status etapów pochodzi z roboczego planu. Znaczniki, które czyta parser, zostają PO ANGIELSKU: `## Groups`, `## Stages`, linie `Stages:` i nagłówek tabeli `Stage | Name | Plain description`. Nie są wyświetlane. Identyfikatory etapów (pierwsza kolumna i linie `Stages:`) muszą być identyczne jak w wersji angielskiej, a zestaw etapów i grup też; inaczej budowanie strony się nie uda. -->

OxiUI pozwala opisać ekran raz, w małym języku znaczników podobnym do HTML (THTML) i w języku stylów podobnym do CSS (TCSS), i pokazać tę samą stronę w wielu miejscach: w terminalu przez SSH, w przeglądarce, na ekranie Linuksa bez środowiska graficznego oraz, w planach, w natywnym oknie i na Androidzie. Serwer może narysować stronę i przesłać ją do cienkiego klienta albo ten sam kod może działać w samej przeglądarce.

## Co działa dziś

- Strony w terminalu przez SSH, z myszą, klawiaturą, obrazami i oknami, które można przeciągać.
- Te same strony w przeglądarce, jako komórki tekstu albo jako płynna grafika z tekstem proporcjonalnym. Tryb graficzny (klient canvas) rysuje ramkę wyglądającą jak okno pulpitu, z tytułem i przyciskami minimalizacji, maksymalizacji i zamknięcia; to nadal strona internetowa. Strony mogą też zawierać własne okna do przeciągania (OxiDESK).
- Tryb, w którym cały silnik działa w przeglądarce, bez serwera po załadowaniu strony.
- Efekty po najechaniu myszą oraz telefony: przewijanie jednym palcem, klawiatura ekranowa (długie wklejenia i dyktowanie docierają w całości), strony dopasowane do ekranu telefonu.
- Programowy renderer dla ekranu Linuksa bez środowiska graficznego oraz renderer na karcie graficznej, testowany bez otwierania okna.
- Sposób, w jaki serwer aplikacji reaguje na kliknięcia i przesyła zmiany na stronę.
- Dostępność dla stron internetowych dzięki ukrytej strukturze, którą czytają czytniki ekranu.
- Natywne okno na pulpicie (cienki klient, scalone 2026-12-01): łączy się z serwerem OxiUI, rysuje kartą graficzną, obsługuje mysz i klawiaturę oraz ekrany o dużej gęstości pikseli. Jest nowe i mało przetestowane w praktyce.
- Pola, które przewijają się same, oraz widoki jak czat, które zostają na dole, gdy napływa nowy tekst.
- Stare terminale: ta sama strona na terminalach od lat 70. do dziś (mniej kolorów, ramki z samego ASCII, ponumerowane menu na dalekopisie). Telnet i łącza szeregowe nie są gotowe.
- Prawdziwe animacje Rive w przeglądarce i w trybie lokalnym, odtwarzane oficjalnym odtwarzaczem Rive (zobacz galerię).
- Małe skrypty OxiScript wewnątrz stron (`<script lang="oxs">`), działające tak samo na serwerze i w przeglądarce, oraz demo czatu, w którym podajesz własny klucz Gemini (klucz zostaje w Twojej przeglądarce).
- Element `<canvas>`, na którym rysuje skrypt strony (`host:canvas`, jeden na stronę). Terminale i tryb komórkowy przeglądarki pokazują go półblokami; rysowanie co do piksela w przeglądarce czeka na protokół strumieniowy (planowane).

## Co dalej

- Natywne okno uruchamiające silnik stron samo (dziś potrzebuje serwera), w nim dowolne kształty i tekstury obrazów, natywna dostępność oraz aplikacja na Androida.
- Płynniejsze animacje liczone w przeglądarce, ze ścisłymi regułami dla stron wrażliwych.
- Więcej dla skryptów w stronach: rozmowa z serwerem aplikacji strony oraz strony mieszane, rysowane częściowo przez serwer, a częściowo w przeglądarce.
- Program uruchamiający strony na ekranie Linuksa bez środowiska graficznego, a później pełny mały pulpit na jego bazie.
- Zmierzone liczby dotyczące zużycia pamięci i szybkości oraz publiczny serwer demonstracyjny.
- Pomysły bez terminu: 3D, ekrany w sieci, dodatkowe ścieżki dostępności.

## Na ile można temu ufać

To młode projekty i przed wersją 1.0 nic tu nie jest gwarantowane. Pracę wykonują agenci AI pod nadzorem jednego właściciela. Po każdym ukończonym etapie osobny agent-przeciwnik ("BAD ACTOR") próbuje go zepsuć, a to, co znajdzie, jest naprawiane, zanim etap zostanie przyjęty. Etapy oznaczone jako "pomysł" to na razie tylko myśli.

## Groups

### Fundamenty, które już działają
Jak strony są rysowane, układane i wysyłane do klientów.
Stages: 0, 1, 2, 3a, 3b, 3c, 4, 5.0, 5.1, 6

### Terminal i aplikacje
Terminale przez SSH, okna i serwery aplikacji.
Stages: Terminal baseline, OxiDESK window features, App Server, U.Archaic, U.Term, U.Idle, U.Quirks, U.Apps, U.Secure

### Przeglądarka i tryb lokalny
Uruchamianie silnika stron w przeglądarce i ulepszanie malowania w przeglądarce.
Stages: 7.1, 7.6, Showcase, Sites deploy, U.WebGPU, U.Hover, U.Media, U.Stream, U.Mode, U.Polyglot, U.Text, U.Mix, U.Rive, U.S1, U.Scroll, U.Table, U.Chart, U.PatchOps, U.Panel, U.ChatDemo

### Karta graficzna i natywne okno
Rysowanie kartą graficzną i otwieranie natywnego okna na pulpicie.
Stages: 5.2, 5.3, 5.4, 5.5, 5.6, 5.7, U.KernelDraw, U.Cpu, U.Damage

### Ekrany, urządzenia i Linux bez środowiska graficznego
Praca na surowym ekranie Linuksa, na Androidzie i na małych ekranach w sieci.
Stages: 7.2, 7.2b, 7.3, 7.4, 7.5, U.OxiDE, U.IPC, U.Screens

### Dostępność
Dostosowanie stron do czytników ekranu i innych technologii wspomagających.
Stages: U.A11y

### 3D na stronach (bez terminu)
Pomysły na pokazywanie modeli 3D na stronach.
Stages: 9.1, 9.2, 9.3, 9.4

### Infrastruktura projektu i strona internetowa
Testy, wydania, pomiary, dokumentacja oraz publiczna strona i serwer.
Stages: U.CI, U.Sites, U.Blog, U.Host, U.Bench, U.Ver, U.Docs, U.Hygiene

## Stages

| Stage | Name | Plain description |
|---|---|---|
| 0 | Wzorcowe obrazy testowe | Zestaw obrazów odniesienia wyrenderowanych stron, dzięki któremu każda zmiana wyglądu strony zostaje zauważona. |
| 1 | Lista rysowania | Strony są najpierw zamieniane na listę instrukcji rysowania i dopiero potem malowane przez terminal lub inną warstwę wyświetlającą. |
| 2 | Ułamkowe jednostki układu | Układ używa ułamków komórki i prawdziwych jednostek długości, style mogą się różnić w zależności od sposobu wyświetlania; pojawiają się zaokrąglone rogi. |
| 3a | Rysowanie wektorowe w przeglądarce | Serwer wysyła listę rysowania do przeglądarki, która płynnie maluje kształty. |
| 3b | Ścieżki i ułamkowy układ przez sieć | Dowolne kształty i ułamkowe położenia są wysyłane do przeglądarki. |
| 3c | Struktura dla czytników ekranu | Ukryta struktura stron internetowych, dzięki której czytniki ekranu opisują stronę. |
| 4 | Wydzielony rdzeń silnika | Część, która analizuje, układa i uruchamia stronę, stała się osobną biblioteką, budowaną także dla przeglądarki i Androida. |
| 5.0 | Pomiary szybkości | Narzędzia do mierzenia, ile trwa klatka, oraz tabela wyników wyjściowych. |
| 5.1 | Pierwsze przyspieszenia | Szybszy pomiar tekstu, układ, który powtarza tylko to, co się zmieniło, i tańsze aktualizacje ekranu. |
| 5.2 | Renderer na karcie graficznej | Renderer rysujący strony kartą graficzną, testowany na obrazach odniesienia bez otwierania okna. |
| 6 | Tekst proporcjonalny | Prawdziwe czcionki z właściwym kształtowaniem tekstu, w przeglądarce i w trybie lokalnym, z takim samym wynikiem w obu. |
| 7.1 | Tryb lokalny w przeglądarce | Cały silnik stron działa w przeglądarce, więc strona działa dalej bez serwera. |
| 7.2 | Programowy renderer dla ekranów Linuksa | Renderer malujący strony do zwykłego bufora pikseli, gotowy dla ekranu Linuksa bez środowiska graficznego. |
| 7.6 | Multimedia w każdym trybie | Obrazy, animacje i diagramy zachowują się tak samo w terminalu, przeglądarce i trybie lokalnym, z jednym bezpiecznym sposobem znajdowania plików. |
| Showcase | Wersje stron w OxiUI | Własne strony projektu istnieją też jako strony OxiUI z kartami, akordeonami, przeciąganiem i animacją. |
| Sites deploy | Strona OxiUI w sieci | Strona OxiUI jest opublikowana jako pliki statyczne w usłudze hostingowej. |
| Terminal baseline | Obsługa terminala | Serwer SSH, wykrywanie możliwości terminala, wejście z klawiatury i myszy, płynne aktualizacje, obsługa obrazów i kontrola przepływu. |
| OxiDESK window features | Okna w stylu pulpitu na stronie | Nakładające się okna wewnątrz strony, przeciąganie, dokowanie, pasek zadań, animacje i kontroler układu. |
| App Server | Serwery aplikacji | Aplikacje mogą odbierać kliknięcia, przesyłać zmiany na stronę i logować użytkowników; korzystają z tego demo sterowania muzyką i aplikacja czytnika. |
| 5.3 | Natywne okno na pulpicie | Osobny program na pulpit z własnym oknem systemu operacyjnego i rysowaniem kartą graficzną, bez przeglądarki. To nie to samo co klient w przeglądarce wyglądający jak okno. |
| 5.4 | Natywne wejście i ostre ekrany | Wskaźnik, klawiatura i zmiana rozmiaru w natywnym oknie, z poprawnym skalowaniem na ekranach o dużej gęstości. |
| 5.5 | Natywny tryb lokalny | Natywne okno może samo uruchamiać silnik stron, bez serwera. |
| 5.6 | Dowolne kształty i tekstury obrazów | Kształty, obrazy i klatki wideo są rysowane także przez renderer na karcie graficznej. |
| 5.7 | Dostępność i Raspberry Pi | Natywna obsługa dostępności i próbne uruchomienie na Raspberry Pi 4 lub 5. |
| U.Hover | Najechanie i szczegóły wskaźnika | Elementy mogą reagować, gdy wskaźnik myszy na nich spoczywa, w przeglądarce i w terminalach, z dokładniejszym przeciąganiem i ustawianiem kursora tekstu kliknięciem. |
| U.WebGPU | Szybsze malowanie w przeglądarce | Szybsze malowanie tekstu w przeglądarce i, tam gdzie to możliwe, rysowanie także kartą graficzną, po wcześniejszym zmierzeniu. |
| U.KernelDraw | Malowanie wynikiem programu | Strona może pokazywać obrazy obliczone przez program w OxiScripcie na karcie graficznej, z rozwiązaniem zastępczym dla terminali. |
| 7.2b | Program uruchamiający dla ekranów Linuksa | Polecenie, które pokazuje stronę bezpośrednio na ekranie Linuksa bez środowiska graficznego, odczytując klawiaturę, mysz i dotyk. |
| 7.3 | Aplikacja na Androida | Aplikacja na Androida pokazująca strony OxiUI, najpierw z serwera, a później z dołączonym silnikiem. |
| 7.4 | Dotyk i wejście z telefonu | Strony można obsługiwać palcem na telefonie: stuknięcia i przeciąganie, klawiatura ekranowa oraz zmiana rozmiaru po jej pojawieniu się. |
| 7.5 | Dokończenie prac mobilnych i urządzeń | Testy zgodności między serwerem a trybem lokalnym, dokumentacja i zapisane rozmiary paczek. |
| U.OxiDE | Powłoka pulpitu OxiDE | Mały pulpit na surowym ekranie Linuksa: przełączanie okien, program uruchamiający, powiadomienia i stan systemu. |
| U.IPC | Połączenia z urządzeniami | Rozmowa z programem działającym w tle na tym samym komputerze (demonem) przez gniazdo, wyjście na linię szeregową i czujniki wywołujące akcje na stronie. |
| U.Idle | Uśpienie w bezczynności | Silnik przestaje się budzić, gdy nic się nie dzieje, co oszczędza baterię w przeglądarce i na urządzeniach. |
| U.S1 | Skrypty na stronach (część OxiUI) | Część prac po stronie OxiUI nad uruchamianiem OxiScriptu wewnątrz stron, tak aby działał tak samo na serwerze i w przeglądarce. |
| U.Rive | Prawdziwe animacje Rive | Odtwarzanie prawdziwych plików animacji Rive w przeglądarce i trybie lokalnym za pomocą oficjalnego odtwarzacza. |
| U.Mix | Strony mieszane: serwer i przeglądarka | Każda strona może być rysowana przez serwer lub w przeglądarce, a nawigacja płynnie przełącza się między nimi. |
| U.Scroll | Przewijane pola | Pole może przewijać się samo, a widok jak czat może zostać na dole, gdy napływa nowy tekst, chyba że czytelnik przewinął w górę. |
| U.Table | Tabele | Gotowe (gałąź rozwojowa): prawdziwy element tabeli, w którym kolumny się wyrównują, komórki można kolorować pojedynczo (np. zaliczone/niezaliczone), a aplikacja aktualizuje wiersze na żywo; czytnik ekranu widzi tabelę. |
| U.Chart | Wykresy | Gotowe (gałąź rozwojowa): proste wykresy słupkowe, liniowe i sparkline rysowane przez samo OxiUI z danych aplikacji, w terminalu znakami, w GUI kształtami, z liczbami jako tekstem zastępczym. |
| U.PatchOps | Szybsze listy na żywo | Planowane: aplikacja może dopisać linie do listy (log na żywo, rosnąca tabela, seria wykresu) albo zostawić tylko ostatnie, bez wysyłania całej listy od nowa. |
| U.Panel | Dopracowanie paneli | Planowane: strona na całe okno bez ramki konsoli, fokus na właściwym elemencie po wczytaniu strony, lepsze pola tekstowe w GUI, Page Up/Down przez SSH, układ dopasowany do telefonu, zawijanie w komórkach tabeli i rzędach przycisków. |
| U.ChatDemo | Demo czatu z AI | Czat z Gemini z użyciem własnego klucza API: klucz zostaje w Twojej przeglądarce, a przeglądarka łączy się bezpośrednio z Google. |
| U.Quirks | Rozstrzygnięcie dziwnych zachowań | Po kolei podjąć decyzje o drobnych zachowaniach, które testy obecnie utrwalają, zamiast zmieniać je po cichu. |
| U.Cpu | Pozostałe oszczędności procesora | Jeszcze kilka przyspieszeń po stronie procesora, każde dopiero po zmierzeniu. |
| U.Damage | Przerysowanie tylko tego, co się zmieniło | Ustalanie, które prostokąty ekranu się zmieniły, aby wolne wyświetlacze i bufory obrazu przerysowywały mniej. |
| U.Archaic | Stare terminale | Ta sama strona na terminalach od lat 70. do dziś: mniej kolorów, ramki z samego ASCII, a na prostym dalekopisie numerowane menu, w którym odpowiada się numerem. |
| U.Term | Przypadki brzegowe terminala | Spisane decyzje dla pozostałych szczegółów terminala, takich jak szerokości znaków i obsługa obrazów. |
| U.A11y | Dostępność poza przeglądarką | Ustalenie, jak użytkownicy czytników ekranu na SSH i w natywnych oknach dostaną ustrukturyzowany widok zamiast samego zwykłego tekstu. |
| U.Media | Dalsze bezpieczeństwo multimediów | Bezpieczniejsza obsługa animacji i diagramów, z limitami rozmiaru i piaskownicą dla plików z niepewnego źródła. |
| U.Stream | Jeden strumień dla wideo, kamer i 3D | Serwer zamienia wideo, kamery i rysowane na serwerze sceny 3D w klatki, które pokaże każdy ekran, od przeglądarki po tani panel ścienny. Pliki wideo docierają tak już do przeglądarki; kamery, sceny 3D i inne ekrany są następne. |
| U.Mode | Tryb graficzny domyślnie w przeglądarce | Planowane: przeglądarka otwiera strony domyślnie w trybie graficznym, a serwer decyduje, jakie tryby udostępnia. |
| U.Polyglot | OxiUI dla każdego języka | Planowane: aplikacje w dowolnym języku rozmawiają z OxiUI przez opisany protokół, z małymi bibliotekami najpierw dla Pythona i TypeScriptu, a skrypty na stronach można pisać w każdym języku kompilowanym do WebAssembly, w tej samej piaskownicy. OxiScript zostaje językiem domyślnym, ale rdzeń OxiUI przestaje od niego zależeć. Robione razem z rozdzieleniem repozytoriów. |
| U.Text | Lepszy tekst | Prawdziwe czcionki pogrubione i pochylone, tekst proporcjonalny w polach i kursorach oraz dokładniejsze przewijanie. |
| U.Apps | Więcej obsługi aplikacji | Pamiętanie sesji demo muzycznego, ulepszenie aplikacji czytnika i most do automatyki domowej. |
| U.Secure | Bezpieczniejsze ekrany logowania | Pomysł: ekrany logowania i płatności rysowane przez serwer, aby żadne sekrety nie trafiały do przeglądarki. |
| U.Screens | Ekrany w sieci | Pomysł: tanie małe ekrany pokazujące strony z serwera przez sieć, gdy będzie dostępny sprzęt. |
| 9.1 | 3D przez rzutowanie na serwerze | Pomysł: serwer spłaszcza model 3D do kształtów, więc nawet terminal może go pokazać z grubsza. |
| 9.2 | 3D z siatkami i kamerą | Pomysł: wysłanie siatki raz, a kamery w każdej klatce, do zdolnych klientów albo renderowanie na serwerze. |
| 9.3 | 3D na karcie graficznej | Pomysł: rysowanie 3D w trybie lokalnym przeglądarki i w natywnym oknie. |
| 9.4 | 3D z OxiScriptu | Pomysł: sterowanie scenami 3D i programami do rysowania na karcie graficznej (shaderami) z programów w OxiScripcie. |
| U.CI | Zautomatyzowane kontrole | Ostrzejsze testy automatyczne i zasady wydań, tak aby tag jednego projektu nigdy nie opublikował drugiego. |
| U.Sites | Strony i publikowanie | Dokończenie konfiguracji publikowania wszystkich trzech stron projektu oraz sprawdzenie ich nagłówków i szybkości. |
| U.Blog | Blog OxiUI i widok OxiUI blogów | Osobny blog deweloperski OxiUI, z wpisami przy większych zmianach, oraz przełącznik przy każdym wpisie obu blogów, który pokazuje ten sam wpis narysowany w THTML i TCSS. |
| U.Host | Publiczny serwer demonstracyjny | Publiczny serwer, z którym można połączyć się przez SSH i przeglądarkę, gdy już działa. |
| U.Bench | Pomiary OxiUI | Zastąpienie każdego niezmierzonego twierdzenia o pamięci, uruchamianiu i szybkości zmierzonymi liczbami. |
| U.Ver | Wersje i wydania | Ustalenie, jak wersjonowany jest OxiUI, oraz utworzenie właściwych tagów wydań i listy zmian. |
| U.Docs | Porządki w dokumentacji | Naprawa niespójności między dokumentami i zarchiwizowanie przestarzałych. |
| U.Hygiene | Porządki w repozytorium | Usunięcie starych kopii roboczych i gałęzi, które zostały w pełni włączone do kodu. |
