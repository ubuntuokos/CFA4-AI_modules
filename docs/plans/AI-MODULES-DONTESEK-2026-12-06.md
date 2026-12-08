# AI_modules: ELDÖNTÖTT tételek (2026-12-06)

Az AI_modules gazdája ez a szál („Olvaszd be a hat AI-tervet az AI_modules-ba"). Minden tétel eldöntve; új döntési tételt azonnal kiírok.

## 1. SYNC-1 (CFA4-editor main bevezetése, 3473 fájl)
- Állapot: ütközött a mainnel, a cfa4-gate zöld volt, a CodeQL 12 kritikus és 4 magas új riasztást jelzett.
- Döntés: beolvadhat a riasztásokkal együtt. **ELFOGADVA, István 2026-12-06 22:44Z** (a kártyán: „Igen, riasztásokkal is"). A riasztások kezelése István feladata marad.
- Végrehajtás: a gazda frissíti az ágat a mainre (az újabb tartalom marad), kapu zöld után beolvasztja.

## 2. Új tervek (R1.2a)
- AI-MOVE-0, az AI-kód áthelyezési terve. **ELFOGADVA, István 2026-12-06 22:44Z.**
- PLANS-AI-FOLEY-001, az AI foley (MMAudio) tervtétel. **ELFOGADVA, István 2026-12-06 22:44Z.**
- Teljes szövegük: CFA4-AI-MODULES-ATHELYEZES-001.md és CFA4-AI-FOLEY-MMAUDIO-2026-10-26.md ugyanebben a mappában.

## 3. Folyamatban (nem kellett döntés)
- SKILLEVALUATOR FINAL 1.2 másolat, DOCS-SYNC, AI-MOVE-0, AI foley: 2. köteg-PR, kapu fut.
- Cargo-dependabot csoport: ütközik, frissítem a mainre (RustSec, kérdés nélkül).
- PLANS-F (FINAL-PLAN és F0 jelentések): a kapu piros, a fejlesztő szálnak jelzem.
- kdenlive-parity elavult jelölés: ellenőrzöm, zöld esetén megy.
