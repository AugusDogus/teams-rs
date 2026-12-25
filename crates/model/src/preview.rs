//! What a shared file's card in a message shows of the file itself: which
//! files are shown inline (text-like ones, pictures, videos and
//! spreadsheets, by their extension), how much of each is fetched for it,
//! a text file's text as shown, and the language its code is coloured as.

/// A kind of file the card shows inline.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PreviewKind {
    Text,
    Image,
    Video,
    Sheet,
}

const TEXT: &[&str] = &[
    "txt", "md", "markdown", "log", "csv", "tsv", "json", "xml", "yaml", "yml", "toml", "ini", "cfg", "conf", "rs", "py", "js", "ts", "tsx", "jsx", "sh",
    "bash", "zsh", "fish", "c", "h", "cpp", "hpp", "cs", "java", "kt", "go", "rb", "php", "sql", "html", "htm", "css", "scss", "less", "diff", "patch",
    "ps1", "bat", "env", "gitignore", "dockerfile", "makefile", "vtt", "srt",
];
const IMAGE: &[&str] = &["png", "jpg", "jpeg", "gif", "webp", "bmp"];
const VIDEO: &[&str] = &["mp4", "m4v", "mov", "webm", "mkv", "avi"];
const SHEET: &[&str] = &["xlsx", "xlsm", "xlsb", "xls", "ods"];

impl PreviewKind {
    /// The kind of a file with extension `ext` (lowercase, no dot), if
    /// the card shows it inline.
    pub fn of(ext: &str) -> Option<PreviewKind> {
        if TEXT.contains(&ext) {
            Some(PreviewKind::Text)
        } else if IMAGE.contains(&ext) {
            Some(PreviewKind::Image)
        } else if VIDEO.contains(&ext) {
            Some(PreviewKind::Video)
        } else if SHEET.contains(&ext) {
            Some(PreviewKind::Sheet)
        } else {
            None
        }
    }

    /// The largest file of this kind fetched for its card: 512 KB of
    /// text, a 20 MB picture, a 15 MB workbook; a video's poster only.
    pub fn cap(self) -> u64 {
        match self {
            PreviewKind::Text => 512 * 1024,
            PreviewKind::Image => 20 * 1024 * 1024,
            PreviewKind::Sheet => 15 * 1024 * 1024,
            PreviewKind::Video => u64::MAX,
        }
    }
}

/// The most of a text file shown, in bytes.
pub const TEXT_SHOWN: usize = 256 * 1024;

/// A text file's bytes as shown: its first [`TEXT_SHOWN`] bytes as text
/// (anything not UTF-8 replaced), Windows' line ends made plain, and
/// whether more was cut.
pub fn text_of(bytes: &[u8]) -> (String, bool) {
    let truncated = bytes.len() > TEXT_SHOWN;
    let mut shown = &bytes[..bytes.len().min(TEXT_SHOWN)];
    // (A character the cut went through is left out, not shown as broken.)
    if truncated {
        let broken = shown.utf8_chunks().last().map_or(&[][..], |chunk| chunk.invalid());
        if std::str::from_utf8(broken).is_err_and(|e| e.error_len().is_none()) {
            shown = &shown[..shown.len() - broken.len()];
        }
    }
    (String::from_utf8_lossy(shown).replace("\r\n", "\n"), truncated)
}

/// The language a text-like file's code is coloured as, by extension.
pub fn language(ext: &str) -> Option<&'static str> {
    Some(match ext {
        "rs" => "rust",
        "py" => "python",
        "js" | "jsx" => "javascript",
        "ts" | "tsx" => "typescript",
        "sh" | "bash" | "zsh" => "bash",
        "json" => "json",
        "toml" => "toml",
        "yaml" | "yml" => "yaml",
        "html" | "htm" => "html",
        "css" | "scss" | "less" => "css",
        "md" | "markdown" => "markdown",
        "sql" => "sql",
        "go" => "go",
        "c" | "h" => "c",
        "cpp" | "hpp" => "cpp",
        "cs" => "csharp",
        "java" => "java",
        "kt" => "kotlin",
        "rb" => "ruby",
        "php" => "php",
        "xml" => "xml",
        "diff" | "patch" => "diff",
        _ => return None,
    })
}

/// The language as the text viewer names it: "Rust", or "Plain Text".
pub fn language_label(ext: &str) -> String {
    match language(ext) {
        Some(l) => {
            let mut chars = l.chars();
            chars.next().map(|c| c.to_uppercase().collect::<String>() + chars.as_str()).unwrap_or_default()
        }
        None => "Plain Text".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_are_kinds_by_their_extension() {
        assert_eq!(PreviewKind::of("rs"), Some(PreviewKind::Text));
        assert_eq!(PreviewKind::of("xlsx"), Some(PreviewKind::Sheet));
        assert_eq!(PreviewKind::of("webp"), Some(PreviewKind::Image));
        assert_eq!(PreviewKind::of("mkv"), Some(PreviewKind::Video));
        assert_eq!(PreviewKind::of("docx"), None);
        assert!(PreviewKind::Sheet.cap() > PreviewKind::Text.cap());
    }

    #[test]
    fn text_is_cut_at_its_cap_and_its_line_ends_made_plain() {
        assert_eq!(text_of(b"a\r\nb"), ("a\nb".to_string(), false));
        let (text, cut) = text_of(&vec![b'x'; TEXT_SHOWN + 1]);
        assert!(cut && text.len() == TEXT_SHOWN);
        assert_eq!(language_label("rs"), "Rust");
        assert_eq!(language_label("txt"), "Plain Text");
    }

    #[test]
    fn a_cut_text_file_ends_between_two_characters() {
        let mut bytes = vec![b'x'; TEXT_SHOWN - 1];
        bytes.extend("é and more".bytes());
        let (text, truncated) = text_of(&bytes);
        assert!(truncated && text.len() == TEXT_SHOWN - 1, "{} bytes", text.len());
        assert_eq!(text_of(b"caf\xe9").0, "caf\u{FFFD}", "what the file itself has stays");
    }
}
