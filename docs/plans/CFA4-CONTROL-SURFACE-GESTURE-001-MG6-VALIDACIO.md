# CFA4-CONTROL-SURFACE-GESTURE-001 — MG6 validációs jelentés

| | |
|---|---|
| Fázis | MG6 – Validation & Stabilization (`…-1.1.md` 785–800. sor) |
| Ág | `cursor/gesture-mg6-validation`, az MG5 (`cursor/gesture-mg5-advanced-input`) tetején, helyben, push nélkül |
| Állapot | **A kapu nem teljesül** (7. fejezet). A fizikai referenciagépes mérések elhalasztva, az evdev-út nem létezik, a V-21 csak a `main`-en teljesülhet |
| Tulajdonosi döntések | D1–D5, Horváth István, 2026-12-01 (Europe/Budapest); MG0 audit 12.4 (a §2.10 eltérés: 12.3, a kapu: 12.5) |

Ez a jelentés csak azt állítja, amit teszt vagy kódhely bizonyít. Fizikai mérés ebben a fázisban nem történt; a helyettesítő eredmények felhős gépen, szintetikus eseményekkel készültek, és így vannak jelölve.

Jelölések: ✅ teljesül, bizonyítékkal · 🟡 részben · ⏸ elhalasztott fizikai mérés (`docs/development/deferred-physical-tests.md`) · ⬜ nem értelmezhető vagy nem készült el.

## 1. A terv MG6-pontjai

