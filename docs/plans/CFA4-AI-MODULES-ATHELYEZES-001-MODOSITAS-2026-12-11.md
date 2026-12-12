# AI-MOVE: állapot és tervmódosítási javaslat – 2026-12-11 (jóváhagyásra, nincs PR)

> **Állapot:** JÓVÁHAGYVA (István, 2026-12-12) · a `CFA4-AI-MODULES-ATHELYEZES-001` tervmódosítása; a 2a/2b indítása jóváhagyva. Beolvasztás: a gazda.

## Ellenőrzés (2026-12-11)
- Az AI_modules-ban nyitott PR csak a #146 (SkillQA D3b). Az AI-MOVE-hoz nincs nyitott PR és nincs ág; az AI-MOVE-1 (#90) lezárva, beolvasztás nélkül. Senki nem dolgozik rajta.
- A terv (`CFA4-AI-MODULES-ATHELYEZES-001`) beolvasztva az AI_modules `docs/plans` alá (#85, 2026-12-06).
- **A #68 (SYNC-1) időközben beolvadt (2026-12-07).** Az AI_modules `main`-je így az editor teljes másolata: `crates/speech` (Whisper + Silero), `store`, `tts` stb. már ott is megvan. A terv 5. fejezete szerint ez az „A opció”, és ilyenkor az 1. fázis változik.
- Az AI_modules `main` CI-je zöld (cfa4-gate, cargo-deny, Semgrep, CodeQL; a nehéz Rust-jobok címke nélkül kihagyva).

## Következmény
- 1. fázis (alap): gyakorlatilag kész a #68-cal, külön PR nem kell.
- A kód most **két helyen** van (editor és AI_modules), a terv célja pedig az, hogy csak az AI_modules-ban legyen. A tényleges áthelyezés a 2–4. fázis.

## Javasolt módosítás (R1.2: jóváhagyás kell)
1. 1. fázis lezárva a #68-cal (nincs pinnelt git-függés).
2. **2a:** AI_modules: `cfa4-speech-worker` bináris a `cfa4-ai-protocol` (sdk, v3) szerint: bemenet audio-puffer (`shm`, kind `audio`), kimenet `json` (átirat, szóidők, VAD-szakaszok); manifest az sdk sémája szerint; Whisper/Silero a már ott lévő `cfa4-speech`-ből. Modell letöltése csak a felhasználó parancsára, licenc-elfogadás után.
3. **2b:** egyenértékűségi teszt: ugyanaz a hang → ugyanaz az átirat/szóidő, mint a belső ág.
4. 3. fázis (editor): `WorkerTranscriber` a `Transcriber` trait mögött; 4. fázis: belső Whisper/Silero kivezetése az editorból. Ezek az editor gazdájához tartoznak. Mérés a referenciagépen (R5.4).
5. Szinkron: amíg az editorban még van speech, az AI_modules másolatát nem szinkronizáljuk újra; a 4. fázis után az editorból törlődik.

Kérdés: jóváhagyod ezt a 2a/2b indítást (R1.2)? Jóváhagyásig kód nem mozdul.
