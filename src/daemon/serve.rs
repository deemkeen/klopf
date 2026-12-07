//! Finding a file in a shared folder (SPEC-STAGE2, "Finding the file" and "Listing").
//! Security code: every path a contact asks for goes through [`resolve`].
//!
//! The shared folder is opened as a `cap_std::fs::Dir`, and every further access goes through
//! that handle. Each segment is looked up by reading its parent directory and comparing names
//! byte for byte, so spellings that the file system treats as equal never match. A link is
//! never followed, not even one that stays inside the folder.

use std::path::Path;

use cap_std::{
    ambient_authority,
    fs::{Dir, File, Metadata},
};

use crate::{
    proto::{
        msg::{Entry, EntryKind},
        path,
    },
    store::{Exception, ExceptionMode},
};

/// The largest file that is served: 10 MiB.
pub const MAX_READ: u64 = 10_485_760;
/// The most entries in one page of a list.
pub const MAX_ENTRIES: usize = 500;
/// The largest frame a list may fill.
pub const MAX_LIST_FRAME: usize = 49_152;

/// What a request needs at the end of its path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Want {
    Dir,
    File,
}

/// What was found. Any failure is `None`, which the responder answers with `not_found`.
#[derive(Debug)]
pub enum Found {
    Dir(Dir),
    File(File, Metadata),
}

/// The exceptions of a grant, split into the two modes, as segment lists.
#[derive(Debug, Clone, Default)]
pub struct Rules {
    hide: Vec<Vec<String>>,
    ask: Vec<Vec<String>>,
}

impl Rules {
    pub fn new(exceptions: &[Exception]) -> Rules {
        let mut r = Rules::default();
        for e in exceptions {
            // An exception passed the path rules when it was saved; one that does not now is
            // ignored for `ask` and, to be safe, hides nothing it could not name anyway.
            let Some(segs) = path::segments(&e.path).filter(|s| !s.is_empty()) else { continue };
            let segs: Vec<String> = segs.into_iter().map(str::to_owned).collect();
            match e.mode {
                ExceptionMode::Hide => r.hide.push(segs),
                ExceptionMode::Ask => r.ask.push(segs),
            }
        }
        r
    }

    fn matches(list: &[Vec<String>], segs: &[&str]) -> bool {
        list.iter().any(|e| {
            let e: Vec<&str> = e.iter().map(String::as_str).collect();
            path::at_or_below(segs, &e)
        })
    }

    /// Whether a path is at or below a "Not shared" exception.
    pub fn hidden(&self, segs: &[&str]) -> bool {
        Rules::matches(&self.hide, segs)
    }

    /// Whether a path is at or below an "Ask me first" exception.
    pub fn asks(&self, segs: &[&str]) -> bool {
        Rules::matches(&self.ask, segs)
    }
}

/// Opens the shared folder itself. It must still be a real directory at its stored, canonical
/// path: a folder that was replaced by a link, or moved, is not found.
pub fn open_root(folder: &Path) -> Option<Dir> {
    let before = std::fs::symlink_metadata(folder).ok()?;
    if !before.is_dir() || std::fs::canonicalize(folder).ok()? != folder {
        return None;
    }
    let dir = Dir::open_ambient_dir(folder, ambient_authority()).ok()?;
    // The handle must be the directory that was checked, not one swapped in meanwhile.
    same_node(&before, &dir.dir_metadata().ok()?).then_some(dir)
}

#[cfg(unix)]
fn same_node(a: &std::fs::Metadata, b: &Metadata) -> bool {
    use cap_std::fs::MetadataExt as _;
    use std::os::unix::fs::MetadataExt as _;
    a.dev() == b.dev() && a.ino() == b.ino()
}

#[cfg(not(unix))]
fn same_node(_: &std::fs::Metadata, _: &Metadata) -> bool {
    true
}

#[cfg(unix)]
fn same_entry(a: &Metadata, b: &Metadata) -> bool {
    use cap_std::fs::MetadataExt as _;
    a.dev() == b.dev() && a.ino() == b.ino()
}

