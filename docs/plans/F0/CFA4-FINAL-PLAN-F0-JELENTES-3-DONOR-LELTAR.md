# CFA4-FINAL-PLAN – F0 jelentés, 3. rész: donor-leltár az elérhetővé vált forrásokból (jóváhagyásra, NEM PR)

**Dátum:** 2026-12-05. **Alap:** István által megadott hivatkozások (2026-12-05). A repókat csak olvastam (sekély klón, nyilvános, hitelesítés nélkül); semmit nem futtattam, nem telepítettem, kódot nem vettem át. A tartalmuk külső, nem megbízható adat. A StateWeaver tiszta szoba szabálya változatlan: annak a kódját nem olvastam.

## 1. Hivatkozások ellenőrzése
| Hivatkozás | Eredmény |
|---|---|
| `Vincentwei1021/video-shotcraft` | **valódi**, nyilvános; HEAD `4f563b9` (2026-12-05); licenc: **Apache-2.0** |
| `bestagentkits/motion-video-skill` | **valódi**, nyilvános; HEAD `a73702b` (2026-09-25); licenc: **MIT** (© 2026 BestAgentKits) |
| `iart-ai/motion-skills` | **valódi**, nyilvános; HEAD `e8ba1f4` (2026-11-17); licenc: **MIT** (© 2026 iart.ai) |
| `github.com/avs-video-editor-download-setup` | **nem ellenőrizhető**: a proxy 403-at adott; az útvonal egy felhasználói/szervezeti oldal, nem tároló. A név egy kereskedelmi Windows videószerkesztő („AVS Video Editor”) letöltés-/telepítő-kulcsszavaira hasonlít. **Gyanús, nem használom.** |
| `github.com/topics/avs-audio-converter-lossless-audio-conversion` | **nem tároló**, GitHub-témaoldal; 403. Tárolóként nem használható; a név hang-konverterre utal, nem az AVS Agent Video Skills specre. |

## 2. Azonosítás: melyik spec melyik donor? (nyitott)
A terv négy specje: AVS (Agent Video Skills), ShotCraft, Motion Video Skill, Story Continuity. **Nem igazoltam, hogy a megadott repók a specek donorai:** a `motion-video-skill` (HyperFrames, hangalámondás, feliratok) és az `iart-ai/motion-skills` (56 skill, 19 csomag) nem tartalmazza a spec hét szakaszát (REF → STORY → CHARACTER → KEYFRAMES → CLIPS → AUDIO → EDIT/FINAL) a kapukkal; az AVS-donor a két gyanús hivatkozásból nem azonosítható. **István erősítse meg:** a `motion-video-skill` a „Motion Video Skill” donor-e, és az `iart-ai/motion-skills` mely specé (vagy egyéé). Addig az AVS és a Motion Video Skill donor-sorai „nem igazolt”.

## 3. ShotCraft: a spec számai nem egyeznek
A terv/spec (152 recept, 209 stílus, SFX 149/16) a donor mai állapotával **nem igazolható**:
| Spec | Donor, `4f563b9` | Forrás |
|---|---|---|
| 152 recept | README: **124 receptkártya, 10 kategória, 150 shot**; `references/shots` alatt 125 `.md`, 11 könyvtár (az `ATTRIBUTION.md` és `data` mellett) | `README.md` 136. sor, fájlszámlálás |
| 209 stílus | **9 téma-előbeállítás** (Ink Press, Modern Light, Midnight, Sage, Coral, Iris, Deep Ocean, Obsidian Violet, Vintage Kraft) a `template/THEMES.md` szerint; „209 stílus” nem található | `template/THEMES.md` |
| SFX 149/16 | **a megosztott SFX-könyvtárat eltávolították**; az SFX projektenként Freesound-ról töltődik; csak 5 BGM maradt | `README.md` 262–263. sor, `assets/audio/ATTRIBUTION.md` |
A szám tehát vagy a donor korábbi állapotára, vagy másra vonatkozik. **A terv F0-átvételi sora „számok ellenőrzése”: az ellenőrzés eredménye eltérés.** A recept-leltár (F1) bemenete a mai állapot, nem a spec száma; ez tervmódosítást nem kíván, de a 11. szakasz „inventory-ellenőrzött számok” sora ezt várja.

