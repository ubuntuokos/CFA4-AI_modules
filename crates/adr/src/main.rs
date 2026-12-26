use cfa4_adr::parse::{collect_md_files, parse_adr};
use cfa4_adr::validate::validate_all;
use serde_json::json;
use std::env;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = env::args().collect();
    // skip program name
    let mut paths: Vec<String> = Vec::new();
    let mut i = 1;
    while i < args.len() {
        let a = &args[i];
        if a == "check" || a == "validate" {
            i += 1;
            continue;
        }
        if a == "--help" || a == "-h" {
            println!("Használat: cfa4-adr [check|validate] <útvonal>...");
            println!("  A megadott fájlokat/könyvtárakat ADR-ként parse-olja és strukturálisan ellenőrzi.");
            println!("  Kimenet: JSON a megállapításokkal. Kilépési kód 1, ha BLOCKER van.");
            return ExitCode::SUCCESS;
        }
        paths.push(a.clone());
        i += 1;
    }

    if paths.is_empty() {
        eprintln!("Hiba: nincs megadott útvonal. Használat: cfa4-adr <útvonal>...");
        return ExitCode::from(2);
    }

    // collect md files
    let mut files: Vec<std::path::PathBuf> = Vec::new();
    for p in &paths {
        files.extend(collect_md_files(std::path::Path::new(p)));
    }
    files.sort();

    // parse
    let mut adrs = Vec::new();
    let mut parse_findings = Vec::new();
    for f in &files {
        let fname = f.file_name().and_then(|s| s.to_str()).unwrap_or("").to_string();
        let fup = fname.to_uppercase();
        // Ismert nem-ADR dokumentumok kihagyása (pontos név).
        let skip_exact = matches!(fup.as_str(), "README.MD" | "ADR-INDEX.MD" | "ALIAS-TABLE.MD" | "MIGRATION-RECORD.MD" | "ADR-TEMPLATE.MD");
        // Sablonok kihagyása (névrészlet).
        if skip_exact || fup.contains("TEMPLATE") {
            continue;
        }
        match parse_adr(f) {
            Ok(a) => adrs.push(a),
            Err(cfa4_adr::parse::ParseError::NoFrontMatter) => {
                // Nem ADR fájl (nincs front matter) – csendes kihagyás.
            }
            Err(e) => {
                parse_findings.push(json!({
                    "check_id": "ADR-PARSE-001",
                    "adr_id": null,
                    "result": "BLOCKER",
                    "rule_id": "R-PARSE",
                    "message": e.to_string(),
                    "evidence": f.display().to_string(),
                }));
            }
        }
    }

    let findings = validate_all(&adrs);
    // prepend parse findings
    let mut all: Vec<serde_json::Value> = parse_findings;
    for f in &findings {
        all.push(serde_json::to_value(f).unwrap_or_default());
    }

    let blocker_count = all.iter().filter(|v| v["result"] == "BLOCKER").count();
    let warning_count = all.iter().filter(|v| v["result"] == "WARNING").count();
    let pass_count = all.iter().filter(|v| v["result"] == "PASS").count();

    let out = json!({
        "files": files.len(),
        "adrs": adrs.len(),
        "findings": all,
        "summary": {
            "pass": pass_count,
            "warning": warning_count,
            "blocker": blocker_count,
        }
    });
    println!("{}", serde_json::to_string_pretty(&out).unwrap_or_default());

    if blocker_count > 0 { ExitCode::from(1) } else { ExitCode::SUCCESS }
}
