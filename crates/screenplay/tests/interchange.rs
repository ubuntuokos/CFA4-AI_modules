// SPDX-License-Identifier: GPL-3.0-or-later
// Ports the codec, branch and limit cases of FA3 `tests/test_screenplay.py`
// (ubuntuokos/Final-Architecture-v3.0, commit 2476ee7d, Apache-2.0, Copyright István Horváth).

use std::collections::BTreeSet;

use cfa4_screenplay::{
    Document, Element, ElementKind, Error, Frame, Framing, Movement, Origin, Profile, Shot, Span, Style, edit, fdx, filmdsl, fountain, json, shots, text,
};
use proptest::prelude::*;

const FOUNTAIN: &str = "Title: Árvizek
Author: Egy Szerző

INT. KONYHA - DAY #12A#

PROP: kék bögre; WARDROBE: szürke kabát; CLOSE ON the coffee.

@ANNA
(halkan)
Szép idő van!

EXT. KERT - NIGHT #12B#

@BÉLA
Elment a vihar.
";

const FDX: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<FinalDraft DocumentType="Script" Version="1" Template="No"><TitlePage><Content>
<Paragraph><Text>Title: Árvizek</Text></Paragraph><Paragraph><Text>Author: Egy Szerző</Text></Paragraph>
</Content></TitlePage><Content>
<Paragraph Type="Scene Heading" Number="12A"><Text>INT. KONYHA - DAY</Text></Paragraph>
<Paragraph Type="Action"><Text Style="Bold">PROP: kék bögre;</Text><Text> CLOSE ON.</Text></Paragraph>
<Paragraph Type="Character"><Text>ANNA</Text></Paragraph>
<Paragraph Type="Parenthetical"><Text>halkan</Text></Paragraph>
<Paragraph Type="Dialogue"><Text>Szép idő van!</Text></Paragraph>
</Content></FinalDraft>"#;

fn sample() -> Document {
    fountain::import(FOUNTAIN, Profile::Episodic, false).unwrap().0
}

fn kinds(doc: &Document) -> Vec<(ElementKind, &str)> {
    doc.elements().map(|e| (e.kind, e.text.as_str())).collect()
}

fn element(n: usize, kind: ElementKind, text: &str) -> Element {
    Element { id: format!("t-{n}"), kind, text: text.to_owned(), spans: Vec::new(), origin: Origin::User }
}

#[test]
fn fountain_import_and_round_trip() {
    let doc = sample();
    assert_eq!(doc.scenes.len(), 2);
    assert_eq!(doc.scenes[0].number.as_deref(), Some("12A"));
    assert_eq!(doc.title_lines[0], "Title: Árvizek");
    assert_eq!(doc.scenes[0].elements[2].kind, ElementKind::Parenthetical);
    let (out, receipt) = fountain::export(&doc, false).unwrap();
    assert!(!receipt.is_lossy());
    let (again, _) = fountain::import(&out, Profile::Episodic, false).unwrap();
    assert_eq!(again, doc);
}

#[test]
fn fdx_import_and_round_trip_keeps_styles() {
    let (doc, receipt) = fdx::import(FDX, Profile::TvMovie, false).unwrap();
    assert!(!receipt.is_lossy());
    assert!(doc.scenes[0].elements[0].spans[0].styles.contains(&Style::Bold));
    let (out, _) = fdx::export(&doc, false).unwrap();
    let (again, _) = fdx::import(&out, Profile::TvMovie, false).unwrap();
    assert_eq!(again, doc);
}

#[test]
fn mixed_styles_need_opt_in_for_fountain() {
    let (doc, _) = fdx::import(FDX, Profile::Feature, false).unwrap();
    assert!(matches!(fountain::export(&doc, false), Err(Error::Fidelity { .. })));
    let (text, receipt) = fountain::export(&doc, true).unwrap();
    assert!(receipt.is_lossy());
    assert!(text.contains("\nANNA\n(halkan)\n"));
}

