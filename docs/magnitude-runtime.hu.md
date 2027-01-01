# Magnitude következtetési futtatókörnyezet – felhasználói útmutató (magyar)

Állapot: **kísérleti, alapból kikapcsolt, nem ellenőrzött** (CFA4-MAGNITUDE-RUNTIME-ADOPTION-001, F8 dokumentáció). Semmi sem „production-ready”. Az angol, műszaki változat: [`magnitude-runtime.md`](magnitude-runtime.md); ha a kettő eltér, az angol a mérvadó, és a magyarban hibát kell jelezni.

> **Figyelem – csak szakértőknek.** Ez a funkció egy helyi, harmadik féltől származó következtetési motort indít el a számítógépén. Csak akkor kapcsolja be, ha érti, mit jelent ez a memóriára, a lemezterületre és a biztonságra nézve. A CFA4 minden más funkciója enélkül is változatlanul működik.

## 1. Mi ez?

Egy különálló, **elhagyható** helyi folyamat. A szerkesztő sosem tartalmazza magát a motort: a `cfa4-ai-service` szolgáltatást indítja (ez a `crates/ai-service` a CFA4-AI_modules tárolóban), amely a rögzített verziójú Magnitude-motort felügyeli (`packaging/magnitude-version.env`, upstream commit `4df9fb68`, licenc: Apache-2.0).

Amit a kialakítás garantál:

- **Csak a saját gépén fut:** a szolgáltatás kizárólag a `127.0.0.1` címen hallgat, és véletlen, titkos tokent kér, amelyet csak a szerkesztő motorja ismer.
- **Nincs letöltő, telemetria és felhőút.** A program semmilyen modellt nem tölt le; csak az Ön által megadott modellfájlokat használja.
- **A felület nem beszél HTTP-t.** A felület csak az `aiRuntime.*` motorparancsokon át éri el (részletek: CFA4-editor `docs/ai-runtime.md`).

## 2. Mire használható, és mire nem?

| Képesség | Állapot |
|---|---|
| Szöveggenerálás, csevegés, képértés, strukturált kinyerés | Kísérleti, nem ellenőrzött |
| Beágyazások (embeddings), hang, videó | Nem érhető el |

A modell kimenetének nyelvét a modell dönti el; a felület ezt nem ígéri. A Magnitude nem része a beszédfelismerés / fordítás / beszédszintézis nyelvi vállalásának.

## 3. Telepítés (forrásból; előre fordított csomag még nincs)

1. `scripts/dev/build-magnitude.sh` – lefordítja a rögzített upstream forrást (Rust 1.91.1) a `CFA4_MAGNITUDE_OUT` könyvtárba. A fordítás **nem reprodukálható** (mérve), ezért a `CFA4_MAGNITUDE_BINARY_SHA256` üres marad, amíg nincs közzétett csomag.
2. `cargo build --release -p cfa4-ai-service`
3. A szerkesztő ráirányítása két környezeti változóval:
   - `CFA4_AI_SERVICE=<a cfa4-ai-service programfájl útja>`
   - `CFA4_MAGNITUDE_INSTALLATION=<az installation.json útja>`

   Ha bármelyik hiányzik, a szerkesztő „nincs telepítve” (`notInstalled`) állapotot mutat, és semmi sem fut.
4. **Beállítások ▸ Helyi MI ▸ Következtetési futtatókörnyezet**: olvassa el a kísérleti figyelmeztetést, jelölje be a „Megértettem a fenti figyelmeztetést, és használni szeretném a futtatókörnyezetet.” négyzetet, majd engedélyezze a futtatókörnyezetet.

A modelleket a **Modellkezelő** kezeli, nem a Beállítások. Modell csak helyi útvonalról regisztrálható. Ha egy modell licencet igényel, addig nem használható, amíg Ön a felületen el nem fogadja; ezt a lépést csak ember hagyhatja jóvá (`human_only`), a parancssor, a vezérlőcsatorna és az MCP megtagadja. A licencelfogadó ablak a Modellkezelőhöz tartozik, és még nem készült el.

## 4. Az oldalon látható állapotok

| Felirat | Jelentés |
|---|---|
| Állapot: nincs telepítve. | A két környezeti változó nincs beállítva; a futtatókörnyezet ki van kapcsolva. |
| Állapot: telepítve, kikapcsolva. | Megtalálható, de nem fut. |
| Állapot: fut. | A szolgáltatás él és válaszol. |

