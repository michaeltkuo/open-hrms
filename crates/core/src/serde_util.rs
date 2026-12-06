//! Serde helpers shared by input structs.
use serde::{Deserialize, Deserializer};

/// For `Option<Option<T>>` PATCH fields: absent → `None` (leave unchanged),
/// `null` → `Some(None)` (clear), value → `Some(Some(v))`.
/// Use with `#[serde(default, deserialize_with = "double_option")]`, and add
/// `skip_serializing_if = "Option::is_none"` when the struct is also serialized.
pub fn double_option<'de, D, T>(d: D) -> Result<Option<Option<T>>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(d).map(Some)
}

/// Trims the text; a value that is empty after trimming becomes `None`.
fn normalize(s: Option<String>) -> Option<String> {
    s.map(|t| t.trim().to_owned()).filter(|t| !t.is_empty())
}

/// Option<String>: trims; "" (after trim) becomes None.
/// Use with `#[serde(default, deserialize_with = "trimmed_opt")]`.
pub fn trimmed_opt<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    Option::<String>::deserialize(d).map(normalize)
}

/// Option<Option<String>> for PATCH: absent = None, null or "" = Some(None), text = Some(Some(trimmed)).
/// Use with `#[serde(default, deserialize_with = "trimmed_double_opt")]`.
pub fn trimmed_double_opt<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<Option<String>>, D::Error> {
    Option::<String>::deserialize(d).map(|s| Some(normalize(s)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::Deserialize;
    use serde_json::json;

    #[derive(Debug, Deserialize)]
    struct Opt {
        #[serde(default, deserialize_with = "trimmed_opt")]
        v: Option<String>,
    }

    #[derive(Debug, Deserialize)]
    struct Patch {
        #[serde(default, deserialize_with = "trimmed_double_opt")]
        v: Option<Option<String>>,
    }

    #[test]
    fn trimmed_opt_table() {
        let cases = [
            (json!({"v": "  hi  "}), Some("hi")),
            (json!({"v": "   "}), None),
            (json!({"v": ""}), None),
            (json!({"v": null}), None),
            (json!({}), None),
        ];
        for (input, expected) in cases {
            let got: Opt = serde_json::from_value(input.clone()).unwrap();
            assert_eq!(got.v.as_deref(), expected, "{input}");
        }
    }

    #[test]
    fn trimmed_double_opt_table() {
        let cases = [
            (json!({}), None),
            (json!({"v": null}), Some(None)),
            (json!({"v": ""}), Some(None)),
            (json!({"v": "  "}), Some(None)),
            (json!({"v": " x "}), Some(Some("x".to_owned()))),
        ];
        for (input, expected) in cases {
            let got: Patch = serde_json::from_value(input.clone()).unwrap();
            assert_eq!(got.v, expected, "{input}");
        }
    }
}
