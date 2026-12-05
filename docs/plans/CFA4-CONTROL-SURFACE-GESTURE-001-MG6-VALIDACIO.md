# CFA4-CONTROL-SURFACE-GESTURE-001 — MG6 validációs jelentés

| | |
|---|---|
| Fázis | MG6 – Validation & Stabilization (`…-1.1.md` 785–800. sor) |
| Ág | `cursor/gesture-mg6-validation`, az MG5 (`cursor/gesture-mg5-advanced-input`) tetején, helyben, push nélkül |
| Állapot | **A kapu nem teljesül** (7. fejezet). A fizikai referenciagépes mérések elhalasztva, az evdev-út nem létezik, a V-21 csak a `main`-en teljesülhet |
| Tulajdonosi döntések | D1–D5, Horváth István, 2026-12-01 (Europe/Budapest); MG0 audit 12.3 |

Ez a jelentés csak azt állítja, amit teszt vagy kódhely bizonyít. Fizikai mérés ebben a fázisban nem történt; a helyettesítő eredmények felhős gépen, szintetikus eseményekkel készültek, és így vannak jelölve.

Jelölések: ✅ teljesül, bizonyítékkal · 🟡 részben · ⏸ elhalasztott fizikai mérés (`docs/development/deferred-physical-tests.md`) · ⬜ nem értelmezhető vagy nem készült el.

## 1. A terv MG6-pontjai

| Pont | Állapot | Bizonyíték |
|---|---|---|
| Unit tests | ✅ | `crates/surface-model/src/gesture.rs` (9 teszt), `crates/engine/src/gesture_runtime.rs` (10), `crates/engine/src/gesture_ui.rs` (28, ebből 7 MG6) |
| Recognition tests | ✅ | `ac01_fixed_set_is_deterministic_and_within_the_rates` (`gesture.rs`), `mg6_recognition_does_not_depend_on_the_coordinate_origin` |
| Button tests | ✅ | `ac08_button_count_is_not_fixed`, `ac09_learn_dispatches_nothing`, `ac12_unknown_button_is_stored_and_does_not_dispatch` (`gesture_runtime.rs`), `twelve_buttons_stay_a_list_and_a_combination_dispatches_once` |
| Combination tests | ✅ | `ac10_combinations_are_deterministic`, `hold_and_a_three_button_chord_dispatch_once_each`, az MG5 trigger-tesztjei (görgő, rocker, többgombos gesztus, terület) |
| Qt6 integration tests | ✅ | `test_qt_gesture_ui.py` (7), `test_qt_gesture_mg5.py` (11 eset), új `test_qt_gesture_mg6.py` (5 teszt, 7 eset) |
| Wayland validation | ⏸ | A gesztusréteg tesztjei offscreen Qt-n futnak. Weston headless / Xvfb gesztusteszt ebben a körben nem készült (a gépen nincs weston); a KDE Plasma jegyzőkönyv elhalasztva (AC-06) |
| Input conflict tests | 🟡 | `test_the_timeline_keeps_its_mouse_and_names_the_panel` (jobb gomb, oldalgomb, szövegmező), `test_without_a_window_combination_the_left_button_stays_on_the_mg4_path`, `test_a_button_claim_holds_only_over_the_panel_it_was_named_for`, motor: `cancel_timeout_and_a_window_sample_while_disarmed_do_not_dispatch`. A 16. fejezet minden helyzetére külön teszt nincs |
| Performance tests | 🟡 / ⏸ | `mg6_release_to_surface_action_p95_stays_within_the_bound`: felhős gépen (8 vCPU, Intel Xeon), szintetikus mintákkal medián 63 µs, p95 88 µs, max 173 µs (n=400). HUD-képkockaidő és üresjárati CPU a referenciagépen elhalasztva |
| Accessibility | 🟡 | állítható küszöbök és tartási idő (`thresholds_hud_and_evdev_are_configurable_and_evdev_stays_closed`), HUD csökkentett animáció és nagy kontraszt (`surface.gesture.configure` `hud`); a három V-19 hangparancs motorparancs, menü-/billentyűútjuk megvan (D4). Minden köthető parancs menü- és billentyűútját egyenként nem ellenőriztem |
| Persistence | ✅ | `mg6_the_whole_setup_survives_a_restart`: minden MG5-trigger, leképezés, küszöb, HUD, élesítés és a tanult gombok neve megmarad; `mg6_learned_buttons_load_from_old_and_hostile_files_and_go_with_delete`: a tanult gombtábla (`learnedButtons`, D1) újraindítás után Learn nélkül adja vissza a szerepet, a régi fájl betöltődik, a gyanús sorok kimaradnak |
| Device disconnect tests | ✅ (Qt-út) / ⏸ | `mg6_focus_loss_in_every_state_leaves_nothing_held`, `ac14_stuck_buttons_are_released_without_a_command`, `mg6_a_long_random_stream_never_sticks` (20 000 véletlen minta, fókuszvesztés után nincs lenyomott gomb és igény). Valódi lecsatlakozás a referenciagépen elhalasztva |
| Regression tests | ✅ | a teljes `cfa4-engine --lib` és a releváns Python-tesztkészlet (6. fejezet); a MIDI/HID út kódja nem változott |

