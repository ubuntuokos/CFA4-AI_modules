//! Small checks shared by the types. Each returns the reason; the caller adds the position.

use crate::{MAX_COORDINATE, MAX_ITEMS, MAX_TEXT, SpatialError};
use cfa4_time::{Tick, TimeRange};

pub(crate) type Check = Result<(), &'static str>;

/// Adds the position of the value to a refused check.
pub(crate) fn at(check: Check, place: impl FnOnce() -> String) -> Result<(), SpatialError> {
    check.map_err(|why| SpatialError::Invalid { at: place(), why })
}

/// Checks every entry of a list and its length.
pub(crate) fn each<T>(name: &str, items: &[T], check: impl Fn(&T) -> Check) -> Result<(), SpatialError> {
    at(count(items.len(), MAX_ITEMS), || name.into())?;
    for (i, item) in items.iter().enumerate() {
        at(check(item), || format!("{name}[{i}]"))?;
    }
    Ok(())
}

pub(crate) fn count(len: usize, max: usize) -> Check {
    if len <= max { Ok(()) } else { Err("too many entries") }
}

pub(crate) fn text(s: &str) -> Check {
    if s.is_empty() || s.len() > MAX_TEXT || s.chars().any(char::is_control) { Err("text is empty, too long or has control characters") } else { Ok(()) }
}

pub(crate) fn opt_text(s: Option<&str>) -> Check {
    s.map_or(Ok(()), text)
}

pub(crate) fn sha256(s: &str) -> Check {
    if s.len() == 64 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) { Ok(()) } else { Err("not a lowercase hex SHA-256") }
}

/// A hyphenated lowercase UUID that is not nil.
pub(crate) fn uuid(s: &str) -> Check {
    let shape = s.len() == 36
        && s.bytes().enumerate().all(|(i, b)| if matches!(i, 8 | 13 | 18 | 23) { b == b'-' } else { b.is_ascii_digit() || (b'a'..=b'f').contains(&b) });
    if shape && s.bytes().any(|b| b != b'0' && b != b'-') { Ok(()) } else { Err("not a lowercase hyphenated UUID") }
}

pub(crate) fn score(v: f32) -> Check {
    if (0.0..=1.0).contains(&v) { Ok(()) } else { Err("score is not between 0 and 1") }
}

pub(crate) fn coordinate(v: f64) -> Check {
    if v.is_finite() && v.abs() <= MAX_COORDINATE { Ok(()) } else { Err("coordinate is not finite or is out of range") }
}

pub(crate) fn time(t: Tick) -> Check {
    if t >= Tick::ZERO && t <= Tick::MAX { Ok(()) } else { Err("time is negative or out of range") }
}

pub(crate) fn range(r: &TimeRange) -> Check {
    time(r.start)?;
    if r.is_empty() {
        return Err("time range is empty");
    }
    time(r.end())
}

/// Strictly increasing times, so a sample can never be read twice or out of order.
pub(crate) fn increasing(mut times: impl Iterator<Item = Tick>) -> Check {
    let Some(mut last) = times.next() else { return Err("has no samples") };
    for t in times {
        if t <= last {
            return Err("samples are not in strictly increasing time order");
        }
        last = t;
    }
    Ok(())
}
