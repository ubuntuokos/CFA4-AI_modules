//! Text front end for CFA4's Text to Speech (phase P2a).
//!
//! [`normalize`] turns a narration script into plain spoken words, structured as
//! [`Token`]s: words, pauses ([`Token::Pause`], from `[pause 1s]`-style markers),
//! sentence ends ([`Token::SentenceEnd`]) and kept punctuation ([`Token::Punct`]).
//! It handles numbers (cardinals, ordinals, negatives, decimals), money (`$`, `€`,
//! `£`), percent, years, clock times, dates, phone-like digit groups, common
//! abbreviations, acronyms and the `&`/`+`/`@`/`#`/`/` symbols — English
//! ([`Lang::EnUs`] / [`Lang::EnGb`]); [`Lang::Hu`], [`Lang::De`], [`Lang::Nl`], [`Lang::Pl`], [`Lang::Ru`], [`Lang::Uk`], [`Lang::Tr`], [`Lang::Cs`], [`Lang::Sv`], [`Lang::Da`], [`Lang::Fi`], [`Lang::El`], [`Lang::Bg`], [`Lang::Sr`], [`Lang::Sl`], [`Lang::Et`], [`Lang::Lt`], [`Lang::Ka`], [`Lang::Kk`], [`Lang::Vi`], [`Lang::Id`], [`Lang::Te`] and [`Lang::Hr`] have their own passes (`hu.rs`, `de.rs`, `nl.rs`, `pl.rs`, `ru.rs`, `uk.rs`, `tr.rs`, `cs.rs`, `sv.rs`, `da.rs`, `fi.rs`, `el.rs`, `bg.rs`, `sr.rs`, `sl.rs`, `et.rs`, `lt.rs`, `ka.rs`, `kk.rs`, `vi.rs`, `id.rs`, `te.rs`, `hr.rs`; the
//! Hungarian G2P is still to come, NY-2).
//!
//! This crate is the first stage of the text pipeline; the grapheme-to-phoneme step
//! (P2b) consumes its words. It is pure Rust, depends only on `serde` and
//! `thiserror`, and never crashes on hostile input (see `docs/rules/never-crash.md` §0): input over
//! 1 MiB is a [`NormalizeError::TooLong`], oversized numbers are read digit by digit,
//! and malformed pause markers fall back to plain text rather than erroring.
//!
//! The rules were written from scratch (clean-room); see the crate README for the
//! judgement calls and limitations.

#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable))]

mod bg;
mod cs;
mod da;
mod de;
mod el;
mod espeak;
mod et;
mod fi;
mod hr;
mod hu;
mod id;
mod ka;
mod kk;
mod lt;
mod nl;
mod normalize;
pub mod phonemize;
mod pl;
mod ru;
mod sl;
mod sr;
mod sv;
mod te;
mod tr;
mod uk;
mod vi;
pub use espeak::{
    DEFAULT_TIMEOUT as ESPEAK_DEFAULT_TIMEOUT, EspeakError, MAX_SENTENCE_BYTES as ESPEAK_MAX_SENTENCE_BYTES, phonemize_sentence as espeak_phonemize_sentence,
    valid_voice as espeak_valid_voice,
};

pub use normalize::{Lang, NormalizeError, Token, normalize};
pub use phonemize::{Chunk, LexError, Lexicon, MAX_CHUNK_CHARS, Overrides, SYMBOLS, phonemize};