Az `aiRuntime.status` további értéke az `unreachable` (a szolgáltatás elindult, de nem érhető el).

## 5. Kikapcsolás, visszaállítás, eltávolítás

- **Kikapcsolás:** tiltsa le a Beállítások oldalon, vagy futtassa az `aiRuntime.stop` parancsot. A szolgáltatás leáll; ha 5 másodperc után sem, a program kényszerítve leállítja.
- **Visszaállás „nincs telepítve” állapotba:** távolítsa el a két környezeti változót.
- **Eltávolítás:** törölje a fordítás kimeneti könyvtárát és a `cfa4-ai-service` programfájlt.
- **Fordítási kapcsoló (AC-13):** a `cfa4-ai-service` `magnitude` cargo-képessége alapból be van kapcsolva; `cargo build -p cfa4-ai-service --no-default-features` Magnitude-kód nélküli szolgáltatást épít, amely a `--provider magnitude` kérést hibával visszautasítja. Csendes visszalépés nincs: a kiválasztott, de hiányzó vagy hibás futtató hibát ad, másikra nem vált.

Egyetlen projektadat, adatbázis vagy beállítás sem függ a futtatókörnyezettől, ezért semmit nem kell átalakítani; a szerkesztő nélküle is változatlanul működik.

## 6. Ismert korlátok

- **Valódi modellel még nem futott következtetés** (a tesztkörnyezetben nincs helyi GGUF modell): csak a hamis/szerződéses tesztek, valamint a valódi szolgáltatás életciklusa, állapotjelzése és eszközlistája igazolt.
- **Nincs GPU / Vulkan útvonal** (nincs hozzá hardver): csak a CPU szerepel az eszközök között. Az első kiadásban nincs CUDA.
- A kimenő forgalmat a felügyelő **ellenőrzi és utólag kikényszeríti**: a szolgáltatás minden foglalatát a kernel táblái alapján nézi, és leállítja (kill), ha egy nem loopback címhez kötött vagy kapcsolódott (a `0.0.0.0` kötés is az). Az adapter minden hívás előtt lefuttatja, a futtatókörnyezet `egress_violation` kóddal `Failed` lesz. Két ellenőrzés között egy csomag kiszökhet; a **megelőzéshez** hálózati névtér vagy cgroup-tűzfal kell, amit a valódi szolgáltatáson még nem tudtunk kipróbálni (fizikai teszt, `deferred-physical-tests.md`).
- Az upstream lezárt függőséglistájában (lockfile) frissítés után is 7 nyitott RustSec-figyelmeztetés van; a rögzített verzió változatlan, a kockázat az F7 jelentésben rögzített.
- A parancsok **szinkronak** (a következtetés legfeljebb 10 percig vár). A sorbaállítás, prioritás, újrapróbálás és erőforrás-tervezés a szerkesztő feladatkezelőjének dolga (ACS-6, másik projekt).
- Még nincs SSE-folyamküldés a szolgáltatásban, és nincs automatikus újraindítás összeomlás után.
- Az engine hibaüzenetei, a vezérlőcsatorna, a parancssor és az MCP szövegei angolok maradnak.

## 7. Hibaelhárítás

| Tünet | Teendő |
|---|---|
| „Nincs telepítve” | Ellenőrizze, hogy mindkét környezeti változó be van állítva, és a megadott útvonalak léteznek. |
| Nem lehet bekapcsolni | Jelölje be a megerősítő négyzetet (a bekapcsolás kifejezett igent kér a figyelmeztetésre). |
| Modell nem használható | A modellt a Modellkezelő csak akkor engedi, ha mérete és hash-e egyezik, és a licenc elfogadott. |
| A futtatókörnyezet nem áll le | Az `aiRuntime.stop` 5 másodperc után kényszerítve leállítja; szükség esetén ellenőrizze a `cfa4-ai-service` folyamatot. |

## 8. Adatvédelem

A modellfájlok és a bemenetek nem hagyják el a gépet: nincs letöltő, telemetria vagy felhőút, a szolgáltatás környezete a tokenen kívül üres, és csak loopbacken hallgat. Ez a leírás a jelenlegi, kísérleti állapotot rögzíti; a CFA4 többi MI-funkciójának működését nem érinti.
