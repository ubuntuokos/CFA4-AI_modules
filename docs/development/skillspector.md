# SkillSpector használata Claude Code-ból

## Cél

A CFA4 projekt-szintű Claude Code-skillje a külső agent skill-ek felhasználás előtti felülvizsgálatát segíti. A parancs kézi indítású:

    /cfa4-skill-review <helyi skill-útvonal>

A skill nem telepíti és nem futtatja a célkódot, nem írja át a célkönyvtárat, és nem indít külön Claude CLI-szolgáltatót. A Claude Code a meglévő munkamenetben végzi a forrásalapú áttekintést.

## Támogatott környezet

- **A felhős Claude Code-munkamenetek** (tulajdonosi döntés, 2026-10-30): a SkillSpector ott fut, a fejlesztő gépére nem kell telepíteni. A munkakörnyezet jelenleg Ubuntu 24.04.5, x86_64.
- Minden új felhős munkamenetben egyszer telepíteni kell (a venv nem marad meg a munkamenetek között); ehhez GitHub- és PyPI-elérés kell.
- Python 3.12, 3.13 vagy 3.14, saját virtuális környezetben.
- SkillSpector 2.13.7, rögzített commit és hash-zárolt függőségek.
- Claude Code projekt-skill útvonala: `.claude/skills/cfa4-skill-review/SKILL.md`.

A SkillSpector futtatókörnyezete (a venv) nincs telepítve rendszer-Pythonba, és **egyik CFA4-csomagba sem kerül bele**; nem változtatja meg a CFA4 vagy az upstream szülőprojekt telepítéseit. Ez a fejezet a fejlesztői használatot írja le. A termékben (SKILLEVALUATOR-001 FINAL 1.3, 15. fejezet) a csomagok csak a telepítőt (`install-scanner`), a hash-zárolt függőséglistákat és a licencfájlokat hordozzák; a SkillSpector a felhasználó kérésére települ (lásd „Csomagolt telepítés” alább).

## Kifejezett telepítés

A telepítés csak akkor történik meg, ha a fejlesztő külön elindítja a telepítőparancsot:

    bash scripts/dev/install-skillspector.sh

A SkillSpector **nincs fent a PyPI-n**. A szkript a GitHubon közzétett v2.13.7 címke commitját (`c323ad4c43e3c8f2de051572cc25b2711d11e648`) telepíti egy elkülönített venv-be: előbb a függőségek a `docs/development/skillevaluator/skillspector-2.13.7.lock` fájlból (`pip install --require-hashes -r`), majd maga a SkillSpector `--no-deps` mellett a rögzített commitról; ehhez `git` kell. Ha a telepítés nem fejeződik be, a szkript csak az általa ebben a futásban létrehozott venv-et törli. Alapértelmezett helye:

    ${XDG_DATA_HOME:-~/.local/share}/cfa4/tools/skillspector/2.13.7/venv

A CFA4_SKILLSPECTOR_HOME változóval a cfa4/tools gyökérkönyvtár külön megadható. A szkript nem használ sudo-t, nem aktiválja a venv-et a shellben, nem frissít meglévő telepítést, és a célkönyvtáron kívül nem ír.

A tranzitív függőségek hash-zároltak (76 csomag, SkillEvaluator D3.0), de ez fejlesztői, egyedi használatú eszköz marad; nem szabad a CFA4 kiadási csomagjába vagy általános CI-kapujába tenni. Telepítés után a pip check lefut, majd a CLI verziója megjelenik.

## Kézi CLI-használat

A lokális célkönyvtár vizsgálata a wrapperen keresztül történik:

    bash scripts/dev/skillspector.sh scan /abszolut/utvonal/a/skillhez --no-llm --fail-on-incomplete --format json --output /tmp/skill-review.json

A parancs a rögzített, elkülönített venv binárisát használja; nem esik vissza a PATH-on talált másik skillspectorra. Ha a bináris hiányzik, a wrapper leáll, és megadja a kifejezett telepítési parancsot. A telepítést nem indítja el.

Az online OSV.dev ellenőrzés a függőségi neveket és verziókat továbbíthatja. Offline vagy részleges elemzés nem tekinthető teljes ellenőrzésnek. A szkenner nem futtatja a vizsgált skillt; ez nem bizonyítja, hogy a skill futtatáskor biztonságos.

