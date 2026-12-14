//! The path rules of SPEC-STAGE2, "Path rules". Security code: both sides apply them, the
//! responder to every path it is asked for, the requester to every name it receives and every
//! path it sends.
//!
//! A path is a list of segments joined by `/`. The empty path is the shared folder itself.
//! Nothing here touches the file system, and nothing is normalized: two spellings that a file
//! system treats as equal are two different paths here.

/// The most segments in a path.
pub const MAX_SEGMENTS: usize = 16;
/// The most bytes in a path.
pub const MAX_PATH_BYTES: usize = 1024;
/// The most bytes in a segment.
pub const MAX_SEGMENT_BYTES: usize = 255;

/// Characters no segment may contain, besides control characters.
const FORBIDDEN: &[char] = &['/', '\\', ':', '*', '?', '"', '<', '>', '|'];

/// Invisible characters and direction marks: they make a name look like another, as in
/// `invoice\u{202E}fdp.exe`, which shows as `invoiceexe.pdf`.
const INVISIBLE: &[(char, char)] =
    &[('\u{200B}', '\u{200F}'), ('\u{202A}', '\u{202E}'), ('\u{2060}', '\u{2069}'), ('\u{FEFF}', '\u{FEFF}')];

/// Device names Windows reserves, in any letter case, with or without an extension.
const RESERVED: &[&str] = &[
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8", "COM9", "LPT1", "LPT2",
    "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

/// Whether one file or folder name may be shared.
pub fn valid_segment(segment: &str) -> bool {
    if segment.is_empty() || segment.len() > MAX_SEGMENT_BYTES {
        return false;
    }
    // Also covers `.` and `..`.
    if segment.starts_with('.') || segment.ends_with('.') || segment.ends_with(' ') {
        return false;
    }
    if segment.chars().any(|c| c.is_control() || FORBIDDEN.contains(&c) || invisible(c)) {
        return false;
    }
    // Windows reads `CON.txt` and `CON .txt` as the device `CON`.
    let stem = segment.split('.').next().unwrap_or(segment).trim_end_matches(' ');
    !RESERVED.iter().any(|r| r.eq_ignore_ascii_case(stem))
}

/// Whether `c` is an invisible character or a direction mark.
pub fn invisible(c: char) -> bool {
    INVISIBLE.iter().any(|&(first, last)| (first..=last).contains(&c))
}

/// The segments of a path, or `None` if the path breaks a rule. The empty path has none.
pub fn segments(path: &str) -> Option<Vec<&str>> {
    if path.is_empty() {
        return Some(vec![]);
    }
    if path.len() > MAX_PATH_BYTES {
        return None;
    }
    let parts: Vec<&str> = path.split('/').collect();
    (parts.len() <= MAX_SEGMENTS && parts.iter().all(|s| valid_segment(s))).then_some(parts)
}

/// Whether a path passes the rules.
pub fn valid_path(path: &str) -> bool {
    segments(path).is_some()
}

/// Whether `path` is at or below `exception`: its segments start with the exception's
/// segments, compared byte for byte. Both must already have passed the rules.
pub fn at_or_below(path: &[&str], exception: &[&str]) -> bool {
    !exception.is_empty()
        && path.len() >= exception.len()
        && path.iter().zip(exception).all(|(a, b)| a.as_bytes() == b.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    // ---------- one case per rule for a segment ----------

    #[test]
    fn an_ordinary_name_is_valid() {
        for name in ["invoice-114.pdf", "2026", "Receipts 2026", "Ünïcødé ✓.txt", "a", "x.y.z", "file (2).pdf"] {
            assert!(valid_segment(name), "{name}");
        }
    }

    #[test]
    fn a_segment_has_1_to_255_bytes() {
        assert!(!valid_segment(""));
        assert!(valid_segment(&"a".repeat(255)));
        assert!(!valid_segment(&"a".repeat(256)));
        // Bytes, not characters: 128 two-byte characters are 256 bytes.
        assert!(valid_segment(&"ä".repeat(127)));
        assert!(!valid_segment(&"ä".repeat(128)));
    }

    #[test]
    fn dot_and_dot_dot_are_not_names() {
        assert!(!valid_segment("."));
        assert!(!valid_segment(".."));
    }

    #[test]
    fn a_segment_does_not_start_with_a_dot() {
        for name in [".git", ".env", "...", ".hidden.pdf", ". "] {
            assert!(!valid_segment(name), "{name}");
        }
        assert!(valid_segment("a.git"));
    }

    #[test]
    fn no_control_character() {
        for name in ["a\0b", "a\nb", "tab\there", "bell\u{7}", "del\u{7f}", "c1\u{85}", "esc\u{1b}[31m"] {
            assert!(!valid_segment(name), "{name:?}");
        }
    }

    #[test]
    fn no_invisible_or_direction_character() {
        // `invoice\u{202E}fdp.exe` shows as `invoiceexe.pdf`.
        assert!(!valid_segment("invoice\u{202E}fdp.exe"));
        let ranges = [(0x200B, 0x200F), (0x202A, 0x202E), (0x2060, 0x2069), (0xFEFF, 0xFEFF)];
        for (first, last) in ranges {
            for code in first..=last {
                let c = char::from_u32(code).unwrap();
                let name = format!("a{c}b");
                assert!(!valid_segment(&name), "U+{code:04X}");
                assert!(!valid_segment(&format!("{c}name")), "U+{code:04X} first");
            }
        }
        // Neighbours stay allowed.
        for name in ["a\u{200A}b", "a\u{2010}b", "a\u{202F}b", "a\u{206A}b", "a\u{FEFE}b"] {
            assert!(valid_segment(name), "{name:?}");
        }
        assert!(valid_segment("Grüße – Ärger.pdf"));
    }

    #[test]
    fn no_forbidden_character() {
        for c in ['/', '\\', ':', '*', '?', '"', '<', '>', '|'] {
            let name = format!("a{c}b");
            assert!(!valid_segment(&name), "{name}");
        }
    }

    #[test]
    fn a_segment_does_not_end_with_a_space_or_a_dot() {
        assert!(!valid_segment("name "));
        assert!(!valid_segment("name."));
        assert!(!valid_segment("name.pdf."));
        assert!(valid_segment(" name"));
        assert!(valid_segment("na me"));
    }

    #[test]
    fn reserved_windows_names_in_any_case_with_or_without_extension() {
        for name in [
            "CON",
            "con",
            "Con",
            "PRN",
            "AUX",
            "NUL",
            "nul.txt",
            "COM1",
            "com9",
            "LPT1",
            "lpt9.log",
            "CON.tar.gz",
            "aux.",
        ] {
            assert!(!valid_segment(name), "{name}");
        }
        for name in ["CONSOLE", "con-tract.pdf", "COM10", "LPT0", "COM", "nullable.txt", "acon"] {
            assert!(valid_segment(name), "{name}");
        }
    }

    // ---------- paths ----------

    #[test]
    fn the_empty_path_is_the_folder_itself() {
        assert_eq!(segments(""), Some(vec![]));
    }

    #[test]
    fn a_path_is_segments_joined_by_slashes() {
        assert_eq!(segments("2026/11/invoice-114.pdf"), Some(vec!["2026", "11", "invoice-114.pdf"]));
        assert_eq!(segments("private"), Some(vec!["private"]));
    }

    #[test]
    fn no_absolute_path_and_no_empty_segment() {
        for path in ["/etc/passwd", "/", "a//b", "a/", "/a", "//"] {
            assert_eq!(segments(path), None, "{path}");
        }
    }

    #[test]
    fn no_dot_segments_anywhere() {
        for path in ["..", "../outside.txt", "a/../../b", "a/./b", "./a", "a/..", "a/.git/config"] {
            assert_eq!(segments(path), None, "{path}");
        }
    }

    #[test]
    fn no_backslash_or_drive() {
        for path in ["a\\b", "..\\..\\x", "C:\\Windows", "C:/Windows", "\\\\server\\share"] {
            assert_eq!(segments(path), None, "{path}");
        }
    }

    #[test]
    fn at_most_16_segments() {
        let sixteen = vec!["a"; 16].join("/");
        let seventeen = vec!["a"; 17].join("/");
        assert_eq!(segments(&sixteen).map(|s| s.len()), Some(16));
        assert_eq!(segments(&seventeen), None);
    }

    #[test]
    fn at_most_1024_bytes() {
        // Four segments of 255 bytes and three slashes: 1,023 bytes.
        let seg = "a".repeat(255);
        let ok = [seg.as_str(); 4].join("/");
        assert_eq!(ok.len(), 1023);
        assert!(segments(&ok).is_some());
        let too_long = format!("{ok}/ab");
        assert_eq!(too_long.len(), 1026);
        assert_eq!(segments(&too_long), None);
        let exact = format!("{ok}a");
        assert_eq!(exact.len(), 1024);
        assert!(segments(&exact).is_none(), "the last segment has 256 bytes");
        let exact = format!("{}/{}", [seg.as_str(); 3].join("/"), "b".repeat(256 - 2));
        assert_eq!(exact.len(), 1022);
        assert!(segments(&exact).is_some());
    }

    #[test]
    fn a_bad_segment_anywhere_breaks_the_path() {
        for path in ["ok/CON/x", "ok/a:b", "ok/name ", "ok/\u{0}", "ok/.ssh"] {
            assert_eq!(segments(path), None, "{path:?}");
        }
    }

    // ---------- exceptions: at, below and beside ----------

    fn at(path: &str, exception: &str) -> bool {
        at_or_below(&segments(path).unwrap(), &segments(exception).unwrap())
    }

    #[test]
    fn a_path_at_an_exception() {
        assert!(at("private", "private"));
        assert!(at("2026/private", "2026/private"));
    }

    #[test]
    fn a_path_below_an_exception() {
        assert!(at("private/bank-2026.pdf", "private"));
        assert!(at("private/a/b/c.pdf", "private"));
        assert!(at("2026/private/x", "2026/private"));
    }

    #[test]
    fn a_path_beside_an_exception() {
        assert!(!at("public", "private"));
        assert!(!at("private-not.pdf", "private"), "a common prefix is not a segment");
        assert!(!at("privately/x", "private"));
        assert!(!at("2026", "2026/private"), "above is not at or below");
        assert!(!at("", "private"), "the folder itself is above every exception");
        assert!(!at("2027/private", "2026/private"));
    }

    #[test]
    fn exceptions_compare_byte_for_byte() {
        // Another letter case and another Unicode form are other paths.
        assert!(!at("Private/x", "private"));
        assert!(!at("PRIVATE", "private"));
        let nfc = "caf\u{e9}"; // é as one code point
        let nfd = "cafe\u{301}"; // e and a combining accent
        assert!(at(nfc, nfc));
        assert!(!at(nfd, nfc));
        assert!(!at(nfc, nfd));
    }
}