| Pont | Állapot | Bizonyíték |
|---|---|---|
| Unit tests | ✅ | `crates/surface-model/src/gesture.rs` (9 teszt), `crates/engine/src/gesture_runtime.rs` (10), `crates/engine/src/gesture_ui.rs` (28, ebből 7 MG6) |
| Recognition tests | ✅ | `ac01_fixed_set_is_deterministic_and_within_the_rates` (`gesture.rs`), `mg6_recognition_does_not_depend_on_the_coordinate_origin` |
| Button tests | ✅ | `ac08_button_count_is_not_fixed`, `ac09_learn_dispatches_nothing`, `ac12_unknown_button_is_stored_and_does_not_dispatch` (`gesture_runtime.rs`), `twelve_buttons_stay_a_list_and_a_combination_dispatches_once` |
| Combination tests | ✅ | `ac10_combinations_are_deterministic`, `hold_and_a_three_button_chord_dispatch_once_each`, az MG5 trigger-tesztjei (görgő, rocker, többgombos gesztus, terület) |
| Qt6 integration tests | ✅ | `test_qt_gesture_ui.py` (7), `test_qt_gesture_mg5.py` (11 eset), új `test_qt_gesture_mg6.py` (11 teszt, 20 eset), új `test_qt_gesture_display_servers.py` (3) |
| Wayland validation | 🟡 / ⏸ | új `test_qt_gesture_display_servers.py`: a gesztusréteg saját folyamatban weston 14.0.2 headless Waylandon, Xvfb X11-en és offscreen fut; QTest szintetikus ablakrendszer-eseményekkel egy oldalgombos vonás egyszer, ablakkoordinátában, a `timeline.canvas` névvel ér a motorhoz, és a HUD rajzol. Szerver nélkül az eset kihagyódik, `CFA4_REQUIRE_DISPLAY_SERVERS=1` mellett bukik. A KDE Plasma kézi jegyzőkönyv elhalasztva (AC-06) |
| Input conflict tests | ✅ (Qt-út) | `test_each_conflict_situation_blocks_the_gesture_and_keeps_the_widget` (a 16. fejezet 8 helyzete: jobb gomb, középső gomb, dupla kattintás, szövegmező, görgetősáv, splitter, modális dialógus, módosítóbillentyű; a minta ütközésként megy, semmi nincs elvéve, és a widget megkapja az eseményt), `test_normal_clicks_double_clicks_moves_and_wheel_stay_with_the_widget`, `test_the_timeline_keeps_its_mouse_and_names_the_panel` (jobb gomb, oldalgomb, szövegmező), `test_without_a_window_combination_the_left_button_stays_on_the_mg4_path`, `test_a_button_claim_holds_only_over_the_panel_it_was_named_for`, motor: `cancel_timeout_and_a_window_sample_while_disarmed_do_not_dispatch`. Az ütközésjelölt minta motoroldali kezelése a motor tesztjeiben |
| Performance tests | 🟡 / ⏸ | `mg6_release_to_surface_action_p95_stays_within_the_bound`: felhős gépen (8 vCPU, Intel Xeon), szintetikus mintákkal medián 63 µs, p95 88 µs, max 173 µs (n=400). `test_hud_frame_time_and_accessibility_options`: 64 pontos HUD-képkocka offscreen 1280x720-on, n=200, medián 0,254 ms, p95 0,337 ms (szintetikus, felhős gép; a teszt 16 ms-os p95-öt követel). Weston headless / Xvfb alatt 640x400-on p95 0,511 / 0,477 ms (szintetikus). `test_an_idle_window_sends_nothing`: gesztusgomb nélkül az ablakréteg nem küld mintát, nincs saját időzítője, a HUD rejtve marad. A referenciagépes HUD-idő és a 0 üresjárati többlet-CPU elhalasztva |
| Accessibility | 🟡 | állítható küszöbök és tartási idő (`thresholds_hud_and_evdev_are_configurable_and_evdev_stays_closed`), HUD csökkentett animáció és nagy kontraszt (`surface.gesture.configure` `hud`; `test_hud_frame_time_and_accessibility_options`: csökkentett animációnál nincs nyom, nagy kontrasztnál fehér). A V-19 parancsok menü-/billentyűútja egyenként: 8. fejezet. Lelet: nem minden köthető parancsnak van menü- ÉS billentyűútja |
| Persistence | ✅ | `mg6_the_whole_setup_survives_a_restart`: minden MG5-trigger, leképezés, küszöb, HUD, élesítés és a tanult gombok neve megmarad; `mg6_learned_buttons_load_from_old_and_hostile_files_and_go_with_delete`: a tanult gombtábla (`learnedButtons`, D1) újraindítás után Learn nélkül adja vissza a szerepet, a régi fájl betöltődik, a gyanús sorok kimaradnak |
| Device disconnect tests | ✅ (Qt-út) / ⏸ | `mg6_focus_loss_in_every_state_leaves_nothing_held`, `test_focus_loss_ends_the_stroke_and_the_claimed_state` (Qt-út: fókuszvesztéskor `focus` megy a motorhoz, a lenyomott gombok és az igény törlődnek, a következő események a panelé), `ac14_stuck_buttons_are_released_without_a_command`, `mg6_a_long_random_stream_never_sticks` (20 000 véletlen minta, fókuszvesztés után nincs lenyomott gomb és igény). Valódi lecsatlakozás a referenciagépen elhalasztva |
| Regression tests | ✅ | a teljes `cfa4-engine --lib` és a releváns Python-tesztkészlet (6. fejezet); a MIDI/HID út kódja nem változott |

## 2. Elfogadási kritériumok (a terv 22. fejezete)