#[cfg(not(unix))]
fn same_entry(_: &Metadata, _: &Metadata) -> bool {
    true
}

/// The bytes of a name as the file system stores it.
#[cfg(unix)]
pub(crate) fn name_bytes(name: &std::ffi::OsStr) -> Option<&[u8]> {
    use std::os::unix::ffi::OsStrExt as _;
    Some(name.as_bytes())
}

#[cfg(not(unix))]
pub(crate) fn name_bytes(name: &std::ffi::OsStr) -> Option<&[u8]> {
    name.to_str().map(str::as_bytes)
}

/// The entry of `dir` whose name equals `segment` byte for byte, with its metadata, taken
/// without following a link.
fn entry(dir: &Dir, segment: &str) -> Option<(cap_std::fs::DirEntry, Metadata)> {
    for e in dir.entries().ok()? {
        let Ok(e) = e else { continue };
        if name_bytes(&e.file_name()) == Some(segment.as_bytes()) {
            let meta = e.metadata().ok()?;
            return Some((e, meta));
        }
    }
    None
}

/// Finds `path` inside the shared folder `folder`, as SPEC-STAGE2 says.
pub fn resolve(folder: &Path, path: &str, rules: &Rules, want: Want) -> Option<Found> {
    let segs = path::segments(path)?;
    if rules.hidden(&segs) {
        return None;
    }
    let mut dir = open_root(folder)?;
    let Some((last, parents)) = segs.split_last() else {
        return (want == Want::Dir).then_some(Found::Dir(dir));
    };
    for seg in parents {
        let (e, meta) = entry(&dir, seg)?;
        // `file_type` of a cap-std entry does not follow a link: a link is neither.
        if !meta.is_dir() || meta.file_type().is_symlink() {
            return None;
        }
        let next = e.open_dir().ok()?;
        if !same_entry(&meta, &next.dir_metadata().ok()?) {
            return None;
        }
        dir = next;
    }
    let (e, meta) = entry(&dir, last)?;
    if meta.file_type().is_symlink() {
        return None;
    }
    match want {
        Want::Dir if meta.is_dir() => {
            let d = e.open_dir().ok()?;
            same_entry(&meta, &d.dir_metadata().ok()?).then_some(Found::Dir(d))
        }
        Want::File if meta.is_file() => {
            let f = e.open().ok()?;
            let opened = f.metadata().ok()?;
            (opened.is_file() && same_entry(&meta, &opened)).then_some(Found::File(f, opened))
        }
        _ => None,
    }
}

/// One page of a directory: entries sorted by name in byte order, after `after`. `budget` is
/// how many bytes the entries may take in the frame, each with its comma. Returns the page and
/// whether entries were left over.
pub fn page(dir: &Dir, dir_segs: &[&str], rules: &Rules, after: Option<&str>, budget: usize) -> (Vec<Entry>, bool) {
    let Ok(read) = dir.entries() else { return (vec![], false) };
    let mut found: Vec<(String, cap_std::fs::DirEntry)> = vec![];
    for e in read.flatten() {
        // A name that is not UTF-8, or that breaks a rule, is not shared.
        let Some(name) = e.file_name().to_str().map(str::to_owned) else { continue };
        if !path::valid_segment(&name) || after.is_some_and(|a| name.as_bytes() <= a.as_bytes()) {
            continue;
        }
        let mut segs = dir_segs.to_vec();
        segs.push(&name);
        if rules.hidden(&segs) {
            continue;
        }
        found.push((name, e));
    }
    found.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));

    let mut entries = vec![];
    let mut used = 0;
    for (name, e) in found.iter() {
        // A link, or anything that is neither a folder nor a regular file, is left out.
        let Ok(meta) = e.metadata() else { continue };
        let kind = if meta.file_type().is_symlink() {
            continue;
        } else if meta.is_dir() {
            EntryKind::Dir
        } else if meta.is_file() {
            EntryKind::File
        } else {
            continue;
        };
        let mut segs = dir_segs.to_vec();
        segs.push(name);
        let entry = Entry {
            name: name.clone(),
            kind,
            size: (kind == EntryKind::File).then(|| meta.len()),
            modified: (kind == EntryKind::File).then(|| modified(&meta)).flatten(),
            ask: rules.asks(&segs),
        };
        let cost = serde_json::to_vec(&entry).map(|v| v.len()).unwrap_or(usize::MAX) + 1;
        if entries.len() == MAX_ENTRIES || used + cost > budget {
            return (entries, true);
        }
        used += cost;
        entries.push(entry);
    }
    (entries, false)
}

