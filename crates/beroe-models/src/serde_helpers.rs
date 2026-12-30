// Jellyfin 10.8+ emits explicit null on non-nullable fields and -1 sentinels on unset indices/metadata.

use std::collections::BTreeMap;
use std::fmt;

use serde::de::{self, Deserializer, MapAccess, SeqAccess, Visitor};
use serde::Deserialize;

pub fn null_to_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Default + Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer).map(Option::unwrap_or_default)
}

macro_rules! impl_non_neg_opt_uint {
    ($fn_name:ident, $ty:ty, $max_f64:expr) => {
        pub fn $fn_name<'de, D>(deserializer: D) -> Result<Option<$ty>, D::Error>
        where
            D: Deserializer<'de>,
        {
            struct Vis;

            impl<'de> Visitor<'de> for Vis {
                type Value = Option<$ty>;

                fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                    f.write_str(concat!("non-negative ", stringify!($ty), ", -1, or null"))
                }

                fn visit_none<E: de::Error>(self) -> Result<Self::Value, E> {
                    Ok(None)
                }

                fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
                    Ok(None)
                }

                fn visit_some<D2: Deserializer<'de>>(
                    self,
                    d: D2,
                ) -> Result<Self::Value, D2::Error> {
                    $fn_name(d)
                }

                fn visit_i64<E: de::Error>(self, v: i64) -> Result<Self::Value, E> {
                    if v < 0 {
                        Ok(None)
                    } else {
                        <$ty>::try_from(v).map(Some).map_err(E::custom)
                    }
                }

                fn visit_u64<E: de::Error>(self, v: u64) -> Result<Self::Value, E> {
                    <$ty>::try_from(v).map(Some).map_err(E::custom)
                }

                fn visit_f64<E: de::Error>(self, v: f64) -> Result<Self::Value, E> {
                    if !v.is_finite() || v < 0.0 {
                        return Ok(None);
                    }
                    let rounded = v.round();
                    if rounded > $max_f64 {
                        Err(E::custom(concat!(stringify!($ty), " out of range")))
                    } else {
                        Ok(Some(rounded as $ty))
                    }
                }

                fn visit_str<E: de::Error>(self, v: &str) -> Result<Self::Value, E> {
                    let trimmed = v.trim();
                    if trimmed.is_empty() {
                        return Ok(None);
                    }
                    if let Ok(parsed) = trimmed.parse::<u64>() {
                        return self.visit_u64(parsed);
                    }
                    if let Ok(parsed) = trimmed.parse::<i64>() {
                        return self.visit_i64(parsed);
                    }
                    Err(E::custom(concat!("invalid ", stringify!($ty))))
                }
            }

            deserializer.deserialize_any(Vis)
        }
    };
}

impl_non_neg_opt_uint!(deserialize_non_negative_opt_u8, u8, f64::from(u8::MAX));
impl_non_neg_opt_uint!(deserialize_non_negative_opt_u16, u16, f64::from(u16::MAX));
impl_non_neg_opt_uint!(deserialize_non_negative_opt_u32, u32, f64::from(u32::MAX));
impl_non_neg_opt_uint!(
    deserialize_non_negative_opt_u64,
    u64,
    18_446_744_073_709_551_615.0
);

pub fn deserialize_non_negative_u32<'de, D>(deserializer: D) -> Result<u32, D::Error>
where
    D: Deserializer<'de>,
{
    deserialize_non_negative_opt_u32(deserializer).map(Option::unwrap_or_default)
}

pub fn deserialize_non_negative_u64<'de, D>(deserializer: D) -> Result<u64, D::Error>
where
    D: Deserializer<'de>,
{
    deserialize_non_negative_opt_u64(deserializer).map(Option::unwrap_or_default)
}

pub fn deserialize_string_map<'de, D>(deserializer: D) -> Result<BTreeMap<String, String>, D::Error>
where
    D: Deserializer<'de>,
{
    let raw = Option::<BTreeMap<String, Option<String>>>::deserialize(deserializer)?;
    let Some(map) = raw else {
        return Ok(BTreeMap::new());
    };
    Ok(map
        .into_iter()
        .filter_map(|(k, v)| v.map(|val| (k, val)))
        .collect())
}

