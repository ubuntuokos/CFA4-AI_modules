# CFA4 – beolvasztási gazda és PR-szabályok

**Tulajdonosi döntés (2026-10-27, 2026-11-01).** Ez a dokumentum minden munkamenetre (Claude, ChatGPT/Codex, más MI-ügynök vagy
ember) kötelező. A cél: ne keletkezzenek egymásra épülő, egymással ütköző, soha be nem
olvasztott PR-ok és ágak.

## 1. Kinek mi a dolga

| Szerep | Ki | Mit tehet |
|---|---|---|
| **Tulajdonos** | ubuntuokos | Dönt a sorrendről, jóváhagyja a beolvasztásokat, ágat töröl a GitHubon. |
| **Beolvasztási gazda** | egyetlen gazda munkamenet, a tulajdonos `/gazda`-val hívja | **Csak a tulajdonos utasítására cselekszik.** Egyedül ő olvaszt be a `main`-be, kizárólag tulajdonosi jóváhagyással. Sorrendet javasol, ütközést old fel, lezár, ha valamit egy másik PR kivált. Fejlesztői PR ágára csak átvétel után pushol (§2.13). |
| **Dependabot-előkészítő** | egyetlen, erre kijelölt Claude-munkamenet (tulajdonosi döntés, 2026-11-09) | A Dependabot-PR-okat **előkészíti**: friss ágra hozza (`update-branch`), lefuttatja rajtuk a teljes CI-t (`cfa4-full-validation`), a csoportosítást a `.github/dependabot.yml`-ben saját PR-ban javítja, és „Gazda:” issue-ban átadja a beolvasztásra kész listát. **Nem olvaszt be** és nem zár le PR-t; a Dependabot-PR-okhoz kódjavítást nem tölt fel (ha egy frissítés kódmódosítást igényel, azt az érintett crate projektjének adja át). |
| **Fejlesztő munkamenet** | minden más | Egy témán dolgozik, egy PR-ban. **Nem olvaszt be**, más PR-jához és ágához nem nyúl. A Dependabot-PR-okhoz sem. A saját PR-ja ágára is csak addig pushol, amíg az övé (§2.4, §2.12, §2.13). |

Egy gazda munkamenet van. A tulajdonos a `/gazda` paranccsal hívja
([`.claude/skills/gazda/SKILL.md`](../.claude/skills/gazda/SKILL.md)), és minden sikeres
feladat után `/clear`-rel üríti. A gazda magától nem ellenőriz, nem ütemez és nem dolgozik.
Gazdát csak a tulajdonos jelölhet ki vagy válthat le. Fejlesztő munkamenet nem lép gazda szerepbe.

## 2. Szabályok minden fejlesztő munkamenetnek

1. **Friss `main`-ből** indíts ágat. Ne építs másik, még nyitott PR ágára. Ha a munkád egy nyitott
   PR-tól függ, várd meg, amíg az bekerül, vagy jelezd a PR-od leírásában.
2. **Egy PR = egy téma.** Ne csomagolj össze független változtatásokat.
3. **Kész PR-t ne olvassz be magad.** Jelöld „Ready for review”-nak, és írd a leírásába, hogy kész.
   A beolvasztás a gazda dolga, a tulajdonos hívására.
