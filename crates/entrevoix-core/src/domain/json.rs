//! Serde helpers reproducing Foundation `JSONEncoder` output.

use serde::{Deserialize, Deserializer, Serializer};
use uuid::Uuid;

/// Foundation writes whole-number doubles without a fractional part (`60`, not `60.0`).
pub(crate) fn whole_f64<S: Serializer>(value: &f64, serializer: S) -> Result<S::Ok, S::Error> {
    if value.fract() == 0.0 && value.abs() < 9_007_199_254_740_992.0 {
        serializer.serialize_i64(*value as i64)
    } else {
        serializer.serialize_f64(*value)
    }
}

/// Foundation writes UUIDs uppercase.
pub(crate) fn upper_uuid<S: Serializer>(id: &Uuid, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(id.hyphenated().encode_upper(&mut Uuid::encode_buffer()))
}

pub(crate) fn upper_uuids<S: Serializer>(ids: &[Uuid], serializer: S) -> Result<S::Ok, S::Error> {
    serializer.collect_seq(
        ids.iter()
            .map(|id| id.hyphenated().to_string().to_uppercase()),
    )
}

/// Distinguishes an absent key (`None`) from an explicit `null` (`Some(None)`); use with `#[serde(default)]`.
pub(crate) fn present<'de, D, T>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer).map(Some)
}
