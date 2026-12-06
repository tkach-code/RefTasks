//! Rules for member input. Checked on the server; the browser may use them for hints.

use super::AppError;
use super::Field;

pub const USERNAME_MIN: usize = 3;
pub const USERNAME_MAX: usize = 32;
pub const EMAIL_MAX: usize = 254;
pub const TASK_NAME_MAX: usize = 200;
pub const TASK_DESCRIPTION_MAX: usize = 5_000;
pub const COMMENT_MAX: usize = 2_000;
pub const ARTIFACT_NAME_MAX: usize = 100;
pub const ARTIFACTS_PER_TASK_MAX: usize = 20;
pub const DOCUMENT_MAX: usize = 200_000;
pub const DRAWING_SHAPES_MAX: usize = 5_000;

/// Trimmed artifact name: required, at most 100 characters.
pub fn artifact_name(input: &str) -> Result<String, AppError> {
    let name = input.trim();
    if name.is_empty() {
        return Err(AppError::validation(
            Field::Name,
            "Give the artifact a name.",
        ));
    }
    if name.chars().count() > ARTIFACT_NAME_MAX {
        return Err(AppError::validation(
            Field::Name,
            format!("The name can be at most {ARTIFACT_NAME_MAX} characters."),
        ));
    }
    Ok(name.to_string())
}

/// A Document's markdown: at most `DOCUMENT_MAX` characters.
pub fn document_text(input: &str) -> Result<(), AppError> {
    if input.chars().count() > DOCUMENT_MAX {
        return Err(AppError::validation(
            Field::Text,
            format!(
                "A document can be at most {} characters.",
                grouped(DOCUMENT_MAX)
            ),
        ));
    }
    Ok(())
}

/// `n` with commas between groups of three digits, such as `200,000`.
pub fn grouped(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

/// Trimmed comment text: not empty, at most 2,000 characters.
pub fn comment_body(input: &str) -> Result<String, AppError> {
    let body = input.trim();
    if body.is_empty() {
        return Err(AppError::validation(Field::Body, "Write something first."));
    }
    if body.chars().count() > COMMENT_MAX {
        return Err(AppError::validation(
            Field::Body,
            "A comment can be at most 2,000 characters.",
        ));
    }
    Ok(body.to_string())
}

/// Trimmed task name: required, at most 200 characters.
pub fn task_name(input: &str) -> Result<String, AppError> {
    let name = input.trim();
    if name.is_empty() {
        return Err(AppError::validation(Field::Name, "Give the task a name."));
    }
    if name.chars().count() > TASK_NAME_MAX {
        return Err(AppError::validation(
            Field::Name,
            format!("The name can be at most {TASK_NAME_MAX} characters."),
        ));
    }
    Ok(name.to_string())
}

/// Trimmed task description: optional, at most 5,000 characters.
pub fn task_description(input: &str) -> Result<String, AppError> {
    let description = input.trim();
    if description.chars().count() > TASK_DESCRIPTION_MAX {
        return Err(AppError::validation(
            Field::Description,
            "The description can be at most 5,000 characters.",
        ));
    }
    Ok(description.to_string())
}

/// Trimmed username if it is 3-32 characters of letters, digits, `_` and `-`.
pub fn username(input: &str) -> Result<String, AppError> {
    let name = input.trim();
    let len = name.chars().count();
    if !(USERNAME_MIN..=USERNAME_MAX).contains(&len) {
        return Err(AppError::validation(
            Field::Username,
            format!("Username must be {USERNAME_MIN} to {USERNAME_MAX} characters."),
        ));
    }
    if !name
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        return Err(AppError::validation(
            Field::Username,
            "Username can only use letters, digits, _ and -.",
        ));
    }
    Ok(name.to_string())
}

/// Trimmed email if it looks like `name@domain` (no verification is done).
pub fn email(input: &str) -> Result<String, AppError> {
    let email = input.trim();
    let invalid = || AppError::validation(Field::Email, "Enter a valid email address.");
    if email.is_empty() || email.len() > EMAIL_MAX || email.chars().any(char::is_whitespace) {
        return Err(invalid());
    }
    match email.split_once('@') {
        Some((local, domain))
            if !local.is_empty() && domain.contains('.') && !domain.contains('@') =>
        {
            if domain.starts_with('.') || domain.ends_with('.') {
                Err(invalid())
            } else {
                Ok(email.to_string())
            }
        }
        _ => Err(invalid()),
    }
}

