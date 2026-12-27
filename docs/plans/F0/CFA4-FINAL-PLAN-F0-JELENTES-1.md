# CFA4-FINAL-PLAN – F0 jelentés, 1. rész (jóváhagyásra, NEM PR)

**Állapot:** vázlat jóváhagyásra (R1.14a: jelentés először csak md-fájl). **Az F0 még nem zárható** (lásd 6. szakasz).
**Dátum:** 2026-12-05. **Tároló:** `ubuntuokos/CFA4-editor`, `main` @ `5502b57` (shallow klón). Indítás: István, 2026-12-05 („kezdheted a fejlesztést”).
**Mélység:** ez a rész az (a) pont **kódszintű leltára fájl- és kulcsszó-szinten** (könyvtárlista, `Cargo.lock`, README-k, tervfejlécek, célzott keresés). Egyik modul forrását sem olvastam végig; ahol „kód” szerepel, ott a modul létezése és a README/leírás igazolt, a viselkedése nem.

## 1. (a) Capability Gap Matrix – a terv 4. szakaszának függőségei

Státusz: **KÓD** = a tárolóban van crate/modul; **TERV** = jóváhagyott terv van, kód nincs; **NINCS** = sem kód, sem terv nem található.

| Függőség | Státusz | Bizonyíték | Következmény a tervre |
|---|---|---|---|
| PG-meghajtó, `cfa4-store` | **KÓD** | `crates/store`; `tokio-postgres` 0.7.18 + `deadpool-postgres`; PG18, Unix-socket, migrációk komponensenként (`cfa4_store.migration`), `cfa4-db-setup` | A „létezik-e a PG-meghajtó” kérdés igen. A `story`/`agent` séma új migrációs komponensként illeszthető (H-9 jegy kell). |
| `tasks` séma, ütemező | **KÓD** | `crates/tasks`, `crates/store/src/tasks*.rs`: `tasks.task/transition/outbox/schedule/checkpoint`, `SKIP LOCKED` lépés, `MemoryTaskStore` | S2 ütemezője erre épít; nincs új sor. |
| `ai` séma / modellnyilvántartás | **KÓD** | `crates/store/src/ai.rs`: `ai.job`, `ai.model`, `ai.model_use` (PG-3) | Egyetlen modell-nyilvántartás: nem építünk másikat. |
| `cache` séma | **KÓD** | `crates/store` README (`CacheIndex`) | S3 artefaktum-tároló tartalomcímzett gyorsítótára erre. |
| Media Intelligence | **KÓD (részben)** | `crates/mi` (hash, időhorgony, provenance; DB nélkül), `mi` séma `MiStore` v1 | A MI további fázisai (transzkript, objektumok) a MI gazdájáé; F11/F12 csak a kész részre építhet. |
| `cfa4_audit` | **KÓD** | `crates/audit` (JCS-kanonizálás + hash, AU-1), `python/cfa4_audit` | Az auditköteles műveletek erre; DB-s napló a store-tól függ (nem ellenőriztem, milyen fázisig kész). |
| Event Fabric | **TERV + részleges kód** | terv: `CFA4-EVENT-FABRIC-001-1.0*`; kód: csak a `tasks.outbox` Canonical Envelope-ok (`cfa4.execution.job.*`) | **Nincs** `async-nats`/Valkey függőség a `Cargo.lock`-ban és nincs JetStream-kliens: a kimenő doboz van meg, a busz nincs. Az F9 eseményszerződése az outboxra írható, közvetlen buszelérést nem feltételezhet. |
| Skill Registry | **KÓD (csak QA-oldal)** | `python/cfa4_devtools/skillqa/registry.py`: fájlalapú, tartalomcímzett, soha nem futtatható, hozzáfűzős állapotnapló (SKILLEVALUATOR D1) | Ez a fejlesztői minőségbiztosítás, **nem** futásidejű ügynök-skill-registry. Az S2 skill-regisztere új; a skillqa állapotnaplóját mintának vehetjük. |
| Agent Runtime | **NINCS** | nincs crate vagy modul; `docs/agents.md` csak a CFA4 *meghajtását* írja le (MCP) | S2 teljesen új építés. Ez a legnagyobb rés. |
| MCP-felület | **KÓD** | `cfa4-cli mcp` (headless és bridge), `crates/automation` | A terv MCP-szabályai (W-szakasz) erre az egy felületre kerülnek. |
| Atomikus, revízióhoz kötött szerkesztési terv (E1) | **TERV, kód nem igazolt** | `docs/open-editors-parity.md` E1 (P1, 25–40 óra); a motorban csak `s.revision` számláló és `ProjectChanged{revision}` esemény látszik | S1 = E1; az F4 az E1-re vár (H-16). A revíziószámláló létezik, a *terv-alapú atomikus alkalmazás* nem igazolt. |
| Timeline Adapter pontok | **KÓD (kerete)** | `crates/engine/src/commands.rs` (parancsregiszter), `crates/project`, `crates/interchange` (EDL/xmeml/FCPXML/OTIO); a szó szerinti „timeline adapter” nem létezik | S4 deklarált interfésze új; a meglévő parancsrétegre kell leképezni, nem a projektmodellt közvetlenül írni. |
| CFX / kifejezésmag | **KÓD** | `crates/cfx` (lexer–VM), `crates/expr` | H-5 (nincs ügynöki mozgásírás) miatt ezekhez nem nyúlunk; recept-leképezéshez használhatók. |
| Betűtípus, szövegmotor | **KÓD** | `crates/text` (layout, raster, sfnt), betűk csak külső `CFA4_FONTS_DIR`-ből | A tipográfia (F6b) nem hozhat új betűfájlt a repóba (R4.5). |
| `cfa4-route`, sandbox | **KÓD** | `crates/route`, `crates/sandbox` (linux, profil) | Háttérhívás csak routeren át (R5.2); a donor skill futtatása adatként, sandboxon kívül nem. |

