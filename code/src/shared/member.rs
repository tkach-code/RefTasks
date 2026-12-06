use serde::{Deserialize, Serialize};

/// A person registered with the app.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Member {
    pub id: i64,
    pub username: String,
    pub email: String,
    #[serde(default)]
    pub avatar: AvatarChoice,
}

/// One of a member's passkeys, as the profile lists it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PasskeyInfo {
    pub id: i64,
    /// When it was added, as stored (UTC).
    pub created_at: String,
}

keyed_enum! {
    /// How a member's avatar is drawn from their username.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
    pub enum AvatarStyle {
        /// Up to two letters.
        #[default]
        Initials = "initials",
        /// The first letter, large.
        Letter = "letter",
        /// A mirrored 5x5 grid of squares, unique to the username.
        Pattern = "pattern",
    }
}

impl AvatarStyle {
    pub fn label(self) -> &'static str {
        match self {
            Self::Initials => "Initials",
            Self::Letter => "Letter",
            Self::Pattern => "Pattern",
        }
    }
}

keyed_enum! {
    /// The avatar's background color.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
    pub enum AvatarColor {
        /// A stable hue worked out from the username.
        #[default]
        Auto = "auto",
        Red = "red",
        Orange = "orange",
        Green = "green",
        Teal = "teal",
        Blue = "blue",
        Purple = "purple",
    }
}

impl AvatarColor {
    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Automatic",
            Self::Red => "Red",
            Self::Orange => "Orange",
            Self::Green => "Green",
            Self::Teal => "Teal",
            Self::Blue => "Blue",
            Self::Purple => "Purple",
        }
    }

    /// The hue (0-359) for this color; `Auto` derives it from the username.
    pub fn hue(self, username: &str) -> u16 {
        match self {
            Self::Auto => avatar_hue(username),
            Self::Red => 0,
            Self::Orange => 28,
            Self::Green => 135,
            Self::Teal => 175,
            Self::Blue => 215,
            Self::Purple => 275,
        }
    }
}

/// A member's avatar: a style and a color. Stored as one key, `style:color`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub struct AvatarChoice {
    pub style: AvatarStyle,
    pub color: AvatarColor,
}

impl AvatarChoice {
    /// The stored key, such as `initials:auto` or `pattern:teal`.
    pub fn key(self) -> String {
        format!("{}:{}", self.style.as_str(), self.color.as_str())
    }

    /// Read a stored key. Callers fall back to the default for unknown keys
    /// (`unwrap_or_default`), which covers values from before styles existed.
    pub fn parse(key: &str) -> Option<Self> {
        let (style, color) = key.split_once(':')?;
        Some(Self {
            style: AvatarStyle::parse(style)?,
            color: AvatarColor::parse(color)?,
        })
    }
}

impl Member {
    /// Up to two letters for the initials avatar: the first letters of the first two
    /// parts of the username split on `_`, `-` and case changes, else its first two letters.
    pub fn initials(&self) -> String {
        initials(&self.username)
    }

    /// The hue of the avatar's background: the chosen color, or one from the username.
    pub fn avatar_hue(&self) -> u16 {
        self.avatar.color.hue(&self.username)
    }

    /// The first letter or digit of the username, for the Letter style.
    pub fn letter(&self) -> String {
        self.username
            .chars()
            .find(|c| c.is_alphanumeric())
            .map(|c| c.to_uppercase().collect())
            .unwrap_or_default()
    }

    /// The Pattern style's filled cells, as `(column, row)` in a 5x5 grid.
    pub fn avatar_pattern(&self) -> Vec<(u8, u8)> {
        avatar_pattern(&self.username)
    }
}

/// A mirrored 5x5 pattern from the username: 15 bits pick the left three columns,
/// and the right two mirror them. Never empty.
pub fn avatar_pattern(username: &str) -> Vec<(u8, u8)> {
    // A different mix from the hue's, so the pattern doesn't follow the color.
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in username.to_lowercase().bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash ^= hash >> 29;
    let mut cells = Vec::new();
    for row in 0..5u8 {
        for col in 0..3u8 {
            if hash >> (row * 3 + col) & 1 == 1 {
                cells.push((col, row));
                if col < 2 {
                    cells.push((4 - col, row));
                }
            }
        }
    }
    if cells.is_empty() {
        cells.push((2, 2));
    }
    cells.sort_unstable();
    cells
}

