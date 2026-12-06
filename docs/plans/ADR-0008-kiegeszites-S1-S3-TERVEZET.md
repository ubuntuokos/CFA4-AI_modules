# ADR-0008 kiegészítés (TERVEZET jóváhagyásra): S1–S3, donorok, CUDA 13.x

**Állapot:** JÓVÁHAGYVA (István, 2026-11-27); a szöveg ADR-be vezetése csak külön kérésre és a Gazda-rend szerint. Eredetileg tervezet, `.md` fájl, **nem PR** (István szabálya). Alapja: `CFA4-AI-200-TERV-002.md` v1.0 (D1–D13 elfogadva, 2026-11-27). Az ADR-0008 eredeti szövegét ez a kiegészítés nem írja át, csak új szakaszokat tesz hozzá; a beolvasztás a Gazda-rendben (#1705) történne, csak István külön engedélyével.

## 1. A 200 típus és a 32 képesség (S1, D2)

- A 200 funkcionális típus **keresési és menücímke** a Qt 6 felületen; a motor **32 képességet** ismer (32 Képesség, 124 Változat, 21 Sablon, 13 Kísérleti, 5 Architektúra, 2 Üzemmód, 3 policy-kihagyás).
- Minden képességhez tartozik egy **képesség-leíró** (manifest v3+: négyrészes licenc, rögzített súly-hash, a lefedett típusok listája, motorcsalád M1–M15, futtatás, 12 GB-os viselkedés).
- A típus → képesség hozzárendelés a `cfa4-ai-200-osszevetes.csv` alapján készül; ez kerül a Registry-be.
- **Lefedettségi garancia:** egy típus sem maradhat megoldás nélkül; egy kapu nem zárulhat le, amíg a típusaihoz nincs mért megoldás. Követendő mutató: „hány típus érhető el legalább egy mért képességgel” (ma: 0). A 181 és 190 általános videógenerálással és policy-vel (nyilatkozat, nem kikapcsolható „AI által módosított” jelölés) fedett (D7).

## 2. S2 – Időbeli konzisztencia-ellenőrzés (D5)

- Minden videókimenetű képességnél kötelező minőségi lépés a `cfa4-ai-jobs`-ban: képkockák közötti **villogás, színsodródás és maszkremegés** mérése egyszerű, determinisztikus Rust-metrikával.
- A mért értékek a job eredményének részei és tárolódnak (PostgreSQL, `cfa4-store`).
- **Küszöbértékek nincsenek az ADR-ben**: azokat az adott kapu méri, a referenciagépen (RTX 3060 12 GB, `run-minspec.sh`).
- Bevezetés: AI-F4-től minden videós képességre.

## 3. S3 – Három feldolgozási osztály (D5)

- **Előnézet / háttér / végleges** mint jobosztály és minőségi profil a meglévő jobtárban, nem külön rendszer.
- Magfeltételek: seed- és paraméter-rögzítés minden osztályban; a „végleges” osztály eredménye reprodukálható; az előnézet nem írja felül a véglegest.
- Bevezetés: AI-F2 (jobtár), első használat AI-F4.

## 4. Donorok és kiválasztás (D10, D13)

- Egy képességhez a **legmegfelelőbb** projekt tartozik; típusonként 2+ projekt összeállítása megengedett.
- A jelölt **nyelve nem szűrő**, az NC licenc **önmagában nem kizáró ok**. A GPL-3.0-kompatibilitás (kód), a modell-szabályok (a felhasználó tölti le, egyszeri elfogadás) és a külön folyamatú worker-szabály marad. Új NC-kód egyenként tulajdonosi jóváhagyással (D12).
- A **Referencia** projektek nem kizártak: mérési alapként (baseline) maradnak.
- A donorok licencét, állapotát és követelményeit **élő forrásból** ellenőrizzük, forráslinkkel és dátummal (`cfa4-ai-200-ellenorzes.csv`, `cfa4-ai-200-donorok.csv`); ahol nem sikerül, „nem sikerült”, dátumot nem találunk ki.

## 5. CUDA

- A közös worker-környezet egy CUDA-családot használ; a **CUDA 12.x és a 13.x is elfogadott** (István, 2026-11-27). A cél továbbra is egyetlen közös verzió, projektenként mérlegelve.
- A CUDA 11.x-es, régi környezetű projektek (FOURD, OUT, RAVE, RVRT, STEREO, VIDCOMP, NERF, HALLO2) nem férnek be; D12 szerint új jelölt vagy írásos indoklású külön környezet.

## 6. Ütközések (K1–K6, elfogadva)

MLT/FFmpeg nem az AI-réteg motorja; PostgreSQL, nem SQLite; nincs csendes CPU-tartalék; TensorRT későbbi kapuban; a modellkatalógus nem jelent terjesztést; az ONNX nem kötelező.

## 7. Ütemezés és engedélyek

- Az AI-F0 kapu (Qt6 kész, egui eltávolítva) még nyitott; az egui eltávolítása külön ADR-F8 jóváhagyást igényel (4 qt-parity sor még 🟡: 1.9, 1.10, 4.14, 5.5).
- Az adapterek és a worker-burkolók kódolása csak a kapuk rendje szerint, külön indítási engedéllyel indul.
- Ez a kiegészítés **nem PR**; ha István PR-t kér, a Gazda-rend szerint (összesítő #1705) kerül a listára.