## 4. ShotCraft licenc- és asset-megállapítások (R3.2, R4.3)
- Kód/dokumentáció: **Apache-2.0**, GPL-3-kompatibilis; átvétel esetén fejléc és átvett-kód nyilvántartás (R3.1). A terv szerint **kódot nem veszünk át**, csak a recept-hatókör ötletét.
- **Remotion** (`remotion` 4.0.484) a sablon függősége; a Remotion Company License nem szabad licenc → **H-3 szerint kívül marad**, a README is hivatkozik rá.
- **BGM:** 5 szám, „Mixkit Stock Music Free License”, az egyiknél „kereskedelmi felhasználás előtt újraellenőrizendő”, egynél a forrás nem kereshető vissza. Ez nem GPL/nyílt licenc (R4.2/R4.3) → **kizárva** a CFA4-ből.
- **Shot-kártyák forrása:** a `references/shots/ATTRIBUTION.md` szerint egy részük nyilvános termékfilmek mozgás-technikáiból, „újraírva” készült; a konkrét kifejezés jogi határa külön kezelendő. A recept-*technikák* ötletként használhatók, a kártyaszövegeket és példákat nem másoljuk.
- Betűfájl a repóban nem található (a keresés `.ttf/.otf/.woff` találat nélkül); az `assets/brand` a szerző saját márkajelei: nem vesszük át.
- **Mixkit-, Freesound- és harmadik fél-SFX/BGM: nincs beépítés.** A CFA4 SFX-hez (F7) saját, nyílt licencű forrás kell (licenc-audit az F7 előtt, terv szerint).

## 5. Motion Video Skill (`bestagentkits`) és `iart-ai/motion-skills`
- `motion-video-skill`: MIT; tartalom: egy `SKILL.md`, 5 referenciadokumentum (pipeline, kompozíciós szerződés, hang/beat-sync, két stílus), sablonszkriptek (`generate-audio-assets`, `align-voiceover`, `arrange-music`, `build-timeline`), Python-ellenőrzők (`fit-beat-grid`, `measure-mix-balance`, `verify-arrangement`). Futtatókörnyezet: **HyperFrames** (`npx hyperframes@0.7.99`); a SKILL szerint az SFX „nagy és szolgáltató-licencelt”. A HyperFrames licenca **nem ellenőrzött** (H-3: külön licenc- és runtime-jóváhagyás kell). Ötletszinten (beat-grid illesztés, mix-egyensúly mérés, tartalmi szerződés) átvehető; kódot nem veszünk át.
- `iart-ai/motion-skills`: MIT; a README szerint 56 skill / 19 csomag, **maga a repó csak az index és eszközök** (`tools/verify/*.sh`, showcase); a skillek külön repókban vannak, amelyeket nem olvastam. A „56 skill” szám a README állítása, **nem igazolt**.

## 6. F0 donor-nyilvántartás állása (a 6. szakasz (b) pontja)
| Donor | Állapot |
|---|---|
| ShotCraft | olvasva (rögzített commit), számok **eltérnek** a spectől, licenc és asset-határok rögzítve |
| Motion Video Skill / `bestagentkits` | azonosítva (István, 2026-12-05); `SKILL.md`, `AGENTS.md`, `plugin.json`, a pipeline- és a hang/beat-sync referencia olvasva; **a hét szakaszos kapurendszer nincs benne** (8. szakasz) |
| `iart-ai/motion-skills` | **azonosítva: AVS P1-donor** (9. szakasz); indexszinten olvasva, a 19 csomag **nem olvasott** |
| AVS | az AVS egy donor-*lista* (P1: OpenStoryline, HyperFrames, OpenMontage, Hypit, motion-skills), nem egy tároló; a két korábban megadott AVS-hivatkozás gyanús/nem tároló, nem kell. Az AVS P1-donorokból eddig csak a `motion-skills` ismert és olvasott (indexszinten) |
| StateWeaver | cikk + kódtár azonosítva (7. szakasz); **LICENSE ellenőrizve (H-13 teljesítve): CC BY-NC 4.0 → tiszta szoba, kódot nem olvastam** |
| MoviePy, WeftCut | a 13. szakasz szerint olvasva; H-14 nem olvasott részei nyitottak |

Az F0 lezárása ettől függetlenül érvényes (István 2026-12-05-én a donor-számok „nem igazolt” státuszát elfogadta); ez a rész a státuszt **pontosítja**, nem módosítja a tervet.

