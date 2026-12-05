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
