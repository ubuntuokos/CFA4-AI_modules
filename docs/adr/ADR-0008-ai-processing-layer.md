# CFA4 ADR 0008 – AI-feldolgozó réteg (korábban ADR 0006)

**Dátum:** 2026-10-25, átdolgozva 2026-10-30  
**Állapot:** ELFOGADVA (tulajdonosi jóváhagyás, 2026-10-30)  
**Kiadás:** HOLD

**Megvalósítás állapota** (2026-12-14, a `main` szerint; #234, B csomag): a döntés él, és a
crate-ek egy része már elkészült. A közös, nem AI-s `cfa4-tasks` és `cfa4-store` (ACS-1…ACS-4)
kész; az AI-crate-ek:

| Crate | Fázis | Mi van kész |
|---|---|---|
| `cfa4-ai-runtime-api` | F1 | Motor nélküli szerződés: típusok, állapotgépek, kérésellenőrzés, runtime trait-ek |
| `cfa4-ai-service` | F6 | Külön folyamat, csak loopback, minden útvonalon tokenes JSON API (licencelfogadás nélkül) |
| `cfa4-ai-models` | MM-F1, MM-F2 | Modellrekordok, revíziók, artifactok, forrás, licenc, SHA-256, a modelltár helyei |
| `cfa4-ai-model-registry` | F3 | Helyi fájlok regisztrálása, méret- és SHA-256-ellenőrzés, licenckapu, erőforrás-becslés |
| `cfa4-ai-llmfit` | MM-F3c | llmfit könyvtárként: illeszkedési ítélet nyelvi modellekhez |
| `cfa4-ai-store` | PG-3 | Az `ai` PostgreSQL-séma: AI-jobok, modellregiszter, licencelfogadások |
| `cfa4-magnitude-adapter` | F2, F4 | Életciklus, health, eszközpróba; szöveg/chat következtetés F4-ben (hamis szolgáltatás ellen ellenőrizve, valódi modellre blokkolva) |

Még nincs: `cfa4-ai-jobs` (feladattervező), `cfa4-ai-types`, `cfa4-ai-registry`
(képesség-útválasztó) és `cfa4-ai-workers` (worker-felügyelő). Az F0–F6 kapuk állapotát a
[CFA4-AI-UTEMTERV](CFA4-AI-UTEMTERV-2026-11-27.md) követi.

> **Utolsó átnézés:** 2026-12-14 (a 4–6. sor helyén „Megvalósítás állapota” blokk crate-táblázattal, #234 B; 2026-11-22: 2026-11-13: 3. pont tájékoztatási kategória és osztálysorrend, 4. pont gazdajelentés, 7. pont sémaverziók, 9. pont eredményhelyesség; 10. és 11. pont: végrehajtási modell, színkezelés, gyorsítótárkulcs, idő, ComfyUI-szerű kezelhetőség és kezelt ComfyUI-worker; a terv jóváhagyva és véglegesítve; 2026-11-08: 8. pont: nincs fizetős rész, a zárt workerek, a licenckulcs és a 2K fölötti vízjel kikerült; 2026-11-07: 9. pont: RAM-minimum 16 GB, ajánlott 32 GB; tartós jobtár: PostgreSQL, [PostgreSQL-adatréteg](../ai/postgresql-adatreteg.md); 2. pont: a súly és a tanítóadat licence a felhasználó felelőssége; 2026-11-02: F3: angol felirat-időzítés; 2026-11-01: a 6. pont, az ONNX nem kötelező; 2026-10-31: a 2. pont kivétele a zárt workerekre) · **Változás:** major (CFA4-AI-PLAN-001 és a CFA3/FA3 elődtervek
> beépítése: F0–F6 kapuk, ONNX-es első kör, modellkezelő, erőforrás-kezelési szabályok, tartós
> jobtár, bővített jobállapotok, szétbontott licencmezők) · **Részletes terv:**
> [CFA4 AI tervdokumentum](https://claude.ai/artifact/MLd6UfHG1uPBdJ16B2JZBh) ·
> **Összevetés és döntések:** [CFA4-AI-PLAN-001 összevetése](https://claude.ai/artifact/Yavio9epPDgKA6SmxQ8BGJ)

**Számozás** (2026-11-07): ez az ADR korábban a 0006-os számot viselte. A CFA4 fő repójában
(CinemaFundArchitecture4) a 0004 a feladatonkénti útvonalválasztó (`cfa4-route`), a 0005 a
médiahátterek, a 0006 a BacklotHub PostgreSQL-döntése, a 0007 a Media Services, ezért az AI-réteg
ADR-je a következő szabad számot, a 0008-at kapta. Az [ADR 0003](ADR-0003-aswf-and-conversion-sources.md)
A2 pontjában tervezett „FFI-kivétel elve” ADR-nek még nincs száma.

## Háttér

A CFA4 hibrid szerkesztő lesz: a hagyományos vágás mellett körülbelül 200 AI-funkciótípust kap
(lista: [`docs/ai/200-tipus-besorolas.csv`](../ai/200-tipus-besorolas.csv)). A 200 típus
12 motorcsaládba (M1–M12) és 32 valódi képességbe sűríthető. A többi ezek változata, sablonja
vagy kísérleti ága. A 107 jelölt projekt értékelése:
[`docs/ai/projektjeloltek.csv`](../ai/projektjeloltek.csv). A hang-, zene- és beszédfunkciók külön
táblában vannak ([`docs/ai/hang-besorolas.csv`](../ai/hang-besorolas.csv)): 60 funkció, amelyhez három
új motorcsalád kell (M13 beszédszintézis, M14 zene- és hanggenerálás, M15 hangleválasztás és
-helyreállítás).

A rétegnek ezeket a meglévő szabályokat kell betartania: soha ne omoljon össze (docs/rules/never-crash.md §0),
minden művelet parancs legyen (`crates/engine`), tartsa a rétegezést (`cargo xtask layers`),
a licenc GPL-3.0-or-later maradjon ([`docs/licensing.md`](../licensing.md)), és ne legyen
futásidejű hálózati függőség ([ADR F8](ADR-F8-QT6-RUST-ENGINE-2026-10-23.md)).

**Átdolgozás, 2026-10-30.** A tulajdonos két forrás alapján kérte a terv frissítését:

- a CFA4-AI-PLAN-001 bírálati tervből: kapuk a hónapok helyett, egyetlen futtatókörnyezetes első
  kör, Előnézet lépés és projektverzió-ellenőrzés, explicit jobállapotok, szétbontott licencmezők;
- a CFA3 és az FA3 elődtervekből: modellkezelő
  ([CFA3 AI Video Tools v2.0 FINAL](https://github.com/ubuntuokos/CFA3-CinenemFoundArchitecture3/blob/main/https://github.com/ubuntuokos/CFA4-Plans/blob/main/CFA4-AI_modules/docs/plans/accepted/CFA3-AI-VIDEO-TOOLS-V2-FINAL.md),
  6–8. és 10–13. fejezet) és az erőforrás-befogadás szabályai
  ([FA3](https://github.com/ubuntuokos/Final-Architecture-v3.0), `canonical/FA3-RESOURCE-ADMISSION-CONTRACTS-001.json`,
  `canonical/model-manager-v2-enforcement.json`).

Az elődtervekből csak a szabályokat vesszük át. A kódjuk Python, a CFA4 terméke tiszta Rust, ezért
újraírjuk.

## Orchesztrátor és komponenstérkép

**Az orchesztrátor** az a rész, amely egy AI-feladatot a kéréstől az idővonalig végigvisz: eldönti,
mi fusson, megszerzi hozzá a modellt és a hardvert, elindítja, figyeli, és az eredményt a
felhasználó elé teszi. A CFA4-ben ez nem egyetlen nagy komponens, hanem a `cfa4-ai-jobs` crate
feladattervezője és erőforrás-kezelője, amely a többi hat elemet hívja. Mindegyik elemnek egy
felelőse van, és egyik sem végzi a másik munkáját.

### A nyolc elem egy helyen

| # | Elem | Crate | Réteg | Felelős ezért | Nem felelős ezért | Előd (CFA3/FA3) |
|---|---|---|---|---|---|---|
| 1 | Képességjegyzék és útválasztó | `cfa4-ai-registry` | L2 | A manifestek beolvasása; a képesség, a nyelv, a modell és a futtató kiválasztása a gép VRAM-ja, gyártója és a telepített modellek szerint; „mi futna és miért” lekérdezés futtatás nélkül | Modellfájlok, hardverfoglalás | Model Router |
| 2 | Modellkezelő | `cfa4-ai-models` | L2 | Közös modelltár, SHA-256 ellenőrzés és deduplikáció, verziók, licenc, frissítés, törlés csak a felhasználó döntésével | Melyik modell fusson, melyik GPU-n | Model Manager |
| 3 | Feladattervező (az orchesztrátor egyik fele) | `cfa4-ai-jobs` | L2 | Elemzés → Javaslat → Előnézet → Alkalmazás lánc, szakaszolás (chunking), függőségek, jobállapotok | Modellválasztás, hardver | workflow-réteg |
| 4 | Erőforrás-kezelő (az orchesztrátor másik fele) | `cfa4-tasks` (nem AI-s, közös CFA4-crate; az AI a kliense) | L2 | Befogadás és atomi foglalás, P0/P1/P2/R osztályok, GPU-nkénti VRAM-nyilvántartás (NVML), LRU modellmegtartás, OOM-visszalépési létra | Modellfájlok, a feladat tartalma | Host Resource Broker |
| 5 | Tartós jobtár | `cfa4-tasks` a `cfa4-store`-on át (PostgreSQL) | L2 | A jobok állapota és naplója, amely a CFA4 újraindítása után is megmarad; licencelfogadások, modellrekordok, gyorsítótár-index | Futtatás | Temporal |
| 6 | Worker-felügyelő | `cfa4-ai-workers` | L3 | Worker-folyamatok indítása, felügyelete, újraindítása, az IPC kliensoldala | Ütemezés, modellválasztás | Package Management izolációja |
| 7 | Médiahíd és eredménytár | `cfa4-ai-workers` + `media` | L3 | Bemenetek átadása fájl- és asset-hivatkozással, eredmények `MediaSource`-ként, tartalomcímzett gyorsítótár | A projekt módosítása | Shared Asset Management |
| 8 | Naplózás és diagnosztika | `cfa4-ai-jobs` | L2 | Worker-hibák, VRAM-csúcsok, a minimumtesztek mérései, a CFA4 meglévő naplójába | Döntések | Evidence (egyszerűsítve) |

Mindegyik fölött az `ai.*` parancsok állnak (L4, `crates/engine`), és csak ők módosíthatják a
projektet: a felület, a CLI, a vezérlőcsatorna és az MCP is ezeken át éri el az AI-réteget. A
közös típusok (képességazonosító, jobállapotok, hibakódok) a `cfa4-ai-types` crate-ben (L1)
vannak.

```
Qt 6 felület / CLI / MCP
        │  ai.* parancsok (L4, crates/engine)
        ▼
┌──────────────── orchesztrátor: cfa4-ai-jobs ────────────────┐
│  feladattervező ◄──► erőforrás-kezelő      tartós jobtár    │
│        │                    │               naplózás        │
└────────┼────────────────────┼───────────────────────────────┘
         ▼                    ▼
 cfa4-ai-registry      cfa4-ai-models        cfa4-ai-workers ──► worker-folyamat
 (mi fusson)           (modellfájl)          (indítás, IPC)      (ONNX Runtime…)
                                                    │
                                             médiahíd és eredménytár
```

### Egy job útja

1. A felhasználó a Qt 6 felületen elindít egy funkciót; ez egy `ai.*` parancs.
2. A **feladattervező** létrehozza a jobot (`queued`), és megkérdezi a **jegyzéket**, melyik
   képesség, modell és futtató felel meg. Ha egyik sem, a job `blocked`, és a felület a jegyzék
   indoklását mutatja.
3. A **modellkezelő** ellenőrzi a modellt (hash, licenc, formátum): `preparing_model`. Hiányzó
   vagy ismeretlen licencű modellnél a job `blocked`.
4. Az **erőforrás-kezelő** befogadja a deklarált igényt, és atomin lefoglalja a GPU-t:
   `waiting_for_resources`, amíg nincs elég hely.
5. A **worker-felügyelő** elindítja vagy újrahasznosítja a workert, betölti a modellt
   (`loading`), majd futtatja (`running`); a bemenet a **médiahídon** át, hivatkozással megy.
6. Az eredmény az **eredménytárba** kerül új assetként (`succeeded`), a hiba kóddal (`failed`),
   a megszakítás `cancelling`, majd `cancelled`. Minden állapotváltás a **tartós jobtárba** és a
   **naplóba** kerül.
7. A felhasználó az Előnézetben megnézi az eredményt; az Alkalmazás parancs a projektverzió
   ellenőrzése után, egyetlen visszavonható lépésként teszi az idővonalra.

## Döntés

### 1. Komponensek

A nyolc elemet, a crate-jeiket és az orchesztrátor működését az
[Orchesztrátor és komponenstérkép](#orchesztrátor-és-komponenstérkép) rész írja le. Az alábbi
pontok az egyes elemek szabályai.

### 2. Modellkezelő

A modellkezelő részletes terve (véglegesítve 1.0, jóváhagyta István, 2026-11-22): [CFA4-MODEL-MANAGER-001](../ai/CFA4-MODEL-MANAGER-001.md).

A CFA4 nem szállít modellt, és nincs automatikus letöltés. Modell csak a felhasználó kifejezett
műveletével kerül a gépre: kézi telepítéssel vagy a közös letöltővel ([Kdenlive-terv](../kdenlive-parity.md)
K18), jóváhagyással. A modellkezelő szabályai:

- **Közös modelltár** a felhasználó adatkönyvtárában. Minden képesség és worker innen olvas; a
  workerek nem tárolhatnak saját másolatot.
- **Tartalom szerinti deduplikáció:** a fájlok azonosítója a SHA-256. Ugyanaz a tartalom egyszer
  van meg, és ha több képesség egyszerre kér egy hiányzó modellt, egyetlen közös letöltés fut.
- **Modellrekord mezői:** azonosító, család, revízió, változat (például kvantálás), formátum,
  SHA-256, forrás, a négy licencmező (6. pont), a modellt használó képességek.
- **Rögzített revízió:** a manifest pontos revíziót és hash-t ad meg. „Latest” nem fogadható el.
- **A súly és a tanítóadat licence a felhasználó felelőssége** (tulajdonosi döntés, 2026-11-07,
  a 2026-10-31-i, csak zárt workerekre szóló kivétel helyett): **a CFA4 modellt nem terjeszt, csak
  a modelleket használó alkalmazást.** Az alkalmazás felhasználójának felelőssége, hogy az adott
  modell felhasználási feltételeit megismerje, és a modellt első használatkor maga töltse le (a
  közös letöltő az ő kérésére, közvetlenül a forrásból, például Hugging Face-ről). Ezért a `weights` és a `dataset` rész `NOASSERTION`, `unknown` vagy `no` értéke egyik workerben
  sem blokkol, a CFA4-gyel szállított GPL-es workerekben sem. A felület a letöltés előtt megmutatja
  a négy licencrészt, és a felhasználónak implementációnként és súlyhash-enként egyszer el kell
  fogadnia a figyelmeztetést; addig a job `blocked` állapotban vár (`license` ok). Kereskedelmi
  projektben erősebb figyelmeztetést ad, de nem tilt. A `code` és a `dependencies` rész
  ismeretlen értéke továbbra is blokkol, mert azokat a worker kiadója szállítja. Részletek:
  [#91 modellválasztás](../ai/modellvalasztas-091.md) 1.1 pont, CFA4-sdk `docs/protocol.md` 5. pont.
  A `blocked` állapotot és az elfogadás újrasorolását a feladatsor is így kezeli ([ACS-terv](../ai/acs-adaptiv-eroforras.md) 11. pont, 1.).
- **Biztonságos formátum:** az első körben csak `.onnx` és `.safetensors`. Pickle-alapú formátum
  (`.pt`, `.bin`, `.ckpt`) csak a PyTorch-kapuban, külön szabállyal jöhet.
- **Frissítés:** az új verzió mellé kerül, ellenőrzés után lesz aktív. Sikertelen frissítés nem
  sértheti a működő verziót, és amíg egy képesség a régit igényli, a régi megmarad.
- **Törlés csak a felhasználó döntésével:** megszűnt vagy nem karbantartott modellt a CFA4 nem
  töröl magától, csak megmutatja, mely képességek használják.
- **Hardvert nem választ:** a modell csak az igényét deklarálja (VRAM, futtató), az elhelyezésről
  az erőforrás-kezelő dönt.

### 3. Erőforrás-kezelés szabályai

- A feladat deklarálja az igényeit (például `vram_gib >= 6`, futtató: ONNX Runtime CUDA EP), és
  **mindnek teljesülnie kell**. Hiányzó mérés vagy ismeretlen feltétel elutasítást jelent.
- **Elérhetőség** (tulajdonosi döntés, 2026-11-07; az ACS elve): egy funkció akkor elérhető, ha
  van legalább egy **igazolt végrehajtási útja** (eszköz, pontosság, offload, csempézés) a
  működési minimum (12 GB VRAM, 16 GB RAM; 9. pont) fölött. Ha csak lassabb út van, a felület
  megmutatja a becsült időt, és a felhasználó dönt. GPU nélküli, csak CPU-s AI-út nincs. Ami
  egyetlen igazolt úton sem fér el, az nem elérhető.
- **Nincs néma visszalépés.** Az OOM-létra két részből áll. **Automatikus** az a lépés, amely az
  eredményt nem változtatja, vagy a manifestben rögzített tűrésen belül marad: kisebb köteg,
  csempézés átfedéssel, szakaszolás, a modell részleges kiürítése RAM-ba. **Jóváhagyás kell**
  ahhoz, ami az eredményt változtatja: kisebb pontosság, kisebb felbontás, másik futtató vagy
  modell. Minden lépés a jobnaplóba kerül.
- **Tájékoztatás indítás előtt** (ACS 4.1): a becsült idő mindig tartomány, bizonyossággal; ebből
  a felület egy kategóriát mutat: normál, lassabb, nagyon hosszú (felajánljuk, nem tiltjuk), vagy
  jelenleg nem végrehajtható (okokkal). A két küszöböt a felhasználó állítja (alapból 10 perc és
  4 óra), a becslés felső végére. Ismeretlen időnél nincs kategória, nem találgatunk
  (`cfa4-tasks` `Plan::outlook`).
- **Osztályok és prioritás:** a rendszerosztály P0 (interaktív), R (végső render), P1 (háttér),
  P2 (spekulatív); egy osztályon belül a felhasználó prioritása (alacsony, normál, magas), azon
  belül a beküldés ideje dönt. Az R a P1 előtt áll, mert a felhasználó kifejezetten kiadásra
  indította (tulajdonosi döntés, 2026-11-13; a megvalósítás 2026-11-10 óta így működik).
- **Stabil GPU-azonosítás:** UUID vagy PCI-cím szerint, nem a CUDA sorszáma szerint.
- **Eszközazonosító az elejétől** (tulajdonosi döntés, 2026-11-22): a `load` és a `run` üzenet
  mindig tartalmaz eszközazonosítót (`device`: `"cpu"` vagy GPU-index; protokoll 3. változat,
  `caps.devices`), és a VRAM-könyvelés **GPU-nként** vezet keretet. Egy kártyás gépen ez egyetlen
  elem. A több GPU támogatása ettől kezdve csak ütemezési szabály (melyik feladat melyik
  kártyára), nem áttérés; maga a több GPU lehetőség, nem alapkövetelmény, és későbbi kapuban jön.
- **A kijelzőt hajtó GPU** alapból nem kap AI-feladatot. A felhasználó kártyánként engedélyezheti;
  az engedély akkor is érvényes, ha van másik alkalmas kártya, de a feladatkezelő a kijelző nélküli
  kártyát választja előbb (CFA4-ADAPTIVE-CAPABILITY-001 8. fejezet, István, 2026-12-23).
- **Atomi foglalás:** egy feladat az összes szükséges erőforrást egyszerre kapja meg, vagy semmit.
  Részleges foglalással nem várakozhat („tartok és várok”), így nem alakulhat ki holtpont.
- **Modellmegtartás és kötegelés** (az ACS-ből átvéve): a betöltött modellt a worker megtartja, az
  azonos modellű, egyformán rangsorolt feladatok egymás után futnak, hogy a modell egyszer
  töltődjön be; ez nem éheztethet. Hiány esetén a legrégebben használt tétlen modell ürül először.
  Részletek: [ACS-terv](../ai/acs-adaptiv-eroforras.md) 11. pont, 4.

### 4. Feladatok és jobállapotok

**Munkafolyamat:** Elemzés → Javaslat → Előnézet → Alkalmazás. Az AI soha nem írja közvetlenül a
projektet: az eredmény új asset vagy javaslat, amelyet a felhasználó előnézetben megnéz, és az
Alkalmazás parancs tesz az idővonalra. Az Alkalmazás előtt a motor ellenőrzi, hogy a projekt
verziója azonos-e azzal, amelyre a javaslat készült. Ha közben változott, a javaslatot újra kell
számolni vagy a felhasználónak jóvá kell hagynia. Az Alkalmazás egyetlen visszavonható lépés
(Undo/Redo). A feladatsor ehhez nem nyúl ([ACS-terv](../ai/acs-adaptiv-eroforras.md) 11. pont, 2.).

**Jobállapotok:**

| Állapot | Jelentés |
|---|---|
| `scheduled` | Későbbi időpontra ütemezve (az ACS ütemezési módjai) |
| `queued` | Sorban áll |
| `preparing_model` | A modellkezelő ellenőrzi vagy előkészíti a modellt |
| `waiting_for_resources` | Az erőforrás-kezelő még nem tudja befogadni |
| `loading` | A worker tölti a modellt |
| `running` | Fut, `progress` üzenetekkel |
| `paused` | Felfüggesztve: az ellenőrzőpont mentve, az erőforrások felszabadítva; folytatható |
| `cancelling` | Megszakítás kérve, a worker még nem állt le |
| `succeeded` | Kész, az eredmény az eredménytárban |
| `failed` | Hiba (kóddal: `oom`, `invalid_input`, `model_error`, `crash`) |
| `cancelled` | Megszakítva |
| `blocked` | Nem indítható: hiányzó modell, ismeretlen licenc vagy nem teljesülő hardverigény |

A worker a kézfogásban deklarálja, hogy támogatja-e a megszakítást, az előrehaladás jelzését, az
előnézetet és a folytatást. A felület csak azt kínálja fel, amit a worker ténylegesen tud.

**Amit a felület a jobról lát** (CFA4-sdk gazdajelentés, 4. változat, 2026-11-13): az állapot mellett
a becsült időt tartományként és bizonyossággal, a futás közben eltelt és a hátralévő időt, a
tájékoztatási kategóriát, a futó végrehajtási utat (és hogy nem a referencia-út fut-e), a
rendszerosztályt, a felhasználói prioritást, valamint az indítási módot: azonnal, erőforrásra,
időpontra, időpontra és erőforrásra; időpontnál IANA-időzónával és az elmaradt indítás
szabályával (késve indul, a következő időpontra kerül, vagy a felhasználó dönt). A gépet a CFA4
nem ébreszti fel. A nevek a `cfa4-tasks` típusait követik.

**Tartós jobtár** (tulajdonosi döntés, 2026-11-07): a jobokat, az állapotnaplót, a
licencelfogadásokat, a modellrekordokat és a gyorsítótár indexét a közös CFA4 PostgreSQL-klaszter
őrzi (ugyanaz, amelyet a CFA4 BacklotHub-ADR-je bevezet), saját `tasks`, `ai` és `cache` sémában, a
`cfa4-store` crate-en át. Új adatbázismotor (redb, SQLite) nincs. Egy job egyetlen tranzakcióban
indul, futási bérlettel, így újraindítás vagy adatbázishiba után sem indulhat el kétszer. A CFA4
újraindítása után a kész eredmények megmaradnak, a félbemaradt jobok az utolsó ellenőrzőponttól
folytatódnak (ha a worker támogatja) vagy `failed` állapotba kerülnek. Ha a PostgreSQL nem fut, új
job nem indul, a vágás pedig változatlanul működik. Külső workflow-szerver (Temporal) nincs.
Részletek: [PostgreSQL-adatréteg](../ai/postgresql-adatreteg.md).

### 5. Crate-ek és rétegek

A tervezett rétegbesorolás a crate-ek létrehozásakor az `xtask layers` szabályaiba is bekerül.

| Crate | Réteg | Tartalom |
|---|---|---|
| `cfa4-ai-types` | L1 | Közös típusok: képességazonosító, alak (frame/window/clip/generative), jobállapotok, hibakódok |
| `cfa4-ai-models` | L2 | Modelltár, modellrekordok, SHA-256 ellenőrzés, deduplikáció, verziók |
| `cfa4-ai-registry` | L2 | Manifestolvasás, sémaellenőrzés, hardver szerinti szűrés, útválasztás |
| `cfa4-store` | L5 | PostgreSQL-kapcsolatkészlet, migrációk, típusos lekérdezések; L5, mert socketes OS-I/O (Unix-socket a PostgreSQL-folyamathoz) |
| `cfa4-tasks` | L2 | Nem AI-s, közös CFA4-crate (tulajdonosi döntés, 2026-11-07): erőforrás-kezelő (az ACS hardverfelmérése az `accel` crate-re építve az AI-repóban, a CFA4 főágban a `cfa4-route` felmérésére, foglalás, futásidejű figyelés), feladatsor, ütemező, tartós jobtár (a `cfa4-store`-on át); felület nélkül |
| `cfa4-ai-jobs` | L2 | AI-feladatgráf, VRAM-igény, gyorsítótár-kulcs; a `cfa4-tasks` kliense |
| `cfa4-ai-workers` | L3 | Worker-folyamatok indítása, felügyelete és újraindítása, az IPC kliensoldala |
| `ai.*` parancsok | L4 | A `crates/engine` parancsregiszterében, nem a `ui-egui`-ban |

Az AI-panel csak a Qt 6 felületbe kerül, mert az egui kivezetés alatt áll. A beállítási
panelek a manifest JSON Schemájából generált natív Qt-vezérlők. Összetett szerkesztéshez
beágyazott QtWebEngine ablak is használható, ennek feltételei: csak helyi fájlok, QWebChannel,
és tilos a távoli navigáció. Az idővonalra csak a kész kép vagy videó kerül, az Alkalmazás
paranccsal.

### 6. Futtatókörnyezetek sorrendje

**Az első kör egyetlen futtatókörnyezet: ONNX Runtime, külön Rust worker-folyamatban**
(tulajdonosi döntés, 2026-10-30). Ezzel a csővezetéket igazoljuk (worker, protokoll, jobállapotok,
Előnézet és Alkalmazás, Undo) úgy, hogy egyszerre csak egy futtató romolhat el. Ez csak az első
lépcső, nem a végleges kör: a 200 típusból 25 fut tisztán ONNX-szel, 104-hez PyTorch, 28-hoz
helyi LLM kell. A többi futtató a későbbi kapukban jön, ugyanarra a protokollra.

**Tulajdonosi pontosítás (István, 2026-11-01): az ONNX nem kötelező.** Amihez nincs megfelelő
ONNX-modell, ahhoz más megoldást keresünk (candle, a közös PyTorch-környezet vagy más futtató); a
futtatót képességenként választjuk. Az első kör sorrendje a csővezeték igazolására megmarad, de
egy képesség nem esik ki azért, mert nincs ONNX-változata. A tiszta licencű tanítóadat
követelménye ettől független: a futtató cseréje nem oldja meg.

1. **ONNX Runtime** (F2–F4): futtatókörnyezetek (EP) közül az első körben a CUDA és a CPU. Ez az út
   a gyártófüggetlen funkcióké, például a SAM2-é (Kdenlive-paritás K4). Mivel natív könyvtár,
   előfeltétele az FFI-kivétel elvét rögzítő ADR (az [ADR 0003](ADR-0003-aswf-and-conversion-sources.md)
   A2 pontja szerint, még nincs száma).
2. **candle** (F5): a CFA4 folyamatán belül. Ezt használja már a `speech` (Whisper) és a `tts`
   (Kokoro).
3. **Egyetlen közös PyTorch-környezet** (F6), uv-vel rögzítve, egy CUDA 12.x-szel. Nincs
   modellenkénti venv, és nincs Kdenlive-stílusú CUDA-verziónkénti requirements-fájl. Külön
   környezetet csak írásos indoklással kaphat egy modell, és az is a közös modelltárat használja.

Az FFmpeg és az MLT marad, nem töröljük őket: az FFmpeg tesztorákulum (és a tervezett
`cfa4-ffmpeg` háttér a `cfa4-route` mögött), a `melt` szintén csak teszt. Egyikük sem az
AI-réteg motorja.

### 7. Worker-protokoll

- **Folyamatmodell:** minden worker külön folyamat, a Rust oldal felügyeli, összeomlása
  hibaüzenet és nem a CFA4 összeomlása.
- **Csatorna:** verziózott JSON-lines egy 0700-as jogú könyvtárban lévő Unix socketen. A
  hitelesítés nélküli 127.0.0.1-es vezérlőcsatornát (`docs/control-protocol.md`) nem használjuk erre.
- **Adatátadás:** az első körben csak asset- és fájlhivatkozással. Az osztott memória a
  protokollban megmarad, de csak mérés után kapcsoljuk be; a CUDA IPC későbbi kapu.
- **Kézfogás:** `hello`/`caps`, benne a protokollverzió, a képességek, a korlátok és a támogatott
  műveletek (megszakítás, előrehaladás, előnézet, folytatás).
- **Üzenetek:** `load`, `run`, `cancel`, `unload`, `progress`, `result`, `stats` és `error`.
  Az `error` kódjai: `oom`, `invalid_input`, `model_error`, `crash`.
- **Eszköz:** a `load` és a `run` megnevezi (`"cpu"` vagy GPU), az erőforrás-kezelő döntése szerint.
- **Kódolás:** MessagePackre csak akkor váltunk, ha a mérések ezt indokolják.

**A protokoll leírása, a manifest JSON Schemája és a worker SDK külön repóban készül**
([CFA4-sdk](https://github.com/ubuntuokos/CFA4-sdk)),
megengedő licenccel (MIT OR Apache-2.0, frissen írt kóddal), hogy bárki, más licenccel is írhasson
workert. A CFA4 maga nem szállít zárt vagy fizetős workert (8. pont). A CFA4 ebben a repóban csak
fogyasztja a sémát. A jobállapotok, a becslések és az ütemezés (gazdajelentés 4. változat), valamint
a licencmezők, a végrehajtási utak és az arany kimenetes ellenőrzés (manifest 7. változat) az SDK sémáiban vannak.

### 8. Licenc; nincs fizetős rész

- Az alapprogram és minden itteni crate GPL-3.0-or-later. AGPL és GPL-2.0-only kód nem kerülhet be
  az alapprogramba és a crate-ekbe.
- **AGPL-3.0 választható workerként** (tulajdonosi döntés, 2026-11-22; feloldja az általános
  AGPL-tilalmat, mert 2026-11-08 óta nincs fizetős vagy zárt rész): AGPL-es kód és modell (pl.
  Ultralytics YOLO) ugyanúgy futhat, mint a lenti nem kereskedelmi kód: külön letöltött, külön,
  homokozós folyamatban futó, választható workerként, soha nem alapértelmezésként, soha nem a CFA4
  folyamatában és nem átmásolva a CFA4 kódjába. Az AGPL-t a jegyzék annál a komponensnél rögzíti,
  amelyre vonatkozik (lásd a négy licencmezőt alább): AGPL-es kódnál `code`, AGPL-es könyvtárnál
  `dependencies`, AGPL-es modellsúlynál `weights` (pl. MIT-licencű worker AGPL-es súllyal: `code`
  és `dependencies` = MIT, `weights` = AGPL-3.0). Az AGPL-es kód, valamint minden AGPL-es modell- vagy adatkészlet-komponens
  megfelelő forrása vele együtt elérhető (AGPL-3.0 13. pont), és a felület megnevezi a
  licencet. Egy AGPL-es worker mellé is kell gyártófüggetlen, nyílt licencű alapértelmezés, ahol a
  funkció alapfunkció.
- **A licenc négy külön mező** a manifestben (v3), mindegyik SPDX-azonosítóval és a kereskedelmi
  használat jelzésével: `code` (a worker kódja), `dependencies` (a futtató és a könyvtárak),
  `weights` (a modell súlyai), `dataset` (a tanítóadat, ha ismert). Egyetlen „kereskedelmi” igen/nem
  nem elég, mert a kód és a súly licence gyakran eltér. Ismeretlen `code` vagy `dependencies` mező blokkol; a `weights` és a `dataset` rész a felhasználó felelőssége, egyszeri elfogadással (2. pont).
- **Nincs fizetős rész** (tulajdonosi döntés, 2026-11-08; felváltja a 2026-10-30-i és
  2026-11-07-i fizetős/zárt workeres döntéseket): a CFA4 nem szállít fizetős vagy zárt workert, és
  sehol nincs licenckulcs, használati vagy időtartam-korlát, felbontáskorlát vagy vízjel. Minden
  képesség ingyenes; a határ a kártya VRAM-ja. A fejlesztés önkéntes adománnyal támogatható, ami
  semmit nem nyit meg. A korábbi 2K-s ingyenes határ, a CFA-logós vízjel és az „export utáni
  lépés” ezzel megszűnt (a CFA4-sdk protokolljából is kikerül). Az alapprogram képességeit nem
  csonkítjuk.

- **Nem kereskedelmi licencű kód választható workerként** (tulajdonosi döntés, 2026-11-08,
  egyenként): a GPL-es magba és a CFA4-gyel szállított workerekbe nem kerül, de külön letöltött,
  külön folyamatban futó workerként választható, ha a felhasználó letöltéskor elfogadja a
  feltételeit; a felület minden használatnál jelzi, hogy kereskedelmi célra nem használható.
  Engedélyezve: **ProPainter** (S-Lab License 1.0; objektumeltávolítás), **RVRT/VRT** (CC BY-NC
  4.0; felskálázás, alacsony prioritás), **instant-ngp** (NVIDIA nem kereskedelmi licenc, csak
  CUDA). Nem engedélyezve: Wav2Lip (elavult, visszaélési kockázat), Inria Gaussian Splatting
  (helyette a gsplat, Apache-2.0). Új nem kereskedelmi kód csak külön tulajdonosi döntéssel jöhet.
- **Gyártóspecifikus választható worker** (tulajdonosi döntés, 2026-11-08): egy csak CUDA-n futó
  választható worker telepíthető; AMD-n ROCm-mel futhat, ahol működik, és ahol a gép nem
  kompatibilis, a funkció nem jelenik meg. A követelményeket a CFA4 leírása funkciónként
  felsorolja. A VISION 4. pontja szerinti gyártófüggetlen pár (például a nerfstudio az
  instant-ngp mellett) továbbra is kell.

### 9. Hardverminimum és tesztelés

- **Működési minimum** (alsó határ, nem felső; a tulajdonos 2026-10-30-án megerősítette, a RAM-ot
  2026-11-07-én módosította): Linux, NVIDIA Ampere 12 GB (RTX 3060 12 GB), CUDA 12.x-es illesztő,
  **legalább 16 GB RAM, ajánlott 32 GB**, 8 mag AVX2-vel, 150 GB NVMe. 12 GB-nál kisebb GPU-val és
  16 GB RAM alatt helyi AI-val nem lehet rendesen dolgozni (a tulajdonos tapasztalata), ezért ez az
  alsó határ: alatta az AI-funkciók nem támogatottak, a CFA4 többi része fut. 8 GB-os profil nincs.
- **Teljesítményígéret:** minden funkciónak 2K-ban (DCI 2K, 2048×1080) működnie kell az
  ajánlott (32 GB-os) gépen (tulajdonosi döntés, 2026-10-30). Ez teljesítménycél, nem korlát: a
  felbontásnak nincs felső határa, azt csak a kártya VRAM-ja szabja meg. A 16 GB-os minimumgépen minden
  funkciónak le kell futnia, lassabban is, összeomlás és a rendszer lefagyása nélkül.
- **Nagyobb gépek:** a nagyobb VRAM nagyobb modelleket és több funkciót nyit meg, a több GPU
  pedig lehetőség, nem követelmény (a 3. pont eszközazonosítója és GPU-nkénti könyvelése miatt
  később csak ütemezési szabály).
- **Gyártók:** első körben NVIDIA, utána 12 GB-os AMD és Intel kártyák az ONNX úton.
- **Eredményhelyesség** (ACS 13.5, 2026-11-13): a referencia-út állítja elő az arany kimeneteket; minden
  más út (például fp16 vagy CPU-s kiürítés) ugyanazokat az eseteket futtatja, és a legrosszabb
  eltérése a manifest 7. változatában (`validated.golden`) rögzül. Ha ez a tűrésen kívül esik, az
  utat a tervező elutasítja (`cfa4-tasks`, `Tolerance::admits`). Determinisztikus referencia-útnál
  az ismételt futás bitre azonos.
- **Minimumtesztek:** a [`scripts/dev/run-minspec.sh`](../../scripts/dev/run-minspec.sh)
  alatt futnak, két profillal: `CFA4_PROFILE=ajanlott` (alap, 32 GB RAM) és `CFA4_PROFILE=minimum`
  (16 GB RAM); mindkettő swap nélkül, 8 CPU-val és egyetlen referencia-GPU-val, mert a fejlesztőgép
  512 GB-os RAM-ja elfedné a memórianyomásból eredő hibákat. A burkoló szabályait a
  `scripts/ci/test-run-minspec.sh` ellenőrzi GPU nélkül, a gyors CI-kapuban.

### 10. Végrehajtási modell, színkezelés, gyorsítótár, idő, távoli futtatás

A kritikai értékelés (2026-11-22) kilenc hiányát a tulajdonos elfogadta; az alábbiak pótolják
azokat. A már meglévő szabályok (folyamatelkülönítés, megszakítás és előrehaladás, modelltöltés és
licenc, csak Linux) a 7., 2., 8. és 9. pontban vannak, itt nem ismétlődnek.

**Klip- és képkockaszintű futtatás.** A manifest `scope` mezője (`frame`, `window`, `clip`,
`generative`) dönti el, hol fut a node. A klipszintű elemzés (követés, optikai flow, mélység,
maszksorozat, igazítás) egyszer fut, és **eszközt (asset) állít elő**: a render ezt csak olvassa,
nem futtat modellt képkockánként. A render így determinisztikus és gyors, az elemzés pedig
megszakítható és újrafelhasználható. Az időbeli konzisztencia a node tulajdonsága (`window`),
az optikai flow és a követés közönséges képesség, nem külön réteg.

**Adattípus és színkezelés.** A modellek többnyire 8 bites sRGB-t várnak, a szerkesztő lineáris
lebegőpontosban dolgozik. A konverziót a médiahíd végzi, kifejezetten, a port `color` és `format`
mezője alapján (`srgb`, `linear-srgb`, `rec709`, `rec2020-pq`, …; `rgb8`, `rgb16f`, `rgba32f`, …).
A worker sosem találgat: amit a port nem deklarál, azt a híd elutasítja. A HDR-tartalom a
modell tartományán kívül eső értékeknél a manifest szerint vagy csonkolódik, vagy a node nem
érhető el rajta, és a felület ezt megmondja; csendes csonkolás nincs.

**Gyorsítótárkulcs és érvénytelenítés.** A kulcs tartalomalapú: a bemenet tartalmának hash-e
(képkockánként vagy klipre), a modell hash-e és revíziója a manifest `[[weights]]` részéből, a
paraméterek kanonikus alakja, a worker és a protokoll verziója, valamint a pontosság (`fp32`,
`fp16`). Bármelyik változik, új kulcs lesz, a régi bejegyzés kiürítésre jelölt; időbélyeg vagy
útvonal nem része a kulcsnak. Az index a `cache` sémában van (4. pont), a tartalom a tartalom
szerint címzett tárolóban.

**Idő.** Minden időpont `Tick` (254 016 000 000/s), nem lebegőpontos másodperc. Változó
képkockasebességű forrásnál a médiahíd a forrás időbélyegeit adja át, a gyorsítótár a `Tick`-et
indexeli, nem a képkocka sorszámát. A hang és a kép szinkronját a híd őrzi; az elemzési eszköz
a forrás időtengelyén készül, a render képezi le a sorozatra.

**Távoli futtató.** A worker-protokoll hálózatfüggetlen (7. pont: üzenetek és megosztott
memóriára hivatkozó pufferek), ezért később távoli worker is csatlakoztatható egy átviteli
réteggel, a helyi Unix-csatorna cseréjével. Ez ebben az ADR-ben nem feladat; ha kell, saját
ADR-t kap (lásd az Elvetett alternatívák közt a felhős AI-t).

**Elfogadott egyszerűsítések (2026-11-22).**

- Öt komponens, tiszta határokkal; a nyolc elem (fent) ezek szerepeit jelenti, nem külön
  szolgáltatásokat.
- Az MVP: ONNX Runtime és Python-worker. A TensorRT az ORT TensorRT-szolgáltatóján át, a Candle
  később és opcionálisan jön.
- Funkciónkénti aranytesztek és futásidejű alapellenőrzés (NaN, üres maszk, hossz), nem külön
  általános minőségi réteg.
- Egyszerű előbeállítások (előnézet, normál, végleges) és egyetlen GPU az első körben.

### 11. ComfyUI-szerű kezelhetőség és a CFA4 által kezelt ComfyUI-worker

A tulajdonos 2026-11-22-én döntött: a ComfyUI ma már alig kihagyható, ezért a CFA4 AI-rétegének
kezelhetősége nagy mértékben egyezzen a ComfyUI-éval, és a felhasználónak ne kelljen külön
alkalmazást telepítenie.

- **Saját node-gráf.** A manifest típusos portjaiból (`frame`, `mask`, `audio`, `flow`, …) node
  lesz; a gráf JSON-ban menthető, megosztható és verziózható. Új node = manifest + worker,
  közösségi csomagként is. A gráfot a feladattervező (3. elem) hajtja végre, a 10. pont szerinti
  klip- és képkockaszintű szabályokkal.
- **ComfyUI mint worker, a CFA4 kezeli.** A ComfyUI a protokollon át, külön folyamatként fut,
  ugyanúgy, mint bármely worker; a gráfok közé ComfyUI-workflow importálható (API-formátum),
  amelynek node-jait a worker képességként jelenti.
- **Telepítés jóváhagyással.** A CFA4 a felhasználó egyszeri jóváhagyása után maga telepíti a
  ComfyUI-t a saját, felügyelt könyvtárába (`uv` által rögzített környezet, rögzített
  ComfyUI-verzió és -csomagsor, a közös CUDA 12.x-hez illesztve). A jóváhagyó ablak mutatja a
  forrást, a verziót, a méretet és a licencet (ComfyUI: GPL-3.0). A CFA4 nem terjeszti a
  ComfyUI-t, a letöltés a hivatalos forrásból, hash-ellenőrzéssel történik.
- **Félrekonfigurálás kizárva.** A beállítást a CFA4 állítja elő és tartja karban, a felhasználó
  nem szerkeszti: a modellútvonalak a közös modelltárra mutatnak, a hallgatózás csak a
  helyi hurokcímen, véletlen porton és tokennel történik, a VRAM-ot az erőforrás-kezelő osztja.
  Állapotellenőrzés, javítás és újratelepítés parancs (`ai.comfy.repair`) van; eltérést a CFA4
  visszaállítja.
- **Egyedi node-ok.** Csak a CFA4 által rögzített, hash-ellenőrzött listáról telepíthetők;
  tetszőleges node telepítése külön, figyelmeztetett lépés, a felhasználó felelősségére.
- **Modellek.** Az általános szabály él: a CFA4 modellt nem terjeszt, a felhasználó tölti le, a
  licencfeltételek elfogadása után.
- **Nyitott részlet:** a ComfyUI HTTP/WebSocket-kapcsolata eltér a 7. pont Unix-csatornájától;
  egy illesztő worker fordítja le, és kivételként helyi hurokcímet használ. Ezt az illesztő
  kapuban (F-szakasz) kell lezárni.

## Elvetett alternatívák

- **ComfyUI mint a CFA4 futtatómotorja** (a 11. pont szerinti kezelt worker nem ez): sok egymásnak ellentmondó függőséget hoz, és nem
  ütemezhető a CFA4 parancsmotorján keresztül.
- **Modellenkénti Python-környezet vagy CUDA-verzió:** ez a „38 féle CUDA” helyzet.
- **AI-hívás közvetlenül a felületből:** megkerülné a parancsmotort, a visszavonást és a naplót.
- **Felhős AI alapértelmezésként:** ellentmond a helyi alapelvnek. A távoli futtatás később
  jöhet, saját ADR-rel.
- **Python a CFA4 folyamatán belül:** egy modellhiba a szerkesztőt is magával vinné.
- **Temporal mint workflow-motor** (CFA3): külön szerver, egy helyi szerkesztőhöz túl nehéz.
- **redb vagy SQLite mint jobtár** (az ADR korábbi változata, 2026-11-07-ig): a CFA4-ben már elfogadott
  PostgreSQL mellett második adatbázismotor lenne; a feladatsor, az AI és a BacklotHub egy klaszteren osztozik.
- **Az FA3 bizonyíték- és kapurendszere** (receipt-ek, kanonikus JSON-szabályok): a CFA4-ben a
  tesztek és a minimumtesztek a bizonyíték.
- **8 GB-os alapprofil** (PLAN-001): a tulajdonos a 12 GB-os minimum mellett döntött.

## Szakaszok (F0–F6 kapuk)

A hónapok helyett kapuk vannak: a következő kapu csak akkor nyílik, ha az előző kilépési
feltételei teljesültek. Minden kapu végén legyen valami, ami ellenőrizhetően működik.

**Elnevezés** (tulajdonosi döntés, 2026-11-07): más dokumentumban és commitban ezek a kapuk
**AI-F0…AI-F6** néven szerepelnek; az adaptív erőforrás-kezelés fázisai **ACS-0…ACS-7**, a saját
modellképzésé **TR-F0…TR-F10**, a PostgreSQL-adatrétegé **PG-0…PG-4**. A sémabeli állapotnevek
nem változnak (a séma szerződés); a felület mutathatja a magyar elnevezéseket.

**F0 – Előfeltétel.** A teljes Qt 6 átállás kész és az egui kikerült
([ADR F8](ADR-F8-QT6-RUST-ENGINE-2026-10-23.md)); az átállás 2026-10-25-én kb. 65%-on állt.
Addig ebben a repóban **nem indul AI-crate**, és nem kerül `ai.*` parancs a motorba. Az átállás
alatt is folytatható, mert nem érinti a felületet:

- dokumentáció: ez az ADR, a [besorolási táblák](../ai/README.md), a Kdenlive-terv 11.3 pontja, a
  [PostgreSQL-adatréteg](../ai/postgresql-adatreteg.md) terve (PG-0);
- a minimumteszt-burkoló (`scripts/dev/run-minspec.sh`) és a tesztje;
- a worker-protokoll, a sémák (jobállapotok, manifest v3) és a `cfa4-ai-protocol` crate a külön
  [CFA4-sdk](https://github.com/ubuntuokos/CFA4-sdk) repóban (MIT OR Apache-2.0);
- a K2 (Whisper bekapcsolása), mert kész kód, és a [Kdenlive-terv](../kdenlive-parity.md)
  szerint független;
- a nyelvalkotó mag (`crates/conlang`), mert nem AI, nem GPU és nem felület;
- az ACS felület nélküli része (ACS-1…ACS-4: hardverfelmérés, futásidejű figyelés, végrehajtási
  terv, feladatsor és ütemező a `cfa4-tasks` crate-ben), mert nem AI és nem felület (tulajdonosi
  döntés, 2026-11-07). A Kimi K3 (kimi-k3-in-c, Apache-2.0, C99) fogalmait Rustban írjuk meg ebbe
  a közös infrastruktúrába; C-kód a CFA4 folyamatába nem kerül. Külön workerként, helyi LLM-hez
  csak későbbi, külön döntéssel jöhet. Terv és állapot:
  [ACS-terv](../ai/acs-adaptiv-eroforras.md); az ACS-1…ACS-4 kész (2026-11-09…12), az ACS-5 panelje és motorja kész, az ACS-6 és az ACS-7 folyamatban; az ACS-8 (2026-11-22) a lenti négy átvezetést hozza az ACS-be.

*Kilépés:* az egui nincs a buildben, a Qt 6 shell a valódi motorral dolgozik.

**F1 – Alaptípusok, modellkezelő és adattár.** `cfa4-ai-types`, `cfa4-ai-models`, `cfa4-ai-registry`, a
`cfa4-ai-protocol` bekötése, és a `cfa4-store` (PostgreSQL-adatréteg PG-1: kapcsolat, migráció,
hibakezelés). *Kilépés:* a migráció oda-vissza fut; hiányzó vagy leállt PostgreSQL-re kezelhető
hibát ad, pánik nélkül; a jegyzék beolvassa a manifesteket és a referenciagépen
helyesen szűr; a modellkezelő hash-t ellenőriz, deduplikál, és a hiányzó vagy ismeretlen licencű
modellt `blocked`-ként jelzi; a jegyzék futtatás nélkül is megmondja, mi futna és miért (vagy miért
nem), és a felület ezt mutatja; minden hibás bemenetre hibát ad, pánik nélkül.

**F2 – Jobok, erőforrás-kezelő, ONNX worker.** `cfa4-ai-jobs` (erőforrás-kezelő, tartós jobtár),
a PostgreSQL-adatréteg PG-2 (`tasks` séma: indítás, bérlet, ütemezés, kimenőtár) és PG-3 (`ai` és
`cache` séma) fázisa, `cfa4-ai-workers`, az ONNX Runtime worker egy egyszerű tesztmodellel.
*Kilépés:* a `run-minspec.sh` alatt a job végigmegy az összes állapoton, és minden állapotváltás
az adatbázisba kerül; a worker összeomlása, a megszakítás, az OOM, a CFA4 újraindítása és az
adatbázis kiesése tesztelten kezelt; a folyamat leölése az indítási tranzakció bármely pontján
után a job legfeljebb egyszer fut.

**F3 – Első képesség: angol felirat-időzítés.** Szöveg–hang illesztés (CTC-alapú kényszerített
illesztés) a `facebook/wav2vec2-base-960h` modellel ONNX-en, a teljes Elemzés → Javaslat →
Előnézet → Alkalmazás lánccal, projektverzió-ellenőrzéssel, Undo/Redo-val és Qt 6 panellel. A
tulajdonos választotta (István, 2026-11-02), mert mind a négy licencrésze tiszta (Apache-2.0 súly,
LibriSpeech CC BY 4.0), tanítás nélkül; részletek: [modellválasztás](../ai/modellvalasztas-091.md)
3. pont. *Kilépés:* egy angol beszédes klip és a hozzá adott szöveg (sima szöveg vagy SRT)
alapján időzített feliratsáv kerül az idővonalra a referenciakártyán, a minimumkorlátok alatt; a
klip változatlan, az Undo a sávot visszaveszi, és a mérés teljesíti a modellválasztás
4. pontjának küszöbeit. A #91 videó-felskálázás (Real-ESRGAN, a felhasználó tölti le) későbbi
kapuban jön; hozzá nem tanítunk saját modellt (tulajdonosi döntés, 2026-11-07).

**F4 – Többi ONNX-képesség.** Zajszűrés, képkocka-interpoláció és a többi tisztán ONNX-es
képjavító (a 25-ből), a magyar felirat-időzítés az NVIDIA Parakeet TDT 0.6B v3 modellel (ONNX-export,
a felhasználó tölti le; az F3 illesztő- és feliratsáv-kódjára épül, tulajdonosi döntés, 2026-11-07;
[modellválasztás](../ai/modellvalasztas-091.md) 5. pont), valamint a SAM2-alapú maszkolás és háttéreltávolítás (K4), és a Media Intelligence
médiaindexe (PostgreSQL-adatréteg PG-4: `mi` séma, pgvector) az első kép- és szövegbeágyazó képességgel.

**F5 – candle.** Átirat és szövegalapú vágás a meglévő `transcript.generate` funkcióval
(K2, G19), az átiratok kereshetővé tétele a Media Intelligence indexében, beszédszintézis (`cfa4-tts`), hangfunkciók.

**V1-B – Beszédérzékelés Silero VAD-del** (tulajdonosi döntés, 2026-11-21: az elkészítendő alkalmazások
közé került; a Shotcut-képességterv adta át, lásd lent). A CFA4 Venturi-egyeztetésének
[V1](https://github.com/ubuntuokos/CinemaFundArchitecture4/blob/main/docs/venturi-parity.md) teendője
(`vad::silero` a `crates/speech`-ben, `audio.detectSpeech`, `clip.removeSilence`, Whisper-előszűrő) az
MI-réteg tagja, ezért az F5 kapuban épül, tract-on (Rust) vagy az ONNX-workeren. A V1-B a V1 modelles fele; a V1-A (energiaalapú, nem MI) a
CinemaFundArchitecture4 #1482 PR-jében van (`CFA4-V1-SILENCE-REMOVAL-001`), és a V1-B arra épül. Az elfogadási
feltételek a
[CFA4-SHOTCUT-CAPABILITY-ADAPTATION-001](https://github.com/ubuntuokos/CinemaFundArchitecture4/blob/main/https://github.com/ubuntuokos/CFA4-Plans/blob/main/CFA4-SHOTCUT-CAPABILITY-ADAPTATION-001.md)
5.2 pontjából jönnek: régióelőnézet és marker, szerkeszthető kijelölés törlés előtt, kötegelt
elemzés, opcionális ripple és nem romboló mód, valamint a `v1_silence_removal_acceptance` teszt. A
modellt a CFA4 **nem terjeszti és nem ágyazza a binárisba** (a V1 eredeti „binárisba ágyazva”
szövege emiatt módosul): a felhasználó az első használatkor, a licenc (MIT) megmutatása és egyszeri
elfogadása után maga tölti le a Silero VAD ONNX-modellt a forrásából, a közös modelltárba; hash-ellenőrzés
és `.attribution` a megszokott módon. Saját tanítású modell nincs. Függőség: ugyanaz az ONNX/tract
verem, nem külön CUDA (a modell kicsi, CPU-n is fut).

**F6 – PyTorch és LLM.** A közös PyTorch-worker és a generatív családok (M1 videódiffúzió és a
többi) a VRAM-szintek szerint, a helyi LLM-es funkciók. A helyi LLM méretét (kis vagy nagy modell)
kérésenként egy kis ONNX-es szövegbeágyazó és pontozó választja, nem LLM-prompt; ez a meglévő
ONNX-workeren fut (ötlet: [weave-os/router](https://github.com/weave-os/router), Apache-2.0, csak a módszer).

**Az AI-réteg lezárásának külön feltétele: V1-B** (István, 2026-11-21, a CFA4 `CFA4-V1-SILENCE-REMOVAL-001` terv 12. pontja). Az AI-réteg addig nem tekinthető lezártnak, amíg a V1-B (Silero VAD) nincs kész; a V1-B az AI-réteg üzembe helyezése után indul, külön indítási engedéllyel. Kész, ha: a `detector: "silero"` kiválasztható és ugyanazt a régióképző lépést használja, mint az energiaalapú V1-A; a modellt a felhasználó tölti le a licenc elfogadása után (nincs modellfájl a repóban vagy a binárisban); a VAD-határok ±1 ablakon (32 ms) belül vannak CPU-n; a `v1_silence_removal_acceptance` mindhárom ellenőrzése a `silero` észlelővel is zöld; a Qt6 párbeszéd a „Speech model” értéket is kínálja; a Whisper-előszűrő külön tételként kész vagy a tulajdonos kiveszi.

**Saját tanítású modellek** csak a CFA4 alkalmazásban lesznek, külön tervben:
[CFA4-AI-MODEL-TRAINING-001](https://github.com/ubuntuokos/CinemaFundArchitecture4/blob/main/https://github.com/ubuntuokos/CFA4-Plans/blob/main/CFA4-AI_modules/docs/plans/CFA4-AI-MODEL-TRAINING-001.md)
(tervezet, implementáció nincs engedélyezve; tulajdonosi döntések 2026-11-07). Ez a réteg csak
alapot ad hozzá: a tanított modell és adapter a `cfa4-ai-models` nyilvántartásába kerül, a
tanítási feladat a közös feladatsorban fut (`tasks` séma, új `train` séma), a Python tanító worker
az F6 közös PyTorch-környezetét bővíti, és az alsó határ (12 GB VRAM, 16 GB RAM) a tanításra is
érvényes. A tanítás kapui (TR-F0…TR-F10) az F1, F2 és F6 kapura épülnek.

**Az első körön kívül** (saját döntéssel, későbbi kapuban): a ComfyUI-worker és -workflow-import (11. pont, a döntés megvan, a kapu később), több GPU, AMD és Intel, TensorRT, CUDA IPC, osztott memória
bekapcsolása, felhős futtatás.

A [besorolási táblák](../ai/README.md) „Fázis” oszlopa még a régi havi sorszámokat tartalmazza;
a kaput a futtató határozza meg: ONNX → F3/F4, candle → F5, PyTorch és helyi LLM → F6.

## Lezárt kérdések (tulajdonosi döntések, 2026-11-07)

- **Ingyenes:** ~~fizetős zárt worker 2K fölötti vízjellel~~ (felváltva 2026-11-08): minden
  funkció ingyenes, korlát és vízjel nélkül; nincs fizetős rész, a CFA4 önkéntes adománnyal
  támogatható (8. pont).
- **Arccsere (38. típus):** projektenként kötelező nyilatkozat arról, hogy az ábrázolt személy
  hozzájárult. Az exportban mindig ott van a nem kikapcsolható „AI által módosított” jelölés és a
  hozzá tartozó metaadat (EU AI-rendelet, 50. cikk: mélyhamisítás jelölése).
- **SeamlessM4T v2:** a licencszabály szerint (2. pont) nem blokkol; választható modell marad,
  amelyet a felhasználó tölt le. Az alapértelmezett szövegfordító a MADLAD-400 (Apache-2.0).

## Lezárt kérdések (tulajdonosi döntések, 2026-11-22)

- **A kritikai értékelés javaslatai:** a „Túlméretezett” egyszerűsítések és a „Hiányzik” pótlások
  elfogadva (10. pont); a tulajdonos a tervet jóváhagyta és véglegesítette.
- **ComfyUI:** saját node-gráf ComfyUI-szerű kezeléssel, és a CFA4 által, egyszeri jóváhagyás után
  telepített és karbantartott ComfyUI-worker, hogy a felhasználónak ne kelljen külön alkalmazást
  telepítenie és ne tudja félrekonfigurálni (11. pont).
- **Kereskedelmi korlátok:** nincs kereskedelmi változat, ezért a kereskedelmi miatt kitalált
  korlátok mind törölve (8. pont). A `watermarked` jelző (AI-módosított jelölés) és a modellek
  licencfigyelmeztetése marad.
