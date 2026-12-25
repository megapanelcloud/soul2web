//! Lenient reading of fields: a missing or unknown field has a default, so both sides of the
//! protocol can be newer than the other.

use soulshale_plugin::calls::{Data, FromData};

pub(crate) fn field<T: FromData + Default>(data: &Data, name: &str) -> T {
    data.get::<Option<T>>(name)
        .ok()
        .flatten()
        .unwrap_or_default()
}

pub(crate) fn optional<T: FromData>(data: &Data, name: &str) -> Option<T> {
    data.get::<Option<T>>(name).ok().flatten()
}

pub(crate) fn bytes(data: &Data, name: &str) -> Vec<u8> {
    data.field(name)
        .and_then(Data::as_bytes)
        .map(<[u8]>::to_vec)
        .unwrap_or_default()
}

pub(crate) fn list<'a>(data: &'a Data, name: &str) -> &'a [Data] {
    match data.field(name) {
        Some(Data::List(items)) => items,
        _ => &[],
    }
}

/// A `[name, value]` pair list, such as headers.
pub(crate) fn pairs(data: &Data, name: &str) -> Vec<(String, String)> {
    list(data, name)
        .iter()
        .filter_map(|pair| match pair {
            Data::List(pair) => match pair.as_slice() {
                [Data::Text(name), Data::Text(value)] => Some((name.clone(), value.clone())),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

pub(crate) fn from_pairs(pairs: &[(String, String)]) -> Data {
    Data::List(
        pairs
            .iter()
            .map(|(name, value)| Data::List(vec![Data::from(name), Data::from(value)]))
            .collect(),
    )
}

/// Builds fields from name and value.
pub(crate) fn fields<const N: usize>(fields: [(&str, Data); N]) -> Data {
    Data::Fields(
        fields
            .into_iter()
            .filter(|(_, value)| *value != Data::Null)
            .map(|(name, value)| (name.to_owned(), value))
            .collect(),
    )
}
