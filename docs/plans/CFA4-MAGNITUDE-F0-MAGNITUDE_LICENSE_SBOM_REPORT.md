# MAGNITUDE_LICENSE_SBOM_REPORT (F0)

**Upstream:** `magnitudedev/magnitude` @ `4df9fb680431bff13e954a5ccfa5dddc2f5b8a7c` · **Állapot:** In Progress (jóváhagyásra) · **Gate:** S2/AC-11

## 1. Módszer

`cargo metadata --locked --format-version 1` az `inference/` workspace-en (Rust 1.91.1), a `license` mezők kiértékelése. Ez **a Cargo-metaadat szerinti** licenc, nem fájlonkénti vizsgálat; a forrásfájl-fejléceket nem olvastam végig. Teljes SBOM (CycloneDX) még nincs: az F0 GO után generálandó `cargo cyclonedx`-szel.

## 2. Saját (upstream) kód

75 workspace-crate, mind `Apache-2.0`. Az Apache-2.0 GPL-3.0-or-later-kompatibilis (a CFA4 a licensing.md szerint átvehet ilyen kódot, fejléc és átvett-kód-nyilvántartás mellett, R3.1). Kötelezettségek: LICENSE és NOTICE megtartása, változtatások jelzése.

## 3. Függőségek (530 crates.io csomag, 0 git-forrás)

Mind permisszív vagy gyenge copyleft. Gyakoriságok (összevonva):

- MIT / Apache-2.0 / MIT OR Apache-2.0 változatok: túlnyomó többség
- Apache-2.0 WITH LLVM-exception: 18 · Unicode-3.0: 18 · Zlib: 6+ · ISC: 5+ · BSD-2/3-Clause: 6 · Unlicense: 5 · CC0/MIT-0: 4 · 0BSD, BSL-1.0, CDLA-Permissive-2.0: 1–2
- **MPL-2.0**: 2 (+1 `MPL-2.0+`): fájlszintű copyleft; GPL-3-kompatibilis, a módosítások forrása nyilvános kell legyen. Nevesítendő F0-ban (lásd 4.).
- **`Apache-2.0 OR GPL-2.0-only`**: 1; az Apache-2.0 ág választható → rendben.
- **`MIT OR Apache-2.0 OR LGPL-2.1-or-later`**: 2; választható permisszív ág → rendben.
- Nincs AGPL, nincs GPL-2.0-only-kizárólagos, nincs „licenc nélküli” (`license_file` nélküli üres) csomag a metaadat szerint.

A teljes csomaglista a `cargo metadata` kimenetből újragenerálható; az F1 PR-ban nem szerepel.

## 4. Natív / nem-Rust elemek

| Elem | Licenc | Megjegyzés |
|---|---|---|
| `engine/templates/native` (llama.cpp-ból) | MIT (`LICENSE.llama.cpp`, „The ggml authors”) | tulajdonos-/szerzői sor megtartandó |
| `seismic/backends/cuda/src/math/exp.ptx`, `seismic-std` erf | FreeBSD msun / Sun-féle permisszív, rust-lang/libm MIT (`THIRD_PARTY.md`) | rendben |
| **NVRTC 12.9** (CUDA) | NVIDIA CUDA EULA | **L-3: újraterjeszthetőség nem tisztázott** → S2 STOP csak a CUDA-profilra; CPU és Vulkan nem érintett |
| Vulkan loader/driver | rendszer | az Ubuntu csomagjából, nem szállítjuk |
| `native/llama-cpp-rs` | — | a snapshotban üres; nem része a build-nek amíg a build-kísérlet mást nem mutat |

## 5. Modellek

A modellek nincsenek a csomagban (terv 8.3, S2). A modell-licenc a `ModelManifest.model_license` + `accepted_license` mezőben, külön kezelendő (F3). Az upstream katalógus (`catalog/models.json`) modellneveket és forrásokat sorol; ezek **nem** kerülnek át automatikusan.

## 6. Megállapítások

| Kód | Szint | Leírás | Teendő |
|---|---|---|---|
| L-1 | info | Az upstream Apache-2.0, GPL-3-kompatibilis | NOTICE/ATTRIBUTION sor az átvételkor |
| L-2 | alacsony | 3 MPL-2.0 csomag | névszerinti lista az SBOM-ban; változatlanul használva nincs teendő |
| L-3 | **közepes** | NVRTC/CUDA-komponens újraterjeszthetősége nem tisztázott | CUDA-profil csak a licenc tisztázása után; addig Vulkan/CPU |
| L-4 | info | Fájlfejlécek soronkénti ellenőrzése nem történt | F0 GO előtt mintavétel; átvételkor fájlonként (R3.1) |

**F0 licenc-ítélet:** nincs STOP-ot kiváltó licenc a CPU/Vulkan profilra. A CUDA-profil `Blocked by License` L-3 miatt.
