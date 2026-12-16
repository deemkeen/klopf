//! The type check of a fetched file (SPEC-STAGE2, "Type check"). Security code: it decides
//! whether a file from another computer is kept. It reads bytes and never opens, runs,
//! unpacks or renders them.

use serde::{Deserialize, Serialize};

/// The groups a person switches per contact. `documents` covers the groups Documents and Text,
/// which are one switch in the UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Group {
    Documents,
    Images,
    Code,
}

impl Group {
    pub const ALL: [Group; 3] = [Group::Documents, Group::Images, Group::Code];

    pub fn as_str(self) -> &'static str {
        match self {
            Group::Documents => "documents",
            Group::Images => "images",
            Group::Code => "code",
        }
    }

    pub fn parse(s: &str) -> Option<Group> {
        Group::ALL.into_iter().find(|g| g.as_str() == s)
    }
}

/// The groups a new contact accepts.
pub const DEFAULT_GROUPS: [Group; 2] = [Group::Documents, Group::Images];

/// What the content of a file must be for its extension.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Must {
    /// Of the type `infer` reports with this extension.
    Infer(&'static str),
    Text,
}

const DOCUMENTS: &[&str] = &["pdf", "docx", "xlsx", "pptx", "odt", "ods", "odp"];
const TEXT: &[&str] = &["txt", "md", "csv", "tsv", "json", "yaml", "yml", "toml", "log"];
const IMAGES: &[&str] = &["png", "jpg", "jpeg", "gif", "webp"];
const CODE: &[&str] = &[
    "rs", "py", "js", "ts", "jsx", "tsx", "go", "java", "kt", "c", "h", "cpp", "hpp", "cs", "rb", "php", "swift", "sh",
    "sql", "html", "css", "xml", "svg",
];

/// The rule for an extension, and the group that switches it. Everything else is never
/// accepted.
fn rule(ext: &str) -> Option<(Group, Must)> {
    if let Some(e) = DOCUMENTS.iter().find(|e| **e == ext) {
        Some((Group::Documents, Must::Infer(e)))
    } else if TEXT.contains(&ext) {
        Some((Group::Documents, Must::Text))
    } else if IMAGES.contains(&ext) {
        Some((Group::Images, Must::Infer(if ext == "jpeg" { "jpg" } else { IMAGES.iter().find(|e| **e == ext)? })))
    } else if CODE.contains(&ext) {
        Some((Group::Code, Must::Text))
    } else {
        None
    }
}

/// The extension of a file name: the text after the last dot, in lower case. `None` without one.
pub fn extension(name: &str) -> Option<String> {
    let (_, ext) = name.rsplit_once('.')?;
    (!ext.is_empty()).then(|| ext.to_lowercase())
}

/// "Text": valid UTF-8, no NUL byte, and `infer` sees no type or a text type.
fn is_text(bytes: &[u8]) -> bool {
    std::str::from_utf8(bytes).is_ok()
        && !bytes.contains(&0)
        && infer::get(bytes).is_none_or(|t| t.matcher_type() == infer::MatcherType::Text)
}

/// Why a file is not kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// The person does not accept its type from this contact, or nobody can.
    Type,
    /// Its type is accepted, but its content is something else: a program named `.pdf`.
    Content,
}

/// Whether a name is one of the group Text of SPEC-STAGE2.
pub fn is_text_name(name: &str) -> bool {
    extension(name).is_some_and(|e| TEXT.contains(&e.as_str()))
}

/// What an accepted file with this name holds: text to read, an image with its media type, or
/// something else.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Holds {
    Text,
    Image(&'static str),
    Other,
}

pub fn holds(name: &str) -> Holds {
    match extension(name).as_deref().and_then(rule) {
        Some((_, Must::Text)) => Holds::Text,
        Some((Group::Images, Must::Infer(ext))) => Holds::Image(match ext {
            "png" => "image/png",
            "gif" => "image/gif",
            "webp" => "image/webp",
            _ => "image/jpeg",
        }),
        _ => Holds::Other,
    }
}

/// The group a file with this name belongs to, if any.
pub fn group_of(name: &str) -> Option<Group> {
    extension(name).as_deref().and_then(rule).map(|(group, _)| group)
}

/// Whether files with this name are never kept, whatever the person accepts.
pub fn never_accepted(name: &str) -> bool {
    group_of(name).is_none()
}

