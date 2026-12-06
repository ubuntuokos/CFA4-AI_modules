# AI-terv tétel: AI foley (hang generálása videóból)

Állapot: **parkolva az AI-tervben** (2026-10-26). A jelenlegi modellel **nem valósítható meg** (licenc, lásd lent); csak akkor kerül sorra, ha akad kereskedelmi használatot engedő modell.

Forrás: az [Anil-matcha/Video-to-Audio-API](https://github.com/Anil-matcha/Video-to-Audio-API) értékeléséből. A repóban nincs LICENSE, és nincs benne érdemi kód: egy README és két példa (curl, Python) a Muapi (muapi.ai) zárt, fizetős felhős API-jához. Ebből semmi nem vehető át. A felhős hívás ütközik a CFA4 elvével is (VISION.md 2.3: a felhasználó adatai nem hagyják el a gépet).

## Röviden

- **Mit adna:** a kijelölt (néma) klipre vagy idővonal-szakaszra szinkron hangeffektet / foley-t generál, opcionálisan szöveges leírással ("lépések kavicson"). Szöveg→hang változat is lehetséges. Az eredmény új hangklip a klip alatt, visszavonhatóan, emberi jóváhagyással (12.1-es MI-döntések a `docs/kdenlive-parity.md`-ben).
- **A háttérmodell:** [MMAudio](https://github.com/hkchengrex/MMAudio) (Sony Research). Kód: MIT. **Súlyok: CC-BY-NC 4.0** (ellenőrizve 2026-10-26, a README "License" pontja), ráadásul a szerzők szerint a tanítóadatok miatt sem garantált a kereskedelmi használhatóság.
- **Következmény:** a 12.1-es döntés szerint a CC-BY-NC súlyok ki vannak zárva (mint a SeamlessM4T, NLLB, MMS esetén). Az MMAudio-súlyok nem kerülhetnek a csomagba, és alapértelmezett letöltésként sem ajánlhatók.
- **Technika, ha lesz megfelelő modell:** PyTorch-modell, GPU-igényes. CFA4-ben candle/Burn-portként, opcionális feature mögött (alapból ki), letölthető modellel (K18), CPU-tartalékkal (ADR 0004).
- **Becslés:** most nem becsülhető; modellválasztás nélkül nincs értelme.

## Nyitott kérdések

- [ ] Van-e kereskedelmi használatot engedő (Apache-2.0 / MIT súlyú) videó→hang vagy szöveg→hang modell? Ezt kell először felmérni.
- [ ] Engedjük-e, hogy a felhasználó saját felelősségére maga töltsön be nem kereskedelmi modellt (licenc-figyelmeztetéssel, ahogy a fordítómodellnél, K6/K28)?
- [ ] Kell-e egyáltalán felhős kivétel (VISION.md 8. nyitott kérdés)? Javaslat: nem.

## Kapcsolódó

- `docs/gaps.md` G12 (AI features), G12 "Auto-Tag Audio Types".
- [Háttér elmosása / cseréje (videó-matting)](hatter-elmosas-csere-rvm.md)
