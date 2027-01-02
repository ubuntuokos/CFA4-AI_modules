# ADR 0033 – natív OpenVINO-háttér az ONNX-workerben

**Állapot:** ELFOGADVA a terv jóváhagyásával (István, 2026-12-30: „tervet jóváhagyom”).
**Terv:** [`CFA4-MODEL-RUNTIME-MANAGER-001`](https://github.com/ubuntuokos/CFA4-Plans/blob/main/CFA4-MODEL-RUNTIME-MANAGER-001-EXECUTION-PLAN.md) 16. fejezet (MR-06). **Előzmény:** ADR 0021 (futásidejű natív könyvtár).

## 1. Döntés

1. Az OpenVINO önálló háttér a `cfa4-ai-onnx-worker`-ben (`openvino` cargo-jellemző, `openvino` crate 0.11.2, Apache-2.0, `runtime-linking`), nem az ONNX Runtime OpenVINO EP-je: az IR-t is be kell tölteni, és nem kell OpenVINO-val fordított ONNX Runtime.
2. A `libopenvino_c` teljes útját az `OPENVINO_LIB_PATH`, a várt SHA-256-ot az `OPENVINO_LIB_SHA256` adja. Hash-egyezés nélkül nem töltődik be; a rendszer keresési útját a CFA4 nem használja; a build nem tölt le és nem linkel semmit.
3. Az eszköz mindig megnevezett: `openvino` = Intel GPU, `openvino-cpu` = CPU. `AUTO` és `HETERO` nincs, CPU-ra visszalépés nincs.
4. A saját kód `unsafe` nélküli marad; a natív könyvtár csak a worker folyamatában töltődik be.

## 2. Próba (kártya nélkül: betöltés és futtatás, teljesítménymérés nélkül)

A 2026.5.1-es futtató Python nélkül, kifejezett útról betöltődött, a `CPU` eszközön ONNX és IR modellt futtatott, az aszinkron kérés megszakítható volt. GPU-n semmi nem futott, ezért GPU-támogatást a CFA4 nem hirdet.

## 3. Ismert korlátok

- A hash a belépő könyvtárra (`libopenvino_c`) vonatkozik; a mellette lévő `libopenvino` és eszköz-bővítmények nincsenek ellenőrizve. A könyvtárat az útja szerint (nem a megnyitott leíróval) tölti be, hogy ezeket megtalálja; aki abba a mappába írni tud, a futó kódot is cserélheti.
- Nincs még lefordított-modell gyorsítótár (a terv 11. fejezete szerint előbb próba kell).
- A megszakítást a meglévő felügyelő végzi (a worker a `cancel` sort a futás után olvassa).
- A szolgáltatás és a felület még nem kéri ezt a hátteret (`openvino` a futtatási útvonalban, Intel GPU felderítés, könyvtár-jóváhagyás): ezek a terv következő lépései.