## 2. Elfogadási kritériumok (a terv 22. fejezete)

| AC | Állapot | Bizonyíték | Mi hiányzik |
|---|---|---|---|
| AC-01 Felismerés | ✅ | `ac01_fixed_set_is_deterministic_and_within_the_rates` | – |
| AC-02 Egy út | ✅ | `ac02_a_bound_gesture_is_a_surface_action`, `a_mapped_stroke_is_one_surface_action_and_midi_is_unchanged`; a V-19 hangparancsok a `run_surface_action` → `run_menu_command` úton (`test_the_v19_audio_commands_run_through_the_engine_command_path`) | – |
| AC-03 Qt6 beállítási felület | ✅ | `qt-parity.md` 6.1–6.22, `test_every_gesture_section_is_on_the_control_surfaces_page` és a sorokban nevezett tesztek | – |
| AC-04 Bemeneti ütközésvédelem | 🟡 | 1. fejezet, „Input conflict tests” | a 16. fejezet minden helyzetére külön teszt |
| AC-05 Teljesítmény | ⏸ | felhős, szintetikus p95 88 µs (1. fejezet) | a referenciagépes mérés: p95 ≤ 10 ms, HUD ≤ 16 ms, 0 üresjárati többlet-CPU |
| AC-06 Ubuntu 26.04 / Wayland | ⏸ | MG0 útvonaltábla (4. fejezet) | weston headless CI-teszt a gesztusrétegre, kézi jegyzőkönyv KDE Plasmán |
| AC-07 Biztonság és megszakítás | ✅ | `ac07_cancel_and_timeout_do_not_dispatch`, `cancel_timeout_and_a_window_sample_while_disarmed_do_not_dispatch` | – |
| AC-08 Kiterjesztett gombtámogatás | 🟡 | `ac08_button_count_is_not_fixed`, `twelve_buttons_stay_a_list_and_a_combination_dispatches_once` (A/B út) | a C (evdev) út tetszőleges `EV_KEY` kóddal: az evdev-út nincs kész (MG0 12. döntés) |
| AC-09 Dinamikus Learn | ✅ | `ac09_learn_dispatches_nothing`, `learn_and_test_record_buttons_and_dispatch_nothing` | – |
| AC-10 Többgombos kombináció | ✅ | `ac10_combinations_are_deterministic`, `hold_and_a_three_button_chord_dispatch_once_each` | – |
| AC-11 Eszközönkénti profil | ⬜ | – | csak a C úton értelmezett; az evdev-út nincs kész |
| AC-12 Ismeretlen gomb | ✅ | `ac12_unknown_button_is_stored_and_does_not_dispatch` | – |
| AC-13 Képesség-felderítés | 🟡 | A/B út: a Qt által adott gombok listája (`test_the_button_list_follows_the_engine_and_is_not_a_fixed_set`) | a C út kódlistája (evdev) |
| AC-14 Gombállapot-biztonság | 🟡 / ⏸ | `ac14_stuck_buttons_are_released_without_a_command`, `mg6_focus_loss_in_every_state_leaves_nothing_held`, `mg6_a_long_random_stream_never_sticks` | valódi lecsatlakozás a referenciagépen |
| AC-15 Nincs regresszió | ✅ | `cfa4-engine` surface- és `control_surfaces`-tesztjei, `test_qt_control_surfaces.py` zöld (6. fejezet) | OSC-regresszió, ha az OSC elkészül |
| AC-16 Bemeneti adatvédelem | 🟡 | a Qt-út csak a CFA4 ablakában lát eseményt; evdev nem nyílik meg (`inspect_starts_on_the_qt_path_and_does_not_open_evdev`) | az evdev-rész (csak bekapcsolva, csak a kiválasztott eszközön) |
| AC-17 Akadálymentesség | 🟡 | állítható küszöbök, HUD-opciók; a V-19 hangparancsok menü-/billentyűútja megvan (D4) | minden köthető parancs menü- és billentyűútjának egyenkénti ellenőrzése |
| AC-18 Kezesség | 🟡 / ⏸ | `ac18_logical_roles_and_mirrored_ids_match`, `spatial_templates_do_not_mirror_and_ergonomic_ones_do`, `mirrored_ergonomic_stroke_keeps_its_id_and_spatial_direction_does_not_flip` | az evdev-út két esete; kézi jegyzőkönyv a referenciagépen (KDE `LeftHanded` be/ki) |

