// SPDX-License-Identifier: GPL-3.0-or-later
// Rust port of FA3 `src/fa3_screenplay.py` (ubuntuokos/Final-Architecture-v3.0,
// commit 2476ee7d8844a4964fabbd4e565dabfcd4cb982e, Apache-2.0, Copyright István Horváth).
//! CFA4 JSON, the canonical and lossless form. Unknown fields are rejected.

use crate::model::invalid;
use crate::{Document, Error, MAX_JSON_BYTES, Result};

pub fn from_str(source: &str) -> Result<Document> {
    if source.len() > MAX_JSON_BYTES {
        return Err(Error::Limit("JSON document larger than 32 MiB"));
    }
    let doc: Document = serde_json::from_str(source).map_err(|e| invalid(format!("invalid screenplay JSON: {e}")))?;
    doc.validate()?;
    Ok(doc)
}

pub fn to_string(doc: &Document) -> Result<String> {
    doc.validate()?;
    let out = serde_json::to_string_pretty(doc).map_err(|e| invalid(e.to_string()))?;
    if out.len() > MAX_JSON_BYTES {
        return Err(Error::Limit("JSON document larger than 32 MiB"));
    }
    Ok(out)
}
