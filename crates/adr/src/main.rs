use cfa4_adr::parse::{collect_md_files, parse_adr};
use cfa4_adr::validate::validate_all;
use serde_json::json;
use std::env;
use std::process::ExitCode;

fn collect_adrs(paths: &[String]) -> (Vec<cfa4_adr::model::Adr>, Vec<serde_json::Value>, usize) {
    let mut files: Vec<std::path::PathBuf> = Vec::new();
    for p in paths {
        files.extend(collect_md_files(std::path::Path::new(p)));
    }
    files.sort();
    let file_count = files.len();
    let mut adrs = Vec::new();
    let mut parse_findings = Vec::new();
    for f in &files {
        let fname = f.file_name().and_then(|s| s.to_str()).unwrap_or("").to_string();
        let fup = fname.to_uppercase();
        let skip_exact = matches!(fup.as_str(), "README.MD" | "ADR-INDEX.MD" | "ALIAS-TABLE.MD" | "MIGRATION-RECORD.MD" | "ADR-TEMPLATE.MD");
        if skip_exact || fup.contains("TEMPLATE") {
            continue;
        }
        match parse_adr(f) {
            Ok(a) => adrs.push(a),
            Err(cfa4_adr::parse::ParseError::NoFrontMatter) => {}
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
    (adrs, parse_findings, file_count)
}

fn cmd_index(paths: &[String]) -> ExitCode {
    let (adrs, _, _) = collect_adrs(paths);
    let mut entries: Vec<serde_json::Value> = Vec::new();
    for a in &adrs {
        entries.push(json!({
            "id": a.front.id,
            "title": a.front.title,
            "category": a.front.category,
            "status": a.front.status,
            "version": a.front.version,
            "modules": a.front.modules,
            "plans": a.front.plans,
            "technologies": a.front.technologies,
            "path": a.path,
        }));
    }
    let out = json!({ "count": entries.len(), "adrs": entries });
    println!("{}", serde_json::to_string_pretty(&out).unwrap_or_default());
    ExitCode::SUCCESS
}

fn cmd_search(query: &str, paths: &[String]) -> ExitCode {
    let (adrs, _, _) = collect_adrs(paths);
    let q = query.to_lowercase();
    let mut matches: Vec<serde_json::Value> = Vec::new();
    for a in &adrs {
        let mut haystack = String::new();
        if let Some(t) = &a.front.title {
            haystack.push_str(t);
            haystack.push(' ');
        }
        if let Some(id) = &a.front.id {
            haystack.push_str(id);
            haystack.push(' ');
        }
        if let Some(c) = &a.front.category {
            haystack.push_str(c);
            haystack.push(' ');
        }
        for m in &a.front.modules {
            haystack.push_str(m);
            haystack.push(' ');
        }
        for p in &a.front.plans {
            haystack.push_str(p);
            haystack.push(' ');
        }
        for t in &a.front.technologies {
            haystack.push_str(t);
            haystack.push(' ');
        }
        haystack.push_str(&a.body);
        if haystack.to_lowercase().contains(&q) {
            // snippet: first occurrence context
            let lower = haystack.to_lowercase();
            let idx = lower.find(&q).unwrap_or(0);
            let mut s = idx.saturating_sub(60);
            while s > 0 && !haystack.is_char_boundary(s) {
                s -= 1;
            }
            let mut e = (idx + q.len() + 60).min(haystack.len());
            while e < haystack.len() && !haystack.is_char_boundary(e) {
                e += 1;
            }
            let snippet = haystack[s..e].replace('\n', " ");
            matches.push(json!({
                "id": a.front.id,
                "title": a.front.title,
                "category": a.front.category,
                "status": a.front.status,
                "path": a.path,
                "snippet": snippet,
            }));
        }
    }
    let out = json!({ "query": query, "count": matches.len(), "matches": matches });
    println!("{}", serde_json::to_string_pretty(&out).unwrap_or_default());
    ExitCode::SUCCESS
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().collect();
    let mut i = 1;
    // subcommand detection
    if i < args.len() && args[i] == "index" {
        i += 1;
        let paths: Vec<String> = args[i..].to_vec();
        if paths.is_empty() {
            eprintln!("Hiba: nincs megadott útvonal. Használat: cfa4-adr index <útvonal>...");
            return ExitCode::from(2);
        }
        return cmd_index(&paths);
    }
    if i < args.len() && args[i] == "search" {
        i += 1;
        if i >= args.len() {
            eprintln!("Hiba: hiányzik a keresőkifejezés. Használat: cfa4-adr search <kifejezés> <útvonal>...");
            return ExitCode::from(2);
        }
        let query = args[i].clone();
        i += 1;
        let paths: Vec<String> = args[i..].to_vec();
        if paths.is_empty() {
            eprintln!("Hiba: nincs megadott útvonal. Használat: cfa4-adr search <kifejezés> <útvonal>...");
            return ExitCode::from(2);
        }
        return cmd_search(&query, &paths);
    }

    // validate mode (default)
    let mut paths: Vec<String> = Vec::new();
    while i < args.len() {
        let a = &args[i];
        if a == "check" || a == "validate" {
            i += 1;
            continue;
        }
        if a == "--help" || a == "-h" {
            println!("Használat: cfa4-adr [check|validate|index|search] <útvonal>...");
            println!("  validate: ADR-k strukturális ellenőrzése (JSON megállapítások).");
            println!("  index:    ADR-index (JSON) dokumentációs kereséshez.");
            println!("  search:   kulcsszó-keresés az ADR-ekben (JSON).");
            println!("  Kilépési kód 1, ha BLOCKER van (validate).");
            return ExitCode::SUCCESS;
        }
        paths.push(a.clone());
        i += 1;
    }

    if paths.is_empty() {
        eprintln!("Hiba: nincs megadott útvonal. Használat: cfa4-adr <útvonal>...");
        return ExitCode::from(2);
    }

    let (adrs, parse_findings, file_count) = collect_adrs(&paths);
    let findings = validate_all(&adrs);
    let mut all: Vec<serde_json::Value> = parse_findings;
    for f in &findings {
        all.push(serde_json::to_value(f).unwrap_or_default());
    }

    let blocker_count = all.iter().filter(|v| v["result"] == "BLOCKER").count();
    let warning_count = all.iter().filter(|v| v["result"] == "WARNING").count();
    let pass_count = all.iter().filter(|v| v["result"] == "PASS").count();

    let out = json!({
        "files": file_count,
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
