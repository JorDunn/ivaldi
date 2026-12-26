//! What a string of a page file may hold.

/// Whether `value` stays on one line: it has no line break and no other control
/// character.
pub(super) fn is_one_line(value: &str) -> bool {
    !value
        .chars()
        .any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'))
}

/// Whether `value` may be shown to the user.
pub(super) fn is_text(value: &str) -> bool {
    !value.trim().is_empty() && is_one_line(value)
}

/// Whether `value` may be saved: `ivaldi` never saves an empty string.
pub(super) fn is_saveable(value: &str) -> bool {
    !value.is_empty() && is_one_line(value)
}

/// Whether `value` is a path that starts at the root or at the user's home folder.
pub(super) fn is_path(value: &str) -> bool {
    (value.starts_with('/') || value.starts_with("~/")) && is_one_line(value)
}

/// Whether `value` is one name of a table or a key.
pub(super) fn is_name(value: &str) -> bool {
    !value.is_empty()
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
}

/// Whether `value` is one or more names joined by dots.
pub(super) fn is_key(value: &str) -> bool {
    value.split('.').all(is_name)
}

/// Whether `value` is a file type that the file picker can offer.
pub(super) fn is_extension(value: &str) -> bool {
    !value.is_empty()
        && value
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
}