pub(crate) fn deserialize_critic_rating<'de, D>(deserializer: D) -> Result<Option<u8>, D::Error>
where
    D: Deserializer<'de>,
{
    struct CriticVisitor;

    impl<'de> Visitor<'de> for CriticVisitor {
        type Value = Option<u8>;

        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("critic rating")
        }

        fn visit_none<E: de::Error>(self) -> Result<Self::Value, E> {
            Ok(None)
        }

        fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
            Ok(None)
        }

        fn visit_some<D2: Deserializer<'de>>(self, d: D2) -> Result<Self::Value, D2::Error> {
            deserialize_critic_rating(d)
        }

        fn visit_i64<E: de::Error>(self, v: i64) -> Result<Self::Value, E> {
            if v < 0 {
                Ok(None)
            } else {
                Ok(Some(v.min(100) as u8))
            }
        }

        fn visit_u64<E: de::Error>(self, v: u64) -> Result<Self::Value, E> {
            Ok(Some(v.min(100) as u8))
        }

        fn visit_f64<E: de::Error>(self, v: f64) -> Result<Self::Value, E> {
            if !v.is_finite() || v < 0.0 {
                Ok(None)
            } else {
                Ok(Some(v.round().clamp(0.0, 100.0) as u8))
            }
        }
    }

    deserializer.deserialize_any(CriticVisitor)
}

// Jellyfin Studios may serialize as `["Studio"]` or `[{"Name": "Studio", "Id": "..."}]`.
pub(crate) fn deserialize_studios<'de, D>(deserializer: D) -> Result<Vec<String>, D::Error>
where
    D: Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum StudioEntry {
        Name(String),
        Pair {
            #[serde(default, alias = "Name")]
            name: Option<String>,
        },
        Null,
    }

    struct StudiosVisitor;

    impl<'de> Visitor<'de> for StudiosVisitor {
        type Value = Vec<String>;

        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("studio sequence or null")
        }

        fn visit_none<E: de::Error>(self) -> Result<Self::Value, E> {
            Ok(Vec::new())
        }

        fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
            Ok(Vec::new())
        }

        fn visit_some<D2: Deserializer<'de>>(self, d: D2) -> Result<Self::Value, D2::Error> {
            deserialize_studios(d)
        }

        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
            let mut out = Vec::with_capacity(seq.size_hint().unwrap_or(0));
            while let Some(entry) = seq.next_element::<Option<StudioEntry>>()? {
                let candidate = match entry {
                    Some(StudioEntry::Name(s)) => Some(s),
                    Some(StudioEntry::Pair { name }) => name,
                    Some(StudioEntry::Null) | None => None,
                };
                if let Some(s) = candidate {
                    if !s.trim().is_empty() {
                        out.push(s);
                    }
                }
            }
            Ok(out)
        }

        fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Self::Value, M::Error> {
            while map
                .next_entry::<de::IgnoredAny, de::IgnoredAny>()?
                .is_some()
            {}
            Ok(Vec::new())
        }
    }

    deserializer.deserialize_any(StudiosVisitor)
}

pub(crate) fn deserialize_string_vec<'de, D>(deserializer: D) -> Result<Vec<String>, D::Error>
where
    D: Deserializer<'de>,
{
    let raw = Option::<Vec<Option<String>>>::deserialize(deserializer)?;
    Ok(raw.unwrap_or_default().into_iter().flatten().collect())
}

pub(crate) fn deserialize_u16_vec<'de, D>(deserializer: D) -> Result<Vec<u16>, D::Error>
where
    D: Deserializer<'de>,
{
    let raw = Option::<Vec<i64>>::deserialize(deserializer)?;
    Ok(raw
        .unwrap_or_default()
        .into_iter()
        .filter_map(|v| u16::try_from(v).ok())
        .collect())
}
