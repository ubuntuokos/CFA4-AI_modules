# CFA4-MAGNITUDE-RUNTIME-ADOPTION-001: teljes F0–F8 végrehajtási terv (egyben jóváhagyandó)

**Állapot:** TERV, jóváhagyásra (md, PR-ban nem szerepel, R1.14a). **Kiegészíti** a FINAL 1.0 tervet (annak 4–17. pontja változatlan), és a megnyitott döntéseket javaslattal zárja le.
**Cél:** egyetlen jóváhagyás után az F2–F8 megállás nélkül végrehajtható legyen; újabb terv csak akkor kell, ha az 5. pont egy **műszaki STOP-feltétele** bekövetkezik.
**Alap:** upstream `magnitudedev/magnitude` @ `4df9fb680431bff13e954a5ccfa5dddc2f5b8a7c` (Apache-2.0); CFA4-AI_modules `main`. F0 és F1 kész: lásd az F0 jelentéseket és a #120 PR-t.

## 1. A négy nyitott döntés: javaslat (jóváhagyással véglegessé válik)

| # | Kérdés | Javaslat | Indok |
|---|---|---|---|
| D1 | Upstream letöltő / frissítés-lekérés (HuggingFace) | **Nem használjuk és nem is hagyjuk futni.** A szolgáltatást hálózat nélküli környezetben indítjuk (új network namespace, ha nincs: seccomp tiltás `connect` külső címre; loopback marad), `env_clear`, a letöltő-útvonalak hívása a CFA4 oldalon tiltott. Modellt csak a felhasználó regisztrál helyi fájlként. | AC-04, S3. Az upstream forráshoz nem nyúlunk, így patch nem kell. |
| D2 | Átvétel módja | **Rögzített hivatkozás, nem vendorolás.** `packaging/magnitude-version.env` (commit, forrás-SHA-256), reprodukálható build-szkript a felhasználó gépén vagy CI-ban; az eredmény nem kerül a repóba. A motor **külön, felügyelt gyermekfolyamat** (loopback, token). Szelektív forrásmásolás nincs. | ~4100 `unsafe`, toolchain-eltérés (1.91.1), 92 MB forrás; R2.3, R5.4, R5.11 mintája. |
| D3 | CUDA | **Az első kiadásban nincs CUDA-profil.** CPU + Vulkan. CUDA csak ha az NVRTC újraterjeszthetőségét a tulajdonos külön tisztázza (nem csomagoljuk; a felhasználó saját driverét használja). | R5.3, L-3. |
| D4 | Képességek | A UI és az API **csak** `TextGeneration`, `ChatCompletion` (+ `ImageUnderstanding`, `StructuredExtraction` modellfüggően) képességet hirdet, kezdetben `Experimental`; `Available` csak bizonyíték után. Embedding, hang, videó = `Unavailable`, nem épít rájuk semmi a Magnitude-on. A Media Intelligence embeddingje marad a meglévő útvonalon. | AC-15, képességmátrix. |

## 2. Hová kerül a kód (repók)

