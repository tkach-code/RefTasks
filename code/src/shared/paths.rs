//! Helpers for in-app paths used as "return to" targets.

/// Percent-encode a path (with query) so it can be passed as a `next` query value.
pub fn percent_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' => {
                out.push(byte as char)
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// Only same-site paths are allowed as a place to return to after signing in. Paths with
/// whitespace or control characters are refused too: browsers drop tabs and newlines
/// before parsing, which would turn "/\t/evil.example" into "//evil.example".
pub fn safe_next(next: Option<String>) -> String {
    match next {
        Some(path)
            if path.starts_with('/')
                && !path.starts_with("//")
                && !path.contains('\\')
                && !path.chars().any(|c| c.is_whitespace() || c.is_control()) =>
        {
            path
        }
        _ => "/".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn next_targets_are_encoded() {
        assert_eq!(
            percent_encode("/tasks/4?status=new&x=a b"),
            "/tasks/4%3Fstatus%3Dnew%26x%3Da%20b"
        );
    }

    #[test]
    fn only_local_paths_are_followed() {
        assert_eq!(safe_next(Some("/tasks/3?x=1".into())), "/tasks/3?x=1");
        assert_eq!(safe_next(Some("//evil.example".into())), "/");
        assert_eq!(safe_next(Some("https://evil.example".into())), "/");
        assert_eq!(safe_next(Some("/\\evil.example".into())), "/");
        assert_eq!(safe_next(None), "/");
        // Browsers drop tabs and newlines before parsing, so "/\t/x" would become "//x".
        for sneaky in [
            "/\t/evil.example",
            "/\n/evil.example",
            "/\r/evil.example",
            "/ /evil.example",
            "/\u{0}/evil.example",
            "/tasks/\u{7f}",
        ] {
            assert_eq!(safe_next(Some(sneaky.into())), "/", "{sneaky:?}");
        }
    }
}