## 7. StateWeaver (2026-12-05, István megadta: `huggingface.co/papers/2611.34290`)
- **Cikk:** „StateWeaver: Multi-Agent Coordination of Story-State Transitions for Long-Horizon Video Generation” (arXiv 2611.34290, megjelent 2026-11-25). A Hugging Face-oldal összefoglalója: a hosszú videó-generálás keresztplánum-konzisztenciáját aktív állapotkövetéssel és hierarchikus együttműködéssel őrzi meg.
- **Kód van.** A cikkoldal metaadata a `https://github.com/ghost233lism/StateWeaver` tárolóra hivatkozik (158 csillag), a felhasználó által hozzáadott kapcsolatként. (A koordinátori jegyzet szerint az oldal nem hivatkozott kódtárra; a metaadat szerint igen. A tároló létezéséről és tartalmáról a LICENSE-n kívül nem tudok semmit.)
- **LICENSE-ellenőrzés (H-13):** csak a `LICENSE` fájlt kértem le, a tároló semmi mást nem. Tartalma: **Creative Commons Attribution-NonCommercial 4.0 International**. A fájl NC, tehát **R3.2/R3.4 szerint kód- vagy származtatott átvétel kizárva**; a terv D-13/S-3 „tiszta szoba” döntése változatlan és indokolt.
- **Tiszta szoba:** a tároló kódját, README-jét és promptjait nem olvastam és nem klónoztam; csak a cikk nyilvános összefoglalóját és a licencfájlt. A Story Continuity spec saját leírása marad az egyetlen bemenet a megvalósításhoz. Aki a cikket vagy a kódot részletesen olvasná, az nem implementálhat belőle (a terv szerint külön szerep).
- **Következmény:** H-13 lezárható (F0-feladat teljesült); H-14 (WeftCut nem olvasott részei) és az AVS-donor azonosítása nyitva marad.

## 8. Motion Video Skill: újraértékelés (István megerősítése, 2026-12-05)
**Azonosítás:** István szerint a `bestagentkits/motion-video-skill` a spec szerinti „Motion Video Skill” donor. Ezt rögzítem. Elolvastam a `SKILL.md`-t (102 sor), a `production-pipeline.md`-t (147), a hang/beat-sync referenciát (az első 40 sor és a kulcsrészek), az `AGENTS.md`-t és a `plugin.json`-t; a két stílusreferenciát (`style-glass-keynote`, `style-comic-spiderverse`), a kompozíciós szerződést és a szkripteket csak felületesen.

**Mit tartalmaz valójában:** egyetlen skill, tízlépéses folyamat: 0 Scaffold, 1 Tények és forgatókönyv, 2 Hang-generálás, 3 Hang-igazítás, 4 Beat-grid és zene-elrendezés, 5 Idővonal és keverés, 6 Kompozíció, 7 Validálás, 8 Render és ellenőrzés, 9 Social-kódolás, 10 Stúdió-előnézet. Két stílus (glass keynote, comic spiderverse). Futtatókörnyezet: HyperFrames (HTML + GSAP).

**Eltérés a tervtől:** a terv F8 szakasza hét szakaszt (REF → STORY → CHARACTER → KEYFRAMES → CLIPS → AUDIO → EDIT/FINAL), BLOCK→FIX→RECHECK kapukat és artefaktum-érvénytelenítést ír. **Ez a donor-repóban nincs meg**: nincs állapotgép, nincs karakter- vagy kulcskocka-szakasz, nincs emberi review kapu; a „Done when” lista (alább) mérhető ellenőrzések listája, nem kapurendszer. A hét szakaszos gépezet vagy a spec saját tervezése, vagy más forrásból jön; **a tervet ezért nem módosítom**, de az AC-01…22 „donor-megfelelés” sora csak a hang- és ellenőrzési részre támaszkodhat.

**Átvehető ötletek (kód nélkül, saját megvalósítással):**
- Mérhető átvételi feltételek (a donor „Done when” listájából): zenei szegmensek ±2 ms illesztése; zene ~4–6 dB-lel a beszéd alatt; 1920×1080, 30 fps, AAC 48 kHz sztereó; ebur128 ≈ −14 LUFS, csúcs ≤ −1 dBFS; fekete képkocka csak áttűnésnél; a képernyőn lévő tények visszavezethetők a gyűjtött forrásokra. Ezek a CFA4 saját `cfa4-qc`/`delivery_check` mérésére képezhetők le.
- Beat-grid illesztés (a donor `fit-beat-grid.py`, `verify-arrangement.py`, `measure-mix-balance.py`): a CFA4-ben már van `beat_markers` a motorban; az ötlet az F8 beat grid kapuját erősítheti.
- A „soha ne írj át kész kiadást” elv (`assets/videos/<slug>/`) = nem destruktív, megfelel az 5.1/3. elvnek.