**Elszigetelés (S3-2).** A `skillqa` a szkennert csak a `cfa4-skillscan-launch` indítóval futtatja (`ProcessKind::SkillScanner`, Landlock + seccomp): csak a vizsgált skill-mappát és a saját programfájljait olvashatja, csak a saját munkamappájába írhat, hálózata nincs, és csak a megadott interpretert indíthatja. Az indító helye: `CFA4_SKILLSCAN_LAUNCHER`, a csomagban `<prefix>/bin/` (a `.deb` és a tarball is szállítja), fejlesztői fán `target/release/`. Indító nélkül, vagy ha a kernel nem tud szigetelni, a szkenner el sem indul: az eredmény `SCAN_UNCONFINED`, nem teljes, soha nem PASS. Mivel nincs hálózat, az OSV.dev-ellenőrzés nem fut, a vizsgálat `partial` lehet.

## Adatkezelés

Az alapbeállítás LLM nélküli szkennelés. Claude Code forrásellenőrzésekor a vizsgált fájlok tartalma a Claude-munkamenet része lesz. A skill nem állít be ANTHROPIC_API_KEY-t, nem választja át a SKILLSPECTOR_PROVIDER értéket, és nem használja a SkillSpector claude_cli szolgáltatóját. A külön Claude CLI-hívások többletköltsége így elkerülhető.

A jelentést egyedi, védett ideiglenes fájlba kell írni, a felülvizsgálat végén pedig csak ezt a jelentésfájlt szabad törölni. A nyers jelentés ne kerüljön automatikusan commitba vagy megosztott CI-artifaktumba.

## Verdict- és hibaszabályok

- **A `SAFE` ajánlás önmagában nem APPROVE.** A 2.13.7 kimenetében az `analysis_completeness` mezők (`is_complete`, `status`) döntenek: csak `is_complete: true` és lezárt forrásfelülvizsgálat adhat APPROVE-ot; a `complete_with_caveats` kifogásait külön kell mérlegelni.
- APPROVE csak teljes statikus lefedettség és lezárt forrásfelülvizsgálat esetén adható.
- CAUTION emberi döntést igényel; ide tartozik minden hiányos vagy nem futott szkennelés.
- REJECT indokolt, ha a forrás rosszindulatú vagy megtévesztő, illetve megmagyarázatlan kritikus viselkedést mutat.
- A SkillSpector pontszámát és ajánlását együtt kell olvasni a konkrét bizonyítékokkal. Az alapértelmezett folyamat kifejezetten hiányos elemzésnél sikertelen kilépési kódot kér.
- A skill tartalmát és parancsfájljait nem szabad futtatni vagy módosítani. Baseline kivétel nem készül automatikusan.

## Telepítés frissítése

A verzióváltás külön felülvizsgálatot igényel: ellenőrizni kell az új kiadást, Python-tartományt, licencet és függőségeket; módosítani kell a verziózott telepítési útvonalat, a tesztet és ezt a dokumentumot; majd egy felhős Claude Code-munkamenetben validálni kell. Nincs automatikus frissítés.

## Validációs feljegyzés (2026-10-30)

Környezet: **felhős Claude Code-munkamenet** (a célkörnyezet), Ubuntu 24.04.5, Python 3.13.18, x86_64.

| Ellenőrzés | Eredmény |
|---|---|
| Telepítés `pip install skillspector==2.13.2` (az első változat) | FAIL: a csomag nincs a PyPI-n |
| Telepítés a rögzített GitHub-commitról | OK: `SkillSpector v2.13.2`, `pip check`: nincs hiba |
| Ismételt futtatás | OK: a meglévő, egyező verziót nem módosítja |
| Megszakadt telepítés (elérhetetlen csomagindex) | OK: kilépési kód 1, félkész venv nem marad |
| `scan .claude/skills/cfa4-skill-review --no-llm --fail-on-incomplete` | kilépési kód 1; score 8, LOW, ajánlás CAUTION; lefedettség 100%, státusz `partial` (a skill a repó saját fájljaira hivatkozik, ezek nincsenek a skillkönyvtárban); 1 MEDIUM találat (AS3, 9. sor): a forrásmegjelölésben szereplő upstream útvonal – kézi felülvizsgálat szerint nem skill-felsorolás |
| `scan .agents/skills/cfa4-elephant --no-llm --fail-on-incomplete` | kilépési kód 1; score 0, LOW, CAUTION; lefedettség 100%, státusz `partial` (ugyanezen okból); találat nincs |
| Claude Code 2.1.314: `/cfa4-skill-review .agents/skills/cfa4-elephant` | OK: a parancsot felismerte, a wrapperrel futtatta a vizsgálatot, a célt nem futtatta; magyar jelentés, Verdict: **CAUTION** (lefedettség hiányos a repóra mutató hivatkozások miatt, találat nincs) |

