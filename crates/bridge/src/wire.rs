//! How the types of [`session`](crate::session) are read. They are tolerant, because the other
//! side may be newer:
//!
//! * a member of a tagged union that is not known is kept as raw JSON in `Unknown`,
//! * a string of an enumeration that is not known is kept in `Other`,
//! * an optional field with an unexpected value has its default, which is logged at WARN.

use serde::{Deserialize, Deserializer, de::DeserializeOwned};
use serde_json::Value;

/// Deserializes a field, falling back to `T::default()` when the value is
/// `null` or has an unexpected shape. The oddity is logged, never hidden.
pub(crate) fn lenient<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Default + DeserializeOwned,
{
    let value = Value::deserialize(deserializer)?;
    if value.is_null() {
        return Ok(T::default());
    }
    match T::deserialize(&value) {
        Ok(parsed) => Ok(parsed),
        Err(err) => {
            tracing::warn!(
                "bridge: ignoring malformed {} field: {err}",
                std::any::type_name::<T>()
            );
            Ok(T::default())
        }
    }
}

/// Defines a string newtype used as an identifier.
macro_rules! string_id {
    ($(#[$meta:meta])* $name:ident) => {
        $(#[$meta])*
        #[derive(
            Debug,
            Clone,
            Default,
            PartialEq,
            Eq,
            Hash,
            PartialOrd,
            Ord,
            Serialize,
            Deserialize,
        )]
        #[serde(transparent)]
        pub struct $name(pub String);

        impl $name {
            /// Creates the identifier from anything string-like.
            pub fn new(id: impl Into<String>) -> Self {
                Self(id.into())
            }

            /// Returns the identifier as a string slice.
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }

        impl From<String> for $name {
            fn from(id: String) -> Self {
                Self(id)
            }
        }

        impl From<&str> for $name {
            fn from(id: &str) -> Self {
                Self(id.to_string())
            }
        }
    };
}

/// Defines a string enumeration whose unknown values are kept in `Other`.
macro_rules! string_enum {
    (
        $(#[$meta:meta])*
        $name:ident { $($(#[$vmeta:meta])* $variant:ident = $text:literal,)+ }
    ) => {
        $(#[$meta])*
        #[derive(Debug, Clone, PartialEq, Eq, Hash)]
        pub enum $name {
            $($(#[$vmeta])* $variant,)+
            /// A value that is not known, kept as sent.
            Other(String),
        }

        impl $name {
            /// Returns the wire representation.
            pub fn as_str(&self) -> &str {
                match self {
                    $(Self::$variant => $text,)+
                    Self::Other(other) => other,
                }
            }
        }

        impl From<&str> for $name {
            fn from(text: &str) -> Self {
                match text {
                    $($text => Self::$variant,)+
                    other => Self::Other(other.to_string()),
                }
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(self.as_str())
            }
        }

        impl Serialize for $name {
            fn serialize<S: serde::Serializer>(
                &self,
                serializer: S,
            ) -> Result<S::Ok, S::Error> {
                serializer.serialize_str(self.as_str())
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(
                deserializer: D,
            ) -> Result<Self, D::Error> {
                let text = String::deserialize(deserializer)?;
                Ok(Self::from(text.as_str()))
            }
        }
    };
}

/// Defines an internally tagged union whose unknown or malformed members are
/// kept as raw JSON in an `Unknown` variant instead of failing to parse.
macro_rules! tagged_enum {
    (
        $(#[$meta:meta])*
        $name:ident [tag = $tag:literal] {
            $($(#[$vmeta:meta])* $variant:ident($ty:ty) = $kind:literal,)+
        }
    ) => {
        $(#[$meta])*
        #[derive(Debug, Clone, PartialEq)]
        pub enum $name {
            $($(#[$vmeta])* $variant($ty),)+
            /// A member that is not known or could not be read, kept
            /// as the raw JSON object that was received.
            Unknown(Value),
        }

        impl $name {
            /// Name of the JSON field that selects the variant.
            pub const TAG: &'static str = $tag;

            /// Converts raw JSON into the typed form. Never fails: anything
            /// unrecognised becomes [`Self::Unknown`].
            pub fn from_value(value: Value) -> Self {
                let kind = value.get($tag).and_then(Value::as_str);
                match kind {
                    $(Some($kind) => match <$ty>::deserialize(&value) {
                        Ok(inner) => Self::$variant(inner),
                        Err(err) => {
                            tracing::warn!(
                                "bridge: malformed `{}` ({} = {:?}): {err}",
                                stringify!($name),
                                $tag,
                                $kind,
                            );
                            Self::Unknown(value)
                        }
                    },)+
                    Some(other) => {
                        tracing::debug!(
                            "bridge: unknown `{}` ({} = {other:?})",
                            stringify!($name),
                            $tag,
                        );
                        Self::Unknown(value)
                    }
                    None => {
                        tracing::warn!(
                            "bridge: `{}` without a `{}` field",
                            stringify!($name),
                            $tag,
                        );
                        Self::Unknown(value)
                    }
                }
            }

            /// The value of the tag field, if there is one.
            pub fn kind(&self) -> Option<&str> {
                match self {
                    $(Self::$variant(_) => Some($kind),)+
                    Self::Unknown(value) => value.get($tag).and_then(Value::as_str),
                }
            }
        }

        impl Serialize for $name {
            fn serialize<S: serde::Serializer>(
                &self,
                serializer: S,
            ) -> Result<S::Ok, S::Error> {
                match self {
                    $(Self::$variant(inner) => {
                        let mut value = serde_json::to_value(inner)
                            .map_err(serde::ser::Error::custom)?;
                        if let Value::Object(map) = &mut value {
                            map.insert($tag.to_string(), Value::from($kind));
                        }
                        value.serialize(serializer)
                    })+
                    Self::Unknown(value) => value.serialize(serializer),
                }
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(
                deserializer: D,
            ) -> Result<Self, D::Error> {
                Ok(Self::from_value(Value::deserialize(deserializer)?))
            }
        }
    };
}

pub(crate) use {string_enum, string_id, tagged_enum};
