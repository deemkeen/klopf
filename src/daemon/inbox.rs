//! Where fetched files go (SPEC-STAGE2, "Where files go" and "Marking a file as from
//! outside"). Security code: a file from another computer is written only below the contact's
//! folder in the inbox, never over another file, and never executable.
//!
//! The bytes go to a file in `<inbox>/.quarantine/` first, are synced, checked and then linked
//! into place. Linking fails if the name exists, so nothing is ever overwritten.

use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

use crate::proto::path;

/// The folder below the inbox for files being checked.
pub const QUARANTINE: &str = ".quarantine";
/// The most characters of a contact's name in its folder name.
const NAME_CHARS: usize = 32;

/// The folder name of a contact: its name reduced to letters, digits, spaces, `-` and `_`, cut
/// at 32 characters, then `-` and the first 8 characters of the device ID.
pub fn contact_folder_name(name: &str, device_id: &str) -> String {
    let kept: String =
        name.chars().filter(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_')).take(NAME_CHARS).collect();
    let kept = kept.trim();
    let id: String = device_id.chars().take(8).collect();
    if kept.is_empty() { id } else { format!("{kept}-{id}") }
}

/// Makes `dir` if it is missing, mode 0700. An existing entry must be a real folder: a link
/// is refused.
fn real_dir(dir: &Path) -> std::io::Result<()> {
    match fs::symlink_metadata(dir) {
        Ok(m) if m.is_dir() => Ok(()),
        Ok(_) => Err(std::io::Error::other(format!("{} is not a folder", dir.display()))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let mut b = fs::DirBuilder::new();
            #[cfg(unix)]
            std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
            match b.create(dir) {
                Err(e) if e.kind() != std::io::ErrorKind::AlreadyExists => Err(e),
                // Made by someone else meanwhile: it must still be a real folder.
                _ => match fs::symlink_metadata(dir) {
                    Ok(m) if m.is_dir() => Ok(()),
                    _ => Err(std::io::Error::other(format!("{} is not a folder", dir.display()))),
                },
            }
        }
        Err(e) => Err(e),
    }
}

/// The inbox itself, made with its parents if it is missing.
fn root(inbox: &Path) -> std::io::Result<()> {
    if !inbox.exists() {
        let mut b = fs::DirBuilder::new();
        b.recursive(true);
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
        b.create(inbox)?;
    }
    if !inbox.is_dir() {
        return Err(std::io::Error::other("the inbox is not a folder"));
    }
    Ok(())
}

/// Writes the bytes of a file being fetched to a new file in the quarantine, synced, mode 0600.
pub fn quarantine(inbox: &Path, bytes: &[u8]) -> std::io::Result<PathBuf> {
    root(inbox)?;
    let dir = inbox.join(QUARANTINE);
    real_dir(&dir)?;
    let name = format!("{}.part", data_encoding::HEXLOWER.encode(&rand::random::<[u8; 16]>()));
    let file = dir.join(name);
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut f = options.open(&file)?;
    let written = f.write_all(bytes).and_then(|_| f.sync_all());
    if let Err(e) = written {
        let _ = fs::remove_file(&file);
        return Err(e);
    }
    Ok(file)
}

fn sha256_of(file: &Path) -> Option<String> {
    use sha2::{Digest, Sha256};
    let bytes = fs::read(file).ok()?;
    Some(data_encoding::HEXLOWER.encode(&Sha256::digest(&bytes)))
}

/// ` (n)` before the extension: `a.pdf` becomes `a (2).pdf`, `README` becomes `README (2)`.
fn numbered(name: &str, n: u32) -> String {
    match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => format!("{stem} ({n}).{ext}"),
        _ => format!("{name} ({n})"),
    }
}

/// Moves a checked file from the quarantine to
/// `<inbox>/<contact folder>/<their agent>/<label>/<path>`. If a file with the same SHA-256 is
/// there already, it is used and the quarantine file is deleted. If another file has the name,
/// the new one gets ` (2)`, ` (3)` and so on before its extension. Returns the final path.
pub fn place(
    inbox: &Path,
    contact_folder: &str,
    agent: &str,
    label: &str,
    file: &str,
    quarantined: &Path,
    sha256: &str,
) -> std::io::Result<PathBuf> {
    place_with(inbox, contact_folder, agent, label, file, quarantined, sha256, |a, b| fs::hard_link(a, b))
}