#[test]
fn text_before_the_first_scene_is_preserved() {
    let (doc, _) = fountain::import("FADE IN:\n\nINT. SZOBA - DAY\n\nCsend.\n", Profile::Feature, false).unwrap();
    assert_eq!(doc.preamble[0].text, "FADE IN:");
    let (out, _) = fountain::export(&doc, false).unwrap();
    assert_eq!(fountain::import(&out, Profile::Feature, false).unwrap().0, doc);
}

#[test]
fn ambiguous_lines_are_forced_and_survive() {
    let mut doc = Document::new("s", Profile::Feature).unwrap();
    let elements = vec![
        element(1, ElementKind::Action, "INT. nem fejléc"),
        element(2, ElementKind::Action, "BUMM"),
        element(3, ElementKind::Action, "Title: nem címoldal"),
        element(4, ElementKind::Action, "> nem váltás"),
        element(5, ElementKind::Character, "Kis Pista"),
        element(6, ElementKind::Dialogue, "INT. ez is szöveg"),
        element(7, ElementKind::Transition, "Lassú átúszás"),
        element(8, ElementKind::Transition, "CUT TO:"),
        element(9, ElementKind::Character, "NÉMA"),
    ];
    doc.preamble = elements;
    doc.scenes.push(cfa4_screenplay::Scene {
        shots: Vec::new(),
        id: "sc".into(),
        heading: "BELSŐ. KONYHA - NAPPAL".into(),
        number: None,
        elements: Vec::new(),
        card: Default::default(),
    });
    let (out, _) = fountain::export(&doc, false).unwrap();
    let (again, _) = fountain::import(&out, Profile::Feature, false).unwrap();
    assert_eq!(kinds(&again), kinds(&doc), "{out}");
    assert_eq!(again.scenes[0].heading, "BELSŐ. KONYHA - NAPPAL");
    fdx::export(&doc, false).unwrap();
}

#[test]
fn unsupported_fountain_features_need_opt_in_and_stay_out() {
    let bad = FOUNTAIN.replace("EXT. KERT", "/* titkos\n\nEZT SEM\n*/\n\n[[megjegyzés]]\n\nEXT. KERT");
    assert!(matches!(fountain::import(&bad, Profile::Feature, false), Err(Error::Fidelity { .. })));
    let (doc, receipt) = fountain::import(&bad, Profile::Feature, true).unwrap();
    assert!(receipt.is_lossy());
    assert_eq!(kinds(&doc), kinds(&sample()));
}

#[test]
fn fdx_unknown_sections_need_opt_in() {
    let bad = FDX.replace("</TitlePage><Content>", "</TitlePage><Revisions/><Content>");
    assert!(matches!(fdx::import(&bad, Profile::Feature, false), Err(Error::Fidelity { .. })));
    assert!(fdx::import(&bad, Profile::Feature, true).unwrap().1.is_lossy());
}

#[test]
fn hostile_fdx_is_rejected() {
    let dtd = format!("<!DOCTYPE x [<!ENTITY leak SYSTEM \"file:///etc/passwd\">]>{}", FDX.split_once('\n').unwrap().1);
    assert!(fdx::import(&dtd, Profile::Feature, true).is_err());
    assert!(fdx::import("<FinalDraft>", Profile::Feature, true).is_err());
    assert!(fdx::import("<script><Content/></script>", Profile::Feature, true).is_err());
    let deep = format!("<FinalDraft><Content>{}{}</Content></FinalDraft>", "<a>".repeat(100_000), "</a>".repeat(100_000));
    assert!(fdx::import(&deep, Profile::Feature, false).is_err());
}

#[test]
fn oversized_input_and_nul_are_rejected() {
    let big = "x".repeat(cfa4_screenplay::MAX_SOURCE_BYTES + 1);
    assert!(matches!(fountain::import(&big, Profile::Feature, true), Err(Error::Limit(_))));
    assert!(fountain::import("INT. A\n\n\0\n", Profile::Feature, true).is_err());
    let many = "a\n\n".repeat(cfa4_screenplay::MAX_ELEMENTS + 1);
    assert!(matches!(fountain::import(&many, Profile::Feature, true), Err(Error::Limit(_))));
}