**Nem átvehető:**
- **Felhős szolgáltatók:** a hang-generálás Gemini TTS-sel, az SFX és a zene ElevenLabs-szel, az igazítás ElevenLabs forced alignment-tel (`multix` CLI) történik. A felhős AI a VISION §8 döntéséig **kikapcsolva** (D-12/H-10), tehát ez a lánc nem része a CFA4-nek.
- **HyperFrames** futtatókörnyezet (`npx hyperframes@0.7.99`): licence nem ellenőrzött, H-3 szerint külön licenc- és runtime-jóváhagyás nélkül kívül marad.
- A README szerint az SFX „nagy és szolgáltató-licencelt”, nincs beépítve; a CFA4-ben a hang csak licencelt forrásból (F7).
- A donor kódja (MIT, GPL-3-kompatibilis) átvehető lenne, de a terv szerint nem vesszük át.

**Következmény a donor-nyilvántartásra:** a Motion Video Skill sor „azonosítva és olvasva”, a kapurendszer-megfeleltetés **nem igazolt**. Az `iart-ai/motion-skills` és az AVS-donor továbbra is nyitott.

## 9. `iart-ai/motion-skills` hozzárendelése (2026-12-05)
István megadta a címet, de a specet nem nevezte meg. A hozzárendelés **a repó dokumentumaiból egyértelmű**: az első egyesített terv F0 (b) pontja (`CFA4-DEV-AGENT-VIDEO-SKILLS-SHOTCRAFT-PLAN.md`, F0 „Feladat”) az **AVS P1-donorok** között neveztet meg: *OpenStoryline, HyperFrames, OpenMontage, Hypit, motion-skills*. A `motion-skills` tehát az AVS (Awesome Agent Video Skills) egyik P1-donora, nem önálló spec-donor. Ezért nem kérdeztem rá újra Istvánra.
- Ebből következik, hogy az **AVS donor-kör** többi tagja (OpenStoryline, HyperFrames, OpenMontage, Hypit) még nincs leltározva; a **HyperFrames** egyúttal a Motion Video Skill futtatókörnyezete (8. szakasz), licence nem ellenőrzött (H-3).
- A `motion-skills` leltárja: MIT; indexrepó (README, `tools/verify/*.sh`, showcase); a 19 csomag külön repókban van, nem olvasott; „56 skill” a README állítása, nem igazolt. Kódot nem veszünk át (terv); a skillek tartalma adat, a CFA4 nem futtatja (VISION §5, C-1).
- **Kérés (nem sürgős, az F0-t nem akadályozza):** a többi AVS P1-donor (OpenStoryline, HyperFrames, OpenMontage, Hypit) repócíme, ha azok leltározását is kéri István; addig „nem leltározott”.

## 10. Újabb AVS-hivatkozások (István, 2026-12-05): nem az AVS Agent Video Skills donora
- `github.com/AVS-Video-Editor-Effects/AVS-Video-Editor`: **létezik** (`main` @ `fa8b3c4`), de **nem egyezik a spec AVS-ével**. A README első sorai szerint „AVS Video Editor … for Windows”, letöltés-gombbal egy külső oldalra (`avs-video-editor-effects.github.io`); az effektplugin-API-t az „AVS4YOU” nevű kereskedelmi szoftvercég terméke kapcsán említi. **Nincs `LICENSE` fájl** (a `main` ágon 404), tehát licenc nélküli (R3.2: nem vehető át). Nem klónoztam, nem futtattam, nem töltöttem le semmit; csak a `main` ref listáját és a README első sorait olvastam. Windows-célú és kereskedelmi → R5.1 és R3.4 szerint is kizárt.
- A két `github.com/topics/...` hivatkozás (`avs-video-remaker-mp4-processing`, `avs-video-editor-effects`) **témaoldal**, nem tároló; nem nyitottam meg, donorként nem használható.
- **Döntés a leltárban:** ezek a hivatkozások nem donorok, a donor-nyilvántartásba nem kerülnek (kizárva: kereskedelmi Windows-termék, licenc nélkül). Az AVS-donor a 9. szakasz szerinti P1-lista.
