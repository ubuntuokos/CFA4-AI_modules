# Tesztmodellek helye a fejlesztői gépen

Tulajdonosi döntés (István, 2027-01-02): a tesztek AI-modelljei egy helyen vannak, hogy a fejlesztői szálak ne szemeteljenek szét modelleket a gépen.

- **Gyökér:** `/opt/AI-modells/CFA4`. Felülírás: `CFA4_AI_MODELS_DIR` (abszolút út).
- **Szerkezet:** `<gyökér>/<modell-azonosító>/` (például `silero-vad/`, Whisper-azonosító), `<gyökér>/piper/` a Piper-hangoknak, `<gyökér>/llm/` a `.gguf` fájloknak.
- **Tesztek:** a `cfa4_testkit::models` modul adja az útvonalat (`models_root()`, `model_roots()`, `piper_dir()`, `llm_dir()`). A régi változók (`CFA4_MODELS_DIR`, `CFA4_PIPER_MODELS_DIR`, `CFA4_TEST_LLM_MODEL_DIR`) továbbra is előbbre valók, ha be vannak állítva. A teszt nem tölt le; ha nincs modell, `SKIPPED`.
- **Letöltés:** a fejlesztő szál a modellt ide tölti (a licencfeltételek megismerése és rögzített SHA-256 mellett, R4.7), nem a `target/`, `~/models` vagy más mappába. Modell nem kerül a repóba (R6.4).
- **Alkalmazás:** a modelltár-választó (`models.stores`) javaslatként ezt az útvonalat kínálja, ha `CFA4_AI_MODELS_DIR` be van állítva, vagy a `/opt/AI-modells/CFA4` létezik. Ez csak javaslat: a felhasználó fogadja el, csendes alapértelmezés nincs (AC-25).
- **Mappa létrehozása (egyszeri, a gépen):** `sudo install -d -o "$USER" /opt/AI-modells/CFA4`.