#[test]
fn json_is_lossless_and_strict() {
    let mut doc = sample();
    doc.scenes[0].elements[0].spans = vec![Span { text: doc.scenes[0].elements[0].text.clone(), styles: BTreeSet::from([Style::Bold, Style::Underline]) }];
    doc.scenes[0].elements[0].origin = Origin::Ai;
    let text = json::to_string(&doc).unwrap();
    assert_eq!(json::from_str(&text).unwrap(), doc);
    assert!(json::from_str(&text.replacen("\"revision\"", "\"extra\": 1, \"revision\"", 1)).is_err());
    let mut tampered = doc.clone();
    tampered.scenes[0].elements[0].spans[0].text.push('!');
    assert!(json::to_string(&tampered).is_err());
    doc.scenes[1].id = doc.scenes[0].id.clone();
    assert!(doc.validate().is_err());
}

#[test]
fn branches_and_scene_edits_are_independent() {
    let doc = sample();
    let branch = edit::fork_branch(&doc, "alternate-ending").unwrap();
    assert_eq!(branch.provenance.parent_sha256, Some(doc.digest().unwrap()));
    let id = branch.scenes[1].id.clone();
    let edited = edit::edit_scene(&branch, &id, Some("EXT. VÁROS - NIGHT"), None).unwrap();
    assert_eq!(edited.revision, 2);
    assert_eq!(branch.scenes[1].heading, doc.scenes[1].heading);
    assert_ne!(edited.scenes[1].heading, doc.scenes[1].heading);
    for bad in ["../escape", "main", "bad name", ""] {
        assert!(edit::fork_branch(&doc, bad).is_err(), "{bad}");
    }
    assert!(edit::edit_scene(&doc, "scene-404", Some("EXT. A"), None).is_err());
}

fn screenplay_line() -> impl Strategy<Value = String> {
    prop::sample::select(vec![
        "INT.", "EXT. ", "CUT TO:", "ANNA", "(halkan)", "@", "!", ">", "<", ".", "..", "#1#", " ", "*", "**", "_", "^", "~", "=", "[[", "]]", "/*", "*/",
        "Title: x", "szó", "Á", "&", "\"", "\t",
    ])
    .prop_map(str::to_owned)
    .prop_flat_map(|a| prop::collection::vec(Just(a), 1..2))
    .prop_map(|v| v.concat())
}

fn source() -> impl Strategy<Value = String> {
    prop::collection::vec(prop_oneof![prop::collection::vec(screenplay_line(), 0..4).prop_map(|v| v.concat()), Just(String::new())], 0..30)
        .prop_map(|lines| lines.join("\n"))
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(3000))]

    /// Import never panics, and an export that reports no loss reads back unchanged.
    #[test]
    fn lossless_exports_read_back(text in source()) {
        if let Ok((doc, _)) = fountain::import(&text, Profile::Feature, true) {
            for (export, import) in [
                (fountain::export as fn(&Document, bool) -> _, fountain::import as fn(&str, Profile, bool) -> _),
                (fdx::export, fdx::import),
            ] {
                if let Ok((out, _)) = export(&doc, false) {
                    let (again, _) = import(&out, Profile::Feature, false).unwrap();
                    prop_assert_eq!(kinds(&again), kinds(&doc), "{}", out);
                }
            }
        }
    }

    /// Whatever Fountain imports without a loss, it also writes back without one (CAD-02).
    #[test]
    fn a_cleanly_imported_script_exports_cleanly(text in source()) {
        if let Ok((doc, _)) = fountain::import(&text, Profile::Feature, false) {
            let exported = fountain::export(&doc, false);
            prop_assert!(exported.is_ok(), "{:?}", exported.err());
        }
    }

    #[test]
    fn arbitrary_input_never_panics(text in any::<String>()) {
        let _ = fountain::import(&text, Profile::Feature, true);
        let _ = fdx::import(&text, Profile::Feature, true);
        let _ = json::from_str(&text);
    }
}