| AC | Állapot | Bizonyíték | Mi hiányzik |
|---|---|---|---|
| AC-01 Felismerés | ✅ | `ac01_fixed_set_is_deterministic_and_within_the_rates` | – |
| AC-02 Egy út | ✅ | `ac02_a_bound_gesture_is_a_surface_action`, `a_mapped_stroke_is_one_surface_action_and_midi_is_unchanged`; a V-19 hangparancsok a `run_surface_action` → `run_menu_command` úton (`test_the_v19_audio_commands_run_through_the_engine_command_path`) | – |
| AC-03 Qt6 beállítási felület | ✅ | `qt-parity.md` 6.1–6.28, `test_every_gesture_section_is_on_the_control_surfaces_page` és a sorokban nevezett tesztek | – |
| AC-04 Bemeneti ütközésvédelem | ✅ (Qt-út) | 1. fejezet, „Input conflict tests”: a 16. fejezet 8 helyzete helyzetenként | valódi egérrel a referenciagépen (MG5 sorok a `deferred-physical-tests.md`-ben) |
| AC-05 Teljesítmény | 🟡 / ⏸ | felhős, szintetikus: motor p95 88 µs; HUD-képkocka p95 0,337 ms offscreen, 0,511 ms Waylanden, 0,477 ms X11-en; üresjáratban nincs minta és időzítő (1. fejezet) | a referenciagépes mérés: p95 ≤ 10 ms, HUD ≤ 16 ms, 0 üresjárati többlet-CPU |
| AC-06 Ubuntu 26.04 / Wayland | 🟡 / ⏸ | MG0 útvonaltábla (4. fejezet); `test_qt_gesture_display_servers.py` weston headless Waylandon és Xvfb X11-en (szintetikus események) | kézi jegyzőkönyv KDE Plasma 6.6.7-en, valódi egérrel |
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
| AC-17 Akadálymentesség | ✅ | állítható küszöbök, HUD-opciók (teszt); minden V-19 parancs menüből és billentyűvel is elérhető, a `mediaBrowser.select` jóváhagyott kivételével (8. fejezet, `test_qt_gesture_ac17.py`, `ac17_gesture_command_keys_are_free_and_scoped`) | a `mediaBrowser.select` jóváhagyott kivétel: nincs menü, nincs billentyű (8. fejezet) |
| AC-18 Kezesség | 🟡 / ⏸ | `ac18_logical_roles_and_mirrored_ids_match`, `spatial_templates_do_not_mirror_and_ergonomic_ones_do`, `mirrored_ergonomic_stroke_keeps_its_id_and_spatial_direction_does_not_flip` | az evdev-út két esete; kézi jegyzőkönyv a referenciagépen (KDE `LeftHanded` be/ki) |

## 3. A 16. fejezet kockázatai és a V-pontok

| Pont | Állapot | Megjegyzés |
|---|---|---|
| Helyi menü (V-12) | ✅ (Qt-út) | `test_the_timeline_keeps_its_mouse_and_names_the_panel`, `test_without_a_window_combination_the_left_button_stays_on_the_mg4_path`; a §2.10 eltérés (MG0 12.3; `qt-parity.md` 6.26) a bal lenyomást csak próbaként kezeli |
| Középső gomb (V-13) | ✅ (Qt-út) | a szűrő a középső gomb saját lenyomását a GUI-nak hagyja (`gesture_hud.py` `_conflicts`; `test_each_conflict_situation_blocks_the_gesture_and_keeps_the_widget` „middle button” eset: a widget megkapja a lenyomást); motor: a szerkesztőn kívüli középső gombos kombináció elutasítása. A valódi fülbezárás a referenciagépen |
| Középsőgomb-emuláció (V-14) | ⏸ | a bal + jobb rocker ütközhet a libinput emulációval; csak a referenciagépen mérhető |
| Evdev inaktív ablaknál (V-10), ugyanaz a gomb két úton (V-11), kezesség a két úton (V-30), logikai kombinációk a két úton (V-34) | ⬜ | az evdev-út hiányában nem értelmezhető; a Qt-út logikai szerepekkel dolgozik |
| „Kész” csak a `main`-en (V-21) | ⬜ | push nélkül nem teljesülhet |

## 4. Stabilizálás: az MG4–MG5 ismert kockázatai

| # | Kockázat | Állapot | Hol |
|---|---|---|---|
| S1 | **A szűrő többszörös jelentése.** A Qt a gyerek által nem kezelt egéreseményt másolatban a szülőknek is átadja, és az ablak saját szűrője is látja. Mindegyik külön mintaként ment a motorhoz. | javítva: egy esemény egyszer megy, az első kézbesítés (a mutató alatti widget) számít, mint MG4-ben | `gesture_hud.py` `_repeated`; `test_one_mouse_event_is_reported_once_however_far_it_propagates` |
| S2 | **Elavult igény.** A `buttonClaims` az utolsó válasz kontextusából jön; más panel fölött tévesen elvehette a jobb vagy középső gombot. | javítva: az igény csak annál a widgetnél érvényes, amelynek a mintájára a válasz jött | `gesture_hud.py` `_read_codes`, `_claimable`; `test_a_button_claim_holds_only_over_the_panel_it_was_named_for` |
| S3 | **Késő szonda és késő élesítés.** Az ablakréteg az élesítést és a `probeCodes`-t csak induláskor kérdezte le; a Beállításokban bekapcsolt „Use gestures in the window” újraindításig nem hatott. | javítva: az ablak újraaktiválásakor és a Beállítások bezárásakor a réteg újra lekérdez | `gesture_hud.py` `eventFilter` (`WindowActivate`), `main_window.py` `_settings_closed`; `test_arming_made_while_the_window_was_inactive_reaches_it`, `test_closing_preferences_makes_the_layer_read_the_state_again` |

