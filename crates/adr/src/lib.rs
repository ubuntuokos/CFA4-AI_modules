//! CFA4 ADR Governance validátor (F3): ADR Markdown front matter parse és strukturális ellenőrzés.

pub mod model;
pub mod parse;
pub mod validate;

pub use model::{Adr, AdrFrontMatter, CATEGORIES, Finding, KNOWN_MODULES, Severity, Status, is_known_module, is_plan_ref_like};
pub use parse::{collect_md_files, parse_adr, parse_adr_str};
pub use validate::{validate_all, validate_one};