- **CFA4-AI_modules**: új crate-ek a `crates/` alatt (L2/L3), a terv 3.3 felosztásával. Itt van már a `cfa4-ai-models` és (#120 után) az `cfa4-ai-runtime-api`.
- **CFA4-editor**: Qt6 felület (`python/cfa4_qt/`) F6-ban; a GUI csak a motoron/`cfa4-cli serve`-n át éri el a runtime-ot.
- A többi repó (Codecs, private, sdk, ffmpeg) érintetlen. Az upstream repót nem módosítjuk.
- Egy fázis = egy vagy több kis PR, egy téma/PR, friss `main`-ből, Ready for review, gazda-issue; beolvasztást a gazda végez.

## 3. Fázisok, munka és kapuk (mind igazolt bizonyítékkal zárul)

| Fázis | Munka | Kimenet | GO-kapu (bizonyíték) |
|---|---|---|---|
| **F0** | kész | 4 md jelentés (jóváhagyásra), SBOM később | rögzített commit, Apache-2.0, CPU/Vulkan licenc rendben |
| **F1** | kész (#120) | `cfa4-ai-runtime-api` | tesztek zöldek; teljes CI még kell |
| **F2** | `packaging/magnitude-version.env` + build-szkript; build 1.91.1-gyel külön munkakönyvtárban, kétszeri build azonos hash-sel (reprodukálhatóság); `cfa4-runtime-supervisor`: gyermekfolyamat indítás (véletlen port, token, `env_clear`, hálózat-tiltás), health, szülő-halál, leállítás; `cfa4-magnitude-adapter` váza az `InferenceRuntime` traitre (HTTP kliens loopbackre, upstream típus nem szivárog); CPU smoke egy **kis, a felhasználó által megadott** GGUF modellel | build-dokumentum, supervisor- és adapter-tesztek, smoke jelentés | reprodukálható build; CPU smoke; a szolgáltatás offline futása igazolt; lifecycle teszt. **Modellt nem töltök le**: a smoke-hoz a tulajdonos ad helyi modellfájlt, ennek hiányában a smoke `Blocked`, a többi F2-teszt mock/stub szolgáltatással fut |
| **F3** | `ModelRegistry` implementáció a `cfa4-ai-models`-re építve (manifest, hash, licenc-elfogadás, readiness), resource-assessor (RAM/VRAM/disk becslés, `confidence`), load/unload/rezidencia az adapteren át | modell-állapotgép tesztek | integritás- és licenc-tilalom tesztelve; nincs automatikus letöltés (teszttel) |
| **F4** | submit/stream/cancel/deadline az adapteren; `cfa4-ai-job-manager` kapcsolat: prioritás-sor, retry (csak az API `retry_class` szerint), job-perzisztencia a meglévő PostgreSQL-rétegen; kimenet-validáció, átmeneti könyvtár | integrációs tesztek | cancel és timeout igazolt, záró esemény nélküli stream hiba, nincs job-megkerülés |
| **F5** | Vulkan-profil (külön build/teszt), eszköz-felderítés, routing (Auto/Specific/Backend/CpuOnly), csendes fallback tiltása (requested/selected rögzítve) | routing-tesztek; hardvermátrix-dokumentum | **hardver nélkül nem zárható**: a GPU-s sorok `Blocked – hardware not available` státuszt kapnak, a fejlesztés nem áll meg; a `deferred-physical-tests.md`-be sor kerül (R1.15) |
| **F6** | Qt6 Runtime/Model Manager panel az `AGENTS.md` R5.7 szerint (a GUI csak a motoron át), job monitor, erőforrás-figyelmeztetés, ütemezett futás; workflow-bridge (Video/Audio/Media Intelligence adapter a közös provider API-n, csak a mátrix szerinti képességekre); asset-életciklus provenance-szal | UI képernyőképek (`--smoke --screenshot`), workflow-tesztek | nincs közvetlen engine/HTTP hívás a GUI-ból; destruktív kimenet nincs |
| **F7** | `cfa4-runtime-security`: token-kezelés, naplótisztítás, útvonal-allowlist (kész az API-ban), kimeneti útvonal-zár, fuzz (`fuzz/`), kimenő hálózat-teszt, `cargo audit`, SBOM (CycloneDX), S0–S7 sign-off dokumentum | `CFA4_MAGNITUDE_SECURITY_MODEL.md` végleges, teszt-jelentés | nincs kritikus/magas nyitott lelet |
| **F8** | opcionális csomag (modell nélkül), SBOM/provenance, tiszta telepítés + offline + rollback teszt, felhasználói útmutató, ismert korlátok, benchmark-jelentés (csak mért adat) | `CFA4_MAGNITUDE_*` dokumentumok | AC-01…AC-15 bizonyítékkal; ami nem igazolt, `Blocked`/`Experimental`, a kiadás **nem** jelölhető „production-ready”-nek |

A dokumentumok (a FINAL 1.0 18. pontja szerinti 10 fájl) minden fázisban frissülnek; jóváhagyásig md fájlként a projekt-mappában, jóváhagyás után egy PR viszi a `docs/plans/` alá (R1.14a).

## 4. Mit nem tudok bizonyítani ebben a környezetben (előre rögzítve, hogy ne kelljen újra tervet kérni)

- GPU (Vulkan/CUDA) és többgépes hardvermátrix, teljesítménymérés, UI-válaszkészség a referenciagépen: nincs GPU és nincs referenciagép. Ezek `Blocked` státuszt kapnak, és a `deferred-physical-tests.md`-be sorként kerülnek; a tulajdonos futtatja le őket, az eredmény után a státusz `Verified` lesz. Ez **nem** tervmódosítás.
- Valódi modellel végzett inferencia: modellt nem töltök le (S3). Ha nincs a tulajdonostól helyi modell, az F2 smoke és az F4 valós streaming-tesztje `Blocked`, a mock-alapú szerződésteszt viszont fut.
- Az upstream build ebben a környezetben egy próbaépítés után (≈1000 forrásfájl lefordítva) befejezetlenül megszakadt; a reprodukálhatóságot F2-ben újra kell mérni, így az F0 „build” sora `Not Verified`.

## 5. Műszaki STOP-feltételek (csak ezek állítanak meg, és ilyenkor a tulajdonosnak jelentek)

1. Nem reprodukálható build, vagy az upstream hálózat nélkül nem indul / nem működik (D1 megoldás nem elég).
2. Tisztázatlan vagy inkompatibilis licenc bármely, a csomagba kerülő elemnél.
3. Biztonsági kapu kritikus/magas leletet mutat, amit nem tudok kijavítani.
4. A motor az editor GUI-t tartósan blokkolja (S6).
5. Bármely fenti szabály megsértése: automatikus modelletöltés, felhő/telemetria, második adatbázis, OxiMedia, nem-Linux cél.
6. A megvalósítás a FINAL 1.0 terv lépéseitől/átvételi feltételeitől eltérne (R1.2): ilyenkor megállok és módosítást kérek.

## 6. Mit jelent a jóváhagyás

„Jóváhagyva” erre a dokumentumra = az F2–F8 fejlesztés engedélye a fenti keretben, fázisonként több PR-ral, PR-onként Ready for review és `Gazda:` issue-val; a `main`-be a beolvasztási gazda olvaszt be. A D1–D4 javaslatot a jóváhagyás elfogadja; ha bármelyiket másként döntöd, jelezd, és annak megfelelően módosítom ezt az egy dokumentumot.

Jelen terv nem állítja, hogy bármely Magnitude-képesség vagy CFA4-teszt (az F1 saját tesztjein túl) igazolt.