A `partial` státusz és a CAUTION a tervezett, biztonságos viselkedés: hiányos elemzésre a folyamat nem ad APPROVE-ot.

## Forrás és licenc

A CLI a NVIDIA SkillSpector v2.13.7 kiadását rögzíti (tag commit: c323ad4c43e3c8f2de051572cc25b2711d11e648). A CFA4-skill a projekt Skill Inspector útmutatójának magyar, CFA4-specifikus adaptációja a 54921c8c7c23008c8af2328d5ab492a904b6ece4 revízióból. Az upstream licenc Apache-2.0; a CFA4-ben található licencszöveg a LICENSE-APACHE fájlban, az átvétel nyilvántartása a docs/licensing.md fájlban van.

## Frissítés 2.13.2 → 2.13.7 (SkillEvaluator D3.0, 2026-12)

A frissítés külön PR-ban történt (FINAL 1.2 D-Q5). Változások: hash-zárolt függőségek a telepítőben, rögzített commit `c323ad4c43e3c8f2de051572cc25b2711d11e648`, új verziót váró runner és teszt. A D0 mérése szerint (3.13 és 3.14) a 2.13.7 a `cfa4-elephant` skillre `SAFE`/`complete_with_caveats` eredményt ad, míg a 2.13.2 `CAUTION`/`partial`-t; a JSON-szerkezet eltérhet, az adapter (D3) ezért a lefedettségi mezőkre épül.

**Validálva (2026-12-20, PK-0):** a telepítés és a két példa skill vizsgálata nyilvános klónból lefutott (Ubuntu 24.04, Python 3.13): a `v2.13.7` címke a rögzített commitra mutat, a `pip check` tiszta, a `scan` eredménye `complete_with_caveats` (1, illetve 0 találat), egyezik a D0 méréssel. A célgép (Ubuntu 26.04) mérései a `docs/development/deferred-physical-tests.md` soraiban várnak.

## Csomagolt telepítés (PK-2, PK-3, PK-5)

A CFA4-csomagokban (deb, tar.gz) a `lib/cfa4/skills/install-scanner` telepíti a SkillSpectort **a felhasználó kérésére**; a futtatókörnyezet sosem része a csomagnak.