pub fn initials(username: &str) -> String {
    let parts: Vec<&str> = username
        .split(['_', '-'])
        .filter(|p| !p.is_empty())
        .collect();
    let letters: String = if parts.len() >= 2 {
        parts
            .iter()
            .take(2)
            .filter_map(|p| p.chars().next())
            .collect()
    } else {
        username
            .chars()
            .filter(|c| c.is_alphanumeric())
            .take(2)
            .collect()
    };
    letters.to_uppercase()
}

pub fn avatar_hue(username: &str) -> u16 {
    // FNV-1a over the lowercase name: stable across builds and platforms.
    let mut hash: u32 = 0x811c_9dc5;
    for byte in username.to_lowercase().bytes() {
        hash ^= u32::from(byte);
        hash = hash.wrapping_mul(0x0100_0193);
    }
    (hash % 360) as u16
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initials_from_parts_or_first_letters() {
        assert_eq!(initials("john_smith"), "JS");
        assert_eq!(initials("ilyana"), "IL");
        assert_eq!(initials("a-b-c"), "AB");
        assert_eq!(initials("x"), "X");
    }

    #[test]
    fn avatar_keys_round_trip() {
        for style in AvatarStyle::ALL {
            for color in AvatarColor::ALL {
                let choice = AvatarChoice { style, color };
                assert_eq!(AvatarChoice::parse(&choice.key()), Some(choice));
            }
        }
        assert_eq!(AvatarChoice::default().key(), "initials:auto");
        assert_eq!(
            AvatarChoice::parse("pattern:teal"),
            Some(AvatarChoice {
                style: AvatarStyle::Pattern,
                color: AvatarColor::Teal
            })
        );
    }

    #[test]
    fn old_and_unknown_avatar_keys_fall_back() {
        for key in ["initials", "person2", "pattern:pink", "stars:auto", "", ":"] {
            assert_eq!(AvatarChoice::parse(key), None, "{key}");
            assert_eq!(
                AvatarChoice::parse(key).unwrap_or_default(),
                AvatarChoice::default()
            );
        }
    }

    #[test]
    fn fixed_colors_ignore_the_username_but_auto_does_not() {
        let member = |name: &str, color| Member {
            id: 1,
            username: name.into(),
            email: String::new(),
            avatar: AvatarChoice {
                style: AvatarStyle::Initials,
                color,
            },
        };
        assert_eq!(member("alice", AvatarColor::Teal).avatar_hue(), 175);
        assert_eq!(member("bob", AvatarColor::Teal).avatar_hue(), 175);
        assert_eq!(
            member("alice", AvatarColor::Auto).avatar_hue(),
            avatar_hue("alice")
        );
    }

    #[test]
    fn letters() {
        let member = |name: &str| Member {
            id: 1,
            username: name.into(),
            email: String::new(),
            avatar: AvatarChoice::default(),
        };
        assert_eq!(member("alice").letter(), "A");
        assert_eq!(member("_zed").letter(), "Z");
        assert_eq!(member("9lives").letter(), "9");
    }

    #[test]
    fn patterns_are_stable_mirrored_and_differ_between_usernames() {
        let a = avatar_pattern("alice");
        assert_eq!(a, avatar_pattern("ALICE"), "case doesn't matter");
        assert!(!a.is_empty());
        for &(col, row) in &a {
            assert!(col < 5 && row < 5);
            assert!(a.contains(&(4 - col, row)), "mirrored");
        }
        let names = ["alice", "bob", "carol", "dave", "erin", "frank"];
        let distinct: std::collections::HashSet<_> =
            names.iter().map(|n| avatar_pattern(n)).collect();
        assert_eq!(distinct.len(), names.len());
    }

    #[test]
    fn hue_is_stable_and_case_insensitive() {
        assert_eq!(avatar_hue("Alice"), avatar_hue("alice"));
        assert!(avatar_hue("alice") < 360);
        assert_ne!(avatar_hue("alice"), avatar_hue("bob"));
    }
}
