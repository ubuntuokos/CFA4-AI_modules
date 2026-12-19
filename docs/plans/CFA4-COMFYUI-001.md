# CFA4-COMFYUI-001 – ComfyUI-integráció (kezelt ComfyUI-worker)

Állapot: **JÓVÁHAGYVA, v1.0 FINAL** (István 2026-12-19: „jóváhagyom véglegesítsd és mehet”; D1–D6 mind a javasolt szerint)
Tároló: CFA4-AI_modules. Alap: ADR-0008 11. pont (István 2026-11-22, „A” változat), `docs/ai/qt6-ai-felulet.md`.
Hatókör: **csak** a ComfyUI-integráció. A saját node-gráf (ADR 11. pont, első alpont) külön szál, ide nem tartozik; az editor és az SDK-fájlok sem (R1.7/§3c).

## 1. Már eldöntött (nem kérdezem újra, R0.2)
- A CFA4 egyszeri jóváhagyás után maga telepíti és tartja karban a ComfyUI-t saját, felügyelt könyvtárban; `uv`-vel rögzített környezet, rögzített ComfyUI-verzió és csomagsor, közös CUDA 12.x (13.x is elfogadott).
- A jóváhagyó ablak: forrás, verzió, méret, licenc (ComfyUI GPL-3.0). A CFA4 nem terjeszti, hivatalos forrásból, hash-ellenőrzéssel tölt.
- Félrekonfigurálás kizárva: a konfigot a CFA4 írja; modellútvonalak a közös modelltárra; csak loopback, véletlen port, token; a VRAM-ot az erőforrás-kezelő osztja; `ai.comfy.repair`.
- Egyedi node csak a CFA4 rögzített, hash-ellenőrzött listájáról; tetszőleges node külön figyelmeztetett lépés.
- Modellt a CFA4 nem terjeszt; a felhasználó tölti le, licenc elfogadása után (meglévő `ai-models` Acceptances; elfogadás `human_only`, R5.12).
- Az AI UI csak Qt6 (`python/cfa4_qt/`), nincs egui.

## 2. Tényállás (élő forrásból, 2026-12-13)
- Legutóbbi ComfyUI-kiadás: **v0.48.0** (2026-12-09). A rögzítendő verziót a CU-F1 elején újraellenőrzöm és a tag + commit-SHA-t a manifestbe írom; `latest`-re nem hivatkozom.
- Szerverfelület (docs.comfy.org): `POST/GET /prompt`, `WS /ws` (haladás, node-állapot, hiba), `GET /history[/{id}]`, `GET /object_info[/{class}]`, `GET /view`, `POST /interrupt`, `POST /upload/image|mask`.
- A repóban ComfyUI-kód még nincs; a worker-protokoll 4. változat (SDK), a modelltár és a jóváhagyás-nyilvántartás (`crates/ai-models`) megvan.

## 3. Lépések (kapuk), mindegyik külön PR, egy téma

| Kapu | Tartalom | Átvételi feltétel |
|---|---|---|
| **CU-F0** | Ez a terv + ADR-0008 11. pont „nyitott részlet” lezárása (ADR-kiegészítés, ld. D1) | A tulajdonos jóváhagyta |
| **CU-F1** | `crates/ai-comfy`: telepítő-könyvtár modell (felügyelt könyvtár, `comfy-pin.toml`: tag, SHA, forrás-URL, SHA-256 a letöltött archívumra, csomagsor-lock), `uv` bootstrap, **jóváhagyás nélkül nem tölt és nem ír** (jóváhagyás-nyilvántartás), állapotgép (`NotInstalled/Approved/Installing/Ready/Broken`). Hálózat nélküli tesztek hamis forrással. | Egységtesztek: hash-eltérés elutasítva, megszakított telepítés visszaállítható, jóváhagyás nélkül nincs hálózati hívás |
| **CU-F2** | Folyamatfelügyelet: generált `extra_model_paths.yaml` + indítóparaméterek (loopback, véletlen port, token, saját user/temp/output könyvtár), `catch_unwind` alatt, összeomlás = hibaüzenet, nem CFA4-összeomlás (R2.5), újraindítás korláttal. `ai.comfy.repair`: ellenőrzi a konfigot és a hash-eket, eltérést visszaállít. | Teszt: kézzel módosított konfig javítás után egyezik; a folyamat összeomlása nem terjed tovább |
| **CU-F3** | **Illesztő worker** (HTTP/WS ↔ worker-protokoll): `hello/caps` (a `/object_info` node-jait képességként jelenti), `load/run/cancel/progress/result/error`; `error` kódok leképezése (`oom`, `invalid_input`, `model_error`, `crash`); `/interrupt` = `cancel`. Csak fájl-/asset-hivatkozás adatátadás (7. pont). | Mock-ComfyUI-szerverrel (hurokcímes) teljes üzenetmenet; hibás/ellenséges válaszok nem omlasztanak (R2.4) |
| **CU-F4** | Workflow-import (API-formátum JSON): validálás (ismeretlen node, hiányzó modell, ciklus, méretkorlát), hozzárendelés a node-képességekhez, hiányzó modell = javaslatkártya (nincs automatikus letöltés). Egyedi node lista és hash-ellenőrzés. | Minta-workflow-k (érvényes/hibás) a `tests/`-ben; hibás mind elutasítva |
| **CU-F5** | Qt6: telepítő-jóváhagyó ablak (forrás, verzió, méret, licenc; **gomb csak GUI-gesztussal**, `human_only`), állapot-/javítás-/újratelepítés-panel; fordítás `i18n/*.tsv`-be. `--smoke --screenshot` bizonyíték. | Képernyőkép, `pytest`, ruff, mypy zöld |
| **CU-F6** | Valódi ComfyUI-futás a referenciagépen (min-spec profil: `run-minspec.sh`, 16/32 GB RAM, 3060 12 GB cél, addig A4000): telepítés, egy minta-workflow, VRAM-osztás. Ha a gép/GPU nem elérhető: „Blocked”, és sor a `deferred-physical-tests.md`-be (R1.15). | Napló szűretlenül a PR-ban |