- **Online:** `install-scanner` (a rögzített commitot tölti le, a forrás SHA-256-ját ellenőrzi, `--require-hashes` mellett telepít).
- **Offline:** előbb `install-scanner --prepare-wheelhouse DIR` egy hálózattal rendelkező gépen, majd `install-scanner --wheelhouse DIR`; a második nem használ hálózatot és nincs tartalék letöltés.
- **Eltávolítás:** `install-scanner --remove 2.13.7` csak a telepítő által létrehozott (`.cfa4-managed` jelölésű) könyvtárat törli.
- **Licenc:** a SkillSpector licence és értesítései, valamint a függőségleltár a `usr/share/doc/cfa4/skillspector/` alatt van (három függőség MPL-2.0: certifi, orjson, pathspec).
- **A csomag eltávolítása** a rendszerfájlokat törli, a felhasználói adatot (registry, scanner) nem; a megőrzés a felhasználó döntése.
- **Registry-tartalom törlése:** `skill.delete` (`confirm: true`, opcionális `reason`). Először auditsor készül (az elem hash-e és az esemény, tartalom nélkül; audit nélkül a törlés nem fut le), majd a skill teljes registry-bejegyzése (tartalom, jelentések, állapotnapló) törlődik; csak egy tartalom nélküli sírkő marad a `.deleted/tombstones.jsonl` fájlban (hash, idő, szereplő típusa, korábbi állapot). Aktív skill nem törölhető: előbb ki kell kapcsolni.
- **Telepítés a harness-ba (P4b, terv 23. fejezet):** `skill.harness.install` / `skill.harness.uninstall` (`harness` alap: `claude-code`, `scope`: `user` = `~/.claude/skills` vagy `project` + `project_dir` = `<projekt>/.claude/skills`). Alapból szárazfutás (kiírja, mit másolna hova, nem ír); a tényleges másoláshoz `dry_run: false` **és** `confirm: true` kell. Csak olyan skill telepíthető, amelynek az utolsó kapuja PASS vagy WARN, állapota `approved`/`active`, nem karanténban van és nem felülbírálással aktivált; `NOT_TESTED`/`UNSUPPORTED` harness elutasítva. Meglévő azonos nevű skillt csak `overwrite: true` ír felül. Útvonal-ellenőrzés (nincs `..`, szimbolikus link, a név biztonságos mappanév), másolás a registry-másolat bájtjaiból, futtatási jog nélkül, másolás előtt és után hash-ellenőrzés. Minden telepítés és szárazfutás auditsor (audit nélkül nem fut), a telepítések az `installs.jsonl` naplóba kerülnek; az eltávolítás csak naplózott, változatlan telepítést töröl. A karantén, a kikapcsolás és a `review`/`blocked` eredményű kapu a sértetlen telepített másolatokat maga is eltávolítja; a módosított másolat marad, `left_behind` listában (`SKILL_INSTALL_LEFT_BEHIND`). A `skill.report` az `installs` mezőben mutatja a másolatok állapotát (`intact`, `changed`, `missing`, `replaced`); sértetlen másolat mellett a törlés `SKILL_STILL_INSTALLED` hibát ad. A harness már futó munkamenete a skillt a kontextusában tovább tarthatja.
- **Frissítés (SM-2):** ha a registryben van azonos nevű változat, a jelentés `previous` blokkja mutatja az eltérést (fájlok, `allowed-tools`, új futtatható fájlok, új és megszűnt megállapítások). Nevenként egy változat lehet aktív: az új aktiválása kikapcsolja a régit (`deactivated` a válaszban), a régi telepített másolatai lekerülnek. Visszaállás: a régi bejegyzésen `gate`, `activate`, `harness.install`. Hibakódok: `INSTALL_NOT_APPROVED`, `INSTALL_TARGET_UNSUPPORTED`, `INSTALL_EXISTS`, `INSTALL_PATH_ESCAPE`, `INSTALL_HASH_MISMATCH`, `UNINSTALL_NOT_OURS`. A `skill.review` (a panel „Átnézés…” gombja; a `skill.files` csak olvas) és a `skill.harness.install` `human_only` (R5.12, editor ADR 0026, 1. módosítás), a `skill.activate`, `skill.release` és `skill.delete` parancsokkal együtt: MCP-n, `cfa4-cli`-n, vezérlőcsatornán és AI-jobból `HUMAN_ONLY` hibát adnak, csak a GUI saját gesztus-útja futtatja őket. Amíg nincs skill-panel, az ember a `python -m cfa4_devtools.skillqa` parancssorát használja. A naplóbeli szereplőt az engine adja (`os_user` a GUI-útról, egyébként `agent`), a hívó nem. Nyelv: `skills.install` névtér (hu, es).
- **Skill készítése (18.3):** a panel „Új skill…”, „Módosítás…” és „Összevonás…” gombja vázlatot készít (`skill.draft`, a `skill.drafts` listázza) a nyilvántartás melletti `skill-drafts` mappában (0700); nyilvántartott bejegyzés nem változik. Összevonáskor a források törzse egymás után kerül az új `SKILL.md`-be, a többi fájljuk `parts/<név>/` alá, a hivatkozások elé a mappa kerül, az engedélyezett eszközök a források uniója. Mentés a `skill.import` (eredet `created in CFA4`, a manifestben `derived_from`); az eredmény `imported` állapotú, a teljes lánc elölről fut.
- **Nyelv:** a parancscímkék és a hibaszövegek minden teljes nyelven fordítva vannak (`i18n/<nyelv>.tsv`).
