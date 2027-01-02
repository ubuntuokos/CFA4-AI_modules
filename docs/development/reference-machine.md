# A tulajdonos referenciagépe

**Tulajdonos:** ubuntuokos · **Rögzítve:** 2026-11-02 (a tulajdonos adatai alapján)

Ez a CFA4 fejlesztő- és referenciagépe. Minden ember és MI-munkamenet innen veszi a gép adatait,
ne kérdezze meg újra a tulajdonostól. Ha a gép változik, ezt a fájlt kell frissíteni.

| | |
|---|---|
| Gyártó, típus | Dell Inc. Precision Tower 7910 |
| Processzor | 2 × Intel Xeon E5-2696 v4 @ 2,20 GHz (2 × 22 mag, Hyper-Threadinggel 88 szál; Broadwell-EP, 2 NUMA-csomópont) |
| Memória | 512 GiB RAM (503,8 GiB használható) |
| GPU | NVIDIA RTX A1000 (csak monitorhoz) + NVIDIA RTX A4000 (csak számításra) |
| Hálózat | 2,5 GbE-s kártya, 10 GbE-s nincs (a tulajdonos közlése, 2026-11-11); a típus és a PTP-képesség (`ethtool -T`) a gépről olvasandó; ST 2110-mérésekhez számít |
| Operációs rendszer | Ubuntu Studio 26.04 (AMD64) |
| Asztali környezet | KDE Plasma 6.6.6, KDE Frameworks 6.24.0 |
| Grafikai platform | Wayland |
| Qt | 6.10.2 |
| Rendszermag | 7.0.0-43-generic (64 bit) |

## Tesztmodellek helye (tulajdonosi döntés, István, 2027-01-02)

A tesztekhez és mérésekhez szükséges **minden AI-modellt** ezen a gépen kizárólag a
`/opt/AI-modells/CFA4` mappába szabad letölteni vagy átalakítani (az írásmód `AI-modells`, ne javítsd).
Máshova nem kerülhet modell: sem a `~/.cache`, sem a `~/.local/share`, sem a munkafa `target/models`
mappájába, sem a home-ban nyitott új mappába. Ez minden fejlesztői szálra vonatkozik, a segédletöltésekre
(Hugging Face, PyTorch) is.

**Csak azt a modellt töltsd le, amely a saját terved tesztjéhez kell** (István, 2027-01-02); mást ne.
A mappa a gépen már létezik.

A letöltés vagy a teszt futtatása **előtt**, ugyanabban a shellben:

```sh
export CFA4_MODELS_DIR=/opt/AI-modells/CFA4
export HF_HOME=/opt/AI-modells/CFA4/huggingface
export TORCH_HOME=/opt/AI-modells/CFA4/torch
```

- A `CFA4_MODELS_DIR` alatt modellenként egy almappa van (`<modell-azonosító>/`). A többi tesztváltozó
  (`CFA4_PIPER_MODELS_DIR`, `CFA4_PIPER_MODEL`, `CFA4_YUNET_MODEL`, `CFA4_KOKORO_DIR`,
  `CFA4_TEST_LLM_MODEL_DIR`) is ezen a mappán belülre mutat.
- A tesztalkalmazás modelltáraként (Beállítások) ugyanezt a mappát kell választani. A beépített beszéd-,
  hang- és arcmodellek letöltője ma még az adatkönyvtárba (`<adatkönyvtár>/models`) ír, ezért a
  tesztalkalmazásban ne indíts ilyen letöltést, amíg ez nincs átállítva.
- Ha a mappa nem írható vagy nincs elég hely, ne tölts máshova: jelezd a tulajdonosnak.
- A már máshol lévő, korábban letöltött modelleket a tulajdonos kérése nélkül nem töröljük és nem mozgatjuk.

## Mérési következmények

- **Minimumgép-mérés:** a gép sokszorosa a minimális kliensgépnek, ezért minimumra vonatkozó
  mérés csak korlátozott futtatással érvényes (cgroup-korlát RAM-ra swap nélkül, kiválasztott
  magok egy NUMA-csomóponton). A meglévő minta: `CFA4-AI_modules` `scripts/dev/run-minspec.sh`
  (ADR-0006: „a fejlesztőgép 512 GB-os RAM-ja elfedné a memórianyomásból eredő hibákat”).
- **Magonkénti teljesítmény:** a Broadwell-magok egyenként gyengébbek egy mai asztali vagy laptop
  CPU magjainál, így egy kevés magra korlátozott mérés a biztonságos (lassabb) irányba téved.
- **Hyper-Threading:** a 88 szálas gépen a `taskset -c 0-7` nyolc külön fizikai magot ad, nem
  4 magot / 8 szálat. A HT-párokat az `lscpu -e` mutatja.
- **CPU-only mérés:** mindkét NVIDIA kártyát el kell rejteni (és `--hw off`), különben a GPU-s út fut.
- **GPU-mérés:** a számítási kártya az RTX A4000; az RTX A1000 a kijelzőt hajtja. A korábbi
  RTX A1000-es auditok (R0, F7, F9) bizonyítékai érvényesek maradnak.
- Minden mérési jegyzőkönyv rögzítse az `lscpu` kimenetét, a rögzített magokat és a terhelést
  ([`VISION.md`](../../VISION.md) 2.5, [`docs/performance.md`](../performance.md)).
- A tulajdonos döntésével kihagyott fizikai teszteket a
  [`deferred-physical-tests.md`](deferred-physical-tests.md) lista tartja számon (2026-11-22).
