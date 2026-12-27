//! CFA4 ADR Governance validátor (F3): ADR Markdown front matter parse és strukturális ellenőrzés.

pub mod model;
pub mod parse;
pub mod validate;

pub use model::{Adr, AdrFrontMatter, CATEGORIES, Finding, Severity, Status};
pub use parse::{collect_md_files, parse_adr, parse_adr_str};
pub use validate::{validate_all, validate_one};
