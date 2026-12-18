# CFA4-APP-CONTEXT-MODE-001 1.1 FINAL: a megvalósítás helye

Állapot: FINAL, jóváhagyva (István, 2026-12-13: "a javaslataimat elfogadom, véglegesítsd őket"). Döntés: az AI helye a ubuntuokos/CFA4-AI_modules. Nincs PR; a repóba kerülés (docs/plans, R1.14a) külön István-jóváhagyásra vár.

## 1. Mi változik az 1.0-hoz képest
Az 1.0 69. sora szerint a `cfa4-ctx` és az MCP-oldali kód a fő repóba (CFA4-editor) kerülne. Az új döntés szerint az AI-alkalmazások, köztük a Context Mode (`cfa4-ctx` mag, kimenet-költségvetés, `ctx://` resource, asszisztens-oldali használat) a **CFA4-AI_modules** repóba kerülnek. A terv többi része (C0–C3 sorrend, ADR 0017 szerinti költségvetés, PG 18, "kód csak külön engedéllyel") változatlan.

## 2. Ami az editorban marad (nem AI)
- C0 már beolvasztott anyaga: ADR 0017, mérés, OOM-fix (`edit_group`). Ez motor- és dokumentációs rész, nem költözik.
- Az `engine` (L4) parancsai, köztük a `sequence.inspect` szűrés (C1b): motor-módosítás, az editorban készül (a mérés: 200 klipnél 417 KB kimenet; ma csak `{"item":id?}` paraméter van). A Context Mode ezt fogyasztja.
- Az undo (UNDO-STRUCTURE-SHARING-001) nem AI, az editorban marad.

## 3. Ami az AI_modules-ba kerül
- `cfa4-ctx` (L2, tiszta logika): kimenet-osztályozó, költségvetés-kezelő, `CtxRef`, `CtxBackend` trait.
- Az MCP/automation oldali költségvetés-réteg és a `ctx://` resource, amennyiben az AI_modules `automation` crate-je a szinkron után megegyezik az editoréval.
- `CtxStore` (PostgreSQL, PG 18) a `cfa4-store`-ban, `MemoryCtxStore` tartalékkal.
- A DATA-PG-javaslat sémamódosítása (C2).

## 4. Előfeltételek és kockázatok (ellenőrzendő)
1. **Szinkron:** az AI_modules `store`, `tasks`, `speech`, `tts` crate-jei ma eltérnek az editoréitól (23, 18, 12, 3 eltérő fájl). A SYNC-1 (AI_modules #68) hozza helyre; a C1 csak ennek beolvasztása után indulhat, nyitott PR-ra nem építünk (coordination §2.1).
2. **Réteghatár:** a motor (L4) nem függhet a `cfa4-store`-tól (L5); a ctx tiszta L2 marad, a bekötés az `apps/cfa4-cli`-ben történik. Ez a két repóban egyezően ellenőrzendő (`cargo xtask layers`).
3. **Két repó, egy funkció:** a `sequence.inspect` szűrés (editor) és a költségvetés-réteg (AI_modules) külön PR-ban, külön gazdával halad; a C1 mérési kapuja (előtte/utána kimenet-méret) a két repó összekötött állapotán futna. Javaslat: C1b először az editorban, C1 utána az AI_modules-ban.
4. **Gazda:** az AI_modules beolvasztását az AI_modules-szal foglalkozó gazda végzi; "Gazda: …" issue a CFA4-AI_modules-ban.
5. **Dokumentum-helyek:** a jóváhagyott terv (1.0 + ez az 1.1) a CFA4-AI_modules `docs/plans`-ába kerül (jóváhagyás után, változatlanul, R1.14a). Az editorban lévő másolat (1.0, DATA-PG) marad, a fejlécébe csak hivatkozás kerülne, ha István kéri.

## 5. Elfogadott döntések (2026-12-13)
- D-A (elfogadva): a `cfa4-ctx` és a költségvetés-réteg az AI_modules-ba kerül.
- D-B (elfogadva, az ajánlott ág): a `sequence.inspect` szűrés (C1b) az editorban készül (motor-módosítás, nem AI).
- D-C (elfogadva): a C1 indulása a SYNC-1 beolvasztása után.

Kód nem készül, amíg István külön nem engedélyezi a C1 indítását (és a SYNC-1 be nem olvadt).
