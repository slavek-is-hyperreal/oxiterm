# Otwarte pytania do twórcy, z wyjaśnieniem i sugestią

Po polsku, dla twórcy (zob. [creator_persona.md](../creator_persona.md)). Odpowiedzi trafiają do roadmap jako decyzje i znikają stąd. Odpowiedzi z 2026-11-26 i 2026-11-27 są w [roadmap/oxiscript.md](roadmap/oxiscript.md) (D-30..D-32, D-35) i w [roadmap/oxiui.md](roadmap/oxiui.md) („Owner answers of 2026-11-26”).

Stan: 2026-11-26 wieczór. Otwarte zostały:

## G. OxiBench (test agentów AI) — odłożone przez twórcę na później (2026-11-27)

- **Q-OB-1** Zatwierdzić metodologię (`docs/research/oxibench-methodology.md`, sekcje 1 i 10). **Sugestia:** przeczytaj i zatwierdź albo popraw.
- **Q-OB-2** Gdzie trzymać tajny zestaw zadań. **Sugestia:** prywatne repo.
- **Q-OB-3** Które modele i kto płaci za API. Uwaga: przy budżecie „tylko abonament Claude Code Pro” (D-32) płatne API odpada; wariant bez API: modele uruchamiane przez dostępne CLI (Claude Code, Gemini CLI) jako „agent w edytorze”. **Sugestia:** zacząć od tego wariantu i dopisać to do metodologii.
- **Q-OB-4** Czy model może sam uruchamiać kod (warunek C3) w v0.1. **Sugestia:** tak.
- **Q-OB-5** AssemblyScript jako drugie porównanie. **Sugestia:** po pierwszym raporcie.

## Do uzupełnienia przez twórcę

- **Dedykacja in memoriam** na stronie domowej: tekst i imię nauczycielki (dziś puste miejsca; strona pokaże dedykację dopiero, gdy je wpiszesz).
- **Raspberry Pi:** czyszczenie, karta z Raspberry Pi OS Lite 32-bit (potrzebny adapter microSD), SSH, adres w sieci, zgoda.
- **Model do dema czatu z AI** ([U.ChatDemo](roadmap/oxiui.md#s-u-chatdemo)): który wariant wybierasz: (1) mały model lokalny na CPU (np. ~1–3B parametrów przez llama.cpp lub Ollama — **sugerowane**, zero kosztów, dane zostają lokalnie, pasuje do niszy „GUI dla MB, nie GB”), (2) darmowy poziom Gemini API (wymaga klucza, obowiązują limity, a na darmowym planie dane mogą być używane do trenowania), (3) płatne API (poza obecnym budżetem, D-32). Uwaga: ewentualne użycie karty graficznej R7 260X do przyspieszenia modelu lokalnego wymaga Twojej zgody.

