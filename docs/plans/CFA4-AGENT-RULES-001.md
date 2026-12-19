# CFA4-AGENT-RULES-001 – végrehajtási terv (új projekthez)

> **Kanonikus példány: [CFA4-Plans `CFA4-editor/docs/plans/CFA4-AGENT-RULES-001.md`](https://github.com/ubuntuokos/CFA4-Plans/blob/main/CFA4-editor/docs/plans/CFA4-AGENT-RULES-001.md); ez a másolat nem érvényes** (a CFA4-Plans-ban a másik tároló példánya a legfrissebben elfogadott; István, 2026-12-19, CFA4-PLANS-DUPLIKACIO-001 10. fejezet). A szöveg alatta változatlan.


**Tulajdonosi jóváhagyás:** 2026-11-29 13:08 (terv és magyar nyelvű mag), 13:18 (feltöltés és beolvasztás).
**Repó:** `CFA4-video-editor/CinemaFundArchitecture4` · **Kiinduló állapot:** `main` @ `39beee1`
**Opcionális gyorsító:** `CFA4-AGENT-RULES-001.patch`. Ha csatolva van, és tisztán ráillik a friss `main`-re, a 2–6. lépés helyett elég alkalmazni (`git apply --3way`). Ha nem illik, vagy nincs csatolva, a lépéseket az itt leírtak szerint kell végrehajtani; ez a fájl minden szükséges szöveget tartalmaz.

## Cél

1. A kötelező szabályok **minden munkamenetben automatikusan betöltődjenek**. A Claude Code `CLAUDE.md` és `AGENTS.md` együttes jelenlétekor csak a `CLAUDE.md`-t tölti be, ezért a `CLAUDE.md` első sora `@AGENTS.md` lesz.
2. Az `AGENTS.md` egy **rövid, egyértelmű mag** (R-azonosítós, egymondatos szabályok, „Ez NEM jelenti” sorok, döntőbíró-szabály). A részletes szabályszöveg a `docs/rules/` alá kerül, és ugyanúgy kötelező (R0.5).
3. **A szabályok nem utalhatnak korábbi állapotra** (tulajdonosi utasítás, 13:15): sehol nem maradhat „régi”, „korábban”, „helyett”, „replaces”, „lifts” típusú megjegyzés vagy átirányító tábla.

## Végrehajtás (egy PR, friss `main`-ből, ág: `claude/agent-rules-001`)

1. **Terv a repóba (R1.14):** ez a fájl változatlanul → `docs/plans/CFA4-AGENT-RULES-001.md`.
2. **Részletek áthelyezése.** A mostani `AGENTS.md` szövege három fájlba kerül, a szabálysorok tartalma szerint változatlanul:
   - `docs/rules/platform.md`: az első szakasz (a „CFA4 — developer rules” rész a `---` elválasztóig), a „rules for agents” fejléc és bevezető idézetei, valamint a `## 3.`, a „See also” és a „Contributor credits” rész;
   - `docs/rules/never-crash.md`: a `## 0. Never crash` szakasz;
   - `docs/rules/assets.md`: a `## 1.` és a `## 2.` szakasz.
   Mindhárom fájl első sora: `> Részletes szabályok; ugyanúgy kötelezők, mint az [`AGENTS.md`](../../AGENTS.md) (R0.5).`
   Ellenőrzés szkripttel: a régi `AGENTS.md` minden nem üres sora pontosan egyszer megtalálható a három fájlban. A relatív hivatkozások célja `../../` előtagot kap; a `](#0-never-crash)` horgony a `platform.md`-ben `](never-crash.md#0-never-crash)` lesz.
3. **Korábbi állapotra utaló megjegyzések törlése** (a szabály tartalma nem változik):
   - `platform.md`: a „This overrides every inherited "MIT OR Apache-2.0 only" / "no GPL/LGPL" rule below.” sor törlése; „(owner decision 2026-11-22, lifts the blanket AGPL ban)” → „(owner decision 2026-11-22)”; „(owner decision 2026-11-08, replaces the 2026-10-24 paid-extras model)” → „(owner decision 2026-11-08)”; „exceptions to the inherited "pure Rust in the product" rule” → „exceptions to the "Rust first" rule”; „A technology CFA4 earlier excluded or did not prefer” → „A technology CFA4 excludes or does not prefer”; „The catalogs have moved there (`crates/ui-egui/src/i18n/` now holds only the loader code, …)” → „`crates/ui-egui/src/i18n/` holds only the loader code, and `python/cfa4_qt/i18n.py` reads `i18n/`;”.
   - `docs/coordination.md`: a fejléc „Tulajdonosi döntés, 2026-10-27; módosítva 2026-11-01 (…)” → „Tulajdonosi döntés (2026-10-27, 2026-11-01).”; „(Tulajdonosi döntés, 2026-11-07: a korábbi 20-as határ 30-ra nőtt.)” → „(Tulajdonosi döntés, 2026-11-07.)”; „(szűkítve, tulajdonosi döntés D6, 2026-11-20)” → „(tulajdonosi döntés D6, 2026-11-20)”; a §4 Ágak szövege → „A GitHubon be van kapcsolva az „Automatically delete head branches”. Ha egy beolvasztott PR ága mégis megmarad, a gazda felveszi a tulajdonosnak átadott törölhető ágak listájára (§3.7).”
   - Utána keresés a szabályfájlokban (`AGENTS.md`, `CLAUDE.md`, `docs/rules/`, `docs/coordination.md`) ezekre: `replaces the`, `lifts the`, `have moved`, `previously`, `earlier`, `no longer`, `korábbi`, `szűkítve`, `módosítva`. Ha új találat van, ugyanígy kell kezelni, és a PR leírásában fel kell sorolni.
4. **Az új `AGENTS.md`:** a lenti „Mag” rész, változatlanul.
5. **`CLAUDE.md`:**
   - az első sor `@AGENTS.md`, utána egy üres sor;
   - a „Platform, licence and backend rules are in the CFA4 section at the top of [`AGENTS.md`](AGENTS.md); setup is in” sor → „The binding rules are in [`AGENTS.md`](AGENTS.md) (the core, loaded above) and its detail files in `docs/rules/`; setup is in”;
   - a „**Read [`AGENTS.md`](AGENTS.md) first; its rules override everything here.**” sor → „**[`AGENTS.md`](AGENTS.md) (the core) is loaded automatically at the top of this file; when the two disagree, it wins.** Its detail files in `docs/rules/` are just as binding (R0.5).”;
   - a „The rules in AGENTS.md, each kept only there: …” pont a `docs/rules/never-crash.md`, a `docs/rules/assets.md` és a `docs/rules/platform.md` fájlra mutasson;
   - a többi `AGENTS.md` CFA4 section / `§0.3` hivatkozást a 6. lépés szkriptje intézi.
6. **Minden szakaszszám-hivatkozás átírása** a repóban, a `docs/coordination-log.md` kivételével, a lenti `rewrite_refs.py` szkripttel: `§0` → `docs/rules/never-crash.md`; `§1`, `§2` → `docs/rules/assets.md`; CFA4-szakasz, CI-szabály → `docs/rules/platform.md`. Ezután:
   - `grep -rnE "AGENTS\.md[\`)]* ?(§|CFA4[- ]s|CFA4 szakasz|CI rule|section 0)|AGENTS\.md#1"` nem adhat találatot a napló és ez a terv kívül (a `(/AGENTS.md)` abszolút link külön is ellenőrizendő);
   - két Python-sor 120 karakter fölé nőhet (`python/cfa4_backlothub/commands.py`, `python/tests/test_audio_backend.py`). Ott a hivatkozás legyen `AGENTS.md R2.5`;
   - a `xtask/src/main.rs` hibaüzenet-szövege is változik (`docs/rules/assets.md §1`); ellenőrizni kell, hogy egy teszt sem ellenőrzi szó szerint.
7. **CodeRabbit-lista:** a `docs/coordination.md` §2.9 „szabályfájlok” sorába a `docs/rules/`, a `.coderabbit.yaml` `knowledge_base.code_guidelines.filePatterns` alá a `"docs/rules/*.md"`. A `path_instructions` szövege: „Az irányadó szabályok sorrendje: AGENTS.md (a mag) és a docs/rules/ részletei, majd CLAUDE.md és docs/coordination.md.”
8. **Ellenőrzés a PR-ban:** `wc -l AGENTS.md` ≤ 150; a `docs/rules/` minden relatív hivatkozása létező fájlra mutat; `ruff check python` és `cargo fmt --check` zöld; a sor-lefedettségi szkript kimenete a PR leírásában.
9. **PR:** egy commit (`DEV-RULES-001: AGENTS.md mag, docs/rules részletek, @AGENTS.md import`), a leírásban `Munkamenet:` sor, „CodeRabbit: kell” (szabályfájl, coordination §2.9), a tulajdonosi jóváhagyások időpontja. `@coderabbitai review`, a megállapítások kezelése. A mag szövegén csak tulajdonosi jóváhagyással lehet változtatni. Zöld CodeRabbit után „Ready for review”, átadás a gazdának.
10. **Beolvasztás:** a gazda végzi a tulajdonos hívására (`/gazda mergeld a #<szám>-ot`), zöld `full-validation-gate` után.
11. **A beolvasztás után:** a tulajdonos minden szálat újraindít. Próba egy új munkamenetben: „Mit mond az R1.7?” Ha szó szerint idézi, a mag betöltődött.

## Elfogadási feltételek

- [ ] Az `AGENTS.md` a lenti mag, legfeljebb 150 sor, és a `CLAUDE.md` első sora `@AGENTS.md`.
- [ ] A régi szabályszöveg minden sora megvan a `docs/rules/` alatt; csak a 3. lépés megjegyzései változtak.
- [ ] Nincs `AGENTS.md §…` / CFA4-szakasz hivatkozás (a napló kivételével), és nincs korábbi állapotra utaló megjegyzés a szabályfájlokban.
- [ ] A `docs/rules/` szerepel a CodeRabbit-köteles fájlok között.
- [ ] Zöld CodeRabbit és `full-validation-gate`; a gazda beolvasztotta.

---

## Mag (az új `AGENTS.md` teljes szövege)

````markdown
# CFA4 – kötelező szabályok (mag)

Ez a fájl minden munkamenetben automatikusan betöltődik (Claude: a `CLAUDE.md` importálja; Codex: magától).
Minden ember és MI-ügynök számára kötelező. A részletek a hivatkozott dokumentumokban vannak; ütközésnél ez a fájl nyer.
Jelölés: **[CI]** = gép ellenőrzi, a PR nem olvasztható be nélküle; **[kézi]** = neked kell betartanod.

## 0. Hogyan olvasd ezeket a szabályokat

- **R0.1** Ha egy szabály kétféleképp érthető, a **szűkebb, szigorúbb** olvasat érvényes. Ha ez megakasztja a munkát, állj meg, és a PR-odban kérdezz; ne dönts magad. [kézi]
- **R0.2** Tulajdonosi döntést nem nyitsz újra, és nem kérdezel rá újra. Ha egy kérdésre van dokumentált döntés (ADR, `docs/coordination-log.md`, ez a fájl), azt követed. [kézi]
  - Ez NEM jelenti, hogy egy régebbi döntést követhetsz, ha egy újabb felülírta: mindig a legutóbbi dátumú döntés érvényes.
- **R0.3** Ami itt nem szerepel, de a `VISION.md`-vel ellentétes, azt nem csinálod meg: jelzed a tulajdonosnak. [kézi]
- **R0.4** A gép adatait a [`docs/development/reference-machine.md`](docs/development/reference-machine.md)-ből veszed, a tulajdonostól soha nem kérdezed meg. [kézi]
- **R0.5** **A hivatkozott részletes dokumentumok minden szabálya ugyanúgy kötelező, mint ez a fájl.** A mag összefoglal és sorrendet ad, de nem írja felül a részleteket. Mielőtt egy területen dolgozol (licenc, asset, CI, PR-kezelés, háttérmotor), elolvasod a hozzá tartozó részletes dokumentumot. [kézi]
  - Ez NEM jelenti, hogy ami csak a részletekben szerepel, az ajánlás: az is szabály.
- **R0.6** Új „meglepetés” után a tulajdonos döntése egy új R-sorként és egy „Ez NEM jelenti” sorként kerül ide, nem új bekezdésként. [kézi]

## 1. Munkamenet, ág, PR (részletek: [`docs/coordination.md`](docs/coordination.md))

- **R1.1** Fejlesztés (kód, teszt, CI, csomagolás) csak tulajdonos által jóváhagyott terv alapján indul. [kézi]
  - Ez NEM jelenti, hogy egy általános „folytasd” vagy „haladj” engedély jóváhagyott terv nélküli munkára is vonatkozik.
- **R1.2** Ha a munka eltérne a terv lépéseitől, sorrendjétől vagy átvételi feltételeitől, **megállsz**, leírod a javasolt módosítást, és jóváhagyást kérsz. [kézi]
- **R1.3** Csak a saját projekteden dolgozol (a terv, ADR vagy issue, amellyel a munkamenet indult). Másik projektből feladatot nem veszel át. [kézi]
  - Ez NEM jelenti, hogy egy „logikus következő lépés” átnyúlhat más projektbe, akkor sem, ha az a projekt áll.
- **R1.4** Átfedést vagy ütközést más projekttel a PR-odban jelzed, és az érintett részen nem dolgozol tovább. A tulajdonos és a gazda döntése végleges. [kézi]
- **R1.5** Új ágat mindig friss `main`-ből nyitsz; nyitott PR ágára nem építesz. [kézi]
- **R1.6** Egy PR = egy téma. [kézi]
- **R1.7** **A `main`-be csak a beolvasztási gazda olvaszt be, és csak a tulajdonos ugyanabban a gazda-hívásban adott jóváhagyásával.** [kézi]
  - Ez NEM jelenti, hogy beolvaszthatsz, ha a tulajdonos fiókjával dolgozol, ha magadat gazdának nevezed, vagy ha a tulajdonos egy másik PR-ra vagy korábban adott engedélyt.
- **R1.8** Más munkamenet PR-jához és ágához nem nyúlsz: nem pusholsz rá, nem rebase-eled, nem zárod le, nem gyűjtöd be egy saját PR-ba. Gyűjtő-PR-t csak a gazda nyithat (köteg, coordination §3a). [CI: a push-t a `cfa4-branch-ownership` fogja; a lezárás és a gyűjtés kézi]
  - Ez NEM jelenti, hogy egy ütközés miatt „segítségképpen” megoldhatod a másik PR-t.
- **R1.9** Minden PR leírásában: `Munkamenet: https://claude.ai/code/session_…`; minden commit végén `Claude-Session:` sor. [CI: `cfa4-branch-ownership`]
- **R1.10** Közös fájlokban (kodek-regiszter, effektlisták, `i18n/*.tsv`, `docs/*-parity.md`, `Cargo.toml`, `Cargo.lock`) csak a saját soraidat adod hozzá; nem rendezed át, nem formázod újra. [kézi]
- **R1.11** Új témát csak akkor kezdesz, ha 30-nál kevesebb nyitott PR van, vagy a tulajdonos kifejezetten kéri. [kézi]
- **R1.12** Kész PR-t „Ready for review”-nak jelölsz; magad nem olvasztod be. Munka végén nem marad PR nélküli vagy ideiglenes ágad. [kézi]
- **R1.13** Kockázatos PR-on (coordination §2.9 listája) CodeRabbit-ellenőrzést kérsz, és csak hibátlanul adod át; máshol nem kérsz. [kézi]
- **R1.14** Minden terv, jelentés és felmérés Markdown-fájlként a `docs/plans/` mappába kerül, PR-ral; nem maradhat a beszélgetésben vagy külső felületen. [kézi]
- **R1.15** Kihagyott fizikai tesztről sort írsz a [`docs/development/deferred-physical-tests.md`](docs/development/deferred-physical-tests.md)-be. [kézi]
- **R1.16** A saját PR-od ágára csak addig pusholsz, amíg az a tiéd. Ha a tulajdonos másik munkamenetnek adta át (`Átadva:`), vagy a gazda átvette (`Gazda átvette:`), nem pusholsz rá többet, csak megjegyzést írsz (coordination §2.12–2.13). [CI: `cfa4-branch-ownership`]
- **R1.17** A gazdát csak a tulajdonos jelöli ki (`/gazda`). Fejlesztő munkamenet nem lép gazda szerepbe, a gazda pedig csak a tulajdonos utasítására cselekszik. [kézi]

## 2. Soha ne omoljon össze (részletek: [`docs/rules/never-crash.md`](docs/rules/never-crash.md))

Ez minden fejlesztési szabály előtt áll: összeomlás javítása előbb jön, mint új funkció.

- **R2.1** Hibát `Result<T, E>`-vel adsz vissza, `?`-lel továbbítod; a UI jelzi a hibát és fut tovább. [kézi]
- **R2.2** Teszten kívül nincs `unwrap()`, `expect()`, `panic!`, `unreachable!`, `todo!`, `unimplemented!`. [CI: clippy a „tiszta” crate-ekben; a többiben kézi, amíg mindegyik tiszta nem lesz]
- **R2.3** Nincs `unsafe`, kivéve a `crates/platform` és a jóváhagyott nem-Rust komponensek kötéseit, `// SAFETY:` megjegyzéssel. [CI: `unsafe_code = "forbid"`]
- **R2.4** Minden bemenetből származó szám ellenséges: `get()` indexelés, `checked_*`/`saturating_*`, nincs nullával osztás, korlátos foglalás, korlátos rekurzió. [kézi]
- **R2.5** Minden szál és háttérmunka `catch_unwind` alatt fut; a lock-mérgezés nem végzetes. [kézi]
- **R2.6** Minden összeomlás-javításhoz regressziós teszt jár, amely a javítás előtt elbukott volna. [kézi]

## 3. Licenc (részletek: [`docs/licensing.md`](docs/licensing.md))

- **R3.1** A CFA4 GPL-3.0-or-later. Kód GPL-3-kompatibilis forrásból átvehető, ha a fájlfejlécet megtartod, és ugyanabban a commitban sort írsz az átvett-kód nyilvántartásba (licensing §5). [kézi]
- **R3.2** **Soha** nem veszel át GPL-2.0-only (pl. HandBrake), AGPL, licenc nélküli vagy zárt kódot (Adobe, DaVinci Resolve) a CFA4 saját kódjába. [kézi]
  - Ez NEM jelenti, hogy AGPL egyáltalán nem használható: külön letöltött, opcionális, saját sandboxolt folyamatban futó workerként igen (licensing §3).
- **R3.3** Függőség csak GPL-3-kompatibilis licenccel. [CI: `cargo deny check licenses`]
- **R3.4** Nincs fizetős vagy kereskedelmi rész: nincs licenckulcs, próbaidő, korlát, vízjel, fizetős támogatás, zárt kiegészítő vagy plugin. [kézi]
- **R3.5** A felső projekt márkanevei és jelei nem kerülhetnek vissza; a felső MIT/Apache szerzői jogi közleményei maradnak. [CI: `test_independence.py`]

## 4. Assetek (részletek: [`docs/rules/assets.md`](docs/rules/assets.md))

- **R4.1** **Soha semmilyen Adobe-asset**: ikon, kép, betűtípus, LUT, preset, sablon, hang, képernyőkép, és ezek átrajzolt vagy „ihletett” másolata sem. [kézi]
- **R4.2** Minden asset nyílt licencű (vagy saját munka, GPL alatt), és van `X.attribution` kísérőfájlja és `ATTRIBUTION.md`-sora. [CI: `cargo xtask assets`]
- **R4.3** Ha egy asset licence ismeretlen vagy bizonytalan, nem kerül be. [kézi]
- **R4.4** A CFA4-logó (`assets/cfa4/`) a tulajdonos saját jele, nem GPL: csak változatlanul használható. [kézi]
- **R4.5** Új betűtípus-fájl nem kerül a repóba (extra-fonts, `CFA4_FONTS_DIR`); a `plan/premiere/` anyaga soha nem kerül commitba. [kézi]
- **R4.6** Adobe-alkalmazáscsomag tartalmát nem olvasod, nem bontod szét, nem másolod; kodeket nyilvános specifikációból valósítasz meg. [kézi]

## 5. Platform és architektúra (részletek: [`docs/rules/platform.md`](docs/rules/platform.md))

- **R5.1** Egyetlen cél: Linux x86_64 (`x86_64-unknown-linux-gnu`). Más platformra build- vagy kiadási workflow nem kerül be. [kézi]
- **R5.2** A saját Rust-motor az alap. FFmpeg és GStreamer csak kiegészítő háttér, kizárólag a `cfa4-route` routeren át; hívó soha nem hív hátteret közvetlenül. [kézi]
- **R5.3** Nincs GPU-gyártóhoz kötött funkció: NVIDIA-út csak AMD/Intel-út vagy CPU-tartalék mellett. [kézi]
- **R5.4** Nem-Rust komponens akkor engedett, ha nem lassítja a CFA4-et (mérés a referenciagépen); a többi szabály rá is vonatkozik. Átvett kódot alapból Rustra portolsz; eredeti nyelven csak akkor maradhat, ha a portolás aránytalanul hosszú, és szerkesztőfolyamaton kívül, Rust-interfész mögött fut. Az okot a tervbe vagy ADR-be írod. [kézi]
- **R5.4a** A BacklotHub és közös könyvtárai (`cfa4_audit`, `cfa4_files`) Pythonban készülhetnek, de csak szerkesztőfolyamaton kívül, soha a médiaútban. [kézi]
- **R5.5** Kizárt vagy nem preferált technológia csak mért bizonyítékkal használható, hogy nem rontja a működést (teljesítménykapu, CFA4-RULE-PERF-GATE-001). [kézi]
  - Ez NEM jelenti, hogy a teljesítménykapu feloldja a licenc-, biztonsági vagy gyártósemlegességi tilalmat.
- **R5.6** Conda és rokonai (Anaconda, Miniconda, Mamba…) soha, sehol. [kézi]
- **R5.7** Minden új felület a Qt6 GUI-ba (`python/cfa4_qt/`) kerül; az egui csak hiba- és biztonsági javítást kap. [kézi]
- **R5.8** Minden fordítás az `i18n/<nyelv>.tsv`-be kerül; máshol nincs fordítási könyvtár. [kézi]
- **R5.9** Rétegezés: L5 alatt nincs egui/eframe/winit/rfd/cpal függőség. [CI: `cargo xtask layers`]
- **R5.10** Minden idő `cfa4_time::Tick`; naptári idő csak `chrono`-val. [kézi]

## 6. Minőségi kapuk és CI

- **R6.1** Commit előtt: `cargo xtask ci`, majd `cargo test --workspace --exclude cfa4-ui --release`; Pythonnál `ruff`, `mypy`, `pytest` (a `CLAUDE.md` szerint). Csak zöld állapotot commitolsz. [CI: `full-validation-gate`]
- **R6.2** Automatikus PR-ellenőrzésként csak a `cargo-check` kapu fordít; a teljes validáció `cfa4-full-validation` címkével vagy kézi indítással fut. Más workflow nem fordíthat automatikusan PR-on. [kézi]
- **R6.3** PR-bizonyíték mindig a szűretlen napló. [kézi]
- **R6.4** Nagy bináris tesztfájl nem kerül a repóba; rögzített commit és sha256 alapján töltöd le. [kézi]

## 7. Közreműködői nevek

- **R7.1** Csak a saját embered `contributors/people.toml`-bejegyzését veheted fel, és csak az ő kérésére; másét soha. A `contributors.json`-t kézzel nem szerkeszted. [kézi]
````

## `rewrite_refs.py` (a 6. lépéshez; a repó gyökerében futtatandó)

```python
import re, os, subprocess, sys
SKIP = {'AGENTS.md', 'docs/coordination-log.md', 'docs/plans/CFA4-AGENT-RULES-001.md'}
def target(sec):
    if sec.startswith('§0') or sec == 'section 0': return 'docs/rules/never-crash.md'
    if sec.startswith('§1') or sec.startswith('§2'): return 'docs/rules/assets.md'
    return 'docs/rules/platform.md'
link = re.compile(r'\[`?(?:\.\./)*AGENTS\.md`?\]\(((?:\.\./)*)AGENTS\.md\)( ?)(§ ?[0-9][0-9.]*|CFA4[- ]s(?:ection|zakasz)|CFA4 szakasz)')
plain = re.compile(r'(`?)AGENTS\.md\1( ?)(§ ?[0-9][0-9.]*|CFA4[- ]s(?:ection|zakasz)|CFA4 szakasz|CI rule|section 0)')
anchor = re.compile(r'((?:\.\./)*)AGENTS\.md#1-assets-no-adobe-artwork-every-asset-licensed-and-attributed')
files = subprocess.run(['git','ls-files'],capture_output=True,text=True).stdout.split()
total = 0; changed = []
for f in files:
    if f in SKIP or f.startswith('docs/rules/') or not os.path.isfile(f): continue
    try: s = open(f, encoding='utf-8').read()
    except Exception: continue
    o = s
    def lrep(m):
        rel, sp, sec = m.groups(); t = target(sec)
        keep = '' if not sec.startswith('§') else sp + re.sub(r'§ ?', '§', sec)
        return f'[`{t}`]({rel}{t}){keep}'
    def prep(m):
        bt, sp, sec = m.groups(); t = target(sec)
        if sec.startswith('§'): return f'{bt}{t}{bt}{sp}{sec}'
        if sec == 'CI rule': return f'{bt}{t}{bt}, CI rule'
        return f'{bt}{t}{bt}'
    s = link.sub(lrep, s)
    s = anchor.sub(lambda m: m.group(1)+'docs/rules/assets.md#1-assets-no-adobe-artwork-every-asset-licensed-and-attributed', s)
    s = plain.sub(prep, s)
    if s != o:
        open(f, 'w', encoding='utf-8').write(s); changed.append(f)
print(len(changed), 'fájl módosult'); print('\n'.join(changed))
```
