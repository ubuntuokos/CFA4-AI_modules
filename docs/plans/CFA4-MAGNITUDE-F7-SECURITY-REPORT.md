# CFA4-MAGNITUDE-RUNTIME-ADOPTION-001 – F7 biztonsági jelentés (jóváhagyásra, 2026-12-12)

Státusz: **In Progress**. Jóváhagyva (tulajdonos, 2026-12-12), változatlan tartalommal a 4. fejezet kiegészítésével. Mért adat, nem állítás.

## 1. Igazolt (teszt vagy mérés)

| Terület | Bizonyíték |
|---|---|
| Session token | `SessionToken` Debug/Display `<redacted>`; minden indításnál más; a gyerek csak `MAGNITUDE_ICN_AUTH_TOKEN`-t kapja (`env_clear`). `runtime-supervisor/tests/supervisor.rs` (8 teszt zöld). |
| Folyamatkezelés | saját folyamatcsoport, korlátos stdout-sor, `ready` rekord ellenőrzése, leállítás határidővel, majd kill. Ugyanott. |
| Loopback | az adapter HTTP-kliense csak `http://127.0.0.1:PORT` origint fogad el (nem loopback, https, rossz útvonal: elutasítva). `magnitude-adapter` egységtesztek. |
| Út-allowlist | `PathAllowlist` (`..`, symlink, abszolút út). `ai-runtime-api` tesztek. |
| Regiszter | csak `user_installed` fájl, a `source_uri`-t soha nem nyitja, törléskor a felhasználó fájljához nem nyúl. `ai-model-registry` tesztek. |
| Függőségek (CFA4) | `cargo deny check` (0.22.3) a teljes CFA4 workspace-en: advisories, bans, licenses, sources **ok**. |
| SBOM | CycloneDX 1.3 JSON a négy új crate-hez (`CFA4-MAGNITUDE-RUNTIME-ADOPTION-001/sbom/`, az adapter 39 komponens). |
| Hálózat nélkül | a valós szolgáltatás tesztje (`real_service`: indul, `/health`, `/api/v1/hardware`, leáll) **hálózati névtérben, csak loopbackkel** is zöld: a motornak nem kell külső hálózat. |

## 2. Nyitott / nem igazolt

- **Kimenő forgalom tiltása nincs kikényszerítve.** A névtér-teszt csak azt mutatja, hogy a motornak nem *kell* hálózat, azt nem, hogy nem *próbál* kapcsolódni. Kikényszerítéshez seccomp/névtér-szűrő vagy strace-alapú teszt kell (F7 hátralévő rész).
- A motor tényleges működése valós modellel nincs igazolva (nincs helyi GGUF).
- Fuzz a HTTP-válasz- és SSE-értelmezőre még nincs; a `ChunkDecoder` és a `parse` bemenet-sértő egységtesztekkel fedett, de nem fuzzolt.

## 3. **Biztonsági kapu: a rögzített upstream `Cargo.lock` 13 ismert RustSec figyelmeztetést ad** (STOP-feltétel)

`cargo deny check advisories` az upstream `4df9fb68` lockfile-ján:

| Advisory | Tárgy | Javított verzió |
|---|---|---|
| RUSTSEC-2026-0346 / 0347 / 0348 / 0349 | `rustls`: TLS-titkok Debug-ban, ECH, brotli 1 GiB foglalás, downgrade | rustls ≥ 0.23.46 |
| RUSTSEC-2026-0382 | `rustls-webpki`: elfogadott tiltott köztes tanúsítvány | ≥ 0.103.16 |
| RUSTSEC-2026-0383 | `webpki-root-certs` | ≥ 1.0.10 |
| RUSTSEC-2026-0592 | `url`: veremtúlcsordulás `Url::origin()` | ≥ 2.5.9 |
| RUSTSEC-2026-0649 / 0650 / 0659 | `serde_json`: RawValue, veremtúlcsordulás, bool kulcs | (lásd advisory) |
| RUSTSEC-2026-0386 | `tokio` `AsyncFd` I/O-biztonság | (lásd advisory) |
| RUSTSEC-2026-0176 / 0177 | `pyo3` (Python-kötés, a szolgáltatás útvonalán nem használt) | (lásd advisory) |

Kockázatbecslés (nem mérés): a TLS-csomagok csak letöltéskor (HuggingFace/xet) számítanak, amit a CFA4 nem hív (D1), és a futásidejű hálózat tiltott. A `url`/`serde_json` hibák rosszindulatú bemenetnél érintenek; a szolgáltatás csak loopbacken, tokennel érhető el. Ettől még a terv szerint a biztonsági kapu nem teljesült.

Lehetőségek: (A) elfogadás dokumentált indoklással, a pin későbbi frissítésével; (B) újabb upstream commit pinelése, ha javított; (C) a build-szkript felülírja a lockfile javított verzióit (eltér a "rögzített, locked" recepttől, új build- és hash-mérés kell).

### 3.1 Kiegészítés (2026-12-12): a legfrissebb upstream és a lockfile-frissítés

- A legfrissebb upstream `main` (`6e51686`, 2026-12-11) lockfile-ja ugyanazt a 13 figyelmeztetést adja, ezért az új pin önmagában nem old meg semmit.
- Csak a lockfile frissítésével (`cargo update -p rustls rustls-webpki webpki-root-certs url serde_json tokio pyo3`, nem fordítva) a 6 TLS-figyelmeztetés (0346–0349, 0382, 0383) megszűnik; **7 marad**: `url` 2.5.8, `serde_json` 1.0.151 (×3), `tokio` 1.53.0, `pyo3` 0.27.2 (×2). Ehhez a registry itt nem adott javított verziót.
- Nincs pinváltás és nincs új build; a pin marad `4df9fb68`. A kockázat a 3. fejezet becslése szerint elfogadott, amíg javított függőségek nem állnak rendelkezésre; a lockfile-javításos buildhez külön mérés (build, hash, tesztek) kell.

## 4. Hátralévő F7 teendők

kimenő forgalom kikényszerítése és tesztje, HTTP/SSE fuzz, S0–S7 aláírás, a fenti döntés.
