//! 적산 기록의 계산·검증 계약. 기록은 삽입 순서를 보존하는 JSON 객체다.
pub mod change;
mod cost_common;
pub mod cost_compare;
pub mod cost_fill;
pub mod cost_pair;
pub mod cost_statement;
mod formula;
pub mod ledger;
pub mod money;
pub mod quote_compare;
pub mod rule_pack;
pub mod takeoff;

use serde_json::Value as V;
use sha2::{Digest, Sha256};
use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    pub code: &'static str,
    pub message: &'static str,
}
impl Error {
    pub(crate) fn new(code: &'static str, message: &'static str) -> Self {
        Self { code, message }
    }
    pub(crate) fn invalid(message: &'static str) -> Self {
        Self::new("INVALID", message)
    }
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}
impl std::error::Error for Error {}
pub type Result<T> = std::result::Result<T, Error>;
fn require(ok: bool, msg: &'static str) -> Result<()> {
    ensure(ok, "INVALID", msg)
}
fn ensure(ok: bool, code: &'static str, msg: &'static str) -> Result<()> {
    if ok {
        Ok(())
    } else {
        Err(Error::new(code, msg))
    }
}
fn keys(v: &V, fields: &[&str]) -> Result<()> {
    require(
        v.as_object()
            .is_some_and(|o| o.len() == fields.len() && fields.iter().all(|k| o.contains_key(*k))),
        "invalid record keys",
    )
}
fn string(v: &V) -> Result<&str> {
    v.as_str().ok_or(Error::invalid("text required"))
}
fn array(v: &V) -> Result<&[V]> {
    v.as_array()
        .map(Vec::as_slice)
        .ok_or(Error::invalid("invalid list"))
}
fn choice<'a>(v: &'a V, choices: &[&str]) -> Result<&'a str> {
    let s = string(v)?;
    require(choices.contains(&s), "invalid enumeration")?;
    Ok(s)
}
fn identifier(v: &V, max: usize) -> Result<&str> {
    let s = string(v)?;
    require(
        !s.is_empty()
            && s.len() <= max
            && s.as_bytes()[0].is_ascii_alphanumeric()
            && s.bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"._:-".contains(&c)),
        "invalid identifier",
    )?;
    Ok(s)
}
fn digest_id(v: &V) -> Result<&str> {
    let s = string(v)?;
    require(
        s.len() == 64
            && s.bytes()
                .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c)),
        "invalid identifier",
    )?;
    Ok(s)
}
fn label(v: &V, min: usize, max: usize, strict: bool, newline: bool) -> Result<String> {
    let s = string(v)?;
    let normalized = pytext::nfc(s);
    require(!strict || s == normalized, "text must already be NFC")?;
    require(
        (min..=max).contains(&normalized.chars().count()),
        "text length outside bounds",
    )?;
    require(
        !normalized
            .chars()
            .any(|c| c.is_ascii_control() && !(newline && c == '\n')),
        "forbidden text character",
    )?;
    Ok(normalized)
}
fn canonical_json(mut v: V) -> Result<String> {
    v.sort_all_objects();
    serde_json::to_string(&v).map_err(|_| Error::invalid("invalid JSON"))
}
fn hash(s: &str) -> String {
    Sha256::digest(s.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
fn defaults(v: &V, fields: &[(&str, V)]) -> Result<V> {
    let mut o = v
        .as_object()
        .ok_or(Error::invalid("invalid record keys"))?
        .clone();
    for (key, value) in fields {
        o.entry(*key).or_insert_with(|| value.clone());
    }
    Ok(V::Object(o))
}
