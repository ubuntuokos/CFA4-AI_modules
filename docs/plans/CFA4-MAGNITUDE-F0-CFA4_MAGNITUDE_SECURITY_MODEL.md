# CFA4_MAGNITUDE_SECURITY_MODEL (F0 vázlat)

**Upstream:** `4df9fb680431bff13e954a5ccfa5dddc2f5b8a7c` · **Állapot:** In Progress · egyetlen kapu sincs `Verified`; az alábbi a **terv**, nem sign-off.

| Kapu | F0 megállapítás | Szükséges CFA4-intézkedés | Bizonyíték kell (fázis) |
|---|---|---|---|
| S0 platform | Linux x64 build lehetséges; macOS/Windows kód nem kell | csak CPU/Vulkan Linux-profil | F2 |
| S1 provenance | 0 git-függőség, `Cargo.lock` rögzített, 530 crates.io csomag; RustSec nem futott | rögzített commit + forrás-SHA-256 (`packaging/magnitude-version.env`, mint az FFmpeg, R5.11), `cargo audit`, SBOM | F2, F7 |
| S2 licenc | Apache-2.0 + permisszív/MPL függőségek; NVRTC (CUDA) tisztázatlan | CUDA-profil tiltva a tisztázásig | lásd LICENSE_SBOM_REPORT |
| S3 local-only | Upstream tartalmaz HuggingFace-letöltést és frissítés-lekérést (`service/models`); OTLP opt-in | folyamat hálózat nélkül (netns/seccomp), `env_clear`, letöltő-útvonalak kikapcsolása; offline teszt | F2/F7 (**blokkoló B1**) |
| S4 endpoint | bind alapból `127.0.0.1:8080`; Bearer-token csak ha megadták; `/health` védetlen | véletlen port + token minden indításnál, a token csak a felügyelő memóriájában/jogosultságkorlátozott helyen; ismeretlen processzhez nem csatlakozunk | F7 |
| S5 input/output | a `/v1/chat/completions` kép-bemenete upstream szabályokkal | `InferenceRequest::validate` + `PathAllowlist` (F1, PR #120, **Verified** egységtesztekkel); kimenet csak CFA4 átmeneti könyvtárban | F4 |
| S6 erőforrás | `parent_control` szülő-halál figyelés; memóriakeret az upstreamben | RAM/VRAM-tartalék, queue a CFA4 Job Managerben, UI-válaszkészség-teszt | F5/F6 |
| S7 release | — | AC-01…AC-15 | F8 |

Ismert nyitott kockázat: az upstream ~4 100 `unsafe` előfordulása miatt a motor csak külön folyamatban futhat (R2.3, R5.4); összeomlása így CFA4-hiba, nem CFA4-összeomlás.