4. **Más PR-jához, ágához ne nyúlj** (push, rebase, lezárás, gyűjtő-PR), akkor sem, ha ütközik
   a tieddel. Az ütközést a gazda oldja fel.
   **Egy ág, egy tulajdonos** (tulajdonosi döntés, 2026-11-14/15; terv:
   [`plans/CFA4-BRANCH-OWNERSHIP-001.md`](https://github.com/ubuntuokos/CFA4-Plans/blob/main/CFA4-AI_modules/docs/plans/CFA4-BRANCH-OWNERSHIP-001.md)). A PR ágára csak a
   tulajdonosa pushol: az a munkamenet, amely a PR leírásának `Munkamenet:` sorában áll. Ezt a sort
   minden PR leírásába írd be: `Munkamenet: https://claude.ai/code/session_…`. Claude Projects-szál
   új beszélgetésben új munkamenettel folytatódhat: a folytató munkamenet az első push előtt a saját
   azonosítóját hozzáfűzi a `Munkamenet:` sorhoz (ez nem átadás); a helyi push-őr addig megállítja a pushát. A tulajdonost csak átadás (§2.12)
   vagy gazda-átvétel (§2.13) váltja. Minden commitod végén ott a `Claude-Session:` sor. A
   `main` behúzása a saját ágadba megengedett, és rakott PR-nál a lánc előző ágáé is. A
   `cfa4-branch-ownership` check ezt minden PR-on ellenőrzi; a tulajdonos saját, munkamenet-sor
   nélküli commitját a `tulajdonosi-commit` címke engedi.
5. **Közös fájlok** (kodek-regiszter, `crates/codecs`, `crates/export/src/lib.rs`, effektlisták,
   `i18n/*.tsv`, `docs/*-parity.md`, `Cargo.toml`, `Cargo.lock`): csak a saját sorodat add hozzá,
   ne rendezd át és ne formázd újra a fájlt.
6. **Új téma indítása előtt** nézd meg a nyitott PR-okat. Ha 30-nál több van, új munkát csak
   a tulajdonos kérésére kezdj. (Tulajdonosi döntés, 2026-11-07.)
7. Munka végén **hagyd tisztán**: ne maradjon PR nélküli ág, ideiglenes (`tmp/`, `ci-debug/`) ág.
8. **Projekthatár** (tulajdonosi döntés, 2026-10-31). A saját projekteden (a tulajdonos által
   jóváhagyott terv, ADR vagy issue, amellyel a munkamenet indult) belül logikus sorrendben magad
   választhatod a következő feladatot. **Másik projektből nem vehetsz át feladatot.** Ha átfedést
   vagy ütközést találsz egy másik projekttel, jelezd a PR-od leírásában vagy megjegyzésében, és
   az érintett részen ne dolgozz tovább. A tulajdonos és a gazda együtt dönt; **a döntés
   kötelező**, a munkamenetek nem nyitják újra.
9. **CodeRabbit (megszűnt)** (tulajdonosi döntés, István, 2026-12-24; terv:
   [`plans/CFA4-CODERABBIT-001.md`](https://github.com/ubuntuokos/CFA4-Plans/blob/main/CFA4-AI_modules/docs/plans/CFA4-CODERABBIT-001.md) 6. fejezet). A CodeRabbit nem része
   a fejlesztési folyamatnak: nem kérsz CodeRabbit-ellenőrzést (`@coderabbitai review`), a PR leírásába
   nem kell „CodeRabbit: kell/nem kell” sor, és a gazda nem vár rá. A többi kapu (`cfa4-gate`,
   `cargo-check`, `full-validation-gate`; a CodeQL 2026-12-24 óta csak `main`-en és hetente fut) és az R1.7 változatlan. Kockázatos PR-ra külön
   helyettesítő kapu egyelőre nincs; azt a CFA4-CODERABBIT-001 tervmódosítása adja, tulajdonosi
   jóváhagyással.

10. **Fejlesztés csak jóváhagyott terv alapján** (tulajdonosi döntés, 2026-11-14).
    - Fejlesztés (kód, teszt, CI, csomagolás) csak akkor indulhat, ha a terve egyeztetve van
      a tulajdonossal, és a tulajdonos jóváhagyta.
    - A terv menet közben bármikor módosulhat. Módosítás után a fejlesztés **megáll**, és csak
      a módosított terv tulajdonosi jóváhagyása után folytatható.
    - Ha fejlesztés közben a fejlesztő munkamenet kér tervmódosítást, ahhoz is tulajdonosi
      jóváhagyás kell. A kérés után a módosítással érintett munka megáll, és csak a jóváhagyás
      után folytatható.
    - Tervmódosítás az is, ha a munka eltérne a terv lépéseitől, sorrendjétől vagy átvételi
      feltételeitől. Ilyenkor a munkamenet nem dönt maga: leírja a javasolt módosítást, és
      jóváhagyást kér.
    - A §2.8 szerinti választás a saját projekten belül csak a jóváhagyott terv keretein belül
      érvényes.

11. **Terv csak a repóba kerülhet** (tulajdonosi döntés, 2026-11-15; a `CFA4-Plans` tárolóra módosítva 2026-12-18).
    - Minden CFA4-terv (terv, specifikáció, jelentés, felmérés, összevetés) Markdown-fájlként
      az `ubuntuokos/CFA4-Plans` tárolóba kerül (a duplikáció-rendezés kész, kanonikus: CFA4-Plans;
      a forrás tároló `docs/plans/` maradékának megszüntetését a CFA4-PLANS-DUPLIKACIO-001 12. fejezete követi). Nem kerülhet online dokumentumba
      (Claude-dokumentum, artifact, Google Docs, Notion vagy más külső felület), és nem maradhat
      csak a munkamenet beszélgetésében.
    - Ez akkor is így van, ha a tulajdonos nem mondja külön: ha a munkamenet a saját munkájához
      vagy bármely CFA4-projekthez ír tervet, annak a helye a `CFA4-Plans` tároló.
    - **Jóváhagyás előtt nincs PR** (tulajdonosi döntés, 2026-12-05; AGENTS.md R1.14a): a terv először csak Markdown-fájlként készül, jóváhagyásra, PR-ban nem szerepelhet. A jóváhagyás után kerül változatlan tartalommal a `CFA4-Plans` tárolóba, a `main` ágára, a gazda beolvasztásával.
    - Ha egy terv mégis repón kívül készült, a munkamenet változatlan tartalommal átviszi
      a `CFA4-Plans` tárolóba, és ettől kezdve az ottani fájl az irányadó.
    - **Terv csak a `CFA4-Plans` tárolóban lehet** (tulajdonosi döntés, 2026-12-25; AGENTS.md R1.14d): ebben a tárolóban nincs új tervfájl, `docs/plans/` mappa vagy tervmásolat. A fejlesztéshez szükséges tervet a `CFA4-Plans` tárolóból olvasod be, és a `<PROJEKT-ID>.md` fájlra hivatkozol, nem másolod át. Új vagy bővített terv teljes Markdown-dokumentumként készül jóváhagyásra (nem PR-ban), jóváhagyás után csak a `CFA4-Plans` tárolóba kerül. A már meglévő `docs/plans/` másolatok törlése külön tulajdonosi jóváhagyás tárgya (sosem `--delete` szinkron); addig nem módosítod őket.
    - A tervek egymásra és a repó fájljaira repóbeli relatív hivatkozással mutatnak, nem külső
      dokumentumra.

12. **Átadás másik munkamenetnek** (tulajdonosi döntés, 2026-11-14). Ha a tulajdonos egy nyitott
    PR-t egy másik munkamenetre bíz (például egy új beszélgetésben: „jóváhagyom, vidd tovább”):
    - az új munkamenet az első push előtt a PR leírásába és egy PR-megjegyzésbe beírja:
      `Átadva: session_<régi> → session_<új>, tulajdonosi jóváhagyással, ÉÉÉÉ-HH-NN`;
    - a `Munkamenet:` sort nem kell átírni: az átadás utáni írót az `Átadva:` sor adja meg, ezt olvassa a
      `branch-ownership` check és a helyi push-őr is;
    - a régi munkamenet minden push előtt megnézi a PR leírását; ha átadták, nem pushol, hanem
      jelzi a tulajdonosnak;
    - ha a tulajdonos nem mondja ki az átadást, az új munkamenet nem nyúl a régi ágához: új ágat
      nyit a `main`-ből, vagy megkérdezi a tulajdonost.

13. **Gazda-átvétel** (tulajdonosi döntés, 2026-11-14).
    - Amikor a PR-t „Kész”-nek jelölöd, átadod a gazdának. A gazda az első írása (ághoz igazítás,
      ütközésfeloldás) előtt a PR leírásába és egy PR-megjegyzésbe beírja:
      `Gazda átvette: session_<gazda>, ÉÉÉÉ-HH-NN`. Ehhez nem kell külön tulajdonosi jóváhagyás.
    - Az `Átadva:`, `Gazda átvette:` és `Gazda visszaadta:` sorokban ember vagy más ügynök (R1.9) a
      `session_<…>` helyén a `Munkamenet:` sorának `<eszköz> – <név>` értékét írja. Az `Átadva:` sorban a
      régi tulajdonos után a `→` jön, vessző csak az új tulajdonos után áll (például
      `Átadva: Codex – István → session_<új>, tulajdonosi jóváhagyással, ÉÉÉÉ-HH-NN` és
      `Átadva: session_<régi> → Codex – István, tulajdonosi jóváhagyással, ÉÉÉÉ-HH-NN`); a gazda-sorokban a
      név után vessző és a dátum jön.
    - Átvétel után a PR ágára a gazda pushol, te nem. Ha javítást látsz szükségesnek,
      PR-megjegyzésben jelzed.
    - Hibát a gazda nem javít: visszaadja a PR-t (`Gazda visszaadta: session_<fejlesztő>,
      ÉÉÉÉ-HH-NN`), és onnantól megint te pusholsz, javítasz, és a hibátlan PR-t újra átadod.
    - **Kivétel:** a tulajdonos kérésére a gazda maga javíthat, ha a fejlesztő túlterhelt, és a
      PR-ra máshol szükség van. Ilyenkor a javítás előtt beírja: `Gazda javítja tulajdonosi
      kérésre: <ok>, ÉÉÉÉ-HH-NN`. A PR így is csak hibátlanul olvasztható be.
14. **Kihagyott fizikai teszt feljegyzése** (tulajdonosi döntés, 2026-11-22). Ha egy fizikai tesztet
    (referenciagépes mérés, valódi hardveres, kamerás, kijelzős vagy hálózati próba) a tulajdonos
    döntése alapján kihagysz, ugyanabban a munkamenetben vegyél fel róla egy sort a
    [`docs/development/deferred-physical-tests.md`](development/deferred-physical-tests.md)
    listába: mit kell mérni, a parancsot, a helyettesítő (pl. felhős) eredményt és az okot. A
    pótlólagos futtatás után az állapotot írd át, a sort ne töröld.

## 3. A gazda munkamódja (minden `/gazda` hívásnál)

0. **Minden hívás önálló.** A gazda a korábbi hívások eredményeire nem épít; minden tényt
   a `main` és a GitHub aktuális állapotából olvas újra.
1. **Állapotfelmérés** minden hívás elején (csak olvasás): nyitott PR-ok, az alapáguk, utolsó
   commit ideje, beolvaszthatóság a mostani `main`-re, teljes CI állapota, a PR-leírásokban
   jelzett kérések.
2. **Aktív PR-hoz nem nyúl:** ha az utolsó commit 3 óránál frissebb, vagy a leírás szerint még
   folyik a munka, kihagyja.
3. **Sorrendet javasol** a tulajdonosnak (`VISION.md` prioritása szerint: Qt6 először), és csak
   a tulajdonos által ugyanabban a hívásban jóváhagyott PR-okat olvasztja be, **egyenként**,
   vagy a tulajdonos kérésére **egy köteg-PR-ban** (§3a). Más gyűjtő-PR-t nem nyit.
4. Beolvasztás előtt: a PR ága (köteg esetén a köteg-ág) friss a `main`-nel (`update-branch`),
   a teljes CI (`cfa4-full-validation`) zöld **azon a fejen**.
   Ezt a kötelező `full-validation-gate` ellenőrzés technikailag is kikényszeríti (tulajdonosi
   döntés, 2026-10-31): csak akkor zöld, ha minden blokkoló teljes job azon a fejen ténylegesen
   lefutott és zöld. A Qt6 GUI-tesztek a GUI elkészültéig futnak, de nem blokkolnak.
   **CodeRabbit** (megszűnt, tulajdonosi döntés, 2026-12-24): a gazda nem ellenőriz CodeRabbit-kérést,
   check-runt vagy CodeRabbit-szálat (CFA4-CODERABBIT-001 6. fejezet). A PR, amely nem olvasztható be
   (piros kapu, ütközés, megválaszolatlan hiba), a „(c) frissíteni kell” kategóriába kerül, a gazda a
   PR-ban jelzi a fejlesztőnek; átvett PR-t visszaad (§2.13).
4a. **Ág-tulajdon:** a gazda a `cfa4-branch-ownership` checket is nézi. Idegen commitnál a PR a
   (c) kategóriába kerül, és a tulajdonosnak jelzi (§2.4). Fejlesztői PR ágára csak átvétel után
   ír (§2.13).
5. Ha egy PR-t egy másik kivált, a gazda lezárja, és a megjegyzésben megnevezi, melyik váltotta ki.
6. Minden hívás eredményét egy sorban beírja a [`docs/coordination-log.md`](coordination-log.md)-be.
7. Ágat nem töröl (a munkamenetek nem kapnak rá engedélyt): a törölhető ágak listáját átadja
   a tulajdonosnak.
8. **Átfedés vagy ütközés két projekt között** (§2.8): a tulajdonossal együtt dönt, a döntést
   egy sorban a [`docs/coordination-log.md`](coordination-log.md)-be írja, és az érintett
   munkameneteknek a PR-jukban jelzi. A döntés ezután kötelező.
9. A feladat végén rövid jelentést ad, és **megáll**. Ütemezett vagy ismétlődő ellenőrzést nem hoz létre.

## 3a. Köteg-PR (tulajdonosi döntés, 2026-11-08)

A `main` szabálysora szerint egy PR csak a `main`-nel naprakészen olvasztható be, így minden
beolvasztás elavultatja a többi PR-t, és mindegyikre újra lefut a kb. 2 órás teljes validáció.
A köteg-PR-ral több jóváhagyott PR-ra **egy** teljes validáció jut. A GitHub merge queue a
személyes fiók alatti tárolóban nem érhető el, ezért a kötegelést a gazda végzi.

1. **Indítás:** `/gazda köteg #12 #15 #18` – a tulajdonos által ebben a hívásban jóváhagyott
   PR-ok, alapból 3–8 darab (a tulajdonos kisebbet is kérhet). Aktív PR (§3.2) nem kerül bele.
2. **Összerakás:** `scripts/dev/gazda-koteg.sh #12 #15 #18`. A mostani `main`-ből nyit egy
   `koteg/ÉÉÉÉHHNN-N` ágat, a PR-okat a megadott sorrendben, egyenként, merge committal rárakja,
   az ütközőket kihagyja és kiírja, majd köteg-PR-t nyit a `main`-re a `cfa4-full-validation`
   címkével. A köteg-ágra csak a gazda pushol; az eredeti PR-ok ágához nem nyúl.
3. **Zöld `full-validation-gate` esetén** a gazda a köteg-PR-t **merge committal** olvasztja be
   (squash és rebase tilos). Így az eredeti PR-ok fejei a `main`-be kerülnek, és a GitHub azokat
   magától beolvasztottnak jelöli. Utána ellenőrzi, hogy minden bekerült PR „Merged”; ha egy PR-ra
   közben új commit jött, az nyitva marad, ezt jelenti.
4. **Ha a `main` közben elmozdult:** a köteg-ágat frissíti (`update-branch`), és a címke
   levételével és újra feltételével újraindítja a teljes validációt.
5. **Piros kapu esetén:** a hibás jobból és tesztből megkeresi az okozó PR-t, kiveszi, és új
   köteget rak össze nélküle. Ha nem egyértelmű, a köteget kettébontja, és a két felét külön
   köteg-PR-ban validálja. A kivett PR szerzőjének a PR-jában jelzi az okot.
6. **Saját beolvasztási kivétellel dolgozó munkamenet** (pl. az upstream-sync): amíg nyitott
   köteg-PR van, nem olvaszt be a `main`-be (az a köteg validációját érvénytelenítené); a PR-ját
   a következő kötegbe kéri a leírásában, vagy a köteg beolvasztása után olvaszt be.

## 3b. Nincs merge queue; a main védelme (tulajdonosi döntés, 2026-12-05)

A tároló (`ubuntuokos/CFA4-AI_modules`) személyes fiók alatt van, ott a GitHub merge queue nem elérhető, és a
tároló szervezetbe vitele nem történik meg. A `main` szabálysora (ruleset, 2026-12-08): PR kötelező, a `cfa4-gate`
kötelező, törlés és force-push tiltva; a szabálysor nem `strict`.

1. A `full-validation-gate` ebben a tárolóban címke nélkül zöld, de ekkor a teljes validáció nem fut: az a
   `cfa4-full-validation` címkével (vagy `workflow_dispatch`-csel) fut, és csak a PR aktuális fején zöld eredmény számít.
   Új commit után a gate a teljes validáció nélkül is zöld maradhat: ilyenkor a címkét újra fel kell tenni, vagy
   `workflow_dispatch`-et kell indítani.
2. A címkét csak a gazda teszi fel (§3.2); a beolvasztáshoz István jóváhagyása kell (§3.4).
3. A szabálysor csak a `cfa4-gate`-et követeli meg; a többi kaput (köztük a `full-validation-gate`-et) a gazda a
   beolvasztás előtt a PR aktuális fején ellenőrzi ([`docs/rules/platform.md`](rules/platform.md): „Verify all jobs before merge”).
4. A `merge_group` ág a workflow-kban megmaradt, de nincs használatban.

## 3c. SDK-k (CFA4-sdk; tulajdonosi döntés, 2026-12-12)

- Az SDK-t külön tároló és külön beolvasztási gazda viszi (az editor és az AI_modules gazdájától független). Az editor és az AI_modules fejlesztője SDK-fájlhoz nem nyúl a saját PR-jában; SDK-változást az SDK tárolóban kér/végez, az ottani szabályok szerint.
- A protokoll és a sémák szerződés (SDK `AGENTS.md` 2. pont): protokollváltozás = új protokoll-/manifestverzió. Ha az editor vagy az AI_modules változása protokollverziót érint, előbb az SDK PR kerül be (a gazda időrendje szerint), utána az a PR, amelyik az új verziót használja. A függést a PR leírásában kell jelölni (`Függ: CFA4-sdk #N`), és az érintett gazdák egyeztetnek, a fejlesztők nem.
- Az SDK másolata az AI_modulesban (ha van) az SDK tároló `main`-jéhez igazodik, nem fordítva. Eltérést az AI_modules gazdája jelzi az SDK gazdának.
- Licenc: az SDK MIT OR Apache-2.0, GPL-es kód nem kerülhet bele a CFA4-ből; ha az editor kódját SDK-ba kellene átvenni, frissen kell megírni (SDK `AGENTS.md` 1. pont).
- Az AI-workerek az SDK protokoll-verzióját a `manifest`-ben jelölik; a protokoll-verziót emelő AI_modules PR-t az SDK gazda jóváhagyott, beolvadt PR-ja után lehet a mainbe olvasztani.
- Szóhasználat: a protokollban a „gazda” a CFA4 alkalmazás (a workerek ellenében); a szabályokban a „beolvasztási gazda” az, aki a `main`-be olvaszt.

## 4. Ágak

A GitHubon be van kapcsolva az „Automatically delete head branches”. Ha egy beolvasztott PR ága
mégis megmarad, a gazda felveszi a tulajdonosnak átadott törölhető ágak listájára (§3.7).

## 5. A gazda hívása

- `/gazda` – állapotfelmérés és beolvasztási javaslat, utána megáll.
- `/gazda <utasítás>` – csak az adott utasítást hajtja végre (pl. `/gazda mergeld a #123-at`).
- `/gazda köteg #12 #15 #18` – a felsorolt PR-ok egy köteg-PR-ban, egy teljes validációval (§3a).

A szerep teljes leírása: [`.claude/skills/gazda/SKILL.md`](../.claude/skills/gazda/SKILL.md).
A tulajdonos minden sikeres feladat után `/clear`-rel üríti a gazda munkamenetet.
Időzített gazda-ellenőrzés nincs.