#[test]
fn numbering_keeps_locked_numbers() {
    let script = "INT. A - DAY\n\nOne.\n\nINT. B - DAY #7#\n\nTwo.\n\nINT. C - DAY\n\nThree.\n";
    let (doc, _) = fountain::import(script, Profile::default(), false).unwrap();
    let numbers = |d: &cfa4_screenplay::Document| d.scenes.iter().map(|s| s.number.clone().unwrap()).collect::<Vec<_>>();
    assert_eq!(numbers(&edit::number_scenes(&doc).unwrap()), ["0A", "7", "7A"]);
    let (plain, _) = fountain::import("INT. A - DAY\n\nOne.\n\nINT. B - DAY\n\nTwo.\n", Profile::default(), false).unwrap();
    assert_eq!(numbers(&edit::number_scenes(&plain).unwrap()), ["1", "2"]);
}

#[test]
fn text_export_numbers_the_pages_and_keeps_speeches_whole() {
    let script = "INT. A - DAY\n\n".to_owned() + &"ANNA\nA line of speech.\n\n".repeat(40);
    let (doc, _) = fountain::import(&script, Profile::default(), false).unwrap();
    let (out, _) = text::export(&doc, false).unwrap();
    let pages: Vec<&str> = out.split('\x0c').collect();
    assert!(pages.len() > 1);
    for (index, page) in pages.iter().enumerate() {
        assert!(page.lines().count() <= text::PAGE_LINES + 2, "page {}", index + 1);
        if index > 0 {
            assert_eq!(page.lines().next().unwrap().trim(), format!("{}.", index + 1));
            assert_eq!(page.lines().nth(2).unwrap().trim(), "ANNA");
        }
    }
}

#[test]
fn a_scene_card_survives_a_text_edit_and_is_a_declared_loss_on_export() {
    let script = "INT. A - DAY\n\nOne.\n";
    let (doc, _) = fountain::import(script, Profile::default(), false).unwrap();
    let card = cfa4_screenplay::SceneCard { function: "turn".into(), state: "draft".into(), comment: "shorter\nplease".into() };
    let marked = edit::set_card(&doc, &doc.scenes[0].id, card.clone()).unwrap();
    let (again, _) = fountain::import("INT. A - DAY\n\nOne.\n\nTwo.\n", Profile::default(), false).unwrap();
    assert_eq!(edit::revise(&marked, &again).unwrap().scenes[0].card, card);
    assert!(matches!(fountain::export(&marked, false), Err(Error::Fidelity { .. })));
    assert!(fountain::export(&marked, true).unwrap().1.losses.iter().any(|l| l.at == "scene cards"));
}

#[test]
fn shots_get_ids_survive_a_text_edit_and_are_a_declared_loss_on_export() {
    let (doc, _) = fountain::import("INT. A - DAY\n\nOne.\n", Profile::default(), false).unwrap();
    let scene = doc.scenes[0].id.clone();
    let shot = Shot {
        framing: Some(Framing::CloseUp),
        lens_mm: Some(50),
        movement: Movement::DollyIn,
        duration: cfa4_time::Tick(cfa4_time::TICKS_PER_SECOND * 5),
        characters: vec!["anna".into()],
        frames: vec![Frame::default(), Frame { description: "closer".into(), ..Frame::default() }],
        ..Shot::default()
    };
    let boarded = shots::set_shots(&doc, &scene, vec![shot.clone(), shot]).unwrap();
    let ids: Vec<&str> = boarded.scenes[0].shots.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(ids, ["shot-000001", "shot-000002"]);
    assert_eq!(boarded.scenes[0].shots[1].frames[1].id, "frame-000004");
    assert_eq!(json::from_str(&json::to_string(&boarded).unwrap()).unwrap(), boarded);

    // reorder and remove are the same operation; kept ids stay
    let mut kept = boarded.scenes[0].shots.clone();
    kept.reverse();
    kept.truncate(1);
    let reordered = shots::set_shots(&boarded, &scene, kept).unwrap();
    assert_eq!(reordered.scenes[0].shots[0].id, "shot-000002");

    let (again, _) = fountain::import("INT. A - DAY\n\nOne.\n\nTwo.\n", Profile::default(), false).unwrap();
    assert_eq!(edit::revise(&boarded, &again).unwrap().scenes[0].shots, boarded.scenes[0].shots);
    assert!(fountain::export(&boarded, true).unwrap().1.losses.iter().any(|l| l.at == "storyboard"));
}