Az S3 viselkedésváltozás: az MG4-ben a bekapcsolás csak újraindítás után hatott, mostantól azonnal. A szándékolt MG4-viselkedést állítja helyre (a jelölőnégyzet működik). István jóváhagyta (D5).

## 5. Tulajdonosi döntések (2026-12-01) és megvalósításuk

| # | Döntés | Megvalósítás | Bizonyíték |
|---|---|---|---|
| D1 | A tanult gombtábla legyen perzisztens | `gesture_ui.rs`: új, additív `learnedButtons` mező a `gesture-ui.json`-ban (`{"code", "role"}`, a szerep a logikai index, 3-tól). Ha a mező hiányzik, a betöltés nem nyúl a futó táblához, így a régi fájlok is betöltődnek. A gyanús sorok (fix gomb, 3 alatti szerep, 0-s kód, dupla kód vagy szerep, 128 fölötti sor) kimaradnak. `gesture_runtime.rs`: `learned_table`, `restore_learned`, `clear_learned` | `mg6_learned_buttons_load_from_old_and_hostile_files_and_go_with_delete`, `mg6_the_whole_setup_survives_a_restart` |
| D2 | A HUD nyoma ne legyen eltolva | `gesture_hud.py` `_sample`: a minta az ablak koordinátájában megy, ugyanabban, amelyben a HUD rajzol | `test_samples_and_the_hud_trail_share_the_window_coordinates`, `mg6_recognition_does_not_depend_on_the_coordinate_origin` (ugyanaz a vonás három eltolásnál ugyanazt adja) |
| D3 | A nyom ne álljon meg 64 pont után | `gesture_ui.rs` `HUD_TRAIL = 64`: gördülő ablak, a legutóbbi 64 pont, korlátos memória | `mg6_the_hud_trail_follows_the_latest_points` |
| D4 | Az `audio.toggleScrubbing`, a `timeline.toggleMuteTargetedAudio` és a `timeline.toggleSoloTargetedAudio` futtatása | A három azonosító motorparancs (`crates/engine/src/keyboard.rs`, tesztje a `keyboard_tests.rs`-ben). Az `engine.commands` listázza őket, a Qt `run_surface_action` → `run_menu_command` úton futtatja, ugyanúgy, mint a billentyűjüket. Külön, csak Qt-s akció nem készült (döntés szerint): második végrehajtási út lenne ugyanarra a parancsra. Új felirat nincs. Billentyű: az `audio.toggleScrubbing` alapból Shift+S; a némítás `Alt+Shift+U`, a szóló `Alt+Shift+S` (István, 2026-12-05, minden platformon). A Szekvencia menüpontjaik a 8. fejezetben vannak | `test_the_v19_audio_commands_run_through_the_engine_command_path` (3 eset; a letiltott parancs nem fut) |
| D5 | Az S3 azonnali hatása maradhat | jóváhagyott | `test_arming_made_while_the_window_was_inactive_reaches_it`, `test_closing_preferences_makes_the_layer_read_the_state_again` |

A D1 mellékhatása (jóváhagyott, marad): a profiltörlés a futó munkamenetben azonnal törli a tanult szerepeket, a tárolt táblával együtt.

## 6. Ellenőrzések (felhős gép, 2026-12-05)