**Összegzés:** a terv alapfeltevései közül három nem teljesül „meglévőként”: **Agent Runtime** (nincs), **Event Fabric busz** (csak outbox), **E1 terv-alapú atomikus alkalmazás** (nem igazolt). Ezek az F4/F9 előfeltételei, és a terv 6. szakasza már így kezeli (F9 vár a hiányzó függőségre, H-15).

## 2. (b) Donor-inventory – amit ebben a körben igazolni tudtam

Az (b) pont számai **nincsenek igazolva**: a ShotCraft, Motion Video Skill, AVS és StateWeaver forrása nincs a munkamenet tárolói között, a belső számok (152 recept, 209 stílus, SFX 149/16) csak a spec szövegéből ismertek. **Nem írom be „ellenőrzött”-ként.** Ahhoz a donor-repók elérése kell (lásd 7. kérdés). A MoviePy (2.2.0, MIT) és a WeftCut (e1cc72b, MIT) a 13. szakasz szerint már olvasott; az ott ki nem olvasott részek (H-14) még nyitottak.

## 3. (c) Licencmátrix – előzetes

| Elem | Licenc | Szabály | Döntés |
|---|---|---|---|
| MoviePy 2.2.0 | MIT | elvi donor, kód nincs átvéve | megfelel |
| WeftCut e1cc72b | MIT | elvi donor (nem olvasott részek: H-14) | megfelel |
| StateWeaver | nem-kereskedelmi (NC) | R3.2, D-13 | **tiszta szoba**, kódja nem olvasható; a LICENSE-fájl ellenőrzése nyitott (H-13) |
| Remotion | Company License | H-3 | véglegesen kívül, a mátrix rögzíti |
| ShotCraft recept/asset/SFX/betűtípus | **ismeretlen** | R4.3 | **kizárva, amíg a licenc igazolatlan** |
| Motion Video Skill, AVS | **ismeretlen** | R4.3 | ugyanígy kizárva |

## 4. (d)/(g) Átfedési jegyek és a H-nyilvántartás – még nincs kiadva

Kiadandó jegyek (a gazdák címzettjei a tervből; a jegyek szövegét a következő körben írom meg, kiadás előtt István jóváhagyásával): H-4 (Event Fabric Q1/E1), H-6 (Qt6-felület: A/B Roll, Playhead), H-7 (MEDIA-INTELLIGENCE: snittdetektálás), H-8 (`project-files`/TITLE-CREDITS: betűk gyűjtése), H-9 (DATA-PG: `story`/`agent` séma), H-16 (`open-editors-parity`: E1, E2, E5, E6, E15), valamint az R1.4 szerinti értesítés a VFX-001, SKILLEVALUATOR és BacklotHub gazdáinak. **A tároló jelenlegi dokumentumaiból nem derül ki, ki az egyes projektek gazdája**; a címzetteket István erősítse meg, mielőtt a jegyeket kiadom (a kiadás kifelé látszó lépés).

Új, a leltárból származó átfedés: a **SKILLEVALUATOR D1 skill-registry** (`skillqa`) és az S2 skill-regiszter neve és célja átfedhet; külön jegyet érdemel (nem szerepel a 14. szakaszban, ezért **új sorként** vezetném fel, tervmódosítással, `coordination.md` §2.10).

## 5. Nyitott észrevételek a tervhez (nem módosítottam a tervet)

1. A terv 4. szakasza „meglévő”-ként kezelheti az Event Fabricet és az E1-et; a leltár szerint a busz és az E1 alkalmazás kódja nincs meg. Javaslat: a 4. szakasz pontosítása (tervmódosítás, jóváhagyás kell).
2. A H-18 sora „elfogadásra várnak” szöveget tartalmaz, miközben állapota ELDÖNTVE: ellentmondás a jóváhagyott fájlban. Javítása tervmódosítás.
3. A tároló neve: az AGENT-RULES-001 még a régi `CFA4-video-editor/CinemaFundArchitecture4` nevet írja; a terv hivatkozásai ezzel nem ütköznek.

## 6. Az F0 átvételi feltételeinek állása

| Feltétel | Állás |
|---|---|
| minden „meglévő” függőség státusza igazolt | **részben**: fájl-szinten igen, viselkedés-szinten nem |
| minden donor-elem nyilvántartott | **nem**: a donor-repók nem elérhetők |
| ismeretlen licencű elem kizárva | igen (jelölve) |
| szerződések összhangban a meglévő interfészekkel (Contract Pack S1–S5) | **nincs megírva** |
| E2E-01…07 / AC-01…18 megfeleltetés | **nincs megírva** |
| minden jegy kiadva, minden H-sornak gazdája | **nincs** |

## 7. Kérdések Istvánnak (egyszerre, hogy ne akadjon el)

1. Hol érem el a ShotCraft, Motion Video Skill, AVS és StateWeaver donor-repót (tároló hozzáadása a projekthez)? Nélkülük a (b) pont számai nem igazolhatók.
2. Ki a gazdája a H-4/H-6…H-9/H-16 jegyek címzett projektjeinek, és kiadhatom-e a jegyeket a `ubuntuokos/CFA4-editor` tárolóban?
3. Jóváhagyod-e az 5. szakasz 1–2. pontjának tervjavítását, vagy hagyjam változatlanul?

*Következő lépés jóváhagyás után: Contract Pack (S1–S5), E2E/AC megfeleltetés, jegyek szövege. A kódot az F0 nem érinti.*