## 3. A 16. fejezet kockázatai és a V-pontok

| Pont | Állapot | Megjegyzés |
|---|---|---|
| Helyi menü (V-12) | ✅ (Qt-út) | `test_the_timeline_keeps_its_mouse_and_names_the_panel`, `test_without_a_window_combination_the_left_button_stays_on_the_mg4_path`; a §2.10 eltérés (MG0 12.2, 2. döntés) a bal lenyomást csak próbaként kezeli |
| Középső gomb (V-13) | 🟡 | a szűrő a középső gomb saját lenyomását a GUI-nak hagyja (`gesture_hud.py` `_conflicts`, motor: a szerkesztőn kívüli középső gombos kombináció elutasítása); Qt-oldali teszt a középső gombos fülbezárásra nincs |
| Középsőgomb-emuláció (V-14) | ⏸ | a bal + jobb rocker ütközhet a libinput emulációval; csak a referenciagépen mérhető |
| Evdev inaktív ablaknál (V-10), ugyanaz a gomb két úton (V-11), kezesség a két úton (V-30), logikai kombinációk a két úton (V-34) | ⬜ | az evdev-út hiányában nem értelmezhető; a Qt-út logikai szerepekkel dolgozik |
| „Kész” csak a `main`-en (V-21) | ⬜ | push nélkül nem teljesülhet |

## 4. Stabilizálás: az MG4–MG5 ismert kockázatai

| # | Kockázat | Állapot | Hol |
|---|---|---|---|
| S1 | **A szűrő többszörös jelentése.** A Qt a gyerek által nem kezelt egéreseményt másolatban a szülőknek is átadja, és az ablak saját szűrője is látja. Mindegyik külön mintaként ment a motorhoz. | javítva: egy esemény egyszer megy, az első kézbesítés (a mutató alatti widget) számít, mint MG4-ben | `gesture_hud.py` `_repeated`; `test_one_mouse_event_is_reported_once_however_far_it_propagates` |
| S2 | **Elavult igény.** A `buttonClaims` az utolsó válasz kontextusából jön; más panel fölött tévesen elvehette a jobb vagy középső gombot. | javítva: az igény csak annál a widgetnél érvényes, amelynek a mintájára a válasz jött | `gesture_hud.py` `_read_codes`, `_claimable`; `test_a_button_claim_holds_only_over_the_panel_it_was_named_for` |
| S3 | **Késő szonda és késő élesítés.** Az ablakréteg az élesítést és a `probeCodes`-t csak induláskor kérdezte le; a Beállításokban bekapcsolt „Use gestures in the window” újraindításig nem hatott. | javítva: az ablak újraaktiválásakor a réteg újra lekérdez | `gesture_hud.py` `eventFilter` (`WindowActivate`); `test_arming_made_while_the_window_was_inactive_reaches_it` |

Az S3 viselkedésváltozás: az MG4-ben a bekapcsolás csak újraindítás után hatott, mostantól azonnal. A szándékolt MG4-viselkedést állítja helyre (a jelölőnégyzet működik). István jóváhagyta (D5).

## 5. Tulajdonosi döntések (2026-12-01) és megvalósításuk