A számok a helyi ágon futottak; az MG5-alap számai ugyanazzal a paranccsal készültek. A Rust-kód a hiánypótlásban nem változott (csak Python-teszt, egy Qt-sor és dokumentáció), ezért a teljes `--lib` futás az első MG6-körből való; az AC-17 körben változott, az új számok a táblázat alatt vannak.

| Parancs | Eredmény |
|---|---|
| `cargo fmt -p cfa4-engine --check`; `cargo clippy -p cfa4-engine --all-targets -- -D warnings` | rendben (`--all` alatt a `vendor` régi eltérései látszanak, ehhez a fázis nem nyúlt) |
| `cargo test -p cfa4-engine --lib gesture` | 41 sikeres (MG5: 34) |
| `cargo test -p cfa4-engine --lib` | 1173 sikeres (MG5: 1166), egy bukás: az alapon is bukó `export_tests::cineform_presets_export_and_read_back`. A `surface` szűrő 33, a `control_surfaces` 14 sikeres |
| `cargo test -p cfa4-surface` / `-p cfa4-surface-model` | 25 / 20 sikeres |
| `ruff check python`; `ruff format --check` az új tesztfájlokon; `mypy` | rendben; a mypy ugyanazt a 83 környezeti hibát adja, mint az alap (hiányzó `psycopg` / `sqlalchemy`), a gesztusos fájlokban nincs hiba |
| `CFA4_REQUIRE_DISPLAY_SERVERS=1 QT_AUDIO_BACKEND=alsa pytest test_qt_gesture_display_servers.py test_qt_gesture_mg6.py test_qt_gesture_mg5.py test_qt_gesture_ui.py test_qt_control_surfaces.py test_qt_translations.py test_qt_installed_catalogs.py test_qt_gui.py` (offscreen, a Wayland- és X11-eset saját szerverrel) | 305 sikeres, 135 kihagyott (az első MG6-kör: 289; MG5: 282). Két bukás, mindkettő az alapon is: `test_hungarian_catalog_covers_the_qt_gui` és `test_window_menu_lists_every_egui_panel_with_its_shortcut`. A `test_waveform_channel_display_is_kept_between_sessions` a gép környezetében az alapon is szegmentációs hibával áll le, ezért kimaradt |

**AC-17 kör (2026-12-05, István jóváhagyása után; a fenti táblázat az előző kör állapota).** Ebben a körben a Rust-kód is változott (`project_tools.rs`, `shortcut_presets.rs`, két tesztfájl), ezért a motor tesztjei újra futottak; ugyanazok a parancsok, ugyanazon a gépen.

| Parancs | Eredmény |
|---|---|
| `cargo fmt -p cfa4-engine --check`; `cargo clippy -p cfa4-engine --all-targets -- -D warnings` | rendben |
| `cargo test -p cfa4-engine --lib gesture` | 42 sikeres (előző kör: 41; az új `ac17_gesture_command_keys_are_free_and_scoped` is ide esik) |
| `cargo test -p cfa4-engine --lib` | 1175 sikeres (előző kör: 1173; új: `file_import_from_media_browser_runs_media_browser_import`, `ac17_gesture_command_keys_are_free_and_scoped`), egy bukás: az alapon is bukó `export_tests::cineform_presets_export_and_read_back` |
| `cargo test -p cfa4-surface` / `-p cfa4-surface-model` | 25 / 20 sikeres (változatlan) |
| `cargo test -p cfa4-ui-egui --test keyboard_ui` / `--test menus_ui` (csak futtatva, az egui-kódhoz nem nyúltam; a megosztott billentyűtáblákat és a `file.importFromMediaBrowser` hívásait nézi) | 7 / 8 sikeres |
| `ruff check python`; `mypy` (a `qtvenv` értelmezőjével) | rendben; a mypy ugyanazt a 83 környezeti hibát adja, az új fájlokban nincs |
| `CFA4_REQUIRE_DISPLAY_SERVERS=1 QT_AUDIO_BACKEND=alsa pytest` ugyanazzal a fájlkészlettel + `test_qt_gesture_ac17.py` | 311 sikeres (előző kör: 305; az új fájl 6 tesztje), 135 kihagyott, ugyanaz a két alapbukás (`test_hungarian_catalog_covers_the_qt_gui`: egy DCP-javítási szöveg, nem az AC-17 szövegei; `test_window_menu_lists_every_egui_panel_with_its_shortcut`). A `test_waveform_channel_display_is_kept_between_sessions` továbbra is kimarad |