/// Whether linking failed because the file system has no hard links, as exFAT and many network
/// shares.
fn no_hard_links(e: &std::io::Error) -> bool {
    matches!(e.kind(), std::io::ErrorKind::Unsupported | std::io::ErrorKind::PermissionDenied)
}

/// As [`place`], with the function that makes a hard link. A hard link fails if the name
/// exists, so nothing is overwritten. Without hard links, a new empty file of our own takes
/// the name first, and the checked file is renamed over it.
#[allow(clippy::too_many_arguments)]
fn place_with(
    inbox: &Path,
    contact_folder: &str,
    agent: &str,
    label: &str,
    file: &str,
    quarantined: &Path,
    sha256: &str,
    link: impl Fn(&Path, &Path) -> std::io::Result<()>,
) -> std::io::Result<PathBuf> {
    let refuse = || std::io::Error::other("a name breaks the path rules");
    let segs = path::segments(file).filter(|s| !s.is_empty()).ok_or_else(refuse)?;
    if ![contact_folder, agent, label].iter().all(|s| path::valid_segment(s)) {
        return Err(refuse());
    }
    let (name, dirs) = segs.split_last().expect("not empty");
    root(inbox)?;
    let mut dir = inbox.to_path_buf();
    for seg in [contact_folder, agent, label].into_iter().chain(dirs.iter().copied()) {
        dir.push(seg);
        real_dir(&dir)?;
    }
    for n in 1..=999 {
        let candidate = dir.join(if n == 1 { (*name).to_owned() } else { numbered(name, n) });
        match fs::symlink_metadata(&candidate) {
            Ok(m) => {
                if m.is_file() && sha256_of(&candidate).as_deref() == Some(sha256) {
                    fs::remove_file(quarantined)?;
                    return Ok(candidate);
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => match link(quarantined, &candidate) {
                Ok(()) => {
                    fs::remove_file(quarantined)?;
                    return Ok(candidate);
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(e) if no_hard_links(&e) => {
                    let mut options = fs::OpenOptions::new();
                    options.write(true).create_new(true);
                    #[cfg(unix)]
                    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
                    match options.open(&candidate) {
                        Ok(placeholder) => {
                            drop(placeholder);
                            fs::rename(quarantined, &candidate)?;
                            return Ok(candidate);
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                        Err(e) => return Err(e),
                    }
                }
                Err(e) => return Err(e),
            },
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::other("too many files with this name"))
}

/// The sum of the sizes of the files below a contact's folder. Links are not followed.
pub fn usage(inbox: &Path, contact_folder: &str) -> u64 {
    fn walk(dir: &Path, depth: u32) -> u64 {
        let Ok(entries) = fs::read_dir(dir) else { return 0 };
        entries
            .flatten()
            .map(|e| match e.path().symlink_metadata() {
                Ok(m) if m.is_file() => m.len(),
                Ok(m) if m.is_dir() && depth < 64 => walk(&e.path(), depth + 1),
                _ => 0,
            })
            .sum()
    }
    if !path::valid_segment(contact_folder) {
        return 0;
    }
    let dir = inbox.join(contact_folder);
    match fs::symlink_metadata(&dir) {
        Ok(m) if m.is_dir() => walk(&dir, 0),
        _ => 0,
    }
}

/// Marks a fetched file as from outside, as the system expects. A mark that cannot be set is
/// logged; the file stays.
pub fn mark(file: &Path, device_id: &str) {
    if let Err(e) = set_mark(file, device_id) {
        tracing::warn!("could not mark {} as from outside: {e}", file.display());
    }
}

#[cfg(target_os = "macos")]
fn set_mark(file: &Path, _device_id: &str) -> std::io::Result<()> {
    // flags;time in hex;agent;event: 0081 is "downloaded, not yet opened".
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs();
    xattr::set(file, "com.apple.quarantine", format!("0081;{now:08x};Klopf;").as_bytes())
}

#[cfg(all(unix, not(target_os = "macos")))]
fn set_mark(file: &Path, device_id: &str) -> std::io::Result<()> {
    xattr::set(file, "user.xdg.origin.url", format!("klopf:{device_id}").as_bytes())
}

#[cfg(windows)]
fn set_mark(file: &Path, _device_id: &str) -> std::io::Result<()> {
    let mut stream = file.as_os_str().to_owned();
    stream.push(":Zone.Identifier");
    fs::write(PathBuf::from(stream), b"[ZoneTransfer]\r\nZoneId=3\r\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};

    const ID: &str = "3f9a2c1e5b7d9f0a1c3e5a7b9d1f3e5c7a9b1d3f5e7c9a1b3d5f7e9c1a3b5d7f";

    fn sha(b: &[u8]) -> String {
        data_encoding::HEXLOWER.encode(&Sha256::digest(b))
    }

    fn inbox() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::Builder::new().prefix("klopf-inbox").tempdir().unwrap();
        let root = fs::canonicalize(dir.path()).unwrap().join("Klopf");
        (dir, root)
    }

    fn fetch(root: &Path, file: &str, bytes: &[u8]) -> std::io::Result<PathBuf> {
        let q = quarantine(root, bytes)?;
        place(root, "Ben-3f9a2c1e", "books", "receipts", file, &q, &sha(bytes))
    }

    /// On a file system without hard links (exFAT, many network shares) a file is still placed,
    /// by rename over a placeholder of its own, and still never over another file.
    #[test]
    fn without_hard_links_a_file_is_renamed_into_place() {
        let (_d, root) = inbox();
        let no_links = |_: &Path, _: &Path| Err(std::io::Error::from(std::io::ErrorKind::Unsupported));
        let first = fetch(&root, "a.pdf", b"%PDF-1.4 old").unwrap();
        let q = quarantine(&root, b"%PDF-1.4 new").unwrap();
        let second =
            place_with(&root, "Ben-3f9a2c1e", "books", "receipts", "a.pdf", &q, &sha(b"%PDF-1.4 new"), no_links)
                .unwrap();
        assert_eq!(second, root.join("Ben-3f9a2c1e/books/receipts/a (2).pdf"));
        assert_eq!(fs::read(&first).unwrap(), b"%PDF-1.4 old", "the other file is untouched");
        assert_eq!(fs::read(&second).unwrap(), b"%PDF-1.4 new");
        assert!(!q.exists(), "the quarantine file is gone");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(&second).unwrap().permissions().mode() & 0o777, 0o600);
        }
    }

    #[test]
    fn the_contact_folder_name_is_reduced_and_carries_the_id() {
        assert_eq!(contact_folder_name("Ben", ID), "Ben-3f9a2c1e");
        assert_eq!(contact_folder_name("Anna Müller", ID), "Anna Müller-3f9a2c1e");
        assert_eq!(contact_folder_name("../../etc/passwd", ID), "etcpasswd-3f9a2c1e");
        assert_eq!(contact_folder_name(".hidden <x>|:*?", ID), "hidden x-3f9a2c1e");
        assert_eq!(contact_folder_name(&"x".repeat(100), ID), format!("{}-3f9a2c1e", "x".repeat(32)));
        assert_eq!(contact_folder_name("   ", ID), "3f9a2c1e");
        assert_eq!(contact_folder_name("\u{202e}evil\u{0}", ID), "evil-3f9a2c1e");
    }

    #[test]
    fn a_file_goes_below_the_contact_folder_with_private_modes() {
        let (_d, root) = inbox();
        let p = fetch(&root, "2026/11/invoice-114.pdf", b"%PDF-1.4 a").unwrap();
        assert_eq!(p, root.join("Ben-3f9a2c1e/books/receipts/2026/11/invoice-114.pdf"));
        assert_eq!(fs::read(&p).unwrap(), b"%PDF-1.4 a");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode(&p), 0o600, "never executable");
            for dir in ["Ben-3f9a2c1e", "Ben-3f9a2c1e/books/receipts/2026/11", QUARANTINE] {
                assert_eq!(mode(&root.join(dir)), 0o700, "{dir}");
            }
        }
        // Nothing stays in the quarantine.
        assert_eq!(fs::read_dir(root.join(QUARANTINE)).unwrap().count(), 0);
    }

    #[test]
    fn an_existing_file_is_never_overwritten() {
        let (_d, root) = inbox();
        let first = fetch(&root, "a.pdf", b"one").unwrap();
        // The same content: the file that is there is used.
        assert_eq!(fetch(&root, "a.pdf", b"one").unwrap(), first);
        // Other content: a new name before the extension.
        let second = fetch(&root, "a.pdf", b"two").unwrap();
        let third = fetch(&root, "a.pdf", b"three").unwrap();
        assert_eq!(second.file_name().unwrap(), "a (2).pdf");
        assert_eq!(third.file_name().unwrap(), "a (3).pdf");
        assert_eq!(fs::read(&first).unwrap(), b"one");
        assert_eq!(fs::read(&second).unwrap(), b"two");
        assert_eq!(fetch(&root, "README", b"x").unwrap().file_name().unwrap(), "README");
        assert_eq!(fetch(&root, "README", b"y").unwrap().file_name().unwrap(), "README (2)");
        assert_eq!(fs::read_dir(root.join(QUARANTINE)).unwrap().count(), 0);
    }

    #[test]
    fn nothing_is_written_outside_the_contact_folder() {
        let (dir, root) = inbox();
        for bad in ["../x.pdf", "../../x.pdf", "/etc/x.pdf", "a/../../x.pdf", ".x.pdf", "a\\..\\x.pdf", ""] {
            assert!(fetch(&root, bad, b"x").is_err(), "{bad}");
        }
        let q = quarantine(&root, b"x").unwrap();
        assert!(place(&root, "../Ben", "books", "receipts", "a.pdf", &q, &sha(b"x")).is_err());
        assert!(place(&root, "Ben-3f9a2c1e", "../books", "receipts", "a.pdf", &q, &sha(b"x")).is_err());
        assert!(place(&root, "Ben-3f9a2c1e", "books", "..", "a.pdf", &q, &sha(b"x")).is_err());
        #[cfg(unix)]
        {
            // A link inside the inbox that points out is not followed.
            let outside = fs::canonicalize(dir.path()).unwrap().join("outside");
            fs::create_dir_all(&outside).unwrap();
            fs::create_dir_all(root.join("Ben-3f9a2c1e/books")).unwrap();
            std::os::unix::fs::symlink(&outside, root.join("Ben-3f9a2c1e/books/receipts")).unwrap();
            assert!(fetch(&root, "a.pdf", b"x").is_err());
            assert_eq!(fs::read_dir(&outside).unwrap().count(), 0, "nothing arrived outside");
            // Nor one in the place of the file itself.
            fs::remove_file(root.join("Ben-3f9a2c1e/books/receipts")).unwrap();
            fs::create_dir_all(root.join("Ben-3f9a2c1e/books/receipts")).unwrap();
            std::os::unix::fs::symlink(outside.join("b.pdf"), root.join("Ben-3f9a2c1e/books/receipts/b.pdf")).unwrap();
            let p = fetch(&root, "b.pdf", b"y").unwrap();
            assert_eq!(p.file_name().unwrap(), "b (2).pdf");
            assert!(!outside.join("b.pdf").exists());
        }
        // The quarantine file of a refused place is left for the caller to delete.
        assert!(q.exists());
    }

    #[test]
    #[cfg(unix)]
    fn a_placed_file_is_marked_as_from_outside() {
        let (_d, root) = inbox();
        let p = fetch(&root, "a.pdf", b"x").unwrap();
        mark(&p, ID);
        #[cfg(target_os = "macos")]
        let (name, prefix) = ("com.apple.quarantine", "0081;");
        #[cfg(not(target_os = "macos"))]
        let (name, prefix) = ("user.xdg.origin.url", "klopf:3f9a");
        match xattr::get(&p, name) {
            Ok(Some(v)) => assert!(String::from_utf8(v).unwrap().starts_with(prefix)),
            // Some file systems in test machines have no extended attributes; the fetch still
            // succeeds there, as the spec says.
            other => eprintln!("no mark on this file system: {other:?}"),
        }
    }

    #[test]
    fn usage_counts_the_files_below_the_contact_folder() {
        let (_d, root) = inbox();
        assert_eq!(usage(&root, "Ben-3f9a2c1e"), 0);
        fetch(&root, "a.pdf", &[1; 1000]).unwrap();
        fetch(&root, "2026/b.pdf", &[2; 234]).unwrap();
        assert_eq!(usage(&root, "Ben-3f9a2c1e"), 1234);
        #[cfg(unix)]
        std::os::unix::fs::symlink("/", root.join("Ben-3f9a2c1e/root-link")).unwrap();
        assert_eq!(usage(&root, "Ben-3f9a2c1e"), 1234, "links are not followed");
        assert_eq!(usage(&root, "Anna-b81d04e7"), 0);
    }
}
