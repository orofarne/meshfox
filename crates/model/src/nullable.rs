//! The textual encoding of a `nullable` variable's value (SPEC.md, "Nullable
//! variables").
//!
//! Every channel a value can arrive through is text (`--set`, the process
//! environment, the cache file, `from=` output, shared config, ...), so "no
//! value" has one spelling everywhere: the token [`NULL`]. The literal string
//! `@null` is written `@@null` (and `@@null` as `@@@null`, and so on).
//!
//! Resolved values keep this encoding while meshfox passes them around;
//! [`decode`] is applied only where a value is consumed (a block's process
//! environment, a path, a condition, a template).

use std::borrow::Cow;

/// The spelling of "no value".
pub const NULL: &str = "@null";

pub fn is_null(text: &str) -> bool {
    text == NULL
}

/// `true` for `@null`, `@@null`, `@@@null`, ... — the spellings the encoding
/// gives a meaning to.
fn is_token(text: &str) -> bool {
    text.strip_suffix("null")
        .is_some_and(|at| !at.is_empty() && at.bytes().all(|b| b == b'@'))
}

/// The value `text` stands for: `None` for [`NULL`].
pub fn decode(text: &str) -> Option<&str> {
    if is_null(text) {
        None
    } else if is_token(text) {
        Some(&text[1..])
    } else {
        Some(text)
    }
}

/// The encoding of the literal string `value`.
pub fn escape(value: &str) -> Cow<'_, str> {
    if is_token(value) {
        Cow::Owned(format!("@{value}"))
    } else {
        Cow::Borrowed(value)
    }
}

/// `#[serde(deserialize_with)]` for a map of values from a structured channel
/// (JSON, YAML): a native `null` means [`NULL`].
pub fn deserialize_map<'de, D, M>(deserializer: D) -> Result<M, D::Error>
where
    D: serde::Deserializer<'de>,
    M: FromIterator<(String, String)>,
{
    let map: std::collections::BTreeMap<String, Option<String>> =
        serde::Deserialize::deserialize(deserializer)?;
    Ok(map
        .into_iter()
        .map(|(k, v)| (k, v.unwrap_or_else(|| NULL.to_string())))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn null_and_literal_tokens_round_trip() {
        assert_eq!(decode("@null"), None);
        assert_eq!(decode("@@null"), Some("@null"));
        assert_eq!(decode("@@@null"), Some("@@null"));
        for plain in ["", "null", "@nullx", "a@null", "@"] {
            assert_eq!(decode(plain), Some(plain));
            assert_eq!(escape(plain), plain);
        }
        for literal in ["@null", "@@null"] {
            assert_eq!(decode(&escape(literal)), Some(literal));
        }
    }
}