**AC-17 billentyűcsere (2026-12-05, István: „Némítás Alt+Shift+U, szóló Alt+Shift+S legyen”).** A némítás és a szóló alapbillentyűje minden platformon `Alt+Shift+U` / `Alt+Shift+S`; a korábbi `Ctrl+Alt+M` / `Ctrl+Alt+S` kiesett. Ugyanazok a parancsok, ugyanazon a gépen, az előző AC-17 kör számaihoz képest:

| Parancs | Eredmény |
|---|---|
| `cargo fmt -p cfa4-engine --check`; `cargo clippy -p cfa4-engine --all-targets -- -D warnings` | rendben |
| `cargo test -p cfa4-engine --lib gesture` | 42 sikeres (változatlan) |
| `cargo test -p cfa4-engine --lib` | 1175 sikeres, egy bukás: az alapon is bukó `export_tests::cineform_presets_export_and_read_back` (változatlan) |
| `cargo test -p cfa4-surface` / `-p cfa4-surface-model` | 25 / 20 sikeres (változatlan) |
| `ruff check python` | rendben |
| `CFA4_REQUIRE_DISPLAY_SERVERS=1 QT_AUDIO_BACKEND=alsa pytest` ugyanazzal a fájlkészlettel + `test_qt_gesture_ac17.py` | 311 sikeres, 135 kihagyott, ugyanaz a két alapbukás (változatlan) |

Szintetikus mérések (felhős gép, 8 vCPU Intel Xeon; nem referenciagépes számok): motor felengedéstől `surfaceAction`-ig medián 63 µs, p95 88 µs, max 173 µs (n=400); HUD-képkocka 64 ponttal offscreen 1280x720 medián 0,254 ms, p95 0,337 ms; weston headless 640x400 medián 0,238 ms, p95 0,511 ms; Xvfb 640x400 medián 0,258 ms, p95 0,477 ms (n=200). A számok futásonként kissé változnak; a tesztek csak a 16 ms-os felső korlátot követelik.

Tesztkörnyezet: a gépre a `weston` (14.0.2, a Wayland-teszthez) került fel; az Xvfb már megvolt. A `test_qt_gui.py` `QT_AUDIO_BACKEND=alsa` mellett fut, mert PipeWire-démon nélkül a Qt Multimedia egy lejátszási tesztben összeomlik; ez a gép környezete, a kódot nem érinti. A gesztusos Qt-tesztek azonnal törlik az ablakaikat. Enélkül az MG6-tesztek után futó MG5 zoom-teszt `MainWindow`-ja a `theme.apply`-ban (`app.setStyle`) összeomlott, ha a `test_qt_gui.py` is ugyanabban a futásban volt.

A `docs/coordination.md` R6.1 szerinti teljes `cargo xtask ci` és `cargo test --workspace --exclude cfa4-ui --release` futás nem része ennek a helyi fázisnak; a push előtti lépésben kell lefuttatni.

## 7. A kapu

**Gate MG6: nem teljesül.** Ami még hiányzik:
- **Fizikai mérések** (`elhalasztva`): AC-05 a referenciagépen (a szintetikus számok megvannak), AC-06 KDE Plasma kézi jegyzőkönyv (a weston/Xvfb teszt megvan), AC-14 valódi lecsatlakozás, AC-18 kézi jegyzőkönyv, V-14.
- **Hiányzó evdev út** (MG0, 12. döntés): AC-08 és AC-13 C-útja, AC-11, AC-16 evdev része, valamint a 16. fejezetből a V-10, V-11, V-30 és V-34.
- **V-21:** csak a `main` ágon, zöld CI-vel lehet kész, ez push nélkül nem teljesülhet.