| # | Döntés | Megvalósítás | Bizonyíték |
|---|---|---|---|
| D1 | A tanult gombtábla legyen perzisztens | `gesture_ui.rs`: új, additív `learnedButtons` mező a `gesture-ui.json`-ban (`{"code", "role"}`, a szerep a logikai index, 3-tól). Ha a mező hiányzik, a betöltés nem nyúl a futó táblához, így a régi fájlok is betöltődnek. A gyanús sorok (fix gomb, 3 alatti szerep, 0-s kód, dupla kód vagy szerep, 128 fölötti sor) kimaradnak. `gesture_runtime.rs`: `learned_table`, `restore_learned`, `clear_learned` | `mg6_learned_buttons_load_from_old_and_hostile_files_and_go_with_delete`, `mg6_the_whole_setup_survives_a_restart` |
| D2 | A HUD nyoma ne legyen eltolva | `gesture_hud.py` `_sample`: a minta az ablak koordinátájában megy, ugyanabban, amelyben a HUD rajzol | `test_samples_and_the_hud_trail_share_the_window_coordinates`, `mg6_recognition_does_not_depend_on_the_coordinate_origin` (ugyanaz a vonás három eltolásnál ugyanazt adja) |
| D3 | A nyom ne álljon meg 64 pont után | `gesture_ui.rs` `HUD_TRAIL = 64`: gördülő ablak, a legutóbbi 64 pont, korlátos memória | `mg6_the_hud_trail_follows_the_latest_points` |
| D4 | Az `audio.toggleScrubbing`, a `timeline.toggleMuteTargetedAudio` és a `timeline.toggleSoloTargetedAudio` futtatása | A három azonosító motorparancs (`crates/engine/src/keyboard.rs`, tesztje a `keyboard_tests.rs`-ben). Az `engine.commands` listázza őket, a Qt `run_surface_action` → `run_menu_command` úton futtatja, ugyanúgy, mint a billentyűjüket. Külön, csak Qt-s akció nem készült (döntés szerint): második végrehajtási út lenne ugyanarra a parancsra. Új felirat nincs | `test_the_v19_audio_commands_run_through_the_engine_command_path` (3 eset; a letiltott parancs nem fut) |
| D5 | Az S3 azonnali hatása maradhat | jóváhagyott | `test_arming_made_while_the_window_was_inactive_reaches_it` |

A D1 mellékhatása (jóváhagyott, marad): a profiltörlés a futó munkamenetben azonnal törli a tanult szerepeket, a tárolt táblával együtt.

## 6. Ellenőrzések (felhős gép, 2026-12-05)

A számok a helyi ágon futottak; az MG5-alap számai ugyanazzal a paranccsal készültek.

- `cargo fmt -p cfa4-engine --check`: rendben. `cargo clippy -p cfa4-engine --all-targets -- -D warnings`: rendben.
- `cargo test -p cfa4-engine --lib gesture`: 41 sikeres (MG5: 34).
- `cargo test -p cfa4-engine --lib`: 1173 sikeres (MG5: 1166), egy bukás, az `export_tests::cineform_presets_export_and_read_back`, amely az alapon is bukik. A `surface` szűrő 33, a `control_surfaces` 14 sikeres.
- ruff: rendben. mypy: ugyanaz a 83 környezeti hiba, mint az alapon (hiányzó `psycopg` / `sqlalchemy` csomag); a gesztusos fájlokban nincs hiba.
- pytest (`QT_AUDIO_BACKEND=alsa`, offscreen): `test_qt_gesture_mg6.py`, `test_qt_gesture_mg5.py`, `test_qt_gesture_ui.py`, `test_qt_control_surfaces.py`, `test_qt_translations.py`, `test_qt_installed_catalogs.py`, `test_qt_gui.py`: 289 sikeres, 135 kihagyott (MG5: 282 sikeres). Két bukás, mindkettő az alapon is: `test_hungarian_catalog_covers_the_qt_gui` és `test_window_menu_lists_every_egui_panel_with_its_shortcut`. A `test_waveform_channel_display_is_kept_between_sessions` a gép környezetében az alapon is szegmentációs hibával áll le, ezért kimaradt.
- Tesztkörnyezet: a gesztusos Qt-tesztek most azonnal törlik az ablakaikat. Enélkül az MG6-tesztek után futó MG5 zoom-teszt `MainWindow`-ja a `theme.apply`-ban (`app.setStyle`) összeomlott, ha a `test_qt_gui.py` is ugyanabban a futásban volt.

## 7. A kapu

**Gate MG6: nem teljesül.** Ami még hiányzik:
- **Fizikai mérések** (`elhalasztva`): AC-05, AC-06, AC-14 valódi lecsatlakozás, AC-18 kézi jegyzőkönyv, V-14.
- **Hiányzó evdev út** (MG0, 12. döntés): AC-08 és AC-13 C-útja, AC-11, AC-16 evdev része, valamint a 16. fejezetből a V-10, V-11, V-30 és V-34.
- **V-21:** csak a `main` ágon, zöld CI-vel lehet kész, ez push nélkül nem teljesülhet.
- **AC-17 🟡:** minden köthető parancs menü- és billentyűútját egyenként nem ellenőriztem. **AC-04 🟡:** a 16. fejezet helyzeteire nincs helyzetenként külön teszt.