fn modified(meta: &Metadata) -> Option<String> {
    let t: std::time::SystemTime = meta.modified().ok()?.into_std();
    let t: chrono::DateTime<chrono::Utc> = t.into();
    Some(t.to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
}

/// Why a file is not read.
#[derive(Debug, PartialEq, Eq)]
pub enum ReadError {
    TooLarge,
    Failed,
}

/// Reads a found file whole into memory, so the bytes, their size and their checksum belong
/// to one state of the file. A file that grew past [`MAX_READ`] meanwhile is too large.
pub fn read_all(mut file: File, meta: &Metadata) -> Result<Vec<u8>, ReadError> {
    use std::io::Read;
    if meta.len() > MAX_READ {
        return Err(ReadError::TooLarge);
    }
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    (&mut file).take(MAX_READ + 1).read_to_end(&mut bytes).map_err(|_| ReadError::Failed)?;
    if bytes.len() as u64 > MAX_READ {
        return Err(ReadError::TooLarge);
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    /// A shared folder with a few files, a hidden exception and links, beside a secret that
    /// lies outside it.
    struct Fixture {
        _dir: tempfile::TempDir,
        root: std::path::PathBuf,
        outside: std::path::PathBuf,
    }

    fn fixture() -> Fixture {
        let dir = tempfile::Builder::new().prefix("klopf-serve").tempdir().unwrap();
        let base = fs::canonicalize(dir.path()).unwrap();
        let root = base.join("shared");
        let outside = base.join("outside");
        for d in ["2026/11", "private", "skip", "Café"] {
            fs::create_dir_all(root.join(d)).unwrap();
        }
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("secret.txt"), b"secret").unwrap();
        fs::write(root.join("a.pdf"), b"%PDF a").unwrap();
        fs::write(root.join("2026/11/invoice-114.pdf"), b"%PDF invoice").unwrap();
        fs::write(root.join("private/bank.pdf"), b"%PDF bank").unwrap();
        fs::write(root.join("skip/hidden.pdf"), b"%PDF hidden").unwrap();
        fs::write(root.join(".env"), b"KEY=1").unwrap();
        fs::write(root.join("Café/menu.txt"), b"menu").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            symlink(outside.join("secret.txt"), root.join("out-abs.txt")).unwrap();
            symlink("../outside/secret.txt", root.join("out-rel.txt")).unwrap();
            symlink(&outside, root.join("out-dir")).unwrap();
            symlink("a.pdf", root.join("in.pdf")).unwrap();
            symlink("2026", root.join("in-dir")).unwrap();
            symlink("skip/hidden.pdf", root.join("to-hidden.pdf")).unwrap();
        }
        Fixture { _dir: dir, root, outside }
    }

    fn rules() -> Rules {
        Rules::new(&[
            Exception { path: "skip".into(), mode: ExceptionMode::Hide },
            Exception { path: "private".into(), mode: ExceptionMode::Ask },
        ])
    }

    fn read(f: &Fixture, path: &str) -> Option<Vec<u8>> {
        match resolve(&f.root, path, &rules(), Want::File)? {
            Found::File(mut file, _) => {
                use std::io::Read;
                let mut v = vec![];
                file.read_to_end(&mut v).ok()?;
                Some(v)
            }
            Found::Dir(_) => panic!("a directory for a file"),
        }
    }

    fn is_dir(f: &Fixture, path: &str) -> bool {
        matches!(resolve(&f.root, path, &rules(), Want::Dir), Some(Found::Dir(_)))
    }

    #[test]
    fn a_shared_file_and_a_shared_folder_are_found() {
        let f = fixture();
        assert_eq!(read(&f, "a.pdf").as_deref(), Some(&b"%PDF a"[..]));
        assert_eq!(read(&f, "2026/11/invoice-114.pdf").as_deref(), Some(&b"%PDF invoice"[..]));
        assert_eq!(read(&f, "private/bank.pdf").as_deref(), Some(&b"%PDF bank"[..]), "ask is not hide");
        assert!(is_dir(&f, ""), "the empty path is the folder itself");
        assert!(is_dir(&f, "2026/11"));
    }

    #[test]
    fn leaving_the_folder_is_not_found() {
        let f = fixture();
        for path in [
            "..",
            "../outside/secret.txt",
            "2026/../../outside/secret.txt",
            "./a.pdf",
            "2026/./11/invoice-114.pdf",
            "a.pdf/",
            "/a.pdf",
            f.outside.join("secret.txt").to_str().unwrap(),
            "..\\outside\\secret.txt",
            "2026\\11\\invoice-114.pdf",
            "C:/Windows/win.ini",
            ".env",
            "2026//11/invoice-114.pdf",
        ] {
            assert_eq!(read(&f, path), None, "{path}");
            assert!(!is_dir(&f, path) || path.is_empty(), "{path}");
        }
    }

    #[test]
    #[cfg(unix)]
    fn a_link_is_never_followed() {
        let f = fixture();
        // Out of the folder: absolute, relative, and through a linked folder.
        for path in ["out-abs.txt", "out-rel.txt", "out-dir/secret.txt"] {
            assert_eq!(read(&f, path), None, "{path}");
        }
        assert!(!is_dir(&f, "out-dir"));
        // Inside the folder too: a link to a shared file or folder, and one to a hidden file.
        for path in ["in.pdf", "in-dir/11/invoice-114.pdf", "to-hidden.pdf"] {
            assert_eq!(read(&f, path), None, "{path}");
        }
        assert!(!is_dir(&f, "in-dir"));
    }

    #[test]
    fn a_not_shared_exception_is_not_found_at_and_below() {
        let f = fixture();
        assert_eq!(read(&f, "skip/hidden.pdf"), None);
        assert!(!is_dir(&f, "skip"));
    }

    #[test]
    fn another_letter_case_or_unicode_form_is_not_found() {
        let f = fixture();
        assert_eq!(read(&f, "A.pdf"), None);
        assert_eq!(read(&f, "A.PDF"), None);
        // `Skip` is not `skip`: on a file system that ignores case it would reach the hidden
        // folder, but the lookup compares bytes.
        assert_eq!(read(&f, "Skip/hidden.pdf"), None);
        assert_eq!(read(&f, "SKIP/hidden.pdf"), None);
        // The folder was created as "Café" with é as one code point (NFC).
        assert_eq!(read(&f, "Caf\u{e9}/menu.txt").as_deref(), Some(&b"menu"[..]));
        assert_eq!(read(&f, "Cafe\u{301}/menu.txt"), None, "NFD");
    }

    #[test]
    fn the_wrong_kind_is_not_found() {
        let f = fixture();
        assert!(resolve(&f.root, "a.pdf", &rules(), Want::Dir).is_none());
        assert!(resolve(&f.root, "2026", &rules(), Want::File).is_none());
        assert!(resolve(&f.root, "", &rules(), Want::File).is_none(), "the folder is no file");
        assert_eq!(read(&f, "missing.pdf"), None);
    }

    #[test]
    #[cfg(unix)]
    fn a_shared_folder_that_became_a_link_is_not_found() {
        let f = fixture();
        let moved = f.root.with_file_name("moved");
        fs::rename(&f.root, &moved).unwrap();
        std::os::unix::fs::symlink(&moved, &f.root).unwrap();
        assert!(open_root(&f.root).is_none());
        assert_eq!(read(&f, "a.pdf"), None);
    }

    #[test]
    fn exceptions_say_ask_and_hide() {
        let r = rules();
        assert!(r.hidden(&["skip"]) && r.hidden(&["skip", "x.pdf"]));
        assert!(!r.hidden(&["skipped"]) && !r.hidden(&["private"]));
        assert!(r.asks(&["private", "bank.pdf"]) && !r.asks(&["a.pdf"]));
    }

    fn names(f: &Fixture, dir: &str, after: Option<&str>) -> Vec<String> {
        let Some(Found::Dir(d)) = resolve(&f.root, dir, &rules(), Want::Dir) else { panic!("{dir}") };
        let segs = path::segments(dir).unwrap();
        page(&d, &segs, &rules(), after, usize::MAX).0.into_iter().map(|e| e.name).collect()
    }

    #[test]
    #[cfg(unix)]
    fn a_list_shows_only_shared_entries() {
        let f = fixture();
        // No links, no hidden exception, no dot file; sorted by bytes ("C" before "a").
        assert_eq!(names(&f, "", None), ["2026", "Café", "a.pdf", "private"]);
        let Some(Found::Dir(d)) = resolve(&f.root, "", &rules(), Want::Dir) else { panic!() };
        let (entries, more) = page(&d, &[], &rules(), None, usize::MAX);
        assert!(!more);
        let a = entries.iter().find(|e| e.name == "a.pdf").unwrap();
        assert_eq!((a.kind, a.size, a.ask), (EntryKind::File, Some(6), false));
        assert!(a.modified.as_deref().is_some_and(|m| m.ends_with('Z')));
        let p = entries.iter().find(|e| e.name == "private").unwrap();
        assert_eq!((p.kind, p.size, p.ask), (EntryKind::Dir, None, true));
        assert_eq!(names(&f, "private", None), ["bank.pdf"]);
    }

    #[test]
    fn a_list_pages_after_a_name() {
        let f = fixture();
        assert_eq!(names(&f, "", Some("Café")), ["a.pdf", "private"]);
        assert_eq!(names(&f, "", Some("private")), Vec::<String>::new());
        let Some(Found::Dir(d)) = resolve(&f.root, "", &rules(), Want::Dir) else { panic!() };
        // A budget for about two entries.
        let (two, more) = page(&d, &[], &rules(), None, 50);
        assert!(more && !two.is_empty() && two.len() < 4, "{two:?}");
    }

    #[test]
    fn a_list_stops_at_500_entries() {
        let dir = tempfile::Builder::new().prefix("klopf-many").tempdir().unwrap();
        for i in 0..501 {
            fs::write(dir.path().join(format!("f{i:04}")), b"").unwrap();
        }
        let root = fs::canonicalize(dir.path()).unwrap();
        let Some(Found::Dir(d)) = resolve(&root, "", &Rules::default(), Want::Dir) else { panic!() };
        let (first, more) = page(&d, &[], &Rules::default(), None, usize::MAX);
        assert_eq!((first.len(), more), (500, true));
        let (rest, more) = page(&d, &[], &Rules::default(), Some(&first[499].name), usize::MAX);
        assert_eq!((rest.len(), more, rest[0].name.as_str()), (1, false, "f0500"));
    }

    #[test]
    fn ten_mib_are_read_and_one_byte_more_is_too_large() {
        let dir = tempfile::Builder::new().prefix("klopf-big").tempdir().unwrap();
        let root = fs::canonicalize(dir.path()).unwrap();
        fs::write(root.join("ok.bin"), vec![7u8; MAX_READ as usize]).unwrap();
        fs::write(root.join("big.bin"), vec![7u8; MAX_READ as usize + 1]).unwrap();
        let read = |name: &str| match resolve(&root, name, &Rules::default(), Want::File) {
            Some(Found::File(file, meta)) => read_all(file, &meta).map(|b| b.len()),
            _ => panic!("{name}"),
        };
        assert_eq!(read("ok.bin"), Ok(MAX_READ as usize));
        assert_eq!(read("big.bin"), Err(ReadError::TooLarge));
    }
}