/// A due date: empty means none; otherwise a real calendar day written `YYYY-MM-DD`.
pub fn due_date(input: Option<&str>) -> Result<Option<String>, AppError> {
    let Some(day) = input.map(str::trim).filter(|d| !d.is_empty()) else {
        return Ok(None);
    };
    let invalid = || AppError::validation(Field::DueDate, "Pick a valid date.");
    let bytes = day.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return Err(invalid());
    }
    let number = |range: std::ops::Range<usize>| -> Option<u32> {
        let part = &day[range];
        part.bytes()
            .all(|b| b.is_ascii_digit())
            .then(|| part.parse().ok())?
    };
    let (Some(year), Some(month), Some(d)) = (number(0..4), number(5..7), number(8..10)) else {
        return Err(invalid());
    };
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days_in_month = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return Err(invalid()),
    };
    if !(1900..=9999).contains(&year) || d == 0 || d > days_in_month {
        return Err(invalid());
    }
    Ok(Some(day.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_grouped_by_thousands() {
        assert_eq!(grouped(0), "0");
        assert_eq!(grouped(999), "999");
        assert_eq!(grouped(5_000), "5,000");
        assert_eq!(grouped(200_000), "200,000");
        assert_eq!(grouped(1_234_567), "1,234,567");
    }

    #[test]
    fn document_limit_message_names_the_limit() {
        let too_long = "a".repeat(DOCUMENT_MAX + 1);
        let err = document_text(&too_long).unwrap_err();
        assert_eq!(
            err.for_field(Field::Text).as_deref(),
            Some("A document can be at most 200,000 characters.")
        );
    }

    #[test]
    fn username_rules() {
        assert_eq!(username("  alice_1 ").unwrap(), "alice_1");
        assert!(username("ab").is_err());
        assert!(username(&"a".repeat(33)).is_err());
        assert!(username(&"a".repeat(32)).is_ok());
        assert!(username("al ice").is_err());
        assert!(username("alice!").is_err());
        assert!(username("ålice").is_err());
        assert!(
            username("ab")
                .unwrap_err()
                .for_field(Field::Username)
                .is_some()
        );
    }

    #[test]
    fn task_text_rules() {
        assert_eq!(task_name("  Fix login  ").unwrap(), "Fix login");
        assert!(
            task_name("   ")
                .unwrap_err()
                .for_field(Field::Name)
                .is_some()
        );
        assert!(task_name(&"é".repeat(200)).is_ok());
        assert!(task_name(&"é".repeat(201)).is_err());
        assert_eq!(task_description("  ").unwrap(), "");
        assert!(task_description(&"x".repeat(5_000)).is_ok());
        assert!(
            task_description(&"x".repeat(5_001))
                .unwrap_err()
                .for_field(Field::Description)
                .is_some()
        );
    }

    #[test]
    fn due_date_rules() {
        assert_eq!(due_date(None).unwrap(), None);
        assert_eq!(due_date(Some("  ")).unwrap(), None);
        assert_eq!(
            due_date(Some("2026-02-28")).unwrap().as_deref(),
            Some("2026-02-28")
        );
        assert!(due_date(Some("2024-02-29")).is_ok());
        for bad in [
            "2026-02-29",
            "2026-13-01",
            "2026-04-31",
            "2026-1-01",
            "tomorrow",
            "2026-00-10",
            "+026-01-01",
        ] {
            assert!(
                due_date(Some(bad))
                    .unwrap_err()
                    .for_field(Field::DueDate)
                    .is_some(),
                "{bad}"
            );
        }
    }

    #[test]
    fn email_rules() {
        assert_eq!(email(" a@b.co ").unwrap(), "a@b.co");
        for bad in [
            "", "a", "a@", "@b.co", "a@b", "a b@c.d", "a@b@c.d", "a@.co", "a@co.",
        ] {
            assert!(email(bad).is_err(), "{bad} should be rejected");
        }
    }
}