#[test]
fn hostile_shots_are_refused() {
    let (doc, _) = fountain::import("INT. A - DAY\n\nOne.\n", Profile::default(), false).unwrap();
    let scene = doc.scenes[0].id.clone();
    let bad = [
        Shot { duration: cfa4_time::Tick(-1), ..Shot::default() },
        Shot { duration: cfa4_time::Tick(i64::MAX), ..Shot::default() },
        Shot { lens_mm: Some(0), ..Shot::default() },
        Shot { id: "../x".into(), ..Shot::default() },
        Shot { characters: vec![String::new()], ..Shot::default() },
        Shot { notes: "\u{0}".into(), ..Shot::default() },
    ];
    for shot in bad {
        assert!(shots::set_shots(&doc, &scene, vec![shot]).is_err());
    }
    let twice = Shot { id: "s1".into(), ..Shot::default() };
    assert!(shots::set_shots(&doc, &scene, vec![twice.clone(), twice]).is_err());
    assert!(shots::set_shots(&doc, "no-such-scene", Vec::new()).is_err());
}

fn boarded() -> Document {
    let (doc, _) = fountain::import("INT. KONYHA - NIGHT\n\nANNA\nSzia.\n", Profile::default(), false).unwrap();
    let scene = doc.scenes[0].id.clone();
    let shot = Shot {
        framing: Some(Framing::CloseUp),
        lens_mm: Some(50),
        movement: Movement::DollyIn,
        duration: cfa4_time::Tick(1_270_080_000_000),
        characters: vec!["anna".into()],
        location: "loc-01".into(),
        dialogue: vec![doc.scenes[0].elements[1].id.clone()],
        references: vec!["asset-33".into()],
        frames: vec![Frame { description: "két\n\"sor\"".into(), ..Frame::default() }],
        ..Shot::default()
    };
    shots::set_shots(&doc, &scene, vec![shot]).unwrap()
}

fn entities() -> std::collections::HashSet<String> {
    ["anna", "loc-01"].into_iter().map(str::to_owned).collect()
}

#[test]
fn filmdsl_export_import_export_is_identical() {
    let doc = boarded();
    let film = filmdsl::export(&doc).unwrap();
    let text = filmdsl::to_string(&film).unwrap();
    assert!(text.contains("\"CU\"") && text.contains("\"DOLLY_IN\"") && text.contains("\"interior\": \"INT\""), "{text}");
    let read = filmdsl::from_str(&text).unwrap();
    assert_eq!(read, film);
    let (back, losses) = filmdsl::import(&doc, &read, &entities(), false).unwrap();
    assert!(losses.is_empty());
    assert_eq!(back.scenes, doc.scenes);
    assert_eq!(filmdsl::export(&back).unwrap().scenes, film.scenes);
    let yaml = filmdsl::to_yaml(&film).unwrap();
    assert!(yaml.contains("\"schema\": \"cfa4.filmdsl/1\""), "{yaml}");
    assert!(yaml.contains("\"kind\": \"DOLLY_IN\""), "{yaml}");
}