Az **AC-17 teljesül** (8. fejezet): minden V-19 parancsnak van menüpontja és alapbillentyűje, a `mediaBrowser.select` jóváhagyott kivételével (nincs menü, nincs billentyű). A némítás `Alt+Shift+U`, a szóló `Alt+Shift+S`, minden platformon (István, 2026-12-05).

## 8. AC-17: a V-19 parancsok menü- és billentyűútja, egyenként

A terv AC-17-e: „minden gesztushoz köthető parancs menüből és billentyűvel is elérhető”. Forrás: a motor parancsregisztere (`commands.rs`, `keyboard.rs`), a motor billentyűtáblái (`shortcut_presets.rs` `CFA4_PANEL`), a Qt saját parancsai (`main_window.py` `local_commands`, `AC17_COMMANDS`) és a panelek menüi. A `playback.*`, `playhead.*` és `window.*` névtér parancsait egyenként nem néztem végig.

**Állapot (2026-12-05, István jóváhagyása után):** a javaslat (`AC17-PROPOSAL.md`) minden sora megvalósult, a 2. pont szerint a `mediaBrowser.select` jóváhagyott kivétel, a 3. pont szerint a Fájl-tétel a `mediaBrowser.import` parancsot futtatja (3.B), a 4. pont szerint a Médiaböngésző-tételek a Fájl ▸ Médiaböngésző almenübe kerültek. Nem készült „Ugrás könyvtárra…” párbeszéd és semmi más új.

