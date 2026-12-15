//! Upload limits shared by the picker and the API client.
//! https://learn.microsoft.com/powershell/module/microsoftteams/new-teamscustomemoji

pub const MAX_NAME_LEN: usize = 50;
pub const MAX_BYTES: usize = 2_999_232;
pub const SIZE_ERROR: &str = "Choose an image between 1 and 2,999,232 bytes.";

pub fn name_problem(name: &str) -> Option<&'static str> {
    let valid = (1..=MAX_NAME_LEN).contains(&name.len())
        && name.bytes().all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_'));
    (!valid).then_some("Use 1 to 50 lowercase letters, digits, hyphens or underscores.")
}
