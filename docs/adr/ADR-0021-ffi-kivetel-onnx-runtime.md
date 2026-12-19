# ADR 0021 – FFI-kivétel elve; az első alkalmazás: ONNX Runtime (`ort`)

**Állapot:** ELFOGADVA (István, 2026-12-19 21:44 Europe/Budapest): „minkettő jóváhagyom véglegesítsd és mehet” (a CFA4-AI-ONNX-WORKER-001 1.2 FINAL-lal együtt; D-A1–D-A3 elfogadva). W0 kimenet.
**Szám:** a következő szabad (az editor `docs/adr` mappájában a 0019 és a 0020 foglalt, ezért 0021). A CFA4-AI-ONNX-WORKER-001 terv ezt még „ADR-0019” néven említi; az itteni ADR-0021 ugyanez.
**Terv:** CFA4-AI-ONNX-WORKER-001 1.2 FINAL (CFA4-Plans).
**Alap:** ADR 0001 (platform-FFI), ADR 0003 A2 (az FFI-kivétel elve még számozatlan), ADR 0008 §6 (az ONNX Runtime natív könyvtár, az ADR előfeltétel).

## 1. Döntés

1. **Elv.** További C/C++ könyvtár csak saját ADR-rel köthető be, az ADR 0001 feltételeivel: opcionális funkció, `Result`-os szűk határfelület, a CFA4 a könyvtár nélkül is fut, minden `unsafe` `// SAFETY:` megjegyzéssel. Ez az ADR az elvet rögzíti; a könyvtáranként szükséges külön ADR-t az adott alkalmazási szakasz adja.
2. **A saját crate-ek `unsafe_code = "forbid"` alatt maradnak (R2.3).** A natív kötés egyetlen jóváhagyott harmadik fél függőségben (`ort`/`ort-sys`) él; saját `unsafe` nem kerül a worker kódjába.
3. **Az ONNX Runtime csak a worker-folyamatban fut** (külön folyamat, ADR 0008 §7), soha a CFA4 szerkesztőfolyamatában vagy a médiaútban (R5.4a szellemében). A worker összeomlása hibaüzenet, nem a CFA4 összeomlása (R2.5).
4. **Dinamikus betöltés, rögzített könyvtár.** `ort` `load-dynamic` jellemzővel; a `libonnxruntime` útvonala kifejezett, nincs találgatás a rendszerből. A `download-binaries` jellemző **tilos** (build közbeni, rögzítetlen letöltés sérti az R5.11 szellemét és a hash-rögzítést).
5. **Futtató-forrás rögzítve.** CPU: ONNX Runtime **v1.31.0** `onnxruntime-linux-x64-1.31.0.tgz` (Microsoft GitHub-kiadás, MIT), SHA-256 `cc5c72baf5ae5c8238a6841f0897227be2d02826b9cf98eaf02fdefaeeb03a57` (saját számítás 2026-12-19; a W2 újraellenőrzi), `packaging/onnxruntime-version.env`-ben (az `ffmpeg-version.env` mintájára); `latest`-re nincs hivatkozás, kiadott archívumot nem cserélünk. Az 1.31.0-t az indokolja, hogy az `ort` rc.15 saját csomagjai is erre épülnek (tesztelt pár). CUDA/MIGraphX/TensorRT könyvtár **nem terjesztett**: a felhasználó rendszeréről töltődik.
6. **Nincs csendes CPU-tartalék** (ADR 0008): ha a kért futtató (EP) nem elérhető, a worker hibát ad, és a döntés a hívóé.
7. **Gyártósemlegesség (R5.3):** CUDA-út csak a MIGraphX/AMD-út és a CPU-tartalék mellett kerülhet be; mindhárom ugyanazon a worker-protokollon és kódúton fut, csak az EP különbözik.

## 2. Függőség-audit (2026-12-19; primer forrásból)

| Elem | Eredmény |
|---|---|
| `ort` 2.0.0-rc.15 (2026-10-19) | `MIT OR Apache-2.0`: GPL-3-kompatibilis (R3.3). **Nincs stabil 2.0-s kiadás**, csak release candidate; `rust-version` 1.92 (a repó 1.97.1-es, megfelel). Jellemzők: `std`, `load-dynamic`, `cuda`, `migraphx`, `api-31`, `default-features = false`. |
| Fordítási próba | A fenti jellemzőkkel egy próbacrate `cargo check`-je zöld (5,7 s), letöltés és linkelés nélkül: a `disable-linking`/`load-dynamic` esetén az `ort-sys` build-script nem tölt le semmit. Normál függőségfa: `ort`, `ort-sys` (MIT OR Apache-2.0), `libloading` 0.9.1 (ISC), `cfg-if` 1.0.5, `smallvec` 1.16.7 (MIT OR Apache-2.0). Mind szerepel a repó `deny.toml` engedélylistáján (`Apache-2.0`, `ISC`, `MIT`). A formális `cargo deny check` a W1 CI-kapuja. |
| Futtató-könyvtár | ONNX Runtime v1.31.0 CPU-tgz (11 408 003 bájt), hash a 1. pont 5. tétele; licenc MIT (a tgz `LICENSE` fájlja). A tag `git ls-remote`-ból: `v1.31.0` = `402979ac…`. A GPU-s kiadási fájlok nevét nem használjuk (nem terjesztjük). |
| MIGraphX | Microsoft nem ad előre fordított MIGraphX-es kiadást; AMD csomagjai (repo.radeon.com) a felhasználó rendszerén. Az ONNX Runtime ROCm EP-je megszűnt (kereső-összefoglaló, a ROCm-terv F0 U-6), ezért a `rocm` jellemzőt nem használjuk. |
| Betöltés | `ORT_DYLIB_PATH` (az `ort` forrásában); a worker a betöltés előtt hash-t, utána az `ORT_API_VERSION` ≥ 17 minimumot ellenőrzi. |

## 3. Kockázatok és ellenintézkedések

- **Csak release candidate.** Az `ort` 2.0 még nem stabil; az API változhat. Ellenintézkedés: pontos verzió rögzítése (`=2.0.0-rc.15`), a használat egyetlen vékony modulban a workerben, a protokoll mögött; csere esetén csak a worker változik. Alternatíva, ha az `ort` nem fogadható el: közvetlen `ort-sys`-re vagy a C API-ra épülő saját vékony réteg — ez saját `unsafe`-t jelentene, ezért ADR-módosítást és külön jóváhagyást kér.
- **Natív összeomlás vagy memóriahiba** a könyvtárban: a külön folyamat és a felügyelet fogja meg (ADR 0008 §7).
- **Ellátási lánc:** a rögzített hash és a `cargo deny`/`cargo audit` a CI-ban; a build nem tölt le semmit.

## 4. Jóváhagyott döntések

- **D-A1:** az 1. és 2. pont (az elv és a saját `unsafe` tilalma).
- **D-A2:** `ort` `=2.0.0-rc.15`, `load-dynamic`, `download-binaries` tiltva, mint a W1–W4 alapja.
- **D-A3:** a CPU-s ONNX Runtime 1.31.0 a fenti hash-sel, `packaging/onnxruntime-version.env`-ben (a W2 hozza létre); GPU-s futtató-könyvtár nem terjesztett.
