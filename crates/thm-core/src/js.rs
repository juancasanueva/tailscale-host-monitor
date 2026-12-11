//! Small JavaScript-semantics helpers so the parsers coerce loosely typed
//! JSON and text exactly like the reference TypeScript (`String(x)`,
//! `Number(x)`, `Boolean(x)`, `Math.round`, `localeCompare`).

use serde_json::Value;
use std::cmp::Ordering;

/// `value.key` when `value` is an object; `undefined` (None) otherwise.
pub(crate) fn get<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    value.as_object().and_then(|map| map.get(key))
}

/// JavaScript truthiness; `None` is `undefined`.
pub(crate) fn truthy(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|f| f != 0.0 && !f.is_nan()),
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(_)) | Some(Value::Object(_)) => true,
    }
}

/// `String(value)` for a defined JSON value.
pub(crate) fn string(value: &Value) -> String {
    match value {
        Value::Null => "null".to_owned(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                i.to_string()
            } else if let Some(u) = n.as_u64() {
                u.to_string()
            } else {
                n.as_f64().map(|f| f.to_string()).unwrap_or_default()
            }
        }
        Value::String(s) => s.clone(),
        Value::Array(items) => items
            .iter()
            .map(|item| match item {
                Value::Null => String::new(),
                other => string(other),
            })
            .collect::<Vec<_>>()
            .join(","),
        Value::Object(_) => "[object Object]".to_owned(),
    }
}

/// `String(value || fallback)`.
pub(crate) fn string_or(value: Option<&Value>, fallback: &str) -> String {
    match value {
        Some(v) if truthy(Some(v)) => string(v),
        _ => fallback.to_owned(),
    }
}

/// `String(a || b || ... || fallback)`.
pub(crate) fn first_truthy(values: &[Option<&Value>], fallback: &str) -> String {
    values
        .iter()
        .find(|v| truthy(**v))
        .and_then(|v| v.map(string))
        .unwrap_or_else(|| fallback.to_owned())
}

/// `value != null && value !== ""`.
pub(crate) fn present(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => false,
        Some(Value::String(s)) => !s.is_empty(),
        Some(_) => true,
    }
}

/// `Number(text)` for a string.
pub(crate) fn number_str(text: &str) -> f64 {
    let t = text.trim();
    if t.is_empty() {
        return 0.0;
    }
    match t {
        "Infinity" | "+Infinity" => return f64::INFINITY,
        "-Infinity" => return f64::NEG_INFINITY,
        _ => {}
    }
    let lower = t.to_ascii_lowercase();
    for (prefix, radix) in [("0x", 16), ("0o", 8), ("0b", 2)] {
        if let Some(digits) = lower.strip_prefix(prefix) {
            return u64::from_str_radix(digits, radix)
                .map(|v| v as f64)
                .unwrap_or(f64::NAN);
        }
    }
    if lower.contains("inf") || lower.contains("nan") {
        return f64::NAN;
    }
    t.parse::<f64>().unwrap_or(f64::NAN)
}

/// `Number(value)`; `None` is `undefined` (NaN).
pub(crate) fn number(value: Option<&Value>) -> f64 {
    match value {
        None => f64::NAN,
        Some(Value::Null) => 0.0,
        Some(Value::Bool(b)) => f64::from(u8::from(*b)),
        Some(Value::Number(n)) => n.as_f64().unwrap_or(f64::NAN),
        Some(Value::String(s)) => number_str(s),
        Some(Value::Array(items)) => match items.as_slice() {
            [] => 0.0,
            [only] => number_str(&string(only)),
            _ => f64::NAN,
        },
        Some(Value::Object(_)) => f64::NAN,
    }
}

/// `Number(x) || 0`.
pub(crate) fn or_zero(n: f64) -> f64 {
    if n.is_nan() { 0.0 } else { n }
}

/// `Math.round` (halves round toward +Infinity).
pub(crate) fn round(x: f64) -> f64 {
    let r = x.round();
    if x - r == 0.5 { r + 1.0 } else { r }
}