| Parancs | Menü | Billentyű | Megjegyzés |
|---|---|---|---|
| `mediaBrowser.navigate` | **új:** Fájl ▸ Médiaböngésző ▸ Vissza / Előre / Egy szinttel feljebb; a panel ‹ › ↑ gombjai | **új:** `Alt+Left` / `Alt+Right` / `Alt+Up`, csak a Media Browser panelen | a menü és a billentyű Qt-parancsa (`mediaBrowser.goBack` / `.goForward` / `.goUp`) a panel meglévő `navigate` hívását futtatja (`back` / `forward` / `up`); a motorparancs változatlan, mert paramétert kér, ezért nem köthető. A menüpont nyitott menüben szürke, ha nincs hová menni |
| `mediaBrowser.select` | nincs; kattintás a listában | nincs | **jóváhagyott AC-17 kivétel (István, 2026-12-05):** a parancs a mutató alatti bejegyzést választja, ezt csak mutató vagy útvonal-paraméter nevezheti meg; menüpontot és billentyűt nem kap |
| `mediaBrowser.openInSource` | a panel helyi menüje: „Open In Source Monitor” | `Shift+O` a Media Browser panelen | változatlan |
| `mediaBrowser.favorite` | **új:** Fájl ▸ Médiaböngésző ▸ Hozzáadás a kedvencekhez / Eltávolítás a kedvencek közül (a mutatott mappa állapota szerint); a panel helyi menüje | **új:** `Alt+Shift+F`, csak a Media Browser panelen | Qt-parancs: `mediaBrowser.toggleFavorite`, a panel menüjének hívása (`remove` a mappa állapota szerint) |
| `mediaBrowser.import` | a meglévő Fájl ▸ Import from Media Browser (**most ezt a parancsot futtatja**, 3.B); a panel helyi menüje | a meglévő `Cmd+Alt+I` (Linuxon `Ctrl+Alt+I`) | egy menüpont marad, nincs második; a mappa bin lesz, mint a panelből |
| `view.zoomIn` / `view.zoomOut` / `view.zoomToSequence` | Nézet menü (a Nagyítás és a Kicsinyítés eddig **nem** volt a menüben, csak a Szekvenciához igazítás; most mindhárom) | **új alap:** `=` / `-` / `\` (az egui `menus.rs` billentyűi; a motor Premiere-táblája ezt eddig is megadta, a `local_commands` most maga is) | az idővonal +, − és Fit gombja is marad |
| `audio.toggleScrubbing` | **új:** Szekvencia ▸ Hang léptetés közben be/ki | `Shift+S` (meglévő) | a menü a motor parancsát hívja |
| `effects.apply` | **új:** Klip ▸ Effekt alkalmazása | **új:** `Alt+Shift+E` | Qt-parancs: `effects.applySelected`; az Effects panel kijelölt effektjét a kijelölt klipekre alkalmazza (`effects.apply`, vagy `presets.apply` / `lumetri.applyPreset` presetnél); kijelölés nélkül a motor saját hibája válaszol („need `effect`”) |
| `effects.remove` | **új:** Klip ▸ Effekt eltávolítása | **új:** `Cmd+Alt+Shift+E` (Linuxon `Ctrl+Alt+Shift+E`) | Qt-parancs: `effects.removeSelected`; az Effect Controls kijelölt effektjét (`clip` + `index`) távolítja el; kijelölés nélkül a motor „need `clip`” hibája. Belső effektet a motor továbbra is elutasít |
| `timeline.toggleMuteTargetedAudio` / `timeline.toggleSoloTargetedAudio` | **új:** Szekvencia ▸ Némítás be/ki minden célzott hangsávon / Szóló be/ki minden célzott hangsávon | **új, minden platformon:** némítás `Alt+Shift+U`, szóló `Alt+Shift+S` (István, 2026-12-05: „Némítás Alt+Shift+U, szóló Alt+Shift+S legyen”) | a korábbi `Ctrl+Alt+M` / `Ctrl+Alt+S` kiesett Linuxon és Windowson (`Cmd+Alt+M` = `markers.clearCurrent`, `Cmd+Alt+S` = `file.saveCopy`); az új pár ütközésmentes macOS-en, Windowson és Linuxon, a régi kötés nincs meg |

**Lezárt lelet (István, 2026-12-05):** a korábbi `Ctrl+Alt+M` / `Ctrl+Alt+S` Linuxon és Windowson a `Cmd+Alt+M` (`markers.clearCurrent`) és a `Cmd+Alt+S` (`file.saveCopy`) ellen ütközött (`Chord::effective`, `drop_control_collisions`). István a minden platformon érvényes `Alt+Shift+U` (némítás) és `Alt+Shift+S` (szóló) párt választotta; a régi `Ctrl`-os kötés nincs meg. A `ac17_gesture_command_keys_are_free_and_scoped` teszt mindhárom platformon rögzíti az új kötést, az ütközésmentességet, és azt, hogy a `markers.clearCurrent` és a `file.saveCopy` megtartja a billentyűjét.

Az `effects.remove` billentyűje: a javaslat `Cmd+Alt+Shift+E`-t írt, a jóváhagyás szövege `Ctrl+Alt+Shift+E`-t; Linuxon és Windowson ez ugyanaz a billentyű, macOS-en két különböző. A javaslat betűjét (`Cmd`) valósítottam meg; a `Cmd+Alt+Shift+E` és a `Ctrl+Alt+Shift+E` hatásos alakja egyaránt szabad.

Ellenőrzés: `test_qt_gesture_ac17.py` (menüpont és billentyű minden V-19 parancshoz, a kivétel nélkül; a Media Browser-billentyűk csak a panel fókuszában futnak; az elemek a várt parancsot futtatják) és a Rust `ac17_gesture_command_keys_are_free_and_scoped` (a billentyűk feloldása, hatóköre és ütközésmentessége macOS-en, Windowson és Linuxon).

## 9. Nyitott pontok

1. **AC-17 (döntve, 2026-12-05):** a némítás `Alt+Shift+U`, a szóló `Alt+Shift+S`, minden platformon. Az AC-17 teljesül, a `mediaBrowser.select` jóváhagyott kivétel (nincs menü, nincs billentyű; 8. fejezet).
2. **Push előtt hátravan:** a helyi trailer cseréje valódi munkamenet-azonosítóra (ha lesz), majd a `cargo xtask ci` és a `cargo test --workspace --exclude cfa4-ui --release` futtatása.
3. A három alapon is bukó teszt (CineForm export, két Qt GUI teszt) nem ehhez a fázishoz tartozik.
4. A gép környezete: weston telepítve; a `test_qt_gui.py` csak `QT_AUDIO_BACKEND=alsa` mellett fut.
