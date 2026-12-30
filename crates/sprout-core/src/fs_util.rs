use crate::{Error, Result, error::IoContext};
use std::{fs, io, path::Path};
use tempfile::{Builder, TempDir};

/// A folder for unfinished work. The leading dot makes SMAPI and the scanner
/// ignore it, and it's removed when dropped.
pub(crate) fn staging_dir(parent: &Path) -> Result<TempDir> {
    Builder::new()
        .prefix(".sprout-")
        .tempdir_in(parent)
        .context("write to", parent)
}

/// Unlike [`Path::exists`], this also sees broken symlinks.
pub(crate) fn is_taken(path: &Path) -> bool {
    path.symlink_metadata().is_ok()
}

pub(crate) fn move_to_trash(path: &Path) -> std::result::Result<(), trash::Error> {
    #[allow(unused_mut)]
    let mut context = trash::TrashContext::new();
    #[cfg(target_os = "macos")]
    {
        // The default asks for permission to control Finder.
        use trash::macos::{DeleteMethod, TrashContextExtMacos};
        context.set_delete_method(DeleteMethod::NsFileManager);
    }
    context.delete(path)
}

/// Moves a folder without ever replacing something, including between drives.
pub(crate) fn move_dir(from: &Path, to: &Path) -> Result<()> {
    if is_taken(to) {
        return Err(Error::AlreadyExists(to.to_path_buf()));
    }
    let to_parent = to.parent().unwrap_or(to);
    fs::create_dir_all(to_parent).context("create", to_parent)?;
    match fs::rename(from, to) {
        Err(e) if e.kind() == io::ErrorKind::CrossesDevices => move_by_copy(from, to),
        result => result.context("move", from),
    }
}

/// The original stays in place until the copy is complete.
fn move_by_copy(from: &Path, to: &Path) -> Result<()> {
    let incoming = staging_dir(to.parent().unwrap_or(to))?;
    let copy = incoming.path().join("contents");
    copy_tree(from, &copy)?;

    let outgoing = staging_dir(from.parent().unwrap_or(from))?;
    let original = outgoing.path().join("contents");
    fs::rename(from, &original).context("move", from)?;

    if let Err(e) = fs::rename(&copy, to) {
        if fs::rename(&original, from).is_err() {
            // Dropping `outgoing` would delete the only good copy.
            let _ = outgoing.keep();
        }
        return Err(e).context("move", from);
    }
    Ok(())
}

fn copy_tree(from: &Path, to: &Path) -> Result<()> {
    let kind = from.symlink_metadata().context("read", from)?.file_type();
    #[cfg(unix)]
    if kind.is_symlink() {
        let target = fs::read_link(from).context("read", from)?;
        return std::os::unix::fs::symlink(target, to).context("create", to);
    }
    if kind.is_dir() || (kind.is_symlink() && from.is_dir()) {
        fs::create_dir(to).context("create", to)?;
        for entry in fs::read_dir(from).context("read", from)? {
            let entry = entry.context("read", from)?;
            copy_tree(&entry.path(), &to.join(entry.file_name()))?;
        }
    } else {
        fs::copy(from, to).context("copy", from)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<_> = fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn move_by_copy_moves_everything_and_cleans_up() {
        let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        fs::create_dir_all(a.path().join("mod/assets")).unwrap();
        fs::write(a.path().join("mod/assets/x.png"), "pixels").unwrap();

        move_by_copy(&a.path().join("mod"), &b.path().join("mod")).unwrap();

        assert!(names(a.path()).is_empty());
        assert_eq!(names(b.path()), ["mod"]);
        let moved = fs::read_to_string(b.path().join("mod/assets/x.png")).unwrap();
        assert_eq!(moved, "pixels");
    }

    #[test]
    fn failed_move_by_copy_restores_the_original() {
        let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        fs::create_dir(a.path().join("mod")).unwrap();
        fs::write(a.path().join("mod/f"), "1").unwrap();
        // A non-empty destination makes the final rename fail.
        fs::create_dir(b.path().join("mod")).unwrap();
        fs::write(b.path().join("mod/f"), "2").unwrap();

        assert!(move_by_copy(&a.path().join("mod"), &b.path().join("mod")).is_err());

        assert_eq!(names(a.path()), ["mod"]);
        assert_eq!(names(b.path()), ["mod"]);
        assert_eq!(fs::read_to_string(a.path().join("mod/f")).unwrap(), "1");
        assert_eq!(fs::read_to_string(b.path().join("mod/f")).unwrap(), "2");
    }
}
