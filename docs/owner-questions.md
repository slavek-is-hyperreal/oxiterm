# Otwarte pytania do twórcy, z wyjaśnieniem i sugestią

Po polsku, dla twórcy (zob. [creator_persona.md](../creator_persona.md)). Odpowiedzi trafiają do roadmap jako decyzje i znikają stąd. Odpowiedzi z 2026-11-26 i 2026-11-27 są w [roadmap/oxiscript.md](roadmap/oxiscript.md) (D-30..D-32, D-35) i w [roadmap/oxiui.md](roadmap/oxiui.md) („Owner answers of 2026-11-26”).

Stan: 2026-11-26 wieczór. Otwarte zostały:

## G. OxiBench (test agentów AI) — odłożone przez twórcę na później (2026-11-27)

- **Q-OB-1** Zatwierdzić metodologię (`docs/research/oxibench-methodology.md`, sekcje 1 i 10). **Sugestia:** przeczytaj i zatwierdź albo popraw.
- **Q-OB-2** Gdzie trzymać tajny zestaw zadań. **Sugestia:** prywatne repo.
- **Q-OB-3** Które modele i kto płaci za API. Uwaga: przy budżecie „tylko abonament Claude Code Pro” (D-32) płatne API odpada; wariant bez API: modele uruchamiane przez dostępne CLI (Claude Code, Gemini CLI) jako „agent w edytorze”. **Sugestia:** zacząć od tego wariantu i dopisać to do metodologii.
- **Q-OB-4** Czy model może sam uruchamiać kod (warunek C3) w v0.1. **Sugestia:** tak.
- **Q-OB-5** AssemblyScript jako drugie porównanie. **Sugestia:** po pierwszym raporcie.

## H. Audyt dokumentacji 2026-12-02 (pełne opcje: [process/doc-audit-2026-12-02.md](process/doc-audit-2026-12-02.md))

- **Q-AUD-1** Znaki bidi/niewidoczne w kodzie: D-30 mówi „błąd”, kod daje ostrzeżenie `W0003`. **Sugestia:** błąd (nowy kod `E`), przed wydaniem 0.0.5.
- **Q-AUD-2** `defer` nie jest słowem zarezerwowanym, a D-35 kazało je zarezerwować w 8.Fix. **Sugestia:** zarezerwować teraz.
- **Q-AUD-3** D-45 (tłumaczenia komunikatów kompilatora, argumenty w JSON) nie ma żadnego etapu ani kodu. **Sugestia:** mały etap `8.Msg` przed dalszymi polskimi lekcjami.
- **Q-AUD-4** O-25 (GUI domyślne w przeglądarce, serwer decyduje o trybie) nie jest zaimplementowane i nie ma etapu. **Sugestia:** etap `U.Mode` po U.Stream.
- **Q-AUD-5** Telemetria: D-35 „tylko ręczna”, D-46 „liczniki anonimowe z opt-out” na stronie kursu. **Sugestia:** oba obowiązują, z zapisanym zakresem (narzędzie `oxi` / strona kursu).
- **Q-AUD-6** Kto implementuje: D-31 (Gemini domyślnie) a zasady robocze (Sonnet z advisorem). **Sugestia:** jedna reguła: Gemini gdy ma limit, inaczej Sonnet z advisorem; BAD ACTOR, bezpieczeństwo i merge zawsze Claude.
- **Q-AUD-7** Zmiana nazw (warstwa 2, crate `oxiterm-*` na `oxiui-*`) razem z podziałem repozytorium (O-28) czy osobno (O-27, punkt 12 kolejności). **Sugestia:** razem, jedna operacja.
- **Q-AUD-8** Zasada P-4 nadal wymienia SPIR-V/MSL przez naga jako backendy; raport weryfikacyjny daje tylko WGSL. **Sugestia:** poprawić P-4: CPU SIMD, potem WGSL; SPIR-V/MSL tylko gdy platforma tego zażąda.

## Do uzupełnienia przez twórcę

- **Dedykacja in memoriam** na stronie domowej: tekst i imię nauczycielki (dziś puste miejsca; strona pokaże dedykację dopiero, gdy je wpiszesz).
- **Raspberry Pi:** czyszczenie, karta z Raspberry Pi OS Lite 32-bit (potrzebny adapter microSD), SSH, adres w sieci, zgoda.