/// `Math.round(x * 10) / 10`.
pub(crate) fn round1(x: f64) -> f64 {
    round(x * 10.0) / 10.0
}

/// `text.trim().split(/\s+/)` — an empty string yields `[""]`.
pub(crate) fn split_ws(text: &str) -> Vec<&str> {
    let parts: Vec<&str> = text.split_whitespace().collect();
    if parts.is_empty() { vec![""] } else { parts }
}

/// `text.trim().replace(/\s+/g, " ").slice(0, max)`.
pub(crate) fn squash(text: &str, max_chars: usize) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(max_chars)
        .collect()
}

/// Length in UTF-16 code units, like JavaScript `string.length`.
pub(crate) fn js_len(text: &str) -> usize {
    text.encode_utf16().count()
}

const ICU_PUNCTUATION: &str = "_-,;:!?.'\"()[]{}@*/\\&#%`^+<=>|~$";

/// Primary collation weight approximating ICU root: whitespace, punctuation
/// and symbols, digits, then letters with case folded away.
fn primary_weight(c: char) -> (u8, u32) {
    if c.is_whitespace() {
        (0, c as u32)
    } else if let Some(index) = ICU_PUNCTUATION.find(c) {
        (1, index as u32)
    } else if c.is_ascii_digit() {
        (2, c as u32)
    } else if c.is_ascii_alphabetic() {
        (3, c.to_ascii_lowercase() as u32)
    } else if c.is_ascii() {
        (1, 100 + c as u32)
    } else {
        let folded = c.to_lowercase().next().unwrap_or(c);
        (4, folded as u32)
    }
}

/// `a.localeCompare(b, undefined, { sensitivity: "base" })` approximation:
/// case-insensitive primary comparison only.
pub(crate) fn locale_compare_base(a: &str, b: &str) -> Ordering {
    a.chars().map(primary_weight).cmp(b.chars().map(primary_weight))
}

/// `a.localeCompare(b)` approximation: primary order, then lowercase before
/// uppercase, then code point order.
pub(crate) fn locale_compare(a: &str, b: &str) -> Ordering {
    locale_compare_base(a, b)
        .then_with(|| {
            let tertiary = |s: &str| s.chars().map(|c| c.is_uppercase()).collect::<Vec<_>>();
            tertiary(a).cmp(&tertiary(b))
        })
        .then_with(|| a.cmp(b))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn coerces_like_javascript() {
        assert_eq!(number_str(" 42 "), 42.0);
        assert_eq!(number_str(""), 0.0);
        assert!(number_str("abc").is_nan());
        assert!(number_str("inf").is_nan());
        assert_eq!(number_str("0x10"), 16.0);
        assert_eq!(number(Some(&json!(null))), 0.0);
        assert!(number(None).is_nan());
        assert_eq!(string(&json!(12)), "12");
        assert_eq!(string(&json!(1.5)), "1.5");
        assert!(!truthy(Some(&json!(0))));
        assert!(truthy(Some(&json!("x"))));
        assert_eq!(first_truthy(&[Some(&json!("")), Some(&json!("b"))], "z"), "b");
    }

    #[test]
    fn rounds_halves_up_like_math_round() {
        assert_eq!(round(2.5), 3.0);
        assert_eq!(round(-2.5), -2.0);
        assert_eq!(round1(13.97), 14.0);
        assert_eq!(round1(1.95), 2.0);
    }

    #[test]
    fn locale_compare_is_case_insensitive_at_base() {
        assert_eq!(locale_compare_base("Alpha", "alpha"), Ordering::Equal);
        assert_eq!(locale_compare_base("beta", "Alpha"), Ordering::Greater);
        assert_eq!(locale_compare("/", "/boot"), Ordering::Less);
        assert_eq!(locale_compare("/vault", "/boot"), Ordering::Greater);
        assert_eq!(locale_compare("a", "A"), Ordering::Less);
    }

    #[test]
    fn squashes_whitespace_and_truncates() {
        assert_eq!(squash("  a \n\t b  ", 240), "a b");
        assert_eq!(squash("abcdef", 3), "abc");
    }
}