/// Whether a file named `name` with these bytes may be kept from a contact that accepts
/// `groups`.
pub fn check(name: &str, bytes: &[u8], groups: &[Group]) -> Result<(), Refusal> {
    let (group, must) = extension(name).as_deref().and_then(rule).ok_or(Refusal::Type)?;
    if !groups.contains(&group) {
        return Err(Refusal::Type);
    }
    let right = !infer::is_app(bytes)
        && match must {
            Must::Infer(ext) => infer::get(bytes).is_some_and(|t| t.extension() == ext),
            Must::Text => is_text(bytes),
        };
    if right { Ok(()) } else { Err(Refusal::Content) }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: &[Group] = &[Group::Documents, Group::Images, Group::Code];

    fn allowed(name: &str, bytes: &[u8], groups: &[Group]) -> bool {
        check(name, bytes, groups).is_ok()
    }

    #[test]
    fn a_refusal_says_whether_the_type_or_the_content_is_wrong() {
        // Documents are accepted, but this is no PDF.
        assert_eq!(check("r1.pdf", b"r\n", &DEFAULT_GROUPS), Err(Refusal::Content));
        assert_eq!(check("a.pdf", &exe(), &DEFAULT_GROUPS), Err(Refusal::Content));
        assert_eq!(check("a.rs", b"fn main() {}", &DEFAULT_GROUPS), Err(Refusal::Type));
        assert!(!never_accepted("a.rs"));
        for name in ["a.zip", "a.exe", "README"] {
            assert_eq!(check(name, b"x", ALL), Err(Refusal::Type), "{name}");
            assert!(never_accepted(name), "{name}");
        }
    }

    fn pdf() -> Vec<u8> {
        b"%PDF-1.4\n1 0 obj << /Type /Catalog >> endobj\ntrailer << /Root 1 0 R >>\n%%EOF\n".to_vec()
    }

    /// A ZIP whose first entry is `name`, as the start of an Office file looks.
    fn zip_with(name: &str) -> Vec<u8> {
        let mut v = b"PK\x03\x04".to_vec();
        v.extend_from_slice(&[20, 0, 0, 0, 8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        v.extend_from_slice(&(name.len() as u16).to_le_bytes());
        v.extend_from_slice(&[0, 0]);
        v.extend_from_slice(name.as_bytes());
        v.extend_from_slice(&[0u8; 64]);
        v
    }

    fn elf() -> Vec<u8> {
        let mut v = b"\x7fELF\x02\x01\x01".to_vec();
        v.resize(128, 0);
        v
    }

    fn exe() -> Vec<u8> {
        let mut v = b"MZ\x90\x00\x03".to_vec();
        v.resize(128, 0);
        v
    }

    fn png() -> Vec<u8> {
        let mut v = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR".to_vec();
        v.resize(64, 0);
        v
    }

    fn jpg() -> Vec<u8> {
        let mut v = b"\xff\xd8\xff\xe0\x00\x10JFIF\x00".to_vec();
        v.resize(64, 0);
        v
    }

    #[test]
    fn the_extension_is_after_the_last_dot_in_lower_case() {
        assert_eq!(extension("invoice-114.pdf").as_deref(), Some("pdf"));
        assert_eq!(extension("Scan.JPEG").as_deref(), Some("jpeg"));
        assert_eq!(extension("archive.tar.gz").as_deref(), Some("gz"));
        assert_eq!(extension("README"), None);
        assert_eq!(extension("trailing."), None);
    }

    #[test]
    fn documents_must_be_what_their_extension_says() {
        assert!(allowed("a.pdf", &pdf(), ALL));
        assert!(allowed("A.PDF", &pdf(), ALL));
        assert!(allowed("letter.docx", &zip_with("word/document.xml"), ALL));
        assert!(allowed("sheet.xlsx", &zip_with("xl/workbook.xml"), ALL));
        assert!(allowed("slides.pptx", &zip_with("ppt/presentation.xml"), ALL));
        // Another document type under the name.
        assert!(!allowed("letter.docx", &zip_with("xl/workbook.xml"), ALL));
        assert!(!allowed("a.pdf", &png(), ALL));
        assert!(!allowed("a.pdf", b"just text", ALL));
    }

    #[test]
    fn a_program_renamed_to_pdf_is_blocked() {
        assert!(!allowed("invoice.pdf", &elf(), ALL));
        assert!(!allowed("invoice.pdf", &exe(), ALL));
        // And wherever else it hides.
        assert!(!allowed("notes.txt", &elf(), ALL));
        assert!(!allowed("photo.jpg", &exe(), ALL));
    }

    #[test]
    fn an_archive_renamed_to_docx_is_blocked() {
        assert!(!allowed("letter.docx", &zip_with("payload/run.sh"), ALL));
        assert!(!allowed("letter.docx", &zip_with("evil.exe"), ALL));
    }

    #[test]
    fn text_must_be_utf8_without_nul_and_no_other_type() {
        assert!(allowed("notes.txt", "Grüße\nline two\n".as_bytes(), ALL));
        assert!(allowed("data.csv", b"a,b\n1,2\n", ALL));
        assert!(allowed("empty.txt", b"", ALL));
        assert!(allowed("page.md", b"<html><body>hi</body></html>", ALL), "text types are text");
        assert!(!allowed("notes.txt", b"text with a \0 byte", ALL));
        assert!(!allowed("notes.txt", b"\xff\xfe not utf-8", ALL));
        assert!(!allowed("notes.txt", &pdf(), ALL), "a PDF is no text");
        assert!(!allowed("notes.md", &png(), ALL));
    }

    #[test]
    fn images_must_be_what_their_extension_says() {
        assert!(allowed("a.png", &png(), ALL));
        assert!(allowed("a.jpg", &jpg(), ALL));
        assert!(allowed("a.jpeg", &jpg(), ALL), "jpeg counts as jpg");
        assert!(!allowed("a.png", &jpg(), ALL));
        assert!(!allowed("a.gif", &png(), ALL));
    }

    #[test]
    fn code_is_text_and_off_unless_switched_on() {
        let src = b"fn main() {}\n";
        assert!(allowed("main.rs", src, ALL));
        assert!(!allowed("main.rs", src, &[Group::Documents, Group::Images]));
        assert!(!allowed("main.rs", &elf(), ALL));
        assert!(allowed("run.sh", b"#!/bin/sh\necho hi\n", ALL), "a script is text, never run");
    }

    #[test]
    fn groups_that_are_off_and_unknown_extensions_are_blocked() {
        assert!(!allowed("a.pdf", &pdf(), &[Group::Images]));
        assert!(!allowed("notes.txt", b"hi", &[Group::Images]));
        assert!(!allowed("a.png", &png(), &[Group::Documents]));
        for name in ["setup.exe", "lib.dll", "a.zip", "a.app", "a.dmg", "README", "a.html.exe", "a.doc", "a.svgz"] {
            assert!(!allowed(name, b"hi", ALL), "{name}");
        }
    }
}
