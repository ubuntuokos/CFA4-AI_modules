# CFA4-DEV-NVIDIA-SKILLEVALUATOR-001 – D1: skill intake és parser

> **Állapot:** JÓVÁHAGYVA (István, 2026-11-29) · **Munkacsomag:** D1 · **Kapcsolódik:** FINAL 1.1 terv, P-réteg részterv FINAL 1.0
> · **Kód:** `python/cfa4_devtools/skillqa/`, tesztek: `python/tests/test_skillqa_intake.py`
> Jóváhagyott eltérések a P-réteg szerződésétől: `state.jsonl` a `state.json` helyett; új hibakódok (`SKILL_IO_ERROR`,
> `SKILLQA_BAD_ARGUMENTS`, `SKILLQA_INTERNAL`). A registry másolata csak a tulajdonosé (0600/0700).

**Terv:** CFA4-DEV-NVIDIA-SKILLEVALUATOR-001 FINAL 1.1, D1 munkacsomag. Korlátok: a tulajdonos jóváhagyta (2026-11-29).
Kód: `python/cfa4_devtools/skillqa/`, tesztek: `python/tests/test_skillqa_intake.py`.

## Használat

    python -m cfa4_devtools.skillqa import <skill-könyvtár> [--origin CÍMKE] [--registry KÖNYVTÁR] --json
    python -m cfa4_devtools.skillqa list [--registry KÖNYVTÁR] --json

A kimenet **egyetlen JSON-objektum** a stdout-on (`cfa4.skillqa.result/1`: `ok`, `code`, `detail`, `data`); a belépő
soha nem dob kivételt, a hiba is boríték. Kilépési kód 0, ha a boríték érvényes. A skill soha nem fut le.

## Mit tesz az import

1. A gyökérkönyvtárat és minden bejegyzést **végrehajtás nélkül** olvassa; `SKILL.md` kötelező a gyökérben.
2. Korlátok: legfeljebb **200 fájl**, **5 MB** összméret, **8 szint** mélység; túllépés: `SKILL_LIMIT_EXCEEDED`.
3. **Szimbolikus link** (a gyökéren belül is) → `SKILL_PATH_ESCAPE`; speciális fájl (fifo, eszköz, socket) vagy nem UTF-8
   fájlnév → `SKILL_INVALID_ARCHIVE`. A fájlokat `O_NOFOLLOW`-val nyitja és megnyitás után ellenőrzi.
4. A gyökér `.git` könyvtára kimarad; a HEAD commitot `git` futtatása nélkül, fájlból olvassa (`origin.git_commit`).
5. Azonosító: `input_sha256` = a rendezett (útvonal, fájl-SHA-256) lista SHA-256-ja; független a helytől, az mtime-tól és a jogosultságoktól.
6. A frontmatterből `name`, `description`, `license` kiolvasása **jelzésként**; furcsaság (hiányzó, lezáratlan, ismétlődő
   kulcs, túl hosszú) `intake_notes`, nem hiba. A szigorú YAML-validáció a D2 feladata.

## Registry elrendezés (a P szál javaslatából, egy eltéréssel)

    <gyökér>/<input_sha256>/manifest.json   forrás, eredet, jegyzetek (cfa4.skillqa.manifest/1)
    <gyökér>/<input_sha256>/source/...      érintetlen másolat: fájlok 0600, könyvtárak 0700 (csak a tulajdonosé, fájlon nincs futtatási bit)
    <gyökér>/<input_sha256>/state.jsonl     csak hozzáfűzött állapotnapló

Gyökér: `$CFA4_SKILLS_HOME`, különben `${XDG_DATA_HOME:-~/.local/share}/cfa4/skills`. Az import atomi (ideiglenes könyvtár +
`rename`) és idempotens: ugyanaz a tartalom egyszer tárolódik (`already_imported: true`). **Eltérés a javaslattól:**
`state.json` helyett `state.jsonl`, mert JSON-tömb hozzáfűzése átírást jelentene; a naplónak hozzáfűzöttnek kell lennie.

## Hibakódok (angol, stabil)

`SKILL_NOT_FOUND`, `SKILL_INVALID_ARCHIVE`, `SKILL_LIMIT_EXCEEDED`, `SKILL_PATH_ESCAPE` (a P szál listájából), továbbá
újak: `SKILL_IO_ERROR` (lemez-, jogosultsági hiba), `SKILLQA_BAD_ARGUMENTS`, `SKILLQA_INTERNAL` (váratlan hiba, csak a
kivétel típusával). A P szál `SKILLQA_CRASHED` kódját a hívó adja, ha a belépő nem ad érvényes borítékot.

## Ami még nincs (későbbi munkacsomagok)

- **Audit** (`cfa4_audit` adapter, „auditköteles művelet nem hajtható végre, ha a napló nem írható”): D4. Az állapotnapló most helyi.
- Git URL import: csak a `cfa4-fetch` útján, külön engedéllyel (a P réteg dönt a letöltés módjáról).
- Validáció, SkillSpector, gate, jelentés: D2–D5.
