// SPDX-License-Identifier: GPL-3.0-or-later
//! The model's character vocabulary (`vocab.json` of a wav2vec2 CTC model).

use std::collections::HashMap;

use crate::{AlignError, Result};

/// Character to token id, plus the CTC blank and the word delimiter.
#[derive(Debug, Clone, PartialEq)]
pub struct Vocab {
    chars: HashMap<char, u32>,
    pub size: usize,
    pub blank: u32,
    pub delimiter: u32,
}

impl Vocab {
    /// Parse a `vocab.json` (`{"<pad>": 0, "|": 4, "E": 5, ...}`). `<pad>` is the CTC blank, `|`
    /// the word delimiter; single-character keys become characters, other special tokens are ignored.
    pub fn from_json(json: &str) -> Result<Vocab> {
        let value: serde_json::Value = serde_json::from_str(json).map_err(|e| AlignError::BadVocab(e.to_string()))?;
        let obj = value.as_object().ok_or_else(|| AlignError::BadVocab("not an object".into()))?;
        let mut chars = HashMap::new();
        let (mut blank, mut delimiter, mut max) = (None, None, 0u32);
        for (k, v) in obj {
            let id =
                v.as_u64().and_then(|n| u32::try_from(n).ok()).filter(|n| *n < 1_000_000).ok_or_else(|| AlignError::BadVocab(format!("bad id for {k:?}")))?;
            max = max.max(id);
            match k.as_str() {
                "<pad>" => blank = Some(id),
                "|" => delimiter = Some(id),
                _ => {
                    let mut it = k.chars();
                    if let (Some(c), None) = (it.next(), it.next()) {
                        chars.insert(c, id);
                    }
                }
            }
        }
        let blank = blank.ok_or_else(|| AlignError::BadVocab("no <pad> (CTC blank)".into()))?;
        let delimiter = delimiter.ok_or_else(|| AlignError::BadVocab("no | (word delimiter)".into()))?;
        Ok(Vocab { chars, size: max as usize + 1, blank, delimiter })
    }

    /// `facebook/wav2vec2-base-960h`: 32 symbols, capital letters and apostrophe.
    pub fn wav2vec2_960h() -> Vocab {
        const LETTERS: &str = "ETAONIHSRDLUMWCFGYPBVK'XJQZ";
        let mut chars = HashMap::new();
        for (i, c) in LETTERS.chars().enumerate() {
            chars.insert(c, 5 + i as u32);
        }
        Vocab { chars, size: 32, blank: 0, delimiter: 4 }
    }

    pub fn token(&self, c: char) -> Option<u32> {
        self.chars.get(&c).copied()
    }
}