#[test]
fn filmdsl_import_fails_closed() {
    let doc = boarded();
    let good = filmdsl::to_string(&filmdsl::export(&doc).unwrap()).unwrap();
    let import = |text: &str, allow: bool| filmdsl::from_str(text).and_then(|f| filmdsl::import(&doc, &f, &entities(), allow));
    for (from, to) in [
        ("cfa4.filmdsl/1", "cfa4.filmdsl/9"),
        ("\"project\": \"", "\"project\": \"other-"),
        ("\"CU\"", "\"XX\""),
        ("\"anna\"", "\"bela\""),
        ("loc-01", "loc-99"),
        ("1270080000000", "-1"),
        ("\"scene-", "\"gone-"),
        ("\"el-", "\"no-"),
    ] {
        assert!(good.contains(from), "{from}");
        assert!(import(&good.replace(from, to), true).is_err(), "{from}");
    }
    let unknown = good.replacen("\"lens_mm\": 50", "\"lens_mm\": 50, \"iso\": 800", 1);
    assert!(filmdsl::to_string(&filmdsl::from_str(&unknown).unwrap()).unwrap().contains("\"iso\": 800"));
    assert!(matches!(import(&unknown, false), Err(Error::Fidelity { .. })));
    assert_eq!(import(&unknown, true).unwrap().1.len(), 1);
    assert!(import(&"[".repeat(100_000), true).is_err());
}

#[test]
fn a_rewritten_line_is_no_longer_covered_by_a_shot() {
    let doc = boarded();
    let (again, _) = fountain::import("INT. KONYHA - NIGHT\n\nANNA\nViszlát.\n", Profile::default(), false).unwrap();
    assert!(edit::revise(&doc, &again).unwrap().scenes[0].shots[0].dialogue.is_empty());
}

proptest! {
    #[test]
    fn mutated_filmdsl_never_panics(at in any::<prop::sample::Index>(), byte in any::<u8>()) {
        let doc = boarded();
        let mut bytes = filmdsl::to_string(&filmdsl::export(&doc).unwrap()).unwrap().into_bytes();
        let i = at.index(bytes.len());
        bytes[i] = byte;
        if let Ok(film) = filmdsl::from_str(&String::from_utf8_lossy(&bytes)) {
            let _ = filmdsl::import(&doc, &film, &entities(), true);
        }
    }
}

#[test]
fn the_filmdsl_schema_lists_every_exported_field() {
    fn check(value: &serde_json::Value, schema: &serde_json::Value, at: &str) {
        if let Some(map) = value.as_object() {
            for (key, inner) in map {
                let property = &schema["properties"][key];
                assert!(!property.is_null(), "{at}.{key} is not in the schema");
                check(inner, property, key);
            }
        }
        for item in value.as_array().into_iter().flatten() {
            check(item, &schema["items"], at);
        }
    }
    let schema: serde_json::Value = serde_json::from_str(include_str!("../schema/cfa4.filmdsl-1.schema.json")).unwrap();
    let film = serde_json::to_value(filmdsl::export(&boarded()).unwrap()).unwrap();
    check(&film, &schema, "filmdsl");
}

#[test]
fn a_changed_heading_in_filmdsl_is_a_reported_loss() {
    let doc = boarded();
    let text = filmdsl::to_string(&filmdsl::export(&doc).unwrap()).unwrap().replace("\"NIGHT\"", "\"DAY\"");
    let film = filmdsl::from_str(&text).unwrap();
    assert!(matches!(filmdsl::import(&doc, &film, &entities(), false), Err(Error::Fidelity { .. })));
}

#[test]
fn a_shot_refers_to_story_entities_by_their_own_ids() {
    let (doc, _) = fountain::import("INT. KONYHA - NAP\n\nÁll.\n", Profile::default(), false).unwrap();
    let scene = doc.scenes[0].id.clone();
    let shot = |id: &str| Shot { characters: vec![id.to_owned()], location: "L:KONYHA".into(), ..Shot::default() };
    assert!(shots::set_shots(&doc, &scene, vec![shot("C:NAGY ÉVA")]).is_ok());
    for bad in ["", "C:\u{7}", &"É".repeat(81)] {
        assert!(shots::set_shots(&doc, &scene, vec![shot(bad)]).is_err(), "{bad}");
    }
}
