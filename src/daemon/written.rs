//! Programs written in Klopf (SPEC-WRITE, "Program text in the form").
//!
//! The person writes the program of a thing to do in the form. Until it is sent, the text is
//! part of the draft. When the draft goes to the contact, Klopf writes each text into a
//! folder of its own, `written/<contact>/<short name>` in the data directory, and shares
//! that folder as `written-here` from the person with the contact's `tasks`. The contact's
//! Klopf fetches the program from there, like one from any folder the person shares.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::Arc,
};

use anyhow::{Context, Result};

use super::{Shared, files, grants};
use crate::{
    proto::msg::new_id,
    store::{Contact, Grant},
    tasks::toolbox,
};

/// The name of the share. It is Klopf's: no folder of the person's can be shared under it.
pub const LABEL: &str = "written-here";

const DIR: &str = "written";

/// The source of a thing whose program was written here.
pub fn source(name: &str) -> String {
    format!("{LABEL}/{name}")
}

/// The short name of a thing whose program was written here, from its source.
pub fn name_of(source: &str) -> Option<&str> {
    source.strip_prefix(LABEL)?.strip_prefix('/').filter(|n| toolbox::valid_name(n))
}

/// The folder for one contact. A device ID is letters and digits; anything else names none.
fn dir(shared: &Shared, device_id: &str) -> Option<PathBuf> {
    let plain = !device_id.is_empty() && device_id.bytes().all(|b| b.is_ascii_alphanumeric());
    plain.then(|| shared.data_dir.join(DIR).join(device_id))
}

/// The text as it is kept: a browser's line ends become plain ones, and the last line ends.
pub fn clean(text: &str) -> String {
    let mut t = text.replace("\r\n", "\n").replace('\r', "\n");
    if t.trim().is_empty() {
        return String::new();
    }
    if !t.ends_with('\n') {
        t.push('\n');
    }
    t
}

/// Whether the text can be a program: UTF-8 text of at most 1 MiB.
pub fn check(text: &str) -> Result<(), String> {
    toolbox::check_program(text.as_bytes(), &crate::tasks::sha256_hex(text.as_bytes()))
}

/// The text that last went to the contact under this short name.
pub fn sent(shared: &Shared, device_id: &str, name: &str) -> Option<String> {
    if !toolbox::valid_name(name) {
        return None;
    }
    std::fs::read_to_string(dir(shared, device_id)?.join(name)).ok()
}

/// Creates a folder that only this account can open, with the folders above it.
pub(super) fn private_dir(path: &Path) -> Result<()> {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)
        .with_context(|| format!("creating {}", path.display()))?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))?;
    Ok(())
}

/// Writes the texts into the contact's folder and shares it with the contact's `tasks`.
/// Returns the share if it is new, so that the caller can tell the contact before the
/// proposal goes out. `Err` is a sentence for the person.
pub fn put(shared: &Arc<Shared>, c: &Contact, texts: &BTreeMap<&str, &str>) -> Result<Result<Option<Grant>, String>> {
    let Some(dir) = dir(shared, &c.device_id) else {
        return Ok(Err("This contact has no folder for programs.".into()));
    };
    private_dir(&shared.data_dir.join(DIR))?;
    private_dir(&dir)?;
    for (name, text) in texts {
        if !toolbox::valid_name(name) {
            continue;
        }
        if let Err(why) = check(text) {
            return Ok(Err(format!("{name}: {why}")));
        }
        // Written beside it and moved into place, so a reader never sees half a program.
        let tmp = dir.join(format!("{name}.{}", new_id()));
        files::create_private(&tmp, text.as_bytes())?;
        std::fs::rename(&tmp, dir.join(name)).with_context(|| format!("placing {name} in {}", dir.display()))?;
    }
    Ok(match grants::share_written(shared, c, &dir)? {
        Ok(made) => Ok(made),
        Err(e) => Err(e.to_string()),
    })
}

/// Deletes one program from the contact's folder: the thing it belongs to was given back.
pub fn forget_one(shared: &Shared, device_id: &str, name: &str) {
    let Some(dir) = dir(shared, device_id).filter(|_| toolbox::valid_name(name)) else { return };
    match std::fs::remove_file(dir.join(name)) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => tracing::warn!("removing the program {name}: {e}"),
    }
}

/// Deletes the folder of a contact that is removed or blocked.
pub fn forget(shared: &Shared, device_id: &str) {
    let Some(dir) = dir(shared, device_id) else { return };
    match std::fs::remove_dir_all(&dir) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => tracing::warn!("removing {}: {e}", dir.display()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_source_names_a_short_name_and_nothing_else() {
        assert_eq!(source("docker_ps"), "written-here/docker_ps");
        assert_eq!(name_of("written-here/docker_ps"), Some("docker_ps"));
        for other in ["tools/docker_ps", "written-here", "written-here/", "written-here/../x", "written-here/a/b"] {
            assert_eq!(name_of(other), None, "{other}");
        }
    }

    #[test]
    fn the_text_gets_plain_line_ends_and_a_last_one() {
        assert_eq!(clean("#!/bin/sh\r\necho hi"), "#!/bin/sh\necho hi\n");
        assert_eq!(clean("echo hi\n"), "echo hi\n");
        assert_eq!(clean(" \r\n\t"), "");
    }
}
