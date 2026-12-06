//! Data types shared by the server and the browser.

/// An enum whose variants each have a fixed key: the value stored in the database,
/// used in URLs and sent over the wire. Declare each variant as `Variant = "key"`; this
/// generates `ALL` (in declaration order), `as_str()` and `parse()`, and makes serde
/// use the same keys, so they can't drift apart. Labels stay hand-written.
macro_rules! keyed_enum {
    (
        $(#[$meta:meta])*
        $vis:vis enum $name:ident {
            $( $(#[$vmeta:meta])* $variant:ident = $key:literal, )+
        }
    ) => {
        $(#[$meta])*
        $vis enum $name {
            $( $(#[$vmeta])* #[serde(rename = $key)] $variant, )+
        }

        impl $name {
            /// Every variant, in declaration order.
            pub const ALL: [$name; [$($key),+].len()] = [$(Self::$variant),+];

            /// The key: the stored value, also used in URLs and over the wire.
            pub fn as_str(self) -> &'static str {
                match self {
                    $( Self::$variant => $key, )+
                }
            }

            /// The variant with this key, if any.
            pub fn parse(value: &str) -> Option<Self> {
                Self::ALL.into_iter().find(|v| v.as_str() == value)
            }
        }
    };
}

pub mod about;
pub mod artifact;
pub mod comment;
pub mod drawing;
pub mod error;
pub mod live;
pub mod markdown;
pub mod member;
pub mod paths;
pub mod task;
pub mod validation;

pub use artifact::{
    ArtifactContent, ArtifactDetail, ArtifactKind, ArtifactList, ArtifactSummary, SharedArtifact,
};
pub use comment::Comment;
pub use error::{AppError, Field};
pub use member::{AvatarChoice, AvatarColor, AvatarStyle, Member};
pub use task::{
    AssigneeFilter, Priority, SortBy, Status, TaskDetail, TaskInput, TaskQuery, TaskSummary,
};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shared::drawing::ShapeKind;

    /// Serde, `as_str` and `parse` agree for every keyed enum.
    fn keys_agree<T>(all: &[T], as_str: fn(&T) -> &'static str, parse: fn(&str) -> Option<T>)
    where
        T: serde::Serialize + serde::de::DeserializeOwned + PartialEq + std::fmt::Debug,
    {
        for v in all {
            let key = as_str(v);
            assert_eq!(serde_json::to_string(v).unwrap(), format!("\"{key}\""));
            assert_eq!(
                &serde_json::from_str::<T>(&format!("\"{key}\"")).unwrap(),
                v
            );
            assert_eq!(parse(key).as_ref(), Some(v));
        }
        assert_eq!(parse("nope"), None);
    }

    #[test]
    fn keyed_enums_serialize_as_they_are_stored() {
        keys_agree(&Priority::ALL, |v| v.as_str(), Priority::parse);
        keys_agree(&Status::ALL, |v| v.as_str(), Status::parse);
        keys_agree(&ArtifactKind::ALL, |v| v.as_str(), ArtifactKind::parse);
        keys_agree(&ShapeKind::ALL, |v| v.as_str(), ShapeKind::parse);
        keys_agree(&AvatarStyle::ALL, |v| v.as_str(), AvatarStyle::parse);
        keys_agree(&AvatarColor::ALL, |v| v.as_str(), AvatarColor::parse);
        // The stored keys themselves are unchanged.
        assert_eq!(Status::InProgress.as_str(), "in_progress");
        assert_eq!(
            AvatarChoice::parse("pattern:purple"),
            Some(AvatarChoice {
                style: AvatarStyle::Pattern,
                color: AvatarColor::Purple
            })
        );
        assert_eq!(
            serde_json::to_string(&AvatarChoice::parse("pattern:purple").unwrap()).unwrap(),
            r#"{"style":"pattern","color":"purple"}"#
        );
    }
}