Sorrend: F0 → F1 → F2 → F3 → F4 → F5 → F6; mindegyik az előző beolvasztása után indul (sorban állás, nincs egymásra épülő nyitott PR). A kapuk között nyitott AI_modules PR-ok fájlütközését ellenőrzöm (jelenleg #213, #216 más témák, nincs átfedés a `crates/ai-comfy`, `workers/comfy-adapter`, `python/cfa4_qt/comfy_*` fájlokkal).

## 4. Fájlok (új, nem közös fájl)
`crates/ai-comfy/`, `workers/comfy-adapter/`, `python/cfa4_qt/comfy_dialog.py`, `docs/ai/comfyui.md`, `tests/comfy/`. Közös fájlban (`Cargo.toml`, `Cargo.lock`, `i18n/*.tsv`) csak saját sorok (R1.10).

## 5. Határok és kockázatok
- Python/ComfyUI folyamat szerkesztőfolyamaton kívül, a médiaúton kívül fut, Rust-interfész mögött (R5.4); a CFA4 kódja Rust, az adapter is Rust (D2).
- Licenc: a ComfyUI GPL-3.0, külön letöltött, külön folyamat; függőségei (PyTorch stb.) letöltéskor a felhasználó gépére kerülnek, nem a repóba; új Rust-függőség csak `cargo deny` szerint.
- Biztonság: loopback + token + véletlen port; a ComfyUI-folyamat nem kapja meg a CFA4 titkait; egyedi node = tetszőleges kód, ezért alapból kikapcsolt.
- Függőség: SDK-protokollváltozás **nincs** tervezve. Ha a node-képességek leírása manifest-bővítést kívánna, azt külön SDK-szál/PR kéri a gazdán át (11. pont), nem én nyúlok SDK-fájlhoz.
- Hálózati letöltés a felhasználó egyszeri jóváhagyása nélkül tilos; a tesztek hamis forrást használnak.

## 6. Döntések (javaslattal)
| # | Kérdés | Javaslat |
|---|---|---|
| **D1** | HTTP/WS-kapcsolat az ADR „nyitott részlete”: illesztő worker fordít, kivételként loopback + token | **Igen, ahogy az ADR írja**; kivétel az ADR-ben dokumentálva (CU-F0) |
| **D2** | Illesztő nyelve | **Rust** (tokio + tungstenite/hyper a meglévő függőségi kör szerint, `cargo deny`); nem Python |
| **D3** | A telepítés kiindulása: ComfyUI forrás-archívum (tag) vagy `pip`-csomag | **Forrás-archívum a hivatalos GitHub-tagről** + SHA-256, a csomagsor `uv.lock`-szerű zárolással (hash-ellenőrzött) |
| **D4** | Az első rögzített verzió | A CU-F1 indulásakor a legfrissebb stabil tag (most v0.48.0), nem a „legújabb” mozgó hivatkozás |
| **D5** | A felügyelt könyvtár helye | A felhasználó választja (ahogy a modelltárnál: nincs néma alapérték), az `ai-models` helyválasztóját újrahasználva |
| **D6** | Az első kör ComfyUI-ja csak NVIDIA/CUDA | **Igen** (projektszabály: első kör NVIDIA); AMD/Intel később |

## 7. Változásnapló
| Dátum | Változás |
|---|---|
| 2026-12-13 | v0.1 tervezet jóváhagyásra |
| 2026-12-19 | v1.0 FINAL: István jóváhagyta, D1–D6 elfogadva; tartalom változatlan (R1.14a) |
